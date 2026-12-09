use std::hint::black_box;
use std::rc::Rc;
use std::time::Instant;

use crate::arch::flags::TRAP;
use crate::engine::block::{Block, Cause, Trap};
use crate::engine::hook::{block_hooks, code_hooks, interrupt_hooks};
use crate::engine::{Engine, StopReason, HALT, REDIRECT, STOP};
use crate::error::{Error, Result};

const DEADLINE_INTERVAL: u32 = 256;

// Without this the block pointers live in registers, and the panic cleanup
// path makes the compiler copy them to the stack before every handler call.
// Forcing them onto the stack once per block keeps the instruction loop free
// of those copies. Check the generated loop before removing it.
#[inline(always)]
fn keep_in_memory<T>(value: &T) {
    black_box(value);
}

impl<D> Engine<D> {
    pub(super) fn run(
        &mut self,
        deadline: Option<Instant>,
        limit: Option<usize>,
    ) -> Result<StopReason> {
        let counted = limit.is_some();
        let bound = limit.unwrap_or(usize::MAX);
        let mut executed = 0usize;
        let mut rounds = 0u32;
        let mut previous: Option<Rc<Block<D>>> = None;
        loop {
            if executed == bound {
                return Ok(StopReason::Limit);
            }
            if self.pending & STOP != 0 {
                return Ok(if self.pending & HALT != 0 {
                    StopReason::Halted
                } else {
                    StopReason::Requested
                });
            }
            self.pending = 0;
            rounds = rounds.wrapping_add(1);
            let overdue = rounds.is_multiple_of(DEADLINE_INTERVAL)
                && deadline.is_some_and(|deadline| Instant::now() >= deadline);
            if overdue || (deadline.is_some() && self.translator_expired()) {
                return Ok(StopReason::Timeout);
            }
            let address = self.cpu.rip;
            let mut block = match self.next_block(previous.as_deref(), address) {
                Ok(block) => block,
                Err(trap) => {
                    self.deliver(trap)?;
                    continue;
                }
            };
            if block.exit {
                return Ok(StopReason::Exit);
            }
            if !self.hooks.block.is_empty() && self.block_hooked(&block, address) {
                let size = (block.end - block.start) as u32;
                self.dispatch(block_hooks, 0, Some(address), |engine, callback| {
                    callback(engine, address, size)
                })?;
                if self.pending & (STOP | REDIRECT) != 0 {
                    continue;
                }
                if self.pending != 0 {
                    self.pending = 0;
                    block = match self.block(address) {
                        Ok(block) => block,
                        Err(trap) => {
                            self.deliver(trap)?;
                            continue;
                        }
                    };
                    if block.exit {
                        return Ok(StopReason::Exit);
                    }
                }
            }
            let stepping = self.cpu.system_flags & TRAP != 0;
            keep_in_memory(&block);
            keep_in_memory(&previous);
            let instrumented = stepping || counted || !self.hooks.code.is_empty();
            let translated = if instrumented {
                None
            } else {
                self.run_translated(&block)
            };
            let chained = translated.is_some();
            let outcome = match translated {
                Some(outcome) => outcome,
                None if instrumented => {
                    self.run_instrumented(&block, stepping, counted, bound, &mut executed)
                }
                None => self.run_block(&block),
            };
            previous = (!chained).then_some(block);
            if outcome.is_err() {
                let cause = self.cause.take().unwrap_or(Cause::Exit);
                self.deliver(cause)?;
            }
        }
    }

    #[inline(always)]
    fn run_block(&mut self, block: &Block<D>) -> Result<(), Trap> {
        let last = block.ops.len() - 1;
        for (index, op) in block.ops.iter().enumerate() {
            self.cpu.rip = op.ip;
            (op.run)(self, op)?;
            if self.pending != 0 {
                if self.pending & REDIRECT == 0 && index != last {
                    self.cpu.rip = op.next;
                }
                return Ok(());
            }
        }
        Ok(())
    }

    fn run_instrumented(
        &mut self,
        block: &Block<D>,
        stepping: bool,
        counted: bool,
        bound: usize,
        executed: &mut usize,
    ) -> Result<(), Trap> {
        let last = block.ops.len() - 1;
        for (index, op) in block.ops.iter().enumerate() {
            self.cpu.rip = op.ip;
            let real = op.next != op.ip;
            if real {
                if counted {
                    if *executed == bound {
                        self.pending |= STOP;
                        return Ok(());
                    }
                    *executed += 1;
                }
                if !self.hooks.code.is_empty() {
                    let (address, size) = (op.ip, (op.next - op.ip) as u32);
                    let outcome =
                        self.dispatch(code_hooks, 0, Some(address), |engine, callback| {
                            callback(engine, address, size)
                        });
                    self.trapped(outcome)?;
                    if self.pending != 0 {
                        return Ok(());
                    }
                }
            }
            (op.run)(self, op)?;
            let leaving = self.pending != 0 || (stepping && real);
            if leaving && self.pending & REDIRECT == 0 && index != last {
                self.cpu.rip = op.next;
            }
            if stepping && real {
                self.cpu.single_stepped();
                return Err(self.interrupt(1));
            }
            if leaving {
                return Ok(());
            }
        }
        Ok(())
    }

    #[cold]
    pub(crate) fn raise(&mut self, cause: Cause) -> Trap {
        self.cause = Some(cause);
        Trap
    }

    #[cold]
    pub(crate) fn interrupt(&mut self, vector: u8) -> Trap {
        self.raise(Cause::Interrupt(vector))
    }

    #[inline]
    pub(crate) fn trapped<T>(&mut self, outcome: Result<T>) -> Result<T, Trap> {
        outcome.map_err(|error| self.raise(Cause::Error(error)))
    }

    fn deliver(&mut self, cause: Cause) -> Result<()> {
        match cause {
            Cause::Error(error) => Err(error),
            Cause::Exit => Ok(()),
            Cause::Interrupt(vector) => {
                let mut handled = false;
                self.dispatch(interrupt_hooks, 0, None, |engine, callback| {
                    handled |= callback(engine, u32::from(vector))?;
                    Ok(())
                })?;
                if handled {
                    Ok(())
                } else {
                    Err(Error::Exception(vector))
                }
            }
        }
    }
}
