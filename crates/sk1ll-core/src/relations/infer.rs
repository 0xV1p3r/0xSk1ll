//! What an item's text seems to refer to. Only clear wording counts: a
//! reference that isn't found costs the user a command, while a wrong one
//! makes them distrust the rest.
use std::collections::{BTreeMap, BTreeSet};

use super::Evidence;
use crate::content::MAX_FILE_BYTES;
use crate::lint::markdown::{self, Block, Reference, Word};
use crate::search::{MAX_READ, shorten};
use crate::{ItemRef, Repo, Result, Rule, Skill};

/// Places shown per target.
const SHOWN: usize = 3;

/// Commands of the Harnesses themselves, and paths that look like one. They
/// mean a skill only if the text says so.
const NO_SKILLS: &[&str] = &[
    "add-dir",
    "agents",
    "api",
    "app",
    "approvals",
    "bashes",
    "bin",
    "boot",
    "branch",
    "btw",
    "bug",
    "chrome",
    "clear",
    "color",
    "compact",
    "config",
    "context",
    "copy",
    "cost",
    "data",
    "desktop",
    "dev",
    "diff",
    "docs",
    "doctor",
    "effort",
    "etc",
    "exit",
    "export",
    "extra-usage",
    "fast",
    "feedback",
    "fork",
    "goal",
    "health",
    "help",
    "home",
    "hooks",
    "ide",
    "init",
    "insights",
    "install-github-app",
    "install-slack-app",
    "keybindings",
    "lib",
    "login",
    "logout",
    "loop",
    "mcp",
    "media",
    "memory",
    "mention",
    "mnt",
    "mobile",
    "model",
    "new",
    "opt",
    "output-style",
    "passes",
    "permissions",
    "personality",
    "plan",
    "plugin",
    "plugins",
    "pr-comments",
    "privacy-settings",
    "proc",
    "prompts",
    "ps",
    "quit",
    "release-notes",
    "reload-plugins",
    "remote-control",
    "remote-env",
    "rename",
    "resume",
    "review",
    "rewind",
    "root",
    "run",
    "sandbox",
    "schedule",
    "security-review",
    "side",
    "simplify",
    "skills",
    "src",
    "srv",
    "stats",
    "status",
    "statusline",
    "stickers",
    "sys",
    "tasks",
    "terminal-setup",
    "test",
    "tests",
    "theme",
    "tmp",
    "todos",
    "undo",
    "upgrade",
    "usage",
    "users",
    "usr",
    "var",
    "vim",
    "voice",
    "workspace",
];
/// What stands before "skill" without being the name of one.
const NO_NAMES: &[&str] = &[
    "above",
    "active",
    "actual",
    "agent",
    "allowed-tools",
    "another",
    "any",
    "appropriate",
    "available",
    "bash",
    "below",
    "best",
    "bundled",
    "chosen",
    "claude",
    "claude-code",
    "codex",
    "companion",
    "complete",
    "core",
    "correct",
    "corresponding",
    "current",
    "custom",
    "dedicated",
    "default",
    "dependent",
    "description",
    "different",
    "draft",
    "each",
    "edited",
    "entire",
    "every",
    "example",
    "example-skill",
    "existing",
    "external",
    "final",
    "finished",
    "first",
    "following",
    "foo",
    "full",
    "generated",
    "given",
    "git",
    "global",
    "imported",
    "individual",
    "installed",
    "internal",
    "its",
    "last",
    "latest",
    "linked",
    "loaded",
    "local",
    "main",
    "matching",
    "missing",
    "modified",
    "my",
    "my-skill",
    "name",
    "named",
    "needed",
    "new",
    "new-skill",
    "next",
    "old",
    "one",
    "only",
    "opencode",
    "original",
    "other",
    "our",
    "own",
    "parent",
    "personal",
    "plugin",
    "preferred",
    "previous",
    "project",
    "proper",
    "public",
    "recommended",
    "related",
    "relevant",
    "remaining",
    "required",
    "resulting",
    "right",
    "same",
    "second",
    "selected",
    "separate",
    "single",
    "sk1ll",
    "skill",
    "skill-name",
    "skills",
    "some",
    "some-skill",
    "specialized",
    "specific",
    "specified",
    "suggested",
    "suitable",
    "target",
    "test",
    "that",
    "the",
    "their",
    "third",
    "this",
    "updated",
    "upstream",
    "user",
    "vendored",
    "whole",
    "wrong",
    "your",
    "your-skill",
    "your-skill-name",
];
const NO_NAME_ENDINGS: &[&str] =
    &["-based", "-defined", "-level", "-mentioned", "-only", "-provided", "-related", "-specific", "-wide"];
const VERBS: &[&str] = &[
    "apply",
    "call",
    "calling",
    "calls",
    "execute",
    "follow",
    "following",
    "invoke",
    "invokes",
    "invoking",
    "load",
    "loading",
    "run",
    "running",
    "runs",
    "see",
    "trigger",
    "type",
    "use",
    "uses",
    "using",
    "via",
    "with",
];
/// Of a command, which needs more than a mention.
const RUN_VERBS: &[&str] =
    &["call", "calling", "calls", "execute", "invoke", "invokes", "invoking", "run", "running", "runs", "type"];
const USE_VERBS: &[&str] = &["use", "uses", "using", "via", "with"];
/// What precedes a path or a route, not a command.
const PLACES: &[&str] = &[
    "at",
    "delete",
    "directory",
    "folder",
    "from",
    "get",
    "in",
    "inside",
    "into",
    "on",
    "patch",
    "path",
    "post",
    "put",
    "route",
    "to",
    "under",
];
const PATH_NOUNS: &[&str] =
    &["dir", "directory", "endpoint", "endpoints", "folder", "mount", "page", "partition", "path", "route", "url"];
const NEGATIONS: &[&str] = &[
    "avoid", "cannot", "can't", "doesn't", "don't", "isn't", "never", "no", "not", "replaces", "than", "unlike",
    "without",
];
const EXAMPLES: &[&str] = &["e.g", "example", "examples", "imaginary", "like", "say", "such"];

/// What to look for: the names a text can mean without saying much more.
#[derive(Default)]
pub(super) struct Names {
    pub(super) skills: BTreeSet<String>,
    pub(super) rules: BTreeSet<String>,
}

/// What one item refers to, with where.
pub(super) type Found = BTreeMap<ItemRef, Vec<Evidence>>;

/// What the items of a repo refer to, by item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct References(BTreeMap<ItemRef, Found>);

impl References {
    pub fn of(&self, item: &ItemRef) -> impl Iterator<Item = (&ItemRef, &[Evidence])> {
        self.0.get(item).into_iter().flatten().map(|(target, evidence)| (target, evidence.as_slice()))
    }

    /// Where `item` refers to `target`; empty if it doesn't.
    pub fn between(&self, item: &ItemRef, target: &ItemRef) -> &[Evidence] {
        self.0.get(item).and_then(|found| found.get(target)).map_or(&[], Vec::as_slice)
    }
}

/// Reads the text files of every item. An item that can't be read, and what
/// is over the limits of a search, refers to nothing.
pub fn references(repo: &Repo, skills: &[Skill], rules: &[Rule]) -> Result<References> {
    let names = Names {
        skills: skills.iter().map(|skill| skill.name.clone()).collect(),
        rules: rules.iter().map(|rule| rule.name.clone()).collect(),
    };
    let skills = skills.iter().map(|skill| (ItemRef::Skill(skill.name.clone()), &skill.path));
    let rules = rules.iter().map(|rule| (ItemRef::Rule(rule.name.clone()), &rule.path));
    let mut budget = MAX_READ;
    let mut all = BTreeMap::new();
    for (item, path) in skills.chain(rules) {
        let mut found = Found::new();
        // As for browsing: a folder linked from elsewhere isn't repo content.
        if let Ok(root) = path.canonicalize()
            && root.starts_with(repo.root())
        {
            for (path, text) in texts(&root, matches!(item, ItemRef::Rule(_)), &mut budget) {
                add(&mut found, &item, &path, &text, &names);
            }
        }
        if !found.is_empty() {
            all.insert(item, found);
        }
    }
    Ok(References(all))
}

#[cfg(unix)]
fn texts(root: &std::path::Path, rule: bool, budget: &mut u64) -> Vec<(String, String)> {
    let Ok(files) = crate::content::Files::open(root, rule) else { return Vec::new() };
    let mut tree = files.tree().unwrap_or_default();
    tree.retain(|file| file.kind == "file" && is_prose(&file.path));
    tree.sort_by_key(|file| file.path != "SKILL.md");
    let mut texts = Vec::new();
    for file in tree {
        if spend(budget, file.size)
            && let Ok(Some(text)) = files.text(&file.path)
        {
            texts.push((file.path, text));
        }
    }
    texts
}

#[cfg(not(unix))]
fn texts(_root: &std::path::Path, _rule: bool, _budget: &mut u64) -> Vec<(String, String)> {
    Vec::new()
}

/// Takes the size of a file from what is left to read, if it may be read.
pub(super) fn spend(budget: &mut u64, size: u64) -> bool {
    let fits = size <= MAX_FILE_BYTES && size <= *budget;
    if fits {
        *budget -= size;
    }
    fits
}

/// Whether a file's text is addressed to the agent: no code, and no legal text.
pub(super) fn is_prose(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    matches!(extension, "md" | "markdown" | "mdx" | "txt")
        && !["license", "notice", "changelog", "requirements"].iter().any(|other| stem.starts_with(other))
}

/// Adds what the file `path` of `own` refers to.
pub(super) fn add(found: &mut Found, own: &ItemRef, path: &str, text: &str, names: &Names) {
    let lines: Vec<&str> = text.lines().collect();
    for (target, line) in mentions(own, path, text, names) {
        let evidence = found.entry(target.clone()).or_default();
        let shown = evidence.iter().any(|e| e.path == path && e.line == line);
        if evidence.len() < SHOWN && !shown {
            let text = excerpt(lines.get(line - 1).unwrap_or(&""), target.name());
            evidence.push(Evidence { path: path.into(), line, text });
        }
    }
}

/// A line of someone else's text, safe to show in a terminal.
fn excerpt(line: &str, name: &str) -> String {
    let unsafe_char = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let line: String = line.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !unsafe_char(*c)).collect();
    shorten(&line, &line.to_lowercase(), &[name.to_lowercase()])
}

/// The items a text names, each with its 1-based line, in the text's order.
fn mentions(own: &ItemRef, path: &str, text: &str, names: &Names) -> Vec<(ItemRef, usize)> {
    let mut found = Vec::new();
    for (line, reference) in markdown::references(text) {
        let (Reference::Link(target) | Reference::Word(target)) = reference;
        if let Some(name) = linked(path, &target, names) {
            found.push((ItemRef::Skill(name), line));
        }
    }
    let mut example = false;
    for block in markdown::blocks(text) {
        match block {
            Block::Prose(words) => {
                example = words.iter().any(|word| EXAMPLES[..3].contains(&&*word.text.to_lowercase()));
                Sentence { words: &words, names }.mentions(&mut found);
            }
            Block::Fence { language, code, line } => {
                // A prompt to type, not a program or a sample of output.
                if example || !matches!(language.as_str(), "" | "text" | "prompt" | "txt") {
                    continue;
                }
                for (n, text) in code.lines().enumerate() {
                    let command = text.split_whitespace().next().and_then(|word| word.strip_prefix('/'));
                    if let Some(name) = command.filter(|c| names.skills.contains(*c) && !NO_SKILLS.contains(c)) {
                        found.push((ItemRef::Skill(name.into()), line + n));
                    }
                }
            }
        }
    }
    found.retain(|(target, _)| target != own);
    found.sort_by_key(|(_, line)| *line);
    found
}

/// The skill whose `SKILL.md` a link or path in the file `path` leads to.
fn linked(path: &str, target: &str, names: &Names) -> Option<String> {
    let target = target.split(['#', '?']).next()?.trim_matches(['"', '\'', '(', ')', ',', ';', '`']);
    let folder = target.strip_suffix("/SKILL.md")?;
    let (above, name) = folder.rsplit_once('/')?;
    if !is_name(name) {
        return None;
    }
    let depth = path.matches('/').count();
    let up = folder.split('/').take_while(|part| *part == "..").count();
    // Up, but not out of the skill, is a skill kept inside it.
    let beside = up > depth && !target.contains("://");
    let in_skills = above.rsplit('/').next() == Some("skills") && names.skills.contains(name);
    (beside || in_skills).then(|| name.to_string())
}

/// How a skill is usually called. Others are only found if the repo has them.
fn is_name(name: &str) -> bool {
    name.len() > 1
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.contains(|c: char| c.is_ascii_lowercase())
        && !name.ends_with(['-', '_'])
}

/// A block of prose, read for names.
struct Sentence<'a> {
    words: &'a [Word],
    names: &'a Names,
}

impl Sentence<'_> {
    fn mentions(&self, found: &mut Vec<(ItemRef, usize)>) {
        for (at, word) in self.words.iter().enumerate() {
            if let Some(name) = self.command(at) {
                found.push((ItemRef::Skill(name.into()), word.line));
            }
            if word.code || word.part {
                continue;
            }
            match lower(word).as_str() {
                "skill" => self.beside(at, false, false, found),
                "skills" => self.beside(at, true, false, found),
                "rule" => self.beside(at, false, true, found),
                "rules" => self.beside(at, true, true, found),
                _ => {}
            }
        }
    }

    /// The word before, unless punctuation is between the two.
    fn before(&self, at: usize) -> Option<String> {
        self.words[..at].last().filter(|word| word.stop.is_none()).map(lower)
    }

    fn after(&self, at: usize) -> Option<String> {
        self.words.get(at + 1).filter(|_| self.words[at].stop.is_none()).map(lower)
    }

    /// The `/name` the word is, if that means a skill.
    fn command(&self, at: usize) -> Option<&str> {
        let word = &self.words[at];
        let name = word.text.split_whitespace().next()?.strip_prefix('/')?;
        if word.part || self.refused(at) {
            return None;
        }
        let (before, after) = (self.before(at).unwrap_or_default(), self.after(at).unwrap_or_default());
        let is = |list: &[&str], word: &String| list.contains(&word.as_str());
        let said = after == "skill" || before == "skill";
        let known = self.names.skills.contains(name);
        if !known && !is_name(name) || is(PATH_NOUNS, &after) || NO_SKILLS.contains(&name) && !said {
            return None;
        }
        let hyphen = name.contains('-');
        let meant = match known {
            true => !is(PLACES, &before) || hyphen && matches!(before.as_str(), "to" | "from" | "on"),
            false => is(RUN_VERBS, &before) || hyphen && is(USE_VERBS, &before),
        };
        (said || meant).then_some(name)
    }

    /// The names around the word "skill(s)" or "rule(s)" at `at`.
    fn beside(&self, at: usize, several: bool, rule: bool, found: &mut Vec<(ItemRef, usize)>) {
        let mut push = |at: usize| {
            let (name, line) = (self.words[at].text.clone(), self.words[at].line);
            found.push((if rule { ItemRef::Rule(name) } else { ItemRef::Skill(name) }, line));
        };
        // Before: "the `a`, `b` and `c` skills".
        let mut next = at;
        while let Some(before) = next.checked_sub(1) {
            let word = &self.words[before];
            let first = next == at;
            if matches!(lower(word).as_str(), "and" | "or") && word.stop.is_none() && !first {
                next = before;
                continue;
            }
            let adjacent = match first {
                true => word.stop.is_none(),
                false => matches!(word.stop, None | Some(',')),
            };
            // Two names without anything between them are no list.
            let listed = first || word.stop == Some(',') || matches!(lower(&self.words[next]).as_str(), "and" | "or");
            if !adjacent || !listed || !self.names(before, rule, first && !several) || self.refused(before) {
                break;
            }
            push(before);
            next = before;
        }
        // After: "the skill `a`", "skills: `a`, `b`".
        let mut next = at + 1;
        let mut open = matches!(self.words[at].stop, None | Some(':' | '('));
        while let Some(word) = self.words.get(next).filter(|_| open) {
            if several && matches!(lower(word).as_str(), "and" | "or") {
                next += 1;
                continue;
            }
            let known = self.knows(&word.text, rule);
            let clear = word.code && !word.part && (known || !rule && is_name(&word.text) && word.text.contains('-'));
            // "the skill `a` command": something of it, or something else.
            if !clear || NO_NAMES.contains(&word.text.as_str()) || self.refused(next) {
                break;
            }
            push(next);
            let and = word.stop.is_none() && matches!(self.after(next).as_deref(), Some("and" | "or"));
            open = several && (word.stop == Some(',') || and);
            next += 1;
        }
    }

    fn knows(&self, name: &str, rule: bool) -> bool {
        if rule { self.names.rules.contains(name) } else { self.names.skills.contains(name) }
    }

    /// Whether the word before "skill" or "rule" is the name of one. `plain`:
    /// it may be without a mark, if the words before it say so.
    fn names(&self, at: usize, rule: bool, plain: bool) -> bool {
        let word = &self.words[at];
        let name = word.text.as_str();
        let known = self.knows(name, rule);
        if word.part || !known && (rule || !is_name(name) || NO_NAMES.contains(&name)) {
            return false;
        }
        if !known && NO_NAME_ENDINGS.iter().any(|ending| name.ends_with(ending)) {
            return false;
        }
        if word.code || known && (word.marked || name.contains('-')) {
            return true;
        }
        // "use the grilling skill"
        let the = self.before(at).as_deref() == Some("the");
        plain && the && self.before(at - 1).is_some_and(|verb| VERBS.contains(&verb.as_str()))
    }

    /// Whether the words before say that it isn't used, or is made up.
    fn refused(&self, at: usize) -> bool {
        let mut later = String::new();
        for word in self.words[..at].iter().rev().take(5) {
            let text = lower(word);
            let example = EXAMPLES.contains(&text.as_str());
            if word.stop.is_some() && !example {
                return false;
            }
            if example || NEGATIONS.contains(&text.as_str()) || text == "instead" && later == "of" {
                return true;
            }
            later = text;
        }
        false
    }
}

fn lower(word: &Word) -> String {
    if word.code { String::new() } else { word.text.to_lowercase().replace('\u{2019}', "'") }
}
