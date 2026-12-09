use std::time::Duration;

use crate::arch::flags::{LazyFlags, DIRECTION, TRAP};
use crate::engine::block::{Block, Translation, Trap};
use crate::engine::{Engine, REDIRECT};
use crate::memory::PAGE_SIZE;
use crate::translate::emit::{ADDRESS, FLAGS, ORIGIN, REASON, REQUEST, TARGET};
use crate::translate::exits::Deadline;
use crate::translate::host::run_code;
use crate::translate::{
    granted, Translator, ABANDON, COMPUTED, DIRECT, ENDED, PROCEED, PROCEED_PAST,
};

const HOT: u32 = 2;

pub(crate) enum Slot {
    Untried,
    Ready(Box<Translator>),
    Unavailable,
}

impl Slot {
    pub fn new() -> Slot {
        Slot::Untried
    }

    fn ready(&mut self) -> Option<&mut Translator> {
        match self {
            Slot::Ready(translator) => Some(translator),
            _ => None,
        }
    }

    fn prepare<D>(&mut self) -> Option<&mut Translator> {
        if matches!(self, Slot::Untried) {
            *self = match Translator::new::<D>() {
                Some(translator) => Slot::Ready(Box::new(translator)),
                None => Slot::Unavailable,
            };
        }
        self.ready()
    }
}

impl<D> Engine<D> {
    fn copy_flags(&mut self, flags: u64) {
        self.cpu.flags = LazyFlags::from_eflags(flags);
        self.cpu.direction = flags & DIRECTION != 0;
    }

    pub(super) fn translator_deadline(&mut self, timeout: Duration) -> Option<Deadline> {
        Some(self.translator.prepare::<D>()?.deadline(timeout))
    }

    pub(super) fn translator_expired(&self) -> bool {
        matches!(&self.translator, Slot::Ready(translator) if translator.expired())
    }

    fn translated_code(&mut self, block: &Block<D>) -> Option<u64> {
        let hooked = !self.hooks.block.is_empty() && self.block_hooked(block, block.start);
        let (generation, hook_epoch) = (self.memory.generation, self.block_hook_epoch);
        let translator = self.translator.prepare::<D>()?;
        if translator.stale
            || translator.generation != generation
            || translator.hook_epoch != hook_epoch
        {
            translator.detach();
            translator.generation = generation;
            translator.hook_epoch = hook_epoch;
        }
        let pending = translator.pending_exit.take();
        if matches!(block.translation.get(), Translation::Untried) {
            block.heat.set(block.heat.get() + 1);
            if block.heat.get() < HOT {
                return None;
            }
            let mut code = translator.translate(&self.memory, block);
            if code.is_none() {
                self.blocks.forget_translations();
                translator.reset();
                code = translator.translate(&self.memory, block);
            }
            block
                .translation
                .set(code.map_or(Translation::Refused, Translation::Ready));
        }
        let Translation::Ready(code) = block.translation.get() else {
            return None;
        };
        if !hooked {
            if let Some(exit) = pending {
                translator.join(exit, block.start, code);
            }
            translator.record(block.start, code);
        }
        Some(code)
    }

    pub(super) fn run_translated(&mut self, block: &Block<D>) -> Option<Result<(), Trap>> {
        if block.bits != 64 {
            return None;
        }
        let code = self.translated_code(block)?;
        let translator = self.translator.ready()?;
        translator.load_flags(&self.cpu);
        translator.sync_pages(self.memory.epoch);
        let start = translator.start();
        run_code(start, self, code);
        let translator = self.translator.ready()?;
        let flags = translator.get(FLAGS);
        let reason = translator.get(REASON) as u32;
        let outcome = match reason {
            DIRECT => {
                let exit = translator.get(ORIGIN) as u32;
                translator.pending_exit = Some(exit);
                self.cpu.rip = translator.exit_target(exit);
                Ok(())
            }
            COMPUTED => {
                self.cpu.rip = translator.get(TARGET);
                Ok(())
            }
            _ if std::mem::take(&mut translator.trapped) => Err(Trap),
            _ => Ok(()),
        };
        if reason != ENDED {
            self.copy_flags(flags);
        }
        Some(outcome)
    }

    fn translator_abandon(&mut self, trapped: bool) -> u64 {
        if let Some(translator) = self.translator.ready() {
            translator.trapped = trapped;
            translator.set(REASON, u64::from(ENDED));
        }
        ABANDON
    }

    pub(crate) fn translator_interpret(&mut self, id: u32, index: u32) -> u64 {
        let Some(translator) = self.translator.ready() else {
            return ABANDON;
        };
        let flags = translator.get(FLAGS);
        self.copy_flags(flags);
        let Some(block) = self.blocks.get(id) else {
            return self.translator_abandon(false);
        };
        self.blocks.current = id;
        let op = &block.ops[index as usize];
        let last = index as usize + 1 == block.ops.len();
        self.cpu.rip = op.ip;
        if (op.run)(self, op).is_err() {
            return self.translator_abandon(true);
        }
        let leaving = self.pending != 0;
        if last || (leaving && self.pending & REDIRECT != 0) {
            return self.translator_abandon(false);
        }
        let (generation, hook_epoch) = (self.memory.generation, self.block_hook_epoch);
        let stepping = self.cpu.system_flags & TRAP != 0 || self.cpu.bits != 64;
        let Some(translator) = self.translator.ready() else {
            return ABANDON;
        };
        let stale = translator.stale
            || translator.generation != generation
            || translator.hook_epoch != hook_epoch;
        if leaving || stale || stepping {
            self.cpu.rip = op.next;
            return self.translator_abandon(false);
        }
        translator.sync_pages(self.memory.epoch);
        translator.load_flags(&self.cpu);
        PROCEED
    }

    pub(crate) fn translator_page(&mut self, id: u32, index: u32) -> u64 {
        let Some(translator) = self.translator.ready() else {
            return ABANDON;
        };
        let address = translator.get(ADDRESS);
        let request = translator.get(REQUEST);
        let (plane, size) = (request as u32 as usize, request >> 32);
        let inside =
            address & !self.cpu.linear_mask == 0 && (address & (PAGE_SIZE - 1)) + size <= PAGE_SIZE;
        let page = address / PAGE_SIZE;
        if let Some(fast) = self.memory.fast_page(page).filter(|_| inside) {
            if granted(&fast)[plane] {
                translator.sync_pages(self.memory.epoch);
                translator.map_page(page, &fast);
                return PROCEED;
            }
        }
        match self.translator_interpret(id, index) {
            PROCEED => PROCEED_PAST,
            status => status,
        }
    }

    pub(super) fn translator_stale(&mut self) {
        if let Some(translator) = self.translator.ready() {
            translator.stale = true;
        }
    }

    pub(super) fn translator_reset(&mut self) {
        if let Some(translator) = self.translator.ready() {
            translator.reset();
        }
    }
}
