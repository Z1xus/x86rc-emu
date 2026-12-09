use crate::error::{Error, Result};
use crate::memory::region::{Permission, Region, SharedMemory};
use crate::memory::{Backing, Fault, FaultKind, Memory, Span, OFFSET_MASK, PAGE_SHIFT, PAGE_SIZE};

fn aligned(address: u64, size: u64) -> bool {
    (address | size) & OFFSET_MASK == 0 && address.checked_add(size).is_some()
}

impl Memory {
    #[inline]
    pub(super) fn span(&self, address: u64) -> Option<(u64, Span)> {
        let (begin, span) = self.spans.range(..=address).next_back()?;
        (address < span.end).then_some((*begin, *span))
    }

    pub fn gap(&self, address: u64, size: u64) -> Option<u64> {
        let end = address.saturating_add(size);
        let mut cursor = address;
        while cursor < end {
            match self.span(cursor) {
                Some((_, span)) => cursor = span.end,
                None => return Some(cursor),
            }
        }
        None
    }

    fn overlaps(&self, address: u64, size: u64) -> bool {
        let end = address + size;
        self.spans
            .range(..end)
            .next_back()
            .is_some_and(|(_, span)| span.end > address)
    }

    fn split(&mut self, address: u64) {
        let Some((begin, span)) = self.span(address) else {
            return;
        };
        if begin == address {
            return;
        }
        let backing = match span.backing {
            Backing::Private => Backing::Private,
            Backing::Shared { object, offset } => Backing::Shared {
                object,
                offset: offset + (address - begin),
            },
        };
        self.spans.insert(
            begin,
            Span {
                end: address,
                ..span
            },
        );
        self.spans.insert(address, Span { backing, ..span });
    }

    fn insert(
        &mut self,
        address: u64,
        size: u64,
        permission: Permission,
        backing: Backing,
    ) -> Result<()> {
        if size == 0 || !aligned(address, size) {
            return Err(Error::InvalidArgument);
        }
        if self.overlaps(address, size) {
            return Err(Error::AlreadyMapped);
        }
        self.spans.insert(
            address,
            Span {
                end: address + size,
                permission,
                backing,
            },
        );
        self.changed();
        Ok(())
    }

    pub fn map(&mut self, address: u64, size: u64, permission: Permission) -> Result<()> {
        self.insert(address, size, permission, Backing::Private)
    }

    pub fn create_shared(&mut self, size: u64) -> SharedMemory {
        let count = size.div_ceil(PAGE_SIZE);
        let frames = (0..count).map(|_| self.allocate()).collect();
        self.shared.push(frames);
        SharedMemory((self.shared.len() - 1) as u32)
    }

    pub fn map_shared(
        &mut self,
        address: u64,
        size: u64,
        permission: Permission,
        shared: SharedMemory,
        offset: u64,
    ) -> Result<()> {
        let length = self
            .shared
            .get(shared.0 as usize)
            .map_or(0, |frames| frames.len() as u64 * PAGE_SIZE);
        let fits = offset.checked_add(size).is_some_and(|end| end <= length);
        if offset & OFFSET_MASK != 0 || !fits {
            return Err(Error::InvalidArgument);
        }
        let backing = Backing::Shared {
            object: shared.0,
            offset,
        };
        self.insert(address, size, permission, backing)
    }

    pub fn unmap(&mut self, address: u64, size: u64) -> Result<()> {
        if !aligned(address, size) {
            return Err(Error::InvalidArgument);
        }
        if size == 0 {
            return Ok(());
        }
        if self.gap(address, size).is_some() {
            return Err(Error::NotMapped);
        }
        let end = address + size;
        self.split(address);
        self.split(end);
        let begins: Vec<u64> = self
            .spans
            .range(address..end)
            .map(|(begin, _)| *begin)
            .collect();
        for begin in begins {
            self.spans.remove(&begin);
        }
        let touched: Vec<u64> = if (size >> PAGE_SHIFT) as usize > self.pages.len() {
            let range = address >> PAGE_SHIFT..end >> PAGE_SHIFT;
            self.pages
                .keys()
                .copied()
                .filter(|page| range.contains(page))
                .collect()
        } else {
            (address >> PAGE_SHIFT..end >> PAGE_SHIFT)
                .filter(|page| self.pages.contains_key(page))
                .collect()
        };
        for page in touched {
            self.dirty.remove(&page);
            if let Some(frame) = self.pages.remove(&page) {
                self.release(frame);
            }
        }
        self.changed();
        Ok(())
    }

    pub fn protect(&mut self, address: u64, size: u64, permission: Permission) -> Result<()> {
        if !aligned(address, size) {
            return Err(Error::InvalidArgument);
        }
        if size == 0 {
            return Ok(());
        }
        if self.gap(address, size).is_some() {
            return Err(Error::NotMapped);
        }
        let end = address + size;
        self.split(address);
        self.split(end);
        for (_, span) in self.spans.range_mut(address..end) {
            span.permission = permission;
        }
        self.changed();
        Ok(())
    }

    pub fn regions(&self) -> Vec<Region> {
        self.spans
            .iter()
            .map(|(begin, span)| Region {
                begin: *begin,
                end: span.end - 1,
                permission: span.permission,
            })
            .collect()
    }

    #[inline]
    pub fn permission(&self, address: u64) -> Option<Permission> {
        self.span(address).map(|(_, span)| span.permission)
    }

    #[inline]
    pub fn check(&self, address: u64, size: usize, needed: Permission) -> Result<(), Fault> {
        let last = address.wrapping_add(size as u64 - 1);
        let mut cursor = address;
        loop {
            let fault = |kind| Fault {
                kind,
                address: cursor,
            };
            let permission = self
                .permission(cursor)
                .ok_or_else(|| fault(FaultKind::Unmapped))?;
            if !permission.contains(needed) {
                return Err(fault(FaultKind::Protected));
            }
            if cursor >> PAGE_SHIFT == last >> PAGE_SHIFT {
                return Ok(());
            }
            cursor = last & !OFFSET_MASK;
        }
    }
}
