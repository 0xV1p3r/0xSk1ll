//! What skills of a source mention, before they are imported: read from the
//! fetched commit, without the network, and never followed by an import.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use super::Evidence;
use super::infer::{Found, Names, add, is_prose, spend};
use crate::content::blob_texts;
use crate::git::Git;
use crate::search::MAX_READ;
use crate::skill::frontmatter_field;
use crate::{Error, ItemRef, Result, source};

/// Skills looked into for what they mention in turn.
const MAX_FOLLOWED: usize = 200;

/// A skill others mention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Related {
    pub name: String,
    /// Its folder in the source, `""` for the root; `None`: not there.
    pub path: Option<String>,
    pub description: Option<String>,
    /// The names of the skills that mention it, sorted.
    pub mentioned_by: Vec<String>,
    pub evidence: Vec<Evidence>,
}

/// The skills of one commit of a fetched source.
struct Tree<'a> {
    cache: &'a Path,
    source: &'a str,
    /// Each skill's folder, with its files for the agent: path in it, object and size.
    skills: BTreeMap<String, Vec<(String, String, u64)>>,
    budget: u64,
}

impl<'a> Tree<'a> {
    fn read(cache: &'a Path, source: &'a str, commit: &str) -> Result<Self> {
        let out = Git::new(cache).literal().args(["ls-tree", "-r", "-l", "-z", commit]).run()?;
        let rows = out.split(|b| *b == 0).filter_map(|row| {
            // `<mode> blob <oid> <size>\t<path>`
            let (meta, path) = std::str::from_utf8(row).ok()?.split_once('\t')?;
            let fields: Vec<_> = meta.split_whitespace().collect();
            let ["100644" | "100755", _, oid, size] = fields[..] else { return None };
            Some((path, oid, size.parse::<u64>().ok()?))
        });
        let rows: Vec<_> = rows.collect();
        let mut skills: BTreeMap<String, Vec<_>> = rows
            .iter()
            .filter_map(|(path, ..)| match path.rsplit_once('/') {
                Some((dir, "SKILL.md")) => Some((dir.to_string(), Vec::new())),
                None if *path == "SKILL.md" => Some((String::new(), Vec::new())),
                _ => None,
            })
            .collect();
        for (path, oid, size) in rows.into_iter().filter(|(path, ..)| is_prose(path)) {
            // The innermost skill has it: one inside another is its own.
            let mut dir = path;
            while !dir.is_empty() {
                dir = dir.rsplit_once('/').map_or("", |(dir, _)| dir);
                if let Some(files) = skills.get_mut(dir) {
                    let inside = path[dir.len()..].trim_start_matches('/');
                    files.push((inside.to_string(), oid.to_string(), size));
                    break;
                }
            }
        }
        for files in skills.values_mut() {
            files.sort_by_key(|(path, ..)| path != "SKILL.md");
        }
        Ok(Self { cache, source, skills, budget: MAX_READ })
    }

    fn name(&self, dir: &str) -> String {
        source::default_name(self.source, dir)
    }

    fn texts(&mut self, dir: &str) -> Result<Vec<(String, String)>> {
        let files = self.skills.get(dir).map(Vec::as_slice).unwrap_or_default();
        let files: Vec<_> = files.iter().filter(|(.., size)| spend(&mut self.budget, *size)).collect();
        let texts = blob_texts(self.cache, &files.iter().map(|(_, oid, _)| oid.as_str()).collect::<Vec<_>>())?;
        Ok(files.into_iter().zip(texts).filter_map(|((path, ..), text)| Some((path.clone(), text?))).collect())
    }

    /// The folder of the skill called `name`, the one nearest to `from` if
    /// several are.
    fn find(&self, name: &str, from: &str) -> Option<String> {
        let shared = |dir: &str| dir.split('/').zip(from.split('/')).take_while(|(a, b)| a == b).count();
        let named = self.skills.keys().filter(|dir| self.name(dir) == name);
        named.min_by_key(|dir| (std::cmp::Reverse(shared(dir)), dir.matches('/').count(), *dir)).cloned()
    }
}

/// What the skills in the folders `paths` of `commit` mention, and what
/// those of the same source mention in turn. `installed`: the repo's items,
/// which aren't followed. The source must have been fetched.
pub fn related(
    root: &Path,
    source: &str,
    commit: &str,
    paths: &[String],
    installed: &[ItemRef],
) -> Result<Vec<Related>> {
    let source = source::parse_link(source)?.source;
    let cache = source::fetched(&source, root)?;
    let commit = source::verify_commit(&cache, &source, commit)?;
    let mut tree = Tree::read(&cache, &source, &commit)?;
    let mut names = Names::default();
    names.skills.extend(tree.skills.keys().map(|dir| tree.name(dir)));
    for item in installed {
        match item {
            ItemRef::Skill(name) => names.skills.insert(name.clone()),
            _ => names.rules.insert(item.name().into()),
        };
    }
    let mut queue = VecDeque::new();
    for path in paths {
        let dir = source::check_path(path)?;
        if !tree.skills.contains_key(&dir) {
            return Err(Error::Invalid(format!("no skill at `{dir}` in {source} at {commit}")));
        }
        queue.push_back(dir);
    }
    let chosen: BTreeSet<String> = queue.iter().cloned().collect();
    let mut seen = chosen.clone();
    let mut found: BTreeMap<String, Related> = BTreeMap::new();
    let mut followed = 0;
    while let Some(dir) = queue.pop_front().filter(|_| followed < MAX_FOLLOWED) {
        followed += 1;
        let by = tree.name(&dir);
        let mut mentions = Found::new();
        for (path, text) in tree.texts(&dir)? {
            add(&mut mentions, &ItemRef::Skill(by.clone()), &path, &text, &names);
        }
        for (target, evidence) in mentions {
            let ItemRef::Skill(name) = &target else { continue };
            let path = tree.find(name, &dir);
            if path.as_ref().is_some_and(|path| chosen.contains(path)) {
                continue;
            }
            let entry = found.entry(name.clone()).or_insert_with(|| Related {
                name: name.clone(),
                path: path.clone(),
                description: None,
                mentioned_by: Vec::new(),
                evidence,
            });
            entry.mentioned_by.push(by.clone());
            if let Some(path) = path
                && !installed.contains(&target)
                && seen.insert(path.clone())
            {
                queue.push_back(path);
            }
        }
    }
    let mut found: Vec<Related> = found.into_values().collect();
    for related in &mut found {
        related.mentioned_by.sort();
        related.mentioned_by.dedup();
        if let Some(path) = &related.path {
            let file = if path.is_empty() { "SKILL.md".into() } else { format!("{path}/SKILL.md") };
            related.description =
                source::show(&cache, &commit, &file).and_then(|text| frontmatter_field(&text, "description"));
        }
    }
    found.sort_by(|a, b| (a.path.is_none(), &a.name).cmp(&(b.path.is_none(), &b.name)));
    Ok(found)
}
