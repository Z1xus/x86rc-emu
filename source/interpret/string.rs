use crate::arch::cpu::{RAX, RCX, RDI, RSI};
use crate::arch::flags::Operation;
use crate::arch::register::SEGMENT_ES;
use crate::engine::block::{Cause, Op, Trap};
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Width};
use crate::memory::PAGE_SIZE;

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
    mut bulk: impl FnMut(&mut Engine<D>) -> bool,
    mut step: impl FnMut(&mut Engine<D>) -> Result<Option<bool>, Trap>,
) -> Outcome {
    if op.extra == REPEAT_NONE {
        step(engine)?;
        return Ok(());
    }
    loop {
        while bulk(engine) {}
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

#[inline(always)]
fn run_length<D, W: Width, A: Width>(engine: &Engine<D>, op: &Op<D>, addresses: &[u64]) -> u64 {
    if op.extra == REPEAT_NONE || engine.cpu.direction {
        return 0;
    }
    addresses
        .iter()
        .map(|address| (PAGE_SIZE - address % PAGE_SIZE) / W::BYTES)
        .fold(A::register(&engine.cpu, RCX), u64::min)
}

#[inline(always)]
fn skip<D, W: Width, A: Width>(engine: &mut Engine<D>, slots: &[u8], length: u64) {
    let cpu = &mut engine.cpu;
    for slot in slots {
        let moved = A::register(cpu, *slot).wrapping_add(length * W::BYTES) & A::MASK;
        A::set_register(cpu, *slot, moved);
    }
    let left = A::register(cpu, RCX) - length;
    A::set_register(cpu, RCX, left);
}

pub(crate) fn move_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let bulk = |engine: &mut Engine<D>| {
        let source = source_address::<D, A>(engine, op);
        let target = target_address::<D, A>(engine);
        let length = run_length::<D, W, A>(engine, op, &[source, target]);
        let bytes = (length * W::BYTES) as usize;
        let moved = length != 0
            && engine
                .memory
                .move_run(source, target, bytes, W::BYTES as usize);
        if moved {
            skip::<D, W, A>(engine, &[RSI, RDI], length);
        }
        moved
    };
    repeat::<D, A>(engine, op, bulk, |engine| {
        let value = W::load(engine, source_address::<D, A>(engine, op))?;
        W::store(engine, target_address::<D, A>(engine), value)?;
        advance::<D, W, A>(engine, RSI);
        advance::<D, W, A>(engine, RDI);
        Ok(None)
    })
}

pub(crate) fn store_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let bulk = |engine: &mut Engine<D>| {
        let target = target_address::<D, A>(engine);
        let length = run_length::<D, W, A>(engine, op, &[target]);
        let value = W::register(&engine.cpu, RAX).to_le_bytes();
        let pattern = &value[..W::BYTES as usize];
        let filled = length != 0 && engine.memory.fill_run(target, pattern, length as usize);
        if filled {
            skip::<D, W, A>(engine, &[RDI], length);
        }
        filled
    };
    repeat::<D, A>(engine, op, bulk, |engine| {
        let value = W::register(&engine.cpu, RAX);
        W::store(engine, target_address::<D, A>(engine), value)?;
        advance::<D, W, A>(engine, RDI);
        Ok(None)
    })
}

pub(crate) fn load_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(
        engine,
        op,
        |_| false,
        |engine| {
            let value = W::load(engine, source_address::<D, A>(engine, op))?;
            W::set_register(&mut engine.cpu, RAX, value);
            advance::<D, W, A>(engine, RSI);
            Ok(None)
        },
    )
}

pub(crate) fn compare_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(
        engine,
        op,
        |_| false,
        |engine| {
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
        },
    )
}

pub(crate) fn scan_string<D, W: Width, A: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    repeat::<D, A>(
        engine,
        op,
        |_| false,
        |engine| {
            let left = W::register(&engine.cpu, RAX);
            let right = W::load(engine, target_address::<D, A>(engine))?;
            let difference = left.wrapping_sub(right) & W::MASK;
            engine
                .cpu
                .flags
                .set(Operation::Sub, W::BITS, difference, right);
            advance::<D, W, A>(engine, RDI);
            Ok(Some(difference == 0))
        },
    )
}
