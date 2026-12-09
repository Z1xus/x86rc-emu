use crate::arch::cpu::{RAX, RDX};
use crate::arch::flags::Operation;
use crate::engine::block::Op;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Source, Width, W16};

pub(crate) fn multiply<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let factor = S::read::<D, W>(engine, op)?;
    let cpu = &mut engine.cpu;
    let product = u128::from(W::register(cpu, RAX)) * u128::from(factor);
    let (low, high) = if W::BITS == 8 {
        W16::set_register(cpu, RAX, product as u64);
        (product as u64, product as u64 & 0xFF00)
    } else {
        let low = product as u64 & W::MASK;
        let high = (product >> W::BITS) as u64 & W::MASK;
        W::set_register(cpu, RAX, low);
        W::set_register(cpu, RDX, high);
        (low, high)
    };
    cpu.flags.set(Operation::Mul, W::BITS, low, high);
    Ok(())
}

#[inline(always)]
fn signed_overflow<W: Width>(product: i128) -> u64 {
    let truncated = W::signed(product as u64);
    u64::from(i128::from(truncated) != product)
}

pub(crate) fn multiply_signed<D, W: Width, S: Source>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let factor = S::read::<D, W>(engine, op)?;
    let cpu = &mut engine.cpu;
    let product = i128::from(W::signed(W::register(cpu, RAX))) * i128::from(W::signed(factor));
    if W::BITS == 8 {
        W16::set_register(cpu, RAX, product as u64);
    } else {
        W::set_register(cpu, RAX, product as u64 & W::MASK);
        W::set_register(cpu, RDX, (product >> W::BITS) as u64 & W::MASK);
    }
    cpu.flags.set(
        Operation::Mul,
        W::BITS,
        product as u64,
        signed_overflow::<W>(product),
    );
    Ok(())
}

pub(crate) fn multiply_into<D, W: Width, S: Source, const IMMEDIATE: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let right = S::read::<D, W>(engine, op)?;
    let left = if IMMEDIATE {
        op.immediate
    } else {
        W::register(&engine.cpu, op.first)
    };
    let product = i128::from(W::signed(left)) * i128::from(W::signed(right));
    W::set_register(&mut engine.cpu, op.first, product as u64 & W::MASK);
    engine.cpu.flags.set(
        Operation::Mul,
        W::BITS,
        product as u64,
        signed_overflow::<W>(product),
    );
    Ok(())
}
