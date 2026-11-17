use crate::arch::cpu::{RAX, RCX, RDI, RSI};
use crate::arch::flags::Operation;
use crate::arch::register::SEGMENT_ES;
use crate::engine::block::{Cause, Op, Trap};
use crate::engine::Engine;
use crate::execute::operand::{Outcome, Width};

pub(crate) const REPEAT_NONE: u8 = 0;
pub(crate) const REPEAT_WHILE_EQUAL: u8 = 1;
pub(crate) const REPEAT_WHILE_DIFFERENT: u8 = 2;

#[inline(always)]
fn source_address<D, A: Width>(engine: &Engine<D>, op: &Op<D>) -> u64 {
    A::register(&engine.cpu, RSI).wrapping_add(engine.cpu.bases[(op.memory.segment & 7) as usize])
        & engine.cpu.linear_mask
}

#[inline(always)]
fn target_address<D, A: Width>(engine: &Engine<D>) -> u64 {
    let base = if engine.cpu.bits == 64 {
        0
    } else {
        engine.cpu.bases[SEGMENT_ES]
    };
    A::register(&engine.cpu, RDI).wrapping_add(base) & engine.cpu.linear_mask
}

#[inline(always)]
fn advance<D, W: Width, A: Width>(engine: &mut Engine<D>, slot: u8) {
    let cpu = &mut engine.cpu;
    let step = if cpu.direction {
        W::BYTES.wrapping_neg()
    } else {
        W::BYTES
    };
    let moved = A::register(cpu, slot).wrapping_add(step) & A::MASK;
    A::set_register(cpu, slot, moved);
}

#[inline(always)]
fn repeat<D, A: Width>(
    engine: &mut Engine<D>,
    op: &Op<D>,
    mut step: impl FnMut(&mut Engine<D>) -> Result<Option<bool>, Trap>,
) -> Outcome {
    if op.extra == REPEAT_NONE {
        step(engine)?;
        return Ok(());
    }
    loop {
        let count = A::register(&engine.cpu, RCX);
        if count == 0 {
            return Ok(());
        }
        let equal = step(engine)?;
        A::set_register(&mut engine.cpu, RCX, count - 1);
        let finished = match equal {
            Some(equal) => equal != (op.extra == REPEAT_WHILE_EQUAL),
            None => false,
        };
        if finished || count == 1 {
            return Ok(());
        }
        if engine.pending != 0 {
            return Err(engine.raise(Cause::Exit));
        }
    }
}

pub(crate) fn move_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(engine, op, |engine| {
        let value = W::load(engine, source_address::<D, A>(engine, op))?;
        W::store(engine, target_address::<D, A>(engine), value)?;
        advance::<D, W, A>(engine, RSI);
        advance::<D, W, A>(engine, RDI);
        Ok(None)
    })
}

pub(crate) fn store_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(engine, op, |engine| {
        let value = W::register(&engine.cpu, RAX);
        W::store(engine, target_address::<D, A>(engine), value)?;
        advance::<D, W, A>(engine, RDI);
        Ok(None)
    })
}

pub(crate) fn load_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(engine, op, |engine| {
        let value = W::load(engine, source_address::<D, A>(engine, op))?;
        W::set_register(&mut engine.cpu, RAX, value);
        advance::<D, W, A>(engine, RSI);
        Ok(None)
    })
}

pub(crate) fn compare_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(engine, op, |engine| {
        let left = W::load(engine, source_address::<D, A>(engine, op))?;
        let right = W::load(engine, target_address::<D, A>(engine))?;
        let difference = left.wrapping_sub(right) & W::MASK;
        engine
            .cpu
            .flags
            .set(Operation::Sub, W::BITS, difference, right);
        advance::<D, W, A>(engine, RSI);
        advance::<D, W, A>(engine, RDI);
        Ok(Some(difference == 0))
    })
}

pub(crate) fn scan_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(engine, op, |engine| {
        let left = W::register(&engine.cpu, RAX);
        let right = W::load(engine, target_address::<D, A>(engine))?;
        let difference = left.wrapping_sub(right) & W::MASK;
        engine
            .cpu
            .flags
            .set(Operation::Sub, W::BITS, difference, right);
        advance::<D, W, A>(engine, RDI);
        Ok(Some(difference == 0))
    })
}
