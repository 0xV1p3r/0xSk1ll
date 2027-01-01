use sk1ll_core::harness_rename::{RenameIntent, RenameRequest};
use sk1ll_core::{Assignment, ItemId, MachineConfig};
use sk1ll_testkit::{Harness, Home, MachineToml, SkillsRepo, read, write};

#[test]
fn a_pending_rename_carries_assignment_toggles_and_reports_rules_still_routed_to_the_old_name() {
    let home = Home::new();
    let _entered = home.enter();
    let repo = SkillsRepo::new();
    let config = home.path().join("machine.toml");
    MachineToml::new().harness(Harness::copy("old", home.path().join("skills"))).write(&config);
    repo.write("instructions/routed.md", "---\nharnesses: [old]\n---\nKeep routing.\n");
    let file = home.path().join("assignment.json");
    let id: ItemId = "pdf-id".parse().unwrap();
    let mut assignment = Assignment::default();
    assignment.set_skill("old", &id, false);
    assignment.harnesses.get_mut("old").unwrap().new_rules_default = false;
    assignment.set_skill("new", &id, true);
    assignment.save(&file).unwrap();
    let state = home.state_dir();
    let request = RenameRequest { from: "old".into(), to: "new".into(), replace: false };
    let prepare = |request| RenameIntent::prepare(&state, &config, repo.root(), request, &assignment);
    assert!(prepare(request.clone()).unwrap_err().to_string().contains("use --replace"));
    let request = RenameRequest { replace: true, ..request };
    let intent = prepare(request.clone()).unwrap();
    assert_eq!(intent.routed_rules, ["routed"]);
    assert_eq!(prepare(request).unwrap().routed_rules, ["routed"], "asked again, it is the pending one");
    let other = RenameRequest { from: "old".into(), to: "third".into(), replace: false };
    assert!(prepare(other).unwrap_err().to_string().contains("finish the pending Harness rename"));
    // Loaded again, as after a restart.
    RenameIntent::load(&state, &config).unwrap().unwrap().apply(&config, &file).unwrap();
    let cfg = MachineConfig::load(&config).unwrap();
    assert_eq!(cfg.harnesses["new"].skills, Some(home.path().join("skills").to_string_lossy().into_owned()));
    assert!(!cfg.harnesses.contains_key("old"));
    let after = Assignment::load(&file).unwrap();
    assert!(!after.skill_enabled("new", Some(&id), &Default::default()) && !after.harness("new").new_rules_default);
    assert!(!after.harnesses.contains_key("old"));
    assert!(RenameIntent::load(&state, &config).unwrap().is_none());
    assert!(repo.read("instructions/routed.md").contains("harnesses: [old]"));
}

/// A hand edit of either file made while a rename is pending is never
/// replaced: the rename stays pending until the file is back.
#[test]
fn a_pending_rename_never_replaces_a_hand_edit() {
    let home = Home::new();
    let _entered = home.enter();
    let (config, file) = (home.path().join("machine.toml"), home.path().join("assignment.json"));
    MachineToml::new().harness(Harness::copy("old", home.path().join("skills"))).write(&config);
    let repo = home.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let mut assignment = Assignment::default();
    assignment.set_skill("old", &"pdf-id".parse().unwrap(), false);
    assignment.save(&file).unwrap();
    let state = home.state_dir();
    let request = RenameRequest { from: "old".into(), to: "new".into(), replace: false };
    let intent = RenameIntent::prepare(&state, &config, &repo, request, &assignment).unwrap();
    for path in [&config, &file] {
        let (initial, other) = (read(path), if path == &config { &file } else { &config });
        let untouched = read(other);
        let edited = if path == &config { format!("# my edit\n{initial}") } else { r#"{"harnesses":{}}"#.into() };
        write(path, &edited);
        assert!(intent.apply(&config, &file).unwrap_err().to_string().contains("changed during"));
        assert_eq!((read(path), read(other)), (edited, untouched));
        assert!(RenameIntent::load(&state, &config).unwrap().is_some());
        write(path, &initial);
    }
    intent.apply(&config, &file).unwrap();
    assert!(MachineConfig::load(&config).unwrap().harnesses.contains_key("new"));
    assert!(RenameIntent::load(&state, &config).unwrap().is_none());
}

/// A renamed preset becomes an instance of itself, and a renamed instance
/// stays one: the kind is kept, so Rules that name it still reach the
/// harness and aren't reported as routed to the old name.
#[test]
fn renaming_a_preset_or_an_instance_keeps_its_kind() {
    let home = Home::new();
    let _entered = home.enter();
    let repo = SkillsRepo::new();
    repo.write("instructions/claude.md", "---\nharnesses: [claude]\n---\nFor Claude Code.\n");
    repo.write("instructions/second.md", "---\nharnesses: [claude_2]\n---\nOnly the second.\n");
    let config = home.path().join("machine.toml");
    let at = |dir: &str| home.path().join(dir).to_string_lossy().into_owned();
    let (c1, c2, g) = (at("c1"), at("c2"), at("g"));
    // Preset detection reads the process HOME: every other preset is off.
    let others: String = sk1ll_core::machine::presets()
        .filter(|p| !["claude", "gemini"].contains(p))
        .map(|p| format!("[harnesses.{p}]\nenabled = false\n"))
        .collect();
    write(
        &config,
        &format!(
            "{others}[harnesses.claude]\nhome = {c1:?}\nmode = \"copy\"\n[harnesses.claude_2]\npreset = \"claude\"\nhome = \
             {c2:?}\n[harnesses.gemini]\nhome = {g:?}\n"
        ),
    );
    let state = home.state_dir();
    let file = home.path().join("assignment.json");
    let rename = |from: &str, to: &str| {
        let request = RenameRequest { from: from.into(), to: to.into(), replace: false };
        let intent = RenameIntent::prepare(&state, &config, repo.root(), request, &Assignment::default()).unwrap();
        intent.apply(&config, &file).unwrap();
        intent.routed_rules
    };
    assert!(rename("claude", "work").is_empty(), "`claude` still reaches it by kind");
    assert_eq!(rename("claude_2", "second"), ["second"], "named only by name");
    rename("gemini", "gem");
    let text = read(&config);
    assert!(
        text.contains(&format!("[harnesses.work]\npreset = \"claude\"\nhome = {c1:?}\nmode = \"copy\"\n")),
        "{text}"
    );
    assert!(text.contains(&format!("[harnesses.second]\npreset = \"claude\"\nhome = {c2:?}\n")), "{text}");
    let effective = MachineConfig::load(&config).unwrap().harnesses();
    assert_eq!(effective.keys().map(String::as_str).collect::<Vec<_>>(), ["gem", "second", "work"]);
    for (name, kind, home) in [("work", "claude", &c1), ("second", "claude", &c2), ("gem", "gemini", &g)] {
        assert_eq!(
            (effective[name].kind.as_deref(), effective[name].home.as_ref()),
            (Some(kind), Some(home)),
            "{name}"
        );
    }
    assert_eq!(effective["work"].skills, Some(format!("{c1}/skills")));
    assert_eq!(effective["work"].mode, sk1ll_core::LinkMode::Copy);
    // gemini synced only its instructions, and its instance does the same.
    assert_eq!(effective["gem"].skills, None);
    assert_eq!(effective["gem"].instructions, Some(format!("{g}/GEMINI.md")));
}
