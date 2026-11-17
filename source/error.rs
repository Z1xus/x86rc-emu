use std::fmt;

use iced_x86::Code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opcode(pub(crate) Code);

impl fmt::Display for Opcode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    InvalidArgument,
    AlreadyMapped,
    NotMapped,
    ReadUnmapped(u64),
    WriteUnmapped(u64),
    FetchUnmapped(u64),
    ReadProtected(u64),
    WriteProtected(u64),
    FetchProtected(u64),
    InvalidInstruction(u64),
    Unsupported { address: u64, opcode: Opcode },
    Exception(u8),
    Busy,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidArgument => write!(formatter, "invalid argument"),
            Error::AlreadyMapped => write!(formatter, "memory range already mapped"),
            Error::NotMapped => write!(formatter, "memory range not mapped"),
            Error::ReadUnmapped(address) => {
                write!(formatter, "read from unmapped memory at 0x{address:X}")
            }
            Error::WriteUnmapped(address) => {
                write!(formatter, "write to unmapped memory at 0x{address:X}")
            }
            Error::FetchUnmapped(address) => {
                write!(formatter, "fetch from unmapped memory at 0x{address:X}")
            }
            Error::ReadProtected(address) => {
                write!(formatter, "read from protected memory at 0x{address:X}")
            }
            Error::WriteProtected(address) => {
                write!(formatter, "write to protected memory at 0x{address:X}")
            }
            Error::FetchProtected(address) => {
                write!(
                    formatter,
                    "fetch from non-executable memory at 0x{address:X}"
                )
            }
            Error::InvalidInstruction(address) => {
                write!(formatter, "invalid instruction at 0x{address:X}")
            }
            Error::Unsupported { address, opcode } => {
                write!(
                    formatter,
                    "unsupported instruction {opcode} at 0x{address:X}"
                )
            }
            Error::Exception(vector) => write!(formatter, "unhandled cpu exception {vector}"),
            Error::Busy => write!(formatter, "emulation already running"),
        }
    }
}

impl std::error::Error for Error {}
