use crate::arch::register::SEGMENT_SS;
use crate::engine::block::Trap;
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Width};

#[inline(always)]
pub(crate) fn stack_address<D>(engine: &Engine<D>, pointer: u64) -> u64 {
    (pointer & engine.cpu.stack_mask).wrapping_add(engine.cpu.bases[SEGMENT_SS])
        & engine.cpu.linear_mask
}

#[inline(always)]
pub(crate) fn push<D, W: Width>(engine: &mut Engine<D>, value: u64) -> Outcome {
    let pointer = engine.cpu.stack_pointer().wrapping_sub(W::BYTES);
    let address = stack_address(engine, pointer);
    W::store(engine, address, value)?;
    engine.cpu.set_stack_pointer(pointer);
    Ok(())
}

#[inline(always)]
pub(crate) fn peek<D, W: Width>(engine: &mut Engine<D>, offset: u64) -> Result<u64, Trap> {
    let pointer = engine.cpu.stack_pointer().wrapping_add(offset);
    let address = stack_address(engine, pointer);
    W::load(engine, address)
}

#[inline(always)]
pub(crate) fn release<D>(engine: &mut Engine<D>, bytes: u64) {
    let pointer = engine.cpu.stack_pointer().wrapping_add(bytes);
    engine.cpu.set_stack_pointer(pointer);
}
