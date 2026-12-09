use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Source, Width, W8};

pub(crate) fn set_condition<D, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let value = u64::from(engine.cpu.flags.condition(op.extra));
    P::write::<D, W8>(engine, op, location, value)
}

pub(crate) fn move_condition<D, W: Width, S: Source>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let value = S::read::<D, W>(engine, op)?;
    let cpu = &mut engine.cpu;
    let chosen = if cpu.flags.condition(op.extra) {
        value
    } else {
        W::register(cpu, op.first)
    };
    W::set_register(cpu, op.first, chosen);
    Ok(())
}
