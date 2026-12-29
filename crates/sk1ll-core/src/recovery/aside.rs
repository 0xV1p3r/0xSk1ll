//! Setting content aside: one guard per displacement, whose policy
//! ([`Keep`]) is chosen up front and applied by its one ending,
//! [`SetAside::finish`] (or [`SetAside::put_back`] / [`SetAside::abandon`]
//! when the change is called off).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::provenance::Provenance;
use super::store::{
    self, CONTENT, INDEX, Meta, VERSION, claim, keep_entry, make_dirs, read_meta, release, remove_if_there, save_meta,
    settle, sync_recovery,
};
use super::{Kind, fingerprint};
use crate::hash::hash_payload;
use crate::sync::{TMP_DIR, mkdir_private};
use crate::{Error, IoExt, ItemId, Repo, Result};

/// What becomes of an entry once its displacement is done: chosen when
/// the content is set aside, from what the caller knows it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// A routine copy of what sk1ll expected there: kept for
    /// [`super::GRACE`] while unchanged (writers with open files may still
    /// be using it), then pruned. One written to during the swap is kept,
    /// changed.
    Routine,
    /// Content sk1ll owns: dropped as soon as the swap is done, if nothing
    /// wrote to it meanwhile; otherwise kept, changed.
    Owned,
    /// What a pull replaced or removed in the skills repo's working tree.
    /// `committed`: it held exactly what checking out the old commit writes,
    /// so once the displacement completed intact it is pruned like a
    /// routine copy, after its pull is finished. Any other one (or one with
    /// what Git can't restore, such as extended attributes) is kept, changed.
    Pulled { committed: bool },
    /// It may be the only copy of what it holds (a Draft edit Adopt
    /// replaced, what a copy into the repo left out): kept, changed, until
    /// adopted or discarded.
    Unique,
    /// An edit the user chose to overwrite (a forced sync, a Restore): kept until
    /// adopted or discarded, but no Conflict (see [`super::State::Overwritten`]).
    Overwritten,
}

/// What [`SetAside::begin`] sets aside, and why.
pub(crate) struct Aside<'a> {
    kind: Kind,
    harness: &'a str,
    dest: &'a Path,
    holder: &'a Path,
    expected: Option<&'a str>,
    payload: Option<&'a str>,
    repo: Option<&'a Repo>,
    item: Option<(&'a Repo, &'a Path, Option<&'a ItemId>)>,
    uncopied: bool,
    keep: Keep,
    intent: bool,
}

impl<'a> Aside<'a> {
    /// Content of `kind` at `dest` (in `harness`, or [`super::PULL`]), into
    /// the area of the directory `holder`: a [`Keep::Routine`] copy that
    /// sk1ll expected nothing of (so any content is someone's).
    pub(crate) fn new(kind: Kind, harness: &'a str, dest: &'a Path, holder: &'a Path) -> Self {
        Self {
            kind,
            harness,
            dest,
            holder,
            expected: None,
            payload: None,
            repo: None,
            item: None,
            uncopied: false,
            keep: Keep::Routine,
            intent: false,
        }
    }

    /// The fingerprint sync expects the content to have (see
    /// [`super::fingerprint`]); `None`: any content is someone else's.
    pub(crate) fn expecting(mut self, expected: Option<&'a str>) -> Self {
        self.expected = expected;
        self
    }

    /// The payload fingerprint the content had when it was placed: only an
    /// entry that has one can be pruned.
    pub(crate) fn payload(mut self, payload: Option<&'a str>) -> Self {
        self.payload = payload;
        self
    }

    /// The repo whose content was placed there: without a placement record,
    /// the entry records where the content is from now.
    pub(crate) fn of_repo(mut self, repo: &'a Repo) -> Self {
        self.repo = Some(repo);
        self
    }

    /// The repo item (`source`, Item ID `id`) the content is, or was copied
    /// into, when no placement record says so: what Adopt of the entry puts
    /// it back into. `uncopied`: the content also holds what that copy left
    /// out (a `.git`), so the entry, its only full copy, is kept, changed.
    pub(crate) fn item(mut self, repo: &'a Repo, source: &'a Path, id: Option<&'a ItemId>, uncopied: bool) -> Self {
        self.item = Some((repo, source, id));
        self.uncopied = uncopied;
        self
    }

    pub(crate) fn keep(mut self, keep: Keep) -> Self {
        self.keep = keep;
        self
    }

    /// The ownership index records the entry in a pending intent: settling
    /// that intent completes it (and decides whether it is kept), not
    /// [`SetAside::finish`].
    pub(crate) fn settled_by_intent(mut self, intent: bool) -> Self {
        self.intent = intent;
        self
    }
}

/// How a [`SetAside`] holds the displaced content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// Moved into the entry: the destination no longer has it.
    Moved,
    /// Hard-linked into the entry: still in place at the destination too.
    Linked,
}

/// One displacement in progress (see the module docs of [`super`]).
pub(crate) struct SetAside {
    id: String,
    root: PathBuf,
    /// The entry's directory.
    dir: PathBuf,
    kind: Kind,
    dest: PathBuf,
    expected: String,
    held: Option<Held>,
    keep: Keep,
    intent: bool,
}

impl SetAside {
    /// Creates the entry in the holder's area (and prunes old ones).
    /// Nothing is displaced yet.
    ///
    /// The entry records the Item ID and provenance the destination was
    /// placed with (or the item [`Aside::item`] names), else (given
    /// [`Aside::of_repo`]) where the content is from now.
    pub(crate) fn begin(aside: Aside) -> Result<Self> {
        let Aside { kind, harness, dest, holder, expected, payload, repo, item, uncopied, keep, intent } = aside;
        let (item_id, provenance) = match (item, crate::sync::placement(kind, dest)?) {
            (Some((repo, source, id)), _) => (id.cloned(), Some(Provenance::current(repo, Some(source))?)),
            (None, Some(record)) => (record.id, Some(record.provenance)),
            (None, None) => (None, repo.map(|repo| Provenance::current(repo, None)).transpose()?),
        };
        let root = store::root()?;
        make_dirs(&root.join(INDEX))?;
        // Best effort: a stale entry that can't be pruned is no reason not
        // to sync. Pull prepares its entries before it changes anything.
        if kind != Kind::Draft {
            let _ = super::prune(SystemTime::now());
        }
        let area = store::area(holder);
        mkdir_private(&holder.join(TMP_DIR))?;
        mkdir_private(&area)?;
        let ignore = area.join(".gitignore");
        if fs::symlink_metadata(&ignore).is_err() {
            fs::write(&ignore, "*\n").at(&ignore)?;
        }
        let area = std::path::absolute(&area).at(&area)?;
        let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        let bounded = |s: &str| slug(s).chars().take(64).collect::<String>();
        let base = format!("{millis:013}-{}-{}", bounded(harness), bounded(&name));
        let mut ids = (0..).map(|n| if n == 0 { base.clone() } else { format!("{base}-{n}") });
        let (id, dir) = loop {
            let id = ids.next().expect("an unused id");
            let dir = area.join(&id);
            // The index is what makes an id unique, across every area.
            if root.join(&id).exists() || !claim(&root, &id, &dir)? {
                continue;
            }
            match fs::create_dir(&dir) {
                Ok(()) => break (id, dir),
                Err(e) => {
                    let _ = fs::remove_file(root.join(INDEX).join(&id));
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(e).at(&dir);
                    }
                }
            }
        };
        let meta = Meta {
            version: VERSION,
            harness: harness.to_string(),
            kind,
            dest: dest.to_path_buf(),
            item_id,
            provenance,
            expected: expected.unwrap_or_default().to_string(),
            displaced_at: store::now(),
            kept: keep == Keep::Unique || uncopied,
            active: true,
            payload: payload.map(str::to_owned),
            committed: keep == (Keep::Pulled { committed: true }),
            held_by: None,
            // Marked now only where the intent completes the entry;
            // otherwise once the swap is done (see `finish`).
            overwritten: keep == Keep::Overwritten && intent,
            operation: super::Operation::current(),
        };
        let expected = meta.expected.clone();
        let held = Self { id, root, dir, kind, dest: dest.to_path_buf(), expected, held: None, keep, intent };
        if let Err(e) = save_meta(&held.dir, &meta) {
            let _ = release(&held.root, &held.id, &held.dir);
            return Err(e);
        }
        Ok(held)
    }

    /// Takes up again the [`Kind::Draft`] entry `id` an earlier pull
    /// prepared in `holder`'s area.
    #[cfg(unix)]
    pub(crate) fn resume(holder: &Path, id: &str) -> Result<Self> {
        let root = store::root()?;
        if !store::valid_id(id) {
            return Err(Error::Invalid("invalid pull recovery id".into()));
        }
        let dir = store::area(holder).join(id);
        let meta = read_meta(&dir)
            .filter(|meta| meta.kind == Kind::Draft)
            .ok_or_else(|| Error::Invalid(format!("cannot read pull recovery entry at {}", dir.display())))?;
        let held = fs::symlink_metadata(dir.join(CONTENT)).is_ok().then_some(Held::Moved);
        let keep = Keep::Pulled { committed: meta.committed };
        Ok(Self {
            id: id.into(),
            root,
            dir,
            kind: Kind::Draft,
            dest: meta.dest,
            expected: meta.expected,
            held,
            keep,
            intent: false,
        })
    }

    /// The user chose to overwrite what this resumed entry takes: unless it
    /// is what the last commit has, it ends as [`Keep::Overwritten`].
    #[cfg(unix)]
    pub(crate) fn chosen(mut self) -> Self {
        if self.keep == (Keep::Pulled { committed: false }) {
            self.keep = Keep::Overwritten;
        }
        self
    }

    #[cfg(unix)]
    pub(crate) fn expects(&self, fingerprint: &str) -> bool {
        self.expected == fingerprint
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// Whether the content is in the entry yet.
    #[cfg(unix)]
    pub(crate) fn filled(&self) -> bool {
        self.held.is_some()
    }

    /// Where the displaced content is (or goes) in the entry.
    pub(crate) fn content(&self) -> PathBuf {
        self.dir.join(CONTENT)
    }

    /// [`take`](Self::take) for `name` in the directory `parent`,
    /// never following a symlink to it; `false` if nothing is there.
    #[cfg(unix)]
    pub(crate) fn take_at(&mut self, parent: &std::os::fd::OwnedFd, name: &std::ffi::OsStr) -> Result<bool> {
        let content = self.content();
        match rustix::fs::renameat(parent, name, rustix::fs::CWD, &content) {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return Ok(false),
            Err(e) => return Err(std::io::Error::from(e)).at(&self.dest),
        }
        let dest = self.dest.clone();
        self.moved(&dest)?;
        Ok(true)
    }

    /// Moves `src` (the destination, or a leftover aside) into the
    /// entry. It is in the same directory tree, so this is one rename;
    /// if that fails anyway (a mount point in between), nothing moved.
    pub(crate) fn take(&mut self, src: &Path) -> Result<()> {
        let content = self.content();
        rename(src, &content).at(src)?;
        self.moved(src)
    }

    /// Records that the content from `src` is in the entry now (a swap
    /// moved it there), and makes that durable.
    pub(crate) fn moved(&mut self, src: &Path) -> Result<()> {
        self.held = Some(Held::Moved);
        sync_recovery(&self.content(), src)
    }

    /// Hard-links the file `real` into the entry, leaving it in place;
    /// `false` if there is no such file.
    pub(crate) fn link(&mut self, real: &Path) -> Result<bool> {
        match hard_link(real, &self.content()) {
            Ok(()) => self.held = Some(Held::Linked),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e).at(real),
        }
        crate::config_file::sync_dir(&self.content())?;
        Ok(true)
    }

    /// Whether the displaced content still matches what was expected.
    pub(crate) fn intact(&self) -> Result<bool> {
        let at = if self.held.is_some() { self.content() } else { self.dest.clone() };
        Ok(!self.expected.is_empty() && fingerprint(self.kind, &at)?.unwrap_or_default() == self.expected)
    }

    /// The change is done: checks the content one last time and applies the
    /// [`Keep`] policy chosen when it was set aside. `Some(Error::Displaced)`
    /// if it was written to meanwhile (it is kept, changed), except for a
    /// [`Keep::Overwritten`] edit the entry keeps anyway.
    pub(crate) fn finish(self) -> Result<Option<Error>> {
        match self.keep {
            Keep::Owned => self.finish_owned(),
            #[cfg(unix)]
            Keep::Pulled { .. } => self.finish_pulled(),
            Keep::Overwritten if !self.intent => {
                let mut meta = read_meta(&self.dir)
                    .ok_or_else(|| Error::Invalid(format!("cannot read recovery entry at {}", self.dir.display())))?;
                meta.overwritten = true;
                save_meta(&self.dir, &meta)?;
                settle(&self.id, &self.dest, true).map(|()| None)
            }
            _ => self.finish_routine(),
        }
    }

    fn finish_routine(self) -> Result<Option<Error>> {
        // Report writes during the swap. A previously edited payload
        // is retained but a requested forced replacement still succeeds.
        let changed = !self.intact().unwrap_or(false);
        // The intent owns this recovery entry until it settles. Keep
        // the active flag set even if an external editor removed the index.
        if !self.intent {
            settle(&self.id, &self.dest, false)?;
        }
        Ok(changed.then(|| self.displaced_error()))
    }

    /// For content sk1ll owned: an entry that still matches is dropped
    /// right away instead of kept for [`super::GRACE`]; one written to
    /// during the swap is kept, changed.
    fn finish_owned(self) -> Result<Option<Error>> {
        if !self.intact().unwrap_or(false) {
            return self.finish_routine();
        }
        if self.held == Some(Held::Linked) {
            remove_if_there(&self.content())?;
        }
        if !release(&self.root, &self.id, &self.dir)? {
            return self.finish_routine();
        }
        Ok(None)
    }

    /// For what a pull replaced or removed. A committed entry records what
    /// it holds, and is pruned like any routine copy once its pull is
    /// finished and it is old enough, while it still holds just that (a
    /// write through a descriptor opened before the pull keeps it,
    /// changed). Any other one, or one with extended attributes Git can't
    /// restore (see [`crate::hash::has_local_xattrs`]), holds what the old
    /// commit can't give back: it is kept, changed. Run again by a resumed
    /// pull.
    #[cfg(unix)]
    fn finish_pulled(self) -> Result<Option<Error>> {
        let content = self.content();
        // Fingerprinted before the check, so a write in between fails the check.
        let payload = hash_payload(&content);
        // Written to during the swap: `finish_routine` reports it changed.
        if self.intact().unwrap_or(false)
            && let Some(mut meta) = read_meta(&self.dir)
        {
            match (meta.committed, payload, crate::hash::has_local_xattrs(&content)) {
                (true, Ok(payload), Ok(false)) => meta.payload = Some(payload),
                _ => meta.kept = true,
            }
            save_meta(&self.dir, &meta)?;
        }
        self.finish_routine()
    }

    /// Calls the change off: puts the content back at the destination
    /// (nothing was replaced yet) and drops the entry; only ever where
    /// nothing is (see [`crate::sync::place`]). If something new is there,
    /// it stays, and so does the content, in its entry, marked changed:
    /// [`Error::Displaced`]. Content a swap moved into the entry without
    /// saying so yet counts as moved. The move is made durable again first,
    /// even if it was recorded already (that sync may be what failed): if
    /// it still can't be, the content stays in its entry and nothing is put
    /// back.
    pub(crate) fn put_back(mut self) -> Result<()> {
        if self.held == Some(Held::Linked) || fs::symlink_metadata(self.content()).is_err() {
            self.abandon();
            return Ok(());
        }
        let dest = self.dest.clone();
        self.moved(&dest)?;
        if crate::sync::place(&self.content(), &self.dest).is_ok() {
            self.abandon();
            return Ok(());
        }
        keep_entry(&self.dir)?;
        Err(self.displaced_error())
    }

    /// Calls the change off before anything was set aside: drops the entry,
    /// unless it holds content that was moved here: a hard link can go (the
    /// original is still in place), that can't, so it is kept instead.
    pub(crate) fn abandon(self) {
        if self.held == Some(Held::Moved) && fs::symlink_metadata(self.content()).is_ok() {
            let _ = keep_entry(&self.dir);
            return;
        }
        if self.held == Some(Held::Linked) {
            let _ = fs::remove_file(self.content());
        }
        let _ = release(&self.root, &self.id, &self.dir);
    }

    fn displaced_error(&self) -> Error {
        Error::Displaced { dest: self.dest.clone(), kept: self.content(), id: self.id.clone() }
    }
}

/// Drops the entry `id` once its content has gone elsewhere (a pull's
/// Adopt moved it back into the working tree).
pub(crate) fn forget_emptied(id: &str) -> Result<()> {
    let root = store::root()?;
    let dir = store::locate(&root, id).ok_or_else(|| Error::Invalid(format!("no recovered copy `{id}`")))?;
    if fs::symlink_metadata(dir.join(CONTENT)).is_ok() || !release(&root, id, &dir)? {
        return Err(Error::Invalid(format!("recovered copy `{id}` still holds content")));
    }
    Ok(())
}

/// Moves `aside` (left behind by an interrupted sync, in `holder`) into
/// a new entry for `dest`, and returns its id.
pub(crate) fn rescue(kind: Kind, harness: &str, dest: &Path, aside: &Path, holder: &Path) -> Result<String> {
    let mut held = SetAside::begin(Aside::new(kind, harness, dest, holder))?;
    if let Err(e) = held.take(aside) {
        held.abandon();
        return Err(e);
    }
    let id = held.id.clone();
    held.finish()?;
    Ok(id)
}

/// File-name-safe `s`, without dots: an entry's directory never ends in
/// `.md` (a rules dir's harness may load every `.md` below it).
fn slug(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    s.chars().map(|c| if safe(c) { c } else { '_' }).collect()
}

fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(e) = crate::failpoint_error!(RecoveryRename, to) {
        return Err(e);
    }
    fs::rename(from, to)
}

fn hard_link(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(e) = crate::failpoint_error!(RecoveryLink, to) {
        return Err(e);
    }
    fs::hard_link(from, to)
}
