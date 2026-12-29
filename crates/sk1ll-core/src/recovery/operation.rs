//! Which operation sets content aside: every entry made while an
//! [`Operation`] runs on this thread belongs to it, so one Restore of ten
//! files is one group.

use std::cell::{Cell, RefCell};

use serde::{Deserialize, Deserializer, Serialize};

/// Why content was set aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// A sync replaced or removed a placement.
    Sync,
    /// A sync the user forced over a hand edit.
    ForcedSync,
    /// An Adopt replaced it.
    Adopt,
    /// Commits from the backup or a linked Machine replaced it.
    Pull,
    /// The user discarded Draft changes.
    Restore,
    /// An earlier revision of the item was restored over it.
    ItemRestore,
    /// Set aside before sk1ll recorded why, or by an operation without a name
    /// (or by a newer sk1ll, for a reason this one doesn't know).
    #[serde(other)]
    Unknown,
}

/// The operation an entry (or a pull's journal) records it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    /// A ULID: unique, and sorts by when the operation began.
    pub(crate) id: String,
    pub(crate) reason: Reason,
}

/// Reads an optional [`Mark`]. It only groups entries, so one that can't be
/// read is none, and never makes the content it is about unreachable.
pub(crate) fn lenient<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Mark>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()).filter(|mark: &Mark| !mark.id.is_empty()))
}

thread_local! {
    /// The operations running on this thread, innermost last, each with the
    /// serial number of the guard that ends it.
    static RUNNING: RefCell<Vec<(u64, Mark)>> = const { RefCell::new(Vec::new()) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
}

/// A running operation; it ends when this is dropped.
#[derive(Debug)]
#[must_use = "the operation ends when this is dropped"]
pub struct Operation {
    serial: u64,
    /// It ends on the thread it began on.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Operation {
    /// Begins one on this thread. Within another it is part of that one.
    pub fn begin(reason: Reason) -> Self {
        let mark = Self::current().unwrap_or_else(|| Mark { id: ulid::Ulid::generate().to_string(), reason });
        Self::resume(mark)
    }

    /// Goes on with the operation `mark` names, whichever runs already: what
    /// finishes an earlier process's pull is part of that pull.
    pub(crate) fn resume(mark: Mark) -> Self {
        let serial = SERIAL.get();
        SERIAL.set(serial + 1);
        RUNNING.with_borrow_mut(|running| running.push((serial, mark)));
        Self { serial, _thread: std::marker::PhantomData }
    }

    /// The operation running on this thread.
    pub(crate) fn current() -> Option<Mark> {
        RUNNING.with_borrow(|running| running.last().map(|(_, mark)| mark.clone()))
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        // Gone already while its thread ends.
        let _ = RUNNING.try_with(|running| running.borrow_mut().retain(|(serial, _)| *serial != self.serial));
    }
}
