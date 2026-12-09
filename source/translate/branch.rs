use iced_x86::{Code, Instruction, MemoryOperand, OpKind, Register};

use crate::translate::block::{mask, ordinal, spare_pair, BlockTranslator, RESERVED};
use crate::translate::emit::{
    Emitted, Unencodable, EVICTED, EVICTED_VALUE, GUEST_STACK, STACK, TARGET,
};
use crate::translate::lookup::{guest_location, Location};
use crate::translate::LOAD_PLANE;

impl BlockTranslator<'_> {
    fn target_from_register(&mut self, register: Register) -> Emitted {
        match ordinal(register) {
            Some(STACK) => self.emitter.store(self.emitter.state(TARGET), GUEST_STACK),
            Some(EVICTED) => {
                let holder = Register::RAX;
                self.emitter.save(holder)?;
                self.emitter
                    .load(holder, self.emitter.state(EVICTED_VALUE))?;
                self.emitter.store(self.emitter.state(TARGET), holder)?;
                self.emitter.recover(holder)
            }
            _ => self.emitter.store(self.emitter.state(TARGET), register),
        }
    }

    fn target_from_memory(&mut self, location: Location, excluded: u16, index: u32) -> Emitted {
        let (first, second) = spare_pair(excluded | RESERVED)?;
        self.locate(location, 8, LOAD_PLANE, true, (first, second), index)?;
        self.emitter.load(second, MemoryOperand::with_base(first))?;
        self.emitter.store(self.emitter.state(TARGET), second)?;
        self.recover(first, second)?;
        self.emitter.unpark_flags()
    }

    fn computed_target(&mut self, instruction: &Instruction, index: u32) -> Emitted {
        match instruction.op0_kind() {
            OpKind::Register => self.target_from_register(instruction.op0_register()),
            OpKind::Memory => {
                let excluded = mask(instruction.memory_base()) | mask(instruction.memory_index());
                self.target_from_memory(guest_location(instruction)?, excluded, index)
            }
            _ => Err(Unencodable),
        }
    }

    pub(super) fn terminator(&mut self, instruction: &Instruction, index: u32) -> Emitted<bool> {
        match instruction.code() {
            Code::Jmp_rel8_64 | Code::Jmp_rel32_64 => {
                self.exit_to(instruction.near_branch_target())
            }
            Code::Call_rel32_64 => {
                self.push_value(None, instruction.next_ip(), true, index)?;
                self.exit_to(instruction.near_branch_target());
            }
            Code::Jmp_rm64 => {
                self.computed_target(instruction, index)?;
                self.emitter.jump_to(self.thunks.computed);
            }
            Code::Call_rm64 => {
                self.computed_target(instruction, index)?;
                self.push_value(None, instruction.next_ip(), true, index)?;
                self.emitter.jump_to(self.thunks.computed);
            }
            Code::Retnq | Code::Retnq_imm16 => {
                let extra = if instruction.code() == Code::Retnq {
                    0
                } else {
                    i64::from(instruction.immediate16())
                };
                self.target_from_memory(Location::Stack(0), 0, index)?;
                self.move_stack(8 + extra)?;
                self.emitter.jump_to(self.thunks.computed);
            }
            _ if instruction.is_jcc_short_or_near()
                && instruction.op0_kind() == OpKind::NearBranch64 =>
            {
                let condition = instruction.condition_code() as u8 - 1;
                let patch = self.emitter.patchable_jump_if(condition);
                self.exits.push((instruction.near_branch_target(), patch));
                self.exit_to(instruction.next_ip());
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
