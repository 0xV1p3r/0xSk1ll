//! Searching the content of the Library's items.

mod common;

use common::{Scratch, write};
use sk1ll_core::search::{SearchQuery, SearchResults, search};
use sk1ll_core::{Harness, LinkMode, Repo};
use std::{collections::BTreeMap, fs};

fn run(repo: &Repo, harnesses: &BTreeMap<String, Harness>, q: &str) -> SearchResults {
    search(repo, harnesses, &SearchQuery { q: q.into() }).unwrap()
}

/// Each match as `item path:line text`.
fn found(repo: &Repo, q: &str) -> Vec<String> {
    let results = run(repo, &BTreeMap::new(), q);
    assert!(!results.truncated);
    let mut lines = Vec::new();
    for item in results.items {
        for m in item.matches {
            lines.push(format!("{} {}:{} {}", item.item, m.path, m.line.unwrap_or(0), m.text));
        }
    }
    lines
}

#[test]
fn words_are_found_in_skills_imports_and_rules() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    let pdf = repo.personal_dir().join("pdf");
    write(&pdf.join("SKILL.md"), "---\nname: pdf\ndescription: Fill forms\n---\n  Use Ghostscript here.\nThen stop.\n");
    write(&pdf.join("references/fonts.md"), "embed fonts\nwith ghostscript\n");
    write(&repo.imported_dir().join("web/SKILL.md"), "---\nname: web\n---\nNo ghostscript.\n");
    write(&repo.root().join("instructions/style.md"), "---\nid: s\n---\nAvoid GHOSTSCRIPT.\n");
    write(&pdf.join(".sk1ll-id"), "ghostscript-id\n");
    fs::write(pdf.join("binary"), b"ghostscript\0").unwrap();
    fs::write(pdf.join("latin1.txt"), b"ghostscript \xff").unwrap();
    write(&pdf.join("large.txt"), &"ghostscript\n".repeat(100_000));

    assert_eq!(
        found(&repo, "ghostscript"),
        [
            "skill:pdf SKILL.md:5 Use Ghostscript here.",
            "skill:pdf references/fonts.md:2 with ghostscript",
            "skill:web SKILL.md:4 No ghostscript.",
            "rule:style style.md:4 Avoid GHOSTSCRIPT.",
        ]
    );
    // Words spread over a file, one the description already has, and a path.
    assert_eq!(
        found(&repo, "embed ghostscript"),
        ["skill:pdf references/fonts.md:1 embed fonts", "skill:pdf references/fonts.md:2 with ghostscript"]
    );
    assert_eq!(found(&repo, "forms embed"), ["skill:pdf references/fonts.md:1 embed fonts"]);
    assert_eq!(found(&repo, "references"), ["skill:pdf references/fonts.md:0 references/fonts.md"]);
    for nothing in ["ghostscript missing", "g", " "] {
        assert!(found(&repo, nothing).is_empty(), "{nothing}");
    }
    assert!(search(&repo, &BTreeMap::new(), &SearchQuery { q: "x".repeat(201) }).is_err());

    // Only a few lines are shown, and a long one is cut around its match.
    let long = format!("{} needle {}", "é".repeat(500), "z".repeat(500));
    write(&pdf.join("SKILL.md"), &format!("{long}\n{}", "needle\n".repeat(9)));
    let results = run(&repo, &BTreeMap::new(), "needle");
    assert_eq!((results.items[0].matches.len(), results.items[0].more), (3, 7));
    let text = &results.items[0].matches[0].text;
    assert!(text.contains("needle") && text.starts_with('…') && text.ends_with('…') && text.chars().count() < 170);
}

#[test]
fn unmanaged_copies_are_searched_once_and_name_their_harness() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    let harnesses: BTreeMap<String, Harness> = ["claude", "codex"]
        .into_iter()
        .map(|name| {
            let skills = Some(tmp.join(name).to_string_lossy().into_owned());
            (name.into(), Harness { skills, mode: LinkMode::Copy, ..Default::default() })
        })
        .collect();
    write(&tmp.join("claude/notes/SKILL.md"), "shared needle\n");
    write(&tmp.join("codex/notes/SKILL.md"), "shared needle\nneedle in codex only\n");
    let results = run(&repo, &harnesses, "needle");
    let lines: Vec<_> =
        results.items[0].matches.iter().map(|m| (m.harness.as_deref().unwrap(), m.line.unwrap())).collect();
    assert_eq!((results.items.len(), &*results.items[0].item), (1, "unmanaged:notes"));
    assert_eq!(lines, [("claude", 1), ("codex", 2)]);
}

#[cfg(unix)]
#[test]
fn nothing_outside_an_item_is_searched() {
    use std::os::unix::fs::symlink;
    let tmp = Scratch::new();
    let repo = tmp.init();
    write(&tmp.join("outside/SKILL.md"), "secret needle\n");
    let skill = repo.personal_dir().join("pdf");
    write(&skill.join("SKILL.md"), "plain\n");
    symlink(tmp.join("outside/SKILL.md"), skill.join("file.md")).unwrap();
    symlink(tmp.join("outside"), skill.join("dir")).unwrap();
    symlink(tmp.join("outside"), repo.personal_dir().join("linked")).unwrap();
    assert!(found(&repo, "needle").is_empty());
}

#[test]
fn items_deleted_in_the_draft_are_searched_as_last_committed() {
    let m = sk1ll_testkit::Machine::new();
    let _home = m.home.enter();
    m.repo.skill(sk1ll_testkit::Skill::new("pdf").id("pdf-id").description(Some("Fill forms")).body("Old needle."));
    m.repo.write("personal/pdf/references/fonts.md", "embed fonts\n");
    m.repo.write("personal/pdf/binary", "needle\0");
    m.repo.rule(sk1ll_testkit::Rule::new("style").id("style-id").body("A needle."));
    m.repo.skill(sk1ll_testkit::Skill::new("half").id("half-id").body("Needle."));
    m.repo.write("personal/half/notes.md", "needle in the Baseline\n");
    m.repo.write("tags.toml", "[tags]\npdf-id = [\"office\"]\n");
    m.repo.commit_all("items");
    let repo = m.repo.open();
    let before = found(&repo, "needle");
    assert_eq!(before.len(), 4, "{before:?}");

    fs::remove_dir_all(m.repo.root().join("personal/pdf")).unwrap();
    fs::remove_file(m.repo.root().join("instructions/style.md")).unwrap();
    // Without its SKILL.md alone, an item's other files are still the Draft's.
    fs::remove_file(m.repo.root().join("personal/half/SKILL.md")).unwrap();
    m.repo.write("personal/half/notes.md", "needle in the Draft\n");
    let mut after = found(&repo, "needle");
    after.sort();
    let mut expected: Vec<_> = before.into_iter().filter(|line| !line.starts_with("skill:half")).collect();
    expected.push("skill:half notes.md:1 needle in the Draft".into());
    expected.sort();
    assert_eq!(after, expected);
    // The description and the tags count as they do for any other item.
    for query in ["forms embed", "office embed"] {
        assert_eq!(found(&repo, query), ["skill:pdf references/fonts.md:1 embed fonts"], "{query}");
    }
    // Once the deletion is committed the Library has no such item.
    m.repo.commit_all("delete");
    assert!(found(&repo, "embed").is_empty());
}

#[test]
fn every_match_is_counted_and_a_description_counts_in_unmanaged_skills_too() {
    let tmp = Scratch::new();
    let repo = tmp.init();
    let skills = Some(tmp.join("claude").to_string_lossy().into_owned());
    let harnesses = [("claude".to_string(), Harness { skills, mode: LinkMode::Copy, ..Default::default() })].into();
    write(&tmp.join("claude/fruit/SKILL.md"), "---\ndescription: bananas\n---\n");
    write(&tmp.join("claude/fruit/more.md"), &"pears\n".repeat(100_000));
    let results = run(&repo, &harnesses, "bananas pears");
    assert_eq!((&*results.items[0].item, results.items[0].matches.len()), ("unmanaged:fruit", 3));
    assert_eq!(results.items[0].more, 99_997);
}
