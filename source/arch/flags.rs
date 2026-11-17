pub const CARRY: u64 = 0x001;
pub const PARITY: u64 = 0x004;
pub const ADJUST: u64 = 0x010;
pub const ZERO: u64 = 0x040;
pub const SIGN: u64 = 0x080;
pub const TRAP: u64 = 0x100;
pub const INTERRUPT: u64 = 0x200;
pub const DIRECTION: u64 = 0x400;
pub const OVERFLOW: u64 = 0x800;
pub const ARITHMETIC: u64 = CARRY | PARITY | ADJUST | ZERO | SIGN | OVERFLOW;
pub const ALWAYS_SET: u64 = 0x002;

const PATCH_CARRY: u8 = 1;
const CARRY_VALUE: u8 = 2;
const PATCH_OVERFLOW: u8 = 4;
const OVERFLOW_VALUE: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Eflags,
    Add,
    Adc,
    Sub,
    Sbb,
    Logic,
    Inc,
    Dec,
    Shl,
    Sar,
    Mul,
}

#[derive(Clone, Copy, Debug)]
pub struct LazyFlags {
    pub operation: Operation,
    pub patch: u8,
    pub bits: u32,
    pub result: u64,
    pub source: u64,
    pub extra: u64,
}

#[inline]
pub fn mask(bits: u32) -> u64 {
    u64::MAX >> (64 - bits)
}

#[inline]
fn carry_flag(set: bool) -> u64 {
    u64::from(set)
}

#[inline]
fn result_flags(result: u64, bits: u32) -> u64 {
    let parity = u64::from((result as u8).count_ones() & 1 == 0) * PARITY;
    let zero = u64::from(result == 0) * ZERO;
    let sign = (result >> (bits - 1)) * SIGN;
    parity | zero | sign
}

#[inline]
fn adjust_flag(result: u64, left: u64, right: u64) -> u64 {
    (result ^ left ^ right) & ADJUST
}

#[inline]
fn overflow_flag(value: u64, bits: u32) -> u64 {
    ((value >> (bits - 1)) & 1) * OVERFLOW
}

#[inline]
fn sign_extend(value: u64, bits: u32) -> i64 {
    ((value << (64 - bits)) as i64) >> (64 - bits)
}

impl Default for LazyFlags {
    fn default() -> Self {
        LazyFlags::from_eflags(0)
    }
}

impl LazyFlags {
    #[inline]
    pub fn from_eflags(eflags: u64) -> LazyFlags {
        LazyFlags {
            operation: Operation::Eflags,
            patch: 0,
            bits: 64,
            result: 0,
            source: eflags & ARITHMETIC,
            extra: 0,
        }
    }

    #[inline]
    pub fn set(&mut self, operation: Operation, bits: u32, result: u64, source: u64) {
        self.operation = operation;
        self.patch = 0;
        self.bits = bits;
        self.result = result;
        self.source = source;
    }

    #[inline]
    pub fn set_with_extra(
        &mut self,
        operation: Operation,
        bits: u32,
        result: u64,
        source: u64,
        extra: u64,
    ) {
        self.set(operation, bits, result, source);
        self.extra = extra;
    }

    fn base(&self) -> u64 {
        let bits = self.bits;
        let width = mask(bits);
        let result = self.result & width;
        match self.operation {
            Operation::Eflags => self.source,
            Operation::Add => {
                let left = self.source & width;
                let right = result.wrapping_sub(left) & width;
                carry_flag(result < left)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, right)
                    | overflow_flag((left ^ right ^ u64::MAX) & (left ^ result), bits)
            }
            Operation::Adc => {
                let left = self.source & width;
                let carry = self.extra & width;
                let right = result.wrapping_sub(left).wrapping_sub(carry) & width;
                let carried = if carry != 0 {
                    result <= left
                } else {
                    result < left
                };
                carry_flag(carried)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, right)
                    | overflow_flag((left ^ right ^ u64::MAX) & (left ^ result), bits)
            }
            Operation::Sub => {
                let right = self.source & width;
                let left = result.wrapping_add(right) & width;
                carry_flag(left < right)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, right)
                    | overflow_flag((left ^ right) & (left ^ result), bits)
            }
            Operation::Sbb => {
                let right = self.source & width;
                let borrow = self.extra & width;
                let left = result.wrapping_add(right).wrapping_add(borrow) & width;
                let borrowed = if borrow != 0 {
                    left <= right
                } else {
                    left < right
                };
                carry_flag(borrowed)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, right)
                    | overflow_flag((left ^ right) & (left ^ result), bits)
            }
            Operation::Logic => result_flags(result, bits),
            Operation::Inc => {
                let left = result.wrapping_sub(1) & width;
                (self.source & CARRY)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, 1)
                    | (u64::from(result == 1 << (bits - 1)) * OVERFLOW)
            }
            Operation::Dec => {
                let left = result.wrapping_add(1) & width;
                (self.source & CARRY)
                    | result_flags(result, bits)
                    | adjust_flag(result, left, 1)
                    | (u64::from(result == (1 << (bits - 1)) - 1) * OVERFLOW)
            }
            Operation::Shl => {
                let before = self.source & width;
                carry_flag((before >> (bits - 1)) & 1 != 0)
                    | result_flags(result, bits)
                    | overflow_flag(before ^ result, bits)
            }
            Operation::Sar => {
                let before = self.source & width;
                (before & CARRY) | result_flags(result, bits) | overflow_flag(before ^ result, bits)
            }
            Operation::Mul => {
                let overflowed = u64::from(self.source != 0);
                (overflowed * (CARRY | OVERFLOW)) | result_flags(result, bits)
            }
        }
    }

    pub fn all(&self) -> u64 {
        let mut flags = self.base();
        if self.patch & PATCH_CARRY != 0 {
            flags = (flags & !CARRY) | (u64::from(self.patch & CARRY_VALUE != 0) * CARRY);
        }
        if self.patch & PATCH_OVERFLOW != 0 {
            flags = (flags & !OVERFLOW) | (u64::from(self.patch & OVERFLOW_VALUE != 0) * OVERFLOW);
        }
        flags
    }

    #[inline]
    fn base_carry(&self) -> bool {
        let width = mask(self.bits);
        let result = self.result & width;
        let source = self.source & width;
        match self.operation {
            Operation::Eflags | Operation::Inc | Operation::Dec => self.source & CARRY != 0,
            Operation::Add => result < source,
            Operation::Adc if self.extra & width != 0 => result <= source,
            Operation::Adc => result < source,
            Operation::Sub => (result.wrapping_add(source) & width) < source,
            Operation::Sbb => {
                let borrow = self.extra & width;
                let left = result.wrapping_add(source).wrapping_add(borrow) & width;
                if borrow != 0 {
                    left <= source
                } else {
                    left < source
                }
            }
            Operation::Logic => false,
            Operation::Shl => source >> (self.bits - 1) != 0,
            Operation::Sar => source & 1 != 0,
            Operation::Mul => self.source != 0,
        }
    }

    #[inline]
    pub fn carry(&self) -> bool {
        if self.patch & PATCH_CARRY != 0 {
            self.patch & CARRY_VALUE != 0
        } else {
            self.base_carry()
        }
    }

    #[inline]
    fn zero(&self) -> bool {
        match self.operation {
            Operation::Eflags => self.source & ZERO != 0,
            _ => self.result & mask(self.bits) == 0,
        }
    }

    #[inline]
    fn sign(&self) -> bool {
        match self.operation {
            Operation::Eflags => self.source & SIGN != 0,
            _ => (self.result & mask(self.bits)) >> (self.bits - 1) != 0,
        }
    }

    #[inline]
    pub fn patch_carry(&mut self, carry: bool) {
        self.patch = (self.patch & !CARRY_VALUE) | PATCH_CARRY | (u8::from(carry) * CARRY_VALUE);
    }

    #[inline]
    pub fn patch_carry_overflow(&mut self, carry: bool, overflow: bool) {
        self.patch = PATCH_CARRY
            | PATCH_OVERFLOW
            | (u8::from(carry) * CARRY_VALUE)
            | (u8::from(overflow) * OVERFLOW_VALUE);
    }

    #[inline]
    pub fn condition(&self, code: u8) -> bool {
        let bits = self.bits;
        let unpatched_overflow = self.patch & PATCH_OVERFLOW == 0;
        let holds = match (code >> 1, self.operation) {
            (1, _) => self.carry(),
            (2, _) => self.zero(),
            (3, _) => self.carry() || self.zero(),
            (4, _) => self.sign(),
            (6, Operation::Sub) if unpatched_overflow => {
                sign_extend(self.result.wrapping_add(self.source), bits)
                    < sign_extend(self.source, bits)
            }
            (7, Operation::Sub) if unpatched_overflow => {
                sign_extend(self.result.wrapping_add(self.source), bits)
                    <= sign_extend(self.source, bits)
            }
            (6, Operation::Logic) if unpatched_overflow => self.sign(),
            (7, Operation::Logic) if unpatched_overflow => self.sign() || self.zero(),
            (test, _) => self.slow_condition(test),
        };
        holds != (code & 1 != 0)
    }

    fn slow_condition(&self, test: u8) -> bool {
        let flags = self.all();
        let sign_differs = (flags & SIGN != 0) != (flags & OVERFLOW != 0);
        match test {
            0 => flags & OVERFLOW != 0,
            5 => flags & PARITY != 0,
            6 => sign_differs,
            _ => sign_differs || flags & ZERO != 0,
        }
    }
}
