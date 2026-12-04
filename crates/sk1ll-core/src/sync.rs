//! Plan/apply sync of skills and instructions into harnesses.
//!
//! `plan` is side-effect free so a front-end can show (and confirm) the diff;
//! `apply` re-checks ownership/state before touching anything, so a stale plan
//! can never delete or overwrite something sk1ll doesn't manage.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::assignment::Assignment;
use crate::hash::{HashCache, Stamp, copy_hash, hash_dir, hash_payload, hash_str};
use crate::instructions::{self, Rule};
use crate::machine::{Harness, InstructionsFormat, LinkMode};
use crate::skill::{ID_FILE, Origin, Skill};
use crate::{Error, IoExt, ItemId, Repo, Result};

mod ownership;
mod placed;
use crate::recovery::{self, Aside, Keep, Kind, SetAside};
use ownership::{
    DirLock, INDEX_DIR, Intent, Ownership, Scratch, create_anchor, index_entry, load_index, prune_indexes,
    retire_anchors, same_anchor,
};
pub(crate) use ownership::{FileId, intent_holds_recovery, mkdir_private};
pub use ownership::{INDEX_PATH, IndexEntry, PLACEMENT_MARKER};
pub use placed::skill_placement_origin;
pub(crate) use placed::{placement, remove_if_there};

/// Names excluded from skill content at every depth.
pub const SKILL_CONTENT_EXCLUSIONS: &[&str] = &[".git"];

/// What a skill's tree leaves out, by the depth below its root (1: directly
/// inside it) and name of an entry.
pub type Exclusion = fn(usize, &std::ffi::OsStr) -> bool;

/// What every skill copy and hash leaves out: [`SKILL_CONTENT_EXCLUSIONS`],
/// and the placement marker at the root of a harness copy. All an imported
/// skill's other content is vendored, `.sk1ll-id` included.
pub fn excluded_from_skill(depth: usize, name: &std::ffi::OsStr) -> bool {
    SKILL_CONTENT_EXCLUSIONS.iter().any(|excluded| name == *excluded) || (depth == 1 && name == PLACEMENT_MARKER)
}

/// What a personal skill's copies and hashes also leave out: its Item ID
/// sidecar, which identifies the repo item and is never sent to a harness.
pub fn excluded_from_personal_skill(depth: usize, name: &std::ffi::OsStr) -> bool {
    excluded_from_skill(depth, name) || name == ID_FILE
}

fn import_source(path: &Path) -> bool {
    path.parent().and_then(Path::file_name).is_some_and(|dir| dir == crate::skill::IMPORTED_DIR)
}

/// What a copy of the repo skill at `source` leaves out.
pub(crate) fn source_exclusion(source: &Path) -> Exclusion {
    if import_source(source) { excluded_from_skill } else { excluded_from_personal_skill }
}

/// Hash of the content a copy placement would send to a harness.
pub fn deploy_hash(source: &Path) -> Result<String> {
    if import_source(source) { copy_hash(source) } else { hash_dir(source) }
}

/// How every conflict over managed content edited by hand in a harness
/// ends its reason. What to run about it is the client's to say: the CLI
/// names the command, the GUI has its buttons.
pub const EDITED: &str = "edited by hand in the harness";
const BLOCK_EDITED: &str = "managed block edited by hand in the harness";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Create,
    Update,
    Remove,
    /// Something sk1ll doesn't manage (or a hand-edited managed block) is in
    /// the way; left alone.
    Conflict,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Skill {
        name: String,
        mode: LinkMode,
        source: Option<PathBuf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<ItemId>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        metadata_only: bool,
        /// Destination content hash or link identity observed while planning (`None`: absent).
        expected: Option<String>,
        expected_index: Option<IndexEntry>,
    },
    Instructions {
        rules: Vec<String>,
        content: Option<String>,
        /// Hash of the managed block as seen when planning; `apply` refuses
        /// to write if the file changed since.
        expected: Option<String>,
    },
    /// One rule as a file in a rules directory.
    Rule {
        file: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<ItemId>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        metadata_only: bool,
        /// `None` removes the file.
        content: Option<String>,
        /// Hash of the file as seen when planning (`None`: absent).
        expected: Option<String>,
        expected_index: Option<IndexEntry>,
    },
}

/// A file a harness would receive, for previewing.
#[derive(Debug, Clone, Serialize)]
pub struct RenderedFile {
    pub path: PathBuf,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Action {
    pub harness: String,
    pub kind: ActionKind,
    pub dest: PathBuf,
    pub item: Item,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlanOptions {
    /// Overwrite hand edits to managed content (copied skills, rule files,
    /// instruction blocks). Never affects content sk1ll doesn't manage.
    pub force: bool,
}

enum Existing {
    Missing,
    ManagedLink(PathBuf),
    ManagedCopy(String),
    Unmanaged(String),
}

pub mod unmanaged;

/// Repo content, resolved once per plan and filtered per harness by assignment.
struct Selection<'c> {
    skills: Vec<Skill>,
    rules: Vec<Rule>,
    /// Content hash of each repo skill a harness was compared against so
    /// far, by skill path: see [`Selection::source_hash`].
    source_hashes: RefCell<BTreeMap<PathBuf, String>>,
    /// Where planning finds the hashes of trees unchanged since an earlier
    /// plan (see [`plan_cached`]).
    cache: Option<&'c HashCache>,
}

impl<'c> Selection<'c> {
    fn new(repo: &Repo, cache: Option<&'c HashCache>) -> Result<Self> {
        let (skills, rules) = repo.content()?;
        Ok(Self { skills, rules, source_hashes: RefCell::default(), cache })
    }

    /// One look at a skill destination, for planning.
    fn observe(&self, dest: &Path) -> Result<Observed> {
        observe_skill_with(dest, self.cache)
    }

    /// Content hash of a repo skill, taken once per plan however many
    /// harnesses receive the skill. Every harness is thus judged against the
    /// same observation of the source; a source edited later in the plan is
    /// what the next plan sees, as with one edited right after it. `apply`
    /// never relies on this hash: it hashes the source it copies.
    fn source_hash(&self, skill: &Skill) -> Result<String> {
        if let Some(hash) = self.source_hashes.borrow().get(&skill.path) {
            return Ok(hash.clone());
        }
        let hash = match self.cache {
            Some(cache) => cache.deploy_hash(&skill.path)?,
            None => deploy_hash(&skill.path)?,
        };
        self.source_hashes.borrow_mut().insert(skill.path.clone(), hash.clone());
        Ok(hash)
    }

    fn skills_for(&self, assignment: &Assignment, harness: &str) -> Vec<&Skill> {
        let a = assignment.harness(harness);
        // An item without an Item ID yet has no toggle: the default applies.
        self.skills.iter().filter(|s| s.id.as_ref().map_or(a.new_skills_default, |id| a.skill_enabled(id))).collect()
    }

    /// Assignment picks rules by Item ID; a rule's own `harnesses:` restricts further.
    fn rules_for(&self, assignment: &Assignment, harness: &str, config: &Harness) -> Vec<&Rule> {
        let a = assignment.harness(harness);
        let kind = config.kind.as_deref();
        self.rules
            .iter()
            .filter(|f| {
                f.applies_to(harness, kind) && f.id.as_ref().map_or(a.new_rules_default, |id| a.rule_enabled(id))
            })
            .collect()
    }
}

/// What sync would do to bring `harnesses` in line with the repo and
/// `assignment`. Side-effect free.
pub fn plan(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    opts: PlanOptions,
) -> Result<Vec<Action>> {
    plan_with(repo, harnesses, assignment, opts, None)
}

/// [`plan`], taking the hashes of skill trees (repo sources and harness
/// placements) unchanged since an earlier plan from `cache`. The plan is the
/// same as [`plan`]'s, except that a change [`HashCache`] cannot see (one
/// within its racy window) waits for the next plan; `apply` checks every
/// action against the destination as it is, not as the cache has it.
pub fn plan_cached(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    opts: PlanOptions,
    cache: &HashCache,
) -> Result<Vec<Action>> {
    plan_with(repo, harnesses, assignment, opts, Some(cache))
}

fn plan_with(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    opts: PlanOptions,
    cache: Option<&HashCache>,
) -> Result<Vec<Action>> {
    let sel = Selection::new(repo, cache)?;
    let mut actions = Vec::new();
    for (hname, harness) in harnesses {
        plan_skills(repo, hname, harness, &sel, &sel.skills_for(assignment, hname), opts, &mut actions)?;
        if let Some(path) = harness.instructions_file() {
            let rules = sel.rules_for(assignment, hname, harness);
            match harness.instructions_format {
                InstructionsFormat::Block => plan_instructions(hname, &path, &rules, opts, &mut actions)?,
                InstructionsFormat::Rules => plan_rules(repo, hname, &path, &rules, opts, &mut actions)?,
            }
        }
    }
    Ok(actions)
}

/// A cheap fingerprint of everything in `harness` that planning its sync
/// reads, from `lstat` alone (see [`Stamp`]): its skills directory's own
/// entries, the whole tree of each one its ownership index records (and of
/// a change in progress), the index and sk1ll's scratch and recovery area,
/// and its instructions file or rules directory, with the scratch and
/// recovery area beside a block instructions file (and beside its target).
/// What planning reads through a symlink (a skills directory, an
/// instructions file or rules directory that is one) is stamped through it
/// ([`Stamp::through`]). The harness's own settings (paths, mode, format) are
/// part of it too. Unmanaged content below a skills directory's own entries
/// is left out, since planning does not look into it. Equal fingerprints mean
/// planning would see the same harness; one that is not
/// [settled](Stamp::settled) proves nothing yet.
pub fn harness_fingerprint(harness: &Harness) -> Result<Stamp> {
    let mut parts = Vec::new();
    if let Some(dir) = harness.skills_dir() {
        fn own_entries(depth: usize, _: &std::ffi::OsStr) -> bool {
            depth > 1
        }
        parts.push(("skills".to_string(), Stamp::through(&dir, Some(own_entries))?));
        let index = load_index(&dir)?;
        let names: BTreeSet<&str> =
            index.entries.keys().chain(index.pending.keys()).map(String::as_str).chain([INDEX_DIR, TMP_DIR]).collect();
        for name in names {
            parts.push((format!("skills/{name}"), Stamp::of(&dir.join(name), None, false)?));
        }
    }
    if let Some(path) = harness.instructions_file() {
        parts.push(("instructions".to_string(), Stamp::through(&path, None)?));
        if harness.instructions_format == InstructionsFormat::Block {
            // Block instructions are displaced into the directory holding
            // the file, or its target if it is a symlink.
            let mut holders: Vec<PathBuf> = path.parent().map(Path::to_path_buf).into_iter().collect();
            if let Ok(target) = fs::canonicalize(&path)
                && let Some(parent) = target.parent()
            {
                holders.push(parent.to_path_buf());
            }
            holders.dedup();
            for holder in holders {
                let tmp = holder.join(TMP_DIR);
                parts.push((format!("beside {}", holder.display()), Stamp::of(&tmp, None, false)?));
            }
        }
    }
    Ok(Stamp::combine(&format!("{harness:?}"), parts))
}

/// The instruction files a harness would receive, for previewing.
pub fn render_instructions(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    harness: &str,
) -> Result<Vec<RenderedFile>> {
    let h =
        harnesses.get(harness).ok_or_else(|| Error::Invalid(format!("unknown harness `{harness}` on this machine")))?;
    let Some(path) = h.instructions_file() else {
        return Ok(Vec::new());
    };
    let sel = Selection::new(repo, None)?;
    let rules = sel.rules_for(assignment, harness, h);
    Ok(match h.instructions_format {
        InstructionsFormat::Block => {
            instructions::render(&rules).map(|content| RenderedFile { path, content }).into_iter().collect()
        }
        InstructionsFormat::Rules => rules
            .iter()
            .map(|f| {
                let (file, content) = instructions::render_rule(f);
                RenderedFile { path: path.join(file), content }
            })
            .collect(),
    })
}

/// Read the destination and construct the complete file sync would write.
pub fn instruction_file_text(file: &RenderedFile, format: InstructionsFormat) -> Result<(Option<String>, String)> {
    let before = instructions::read_optional(&file.path)?;
    let next = match format {
        InstructionsFormat::Rules => file.content.clone(),
        InstructionsFormat::Block => {
            let text = before.as_deref().unwrap_or_default();
            let block = instructions::find_block(text, &file.path)?;
            if block.as_ref().is_some_and(|block| block.inner == file.content) {
                text.to_string()
            } else {
                instructions::splice(text, block.as_ref(), Some(&file.content))
            }
        }
    };
    Ok((before, next))
}

/// What sk1ll placed in `harness`: each managed skill, rule file and
/// instructions block as the Remove sync would make of it were it turned
/// off, or as a Conflict when it was edited by hand. Content sk1ll doesn't
/// manage is left out. Side-effect free; harness changes list it with this.
pub fn placed(repo: &Repo, hname: &str, harness: &Harness) -> Result<Vec<Action>> {
    let sel = Selection { skills: Vec::new(), rules: Vec::new(), source_hashes: RefCell::default(), cache: None };
    let opts = PlanOptions::default();
    let mut skills = Vec::new();
    plan_skills(repo, hname, harness, &sel, &[], opts, &mut skills)?;
    let mut actions = Vec::new();
    for a in skills {
        let Item::Skill { expected, expected_index, .. } = &a.item else {
            unreachable!("skill planning produces skill actions");
        };
        if a.kind == ActionKind::Remove && expected.is_none() {
            continue;
        }
        if a.kind == ActionKind::Conflict
            && matches!(classify(repo.root(), &a.dest, None, expected_index.as_ref())?, Existing::Unmanaged(_))
        {
            continue;
        }
        actions.push(a);
    }
    if let Some(path) = harness.instructions_file() {
        match harness.instructions_format {
            InstructionsFormat::Block => plan_instructions(hname, &path, &[], opts, &mut actions)?,
            InstructionsFormat::Rules => plan_rules(repo, hname, &path, &[], opts, &mut actions)?,
        }
    }
    actions.retain(|a| !matches!(&a.item, Item::Rule { expected: None, .. }));
    Ok(actions)
}

pub fn apply(repo: &Repo, action: &Action) -> Result<()> {
    apply_reviewed(repo, action, None)
}

/// Like [`apply`], only while the content it places is still as reviewed.
/// Refuses ([`Error::PullPending`]) while a pull is pending: its tree is
/// partial, so placements wait until it is finished.
pub fn apply_reviewed(repo: &Repo, action: &Action, reviewed_digest: Option<&str>) -> Result<()> {
    repo.require_no_pending_pull()?;
    match &action.item {
        Item::Skill { .. } => apply_skill(repo, action, false, reviewed_digest),
        Item::Instructions { content, expected, .. } => {
            apply_instructions(repo, action, content.as_deref(), expected.as_deref())
        }
        Item::Rule { .. } => apply_rule(repo, action),
    }
}

fn plan_skills(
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

fn plan_instructions(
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

fn plan_rules(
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

/// `result` of a change to the placement at `dest`, with the Item ID it now
/// has recorded once the change stood (a displaced edit is still reported).
fn record_placed(result: Result<()>, record: impl FnOnce() -> Result<()>) -> Result<()> {
    match result {
        Ok(()) => record(),
        Err(e @ Error::Displaced { .. }) => {
            record()?;
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// `result` of a change through [`swap_in`] to the placement `name` at
/// `dest`, with the record [`placed::prepare_placement`] prepared for it
/// settled by what the index says now: made if its entry is no longer
/// `before`. While the index still has the change's intent, the recovery
/// that settles the intent settles the record too.
fn settle_placed(
    lock: &DirLock,
    kind: Kind,
    name: &str,
    dest: &Path,
    before: Option<&IndexEntry>,
    result: Result<()>,
) -> Result<()> {
    let settled = (|| {
        let index = load_index(lock.dir)?;
        if index.pending.contains_key(name) {
            return Ok(());
        }
        placed::settle_placement(kind, dest, index.entries.get(name) != before)
    })();
    result.and(settled)
}

fn apply_rule(repo: &Repo, action: &Action) -> Result<()> {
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

fn apply_instructions(repo: &Repo, action: &Action, content: Option<&str>, expected: Option<&str>) -> Result<()> {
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
    let created = placed::created_block(dest)?;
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
        placed::record_created_block(dest, None)?;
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
        let created =
            published.map(|(file, payload)| placed::CreatedBlock { written: hash_str(&spliced), file, payload });
        placed::record_created_block(dest, created.as_ref())?;
    } else if created.is_some() {
        placed::record_created_block(dest, None)?;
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
    created: &placed::CreatedBlock,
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
    placed::record_created_block(dest, None)?;
    displaced.map_or(Ok(()), Err)
}

fn apply_skill(repo: &Repo, action: &Action, adopted: bool, reviewed_digest: Option<&str>) -> Result<()> {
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

/// `None`: absent. Opened without blocking, so a FIFO there can't stall the engine.
fn rule_identity(path: &Path) -> Result<Option<FileId>> {
    use crate::config_file::{Entry, open_entry};
    match open_entry(path)? {
        Entry::File(file, meta) => Ok(Some(FileId::read(&file, &meta, path)?)),
        _ => Ok(None),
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

/// One look at a skill destination.
struct Observed {
    /// The entry's identity (link target, or a directory's content hash
    /// and placement token), checked alongside its ownership record.
    /// Recovery compares just this fingerprint.
    state: Option<String>,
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

fn observe_skill(dest: &Path) -> Result<Observed> {
    observe_skill_with(dest, None)
}

/// [`observe_skill`], with the payload hash taken from `cache` while the
/// destination is unchanged: only for planning.
fn observe_skill_with(dest: &Path, cache: Option<&HashCache>) -> Result<Observed> {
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
fn placement_token(dir: &Path) -> Result<Option<String>> {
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

fn new_token() -> Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("could not generate a placement token: {e}")))?;
    Ok(crate::hash::hex(&bytes))
}

/// Scratch directory sk1ll keeps in the directories it writes to: in a
/// skills dir, replacements are staged in it (on the destination's
/// filesystem, so they can be renamed in), and everywhere it holds the
/// recovery entries of what sync displaced from that directory (see
/// [`recovery`]). Planning ignores it (as every `.sk1ll-*` entry), and with
/// no `SKILL.md` directly inside, no harness takes it for a skill.
pub(crate) const TMP_DIR: &str = ".sk1ll-tmp";

/// Names older versions staged and set aside skills under, next to the
/// skills themselves; recovered like the contents of [`TMP_DIR`].
const LEGACY_STAGE_PREFIX: &str = ".sk1ll-stage-";
const LEGACY_OLD_PREFIX: &str = ".sk1ll-old-";

pub(crate) fn changed_since_plan(dest: &Path) -> Error {
    Error::Invalid(format!("{} changed since the plan was made; re-run sync", dest.display()))
}

/// `.<file name>.<suffix>`, next to `path`.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{suffix}"))
}

/// Swaps the staged `stage` in at `dest`. The destination is checked
/// right before the swap, and again once the old entry has been moved into
/// the recovery area, putting it back if an edit slipped in between.
///
/// The old entry is never deleted: a writer with a file already open can
/// still change it after any check, so it stays in the recovery area (see
/// [`recovery`]), checked once more after the swap. If that last check finds
/// it changed, the swap still stands, and the result is the
/// [`Error::Displaced`] that reports it. The replacement only ever goes in
/// where nothing is (see [`place`]): whatever appears at `dest` meanwhile
/// stays, and the swap is called off. On error, `stage` is left for the
/// caller to remove.
fn swap_in(stage: Option<&Path>, dest: &Path, displace: Displace, intent: Option<Intent>) -> Result<Option<Error>> {
    let holder = dest.parent().unwrap_or(dest);
    let mut held = match displace.expected {
        Some(_) => {
            let placed = displace.ownership.map(Ownership::placed_payload).transpose()?.flatten();
            let mut aside = Aside::new(displace.kind, displace.harness, dest, holder)
                .of_repo(displace.repo)
                .expecting(displace.expected)
                .payload(placed.or(displace.baseline))
                .settled_by_intent(displace.ownership.is_some());
            if let Some((source, id, uncopied)) = displace.adopting {
                aside = aside.item(displace.repo, source, id, uncopied);
            }
            // Only Adopt keeps what it replaces; only a forced sync overwrites.
            debug_assert!(!(displace.overwritten && displace.keep));
            aside = aside.keep(match (displace.overwritten, displace.keep) {
                (true, _) => Keep::Overwritten,
                (false, true) => Keep::Unique,
                (false, false) => Keep::Routine,
            });
            Some(SetAside::begin(aside)?)
        }
        None => None,
    };
    let setup = || -> Result<()> {
        if let (Some(ownership), Some(intent)) = (displace.ownership, intent) {
            ownership.begin(intent.with_recovery(held.as_ref().map(|entry| entry.id().to_owned())))?;
        }
        crate::failpoint!(BeforeSwap, dest);
        if stage.is_some() && recovery::fingerprint(displace.kind, dest)?.as_deref() != displace.expected {
            return Err(changed_since_plan(dest));
        }
        crate::failpoint!(AfterCheck, dest);
        displace.check_ownership()
    };
    if let Err(e) = setup() {
        if let Some(held) = held {
            held.abandon();
        }
        return Err(e);
    }
    let backup = held.as_ref().map(SetAside::content);
    if let Some(error) = backup.as_deref().and_then(|backup| crate::failpoint_error!(RecoveryRename, backup)) {
        if let Some(held) = held {
            held.abandon();
        }
        return Err(error).at(dest);
    }
    let swapped = crate::placement::swap_managed(stage, dest, backup.as_deref(), || {
        if let Some(held) = &mut held {
            crate::failpoint!(AfterRename, dest);
            held.moved(dest)?;
            let intact = held.intact();
            crate::failpoint!(AfterAside, dest);
            if !intact? {
                return Err(changed_since_plan(dest));
            }
        }
        displace.check_ownership()
    });
    let outcome = match swapped {
        Ok(result) => result,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(changed_since_plan(dest)),
        Err(e) => Err(e).at(dest),
    };
    if let Err(e) = outcome {
        // Whatever the swap moved aside goes back where nothing is.
        if let Some(held) = held {
            held.put_back()?;
        }
        return Err(e);
    }
    crate::failpoint!(AfterSwap, dest);
    held.map_or(Ok(None), SetAside::finish)
}

fn remove_displacing(dest: &Path, displace: Displace) -> Result<Option<Error>> {
    swap_in(None, dest, displace, None)
}

/// How [`replace_file`] records the content it replaces.
struct Displace<'a> {
    /// The repo whose content is placed: recovery entries record where it came from.
    repo: &'a Repo,
    kind: Kind,
    harness: &'a str,
    /// The fingerprint the replaced content should have (`None`: there
    /// should be none, so any content found is someone else's).
    expected: Option<&'a str>,
    /// The index entry of a skill or rule file, rechecked right before each
    /// change. For [`replace_file`], also where it records its intent.
    ownership: Option<&'a Ownership<'a>>,
    /// Without `ownership`: the payload fingerprint the replaced content
    /// had, so its backup is pruned once it is unchanged and old enough
    /// (`None`: it is kept until discarded).
    baseline: Option<&'a str>,
    /// The repo item (its source and Item ID) the replaced content is, or
    /// was copied into, when no placement record says so: an unmanaged
    /// skill Adopt copied into the repo, or the repo's own version Adopt
    /// replaces. The recovery entry records it, so its Adopt goes back
    /// there. `true`: the skill holds what the copy left out (see
    /// [`holds_uncopied`]).
    adopting: Option<(&'a Path, Option<&'a ItemId>, bool)>,
    /// The replaced content may be the only copy of what it holds: its
    /// recovery entry is kept, changed, until adopted or discarded.
    keep: bool,
    /// The replaced content is a hand edit the user chose to overwrite (a
    /// forced sync): its entry is kept, changed, but needs no one (see
    /// [`recovery::State::Overwritten`]).
    overwritten: bool,
}

/// Whether the repo item at `path` (a skill directory or a rule file) is
/// exactly its committed version: each file what `HEAD` has there byte for
/// byte, with the mode checkout gives, every file `HEAD` has there present
/// (a Draft deletion is a change too), no directory without one and no
/// extended attribute. A backup of it then holds nothing the history lacks;
/// of anything else (a Draft edit, a private mode), it may be the only copy.
fn committed_exactly(repo: &Repo, path: &Path) -> bool {
    #[cfg(unix)]
    let check = || -> Result<bool> {
        use std::os::unix::fs::PermissionsExt;
        let root = repo.root();
        let Ok(rel) = path.strip_prefix(root) else { return Ok(false) };
        // From the skills repo, which may be a subdirectory of its Git
        // worktree: paths, given and listed, are relative to it.
        let tree = crate::git::Git::repo(root)?.literal().args(["ls-tree", "-r", "-z", "HEAD", "--"]).arg(rel).run()?;
        let mut committed = BTreeMap::new();
        for row in tree.split(|b| *b == 0).filter(|row| !row.is_empty()) {
            let Some(tab) = row.iter().position(|b| *b == b'\t') else { return Ok(false) };
            let header = String::from_utf8_lossy(&row[..tab]).into_owned();
            let fields: Vec<&str> = header.split(' ').collect();
            let [mode, "blob", oid] = fields.as_slice() else { return Ok(false) };
            committed
                .insert(root.join(crate::git::path_from_bytes(&row[tab + 1..])), (mode.to_string(), oid.to_string()));
        }
        let (mut paths, mut oids) = (Vec::new(), Vec::new());
        if committed.is_empty() {
            return Ok(false);
        }
        for entry in WalkDir::new(path) {
            let entry = entry.map_err(std::io::Error::from).at(path)?;
            let at = entry.path();
            let meta = fs::symlink_metadata(at).at(at)?;
            let mode = meta.permissions().mode() & 0o7777;
            if crate::hash::has_local_xattrs(at).at(at)? {
                return Ok(false);
            }
            if meta.is_dir() {
                if mode != crate::hash::checkout_mode(true) || fs::read_dir(at).at(at)?.next().is_none() {
                    return Ok(false);
                }
                continue;
            }
            let Some((committed_mode, oid)) = committed.remove(at) else { return Ok(false) };
            let executable = committed_mode == "100755";
            if !meta.is_file()
                || !executable && committed_mode != "100644"
                || mode != crate::hash::checkout_mode(executable)
            {
                return Ok(false);
            }
            paths.push(at.to_path_buf());
            oids.push(oid);
        }
        // Each one `HEAD` has must be there.
        if !committed.is_empty() {
            return Ok(false);
        }
        // As arguments: `--stdin-paths` would take a trailing CR off a name.
        let hashed = crate::git::Git::repo(root)?.args(["hash-object", "--no-filters", "--"]).args(&paths).text()?;
        Ok(hashed.lines().eq(oids.iter().map(String::as_str)))
    };
    #[cfg(not(unix))]
    let check = || -> Result<bool> { Ok(false) };
    check().unwrap_or(false)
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

impl Displace<'_> {
    fn check_ownership(&self) -> Result<()> {
        self.ownership.map_or(Ok(()), Ownership::check)
    }
}

/// Like [`instructions::write_file`] (atomic, through symlinks), but the new
/// text is staged first and `unchanged()` is checked right before the rename,
/// so an edit made while staging fails the write instead of being lost.
///
/// The rename still can't stop a writer that edits the file after that check
/// (or through a descriptor it already holds), so the old file (the symlink's
/// target, for a linked file) is first hard-linked into the recovery area
/// next to it, checked there against `expected` (calling the write off if it
/// changed), and checked once more after the rename; see [`swap_in`]. With
/// nothing there to replace (a create), the new file only goes in while
/// nothing is there (see [`place`]); a file that appeared meanwhile stays.
fn replace_file(
    path: &Path,
    text: &str,
    unchanged: impl FnOnce() -> Result<()>,
    displace: Displace,
    old: Keep,
) -> Result<Option<Error>> {
    replace_file_published(path, text, unchanged, displace, old).map(|(displaced, ..)| displaced)
}

/// The identity and payload fingerprint of a file sync published.
type Published = (FileId, String);

/// [`replace_file`], also returning the identity and payload fingerprint
/// of the file it published, read from the staged file before the rename,
/// and the identity of the file it replaced (`None`: there was none), read
/// from the link to it held in recovery: the very file the swap replaced,
/// whatever was checked before.
fn replace_file_published(
    path: &Path,
    text: &str,
    unchanged: impl FnOnce() -> Result<()>,
    displace: Displace,
    old: Keep,
) -> Result<(Option<Error>, Option<Published>, Option<FileId>)> {
    let real = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).at(path)?,
        _ => path.to_path_buf(),
    };
    let holder = real.parent().ok_or_else(|| Error::Invalid(format!("{} has no parent", real.display())))?;
    fs::create_dir_all(holder).at(holder)?;
    let _lock = DirLock::acquire(holder)?;
    let scratch = Scratch::open(holder)?;
    let leaf = real.file_name().expect("instructions file has a name").to_string_lossy();
    let tmp = scratch.path().join(format!("stage-block-{leaf}"));
    crate::config_file::write_new(&tmp, text.as_bytes())?;
    let fail = |e: Error| {
        let _ = fs::remove_file(&tmp);
        Err(e)
    };
    let published = match (rule_identity(&tmp), hash_payload(&tmp)) {
        (Ok(Some(file)), Ok(payload)) => Some((file, payload)),
        (Err(e), _) | (_, Err(e)) => return fail(e),
        _ => None,
    };
    crate::failpoint!(BeforeSwap, path);
    if let Err(e) = unchanged() {
        return fail(e);
    }
    crate::failpoint!(AfterCheck, path);
    let Displace { repo, kind, harness, expected, .. } = displace;
    let aside = Aside::new(kind, harness, path, holder).of_repo(repo).expecting(expected).keep(old);
    let mut held = match SetAside::begin(aside) {
        Ok(held) => held,
        Err(e) => return fail(e),
    };
    let verdict = match held.link(&real) {
        Ok(true) => held.intact().map(Some),
        Ok(false) if kind == Kind::Rule && expected.is_some() => Ok(Some(false)),
        Ok(false) => Ok(None),
        Err(e) => Err(e),
    };
    let (held, replaced) = match verdict {
        Ok(Some(true)) => match rule_identity(&held.content()) {
            Ok(replaced) => (Some(held), replaced),
            Err(e) => {
                held.abandon();
                return fail(e);
            }
        },
        // Nothing there (a create): nothing to displace.
        Ok(None) => {
            held.abandon();
            (None, None)
        }
        // Edited (or, for a create, made) since the check: left as it is.
        verdict => {
            held.abandon();
            return fail(verdict.err().unwrap_or_else(|| changed_since_plan(path)));
        }
    };
    crate::failpoint!(AfterAside, path);
    let swapped = displace.check_ownership().and_then(|()| match held {
        // The old file is held in recovery under a second name: replacing it loses nothing.
        Some(_) => fs::rename(&tmp, &real).at(&real),
        None => place_at(&tmp, &real),
    });
    if let Err(e) = swapped {
        if let Some(held) = held {
            held.abandon();
        }
        return fail(e);
    }
    crate::failpoint!(AfterSwap, path);
    let Some(held) = held else { return Ok((None, published, None)) };
    Ok((held.finish()?, published, replaced))
}

/// [`place`], with something at `to` reported as a change since the plan.
fn place_at(from: &Path, to: &Path) -> Result<()> {
    match place(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(changed_since_plan(to)),
        Err(e) => Err(e).at(to),
    }
}

/// Moves the file, symlink or directory `from` to `to`, atomically, unless
/// something is at `to`: then it fails with `AlreadyExists` and leaves both
/// alone. Sync puts content in place with this wherever nothing should be,
/// so that something that appears there at the last moment is never replaced.
///
/// - A file is hard-linked at `to` (`link(2)` never replaces anything), then
///   its old name is removed: still the same inode, so a writer holding it
///   open loses nothing.
/// - A symlink is made anew at `to` (`symlink(2)` never replaces either).
/// - A directory is renamed with `renameat2(RENAME_NOREPLACE)` on Linux.
///   Elsewhere, or on a filesystem that refuses the flag, it is checked to be
///   free and renamed: a directory can only ever be renamed over an empty
///   directory (rename fails on anything else), so that fallback can't lose
///   content either.
pub(crate) fn place(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(from)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, to)?;
        #[cfg(windows)]
        if fs::metadata(from).map(|m| m.is_dir()).unwrap_or(true) {
            symlink_dir(&target, to)?;
        } else {
            std::os::windows::fs::symlink_file(&target, to)?;
        }
        let _ = fs::remove_file(from).or_else(|_| fs::remove_dir(from));
        Ok(())
    } else if meta.is_dir() {
        rename_noreplace(from, to)
    } else {
        fs::hard_link(from, to)?;
        let _ = fs::remove_file(from);
        Ok(())
    }
}

/// `rename`, failing with `AlreadyExists` instead of replacing; see [`place`].
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let from_c = std::ffi::CString::new(from.as_os_str().as_bytes())?;
        let to_c = std::ffi::CString::new(to.as_os_str().as_bytes())?;
        // SAFETY: both arguments are valid NUL-terminated paths that outlive the call.
        let r = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD as libc::c_long,
                from_c.as_ptr(),
                libc::AT_FDCWD as libc::c_long,
                to_c.as_ptr(),
                libc::RENAME_NOREPLACE as libc::c_long,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // No such call, or a filesystem without the flag: the fallback below.
        if !matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)) {
            return Err(e);
        }
    }
    // Files and symlinks must keep their no-replace guarantee even when the
    // filesystem rejects the rename flag. place uses link/symlink creation.
    if !fs::symlink_metadata(from)?.is_dir() {
        return place(from, to);
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// Cleans up after a sync that was killed between renames, in every
/// harness: the changes it began in a managed directory are settled in its
/// index, replacements that were being staged are deleted, and old content
/// that was set aside (by older versions, next to the destination) is moved
/// into the recovery area. Recovery entries in the harnesses' own
/// directories that the state directory's index lost are listed again.
/// Returns the ids of the recovery entries it rescued into (see
/// [`crate::recovery`]). Planning never needs this (it
/// ignores such leftovers and reads pending changes as recovery will settle
/// them); [`apply`] does it for the directory it works in.
///
/// A managed directory's lock protects its stages from another sync's
/// recovery. A block's file siblings are recovered only with a repo lock.
/// Read-only paths (`sync --dry-run`, status, conflicts) must never call it.
pub fn recover(lock: Option<&crate::EngineLock>, harnesses: &BTreeMap<String, Harness>) -> Result<Vec<String>> {
    let mut rescued = Vec::new();
    for (hname, harness) in harnesses {
        if let Some(dir) = harness.skills_dir() {
            rescued.extend(recover_managed(hname, &dir, DirectoryKind::Skills)?);
        }
        if let Some(path) = harness.instructions_file() {
            match harness.instructions_format {
                InstructionsFormat::Block if lock.is_some() => {
                    rescued.extend(recover_file_siblings(hname, &path)?);
                    if let Some(holder) = real_file(&path).as_deref().and_then(Path::parent) {
                        recovery::reindex(holder)?;
                    }
                }
                InstructionsFormat::Block => {}
                InstructionsFormat::Rules => rescued.extend(recover_managed(hname, &path, DirectoryKind::Rules)?),
            }
        }
    }
    Ok(rescued)
}

/// The file a block instructions path stands for: its target if it is a
/// symlink (`None` if that dangles), else itself.
fn real_file(path: &Path) -> Option<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::canonicalize(path).ok(),
        _ => Some(path.to_path_buf()),
    }
}

pub(crate) fn read_dir_names(dir: &Path) -> Result<Vec<String>> {
    use std::io::ErrorKind;
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut names = Vec::new();
            for entry in entries {
                names.push(entry.at(dir)?.file_name().to_string_lossy().into_owned());
            }
            Ok(names)
        }
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(Vec::new()),
        Err(e) => Err(e).at(dir),
    }
}

#[derive(Clone, Copy)]
enum DirectoryKind {
    Skills,
    Rules,
}

/// [`recover_dir`] under the directory's lock, for a directory sync has
/// worked in: one without its state directory has nothing of sk1ll's to
/// recover, and gets none.
fn recover_managed(harness: &str, dir: &Path, directory: DirectoryKind) -> Result<Vec<String>> {
    if !dir.join(INDEX_DIR).is_dir() {
        return Ok(Vec::new());
    }
    let lock = DirLock::acquire(dir)?;
    let rescued = recover_dir(&lock, harness, directory)?;
    recovery::reindex(dir)?;
    Ok(rescued)
}

/// Settle the changes an interrupted sync began, discard staged
/// replacements and preserve any content left aside. The index records the
/// fingerprint of the last placement at its original name.
fn recover_dir(lock: &DirLock, harness: &str, directory: DirectoryKind) -> Result<Vec<String>> {
    settle_pending(lock, directory)?;
    retire_anchors(lock)?;
    prune_indexes(lock, std::time::SystemTime::now())?;
    let dir = lock.dir;
    let scratch = Scratch::open(dir)?;
    for name in read_dir_names(scratch.path())? {
        if name.starts_with("stage-") || name.starts_with(".index.json.sk1ll-tmp") {
            remove_entry(&scratch.path().join(name))?;
        }
    }
    let tmp = dir.join(TMP_DIR);
    let mut leftovers = Vec::new();
    for name in read_dir_names(dir)? {
        if let Some(entry) =
            name.strip_prefix(LEGACY_OLD_PREFIX).or_else(|| name.strip_prefix(LEGACY_STAGE_PREFIX)).or_else(|| {
                name.strip_prefix('.').and_then(|name| {
                    if matches!(directory, DirectoryKind::Rules) {
                        name.strip_suffix(".sk1ll-old").or_else(|| name.strip_suffix(".sk1ll-tmp"))
                    } else {
                        None
                    }
                })
            })
            && name != TMP_DIR
        {
            leftovers.push((dir.join(&name), entry.to_string()));
        }
    }
    let legacy = match tmp.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {
            let real = dir.canonicalize().at(dir)?.join(TMP_DIR);
            Some(Scratch::pin(&real)?)
        }
        Ok(_) => return Err(Error::Invalid(format!("{} is not a plain recovery directory", tmp.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).at(&tmp),
    };
    if let (DirectoryKind::Skills, Some(legacy)) = (directory, &legacy) {
        for name in read_dir_names(legacy.path())? {
            if let Some(entry) = name.strip_prefix("old-").or_else(|| name.strip_prefix("stage-")) {
                leftovers.push((legacy.path().join(&name), entry.to_string()));
            }
        }
    }
    let kind = match directory {
        DirectoryKind::Skills => Kind::Skill,
        DirectoryKind::Rules => Kind::Rule,
    };
    leftovers.into_iter().map(|(aside, name)| recovery::rescue(kind, harness, &dir.join(name), &aside, dir)).collect()
}

/// Records the outcome of each interrupted sync before cleaning its scratch.
fn settle_pending(lock: &DirLock, directory: DirectoryKind) -> Result<()> {
    let before = load_index(lock.dir)?;
    if before.pending.is_empty() {
        return Ok(());
    }
    recovery::reindex(lock.dir)?;
    let after = before.clone().settle(lock.dir)?;
    for (name, intent) in &before.pending {
        if let Some(id) = intent.recovery() {
            let dest = lock.dir.join(name);
            recovery::settle(id, &dest, intent.keeps_backup(after.entries.contains_key(name), &dest))?;
        }
    }
    let dest = lock.dir.join(INDEX_PATH);
    // The live destination and recovery directory must be durable first.
    crate::config_file::sync_dir(&lock.dir.join("index-publication"))?;
    lock.save(&before, &after, &dest)?;
    // Each change's placement record follows its settled outcome.
    let kind = match directory {
        DirectoryKind::Skills => Kind::Skill,
        DirectoryKind::Rules => Kind::Rule,
    };
    for name in before.pending.keys() {
        let made = after.entries.get(name) != before.entries.get(name);
        placed::settle_placement(kind, &lock.dir.join(name), made)?;
    }
    Ok(())
}

/// Leftovers next to a block instructions file (its target, if linked).
fn recover_file_siblings(harness: &str, path: &Path) -> Result<Vec<String>> {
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

/// Resolves a conflict the other way round: copies the harness's content back
/// into the repo, where it becomes a draft change. Works for copied skill
/// directories (into the skill's repo directory) and
/// `rules` files (into `instructions/<name>.md`, keeping the rule's
/// `harnesses:` key). The harness copy is then recorded as managed, so the
/// next plan has no conflict for it.
pub fn adopt(repo: &Repo, action: &Action) -> Result<()> {
    if action.kind != ActionKind::Conflict {
        return Err(Error::Invalid("only conflicts can be adopted".into()));
    }
    match &action.item {
        Item::Skill { name, .. } => adopt_skill(repo, &action.harness, &action.dest, name),
        Item::Rule { file, .. } => adopt_rule(repo, &action.harness, &action.dest, file),
        Item::Instructions { .. } => Err(Error::Invalid(
            "adopt isn't supported for block instructions; one block mixes several rules, so move the edits \
             into instructions/ by hand, or overwrite them with `sk1ll sync --force`"
                .into(),
        )),
    }
}

fn adopt_skill(repo: &Repo, harness: &str, src: &Path, name: &str) -> Result<()> {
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

/// The path and copy policy used for both Recovery preview and Adopt.
pub struct AdoptTarget {
    pub path: PathBuf,
    pub origin: Option<Origin>,
    pub placed_origin: Option<Origin>,
    pub(crate) existing: bool,
    skill_id: Option<ItemId>,
    rule: Option<Rule>,
}

impl AdoptTarget {
    /// Back where it was: a block instructions file, or a working-tree file pull displaced.
    pub(crate) fn at(dest: &Path) -> Self {
        Self {
            path: dest.to_path_buf(),
            origin: None,
            placed_origin: None,
            existing: false,
            skill_id: None,
            rule: None,
        }
    }
}

/// The repo's skills and rules ([`Repo::content`]).
pub(crate) type Inventory = (Vec<crate::Skill>, Vec<Rule>);

fn adopt_target(repo: &Repo, kind: Kind, dest: &Path, item_id: Option<&ItemId>) -> Result<AdoptTarget> {
    match kind {
        Kind::Instructions | Kind::Draft => Ok(AdoptTarget::at(dest)),
        _ => adopt_target_in(repo, &repo.content()?, kind, dest, item_id),
    }
}

/// [`adopt_target`] of a skill or rule file, against the repo's `inventory`.
pub(crate) fn adopt_target_in(
    repo: &Repo,
    (skills, rules): &Inventory,
    kind: Kind,
    dest: &Path,
    item_id: Option<&ItemId>,
) -> Result<AdoptTarget> {
    let leaf = dest.file_name().unwrap_or_default().to_string_lossy();
    let mut target = AdoptTarget::at(dest);
    let name = if kind == Kind::Rule { leaf.strip_suffix(".md").unwrap_or(&leaf) } else { &leaf };
    let named = |candidate: &str, id: Option<&ItemId>| match item_id {
        Some(item_id) => id == Some(item_id),
        None => candidate == name,
    };
    if kind == Kind::Skill {
        if let Some(skill) = skills.iter().find(|s| named(&s.name, s.id.as_ref())) {
            target.path = skill.path.clone();
            target.origin = Some(skill.origin);
            target.skill_id = skill.id.clone();
            target.existing = true;
        } else {
            if rules.iter().any(|rule| item_id.is_some() && rule.id.as_ref() == item_id) {
                return Err(recovery_target_changed(item_id));
            }
            target.path = repo.personal_dir().join(name);
            target.origin = Some(Origin::Personal);
            if repo.imported_dir().join(name).symlink_metadata().is_ok()
                || crate::Manifest::load(repo.root())?.import.contains_key(name)
            {
                return Err(recovery_target_changed(item_id));
            }
        }
    } else if let Some(rule) = rules.iter().find(|r| named(&r.name, r.id.as_ref())) {
        target.path = rule.path.clone();
        target.existing = true;
        target.rule = Some(rule.clone());
    } else {
        if skills.iter().any(|skill| item_id.is_some() && skill.id.as_ref() == item_id) {
            return Err(recovery_target_changed(item_id));
        }
        target.path = repo.root().join(instructions::INSTRUCTIONS_DIR).join(format!("{name}.md"));
    }
    if !target.existing && target.path.symlink_metadata().is_ok() {
        return Err(recovery_target_changed(item_id));
    }
    let name = if kind == Kind::Rule {
        target.path.file_stem().unwrap_or_default()
    } else {
        target.path.file_name().unwrap_or_default()
    };
    crate::imports::validate_name(&name.to_string_lossy())?;
    Ok(target)
}

/// Where Adopt copies the harness content at `src` (a skill or rule file,
/// `leaf` named there): the repo item sync placed it from, found by the
/// Item ID it recorded for the placement, whatever the item is called now
/// (it may have been renamed). Refused, naming what it found, when that ID
/// leads to no item now (deleted, or given a new ID) or to more than one.
/// Only a placement recorded without an Item ID is found by its name.
fn placed_target(repo: &Repo, kind: Kind, src: &Path, leaf: &str) -> Result<AdoptTarget> {
    let what = if kind == Kind::Rule { "rule" } else { "skill" };
    let name = if kind == Kind::Rule { leaf.strip_suffix(".md").unwrap_or(leaf) } else { leaf };
    let Some(Some(id)) = placed::placed_id(kind, src)? else {
        return adopt_target(repo, kind, Path::new(leaf), None);
    };
    let (skills, rules) = match repo.content() {
        Err(Error::DuplicateItemId { id: shared, first, second }) => {
            return Err(Error::Invalid(format!(
                "can't tell where to adopt `{name}`: Item ID `{shared}` is claimed by both {} and {}. Run `sk1ll \
                 repair-ids` first",
                first.display(),
                second.display()
            )));
        }
        content => content?,
    };
    let holders: Vec<(String, PathBuf)> = match kind {
        Kind::Rule => {
            rules.iter().filter(|r| r.id.as_ref() == Some(&id)).map(|r| (r.name.clone(), r.path.clone())).collect()
        }
        _ => skills.iter().filter(|s| s.id.as_ref() == Some(&id)).map(|s| (s.name.clone(), s.path.clone())).collect(),
    };
    match holders.as_slice() {
        [_] => adopt_target(repo, kind, Path::new(leaf), Some(&id)),
        // An Adopt of it that stopped half-way: the repo's version of the
        // item, with that ID, is in recovery, and its path is free again.
        [] if let Some(dest) = interrupted_adopt(repo, kind, &id)? => {
            let leaf = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
            adopt_target(repo, kind, Path::new(&leaf), None)
        }
        [] => {
            let same_name = match kind {
                Kind::Rule => rules.iter().any(|r| r.name == name),
                _ => skills.iter().any(|s| s.name == name),
            };
            let hint = match same_name {
                true => format!(
                    " The repo's {what} `{name}` has another Item ID, so it is another item; adopting would \
                     overwrite it."
                ),
                false => String::new(),
            };
            Err(Error::Invalid(format!(
                "can't adopt `{name}`: sync placed it as Item ID `{id}`, which no {what} in the repo has now (deleted, \
                 or given a new Item ID).{hint} Restore that {what} (`sk1ll restore`), or move {} out of the harness \
                 and add it again as a new {what}",
                src.display()
            )))
        }
        many => Err(Error::Invalid(format!(
            "can't tell where to adopt `{name}`: Item ID `{id}` belongs to {}. Run `sk1ll repair-ids` first",
            many.iter().map(|(name, path)| format!("`{name}` ({})", path.display())).collect::<Vec<_>>().join(", ")
        ))),
    }
}

/// The path of the repo item with Item ID `id` an Adopt moved into
/// recovery and didn't put a copy in place of: the entry is there, and
/// nothing is at its path.
fn interrupted_adopt(repo: &Repo, kind: Kind, id: &ItemId) -> Result<Option<PathBuf>> {
    for entry in recovery::records()? {
        if entry.harness != REPO_HOLDER || entry.kind != kind || !entry.dest.starts_with(repo.root()) {
            continue;
        }
        if fs::symlink_metadata(&entry.dest).is_ok() {
            continue;
        }
        let held = match kind {
            Kind::Rule => {
                let Ok(file) = fs::File::open(&entry.path) else { continue };
                instructions::read_explicit_id(file, &entry.path).ok().flatten()
            }
            _ => ItemId::read_skill(&entry.path).ok().flatten(),
        };
        if held.as_ref() == Some(id) {
            return Ok(Some(entry.dest));
        }
    }
    Ok(None)
}

pub(crate) fn recovery_target_changed(id: Option<&ItemId>) -> Error {
    let id = id.map_or_else(|| "unassigned".into(), ToString::to_string);
    Error::Invalid(format!(
        "Recovery cannot identify a safe destination for Item ID `{id}`. Pick a target for the recovered content"
    ))
}

pub fn copy_skill_for_diff(src: &Path, dest: &Path, origin: Origin) -> Result<()> {
    copy_dir(src, dest, origin_exclusion(origin))
}

fn origin_exclusion(origin: Origin) -> Exclusion {
    if origin == Origin::Imported { excluded_from_skill } else { excluded_from_personal_skill }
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
            crate::config_file::write_new(&stage.join(ID_FILE), format!("{id}\n").as_bytes())?;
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

/// The harness name recovery records for repo content that adopting replaced.
const REPO_HOLDER: &str = "repo";

/// Refuses a repo destination whose directories below the repo root are
/// reached through a symlink: what it leads to isn't the repo's to replace.
fn refuse_linked_parent(repo: &Repo, dest: &Path) -> Result<()> {
    let rel = dest
        .strip_prefix(repo.root())
        .map_err(|_| Error::Invalid(format!("refusing to adopt into {}: it is outside the repo", dest.display())))?;
    let mut at = repo.root().to_path_buf();
    for part in rel.parent().into_iter().flat_map(Path::components) {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(Error::Invalid(format!(
                    "refusing to adopt into {}: {} is not a plain directory",
                    dest.display(),
                    at.display()
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).at(&at),
        }
    }
    Ok(())
}

fn adopt_rule(repo: &Repo, harness: &str, src: &Path, file: &str) -> Result<()> {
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

/// What sk1ll owns in one directory, each entry settled (see [`Index::owned`]).
fn link_identity(path: &Path) -> String {
    format!("link:{path:?}")
}

/// Where the symlink `dest` leads (absolute, as written), and its canonical
/// target. A dangling one (a removed repo skill, say) has the canonical
/// target `recorded` if that names the same place: resolved lexically, so
/// `..` and `.` still match.
fn link_target(dest: &Path, recorded: Option<&Path>) -> Result<(PathBuf, Option<PathBuf>)> {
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

/// Whether what is at `dest` is the very object `entry` records (see
/// [`IndexEntry`]), looked at without following a symlink there.
fn holds(dest: &Path, entry: &IndexEntry) -> Result<bool> {
    let meta = match fs::symlink_metadata(dest) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).at(dest),
    };
    Ok(match entry {
        IndexEntry::Link { target, .. } => {
            meta.file_type().is_symlink() && link_target(dest, Some(target))?.1.as_ref() == Some(target)
        }
        IndexEntry::Copy { token, .. } => {
            meta.is_dir()
                && placement_token(dest)?.as_ref() == Some(token)
                && same_anchor(dest.parent().unwrap_or(dest), entry, &dest.join(PLACEMENT_MARKER))?
        }
        IndexEntry::Rule { file, .. } if meta.is_file() => {
            rule_identity(dest)?.as_ref() == Some(file) && same_anchor(dest.parent().unwrap_or(dest), entry, dest)?
        }
        IndexEntry::Rule { .. } => false,
    })
}

fn classify(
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

fn remove_entry(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path).at(path)?;
    if meta.file_type().is_symlink() {
        // Directory symlinks on Windows need remove_dir.
        fs::remove_file(path).or_else(|_| fs::remove_dir(path)).at(path)
    } else if meta.is_dir() {
        fs::remove_dir_all(path).at(path)
    } else {
        fs::remove_file(path).at(path)
    }
}

fn refuse_source_marker(source: &Path) -> Result<()> {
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

fn copy_dir(src: &Path, dest: &Path, exclude: Exclusion) -> Result<()> {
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

#[cfg(unix)]
fn symlink_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dest)
}

#[cfg(windows)]
fn symlink_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(src, dest)
}
