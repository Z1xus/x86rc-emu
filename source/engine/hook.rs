use crate::engine::block::Trap;
use crate::engine::{Engine, LEAVE_BLOCK};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HookId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Access {
    Read = 16,
    Write = 17,
    ReadUnmapped = 19,
    WriteUnmapped = 20,
    FetchUnmapped = 21,
    WriteProtected = 22,
    ReadProtected = 23,
    FetchProtected = 24,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryHook {
    Read,
    Write,
    WriteMin(usize),
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionHook {
    Cpuid,
    Rdtsc,
    Rdtscp,
    Syscall,
    Sysenter,
}

pub(crate) type CodeCallback<D> = Box<dyn FnMut(&mut Engine<D>, u64, u32) -> Result<()>>;
pub(crate) type MemoryCallback<D> =
    Box<dyn FnMut(&mut Engine<D>, Access, u64, usize, i64) -> Result<bool>>;
pub(crate) type InterruptCallback<D> = Box<dyn FnMut(&mut Engine<D>, u32) -> Result<bool>>;
pub(crate) type InstructionCallback<D> = Box<dyn FnMut(&mut Engine<D>) -> Result<bool>>;
pub(crate) type UnsupportedCallback<D> = Box<dyn FnMut(&mut Engine<D>, u64, u32) -> Result<bool>>;

pub(crate) struct Hook<F> {
    pub id: u64,
    pub begin: u64,
    pub end: u64,
    pub smallest: usize,
    pub callback: Option<F>,
}

impl<F> Hook<F> {
    pub fn covers(&self, address: u64) -> bool {
        self.begin > self.end || (self.begin <= address && address <= self.end)
    }

    pub fn range(&self) -> (u64, u64) {
        if self.begin > self.end {
            (0, u64::MAX)
        } else {
            (self.begin, self.end)
        }
    }
}

pub(crate) struct Hooks<D> {
    next: u64,
    pub code: Vec<Hook<CodeCallback<D>>>,
    pub block: Vec<Hook<CodeCallback<D>>>,
    pub read: Vec<Hook<MemoryCallback<D>>>,
    pub write: Vec<Hook<MemoryCallback<D>>>,
    pub invalid: Vec<Hook<MemoryCallback<D>>>,
    pub interrupt: Vec<Hook<InterruptCallback<D>>>,
    pub instruction: [Vec<Hook<InstructionCallback<D>>>; 5],
    pub unsupported: Vec<Hook<UnsupportedCallback<D>>>,
}

fn discard<F>(hooks: &mut Vec<Hook<F>>, id: u64) -> bool {
    let before = hooks.len();
    hooks.retain(|hook| hook.id != id);
    hooks.len() != before
}

impl<D> Hooks<D> {
    pub fn new() -> Hooks<D> {
        Hooks {
            next: 1,
            code: Vec::new(),
            block: Vec::new(),
            read: Vec::new(),
            write: Vec::new(),
            invalid: Vec::new(),
            interrupt: Vec::new(),
            instruction: [const { Vec::new() }; 5],
            unsupported: Vec::new(),
        }
    }

    pub fn create<F>(&mut self, begin: u64, end: u64, callback: F) -> (HookId, Hook<F>) {
        let id = self.next;
        self.next += 1;
        let hook = Hook {
            id,
            begin,
            end,
            smallest: 1,
            callback: Some(callback),
        };
        (HookId(id), hook)
    }

    pub fn remove(&mut self, id: HookId) -> bool {
        let id = id.0;
        discard(&mut self.code, id)
            || discard(&mut self.block, id)
            || discard(&mut self.read, id)
            || discard(&mut self.write, id)
            || discard(&mut self.invalid, id)
            || discard(&mut self.interrupt, id)
            || discard(&mut self.unsupported, id)
            || self.instruction.iter_mut().any(|hooks| discard(hooks, id))
    }
}

pub(super) type HookList<D, F> = fn(&mut Hooks<D>, usize) -> &mut Vec<Hook<F>>;

pub(super) fn code_hooks<D>(hooks: &mut Hooks<D>, _: usize) -> &mut Vec<Hook<CodeCallback<D>>> {
    &mut hooks.code
}

pub(super) fn block_hooks<D>(hooks: &mut Hooks<D>, _: usize) -> &mut Vec<Hook<CodeCallback<D>>> {
    &mut hooks.block
}

pub(super) fn read_hooks<D>(hooks: &mut Hooks<D>, _: usize) -> &mut Vec<Hook<MemoryCallback<D>>> {
    &mut hooks.read
}

pub(super) fn write_hooks<D>(hooks: &mut Hooks<D>, _: usize) -> &mut Vec<Hook<MemoryCallback<D>>> {
    &mut hooks.write
}

pub(super) fn invalid_hooks<D>(
    hooks: &mut Hooks<D>,
    _: usize,
) -> &mut Vec<Hook<MemoryCallback<D>>> {
    &mut hooks.invalid
}

pub(super) fn interrupt_hooks<D>(
    hooks: &mut Hooks<D>,
    _: usize,
) -> &mut Vec<Hook<InterruptCallback<D>>> {
    &mut hooks.interrupt
}

fn instruction_hooks<D>(
    hooks: &mut Hooks<D>,
    kind: usize,
) -> &mut Vec<Hook<InstructionCallback<D>>> {
    &mut hooks.instruction[kind]
}

fn unsupported_hooks<D>(hooks: &mut Hooks<D>, _: usize) -> &mut Vec<Hook<UnsupportedCallback<D>>> {
    &mut hooks.unsupported
}

fn ranges<F>(hooks: &[Hook<F>]) -> Vec<(u64, u64)> {
    hooks.iter().map(Hook::range).collect()
}

impl<D> Engine<D> {
    fn sync_watches(&mut self) {
        let writes = self
            .hooks
            .write
            .iter()
            .map(|hook| {
                let (begin, end) = hook.range();
                (begin, end, hook.smallest)
            })
            .collect();
        self.memory.set_watches(ranges(&self.hooks.read), writes);
    }

    pub fn add_code_hook(
        &mut self,
        begin: u64,
        end: u64,
        callback: impl FnMut(&mut Engine<D>, u64, u32) -> Result<()> + 'static,
    ) -> HookId {
        let boxed: CodeCallback<D> = Box::new(callback);
        let (id, hook) = self.hooks.create(begin, end, boxed);
        self.hooks.code.push(hook);
        self.pending |= LEAVE_BLOCK;
        id
    }

    pub fn add_block_hook(
        &mut self,
        begin: u64,
        end: u64,
        callback: impl FnMut(&mut Engine<D>, u64, u32) -> Result<()> + 'static,
    ) -> HookId {
        let boxed: CodeCallback<D> = Box::new(callback);
        let (id, hook) = self.hooks.create(begin, end, boxed);
        self.hooks.block.push(hook);
        self.block_hook_epoch += 1;
        id
    }

    pub fn add_mem_hook(
        &mut self,
        kind: MemoryHook,
        begin: u64,
        end: u64,
        mut callback: impl FnMut(&mut Engine<D>, Access, u64, usize, i64) -> Result<bool> + 'static,
    ) -> HookId {
        let boxed: MemoryCallback<D> = match kind {
            MemoryHook::WriteMin(smallest) => {
                Box::new(move |engine, access, address, size, value| {
                    if size < smallest {
                        return Ok(true);
                    }
                    callback(engine, access, address, size, value)
                })
            }
            _ => Box::new(callback),
        };
        let (id, mut hook) = self.hooks.create(begin, end, boxed);
        match kind {
            MemoryHook::Read => self.hooks.read.push(hook),
            MemoryHook::Write => self.hooks.write.push(hook),
            MemoryHook::WriteMin(smallest) => {
                hook.smallest = smallest;
                self.hooks.write.push(hook);
            }
            MemoryHook::Invalid => self.hooks.invalid.push(hook),
        }
        self.sync_watches();
        id
    }

    pub fn add_interrupt_hook(
        &mut self,
        callback: impl FnMut(&mut Engine<D>, u32) -> Result<bool> + 'static,
    ) -> HookId {
        let boxed: InterruptCallback<D> = Box::new(callback);
        let (id, hook) = self.hooks.create(1, 0, boxed);
        self.hooks.interrupt.push(hook);
        id
    }

    pub fn add_instruction_hook(
        &mut self,
        kind: InstructionHook,
        callback: impl FnMut(&mut Engine<D>) -> Result<bool> + 'static,
    ) -> HookId {
        let boxed: InstructionCallback<D> = Box::new(callback);
        let (id, hook) = self.hooks.create(1, 0, boxed);
        self.hooks.instruction[kind as usize].push(hook);
        id
    }

    pub fn add_unsupported_hook(
        &mut self,
        callback: impl FnMut(&mut Engine<D>, u64, u32) -> Result<bool> + 'static,
    ) -> HookId {
        let boxed: UnsupportedCallback<D> = Box::new(callback);
        let (id, hook) = self.hooks.create(1, 0, boxed);
        self.hooks.unsupported.push(hook);
        id
    }

    pub fn remove_hook(&mut self, id: HookId) -> Result<()> {
        if !self.hooks.remove(id) {
            return Err(Error::InvalidArgument);
        }
        self.sync_watches();
        self.block_hook_epoch += 1;
        Ok(())
    }

    #[inline]
    pub(super) fn dispatch<F>(
        &mut self,
        select: HookList<D, F>,
        slot: usize,
        address: Option<u64>,
        mut call: impl FnMut(&mut Engine<D>, &mut F) -> Result<()>,
    ) -> Result<()> {
        let mut index = 0;
        loop {
            let Some(hook) = select(&mut self.hooks, slot).get_mut(index) else {
                return Ok(());
            };
            index += 1;
            if address.is_some_and(|address| !hook.covers(address)) {
                continue;
            }
            let Some(mut callback) = hook.callback.take() else {
                continue;
            };
            let id = hook.id;
            let outcome = call(self, &mut callback);
            let hooks = select(&mut self.hooks, slot);
            match hooks.iter().position(|hook| hook.id == id) {
                Some(position) => {
                    hooks[position].callback = Some(callback);
                    index = position + 1;
                }
                None => index = index.saturating_sub(1),
            }
            outcome?;
        }
    }

    pub(crate) fn instruction_hook(&mut self, kind: InstructionHook) -> Result<bool, Trap> {
        let mut handled = false;
        let outcome = self.dispatch(
            instruction_hooks,
            kind as usize,
            None,
            |engine, callback| {
                handled |= callback(engine)?;
                Ok(())
            },
        );
        self.trapped(outcome)?;
        Ok(handled)
    }

    pub(crate) fn unsupported_hook(&mut self, address: u64, size: u32) -> Result<bool, Trap> {
        let mut handled = false;
        let outcome = self.dispatch(unsupported_hooks, 0, None, |engine, callback| {
            handled |= callback(engine, address, size)?;
            Ok(())
        });
        self.trapped(outcome)?;
        Ok(handled)
    }
}
