use iced_x86::{Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, Register};

use crate::engine::block::Block;
use crate::memory::Memory;
use crate::translate::emit::{
    full_register, Emitted, Emitter, Unencodable, EVICTED, ORIGIN, REASON, STACK,
};
use crate::translate::exits::Exit;
use crate::translate::lookup::Miss;
use crate::translate::semantics::flags_needed;
use crate::translate::thunks::Thunks;
use crate::translate::DIRECT;

pub(super) const RESERVED: u16 = 1 << STACK | 1 << EVICTED;
pub(super) const REGISTERS: usize = 16;
pub(super) const LEGACY_REGISTERS: usize = 8;

pub(super) struct BlockTranslator<'a> {
    pub(super) emitter: Emitter,
    pub(super) factory: InstructionInfoFactory,
    pub(super) thunks: &'a Thunks,
    pub(super) block: u32,
    pub(super) misses: Vec<Miss>,
    pub(super) open: usize,
    pub(super) exits: Vec<(u64, usize)>,
}

pub(super) fn ordinal(register: Register) -> Option<usize> {
    register.is_gpr().then(|| register.full_register().number())
}

pub(super) fn mask(register: Register) -> u16 {
    ordinal(register).map_or(0, |slot| 1 << slot)
}

fn sized(like: Register, slot: usize) -> Register {
    let slot = slot as u32;
    match like.size() {
        8 => Register::RAX + slot,
        4 => Register::EAX + slot,
        2 => Register::AX + slot,
        _ if slot < 4 => Register::AL + slot,
        _ => Register::SPL + (slot - 4),
    }
}

pub(super) fn spare_below(excluded: u16, limit: usize) -> Emitted<Register> {
    (0..limit)
        .rev()
        .find(|slot| excluded & (1 << slot) == 0)
        .map(full_register)
        .ok_or(Unencodable)
}

pub(super) fn spare(excluded: u16) -> Emitted<Register> {
    spare_below(excluded, REGISTERS)
}

pub(super) fn spare_pair(excluded: u16) -> Emitted<(Register, Register)> {
    let first = spare(excluded)?;
    Ok((first, spare(excluded | mask(first))?))
}

fn copyable(mnemonic: Mnemonic) -> bool {
    use Mnemonic as M;
    matches!(
        mnemonic,
        M::Mov
            | M::Movzx
            | M::Movsx
            | M::Movsxd
            | M::Lea
            | M::Add
            | M::Adc
            | M::Sub
            | M::Sbb
            | M::And
            | M::Or
            | M::Xor
            | M::Cmp
            | M::Test
            | M::Not
            | M::Neg
            | M::Inc
            | M::Dec
            | M::Shl
            | M::Sal
            | M::Shr
            | M::Sar
            | M::Rol
            | M::Ror
            | M::Rcl
            | M::Rcr
            | M::Shld
            | M::Shrd
            | M::Bswap
            | M::Xchg
            | M::Xadd
            | M::Cmpxchg
            | M::Bt
            | M::Bts
            | M::Btr
            | M::Btc
            | M::Bsf
            | M::Bsr
            | M::Imul
            | M::Mul
            | M::Cbw
            | M::Cwde
            | M::Cdqe
            | M::Cwd
            | M::Cdq
            | M::Cqo
            | M::Clc
            | M::Stc
            | M::Cmc
            | M::Cld
            | M::Std
            | M::Lahf
            | M::Sahf
            | M::Nop
            | M::Seto
            | M::Setno
            | M::Setb
            | M::Setae
            | M::Sete
            | M::Setne
            | M::Setbe
            | M::Seta
            | M::Sets
            | M::Setns
            | M::Setp
            | M::Setnp
            | M::Setl
            | M::Setge
            | M::Setle
            | M::Setg
            | M::Cmovo
            | M::Cmovno
            | M::Cmovb
            | M::Cmovae
            | M::Cmove
            | M::Cmovne
            | M::Cmovbe
            | M::Cmova
            | M::Cmovs
            | M::Cmovns
            | M::Cmovp
            | M::Cmovnp
            | M::Cmovl
            | M::Cmovge
            | M::Cmovle
            | M::Cmovg
    )
}

impl BlockTranslator<'_> {
    pub(super) fn host_register(
        &self,
        register: Register,
        holder: Option<Register>,
    ) -> Emitted<Register> {
        match ordinal(register) {
            Some(STACK) => Ok(sized(register, EVICTED)),
            Some(EVICTED) => holder
                .map(|holder| sized(register, holder.number()))
                .ok_or(Unencodable),
            _ => Ok(register),
        }
    }

    pub(super) fn recover(&mut self, first: Register, second: Register) -> Emitted {
        self.emitter.recover(second)?;
        self.emitter.recover(first)
    }

    pub(super) fn exit_to(&mut self, target: u64) {
        let patch = self.emitter.patchable_jump();
        self.exits.push((target, patch));
    }

    fn interpret(&mut self, index: u32) -> Emitted {
        self.emitter.set_state(ORIGIN, self.block)?;
        self.emitter.set_state(ORIGIN + 4, index)?;
        self.emitter.call(self.thunks.interpret);
        Ok(())
    }

    fn instruction(
        &mut self,
        instruction: &Instruction,
        bytes: &[u8],
        parked: bool,
        index: u32,
    ) -> Emitted {
        match instruction.mnemonic() {
            Mnemonic::Push => self.push(instruction, parked, index),
            Mnemonic::Pop => self.pop(instruction, parked, index),
            Mnemonic::Pushfq => self.push_flags(index),
            mnemonic if copyable(mnemonic) => self.remap(instruction, bytes, parked, index),
            _ => Err(Unencodable),
        }
    }

    fn finish(&mut self, exits: &mut Vec<Exit>, base: u64) -> Emitted {
        self.finish_misses()?;
        for (target, patch) in std::mem::take(&mut self.exits) {
            let stub = self.emitter.position();
            self.emitter.bind(patch, stub);
            self.emitter.set_state(REASON, DIRECT)?;
            self.emitter.set_state(ORIGIN, exits.len() as u32)?;
            self.emitter.jump_to(self.thunks.leave);
            exits.push(Exit {
                target,
                patch: base + patch as u64,
                stub,
                joined: false,
            });
        }
        Ok(())
    }
}

pub(super) fn translate<D>(
    thunks: &Thunks,
    exits: &mut Vec<Exit>,
    base: u64,
    state: u64,
    memory: &Memory,
    block: &Block<D>,
) -> Option<Vec<u8>> {
    let mut translator = BlockTranslator {
        emitter: Emitter::new(base, state),
        factory: InstructionInfoFactory::new(),
        thunks,
        block: block.id.get(),
        misses: Vec::new(),
        open: 0,
        exits: Vec::new(),
    };
    let mut code = Vec::with_capacity(block.ops.len());
    let mut instructions = Vec::with_capacity(block.ops.len());
    for op in block.ops.iter() {
        let length = (op.next - op.ip) as usize;
        let mut bytes = [0u8; 15];
        memory.copy_out(op.ip, &mut bytes[..length]);
        let decoded = (length != 0)
            .then(|| Decoder::with_ip(64, &bytes[..length], op.ip, DecoderOptions::NONE).decode());
        instructions.push(decoded.filter(|instruction| instruction.len() == length));
        code.push(bytes);
    }
    let parked = flags_needed(&instructions);
    let last = block.ops.len() - 1;
    for (index, op) in block.ops.iter().enumerate() {
        let position = index as u32;
        if op.next == op.ip {
            translator.exit_to(op.ip);
            continue;
        }
        let length = (op.next - op.ip) as usize;
        let mark = (
            translator.emitter.bytes.len(),
            translator.misses.len(),
            translator.exits.len(),
        );
        let outcome = match &instructions[index] {
            Some(instruction) if index == last => translator.terminator(instruction, position),
            Some(instruction) => translator
                .instruction(instruction, &code[index][..length], parked[index], position)
                .map(|()| true),
            None => Ok(false),
        };
        if !matches!(outcome, Ok(true)) {
            translator.emitter.bytes.truncate(mark.0);
            translator.misses.truncate(mark.1);
            translator.exits.truncate(mark.2);
            translator.interpret(position).ok()?;
        }
        translator.close_misses();
    }
    let known = exits.len();
    if translator.finish(exits, base).is_err() {
        exits.truncate(known);
        return None;
    }
    Some(translator.emitter.bytes)
}
