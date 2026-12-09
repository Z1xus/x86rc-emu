use crate::arch::flags::{LazyFlags, Operation};
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Source, Width};

pub(crate) trait Binary: 'static {
    const STORES: bool = true;
    const CARRIES: bool = false;

    fn compute(left: u64, right: u64, carry: u64) -> u64;
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, carry: u64);
}

pub(crate) struct Add;
pub(crate) struct Adc;
pub(crate) struct Sub;
pub(crate) struct Sbb;
pub(crate) struct Cmp;
pub(crate) struct And;
pub(crate) struct Or;
pub(crate) struct Xor;
pub(crate) struct Test;

impl Binary for Add {
    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left.wrapping_add(right)
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, _: u64) {
        flags.set(Operation::Add, bits, result, right);
    }
}

impl Binary for Adc {
    const CARRIES: bool = true;

    #[inline(always)]
    fn compute(left: u64, right: u64, carry: u64) -> u64 {
        left.wrapping_add(right).wrapping_add(carry)
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, carry: u64) {
        flags.set_with_extra(Operation::Adc, bits, result, right, carry);
    }
}

impl Binary for Sub {
    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left.wrapping_sub(right)
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, _: u64) {
        flags.set(Operation::Sub, bits, result, right);
    }
}

impl Binary for Sbb {
    const CARRIES: bool = true;

    #[inline(always)]
    fn compute(left: u64, right: u64, carry: u64) -> u64 {
        left.wrapping_sub(right).wrapping_sub(carry)
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, carry: u64) {
        flags.set_with_extra(Operation::Sbb, bits, result, right, carry);
    }
}

impl Binary for Cmp {
    const STORES: bool = false;

    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left.wrapping_sub(right)
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, right: u64, _: u64) {
        flags.set(Operation::Sub, bits, result, right);
    }
}

impl Binary for And {
    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left & right
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, _: u64, _: u64) {
        flags.set(Operation::Logic, bits, result, 0);
    }
}

impl Binary for Or {
    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left | right
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, _: u64, _: u64) {
        flags.set(Operation::Logic, bits, result, 0);
    }
}

impl Binary for Xor {
    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left ^ right
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, _: u64, _: u64) {
        flags.set(Operation::Logic, bits, result, 0);
    }
}

impl Binary for Test {
    const STORES: bool = false;

    #[inline(always)]
    fn compute(left: u64, right: u64, _: u64) -> u64 {
        left & right
    }

    #[inline(always)]
    fn record(flags: &mut LazyFlags, bits: u32, result: u64, _: u64, _: u64) {
        flags.set(Operation::Logic, bits, result, 0);
    }
}

pub(crate) fn binary<D, W: Width, F: Binary, P: Place, S: Source>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let location = P::locate(engine, op);
    let left = P::read::<D, W>(engine, op, location)?;
    let right = S::read::<D, W>(engine, op)?;
    let carry = if F::CARRIES {
        u64::from(engine.cpu.flags.carry())
    } else {
        0
    };
    let result = F::compute(left, right, carry) & W::MASK;
    if F::STORES {
        P::write::<D, W>(engine, op, location, result)?;
    }
    F::record(&mut engine.cpu.flags, W::BITS, result, right, carry);
    Ok(())
}

pub(crate) fn increment<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let result = P::read::<D, W>(engine, op, location)?.wrapping_add(1) & W::MASK;
    P::write::<D, W>(engine, op, location, result)?;
    let carry = u64::from(engine.cpu.flags.carry());
    engine.cpu.flags.set(Operation::Inc, W::BITS, result, carry);
    Ok(())
}

pub(crate) fn decrement<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let result = P::read::<D, W>(engine, op, location)?.wrapping_sub(1) & W::MASK;
    P::write::<D, W>(engine, op, location, result)?;
    let carry = u64::from(engine.cpu.flags.carry());
    engine.cpu.flags.set(Operation::Dec, W::BITS, result, carry);
    Ok(())
}

pub(crate) fn negate<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let value = P::read::<D, W>(engine, op, location)?;
    let result = value.wrapping_neg() & W::MASK;
    P::write::<D, W>(engine, op, location, result)?;
    engine.cpu.flags.set(Operation::Sub, W::BITS, result, value);
    Ok(())
}

pub(crate) fn invert<D, W: Width, P: Place>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let location = P::locate(engine, op);
    let value = P::read::<D, W>(engine, op, location)?;
    P::write::<D, W>(engine, op, location, !value & W::MASK)
}
