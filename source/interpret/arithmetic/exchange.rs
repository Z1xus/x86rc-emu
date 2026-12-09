use crate::arch::cpu::RAX;
use crate::arch::flags::Operation;
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Width};

pub(crate) fn exchange_add<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let left = P::read::<D, W>(engine, op, location)?;
    let sum = left.wrapping_add(W::register(&engine.cpu, op.second)) & W::MASK;
    if P::MEMORY {
        P::write::<D, W>(engine, op, location, sum)?;
        W::set_register(&mut engine.cpu, op.second, left);
    } else {
        W::set_register(&mut engine.cpu, op.second, left);
        P::write::<D, W>(engine, op, location, sum)?;
    }
    engine.cpu.flags.set(Operation::Add, W::BITS, sum, left);
    Ok(())
}

pub(crate) fn compare_exchange<D, W: Width, P: Place>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let location = P::locate(engine, op);
    let old = P::read::<D, W>(engine, op, location)?;
    let accumulator = W::register(&engine.cpu, RAX);
    let stored = if old == accumulator {
        W::register(&engine.cpu, op.second)
    } else {
        old
    };
    if P::MEMORY {
        P::write::<D, W>(engine, op, location, stored)?;
        W::set_register(&mut engine.cpu, RAX, old);
    } else {
        W::set_register(&mut engine.cpu, RAX, old);
        P::write::<D, W>(engine, op, location, stored)?;
    }
    let difference = accumulator.wrapping_sub(old) & W::MASK;
    engine
        .cpu
        .flags
        .set(Operation::Sub, W::BITS, difference, old);
    Ok(())
}
