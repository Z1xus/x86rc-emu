use iced_x86::{Instruction, Mnemonic};

use crate::engine::block::{Handler, Op};
use crate::execute::arithmetic::binary::{
    binary, decrement, increment, invert, negate, Adc, Add, And, Binary, Cmp, Or, Sbb, Sub, Test,
    Xor,
};
use crate::execute::arithmetic::bit::{bit_scan, bit_test, byte_swap};
use crate::execute::arithmetic::condition::{move_condition, set_condition};
use crate::execute::arithmetic::divide::{divide, divide_signed};
use crate::execute::arithmetic::exchange::{compare_exchange, exchange_add};
use crate::execute::arithmetic::multiply::{multiply, multiply_into, multiply_signed};
use crate::execute::operand::{
    FromImmediate, FromMemory, FromRegister, InMemory, InRegister, W16, W32, W64, W8,
};
use crate::execute::translate::operand::{by_place, by_source, by_width, condition, Kind};
use crate::execute::translate::Flow;

fn binary_handler<D, F: Binary>(bits: u32, first: Kind, second: Kind) -> Option<Handler<D>> {
    Some(match (first, second) {
        (Kind::Register, Kind::Register) => by_width!(bits, binary, F, InRegister, FromRegister),
        (Kind::Register, Kind::Immediate) => by_width!(bits, binary, F, InRegister, FromImmediate),
        (Kind::Register, Kind::Memory) => by_width!(bits, binary, F, InRegister, FromMemory),
        (Kind::Memory, Kind::Register) => by_width!(bits, binary, F, InMemory, FromRegister),
        (Kind::Memory, Kind::Immediate) => by_width!(bits, binary, F, InMemory, FromImmediate),
        _ => return None,
    })
}

fn bit_test_handler<D, const KIND: u8>(bits: u32, place: Kind, index: Kind) -> Option<Handler<D>> {
    if bits == 8 {
        return None;
    }
    Some(match (place, index) {
        (Kind::Register, Kind::Immediate) => {
            by_width!(bits, bit_test, InRegister, FromImmediate, KIND)
        }
        (Kind::Register, Kind::Register) => {
            by_width!(bits, bit_test, InRegister, FromRegister, KIND)
        }
        (Kind::Memory, Kind::Immediate) => by_width!(bits, bit_test, InMemory, FromImmediate, KIND),
        (Kind::Memory, Kind::Register) => by_width!(bits, bit_test, InMemory, FromRegister, KIND),
        _ => return None,
    })
}

pub(super) fn select<D>(
    instruction: &Instruction,
    kinds: [Kind; 3],
    size: u32,
    op: &mut Op<D>,
) -> Option<(Handler<D>, Flow)> {
    let [first, second, _] = kinds;
    let mnemonic = instruction.mnemonic();
    let run: Handler<D> = match mnemonic {
        Mnemonic::Add => binary_handler::<D, Add>(size, first, second)?,
        Mnemonic::Adc => binary_handler::<D, Adc>(size, first, second)?,
        Mnemonic::Sub => binary_handler::<D, Sub>(size, first, second)?,
        Mnemonic::Sbb => binary_handler::<D, Sbb>(size, first, second)?,
        Mnemonic::Cmp => binary_handler::<D, Cmp>(size, first, second)?,
        Mnemonic::And => binary_handler::<D, And>(size, first, second)?,
        Mnemonic::Or => binary_handler::<D, Or>(size, first, second)?,
        Mnemonic::Xor => binary_handler::<D, Xor>(size, first, second)?,
        Mnemonic::Test => binary_handler::<D, Test>(size, first, second)?,
        Mnemonic::Inc => by_place!(first, size, increment),
        Mnemonic::Dec => by_place!(first, size, decrement),
        Mnemonic::Neg => by_place!(first, size, negate),
        Mnemonic::Not => by_place!(first, size, invert),
        Mnemonic::Bt => bit_test_handler::<D, 0>(size, first, second)?,
        Mnemonic::Bts => bit_test_handler::<D, 1>(size, first, second)?,
        Mnemonic::Btr => bit_test_handler::<D, 2>(size, first, second)?,
        Mnemonic::Btc => bit_test_handler::<D, 3>(size, first, second)?,
        Mnemonic::Bsf if second != Kind::Immediate => by_source!(second, size, bit_scan, false),
        Mnemonic::Bsr if second != Kind::Immediate => by_source!(second, size, bit_scan, true),
        Mnemonic::Mul | Mnemonic::Div | Mnemonic::Idiv if first != Kind::Immediate => {
            op.second = op.first;
            match mnemonic {
                Mnemonic::Mul => by_source!(first, size, multiply),
                Mnemonic::Div => by_source!(first, size, divide),
                _ => by_source!(first, size, divide_signed),
            }
        }
        Mnemonic::Imul if instruction.op_count() == 1 => {
            op.second = op.first;
            by_source!(first, size, multiply_signed)
        }
        Mnemonic::Imul if size != 8 && second != Kind::Immediate => {
            if instruction.op_count() == 3 {
                by_source!(second, size, multiply_into, true)
            } else {
                by_source!(second, size, multiply_into, false)
            }
        }
        Mnemonic::Bswap if size >= 16 => by_width!(size, byte_swap),
        Mnemonic::Xadd => by_place!(first, size, exchange_add),
        Mnemonic::Cmpxchg => by_place!(first, size, compare_exchange),
        Mnemonic::Cmovo
        | Mnemonic::Cmovno
        | Mnemonic::Cmovb
        | Mnemonic::Cmovae
        | Mnemonic::Cmove
        | Mnemonic::Cmovne
        | Mnemonic::Cmovbe
        | Mnemonic::Cmova
        | Mnemonic::Cmovs
        | Mnemonic::Cmovns
        | Mnemonic::Cmovp
        | Mnemonic::Cmovnp
        | Mnemonic::Cmovl
        | Mnemonic::Cmovge
        | Mnemonic::Cmovle
        | Mnemonic::Cmovg
            if second != Kind::Immediate =>
        {
            op.extra = condition(instruction);
            by_source!(second, size, move_condition)
        }
        Mnemonic::Seto
        | Mnemonic::Setno
        | Mnemonic::Setb
        | Mnemonic::Setae
        | Mnemonic::Sete
        | Mnemonic::Setne
        | Mnemonic::Setbe
        | Mnemonic::Seta
        | Mnemonic::Sets
        | Mnemonic::Setns
        | Mnemonic::Setp
        | Mnemonic::Setnp
        | Mnemonic::Setl
        | Mnemonic::Setge
        | Mnemonic::Setle
        | Mnemonic::Setg => {
            op.extra = condition(instruction);
            match first {
                Kind::Register => set_condition::<D, InRegister>,
                Kind::Memory => set_condition::<D, InMemory>,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((run, Flow::Next))
}
