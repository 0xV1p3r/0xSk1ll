//! Assignment: which skills and rules are enabled in which harness.
//!
//! Toggles are keyed by [`ItemId`] (ADR 0006), so a rename never touches the
//! assignment, and a toggle for an id no item has is inert. Skills and rules
//! are kept apart: the new-items defaults are per kind, and a toggle's kind
//! is known without looking up its item. Imports are skills.
//!
//! A harness can also have a [collection](crate::collections) on or off.
//! What that makes of its items, [`Collections::resolve`] decides.
//!
//! Each machine owns its assignment (ADR 0004), keyed by harness name and
//! kept as a local file. A missing file means everything is enabled
//! everywhere.
//!
//! A harness without an entry follows [`Assignment::new_harnesses_default`],
//! everything enabled unless the file says otherwise.
//!
//! Every change of one value goes through [`Assignment::apply`], which
//! validates it, materializes a flipped default and returns the earlier
//! value.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::collections::{Collections, Decided};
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
    /// unless set otherwise) or everything off (`false`).
    #[serde(default = "yes")]
    pub new_harnesses_default: bool,
}

/// A new Machine's Assignment: nothing set, everything enabled everywhere.
impl Default for Assignment {
    fn default() -> Self {
        Self { harnesses: BTreeMap::new(), new_harnesses_default: true }
    }
}

/// One harness's toggles. An item without one follows the collections it is
/// in that are set here, else the matching default ([`Collections::resolve`]).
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
    /// Collections by ID: on, or off; one that isn't here decides nothing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collections: BTreeMap<ItemId, bool>,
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
            collections: BTreeMap::new(),
        }
    }

    /// A harness that starts with nothing enabled.
    pub fn all_off() -> Self {
        Self::uniform(false)
    }

    /// Whether a Skill or Import is on here. `None`: it has no Item ID yet.
    pub fn skill_enabled(&self, id: Option<&ItemId>, collections: &Collections) -> bool {
        collections.resolve(self, false, id).enabled
    }

    pub fn rule_enabled(&self, id: Option<&ItemId>, collections: &Collections) -> bool {
        collections.resolve(self, true, id).enabled
    }

    /// One value of this entry: an item's explicit toggle or a collection's
    /// setting (`None`: it has none), or a default.
    pub fn value(&self, kind: ToggleKind, item_id: Option<&ItemId>) -> Option<bool> {
        match kind {
            ToggleKind::Skill => self.skills.get(item_id?).copied(),
            ToggleKind::Rule => self.rules.get(item_id?).copied(),
            ToggleKind::Collection => self.collections.get(item_id?).copied(),
            ToggleKind::NewSkillsDefault => Some(self.new_skills_default),
            ToggleKind::NewRulesDefault => Some(self.new_rules_default),
        }
    }

    /// Every value of this entry, as `(kind, item, value)`: both defaults,
    /// then each explicit toggle and collection.
    pub fn values(&self) -> Vec<(ToggleKind, Option<ItemId>, bool)> {
        let defaults = [
            (ToggleKind::NewSkillsDefault, None, self.new_skills_default),
            (ToggleKind::NewRulesDefault, None, self.new_rules_default),
        ];
        let skills = self.skills.iter().map(|(id, v)| (ToggleKind::Skill, Some(id.clone()), *v));
        let rules = self.rules.iter().map(|(id, v)| (ToggleKind::Rule, Some(id.clone()), *v));
        let collections = self.collections.iter().map(|(id, v)| (ToggleKind::Collection, Some(id.clone()), *v));
        defaults.into_iter().chain(skills).chain(rules).chain(collections).collect()
    }
}

/// What a toggle change addresses within one harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToggleKind {
    Skill,
    Rule,
    /// A collection, by its ID in `item_id`.
    Collection,
    NewSkillsDefault,
    NewRulesDefault,
}

impl ToggleKind {
    /// Whether `item_id` is required (items and collections) or must be absent (defaults).
    pub fn has_item(self) -> bool {
        matches!(self, Self::Skill | Self::Rule | Self::Collection)
    }

    /// Whether a change that replaced `earlier` can be undone by setting it
    /// again: an item toggle always can (`None` clears it), a default only
    /// if it had a value (it has none before its harness was registered).
    pub fn restorable(self, earlier: Option<bool>) -> bool {
        self.has_item() || earlier.is_some()
    }
}

/// One change to one value of a harness's Assignment ([`Assignment::apply`]):
/// an item toggle or a collection's setting, which `value: None` clears so
/// that it decides nothing here any more, or a default, which always needs a value.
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
    #[error("skill, rule and collection toggles need an `item_id`")]
    MissingItemId,
    #[error("defaults take no `item_id`")]
    UnexpectedItemId,
    #[error("defaults need `enabled`: true or false")]
    MissingValue,
}

/// The items that exist, by kind: those a changed default gives an explicit
/// toggle with its earlier value ([`Assignment::apply`]). With none, a
/// changed default applies to every item without a toggle. One that follows a
/// collection gets no toggle, which would take it out of the collection's hands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExistingItems {
    skills: BTreeSet<ItemId>,
    rules: BTreeSet<ItemId>,
    collections: Collections,
}

impl ExistingItems {
    pub fn new(skills: impl IntoIterator<Item = ItemId>, rules: impl IntoIterator<Item = ItemId>) -> Self {
        Self { skills: skills.into_iter().collect(), rules: rules.into_iter().collect(), ..Self::default() }
    }

    /// The collections the items may follow.
    pub fn with_collections(self, collections: Collections) -> Self {
        Self { collections, ..self }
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
    /// `assignment.json` in sk1ll's state directory ([`crate::paths::state_dir`],
    /// `$XDG_STATE_HOME/sk1ll` by default). It is nowhere else, so it is no
    /// cache.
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

    pub fn skill_enabled(&self, harness: &str, id: Option<&ItemId>, collections: &Collections) -> bool {
        self.harness(harness).skill_enabled(id, collections)
    }

    pub fn rule_enabled(&self, harness: &str, id: Option<&ItemId>, collections: &Collections) -> bool {
        self.harness(harness).rule_enabled(id, collections)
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
            ToggleKind::Skill | ToggleKind::Rule | ToggleKind::Collection => {
                self.harnesses.get(harness)?.value(kind, item_id)
            }
            ToggleKind::NewSkillsDefault | ToggleKind::NewRulesDefault => self.harness(harness).value(kind, None),
        }
    }

    /// Makes one change. It is checked first ([`Toggle::validate`]), and
    /// `None` if it sets what is already there ([`Self::value`]). A
    /// harness without an entry gets one with what it had without it. A
    /// changed default first gives each of the `existing` items of its kind
    /// that follows the default an explicit toggle with the current one, so
    /// the new default only affects items that appear later.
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
            (ToggleKind::Skill | ToggleKind::Rule | ToggleKind::Collection, Some(id), value) => {
                let toggles = match kind {
                    ToggleKind::Skill => &mut h.skills,
                    ToggleKind::Rule => &mut h.rules,
                    _ => &mut h.collections,
                };
                match value {
                    Some(enabled) => toggles.insert(id.clone(), enabled),
                    None => toggles.remove(id),
                };
            }
            (ToggleKind::NewSkillsDefault | ToggleKind::NewRulesDefault, None, Some(enabled)) => {
                let rules = kind == ToggleKind::NewRulesDefault;
                let ids = if rules { &existing.rules } else { &existing.skills };
                let follow = |id: &&ItemId| existing.collections.resolve(h, rules, Some(id)).by == Decided::Default;
                let following: Vec<ItemId> = ids.iter().filter(follow).cloned().collect();
                let (item_kind, default, toggles) = match kind {
                    ToggleKind::NewSkillsDefault => (ToggleKind::Skill, &mut h.new_skills_default, &mut h.skills),
                    _ => (ToggleKind::Rule, &mut h.new_rules_default, &mut h.rules),
                };
                for id in following {
                    toggles.insert(id.clone(), *default);
                    materialized.push(Materialized { kind: item_kind, item_id: id, value: *default });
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

    /// Sets both defaults, every explicit toggle and every collection's
    /// setting of `harness`, so that every item, known here or not, has that value there.
    pub fn set_harness(&mut self, harness: &str, enabled: bool) {
        let a = self.entry(harness);
        a.new_skills_default = enabled;
        a.new_rules_default = enabled;
        a.skills.values_mut().chain(a.rules.values_mut()).chain(a.collections.values_mut()).for_each(|v| *v = enabled);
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
