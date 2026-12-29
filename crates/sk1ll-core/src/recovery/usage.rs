//! What entries take on disk: allocated blocks, from `lstat` alone, never
//! through a symlink. A file with several hard links is counted once, and
//! as shared where some of its links are outside what is measured: deleting
//! the entry frees nothing of it.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

/// How many files and directories of one entry are looked at: one with more
/// has an unknown size, so a listing never stalls on it.
const MAX_NODES: usize = 100_000;

/// Storage some entries take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Bytes on disk.
    pub bytes: u64,
    /// Of these, bytes other hard links keep on disk whatever happens to
    /// the entries.
    pub shared: u64,
    /// Entries whose size isn't known (unreadable, or too many files), and
    /// not in `bytes`.
    pub unknown: usize,
}

#[derive(Clone, Copy)]
struct Inode {
    bytes: u64,
    links: u64,
    seen: u64,
}

/// The files of one or more entries, by identity.
#[derive(Default)]
pub(super) struct Measured {
    inodes: HashMap<(u64, u64), Inode>,
    unknown: usize,
}

impl Measured {
    /// The entry whose content is at `content`: its whole directory.
    pub(super) fn entry(content: &Path) -> Self {
        let dir = content.parent().unwrap_or(content);
        match walk(dir) {
            Some(inodes) => Self { inodes, unknown: 0 },
            None => Self { inodes: HashMap::new(), unknown: 1 },
        }
    }

    pub(super) fn add(&mut self, other: &Self) {
        self.unknown += other.unknown;
        for (id, inode) in &other.inodes {
            self.inodes.entry(*id).and_modify(|at| at.seen += inode.seen).or_insert(*inode);
        }
    }

    pub(super) fn unknown(&mut self, entries: usize) {
        self.unknown += entries;
    }

    pub(super) fn usage(&self) -> Usage {
        let shared = self.inodes.values().filter(|inode| inode.links > inode.seen).map(|inode| inode.bytes).sum();
        Usage { bytes: self.inodes.values().map(|inode| inode.bytes).sum(), shared, unknown: self.unknown }
    }
}

fn walk(dir: &Path) -> Option<HashMap<(u64, u64), Inode>> {
    let mut inodes = HashMap::new();
    for (n, entry) in WalkDir::new(dir).follow_root_links(false).into_iter().enumerate() {
        let entry = entry.ok().filter(|_| n < MAX_NODES)?;
        let meta = entry.metadata().ok()?;
        #[cfg(unix)]
        let (id, bytes, links) = {
            use walkdir::os::unix::MetadataExt;
            // A directory's links are its subdirectories.
            let links = if meta.is_dir() { 1 } else { meta.nlink() };
            ((meta.dev(), meta.ino()), meta.blocks() * 512, links)
        };
        #[cfg(not(unix))]
        let (id, bytes, links) = ((0, n as u64), meta.len(), 1);
        inodes.entry(id).and_modify(|at: &mut Inode| at.seen += 1).or_insert(Inode { bytes, links, seen: 1 });
    }
    Some(inodes)
}
