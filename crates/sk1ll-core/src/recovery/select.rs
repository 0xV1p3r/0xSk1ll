//! Restoring or discarding several entries at once, as the user reviewed
//! them: a plan that changes nothing, then the change, which acts only on
//! what was reviewed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::adopt::{self, Resolver};
use super::store::{self, Record, keep_entry, release};
use super::usage::{Measured, Usage};
use super::{Kind, Operation, Reason, State, item_of};
use crate::hash::{Stamp, hash_payload, hash_str};
use crate::sync::AdoptTarget;
use crate::{Error, ItemRef, Repo, Result};

/// What is where a restored entry goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// Nothing.
    Vacant,
    /// The last commit's version, which is set aside in turn.
    Committed,
    /// Draft changes: the entry is refused, so they stay.
    Draft,
    /// The instructions file of a Harness, which is set aside in turn.
    Harness,
}

/// What restoring one entry would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreStep {
    pub id: String,
    pub item: ItemRef,
    pub harness: String,
    /// Where it goes, if that can be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What is there now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holds: Option<Destination>,
    /// Whether commits changed what is there since the entry's content was
    /// placed in its Harness (set aside, for a file of the skills repo):
    /// restoring it takes them back. `None` where that can't be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_since: Option<bool>,
    /// Why it can't be restored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// The other entries of the selection that go to the same place: none of
    /// them is restored until the user picks one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_place: Vec<String>,
}

/// What restoring a selection would do ([`restore_plan`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePlan {
    pub entries: Vec<RestoreStep>,
    /// Of everything the plan was made from.
    pub fingerprint: String,
}

/// What became of one entry of a restored selection ([`restore`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restored {
    pub id: String,
    pub item: ItemRef,
    /// Where its content went; `None`: it wasn't restored, and `error` says
    /// why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Why it wasn't restored; for one that was, what the user should know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The entry is still in Recovery: it wasn't restored, or it holds
    /// something the restored version left out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// What deleting one entry would lose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardStep {
    pub id: String,
    pub item: ItemRef,
    pub harness: String,
    pub state: State,
    /// It may hold a change that exists nowhere else.
    pub only_copy: bool,
    pub usage: Usage,
    /// Why it can't be deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// Of what it holds now, for [`Listed`].
    pub fingerprint: String,
}

/// What deleting a selection would lose ([`discard_plan`]). `usage` and
/// `only_copies` leave out the refused ones, which stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardPlan {
    pub entries: Vec<DiscardStep>,
    pub usage: Usage,
    pub only_copies: usize,
}

/// An entry as the user saw it in a [`DiscardPlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub id: String,
    pub fingerprint: String,
}

/// What became of one entry of a discarded selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discarded {
    pub id: String,
    /// Why it is still in Recovery; `None`: it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A fingerprint of what the entry holds. Content that can't be read (no
/// permission, a socket) counts by its metadata.
fn fingerprint(record: &Record) -> String {
    let held = hash_payload(&record.path).ok().or_else(|| stamped(record));
    listed_as(&record.id, &held.unwrap_or_else(|| "unreadable".into()))
}

/// What the metadata of the entry's content says; `None` if not even that
/// can be read.
fn stamped(record: &Record) -> Option<String> {
    Stamp::of(&record.path, None, false).ok().map(|stamp| stamp.digest().to_owned())
}

fn listed_as(id: &str, held: &str) -> String {
    hash_str(&format!("{id}\n{held}"))
}

/// The entries `ids`, each once.
fn select(ids: &[String]) -> Result<Vec<Record>> {
    let mut seen = std::collections::BTreeSet::new();
    ids.iter().filter(|id| seen.insert(*id)).map(|id| store::get(id)).collect()
}

/// What [`restore`] of the entries `ids` would do. Changes nothing.
pub fn restore_plan(repo: &Repo, ids: &[String]) -> Result<RestorePlan> {
    plan_records(repo, &select(ids)?)
}

fn plan_records(repo: &Repo, records: &[Record]) -> Result<RestorePlan> {
    let resolver = Resolver::new(repo);
    let targets: Vec<Result<AdoptTarget>> = records.iter().map(|record| target_of(&resolver, record)).collect();
    // The files of the repo's own working tree are checked as one: each check
    // reads the index and `HEAD`.
    let own: Vec<&Record> =
        records.iter().zip(&targets).filter(|(r, t)| r.kind == Kind::Draft && t.is_ok()).map(|(r, _)| r).collect();
    let mut checked = match own.is_empty() {
        true => Vec::new(),
        false => match crate::draft::check_adopt_displaced(repo, &own) {
            Ok(checked) => checked,
            Err(e) => own.iter().map(|_| Err(Error::Invalid(e.to_string()))).collect(),
        },
    }
    .into_iter();
    let drafted = drafted(repo)?;
    let mut steps = Vec::new();
    let mut places = Vec::new();
    let mut inputs = String::new();
    for (record, target) in records.iter().zip(targets) {
        let mut step = RestoreStep {
            id: record.id.clone(),
            item: item_of(record, repo.root()),
            harness: record.harness.clone(),
            target: None,
            holds: None,
            changed_since: None,
            refused: None,
            same_place: Vec::new(),
        };
        inputs.push_str(&fingerprint(record));
        let mut place = None;
        match target {
            Err(e) => step.refused = Some(e.to_string()),
            Ok(target) => {
                let at = below(repo, &target.path);
                let holds = match record.kind {
                    Kind::Instructions => Ok(Destination::Harness),
                    Kind::Draft => match checked.next().expect("one check per entry") {
                        Ok(true) => Ok(Destination::Vacant),
                        Ok(false) => Ok(Destination::Committed),
                        Err(e) => {
                            // Refused for the Draft changes there, unless it is about something else.
                            step.holds = drafted.iter().any(|path| path == &at).then_some(Destination::Draft);
                            Err(e)
                        }
                    },
                    _ if fs::symlink_metadata(&target.path).is_err() => Ok(Destination::Vacant),
                    _ if has_draft(&drafted, &at) => {
                        step.holds = Some(Destination::Draft);
                        Err(over_draft(&step.item, &record.id))
                    }
                    _ => Ok(Destination::Committed),
                };
                match holds {
                    Ok(holds) => {
                        step.holds = Some(holds);
                        if holds == Destination::Committed {
                            step.changed_since = changed_since(repo, record, &at);
                        }
                    }
                    Err(e) => step.refused = Some(e.to_string()),
                }
                match Stamp::of(&target.path, None, false) {
                    Ok(stamp) => inputs.push_str(stamp.digest()),
                    Err(_) => inputs.push_str("unreadable"),
                }
                step.target = Some(target.path.display().to_string());
                place = Some(at);
            }
        }
        steps.push(step);
        places.push(place);
    }
    for i in 0..steps.len() {
        let same = |j: &usize| {
            let (Some(a), Some(b)) = (&places[i], &places[*j]) else { return false };
            i != *j && steps[*j].refused.is_none() && (a.starts_with(b) || b.starts_with(a))
        };
        if steps[i].refused.is_none() {
            steps[i].same_place = (0..steps.len()).filter(same).map(|j| steps[j].id.clone()).collect();
        }
    }
    let head = crate::git::plumbing::rev(repo.root(), "HEAD")?.unwrap_or_default();
    let planned = serde_json::to_string(&steps).map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(RestorePlan { entries: steps, fingerprint: hash_str(&format!("{head}\n{planned}\n{inputs}")) })
}

/// Where Adopt puts `record`, or why it can't.
fn target_of(resolver: &Resolver, record: &Record) -> Result<AdoptTarget> {
    if record.kind == Kind::Skill && fs::symlink_metadata(&record.path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(Error::Invalid(format!(
            "recovered copy `{}` is a skill link, which holds no content of its own; discard it",
            record.id
        )));
    }
    resolver.resolve(record, true)
}

/// `path` from the skills repo's root, as Draft paths are; as it is outside it.
fn below(repo: &Repo, path: &Path) -> PathBuf {
    let root = repo.root();
    path.strip_prefix(root)
        .ok()
        .or_else(|| path.strip_prefix(root.canonicalize().ok()?).ok())
        .unwrap_or(path)
        .to_path_buf()
}

/// The paths with Draft changes.
fn drafted(repo: &Repo) -> Result<Vec<PathBuf>> {
    Ok(repo.draft()?.into_iter().flat_map(|item| item.paths).collect())
}

fn has_draft(drafted: &[PathBuf], at: &Path) -> bool {
    drafted.iter().any(|path| path.starts_with(at))
}

fn over_draft(item: &ItemRef, id: &str) -> Error {
    Error::Invalid(format!(
        "{item} has Draft changes, which this would replace. Commit or restore them before adopting `{id}`"
    ))
}

/// See [`RestoreStep::changed_since`]; `at` is from the repo's root.
fn changed_since(repo: &Repo, record: &Record, at: &Path) -> Option<bool> {
    let then = match (&record.provenance, record.reason) {
        (Some(from), _) => from.head.clone()?,
        // A pull set it aside because its commits change that path.
        (None, Reason::Pull) => return Some(true),
        // Where `HEAD` was then, by its reflog.
        (None, _) => {
            let spec = format!("HEAD@{{{} +0000}}", record.displaced_at);
            crate::git::plumbing::rev(repo.root(), &spec).ok()??
        }
    };
    let git = crate::git::Git::repo(repo.root()).ok()?.literal();
    let out = git.args(["diff", "--quiet", "--no-ext-diff", &then, "HEAD", "--"]).arg(at).output().ok()?;
    match out.status.code() {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

/// Restores the entries `ids` as reviewed in the [`RestorePlan`] with this
/// `fingerprint`: each by [`super::adopt`]'s rules, carrying on past one
/// that is refused. Nothing is restored if anything the plan was made from
/// changed since ([`Error::Changed`]). Never over Draft changes, and never
/// two entries to one place.
pub fn restore(repo: &Repo, ids: &[String], reviewed: &str, lock: &crate::EngineLock) -> Result<Vec<Restored>> {
    let _operation = Operation::begin(Reason::Adopt);
    let changed =
        || Error::Changed("the recovered copies, or where they go, changed since the preview; preview again".into());
    let records = select(ids).map_err(|_| changed())?;
    let plan = plan_records(repo, &records)?;
    if plan.fingerprint != reviewed {
        return Err(changed());
    }
    let mut results = Vec::new();
    for (step, record) in plan.entries.into_iter().zip(&records) {
        let RestoreStep { id, item, target, refused, same_place, .. } = step;
        let restored = match refused {
            Some(why) => Err(Error::Invalid(why)),
            None if !same_place.is_empty() => Err(Error::Invalid(format!(
                "it goes to the same place as {}; restore only one of them",
                same_place.join(", ")
            ))),
            None => restore_one(repo, record, target.as_deref(), &item, lock),
        };
        let (target, error) = match restored {
            Ok(path) => (Some(path.display().to_string()), None),
            // It went in; what it replaced was written to meanwhile, and is kept.
            Err(e @ Error::Displaced { .. }) => (target, Some(e.to_string())),
            Err(e) => (None, Some(e.to_string())),
        };
        let kept = !matches!(store::find(&id), Ok(None));
        results.push(Restored { id, item, target, error, kept });
    }
    Ok(results)
}

fn restore_one(
    repo: &Repo,
    record: &Record,
    target: Option<&str>,
    item: &ItemRef,
    lock: &crate::EngineLock,
) -> Result<PathBuf> {
    // The user goes on editing while the entries before this one go in.
    if matches!(record.kind, Kind::Skill | Kind::Rule)
        && let Some(target) = target.map(Path::new)
        && fs::symlink_metadata(target).is_ok()
        && has_draft(&drafted(repo)?, &below(repo, target))
    {
        return Err(over_draft(item, &record.id));
    }
    adopt::adopt(repo, &record.id, lock)
}

/// What deleting the entries `ids` for good would lose. Changes nothing.
pub fn discard_plan(repo: &Repo, ids: &[String]) -> Result<DiscardPlan> {
    let resolver = Resolver::new(repo);
    let mut entries = Vec::new();
    let mut total = Measured::default();
    for record in select(ids)? {
        let refused = adopt::check_discard(&resolver, &record).err().map(|e| e.to_string());
        let measured = Measured::entry(&record.path);
        if refused.is_none() {
            total.add(&measured);
        }
        let state = record.state();
        entries.push(DiscardStep {
            item: item_of(&record, repo.root()),
            state,
            only_copy: state != State::Unchanged,
            usage: measured.usage(),
            refused,
            fingerprint: fingerprint(&record),
            harness: record.harness,
            id: record.id,
        });
    }
    let only_copies = entries.iter().filter(|entry| entry.only_copy && entry.refused.is_none()).count();
    Ok(DiscardPlan { entries, usage: total.usage(), only_copies })
}

/// Deletes for good exactly the entries `listed`, each only while it holds
/// what it did when it was listed: one written to since stays, and so does
/// one that is refused (see [`super::discard`]), or whose content may exist
/// nowhere else unless `only_copies` says the user agreed to that. One that
/// is gone already is done.
pub fn discard_reviewed(repo: &Repo, listed: &[Listed], only_copies: bool) -> Vec<Discarded> {
    let resolver = Resolver::new(repo);
    let by_id: BTreeMap<&str, &str> = listed.iter().map(|l| (l.id.as_str(), l.fingerprint.as_str())).collect();
    by_id
        .into_iter()
        .map(|(id, fingerprint)| {
            let error = discard_one(&resolver, id, fingerprint, only_copies).err().map(|e| e.to_string());
            Discarded { id: id.into(), error }
        })
        .collect()
}

fn discard_one(resolver: &Resolver, id: &str, reviewed: &str, only_copies: bool) -> Result<()> {
    let changed = || Error::Changed("it was written to since it was listed, so it is kept".into());
    let Some(record) = store::find(id)? else { return Ok(()) };
    adopt::check_discard(resolver, &record)?;
    if fingerprint(&record) != reviewed {
        return Err(changed());
    }
    if record.state() != State::Unchanged && !only_copies {
        return Err(Error::Invalid("it may hold a change that exists nowhere else, which wasn't confirmed".into()));
    }
    let held = match hash_payload(&record.path) {
        Ok(held) => held,
        // One that couldn't be read when it was listed can't go file by file
        // either: as it is, on the user's word, like any discard.
        Err(_) if stamped(&record).is_some_and(|held| listed_as(id, &held) == reviewed) => return adopt::delete(id),
        // This one could, so something is writing to it.
        Err(_) => return Err(changed()),
    };
    if listed_as(id, &held) != reviewed {
        return Err(changed());
    }
    let root = store::root()?;
    let Some(dir) = store::locate(&root, id) else { return Ok(()) };
    // File by file, each only while it is what was hashed: a write that gets
    // in now stays.
    if !crate::hash::remove_payload(&record.path, &held)? {
        keep_entry(&dir)?;
        return Err(changed());
    }
    match release(&root, id, &dir)? {
        true => Ok(()),
        false => Err(changed()),
    }
}
