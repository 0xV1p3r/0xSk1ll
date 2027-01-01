//! The checks. Items are read through [`pinned`], which follows no symlink
//! out of an item and opens nothing but regular files.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, FileType};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use super::markdown::{self, Frontmatter, Reference};
use super::{Finding, LintReport, Severity};
use crate::baseline_check::{Metadata, TreeFile};
use crate::collections::{COLLECTIONS_FILE, Collections};
use crate::config_file::{Entry, open_entry};
use crate::content::{MAX_FILE_BYTES, pinned};
use crate::instructions::INSTRUCTIONS_DIR;
use crate::item_id::{item_for_path, working_inventory};
use crate::lock::LOCK_FILE;
use crate::manifest::{MANIFEST_FILE, Manifest};
use crate::relations::{RELATIONS_FILE, Relations};
use crate::skill::{ID_FILE, IMPORTED_DIR, PERSONAL_DIR, frontmatter_field, split_frontmatter};
use crate::tags::TAGS_FILE;
use crate::{Error, IoExt, ItemRef, Result};

const SKILL_MD: &str = "SKILL.md";
/// Subfolders a skill keeps supporting files in by convention.
const SKILL_FOLDERS: [&str; 3] = ["scripts", "references", "assets"];

pub(super) fn lint(root: &Path) -> Result<LintReport> {
    if !root.is_dir() {
        return Err(Error::Invalid(format!("no skills repo at {} (run `sk1ll init`?)", root.display())));
    }
    let mut lint = Lint { root: root.canonicalize().at(root)?, findings: Vec::new(), checked: BTreeSet::new() };
    let manifest = lint.metadata();
    lint.tags();
    lint.collections();
    for dir in [PERSONAL_DIR, IMPORTED_DIR] {
        for (name, kind) in lint.entries(dir) {
            lint.skill(dir, &name, kind, manifest.as_ref());
        }
    }
    for (name, kind) in lint.entries(INSTRUCTIONS_DIR) {
        if name.ends_with(".md") && name != ".md" && !kind.is_dir() {
            lint.rule(&name);
        }
    }
    for name in manifest.iter().flat_map(|manifest| manifest.import.keys()) {
        lint.vendored(name);
    }
    lint.item_ids(manifest.as_ref());
    lint.relations();
    let Lint { mut findings, checked, .. } = lint;
    findings.sort_by_cached_key(|f| {
        (f.severity, f.item.clone(), f.path.clone(), f.line, f.code.clone(), f.message.clone())
    });
    findings.dedup();
    Ok(LintReport { findings, checked: checked.len() })
}

/// How bad a finding is, and how sure the check.
#[derive(Clone, Copy, PartialEq)]
enum Grade {
    Error,
    Warning,
    /// A warning that may be no problem at all.
    Possible,
}

/// An item, for findings about its content.
struct Subject {
    item: ItemRef,
    /// Repo-relative: a skill's folder, or the Rule's file.
    path: String,
    /// Its files are vendored, so they aren't fixed here.
    import: bool,
}

impl Subject {
    fn title(&self) -> String {
        let kind = match self.item {
            ItemRef::Rule(_) => "Rule",
            _ if self.import => "Import",
            _ => "Skill",
        };
        format!("{kind} `{}`", self.item.name())
    }

    /// The repo-relative path of its file `relative`; a Rule is one file.
    fn file(&self, relative: &str) -> String {
        match self.item {
            ItemRef::Rule(_) => self.path.clone(),
            _ if relative.is_empty() => self.path.clone(),
            _ => format!("{}/{relative}", self.path),
        }
    }
}

struct Lint {
    root: PathBuf,
    findings: Vec<Finding>,
    checked: BTreeSet<ItemRef>,
}

impl Lint {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        code: &str,
        grade: Grade,
        item: Option<&ItemRef>,
        path: impl Into<String>,
        line: Option<usize>,
        message: impl Into<String>,
        action: impl Into<String>,
    ) {
        self.findings.push(Finding {
            code: code.into(),
            severity: if grade == Grade::Error { Severity::Error } else { Severity::Warning },
            uncertain: grade == Grade::Possible,
            item: item.cloned(),
            path: path.into(),
            line,
            message: message.into(),
            action: action.into(),
        });
    }

    /// A finding about the content of `subject`, in its file `relative`. A
    /// vendored file is upstream's to fix: a warning at most.
    fn content(
        &mut self,
        subject: &Subject,
        code: &str,
        grade: Grade,
        (relative, line): (&str, Option<usize>),
        message: impl Into<String>,
        action: impl Into<String>,
    ) {
        let name = subject.item.name();
        let (grade, action) = match (subject.import, grade) {
            (false, grade) => (grade, action.into()),
            (true, grade) => (
                if grade == Grade::Error { Grade::Warning } else { grade },
                if crate::imports::validate_name(name).is_err() {
                    // No command takes the name, and it could mean anything to a shell.
                    "Report it upstream, or give the Import a valid name first to update or fork it".into()
                } else {
                    format!(
                        "Report it upstream, update the Import (`sk1ll update {name}`), or fork it to fix it yourself \
                     (`sk1ll fork {name}`)"
                    )
                },
            ),
        };
        self.push(code, grade, Some(&subject.item), subject.file(relative), line, message, action);
    }

    /// `sk1ll.toml` and `sk1ll.lock`, judged as a Machine opening the repo
    /// does. Returns the manifest if it is readable.
    fn metadata(&mut self) -> Option<Manifest> {
        let [manifest, lock] = [MANIFEST_FILE, LOCK_FILE].map(|file| top_level_file(&self.root.join(file)));
        let parsed = match &manifest {
            Some(Ok(bytes)) => Manifest::parse(bytes, Path::new(MANIFEST_FILE)).ok(),
            _ => None,
        };
        let problems = Metadata::of(manifest, lock);
        for (code, file, problem) in
            [("invalid-manifest", MANIFEST_FILE, &problems.manifest), ("invalid-lock", LOCK_FILE, &problems.lock)]
        {
            if let Some(problem) = problem {
                let (message, line) = one_line(problem);
                let action = format!("Fix {file}, or go back to the last commit's with `sk1ll restore manifest`");
                self.push(code, Grade::Error, None, file, line, message, action);
            }
        }
        parsed.filter(|_| problems.manifest.is_none())
    }

    /// `tags.toml`: nothing but the Library's tags depends on it.
    fn tags(&mut self) {
        let Err(e) = crate::tags::load(&self.root) else { return };
        let (why, line) = one_line(&reason(&e));
        self.push(
            "invalid-tags",
            Grade::Error,
            None,
            TAGS_FILE,
            line,
            format!("{TAGS_FILE} can't be read, so no item shows its tags and none can be edited: {why}"),
            format!("Fix {TAGS_FILE}, or go back to the last commit's with `sk1ll restore other:{TAGS_FILE}`"),
        );
    }

    /// `collections.toml`, which decides what the Harnesses get that have a
    /// collection on or off.
    fn collections(&mut self) {
        let all = match Collections::load(&self.root) {
            Ok(all) => all,
            Err(e) => {
                let (why, line) = one_line(&reason(&e));
                self.push(
                    "invalid-collections",
                    Grade::Error,
                    None,
                    COLLECTIONS_FILE,
                    line,
                    format!(
                        "{COLLECTIONS_FILE} can't be read, so no collection is shown or can be edited, and a Machine \
                         with any of them on or off doesn't sync until it can be: {why}"
                    ),
                    format!(
                        "Fix {COLLECTIONS_FILE}, or go back to the last commit's with \
                         `sk1ll restore other:{COLLECTIONS_FILE}`"
                    ),
                );
                return;
            }
        };
        let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for c in all.iter() {
            named.entry(c.name.trim().to_lowercase()).or_default().push(format!("`{}` ({})", c.name, c.id));
        }
        for same in named.values().filter(|same| same.len() > 1) {
            self.push(
                "duplicate-collection",
                Grade::Warning,
                None,
                COLLECTIONS_FILE,
                None,
                format!("{} collections have the same name, as after a merge: {}", same.len(), same.join(", ")),
                "Rename or delete one by its ID (`sk1ll collection rename <id> <name>`, `sk1ll collection delete <id>`)",
            );
        }
        // An item that couldn't be read may be the one that is missing.
        let inventory = working_inventory(&self.root);
        if !inventory.errors.is_empty() {
            return;
        }
        let known: BTreeSet<_> = inventory.items.iter().filter_map(|(_, id)| id.as_ref()).collect();
        for c in all.iter() {
            let absent: Vec<String> =
                c.items.iter().filter(|id| !known.contains(id)).map(ToString::to_string).collect();
            if absent.is_empty() {
                continue;
            }
            self.push(
                "absent-member",
                Grade::Possible,
                None,
                COLLECTIONS_FILE,
                None,
                format!("The collection `{}` holds IDs that no item here has: {}", c.name, absent.join(", ")),
                format!(
                    "Nothing, if those items were deleted on purpose or are still to come: restoring one makes it a \
                     member again. Or take them out (`sk1ll collection remove {} <id>`)",
                    c.id
                ),
            );
        }
    }

    /// `relations.toml`: what is declared must be there, and lead somewhere.
    /// Where it is on differs by Machine, so that is no finding here.
    fn relations(&mut self) {
        let relations = match Relations::load(&self.root) {
            Ok(relations) => relations,
            Err(e) => {
                let (why, line) = one_line(&reason(&e));
                return self.push(
                    "invalid-relations",
                    Grade::Error,
                    None,
                    RELATIONS_FILE,
                    line,
                    format!(
                        "{RELATIONS_FILE} can't be read, so what the items require and recommend is unknown: {why}"
                    ),
                    format!(
                        "Fix {RELATIONS_FILE}, or go back to the last commit's with `sk1ll restore \
                         other:{RELATIONS_FILE}`"
                    ),
                );
            }
        };
        let inventory = working_inventory(&self.root);
        let items = inventory.items;
        // An item that couldn't be read may be the one that is missing.
        let missing = match inventory.errors.is_empty() {
            true => crate::relations::missing(&items, &relations),
            false => Vec::new(),
        };
        for (item, needed, source) in missing {
            let title = |item: &ItemRef| match item {
                ItemRef::Rule(name) => format!("Rule `{name}`"),
                other => format!("Skill `{}`", other.name()),
            };
            let from = source.map(|source| format!(" from {source}")).unwrap_or_default();
            self.push(
                "missing-requirement",
                Grade::Error,
                Some(&item),
                RELATIONS_FILE,
                None,
                format!("{} requires the {}, which the repo doesn't have", title(&item), title(&needed)),
                // A name from the file could mean anything to a shell.
                match [&item, &needed].iter().all(|item| crate::imports::validate_name(item.name()).is_ok()) {
                    true => format!(
                        "Add `{needed}`{from}, or remove the requirement (`sk1ll requires {item} --remove {needed}`)"
                    ),
                    false => format!("Add what is missing, or remove the requirement from {RELATIONS_FILE}"),
                },
            );
        }
        for cycle in crate::relations::Graph::new(&items, &relations).cycles() {
            let way: Vec<_> = cycle.iter().chain(cycle.first()).map(|item| format!("`{item}`")).collect();
            self.push(
                "requirement-cycle",
                Grade::Warning,
                cycle.first(),
                RELATIONS_FILE,
                None,
                format!("Requirements go in a circle: {}", way.join(" requires ")),
                "Remove a requirement, or make it a recommendation, if one of them works without the other",
            );
        }
    }

    /// The entries of a content folder. sk1ll's staging directories are left
    /// out, but for what an interrupted rename left stranded in one.
    fn entries(&mut self, dir: &str) -> Vec<(String, FileType)> {
        let path = self.root.join(dir);
        let listed = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Ok(meta) if !meta.is_dir() => {
                self.push(
                    "not-a-folder",
                    Grade::Error,
                    None,
                    dir,
                    None,
                    format!("{dir}/ is not a real folder, so nothing in it was checked"),
                    format!("Replace {dir} with a folder that holds the items themselves"),
                );
                return Vec::new();
            }
            Err(e) => Err(e),
            Ok(_) => fs::read_dir(&path).and_then(|entries| {
                entries.map(|entry| entry.and_then(|e| Ok((e.file_name(), e.file_type()?)))).collect()
            }),
        };
        let listed: Vec<(std::ffi::OsString, FileType)> = listed.unwrap_or_else(|e| {
            let message = format!("{dir}/ can't be read, so nothing in it was checked: {e}");
            self.push("unreadable-item", Grade::Error, None, dir, None, message, "Make it readable");
            Vec::new()
        });
        let mut entries = Vec::new();
        for (name, kind) in listed {
            let relative = Path::new(dir).join(&name);
            let shown = relative.to_string_lossy().into_owned();
            if crate::repo::check_rename_stage(&relative).is_err() {
                self.push(
                    "stranded-rename",
                    Grade::Error,
                    None,
                    shown.clone(),
                    None,
                    format!("An interrupted rename left an item at {shown}; sk1ll can't sync until it is moved back"),
                    "Move it to its intended name",
                );
            } else if !crate::source::is_staging_path(&relative) {
                match name.into_string() {
                    Ok(name) => entries.push((name, kind)),
                    Err(_) => self.push(
                        "invalid-name",
                        Grade::Error,
                        None,
                        shown.clone(),
                        None,
                        format!("The name of {shown} is not UTF-8"),
                        "Rename it, using letters, digits, `-`, `_` and `.`",
                    ),
                }
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
    }

    /// Opens an item to read it, `None` with a finding if that isn't possible.
    fn open(&mut self, subject: &Subject) -> Option<(pinned::Item, Tree)> {
        let rule = matches!(subject.item, ItemRef::Rule(_));
        // A skill's folder may be a symlink to another folder of the repo.
        let path = self.root.join(&subject.path);
        let path = if rule { path } else { path.canonicalize().unwrap_or(path) };
        let opened = pinned::Item::open(&path, rule).and_then(|item| {
            let tree = item.tree()?;
            Ok((item, Tree(tree.into_iter().map(|entry| (entry.path, entry.kind)).collect())))
        });
        match opened {
            Ok(opened) => Some(opened),
            Err(e) => {
                let message = format!("{} can't be read, so it wasn't checked: {}", subject.title(), reason(&e));
                self.push(
                    "unreadable-item",
                    Grade::Error,
                    Some(&subject.item),
                    subject.path.clone(),
                    None,
                    message,
                    "Make its files readable",
                );
                None
            }
        }
    }

    /// An entry of `personal/` or `imported/`.
    fn skill(&mut self, dir: &str, name: &str, kind: FileType, manifest: Option<&Manifest>) {
        let path = format!("{dir}/{name}");
        let subject = Subject { item: ItemRef::Skill(name.into()), path, import: dir == IMPORTED_DIR };
        if kind.is_symlink() {
            match self.root.join(&subject.path).canonicalize() {
                Ok(target) if target.starts_with(&self.root) => {
                    if !target.is_dir() {
                        return;
                    }
                }
                _ => {
                    self.checked.insert(subject.item.clone());
                    self.push(
                        "symlink-out-of-repo",
                        Grade::Warning,
                        Some(&subject.item),
                        subject.path.clone(),
                        None,
                        format!(
                            "{} is a symlink that leads out of the skills repo or nowhere, so other Machines get \
                             only the link; its content wasn't checked",
                            subject.title()
                        ),
                        "Replace the symlink with the folder itself",
                    );
                    return;
                }
            }
        } else if !kind.is_dir() {
            return;
        }
        let Some((item, tree)) = self.open(&subject) else {
            self.checked.insert(subject.item);
            return;
        };
        let skill_md = tree.0.get(SKILL_MD).map(String::as_str);
        if !matches!(skill_md, Some("file" | "symlink")) {
            // An empty folder, or a tool's hidden one, was never a skill.
            if name.starts_with('.') || tree.0.values().all(|kind| kind == "directory") {
                return;
            }
            let action = match tree.other_case(SKILL_MD) {
                Some(other) => format!("Rename {other} to {SKILL_MD}"),
                None => format!("Add a {SKILL_MD}, or move the files out of {dir}/"),
            };
            let message = format!("{} has files but no {SKILL_MD}, so no Harness gets it", subject.title());
            self.checked.insert(subject.item.clone());
            self.content(&subject, "missing-skill-md", Grade::Error, ("", None), message, action);
            return;
        }
        self.checked.insert(subject.item.clone());
        self.name(&subject, name);
        if subject.import && manifest.is_some_and(|manifest| !manifest.import.contains_key(name)) {
            self.push(
                "undeclared-import",
                Grade::Error,
                Some(&subject.item),
                subject.path.clone(),
                None,
                format!("Import `{name}` is not in {MANIFEST_FILE}, so sk1ll can't give it an Item ID or update it"),
                if crate::imports::validate_name(name).is_err() {
                    format!("Delete the folder, or move it to {PERSONAL_DIR}/ under a valid name")
                } else {
                    format!(
                        "Delete it with `sk1ll remove {name} --force` and add it again from its source, or move it \
                         to {PERSONAL_DIR}/"
                    )
                },
            );
        }
        self.skill_md(&subject, &item, &tree);
        for (path, _) in tree.0.iter().filter(|(path, kind)| *kind == "file" && is_markdown(path)) {
            if path != SKILL_MD
                && let Some(text) = self.text(&subject, &item, path, path)
            {
                self.references(&subject, &tree, path, &text);
            }
        }
    }

    fn skill_md(&mut self, subject: &Subject, item: &pinned::Item, tree: &Tree) {
        let at = (SKILL_MD, None);
        let mut source = SKILL_MD.to_string();
        if tree.0[SKILL_MD] == "symlink" {
            // The link's text says where it leads; only a file the item has is read.
            let target = fs::read_link(self.root.join(&subject.path).join(SKILL_MD)).ok();
            let target = target.as_deref().and_then(Path::to_str).and_then(|target| inside("", target));
            let Some(target) = target.filter(|target| tree.0.get(target).is_some_and(|kind| kind == "file")) else {
                let message = format!(
                    "{SKILL_MD} of {} is a symlink that doesn't lead to a file of the skill; it wasn't checked",
                    subject.title()
                );
                let action = "Replace the symlink with the file itself";
                self.content(subject, "skill-md-symlink", Grade::Warning, at, message, action);
                return;
            };
            source = target;
        }
        let Some(text) = self.text(subject, item, &source, SKILL_MD) else { return };
        self.skill_frontmatter(subject, &text);
        self.references(subject, tree, SKILL_MD, &text);
    }

    fn skill_frontmatter(&mut self, subject: &Subject, text: &str) {
        let title = subject.title();
        let name = subject.item.name();
        let yaml = match markdown::frontmatter(text) {
            Frontmatter::Missing => {
                let message = format!(
                    "{title} has no frontmatter: {SKILL_MD} doesn't start with a `---` line, so Harnesses find no \
                     `name` or `description`"
                );
                let action = "Start it with `---`, `name:` and `description:` lines, and a closing `---`";
                self.content(subject, "missing-frontmatter", Grade::Error, (SKILL_MD, Some(1)), message, action);
                return;
            }
            Frontmatter::Unterminated => {
                self.unterminated(subject, SKILL_MD);
                return;
            }
            Frontmatter::Found { yaml, .. } => yaml,
        };
        if let Err(e) = serde_yaml_ng::from_str::<Option<serde_yaml_ng::Mapping>>(yaml) {
            let (why, line) = one_line(&e.to_string());
            // Harnesses accept some that isn't YAML, and so does sk1ll: see `frontmatter_field`.
            self.content(
                subject,
                "frontmatter-not-yaml",
                Grade::Possible,
                (SKILL_MD, Some(line.map_or(1, |line| line + 1))),
                format!("The frontmatter of {title} is not valid YAML, which some Harnesses refuse: {why}"),
                "Quote values that contain `: ` or ` #`, or start with a special character",
            );
        }
        // The line of a key, else the line the frontmatter starts at.
        let line = |key: &str| {
            let at = yaml.lines().position(|line| line.strip_prefix(key).is_some_and(|rest| rest.starts_with(':')));
            Some(at.map_or(1, |at| at + 2))
        };
        if frontmatter_field(text, "description").is_none() {
            // A skill only the user starts is never picked by its description.
            let manual = frontmatter_field(text, "disable-model-invocation").as_deref() == Some("true");
            self.content(
                subject,
                "missing-description",
                if manual { Grade::Warning } else { Grade::Error },
                (SKILL_MD, line("description")),
                format!("{title} has no `description`, which Harnesses use to decide when to load a skill"),
                "Add a `description:` that says what it does and when to use it",
            );
        }
        match frontmatter_field(text, "name") {
            None => self.content(
                subject,
                "missing-name",
                Grade::Warning,
                (SKILL_MD, line("name")),
                format!("{title} has no `name` in its frontmatter"),
                format!("Add `name: {name}`"),
            ),
            // `sk1ll add --name` gives an Import another name on purpose.
            Some(found) if found != name => self.content(
                subject,
                "name-mismatch",
                if subject.import { Grade::Possible } else { Grade::Warning },
                (SKILL_MD, line("name")),
                format!("{title} calls itself `{found}`, so Harnesses may show it under another name than sk1ll"),
                format!("Set `name: {name}`, or rename its folder"),
            ),
            Some(_) => {}
        }
    }

    fn unterminated(&mut self, subject: &Subject, file: &str) {
        self.content(
            subject,
            "unterminated-frontmatter",
            Grade::Error,
            (file, Some(1)),
            format!("The frontmatter of {} is never closed", subject.title()),
            "Add a `---` line after its last key",
        );
    }

    /// `instructions/<file>`, a `.md` that isn't a folder.
    fn rule(&mut self, file: &str) {
        let path = format!("{INSTRUCTIONS_DIR}/{file}");
        let subject = Subject { item: item_for_path(Path::new(&path)), path, import: false };
        self.checked.insert(subject.item.clone());
        self.name(&subject, subject.item.name());
        let Some((item, _)) = self.open(&subject) else { return };
        let Some(text) = self.text(&subject, &item, file, file) else { return };
        let title = subject.title();
        if (text.starts_with("---\n") || text.starts_with("---\r\n")) && split_frontmatter(&text).0.is_none() {
            self.unterminated(&subject, file);
        } else if let Err(e) = crate::instructions::validate_edit(&text, Path::new(&subject.path)) {
            let (why, line) = one_line(&reason(&e));
            self.content(
                &subject,
                "invalid-rule-frontmatter",
                Grade::Error,
                (file, Some(line.map_or(1, |line| line + 1))),
                format!("sk1ll can't sync with the frontmatter of {title}: {why}"),
                "Fix its frontmatter",
            );
        } else if split_frontmatter(&text).1.trim().is_empty() {
            let message = format!("{title} is empty, so it tells Harnesses nothing");
            self.content(&subject, "empty-rule", Grade::Warning, (file, None), message, "Write it, or delete it");
        }
        for (line, reference) in markdown::references(&text) {
            let Reference::Link(target) = reference else { continue };
            if let Some(path) = local_path(&target) {
                self.content(
                    &subject,
                    "relative-link-in-rule",
                    if is_bare(path) { Grade::Possible } else { Grade::Warning },
                    (file, Some(line)),
                    format!(
                        "{title} links to `{target}`, but a Rule is placed as a single file, without what it links to"
                    ),
                    "Link to a URL or an absolute path, or move the content into the Rule or a Skill",
                );
            }
        }
    }

    /// A name sk1ll would not have given it.
    fn name(&mut self, subject: &Subject, name: &str) {
        if crate::imports::validate_name(name).is_err() {
            self.push(
                "invalid-name",
                Grade::Warning,
                Some(&subject.item),
                subject.path.clone(),
                None,
                format!(
                    "sk1ll can't rename or delete {}: its name has characters sk1ll doesn't accept",
                    subject.title()
                ),
                "Rename it by hand, using letters, digits, `-`, `_` and `.`",
            );
        }
    }

    /// The text of the item's file `source`, reported as `shown`; `None`
    /// with a finding if it has none to check.
    fn text(&mut self, subject: &Subject, item: &pinned::Item, source: &str, shown: &str) -> Option<String> {
        // The file every Harness reads, rather than one it may never open.
        let main = shown == SKILL_MD || matches!(subject.item, ItemRef::Rule(_));
        let file = subject.file(shown);
        let read = item.regular_file(Path::new(source)).and_then(|opened| {
            let mut bytes = Vec::new();
            if let Some(opened) = &opened {
                opened.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).at(&file)?;
            }
            Ok(opened.map(|_| bytes))
        });
        let grade = if main { Grade::Error } else { Grade::Warning };
        let (code, grade, message, action) = match read {
            Ok(Some(bytes)) if bytes.len() as u64 > MAX_FILE_BYTES => (
                "file-too-large",
                if main { Grade::Warning } else { Grade::Possible },
                format!("{file} is over 1 MiB, so it wasn't checked"),
                "Split it, or shorten it",
            ),
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(text) => return Some(text),
                Err(_) => ("not-utf8", grade, format!("{file} is not UTF-8 text"), "Save it as UTF-8"),
            },
            Ok(None) => (
                "not-a-file",
                grade,
                format!("{file} is not a regular file, so it wasn't checked"),
                "Replace it with a regular file",
            ),
            Err(e) => ("unreadable-file", grade, format!("{file} can't be read: {}", reason(&e)), "Make it readable"),
        };
        self.content(subject, code, grade, (shown, None), message, action);
        None
    }

    /// The links, images and mentioned paths of a skill's Markdown `file`
    /// that lead nowhere.
    fn references(&mut self, subject: &Subject, tree: &Tree, file: &str, text: &str) {
        let title = subject.title();
        let mut reported = BTreeSet::new();
        for (line, reference) in markdown::references(text) {
            let at = (file, Some(line));
            match reference {
                Reference::Link(target) => {
                    let Some(raw) = local_path(&target) else { continue };
                    let path = percent_decoded(raw);
                    let Some(path) = inside(file, &path) else {
                        self.content(
                            subject,
                            "link-leaves-item",
                            Grade::Warning,
                            at,
                            format!("{title} links to `{target}`, outside its folder; only its own files are placed in a Harness"),
                            "Copy what it needs into the skill, or name the other skill instead of linking to it",
                        );
                        continue;
                    };
                    if tree.has(&path) || inside(file, raw).is_some_and(|raw| tree.has(&raw)) {
                        continue;
                    }
                    let action = match tree.other_case(&path) {
                        Some(other) => format!("Its spelling differs in case only: link to {other}"),
                        None => "Add the file, or fix or remove the link".into(),
                    };
                    let grade = if is_bare(raw) { Grade::Possible } else { Grade::Error };
                    let message = format!("{title} links to `{target}`, which doesn't exist");
                    self.content(subject, "broken-link", grade, at, message, action);
                    reported.insert(path);
                }
                Reference::Word(word) => {
                    let Some(path) = mentioned_path(&word, tree) else { continue };
                    if tree.has(path)
                        || inside(file, path).is_none_or(|beside| tree.has(&beside))
                        || !reported.insert(path.into())
                    {
                        continue;
                    }
                    self.content(
                        subject,
                        "missing-file",
                        Grade::Possible,
                        at,
                        format!("{title} mentions `{path}`, which is not in the skill"),
                        "Add the file or fix the path; ignore this if it means a file elsewhere",
                    );
                }
            }
        }
    }

    /// The files of an Import `sk1ll.toml` declares are there.
    fn vendored(&mut self, name: &str) {
        let item = ItemRef::Skill(name.into());
        let path = format!("{IMPORTED_DIR}/{name}");
        // What can't be read is reported with the folder's entries.
        if !holds_files(&self.root.join(&path)).unwrap_or(true) {
            self.push(
                "missing-import",
                Grade::Error,
                Some(&item),
                path,
                None,
                format!("Import `{name}` is in {MANIFEST_FILE}, but its files are missing"),
                match crate::imports::validate_name(name) {
                    Ok(()) => format!("Fetch them with `sk1ll update {name}`, or drop it with `sk1ll remove {name}`"),
                    Err(_) => format!("Give it a valid name in {MANIFEST_FILE}, or take it out there"),
                },
            );
        }
        self.checked.insert(item);
    }

    /// Item IDs that are missing, shared or unreadable.
    fn item_ids(&mut self, manifest: Option<&Manifest>) {
        let inventory = working_inventory(&self.root);
        let Some(problems) = inventory.id_problems() else { return };
        // What an unreadable claim is about. The manifest's own errors, which
        // name no item, are reported with the manifest.
        let unreadable: Vec<(&str, &str)> = problems
            .unreadable
            .iter()
            .filter_map(|error| error.split_once(": "))
            .filter(|(path, _)| {
                [PERSONAL_DIR, IMPORTED_DIR, INSTRUCTIONS_DIR].iter().any(|dir| Path::new(path).starts_with(dir))
                    && path.contains('/')
            })
            .collect();
        for (path, why) in &unreadable {
            // Its folder or Rule may have been reported for the same reason.
            let known = self.findings.iter().any(|f| {
                Path::new(path).starts_with(&f.path) && (f.severity == Severity::Error || f.code == "unreadable-item")
            });
            if known {
                continue;
            }
            let item = item_for_path(if path.starts_with(INSTRUCTIONS_DIR) {
                Path::new(path)
            } else {
                Path::new(path).parent().unwrap()
            });
            self.push(
                "invalid-item-id",
                Grade::Error,
                Some(&item),
                *path,
                None,
                format!("The Item ID in {path} can't be read, so sk1ll can't sync: {}", one_line(why).0),
                "Restore the file from git, or delete it so that sk1ll writes a new Item ID",
            );
        }
        for item in &problems.missing {
            let Some(claim) = inventory.claims.get(item) else { continue };
            let path = if claim.starts_with(MANIFEST_FILE) {
                // Unknown without a manifest; an undeclared Import has a finding of its own.
                if manifest.is_none_or(|manifest| !manifest.import.contains_key(item.name())) {
                    continue;
                }
                MANIFEST_FILE.to_string()
            } else {
                let broken = |f: &Finding| f.severity == Severity::Error && f.path == *claim;
                if unreadable.iter().any(|(path, _)| path == claim)
                    || self.findings.iter().any(broken)
                    || crate::source::is_staging_path(Path::new(claim))
                {
                    continue;
                }
                claim.strip_suffix(ID_FILE).map_or(claim.clone(), |dir| format!("{dir}{SKILL_MD}"))
            };
            self.push(
                "missing-item-id",
                Grade::Warning,
                Some(item),
                path,
                None,
                format!("`{item}` has no Item ID yet, so it can't have an Assignment toggle"),
                "Run `sk1ll sync`, or let the Daemon do it: sk1ll writes one into the Draft",
            );
        }
        for (id, _) in &problems.shared {
            let listed = inventory.items.iter().filter(|(_, claimed)| claimed.as_ref() == Some(id));
            let listed = listed.filter_map(|(item, _)| Some((item, inventory.claims.get(item)?)));
            let unlisted = inventory.unlisted.iter().filter(|(_, claimed, _)| claimed == id);
            let claimants: Vec<(&ItemRef, &String)> =
                listed.chain(unlisted.map(|(item, _, claim)| (item, claim))).collect();
            for (n, (item, claim)) in claimants.iter().enumerate() {
                let others: Vec<String> = claimants
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != n)
                    .map(|(_, (item, claim))| format!("`{item}` ({claim})"))
                    .collect();
                self.push(
                    "shared-item-id",
                    Grade::Error,
                    Some(item),
                    claim.split(" [").next().unwrap_or(claim),
                    None,
                    format!("`{item}` has the same Item ID as {}, so sk1ll can't sync", others.join(", ")),
                    "Run `sk1ll repair-ids`, then commit the repaired items",
                );
            }
        }
    }
}

/// An item's entries by relative path: `file`, `directory` or `symlink`.
struct Tree(BTreeMap<String, String>);

impl Tree {
    /// Whether the item has `path` (`""`: itself). Behind a symlinked folder
    /// nobody looks, so what is there counts as existing.
    fn has(&self, path: &str) -> bool {
        path.is_empty()
            || self.0.contains_key(path)
            || path.match_indices('/').any(|(at, _)| self.0.get(&path[..at]).is_some_and(|kind| kind == "symlink"))
    }

    /// The entry whose path differs from `path` in case only.
    fn other_case(&self, path: &str) -> Option<&str> {
        self.0.keys().map(String::as_str).find(|entry| entry.eq_ignore_ascii_case(path))
    }
}

/// The bytes of `sk1ll.toml` or `sk1ll.lock`, as [`Metadata::of`] takes them.
fn top_level_file(path: &Path) -> TreeFile {
    match open_entry(path) {
        Ok(Entry::Missing) => None,
        Ok(Entry::File(mut file, _)) => {
            let mut bytes = Vec::new();
            Some(file.read_to_end(&mut bytes).map(|_| bytes).map_err(|e| e.to_string()))
        }
        Ok(Entry::Other(_)) => Some(Err("expected a regular file".into())),
        Err(e) => Some(Err(reason(&e))),
    }
}

/// What went wrong, without the path: the finding names that.
fn reason(error: &Error) -> String {
    match error {
        Error::Io { source, .. } => source.to_string(),
        Error::Parse { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// A parser's message on one line, without the source excerpt TOML errors
/// have, and the first line number it names. YAML's positions count from the
/// frontmatter, not the file, so they are cut from the message.
fn one_line(message: &str) -> (String, Option<usize>) {
    let excerpt =
        |line: &str| line.trim_start().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start().starts_with('|');
    let mut text: String = message.lines().filter(|line| !excerpt(line)).map(str::trim).collect::<Vec<_>>().join(": ");
    let number = |at: usize, text: &str| text[at..].chars().take_while(char::is_ascii_digit).collect::<String>();
    let line = text.find(" at line ").and_then(|at| number(at + " at line ".len(), &text).parse().ok());
    while let Some(at) = text.find(" at line ") {
        let after_line = at + " at line ".len();
        let mut end = after_line + number(after_line, &text).len();
        for separator in [", column ", " column "] {
            if text[end..].starts_with(separator) {
                end += separator.len();
                end += number(end, &text).len();
                break;
            }
        }
        text.replace_range(at..end, "");
    }
    (text, line)
}

fn is_markdown(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

/// The file part of a link's target if it is a relative path: not a URL, an
/// absolute path, an anchor of the same file or a template's placeholder.
fn local_path(target: &str) -> Option<&str> {
    let path = &target[..target.find(['#', '?']).unwrap_or(target.len())];
    let scheme = path.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let placeholder = path.contains(['<', '>', '{', '}', '$', '*'])
        || path.contains("path/to/")
        || path.split('/').any(|part| part == "...");
    (!path.is_empty() && !scheme && !placeholder && !path.starts_with(['/', '\\', '~'])).then_some(path)
}

/// A link's target that may be an example of one: `[text](url)`.
fn is_bare(path: &str) -> bool {
    !path.contains(['/', '.'])
}

/// `path` as written if it has no valid escapes, or they aren't UTF-8.
fn percent_decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let digit = |offset: usize| bytes.get(at + offset).and_then(|b| char::from(*b).to_digit(16));
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (digit(1), digit(2))
        {
            decoded.push((high * 16 + low) as u8);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).unwrap_or_else(|_| path.into())
}

/// `target`, relative to the folder of the item's `file`, as a path from the
/// item's root; `None` if it leaves the item on the way.
fn inside(file: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for component in Path::new(target).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => drop(parts.pop()?),
            Component::Normal(part) => parts.push(part.to_str()?),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// The path a word of code names, if it is clearly meant as a file of the
/// skill: `scripts/check.py`, not a pattern, a placeholder or a folder.
fn mentioned_path<'a>(word: &'a str, tree: &Tree) -> Option<&'a str> {
    let word = word.trim_matches(['"', '\'', '(', ')', ',', ';']).trim_end_matches(['.', ':']);
    let path = word.strip_prefix("./").unwrap_or(word);
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/');
    if !path.chars().all(plain) || path.contains("//") || path.split('/').any(|part| part.starts_with("..")) {
        return None;
    }
    let (folder, _) = path.split_once('/')?;
    let known = SKILL_FOLDERS.contains(&folder) || tree.0.get(folder).is_some_and(|kind| kind == "directory");
    let name = path.rsplit('/').next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    let file = !stem.is_empty() && (1..=8).contains(&extension.len()) && !extension.starts_with(char::is_numeric);
    let stem = stem.to_ascii_lowercase();
    let placeholder = ["your", "example", "foo", "xxx", "placeholder"].iter().any(|word| stem.contains(word))
        || matches!(stem.as_str(), "name" | "file" | "filename" | "script");
    (known && file && !placeholder).then_some(path)
}

/// Whether anything but empty folders is in an Import's folder `path`. A
/// symlink there is reported as one.
fn holds_files(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
        Ok(meta) if meta.is_symlink() => return Ok(true),
        Ok(meta) if !meta.is_dir() => return Ok(false),
        Ok(_) => {}
    }
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            } else if entry.file_name() != crate::skill::ID_FILE {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
