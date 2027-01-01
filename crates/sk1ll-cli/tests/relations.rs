//! `sk1ll relations`, `requires` and `recommends`, what `add` and `update`
//! say about skills an import mentions, and the refusal to break requirements.
mod common;

use common::{command, failure, path, run};
use sk1ll_testkit::{Machine, Rule, Skill, SkillsRepo};

fn machine() -> Machine {
    let mut machine = Machine::new();
    machine.harness("h");
    machine.repo.skill(Skill::new("deploy").id("deploy-id").body("Run the `/grilling` skill. Use the `tdd` skill."));
    machine.repo.skill(Skill::new("grilling").id("grilling-id"));
    machine.repo.skill(Skill::new("web").id("web-id"));
    machine.repo.rule(Rule::new("style").id("style-id").body("Be brief.\n"));
    machine.repo.commit_all("items");
    machine
}

#[test]
fn a_mention_is_accepted_with_one_command_and_taken_back_with_another() {
    let m = machine();
    let found = run(&m, &["relations", "deploy"]).unwrap();
    for part in [
        "mentions        skill:grilling\n    SKILL.md:5: Run the `/grilling` skill.",
        "skill:tdd  not in the repo",
        "`sk1ll requires skill:deploy skill:grilling`",
    ] {
        assert!(found.contains(part), "{found}");
    }
    let view = run(&m, &["relations"]).unwrap();
    assert!(view.contains("no item requires another") && view.contains("requiring them: skill:deploy"), "{view}");

    let set = run(&m, &["requires", "deploy", "grilling", "handoff", "rule:style"]).unwrap();
    assert!(set.contains("requires skill:grilling, skill:handoff (not in the repo), rule:style"), "{set}");
    run(&m, &["requires", "deploy", "tdd", "--source", "github:o/r"]).unwrap();
    run(&m, &["recommends", "deploy", "web"]).unwrap();
    assert_eq!(run(&m, &["recommends", "deploy"]).unwrap(), "skill:deploy recommends skill:web\n");
    let found = run(&m, &["relations", "deploy"]).unwrap();
    assert!(found.contains("skill:tdd  not in the repo (from github:o/r)") && !found.contains("mentions"), "{found}");
    assert!(found.contains("h (on): lacks skill:handoff (not in the repo), skill:tdd (not in the repo)"), "{found}");
    let view = run(&m, &["relations"]).unwrap();
    assert!(view.contains("not met in h; see `sk1ll relations skill:deploy`"), "{view}");

    run(&m, &["requires", "deploy", "--remove", "handoff,tdd"]).unwrap();
    run(&m, &["requires", "grilling", "deploy"]).unwrap();
    let view = run(&m, &["relations"]).unwrap();
    assert!(view.contains("in a circle: skill:deploy requires skill:grilling requires skill:deploy"), "{view}");
    let json: serde_json::Value =
        serde_json::from_str(&run(&m, &["relations", "grilling", "--json"]).unwrap()).unwrap();
    assert_eq!(json["incoming"][0]["item"], "skill:deploy");
    assert!(run(&m, &["lint"]).unwrap().contains("requirement-cycle"));

    for (args, message) in [
        (&["requires", "deploy", "deploy"][..], "itself"),
        (&["requires", "deploy", "--remove", "web"], "recommends `web`; remove it with `sk1ll recommends`"),
        (&["requires", "deploy", "--remove", "nope"], "requires no `nope`"),
        (&["requires", "nope", "web"], "no skill or rule `nope`"),
        (&["requires", "web", "a", "b", "--source", "github:o/r"], "one target"),
        (&["relations", "nope"], "no skill or rule `nope`"),
    ] {
        let error = failure(command(&m, args).output().unwrap());
        assert!(error.contains(message), "{args:?}: {error}");
    }
}

#[test]
fn nothing_an_item_requires_goes_without_a_yes() {
    let m = machine();
    run(&m, &["requires", "deploy", "grilling"]).unwrap();
    for args in [&["assign", "h", "skill", "grilling", "off"][..], &["delete", "grilling"]] {
        let error = failure(command(&m, args).output().unwrap());
        assert!(error.contains("--yes"), "{args:?}: {error}");
    }
    let refused = failure(command(&m, &["assign", "h", "skill", "grilling", "off"]).output().unwrap());
    assert!(refused.contains("h: skill:deploy requires skill:grilling, which would be off"), "{refused}");
    assert!(run(&m, &["relations", "deploy"]).unwrap().contains("h (on): has all it requires"));

    // Nothing that stays on needs these.
    run(&m, &["assign", "h", "skill", "web", "off"]).unwrap();
    run(&m, &["assign", "h", "--default-skills", "off"]).unwrap();
    run(&m, &["assign", "h", "--all", "off"]).unwrap();
    run(&m, &["assign", "h", "--all", "on"]).unwrap();
    run(&m, &["assign", "h", "skill", "grilling", "off", "--yes"]).unwrap();
    let found = run(&m, &["relations", "deploy"]).unwrap();
    assert!(found.contains("h (on): lacks skill:grilling (off)"), "{found}");
    let deleted = command(&m, &["delete", "grilling", "--yes"]).output().unwrap();
    assert!(deleted.status.success());
    assert!(String::from_utf8_lossy(&deleted.stderr).contains("required by skill:deploy"));
}

/// A source whose `deploy` mentions two skills it has, one through the
/// other, and one it doesn't.
fn source(m: &Machine) -> SkillsRepo {
    let source = SkillsRepo::init(m.root().join("source"));
    let skill = |name: &str, body: &str| {
        source.write(
            &format!("skills/{name}/SKILL.md"),
            &format!("---\nname: {name}\ndescription: {name}!\n---\n{body}\n"),
        )
    };
    skill("deploy", "Run the `/grilling` skill. Use the `gone-one` skill.");
    skill("grilling", "Use the `questions` skill.");
    skill("questions", "Ask.");
    source.commit_all("skills");
    source
}

fn imported(m: &Machine) -> Vec<String> {
    let dir = m.repo.root().join("imported");
    let names = std::fs::read_dir(dir).into_iter().flatten().map(|e| e.unwrap());
    let mut names: Vec<_> = names.filter(|e| e.path().is_dir()).map(|e| e.file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn an_add_shows_what_the_skill_mentions_and_imports_it_only_if_named() {
    let m = Machine::new();
    m.repo.commit_all("empty");
    let source = source(&m);
    let link = path(source.root());
    let listed = run(&m, &["add", "--list", link, "--path", "skills/deploy"]).unwrap();
    assert!(listed.contains("grilling                 in the source      grilling!"), "{listed}");
    assert!(listed.contains("deploy, SKILL.md:5: Run the `/grilling` skill."), "{listed}");
    assert!(listed.contains("gone-one                 not in the source"), "{listed}");

    for (with, message) in [("gone-one", "has no skill `gone-one`"), ("grilling,nope", "doesn't mention `nope`")] {
        let error = failure(command(&m, &["add", link, "--path", "skills/deploy", "--with", with]).output().unwrap());
        assert!(error.contains(message) && error.contains("nothing was added"), "{error}");
        assert_eq!(imported(&m), [""; 0]);
    }

    let added = run(&m, &["add", link, "--path", "skills/deploy", "--name", "ship"]).unwrap();
    assert!(added.contains("added ship @") && added.contains("--path skills/grilling"), "{added}");
    assert!(added.contains("`sk1ll requires skill:ship grilling`"), "{added}");
    assert_eq!(imported(&m), ["ship"]);
    run(&m, &["remove", "ship"]).unwrap();

    let add = ["add", link, "--path", "skills/deploy", "--name", "ship", "--with", "grilling,questions", "--require"];
    let added = run(&m, &add).unwrap();
    assert!(added.contains("ship requires grilling\ngrilling requires questions"), "{added}");
    assert_eq!(imported(&m), ["grilling", "questions", "ship"]);
    let error = failure(command(&m, &["remove", "questions"]).output().unwrap());
    assert!(error.contains("required by skill:grilling, skill:ship") && error.contains("--yes"), "{error}");
    assert_eq!(imported(&m).len(), 3);

    source.write("skills/questions/SKILL.md", "---\nname: questions\n---\nUse the `brand-new` skill.\n");
    source.commit_all("more");
    let updated = run(&m, &["update"]).unwrap();
    assert!(updated.contains("questions now mentions:\n  brand-new"), "{updated}");
    assert!(!updated.contains("ship now mentions"), "{updated}");
    run(&m, &["remove", "questions", "--yes"]).unwrap();
}
