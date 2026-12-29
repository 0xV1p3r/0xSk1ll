//! `sk1ll history`, through the binary.
mod common;

use common::*;
use sk1ll_testkit::{Skill, read, write};

#[test]
fn a_deleted_skill_is_listed_shown_compared_and_restored() {
    let machine = with_pdf();
    let repo = &machine.repo;
    repo.skill(Skill::new("pdf").id("pdf-id").body("One."));
    let first = repo.commit_all("commit pdf from laptop");
    repo.git(&["mv", "personal/pdf", "personal/docs"]);
    repo.skill(Skill::new("docs").id("pdf-id").body("Two\u{1b}[31m."));
    let second = repo.commit_all("rename\u{1b}[31m it");

    let out = run(&machine, &["history", "docs"]).unwrap();
    assert!(out.starts_with("skill:docs (Item ID pdf-id)\n"), "{out}");
    assert!(out.contains("renamed from pdf, as skill:docs\n  rename\\u{1b}[31m it\n"), "{out}");
    assert!(out.contains("added, as skill:pdf\n  commit pdf from laptop\n"), "{out}");
    assert!(out.contains(", on laptop (from the message)") && !out.contains("\u{1b}"), "{out}");
    let out = run(&machine, &["history", "docs", "-n", "1"]).unwrap();
    assert!(out.contains("1 older commit is not listed"), "{out}");
    let json: sk1ll_core::history::ItemHistory =
        serde_json::from_str(&run(&machine, &["history", "docs", "--json", "-n", "0"]).unwrap()).unwrap();
    assert_eq!(json.revisions.len(), 2);
    let out = run(&machine, &["history", "diff", "docs", &first, &second]).unwrap();
    assert!(out.starts_with("skill:pdf -> skill:docs\n") && out.contains("\n-One."), "{out}");
    assert!(out.contains("+Two\\u{1b}[31m.") && !out.contains('\u{1b}'), "{out}");

    std::fs::remove_dir_all(repo.root().join("personal/docs")).unwrap();
    repo.commit_all("clean up");
    let out = run(&machine, &["history", "--deleted"]).unwrap();
    let command = format!("sk1ll history restore pdf-id {}", &second[..10]);
    assert!(out.starts_with("skill:docs ") && out.contains(&command), "{out}");

    let commit = &first[..8];
    let out = run(&machine, &["history", "restore", "pdf-id", commit, "--dry-run"]).unwrap();
    assert!(
        out.contains("skill:docs from") && out.contains("where it was skill:pdf") && out.contains("+ SKILL.md"),
        "{out}"
    );
    assert!(!repo.root().join("personal/docs").exists());
    let error = run(&machine, &["history", "restore", "pdf-id", commit]).unwrap_err();
    assert!(error.contains("`--yes`"), "{error}");
    let args = ["history", "restore", "pdf-id", commit, "--as", "papers", "--yes"];
    let out = run(&machine, &args).unwrap();
    assert!(out.contains("restored skill:papers from") && out.contains("sk1ll diff skill:papers"), "{out}");
    let file = repo.root().join("personal/papers/SKILL.md");
    assert!(read(&file).contains("name: papers") && read(&file).contains("One."));

    write(&file, "my edit");
    let args = ["history", "restore", "papers", commit, "--yes"];
    let error = run(&machine, &args).unwrap_err();
    assert!(error.contains("--replace-draft"), "{error}");
    assert_eq!(read(&file), "my edit");
    let out = run(&machine, &[&args[..], &["--replace-draft"]].concat()).unwrap();
    assert!(out.contains("replaced content is in recovery as "), "{out}");
    assert!(read(&file).contains("One."));
    assert!(run(&machine, &["history"]).is_err() && run(&machine, &["history", "nope"]).is_err());
}
