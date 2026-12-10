pub(crate) mod fp;
pub(crate) mod int;

use crate::arch::cpu::Cpu;
use crate::arch::float::{MXCSR_DE, MXCSR_IE, MXCSR_OE, MXCSR_PE, MXCSR_UE, MXCSR_ZE};
use crate::engine::block::{Op, Trap};
use crate::engine::Engine;
use crate::interpret::operand::Outcome;

pub(crate) const GENERAL_PROTECTION: u8 = 13;
pub(crate) const INVALID_OPCODE: u8 = 6;
pub(crate) const SIMD_EXCEPTION: u8 = 19;

const OSXMMEXCPT: u64 = 1 << 10;
const OSXSAVE: u64 = 1 << 18;
const PRE_FLAGS: u32 = MXCSR_IE | MXCSR_DE | MXCSR_ZE;
const POST_FLAGS: u32 = MXCSR_OE | MXCSR_UE | MXCSR_PE;

#[inline(always)]
pub(crate) fn require_avx<D>(engine: &mut Engine<D>) -> Outcome {
    if engine.cpu.control[4] & OSXSAVE != 0 && engine.cpu.xcr0 & 6 == 6 {
        Ok(())
    } else {
        Err(engine.interrupt(INVALID_OPCODE))
    }
}

#[inline(always)]
pub(crate) fn mxcsr_scratch(cpu: &Cpu) -> u32 {
    cpu.mxcsr & !0x3F
}

#[inline(always)]
pub(crate) fn commit_mxcsr<D>(engine: &mut Engine<D>, local: u32) -> Outcome {
    let raised = local & 0x3F;
    if raised == 0 {
        return Ok(());
    }
    let original = engine.cpu.mxcsr;
    let unmasked = (!(original >> 7)) & 0x3F;
    let pre = raised & PRE_FLAGS;
    if pre & unmasked != 0 {
        engine.cpu.mxcsr = original | pre;
        let vector = if engine.cpu.control[4] & OSXMMEXCPT != 0 {
            SIMD_EXCEPTION
        } else {
            INVALID_OPCODE
        };
        return Err(engine.interrupt(vector));
    }
    engine.cpu.mxcsr = original | raised;
    if raised & POST_FLAGS & unmasked != 0 {
        let vector = if engine.cpu.control[4] & OSXMMEXCPT != 0 {
            SIMD_EXCEPTION
        } else {
            INVALID_OPCODE
        };
        return Err(engine.interrupt(vector));
    }
    Ok(())
}

#[inline(always)]
pub(crate) fn xmm(cpu: &Cpu, slot: u8) -> u128 {
    cpu.ymm[(slot & 15) as usize][0]
}

#[inline(always)]
pub(crate) fn set_xmm<const VEX: bool>(cpu: &mut Cpu, slot: u8, value: u128) {
    let target = &mut cpu.ymm[(slot & 15) as usize];
    if VEX {
        *target = [value, 0];
    } else {
        target[0] = value;
    }
}

#[inline(always)]
pub(crate) fn ymm(cpu: &Cpu, slot: u8) -> [u128; 2] {
    cpu.ymm[(slot & 15) as usize]
}

#[inline(always)]
pub(crate) fn set_ymm(cpu: &mut Cpu, slot: u8, value: [u128; 2]) {
    cpu.ymm[(slot & 15) as usize] = value;
}

#[inline(always)]
pub(crate) fn read_m128<D, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Result<u128, Trap> {
    let address = engine.linear(op);
    if ALIGNED && address & 0xF != 0 {
        return Err(engine.interrupt(GENERAL_PROTECTION));
    }
    Ok(u128::from_le_bytes(engine.read(address)?))
}

#[inline(always)]
pub(crate) fn write_m128<D, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
    value: u128,
) -> Outcome {
    let address = engine.linear(op);
    if ALIGNED && address & 0xF != 0 {
        return Err(engine.interrupt(GENERAL_PROTECTION));
    }
    engine.write(address, value.to_le_bytes(), value as u64)
}

#[inline(always)]
pub(crate) fn read_m256<D, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Result<[u128; 2], Trap> {
    let address = engine.linear(op);
    if ALIGNED && address & 0x1F != 0 {
        return Err(engine.interrupt(GENERAL_PROTECTION));
    }
    let bytes: [u8; 32] = engine.read(address)?;
    let (low, high) = bytes.split_at(16);
    Ok([
        u128::from_le_bytes(low.try_into().unwrap()),
        u128::from_le_bytes(high.try_into().unwrap()),
    ])
}

#[inline(always)]
pub(crate) fn write_m256<D, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
    value: [u128; 2],
) -> Outcome {
    let address = engine.linear(op);
    if ALIGNED && address & 0x1F != 0 {
        return Err(engine.interrupt(GENERAL_PROTECTION));
    }
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(&value[0].to_le_bytes());
    bytes[16..].copy_from_slice(&value[1].to_le_bytes());
    engine.write(address, bytes, value[0] as u64)
}

#[inline(always)]
pub(crate) fn read_m64<D>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap> {
    let address = engine.linear(op);
    Ok(u64::from_le_bytes(engine.read(address)?))
}

#[inline(always)]
pub(crate) fn write_m64<D>(engine: &mut Engine<D>, op: &Op<D>, value: u64) -> Outcome {
    let address = engine.linear(op);
    engine.write(address, value.to_le_bytes(), value)
}

#[inline(always)]
pub(crate) fn read_m32<D>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u32, Trap> {
    let address = engine.linear(op);
    Ok(u32::from_le_bytes(engine.read(address)?))
}

#[inline(always)]
pub(crate) fn write_m32<D>(engine: &mut Engine<D>, op: &Op<D>, value: u32) -> Outcome {
    let address = engine.linear(op);
    engine.write(address, value.to_le_bytes(), value.into())
}

#[inline(always)]
pub(crate) fn read_m16<D>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u16, Trap> {
    let address = engine.linear(op);
    Ok(u16::from_le_bytes(engine.read(address)?))
}

#[inline(always)]
pub(crate) fn write_m16<D>(engine: &mut Engine<D>, op: &Op<D>, value: u16) -> Outcome {
    let address = engine.linear(op);
    engine.write(address, value.to_le_bytes(), value.into())
}

#[inline(always)]
pub(crate) fn read_m8<D>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u8, Trap> {
    let address = engine.linear(op);
    Ok(u8::from_le_bytes(engine.read(address)?))
}

#[inline(always)]
pub(crate) fn src128<D, const MEM: bool, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Result<u128, Trap> {
    if MEM {
        read_m128::<D, ALIGNED>(engine, op)
    } else {
        Ok(xmm(&engine.cpu, op.third))
    }
}

#[inline(always)]
pub(crate) fn src256<D, const MEM: bool, const ALIGNED: bool>(
    engine: &mut Engine<D>,
    op: &Op<D>,
) -> Result<[u128; 2], Trap> {
    if MEM {
        read_m256::<D, ALIGNED>(engine, op)
    } else {
        Ok(ymm(&engine.cpu, op.third))
    }
}

#[inline(always)]
pub(crate) fn src64<D, const MEM: bool>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap> {
    if MEM {
        read_m64(engine, op)
    } else {
        Ok(xmm(&engine.cpu, op.third) as u64)
    }
}

#[inline(always)]
pub(crate) fn to_u32x4(value: u128) -> [u32; 4] {
    std::array::from_fn(|i| (value >> (i as u32 * 32)) as u32)
}

#[inline(always)]
pub(crate) fn from_u32x4(lanes: [u32; 4]) -> u128 {
    lanes.iter().enumerate().fold(0, |value, (i, &lane)| {
        value | u128::from(lane) << (i as u32 * 32)
    })
}

#[inline(always)]
pub(crate) fn binary_128_256<
    D,
    const VEX: bool,
    const WIDE: bool,
    const MEM: bool,
    const ALIGNED: bool,
>(
    engine: &mut Engine<D>,
    op: &Op<D>,
    mut f: impl FnMut(u128, u128, &mut u32) -> u128,
) -> Outcome {
    if VEX {
        require_avx(engine)?;
    }
    let mut mxcsr = mxcsr_scratch(&engine.cpu);
    if WIDE {
        let right = src256::<D, MEM, ALIGNED>(engine, op)?;
        let left = ymm(&engine.cpu, op.second);
        let value = [
            f(left[0], right[0], &mut mxcsr),
            f(left[1], right[1], &mut mxcsr),
        ];
        commit_mxcsr(engine, mxcsr)?;
        set_ymm(&mut engine.cpu, op.first, value);
    } else {
        let right = src128::<D, MEM, ALIGNED>(engine, op)?;
        let left = xmm(&engine.cpu, op.second);
        let value = f(left, right, &mut mxcsr);
        commit_mxcsr(engine, mxcsr)?;
        set_xmm::<VEX>(&mut engine.cpu, op.first, value);
    }
    Ok(())
}
