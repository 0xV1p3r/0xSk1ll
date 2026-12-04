//! Rule files: planning, applying and adopting one rule placed as a file
//! in a harness's rules directory.

use super::*;
use crate::instructions;
use interrupted::{DirectoryKind, recover_dir};
use swap::{Displace, holds, record_placed, settle_placed, swap_in};
use target::{REPO_HOLDER, committed_exactly, placed_target, refuse_linked_parent};

pub(super) fn plan_rules(
    repo: &Repo,
    hname: &str,
    dir: &Path,
    rules: &[&Rule],
    opts: PlanOptions,
    actions: &mut Vec<Action>,
) -> Result<()> {
    let raw = load_index(dir)?;
    let index = raw.clone().owned(dir)?;
    // A change in progress that recovery will settle as made: its prepared
    // placement record is the one that counts.
    let made = |name: &str| raw.pending.contains_key(name) && index.get(name) != raw.entries.get(name);
    let action =
        |file: &str, kind, item_id, content: Option<String>, expected: Option<String>, reason: Option<String>| Action {
            harness: hname.to_string(),
            kind,
            dest: dir.join(file),
            item: Item::Rule {
                file: file.to_string(),
                item_id,
                metadata_only: false,
                content,
                expected,
                expected_index: index.get(file).cloned(),
            },
            reason,
        };
    let foreign = || Some(format!("{NOT_A_FILE} where sk1ll placed the rule; left alone"));
    // The hash the index records for `file`, if what is there is the very
    // file it records: any other, even with the same text, is someone else's.
    let recorded = |file: &str, seen: &RuleSeen| -> Result<Option<&IndexEntry>> {
        match (index.get(file), seen) {
            (Some(entry @ IndexEntry::Rule { file: placed, .. }), RuleSeen::File { file: at, .. })
                if placed == at && same_anchor(dir, entry, &dir.join(file))? =>
            {
                Ok(Some(entry))
            }
            _ => Ok(None),
        }
    };

    let mut desired = BTreeSet::new();
    for rule in rules {
        let (file, content) = instructions::render_rule(rule);
        let want = hash_str(&content);
        let seen = rule_seen(&dir.join(&file))?;
        let (kind, reason) = match &seen {
            None => (ActionKind::Create, None),
            Some(RuleSeen::Other(_)) => (ActionKind::Conflict, foreign()),
            Some(at @ RuleSeen::File { payload, .. }) => match recorded(&file, at)? {
                None => (ActionKind::Conflict, Some("existing rule file not managed by sk1ll".into())),
                Some(entry) if payload != entry.payload() && !opts.force => {
                    (ActionKind::Conflict, Some(format!("rule {EDITED}")))
                }
                Some(IndexEntry::Rule { hash, payload: recorded, .. }) if payload == recorded && hash == &want => {
                    if placed::placement_needs_id(
                        repo,
                        Kind::Rule,
                        &dir.join(&file),
                        &rule.path,
                        rule.id.as_ref(),
                        made(&file),
                    )? {
                        let state = Some(at.state());
                        let mut record = action(&file, ActionKind::Update, rule.id.clone(), Some(content), state, None);
                        if let Item::Rule { metadata_only, .. } = &mut record.item {
                            *metadata_only = true;
                        }
                        actions.push(record);
                    }
                    desired.insert(file);
                    continue;
                }
                Some(_) => (ActionKind::Update, None),
            },
        };
        actions.push(action(&file, kind, rule.id.clone(), Some(content), seen.as_ref().map(RuleSeen::state), reason));
        desired.insert(file);
    }

    for (file, entry) in &index {
        if !matches!(entry, IndexEntry::Rule { .. }) || desired.contains(file) {
            continue;
        }
        let seen = rule_seen(&dir.join(file))?;
        let (kind, reason) = match &seen {
            None => (ActionKind::Remove, None),
            Some(RuleSeen::Other(_)) => (ActionKind::Conflict, foreign()),
            Some(at @ RuleSeen::File { payload, .. }) => match recorded(file, at)? {
                // Another file took the name: nothing of sk1ll's is there to remove.
                None => continue,
                Some(entry) if payload != entry.payload() && !opts.force => {
                    (ActionKind::Conflict, Some(format!("rule {EDITED}")))
                }
                Some(_) => (ActionKind::Remove, None),
            },
        };
        actions.push(action(file, kind, None, None, seen.as_ref().map(RuleSeen::state), reason));
    }
    Ok(())
}

pub(super) fn apply_rule(repo: &Repo, action: &Action) -> Result<()> {
    let Item::Rule { file, item_id, content, expected, expected_index, metadata_only } = &action.item else {
        unreachable!("only Rule placements reach apply_rule");
    };
    let (content, expected, expected_index) = (content.as_deref(), expected.as_deref(), expected_index.as_ref());
    let source = repo.root().join(instructions::INSTRUCTIONS_DIR).join(file);
    if action.kind == ActionKind::Conflict {
        return Ok(());
    }
    let dest = &action.dest;
    let dir = dest.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", dest.display())))?;
    let lock = DirLock::acquire(dir)?;
    lock.check_planned(dest, file, expected_index)?;
    recover_dir(&lock, &action.harness, DirectoryKind::Rules)?;
    let ownership = Ownership::new(&lock, dest, file, expected_index);
    ownership.check()?;
    // The state is the file's identity as well as its text: another file
    // put there since the plan, even with the same text, fails this.
    let current = rule_state(dest)?;
    if current.as_deref() != expected {
        return Err(changed_since_plan(dest));
    }
    if current.as_deref().is_some_and(|c| c.starts_with(NOT_A_FILE)) {
        return Err(Error::Invalid(format!("refusing to touch {}: {NOT_A_FILE}", dest.display())));
    }
    if current.is_some() && !expected_index.is_some_and(|entry| matches!(entry, IndexEntry::Rule { .. })) {
        return Err(changed_since_plan(dest));
    }
    if let (Some(_), Some(entry)) = (&current, expected_index)
        && !holds(dest, entry)?
    {
        return Err(changed_since_plan(dest));
    }
    // A hand edit to the file sk1ll placed: only a forced plan replaces it.
    let overwritten = match (&current, expected_index) {
        (Some(_), Some(entry)) => hash_payload(dest)? != entry.payload(),
        _ => false,
    };
    if *metadata_only {
        // Only the placement's Item ID record changes: the file must be the one sk1ll placed.
        if current.is_none() {
            return Err(changed_since_plan(dest));
        }
        return placed::record_placement(repo, Kind::Rule, dest, Some(&source), item_id.as_ref());
    }
    let record = |placed: bool| {
        let source = placed.then_some(source.as_path());
        placed::record_placement(repo, Kind::Rule, dest, source, item_id.as_ref())
    };
    let prepare = |placed: bool| {
        let source = placed.then_some(source.as_path());
        placed::prepare_placement(repo, Kind::Rule, dest, source, item_id.as_ref())
    };
    let displace = Displace {
        repo,
        kind: Kind::Rule,
        harness: &action.harness,
        expected,
        ownership: Some(&ownership),
        baseline: None,
        adopting: None,
        keep: false,
        overwritten,
    };
    let outcome = match content {
        Some(content) => {
            let scratch = Scratch::open(dir)?;
            let stage = scratch.path().join(format!("stage-{file}"));
            crate::config_file::write_new(&stage, content.as_bytes())?;
            let result = (|| {
                let Some(RuleSeen::File { file, hash, payload }) = rule_seen(&stage)? else {
                    return Err(changed_since_plan(&stage));
                };
                let next = IndexEntry::Rule { file, hash, payload };
                create_anchor(dir, &next, &stage)?;
                crate::config_file::sync_dir(&stage)?;
                prepare(true)?;
                swap_in(Some(&stage), dest, displace, Some(Intent::Place { next, recovery: None }))
            })();
            let _ = fs::remove_file(stage);
            result
        }
        None if current.is_some() => {
            prepare(false).and_then(|()| swap_in(None, dest, displace, Some(Intent::Remove { recovery: None })))
        }
        None => return record_placed(ownership.record(None), || record(false)),
    };
    let finished = ownership.finish(outcome);
    let result = settle_placed(&lock, Kind::Rule, file, dest, expected_index, finished);
    retire_anchors(&lock)?;
    result
}

/// What [`rule_state`] says of anything at a rule file's place that isn't
/// a plain file (a symlink, even to identical text, is someone else's).
const NOT_A_FILE: &str = "not a plain file";

/// One look at a rule file's place, never following a symlink there.
enum RuleSeen {
    /// A plain file: the hash of its text, and which file it is.
    File { hash: String, file: FileId, payload: String },
    /// Anything else.
    Other(String),
}

impl RuleSeen {
    /// The text's hash and the file's identity together, so that another
    /// file with the same text never passes for the one observed.
    fn state(&self) -> String {
        match self {
            RuleSeen::File { payload, file, .. } => format!("{payload}@{file}"),
            RuleSeen::Other(what) => format!("{NOT_A_FILE}: {what}"),
        }
    }
}

fn rule_seen(path: &Path) -> Result<Option<RuleSeen>> {
    use crate::config_file::{Entry, open_entry};
    use std::io::Read;
    let (mut file, meta) = match open_entry(path)? {
        Entry::Missing => return Ok(None),
        Entry::Other(what) => return Ok(Some(RuleSeen::Other(what))),
        Entry::File(file, meta) => (file, meta),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).at(path)?;
    let identity = FileId::read(&file, &meta, path)?;
    let payload = hash_payload(path)?;
    Ok(Some(RuleSeen::File { hash: crate::hash::hash_bytes(&bytes), file: identity, payload }))
}

/// A rule file's [`RuleSeen::state`]; `None`: absent. Whatever isn't a
/// plain file never matches a state sk1ll recorded, so it is never
/// replaced or removed.
pub(crate) fn rule_state(path: &Path) -> Result<Option<String>> {
    Ok(rule_seen(path)?.as_ref().map(RuleSeen::state))
}

pub(super) fn adopt_rule(repo: &Repo, harness: &str, src: &Path, file: &str) -> Result<()> {
    let dir = src.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", src.display())))?;
    let lock = DirLock::acquire(dir)?;
    recover_dir(&lock, harness, DirectoryKind::Rules)?;
    if fs::symlink_metadata(src).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Err(Error::Invalid(format!("{} no longer exists; nothing to adopt", src.display())));
    }
    // The fingerprint of the very text adopted: an edit after the read
    // keeps the file from matching what sync owns.
    let (payload, read) = crate::hash::read_payload(src, || read_rule(src))?;
    let Some((text, id)) = read else {
        return Err(Error::Invalid(format!("{} no longer exists; nothing to adopt", src.display())));
    };
    let recorded = index_entry(src)?;
    let ownership = Ownership::new(&lock, src, file, recorded.as_ref());
    let target = placed_target(repo, Kind::Rule, src, file)?;
    let displaced = rule_into_repo(repo, &target, &text, None)?;
    // The file read, whichever it is: from now on sync manages it.
    let next = IndexEntry::Rule { file: id, hash: hash_str(&text), payload };
    create_anchor(dir, &next, src)?;
    if !holds(src, &next)? {
        return Err(changed_since_plan(src));
    }
    ownership.record(Some(next))?;
    retire_anchors(&lock)?;
    displaced.map_or(Ok(()), Err)
}

/// The text of the rule file at `path` and which file it is, from one open
/// of it; `None`: missing. Anything but a plain file is refused.
fn read_rule(path: &Path) -> Result<Option<(String, FileId)>> {
    use crate::config_file::{Entry, open_entry};
    use std::io::Read;
    let (mut file, meta) = match open_entry(path)? {
        Entry::Missing => return Ok(None),
        Entry::File(file, meta) => (file, meta),
        Entry::Other(what) => {
            return Err(Error::Invalid(format!("{} is not a regular file ({what})", path.display())));
        }
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).at(path)?;
    let text =
        String::from_utf8(bytes).map_err(|e| Error::Parse { path: path.to_path_buf(), message: e.to_string() })?;
    Ok(Some((text, FileId::read(&file, &meta, path)?)))
}

/// Writes the rule file `file`'s `text` into the repo's rule, keeping
/// the rule's `harnesses:` key, through the same swap as sync (see
/// [`copy_into_repo`]).
pub(crate) fn rule_into_repo(
    repo: &Repo,
    target: &AdoptTarget,
    text: &str,
    recovered_id: Option<&ItemId>,
) -> Result<Option<Error>> {
    let dest = &target.path;
    let dir = dest.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", dest.display())))?;
    refuse_linked_parent(repo, dest)?;
    // Observed before the rule is read, so an edit in between fails the swap.
    let expected = rule_state(dest)?;
    if expected.as_deref().is_some_and(|state| state.starts_with(NOT_A_FILE)) {
        // A linked rule's target is not the repo's to replace.
        return Err(Error::Invalid(format!("refusing to adopt into {}: {NOT_A_FILE}", dest.display())));
    }
    if expected.is_some() != target.existing {
        return Err(changed_since_plan(dest));
    }
    let baseline = expected.is_some().then(|| hash_payload(dest)).transpose()?;
    // A Draft edit in the rule replaced is nowhere else: its backup is kept, changed.
    let keep = expected.is_some() && !committed_exactly(repo, dest);
    let id = match target.rule.as_ref().and_then(|rule| rule.id.as_ref()).or(recovered_id) {
        Some(id) => id.clone(),
        None => repo.new_item_id()?,
    };
    repo.check_item_id(dest.strip_prefix(repo.root()).unwrap().into(), id.clone())?;
    let content = instructions::restore_metadata(target.rule.as_ref(), text, dest, Some(&id))?;
    fs::create_dir_all(dir).at(dir)?;
    refuse_linked_parent(repo, dest)?;
    crate::source::exclude_stages(repo.root());
    let stage = crate::source::unique(dir);
    let result = crate::config_file::write_new(&stage, content.as_bytes()).and_then(|()| {
        #[cfg(unix)]
        if let Some(mode) = crate::config_file::existing_mode(dest) {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&stage, fs::Permissions::from_mode(mode)).at(&stage)?;
        }
        let displace = Displace {
            repo,
            kind: Kind::Rule,
            harness: REPO_HOLDER,
            expected: expected.as_deref(),
            ownership: None,
            baseline: baseline.as_deref(),
            // The version replaced is that rule: Recover Adopt puts it back.
            adopting: expected
                .is_some()
                .then(|| (dest.as_path(), target.rule.as_ref().and_then(|rule| rule.id.as_ref()), false)),
            keep,
            overwritten: false,
        };
        swap_in(Some(&stage), dest, displace, None)
    });
    if fs::symlink_metadata(&stage).is_ok() {
        let _ = fs::remove_file(&stage);
    }
    result
}
