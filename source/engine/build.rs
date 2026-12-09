use iced_x86::{Decoder, DecoderError, DecoderOptions, Instruction};

use crate::assign::flag_state::FlagState;
use crate::assign::{fall_through, operation, Flow};
use crate::engine::block::{Block, Cause, Op, Translation};
use crate::engine::hook::Access;
use crate::engine::Engine;
use crate::error::Error;
use crate::memory::region::Permission;
use crate::memory::{Fault, FaultKind, PAGE_SIZE};

const MAX_INSTRUCTION: usize = 15;
const MAX_BLOCK_OPS: usize = 512;
const MAX_BLOCK_BYTES: u64 = PAGE_SIZE - 32;

impl<D> Engine<D> {
    fn fetch(&self, address: u64, bytes: &mut [u8; MAX_INSTRUCTION]) -> Result<usize, Fault> {
        self.memory.check(address, 1, Permission::EXEC)?;
        let room = (PAGE_SIZE - address % PAGE_SIZE) as usize;
        let mut available = room.min(MAX_INSTRUCTION);
        if available < MAX_INSTRUCTION {
            let next = address.wrapping_add(room as u64);
            if self.memory.check(next, 1, Permission::EXEC).is_ok() {
                available = MAX_INSTRUCTION;
            }
        }
        self.memory.copy_out(address, &mut bytes[..available]);
        Ok(available)
    }

    fn fetch_fault(&mut self, fault: Fault) -> Result<(), Cause> {
        let (access, error) = match fault.kind {
            FaultKind::Unmapped => (Access::FetchUnmapped, Error::FetchUnmapped(fault.address)),
            FaultKind::Protected => (Access::FetchProtected, Error::FetchProtected(fault.address)),
        };
        let handled = self
            .invalid_access(access, fault.address, 1, 0)
            .map_err(Cause::Error)?;
        if handled {
            Ok(())
        } else {
            Err(Cause::Error(error))
        }
    }

    pub(super) fn build(&mut self, start: u64) -> Result<Block<D>, Cause> {
        let bits = self.cpu.bits;
        let mut block = Block {
            start,
            end: start,
            bits,
            exit: self.is_exit(start),
            ops: Box::new([]),
            pages: Vec::new(),
            generation: std::cell::Cell::new(self.memory.generation),
            hook_epoch: std::cell::Cell::new(0),
            hooked: std::cell::Cell::new(false),
            id: std::cell::Cell::new(0),
            valid: std::cell::Cell::new(true),
            links: std::cell::RefCell::new([None, None]),
            replaced: std::cell::Cell::new(false),
            translation: std::cell::Cell::new(Translation::Untried),
            heat: std::cell::Cell::new(0),
        };
        if block.exit {
            return Ok(block);
        }
        let mut ops: Vec<Op<D>> = Vec::new();
        let mut address = start;
        let mut retried = false;
        let mut flag_state = FlagState::Unknown;
        let mut instruction = Instruction::default();
        let mut bytes = [0u8; MAX_INSTRUCTION];
        let terminated = loop {
            if ops.len() >= MAX_BLOCK_OPS || (address != start && self.is_exit(address)) {
                break false;
            }
            let available = match self.fetch(address, &mut bytes) {
                Ok(available) => available,
                Err(_) if !ops.is_empty() => break false,
                Err(fault) => {
                    if retried {
                        return Err(Cause::Error(Error::FetchProtected(fault.address)));
                    }
                    self.fetch_fault(fault)?;
                    retried = true;
                    continue;
                }
            };
            let mut decoder =
                Decoder::with_ip(bits, &bytes[..available], address, DecoderOptions::NONE);
            decoder.decode_out(&mut instruction);
            let truncated =
                decoder.last_error() == DecoderError::NoMoreBytes && available < MAX_INSTRUCTION;
            if truncated {
                if !ops.is_empty() {
                    break false;
                }
                let beyond = address.wrapping_add(available as u64);
                let kind = match self.memory.check(beyond, 1, Permission::EXEC) {
                    Err(fault) => fault.kind,
                    Ok(()) => FaultKind::Protected,
                };
                self.fetch_fault(Fault {
                    kind,
                    address: beyond,
                })?;
                if retried {
                    return Err(Cause::Error(Error::FetchProtected(beyond)));
                }
                retried = true;
                continue;
            }
            let end = instruction.next_ip();
            for page in address / PAGE_SIZE..=(end - 1) / PAGE_SIZE {
                if block.pages.iter().all(|(known, _)| *known != page) {
                    let frame = self
                        .memory
                        .code_frame(page * PAGE_SIZE)
                        .ok_or(Cause::Error(Error::FetchUnmapped(page * PAGE_SIZE)))?;
                    block.pages.push((page, frame));
                }
            }
            if self.instrumented {
                flag_state = FlagState::Unknown;
            }
            let (op, flow) = operation(&instruction, bits, &mut flag_state);
            ops.push(op);
            address = end;
            match flow {
                Flow::Next if end - start >= MAX_BLOCK_BYTES => break false,
                Flow::Next => {}
                Flow::End => break false,
                Flow::Jump => break true,
            }
        };
        if !terminated {
            ops.push(fall_through(address));
        }
        block.end = address;
        block.ops = ops.into_boxed_slice();
        Ok(block)
    }
}
