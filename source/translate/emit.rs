use iced_x86::{Code, Encoder, Instruction, MemoryOperand, Register};

pub(crate) const ENGINE: u64 = 0;
pub(crate) const EVICTED_VALUE: u64 = 8;
pub(crate) const FLAGS: u64 = 16;
pub(crate) const SYSTEM_FLAGS: u64 = 24;
pub(crate) const REASON: u64 = 32;
pub(crate) const ORIGIN: u64 = 40;
pub(crate) const TARGET: u64 = 48;
pub(crate) const PARKED_FLAGS: u64 = 56;
pub(crate) const PARKED_RAX: u64 = 64;
pub(crate) const NEXT_CODE: u64 = 72;
pub(crate) const ADDRESS: u64 = 80;
pub(crate) const REQUEST: u64 = 88;
pub(crate) const PAGES: u64 = 96;
pub(crate) const TARGETS: u64 = 104;
pub(crate) const SAVED: u64 = 112;
pub(crate) const PUSHED_FLAGS: u64 = 240;
pub(crate) const STATE_SIZE: u64 = 256;

pub(crate) const STACK: usize = 4;
pub(crate) const EVICTED: usize = 14;
pub(crate) const GUEST_STACK: Register = Register::R14;

pub(crate) const ABOVE_OR_EQUAL: u8 = 3;
pub(crate) const EQUAL: u8 = 4;
pub(crate) const NOT_EQUAL: u8 = 5;
pub(crate) const ABOVE: u8 = 7;
pub(crate) const JUMP_BYTES: i32 = 5;

const JUMP: u8 = 0xE9;
const CALL: u8 = 0xE8;
const JUMP_IF: [u8; 2] = [0x0F, 0x80];
const LAHF_SETO_AL: [u8; 4] = [0x9F, 0x0F, 0x90, 0xC0];
const ADD_AL_SAHF: [u8; 3] = [0x04, 0x7F, 0x9E];
const PATCH_PADDING: u8 = 0x3E;
const PATCH_ALIGNMENT: u64 = 4;

pub(crate) struct Unencodable;

pub(crate) type Emitted<T = ()> = Result<T, Unencodable>;

pub(crate) struct Emitter {
    encoder: Encoder,
    base: u64,
    state: u64,
    pub bytes: Vec<u8>,
}

pub(crate) fn at(base: Register, displacement: i64) -> MemoryOperand {
    MemoryOperand::with_base_displ(base, displacement)
}

pub(crate) fn full_register(slot: usize) -> Register {
    Register::RAX + slot as u32
}

impl Emitter {
    pub fn new(base: u64, state: u64) -> Emitter {
        Emitter {
            encoder: Encoder::new(64),
            base,
            state,
            bytes: Vec::new(),
        }
    }

    pub fn position(&self) -> u64 {
        self.base + self.bytes.len() as u64
    }

    pub fn append(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub fn encode(&mut self, instruction: &Instruction) -> Emitted {
        self.encoder
            .encode(instruction, self.position())
            .map_err(|_| Unencodable)?;
        let mut encoded = self.encoder.take_buffer();
        self.bytes.extend_from_slice(&encoded);
        encoded.clear();
        self.encoder.set_buffer(encoded);
        Ok(())
    }

    pub fn state(&self, offset: u64) -> MemoryOperand {
        MemoryOperand::with_base_displ(Register::RIP, (self.state + offset) as i64)
    }

    pub fn saved(&self, register: Register) -> MemoryOperand {
        self.state(SAVED + 8 * register.number() as u64)
    }

    pub fn load(&mut self, register: Register, memory: MemoryOperand) -> Emitted {
        let code = match register.size() {
            8 => Code::Mov_r64_rm64,
            4 => Code::Mov_r32_rm32,
            2 => Code::Mov_r16_rm16,
            _ => Code::Mov_r8_rm8,
        };
        self.with_memory(code, register, memory)
    }

    pub fn store(&mut self, memory: MemoryOperand, register: Register) -> Emitted {
        let code = match register.size() {
            8 => Code::Mov_rm64_r64,
            4 => Code::Mov_rm32_r32,
            2 => Code::Mov_rm16_r16,
            _ => Code::Mov_rm8_r8,
        };
        self.encode(&Instruction::with2(code, memory, register).map_err(|_| Unencodable)?)
    }

    pub fn save(&mut self, register: Register) -> Emitted {
        self.store(self.saved(register), register)
    }

    pub fn recover(&mut self, register: Register) -> Emitted {
        self.load(register, self.saved(register))
    }

    pub fn set_state(&mut self, offset: u64, value: u32) -> Emitted {
        let memory = self.state(offset);
        self.encode(
            &Instruction::with2(Code::Mov_rm32_imm32, memory, value).map_err(|_| Unencodable)?,
        )
    }

    pub fn immediate(&mut self, register: Register, value: u64) -> Emitted {
        self.encode(
            &Instruction::with2(Code::Mov_r64_imm64, register, value).map_err(|_| Unencodable)?,
        )
    }

    pub fn effective(&mut self, register: Register, memory: MemoryOperand) -> Emitted {
        self.with_memory(Code::Lea_r64_m, register, memory)
    }

    pub fn copy(&mut self, target: Register, source: Register) -> Emitted {
        let code = if target.size() == 8 {
            Code::Mov_r64_rm64
        } else {
            Code::Mov_r32_rm32
        };
        self.with_register(code, target, source)
    }

    pub fn plain(&mut self, code: Code) -> Emitted {
        self.encode(&Instruction::with(code))
    }

    pub fn on_register(&mut self, code: Code, register: Register) -> Emitted {
        self.encode(&Instruction::with1(code, register).map_err(|_| Unencodable)?)
    }

    pub fn on_memory(&mut self, code: Code, memory: MemoryOperand) -> Emitted {
        self.encode(&Instruction::with1(code, memory).map_err(|_| Unencodable)?)
    }

    pub fn with_register(&mut self, code: Code, first: Register, second: Register) -> Emitted {
        self.encode(&Instruction::with2(code, first, second).map_err(|_| Unencodable)?)
    }

    pub fn with_memory(
        &mut self,
        code: Code,
        register: Register,
        memory: MemoryOperand,
    ) -> Emitted {
        self.encode(&Instruction::with2(code, register, memory).map_err(|_| Unencodable)?)
    }

    pub fn with_immediate(&mut self, code: Code, register: Register, value: i32) -> Emitted {
        self.encode(&Instruction::with2(code, register, value).map_err(|_| Unencodable)?)
    }

    pub fn memory_immediate(&mut self, code: Code, memory: MemoryOperand, value: i32) -> Emitted {
        self.encode(&Instruction::with2(code, memory, value).map_err(|_| Unencodable)?)
    }

    pub fn capture_flags(&mut self) -> Emitted {
        self.store(self.state(PARKED_RAX), Register::RAX)?;
        self.append(&LAHF_SETO_AL);
        self.store(self.state(PARKED_FLAGS), Register::AX)
    }

    pub fn release_flags(&mut self) -> Emitted {
        self.load(Register::AX, self.state(PARKED_FLAGS))?;
        self.append(&ADD_AL_SAHF);
        self.load(Register::RAX, self.state(PARKED_RAX))
    }

    pub fn park_flags(&mut self) -> Emitted {
        self.capture_flags()?;
        self.load(Register::RAX, self.state(PARKED_RAX))
    }

    pub fn unpark_flags(&mut self) -> Emitted {
        self.store(self.state(PARKED_RAX), Register::RAX)?;
        self.release_flags()
    }

    pub fn jump(&mut self) -> usize {
        self.append(&[JUMP, 0, 0, 0, 0]);
        self.bytes.len() - 4
    }

    pub fn jump_if(&mut self, condition: u8) -> usize {
        self.append(&[JUMP_IF[0], JUMP_IF[1] | condition, 0, 0, 0, 0]);
        self.bytes.len() - 4
    }

    fn align_operand(&mut self, opcode: u64) {
        while !(self.position() + opcode).is_multiple_of(PATCH_ALIGNMENT) {
            self.append(&[PATCH_PADDING]);
        }
    }

    pub fn patchable_jump(&mut self) -> usize {
        self.align_operand(1);
        self.jump()
    }

    pub fn patchable_jump_if(&mut self, condition: u8) -> usize {
        self.align_operand(2);
        self.jump_if(condition)
    }

    pub fn call(&mut self, target: u64) {
        self.append(&[CALL, 0, 0, 0, 0]);
        self.bind(self.bytes.len() - 4, target);
    }

    pub fn jump_to(&mut self, target: u64) {
        let patch = self.jump();
        self.bind(patch, target);
    }

    pub fn bind(&mut self, patch: usize, target: u64) {
        let relative = target.wrapping_sub(self.base + patch as u64 + 4) as u32;
        self.bytes[patch..patch + 4].copy_from_slice(&relative.to_le_bytes());
    }

    pub fn bind_here(&mut self, patch: usize) {
        self.bind(patch, self.position());
    }
}
