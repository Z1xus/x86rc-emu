use iced_x86::{Code, Instruction, Mnemonic, OpAccess, OpKind, Register};

use crate::translate::block::{
    mask, ordinal, spare, spare_below, BlockTranslator, LEGACY_REGISTERS, REGISTERS, RESERVED,
};
use crate::translate::emit::{Emitted, Unencodable, EVICTED, EVICTED_VALUE};
use crate::translate::lookup::{guest_location, store_plane, Location};
use crate::translate::semantics::{absolute_form, high_byte, writes};
use crate::translate::LOAD_PLANE;

impl BlockTranslator<'_> {
    pub(super) fn remap(
        &mut self,
        instruction: &Instruction,
        bytes: &[u8],
        parked: bool,
        index: u32,
    ) -> Emitted {
        if instruction.mnemonic() == Mnemonic::Nop {
            return Ok(());
        }
        if absolute_form(instruction.code()) {
            return Err(Unencodable);
        }
        let info = self.factory.info(instruction).clone();
        let mut used = 0u16;
        let mut high = false;
        for register in info.used_registers() {
            used |= mask(register.register());
            high |= high_byte(register.register());
        }
        let mut memory = None;
        let mut operands = 0u16;
        for operand in 0..instruction.op_count() {
            match instruction.op_kind(operand) {
                OpKind::Register => {
                    let register = instruction.op_register(operand);
                    if !register.is_gpr() {
                        return Err(Unencodable);
                    }
                    operands |= mask(register);
                }
                OpKind::Memory if memory.is_none() => memory = Some(operand),
                OpKind::Immediate8
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64 => {}
                _ => return Err(Unencodable),
            }
        }
        if memory.is_none() && used & RESERVED == 0 {
            if instruction.has_lock_prefix() {
                return Err(Unencodable);
            }
            self.emitter.append(bytes);
            return Ok(());
        }
        let addressing = match memory {
            Some(_) => mask(instruction.memory_base()) | mask(instruction.memory_index()),
            None => 0,
        };
        let implicit = used & RESERVED & !(operands | addressing);
        if implicit != 0 || (high && operands & RESERVED != 0) {
            return Err(Unencodable);
        }
        let address_only = instruction.mnemonic() == Mnemonic::Lea;
        let size = instruction.memory_size().size() as u32;
        let plane = match memory.filter(|_| !address_only) {
            None => None,
            Some(operand) => Some(match info.op_access(operand) {
                OpAccess::Read | OpAccess::CondRead => (LOAD_PLANE, false),
                OpAccess::Write => (store_plane(size), false),
                OpAccess::ReadWrite | OpAccess::ReadCondWrite => (store_plane(size), true),
                _ => return Err(Unencodable),
            }),
        };
        let updates = plane.is_some_and(|(_, updates)| updates);
        if instruction.has_lock_prefix() && !updates {
            return Err(Unencodable);
        }
        let bit_string = matches!(
            instruction.mnemonic(),
            Mnemonic::Bt | Mnemonic::Bts | Mnemonic::Btr | Mnemonic::Btc
        ) && instruction.op1_kind() == OpKind::Register;
        if plane.is_some() && (bit_string || !matches!(size, 1 | 2 | 4 | 8)) {
            return Err(Unencodable);
        }

        let mut excluded = used | RESERVED;
        let mut wrote_evicted = false;
        let mut register_evicted = false;
        for operand in 0..instruction.op_count() {
            let evicted = instruction.op_kind(operand) == OpKind::Register
                && ordinal(instruction.op_register(operand)) == Some(EVICTED);
            register_evicted |= evicted;
            wrote_evicted |= evicted && writes(info.op_access(operand));
        }
        let address_evicted = address_only && addressing & (1 << EVICTED) != 0;
        let holder = if register_evicted || address_evicted {
            let holder = spare(excluded)?;
            excluded |= mask(holder);
            Some(holder)
        } else {
            None
        };

        let mut host = *instruction;
        for operand in 0..instruction.op_count() {
            if instruction.op_kind(operand) == OpKind::Register {
                let register = self.host_register(instruction.op_register(operand), holder)?;
                host.set_op_register(operand, register);
            }
        }
        let pointer = match plane {
            Some((plane, _)) => {
                let limit = if high { LEGACY_REGISTERS } else { REGISTERS };
                let first = spare_below(excluded, limit)?;
                let second = spare(excluded | mask(first))?;
                self.locate(
                    guest_location(instruction)?,
                    size,
                    plane,
                    parked,
                    (first, second),
                    index,
                )?;
                self.emitter.recover(second)?;
                if parked {
                    self.emitter.unpark_flags()?;
                }
                host.set_memory_base(first);
                host.set_memory_index(Register::None);
                host.set_memory_index_scale(1);
                host.set_memory_displacement64(0);
                host.set_memory_displ_size(0);
                host.set_segment_prefix(Register::None);
                Some(first)
            }
            None => None,
        };
        if address_only {
            host = self.address_form(instruction, host, holder)?;
        }
        if let Some(holder) = holder {
            self.emitter.save(holder)?;
            self.emitter
                .load(holder, self.emitter.state(EVICTED_VALUE))?;
        }
        self.emitter.encode(&host)?;
        if let Some(holder) = holder {
            if wrote_evicted {
                self.emitter
                    .store(self.emitter.state(EVICTED_VALUE), holder)?;
            }
            self.emitter.recover(holder)?;
        }
        if let Some(first) = pointer {
            self.emitter.recover(first)?;
        }
        Ok(())
    }

    fn address_form(
        &self,
        instruction: &Instruction,
        mut host: Instruction,
        holder: Option<Register>,
    ) -> Emitted<Instruction> {
        let Location::Guest { base, index, .. } = guest_location(instruction)? else {
            return Err(Unencodable);
        };
        if base != Register::RIP {
            host.set_memory_base(self.host_register(base, holder)?);
            host.set_memory_index(self.host_register(index, holder)?);
            return Ok(host);
        }
        let target = host.op0_register();
        let address = instruction.memory_displacement64();
        match target.size() {
            8 => Instruction::with2(Code::Mov_r64_imm64, target, address),
            4 => Instruction::with2(Code::Mov_r32_imm32, target, address as u32),
            _ => return Err(Unencodable),
        }
        .map_err(|_| Unencodable)
    }
}
