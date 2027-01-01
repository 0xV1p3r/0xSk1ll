//! Full-text search of the Library: the text files of every Skill, Import,
//! Rule and Unmanaged skill.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::content::MAX_FILE_BYTES;
use crate::sync::unmanaged;
use crate::{Error, Harness, Repo, Result};

/// Lines shown per item; the rest are counted.
const SHOWN: usize = 3;
/// Characters shown of a line.
const LINE_CHARS: usize = 160;
const MAX_QUERY_CHARS: usize = 200;
/// How much text one search reads, so a keystroke in the Library never
/// starts an unbounded read.
pub(crate) const MAX_READ: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub q: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// The items whose files match, one entry each.
    pub items: Vec<ItemMatches>,
    /// The search stopped at its limit before it read everything.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMatches {
    /// What [`crate::content::ContentQuery::item`] takes: `skill:<name>`,
    /// `rule:<name>` or `unmanaged:<name>`.
    pub item: String,
    /// The first matches, in file order, `SKILL.md` first.
    pub matches: Vec<FileMatch>,
    /// How many further lines match.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMatch {
    /// Relative to the item, as [`crate::content::FileQuery::path`] takes it.
    pub path: String,
    /// 1-based; `None` where the path itself matches.
    pub line: Option<usize>,
    /// The line, shortened around the match.
    pub text: String,
    /// Unmanaged skills: a Harness that has the variant the file is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

/// Searches the working tree's Skills, Imports and Rules, those deleted in
/// the Draft as `HEAD` has them, then the Unmanaged skills in `harnesses`. Case is ignored, and an item matches when
/// one of its files (or a file's path) has every word of the query that its
/// name, description and tags lack; when they lack none, every word. Binary
/// files and those over [`MAX_FILE_BYTES`] are skipped, and so are symlinks
/// and an item that can't be read.
pub fn search(repo: &Repo, harnesses: &BTreeMap<String, Harness>, query: &SearchQuery) -> Result<SearchResults> {
    let q = query.q.trim();
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err(Error::Invalid(format!("a search is at most {MAX_QUERY_CHARS} characters")));
    }
    let mut search = Search {
        words: q.to_lowercase().split_whitespace().map(String::from).collect(),
        budget: MAX_READ,
        results: SearchResults::default(),
    };
    if q.chars().count() < 2 {
        return Ok(search.results);
    }
    let tags = crate::tags::load(repo.root()).unwrap_or_default();
    let tags = |id: Option<&crate::ItemId>| id.and_then(|id| tags.get(id)).map(|t| t.join(" ")).unwrap_or_default();
    let (skills, rules) = repo.content()?;
    for skill in &skills {
        let known =
            [&*skill.name, skill.description.as_deref().unwrap_or_default(), &tags(skill.id.as_ref())].join(" ");
        search.repo_item(repo, format!("skill:{}", skill.name), &known, &skill.path, false);
    }
    for rule in &rules {
        let known = [&*rule.name, rule.description.as_deref().unwrap_or_default(), &tags(rule.id.as_ref())].join(" ");
        search.repo_item(repo, format!("rule:{}", rule.name), &known, &rule.path, true);
    }
    #[cfg(unix)]
    {
        use crate::ItemRef;
        let present = skills.iter().map(|skill| ItemRef::Skill(skill.name.clone()));
        let present = present.chain(rules.iter().map(|rule| ItemRef::Rule(rule.name.clone()))).collect();
        search.absent(repo, &present, tags)?;
    }
    // Harness content may be unreadable; the repo's matches still count.
    let mut found = unmanaged::locate(repo, harnesses).unwrap_or_default();
    found.sort_by(|a, b| (&a.name, &a.harness).cmp(&(&b.name, &b.harness)));
    for copies in found.chunk_by(|a, b| a.name == b.name) {
        let mut seen = std::collections::BTreeSet::new();
        let copies: Vec<_> = copies.iter().filter(|copy| seen.insert(&copy.canonical)).collect();
        // The same line in another Harness's copy is one match.
        let mut matches = Matches { lines: (copies.len() > 1).then(HashSet::new), ..Matches::default() };
        for copy in &copies {
            matches.harness = Some(copy.harness.clone());
            let known = [&*copy.name, &description(&copy.canonical).unwrap_or_default()].join(" ");
            search.item(&known, &copy.canonical, false, &mut matches);
        }
        search.found(format!("unmanaged:{}", copies[0].name), matches);
    }
    Ok(search.results)
}

/// The description of the skill in the folder `root`.
#[cfg(unix)]
fn description(root: &Path) -> Option<String> {
    let text = crate::content::Files::open(root, false).ok()?.text("SKILL.md").ok()??;
    crate::skill::frontmatter_field(&text, "description")
}

#[cfg(not(unix))]
fn description(_root: &Path) -> Option<String> {
    None
}

/// The matches of one item: the first few, and how many there are.
#[derive(Default)]
struct Matches {
    shown: Vec<FileMatch>,
    count: usize,
    /// The Harness of the copy being searched.
    harness: Option<String>,
    /// Hashes of the matches so far, where copies can repeat them.
    lines: Option<HashSet<u64>>,
}

impl Matches {
    /// `text`: the whole line; `shorten` makes what is shown of it.
    fn add(&mut self, path: &str, line: Option<usize>, text: &str, shorten: impl FnOnce() -> String) {
        if let Some(lines) = &mut self.lines {
            let mut hasher = std::hash::DefaultHasher::new();
            (path, line, text).hash(&mut hasher);
            if !lines.insert(hasher.finish()) {
                return;
            }
        }
        self.count += 1;
        if self.shown.len() < SHOWN {
            self.shown.push(FileMatch { path: path.into(), line, text: shorten(), harness: self.harness.clone() });
        }
    }
}

struct Search {
    /// Lowercase.
    words: Vec<String>,
    /// Bytes left to read.
    budget: u64,
    results: SearchResults,
}

impl Search {
    fn repo_item(&mut self, repo: &Repo, item: String, known: &str, path: &Path, rule: bool) {
        // As browsing an item does: a skill folder linked from elsewhere isn't repo content.
        let Ok(root) = path.canonicalize() else { return };
        if root.starts_with(repo.root()) {
            let mut matches = Matches::default();
            self.item(known, &root, rule, &mut matches);
            self.found(item, matches);
        }
    }

    fn found(&mut self, item: String, matches: Matches) {
        if matches.count > 0 {
            let more = matches.count - matches.shown.len();
            self.results.items.push(ItemMatches { item, matches: matches.shown, more });
        }
    }

    /// The items gone from the working tree but still in `HEAD`.
    #[cfg(unix)]
    fn absent(
        &mut self,
        repo: &Repo,
        present: &std::collections::BTreeSet<crate::ItemRef>,
        tags: impl Fn(Option<&crate::ItemId>) -> String,
    ) -> Result<()> {
        use crate::content::{AbsentFiles, absent, blob_texts, item_ids_at};
        let mut absent = absent(repo, present)?;
        if absent.is_empty() {
            return Ok(());
        }
        // Only for their tags: IDs that clash leave the content searchable.
        let ids = item_ids_at(repo.root(), "HEAD").unwrap_or_default();
        // One git process reads what `scan` is going to: the deleted items
        // come first, so their order and limits are the same here.
        let mut left = self.budget;
        let mut oids = Vec::new();
        for entry in &mut absent {
            let AbsentFiles::Head(files) = &mut entry.files else { continue };
            files.sort_by_key(|(file, _)| file.path != "SKILL.md");
            for (file, oid) in files {
                if file.size <= MAX_FILE_BYTES && file.size <= left {
                    left -= file.size;
                    oids.push(oid.clone());
                }
            }
        }
        let texts = blob_texts(repo.root(), &oids.iter().map(String::as_str).collect::<Vec<_>>())?;
        let texts: HashMap<String, Option<String>> = oids.into_iter().zip(texts).collect();
        for entry in absent {
            let rule = matches!(entry.item, crate::ItemRef::Rule(_));
            let mut known = [entry.item.name(), &tags(ids.get(&entry.item).and_then(Option::as_ref))].join(" ");
            let mut matches = Matches::default();
            match entry.files {
                AbsentFiles::Disk(root) => self.item(&known, &root, rule, &mut matches),
                AbsentFiles::Head(files) => {
                    let text = |oid: &String| texts.get(oid).and_then(Option::as_deref);
                    let main = files.first().and_then(|(_, oid)| text(oid));
                    if let Some(description) = main.and_then(|t| crate::skill::frontmatter_field(t, "description")) {
                        known = format!("{known} {description}");
                    }
                    let by_path: HashMap<_, _> = files.iter().map(|(file, oid)| (file.path.clone(), oid)).collect();
                    let tree = files.iter().map(|(file, _)| file.clone()).collect();
                    let read = |path: &str| by_path.get(path).and_then(|oid| text(oid)).map(String::from);
                    self.scan(&known, tree, rule, read, &mut matches);
                }
            }
            self.found(entry.item.to_string(), matches);
        }
        Ok(())
    }

    /// Adds the matches in the files of the item at `root`; `known` is what
    /// the Library already matches it by.
    #[cfg(unix)]
    fn item(&mut self, known: &str, root: &Path, rule: bool, matches: &mut Matches) {
        let Ok(files) = crate::content::Files::open(root, rule) else { return };
        let Ok(tree) = files.tree() else { return };
        self.scan(known, tree, rule, |path| files.text(path).ok().flatten(), matches);
    }

    #[cfg(unix)]
    fn scan(
        &mut self,
        known: &str,
        mut tree: Vec<crate::content::FileEntry>,
        rule: bool,
        read: impl Fn(&str) -> Option<String>,
        matches: &mut Matches,
    ) {
        let known = plain(known);
        let mut words: Vec<_> = self.words.iter().filter(|word| !known.contains(&plain(word))).cloned().collect();
        if words.is_empty() {
            words = self.words.clone();
        }
        tree.retain(|file| file.kind == "file");
        tree.sort_by_key(|file| file.path != "SKILL.md");
        for file in tree {
            let path = file.path.to_lowercase();
            // Every skill has a SKILL.md, and a Rule's file is its name.
            if !rule && file.path != "SKILL.md" && words.iter().all(|word| path.contains(word.as_str())) {
                matches.add(&file.path, None, "", || file.path.clone());
            }
            if file.size > MAX_FILE_BYTES {
                continue;
            }
            if file.size > self.budget {
                self.results.truncated = true;
                continue;
            }
            self.budget -= file.size;
            if let Some(text) = read(&file.path) {
                lines(&text, &words, &file.path, matches);
            }
        }
    }

    #[cfg(not(unix))]
    fn item(&mut self, _known: &str, _root: &Path, _rule: bool, _matches: &mut Matches) {
        self.results.truncated = true;
    }
}

/// Whether an item's name, description and tags, given as `known`, have
/// every word of `query`: a match without looking into its files.
pub fn matches_known(query: &str, known: &str) -> bool {
    let known = plain(known);
    let query = plain(query);
    let mut words = query.split_whitespace().peekable();
    words.peek().is_some() && words.all(|word| known.contains(word))
}

/// `text` as the Library compares names: `code-review` is `code review`.
fn plain(text: &str) -> String {
    text.to_lowercase().replace(['-', '_'], " ")
}

/// Adds the lines of a file that has every one of `words`: those with all of
/// them, or, if they are spread over the file, those with any.
fn lines(text: &str, words: &[String], path: &str, matches: &mut Matches) {
    let lower: Vec<String> = text.lines().map(str::to_lowercase).collect();
    if !words.iter().all(|word| lower.iter().any(|line| line.contains(word.as_str()))) {
        return;
    }
    let all = |line: &String| words.iter().all(|word| line.contains(word.as_str()));
    let any = |line: &String| words.iter().any(|word| line.contains(word.as_str()));
    let together = lower.iter().any(all);
    for (i, (line, lower)) in text.lines().zip(&lower).enumerate() {
        if if together { all(lower) } else { any(lower) } {
            matches.add(path, Some(i + 1), line, || shorten(line, lower, words));
        }
    }
}

/// At most [`LINE_CHARS`] of `line`, around its first match.
pub(crate) fn shorten(line: &str, lower: &str, words: &[String]) -> String {
    let indent = line.len() - line.trim_start().len();
    let trimmed = line.trim();
    let length = trimmed.chars().count();
    if length <= LINE_CHARS {
        return trimmed.into();
    }
    // Lowercasing can change a line's length by a few characters; near enough.
    let first = words.iter().filter_map(|word| lower.find(word.as_str())).min().unwrap_or(0);
    let at = lower[..first].chars().count().saturating_sub(line[..indent].chars().count());
    let start = at.saturating_sub(LINE_CHARS / 4).min(length - LINE_CHARS);
    let shown: String = trimmed.chars().skip(start).take(LINE_CHARS).collect();
    let (before, after) = (if start > 0 { "…" } else { "" }, if start + LINE_CHARS < length { "…" } else { "" });
    format!("{before}{}{after}", shown.trim())
}
