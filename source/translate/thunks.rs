use std::mem::offset_of;

use iced_x86::{Code, MemoryOperand, Register};

use crate::arch::cpu::Cpu;
use crate::engine::Engine;
use crate::translate::emit::{
    at, full_register, Emitted, Emitter, ABOVE, ENGINE, EQUAL, EVICTED, EVICTED_VALUE, FLAGS,
    GUEST_STACK, JUMP_BYTES, NEXT_CODE, NOT_EQUAL, ORIGIN, PARKED_RAX, REASON, STACK, TARGET,
    TARGETS,
};
use crate::translate::exits::{TARGET_BYTES, TARGET_SLOTS};
use crate::translate::host;
use crate::translate::{COMPUTED, PROCEED_PAST};

const CALL_FRAME: i64 = 40;
const SAVED_REGISTERS: [Register; 8] = [
    Register::RBX,
    Register::RBP,
    Register::RDI,
    Register::RSI,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

pub(crate) struct Thunks {
    pub start: u64,
    pub leave: u64,
    pub interpret: u64,
    pub page: u64,
    pub computed: u64,
    pub unknown: u64,
}

fn transfer_registers(
    emitter: &mut Emitter,
    registers: i64,
    transfer: fn(&mut Emitter, MemoryOperand, Register) -> Emitted,
) -> Emitted {
    for slot in (1..16).filter(|slot| *slot != EVICTED) {
        let host = if slot == STACK {
            GUEST_STACK
        } else {
            full_register(slot)
        };
        transfer(
            emitter,
            at(Register::RAX, registers + 8 * slot as i64),
            host,
        )?;
    }
    Ok(())
}

fn store_cpu(emitter: &mut Emitter, registers: i64) -> Emitted {
    let evicted = at(Register::RAX, registers + 8 * EVICTED as i64);
    emitter.store(emitter.state(PARKED_RAX), Register::RAX)?;
    emitter.load(Register::RAX, emitter.state(ENGINE))?;
    transfer_registers(emitter, registers, Emitter::store)?;
    emitter.load(Register::RCX, emitter.state(EVICTED_VALUE))?;
    emitter.store(evicted, Register::RCX)?;
    emitter.load(Register::RCX, emitter.state(PARKED_RAX))?;
    emitter.store(at(Register::RAX, registers), Register::RCX)?;
    emitter.plain(Code::Pushfq)?;
    emitter.on_memory(Code::Pop_rm64, emitter.state(FLAGS))?;
    emitter.plain(Code::Cld)
}

fn load_cpu(emitter: &mut Emitter, registers: i64) -> Emitted {
    let evicted = at(Register::RAX, registers + 8 * EVICTED as i64);
    emitter.load(Register::RAX, emitter.state(ENGINE))?;
    emitter.load(Register::RCX, evicted)?;
    emitter.store(emitter.state(EVICTED_VALUE), Register::RCX)?;
    transfer_registers(emitter, registers, |emitter, memory, register| {
        emitter.load(register, memory)
    })?;
    emitter.on_memory(Code::Push_rm64, emitter.state(FLAGS))?;
    emitter.plain(Code::Popfq)?;
    emitter.load(Register::RAX, at(Register::RAX, registers))
}

fn call_engine(emitter: &mut Emitter, helper: u64) -> Emitted {
    emitter.effective(Register::RSP, at(Register::RSP, -CALL_FRAME))?;
    emitter.load(Register::RCX, emitter.state(ENGINE))?;
    emitter.load(Register::EDX, emitter.state(ORIGIN))?;
    emitter.load(Register::R8D, emitter.state(ORIGIN + 4))?;
    emitter.immediate(Register::RAX, helper)?;
    emitter.on_register(Code::Call_rm64, Register::RAX)?;
    emitter.effective(Register::RSP, at(Register::RSP, CALL_FRAME))
}

fn computed_jump(emitter: &mut Emitter, unknown: u64) -> Emitted {
    emitter.capture_flags()?;
    emitter.save(Register::RCX)?;
    emitter.load(Register::RAX, emitter.state(TARGET))?;
    emitter.copy(Register::ECX, Register::EAX)?;
    emitter.with_immediate(Code::And_rm32_imm32, Register::ECX, TARGET_SLOTS as i32 - 1)?;
    emitter.with_immediate(
        Code::Shl_rm64_imm8,
        Register::RCX,
        TARGET_BYTES.trailing_zeros() as i32,
    )?;
    emitter.with_memory(Code::Add_r64_rm64, Register::RCX, emitter.state(TARGETS))?;
    emitter.with_memory(Code::Cmp_r64_rm64, Register::RAX, at(Register::RCX, 0))?;
    let absent = emitter.jump_if(NOT_EQUAL);
    emitter.load(Register::RCX, at(Register::RCX, 8))?;
    emitter.store(emitter.state(NEXT_CODE), Register::RCX)?;
    emitter.recover(Register::RCX)?;
    emitter.release_flags()?;
    emitter.on_memory(Code::Jmp_rm64, emitter.state(NEXT_CODE))?;
    emitter.bind_here(absent);
    emitter.recover(Register::RCX)?;
    emitter.release_flags()?;
    emitter.jump_to(unknown);
    Ok(())
}

pub(crate) fn build<D>(emitter: &mut Emitter) -> Emitted<Thunks> {
    let registers = (offset_of!(Engine<D>, cpu) + offset_of!(Cpu, regs)) as i64;
    let start = emitter.position();
    for register in SAVED_REGISTERS {
        emitter.on_register(Code::Push_r64, register)?;
    }
    emitter.effective(Register::RSP, at(Register::RSP, -CALL_FRAME))?;
    emitter.store(emitter.state(ENGINE), Register::RCX)?;
    emitter.store(emitter.state(NEXT_CODE), Register::RDX)?;
    load_cpu(emitter, registers)?;
    emitter.on_memory(Code::Jmp_rm64, emitter.state(NEXT_CODE))?;

    let leave = emitter.position();
    store_cpu(emitter, registers)?;
    let finish = emitter.position();
    emitter.effective(Register::RSP, at(Register::RSP, CALL_FRAME))?;
    for register in SAVED_REGISTERS.into_iter().rev() {
        emitter.on_register(Code::Pop_r64, register)?;
    }
    emitter.plain(Code::Retnq)?;
    let abandon = emitter.position();
    emitter.effective(Register::RSP, at(Register::RSP, 8))?;
    emitter.jump_to(finish);

    let interpret = emitter.position();
    store_cpu(emitter, registers)?;
    call_engine(emitter, host::interpret::<D> as *const () as u64)?;
    emitter.with_register(Code::Test_rm32_r32, Register::EAX, Register::EAX)?;
    let abandoned = emitter.jump_if(NOT_EQUAL);
    emitter.bind(abandoned, abandon);
    load_cpu(emitter, registers)?;
    emitter.plain(Code::Retnq)?;

    let page = emitter.position();
    store_cpu(emitter, registers)?;
    call_engine(emitter, host::page::<D> as *const () as u64)?;
    emitter.with_immediate(Code::Cmp_rm32_imm8, Register::EAX, PROCEED_PAST as i32)?;
    let past = emitter.jump_if(EQUAL);
    let abandoned = emitter.jump_if(ABOVE);
    emitter.bind(abandoned, abandon);
    load_cpu(emitter, registers)?;
    emitter.plain(Code::Retnq)?;
    emitter.bind_here(past);
    emitter.memory_immediate(Code::Add_rm64_imm8, at(Register::RSP, 0), JUMP_BYTES)?;
    load_cpu(emitter, registers)?;
    emitter.plain(Code::Retnq)?;

    let unknown = emitter.position();
    emitter.set_state(REASON, COMPUTED)?;
    emitter.jump_to(leave);

    let computed = emitter.position();
    computed_jump(emitter, unknown)?;
    Ok(Thunks {
        start,
        leave,
        interpret,
        page,
        computed,
        unknown,
    })
}
