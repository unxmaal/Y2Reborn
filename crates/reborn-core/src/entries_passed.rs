//! How many queue entries work passes over, counted in test builds: the same on every machine,
//! unlike the time it takes. An entry counts when its number is compared or hashed, so in every
//! search; what moves the whole list says so itself (`pass`).
use crate::QueueEntryId;
use std::{
    cell::Cell,
    cmp::Ordering,
    hash::{Hash, Hasher},
};

thread_local!(static PASSED: Cell<usize> = const { Cell::new(0) });

pub fn pass(entries: usize) {
    PASSED.set(PASSED.get() + entries);
}

/// The entries `work` passes over.
pub fn passed(work: impl FnOnce()) -> usize {
    let before = PASSED.get();
    work();
    PASSED.get() - before
}

impl PartialEq for QueueEntryId {
    fn eq(&self, other: &Self) -> bool {
        pass(1);
        self.0 == other.0
    }
}

impl PartialOrd for QueueEntryId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueueEntryId {
    fn cmp(&self, other: &Self) -> Ordering {
        pass(1);
        self.0.cmp(&other.0)
    }
}

impl Hash for QueueEntryId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        pass(1);
        self.0.hash(state);
    }
}
