#![cfg_attr(
    not(all(windows, target_arch = "x86_64")),
    allow(dead_code, reason = "used in translator only")
)]

mod arch;
mod assign;
mod engine;
mod error;
mod interpret;
mod memory;
#[cfg(all(windows, target_arch = "x86_64"))]
mod translate;

pub use arch::cpu::Mode;
pub use arch::register::Register;
pub use engine::hook::{Access, HookId, InstructionHook, MemoryHook};
pub use engine::{Context, Engine, StopReason};
pub use error::{Error, Opcode, Result};
pub use memory::region::{Permission, Region, SharedMemory};
pub use memory::PAGE_SIZE;
