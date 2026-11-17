use iced_x86::{Code, Instruction, Mnemonic, OpKind};

use crate::engine::block::{Handler, Op};
use crate::execute::control::{
    call, call_far, call_to, interrupt_return, jump, jump_far, jump_if, jump_to, loop_count, ret,
    ret_far,
};
use crate::execute::operand::{FromImmediate, FromMemory, FromRegister, W16, W32, W64, W8};
use crate::execute::translate::operand::{by_source, by_width, condition, Kind};
use crate::execute::translate::Flow;

pub(super) fn select<D>(
    instruction: &Instruction,
    bits: u32,
    kinds: [Kind; 3],
    size: u32,
    op: &mut Op<D>,
) -> Option<(Handler<D>, Flow)> {
    let [first, ..] = kinds;
    let stack = if bits == 64 { 64 } else { 32 };
    let mnemonic = instruction.mnemonic();
    let run: Handler<D> = match mnemonic {
        Mnemonic::Jo
        | Mnemonic::Jno
        | Mnemonic::Jb
        | Mnemonic::Jae
        | Mnemonic::Je
        | Mnemonic::Jne
        | Mnemonic::Jbe
        | Mnemonic::Ja
        | Mnemonic::Js
        | Mnemonic::Jns
        | Mnemonic::Jp
        | Mnemonic::Jnp
        | Mnemonic::Jl
        | Mnemonic::Jge
        | Mnemonic::Jle
        | Mnemonic::Jg => {
            op.extra = condition(instruction);
            op.immediate = instruction.near_branch_target();
            jump_if::<D>
        }
        Mnemonic::Jmp | Mnemonic::Call => {
            let calling = mnemonic == Mnemonic::Call;
            let far_memory =
                instruction.is_jmp_far_indirect() || instruction.is_call_far_indirect();
            match instruction.op0_kind() {
                OpKind::NearBranch64 | OpKind::NearBranch32 => {
                    op.immediate = instruction.near_branch_target();
                    if calling {
                        by_width!(stack, call)
                    } else {
                        jump::<D>
                    }
                }
                OpKind::FarBranch32 => {
                    op.immediate = u64::from(instruction.far_branch_selector()) << 32
                        | u64::from(instruction.far_branch32());
                    if calling {
                        call_far::<D, W32>
                    } else {
                        jump_far::<D, W32>
                    }
                }
                OpKind::Memory if far_memory => {
                    op.extra = 1;
                    let size = instruction.memory_size().size() as u32 * 8 - 16;
                    if calling {
                        by_width!(size, call_far)
                    } else {
                        by_width!(size, jump_far)
                    }
                }
                _ => {
                    op.second = op.first;
                    if calling {
                        by_source!(first, size, call_to)
                    } else {
                        by_source!(first, size, jump_to)
                    }
                }
            }
        }
        Mnemonic::Ret | Mnemonic::Retf => match instruction.code() {
            Code::Retnq | Code::Retnq_imm16 => ret::<D, W64>,
            Code::Retnd | Code::Retnd_imm16 => ret::<D, W32>,
            Code::Retfq | Code::Retfq_imm16 => ret_far::<D, W64>,
            Code::Retfd | Code::Retfd_imm16 => ret_far::<D, W32>,
            _ => return None,
        },
        Mnemonic::Iretq => interrupt_return::<D, W64>,
        Mnemonic::Iretd => interrupt_return::<D, W32>,
        Mnemonic::Loop | Mnemonic::Loope | Mnemonic::Loopne | Mnemonic::Jrcxz | Mnemonic::Jecxz => {
            op.immediate = instruction.near_branch_target();
            let narrow = matches!(
                instruction.code(),
                Code::Loop_rel8_64_ECX
                    | Code::Loop_rel8_32_ECX
                    | Code::Loope_rel8_64_ECX
                    | Code::Loope_rel8_32_ECX
                    | Code::Loopne_rel8_64_ECX
                    | Code::Loopne_rel8_32_ECX
                    | Code::Jecxz_rel8_64
                    | Code::Jecxz_rel8_32
            );
            let wide = matches!(
                instruction.code(),
                Code::Loop_rel8_64_RCX
                    | Code::Loope_rel8_64_RCX
                    | Code::Loopne_rel8_64_RCX
                    | Code::Jrcxz_rel8_64
            );
            let count = match (narrow, wide) {
                (true, _) => 32,
                (_, true) => 64,
                _ => return None,
            };
            match mnemonic {
                Mnemonic::Loop => by_width!(count, loop_count, 1),
                Mnemonic::Loope => by_width!(count, loop_count, 2),
                Mnemonic::Loopne => by_width!(count, loop_count, 3),
                _ => by_width!(count, loop_count, 0),
            }
        }
        _ => return None,
    };
    Some((run, Flow::Jump))
}
