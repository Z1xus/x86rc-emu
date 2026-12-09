use iced_x86::Mnemonic;

use crate::arch::cpu::RCX;
use crate::assign::operand::{by_width, Kind};
use crate::assign::Flow;
use crate::engine::block::{Handler, Op};
use crate::interpret::operand::{
    FromImmediate, FromRegister, InMemory, InRegister, W16, W32, W64, W8,
};
use crate::interpret::shift::{
    double_shift, shift, ROTATE_CARRY_LEFT, ROTATE_CARRY_RIGHT, ROTATE_LEFT, ROTATE_RIGHT,
    SHIFT_ARITHMETIC, SHIFT_LEFT, SHIFT_RIGHT,
};

fn shift_handler<D, const KIND: u8>(bits: u32, place: Kind, count: Kind) -> Option<Handler<D>> {
    Some(match (place, count) {
        (Kind::Register, Kind::Immediate) => {
            by_width!(bits, shift, InRegister, FromImmediate, KIND)
        }
        (Kind::Register, Kind::Register) => by_width!(bits, shift, InRegister, FromRegister, KIND),
        (Kind::Memory, Kind::Immediate) => by_width!(bits, shift, InMemory, FromImmediate, KIND),
        (Kind::Memory, Kind::Register) => by_width!(bits, shift, InMemory, FromRegister, KIND),
        _ => return None,
    })
}

fn double_shift_handler<D, const RIGHT: bool>(
    bits: u32,
    place: Kind,
    count: Kind,
) -> Option<Handler<D>> {
    if bits == 8 {
        return None;
    }
    Some(match (place, count) {
        (Kind::Register, Kind::Immediate) => {
            by_width!(bits, double_shift, InRegister, FromImmediate, RIGHT)
        }
        (Kind::Register, Kind::Register) => {
            by_width!(bits, double_shift, InRegister, FromRegister, RIGHT)
        }
        (Kind::Memory, Kind::Immediate) => {
            by_width!(bits, double_shift, InMemory, FromImmediate, RIGHT)
        }
        (Kind::Memory, Kind::Register) => {
            by_width!(bits, double_shift, InMemory, FromRegister, RIGHT)
        }
        _ => return None,
    })
}

pub(super) fn assign<D>(
    mnemonic: Mnemonic,
    kinds: [Kind; 3],
    size: u32,
    op: &mut Op<D>,
) -> Option<(Handler<D>, Flow)> {
    let [first, second, third] = kinds;
    let run: Handler<D> = match mnemonic {
        Mnemonic::Shl | Mnemonic::Sal => shift_handler::<D, SHIFT_LEFT>(size, first, second)?,
        Mnemonic::Shr => shift_handler::<D, SHIFT_RIGHT>(size, first, second)?,
        Mnemonic::Sar => shift_handler::<D, SHIFT_ARITHMETIC>(size, first, second)?,
        Mnemonic::Rol => shift_handler::<D, ROTATE_LEFT>(size, first, second)?,
        Mnemonic::Ror => shift_handler::<D, ROTATE_RIGHT>(size, first, second)?,
        Mnemonic::Rcl => shift_handler::<D, ROTATE_CARRY_LEFT>(size, first, second)?,
        Mnemonic::Rcr => shift_handler::<D, ROTATE_CARRY_RIGHT>(size, first, second)?,
        Mnemonic::Shld | Mnemonic::Shrd => {
            op.extra = op.second;
            op.second = RCX;
            if mnemonic == Mnemonic::Shrd {
                double_shift_handler::<D, true>(size, first, third)?
            } else {
                double_shift_handler::<D, false>(size, first, third)?
            }
        }
        _ => return None,
    };
    Some((run, Flow::Next))
}
