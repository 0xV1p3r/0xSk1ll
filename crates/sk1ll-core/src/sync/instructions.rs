//! Block instructions: planning and applying the managed block sync
//! keeps in a harness's instructions file, the record of a file sync
//! created for it, and putting a recovered file back.

use super::*;
use crate::instructions;
use placed::{placement_path, read_placement, remove_if_there, write_record};
use swap::{Displace, replace_file, replace_file_published, rule_identity};

const BLOCK_EDITED: &str = "managed block edited by hand in the harness";

pub(super) fn plan_instructions(
    hname: &str,
    file: &Path,
    rules: &[&Rule],
    opts: PlanOptions,
    actions: &mut Vec<Action>,
) -> Result<()> {
    let content = instructions::render(rules);
    let text = instructions::read_optional(file)?;
    let block = match &text {
        Some(text) => instructions::find_block(text, file)?,
        None => None,
    };
    let (kind, reason) = match (&block, &content) {
        (None, None) => return Ok(()),
        (Some(b), Some(c)) if b.inner == *c => return Ok(()),
        (Some(b), _) if b.edited() && !opts.force => (ActionKind::Conflict, Some(BLOCK_EDITED.into())),
        (None, Some(_)) => (ActionKind::Create, None),
        (Some(_), Some(_)) => (ActionKind::Update, None),
        (Some(_), None) => (ActionKind::Remove, None),
    };
    actions.push(Action {
        harness: hname.to_string(),
        kind,
        dest: file.to_path_buf(),
        item: Item::Instructions {
            rules: rules.iter().map(|f| f.name.clone()).collect(),
            content,
            expected: block.map(|b| hash_str(&b.inner)),
        },
        reason,
    });
    Ok(())
}

pub(super) fn apply_instructions(
    repo: &Repo,
    action: &Action,
    content: Option<&str>,
    expected: Option<&str>,
) -> Result<()> {
    if action.kind == ActionKind::Conflict {
        return Ok(());
    }
    let dest = &action.dest;
    recover_file_siblings(&action.harness, dest)?;
    let existing = instructions::read_optional(dest)?;
    let text = existing.clone().unwrap_or_default();
    let block = instructions::find_block(&text, dest)?;
    if block.as_ref().map(|b| hash_str(&b.inner)).as_deref() != expected {
        return Err(changed_since_plan(dest));
    }
    // The whole file must still be what was spliced, or edits made outside
    // the block in the meantime would be lost too.
    let unchanged = || match instructions::read_optional(dest)?.unwrap_or_default() == text {
        true => Ok(()),
        false => Err(changed_since_plan(dest)),
    };
    let whole = hash_str(&text);
    let displace = Displace {
        repo,
        kind: Kind::Instructions,
        harness: &action.harness,
        expected: Some(&whole),
        ownership: None,
        baseline: None,
        adopting: None,
        keep: false,
        overwritten: false,
    };
    let spliced = instructions::splice(&text, block.as_ref(), content);
    // A file sync created stays sync's only while it holds exactly what
    // sync last wrote: anything else (an edit anywhere, a file replaced)
    // makes it the user's for good, and it is never removed. The one
    // exception is a forced write over an edit made only inside the block
    // (`block_edited` below).
    let created = created_block(dest)?;
    let owned = match &created {
        Some(created) => existing.is_some() && !is_symlink(dest) && created.is(dest)?,
        None => false,
    };
    // Still the very file sync created, with nothing at all outside its
    // block, whose block was edited by hand: forcing the block over that
    // edit (kept in recovery) leaves nothing of anyone else's in the file,
    // so it stays sync's, and a forced take-out removes the file.
    let block_edited = match &created {
        Some(created) => {
            !owned
                && existing.is_some()
                && !is_symlink(dest)
                && block.as_ref().is_some_and(|b| b.edited() && b.is_whole(&text))
                && created.same_file(dest)?
        }
        None => false,
    };
    if let (None, Some(created)) = (content, &created) {
        if owned && spliced.trim().is_empty() {
            return remove_created_block(repo, &action.harness, dest, created, None, unchanged);
        }
        if block_edited {
            return remove_created_block(repo, &action.harness, dest, created, Some(&whole), unchanged);
        }
    }
    if created.is_some() && !owned {
        record_created_block(dest, None)?;
    }
    // Splicing keeps every byte outside the block. A block that is still
    // what sk1ll wrote (or none) is sk1ll's own, so the rewrite displaces
    // nothing anyone wrote and leaves no recovery entry; a forced rewrite
    // of a hand-edited block keeps the old file there for good.
    let old = match block.as_ref().is_some_and(instructions::Block::edited) {
        false => Keep::Owned,
        true => Keep::Overwritten,
    };
    let (displaced, published, replaced) = replace_file_published(dest, &spliced, unchanged, displace, old)?;
    // Sync's file stays sync's only if the file the write replaced was
    // still that one: checking it before the swap isn't enough, as another
    // file (the user's) can be put in its place in between.
    let carried = (owned || block_edited) && replaced.is_some() && replaced == created.as_ref().map(|c| c.file);
    // Recorded after the write: a crash in between leaves no record, and
    // the file stays, as one that sync didn't create would.
    if (existing.is_none() || carried) && !is_symlink(dest) {
        let created = published.map(|(file, payload)| CreatedBlock { written: hash_str(&spliced), file, payload });
        record_created_block(dest, created.as_ref())?;
    } else if created.is_some() {
        record_created_block(dest, None)?;
    }
    displaced.map_or(Ok(()), Err)
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Takes out a block instructions file sync created once its block is the
/// last of it: under the directory's lock, only while it is still the very
/// file sync published, unchanged (identity, text, bytes and mode), and
/// into the recovery area as every removal goes, so a write that races it
/// is kept. The file is checked once more where it was moved to: if it
/// isn't sync's after all, it goes back (or, if something took its place,
/// stays in recovery for good), and nothing is removed.
///
/// `edited`: the hash of the whole text, for a forced take-out of the file
/// sync created whose block was edited by hand: it must still be that very
/// file with that text, and its recovery entry keeps the edit for good.
fn remove_created_block(
    repo: &Repo,
    harness: &str,
    dest: &Path,
    created: &CreatedBlock,
    edited: Option<&str>,
    unchanged: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let holder = dest.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", dest.display())))?;
    let _lock = DirLock::acquire(holder)?;
    unchanged()?;
    let kind = Kind::Instructions;
    let ours = |path: &Path| match edited {
        None => created.is(path),
        Some(whole) => Ok(created.same_file(path)? && recovery::fingerprint(kind, path)?.as_deref() == Some(whole)),
    };
    if !ours(dest)? {
        return Err(changed_since_plan(dest));
    }
    // An unedited backup holds only what sync wrote: pruned once unchanged and old enough.
    let (expected, payload) = match edited {
        None => (created.written.as_str(), Some(created.payload.as_str())),
        Some(whole) => (whole, None),
    };
    let keep = if edited.is_some() { Keep::Overwritten } else { Keep::Routine };
    let aside = Aside::new(kind, harness, dest, holder).of_repo(repo).expecting(Some(expected)).payload(payload);
    let mut held = SetAside::begin(aside.keep(keep))?;
    crate::failpoint!(BeforeSwap, dest);
    if let Err(e) = held.take(dest) {
        held.abandon();
        return Err(e);
    }
    crate::failpoint!(AfterAside, dest);
    if !ours(&held.content())? {
        held.put_back()?;
        return Err(changed_since_plan(dest));
    }
    let displaced = held.finish()?;
    record_created_block(dest, None)?;
    displaced.map_or(Ok(()), Err)
}

/// `.<file name>.<suffix>`, next to `path`.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{suffix}"))
}

/// The file a block instructions path stands for: its target if it is a
/// symlink (`None` if that dangles), else itself.
pub(super) fn real_file(path: &Path) -> Option<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).ok(),
        _ => Some(path.to_path_buf()),
    }
}

/// Leftovers next to a block instructions file (its target, if linked).
pub(super) fn recover_file_siblings(harness: &str, path: &Path) -> Result<Vec<String>> {
    let Some(real) = real_file(path) else {
        return Ok(Vec::new());
    };
    let holder = real.parent().unwrap_or(&real);
    let mut rescued = Vec::new();
    let tmp = sibling(&real, "sk1ll-tmp");
    if fs::symlink_metadata(&tmp).is_ok() {
        rescued.push(recovery::rescue(Kind::Instructions, harness, path, &tmp, holder)?);
    }
    let old = sibling(&real, "sk1ll-old");
    if fs::symlink_metadata(&old).is_err() {
        return Ok(rescued);
    }
    if recovery::same_file(&old, &real) {
        // Killed before the replacement went in: it is the live file.
        fs::remove_file(&old).at(&old)?;
        return Ok(rescued);
    }
    rescued.push(recovery::rescue(Kind::Instructions, harness, path, &old, holder)?);
    Ok(rescued)
}

/// Puts a recovered block instructions file (the recovery entry `id`, of
/// the text `read` returns) back at `dest` in `harness`, with the current
/// managed block in place of its own unless its own was edited by hand.
/// Refused while the current managed block is edited by hand. The file it
/// replaces is set aside in turn, a routine copy.
pub(crate) fn restore_instructions(
    repo: &Repo,
    harness: &str,
    dest: &Path,
    kept: &Path,
    id: &str,
    read: impl FnOnce() -> Result<String>,
) -> Result<Option<Error>> {
    let current = instructions::read_optional(dest)?.unwrap_or_default();
    let managed = instructions::find_block(&current, dest)?;
    if managed.as_ref().is_some_and(|b| b.edited()) {
        return Err(Error::Invalid(format!(
            "{}: the managed block is edited by hand (a conflict); move those edits into instructions/ or \
             overwrite them with `sk1ll sync --force` first, then adopt displaced entry `{id}`",
            dest.display()
        )));
    }
    let mut text = read()?;
    if let Some(own) = instructions::find_block(&text, kept)?
        && !own.edited()
    {
        text = instructions::splice(&text, Some(&own), managed.map(|b| b.inner).as_deref());
    }
    let unchanged = || match instructions::read_optional(dest)?.unwrap_or_default() == current {
        true => Ok(()),
        false => Err(changed_since_plan(dest)),
    };
    let expected = hash_str(&current);
    let displace = Displace {
        repo,
        kind: Kind::Instructions,
        harness,
        expected: Some(&expected),
        ownership: None,
        baseline: None,
        adopting: None,
        keep: false,
        overwritten: false,
    };
    replace_file(dest, &text, unchanged, displace, Keep::Routine)
}

/// What sync last wrote to a block instructions file it created: the
/// hash of the whole text, and the file it published: its identity and
/// payload fingerprint (bytes and mode).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CreatedBlock {
    written: String,
    file: FileId,
    payload: String,
}

impl CreatedBlock {
    /// Whether `path` is still the very file sync published (its
    /// identity), whatever it holds now.
    fn same_file(&self, path: &Path) -> Result<bool> {
        Ok(rule_identity(path)? == Some(self.file))
    }

    /// Whether `path` is still the very file sync published, unchanged.
    fn is(&self, path: &Path) -> Result<bool> {
        Ok(rule_identity(path)? == Some(self.file)
            && crate::recovery::fingerprint(Kind::Instructions, path)?.as_deref() == Some(self.written.as_str())
            && hash_payload(path)? == self.payload)
    }
}

/// What sync last wrote to the block instructions file at `dest`, if
/// sync created it (see [`record_created_block`]).
fn created_block(dest: &Path) -> Result<Option<CreatedBlock>> {
    read_placement::<CreatedBlock>(&placement_path(Kind::Instructions, dest)?)
}

/// Records that sync created the block instructions file at `dest`
/// and last published `created` there; `None` forgets it, for good.
fn record_created_block(dest: &Path, created: Option<&CreatedBlock>) -> Result<()> {
    let path = placement_path(Kind::Instructions, dest)?;
    match created {
        Some(created) => write_record(&path, created),
        None => remove_if_there(&path),
    }
}
