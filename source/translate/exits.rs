use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{spawn, JoinHandle};
use std::time::Duration;

use crate::translate::host;
use crate::translate::{Translator, TARGETS_OFFSET};

pub(crate) const TARGET_SLOTS: u64 = 1 << 14;
pub(crate) const TARGET_BYTES: u64 = 16;

pub(crate) struct Exit {
    pub target: u64,
    pub patch: u64,
    pub stub: u64,
    pub joined: bool,
}

pub(crate) struct Exits {
    pub list: Vec<Exit>,
    pub targets: u64,
    pub unknown: u64,
    pub expired: bool,
}

pub(crate) struct Deadline {
    cancel: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

pub(crate) fn locked(exits: &Mutex<Exits>) -> MutexGuard<'_, Exits> {
    exits.lock().unwrap_or_else(PoisonError::into_inner)
}

fn relative(patch: u64, target: u64) -> u32 {
    target.wrapping_sub(patch + 4) as u32
}

impl Exits {
    pub fn detach(&mut self) {
        for exit in &mut self.list {
            if std::mem::take(&mut exit.joined) {
                host::store32(exit.patch, relative(exit.patch, exit.stub));
            }
        }
    }

    fn forget_targets(&self) {
        for slot in 0..TARGET_SLOTS {
            let entry = self.targets + TARGET_BYTES * slot;
            host::store64(entry, u64::MAX);
            host::store64(entry + 8, self.unknown);
        }
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Translator {
    pub fn exit_target(&self, exit: u32) -> u64 {
        locked(&self.exits).list[exit as usize].target
    }

    pub fn expired(&self) -> bool {
        self.expired.load(Ordering::Acquire)
    }

    pub fn deadline(&mut self, timeout: Duration) -> Deadline {
        locked(&self.exits).expired = false;
        self.expired.store(false, Ordering::Release);
        self.armed = true;
        let (exits, expired) = (self.exits.clone(), self.expired.clone());
        let (cancel, cancelled) = channel();
        let thread = spawn(move || {
            if cancelled.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
                let mut exits = locked(&exits);
                exits.expired = true;
                exits.detach();
                exits.forget_targets();
                expired.store(true, Ordering::Release);
            }
        });
        Deadline {
            cancel,
            thread: Some(thread),
        }
    }

    pub fn join(&mut self, exit: u32, address: u64, code: u64) {
        let mut exits = locked(&self.exits);
        let expired = exits.expired;
        let known = &mut exits.list[exit as usize];
        if known.target == address && !expired {
            known.joined = true;
            host::store32(known.patch, relative(known.patch, code));
        }
    }

    pub fn record(&mut self, address: u64, code: u64) {
        let exits = self.exits.clone();
        let guard = self.armed.then(|| locked(&exits));
        if guard.as_ref().is_some_and(|exits| exits.expired) {
            return;
        }
        let slot = TARGETS_OFFSET + (address & (TARGET_SLOTS - 1)) * TARGET_BYTES;
        self.set(slot, address);
        self.set(slot + 8, code);
    }

    pub fn detach(&mut self) {
        let mut exits = locked(&self.exits);
        exits.detach();
        self.arena
            .write(TARGETS_OFFSET as usize, &self.blank_targets);
        self.pending_exit = None;
        self.stale = false;
    }

    pub fn reset(&mut self) {
        locked(&self.exits).list.clear();
        self.cursor = self.start;
        self.detach();
    }
}
