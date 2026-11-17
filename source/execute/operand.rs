use crate::arch::cpu::{Cpu, HIGH_BYTE};
use crate::engine::block::{Op, Trap};
use crate::engine::Engine;

pub(crate) type Outcome = Result<(), Trap>;

pub(crate) trait Width: 'static {
    const BITS: u32;
    const BYTES: u64;
    const MASK: u64;

    fn register(cpu: &Cpu, slot: u8) -> u64;
    fn set_register(cpu: &mut Cpu, slot: u8, value: u64);
    fn load<D>(engine: &mut Engine<D>, address: u64) -> Result<u64, Trap>;
    fn store<D>(engine: &mut Engine<D>, address: u64, value: u64) -> Outcome;

    #[inline(always)]
    fn sign(value: u64) -> bool {
        (value >> (Self::BITS - 1)) & 1 != 0
    }

    #[inline(always)]
    fn signed(value: u64) -> i64 {
        ((value << (64 - Self::BITS)) as i64) >> (64 - Self::BITS)
    }
}

pub(crate) struct W8;
pub(crate) struct W16;
pub(crate) struct W32;
pub(crate) struct W64;

impl Width for W8 {
    const BITS: u32 = 8;
    const BYTES: u64 = 1;
    const MASK: u64 = 0xFF;

    #[inline(always)]
    fn register(cpu: &Cpu, slot: u8) -> u64 {
        if slot < HIGH_BYTE {
            cpu.regs[(slot & 31) as usize] & 0xFF
        } else {
            (cpu.regs[((slot - HIGH_BYTE) & 3) as usize] >> 8) & 0xFF
        }
    }

    #[inline(always)]
    fn set_register(cpu: &mut Cpu, slot: u8, value: u64) {
        if slot < HIGH_BYTE {
            let target = &mut cpu.regs[(slot & 31) as usize];
            *target = (*target & !0xFF) | (value & 0xFF);
        } else {
            let target = &mut cpu.regs[((slot - HIGH_BYTE) & 3) as usize];
            *target = (*target & !0xFF00) | ((value & 0xFF) << 8);
        }
    }

    #[inline(always)]
    fn load<D>(engine: &mut Engine<D>, address: u64) -> Result<u64, Trap> {
        Ok(u64::from(u8::from_le_bytes(engine.read(address)?)))
    }

    #[inline(always)]
    fn store<D>(engine: &mut Engine<D>, address: u64, value: u64) -> Outcome {
        engine.write(address, (value as u8).to_le_bytes(), value & Self::MASK)
    }
}

impl Width for W16 {
    const BITS: u32 = 16;
    const BYTES: u64 = 2;
    const MASK: u64 = 0xFFFF;

    #[inline(always)]
    fn register(cpu: &Cpu, slot: u8) -> u64 {
        cpu.regs[(slot & 31) as usize] & 0xFFFF
    }

    #[inline(always)]
    fn set_register(cpu: &mut Cpu, slot: u8, value: u64) {
        let target = &mut cpu.regs[(slot & 31) as usize];
        *target = (*target & !0xFFFF) | (value & 0xFFFF);
    }

    #[inline(always)]
    fn load<D>(engine: &mut Engine<D>, address: u64) -> Result<u64, Trap> {
        Ok(u64::from(u16::from_le_bytes(engine.read(address)?)))
    }

    #[inline(always)]
    fn store<D>(engine: &mut Engine<D>, address: u64, value: u64) -> Outcome {
        engine.write(address, (value as u16).to_le_bytes(), value & Self::MASK)
    }
}

impl Width for W32 {
    const BITS: u32 = 32;
    const BYTES: u64 = 4;
    const MASK: u64 = 0xFFFF_FFFF;

    #[inline(always)]
    fn register(cpu: &Cpu, slot: u8) -> u64 {
        cpu.regs[(slot & 31) as usize] & 0xFFFF_FFFF
    }

    #[inline(always)]
    fn set_register(cpu: &mut Cpu, slot: u8, value: u64) {
        cpu.regs[(slot & 31) as usize] = value & 0xFFFF_FFFF;
    }

    #[inline(always)]
    fn load<D>(engine: &mut Engine<D>, address: u64) -> Result<u64, Trap> {
        Ok(u64::from(u32::from_le_bytes(engine.read(address)?)))
    }

    #[inline(always)]
    fn store<D>(engine: &mut Engine<D>, address: u64, value: u64) -> Outcome {
        engine.write(address, (value as u32).to_le_bytes(), value & Self::MASK)
    }
}

impl Width for W64 {
    const BITS: u32 = 64;
    const BYTES: u64 = 8;
    const MASK: u64 = u64::MAX;

    #[inline(always)]
    fn register(cpu: &Cpu, slot: u8) -> u64 {
        cpu.regs[(slot & 31) as usize]
    }

    #[inline(always)]
    fn set_register(cpu: &mut Cpu, slot: u8, value: u64) {
        cpu.regs[(slot & 31) as usize] = value;
    }

    #[inline(always)]
    fn load<D>(engine: &mut Engine<D>, address: u64) -> Result<u64, Trap> {
        Ok(u64::from_le_bytes(engine.read(address)?))
    }

    #[inline(always)]
    fn store<D>(engine: &mut Engine<D>, address: u64, value: u64) -> Outcome {
        engine.write(address, value.to_le_bytes(), value)
    }
}

pub(crate) trait Source: 'static {
    const REGISTER: bool = false;

    fn read<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap>;
}

pub(crate) struct FromRegister;
pub(crate) struct FromImmediate;
pub(crate) struct FromMemory;

impl Source for FromRegister {
    const REGISTER: bool = true;

    #[inline(always)]
    fn read<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap> {
        Ok(W::register(&engine.cpu, op.second))
    }
}

impl Source for FromImmediate {
    #[inline(always)]
    fn read<D, W: Width>(_: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap> {
        Ok(op.immediate & W::MASK)
    }
}

impl Source for FromMemory {
    #[inline(always)]
    fn read<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>) -> Result<u64, Trap> {
        let address = engine.linear(op);
        W::load(engine, address)
    }
}

pub(crate) trait Place: 'static {
    const MEMORY: bool = false;

    fn locate<D>(engine: &Engine<D>, op: &Op<D>) -> u64;
    fn read<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>, location: u64) -> Result<u64, Trap>;
    fn write<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>, location: u64, value: u64)
        -> Outcome;
}

pub(crate) struct InRegister;
pub(crate) struct InMemory;

impl Place for InRegister {
    #[inline(always)]
    fn locate<D>(_: &Engine<D>, _: &Op<D>) -> u64 {
        0
    }

    #[inline(always)]
    fn read<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>, _: u64) -> Result<u64, Trap> {
        Ok(W::register(&engine.cpu, op.first))
    }

    #[inline(always)]
    fn write<D, W: Width>(engine: &mut Engine<D>, op: &Op<D>, _: u64, value: u64) -> Outcome {
        W::set_register(&mut engine.cpu, op.first, value);
        Ok(())
    }
}

impl Place for InMemory {
    const MEMORY: bool = true;

    #[inline(always)]
    fn locate<D>(engine: &Engine<D>, op: &Op<D>) -> u64 {
        engine.linear(op)
    }

    #[inline(always)]
    fn read<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>, location: u64) -> Result<u64, Trap> {
        W::load(engine, location)
    }

    #[inline(always)]
    fn write<D, W: Width>(engine: &mut Engine<D>, _: &Op<D>, location: u64, value: u64) -> Outcome {
        W::store(engine, location, value)
    }
}
