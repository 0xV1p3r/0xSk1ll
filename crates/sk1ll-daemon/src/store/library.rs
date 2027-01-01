//! The file with this Machine's marks on the Library ([`Library`], ADR
//! 0020), beside the Assignment.
//!
//! Nothing depends on it: one that can't be read shows as no marks, with the
//! reason. It is moved aside before the next write, never overwritten.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use anyhow::Context;
use sk1ll_core::library::Library;

use crate::error::Result;
use crate::state;

/// Nothing sk1ll wrote is larger.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct LibraryFile {
    path: PathBuf,
    /// Held from a change's read to its write. Apart from the engine mutex,
    /// so a mark never waits for a sync; taken after it where both are held.
    lock: Mutex<()>,
}

/// The marks as read.
pub(crate) struct Marks {
    pub(crate) library: Library,
    /// Why the file can't be read, and what happens to it.
    pub(crate) problem: Option<String>,
}

impl LibraryFile {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, lock: Mutex::default() }
    }

    pub(crate) fn read(&self) -> Marks {
        match load(&self.path) {
            Ok(library) => Marks { library, problem: None },
            Err(e) => {
                let problem = format!(
                    "{} can't be read: {e:#}. The next change starts a new file and keeps this one beside it",
                    self.path.display()
                );
                Marks { library: Library::default(), problem: Some(problem) }
            }
        }
    }

    /// Makes `change` to the marks; whether it changed any.
    pub(crate) fn change(&self, change: impl FnOnce(&Library) -> Result<Library>) -> Result<bool> {
        let _lock: MutexGuard<'_, ()> = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Marks { library, problem } = self.read();
        let next = change(&library)?;
        if next == library {
            return Ok(false);
        }
        if let Some(problem) = problem {
            let aside = free_name(&self.path);
            std::fs::rename(&self.path, &aside).with_context(|| format!("moving {} aside", self.path.display()))?;
            tracing::warn!("{problem}: {}", aside.display());
        }
        state::write_private(&self.path, &next.encode())?;
        Ok(true)
    }
}

fn load(path: &Path) -> anyhow::Result<Library> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BYTES => {}
        Ok(_) => anyhow::bail!("it is no file sk1ll wrote"),
        // A dangling link is something too.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && path.symlink_metadata().is_err() => {
            return Ok(Library::default());
        }
        Err(e) => return Err(e.into()),
    }
    Library::parse(&std::fs::read(path)?).map_err(anyhow::Error::msg)
}

/// Where nothing is yet, so a file moved aside earlier stays.
fn free_name(path: &Path) -> PathBuf {
    let names = std::iter::once("json.unreadable".to_string()).chain((2..).map(|n| format!("json.unreadable-{n}")));
    let mut free = names.map(|name| path.with_extension(name)).filter(|path| path.symlink_metadata().is_err());
    free.next().expect("the numbers don't end")
}
