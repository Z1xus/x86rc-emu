use crate::arch::cpu::{Segment, RCX, RSP};
use crate::arch::flags::{ARITHMETIC, DIRECTION, INTERRUPT, TRAP};
use crate::arch::register::{
    SEGMENT_CS, SEGMENT_DS, SEGMENT_ES, SEGMENT_FS, SEGMENT_GS, SEGMENT_SS,
};
use crate::engine::block::{Op, Trap};
use crate::engine::Engine;
use crate::interpret::operand::{Outcome, Source, Width, W16};
use crate::interpret::stack::{peek, push, release};

const RETURN_FLAGS: u64 = ARITHMETIC | DIRECTION | TRAP | INTERRUPT | 0x0025_7000;
const DESCRIPTOR_CODE: u32 = 1 << 11;
const DESCRIPTOR_CONFORMING: u32 = 1 << 10;

pub(crate) fn jump<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = op.immediate;
    Ok(())
}

pub(crate) fn jump_to<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = S::read::<D, W>(engine, op)?;
    Ok(())
}

pub(crate) fn jump_if<D>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    engine.cpu.rip = if engine.cpu.flags.condition(op.extra) {
        op.immediate
    } else {
        op.next
    };
    Ok(())
}

pub(crate) fn call<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    push::<D, W>(engine, op.next)?;
    engine.cpu.rip = op.immediate;
    Ok(())
}

pub(crate) fn call_to<D, W: Width, S: Source>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let target = S::read::<D, W>(engine, op)?;
    push::<D, W>(engine, op.next)?;
    engine.cpu.rip = target;
    Ok(())
}

pub(crate) fn ret<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let target = peek::<D, W>(engine, 0)?;
    release(engine, W::BYTES + op.immediate);
    engine.cpu.rip = target;
    Ok(())
}

pub(crate) fn loop_count<D, A: Width, const KIND: u8>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Outcome {
    let cpu = &mut engine.cpu;
    let mut count = A::register(cpu, RCX);
    if KIND != 0 {
        count = count.wrapping_sub(1) & A::MASK;
        A::set_register(cpu, RCX, count);
    }
    let taken = match KIND {
        0 => count == 0,
        1 => count != 0,
        2 => count != 0 && cpu.flags.condition(4),
        _ => count != 0 && cpu.flags.condition(5),
    };
    cpu.rip = if taken { op.immediate } else { op.next };
    Ok(())
}

fn far_transfer<D>(engine: &mut Engine<D>, selector: u16, target: u64) -> Outcome {
    if let Err(vector) = engine.load_segment(SEGMENT_CS, selector) {
        return Err(engine.interrupt(vector));
    }
    engine.cpu.rip = target & engine.cpu.linear_mask;
    Ok(())
}

fn far_target<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Result<(u16, u64), Trap> {
    if op.extra == 0 {
        return Ok(((op.immediate >> 32) as u16, op.immediate & 0xFFFF_FFFF));
    }
    let address = engine.linear(op);
    let target = W::load(engine, address)?;
    let selector = W16::load(engine, address.wrapping_add(W::BYTES))?;
    Ok((selector as u16, target))
}

pub(crate) fn jump_far<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let (selector, target) = far_target::<D, W>(engine, op)?;
    far_transfer(engine, selector, target)
}

pub(crate) fn call_far<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    let (selector, target) = far_target::<D, W>(engine, op)?;
    let saved = engine.cpu.regs[RSP as usize];
    let code = u64::from(engine.cpu.segments[SEGMENT_CS].selector);
    let pushed = push::<D, W>(engine, code).and_then(|()| push::<D, W>(engine, op.next));
    let outcome = pushed.and_then(|()| far_transfer(engine, selector, target));
    if outcome.is_err() {
        engine.cpu.regs[RSP as usize] = saved;
    }
    outcome
}

fn drop_unreachable_segments<D>(engine: &mut Engine<D>) {
    let level = u32::from(engine.cpu.privilege);
    for index in [SEGMENT_ES, SEGMENT_DS, SEGMENT_FS, SEGMENT_GS] {
        let segment = engine.cpu.segments[index];
        let keeps_base = index >= SEGMENT_FS && segment.selector & 0xFFFC == 0;
        let conforming =
            segment.flags & DESCRIPTOR_CODE != 0 && segment.flags & DESCRIPTOR_CONFORMING != 0;
        if !keeps_base && !conforming && (segment.flags >> 13) & 3 < level {
            engine.cpu.segments[index] = Segment::default();
        }
    }
    engine.cpu.refresh_mode();
}

fn far_return<D, W: Width>(
    engine: &mut Engine<D>,
    extra: u64,
    flags: Option<u64>,
    always_switch: bool,
) -> Outcome {
    let slots = if flags.is_some() { 3 } else { 2 };
    let frame = slots * W::BYTES + extra;
    let target = peek::<D, W>(engine, 0)?;
    let selector = peek::<D, W>(engine, W::BYTES)? as u16;
    let outer = u64::from(selector & 3) > u64::from(engine.cpu.privilege);
    let stack = if outer || always_switch {
        let pointer = peek::<D, W>(engine, frame)?;
        let segment = peek::<D, W>(engine, frame + W::BYTES)? as u16;
        Some((pointer, segment))
    } else {
        None
    };
    if let Some(flags) = flags {
        let writable = if engine.cpu.privilege == 0 {
            RETURN_FLAGS
        } else {
            RETURN_FLAGS & !(INTERRUPT | 0x3000)
        };
        engine.cpu.set_eflags(flags, writable & W::MASK);
    }
    far_transfer(engine, selector, target)?;
    match stack {
        Some((pointer, segment)) => {
            if let Err(vector) = engine.load_segment(SEGMENT_SS, segment) {
                return Err(engine.interrupt(vector));
            }
            engine.cpu.set_stack_pointer(pointer);
            if outer {
                drop_unreachable_segments(engine);
            }
        }
        None => release(engine, frame),
    }
    Ok(())
}

pub(crate) fn ret_far<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Outcome {
    far_return::<D, W>(engine, op.immediate, None, false)
}

pub(crate) fn interrupt_return<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>) -> Outcome {
    let flags = peek::<D, W>(engine, 2 * W::BYTES)?;
    let always_switch = engine.cpu.bits == 64;
    far_return::<D, W>(engine, 0, Some(flags), always_switch)
}
