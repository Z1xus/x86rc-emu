mod frames;
mod mapping;
pub(crate) mod region;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use crate::memory::region::Permission;

pub const PAGE_SIZE: u64 = 0x1000;
const PAGE_BYTES: usize = PAGE_SIZE as usize;
pub(crate) const PAGE_SHIFT: u32 = 12;
const OFFSET_MASK: u64 = PAGE_SIZE - 1;
const TLB_ENTRIES: usize = 1 << 12;
const NO_PAGE: u64 = u64::MAX;
const FAST_READ: u8 = 1;
const FAST_WRITE: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FaultKind {
    Unmapped,
    Protected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fault {
    pub kind: FaultKind,
    pub address: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CodeWrite {
    pub frame: u32,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy)]
enum Backing {
    Private,
    Shared { object: u32, offset: u64 },
}

#[derive(Clone, Copy)]
struct Span {
    end: u64,
    permission: Permission,
    backing: Backing,
}

#[derive(Clone, Copy)]
struct TlbEntry {
    page: u64,
    frame: u32,
    access: u8,
    watch_from: u8,
}

const EMPTY_ENTRY: TlbEntry = TlbEntry {
    page: NO_PAGE,
    frame: 0,
    access: 0,
    watch_from: 0,
};

impl TlbEntry {
    fn stores(&self, size: usize) -> bool {
        self.access & FAST_WRITE != 0 || size < usize::from(self.watch_from)
    }
}

pub(crate) struct FastPage {
    pub read: bool,
    pub write: bool,
    pub watch_from: u8,
    pub pointer: u64,
}

impl FastPage {
    pub fn stores(&self, size: usize) -> bool {
        self.write || size < usize::from(self.watch_from)
    }
}

#[derive(Default)]
pub(crate) struct PageHasher(u64);

impl Hasher for PageHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = value.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
}

pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<PageHasher>>;
type FastSet<K> = HashSet<K, BuildHasherDefault<PageHasher>>;

pub(crate) struct Memory {
    spans: BTreeMap<u64, Span>,
    frames: Vec<Box<[u8]>>,
    references: Vec<u32>,
    code: Vec<bool>,
    free: Vec<u32>,
    pages: FastMap<u64, u32>,
    shared: Vec<Vec<u32>>,
    tlb: Box<[TlbEntry; TLB_ENTRIES]>,
    read_watches: Vec<(u64, u64)>,
    write_watches: Vec<(u64, u64, usize)>,
    dirty: FastSet<u64>,
    pub code_writes: Vec<CodeWrite>,
    pub released_code: Vec<u32>,
    pub generation: u64,
    pub epoch: u64,
}

fn watched(watches: &[(u64, u64)], page: u64) -> bool {
    let first = page << PAGE_SHIFT;
    let last = first | OFFSET_MASK;
    watches
        .iter()
        .any(|(begin, end)| *begin <= last && first <= *end)
}

fn smallest_watched(watches: &[(u64, u64, usize)], page: u64) -> Option<usize> {
    let first = page << PAGE_SHIFT;
    let last = first | OFFSET_MASK;
    watches
        .iter()
        .filter(|(begin, end, _)| *begin <= last && first <= *end)
        .map(|(_, _, size)| *size)
        .min()
}

impl Memory {
    pub fn new() -> Memory {
        Memory {
            spans: BTreeMap::new(),
            frames: Vec::new(),
            references: Vec::new(),
            code: Vec::new(),
            free: Vec::new(),
            pages: FastMap::default(),
            shared: Vec::new(),
            tlb: Box::new([EMPTY_ENTRY; TLB_ENTRIES]),
            read_watches: Vec::new(),
            write_watches: Vec::new(),
            code_writes: Vec::new(),
            released_code: Vec::new(),
            generation: 0,
            dirty: FastSet::default(),
            epoch: 0,
        }
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.flush();
    }

    pub fn flush(&mut self) {
        self.tlb.fill(EMPTY_ENTRY);
        self.epoch += 1;
    }

    pub fn fast_page(&mut self, page: u64) -> Option<FastPage> {
        let entry = self.fill(page)?;
        let frame = self.frames.get_mut(entry.frame as usize)?;
        Some(FastPage {
            read: entry.access & FAST_READ != 0,
            write: entry.access & FAST_WRITE != 0,
            watch_from: entry.watch_from,
            pointer: frame.as_mut_ptr() as u64,
        })
    }

    pub fn set_watches(&mut self, read: Vec<(u64, u64)>, write: Vec<(u64, u64, usize)>) {
        self.read_watches = read;
        self.write_watches = write;
        self.flush();
    }

    pub fn mark_dirty(&mut self, address: u64, size: u64) {
        let last = address.wrapping_add(size.saturating_sub(1)) >> PAGE_SHIFT;
        for page in [address >> PAGE_SHIFT, last] {
            if self.dirty.insert(page) {
                let slot = &mut self.tlb[page as usize & (TLB_ENTRIES - 1)];
                if slot.page == page {
                    *slot = EMPTY_ENTRY;
                }
            }
        }
    }

    pub fn dirty(&self, address: u64) -> bool {
        self.dirty.contains(&(address >> PAGE_SHIFT))
    }

    pub fn dirty_pages(&self) -> Vec<u64> {
        let mut pages: Vec<u64> = self.dirty.iter().map(|page| page << PAGE_SHIFT).collect();
        pages.sort_unstable();
        pages
    }

    fn entry(&mut self, address: u64) -> Option<TlbEntry> {
        let page = address >> PAGE_SHIFT;
        let entry = self.tlb[page as usize & (TLB_ENTRIES - 1)];
        if entry.page == page {
            return Some(entry);
        }
        self.fill(page)
    }

    fn load_frame(&mut self, address: u64) -> Option<usize> {
        let entry = self.entry(address)?;
        (entry.access & FAST_READ != 0).then_some(entry.frame as usize)
    }

    fn store_frame(&mut self, address: u64, size: usize) -> Option<usize> {
        let entry = self.entry(address)?;
        entry.stores(size).then_some(entry.frame as usize)
    }

    pub fn move_run(&mut self, source: u64, target: u64, bytes: usize, width: usize) -> bool {
        let frames = (self.load_frame(source), self.store_frame(target, width));
        let (Some(from), Some(to)) = frames else {
            return false;
        };
        let start = (source & OFFSET_MASK) as usize;
        let end = (target & OFFSET_MASK) as usize;
        if from == to {
            if end > start && end < start + bytes {
                return false;
            }
            self.frames[from].copy_within(start..start + bytes, end);
            return true;
        }
        let Ok([from, to]) = self.frames.get_disjoint_mut([from, to]) else {
            return false;
        };
        to[end..end + bytes].copy_from_slice(&from[start..start + bytes]);
        true
    }

    pub fn fill_run(&mut self, target: u64, pattern: &[u8], count: usize) -> bool {
        let Some(to) = self.store_frame(target, pattern.len()) else {
            return false;
        };
        let start = (target & OFFSET_MASK) as usize;
        let run = &mut self.frames[to][start..start + count * pattern.len()];
        for slot in run.chunks_exact_mut(pattern.len()) {
            slot.copy_from_slice(pattern);
        }
        true
    }

    #[cold]
    fn fill(&mut self, page: u64) -> Option<TlbEntry> {
        let permission = self.permission(page << PAGE_SHIFT)?;
        let frame = self.frame(page)?;
        let mut access = 0;
        if permission.contains(Permission::READ) && !watched(&self.read_watches, page) {
            access |= FAST_READ;
        }
        let smallest = smallest_watched(&self.write_watches, page);
        let writable = permission.contains(Permission::WRITE)
            && !self.code[frame as usize]
            && self.dirty.contains(&page);
        if writable && smallest.is_none() {
            access |= FAST_WRITE;
        }
        let watch_from = match smallest {
            Some(size) if writable => size.min(usize::from(u8::MAX)) as u8,
            _ => 0,
        };
        let entry = TlbEntry {
            page,
            frame,
            access,
            watch_from,
        };
        self.tlb[page as usize & (TLB_ENTRIES - 1)] = entry;
        Some(entry)
    }

    #[inline(always)]
    pub fn read<const N: usize>(&mut self, address: u64) -> Option<[u8; N]> {
        let page = address >> PAGE_SHIFT;
        let offset = (address & OFFSET_MASK) as usize;
        let mut entry = self.tlb[page as usize & (TLB_ENTRIES - 1)];
        if entry.page != page {
            entry = self.fill(page)?;
        }
        if entry.access & FAST_READ == 0 || offset > PAGE_BYTES - N {
            return None;
        }
        self.frames
            .get(entry.frame as usize)?
            .get(offset..offset + N)?
            .try_into()
            .ok()
    }

    #[inline(always)]
    pub fn write<const N: usize>(&mut self, address: u64, value: [u8; N]) -> bool {
        let page = address >> PAGE_SHIFT;
        let offset = (address & OFFSET_MASK) as usize;
        let mut entry = self.tlb[page as usize & (TLB_ENTRIES - 1)];
        if entry.page != page {
            match self.fill(page) {
                Some(filled) => entry = filled,
                None => return false,
            }
        }
        if !entry.stores(N) || offset > PAGE_BYTES - N {
            return false;
        }
        let Some(target) = self
            .frames
            .get_mut(entry.frame as usize)
            .and_then(|frame| frame.get_mut(offset..offset + N))
        else {
            return false;
        };
        target.copy_from_slice(&value);
        true
    }
}
