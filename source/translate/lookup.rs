use iced_x86::{Code, Instruction, MemoryOperand, Register};

use crate::memory::{PAGE_SHIFT, PAGE_SIZE};
use crate::translate::block::{ordinal, BlockTranslator};
use crate::translate::emit::{
    at, Emitted, Unencodable, ABOVE_OR_EQUAL, ADDRESS, EVICTED, EVICTED_VALUE, GUEST_STACK, ORIGIN,
    PAGES, REQUEST,
};
use crate::translate::{
    PAGE_SLOTS, PLANE_BYTES, POINTER, SLOT_SHIFT, SMALL_STORE, SMALL_STORE_PLANE, STORE_PLANE,
};

#[derive(Clone, Copy)]
pub(super) enum Location {
    Stack(i64),
    Guest {
        base: Register,
        index: Register,
        scale: u32,
        displacement: u64,
    },
}

pub(super) struct Miss {
    patch: usize,
    retry: u64,
    resume: u64,
    first: Register,
    second: Register,
    plane: u32,
    parked: bool,
    index: u32,
    size: u32,
}

pub(super) fn store_plane(size: u32) -> u32 {
    if size <= SMALL_STORE {
        SMALL_STORE_PLANE
    } else {
        STORE_PLANE
    }
}

pub(super) fn guest_location(instruction: &Instruction) -> Emitted<Location> {
    let (base, index) = (instruction.memory_base(), instruction.memory_index());
    let addressable = |register: Register| {
        register == Register::None || register.is_gpr64() || register == Register::RIP
    };
    let segment = instruction.segment_prefix();
    if !addressable(base)
        || !addressable(index)
        || index == Register::RIP
        || matches!(segment, Register::FS | Register::GS)
    {
        return Err(Unencodable);
    }
    Ok(Location::Guest {
        base,
        index,
        scale: instruction.memory_index_scale(),
        displacement: instruction.memory_displacement64(),
    })
}

fn tag_offset(plane: u32) -> i64 {
    i64::from(plane) * PLANE_BYTES as i64
}

impl BlockTranslator<'_> {
    fn guest_address(&mut self, location: Location, first: Register, second: Register) -> Emitted {
        match location {
            Location::Stack(offset) => self.emitter.effective(first, at(GUEST_STACK, offset)),
            Location::Guest {
                base: Register::RIP,
                displacement,
                ..
            }
            | Location::Guest {
                base: Register::None,
                index: Register::None,
                displacement,
                ..
            } => self.emitter.immediate(first, displacement),
            Location::Guest {
                base,
                index,
                scale,
                displacement,
            } => {
                let evicted = [base, index]
                    .iter()
                    .any(|register| ordinal(*register) == Some(EVICTED));
                if evicted {
                    self.emitter
                        .load(second, self.emitter.state(EVICTED_VALUE))?;
                }
                let memory = MemoryOperand::with_base_index_scale_displ_size(
                    self.host_register(base, Some(second))?,
                    self.host_register(index, Some(second))?,
                    scale,
                    displacement as i64,
                    u32::from(displacement != 0),
                );
                self.emitter.effective(first, memory)
            }
        }
    }

    pub(super) fn locate(
        &mut self,
        location: Location,
        size: u32,
        plane: u32,
        parked: bool,
        (first, second): (Register, Register),
        index: u32,
    ) -> Emitted {
        let retry = self.emitter.position();
        if parked {
            self.emitter.park_flags()?;
        }
        self.emitter.save(first)?;
        self.emitter.save(second)?;
        self.guest_address(location, first, second)?;

        let tag = tag_offset(plane);
        let emitter = &mut self.emitter;
        emitter.copy(second, first)?;
        emitter.with_immediate(
            Code::Shr_rm64_imm8,
            second,
            (PAGE_SHIFT - SLOT_SHIFT) as i32,
        )?;
        emitter.with_immediate(
            Code::And_rm64_imm32,
            second,
            ((PAGE_SLOTS - 1) << SLOT_SHIFT) as i32,
        )?;
        emitter.with_memory(Code::Add_r64_rm64, second, emitter.state(PAGES))?;
        emitter.with_memory(Code::Xor_r64_rm64, first, at(second, tag))?;
        emitter.with_immediate(
            Code::Cmp_rm64_imm32,
            first,
            PAGE_SIZE as i32 + 1 - size as i32,
        )?;
        let patch = emitter.jump_if(ABOVE_OR_EQUAL);
        emitter.with_memory(Code::Add_r64_rm64, first, at(second, tag + POINTER))?;
        self.misses.push(Miss {
            patch,
            retry,
            resume: 0,
            first,
            second,
            plane,
            parked,
            index,
            size,
        });
        Ok(())
    }

    pub(super) fn close_misses(&mut self) {
        let resume = self.emitter.position();
        for miss in &mut self.misses[self.open..] {
            miss.resume = resume;
        }
        self.open = self.misses.len();
    }

    pub(super) fn finish_misses(&mut self) -> Emitted {
        for miss in std::mem::take(&mut self.misses) {
            self.emitter.bind_here(miss.patch);
            let emitter = &mut self.emitter;
            emitter.with_memory(
                Code::Xor_r64_rm64,
                miss.first,
                at(miss.second, tag_offset(miss.plane)),
            )?;
            emitter.store(emitter.state(ADDRESS), miss.first)?;
            emitter.recover(miss.first)?;
            emitter.recover(miss.second)?;
            if miss.parked {
                emitter.unpark_flags()?;
            }
            emitter.set_state(ORIGIN, self.block)?;
            emitter.set_state(ORIGIN + 4, miss.index)?;
            emitter.set_state(REQUEST, miss.plane)?;
            emitter.set_state(REQUEST + 4, miss.size)?;
            emitter.call(self.thunks.page);
            emitter.jump_to(miss.retry);
            emitter.jump_to(miss.resume);
        }
        Ok(())
    }
}
