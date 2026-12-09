use crate::arch::cpu::{HIGH_BYTE, RAX, RBX, RCX, RDX};
use crate::arch::flags::{LazyFlags, ALWAYS_SET, INTERRUPT, OVERFLOW};
use crate::engine::block::{Cause, Op};
use crate::engine::hook::InstructionHook;
use crate::engine::{Engine, HALT, REDIRECT, STOP};
use crate::error::{Error, Opcode};
use crate::interpret::operand::{Outcome, Width, W32, W8};

pub(crate) const FLAG_CLEAR_CARRY: u8 = 0;
pub(crate) const FLAG_SET_CARRY: u8 = 1;
pub(crate) const FLAG_COMPLEMENT_CARRY: u8 = 2;
pub(crate) const FLAG_CLEAR_DIRECTION: u8 = 3;
pub(crate) const FLAG_SET_DIRECTION: u8 = 4;
pub(crate) const FLAG_CLEAR_INTERRUPT: u8 = 5;
pub(crate) const FLAG_SET_INTERRUPT: u8 = 6;

const STATUS_FLAGS: u64 = 0xD5;
const TIMESTAMP_STEP: u64 = 1000;
const OVERFLOW_TRAP: u8 = 4;

pub(crate) fn nothing<D>(_: &mut Engine<D>, _: &Op<D>) -> Outcome {
    Ok(())
}

pub(crate) fn invalid<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    Err(engine.raise(Cause::Error(Error::InvalidInstruction(op.ip))))
}

pub(crate) fn unsupported<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    if engine.unsupported_hook(op.ip, (op.next - op.ip) as u32)? {
        if engine.pending & REDIRECT == 0 {
            engine.cpu.rip = op.next;
        }
        return Ok(());
    }
    Err(engine.raise(Cause::Error(Error::Unsupported {
        address: op.ip,
        opcode: Opcode(op.code),
    })))
}

pub(crate) fn change_flag<D, const KIND: u8>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let cpu = &mut engine.cpu;
    match KIND {
        FLAG_CLEAR_DIRECTION => cpu.direction = false,
        FLAG_SET_DIRECTION => cpu.direction = true,
        FLAG_CLEAR_INTERRUPT => cpu.system_flags &= !INTERRUPT,
        FLAG_SET_INTERRUPT => cpu.system_flags |= INTERRUPT,
        FLAG_CLEAR_CARRY => cpu.flags.patch_carry(false),
        FLAG_SET_CARRY => cpu.flags.patch_carry(true),
        _ => {
            let carry = cpu.flags.carry();
            cpu.flags.patch_carry(!carry);
        }
    }
    Ok(())
}

pub(crate) fn load_status<D>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let flags = engine.cpu.flags.all() | ALWAYS_SET;
    W8::set_register(&mut engine.cpu, HIGH_BYTE, flags);
    Ok(())
}

pub(crate) fn store_status<D>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let cpu = &mut engine.cpu;
    let status = W8::register(cpu, HIGH_BYTE) & STATUS_FLAGS;
    let kept = cpu.flags.all() & OVERFLOW;
    cpu.flags = LazyFlags::from_eflags(kept | status);
    Ok(())
}

pub(crate) fn cpuid<D>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    if engine.instruction_hook(InstructionHook::Cpuid)? {
        return Ok(());
    }
    let leaf = W32::register(&engine.cpu, RAX) as u32;
    let subleaf = W32::register(&engine.cpu, RCX) as u32;
    let values = engine.cpuid(leaf, subleaf);
    for (slot, value) in [RAX, RBX, RCX, RDX].into_iter().zip(values) {
        W32::set_register(&mut engine.cpu, slot, u64::from(value));
    }
    Ok(())
}

pub(crate) fn timestamp<D, const WITH_PROCESSOR: bool>(
    engine: &mut Engine<D>,
    _: &Op<D>,
) -> Outcome {
    let kind = if WITH_PROCESSOR {
        InstructionHook::Rdtscp
    } else {
        InstructionHook::Rdtsc
    };
    if engine.instruction_hook(kind)? {
        return Ok(());
    }
    let cpu = &mut engine.cpu;
    cpu.timestamp += TIMESTAMP_STEP;
    W32::set_register(cpu, RAX, cpu.timestamp & W32::MASK);
    W32::set_register(cpu, RDX, cpu.timestamp >> 32);
    if WITH_PROCESSOR {
        W32::set_register(cpu, RCX, 0);
    }
    Ok(())
}

pub(crate) fn system_call<D, const FAST: bool>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let kind = if FAST {
        InstructionHook::Sysenter
    } else {
        InstructionHook::Syscall
    };
    engine.instruction_hook(kind)?;
    if engine.pending & REDIRECT == 0 {
        engine.cpu.rip = op.next;
    }
    Ok(())
}

pub(crate) fn interrupt<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = op.next;
    Err(engine.interrupt(op.immediate as u8))
}

pub(crate) fn interrupt_on_overflow<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = op.next;
    if engine.cpu.flags.condition(0) {
        return Err(engine.interrupt(OVERFLOW_TRAP));
    }
    Ok(())
}

pub(crate) fn halt<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = op.next;
    engine.pending |= STOP | HALT;
    Ok(())
}
