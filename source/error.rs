use std::fmt;

use iced_x86::Code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opcode(pub(crate) Code);

impl fmt::Display for Opcode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("invalid argument")]
    InvalidArgument,
    #[error("memory range already mapped")]
    AlreadyMapped,
    #[error("memory range not mapped")]
    NotMapped,
    #[error("read from unmapped memory at 0x{0:X}")]
    ReadUnmapped(u64),
    #[error("write to unmapped memory at 0x{0:X}")]
    WriteUnmapped(u64),
    #[error("fetch from unmapped memory at 0x{0:X}")]
    FetchUnmapped(u64),
    #[error("read from protected memory at 0x{0:X}")]
    ReadProtected(u64),
    #[error("write to protected memory at 0x{0:X}")]
    WriteProtected(u64),
    #[error("fetch from non-executable memory at 0x{0:X}")]
    FetchProtected(u64),
    #[error("invalid instruction at 0x{0:X}")]
    InvalidInstruction(u64),
    #[error("unsupported instruction {opcode} at 0x{address:X}")]
    Unsupported { address: u64, opcode: Opcode },
    #[error("unhandled cpu exception {0}")]
    Exception(u8),
    #[error("emulation already running")]
    Busy,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
