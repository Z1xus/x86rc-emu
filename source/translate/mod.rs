mod block;
mod branch;
pub(crate) mod emit;
pub(crate) mod exits;
pub(crate) mod host;
mod lookup;
mod remap;
mod semantics;
mod stack;
mod thunks;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::arch::cpu::Cpu;
use crate::arch::flags::{ALWAYS_SET, ARITHMETIC, DIRECTION, INTERRUPT};
use crate::engine::block::Block;
use crate::memory::{FastPage, Memory, PAGE_SHIFT};
use crate::translate::emit::{Emitter, FLAGS, PAGES, STATE_SIZE, SYSTEM_FLAGS, TARGETS};
use crate::translate::exits::{locked, Exits, TARGET_BYTES, TARGET_SLOTS};
use crate::translate::host::Arena;
use crate::translate::thunks::Thunks;

pub(crate) const LOAD_PLANE: u32 = 0;
pub(crate) const STORE_PLANE: u32 = 1;
pub(crate) const SMALL_STORE_PLANE: u32 = 2;
pub(crate) const PAGE_SLOTS: u64 = 1 << 12;
pub(crate) const SLOT_SHIFT: u32 = 4;
pub(crate) const PLANE_BYTES: u64 = PAGE_SLOTS << SLOT_SHIFT;
pub(crate) const POINTER: i64 = 8;
pub(crate) const SMALL_STORE: u32 = 2;
pub(crate) const DIRECT: u32 = 1;
pub(crate) const COMPUTED: u32 = 2;
pub(crate) const ENDED: u32 = 3;
pub(crate) const PROCEED: u64 = 0;
pub(crate) const PROCEED_PAST: u64 = 1;
pub(crate) const ABANDON: u64 = 2;

const PLANES: usize = 3;
const LARGEST_STORE: usize = 8;
const ARENA_BYTES: usize = 64 << 20;
const PAGES_OFFSET: u64 = STATE_SIZE;
const TARGETS_OFFSET: u64 = PAGES_OFFSET + PLANES as u64 * PLANE_BYTES;
const CODE_OFFSET: u64 = TARGETS_OFFSET + TARGET_SLOTS * TARGET_BYTES;
const CODE_ALIGNMENT: u64 = 16;

pub(crate) struct Translator {
    arena: Arena,
    thunks: Thunks,
    exits: Arc<Mutex<Exits>>,
    expired: Arc<AtomicBool>,
    armed: bool,
    start: u64,
    cursor: u64,
    blank_pages: Vec<u8>,
    blank_targets: Vec<u8>,
    page_epoch: u64,
    pub generation: u64,
    pub hook_epoch: u64,
    pub stale: bool,
    pub pending_exit: Option<u32>,
    pub trapped: bool,
}

fn vacant(index: u64) -> u64 {
    (index ^ 1) << PAGE_SHIFT
}

pub(crate) fn granted(fast: &FastPage) -> [bool; PLANES] {
    [
        fast.read,
        fast.read && fast.stores(LARGEST_STORE),
        fast.read && fast.stores(SMALL_STORE as usize),
    ]
}

impl Translator {
    pub fn new<D>() -> Option<Translator> {
        let mut arena = Arena::new(ARENA_BYTES)?;
        let state = arena.address();
        let mut emitter = Emitter::new(state + CODE_OFFSET, state);
        let thunks = thunks::build::<D>(&mut emitter).ok()?;
        arena.write(CODE_OFFSET as usize, &emitter.bytes);
        let start = (CODE_OFFSET + emitter.bytes.len() as u64).next_multiple_of(CODE_ALIGNMENT);
        let blank_pages = (0..PLANES as u64 * PAGE_SLOTS)
            .flat_map(|slot| [vacant(slot & (PAGE_SLOTS - 1)), 0])
            .flat_map(u64::to_le_bytes)
            .collect();
        let blank_targets = (0..TARGET_SLOTS)
            .flat_map(|_| [u64::MAX, thunks.unknown])
            .flat_map(u64::to_le_bytes)
            .collect();
        let exits = Exits {
            list: Vec::new(),
            targets: state + TARGETS_OFFSET,
            unknown: thunks.unknown,
            expired: false,
        };
        let mut translator = Translator {
            arena,
            thunks,
            exits: Arc::new(Mutex::new(exits)),
            expired: Arc::new(AtomicBool::new(false)),
            armed: false,
            start,
            cursor: start,
            blank_pages,
            blank_targets,
            page_epoch: 0,
            generation: 0,
            hook_epoch: 0,
            stale: false,
            pending_exit: None,
            trapped: false,
        };
        translator.set(PAGES, state + PAGES_OFFSET);
        translator.set(TARGETS, state + TARGETS_OFFSET);
        translator
            .arena
            .write(PAGES_OFFSET as usize, &translator.blank_pages);
        translator
            .arena
            .write(TARGETS_OFFSET as usize, &translator.blank_targets);
        Some(translator)
    }

    pub fn start(&self) -> u64 {
        self.thunks.start
    }

    pub fn get(&self, slot: u64) -> u64 {
        self.arena.read(slot as usize)
    }

    pub fn set(&mut self, slot: u64, value: u64) {
        self.arena.write(slot as usize, &value.to_le_bytes());
    }

    pub fn load_flags(&mut self, cpu: &Cpu) {
        let flags = cpu.eflags() & (ARITHMETIC | DIRECTION);
        self.set(FLAGS, flags | INTERRUPT | ALWAYS_SET);
        self.set(SYSTEM_FLAGS, cpu.system_flags);
    }

    pub fn sync_pages(&mut self, epoch: u64) {
        if self.page_epoch != epoch {
            self.page_epoch = epoch;
            self.arena.write(PAGES_OFFSET as usize, &self.blank_pages);
        }
    }

    pub fn map_page(&mut self, page: u64, fast: &FastPage) {
        let index = page & (PAGE_SLOTS - 1);
        for (plane, granted) in granted(fast).into_iter().enumerate() {
            let slot = PAGES_OFFSET + plane as u64 * PLANE_BYTES + (index << SLOT_SHIFT);
            let tag = if granted {
                page << PAGE_SHIFT
            } else {
                vacant(index)
            };
            self.set(slot, tag);
            self.set(slot + POINTER as u64, fast.pointer);
        }
    }

    pub fn translate<D>(&mut self, memory: &Memory, block: &Block<D>) -> Option<u64> {
        let state = self.arena.address();
        let base = state + self.cursor;
        let mut exits = locked(&self.exits);
        let known = exits.list.len();
        let code = block::translate(&self.thunks, &mut exits.list, base, state, memory, block)?;
        let end = self.cursor + code.len() as u64;
        if end > self.arena.size() as u64 {
            exits.list.truncate(known);
            return None;
        }
        self.arena.write(self.cursor as usize, &code);
        self.cursor = end.next_multiple_of(CODE_ALIGNMENT);
        Some(base)
    }
}
