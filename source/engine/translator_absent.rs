use std::time::Duration;

use crate::engine::block::{Block, Trap};
use crate::engine::Engine;

pub(crate) struct Slot;

pub(crate) struct Deadline;

impl Slot {
    pub fn new() -> Slot {
        Slot
    }
}

impl<D> Engine<D> {
    pub(super) fn run_translated(&mut self, _: &Block<D>) -> Option<Result<(), Trap>> {
        None
    }

    pub(super) fn translator_deadline(&mut self, _: Duration) -> Option<Deadline> {
        None
    }

    pub(super) fn translator_expired(&self) -> bool {
        false
    }

    pub(super) fn translator_stale(&mut self) {}

    pub(super) fn translator_reset(&mut self) {}
}
