//! Plan/apply sync of skills and instructions into harnesses.
//!
//! `plan` is side-effect free so a front-end can show (and confirm) the diff;
//! `apply` re-checks ownership/state before touching anything, so a stale plan
//! can never delete or overwrite something sk1ll doesn't manage.
//!
//! This module is sync's interface: the plan and its actions, and the
//! dispatch of each action to the kind of item it places. Each kind keeps
//! its planning, applying and adopting together: `skill`, `rule` (rule
//! files) and `instructions` (the managed block), over the primitives they
//! share in `swap`, `interrupted` (recovery after an interrupted sync) and
//! `target` (where Adopt puts content in the repo).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::assignment::Assignment;
use crate::collections::Collections;
use crate::hash::{HashCache, Stamp, copy_hash, hash_dir, hash_payload, hash_str};
use crate::instructions::Rule;
use crate::machine::{Harness, InstructionsFormat, LinkMode};
use crate::skill::{ID_FILE, Origin, Skill};
use crate::{Error, IoExt, ItemId, ItemRef, Repo, Result};

mod instructions;
mod interrupted;
mod ownership;
mod placed;
mod rule;
mod skill;
mod swap;
mod target;
use crate::recovery::{self, Aside, Keep, Kind, SetAside};
pub(crate) use instructions::restore_instructions;
use instructions::{apply_instructions, plan_instructions, real_file, recover_file_siblings};
pub(crate) use interrupted::read_dir_names;
use interrupted::{DirectoryKind, recover_managed};
use ownership::{
    DirLock, INDEX_DIR, Intent, Ownership, Scratch, create_anchor, index_entry, load_index, prune_indexes,
    retire_anchors, same_anchor,
};
pub(crate) use ownership::{FileId, intent_holds_recovery, mkdir_private};
pub use ownership::{INDEX_PATH, IndexEntry, PLACEMENT_MARKER};
pub use placed::skill_placement_origin;
pub(crate) use placed::{placement, remove_if_there};
use rule::{adopt_rule, apply_rule, plan_rules};
pub(crate) use rule::{rule_into_repo, rule_state};
use skill::{Existing, Observed, adopt_skill, apply_skill, classify, copy_dir, observe_skill_with, plan_skills};
pub(crate) use skill::{copy_into_repo, holds_uncopied, skill_state};
pub(crate) use swap::{changed_since_plan, place, rename_noreplace};
pub(crate) use target::{REPO_HOLDER, adopt_target_in, recovery_target_changed};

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
pub const EDITED: &str = "edited by hand in the Harness";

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

pub mod unmanaged;

/// Repo content, resolved once per plan and filtered per harness by assignment.
struct Selection<'c> {
    skills: Vec<Skill>,
    rules: Vec<Rule>,
    collections: Collections,
    /// Content hash of each repo skill a harness was compared against so
    /// far, by skill path: see [`Selection::source_hash`].
    source_hashes: RefCell<BTreeMap<PathBuf, String>>,
    /// Where planning finds the hashes of trees unchanged since an earlier
    /// plan (see [`plan_cached`]).
    cache: Option<&'c HashCache>,
}

impl<'c> Selection<'c> {
    fn new(repo: &Repo, assignment: &Assignment, cache: Option<&'c HashCache>) -> Result<Self> {
        let (skills, rules) = repo.content()?;
        let collections = Collections::for_assignment(repo.root(), assignment)?;
        Ok(Self { skills, rules, collections, source_hashes: RefCell::default(), cache })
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
        self.skills.iter().filter(|s| a.skill_enabled(s.id.as_ref(), &self.collections)).collect()
    }

    /// Assignment picks rules by Item ID; a rule's own `harnesses:` restricts further.
    fn rules_for(&self, assignment: &Assignment, harness: &str, config: &Harness) -> Vec<&Rule> {
        let a = assignment.harness(harness);
        let kind = config.kind.as_deref();
        self.rules
            .iter()
            .filter(|f| f.applies_to(harness, kind) && a.rule_enabled(f.id.as_ref(), &self.collections))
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
    plan_with(repo, harnesses, assignment, opts, None, None)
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
    plan_with(repo, harnesses, assignment, opts, Some(cache), None)
}

/// All destinations selected by the planner, including ones already up to date.
/// A target is only a placement after apply succeeds and conflicts are removed.
pub type Targets = BTreeMap<ItemRef, (ItemId, Vec<String>)>;

pub struct Plan {
    pub actions: Vec<Action>,
    pub targets: Targets,
}

/// [`plan`], also returning every [`Targets`] destination.
pub fn plan_with_targets(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    opts: PlanOptions,
    cache: Option<&HashCache>,
) -> Result<Plan> {
    let mut targets = Targets::new();
    let actions = plan_with(repo, harnesses, assignment, opts, cache, Some(&mut targets))?;
    Ok(Plan { actions, targets })
}

fn plan_with(
    repo: &Repo,
    harnesses: &BTreeMap<String, Harness>,
    assignment: &Assignment,
    opts: PlanOptions,
    cache: Option<&HashCache>,
    mut targets: Option<&mut Targets>,
) -> Result<Vec<Action>> {
    let sel = Selection::new(repo, assignment, cache)?;
    // Keep an empty list for disabled items. An item first seen after planning
    // has no result at all, even if it reuses a name from this plan.
    if let Some(targets) = targets.as_deref_mut() {
        let skills = sel.skills.iter().filter_map(|s| Some((ItemRef::Skill(s.name.clone()), s.id.clone()?)));
        let rules = sel.rules.iter().filter_map(|r| Some((ItemRef::Rule(r.name.clone()), r.id.clone()?)));
        targets.extend(skills.chain(rules).map(|(item, id)| (item, (id, Vec::new()))));
    }
    let mut actions = Vec::new();
    for (hname, harness) in harnesses {
        let skills = sel.skills_for(assignment, hname);
        plan_skills(repo, hname, harness, &sel, &skills, opts, &mut actions)?;
        if let Some(targets) = targets.as_deref_mut()
            && harness.skills_dir().is_some()
        {
            for skill in skills.iter().filter(|s| s.name != INDEX_DIR) {
                if let Some((_, tools)) = targets.get_mut(&ItemRef::Skill(skill.name.clone())) {
                    tools.push(hname.clone());
                }
            }
        }
        if let Some(path) = harness.instructions_file() {
            let rules = sel.rules_for(assignment, hname, harness);
            if let Some(targets) = targets.as_deref_mut() {
                // An empty rule adds nothing to a managed block.
                let placed =
                    |r: &&&Rule| harness.instructions_format == InstructionsFormat::Rules || !r.body.is_empty();
                for rule in rules.iter().filter(placed) {
                    if let Some((_, tools)) = targets.get_mut(&ItemRef::Rule(rule.name.clone())) {
                        tools.push(hname.clone());
                    }
                }
            }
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
        harnesses.get(harness).ok_or_else(|| Error::Invalid(format!("unknown Harness `{harness}` on this machine")))?;
    let Some(path) = h.instructions_file() else {
        return Ok(Vec::new());
    };
    let sel = Selection::new(repo, assignment, None)?;
    let rules = sel.rules_for(assignment, harness, h);
    Ok(match h.instructions_format {
        InstructionsFormat::Block => {
            crate::instructions::render(&rules).map(|content| RenderedFile { path, content }).into_iter().collect()
        }
        InstructionsFormat::Rules => rules
            .iter()
            .map(|f| {
                let (file, content) = crate::instructions::render_rule(f);
                RenderedFile { path: path.join(file), content }
            })
            .collect(),
    })
}

/// Read the destination and construct the complete file sync would write.
pub fn instruction_file_text(file: &RenderedFile, format: InstructionsFormat) -> Result<(Option<String>, String)> {
    let before = crate::instructions::read_optional(&file.path)?;
    let next = match format {
        InstructionsFormat::Rules => file.content.clone(),
        InstructionsFormat::Block => {
            let text = before.as_deref().unwrap_or_default();
            let block = crate::instructions::find_block(text, &file.path)?;
            if block.as_ref().is_some_and(|block| block.inner == file.content) {
                text.to_string()
            } else {
                crate::instructions::splice(text, block.as_ref(), Some(&file.content))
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
    let sel = Selection {
        skills: Vec::new(),
        rules: Vec::new(),
        collections: Collections::default(),
        source_hashes: RefCell::default(),
        cache: None,
    };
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
    let _operation = recovery::Operation::begin(recovery::Reason::Sync);
    repo.require_no_pending_pull()?;
    match &action.item {
        Item::Skill { .. } => apply_skill(repo, action, false, reviewed_digest),
        Item::Instructions { content, expected, .. } => {
            apply_instructions(repo, action, content.as_deref(), expected.as_deref())
        }
        Item::Rule { .. } => apply_rule(repo, action),
    }
}

/// Scratch directory sk1ll keeps in the directories it writes to: in a
/// skills dir, replacements are staged in it (on the destination's
/// filesystem, so they can be renamed in), and everywhere it holds the
/// recovery entries of what sync displaced from that directory (see
/// [`recovery`]). Planning ignores it (as every `.sk1ll-*` entry), and with
/// no `SKILL.md` directly inside, no harness takes it for a skill.
pub(crate) const TMP_DIR: &str = ".sk1ll-tmp";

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
    let _operation = recovery::Operation::begin(recovery::Reason::Sync);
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

/// Resolves a conflict the other way round: copies the harness's content back
/// into the repo, where it becomes a draft change. Works for copied skill
/// directories (into the skill's repo directory) and
/// `rules` files (into `instructions/<name>.md`, keeping the rule's
/// `harnesses:` key). The harness copy is then recorded as managed, so the
/// next plan has no conflict for it.
pub fn adopt(repo: &Repo, action: &Action) -> Result<()> {
    let _operation = recovery::Operation::begin(recovery::Reason::Adopt);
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

pub fn copy_skill_for_diff(src: &Path, dest: &Path, origin: Origin) -> Result<()> {
    copy_dir(src, dest, origin_exclusion(origin))
}

fn origin_exclusion(origin: Origin) -> Exclusion {
    if origin == Origin::Imported { excluded_from_skill } else { excluded_from_personal_skill }
}
