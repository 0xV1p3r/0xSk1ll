//! Where Adopt puts harness content in the repo, and whether the repo
//! version it replaces holds anything its history lacks.

use super::*;
use crate::instructions;

/// Whether the repo item at `path` (a skill directory or a rule file) is
/// exactly its committed version: each file what `HEAD` has there byte for
/// byte, with the mode checkout gives, every file `HEAD` has there present
/// (a Draft deletion is a change too), no directory without one and no
/// extended attribute. A backup of it then holds nothing the history lacks;
/// of anything else (a Draft edit, a private mode), it may be the only copy.
pub(super) fn committed_exactly(repo: &Repo, path: &Path) -> bool {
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
pub(super) fn placed_target(repo: &Repo, kind: Kind, src: &Path, leaf: &str) -> Result<AdoptTarget> {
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

/// The harness name recovery records for repo content that adopting replaced.
pub(super) const REPO_HOLDER: &str = "repo";

/// Refuses a repo destination whose directories below the repo root are
/// reached through a symlink: what it leads to isn't the repo's to replace.
pub(super) fn refuse_linked_parent(repo: &Repo, dest: &Path) -> Result<()> {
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
