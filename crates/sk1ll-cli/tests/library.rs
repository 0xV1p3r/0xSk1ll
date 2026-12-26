//! `sk1ll search` and `sk1ll tag`, with and without a daemon.
mod common;

use common::*;
use sk1ll_core::search::SearchResults;
use sk1ll_testkit::{Rule, Skill, text, write};

#[test]
fn search_and_tag_through_the_binary() {
    let machine = with_pdf();
    machine.repo.skill(Skill::new("pdf").id("pdf-id").description(Some("Fill forms")).body("Use Ghostscript.\n"));
    machine.repo.rule(Rule::new("style").id("style-id").body("Be brief.\n"));
    machine.repo.rule(Rule::new("both").id("rule-id"));
    machine.repo.skill(Skill::new("both").id("skill-id"));
    write(&machine.root().join("h/loose/SKILL.md"), "ghostscript \u{1b}[31m\n");
    let tags = machine.repo.root().join("tags.toml");

    // Listing writes nothing, and changes say what the item has now.
    assert_eq!(run(&machine, &["tag", "pdf"]).unwrap(), "skill:pdf: no tags\n");
    assert!(!tags.exists());
    assert_eq!(
        run(&machine, &["tag", "pdf", "Writing", "office files"]).unwrap(),
        "skill:pdf: office files, writing\n"
    );
    assert_eq!(
        run(&machine, &["tag", "pdf", "docs", "--remove", "writing,gone"]).unwrap(),
        "skill:pdf: docs, office files\n"
    );
    assert_eq!(run(&machine, &["tag", "skill:pdf"]).unwrap(), "skill:pdf: docs, office files\n");
    assert_eq!(run(&machine, &["tag", "rule:both", "x"]).unwrap(), "rule:both: x\n");
    for (args, message) in [
        (&["tag", "both", "x"][..], "say `skill:both` or `rule:both`"),
        (&["tag", "nope"], "no skill or rule named `nope`"),
        (&["tag", "loose", "x"], "no skill or rule named `loose`"),
        (&["tag", "pdf", ""], "invalid tag"),
    ] {
        let error = run(&machine, args).unwrap_err();
        assert!(error.contains(message), "{args:?}: {error}");
    }

    let out = run(&machine, &["search", "ghostscript"]).unwrap();
    assert!(out.contains("skill:pdf [docs, office files]  Fill forms\n    SKILL.md:"), "{out}");
    assert!(out.contains(": Use Ghostscript.\n") && !out.contains("rule:style"), "{out}");
    assert!(out.contains("unmanaged:loose") && out.contains("SKILL.md:1 (h): ghostscript \\u{1b}[31m"), "{out}");
    // Words may be in the tags, the description and the files of one item.
    assert!(run(&machine, &["search", "office", "ghostscript"]).unwrap().starts_with("skill:pdf"));
    assert_eq!(run(&machine, &["search", "office"]).unwrap().lines().count(), 1);
    assert_eq!(run(&machine, &["search", "nowhere"]).unwrap(), "nothing matches\n");
    let json: SearchResults = serde_json::from_str(&run(&machine, &["search", "office", "--json"]).unwrap()).unwrap();
    assert_eq!((json.items.len(), &*json.items[0].item, json.items[0].matches.len()), (1, "skill:pdf", 0));
    assert_eq!(command(&machine, &["search"]).output().unwrap().status.code(), Some(2));

    runtime().block_on(async {
        let daemon = RunningDaemon::start(&machine, machine.repo.root()).await;
        let on = |args: &[&str]| run_on(&machine, &daemon.socket, args).unwrap();
        assert_eq!(on(&["tag", "style", "tone"]), "rule:style: tone\n");
        assert!(on(&["search", "tone"]).starts_with("rule:style [tone]"));
    });
    let out = text(&command(&machine, &["draft"]).output().unwrap());
    assert!(out.contains("tags.toml"), "{out}");
}

#[test]
fn errors_that_quote_a_file_name_cannot_reach_the_terminal_raw() {
    let machine = with_pdf();
    machine.repo.write("instructions/a\u{1b}[31mb.md", "---\nharnesses: 3\n---\n");
    for args in [&["search", "pdf"][..], &["tag", "pdf"], &["tag", "pdf", "x"]] {
        let error = run(&machine, args).unwrap_err();
        assert!(!error.contains('\u{1b}') && error.contains("\\u{1b}[31mb.md"), "{args:?}: {error}");
    }
}
