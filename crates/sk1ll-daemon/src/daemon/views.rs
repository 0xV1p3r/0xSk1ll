use super::*;

use sk1ll_core::ItemRef;
use sk1ll_core::recovery;
use sk1ll_core::sync::{self, Action, ActionKind, Item};

use crate::local_api::{ConflictKind, ConflictTarget, ConflictView, PlacementView};

/// The items a conflict action is about.
pub(super) fn conflict_items(a: &Action) -> Vec<ItemRef> {
    match &a.item {
        Item::Skill { name, .. } => vec![ItemRef::Skill(name.clone())],
        Item::Rule { file, .. } => vec![ItemRef::Rule(file.strip_suffix(".md").unwrap_or(file).to_string())],
        Item::Instructions { rules, .. } if !rules.is_empty() => {
            rules.iter().map(|f| ItemRef::Rule(f.clone())).collect()
        }
        Item::Instructions { .. } => vec![ItemRef::Other(a.dest.display().to_string())],
    }
}

/// A recovery entry, as the local API lists it.
pub(super) fn recovered_view(entry: recovery::Entry) -> ConflictView {
    ConflictView {
        kind: Some("displaced".into()),
        id: Some(entry.id),
        item: Some(entry.item.clone()),
        name: entry.dest.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        items: vec![entry.item],
        harness: entry.harness,
        conflict_kind: None,
        dest: entry.dest,
        path: Some(entry.path),
        displaced_at: Some(entry.displaced_at),
        detected_at: None,
        reason: None,
        adoptable: entry.target.is_some(),
        overwritable: None,
        changed: entry.changed,
        overwritten: entry.overwritten,
        source: Some(entry.source),
        state: Some(entry.state),
    }
}

pub(super) fn placement_view(a: &Action) -> PlacementView {
    let (item, name) = match &a.item {
        Item::Skill { name, .. } => ("skill", name.clone()),
        Item::Rule { file, .. } => ("rule", file.clone()),
        Item::Instructions { rules, .. } => ("instructions", rules.join(", ")),
    };
    let kind = match a.kind {
        ActionKind::Create => "create",
        ActionKind::Update => "update",
        ActionKind::Remove => "remove",
        ActionKind::Conflict => "conflict",
    };
    PlacementView {
        harness: a.harness.clone(),
        kind: kind.into(),
        item: item.into(),
        name,
        dest: a.dest.clone(),
        reason: a.reason.clone(),
    }
}

pub(super) fn conflict_view(a: &Action) -> ConflictView {
    let (kind, name) = conflict_identity(&a.item);
    ConflictView {
        kind: None,
        id: None,
        item: None,
        path: None,
        displaced_at: None,
        detected_at: modified_at(&a.dest),
        harness: a.harness.clone(),
        conflict_kind: Some(kind),
        name: name.into(),
        items: conflict_items(a),
        dest: a.dest.clone(),
        reason: a.reason.clone(),
        adoptable: kind != ConflictKind::Instructions,
        overwritable: None,
        changed: false,
        overwritten: false,
        source: None,
        state: None,
    }
}

/// Newest mtime of `path` and everything under it (directories too, so a
/// deleted file counts), without following symlinks or looking at what a
/// skill's hash leaves out. Bounded, so a huge tree can't stall `/conflicts`.
pub(super) fn modified_at(path: &Path) -> Option<u64> {
    let seconds =
        |m: &std::fs::Metadata| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
    let meta = std::fs::symlink_metadata(path).ok()?;
    let (mut newest, mut stack, mut budget) = (seconds(&meta), Vec::new(), 10_000usize);
    if meta.is_dir() {
        stack.push((path.to_path_buf(), 1));
    }
    while let Some((dir, depth)) = stack.pop() {
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            budget = budget.checked_sub(1)?;
            if sync::excluded_from_personal_skill(depth, &entry.file_name()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            newest = newest.max(seconds(&meta));
            if meta.is_dir() {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    newest
}

pub(super) fn matches_target(a: &Action, t: &ConflictTarget) -> bool {
    a.harness == t.harness && conflict_identity(&a.item) == (t.kind, t.name.as_str())
}

/// Whether a forced plan replaces what `conflict` is about, as an overwrite
/// would: some of it is no content of sk1ll's, and stays a conflict.
pub(super) fn overwritable(forced: &[Action], conflict: &Action) -> bool {
    forced.iter().any(|a| {
        a.kind != ActionKind::Conflict
            && a.harness == conflict.harness
            && conflict_identity(&a.item) == conflict_identity(&conflict.item)
    })
}

fn conflict_identity(item: &Item) -> (ConflictKind, &str) {
    match item {
        Item::Skill { name, .. } => (ConflictKind::Skill, name),
        Item::Rule { file, .. } => (ConflictKind::Rule, file.strip_suffix(".md").unwrap_or(file)),
        Item::Instructions { .. } => (ConflictKind::Instructions, BLOCK_NAME),
    }
}
