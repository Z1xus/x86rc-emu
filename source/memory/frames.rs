use crate::memory::{Backing, CodeWrite, Memory, OFFSET_MASK, PAGE_BYTES, PAGE_SHIFT};

impl Memory {
    pub(super) fn allocate(&mut self) -> u32 {
        if let Some(frame) = self.free.pop() {
            self.references[frame as usize] = 1;
            return frame;
        }
        self.frames.push(vec![0u8; PAGE_BYTES].into_boxed_slice());
        self.references.push(1);
        self.code.push(false);
        (self.frames.len() - 1) as u32
    }

    pub(super) fn release(&mut self, frame: u32) {
        let index = frame as usize;
        self.references[index] -= 1;
        if self.code[index] {
            self.released_code.push(frame);
        }
        if self.references[index] == 0 {
            self.frames[index].fill(0);
            self.code[index] = false;
            self.free.push(frame);
        }
    }

    #[inline]
    fn present(&self, page: u64) -> Option<u32> {
        self.pages.get(&page).copied()
    }

    #[inline]
    pub(super) fn frame(&mut self, page: u64) -> Option<u32> {
        if let Some(frame) = self.present(page) {
            return Some(frame);
        }
        let address = page << PAGE_SHIFT;
        let (begin, span) = self.span(address)?;
        let frame = match span.backing {
            Backing::Private => self.allocate(),
            Backing::Shared { object, offset } => {
                let index = ((address - begin + offset) >> PAGE_SHIFT) as usize;
                let frame = self.shared[object as usize][index];
                self.references[frame as usize] += 1;
                frame
            }
        };
        self.pages.insert(page, frame);
        Some(frame)
    }

    #[inline]
    pub fn copy_out(&self, address: u64, buffer: &mut [u8]) {
        let mut cursor = address;
        let mut done = 0;
        while done < buffer.len() {
            let offset = (cursor & OFFSET_MASK) as usize;
            let count = (PAGE_BYTES - offset).min(buffer.len() - done);
            let target = &mut buffer[done..done + count];
            match self.present(cursor >> PAGE_SHIFT) {
                Some(frame) => {
                    target.copy_from_slice(&self.frames[frame as usize][offset..offset + count])
                }
                None => match self.shared_frame(cursor) {
                    Some(frame) => {
                        target.copy_from_slice(&self.frames[frame as usize][offset..offset + count])
                    }
                    None => target.fill(0),
                },
            }
            cursor = cursor.wrapping_add(count as u64);
            done += count;
        }
    }

    fn shared_frame(&self, address: u64) -> Option<u32> {
        let (begin, span) = self.span(address)?;
        match span.backing {
            Backing::Private => None,
            Backing::Shared { object, offset } => {
                let index = ((address - begin + offset) >> PAGE_SHIFT) as usize;
                Some(self.shared[object as usize][index])
            }
        }
    }

    #[inline]
    pub fn copy_in(&mut self, address: u64, data: &[u8]) {
        let mut cursor = address;
        let mut done = 0;
        while done < data.len() {
            let offset = (cursor & OFFSET_MASK) as usize;
            let count = (PAGE_BYTES - offset).min(data.len() - done);
            if let Some(frame) = self.frame(cursor >> PAGE_SHIFT) {
                self.frames[frame as usize][offset..offset + count]
                    .copy_from_slice(&data[done..done + count]);
                if self.code[frame as usize] {
                    self.code_writes.push(CodeWrite {
                        frame,
                        start: offset as u32,
                        end: (offset + count) as u32,
                    });
                }
            }
            cursor = cursor.wrapping_add(count as u64);
            done += count;
        }
    }

    pub fn code_frame(&mut self, address: u64) -> Option<u32> {
        let frame = self.frame(address >> PAGE_SHIFT)?;
        if !self.code[frame as usize] {
            self.code[frame as usize] = true;
            self.flush();
        }
        Some(frame)
    }

    pub fn frame_of(&self, address: u64) -> Option<u32> {
        self.present(address >> PAGE_SHIFT)
    }

    pub fn clear_code(&mut self, frame: u32) {
        if self.code[frame as usize] {
            self.code[frame as usize] = false;
            self.flush();
        }
    }
}
