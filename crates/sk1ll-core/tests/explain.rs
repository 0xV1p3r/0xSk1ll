//! Why an item is, or isn't, in a Harness: settings, applicability,
//! placement and issues, over real repos, Harnesses and plans.
use std::fs;

use sk1ll_core::explain::{
    HarnessExplanation, Issue, Machine as State, PlacementState as P, Pull, SettingSource as S, Subject, Target,
};
use sk1ll_core::{Assignment, HarnessAssignment, ItemId, MachineConfig, PlanOptions, recovery, sync};
use sk1ll_testkit::{Harness, InstructionsFormat, Machine, Rule, Skill, read, write};

/// `files`: copied skills and rule files. `block`: linked skills and a block,
/// an instance of `claude`. `bare`: neither skills nor instructions. `off`:
/// like `files`, disabled.
struct World {
    m: Machine,
    assignment: Assignment,
}

impl World {
    fn new() -> Self {
        let mut m = Machine::new();
        let root = m.root().to_path_buf();
        m.add_harness(
            Harness::copy("files", root.join("files")).instructions(root.join("rules"), InstructionsFormat::Rules),
        );
        let toml = read(&m.machine_toml());
        let path = |rel: &str| root.join(rel).display().to_string();
        let more = format!(
            "\n[harnesses.block]\npreset = \"claude\"\nhome = \"{}\"\nskills = \"{}\"\ninstructions = \"{}\"\n\
             instructions_format = \"block\"\n\n[harnesses.bare]\n\n[harnesses.off]\nenabled = false\nskills = \"{}\"\n\
             mode = \"copy\"\n",
            path("home"),
            path("linked"),
            path("AGENTS.md"),
            path("off")
        );
        write(&m.machine_toml(), &(toml + &more));
        m.repo.skill(Skill::new("pdf").id("pdf-id").body("PDFs."));
        m.repo.rule(Rule::new("style").id("style-id").body("Be brief."));
        m.repo.rule(Rule::new("git").id("git-id").body("Small commits."));
        m.repo.commit_all("items");
        Self { m, assignment: Assignment::default() }
    }

    fn config(&self) -> MachineConfig {
        MachineConfig::load(&self.m.machine_toml()).unwrap()
    }

    fn sync(&self, force: bool) {
        let repo = self.m.repo.open();
        for action in sync::plan(&repo, &self.config().harnesses(), &self.assignment, PlanOptions { force }).unwrap() {
            sync::apply(&repo, &action).unwrap();
        }
    }

    fn explain(&self, item: &str, harness: &str) -> HarnessExplanation {
        let config = self.config();
        let repo = self.m.repo.open();
        let subject = Subject::find(repo.root(), item).unwrap().unwrap();
        let target = Target::of(&config, Some(harness)).unwrap().remove(0);
        let plan = match target.off {
            Some(_) => sync::placed(&repo, harness, &target.harness).unwrap(),
            None => {
                let one = [(harness.to_string(), target.harness.clone())].into();
                sync::plan(&repo, &one, &self.assignment, PlanOptions::default()).unwrap()
            }
        };
        let state = State {
            assignment: &self.assignment,
            collections: sk1ll_core::Collections::load(repo.root()).unwrap(),
            repo: Some(&repo),
            pull: &Pull::UpToDate,
            stopped: None,
            sync_error: None,
            recovered: recovery::entries(repo.root()).unwrap(),
            unsent: None,
        };
        subject.explain(&target, Ok(&plan), &state)
    }

    #[track_caller]
    fn check(&self, item: &str, harness: &str, state: P, commands: &[Option<&str>]) -> HarnessExplanation {
        let found = self.explain(item, harness);
        let issues: Vec<_> = found.issues.iter().map(|issue| issue.command.as_deref()).collect();
        assert_eq!((found.placement.state, issues.as_slice()), (state, commands), "{item} in {harness}: {found:#?}");
        assert!(found.issues.iter().all(|issue| issue.action.is_some()), "{found:#?}");
        found
    }
}

fn id(id: &str) -> ItemId {
    ItemId::from_text(id).unwrap()
}

#[test]
fn the_setting_says_where_on_or_off_comes_from() {
    let mut w = World::new();
    let _home = w.m.home.enter();
    let mut entry = HarnessAssignment::uniform(true);
    entry.new_rules_default = false;
    entry.skills.insert(id("pdf-id"), false);
    w.assignment.harnesses.insert("files".into(), entry);
    w.m.repo.skill(Skill::new("fresh"));
    for (item, harness, new_harnesses, source, enabled) in [
        ("pdf", "files", true, S::Explicit, true),
        ("pdf", "files", true, S::Explicit, false),
        ("style", "files", true, S::HarnessDefault, false),
        ("fresh", "files", true, S::HarnessDefault, true),
        ("pdf", "block", true, S::NewHarnessDefault, true),
        ("pdf", "block", false, S::NewHarnessDefault, false),
    ] {
        w.assignment.new_harnesses_default = new_harnesses;
        w.assignment.harnesses.get_mut("files").unwrap().skills.insert(id("pdf-id"), enabled);
        let setting = w.explain(item, harness).setting;
        assert_eq!((setting.source, setting.enabled), (source, enabled), "{item} in {harness}");
    }
    w.assignment.harnesses.get_mut("files").unwrap().skills.insert(id("pdf-id"), false);
    // Off on purpose is no issue; off by default, or no Item ID, is one.
    w.check("pdf", "files", P::NotPlaced, &[]);
    w.check("pdf", "block", P::NotPlaced, &[Some("sk1ll assign block skill pdf on")]);
    w.check("style", "files", P::NotPlaced, &[Some("sk1ll assign files rule style on")]);
    w.check("fresh", "files", P::Pending, &[Some("sk1ll repair-ids"), Some("sk1ll sync")]);
}

#[test]
fn an_item_that_cannot_go_to_a_harness_says_why() {
    let w = World::new();
    let _home = w.m.home.enter();
    for (name, only) in [("byname", "[block]"), ("bykind", "[claude]"), ("other", "[codex]")] {
        w.m.repo.write(
            &format!("instructions/{name}.md"),
            &format!("---\nid: {name}-id\nharnesses: {only}\n---\nText of {name}.\n"),
        );
    }
    w.m.repo.write("instructions/empty.md", "---\nid: empty-id\n---\n");
    w.sync(false);
    for (item, harness, why) in [
        ("byname", "block", None),
        ("bykind", "block", None),
        ("other", "block", Some("only for codex")),
        ("byname", "files", Some("only for block")),
        ("bykind", "files", Some("only for claude")),
        ("empty", "block", Some("is empty")),
        ("empty", "files", None),
        ("pdf", "bare", Some("no skills directory")),
        ("style", "bare", Some("no instructions file")),
    ] {
        let state = if why.is_some() { P::NotPlaced } else { P::Placed };
        let found = w.check(item, harness, state, &[]);
        match why {
            Some(why) => assert!(found.not_applicable.as_ref().unwrap().contains(why), "{found:#?}"),
            None => assert_eq!(found.not_applicable, None, "{item} in {harness}"),
        }
    }

    let found = w.check("pdf", "off", P::NotPlaced, &[Some("sk1ll harnesses enable off")]);
    assert!(found.not_applicable.unwrap().contains("disabled"));
    // Turned off by hand in machine.toml, with sk1ll's copy still in it.
    let toml = read(&w.m.machine_toml());
    write(&w.m.machine_toml(), &toml.replace("[harnesses.files]\n", "[harnesses.files]\nenabled = false\n"));
    w.check("pdf", "files", P::Unknown, &[Some("sk1ll harnesses enable files")]);

    // Asked for by name only, and an unknown name lists the known ones.
    let config = w.config();
    let names: Vec<_> = Target::of(&config, None).unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["bare", "block"]);
    let error = Target::of(&config, Some("nope")).unwrap_err().to_string();
    assert!(error.contains("`block`") && error.contains("`off`"), "{error}");
}

#[test]
fn placement_follows_the_plan_through_an_items_life() {
    let mut w = World::new();
    let _home = w.m.home.enter();
    let root = w.m.root().to_path_buf();
    let all = [("pdf", "files"), ("pdf", "block"), ("style", "files"), ("style", "block")];
    let check = |w: &World, state, commands: &[Option<&str>]| {
        for (item, harness) in all {
            w.check(item, harness, state, commands);
        }
    };
    check(&w, P::Pending, &[Some("sk1ll sync")]);
    w.sync(false);
    check(&w, P::Placed, &[]);
    let found = w.explain("pdf", "files");
    assert_eq!(found.placement.dest, Some(root.join("files/pdf")));

    for harness in ["files", "block"] {
        w.assignment.set_skill(harness, &id("pdf-id"), false);
        w.assignment.set_rule(harness, &id("style-id"), false);
    }
    check(&w, P::PendingRemoval, &[Some("sk1ll sync")]);
    // The block's Update concerns every Rule in it.
    w.check("git", "block", P::Pending, &[Some("sk1ll sync")]);
    w.check("git", "files", P::Placed, &[]);
    w.sync(false);
    check(&w, P::NotPlaced, &[]);

    // On again, and deleted in the Draft.
    w.assignment = Assignment::default();
    w.sync(false);
    fs::remove_dir_all(w.m.repo.root().join("personal/pdf")).unwrap();
    w.check("pdf", "files", P::PendingRemoval, &[Some("sk1ll restore skill:pdf"), Some("sk1ll sync")]);
    w.m.repo.skill(Skill::new("reader").id("pdf-id").body("PDFs."));
    w.check("pdf", "files", P::PendingRemoval, &[Some("sk1ll explain skill:reader"), Some("sk1ll sync")]);
}

/// The block doesn't record its Rules, so a Rule edited since the last sync is
/// recognized by its committed text, and never called gone on a guess.
#[test]
fn a_rule_edited_and_turned_off_before_a_sync_is_not_called_gone() {
    let mut w = World::new();
    let _home = w.m.home.enter();
    let edit = |w: &World, body: &str| drop(w.m.repo.rule(Rule::new("style").id("style-id").body(body)));
    let sync = Some("sk1ll sync");
    w.sync(false);
    w.assignment.set_rule("block", &id("style-id"), false);
    edit(&w, "Be very brief.");
    w.check("style", "block", P::PendingRemoval, &[sync]);
    // Renamed as well: its Item ID still leads to the committed text.
    fs::rename(w.m.repo.root().join("instructions/style.md"), w.m.repo.root().join("instructions/tone.md")).unwrap();
    w.check("tone", "block", P::PendingRemoval, &[sync]);
    fs::rename(w.m.repo.root().join("instructions/tone.md"), w.m.repo.root().join("instructions/style.md")).unwrap();
    w.sync(false);
    w.check("style", "block", P::NotPlaced, &[]);

    // Synced as a Draft that is gone: nothing says whose text it is.
    w.assignment.set_rule("block", &id("style-id"), true);
    w.sync(false);
    w.assignment.set_rule("block", &id("style-id"), false);
    edit(&w, "Be terse.");
    w.check("style", "block", P::Unknown, &[sync]);
    w.sync(false);
    w.check("style", "block", P::NotPlaced, &[]);
    // Another Rule's edit alone, with its committed text in the block, is told apart.
    w.m.repo.rule(Rule::new("git").id("git-id").body("Tiny commits."));
    w.check("style", "block", P::NotPlaced, &[]);
}

/// One Rule's text can be a paragraph of another's.
#[test]
fn a_rule_is_not_found_in_another_rules_text() {
    let w = World::new();
    let _home = w.m.home.enter();
    let long = |body: &str| drop(w.m.repo.rule(Rule::new("style").id("style-id").body(body)));
    long("First.\n\nCommon.");
    let short = "---\nid: short-id\nharnesses: [codex]\n---\nCommon.\n";
    w.m.repo.write("instructions/short.md", short);
    w.m.repo.commit_all("overlap");
    w.sync(false);
    long("First, changed.\n\nCommon.");
    w.check("short", "block", P::NotPlaced, &[]);
    // The very same text could be either's.
    long("Common.");
    w.sync(false);
    long("Changed.");
    w.m.repo.commit_all("again");
    w.m.repo.write("instructions/same.md", "---\nid: same-id\nharnesses: [codex]\n---\nCommon.\n");
    w.check("short", "block", P::Unknown, &[Some("sk1ll sync")]);
}

#[test]
fn advice_names_an_item_so_that_the_command_takes_it() {
    let mut w = World::new();
    let _home = w.m.home.enter();
    w.m.repo.skill(Skill::new("--all").id("odd-id"));
    w.assignment.new_harnesses_default = false;
    w.check("skill:--all", "files", P::NotPlaced, &[Some("sk1ll assign files skill -- --all on")]);
}

#[test]
fn a_block_file_in_recovery_is_named_until_it_is_settled() {
    let w = World::new();
    let _home = w.m.home.enter();
    w.sync(false);
    let block = w.m.root().join("AGENTS.md");
    write(&block, &read(&block).replace("Small commits.", "Tiny commits."));
    w.sync(true);
    // Overwritten on purpose, so it needs no one until it changes.
    w.check("style", "block", P::Placed, &[]);
    let entries = recovery::entries(w.m.repo.root()).unwrap();
    let entry = entries.iter().find(|entry| entry.kind == recovery::Kind::Instructions).unwrap();
    write(&entry.path, "Edited again.");
    for item in ["style", "git"] {
        let found = w.check(item, "block", P::Placed, &[Some(&format!("sk1ll recover adopt {}", entry.id))]);
        assert!(found.issues[0].message.contains("the instructions file"), "{found:#?}");
    }
    // It is the block's, not a skill's or another harness's.
    w.check("pdf", "block", P::Placed, &[]);
    w.check("style", "files", P::Placed, &[]);
}

#[test]
fn a_conflict_says_what_is_in_the_way_and_how_to_settle_it() {
    let mut w = World::new();
    let _home = w.m.home.enter();
    let root = w.m.root().to_path_buf();
    // Unmanaged content where the item goes: another version, then the same.
    write(&root.join("files/pdf/SKILL.md"), "Mine.");
    write(&root.join("rules/style.md"), "Mine.");
    w.check("pdf", "files", P::Conflict, &[None]);
    w.check("style", "files", P::Conflict, &[None]);
    w.assignment.set_skill("files", &id("pdf-id"), false);
    // Nothing is in the way of an item that is off, but the tool has another.
    w.check("pdf", "files", P::NotPlaced, &[None]);
    w.assignment = Assignment::default();
    fs::copy(w.m.repo.root().join("personal/pdf/SKILL.md"), root.join("files/pdf/SKILL.md")).unwrap();
    w.check("pdf", "files", P::Conflict, &[Some("sk1ll adopt files skill:pdf")]);

    fs::remove_dir_all(root.join("files/pdf")).unwrap();
    fs::remove_file(root.join("rules/style.md")).unwrap();
    w.sync(false);
    write(&root.join("files/pdf/SKILL.md"), "Edited.");
    write(&root.join("rules/style.md"), "Edited.");
    let block = read(&root.join("AGENTS.md"));
    write(&root.join("AGENTS.md"), &block.replace("Small commits.", "Tiny commits."));
    for on in [true, false] {
        w.assignment.set_skill("files", &id("pdf-id"), on);
        w.assignment.set_rule("files", &id("style-id"), on);
        w.assignment.set_rule("block", &id("style-id"), on);
        w.check("pdf", "files", P::Conflict, &[Some("sk1ll adopt files skill:pdf")]);
        w.check("style", "files", P::Conflict, &[Some("sk1ll adopt files rule:style")]);
        // One block, so an edit to one Rule holds up all of them.
        w.check("style", "block", P::Conflict, &[None]);
    }

    // An edit overwritten on purpose needs no one; one changed since does.
    w.assignment = Assignment::default();
    w.sync(true);
    w.check("pdf", "files", P::Placed, &[]);
    let kept = recovery::entries(w.m.repo.root()).unwrap();
    let entry = kept.iter().find(|entry| entry.item.to_string() == "skill:pdf").unwrap();
    write(&entry.path.join("SKILL.md"), "Edited again.");
    w.check("pdf", "files", P::Placed, &[Some(&format!("sk1ll recover adopt {}", entry.id))]);
    w.check("pdf", "block", P::Placed, &[]);
}

#[test]
fn a_personal_skill_that_shadows_an_import_says_so() {
    let w = World::new();
    let _home = w.m.home.enter();
    w.m.repo.write("sk1ll.toml", "[import.pdf]\nid = \"import-id\"\nsource = \"github:o/r\"\n");
    w.m.repo.write("imported/pdf/SKILL.md", "Imported.");
    w.sync(false);
    let found = w.check("pdf", "files", P::Placed, &[None]);
    assert!(found.issues[0].message.contains("import of the same name"), "{found:?}");
}

#[test]
fn an_item_is_found_by_name_even_beside_malformed_ones() {
    let w = World::new();
    let _home = w.m.home.enter();
    let root = w.m.repo.root();
    let find = |input: &str| Subject::find(root, input).map(|found| found.map(|s| s.item.to_string()));
    w.m.repo.rule(Rule::new("pdf").id("other-id").body("Text."));
    w.m.repo.write("instructions/broken.md", "---\nharnesses: 3\n---\n");
    assert!(find("pdf").unwrap_err().to_string().contains("`skill:pdf` or `rule:pdf`"));
    assert_eq!(find("rule:pdf").unwrap().unwrap(), "rule:pdf");
    assert_eq!(find("style").unwrap().unwrap(), "rule:style");
    assert_eq!(find("../pdf").unwrap(), None);
    assert_eq!(find("manifest").unwrap(), None);
    let error = w.m.repo.open().content().unwrap_err();
    assert_eq!(Issue::cannot_plan(&error).command, None);
}
