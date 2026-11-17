mod frames;
mod mapping;
pub(crate) mod region;

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use crate::memory::region::Permission;

pub const PAGE_SIZE: u64 = 0x1000;
const PAGE_BYTES: usize = PAGE_SIZE as usize;
const PAGE_SHIFT: u32 = 12;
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
}

const EMPTY_ENTRY: TlbEntry = TlbEntry {
    page: NO_PAGE,
    frame: 0,
    access: 0,
};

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
    write_watches: Vec<(u64, u64)>,
    pub code_writes: Vec<CodeWrite>,
    pub released_code: Vec<u32>,
    pub generation: u64,
}

fn watched(watches: &[(u64, u64)], page: u64) -> bool {
    let first = page << PAGE_SHIFT;
    let last = first | OFFSET_MASK;
    watches
        .iter()
        .any(|(begin, end)| *begin <= last && first <= *end)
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
        }
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.flush();
    }

    pub fn flush(&mut self) {
        self.tlb.fill(EMPTY_ENTRY);
    }

    pub fn set_watches(&mut self, read: Vec<(u64, u64)>, write: Vec<(u64, u64)>) {
        self.read_watches = read;
        self.write_watches = write;
        self.flush();
    }

    #[cold]
    fn fill(&mut self, page: u64) -> Option<TlbEntry> {
        let permission = self.permission(page << PAGE_SHIFT)?;
        let frame = self.frame(page)?;
        let mut access = 0;
        if permission.contains(Permission::READ) && !watched(&self.read_watches, page) {
            access |= FAST_READ;
        }
        if permission.contains(Permission::WRITE)
            && !watched(&self.write_watches, page)
            && !self.code[frame as usize]
        {
            access |= FAST_WRITE;
        }
        let entry = TlbEntry {
            page,
            frame,
            access,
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
        if entry.access & FAST_WRITE == 0 || offset > PAGE_BYTES - N {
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
