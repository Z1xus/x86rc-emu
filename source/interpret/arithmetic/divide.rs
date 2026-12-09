use crate::arch::cpu::{RAX, RDX};
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Source, Width, W16};

const DIVIDE_ERROR: u8 = 0;

fn dividend<W: Width>(engine: &Engine<impl Sized>) -> u128 {
    let cpu = &engine.cpu;
    if W::BITS == 8 {
        u128::from(W16::register(cpu, RAX))
    } else {
        (u128::from(W::register(cpu, RDX)) << W::BITS) | u128::from(W::register(cpu, RAX))
    }
}

fn store_division<W: Width>(engine: &mut Engine<impl Sized>, quotient: u64, remainder: u64) {
    let cpu = &mut engine.cpu;
    if W::BITS == 8 {
        W16::set_register(cpu, RAX, (quotient & 0xFF) | ((remainder & 0xFF) << 8));
    } else {
        W::set_register(cpu, RAX, quotient & W::MASK);
        W::set_register(cpu, RDX, remainder & W::MASK);
    }
}

pub(crate) fn divide<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let divisor = u128::from(S::read::<D, W>(engine, op)?);
    if divisor == 0 {
        return Err(engine.interrupt(DIVIDE_ERROR));
    }
    let numerator = dividend::<W>(engine);
    let quotient = numerator / divisor;
    if quotient > u128::from(W::MASK) {
        return Err(engine.interrupt(DIVIDE_ERROR));
    }
    store_division::<W>(engine, quotient as u64, (numerator % divisor) as u64);
    Ok(())
}

pub(crate) fn divide_signed<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let divisor = i128::from(W::signed(S::read::<D, W>(engine, op)?));
    let unsigned = dividend::<W>(engine);
    let width = if W::BITS == 8 { 16 } else { W::BITS * 2 };
    let numerator = ((unsigned << (128 - width)) as i128) >> (128 - width);
    let Some(quotient) = numerator.checked_div(divisor) else {
        return Err(engine.interrupt(DIVIDE_ERROR));
    };
    if quotient != i128::from(W::signed(quotient as u64)) {
        return Err(engine.interrupt(DIVIDE_ERROR));
    }
    store_division::<W>(engine, quotient as u64, (numerator % divisor) as u64);
    Ok(())
}
