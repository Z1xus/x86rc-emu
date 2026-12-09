use iced_x86::{Code, Instruction, MemoryOperand, Register};

use crate::translate::block::{mask, ordinal, spare_pair, BlockTranslator, RESERVED};
use crate::translate::emit::{
    at, Emitted, Unencodable, EVICTED, EVICTED_VALUE, GUEST_STACK, PUSHED_FLAGS, STACK,
    SYSTEM_FLAGS,
};
use crate::translate::lookup::Location;
use crate::translate::{LOAD_PLANE, STORE_PLANE};

const PUSHED_MASK: i32 = 0xCD5;

impl BlockTranslator<'_> {
    pub(super) fn move_stack(&mut self, bytes: i64) -> Emitted {
        self.emitter.effective(GUEST_STACK, at(GUEST_STACK, bytes))
    }

    pub(super) fn push_value(
        &mut self,
        value: Option<Register>,
        constant: u64,
        parked: bool,
        index: u32,
    ) -> Emitted {
        let (first, second) = spare_pair(value.map_or(0, mask) | RESERVED)?;
        self.locate(
            Location::Stack(-8),
            8,
            STORE_PLANE,
            parked,
            (first, second),
            index,
        )?;
        let slot = MemoryOperand::with_base(first);
        match value.map(|register| (register, ordinal(register))) {
            Some((_, Some(STACK))) => self.emitter.store(slot, GUEST_STACK)?,
            Some((_, Some(EVICTED))) => {
                self.emitter
                    .load(second, self.emitter.state(EVICTED_VALUE))?;
                self.emitter.store(slot, second)?;
            }
            Some((register, _)) => self.emitter.store(slot, register)?,
            None => {
                self.emitter.immediate(second, constant)?;
                self.emitter.store(slot, second)?;
            }
        }
        self.recover(first, second)?;
        if parked {
            self.emitter.unpark_flags()?;
        }
        self.move_stack(-8)
    }

    pub(super) fn push(&mut self, instruction: &Instruction, parked: bool, index: u32) -> Emitted {
        match instruction.code() {
            Code::Push_r64 => self.push_value(Some(instruction.op0_register()), 0, parked, index),
            Code::Pushq_imm8 | Code::Pushq_imm32 => {
                self.push_value(None, instruction.immediate(0), parked, index)
            }
            _ => Err(Unencodable),
        }
    }

    pub(super) fn pop(&mut self, instruction: &Instruction, parked: bool, index: u32) -> Emitted {
        let target = instruction.op0_register();
        if instruction.code() != Code::Pop_r64 || ordinal(target) == Some(STACK) {
            return Err(Unencodable);
        }
        let (first, second) = spare_pair(mask(target) | RESERVED)?;
        self.locate(
            Location::Stack(0),
            8,
            LOAD_PLANE,
            parked,
            (first, second),
            index,
        )?;
        let slot = MemoryOperand::with_base(first);
        if ordinal(target) == Some(EVICTED) {
            self.emitter.load(second, slot)?;
            self.emitter
                .store(self.emitter.state(EVICTED_VALUE), second)?;
        } else {
            self.emitter.load(target, slot)?;
        }
        self.recover(first, second)?;
        if parked {
            self.emitter.unpark_flags()?;
        }
        self.move_stack(8)
    }

    pub(super) fn push_flags(&mut self, index: u32) -> Emitted {
        let (first, second) = spare_pair(RESERVED)?;
        self.emitter.plain(Code::Pushfq)?;
        self.emitter
            .on_memory(Code::Pop_rm64, self.emitter.state(PUSHED_FLAGS))?;
        self.locate(
            Location::Stack(-8),
            8,
            STORE_PLANE,
            true,
            (first, second),
            index,
        )?;
        self.emitter
            .load(second, self.emitter.state(PUSHED_FLAGS))?;
        self.emitter
            .with_immediate(Code::And_rm64_imm32, second, PUSHED_MASK)?;
        self.emitter
            .with_memory(Code::Or_r64_rm64, second, self.emitter.state(SYSTEM_FLAGS))?;
        self.emitter
            .store(MemoryOperand::with_base(first), second)?;
        self.recover(first, second)?;
        self.emitter.unpark_flags()?;
        self.move_stack(-8)
    }
}
