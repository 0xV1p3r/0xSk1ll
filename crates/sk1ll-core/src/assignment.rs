//! Assignment: which skills and rules are enabled in which harness.
//!
//! Toggles are keyed by [`ItemId`] (ADR 0006), so a rename never touches the
//! assignment, and a toggle for an id no item has is inert. Skills and rules
//! are kept apart: the new-items defaults are per kind, and a toggle's kind
//! is known without looking up its item. Imports are skills.
//!
//! The fleet-wide assignment lives on the server (ADR 0001); this is one
//! machine's slice of it, keyed by harness name and kept as a local file. A
//! missing file means everything is enabled everywhere.
//!
//! A harness without an entry follows [`Assignment::new_harnesses_default`]:
//! everything enabled on a standalone Machine, everything off in a Fleet,
//! where the server gives every harness a Machine reports an all-off entry.
//! A Machine waiting for that entry plans with what it will get.
//!
//! Every change of one value goes through [`Assignment::apply`], which
//! validates it, materializes a flipped default and returns the earlier
//! value, for the server's log and undo and the machine-local file alike.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config_file::{Staged, existing_mode, sync_dir};
use crate::instructions::write_file;
use crate::real_path::real_path;
use crate::{Error, IoExt, ItemId, Result};

pub const ASSIGNMENT_FILE: &str = "assignment.json";

/// Assignment for this machine, by harness name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    #[serde(default)]
    pub harnesses: BTreeMap<String, HarnessAssignment>,
    /// What a harness without an entry has: everything enabled (`true`,
    /// the standalone default) or everything off (`false`, a Fleet's).
    #[serde(default = "yes")]
    pub new_harnesses_default: bool,
}

/// The standalone Assignment: nothing set, everything enabled everywhere.
impl Default for Assignment {
    fn default() -> Self {
        Self { harnesses: BTreeMap::new(), new_harnesses_default: true }
    }
}

/// One harness's toggles. An item is enabled if explicitly toggled on, or if
/// it has no toggle and the matching default is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessAssignment {
    #[serde(default = "yes")]
    pub new_skills_default: bool,
    #[serde(default = "yes")]
    pub new_rules_default: bool,
    #[serde(default)]
    pub skills: BTreeMap<ItemId, bool>,
    #[serde(default)]
    pub rules: BTreeMap<ItemId, bool>,
}

fn yes() -> bool {
    true
}

static ALL_ENABLED: HarnessAssignment = HarnessAssignment::uniform(true);
static ALL_OFF: HarnessAssignment = HarnessAssignment::uniform(false);

impl HarnessAssignment {
    /// A harness without toggles whose defaults are both `enabled`.
    pub const fn uniform(enabled: bool) -> Self {
        Self {
            new_skills_default: enabled,
            new_rules_default: enabled,
            skills: BTreeMap::new(),
            rules: BTreeMap::new(),
        }
    }

    /// A harness that starts with nothing enabled.
    pub fn all_off() -> Self {
        Self::uniform(false)
    }

    pub fn skill_enabled(&self, id: &ItemId) -> bool {
        self.skills.get(id).copied().unwrap_or(self.new_skills_default)
    }

    pub fn rule_enabled(&self, id: &ItemId) -> bool {
        self.rules.get(id).copied().unwrap_or(self.new_rules_default)
    }

    /// One value of this entry: an item's explicit toggle (`None`: it has
    /// none), or a default.
    pub fn value(&self, kind: ToggleKind, item_id: Option<&ItemId>) -> Option<bool> {
        match kind {
            ToggleKind::Skill => self.skills.get(item_id?).copied(),
            ToggleKind::Rule => self.rules.get(item_id?).copied(),
            ToggleKind::NewSkillsDefault => Some(self.new_skills_default),
            ToggleKind::NewRulesDefault => Some(self.new_rules_default),
        }
    }

    /// Every value of this entry, as `(kind, item, value)`: both defaults,
    /// then each explicit toggle.
    pub fn values(&self) -> Vec<(ToggleKind, Option<ItemId>, bool)> {
        let defaults = [
            (ToggleKind::NewSkillsDefault, None, self.new_skills_default),
            (ToggleKind::NewRulesDefault, None, self.new_rules_default),
        ];
        let skills = self.skills.iter().map(|(id, v)| (ToggleKind::Skill, Some(id.clone()), *v));
        let rules = self.rules.iter().map(|(id, v)| (ToggleKind::Rule, Some(id.clone()), *v));
        defaults.into_iter().chain(skills).chain(rules).collect()
    }
}

/// What a toggle change addresses within one harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToggleKind {
    Skill,
    Rule,
    NewSkillsDefault,
    NewRulesDefault,
}

impl ToggleKind {
    /// Whether `item_id` is required (item toggles) or must be absent (defaults).
    pub fn has_item(self) -> bool {
        matches!(self, Self::Skill | Self::Rule)
    }

    /// Whether a change that replaced `earlier` can be undone by setting it
    /// again: an item toggle always can (`None` clears it), a default only
    /// if it had a value (it has none before its harness was registered).
    pub fn restorable(self, earlier: Option<bool>) -> bool {
        self.has_item() || earlier.is_some()
    }
}

/// One change to one value of a harness's Assignment ([`Assignment::apply`]):
/// an item toggle, which `value: None` clears so the item follows the
/// default again, or a default, which always needs a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toggle<'a> {
    pub harness: &'a str,
    pub kind: ToggleKind,
    pub item_id: Option<&'a ItemId>,
    pub value: Option<bool>,
}

impl Toggle<'_> {
    /// Checks the change's shape: an Item ID only for item toggles, a value for defaults.
    pub fn validate(&self) -> Result<(), InvalidToggle> {
        match (self.kind.has_item(), self.item_id, self.value) {
            (true, None, _) => Err(InvalidToggle::MissingItemId),
            (false, Some(_), _) => Err(InvalidToggle::UnexpectedItemId),
            (false, None, None) => Err(InvalidToggle::MissingValue),
            _ => Ok(()),
        }
    }
}

/// Why a [`Toggle`] has the wrong shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidToggle {
    #[error("skill and rule toggles need an `item_id`")]
    MissingItemId,
    #[error("defaults take no `item_id`")]
    UnexpectedItemId,
    #[error("defaults need `enabled`: true or false")]
    MissingValue,
}

/// The items that exist, by kind: those a changed default gives an explicit
/// toggle with its earlier value ([`Assignment::apply`]). With none, a
/// changed default applies to every item without a toggle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExistingItems {
    skills: BTreeSet<ItemId>,
    rules: BTreeSet<ItemId>,
}

impl ExistingItems {
    pub fn new(skills: impl IntoIterator<Item = ItemId>, rules: impl IntoIterator<Item = ItemId>) -> Self {
        Self { skills: skills.into_iter().collect(), rules: rules.into_iter().collect() }
    }
}

/// What [`Assignment::apply`] changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The value the change replaced ([`Assignment::value`]): what the log
    /// records as before, and what undoing it sets again.
    pub earlier: Option<bool>,
    /// The explicit toggles a changed default gave existing items first, in
    /// Item ID order. Each had no toggle before.
    pub materialized: Vec<Materialized>,
}

/// An explicit toggle a changed default gave an existing item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Materialized {
    pub kind: ToggleKind,
    pub item_id: ItemId,
    pub value: bool,
}

impl Assignment {
    /// A Fleet Machine's Assignment before anything is set: every harness
    /// starts all off.
    pub fn fleet() -> Self {
        Self { new_harnesses_default: false, ..Self::default() }
    }

    /// `assignment.json` in sk1ll's state directory ([`crate::paths::state_dir`],
    /// `$XDG_STATE_HOME/sk1ll` by default). A standalone Machine has it
    /// nowhere else, so it is no cache.
    pub fn default_path() -> Result<PathBuf> {
        Ok(crate::paths::state_dir()?.join(ASSIGNMENT_FILE))
    }

    /// Moves the Assignment file from `old`, where sk1ll kept it up to 0.3.0
    /// (its cache directory), to `new`; under the machine lock. Nothing
    /// happens without a file at `old`, or if both names are one file.
    ///
    /// An existing `new` always wins. Otherwise `old` must hold a valid
    /// Assignment, and `new` gets its exact bytes: staged beside `new` (the
    /// two may be on different filesystems), synced, and published only
    /// while nothing is there. Only then is `old` renamed to
    /// `assignment.json.migrated`: kept for the user, but never read again,
    /// so deleting `new` later can't bring old toggles back. A stop anywhere
    /// leaves `old` in place, and the next call finishes the move.
    pub fn move_from(old: &Path, new: &Path) -> Result<()> {
        let missing = |path: &Path| path.try_exists().map(|found| !found).at(path);
        if missing(old)? || real_path(old)? == real_path(new)? {
            return Ok(());
        }
        if missing(new)?
            && let (Some(bytes), _) = Self::observe(old)?
        {
            if let Some(dir) = new.parent() {
                std::fs::create_dir_all(dir).at(dir)?;
            }
            // Not placed: something took the name meanwhile, and wins, unless
            // it is a dangling link, which would read as everything enabled.
            if !Staged::write(new, &bytes, existing_mode(old))?.place_new()? && missing(new)? {
                return Err(Error::Invalid(format!("{} is a broken symlink; fix or remove it", new.display())));
            }
        }
        std::fs::rename(old, old.with_extension("json.migrated")).at(old)?;
        sync_dir(old)
    }

    /// Loads `path`; a missing file is the all-enabled default.
    pub fn load(path: &Path) -> Result<Self> {
        Ok(Self::observe(path)?.1)
    }

    /// The file's exact bytes (`None`: there is none) and what they hold,
    /// read once: what a compare-and-swap of the file compares against.
    pub fn observe(path: &Path) -> Result<(Option<Vec<u8>>, Self)> {
        let bytes = crate::config_file::read_regular(path, true)?;
        let assignment = match &bytes {
            Some(bytes) => {
                let parse = |message: String| Error::Parse { path: path.to_path_buf(), message };
                let text = std::str::from_utf8(bytes).map_err(|e| parse(e.to_string()))?;
                serde_json::from_str(text).map_err(|e| parse(e.to_string()))?
            }
            None => Self::default(),
        };
        Ok((bytes, assignment))
    }

    /// Saves `self` over the file only if it still holds exactly `expected`
    /// (`None`: there is no file), the bytes what is saved was derived from;
    /// `false`, with nothing written, if not. The file is replaced
    /// atomically, so only a write landing between the check and the rename
    /// can still be replaced.
    pub fn swap(&self, path: &Path, expected: Option<&[u8]>) -> Result<bool> {
        if crate::config_file::read_regular(path, true)?.as_deref() != expected {
            return Ok(false);
        }
        self.save(path)?;
        Ok(true)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let body = serde_json::to_string_pretty(self)
            .map_err(|e| Error::Parse { path: path.to_path_buf(), message: e.to_string() })?;
        write_file(path, &format!("{body}\n"))
    }

    /// A harness's toggles; [`Self::new_harnesses_default`] if it has none.
    pub fn harness(&self, harness: &str) -> &HarnessAssignment {
        let unset = if self.new_harnesses_default { &ALL_ENABLED } else { &ALL_OFF };
        self.harnesses.get(harness).unwrap_or(unset)
    }

    pub fn skill_enabled(&self, harness: &str, id: &ItemId) -> bool {
        self.harness(harness).skill_enabled(id)
    }

    pub fn rule_enabled(&self, harness: &str, id: &ItemId) -> bool {
        self.harness(harness).rule_enabled(id)
    }

    pub fn set_skill(&mut self, harness: &str, id: &ItemId, enabled: bool) {
        self.entry(harness).skills.insert(id.clone(), enabled);
    }

    pub fn set_rule(&mut self, harness: &str, id: &ItemId, enabled: bool) {
        self.entry(harness).rules.insert(id.clone(), enabled);
    }

    /// The value `toggle` replaces: an item's explicit toggle (`None`: it
    /// has none and follows the default), or a harness's default, the one it
    /// has without an entry if it has none ([`Self::new_harnesses_default`]).
    pub fn value(&self, harness: &str, kind: ToggleKind, item_id: Option<&ItemId>) -> Option<bool> {
        match kind {
            ToggleKind::Skill | ToggleKind::Rule => self.harnesses.get(harness)?.value(kind, item_id),
            ToggleKind::NewSkillsDefault | ToggleKind::NewRulesDefault => self.harness(harness).value(kind, None),
        }
    }

    /// Makes one change. It is checked first ([`Toggle::validate`]), and
    /// `None` if it sets what is already there ([`Self::value`]). A
    /// harness without an entry gets one with what it had without it. A
    /// changed default first gives each of the `existing` items of its kind
    /// without a toggle an explicit one with the current default, so the
    /// new default only affects items that appear later.
    pub fn apply(&mut self, toggle: Toggle<'_>, existing: &ExistingItems) -> Result<Option<Applied>, InvalidToggle> {
        toggle.validate()?;
        let Toggle { harness, kind, item_id, value } = toggle;
        let earlier = self.value(harness, kind, item_id);
        if earlier == value {
            return Ok(None);
        }
        let mut materialized = Vec::new();
        let h = self.entry(harness);
        match (kind, item_id, value) {
            (ToggleKind::Skill | ToggleKind::Rule, Some(id), value) => {
                let toggles = if kind == ToggleKind::Skill { &mut h.skills } else { &mut h.rules };
                match value {
                    Some(enabled) => toggles.insert(id.clone(), enabled),
                    None => toggles.remove(id),
                };
            }
            (ToggleKind::NewSkillsDefault | ToggleKind::NewRulesDefault, None, Some(enabled)) => {
                let (item_kind, default, toggles, ids) = match kind {
                    ToggleKind::NewSkillsDefault => {
                        (ToggleKind::Skill, &mut h.new_skills_default, &mut h.skills, &existing.skills)
                    }
                    _ => (ToggleKind::Rule, &mut h.new_rules_default, &mut h.rules, &existing.rules),
                };
                for id in ids {
                    if !toggles.contains_key(id) {
                        toggles.insert(id.clone(), *default);
                        materialized.push(Materialized { kind: item_kind, item_id: id.clone(), value: *default });
                    }
                }
                *default = enabled;
            }
            _ => unreachable!("validated"),
        }
        Ok(Some(Applied { earlier, materialized }))
    }

    /// Gives `harness` an entry of its own with what it has without one;
    /// `false` if it has one already. Registering a harness a Machine
    /// reports adds it even though no value changes.
    pub fn add_harness(&mut self, harness: &str) -> bool {
        let added = !self.harnesses.contains_key(harness);
        self.entry(harness);
        added
    }

    /// Sets both defaults and every explicit toggle of `harness`, so that
    /// every item, known here or not, has that value there.
    pub fn set_harness(&mut self, harness: &str, enabled: bool) {
        let a = self.entry(harness);
        a.new_skills_default = enabled;
        a.new_rules_default = enabled;
        a.skills.values_mut().chain(a.rules.values_mut()).for_each(|v| *v = enabled);
    }

    /// Moves `from`'s toggles and defaults to `to`, replacing any `to` had.
    /// `false` if `from` has no entry (`to` then has none either, so it
    /// follows [`Self::new_harnesses_default`] as `from` did).
    pub fn rename_harness(&mut self, from: &str, to: &str) -> bool {
        match self.harnesses.remove(from) {
            Some(a) => {
                self.harnesses.insert(to.to_string(), a);
                true
            }
            None => {
                self.harnesses.remove(to);
                false
            }
        }
    }

    /// Gives `to` exactly what `from` has, both defaults and every explicit
    /// toggle, replacing what `to` had (`from` without an entry: the values
    /// it has without one).
    pub fn copy_harness(&mut self, from: &str, to: &str) {
        let copied = self.harness(from).clone();
        self.harnesses.insert(to.to_string(), copied);
    }

    /// `harness`'s entry, added with the values it has without one.
    fn entry(&mut self, harness: &str) -> &mut HarnessAssignment {
        let unset = HarnessAssignment::uniform(self.new_harnesses_default);
        self.harnesses.entry(harness.to_string()).or_insert(unset)
    }
}
