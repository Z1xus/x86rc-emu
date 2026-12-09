use iced_x86::{Code, Instruction, Mnemonic, OpAccess, OpKind, Register, RflagsBits};

const ARITHMETIC: u32 = RflagsBits::OF
    | RflagsBits::SF
    | RflagsBits::ZF
    | RflagsBits::AF
    | RflagsBits::CF
    | RflagsBits::PF;

pub(super) fn high_byte(register: Register) -> bool {
    matches!(
        register,
        Register::AH | Register::CH | Register::DH | Register::BH
    )
}

pub(super) fn writes(access: OpAccess) -> bool {
    matches!(
        access,
        OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
    )
}

pub(super) fn absolute_form(code: Code) -> bool {
    matches!(
        code,
        Code::Mov_AL_moffs8
            | Code::Mov_AX_moffs16
            | Code::Mov_EAX_moffs32
            | Code::Mov_RAX_moffs64
            | Code::Mov_moffs8_AL
            | Code::Mov_moffs16_AX
            | Code::Mov_moffs32_EAX
            | Code::Mov_moffs64_RAX
    )
}

fn may_keep_flags(instruction: &Instruction) -> bool {
    use Mnemonic as M;
    let shifts = matches!(
        instruction.mnemonic(),
        M::Shl | M::Sal | M::Shr | M::Sar | M::Rol | M::Ror | M::Rcl | M::Rcr | M::Shld | M::Shrd
    );
    shifts
        && match instruction.op_kind(instruction.op_count() - 1) {
            OpKind::Immediate8 => instruction.immediate8() & 0x1F == 0,
            _ => true,
        }
}

pub(super) fn flags_needed(instructions: &[Option<Instruction>]) -> Vec<bool> {
    let mut live = ARITHMETIC;
    let mut before = vec![true; instructions.len()];
    for (slot, instruction) in before.iter_mut().zip(instructions).rev() {
        if let Some(instruction) = instruction {
            let killed = if may_keep_flags(instruction) {
                0
            } else {
                instruction.rflags_modified()
            };
            live = (instruction.rflags_read() | (live & !killed)) & ARITHMETIC;
        }
        *slot = live != 0;
    }
    before
}
