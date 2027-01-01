//! A Machine's configuration as one portable document, without its identity,
//! links, backup or credentials (ADR 0015).
//!
//! The document is TOML: a `kind` and a `version`, then the Harness entries
//! of `machine.toml`, the notification preference, the Assignment, the
//! Library's marks and the app's preferences. [`Document::of`] builds it from an allow-list, field
//! by field, so something new in `machine.toml` stays out until it is let in
//! here. [`Document::parse`] takes a file from anywhere: it is bounded, an
//! unknown key is refused, and no name, id or path in it holds a control
//! character.
//!
//! [`plan`] works out what restoring a document does here, changing nothing.
//! The plan carries the new `machine.toml` text and Assignment; the engine
//! writes them (see [`Plan::paused`] for the order).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, value};

use crate::assignment::ToggleKind;
use crate::collections::{COLLECTIONS_FILE, CollectionChange};
use crate::config_file::Snapshot;
use crate::harness_change::left_part;
use crate::library::Library;
use crate::machine::{Harness, HarnessEntry, HarnessOrigin, MachineConfig, check_name, portable_path, real};
use crate::sync::{self, Action, PlanOptions};
use crate::{
    Assignment, Collections, Error, HarnessAssignment, HarnessChoice, IoExt, ItemId, ItemRef, Repo, Result,
    expand_tilde,
};

pub const KIND: &str = "sk1ll-machine-configuration";
/// Bump it on any change an older sk1ll would misread. It refuses unknown
/// keys, so a new key needs a new version too.
pub const VERSION: i64 = 1;
/// The largest document that is read: room for thousands of toggles.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The longest name, Item ID or path in one.
const MAX_TEXT: usize = 4096;

mod library;

const HEADER: &str = "\
# The configuration of a sk1ll Machine, made by `sk1ll config export` or the app.
# Read it back with `sk1ll config restore <file>` or in Settings.
# It leaves out the Machine's name and identity, its links, its Git backup and
# all credentials. `~` is the home directory of the Machine it is restored on.
";

/// What a configuration file holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    /// Harness entries as `machine.toml` sets them.
    pub harnesses: BTreeMap<String, HarnessEntry>,
    /// The presets that were on only because their directory was found.
    /// Restoring never turns one on for that.
    pub detected: BTreeSet<String>,
    pub notifications: Option<bool>,
    pub assignment: Option<Assignment>,
    /// What the Assignment's items and collections were called, for display only.
    pub names: BTreeMap<ItemId, String>,
    /// Favorites, pins and saved searches ([`crate::library`]).
    pub library: Option<Library>,
    pub app: Option<AppPreferences>,
}

/// The app's own preferences. The app reads and applies them; the engine only
/// carries them. One that is `None` was never set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    /// Whether the sidebar is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<bool>,
    /// The preferred editor's id, e.g. `zed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    /// Look for a new version when the app starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_updates: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

/// The document as written, checked for unknown keys while it is read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(rename = "kind")]
    _kind: String,
    #[serde(rename = "version")]
    _version: i64,
    #[serde(default)]
    detected: Vec<String>,
    #[serde(default)]
    harnesses: BTreeMap<String, HarnessEntry>,
    notifications: Option<WrittenNotifications>,
    assignment: Option<WrittenAssignment>,
    library: Option<library::Written>,
    app: Option<AppPreferences>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenNotifications {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenAssignment {
    new_harnesses_default: bool,
    #[serde(default)]
    harnesses: BTreeMap<String, WrittenHarness>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenHarness {
    new_skills_default: bool,
    new_rules_default: bool,
    #[serde(default)]
    skills: Vec<WrittenToggle>,
    #[serde(default)]
    rules: Vec<WrittenToggle>,
    #[serde(default)]
    collections: Vec<WrittenToggle>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenToggle {
    name: Option<String>,
    id: String,
    enabled: bool,
}

/// The text of a document, and what to know about it.
#[derive(Debug, Clone)]
pub struct Exported {
    pub text: String,
    pub warnings: Vec<String>,
}

impl Document {
    /// This Machine's configuration. Each field is named here on purpose:
    /// adding one to `machine.toml` doesn't compile, or stays out, until it is
    /// decided whether another Machine may have it.
    pub fn of(
        config: &MachineConfig,
        assignment: &Assignment,
        items: &[(ItemRef, Option<ItemId>)],
        collections: &Collections,
        app: Option<AppPreferences>,
    ) -> Self {
        let toggled: BTreeSet<&ItemId> =
            assignment.harnesses.values().flat_map(|h| h.skills.keys().chain(h.rules.keys())).collect();
        let set: BTreeSet<&ItemId> = assignment.harnesses.values().flat_map(|h| h.collections.keys()).collect();
        Self {
            harnesses: config.harnesses.iter().map(|(name, entry)| (name.clone(), portable_entry(entry))).collect(),
            detected: config
                .effective()
                .into_iter()
                .filter(|(_, e)| e.origin == HarnessOrigin::Detected)
                .map(|(name, _)| name)
                .collect(),
            notifications: Some(config.notifications.enabled),
            assignment: Some(assignment.clone()),
            names: items
                .iter()
                .filter_map(|(item, id)| Some((id.as_ref().filter(|id| toggled.contains(id))?, item.name())))
                .chain(collections.iter().filter(|c| set.contains(&c.id)).map(|c| (&c.id, c.name.as_str())))
                .filter(|(_, name)| check_text("name", name).is_ok())
                .map(|(id, name)| (id.clone(), name.to_string()))
                .collect(),
            library: None,
            app,
        }
    }

    /// This with the Library's marks, and the names of the marked `items`.
    pub fn with_library(mut self, library: Library, items: &[(ItemRef, Option<ItemId>)]) -> Self {
        let marked: BTreeSet<&ItemId> = library.marked().collect();
        for (item, id) in items {
            if let Some(id) = id.as_ref().filter(|id| marked.contains(id) && check_text("name", item.name()).is_ok()) {
                self.names.insert(id.clone(), item.name().to_string());
            }
        }
        self.library = Some(library);
        self
    }

    /// The document's text. Fails if it couldn't be read back.
    pub fn export(&self) -> Result<Exported> {
        let text = self.text();
        Self::parse(&text).map_err(|e| Error::Invalid(format!("this configuration can't be exported: {e}")))?;
        let mut warnings = Vec::new();
        for (name, entry) in &self.harnesses {
            for path in paths(entry).filter(|path| !path.starts_with('~')) {
                warnings.push(format!(
                    "{name} uses {path}, which is outside the home directory: another Machine may need another path"
                ));
            }
        }
        Ok(Exported { text, warnings })
    }

    fn text(&self) -> String {
        let mut doc = DocumentMut::new();
        doc["kind"] = value(KIND);
        doc["version"] = value(VERSION);
        if !self.detected.is_empty() {
            doc["detected"] = value(self.detected.iter().collect::<Array>());
            if let Some(mut key) = doc.key_mut("detected") {
                key.leaf_decor_mut()
                    .set_prefix("\n# On because their directory was found. Restoring doesn't turn them on.\n");
            }
        }
        if !self.harnesses.is_empty() {
            let mut harnesses = implicit();
            for (name, entry) in &self.harnesses {
                harnesses[name] = Item::Table(entry_table(entry));
            }
            doc["harnesses"] = Item::Table(harnesses);
        }
        if let Some(enabled) = self.notifications {
            doc["notifications"] = Item::Table(Table::new());
            doc["notifications"]["enabled"] = value(enabled);
        }
        if let Some(assignment) = &self.assignment {
            let mut table = Table::new();
            table["new_harnesses_default"] = value(assignment.new_harnesses_default);
            let mut harnesses = implicit();
            for (name, h) in &assignment.harnesses {
                let HarnessAssignment { new_skills_default, new_rules_default, skills, rules, collections } = h;
                let mut table = Table::new();
                table["new_skills_default"] = value(*new_skills_default);
                table["new_rules_default"] = value(*new_rules_default);
                for (key, toggles) in [("skills", skills), ("rules", rules), ("collections", collections)] {
                    if !toggles.is_empty() {
                        table[key] = value(self.toggles(toggles));
                    }
                }
                harnesses[name] = Item::Table(table);
            }
            table["harnesses"] = Item::Table(harnesses);
            doc["assignment"] = Item::Table(table);
        }
        if let Some(library) = &self.library {
            doc["library"] = Item::Table(library::table(library, &self.names));
        }
        if let Some(AppPreferences { theme, sidebar, editor, check_updates }) = &self.app {
            let mut table = Table::new();
            if let Some(theme) = theme {
                table["theme"] = value(match theme {
                    Theme::System => "system",
                    Theme::Light => "light",
                    Theme::Dark => "dark",
                });
            }
            for (key, on) in [("sidebar", sidebar), ("check_updates", check_updates)] {
                if let Some(on) = on {
                    table[key] = value(*on);
                }
            }
            if let Some(editor) = editor {
                table["editor"] = value(editor);
            }
            doc["app"] = Item::Table(table);
        }
        format!("{HEADER}\n{doc}")
    }

    /// One toggle per line.
    fn toggles(&self, toggles: &BTreeMap<ItemId, bool>) -> Array {
        let mut out = Array::new();
        for (id, enabled) in toggles {
            let mut toggle = InlineTable::new();
            if let Some(name) = self.names.get(id) {
                toggle.insert("name", name.into());
            }
            toggle.insert("id", id.to_string().into());
            toggle.insert("enabled", (*enabled).into());
            let mut toggle = toml_edit::Value::from(toggle);
            toggle.decor_mut().set_prefix("\n  ");
            out.push_formatted(toggle);
        }
        out.set_trailing("\n");
        out.set_trailing_comma(true);
        out
    }

    /// Reads a document from anywhere. Its kind and version come first, so a
    /// file from a newer sk1ll says so instead of naming a key this one
    /// doesn't know.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_BYTES {
            return Err(Error::Invalid(format!(
                "this file is too large to be a sk1ll configuration (over {} MiB)",
                MAX_BYTES / 1024 / 1024
            )));
        }
        let no_config = || Error::Invalid("this is not a sk1ll configuration file".into());
        let table: toml::Table =
            toml::from_str(text).map_err(|e| if text.contains(KIND) { invalid(&e) } else { no_config() })?;
        if table.get("kind").and_then(|v| v.as_str()) != Some(KIND) {
            return Err(no_config());
        }
        match table.get("version").and_then(|v| v.as_integer()) {
            Some(VERSION) => {}
            Some(newer) if newer > VERSION => {
                return Err(Error::Invalid(format!(
                    "this configuration file has format version {newer}, and this sk1ll reads up to {VERSION}; update \
                     sk1ll to restore it"
                )));
            }
            _ => {
                return Err(Error::Invalid(format!(
                    "this configuration file has no valid format version (expected {VERSION})"
                )));
            }
        }
        // From the text again, not the table: its errors name the line.
        let Written { _kind, _version, detected, harnesses, notifications, assignment, library, app } =
            toml::from_str(text).map_err(|e| invalid(&e))?;
        for name in detected.iter().chain(harnesses.keys()) {
            check_text("Harness name", name)?;
        }
        for (name, entry) in &harnesses {
            for text in paths(entry).chain(entry.preset.as_deref()) {
                check_text(&format!("a setting of {name}"), text)?;
            }
        }
        if let Some(editor) = app.as_ref().and_then(|app| app.editor.as_deref()) {
            check_text("editor", editor)?;
        }
        let mut names = BTreeMap::new();
        let assignment = assignment.map(|a| read_assignment(a, &mut names)).transpose()?;
        let library = library.map(|l| l.read(&mut names)).transpose()?;
        Ok(Self {
            harnesses,
            detected: detected.into_iter().collect(),
            notifications: notifications.map(|n| n.enabled),
            assignment,
            names,
            library,
            app,
        })
    }
}

fn read_assignment(written: WrittenAssignment, names: &mut BTreeMap<ItemId, String>) -> Result<Assignment> {
    let mut toggles = |harness: &str, toggles: Vec<WrittenToggle>| -> Result<BTreeMap<ItemId, bool>> {
        let mut out = BTreeMap::new();
        for WrittenToggle { name, id, enabled } in toggles {
            check_text("Item ID", &id)?;
            let id = ItemId::from_text(&id)
                .filter(|parsed| parsed.to_string() == id)
                .ok_or_else(|| Error::Invalid(format!("invalid Item ID `{id}` for {harness}")))?;
            if let Some(name) = name {
                check_text("item name", &name)?;
                names.insert(id.clone(), name);
            }
            if out.insert(id.clone(), enabled).is_some() {
                return Err(Error::Invalid(format!("Item ID `{id}` is listed twice for {harness}")));
            }
        }
        Ok(out)
    };
    let mut out = Assignment { harnesses: BTreeMap::new(), new_harnesses_default: written.new_harnesses_default };
    for (name, h) in written.harnesses {
        check_text("Harness name", &name)?;
        let WrittenHarness { new_skills_default, new_rules_default, skills, rules, collections } = h;
        let (skills, rules, collections) =
            (toggles(&name, skills)?, toggles(&name, rules)?, toggles(&name, collections)?);
        let entry = HarnessAssignment { new_skills_default, new_rules_default, skills, rules, collections };
        out.harnesses.insert(name, entry);
    }
    Ok(out)
}

/// A name, id or path of a document: it is printed and written elsewhere, so
/// it holds nothing that changes how text around it reads.
fn check_text(what: &str, text: &str) -> Result<()> {
    let hidden = |c: char| {
        c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if text.len() > MAX_TEXT || text.contains(hidden) {
        return Err(Error::Invalid(format!(
            "this configuration file holds an invalid value ({}): too long, or with control characters",
            what.escape_debug()
        )));
    }
    Ok(())
}

/// A TOML error quotes the file, which may hold anything.
fn invalid(e: &toml::de::Error) -> Error {
    let mut text = String::new();
    for c in e.to_string().trim_end().chars().take(1000) {
        if c.is_control() && c != '\n' { text.extend(c.escape_unicode()) } else { text.push(c) }
    }
    Error::Invalid(format!("this configuration file can't be read: {text}"))
}

fn implicit() -> Table {
    let mut table = Table::new();
    table.set_implicit(true);
    table
}

fn entry_table(entry: &HarnessEntry) -> Table {
    let HarnessEntry { preset, home, skills, instructions, instructions_format, mode, enabled } = entry;
    let mut table = Table::new();
    let format = instructions_format.map(crate::machine::format_name);
    let mode = mode.map(crate::machine::mode_name);
    for (key, text) in [
        ("preset", preset.as_deref()),
        ("home", home.as_deref()),
        ("skills", skills.as_deref()),
        ("instructions", instructions.as_deref()),
        ("instructions_format", format),
        ("mode", mode),
    ] {
        if let Some(text) = text {
            table[key] = value(text);
        }
    }
    if let Some(enabled) = enabled {
        table["enabled"] = value(*enabled);
    }
    table
}

/// `entry` with each of its paths made by `path`.
fn map_paths(entry: &HarnessEntry, path: impl Fn(&str) -> String) -> HarnessEntry {
    let HarnessEntry { preset, home, skills, instructions, instructions_format, mode, enabled } = entry;
    HarnessEntry {
        preset: preset.clone(),
        home: home.as_deref().map(&path),
        // An empty one says there is none.
        skills: skills.as_deref().map(|p| if p.is_empty() { String::new() } else { path(p) }),
        instructions: instructions.as_deref().map(|p| if p.is_empty() { String::new() } else { path(p) }),
        instructions_format: *instructions_format,
        mode: *mode,
        enabled: *enabled,
    }
}

fn portable_entry(entry: &HarnessEntry) -> HarnessEntry {
    map_paths(entry, portable_path)
}

fn paths(entry: &HarnessEntry) -> impl Iterator<Item = &str> {
    [&entry.home, &entry.skills, &entry.instructions]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|p| !p.is_empty())
}

/// Which parts of a document to restore. The app's preferences are the
/// app's to apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parts {
    pub harnesses: bool,
    pub assignment: bool,
    pub notifications: bool,
    /// The Library's marks, which the engine keeps apart from the rest
    /// ([`Library::restored`]).
    pub library: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self { harnesses: true, assignment: true, notifications: true, library: true }
    }
}

/// Every path in the document at `from`, or inside it, is at `to` here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMapping {
    pub from: String,
    pub to: String,
}

/// A document to restore, and how.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub document: String,
    #[serde(default)]
    pub parts: Parts,
    #[serde(default)]
    pub mappings: Vec<PathMapping>,
}

/// What restoring does to one Harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessEffect {
    Added,
    Changed,
    Enabled,
    Disabled,
    Unchanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarnessRestore {
    pub name: String,
    pub effect: HarnessEffect,
    /// As it is here now; `None` if there is none by that name.
    pub before: Option<HarnessChoice>,
    /// Once restored; `None` while `problem` keeps it from being restored.
    pub after: Option<HarnessChoice>,
    pub problem: Option<String>,
}

/// A directory of the document that is worth a look: outside the home
/// directory, or missing here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathReview {
    pub from: String,
    /// Where it is taken to be here, after the mappings.
    pub to: String,
    pub harnesses: Vec<String>,
    /// Whether `to` exists here. A sync creates what is missing.
    pub exists: bool,
    /// Inside the home directory, so it fits any Machine.
    pub portable: bool,
    /// A `to` that probably fits better.
    pub suggested: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switched {
    pub before: bool,
    pub after: bool,
}

impl Switched {
    fn between(before: bool, after: bool) -> Option<Self> {
        (before != after).then_some(Self { before, after })
    }
}

/// What restoring does to one Harness's Assignment: only what differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessAssignmentRestore {
    pub harness: String,
    /// Whether this Machine syncs into it once restored; if not, its
    /// Assignment is kept for when it does.
    pub synced: bool,
    pub new_skills_default: Option<Switched>,
    pub new_rules_default: Option<Switched>,
    /// The collections set here before or after, where that differs.
    pub collections: Vec<CollectionChange>,
    /// Items of this repo that come on, and that go off.
    pub on: Vec<ItemRef>,
    pub off: Vec<ItemRef>,
}

/// An item or collection that this repo doesn't have: its toggle is kept, and
/// does nothing until it is here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MissingItem {
    pub kind: ToggleKind,
    pub id: ItemId,
    /// What the document calls it.
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentRestore {
    /// Whether the Assignment is written at all.
    pub changed: bool,
    pub new_harnesses_default: Option<Switched>,
    pub harnesses: Vec<HarnessAssignmentRestore>,
    pub missing: Vec<MissingItem>,
}

/// What restoring a document does here, computed without changing anything.
#[derive(Debug, Clone)]
pub struct Plan {
    pub fingerprint: String,
    pub document: Document,
    pub harnesses: Vec<HarnessRestore>,
    /// Harnesses of this Machine the document doesn't have: left as they are.
    pub kept: Vec<String>,
    /// Presets that were on where the document comes from, because their
    /// directory was there, and aren't here.
    pub not_detected: Vec<String>,
    pub paths: Vec<PathReview>,
    pub assignment: Option<AssignmentRestore>,
    pub notifications: Option<Switched>,
    /// What sk1ll placed where a Harness stops being synced, which stays.
    pub placed: Vec<Action>,
    /// What the sync after it does.
    pub sync: Vec<Action>,
    /// Why nothing can be restored as asked, besides the Harnesses' own.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    /// `machine.toml` now, and restored.
    pub before: String,
    pub after: String,
    /// `machine.toml` to write before the Assignment, if any: with every
    /// Harness off that would otherwise be synced with its new Assignment in
    /// its old place. A restore that stops half-way leaves those off, and
    /// nothing placed that neither Machine's configuration asks for.
    pub paused: Option<String>,
    /// Which Harnesses that turns off.
    pub paused_names: Vec<String>,
    /// The Assignment to write, unless it stays as it is.
    pub next: Option<Assignment>,
    pub snapshot: Snapshot,
}

impl Plan {
    /// Why it can't be applied, `None` if it can.
    pub fn blocked(&self) -> Option<String> {
        let own = self.harnesses.iter().filter_map(|h| h.problem.clone());
        let all: Vec<String> = self.problems.iter().cloned().chain(own).collect();
        (!all.is_empty()).then(|| all.join("; "))
    }
}

/// What restoring `request` does to the `machine.toml` at `path` and to
/// `assignment`, with the items of `repo`. `context` is whatever else the
/// caller wants the fingerprint to cover.
pub fn plan(repo: &Repo, path: &Path, assignment: &Assignment, request: &Request, context: &str) -> Result<Plan> {
    let document = Document::parse(&request.document)?;
    let mappings = checked_mappings(&request.mappings)?;
    let snapshot = Snapshot::take(path)?;
    let config = MachineConfig::from_snapshot(&snapshot)?;
    let before = config.harnesses();
    let choices = config.choices();
    let mut problems = Vec::new();

    let mut rows = Vec::new();
    let mut entries = BTreeMap::new();
    if request.parts.harnesses {
        for (name, entry) in &document.harnesses {
            let entry = map_paths(entry, |path| map_path(path, &mappings));
            let here = config.harnesses.get(name);
            // The same places, spelled another way: nothing to write.
            if here.is_some_and(|here| portable_entry(here) == portable_entry(&entry)) {
                continue;
            }
            match check_restored(name, &entry, &choices) {
                Ok(()) => drop(entries.insert(name.clone(), entry)),
                Err(e) => rows.push(refused(name, &choices, e.to_string())),
            }
        }
    }
    let wanted =
        document.notifications.filter(|wanted| request.parts.notifications && *wanted != config.notifications.enabled);
    let edit = MachineConfig::with_entries(&snapshot, &entries, wanted)?;
    let after = edit.config.harnesses();
    let after_choices = edit.config.choices();
    let named = |choices: &[HarnessChoice], name: &str| choices.iter().find(|c| c.name == name).cloned();
    let touched: BTreeSet<&String> = document
        .harnesses
        .keys()
        .filter(|_| request.parts.harnesses)
        .chain(before.keys().chain(after.keys()).filter(|name| before.get(*name) != after.get(*name)))
        .collect();
    for name in touched {
        if rows.iter().any(|row| row.name == *name) {
            continue;
        }
        let (was, now) = (named(&choices, name), named(&after_choices, name));
        let effect = match (&was, &now) {
            (None, _) => HarnessEffect::Added,
            (Some(was), Some(now)) if was.enabled != now.enabled => {
                if now.enabled {
                    HarnessEffect::Enabled
                } else {
                    HarnessEffect::Disabled
                }
            }
            _ if entries.contains_key(name) => HarnessEffect::Changed,
            _ => HarnessEffect::Unchanged,
        };
        if effect != HarnessEffect::Unchanged
            && let Err(e) = edit.config.check_synced(name, repo.root())
        {
            rows.push(refused(name, &choices, e.to_string()));
            continue;
        }
        rows.push(HarnessRestore { name: name.clone(), effect, before: was, after: now, problem: None });
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));

    let in_document: BTreeSet<&String> = document
        .harnesses
        .keys()
        .chain(&document.detected)
        .chain(document.assignment.iter().flat_map(|a| a.harnesses.keys()))
        .collect();
    let here: Vec<&HarnessChoice> = after_choices.iter().filter(|c| c.enabled || c.configured).collect();
    let next = document
        .assignment
        .as_ref()
        .filter(|_| request.parts.assignment)
        .map(|wanted| merged(assignment, wanted, &in_document, here.iter().map(|c| &c.name)));
    let restored = next.as_ref().unwrap_or(assignment);
    let assignment_plan = match &next {
        Some(next) => Some(compare(repo, &document, assignment, next, &after)?),
        None => None,
    };

    let blocked = !problems.is_empty() || rows.iter().any(|row| row.problem.is_some());
    let mut warnings = Vec::new();
    let mut placed = Vec::new();
    for (name, old) in before.iter().filter(|(name, old)| !blocked && after.get(*name) != Some(old)) {
        let left = left_part(old, &after);
        for part in [Harness { instructions: None, ..left.clone() }, Harness { skills: None, ..left }] {
            match sync::placed(repo, name, &part) {
                Ok(items) => placed.extend(items),
                Err(e) => warnings.push(format!("Could not list old placements for {name}: {e}")),
            }
        }
    }
    let sync = if blocked { Vec::new() } else { sync::plan(repo, &after, restored, PlanOptions::default())? };

    // What a collection holds decides what its setting does.
    let sets = |a: &Assignment| a.harnesses.values().any(|h| !h.collections.is_empty());
    let collections = match sets(assignment) || sets(restored) {
        true => crate::config_file::read_text(&repo.root().join(COLLECTIONS_FILE), false)?,
        false => None,
    };

    let next = next.filter(|next| next != assignment);
    let moved: Vec<String> = before
        .iter()
        .filter(|(name, old)| after.get(*name) != Some(old))
        .filter(|(name, _)| next.as_ref().is_some_and(|next| next.harness(name) != assignment.harness(name)))
        .map(|(name, _)| name.clone())
        .collect();
    let pause = if moved.is_empty() { None } else { Some(MachineConfig::with_off(&snapshot, &moved)?) };
    let no_settings =
        document.harnesses.is_empty() && document.assignment.is_none() && document.notifications.is_none();
    if no_settings && document.library.is_none() {
        problems.push("this configuration file holds nothing to restore".into());
    }
    let before_text = snapshot.text()?;
    let fingerprint = crate::hash::hash_str(
        &serde_json::to_string(&(
            snapshot.fingerprint(),
            &before,
            &after,
            assignment,
            (context, collections),
            request,
            &placed,
            &sync,
        ))
        .expect("a restore's inputs are plain data"),
    );
    Ok(Plan {
        fingerprint,
        harnesses: rows,
        kept: here
            .iter()
            .filter(|c| !document.harnesses.contains_key(&c.name) && !document.detected.contains(&c.name))
            .map(|c| c.name.clone())
            .collect(),
        not_detected: document.detected.iter().filter(|name| !after.contains_key(*name)).cloned().collect(),
        paths: if request.parts.harnesses { review_paths(&document, &mappings) } else { Vec::new() },
        assignment: assignment_plan,
        notifications: wanted.map(|after| Switched { before: !after, after }),
        placed,
        sync,
        problems,
        warnings,
        after: edit.text,
        paused_names: pause.as_ref().map(|p| turned_off(&before, &p.config)).unwrap_or_default(),
        paused: pause.map(|p| p.text),
        before: before_text,
        next,
        snapshot,
        document,
    })
}

fn turned_off(before: &BTreeMap<String, Harness>, paused: &MachineConfig) -> Vec<String> {
    let on = paused.harnesses();
    before.keys().filter(|name| !on.contains_key(*name)).cloned().collect()
}

fn refused(name: &str, choices: &[HarnessChoice], problem: String) -> HarnessRestore {
    let before = choices.iter().find(|c| c.name == name).cloned();
    let effect = if before.is_some() { HarnessEffect::Changed } else { HarnessEffect::Added };
    HarnessRestore { name: name.into(), effect, before, after: None, problem: Some(problem) }
}

/// Whether `entry` may become `name`'s here: what it says is valid by
/// itself, and the name isn't another tool's.
fn check_restored(name: &str, entry: &HarnessEntry, choices: &[HarnessChoice]) -> Result<()> {
    MachineConfig::check_entry(name, entry)?;
    let Some(here) = choices.iter().find(|c| c.name == name) else {
        return check_name(name);
    };
    let alone =
        MachineConfig { harnesses: BTreeMap::from([(name.to_string(), entry.clone())]), ..MachineConfig::default() };
    let there = alone.choices().into_iter().find(|c| c.name == name).and_then(|c| c.harness.kind);
    // A preset nothing here uses leaves its name free.
    if (here.enabled || here.configured) && there != here.harness.kind {
        let kind = |kind: &Option<String>| match kind {
            Some(kind) => format!("a {kind} Harness"),
            None => "a custom Harness".to_string(),
        };
        return Err(Error::Invalid(format!(
            "`{name}` is {} here and {} in the file; rename the one here, or change the name in the file",
            kind(&here.harness.kind),
            kind(&there)
        )));
    }
    Ok(())
}

/// The mappings that say something, the longest `from` first.
fn checked_mappings(mappings: &[PathMapping]) -> Result<Vec<PathMapping>> {
    let mut out = Vec::new();
    for PathMapping { from, to } in mappings {
        for path in [from, to] {
            let plain = Path::new(path).is_absolute() || path == "~" || path.starts_with("~/");
            if !plain || path.trim() != path || Path::new(path).components().any(|c| c == Component::ParentDir) {
                return Err(Error::Invalid(format!(
                    "`{path}` can't be mapped: a path must be absolute or start with `~/`, without `..`"
                )));
            }
            check_text("path", path)?;
        }
        out.push(PathMapping { from: trimmed(from).into(), to: trimmed(to).into() });
    }
    out.sort_by_key(|m| std::cmp::Reverse(m.from.len()));
    if let Some(twice) = out.windows(2).find(|pair| pair[0].from == pair[1].from) {
        return Err(Error::Invalid(format!("`{}` is mapped twice", twice[0].from)));
    }
    Ok(out)
}

fn trimmed(path: &str) -> &str {
    if path.len() > 1 { path.trim_end_matches('/') } else { path }
}

/// What of `path` is inside `dir`: `""` for `dir` itself.
fn inside<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(dir)?;
    if rest.is_empty() || dir == "/" { Some(rest) } else { rest.strip_prefix('/') }
}

fn map_path(path: &str, mappings: &[PathMapping]) -> String {
    let path = trimmed(path);
    for PathMapping { from, to } in mappings {
        if let Some(rest) = inside(path, from) {
            return if rest.is_empty() { to.clone() } else { format!("{}/{rest}", to.trim_end_matches('/')) };
        }
    }
    path.to_string()
}

/// The directories worth mapping: each preset instance's home, and for other
/// paths the directory they are in.
fn review_paths(document: &Document, mappings: &[PathMapping]) -> Vec<PathReview> {
    let mut roots: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, entry) in &document.harnesses {
        let home = entry.home.as_deref().map(trimmed);
        for path in paths(entry).map(trimmed) {
            let root = match home {
                Some(home) if inside(path, home).is_some() => home,
                _ => {
                    path.rsplit_once('/').map_or(path, |(dir, _)| if dir.is_empty() || dir == "~" { path } else { dir })
                }
            };
            roots.entry(root.to_string()).or_default().insert(name.clone());
        }
    }
    roots
        .into_iter()
        .filter_map(|(from, harnesses)| {
            let to = map_path(&from, mappings);
            let portable = from.starts_with('~');
            let exists = expand_tilde(&to).exists();
            (!portable || !exists || to != from).then(|| PathReview {
                suggested: in_other_home(&from).filter(|suggested| *suggested != to),
                harnesses: harnesses.into_iter().collect(),
                from,
                to,
                exists,
                portable,
            })
        })
        .collect()
}

/// `/home/alice/x` is most likely `~/x` here.
fn in_other_home(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/home/").or_else(|| path.strip_prefix("/Users/"))?;
    Some(match rest.split_once('/') {
        Some((_, rest)) => format!("~/{rest}"),
        None => "~".to_string(),
    })
}

/// `wanted` for the Harnesses the document knows; the others keep what they
/// have, also where it was only this Machine's default for new ones.
fn merged<'a>(
    current: &Assignment,
    wanted: &Assignment,
    in_document: &BTreeSet<&String>,
    here: impl Iterator<Item = &'a String>,
) -> Assignment {
    let mut out = current.clone();
    if current.new_harnesses_default != wanted.new_harnesses_default {
        for name in here.filter(|name| !in_document.contains(name)) {
            out.harnesses.entry(name.clone()).or_insert_with(|| current.harness(name).clone());
        }
    }
    for name in in_document {
        match wanted.harnesses.get(*name) {
            Some(h) => out.harnesses.insert(name.to_string(), h.clone()),
            None => out.harnesses.remove(*name),
        };
    }
    out.new_harnesses_default = wanted.new_harnesses_default;
    out
}

fn compare(
    repo: &Repo,
    document: &Document,
    before: &Assignment,
    after: &Assignment,
    synced: &BTreeMap<String, Harness>,
) -> Result<AssignmentRestore> {
    let items = repo.item_ids()?;
    let set = |a: &&Assignment| a.harnesses.values().any(|h| !h.collections.is_empty());
    let collections = match [before, after].iter().any(set) {
        true => Collections::load(repo.root())?,
        false => Collections::default(),
    };
    let names: BTreeSet<&String> = before.harnesses.keys().chain(after.harnesses.keys()).chain(synced.keys()).collect();
    let mut harnesses = Vec::new();
    for name in names {
        let (old, new) = (before.harness(name), after.harness(name));
        let mut row = HarnessAssignmentRestore {
            harness: name.clone(),
            synced: synced.contains_key(name),
            new_skills_default: Switched::between(old.new_skills_default, new.new_skills_default),
            new_rules_default: Switched::between(old.new_rules_default, new.new_rules_default),
            collections: collections.changes(old, new),
            on: Vec::new(),
            off: Vec::new(),
        };
        for (item, id) in &items {
            let Some(id) = id else { continue };
            let enabled = |h: &HarnessAssignment| match item {
                ItemRef::Rule(_) => h.rule_enabled(Some(id), &collections),
                _ => h.skill_enabled(Some(id), &collections),
            };
            match (enabled(old), enabled(new)) {
                (false, true) => row.on.push(item.clone()),
                (true, false) => row.off.push(item.clone()),
                _ => {}
            }
        }
        if row.new_skills_default.is_some()
            || row.new_rules_default.is_some()
            || !row.collections.is_empty()
            || !row.on.is_empty()
            || !row.off.is_empty()
        {
            harnesses.push(row);
        }
    }
    let known: BTreeSet<(ToggleKind, &ItemId)> = items
        .iter()
        .filter_map(|(item, id)| {
            let kind = if matches!(item, ItemRef::Rule(_)) { ToggleKind::Rule } else { ToggleKind::Skill };
            Some((kind, id.as_ref()?))
        })
        .chain(collections.iter().map(|c| (ToggleKind::Collection, &c.id)))
        .collect();
    let missing: BTreeSet<MissingItem> = document
        .assignment
        .iter()
        .flat_map(|a| a.harnesses.values())
        .flat_map(|h| {
            let skills = h.skills.keys().map(|id| (ToggleKind::Skill, id));
            let rules = h.rules.keys().map(|id| (ToggleKind::Rule, id));
            skills.chain(rules).chain(h.collections.keys().map(|id| (ToggleKind::Collection, id)))
        })
        .filter(|toggle| !known.contains(toggle))
        .map(|(kind, id)| MissingItem { kind, id: id.clone(), name: document.names.get(id).cloned() })
        .collect();
    Ok(AssignmentRestore {
        changed: before != after,
        new_harnesses_default: Switched::between(before.new_harnesses_default, after.new_harnesses_default),
        harnesses,
        missing: missing.into_iter().collect(),
    })
}

/// Reads the file at `path` as text, if it is small enough to be a document.
pub fn read_file(path: &Path) -> Result<String> {
    use crate::config_file::{Entry, open_entry};
    use std::io::Read;
    let real = path.canonicalize().at(path)?;
    let Entry::File(file, _) = open_entry(&real)? else {
        return Err(Error::Invalid(format!("{} is not a file", path.display())));
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).at(path)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Invalid(format!("{} is too large to be a sk1ll configuration file", path.display())));
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid(format!("{} is not a text file", path.display())))
}

/// Writes an exported document to `path`, readable by its owner only.
/// Without `replace`, only while nothing is there ([`Error::Changed`]). A
/// symlink is followed when replacing, and stays a link.
pub fn write_file(path: &Path, text: &str, replace: bool) -> Result<()> {
    use crate::config_file::Staged;
    let taken = path.symlink_metadata().is_ok();
    if taken && !replace {
        return Err(Error::Changed(format!("{} exists already", path.display())));
    }
    let dest: PathBuf = std::path::absolute(path).map(|p| real(&p)).unwrap_or_else(|_| path.to_path_buf());
    if dest.is_dir() {
        return Err(Error::Invalid(format!("{} is a directory", path.display())));
    }
    let staged = Staged::write(&dest, text.as_bytes(), Some(0o600))?;
    if replace {
        return staged.replace();
    }
    if !staged.place_new()? {
        return Err(Error::Changed(format!("{} exists already", path.display())));
    }
    Ok(())
}
