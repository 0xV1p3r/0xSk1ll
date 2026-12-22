//! Skills: planning, applying and adopting a skill placed in a harness's
//! skills directory, as a symlink into the repo or as a copy.

use super::*;
use interrupted::{DirectoryKind, recover_dir};
use swap::{Displace, holds, record_placed, remove_entry, rule_identity, settle_placed, swap_in, symlink_dir};
use target::{REPO_HOLDER, committed_exactly, placed_target, refuse_linked_parent};

pub(super) enum Existing {
    Missing,
    ManagedLink(PathBuf),
    ManagedCopy(String),
    Unmanaged(String),
}

pub(super) fn plan_skills(
    repo: &Repo,
    hname: &str,
    harness: &Harness,
    sel: &Selection<'_>,
    skills: &[&Skill],
    opts: PlanOptions,
    actions: &mut Vec<Action>,
) -> Result<()> {
    let Some(dir) = harness.skills_dir() else {
        return Ok(());
    };
    let dir = dir.as_path();
    // `seen` is the one observation of the destination that the action was
    // chosen from; it becomes the precondition `apply` checks. Observing again
    // here would accept an edit made meanwhile without ever judging it.
    let raw = load_index(dir)?;
    let index = raw.clone().owned(dir)?;
    // A change in progress that recovery will settle as made: its prepared
    // placement record is the one that counts.
    let made = |name: &str| raw.pending.contains_key(name) && index.get(name) != raw.entries.get(name);
    let action = |name: &str, kind, source: Option<&Skill>, seen: Observed, reason: Option<String>| Action {
        harness: hname.to_string(),
        kind,
        dest: dir.join(name),
        item: Item::Skill {
            name: name.to_string(),
            mode: harness.mode,
            source: source.map(|skill| skill.path.clone()),
            item_id: source.and_then(|skill| skill.id.clone()),
            metadata_only: false,
            expected: if kind == ActionKind::Conflict { None } else { seen.state },
            expected_index: index.get(name).cloned(),
        },
        reason,
    };
    let edited = || Some((ActionKind::Conflict, Some(format!("copied skill {EDITED}"))));
    let mut seen_names = BTreeSet::new();
    for skill in skills {
        if skill.name == INDEX_DIR {
            continue;
        }
        seen_names.insert(skill.name.clone());
        let dest = dir.join(&skill.name);
        let seen = sel.observe(&dest)?;
        let recorded = index.get(&skill.name);
        if let Err(e) = refuse_source_marker(&skill.path) {
            actions.push(action(&skill.name, ActionKind::Conflict, Some(skill), seen, Some(e.to_string())));
            continue;
        }
        let kind = match classify(repo.root(), &dest, Some(&skill.path), recorded)? {
            Existing::Missing => Some((ActionKind::Create, None)),
            Existing::ManagedLink(to) => {
                let changed = recorded.is_some_and(|entry| seen.edited(entry));
                if changed && !opts.force {
                    Some((ActionKind::Conflict, Some(format!("skill link {EDITED}"))))
                } else {
                    let matches_source =
                        harness.mode == LinkMode::Symlink && to == skill.path.canonicalize().at(&skill.path)?;
                    (!matches_source || recorded.is_none() || changed).then_some((ActionKind::Update, None))
                }
            }
            Existing::ManagedCopy(rec) => {
                let changed = recorded.is_some_and(|entry| seen.edited(entry));
                crate::failpoint!(PlanSource, &dest);
                let want = sel.source_hash(skill)?;
                if changed && !opts.force {
                    edited()
                } else if changed || harness.mode != LinkMode::Copy || rec != want {
                    Some((ActionKind::Update, None))
                } else {
                    None
                }
            }
            Existing::Unmanaged(why) => Some((ActionKind::Conflict, Some(why))),
        };
        if let Some((kind, reason)) = kind {
            actions.push(action(&skill.name, kind, Some(skill), seen, reason));
        } else if placed::placement_needs_id(
            repo,
            Kind::Skill,
            &dest,
            &skill.path,
            skill.id.as_ref(),
            made(&skill.name),
        )? {
            let mut record = action(&skill.name, ActionKind::Update, Some(skill), seen, None);
            if let Item::Skill { metadata_only, .. } = &mut record.item {
                *metadata_only = true;
            }
            actions.push(record);
        }
    }

    if dir.is_dir() {
        for entry in fs::read_dir(dir).at(dir)? {
            let entry = entry.at(dir)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // sk1ll's own entries: the index, and scratch or leftovers
            // of an interrupted sync (see `recover`), never skills.
            if name.starts_with(".sk1ll-") || !seen_names.insert(name.clone()) {
                continue;
            }
            let recorded = index.get(&name);
            if recorded.is_none() && !entry.file_type().at(entry.path())?.is_symlink() {
                continue;
            }
            let seen = sel.observe(&entry.path())?;
            match classify(repo.root(), &entry.path(), None, recorded)? {
                Existing::ManagedCopy(_) | Existing::ManagedLink(_)
                    if !opts.force && recorded.is_some_and(|entry| seen.edited(entry)) =>
                {
                    actions.push(action(&name, ActionKind::Conflict, None, seen, Some(format!("skill {EDITED}"))));
                }
                Existing::ManagedLink(_) | Existing::ManagedCopy(_) => {
                    actions.push(action(&name, ActionKind::Remove, None, seen, None));
                }
                Existing::Unmanaged(why) if entry.file_type().at(entry.path())?.is_symlink() => {
                    actions.push(action(&name, ActionKind::Conflict, None, seen, Some(why)));
                }
                _ => {}
            }
        }
    }
    for (name, entry) in &index {
        if !name.starts_with(".sk1ll-") && !seen_names.contains(name) && !matches!(entry, IndexEntry::Rule { .. }) {
            actions.push(action(name, ActionKind::Remove, None, Observed { state: None, payload: None }, None));
        }
    }
    Ok(())
}

pub(super) fn apply_skill(repo: &Repo, action: &Action, adopted: bool, reviewed_digest: Option<&str>) -> Result<()> {
    let Item::Skill { name, mode, source, item_id, expected, expected_index, metadata_only } = &action.item else {
        unreachable!("only skill placements reach apply_skill");
    };
    let (name, mode, source, expected) = (name.as_str(), *mode, source.as_deref(), expected.as_deref());
    if action.kind == ActionKind::Conflict {
        return Ok(());
    }
    let dest = &action.dest;
    let dir = dest.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", dest.display())))?;
    let lock = DirLock::acquire(dir)?;
    lock.check_planned(dest, name, expected_index.as_ref())?;
    recover_dir(&lock, &action.harness, DirectoryKind::Skills)?;
    let ownership = Ownership::new(&lock, dest, name, expected_index.as_ref());
    ownership.check()?;
    let observed = observe_skill(dest)?;
    if observed.state.as_deref() != expected {
        return Err(changed_since_plan(dest));
    }
    // A hand edit to what sk1ll placed: only a forced plan replaces it.
    let overwritten = expected_index.as_ref().is_some_and(|entry| observed.edited(entry));
    let existing = classify(repo.root(), dest, source, expected_index.as_ref())?;
    let managed = match &existing {
        Existing::Unmanaged(_) if adopted => true,
        Existing::Missing => false,
        Existing::ManagedLink(_) | Existing::ManagedCopy(_) => true,
        Existing::Unmanaged(why) => {
            return Err(Error::Invalid(format!("refusing to touch {}: {why}", dest.display())));
        }
    };
    if *metadata_only {
        // Only the placement's Item ID record changes: what sk1ll placed must still be there.
        if !managed || expected_index.is_none() {
            return Err(changed_since_plan(dest));
        }
        return placed::record_placement(repo, Kind::Skill, dest, source, item_id.as_ref());
    }
    let record = |placed: bool| {
        let source = if placed { source } else { None };
        placed::record_placement(repo, Kind::Skill, dest, source, item_id.as_ref())
    };
    let prepare = |placed: bool| {
        let source = if placed { source } else { None };
        placed::prepare_placement(repo, Kind::Skill, dest, source, item_id.as_ref())
    };
    let settle = |result| settle_placed(&lock, Kind::Skill, name, dest, expected_index.as_ref(), result);
    let displace = Displace {
        repo,
        kind: Kind::Skill,
        harness: &action.harness,
        expected,
        ownership: Some(&ownership),
        baseline: None,
        adopting: match &existing {
            Existing::Unmanaged(_) => source.map(|source| (source, item_id.as_ref(), holds_uncopied(dest))),
            _ => None,
        },
        keep: false,
        overwritten,
    };
    let outcome = match action.kind {
        ActionKind::Conflict => unreachable!(),
        // Nothing there: only the record goes.
        ActionKind::Remove if !managed => return record_placed(ownership.record(None), || record(false)),
        ActionKind::Remove => {
            prepare(false).and_then(|()| swap_in(None, dest, displace, Some(Intent::Remove { recovery: None })))
        }
        ActionKind::Create | ActionKind::Update => {
            let src = source.ok_or_else(|| Error::Invalid(format!("no source for {name}")))?;
            // Validate the entire source before replacing any harness content.
            let canonical = lexical_normalize(&src.canonicalize().at(src)?);
            if mode == LinkMode::Symlink && !canonical.starts_with(repo.root()) {
                return Err(Error::Invalid(format!("{} resolves outside the repo", src.display())));
            }
            refuse_source_marker(src)?;
            // An exact link nobody owns yet only needs its ownership
            // recorded. An owned one is only updated when it was edited
            // (forced): that goes through the swap, which keeps a backup.
            if mode == LinkMode::Symlink
                && expected_index.is_none()
                && matches!(&existing, Existing::ManagedLink(to) if *to == canonical)
            {
                crate::failpoint!(BeforeSwap, dest);
                if observe_skill(dest)?.state.as_deref() != expected
                    || !matches!(classify(repo.root(), dest, source, expected_index.as_ref())?,
                        Existing::ManagedLink(to) if to == canonical)
                {
                    return Err(changed_since_plan(dest));
                }
                let hash = link_identity(&fs::read_link(dest).at(dest)?);
                let payload = hash_payload(dest)?;
                let recorded = ownership.record(Some(IndexEntry::Link { hash, target: canonical, payload }));
                return record_placed(recorded, || record(true));
            }
            // Build the replacement in the skills dir's own scratch directory
            // (same filesystem, never discovered as a skill), then swap it in.
            let scratch = Scratch::open(dir)?;
            let stage = scratch.path().join(format!("stage-{name}"));
            let built = (|| match mode {
                LinkMode::Symlink => {
                    symlink_dir(&canonical, &stage).at(&stage)?;
                    let hash = link_identity(&fs::read_link(&stage).at(&stage)?);
                    Ok(IndexEntry::Link { hash, target: canonical, payload: hash_payload(&stage)? })
                }
                LinkMode::Copy => {
                    crate::failpoint!(BeforeCopy, src);
                    refuse_source_marker(src)?;
                    copy_dir(src, &stage, source_exclusion(src))?;
                    refuse_source_marker(src)?;
                    let token = new_token()?;
                    let marker = stage.join(PLACEMENT_MARKER);
                    crate::config_file::replace_private(&marker, token.as_bytes())?;
                    let digest = copy_hash(&stage)?;
                    if reviewed_digest.is_some_and(|expected| expected != digest) {
                        return Err(Error::Changed(format!("{} changed since the sync preview", src.display())));
                    }
                    unmanaged::durable_tree(&stage)?;
                    let next = IndexEntry::Copy { token, hash: digest, payload: hash_payload(&stage)? };
                    create_anchor(dir, &next, &marker)?;
                    Ok(next)
                }
            })();
            let swapped = built
                .and_then(|next| {
                    crate::config_file::sync_dir(&stage)?;
                    prepare(true)?;
                    Ok(next)
                })
                .and_then(|next| swap_in(Some(&stage), dest, displace, Some(Intent::Place { next, recovery: None })));
            let outcome = settle(ownership.finish(swapped));
            if outcome.is_err() && fs::symlink_metadata(&stage).is_ok() {
                let _ = remove_entry(&stage);
            }
            retire_anchors(&lock)?;
            return outcome;
        }
    };
    let result = settle(ownership.finish(outcome));
    retire_anchors(&lock)?;
    result
}

/// One look at a skill destination.
pub(super) struct Observed {
    /// The entry's identity (link target, or a directory's content hash
    /// and placement token), checked alongside its ownership record.
    /// Recovery compares just this fingerprint.
    pub(super) state: Option<String>,
    payload: Option<String>,
}

impl Observed {
    fn edited(&self, entry: &IndexEntry) -> bool {
        self.payload.as_deref() != Some(entry.payload())
    }
}

/// Snapshot the entry itself, never following a skill symlink into the repo.
/// What sync compares a skill at `dest` by (see [`recovery::fingerprint`]).
pub(crate) fn skill_state(dest: &Path) -> Result<Option<String>> {
    Ok(observe_skill(dest)?.state)
}

pub(super) fn observe_skill(dest: &Path) -> Result<Observed> {
    observe_skill_with(dest, None)
}

/// [`observe_skill`], with the payload hash taken from `cache` while the
/// destination is unchanged: only for planning.
pub(super) fn observe_skill_with(dest: &Path, cache: Option<&HashCache>) -> Result<Observed> {
    let hash_payload = |path: &Path| match cache {
        Some(cache) => cache.payload_hash(path),
        None => hash_payload(path),
    };
    let meta = match fs::symlink_metadata(dest) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Observed { state: None, payload: None }),
        Err(e) => return Err(e).at(dest),
    };
    let (state, payload) = if meta.file_type().is_symlink() {
        let payload = hash_payload(dest)?;
        (format!("{}:{payload}", link_identity(&fs::read_link(dest).at(dest)?)), Some(payload))
    } else if meta.is_dir() {
        let marker = rule_identity(&dest.join(PLACEMENT_MARKER))?;
        let payload = hash_payload(dest)?;
        (format!("copy:{payload}:{marker:?}"), Some(payload))
    } else {
        ("unmanaged".to_string(), None)
    };
    Ok(Observed { state: Some(state), payload })
}

/// Read the reserved root marker without following a link.
pub(super) fn placement_token(dir: &Path) -> Result<Option<String>> {
    use crate::config_file::{Entry, open_entry};
    use std::io::Read;
    let path = dir.join(PLACEMENT_MARKER);
    let Entry::File(file, _) = open_entry(&path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(33).read_to_end(&mut bytes).at(&path)?;
    Ok((bytes.len() == 32 && bytes.iter().all(u8::is_ascii_hexdigit))
        .then(|| String::from_utf8(bytes).expect("ASCII hex")))
}

pub(super) fn new_token() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("could not generate a placement token: {e}")))?;
    Ok(crate::hash::hex(&bytes))
}

/// Whether the skill directory at `path` holds anything a copy of it into
/// the repo leaves out, so the original is the only full copy: a `.git`
/// (with branches and stashes that may be nowhere else), or extended
/// attributes, which the copy doesn't take (see
/// [`crate::hash::has_local_xattrs`]). An Item ID sidecar only names an
/// item. A link holds nothing: what it points to stays.
pub(crate) fn holds_uncopied(path: &Path) -> bool {
    if fs::symlink_metadata(path).map_or(true, |m| m.file_type().is_symlink()) {
        return false;
    }
    WalkDir::new(path).into_iter().any(|entry| {
        entry.map_or(true, |e| {
            // Not the placement marker: that one is sk1ll's own.
            SKILL_CONTENT_EXCLUSIONS.iter().any(|excluded| e.file_name() == *excluded)
                || crate::hash::has_local_xattrs(e.path()).unwrap_or(true)
        })
    })
}

pub(super) fn adopt_skill(repo: &Repo, harness: &str, src: &Path, name: &str) -> Result<()> {
    let dir = src.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", src.display())))?;
    let lock = DirLock::acquire(dir)?;
    recover_dir(&lock, harness, DirectoryKind::Skills)?;
    let recorded = index_entry(src)?;
    let token = match (&recorded, classify(repo.root(), src, None, recorded.as_ref())?) {
        (Some(IndexEntry::Copy { token, .. }), Existing::ManagedCopy(_)) => token.clone(),
        _ => {
            return Err(Error::Invalid(format!(
                "`{name}` is an unmanaged skill and cannot replace an existing repo skill"
            )));
        }
    };
    let ownership = Ownership::new(&lock, src, name, recorded.as_ref());
    let target = placed_target(repo, Kind::Skill, src, name)?;
    let placed_origin = placed::skill_placement_origin(src)?.or(target.origin);
    let (hash, payload, displaced) = copy_into_repo(repo, src, &target, None, placed_origin)?;
    // Only what was copied is owned: content the copy left out (`.git`),
    // or an edit made since, keeps the copy from matching, so sync never
    // removes it without a backup it keeps.
    ownership.record(Some(IndexEntry::Copy { token, hash, payload }))?;
    displaced.map_or(Ok(()), Err)
}

/// Replaces the repo skill `target` (a new personal one if there is none)
/// with a copy of the skill directory `src`, through the same swap as sync:
/// the repo's version goes into recovery and the copy only goes in where
/// nothing is. A personal skill keeps its Item ID (`recovered_id` if it has
/// none yet, else a new one); an imported one keeps what a copy leaves out.
/// Returns the copy's content hash, the payload fingerprint of what was
/// copied from `src` (see [`crate::hash::read_payload`]), and the
/// [`Error::Displaced`] for a repo version written to during the swap.
pub(crate) fn copy_into_repo(
    repo: &Repo,
    src: &Path,
    target: &AdoptTarget,
    recovered_id: Option<&ItemId>,
    placed_origin: Option<Origin>,
) -> Result<(String, String, Option<Error>)> {
    let meta = fs::symlink_metadata(src).at(src)?;
    if !meta.is_dir() {
        return Err(Error::Invalid(format!(
            "{} isn't a skill directory; only copied skills can be adopted",
            src.display()
        )));
    }
    let dest = &target.path;
    let origin = target.origin.expect("skill origin");
    let id = if origin == Origin::Personal {
        let id = match target.skill_id.as_ref().or(recovered_id) {
            Some(id) => id.clone(),
            None => repo.new_item_id()?,
        };
        repo.check_item_id(dest.strip_prefix(repo.root()).unwrap().into(), id.clone())?;
        Some(id)
    } else {
        None
    };
    // The harness may have received a different kind of skill before a Fork.
    // Never copy the placement's private files or install a vendor ID as a personal sidecar.
    let exclude = if origin == Origin::Personal {
        excluded_from_personal_skill
    } else {
        origin_exclusion(placed_origin.unwrap_or(origin))
    };
    validate_copy(src, exclude)?;
    let parent = dest.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", dest.display())))?;
    refuse_linked_parent(repo, dest)?;
    fs::create_dir_all(parent).at(parent)?;
    refuse_linked_parent(repo, dest)?;
    crate::source::exclude_stages(repo.root());
    let existing = match fs::symlink_metadata(dest) {
        Ok(meta) if meta.is_dir() => true,
        Ok(_) => return Err(Error::Invalid(format!("{} is not a skill directory", dest.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e).at(dest),
    };
    if existing != target.existing {
        return Err(changed_since_plan(dest));
    }
    // An import's content the copy leaves out (`.git`) goes into the new
    // version too, so its backup holds nothing else. Otherwise that content
    // is not in the repo version's baseline, so a backup holding some is
    // never pruned.
    let preserve = existing && id.is_none();
    let baseline = match (existing, preserve) {
        (false, _) => None,
        (true, true) => Some(hash_payload(dest)?),
        (true, false) => Some(crate::hash::hash_copied_payload(dest)?),
    };
    let expected = observe_skill(dest)?.state;
    // A Draft edit in the version replaced is nowhere else: its backup is
    // kept, changed. Checked after the observation, so an edit since fails the swap.
    let keep = existing && !committed_exactly(repo, dest);
    let stage = crate::source::unique(parent);
    let result = (|| {
        let copied = crate::hash::copied_exclusion(origin == Origin::Personal);
        let (payload, ()) = crate::hash::read_payload_without(src, copied, || copy_dir(src, &stage, exclude))?;
        if let Some(id) = &id {
            crate::config_file::write_new(&stage.join(ID_FILE), format!("{id}\n").as_bytes(), None)?;
        } else if preserve {
            copy_excluded(dest, &stage, exclude)?;
        }
        let hash = if origin == Origin::Imported { copy_hash(&stage)? } else { hash_dir(&stage)? };
        unmanaged::durable_tree(&stage)?;
        let displace = Displace {
            repo,
            kind: Kind::Skill,
            harness: REPO_HOLDER,
            expected: expected.as_deref(),
            ownership: None,
            baseline: baseline.as_deref(),
            // The version replaced is that item: Recover Adopt puts it back.
            adopting: existing.then_some((dest.as_path(), target.skill_id.as_ref(), false)),
            keep,
            overwritten: false,
        };
        let displaced = swap_in(Some(&stage), dest, displace, None)?;
        Ok((hash, payload, displaced))
    })();
    // Only ever this call's own fresh copy.
    if fs::symlink_metadata(&stage).is_ok() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

/// Copies into `to` just what `exclude` leaves out of the skill `from`
/// (with everything below it), so that a copy of it keeps that content.
fn copy_excluded(from: &Path, to: &Path, exclude: Exclusion) -> Result<()> {
    for entry in WalkDir::new(from).min_depth(1) {
        let entry = entry.map_err(std::io::Error::from).at(from)?;
        let rel = entry.path().strip_prefix(from).unwrap_or(entry.path());
        if !rel.components().enumerate().any(|(depth, part)| exclude(depth + 1, part.as_os_str())) {
            continue;
        }
        let out = to.join(rel);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        let kind = entry.file_type();
        if kind.is_dir() {
            fs::create_dir_all(&out).at(&out)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(entry.path()).at(entry.path())?, &out).at(&out)?;
            #[cfg(not(unix))]
            return Err(Error::Invalid(format!("unsupported skill entry: {}", entry.path().display())));
        } else if kind.is_file() {
            fs::copy(entry.path(), &out).at(&out)?;
        } else {
            return Err(Error::Invalid(format!("unsupported skill entry: {}", entry.path().display())));
        }
    }
    Ok(())
}

/// The placement fingerprint of a skill symlink: where it points, as written.
fn link_identity(path: &Path) -> String {
    format!("link:{path:?}")
}

/// Where the symlink `dest` leads (absolute, as written), and its canonical
/// target. A dangling one (a removed repo skill, say) has the canonical
/// target `recorded` if that names the same place: resolved lexically, so
/// `..` and `.` still match.
pub(super) fn link_target(dest: &Path, recorded: Option<&Path>) -> Result<(PathBuf, Option<PathBuf>)> {
    let to = fs::read_link(dest).at(dest)?;
    let abs = match dest.parent() {
        Some(parent) if to.is_relative() => parent.join(&to),
        _ => to,
    };
    let canonical = match abs.canonicalize() {
        Ok(path) => Some(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            recorded.filter(|p| lexical_normalize(p) == lexical_normalize(&abs)).map(Path::to_path_buf)
        }
        Err(e) => return Err(e).at(&abs),
    };
    Ok((abs, canonical))
}

pub(super) fn classify(
    repo_root: &Path,
    dest: &Path,
    assigned_source: Option<&Path>,
    recorded: Option<&IndexEntry>,
) -> Result<Existing> {
    let meta = match fs::symlink_metadata(dest) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Existing::Missing),
        Err(e) => return Err(e).at(dest),
    };
    if meta.file_type().is_symlink() {
        let target = match recorded {
            Some(IndexEntry::Link { target, .. }) => Some(target.as_path()),
            _ => None,
        };
        let (abs, canonical) = link_target(dest, target)?;
        if let Some(canonical) = canonical {
            let owned = target == Some(canonical.as_path());
            // A link the index doesn't own is taken over only if it is
            // exactly the link sync would make for the assigned skill.
            let exact =
                !owned && assigned_source.map(|p| p.canonicalize().at(p)).transpose()?.as_ref() == Some(&canonical);
            if canonical.starts_with(repo_root) && (owned || exact) {
                return Ok(Existing::ManagedLink(canonical));
            }
        }
        return Ok(Existing::Unmanaged(format!("symlink to {} not managed by sk1ll", abs.display())));
    }
    if meta.is_dir() {
        return Ok(match recorded {
            Some(entry @ IndexEntry::Copy { hash, .. }) if holds(dest, entry)? => Existing::ManagedCopy(hash.clone()),
            _ => Existing::Unmanaged("existing directory not managed by sk1ll".into()),
        });
    }
    Ok(Existing::Unmanaged("existing file".into()))
}

/// Normalize an absolute link target without requiring its source to exist.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

pub(super) fn refuse_source_marker(source: &Path) -> Result<()> {
    let marker = source.join(PLACEMENT_MARKER);
    match marker.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).at(marker),
        Ok(_) => {
            Err(Error::Invalid(format!("{} contains the reserved root file {PLACEMENT_MARKER}", source.display())))
        }
    }
}

/// Reject unsupported entries before creating or replacing any output.
fn validate_copy(src: &Path, exclude: Exclusion) -> Result<()> {
    if !fs::symlink_metadata(src).at(src)?.is_dir() {
        return Err(Error::Invalid(format!("{} is not a skill directory", src.display())));
    }
    let walker = WalkDir::new(src).into_iter().filter_entry(|e| e.depth() == 0 || !exclude(e.depth(), e.file_name()));
    for entry in walker {
        let entry = entry.map_err(std::io::Error::from).at(src)?;
        let ft = entry.file_type();
        if !ft.is_dir() && !ft.is_file() && !(cfg!(unix) && ft.is_symlink()) {
            return Err(Error::Invalid(format!("unsupported skill entry: {}", entry.path().display())));
        }
    }
    Ok(())
}

pub(super) fn copy_dir(src: &Path, dest: &Path, exclude: Exclusion) -> Result<()> {
    validate_copy(src, exclude)?;
    let walker = WalkDir::new(src).into_iter().filter_entry(|e| e.depth() == 0 || !exclude(e.depth(), e.file_name()));
    for entry in walker {
        let entry = entry.map_err(std::io::Error::from).at(src)?;
        let rel = entry.path().strip_prefix(src).unwrap_or(entry.path());
        let out = dest.join(rel);
        crate::failpoint!(CopyEntry, entry.path());
        if entry.file_type().is_dir() {
            fs::create_dir_all(&out).at(&out)?;
        } else if entry.file_type().is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(entry.path()).at(entry.path())?, &out).at(&out)?;
        } else {
            fs::copy(entry.path(), &out).at(&out)?;
        }
    }
    Ok(())
}
