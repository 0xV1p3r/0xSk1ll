//! An item's history by Item ID, and restoring a revision of it into the
//! Draft, on real repos.

mod common;

use std::fs;
use std::path::Path;

use common::{Scratch, commit_all, git, head, head_ref, read, snapshot, write};
use sk1ll_core::content::ContentType;
use sk1ll_core::draft::ItemRef;
use sk1ll_core::failpoints::{self, Point};
use sk1ll_core::history::*;
use sk1ll_core::{EngineLock, Error, Import, Repo, Result, recovery};

fn skill(root: &Path, dir: &str, name: &str, id: Option<&str>, body: &str) {
    write(&root.join(dir).join("SKILL.md"), &format!("---\nname: {name}\n---\n{body}\n"));
    if let Some(id) = id {
        write(&root.join(dir).join(".sk1ll-id"), &format!("{id}\n"));
    }
}

fn history(repo: &Repo, item: &str) -> ItemHistory {
    item_history(repo, item, None, PAGE).unwrap()
}

/// `change name` of each revision, newest first; `*` marks a merge, `~` one
/// matched by path.
fn lines(history: &ItemHistory) -> Vec<String> {
    let line = |r: &Revision| {
        let merge = if r.merge { "*" } else { "" };
        let path = if r.matched_by == MatchedBy::Path { "~" } else { "" };
        let from = r.previous.as_ref().map(|p| format!(" from {}", p.name())).unwrap_or_default();
        format!("{path}{merge}{:?} {}{from}: {}", r.change, r.item.name(), r.subject)
    };
    history.revisions.iter().map(line).collect()
}

fn request(item: &str, commit: &str) -> RestoreRevision {
    RestoreRevision { item: item.into(), commit: commit.into(), name: None }
}

fn preview(repo: &Repo, request: &RestoreRevision) -> RestorePreview {
    let before = snapshot(repo.root());
    let preview = preview_restore(repo, request).unwrap();
    assert_eq!(snapshot(repo.root()), before, "a preview changes nothing");
    preview
}

fn apply(repo: &Repo, request: &RestoreRevision, replace: bool) -> Result<RestoredRevision> {
    let preview = preview(repo, request);
    apply_seen(repo, request, &preview, replace)
}

fn apply_seen(repo: &Repo, r: &RestoreRevision, seen: &RestorePreview, replace: bool) -> Result<RestoredRevision> {
    let _op = recovery::Operation::begin(recovery::Reason::ItemRestore);
    let at = (head(repo.root()), head_ref(repo.root()));
    let done = restore_revision(repo, &EngineLock::acquire(repo.root())?, r, &seen.fingerprint, replace);
    assert_eq!((head(repo.root()), head_ref(repo.root())), at, "a restore never moves HEAD");
    done
}

fn kinds(preview: &RestorePreview) -> Vec<BlockerKind> {
    preview.blockers.iter().map(|b| b.kind).collect()
}

#[test]
fn a_history_follows_renames_and_a_name_used_again_is_another_item() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    commit_all(root, "add");
    write(&root.join("personal/other"), "x");
    commit_all(root, "unrelated");
    git(root, &["mv", "personal/pdf", "personal/docs"]);
    skill(root, "personal/docs", "docs", Some("A"), "one");
    commit_all(root, "rename");
    write(&root.join("personal/docs/ref.md"), "ref\n");
    // Another item takes the old name.
    skill(root, "personal/pdf", "pdf", Some("B"), "other");
    commit_all(root, "edit, and a new pdf");
    git(root, &["mv", "personal/docs", "personal/papers"]);
    commit_all(root, "rename again");
    write(&root.join("instructions/git.md"), "---\nid: R\n---\none\n");
    commit_all(root, "rule");
    git(root, &["mv", "instructions/git.md", "instructions/commits.md"]);
    commit_all(root, "rename rule");

    let papers = history(&repo, "papers");
    assert_eq!(
        lines(&papers),
        [
            "Renamed papers from docs: rename again",
            "Modified docs: edit, and a new pdf",
            "Renamed docs from pdf: rename",
            "Added pdf: add",
        ]
    );
    assert_eq!((papers.id.clone().unwrap().to_string(), papers.exists, papers.total), ("A".into(), true, 4));
    assert_eq!(history(&repo, "A"), papers);
    assert_eq!(history(&repo, "skill:papers"), papers);
    assert_eq!(lines(&history(&repo, "pdf")), ["Added pdf: edit, and a new pdf"]);
    assert_eq!(lines(&history(&repo, "rule:commits")), ["Renamed commits from git: rename rule", "Added git: rule"]);
    assert_eq!(papers.revisions[0].author, "Test");
    assert!(papers.revisions.iter().all(|r| r.machine.is_none()));

    // Paged, each page after a commit the client saw.
    let first = item_history(&repo, "A", None, 3).unwrap();
    assert_eq!((first.revisions.as_slice(), first.total), (&papers.revisions[..3], 4));
    let second = item_history(&repo, "A", first.next.as_deref(), 3).unwrap();
    assert_eq!((second.revisions.as_slice(), second.next), (&papers.revisions[3..], None));
    assert!(matches!(item_history(&repo, "A", Some("gone"), 3), Err(Error::Changed(_))));
    assert!(item_history(&repo, "nothing", None, 3).is_err());

    // A diff across the rename is about the files, not their paths.
    let compared = compare(&repo, "A", &papers.revisions[3].commit, Some(&papers.revisions[0].commit)).unwrap();
    assert_eq!((compared.before.unwrap().name(), compared.after.unwrap().name()), ("pdf", "papers"));
    assert!(compared.diff.contains("-name: pdf\n+name: docs\n"), "{}", compared.diff);
    assert!(compared.diff.contains("+ref\n") && !compared.diff.contains(".sk1ll-id"), "{}", compared.diff);
}

#[test]
fn a_merge_is_a_revision_only_where_it_says_something_new() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    skill(root, "personal/web", "web", Some("W"), "one");
    write(&root.join("personal/pdf/a"), "a\n");
    write(&root.join("personal/pdf/b"), "b\n");
    commit_all(root, "add");
    git(root, &["checkout", "-q", "-b", "side"]);
    git(root, &["mv", "personal/pdf", "personal/docs"]);
    commit_all(root, "side renames");
    git(root, &["rm", "-qr", "personal/web"]);
    git(root, &["commit", "-qm", "side deletes web"]);
    git(root, &["checkout", "-q", "main"]);
    write(&root.join("personal/pdf/b"), "b2\n");
    commit_all(root, "main edits");
    git(root, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);

    let docs = history(&repo, "docs");
    let mut got = lines(&docs);
    assert_eq!(got[0], "*Renamed docs from pdf: merge");
    got[1..3].sort();
    assert_eq!(got[1..], ["Modified pdf: main edits", "Renamed docs from pdf: side renames", "Added pdf: add"]);
    // Taking the other side's deletion is no revision of its own.
    assert_eq!(lines(&history(&repo, "W")), ["Deleted web: side deletes web", "Added web: add"]);
    let deleted = deleted_items(&repo).unwrap();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].deleted.as_ref().unwrap().subject, "side deletes web");
    assert_eq!(deleted[0].last_commit, git(root, &["rev-parse", "side~1"]));

    // A merge that drops an item no commit deleted did so itself.
    git(root, &["checkout", "-q", "-b", "extra"]);
    skill(root, "personal/extra", "extra", Some("E"), "one");
    commit_all(root, "add extra");
    git(root, &["checkout", "-q", "main"]);
    git(root, &["merge", "-q", "--no-ff", "--no-commit", "extra"]);
    git(root, &["rm", "-qrf", "personal/extra"]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "merge without extra"]);
    assert_eq!(lines(&history(&repo, "E")), ["*Deleted extra: merge without extra", "Added extra: add extra"]);
}

#[test]
fn commits_older_than_the_item_id_are_followed_by_path_while_that_is_unambiguous() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", None, "gone");
    commit_all(root, "an earlier pdf");
    git(root, &["rm", "-qr", "personal/pdf"]);
    git(root, &["commit", "-qm", "delete it"]);
    skill(root, "personal/pdf", "pdf", None, "one");
    skill(root, "personal/web", "web", None, "one");
    write(&root.join("instructions/git.md"), "one\n");
    commit_all(root, "add");
    skill(root, "personal/pdf", "pdf", None, "two");
    commit_all(root, "edit");
    let old = head(root);

    // Only the working tree has the IDs yet.
    repo.assign_missing_ids().unwrap();
    assert_eq!(lines(&history(&repo, "pdf")), ["~Modified pdf: edit", "~Added pdf: add"]);
    assert_eq!(deleted_items(&repo).unwrap(), []);
    commit_all(root, "ids");
    assert_eq!(lines(&history(&repo, "pdf")), ["Modified pdf: ids", "~Modified pdf: edit", "~Added pdf: add"]);
    assert_eq!(lines(&history(&repo, "rule:git")), ["Modified git: ids", "~Added git: add"]);

    // Restoring from before the ID keeps today's.
    let id = history(&repo, "pdf").id.unwrap().to_string();
    let first = history(&repo, "pdf").revisions[2].commit.clone();
    apply(&repo, &request("pdf", &first), false).unwrap();
    assert_eq!(read(&root.join("personal/pdf/SKILL.md")), "---\nname: pdf\n---\none\n");
    assert_eq!(read(&root.join("personal/pdf/.sk1ll-id")), format!("{id}\n"));
    git(root, &["checkout", "-q", "--", "."]);

    // Two branches gave the same item two IDs: neither may claim the past.
    git(root, &["checkout", "-q", "-B", "side", &old]);
    skill(root, "personal/pdf", "pdf", Some("OTHER"), "two");
    commit_all(root, "another id");
    git(root, &["checkout", "-q", "main"]);
    git(root, &["merge", "-q", "-X", "ours", "-m", "merge", "side"]);
    let pdf = history(&repo, &id);
    assert!(pdf.ambiguous);
    assert_eq!(lines(&pdf).last().unwrap(), "Modified pdf: ids");
}

#[test]
fn a_copy_that_kept_the_id_is_not_the_item_and_a_fork_is() {
    let s = Scratch::new();
    let mut repo = s.committed();
    let root = repo.root().to_path_buf();
    let origin = s.join("origin");
    write(&origin.join("skills/pdf/SKILL.md"), "---\nname: pdf\n---\nupstream\n");
    git(&origin, &["init", "-q", "-b", "main"]);
    commit_all(&origin, "seed");
    let import =
        Import { source: origin.display().to_string(), path: "skills/pdf".into(), git_ref: "main".into(), id: None };
    repo.add_import("pdf", import).unwrap();
    commit_all(&root, "import");
    repo.fork("pdf").unwrap();
    commit_all(&root, "fork");
    let pdf = history(&repo, "pdf");
    assert_eq!(lines(&pdf), ["Modified pdf: fork", "Added pdf: import"]);
    assert_eq!((pdf.revisions[0].kind, pdf.revisions[1].kind), (ContentType::Personal, ContentType::Import));

    // Back to what the Import had: its files, in what is a personal Skill now.
    skill(&root, "personal/pdf", "pdf", None, "mine");
    commit_all(&root, "edit");
    let restored = apply(&repo, &request("pdf", &pdf.revisions[1].commit), false).unwrap();
    assert_eq!(restored.id, pdf.id);
    assert!(read(&root.join("personal/pdf/SKILL.md")).contains("upstream"));
    assert_eq!(read(&root.join("personal/pdf/.sk1ll-id")).trim(), pdf.id.as_ref().unwrap().to_string());
    assert!(!root.join("imported/pdf").exists() && repo.manifest.import.is_empty());
    commit_all(&root, "restored");

    // Someone copies the directory, ID and all, then repairs the IDs.
    fs::create_dir(root.join("personal/pdf-copy")).unwrap();
    for file in ["SKILL.md", ".sk1ll-id"] {
        fs::copy(root.join("personal/pdf").join(file), root.join("personal/pdf-copy").join(file)).unwrap();
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "copy"]);
    let before = lines(&history(&repo, &pdf.id.as_ref().unwrap().to_string()));
    assert_eq!(before[0], "Modified pdf: restored");
    repo.repair_ids().unwrap();
    commit_all(&root, "repair");
    assert_eq!(lines(&history(&repo, "pdf")), before);
    assert_eq!(lines(&history(&repo, "pdf-copy")), ["Added pdf-copy: repair"]);
}

#[test]
fn a_deleted_item_comes_back_with_its_id_its_modes_and_its_links() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    write(&root.join("personal/pdf/bin/run"), "#!/bin/sh\n");
    common::chmod(&root.join("personal/pdf/bin/run"), 0o755);
    std::os::unix::fs::symlink("SKILL.md", root.join("personal/pdf/link")).unwrap();
    fs::write(root.join("personal/pdf/blob"), [0, 159, 146, 150]).unwrap();
    commit_all(root, "add");
    write(&root.join("instructions/git.md"), "---\nid: R\n---\none\n");
    commit_all(root, "rule");
    let had = snapshot(root);
    git(root, &["rm", "-qr", "personal/pdf"]);
    git(root, &["commit", "-qm", "delete pdf"]);
    // Deleted in the Draft alone.
    fs::remove_file(root.join("instructions/git.md")).unwrap();

    let deleted = deleted_items(&repo).unwrap();
    let names: Vec<_> = deleted.iter().map(|d| (d.item.to_string(), d.in_draft)).collect();
    assert_eq!(names, [("rule:git".into(), true), ("skill:pdf".into(), false)]);
    assert_eq!(deleted[1].deleted.as_ref().unwrap().subject, "delete pdf");
    assert_eq!(deleted[1].last_commit, had.head.split(' ').nth(1).unwrap());
    assert_eq!((deleted[0].deleted.as_ref(), deleted[0].last_commit.as_str()), (None, head(root).as_str()));

    let request = request("skill:pdf", &deleted[1].last_commit);
    let seen = preview(&repo, &request);
    assert!(seen.deleted && !seen.replaces_draft && seen.blockers.is_empty(), "{seen:?}");
    assert_eq!(seen.added, [".sk1ll-id", "SKILL.md", "bin/run", "blob", "link"]);
    assert!(seen.diff.contains("new file mode 100755") && seen.diff.contains("Binary files"), "{}", seen.diff);
    assert!(seen.diff.contains("new file mode 120000"), "{}", seen.diff);
    let done = apply_seen(&repo, &request, &seen, false).unwrap();
    assert_eq!((done.id.unwrap().to_string(), done.recovered.len()), ("A".into(), 0));
    write(&root.join("instructions/git.md"), "---\nid: R\n---\none\n");
    assert_eq!(snapshot(root).files, had.files);
    assert_eq!(recovery::entries(root).unwrap().len(), 0);
    assert_eq!(deleted_items(&repo).unwrap(), []);
    // A Draft change like any other: committing it goes on with the item.
    repo.commit(&[common::item("skill:pdf")], "back", None).unwrap();
    assert_eq!(lines(&history(&repo, "pdf")), ["Added pdf: back", "Deleted pdf: delete pdf", "Added pdf: add"]);

    // The deletion itself is no version to go back to.
    let gone = history(&repo, "pdf").revisions[1].commit.clone();
    assert!(preview_restore(&repo, &self::request("pdf", &gone)).is_err());
    assert!(compare(&repo, "pdf", &gone, None).unwrap().before.is_none());
}

#[test]
fn a_taken_name_needs_another_one() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    commit_all(root, "add");
    git(root, &["rm", "-qr", "personal/pdf"]);
    skill(root, "personal/pdf", "pdf", Some("B"), "other");
    commit_all(root, "another pdf");
    let mut request = request("A", "HEAD~1");
    assert!(preview_restore(&repo, &request).is_err(), "only a commit names a revision");
    request.commit = git(root, &["rev-parse", "HEAD~1"]);
    let seen = preview(&repo, &request);
    assert_eq!(kinds(&seen), [BlockerKind::NameTaken]);
    assert!(matches!(apply_seen(&repo, &request, &seen, true), Err(Error::Invalid(_))));
    for bad in ["../pdf", "a/b", ""] {
        assert!(preview_restore(&repo, &RestoreRevision { name: Some(bad.into()), ..request.clone() }).is_err());
    }
    request.name = Some("old-pdf".into());
    let done = apply(&repo, &request, false).unwrap();
    assert_eq!(done.item, ItemRef::Skill("old-pdf".into()));
    assert_eq!(read(&root.join("personal/old-pdf/SKILL.md")), "---\nname: old-pdf\n---\none\n");
    assert_eq!(read(&root.join("personal/pdf/SKILL.md")), "---\nname: pdf\n---\nother\n");
    // It exists now, so it keeps its name.
    request.name = Some("third".into());
    assert!(preview_restore(&repo, &request).is_err());
}

/// The item was renamed and edited in the Draft: refused, then replaced
/// with the edits in recovery, under today's name.
#[test]
fn draft_changes_are_replaced_only_when_asked_and_kept_in_recovery() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    write(&root.join("personal/pdf/old.md"), "old\n");
    commit_all(root, "add");
    let first = head(root);
    skill(root, "personal/pdf", "pdf", Some("A"), "two");
    fs::remove_file(root.join("personal/pdf/old.md")).unwrap();
    commit_all(root, "edit");
    repo.rename_item("skill", "pdf", "docs").unwrap();
    // A rename alone is no edit to lose.
    assert!(!preview(&repo, &request("docs", &first)).replaces_draft);
    write(&root.join("personal/docs/SKILL.md"), "my draft\n");
    write(&root.join("personal/docs/notes.md"), "my notes\n");
    write(&root.join("personal/web/SKILL.md"), "someone else\n");
    git(root, &["add", "personal/docs/notes.md"]);

    let request = request("docs", &first);
    let seen = preview(&repo, &request);
    assert!(seen.replaces_draft && seen.blockers.is_empty(), "{seen:?}");
    assert_eq!((seen.added.join(","), seen.removed.join(",")), ("old.md".into(), "notes.md".into()));
    assert_eq!(seen.changed, ["SKILL.md"]);
    let before = snapshot(root);
    assert!(matches!(apply_seen(&repo, &request, &seen, false), Err(Error::Changed(_))));
    assert_eq!(snapshot(root), before);

    // A save after the preview: look again.
    write(&root.join("personal/docs/notes.md"), "my notes, again\n");
    assert!(matches!(apply_seen(&repo, &request, &seen, true), Err(Error::Changed(_))));
    assert_eq!(read(&root.join("personal/docs/notes.md")), "my notes, again\n");

    git(root, &["add", "personal/docs/notes.md"]);
    let done = apply(&repo, &request, true).unwrap();
    assert_eq!(read(&root.join("personal/docs/SKILL.md")), "---\nname: docs\n---\none\n");
    assert_eq!(read(&root.join("personal/docs/old.md")), "old\n");
    assert!(!root.join("personal/docs/notes.md").exists());
    assert_eq!(read(&root.join("personal/web/SKILL.md")), "someone else\n");
    let mut kept: Vec<_> = done
        .recovered
        .iter()
        .map(|id| {
            let entry = recovery::entry(root, id).unwrap();
            assert_eq!(entry.state, recovery::State::Overwritten);
            read(&entry.path)
        })
        .collect();
    kept.sort();
    assert_eq!(kept, ["my draft\n", "my notes, again\n"]);
    assert_eq!(git(root, &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn what_is_in_the_way_is_said_before_anything_changes() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    write(&root.join("personal/pdf/data"), "file\n");
    commit_all(root, "add");
    let first = head(root);
    fs::remove_file(root.join("personal/pdf/data")).unwrap();
    write(&root.join("personal/pdf/data/x.log"), "log\n");
    write(&root.join("personal/pdf/data/y"), "y\n");
    write(&root.join(".gitignore"), "*.log\n");
    commit_all(root, "data is a directory");
    let request = request("pdf", &first);
    let seen = preview(&repo, &request);
    assert_eq!(kinds(&seen), [BlockerKind::InTheWay]);
    assert!(seen.blockers[0].message.contains("personal/pdf/data/x.log"), "{:?}", seen.blockers);
    fs::remove_file(root.join("personal/pdf/data/x.log")).unwrap();

    // Ignored now, and the user's own: neither the Draft nor the diff has it.
    fs::remove_file(root.join("personal/pdf/data/y")).unwrap();
    fs::remove_dir(root.join("personal/pdf/data")).unwrap();
    write(&root.join(".gitignore"), "*.log\ndata\n");
    write(&root.join("personal/pdf/data"), "my own\n");
    let seen = preview(&repo, &request);
    assert_eq!(kinds(&seen), [BlockerKind::InTheWay]);
    assert!(apply_seen(&repo, &request, &seen, true).is_err());
    assert_eq!(read(&root.join("personal/pdf/data")), "my own\n");
    fs::remove_file(root.join("personal/pdf/data")).unwrap();
    git(root, &["checkout", "-q", "--", "."]);
    let _ = fs::remove_file(root.join("personal/pdf/data/x.log"));

    // Staged one way, saved another: only one of them could be kept.
    write(&root.join("personal/pdf/SKILL.md"), "staged\n");
    git(root, &["add", "personal/pdf/SKILL.md"]);
    write(&root.join("personal/pdf/SKILL.md"), "saved\n");
    assert_eq!(kinds(&preview(&repo, &request)), [BlockerKind::Staged]);
    git(root, &["restore", "--staged", "--worktree", "personal/pdf/SKILL.md"]);

    write(&root.join(".git/sk1ll-pull.json"), "{}");
    assert!(kinds(&preview(&repo, &request)).contains(&BlockerKind::PullPending));
    let seen = preview(&repo, &request);
    assert!(matches!(apply_seen(&repo, &request, &seen, true), Err(Error::PullPending)));
    fs::remove_file(root.join(".git/sk1ll-pull.json")).unwrap();

    apply(&repo, &request, false).unwrap();
    assert_eq!(read(&root.join("personal/pdf/data")), "file\n");
    assert_eq!(kinds(&preview(&repo, &request)), [BlockerKind::Unchanged]);
}

#[test]
fn an_import_comes_back_whole_and_leaves_every_other_entry_alone() {
    let s = Scratch::new();
    let mut repo = s.committed();
    let root = repo.root().to_path_buf();
    let origin = s.join("origin");
    for name in ["pdf", "web"] {
        write(&origin.join(name).join("SKILL.md"), &format!("---\nname: {name}\n---\nv1\n"));
    }
    git(&origin, &["init", "-q", "-b", "main"]);
    commit_all(&origin, "v1");
    let import = |path: &str| Import {
        source: origin.display().to_string(),
        path: path.into(),
        git_ref: "main".into(),
        id: None,
    };
    repo.add_import("pdf", import("pdf")).unwrap();
    commit_all(&root, "import pdf");
    let (v1, id) = (head(&root), history(&repo, "pdf").id);
    write(&origin.join("pdf/SKILL.md"), "---\nname: pdf\n---\nv2\n");
    commit_all(&origin, "v2");
    repo.update(None, false).unwrap();
    commit_all(&root, "update pdf");
    // Its entry alone is a revision too.
    let toml = read(&root.join("sk1ll.toml"));
    write(&root.join("sk1ll.toml"), &toml.replace("ref = \"main\"", "ref = \"HEAD\""));
    commit_all(&root, "another ref");
    assert_eq!(
        lines(&history(&repo, "pdf")),
        ["Modified pdf: another ref", "Modified pdf: update pdf", "Added pdf: import pdf"]
    );
    let compared = compare(&repo, "pdf", &v1, None).unwrap();
    assert!(compared.diff.contains("-ref = \"main\"\n+ref = \"HEAD\"\n"), "{}", compared.diff);
    assert!(compared.diff.contains("-v1\n+v2\n") && compared.diff.contains("-hash = "), "{}", compared.diff);

    // Someone else's Draft changes in the two files they share.
    let mut repo = Repo::open(&root).unwrap();
    repo.add_import("web", import("web")).unwrap();
    let toml = read(&root.join("sk1ll.toml"));
    write(&root.join("sk1ll.toml"), &format!("# my comment\n{toml}"));
    let web = |repo: &Repo| (repo.manifest.import["web"].clone(), repo.lock.skills["web"].clone());
    let before = web(&Repo::open(&root).unwrap());

    let seen = preview(&repo, &request("pdf", &v1));
    assert!(seen.import_entry && !seen.replaces_draft && seen.blockers.is_empty(), "{seen:?}");
    let done = apply(&repo, &request("pdf", &v1), false).unwrap();
    assert_eq!((done.recovered.len(), done.id), (0, id.clone()));
    let repo = Repo::open(&root).unwrap();
    let states: Vec<_> = repo.import_status().unwrap().into_iter().map(|i| (i.name, i.state)).collect();
    assert_eq!(
        states,
        [("pdf".into(), sk1ll_core::ImportState::Clean), ("web".into(), sk1ll_core::ImportState::Clean)]
    );
    assert!(read(&root.join("imported/pdf/SKILL.md")).contains("v1"));
    assert_eq!((repo.manifest.import["pdf"].git_ref.as_str(), &repo.manifest.import["pdf"].id), ("main", &id));
    assert_eq!(web(&repo), before);
    assert!(read(&root.join("sk1ll.toml")).starts_with("# my comment\n"));
    // An entry only the Draft has is kept, with the file it was in.
    git(&root, &["checkout", "-q", "--", "."]);
    let toml = read(&root.join("sk1ll.toml"));
    write(&root.join("sk1ll.toml"), &toml.replace("ref = \"HEAD\"", "ref = \"mine\""));
    let repo = Repo::open(&root).unwrap();
    assert!(preview(&repo, &request("pdf", &v1)).replaces_draft);
    let done = apply(&repo, &request("pdf", &v1), true).unwrap();
    let kept: Vec<_> = done.recovered.iter().map(|id| recovery::entry(&root, id).unwrap()).collect();
    let toml = kept.iter().find(|entry| read(&entry.path).contains("ref = \"mine\"")).expect("kept");
    assert_eq!(toml.state, recovery::State::Overwritten);

    // Dropping the Draft, removing it, and bringing it back.
    git(&root, &["checkout", "-q", "--", "."]);
    let mut repo = Repo::open(&root).unwrap();
    repo.remove_import("pdf", true).unwrap();
    commit_all(&root, "remove pdf");
    let deleted = deleted_items(&repo).unwrap().remove(0);
    assert_eq!((deleted.kind, deleted.deleted.unwrap().subject), (ContentType::Import, "remove pdf".into()));
    apply(&repo, &request("pdf", &deleted.last_commit), false).unwrap();
    let repo = Repo::open(&root).unwrap();
    assert_eq!((&repo.manifest.import["pdf"].id, repo.lock.skills.contains_key("pdf")), (&id, true));
}

#[test]
fn an_unborn_or_damaged_history_is_no_error() {
    let s = Scratch::new();
    let repo = s.init();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    let pdf = history(&repo, "pdf");
    assert_eq!((pdf.revisions.len(), pdf.exists, pdf.draft), (0, true, true));
    assert_eq!(deleted_items(&repo).unwrap(), []);
    assert!(preview_restore(&repo, &request("pdf", "HEAD")).is_err());
    commit_all(root, "add");
    // A commit with metadata nothing can read, then a repair.
    write(&root.join("sk1ll.toml"), "not toml [");
    write(&root.join("personal/pdf/.sk1ll-id"), "\n\n");
    commit_all(root, "damage");
    write(&root.join("sk1ll.toml"), "");
    write(&root.join("personal/pdf/.sk1ll-id"), "A\n");
    commit_all(root, "repair");
    assert_eq!(lines(&history(&repo, "pdf")), ["Modified pdf: repair", "Modified pdf: damage", "Added pdf: add"]);
}

#[test]
fn a_file_too_large_to_show_is_named_and_still_restored() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    write(&root.join("personal/pdf/big"), &"x".repeat(1024 * 1024 + 1));
    commit_all(root, "add");
    let first = head(root);
    write(&root.join("personal/pdf/big"), "small\n");
    commit_all(root, "shrink");
    let seen = preview(&repo, &request("pdf", &first));
    assert_eq!((seen.too_large.as_slice(), seen.changed.as_slice()), (&["big".into()][..], &["big".into()][..]));
    assert!(seen.diff.len() < 1000);
    apply(&repo, &request("pdf", &first), false).unwrap();
    assert_eq!(fs::metadata(root.join("personal/pdf/big")).unwrap().len(), 1024 * 1024 + 1);
}

/// Interrupted at every failpoint, with an edit in the Draft: the next
/// reconcile finishes it (or it never began), the edit is where it was or
/// in recovery, and no file is ever half of either version.
#[test]
fn a_restore_interrupted_at_any_failpoint_is_finished_and_loses_nothing() {
    let setup = || {
        let s = Scratch::new();
        let repo = s.committed();
        let root = repo.root().to_path_buf();
        skill(&root, "personal/pdf", "pdf", Some("A"), "one");
        write(&root.join("personal/pdf/old/a"), "a\n");
        commit_all(&root, "add");
        let first = head(&root);
        skill(&root, "personal/pdf", "pdf", Some("A"), "two");
        fs::remove_dir_all(root.join("personal/pdf/old")).unwrap();
        write(&root.join("personal/pdf/new"), "new\n");
        commit_all(&root, "edit");
        write(&root.join("personal/pdf/SKILL.md"), "my draft\n");
        (s, repo, request("pdf", &first))
    };
    let run = |repo: &Repo, request: &RestoreRevision| {
        let seen = preview_restore(repo, request).unwrap();
        restore_revision(repo, &EngineLock::acquire(repo.root()).unwrap(), request, &seen.fingerprint, true)
    };
    let hits = {
        let (_s, repo, request) = setup();
        let record = failpoints::record();
        run(&repo, &request).unwrap();
        record.hits()
    };
    for point in [Point::ItemRestoreStage, Point::ItemRestoreFile, Point::ItemRestoreIndex, Point::ItemRestoreDone] {
        assert!(hits.iter().any(|hit| hit.point == point), "{point:?}");
    }
    for (n, hit) in hits.iter().enumerate() {
        let case = format!("hit {n} ({:?})", hit.point);
        let (_s, repo, request) = setup();
        let root = repo.root();
        let crash = {
            let _at = failpoints::crash_at(n);
            failpoints::catch(|| run(&repo, &request)).unwrap_err()
        };
        assert_eq!(crash.point, hit.point, "{case}");
        let begun = hits[..=n].iter().any(|h| h.point == Point::ItemRestoreFile);
        if root.join(".git/sk1ll-item-restore.json").exists() {
            assert!(repo.commit(&["skill:pdf".parse().unwrap()], "half of it", None).is_err(), "{case}");
        }
        let left = finish_restore(&repo, &EngineLock::acquire(root).unwrap()).unwrap();
        assert_eq!(left.as_ref().map(|done| &done.commit), begun.then_some(&request.commit), "{case}");
        assert_eq!(left.map(|done| done.left), begun.then(Vec::new), "{case}");
        let text = read(&root.join("personal/pdf/SKILL.md"));
        assert_eq!(text, if begun { "---\nname: pdf\n---\none\n" } else { "my draft\n" }, "{case}");
        assert_eq!(root.join("personal/pdf/old/a").exists(), begun, "{case}");
        assert_eq!(root.join("personal/pdf/new").exists(), !begun, "{case}");
        let kept = recovery::entries(root).unwrap().into_iter().any(|e| fs::read(&e.path).unwrap() == b"my draft\n");
        assert_eq!(kept, begun, "{case}");
        for name in ["sk1ll-item-restore.json", "sk1ll-item-stage"] {
            assert!(!root.join(".git").join(name).exists(), "{case}: {name}");
        }
        assert_eq!(finish_restore(&repo, &EngineLock::acquire(root).unwrap()).unwrap(), None, "{case}");
        if !begun {
            run(&repo, &request).unwrap();
        }
    }
}

/// A save that lands while the files are written stays, or is kept.
#[test]
fn a_save_during_the_restore_is_never_lost() {
    for (n, expected_error) in [(0, true), (1, false)] {
        let s = Scratch::new();
        let repo = s.committed();
        let root = repo.root().to_path_buf();
        skill(&root, "personal/pdf", "pdf", Some("A"), "one");
        write(&root.join("personal/pdf/a"), "one\n");
        commit_all(&root, "add");
        let request = request("pdf", &head(&root));
        skill(&root, "personal/pdf", "pdf", Some("A"), "two");
        write(&root.join("personal/pdf/a"), "two\n");
        commit_all(&root, "edit");
        let seen = preview(&repo, &request);
        let mut reached = 0;
        // Files go in path order: SKILL.md, then a.
        let saved = root.join(["personal/pdf/SKILL.md", "personal/pdf/a"][n]);
        let at = saved.clone();
        let done = failpoints::scoped(
            move |point, _| {
                if point == Point::ItemRestoreFile {
                    if reached == n {
                        fs::write(&at, "saved meanwhile\n").unwrap();
                    }
                    reached += 1;
                }
                failpoints::Action::Continue
            },
            || apply_seen(&repo, &request, &seen, false),
        );
        assert_eq!(read(&saved), "saved meanwhile\n");
        match done {
            Err(Error::Changed(_)) => {
                assert!(expected_error);
                assert_eq!(read(&root.join("personal/pdf/a")), "two\n", "nothing was restored");
            }
            Ok(done) => {
                assert!(!expected_error);
                assert_eq!(done.left, ["personal/pdf/a"]);
                assert!(read(&root.join("personal/pdf/SKILL.md")).ends_with("one\n"));
            }
            other => panic!("{other:?}"),
        }
        assert!(!root.join(".git/sk1ll-item-restore.json").exists());
    }
}

/// The index goes back to `HEAD`, except where recovery wouldn't have what
/// it holds: staged since the check, or beside a file left alone.
#[test]
fn what_is_staged_during_the_restore_stays_staged() {
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root().to_path_buf();
    skill(&root, "personal/pdf", "pdf", Some("A"), "one");
    for name in ["a", "b"] {
        write(&root.join("personal/pdf").join(name), "one\n");
    }
    commit_all(&root, "add");
    let request = request("pdf", &head(&root));
    skill(&root, "personal/pdf", "pdf", Some("A"), "two");
    write(&root.join("personal/pdf/a"), "staged before\n");
    write(&root.join("personal/pdf/b"), "two\n");
    commit_all(&root, "edit");
    write(&root.join("personal/pdf/a"), "staged, and saved over\n");
    git(&root, &["add", "-A"]);
    let seen = preview(&repo, &request);
    let (at, mut files) = (root.clone(), 0);
    let done = failpoints::scoped(
        move |point, _| {
            match point {
                // Files go in path order: SKILL.md, a, b.
                Point::ItemRestoreFile => {
                    files += 1;
                    if files == 2 {
                        fs::write(at.join("personal/pdf/a"), "saved meanwhile\n").unwrap();
                    }
                }
                Point::ItemRestoreIndex => {
                    let file = at.join("personal/pdf/b");
                    let restored = fs::read(&file).unwrap();
                    fs::write(&file, "staged meanwhile\n").unwrap();
                    git(&at, &["add", "personal/pdf/b"]);
                    fs::write(&file, restored).unwrap();
                }
                _ => {}
            }
            failpoints::Action::Continue
        },
        || apply_seen(&repo, &request, &seen, true),
    )
    .unwrap();
    assert_eq!(done.left, ["personal/pdf/a"]);
    assert_eq!(git(&root, &["show", ":personal/pdf/a"]).trim(), "staged, and saved over");
    assert_eq!(git(&root, &["show", ":personal/pdf/b"]).trim(), "staged meanwhile");
    assert_eq!(git(&root, &["diff", "--cached", "--name-only", "--", "personal/pdf/SKILL.md"]), "");
}

/// The skills repo in a subdirectory of its Git worktree.
#[test]
fn a_repo_in_a_subdirectory_works_the_same() {
    let s = Scratch::new();
    let top = s.join("dotfiles");
    fs::create_dir(&top).unwrap();
    git(&top, &["init", "-q", "-b", "main"]);
    let root = top.join("skills");
    write(&root.join("sk1ll.toml"), "");
    skill(&root, "personal/pdf", "pdf", Some("A"), "one");
    commit_all(&top, "add");
    fs::remove_dir_all(root.join("personal/pdf")).unwrap();
    commit_all(&top, "delete");
    let repo = Repo::open(&root).unwrap();
    let deleted = deleted_items(&repo).unwrap().remove(0);
    assert_eq!(lines(&history(&repo, "A")), ["Deleted pdf: delete", "Added pdf: add"]);
    apply(&repo, &request("A", &deleted.last_commit), false).unwrap();
    assert!(read(&root.join("personal/pdf/SKILL.md")).ends_with("one\n"));
}

#[test]
fn every_item_says_when_it_last_changed_and_where_that_comes_from() {
    use ChangedSource::{Commit, Draft};
    let s = Scratch::new();
    let repo = s.committed();
    let root = repo.root();
    let commit_at = |at: i64| {
        git(root, &["add", "-A"]);
        let mut commit = sk1ll_testkit::git::command(root);
        commit.env("GIT_COMMITTER_DATE", format!("@{at} +0000")).args(["commit", "--quiet", "-m", "x"]);
        assert!(commit.status().unwrap().success());
    };
    let changes = || -> Vec<(String, ChangedSource, Option<i64>)> {
        last_changes(&repo).unwrap().into_iter().map(|c| (c.item.to_string(), c.source, c.at)).collect()
    };
    let row = |item: &str, source, at| (item.to_string(), source, at);
    skill(root, "personal/pdf", "pdf", Some("A"), "one");
    skill(root, "personal/web", "web", None, "one");
    write(&root.join("instructions/style.md"), "---\nid: S\n---\nBrief.\n");
    commit_at(1_000_000);
    // A rename, and a commit of something else.
    git(root, &["mv", "personal/pdf", "personal/docs"]);
    commit_at(2_000_000);
    write(&root.join("README.md"), "x");
    commit_at(3_000_000);
    let committed = [
        row("rule:style", Commit, Some(1_000_000)),
        row("skill:docs", Commit, Some(2_000_000)),
        row("skill:web", Commit, Some(1_000_000)),
    ];
    let named = |mut rows: Vec<(String, ChangedSource, Option<i64>)>| {
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    };
    assert_eq!(named(changes()), committed);

    // An Item ID no commit has is a Draft change; so is any edit, and it is
    // as old as its newest file. A deletion has no time.
    let draft = root.join("personal/web/notes.md");
    write(&draft, "x");
    let file = fs::File::options().write(true).open(&draft).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000)).unwrap();
    fs::remove_file(root.join("instructions/style.md")).unwrap();
    assert_eq!(
        named(changes()),
        [
            row("rule:style", Draft, None),
            row("skill:docs", Commit, Some(2_000_000)),
            row("skill:web", Draft, Some(4_000_000)),
        ]
    );
}
