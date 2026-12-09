use crate::arch::flags::Operation;
use crate::engine::block::{Op, Trap};
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Place, Source, Width, W8};

pub(crate) const SHIFT_LEFT: u8 = 0;
pub(crate) const SHIFT_RIGHT: u8 = 1;
pub(crate) const SHIFT_ARITHMETIC: u8 = 2;
pub(crate) const ROTATE_LEFT: u8 = 3;
pub(crate) const ROTATE_RIGHT: u8 = 4;
pub(crate) const ROTATE_CARRY_LEFT: u8 = 5;
pub(crate) const ROTATE_CARRY_RIGHT: u8 = 6;

#[inline(always)]
fn count<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u32, Trap> {
    let limit = if W::BITS == 64 { 63 } else { 31 };
    Ok((S::read::<D, W8>(engine, op)? & limit) as u32)
}

#[inline(always)]
fn rotate<W: Width>(value: u64, amount: u32, right: bool) -> u64 {
    let amount = amount % W::BITS;
    if amount == 0 {
        return value;
    }
    let left = if right { W::BITS - amount } else { amount };
    ((value << left) | (value >> (W::BITS - left))) & W::MASK
}

#[inline(always)]
fn rotate_through_carry<W: Width>(value: u64, amount: u32, carry: u64, right: bool) -> (u64, u64) {
    let bits = W::BITS;
    let mut result;
    let carried;
    if right {
        result = (value >> amount) | (carry << (bits - amount));
        if amount > 1 {
            result |= value << (bits + 1 - amount);
        }
        carried = (value >> (amount - 1)) & 1;
    } else {
        result = (value << amount) | (carry << (amount - 1));
        if amount > 1 {
            result |= value >> (bits + 1 - amount);
        }
        carried = (value >> (bits - amount)) & 1;
    }
    (result & W::MASK, carried)
}

pub(crate) fn shift<D, W: Width, P: Place, S: Source, const KIND: u8>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let location = P::locate(engine, op);
    let value = P::read::<D, W>(engine, op, location)?;
    let mut amount = count::<D, W, S>(engine, op)?;
    if KIND >= ROTATE_CARRY_LEFT {
        let carry = u64::from(engine.cpu.flags.carry());
        amount = match W::BITS {
            8 => amount % 9,
            16 => amount % 17,
            _ => amount,
        };
        if amount == 0 {
            return P::write::<D, W>(engine, op, location, value);
        }
        let right = KIND == ROTATE_CARRY_RIGHT;
        let (result, carried) = rotate_through_carry::<W>(value, amount, carry, right);
        P::write::<D, W>(engine, op, location, result)?;
        engine
            .cpu
            .flags
            .patch_carry_overflow(carried != 0, W::sign(value ^ result));
        return Ok(());
    }
    if amount == 0 {
        return P::write::<D, W>(engine, op, location, value);
    }
    if KIND >= ROTATE_LEFT {
        let right = KIND == ROTATE_RIGHT;
        let result = rotate::<W>(value, amount, right);
        P::write::<D, W>(engine, op, location, result)?;
        let top = W::sign(result);
        let (carried, overflow) = if right {
            (top, top != ((result >> (W::BITS - 2)) & 1 != 0))
        } else {
            (result & 1 != 0, top != (result & 1 != 0))
        };
        engine.cpu.flags.patch_carry_overflow(carried, overflow);
        return Ok(());
    }
    let (result, before, operation) = match KIND {
        SHIFT_LEFT => (value << amount, value << (amount - 1), Operation::Shl),
        SHIFT_RIGHT => (value >> amount, value >> (amount - 1), Operation::Sar),
        _ => {
            let signed = W::signed(value);
            (
                (signed >> amount) as u64,
                (signed >> (amount - 1)) as u64,
                Operation::Sar,
            )
        }
    };
    let result = result & W::MASK;
    P::write::<D, W>(engine, op, location, result)?;
    engine.cpu.flags.set(operation, W::BITS, result, before);
    Ok(())
}

pub(crate) fn double_shift<D, W: Width, P: Place, S: Source, const RIGHT: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let location = P::locate(engine, op);
    let value = P::read::<D, W>(engine, op, location)?;
    let amount = count::<D, W, S>(engine, op)?;
    if amount == 0 {
        return P::write::<D, W>(engine, op, location, value);
    }
    let fill = W::register(&engine.cpu, op.extra);
    let (result, before) = match (W::BITS, RIGHT) {
        (16, true) => {
            let wide = value | (fill << 16) | (value << 32);
            (wide >> amount, wide >> (amount - 1))
        }
        (16, false) => {
            let wide = (value << 32) | (fill << 16) | value;
            ((wide << amount) >> 32, (wide << (amount - 1)) >> 32)
        }
        (32, true) => {
            let wide = value | (fill << 32);
            (wide >> amount, wide >> (amount - 1))
        }
        (32, false) => {
            let wide = (value << 32) | fill;
            ((wide << amount) >> 32, (wide << (amount - 1)) >> 32)
        }
        (_, true) => (
            (value >> amount) | (fill << (64 - amount)),
            value >> (amount - 1),
        ),
        (_, false) => (
            (value << amount) | (fill >> (64 - amount)),
            value << (amount - 1),
        ),
    };
    let result = result & W::MASK;
    P::write::<D, W>(engine, op, location, result)?;
    let operation = if RIGHT {
        Operation::Sar
    } else {
        Operation::Shl
    };
    engine.cpu.flags.set(operation, W::BITS, result, before);
    Ok(())
}
