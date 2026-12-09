use crate::arch::flags::Operation;
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Source, Width};

pub(crate) fn bit_test<D, W: Width, P: Place, S: Source, const KIND: u8>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let index = S::read::<D, W>(engine, op)?;
    let mut location = P::locate(engine, op);
    if P::MEMORY && S::REGISTER {
        let words = W::signed(index) >> W::BITS.trailing_zeros();
        location =
            location.wrapping_add((words as u64).wrapping_mul(W::BYTES)) & engine.cpu.linear_mask;
    }
    let bit = 1u64 << (index & u64::from(W::BITS - 1));
    let value = P::read::<D, W>(engine, op, location)?;
    let updated = match KIND {
        1 => value | bit,
        2 => value & !bit,
        3 => value ^ bit,
        _ => value,
    };
    let wide = if P::MEMORY {
        value
    } else {
        engine.cpu.regs[(op.first & 31) as usize]
    };
    if KIND != 0 {
        P::write::<D, W>(engine, op, location, updated)?;
    }
    if op.extra != 0 && engine.cpu.flags.operation != Operation::Eflags {
        let flags = &mut engine.cpu.flags;
        flags.source = wide >> bit.trailing_zeros();
        flags.operation = Operation::Sar;
        flags.patch = 0;
        return Ok(());
    }
    engine.cpu.flags.patch_carry(value & bit != 0);
    Ok(())
}

pub(crate) fn bit_scan<D, W: Width, S: Source, const REVERSE: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let value = S::read::<D, W>(engine, op)?;
    let cpu = &mut engine.cpu;
    let result = if value == 0 {
        W::register(cpu, op.first)
    } else if REVERSE {
        u64::from(63 - value.leading_zeros())
    } else {
        u64::from(value.trailing_zeros())
    };
    W::set_register(cpu, op.first, result);
    cpu.flags.set(Operation::Logic, W::BITS, value, 0);
    Ok(())
}

pub(crate) fn byte_swap<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let value = W::register(&engine.cpu, op.first);
    let swapped = if W::BITS == 16 {
        0
    } else {
        value.swap_bytes() >> (64 - W::BITS)
    };
    W::set_register(&mut engine.cpu, op.first, swapped);
    Ok(())
}
