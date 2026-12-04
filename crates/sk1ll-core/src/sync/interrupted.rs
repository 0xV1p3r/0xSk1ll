//! Recovery of what an interrupted sync left in a managed directory (a
//! skills or rules directory): its pending changes settled, its stages
//! removed, and old content set aside by older versions rescued.

use super::*;
use swap::remove_entry;

/// Names older versions staged and set aside skills under, next to the
/// skills themselves; recovered like the contents of [`TMP_DIR`].
const LEGACY_STAGE_PREFIX: &str = ".sk1ll-stage-";
const LEGACY_OLD_PREFIX: &str = ".sk1ll-old-";

pub(crate) fn read_dir_names(dir: &Path) -> Result<Vec<String>> {
    use std::io::ErrorKind;
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut names = Vec::new();
            for entry in entries {
                names.push(entry.at(dir)?.file_name().to_string_lossy().into_owned());
            }
            Ok(names)
        }
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(Vec::new()),
        Err(e) => Err(e).at(dir),
    }
}

#[derive(Clone, Copy)]
pub(super) enum DirectoryKind {
    Skills,
    Rules,
}

/// [`recover_dir`] under the directory's lock, for a directory sync has
/// worked in: one without its state directory has nothing of sk1ll's to
/// recover, and gets none.
pub(super) fn recover_managed(harness: &str, dir: &Path, directory: DirectoryKind) -> Result<Vec<String>> {
    if !dir.join(INDEX_DIR).is_dir() {
        return Ok(Vec::new());
    }
    let lock = DirLock::acquire(dir)?;
    let rescued = recover_dir(&lock, harness, directory)?;
    recovery::reindex(dir)?;
    Ok(rescued)
}

/// Settle the changes an interrupted sync began, discard staged
/// replacements and preserve any content left aside. The index records the
/// fingerprint of the last placement at its original name.
pub(super) fn recover_dir(lock: &DirLock, harness: &str, directory: DirectoryKind) -> Result<Vec<String>> {
    settle_pending(lock, directory)?;
    retire_anchors(lock)?;
    prune_indexes(lock, std::time::SystemTime::now())?;
    let dir = lock.dir;
    let scratch = Scratch::open(dir)?;
    for name in read_dir_names(scratch.path())? {
        if name.starts_with("stage-") || name.starts_with(".index.json.sk1ll-tmp") {
            remove_entry(&scratch.path().join(name))?;
        }
    }
    let tmp = dir.join(TMP_DIR);
    let mut leftovers = Vec::new();
    for name in read_dir_names(dir)? {
        if let Some(entry) =
            name.strip_prefix(LEGACY_OLD_PREFIX).or_else(|| name.strip_prefix(LEGACY_STAGE_PREFIX)).or_else(|| {
                name.strip_prefix('.').and_then(|name| {
                    if matches!(directory, DirectoryKind::Rules) {
                        name.strip_suffix(".sk1ll-old").or_else(|| name.strip_suffix(".sk1ll-tmp"))
                    } else {
                        None
                    }
                })
            })
            && name != TMP_DIR
        {
            leftovers.push((dir.join(&name), entry.to_string()));
        }
    }
    let legacy = match tmp.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {
            let real = dir.canonicalize().at(dir)?.join(TMP_DIR);
            Some(Scratch::pin(&real)?)
        }
        Ok(_) => return Err(Error::Invalid(format!("{} is not a plain recovery directory", tmp.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).at(&tmp),
    };
    if let (DirectoryKind::Skills, Some(legacy)) = (directory, &legacy) {
        for name in read_dir_names(legacy.path())? {
            if let Some(entry) = name.strip_prefix("old-").or_else(|| name.strip_prefix("stage-")) {
                leftovers.push((legacy.path().join(&name), entry.to_string()));
            }
        }
    }
    let kind = match directory {
        DirectoryKind::Skills => Kind::Skill,
        DirectoryKind::Rules => Kind::Rule,
    };
    leftovers.into_iter().map(|(aside, name)| recovery::rescue(kind, harness, &dir.join(name), &aside, dir)).collect()
}

/// Records the outcome of each interrupted sync before cleaning its scratch.
fn settle_pending(lock: &DirLock, directory: DirectoryKind) -> Result<()> {
    let before = load_index(lock.dir)?;
    if before.pending.is_empty() {
        return Ok(());
    }
    recovery::reindex(lock.dir)?;
    let after = before.clone().settle(lock.dir)?;
    for (name, intent) in &before.pending {
        if let Some(id) = intent.recovery() {
            let dest = lock.dir.join(name);
            recovery::settle(id, &dest, intent.keeps_backup(after.entries.contains_key(name), &dest))?;
        }
    }
    let dest = lock.dir.join(INDEX_PATH);
    // The live destination and recovery directory must be durable first.
    crate::config_file::sync_dir(&lock.dir.join("index-publication"))?;
    lock.save(&before, &after, &dest)?;
    // Each change's placement record follows its settled outcome.
    let kind = match directory {
        DirectoryKind::Skills => Kind::Skill,
        DirectoryKind::Rules => Kind::Rule,
    };
    for name in before.pending.keys() {
        let made = after.entries.get(name) != before.entries.get(name);
        placed::settle_placement(kind, &lock.dir.join(name), made)?;
    }
    Ok(())
}
