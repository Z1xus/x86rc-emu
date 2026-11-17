use iced_x86::Mnemonic;

use crate::engine::block::{Handler, Op};
use crate::execute::system::{
    change_flag, cpuid, halt, interrupt, interrupt_on_overflow, invalid, load_status, nothing,
    store_status, system_call, timestamp, FLAG_CLEAR_CARRY, FLAG_CLEAR_DIRECTION,
    FLAG_CLEAR_INTERRUPT, FLAG_COMPLEMENT_CARRY, FLAG_SET_CARRY, FLAG_SET_DIRECTION,
    FLAG_SET_INTERRUPT,
};
use crate::execute::translate::Flow;

pub(super) fn select<D>(mnemonic: Mnemonic, op: &mut Op<D>) -> Option<(Handler<D>, Flow)> {
    let mut flow = Flow::Next;
    let run: Handler<D> = match mnemonic {
        Mnemonic::Clc => change_flag::<D, FLAG_CLEAR_CARRY>,
        Mnemonic::Stc => change_flag::<D, FLAG_SET_CARRY>,
        Mnemonic::Cmc => change_flag::<D, FLAG_COMPLEMENT_CARRY>,
        Mnemonic::Cld => change_flag::<D, FLAG_CLEAR_DIRECTION>,
        Mnemonic::Std => change_flag::<D, FLAG_SET_DIRECTION>,
        Mnemonic::Cli => change_flag::<D, FLAG_CLEAR_INTERRUPT>,
        Mnemonic::Sti => change_flag::<D, FLAG_SET_INTERRUPT>,
        Mnemonic::Lahf => load_status::<D>,
        Mnemonic::Sahf => store_status::<D>,
        Mnemonic::Cpuid => cpuid::<D>,
        Mnemonic::Rdtsc => timestamp::<D, false>,
        Mnemonic::Rdtscp => timestamp::<D, true>,
        Mnemonic::Syscall => {
            flow = Flow::Jump;
            system_call::<D, false>
        }
        Mnemonic::Sysenter => {
            flow = Flow::Jump;
            system_call::<D, true>
        }
        Mnemonic::Int => {
            flow = Flow::Jump;
            interrupt::<D>
        }
        Mnemonic::Int3 => {
            flow = Flow::Jump;
            op.immediate = 3;
            interrupt::<D>
        }
        Mnemonic::Int1 => {
            flow = Flow::Jump;
            op.immediate = 1;
            interrupt::<D>
        }
        Mnemonic::Into => {
            flow = Flow::Jump;
            interrupt_on_overflow::<D>
        }
        Mnemonic::Hlt => {
            flow = Flow::Jump;
            halt::<D>
        }
        Mnemonic::Nop
        | Mnemonic::Pause
        | Mnemonic::Endbr32
        | Mnemonic::Endbr64
        | Mnemonic::Lfence
        | Mnemonic::Mfence
        | Mnemonic::Sfence
        | Mnemonic::Prefetchnta
        | Mnemonic::Prefetcht0
        | Mnemonic::Prefetcht1
        | Mnemonic::Prefetcht2
        | Mnemonic::Prefetchw => nothing::<D>,
        Mnemonic::Ud0 | Mnemonic::Ud1 | Mnemonic::Ud2 => {
            flow = Flow::Jump;
            invalid::<D>
        }
        _ => return None,
    };
    Some((run, flow))
}
