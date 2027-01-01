//! Why an item is, or isn't, in a Harness of this Machine: its Assignment,
//! whether it applies there, where it is placed and what is in the way.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::collections::{Collections, Decided};
use crate::draft::{Change, shell_quote};
use crate::git::{RepoGit, plumbing};
use crate::instructions::{self, INSTRUCTIONS_DIR};
use crate::item_id::working_inventory;
use crate::machine::InstructionsFormat;
use crate::recovery;
use crate::sync::{EDITED, IndexEntry, PLACEMENT_MARKER, unmanaged};
use crate::{
    Action, ActionKind, Assignment, Error, Harness, Item, ItemId, ItemRef, LinkMode, MachineConfig, Repo, Result, Rule,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Explanation {
    pub item: ItemRef,
    /// `None`: it has none yet and follows the defaults.
    pub id: Option<ItemId>,
    pub harnesses: Vec<HarnessExplanation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessExplanation {
    pub harness: String,
    pub setting: Setting,
    /// Why the item can't go to this Harness whatever its Assignment says (a
    /// Rule's `harnesses:`, no skills directory, a disabled Harness).
    /// `None`: it applies.
    pub not_applicable: Option<String>,
    pub placement: Placement,
    /// What is wrong or still to happen, most important first.
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub source: SettingSource,
    pub enabled: bool,
    /// The collections it is in that are set in this Harness, those that are
    /// on first. They decide unless the item has a toggle of its own.
    #[serde(default)]
    pub collections: Vec<CollectionSetting>,
}

/// A collection's setting in one Harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionSetting {
    pub id: ItemId,
    pub name: String,
    pub on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    /// A toggle set for this item in this Harness.
    Explicit,
    /// The collections it is in that are set there: on if any of them is.
    Collection,
    /// The Harness's default for new Skills or Rules.
    HarnessDefault,
    /// The Harness has no Assignment of its own: what a new Harness gets.
    NewHarnessDefault,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub state: PlacementState,
    /// Where it is, or would go.
    pub dest: Option<PathBuf>,
    /// Skills only: how it is placed.
    pub mode: Option<LinkMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementState {
    /// In place and up to date, checked now.
    Placed,
    /// The next sync creates or updates it.
    Pending,
    /// The next sync takes it out.
    PendingRemoval,
    /// Something sk1ll won't overwrite is in the way.
    Conflict,
    /// Not there, as it should be.
    NotPlaced,
    /// It could not be checked.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub message: String,
    /// What to do about it, in words any client can show.
    pub action: Option<String>,
    /// The CLI command that does it.
    pub command: Option<String>,
}

impl Issue {
    fn new(message: impl Into<String>, action: impl Into<String>) -> Self {
        Self { message: message.into(), action: Some(action.into()), command: None }
    }

    fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Why nothing could be planned, from the error planning stopped at.
    pub fn cannot_plan(error: &Error) -> Self {
        match error {
            Error::DuplicateItemId { .. } => {
                Self::new(format!("Sync can't tell the items apart: {error}."), "Give each item an Item ID of its own.")
                    .command("sk1ll repair-ids")
            }
            Error::PullPending => Self::pull_pending(&[]),
            _ => {
                Self::new(format!("Sync can't work out what to place: {error}"), "Fix what it names, then sync again.")
            }
        }
    }

    /// The repo came from elsewhere, and the user has yet to say where its
    /// content may go.
    pub fn review_harnesses() -> Self {
        Self::new(
            "This Machine's Harnesses are under review: nothing from this repo is placed until you confirm them.",
            "Choose the Harnesses, then confirm.",
        )
        .command("sk1ll harnesses confirm")
    }

    /// A pull stopped half-way, `items` being in its way.
    pub fn pull_pending(items: &[ItemRef]) -> Self {
        let message = "A pull stopped half-way, so sync leaves the Harnesses alone until it finishes.";
        let action = if items.is_empty() {
            "Pull again to finish it.".to_string()
        } else {
            format!("Copy your edits to {} aside, restore them, then pull again.", names(items))
        };
        Self::new(message, action).command("sk1ll pull")
    }
}

fn names(items: &[ItemRef]) -> String {
    items.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

/// `items` as arguments of a command.
fn arguments(items: &[ItemRef]) -> String {
    items.iter().map(|item| shell_quote(&item.to_string())).collect::<Vec<_>>().join(" ")
}

/// An item of the repo to explain, found without needing the rest of the
/// repo to be well-formed.
#[derive(Debug, Clone)]
pub struct Subject {
    pub item: ItemRef,
    pub id: Option<ItemId>,
    presence: Presence,
    /// A Rule's routing and body; `None` for a Skill, or if it is malformed.
    rule: Option<Rule>,
    /// The Import of the same name that this personal skill stands in for.
    shadows_import: bool,
    root: PathBuf,
    /// The Rules' texts, now and as committed, once a block has to be read.
    versions: std::sync::OnceLock<Vec<Rule>>,
}

/// Whether a block, which doesn't record its Rules, holds one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Yes,
    /// It holds text that another Rule has as well, or that no Rule has now
    /// or had when last committed: an older version of some Rule.
    Perhaps,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Presence {
    InRepo,
    /// Gone from the repo, but in the Baseline.
    Deleted,
    /// Its Item ID is another item's now.
    Renamed(ItemRef),
}

impl Subject {
    /// The item `input` names (`skill:<name>`, `rule:<name>` or a bare name):
    /// in the repo as it is, else in the Baseline. `None`: in
    /// neither. An ambiguous name is an error. Writes nothing.
    pub fn find(root: &Path, input: &str) -> Result<Option<Self>> {
        let kinds: Vec<ItemRef> = match input.split_once(':') {
            Some(("skill" | "rule", _)) => vec![input.parse()?],
            _ => vec![ItemRef::Skill(input.into()), ItemRef::Rule(input.into())],
        };
        let one = |found: Vec<(ItemRef, Option<ItemId>)>| match found.len() {
            0 | 1 => Ok(found.into_iter().next()),
            _ => Err(Error::Invalid(format!(
                "`{input}` is both a skill and a rule; say `skill:{input}` or `rule:{input}`"
            ))),
        };
        let inventory = working_inventory(root);
        let named = |(item, _): &(ItemRef, Option<ItemId>)| kinds.contains(item);
        if let Some((item, id)) = one(inventory.items.iter().filter(|e| named(e)).cloned().collect())? {
            let rule = match &item {
                ItemRef::Rule(name) => {
                    let path = root.join(INSTRUCTIONS_DIR).join(format!("{name}.md"));
                    let text = instructions::read_optional(&path).ok().flatten();
                    text.and_then(|text| instructions::parse_rule(&text, path, id.clone()).ok())
                }
                _ => None,
            };
            let shadows_import = inventory.unlisted.iter().any(|(import, ..)| *import == item);
            return Ok(Some(Self {
                item,
                id,
                presence: Presence::InRepo,
                rule,
                shadows_import,
                root: root.into(),
                versions: Default::default(),
            }));
        }
        let head = plumbing::rev(root, "HEAD")?;
        if let Some(revision) = head {
            let found = crate::content::item_ids_at(root, &revision)?.into_iter().filter(|e| named(e)).collect();
            let Some((item, id)) = one(found)? else { return Ok(None) };
            let renamed =
                id.as_ref().and_then(|id| inventory.items.iter().find(|(_, other)| other.as_ref() == Some(id)));
            let presence = renamed.map_or(Presence::Deleted, |(to, _)| Presence::Renamed(to.clone()));
            let rule = match &item {
                ItemRef::Rule(name) => rule_at(root, &revision, name, id.clone()),
                _ => None,
            };
            return Ok(Some(Self {
                item,
                id,
                presence,
                rule,
                shadows_import: false,
                root: root.into(),
                versions: Default::default(),
            }));
        }
        Ok(None)
    }

    fn in_repo(&self) -> bool {
        self.presence == Presence::InRepo
    }

    fn is_skill(&self) -> bool {
        matches!(self.item, ItemRef::Skill(_))
    }

    fn quoted(&self) -> String {
        shell_quote(&self.item.to_string())
    }

    fn setting(&self, assignment: &Assignment, collections: &Collections, harness: &str) -> Setting {
        let (source, enabled) = match assignment.harnesses.get(harness) {
            None => (SettingSource::NewHarnessDefault, assignment.new_harnesses_default),
            Some(entry) => {
                let resolved = collections.resolve(entry, !self.is_skill(), self.id.as_ref());
                let source = match resolved.by {
                    Decided::Toggle => SettingSource::Explicit,
                    Decided::Collection => SettingSource::Collection,
                    Decided::Default => SettingSource::HarnessDefault,
                };
                (source, resolved.enabled)
            }
        };
        let set = self.id.as_ref().map(|id| collections.set_in(assignment.harness(harness), id)).unwrap_or_default();
        let collections =
            set.into_iter().map(|(c, on)| CollectionSetting { id: c.id.clone(), name: c.name.clone(), on }).collect();
        Setting { source, enabled, collections }
    }

    /// Where the item goes in `harness`: `None` if it has no place for it.
    fn dest(&self, harness: &Harness) -> Option<PathBuf> {
        match (&self.item, harness.instructions_format) {
            (ItemRef::Skill(name), _) => harness.skills_dir().map(|dir| dir.join(name)),
            (_, InstructionsFormat::Block) => harness.instructions_file(),
            (item, InstructionsFormat::Rules) => {
                harness.instructions_file().map(|dir| dir.join(format!("{}.md", item.name())))
            }
        }
    }

    fn in_block(&self, harness: &Harness) -> bool {
        !self.is_skill() && harness.instructions_format == InstructionsFormat::Block
    }

    /// Why the item can't go to the Harness, and whether enabling the Harness
    /// changes that.
    fn not_applicable(&self, target: &Target) -> Option<(String, bool)> {
        let harness = &target.harness;
        if let Some(rule) = &self.rule
            && !rule.applies_to(&target.name, harness.kind.as_deref())
        {
            return Some(match rule.harnesses.as_deref() {
                Some([]) | None => ("the rule's `harnesses:` names no Harness".into(), false),
                Some(only) => (format!("the rule's `harnesses:` is only for {}", only.join(", ")), false),
            });
        }
        if self.dest(harness).is_none() {
            let place = if self.is_skill() { "skills directory" } else { "instructions file" };
            return Some((format!("it has no {place}"), self.is_skill() && target.takes_up_skills));
        }
        if let Some(why) = &target.off {
            return Some((why.clone(), true));
        }
        (self.in_block(harness) && self.rule.as_ref().is_some_and(|rule| rule.body.is_empty()))
            .then(|| ("the rule is empty, so it adds nothing to the instructions file".into(), false))
    }

    /// The planned action that concerns the item.
    fn action<'a>(&self, actions: &'a [Action]) -> Option<&'a Action> {
        actions.iter().find(|action| match (&self.item, &action.item) {
            (ItemRef::Skill(name), Item::Skill { name: placed, .. }) => name == placed,
            (ItemRef::Rule(name), Item::Rule { file, .. }) => file.strip_suffix(".md") == Some(name),
            (ItemRef::Rule(_), Item::Instructions { .. }) => true,
            _ => false,
        })
    }

    /// Whether the Harness's block holds this Rule, in the version it has now
    /// or a committed one: it may have changed since the last sync.
    fn block_holds(&self, harness: &Harness) -> Held {
        let block = harness.instructions_file().and_then(|path| {
            let text = instructions::read_optional(&path).ok()??;
            instructions::managed_content(&text, &path).ok()
        });
        let Some(block) = block.filter(|block| !block.is_empty()) else { return Held::No };
        // Read once for all the Harnesses.
        let known = self.versions.get_or_init(|| {
            let mut rules = committed_rules(&self.root);
            rules.extend(instructions::discover(&self.root).unwrap_or_default());
            rules.extend(self.rule.clone());
            rules
        });
        let ours = |rule: &Rule| match (&self.id, &rule.id) {
            (Some(ours), Some(theirs)) => ours == theirs,
            _ => rule.name == self.item.name(),
        };
        let found = instructions::attribute(&block, known.iter().map(|rule| (rule, ours(rule))));
        match (found.asked, found.shared || found.unknown) {
            (true, _) => Held::Yes,
            (false, true) => Held::Perhaps,
            (false, false) => Held::No,
        }
    }

    /// The state of the item in a Harness, and the action behind it.
    fn placement<'a>(
        &self,
        target: &Target,
        wanted: bool,
        actions: &'a [Action],
    ) -> (PlacementState, Option<&'a Action>) {
        let action = self.action(actions);
        let Some(planned) = action else {
            return (if wanted { PlacementState::Placed } else { PlacementState::NotPlaced }, None);
        };
        if self.in_block(&target.harness) && !wanted {
            match self.block_holds(&target.harness) {
                Held::Yes => {}
                Held::Perhaps => return (PlacementState::Unknown, action),
                // The block changes, or was edited, for other Rules.
                Held::No => return (PlacementState::NotPlaced, None),
            }
        }
        let state = match (planned.kind, &planned.item) {
            (ActionKind::Conflict, _) if !wanted && unmanaged_skill(planned) => PlacementState::NotPlaced,
            (ActionKind::Conflict, _) => PlacementState::Conflict,
            (ActionKind::Update, Item::Skill { metadata_only: true, .. } | Item::Rule { metadata_only: true, .. }) => {
                PlacementState::Placed
            }
            (ActionKind::Remove, Item::Skill { expected: None, .. } | Item::Rule { expected: None, .. }) => {
                PlacementState::NotPlaced
            }
            (ActionKind::Create | ActionKind::Update, _) if wanted => PlacementState::Pending,
            // A block that loses this Rule and keeps others is an Update.
            _ => PlacementState::PendingRemoval,
        };
        (state, action)
    }

    /// Everything about the item in one Harness. `plan`: what sync would do
    /// there now (for one that is off: what it left there,
    /// [`crate::sync::placed`]), or why that can't be told.
    pub fn explain(
        &self,
        target: &Target,
        plan: Result<&[Action], &Issue>,
        machine: &Machine<'_>,
    ) -> HarnessExplanation {
        let (name, harness) = (target.name.as_str(), &target.harness);
        let setting = self.setting(machine.assignment, &machine.collections, name);
        let not_applicable = self.not_applicable(target);
        let on = setting.enabled;
        let wanted = on && not_applicable.is_none() && self.in_repo();
        let dest = self.dest(harness);
        let mut issues = Vec::new();
        let mut to_sync = None;

        let state = match plan {
            _ if dest.is_none() => PlacementState::NotPlaced,
            Err(why) => {
                issues.push(why.clone());
                PlacementState::Unknown
            }
            Ok(actions) if target.off.is_some() => {
                // Sync neither updates nor removes anything there.
                let left = match self.action(actions) {
                    None => Held::No,
                    Some(_) if self.in_block(harness) => self.block_holds(harness),
                    Some(_) => Held::Yes,
                };
                if left != Held::No {
                    issues.push(
                        Issue::new(
                            match left {
                                Held::Perhaps => {
                                    "The instructions file holds text that may be this rule's or another's, and sync \
                                     leaves it alone while the Harness is off."
                                }
                                _ => {
                                    "Sync placed it here before the Harness was turned off, and neither updates nor \
                                     removes it now."
                                }
                            },
                            "Turn the Harness on again to have it kept in line, or delete what is there yourself.",
                        )
                        .command(format!("sk1ll harnesses enable {}", shell_quote(name))),
                    );
                }
                if left == Held::No { PlacementState::NotPlaced } else { PlacementState::Unknown }
            }
            Ok(actions) => {
                let (state, action) = self.placement(target, wanted, actions);
                match (state, action) {
                    (PlacementState::Conflict | PlacementState::Unknown, Some(action))
                        if action.kind == ActionKind::Conflict =>
                    {
                        issues.push(self.conflict(target, action, wanted, machine.repo));
                    }
                    (PlacementState::Pending | PlacementState::PendingRemoval | PlacementState::Unknown, _) => {
                        match Self::sync_failure(dest.as_deref(), machine) {
                            Some(failure) => issues.push(failure),
                            None if state == PlacementState::Pending => {
                                to_sync =
                                    Some(("The Harness doesn't have the repo's version yet.", "Sync to place it."));
                            }
                            None if state == PlacementState::Unknown => {
                                to_sync = Some((
                                    "The instructions file holds text that may be this rule's or another's.",
                                    "Sync to take out what no longer belongs there.",
                                ));
                            }
                            None => {
                                to_sync = Some((
                                    "It is still in the Harness, where it no longer belongs.",
                                    "Sync to take it out.",
                                ));
                            }
                        }
                    }
                    (PlacementState::NotPlaced, _) if !self.in_block(harness) => {
                        // Off, yet the tool still sees one of this name.
                        let kind = if self.is_skill() { "skill" } else { "rule" };
                        let there = dest.as_deref().filter(|dest| dest.symlink_metadata().is_ok());
                        issues.extend(there.map(|dest| {
                            Issue::new(
                                format!(
                                    "Another {kind} of this name, which sk1ll doesn't manage, is at {}.",
                                    dest.display()
                                ),
                                "Move or delete it if the Harness shouldn't have it.",
                            )
                        }));
                    }
                    _ => {}
                }
                state
            }
        };

        if let Some((why, true)) = &not_applicable
            && setting.enabled
            && state != PlacementState::Unknown
        {
            issues.push(
                Issue::new(format!("The Harness doesn't take it: {why}."), "Turn the Harness on to sync into it.")
                    .command(format!("sk1ll harnesses enable {}", shell_quote(name))),
            );
        }
        issues.extend(machine.recovered.iter().filter_map(|entry| self.recovered(entry, target, wanted)));
        if self.in_repo() && self.id.is_none() && plan.is_ok() {
            issues.push(
                Issue::new(
                    "It has no Item ID yet, so it follows the Harness's default and can't be turned on or off by itself.",
                    "Give it an Item ID.",
                )
                .command("sk1ll repair-ids"),
            );
        }
        issues.extend(self.pull(machine.pull, wanted));
        issues.extend(self.presence(on && not_applicable.is_none()));
        issues.extend(to_sync.map(|(message, action)| Issue::new(message, action).command("sk1ll sync")));
        if self.shadows_import && wanted {
            issues.push(Issue::new(
                "It is a personal skill that stands in for the import of the same name, which no Harness gets.",
                "Rename or delete the personal skill to use the import.",
            ));
        }
        if !setting.enabled
            && !matches!(setting.source, SettingSource::Explicit | SettingSource::Collection)
            && not_applicable.is_none()
            && self.in_repo()
            && self.id.is_some()
            && plan.is_ok()
        {
            issues.push(self.off_by_default(setting.source, name));
        }
        if wanted {
            issues.extend(self.unsent(machine.unsent));
        }

        HarnessExplanation {
            harness: name.to_string(),
            setting,
            not_applicable: not_applicable.map(|(why, _)| why),
            placement: Placement { state, mode: (self.is_skill() && dest.is_some()).then_some(harness.mode), dest },
            issues,
        }
    }

    fn conflict(&self, target: &Target, action: &Action, wanted: bool, repo: Option<&Repo>) -> Issue {
        let reason = action.reason.as_deref().unwrap_or("it can't be replaced");
        let dest = action.dest.display();
        let adopt = || format!("sk1ll adopt {} {}", shell_quote(&target.name), self.quoted());
        if self.in_block(&target.harness) {
            return Issue::new(
                format!("The managed block in {dest} was edited by hand, so sync changes none of the rules in it."),
                "Move the edits worth keeping into the repo's rules, then force a sync, which keeps the old file in \
                 recovery.",
            );
        }
        if reason.ends_with(EDITED) {
            let message = format!("It was edited by hand in the Harness, so sync leaves {dest} alone.");
            let link = matches!(&action.item, Item::Skill { expected_index: Some(IndexEntry::Link { .. }), .. });
            return if link {
                Issue::new(message, "Delete the link there, and the next sync puts back what belongs.")
            } else if let Presence::Deleted = self.presence {
                Issue::new(message, "Restore the item to adopt the edit, or force a sync, which keeps it in recovery.")
                    .command(format!("sk1ll restore {}", self.quoted()))
            } else if self.in_repo() {
                Issue::new(message, "Adopt the edit into the repo, or force a sync, which keeps it in recovery.")
                    .command(adopt())
            } else {
                Issue::new(message, "Force a sync to take it out, which keeps the edit in recovery.")
            };
        }
        if reason.contains(PLACEMENT_MARKER) {
            return Issue::new(
                format!("Sync can't place it: {reason}."),
                "Delete that file from the skill in the repo.",
            );
        }
        let identical = wanted
            && self.is_skill()
            && repo.is_some_and(|repo| {
                let harnesses = [(target.name.clone(), target.harness.clone())].into();
                unmanaged::select(repo, &harnesses, &target.name, self.item.name()).is_ok()
            });
        let message = format!("Something else is at {dest}: {reason}.");
        if identical {
            Issue::new(message, "It is identical to the repo's version, so adopt it to have sk1ll manage it.")
                .command(adopt())
        } else {
            Issue::new(message, "Move or delete it, and the next sync places the repo's version.")
        }
    }

    /// Why sync doesn't get to placing or removing it, if it doesn't.
    fn sync_failure(dest: Option<&Path>, machine: &Machine<'_>) -> Option<Issue> {
        // One destination's failure says nothing about another's.
        let ours = |error: &&str| match (error.strip_prefix("sync /"), dest) {
            (Some(_), Some(dest)) => error.starts_with(&format!("sync {}:", dest.display())),
            _ => true,
        };
        let message = match (&machine.stopped, machine.sync_error.as_deref().filter(ours)) {
            (Some((harness, error)), _) => {
                format!("Sync stops before it changes any Harness, because of `{harness}`: {error}")
            }
            (None, Some(error)) => format!("The last sync failed: {error}"),
            (None, None) => return None,
        };
        Some(Issue::new(message, "Fix what it names, then sync again.").command("sk1ll sync"))
    }

    /// Content set aside from this item's placement that needs the user.
    fn recovered(&self, entry: &recovery::Entry, target: &Target, wanted: bool) -> Option<Issue> {
        let ours = match entry.kind {
            recovery::Kind::Draft => false,
            recovery::Kind::Instructions => {
                wanted && self.in_block(&target.harness) && self.dest(&target.harness).as_ref() == Some(&entry.dest)
            }
            _ if self.is_skill() != matches!(entry.item, ItemRef::Skill(_)) => false,
            _ => match (&self.id, &entry.item_id) {
                (Some(id), Some(placed)) => id == placed,
                _ => self.item == entry.item,
            },
        };
        if !ours || entry.harness != target.name || !entry.state.needs_user() {
            return None;
        }
        let what = if entry.kind == recovery::Kind::Instructions { "the instructions file" } else { "it" };
        let message = format!("Recovery holds a changed version of {what} that sync set aside from this Harness.");
        Some(if entry.adoptable() {
            Issue::new(message, "Adopt that version if you want it, else discard it.")
                .command(format!("sk1ll recover adopt {}", shell_quote(&entry.id)))
        } else {
            Issue::new(message, "Look at it, copy what you want to keep, then discard it.")
                .command("sk1ll recover list --paths")
        })
    }

    fn pull(&self, pull: &Pull, wanted: bool) -> Option<Issue> {
        match pull {
            Pull::Blocked(items) if items.contains(&self.item) => Some(
                Issue::new(
                    "Blocked: newer commits change this item, and so did this Machine.",
                    match items.len() {
                        1 => "Keep this Machine's version over the other change, or restore the item and pull again."
                            .to_string(),
                        _ => format!(
                            "Keep this Machine's versions of {} over the other changes (it takes all of them), or \
                             restore them and pull again.",
                            names(items)
                        ),
                    },
                )
                .command(format!("sk1ll pull --keep {}", arguments(items))),
            ),
            Pull::Blocked(items) if wanted => Some(Issue::new(
                format!("Newer commits aren't applied here yet, Blocked by {}.", names(items)),
                "Settle those items (keep or restore them) to get the newest version of this one.",
            )),
            Pull::Diverged(with) if wanted => Some(
                Issue::new(
                    format!(
                        "This Machine and {} both have commits the other lacks, so nothing new is applied from there.",
                        with.join(", ")
                    ),
                    "Compare the two and merge them.",
                )
                .command("sk1ll resolve"),
            ),
            Pull::Behind if wanted => Some(
                Issue::new("Newer commits aren't applied here yet, and they may change this item.", "Pull them.")
                    .command("sk1ll pull"),
            ),
            _ => None,
        }
    }

    /// Why an item that is on is not in the repo.
    fn presence(&self, on: bool) -> Option<Issue> {
        match &self.presence {
            Presence::Renamed(to) => Some(
                Issue::new(format!("It is named {to} now."), "Look at it under its new name.")
                    .command(format!("sk1ll explain {}", shell_quote(&to.to_string()))),
            ),
            Presence::Deleted if on => Some(
                Issue::new(
                    "It is deleted in the Draft, so this Machine no longer places it.",
                    "Restore it to undo that.",
                )
                .command(format!("sk1ll restore {}", self.quoted())),
            ),
            _ => None,
        }
    }

    fn off_by_default(&self, source: SettingSource, harness: &str) -> Issue {
        let (kind, plural) = if self.is_skill() { ("skill", "Skills") } else { ("rule", "Rules") };
        let message = match source {
            SettingSource::NewHarnessDefault => {
                "It is off only because this Harness has no Assignment yet, and a new Harness starts with everything off."
                    .to_string()
            }
            _ => format!("It is off only by default: this Harness starts new {plural} off."),
        };
        Issue::new(message, "Turn it on for this Harness.").command(format!(
            "sk1ll assign {} {kind} {}{} on",
            shell_quote(harness),
            // Else it would be read as an option.
            if self.item.name().starts_with('-') { "-- " } else { "" },
            shell_quote(self.item.name())
        ))
    }

    fn unsent(&self, unsent: Option<&Unsent>) -> Option<Issue> {
        Some(match unsent? {
            Unsent::Draft(change) => Issue::new(
                match change {
                    Change::Added => "It is only in this Machine's Draft, so other Machines don't have it.",
                    _ => "This Machine's Draft changes it, so other Machines have an older version.",
                },
                "Commit it to share it.",
            )
            .command(format!("sk1ll commit {}", self.quoted())),
            Unsent::Unpushed { refused: Some(why) } => Issue::new(
                format!("Its latest commit isn't backed up, because the Git backup refused it: {why}"),
                "Fix that, then push again.",
            )
            .command("sk1ll push"),
            Unsent::Unpushed { refused: None } => {
                Issue::new("Its latest commit isn't in the Git backup.", "Push it.").command("sk1ll push")
            }
        })
    }
}

/// A skill in the way that sk1ll never placed.
fn unmanaged_skill(action: &Action) -> bool {
    matches!(action.item, Item::Skill { .. }) && !action.reason.as_deref().is_some_and(|why| why.ends_with(EDITED))
}

fn rule_at(root: &Path, revision: &str, name: &str, id: Option<ItemId>) -> Option<Rule> {
    let path = format!("{INSTRUCTIONS_DIR}/{name}.md");
    let git = RepoGit::with_env(root, &[("GIT_OPTIONAL_LOCKS".into(), "0".into())]).ok()?;
    let text = git.git().args(["show", &format!("{revision}:{path}")]).run().ok()?;
    instructions::parse_rule(&String::from_utf8(text).ok()?, root.join(path), id).ok()
}

/// Every version of a Rule in the Baseline and the Git backup that parses, read by one
/// git process.
fn committed_rules(root: &Path) -> Vec<Rule> {
    let head = plumbing::rev(root, "HEAD").ok().flatten();
    let backup = plumbing::remote_head(root).ok().flatten().filter(|backup| Some(backup) != head.as_ref());
    let mut files = std::collections::BTreeSet::new();
    for revision in [head, backup].into_iter().flatten() {
        let tracked = crate::content::tracked(root, &revision).unwrap_or_default();
        files.extend(tracked.into_iter().filter_map(|(path, mode, oid)| {
            let rule = matches!(ItemRef::for_path(Path::new(&path)), ItemRef::Rule(_));
            (rule && mode.starts_with("100")).then_some((path, oid))
        }));
    }
    let oids: Vec<_> = files.iter().map(|(_, oid)| oid.as_str()).collect();
    let texts = crate::content::blob_texts(root, &oids).unwrap_or_default();
    let parse = |((path, _), text): (&(String, String), Option<String>)| {
        let (path, text) = (root.join(path), text?);
        let id = instructions::explicit_id(&text, &path).ok().flatten();
        instructions::parse_rule(&text, path, id).ok()
    };
    files.iter().zip(texts).filter_map(parse).collect()
}

/// A Harness to explain the item in.
#[derive(Debug, Clone)]
pub struct Target {
    pub name: String,
    pub harness: Harness,
    /// Why sync doesn't write into it; `None`: it does.
    pub off: Option<String>,
    /// Enabling it gives it a skills directory it doesn't have yet.
    takes_up_skills: bool,
}

impl Target {
    /// The Harnesses of `config` to explain: `name`, also when it is off, or
    /// every one sync writes into.
    pub fn of(config: &MachineConfig, name: Option<&str>) -> Result<Vec<Self>> {
        let choices = config.choices();
        let effective = config.harnesses();
        let known = |on: bool| -> Vec<String> {
            choices
                .iter()
                .filter(|c| c.enabled == on && (on || c.installed || c.configured))
                .map(|c| format!("`{}`", c.name))
                .collect()
        };
        let targets: Vec<_> = choices
            .iter()
            .filter(|choice| name.map_or(choice.enabled, |name| choice.name == name))
            .map(|choice| {
                let entry = config.harnesses.get(&choice.name);
                let off = (!choice.enabled).then(|| {
                    if entry.is_some_and(|e| e.enabled == Some(false)) {
                        "it is disabled in machine.toml".to_string()
                    } else if choice.available {
                        "it is off until you enable it".to_string()
                    } else {
                        match &choice.harness.home {
                            Some(home) => format!("its config directory {home} doesn't exist"),
                            None => "its config directory doesn't exist".to_string(),
                        }
                    }
                });
                let harness = effective.get(&choice.name).unwrap_or(&choice.harness).clone();
                Self { name: choice.name.clone(), harness, off, takes_up_skills: choice.available }
            })
            .collect();
        match name {
            Some(name) if targets.is_empty() => {
                let list = |names: Vec<String>| if names.is_empty() { "none".into() } else { names.join(", ") };
                Err(Error::Invalid(format!(
                    "no Harness `{name}` on this machine; it syncs into {}, and turned off are {}",
                    list(known(true)),
                    list(known(false))
                )))
            }
            _ => Ok(targets),
        }
    }
}

/// What is the same for every Harness of this Machine.
pub struct Machine<'a> {
    pub assignment: &'a Assignment,
    pub collections: Collections,
    /// `None` if it can't be opened.
    pub repo: Option<&'a Repo>,
    pub pull: &'a Pull,
    /// A Harness sync can't plan for, and why: it then places nothing at all.
    pub stopped: Option<(String, String)>,
    /// What the last sync failed with.
    pub sync_error: Option<String>,
    pub recovered: Vec<recovery::Entry>,
    /// What of the item is only on this Machine; `None` also if it is linked to nothing.
    pub unsent: Option<&'a Unsent>,
}

/// Where this Machine stands against the tips it knows of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pull {
    UpToDate,
    Behind,
    /// These items clash with the new Baseline.
    Blocked(Vec<ItemRef>),
    /// The histories of these sources went apart from this Machine's.
    Diverged(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsent {
    Draft(Change),
    /// `refused`: why the backup won't take the push.
    Unpushed {
        refused: Option<String>,
    },
}
