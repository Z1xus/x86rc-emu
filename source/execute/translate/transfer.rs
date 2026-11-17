use iced_x86::{Code, Instruction, Mnemonic, OpKind};

use crate::engine::block::{Handler, Op};
use crate::execute::operand::{
    FromImmediate, FromMemory, FromRegister, InMemory, InRegister, W16, W32, W64, W8,
};
use crate::execute::transfer::{
    exchange, extend, extend_accumulator, extend_into_data, leave, load_address, load_segment,
    pop_all, pop_flags, pop_value, push_all, push_flags, push_value, store_segment, transfer,
};
use crate::execute::translate::operand::{
    by_place, by_source, by_width, segment_index, width, Kind,
};
use crate::execute::translate::Flow;

fn transfer_handler<D>(bits: u32, first: Kind, second: Kind) -> Option<Handler<D>> {
    Some(match (first, second) {
        (Kind::Register, Kind::Register) => by_width!(bits, transfer, InRegister, FromRegister),
        (Kind::Register, Kind::Immediate) => by_width!(bits, transfer, InRegister, FromImmediate),
        (Kind::Register, Kind::Memory) => by_width!(bits, transfer, InRegister, FromMemory),
        (Kind::Memory, Kind::Register) => by_width!(bits, transfer, InMemory, FromRegister),
        (Kind::Memory, Kind::Immediate) => by_width!(bits, transfer, InMemory, FromImmediate),
        _ => return None,
    })
}

fn extend_handler<D, const SIGNED: bool>(to: u32, from: u32, source: Kind) -> Option<Handler<D>> {
    macro_rules! pick {
        ($to:ty, $from:ty) => {
            match source {
                Kind::Register => extend::<D, $to, $from, FromRegister, SIGNED> as Handler<D>,
                Kind::Memory => extend::<D, $to, $from, FromMemory, SIGNED>,
                _ => return None,
            }
        };
    }
    Some(match (to, from) {
        (16, 8) => pick!(W16, W8),
        (32, 8) => pick!(W32, W8),
        (64, 8) => pick!(W64, W8),
        (16, 16) => pick!(W16, W16),
        (32, 16) => pick!(W32, W16),
        (64, 16) => pick!(W64, W16),
        (32, 32) => pick!(W32, W32),
        (64, 32) => pick!(W64, W32),
        _ => return None,
    })
}

pub(super) fn select<D>(
    instruction: &Instruction,
    bits: u32,
    kinds: [Kind; 3],
    size: u32,
    op: &mut Op<D>,
) -> Option<(Handler<D>, Flow)> {
    let [first, second, _] = kinds;
    let stack = if bits == 64 { 64 } else { 32 };
    let mnemonic = instruction.mnemonic();
    let mut flow = Flow::Next;
    let run: Handler<D> = match mnemonic {
        Mnemonic::Mov => {
            let source = (instruction.op_kind(1) == OpKind::Register)
                .then(|| segment_index(instruction.op1_register()))
                .flatten();
            let target = (instruction.op_kind(0) == OpKind::Register)
                .then(|| segment_index(instruction.op0_register()))
                .flatten();
            if let Some(segment) = source {
                op.extra = segment;
                match first {
                    Kind::Register => by_width!(size, store_segment, InRegister),
                    Kind::Memory => store_segment::<D, W16, InMemory>,
                    _ => return None,
                }
            } else if let Some(segment) = target {
                op.extra = segment;
                flow = Flow::End;
                match second {
                    Kind::Register => load_segment::<D, FromRegister>,
                    Kind::Memory => load_segment::<D, FromMemory>,
                    _ => return None,
                }
            } else {
                transfer_handler::<D>(size, first, second)?
            }
        }
        Mnemonic::Movzx => extend_handler::<D, false>(size, width(instruction, 1), second)?,
        Mnemonic::Movsx | Mnemonic::Movsxd => {
            extend_handler::<D, true>(size, width(instruction, 1), second)?
        }
        Mnemonic::Lea => by_width!(size, load_address),
        Mnemonic::Xchg => by_place!(first, size, exchange),
        Mnemonic::Cbw => extend_accumulator::<D, W8, W16>,
        Mnemonic::Cwde => extend_accumulator::<D, W16, W32>,
        Mnemonic::Cdqe => extend_accumulator::<D, W32, W64>,
        Mnemonic::Cwd => extend_into_data::<D, W16>,
        Mnemonic::Cdq => extend_into_data::<D, W32>,
        Mnemonic::Cqo => extend_into_data::<D, W64>,
        Mnemonic::Push => {
            op.second = op.first;
            let size = if first == Kind::Immediate && size == 0 {
                stack
            } else {
                size
            };
            by_source!(first, size, push_value)
        }
        Mnemonic::Pop => by_place!(first, size, pop_value),
        Mnemonic::Pushfq => push_flags::<D, W64>,
        Mnemonic::Pushfd => push_flags::<D, W32>,
        Mnemonic::Pushf => push_flags::<D, W16>,
        Mnemonic::Popfq | Mnemonic::Popfd | Mnemonic::Popf => {
            flow = Flow::End;
            match mnemonic {
                Mnemonic::Popfq => pop_flags::<D, W64>,
                Mnemonic::Popfd => pop_flags::<D, W32>,
                _ => pop_flags::<D, W16>,
            }
        }
        Mnemonic::Pushad if bits == 32 => push_all::<D>,
        Mnemonic::Popad if bits == 32 => pop_all::<D>,
        Mnemonic::Leave => match instruction.code() {
            Code::Leaveq => leave::<D, W64>,
            Code::Leaved => leave::<D, W32>,
            _ => return None,
        },
        _ => return None,
    };
    Some((run, flow))
}
