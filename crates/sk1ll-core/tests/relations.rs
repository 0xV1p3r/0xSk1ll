//! Relations: the file they are in, what a text seems to refer to, and what
//! requirements come to in each Harness.
mod common;

use std::collections::BTreeMap;
use std::fs;

use common::{Scratch, commit_all, item, write};
use sk1ll_core::relations::*;
use sk1ll_core::{Assignment, Collection, Collections, Error, ItemId, ItemRef, Repo};
use sk1ll_testkit::{Rule, Skill, SkillsRepo};

/// What the `SKILL.md` of the skill `own`, with `body`, refers to, as
/// `name:line`; `?name` if the repo lacks it.
#[track_caller]
fn refers(body: &str) -> Vec<String> {
    let scratch = Scratch::new();
    let repo = SkillsRepo::init(scratch.join("repo"));
    for name in ["grilling", "code-review", "review", "test", "handoff", "api", "writing"] {
        repo.skill(Skill::new(name).id(&format!("{name}-id")).body("Nothing."));
    }
    repo.rule(Rule::new("style").id("style-id").body("Be terse.\n"));
    repo.write("personal/own/SKILL.md", body);
    repo.write("personal/own/.sk1ll-id", "own-id\n");
    let repo = repo.open();
    let (skills, rules) = repo.content().unwrap();
    let found = references(&repo, &skills, &rules).unwrap();
    let scene = scene(&repo, &[]);
    let own = scene.item(&item("skill:own"), &found, None).unwrap();
    own.outgoing
        .iter()
        .flat_map(|o| {
            let mark = if o.present { "" } else { "?" };
            o.evidence.iter().map(move |e| format!("{mark}{}:{}", o.target.name(), e.line))
        })
        .collect()
}

fn scene(repo: &Repo, places: &[&str]) -> Scene {
    Scene {
        items: repo.item_ids().unwrap(),
        rules: repo.rules().unwrap(),
        relations: Relations::load(repo.root()).unwrap(),
        collections: Collections::default(),
        assignment: Assignment::default(),
        places: places
            .iter()
            .map(|name| Place { name: name.to_string(), kind: None, skills: true, rules: *name != "no-rules" })
            .collect(),
    }
}

#[test]
fn clear_wording_is_a_reference() {
    for (text, expected) in [
        ("Run the `/grilling` skill first.", &["grilling:1"][..]),
        ("Run `/grilling`, then /handoff.", &["grilling:1", "handoff:1"]),
        ("Start with /code-review now.", &["code-review:1"]),
        ("Use the code-review skill.", &["code-review:1"]),
        ("Then use the grilling skill.", &["grilling:1"]),
        ("Load the **grilling** skill.", &["grilling:1"]),
        ("The \"grilling\" skill asks.", &["grilling:1"]),
        ("The `grilling`, `handoff` and `code-review` skills.", &["code-review:1", "grilling:1", "handoff:1"]),
        ("Uses the skills `grilling` and `handoff`.", &["grilling:1", "handoff:1"]),
        ("See [it](../grilling/SKILL.md#how).", &["grilling:1"]),
        ("Read `../grilling/SKILL.md`.", &["grilling:1"]),
        ("Read `~/.claude/skills/grilling/SKILL.md`.", &["grilling:1"]),
        ("Use the\ngrilling skill.", &["grilling:2"]),
        ("Type:\n\n```\n/grilling the plan\n```", &["grilling:4"]),
        // A built-in command, unless the text says it is the skill.
        ("Use the `/review` skill.", &["review:1"]),
        // Rules the repo has.
        ("Follow the `style` rule.", &["style:1"]),
        ("Follow the style rule.", &["style:1"]),
        // Skills the repo lacks.
        ("Run the `/tdd` skill.", &["?tdd:1"]),
        ("Invoke `/deep-research`.", &["?deep-research:1"]),
        ("Use the domain-modeling skill.", &["?domain-modeling:1"]),
        ("Use the `tdd` skill.", &["?tdd:1"]),
        ("See [it](../tdd/SKILL.md).", &["?tdd:1"]),
    ] {
        assert_eq!(refers(text), expected, "{text}");
    }
}

#[test]
fn ordinary_words_examples_and_paths_are_none() {
    for text in [
        "Run a code review and test the api. Good writing helps, and so does grilling.",
        "This skill, the new skill, a specific skill, your `skill-name` skill, the user-level skills.",
        "Use the right skill. Use the following skills. Improve your writing skills.",
        "Clear with `/clear`, `/review` or /compact. Run /test. Open /api.",
        "Put it in /tmp/grilling or under /handoff. GET /grilling answers. The /grilling endpoint.",
        "See [own](./SKILL.md), [docs](../README.md), <https://example.com/grilling/SKILL.md>.",
        "Use the own skill, `/own`.",
        "Don't use the `grilling` skill. Use this instead of the code-review skill.",
        "Works without the `grilling` skill. Name it like the `code-review` skill.",
        "For example, the `my-tool` skill. E.g. the `tdd` skill.",
        "```sh\n/grilling\n```",
        "An example:\n\n```\n/grilling\n```",
        "<!-- use the grilling skill -->",
        "---\nname: own\ndescription: Use the grilling skill\n---\nBody",
        "The `no-such` rule. The `name` skill. The `description` of a skill.",
        "Edit `skills/grilling/notes.md`, or a and/or b, or 1/2.",
    ] {
        assert_eq!(refers(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn evidence_is_short_and_safe_to_print() {
    let scratch = Scratch::new();
    let repo = SkillsRepo::init(scratch.join("repo"));
    repo.skill(Skill::new("grilling").id("g"));
    let long = format!("{}\u{1b}[31m the \u{202e}`grilling` skill {}", "x ".repeat(200), "y ".repeat(200));
    repo.skill(
        Skill::new("own")
            .id("o")
            .body(&format!("{long}\n\n`/grilling`\n\n`/grilling`\n\n`/grilling`"))
            .file("references/more.md", "See [it](../../grilling/SKILL.md), not [this](../SKILL.md).")
            .file("run.py", "# use the `grilling` skill"),
    );
    // A vendored text is read, and never written.
    let before = common::snapshot(repo.root());
    let opened = repo.open();
    let (skills, rules) = opened.content().unwrap();
    let found = references(&opened, &skills, &rules).unwrap();
    assert_eq!(common::snapshot(repo.root()), before);
    let evidence = found.between(&item("skill:own"), &item("skill:grilling"));
    assert_eq!(evidence.len(), 3, "the first few");
    assert!(evidence[0].text.contains("the `grilling` skill") && evidence[0].text.chars().count() <= 170);
    assert!(!evidence[0].text.contains(['\u{1b}', '\u{202e}']), "{evidence:?}");
    assert!(evidence.iter().all(|e| e.path == "SKILL.md"));
}

fn set(target: &str, kind: RelationKind, source: Option<&str>) -> SetRelation {
    SetRelation { target: item(target), kind, source: source.map(Into::into) }
}

fn change(of: &str, set: Vec<SetRelation>, remove: &[&str]) -> EditRelations {
    EditRelations { item: item(of), set, remove: remove.iter().map(|s| item(s)).collect() }
}

/// What `of` declares now, as `kind target`, with `?` if the repo lacks it.
fn declared(repo: &Repo, of: &str) -> Vec<String> {
    let found = scene(repo, &[]).item(&item(of), &References::default(), None).unwrap();
    let show = |o: &Outgoing| {
        let source = o.source.as_deref().map(|s| format!(" from {s}")).unwrap_or_default();
        format!("{:?} {}{}{source}", o.kind, if o.present { "" } else { "?" }, o.target)
    };
    found.outgoing.iter().map(show).collect()
}

#[test]
fn relations_follow_their_items_and_never_touch_their_files() {
    use RelationKind::{Recommends, Requires};
    let scratch = Scratch::new();
    let repo = scratch.init();
    for name in ["deploy", "grilling"] {
        repo.create_item("skill", name, "").unwrap();
    }
    repo.create_item("rule", "style", "").unwrap();
    write(&repo.imported_dir().join("web/SKILL.md"), "---\nname: web\n---\nVendored.");
    write(&repo.root().join("sk1ll.toml"), "[import.web]\nid = \"web-id\"\nsource = 'github:o/r'\n");
    let mut repo = Repo::open(repo.root()).unwrap();
    commit_all(repo.root(), "baseline");

    let all = vec![
        set("skill:grilling", Requires, None),
        set("rule:style", Recommends, None),
        set("skill:handoff", Requires, Some("github:o/r")),
    ];
    edit(&repo, &change("skill:web", all, &[])).unwrap();
    edit(&repo, &change("skill:deploy", vec![set("skill:web", Requires, None)], &[])).unwrap();
    assert_eq!(common::git(repo.root(), &["status", "--porcelain", "-uall"]).trim(), format!("?? {RELATIONS_FILE}"));
    let web = ["Requires skill:grilling", "Requires ?skill:handoff from github:o/r", "Recommends rule:style"];
    assert_eq!(declared(&repo, "skill:web"), web);

    // A rename and a fork keep the Item ID, and so the relations.
    repo.rename_item("skill", "grilling", "interview").unwrap();
    repo.fork("web").unwrap();
    assert!(declared(&repo, "skill:web").contains(&"Requires skill:interview".into()));
    // Of a deleted one the last name is known, and its Restore brings it back.
    commit_all(repo.root(), "renamed");
    fs::remove_dir_all(repo.personal_dir().join("interview")).unwrap();
    assert!(declared(&repo, "skill:web").contains(&"Requires ?skill:grilling".into()));
    // Another item of that name stands in for it.
    repo.create_item("skill", "grilling", "").unwrap();
    assert!(declared(&repo, "skill:web").contains(&"Requires skill:grilling".into()));
    repo.delete_item("skill", "grilling").unwrap();
    common::git(repo.root(), &["checkout", "--", "personal/interview"]);
    assert!(declared(&repo, "skill:web").contains(&"Requires skill:interview".into()));

    // One the repo lacked is found by its name once it is there, and then
    // kept through a rename too.
    repo.create_item("skill", "handoff", "").unwrap();
    assert!(declared(&repo, "skill:web").contains(&"Requires skill:handoff".into()));
    keep_for_rename(&repo, &item("skill:handoff")).unwrap();
    repo.rename_item("skill", "handoff", "hand-over").unwrap();
    assert!(declared(&repo, "skill:web").contains(&"Requires skill:hand-over".into()));

    // One link per target: a new kind replaces the old one.
    edit(&repo, &change("skill:web", vec![set("skill:hand-over", Recommends, None)], &["skill:interview"])).unwrap();
    assert_eq!(declared(&repo, "skill:web"), ["Recommends skill:hand-over", "Recommends rule:style"]);
}

#[test]
fn an_edit_keeps_the_rest_of_the_file_and_refuses_what_it_cannot_save() {
    use RelationKind::{Recommends, Requires};
    let scratch = Scratch::new();
    let repo = scratch.init();
    for name in ["a", "b", "c"] {
        repo.create_item("skill", name, "").unwrap();
    }
    write(&repo.personal_dir().join("bare/SKILL.md"), "no id");
    let path = repo.root().join(RELATIONS_FILE);
    edit(&repo, &change("skill:a", vec![set("skill:b", Requires, None)], &[])).unwrap();
    let header = common::read(&path);
    assert!(header.starts_with("# What the Skills"), "{header}");
    edit(&repo, &change("skill:a", vec![], &["skill:b"])).unwrap();
    edit(&repo, &change("skill:a", vec![set("skill:b", Requires, None)], &[])).unwrap();
    assert_eq!(common::read(&path), header, "the comment stays on top");

    let commented = header.replace("  { item = \"skill:b\"", "  # asks first\n  { item = \"skill:b\"");
    assert_ne!(commented, header);
    let kept = "\n[relations.elsewhere] # of a deleted one\nrequires = [{ item = \"skill:z\" }]\n";
    write(&path, &format!("{commented}{kept}"));
    edit(&repo, &change("skill:a", vec![set("skill:c", Requires, None)], &[])).unwrap();
    edit(&repo, &change("skill:b", vec![set("skill:c", Recommends, None)], &[])).unwrap();
    let text = common::read(&path);
    assert!(text.starts_with("# What the Skills") && text.contains("  # asks first\n"), "{text}");
    assert!(text.contains(kept.trim()), "{text}");
    assert_eq!(declared(&repo, "skill:a"), ["Requires skill:b", "Requires skill:c"]);

    for (of, target, source, message) in [
        ("skill:a", "skill:a", None, "itself"),
        ("skill:gone", "skill:a", None, "no Skill or Rule `skill:gone`"),
        ("skill:bare", "skill:a", None, "no Item ID yet"),
        ("skill:a", "skill:../x", None, "invalid skill name"),
        ("skill:a", "other:tags.toml", None, "no Skill or Rule"),
        ("skill:a", "skill:new", Some("--upload-pack=x"), "invalid source"),
    ] {
        let error = edit(&repo, &change(of, vec![set(target, Requires, source)], &[])).unwrap_err().to_string();
        assert!(error.contains(message), "{of} {target}: {error}");
    }
    assert_eq!(common::read(&path), text);

    for broken in ["[relations", "[relations.a]\nneeds = []\n", "[relations.a]\nrequires = [{ item = 'other:x' }]\n"] {
        write(&path, broken);
        let error = edit(&repo, &change("skill:a", vec![set("skill:b", Requires, None)], &[])).unwrap_err();
        assert!(matches!(error, Error::Parse { .. }), "{error}");
        assert_eq!(common::read(&path), broken);
    }
}

fn needs(edges: &[(&str, &str)]) -> Relations {
    let scratch = Scratch::new();
    let mut by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (from, to) in edges {
        by.entry(from).or_default().push(format!("{{ item = \"{to}\" }}"));
    }
    let text: String =
        by.iter().map(|(id, to)| format!("[relations.{id}]\nrequires = [{}]\n", to.join(", "))).collect();
    write(&scratch.join(RELATIONS_FILE), &text);
    Relations::load(scratch.path()).unwrap()
}

/// Skills `a` to `f` and the Rule `r`, whose Item IDs are their names.
fn letters(edges: &[(&str, &str)]) -> Scene {
    let id = |s: &str| Some(s.parse::<ItemId>().unwrap());
    let mut items: Vec<_> = ["a", "b", "c", "d", "e", "f"].map(|s| (ItemRef::Skill(s.into()), id(s))).into();
    items.push((item("rule:r"), id("r")));
    let place = |name: &str, rules| Place { name: name.into(), kind: None, skills: true, rules };
    Scene {
        items,
        rules: Vec::new(),
        relations: needs(edges),
        collections: Collections::default(),
        assignment: Assignment::default(),
        places: vec![place("full", true), place("no-rules", false)],
    }
}

fn shown(unmet: &[Unmet]) -> Vec<String> {
    let via = |u: &Unmet| u.via.iter().map(|i| format!(" via {}", i.name())).collect::<String>();
    unmet.iter().map(|u| format!("{} {:?}{}", u.needs.name(), u.why, via(u))).collect()
}

#[test]
fn requirements_are_followed_through_and_cycles_end() {
    let edges = [
        ("a", "skill:b"),
        ("b", "skill:c"),
        ("c", "skill:gone"),
        ("c", "rule:r"),
        ("d", "skill:e"),
        ("e", "skill:f"),
        ("f", "skill:d"),
        ("f", "skill:e"),
    ];
    let mut s = letters(&edges);
    let none = References::default();
    let cycles: Vec<String> = s
        .view(&none, None)
        .cycles
        .iter()
        .map(|cycle| cycle.iter().map(|i| i.name()).collect::<Vec<_>>().join(">"))
        .collect();
    assert_eq!(cycles, ["d>e>f", "e>f"]);
    assert_eq!(s.item(&item("skill:f"), &none, None).unwrap().cycles.len(), 2);

    for id in ["b", "e"] {
        s.assignment.set_skill("full", &id.parse().unwrap(), false);
    }
    let a = s.item(&item("skill:a"), &none, None).unwrap();
    assert_eq!(shown(&a.harnesses[0].unmet), ["b Off", "gone Missing via b via c"]);
    assert!(shown(&a.harnesses[1].unmet).contains(&"r NotApplicable via b via c".to_string()));
    // A Harness that takes no Rules isn't one a Rule lacks anything in.
    let rule = s.item(&item("rule:r"), &none, None).unwrap();
    assert_eq!(rule.harnesses.iter().map(|h| h.harness.as_str()).collect::<Vec<_>>(), ["full"]);
    let by: Vec<_> = rule.deletion.required_by.iter().map(|i| i.name()).collect();
    assert_eq!(by, ["a", "b", "c"]);

    let view = s.view(&none, None);
    let of = |name: &str| view.items.iter().find(|i| i.item.name() == name).unwrap();
    assert_eq!(of("c").missing, [item("skill:gone")]);
    assert_eq!((of("b").unmet_in.len(), of("d").unmet_in.as_slice()), (1, &["full".to_string()][..]));

    // A collection that is on there has the last word on what has no toggle.
    let on: ItemId = "col".parse().unwrap();
    s.assignment.harnesses.get_mut("full").unwrap().skills.clear();
    s.assignment.harnesses.get_mut("full").unwrap().new_skills_default = false;
    s.assignment.harnesses.get_mut("full").unwrap().collections.insert(on.clone(), true);
    s.collections = s.collections.with(Collection {
        id: on,
        name: "Docs".into(),
        description: None,
        items: ["d", "e"].map(|id| id.parse().unwrap()).into(),
    });
    let d = s.item(&item("skill:d"), &none, None).unwrap();
    assert_eq!((d.harnesses[0].enabled, shown(&d.harnesses[0].unmet)), (true, vec!["f Off via e".to_string()]));
    assert_eq!(d.collections[0].name, "Docs");
}

#[test]
fn what_a_source_offers_is_found_before_an_import() {
    let scratch = Scratch::new();
    let src = source(&scratch);
    let repo = scratch.committed();
    repo.create_item("skill", "handoff", "").unwrap();
    let source = src.to_string_lossy().into_owned();
    let installed: Vec<_> = repo.item_ids().unwrap().into_iter().map(|(item, _)| item).collect();
    let find = |commit: &str, path: &str| related(repo.root(), &source, commit, &[path.to_string()], &installed);
    assert!(find("abcdef0", "skills/deploy").unwrap_err().to_string().contains("hasn't been fetched"));
    let commit = repo.resolve_source(&source, None, None).unwrap().commit;
    let before = common::snapshot(repo.root());
    let brief = |found: Vec<Related>| -> Vec<String> {
        found
            .iter()
            .map(|r| format!("{} {} by {}", r.name, r.path.as_deref().unwrap_or("-"), r.mentioned_by.join("+")))
            .collect()
    };
    assert_eq!(
        brief(find(&commit, "skills/deploy").unwrap()),
        [
            "grilling skills/grilling by deploy",
            // Through grilling, which leads back to deploy.
            "questions skills/questions by grilling",
            // Installed, so what it mentions isn't followed.
            "handoff - by deploy",
            "not-here - by deploy",
        ]
    );
    let found = find(&commit, "skills/deploy").unwrap();
    assert_eq!(found[0].description.as_deref(), Some("Asks"));
    assert_eq!((found[0].evidence[0].path.as_str(), found[0].evidence[0].line), ("references/how.md", 1));
    assert!(find(&commit, "skills/none").unwrap_err().to_string().contains("no skill at"));
    assert_eq!(common::snapshot(repo.root()), before, "nothing is imported");
}

/// A source whose `deploy` needs others, in a circle.
fn source(scratch: &Scratch) -> std::path::PathBuf {
    let src = SkillsRepo::init(scratch.join("source"));
    let skill = |name: &str, text: &str| {
        src.write(&format!("skills/{name}/SKILL.md"), &format!("---\nname: {name}\ndescription: Asks\n---\n{text}"))
    };
    skill("deploy", "Use the `handoff` skill and the `not-here` skill.");
    src.write("skills/deploy/references/how.md", "Run the `/grilling` skill.");
    skill("grilling", "Use the `questions` skill, and then the `deploy` skill.");
    skill("questions", "Ask.");
    skill("unrelated", "Use the `other-thing` skill.");
    src.commit_all("skills");
    src.root().to_path_buf()
}
