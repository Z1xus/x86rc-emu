use crate::arch::cpu::{RAX, RBP, RBX, RCX, RDI, RDX, RSI, RSP};
use crate::arch::flags::{ARITHMETIC, DIRECTION, INTERRUPT, TRAP};
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Source, Width, W16, W32};
use crate::interpret::stack::{peek, push, release, stack_address};

const NESTED_TASK: u64 = 0x4000;
const IO_PRIVILEGE: u64 = 0x3000;
const ALIGNMENT_CHECK: u64 = 0x4_0000;
const IDENTIFICATION: u64 = 0x20_0000;

pub(crate) fn transfer<D, W: Width, P: Place, S: Source>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let value = S::read::<D, W>(engine, op)?;
    let location = P::locate(engine, op);
    P::write::<D, W>(engine, op, location, value)
}

pub(crate) fn extend<D, To: Width, From: Width, S: Source, const SIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let value = S::read::<D, From>(engine, op)?;
    let extended = if SIGNED {
        From::signed(value) as u64 & To::MASK
    } else {
        value
    };
    To::set_register(&mut engine.cpu, op.first, extended);
    Ok(())
}

pub(crate) fn load_address<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let address = engine.effective(op);
    W::set_register(&mut engine.cpu, op.first, address & W::MASK);
    Ok(())
}

pub(crate) fn exchange<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let left = P::read::<D, W>(engine, op, location)?;
    let right = W::register(&engine.cpu, op.second);
    P::write::<D, W>(engine, op, location, right)?;
    W::set_register(&mut engine.cpu, op.second, left);
    Ok(())
}

pub(crate) fn push_value<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let value = S::read::<D, W>(engine, op)?;
    push::<D, W>(engine, value)
}

pub(crate) fn pop_value<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let value = peek::<D, W>(engine, 0)?;
    let saved = engine.cpu.regs[RSP as usize];
    release(engine, W::BYTES);
    let location = P::locate(engine, op);
    let written = P::write::<D, W>(engine, op, location, value);
    if written.is_err() {
        engine.cpu.regs[RSP as usize] = saved;
    }
    written
}

pub(crate) fn push_flags<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let flags = engine.cpu.eflags() & W::MASK;
    push::<D, W>(engine, flags)
}

pub(crate) fn pop_flags<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let value = peek::<D, W>(engine, 0)?;
    release(engine, W::BYTES);
    let cpu = &mut engine.cpu;
    let mut writable =
        ARITHMETIC | DIRECTION | TRAP | NESTED_TASK | ALIGNMENT_CHECK | IDENTIFICATION;
    let level = u64::from(cpu.privilege);
    if level == 0 {
        writable |= INTERRUPT | IO_PRIVILEGE;
    } else if level <= (cpu.system_flags & IO_PRIVILEGE) >> 12 {
        writable |= INTERRUPT;
    }
    cpu.set_eflags(value, writable & W::MASK);
    Ok(())
}

pub(crate) fn leave<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let frame = engine.cpu.regs[RBP as usize] & engine.cpu.stack_mask;
    let address = stack_address(engine, frame);
    let value = W::load(engine, address)?;
    W::set_register(&mut engine.cpu, RBP, value);
    engine.cpu.set_stack_pointer(frame.wrapping_add(W::BYTES));
    Ok(())
}

pub(crate) fn push_all<D>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let original = engine.cpu.regs[RSP as usize];
    let values =
        [RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI].map(|slot| engine.cpu.regs[slot as usize]);
    for value in values {
        if let Err(trap) = push::<D, W32>(engine, value) {
            engine.cpu.regs[RSP as usize] = original;
            return Err(trap);
        }
    }
    Ok(())
}

pub(crate) fn pop_all<D>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let mut values = [0u64; 8];
    for (index, value) in values.iter_mut().enumerate() {
        *value = peek::<D, W32>(engine, index as u64 * 4)?;
    }
    release(engine, 32);
    for (slot, value) in [RDI, RSI, RBP, RSP, RBX, RDX, RCX, RAX]
        .into_iter()
        .zip(values)
    {
        if slot != RSP {
            W32::set_register(&mut engine.cpu, slot, value);
        }
    }
    Ok(())
}

pub(crate) fn store_segment<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let selector = u64::from(engine.cpu.segments[(op.extra & 7) as usize % 6].selector);
    let location = P::locate(engine, op);
    P::write::<D, W>(engine, op, location, selector)
}

pub(crate) fn load_segment<D, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let selector = S::read::<D, W16>(engine, op)? as u16;
    match engine.load_segment((op.extra & 7) as usize % 6, selector) {
        Ok(()) => Ok(()),
        Err(vector) => Err(engine.interrupt(vector)),
    }
}

pub(crate) fn extend_accumulator<D, From: Width, To: Width>(
    engine: &mut Engine<D>,
    _: &Op<D>,
) -> Outcome {
    let cpu = &mut engine.cpu;
    let value = From::signed(From::register(cpu, RAX)) as u64;
    To::set_register(cpu, RAX, value & To::MASK);
    Ok(())
}

pub(crate) fn extend_into_data<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let cpu = &mut engine.cpu;
    let sign = if W::sign(W::register(cpu, RAX)) {
        W::MASK
    } else {
        0
    };
    W::set_register(cpu, RDX, sign);
    Ok(())
}
