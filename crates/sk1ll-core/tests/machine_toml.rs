//! `machine.toml`: what users write (every error they can hit), what
//! presets detection makes of it, and edits that keep their file.

use sk1ll_core::{Error, Harness, HarnessChange, HarnessOrigin, InstructionsFormat, LinkMode, MachineConfig, Result};
use sk1ll_core::{config_file::Snapshot, machine::MACHINE_FILE};
use sk1ll_testkit::{Home, child};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[test]
fn notification_preference_defaults_on_and_preserves_other_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("machine.toml");
    assert!(MachineConfig::load(&path).unwrap().notifications.enabled);
    std::fs::write(&path, "# keep this\nid = 'box'\n").unwrap();
    MachineConfig::set_notifications(&path, false).unwrap();
    assert!(!MachineConfig::load(&path).unwrap().notifications.enabled);
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.starts_with("# keep this\nid = 'box'"));
    MachineConfig::set_notifications(&path, true).unwrap();
    assert!(MachineConfig::load(&path).unwrap().notifications.enabled);
}

fn config(toml: &str) -> MachineConfig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, toml).unwrap();
    MachineConfig::load(&path).unwrap()
}

#[test]
fn detects_presets_by_home_dir() {
    let Some(_home) = isolated_home("detects_presets_by_home_dir", &[".claude", ".config/opencode"]) else { return };
    let eff = MachineConfig::default().effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["claude", "opencode"]);
    assert_eq!(eff["claude"].origin, HarnessOrigin::Detected);
    assert_eq!(eff["claude"].harness.instructions_format, InstructionsFormat::Rules);
    assert_eq!(eff["claude"].harness.skills.as_deref(), Some("~/.claude/skills"));
}

#[test]
fn entries_override_extend_and_disable() {
    let Some(_home) = isolated_home("entries_override_extend_and_disable", &[".claude", ".codex", ".gemini"]) else {
        return;
    };
    let cfg = config(
        r#"
        id = "workstation"
        [harnesses.claude]
        mode = "copy"
        instructions = ""
        [harnesses.codex]
        enabled = false
        [harnesses.agents]
        skills = "/opt/agents/skills"
        "#,
    );
    assert_eq!(cfg.id, "workstation");
    let eff = cfg.effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["agents", "claude", "gemini"]);
    let claude = &eff["claude"];
    assert_eq!(claude.origin, HarnessOrigin::Override);
    assert_eq!(claude.harness.mode, LinkMode::Copy);
    assert_eq!(claude.harness.skills.as_deref(), Some("~/.claude/skills"));
    assert_eq!(claude.harness.instructions, None);
    assert_eq!(eff["agents"].origin, HarnessOrigin::Local);
    assert_eq!(eff["agents"].harness.skills.as_deref(), Some("/opt/agents/skills"));
    assert_eq!(eff["gemini"].origin, HarnessOrigin::Detected);
}

#[test]
fn choices_list_disabled_presets_and_set_enabled_keeps_comments() {
    let Some(_home) =
        isolated_home("choices_list_disabled_presets_and_set_enabled_keeps_comments", &[".claude", ".codex"])
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sk1ll").join(MACHINE_FILE);
    MachineConfig::set_enabled(&path, "codex", false, Path::new("/nonexistent-repo")).unwrap();
    fs::write(&path, format!("# mine\nid = \"box\"\n{}", fs::read_to_string(&path).unwrap())).unwrap();
    let choices = MachineConfig::load(&path).unwrap().choices();
    let get = |name: &str| choices.iter().find(|c| c.name == name).unwrap().clone();
    assert!(get("claude").installed && get("claude").enabled);
    assert!(get("codex").installed && !get("codex").enabled);
    assert!(!get("gemini").installed && !get("gemini").enabled);
    assert_eq!(get("codex").harness.skills.as_deref(), Some("~/.codex/skills"));

    MachineConfig::set_enabled(&path, "codex", true, Path::new("/nonexistent-repo")).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# mine\nid = \"box\"\n"), "{text}");
    assert!(!text.contains("codex"), "{text}");
    assert!(MachineConfig::load(&path).unwrap().effective().contains_key("codex"));
    assert!(!path.with_extension("toml.tmp").exists());

    fs::write(&path, "[harnesses.agents]\nskills = \"/opt/s\"\n").unwrap();
    MachineConfig::set_enabled(&path, "agents", false, Path::new("/nonexistent-repo")).unwrap();
    MachineConfig::set_enabled(&path, "agents", true, Path::new("/nonexistent-repo")).unwrap();
    let cfg = MachineConfig::load(&path).unwrap();
    assert_eq!(cfg.harnesses["agents"].skills.as_deref(), Some("/opt/s"));
    // Turning one on checks where it syncs, the skills repo included.
    fs::write(&path, "[harnesses.agents]\nskills = \"/opt/repo/skills\"\nenabled = false\n").unwrap();
    let error = MachineConfig::set_enabled(&path, "agents", true, Path::new("/opt/repo")).unwrap_err().to_string();
    assert!(error.contains("overlaps the skills repo"), "{error}");
    assert!(fs::read_to_string(&path).unwrap().contains("enabled = false"));
    assert_eq!(cfg.harnesses["agents"].enabled, None);
}

#[test]
fn harness_changes_keep_the_file_and_write_only_what_differs() {
    let Some(_home) = isolated_home("harness_changes_keep_the_file_and_write_only_what_differs", &[".codex"]) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, "# mine\nid = \"box\" # stays\n").unwrap();
    let edit = |change: HarnessChange| edit(&path, change);
    let set = |name: &str, harness: Harness| HarnessChange::Set { name: name.into(), harness };

    // A custom harness writes its paths and non-default keys.
    let custom = Harness {
        skills: Some("~/.agents/skills".into()),
        instructions: Some("/opt/agents/rules".into()),
        instructions_format: InstructionsFormat::Rules,
        mode: LinkMode::Symlink,
        ..Harness::default()
    };
    let (text, cfg) = edit(set("agents", custom.clone())).unwrap();
    assert!(text.starts_with("# mine\nid = \"box\" # stays\n"), "{text}");
    assert!(!text.contains("mode"), "{text}");
    assert_eq!(cfg.choices().into_iter().find(|c| c.name == "agents").unwrap().harness, custom);

    // A preset gets only its differences; the same settings drop the entry.
    let mut codex = preset_harness("codex");
    codex.instructions = None;
    let (text, _) = edit(set("codex", codex)).unwrap();
    assert!(text.contains("[harnesses.codex]\ninstructions = \"\"\n"), "{text}");
    let (text, _) = edit(set("codex", preset_harness("codex"))).unwrap();
    assert!(!text.contains("codex"), "{text}");

    // Enabling a preset that isn't installed includes it explicitly.
    let (_, cfg) = edit(HarnessChange::Enable { name: "gemini".into() }).unwrap();
    assert!(cfg.effective().contains_key("gemini"));
    let (_, cfg) = edit(HarnessChange::Disable { name: "gemini".into() }).unwrap();
    assert!(!cfg.effective().contains_key("gemini"));
    let (_, cfg) = edit(HarnessChange::Remove { name: "agents".into() }).unwrap();
    assert!(!cfg.harnesses.contains_key("agents"));
}

/// Makes `change` to the `machine.toml` at `path` with `home` as home.
fn edit(path: &Path, change: HarnessChange) -> Result<(String, MachineConfig)> {
    let snapshot = Snapshot::take(path)?;
    let edit = MachineConfig::edit(&snapshot, &change, &path.with_file_name("sk1ll-repo"))?;
    edit.write(&snapshot)?;
    Ok((edit.text, edit.config))
}

/// Preset detection reads the process HOME. Give each case its own in a child.
fn isolated_home(test: &str, dirs: &[&str]) -> Option<PathBuf> {
    if let Some(home) = child::dir() {
        for dir in dirs {
            fs::create_dir_all(home.join(dir)).unwrap();
        }
        return Some(home);
    }
    let home = Home::new();
    let out = home.apply(&mut child::command(test, home.path())).output().unwrap();
    let result = sk1ll_testkit::text(&out);
    assert!(out.status.success() && result.contains("1 passed"), "{result}");
    None
}

#[test]
fn opt_in_presets_stay_off_on_an_upgraded_machine() {
    let Some(_home) =
        isolated_home("opt_in_presets_stay_off_on_an_upgraded_machine", &[".claude", ".gemini", ".kiro", ".cursor"])
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    // A 0.1.0 machine.toml.
    fs::write(&path, "id = \"box\"\n[harnesses.codex]\nenabled = false\n").unwrap();
    let cfg = MachineConfig::load(&path).unwrap();
    let eff = cfg.effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["claude", "gemini"]);
    assert_eq!(eff["gemini"].harness.skills, None, "gemini syncs only its instructions, as before");
    let choices = cfg.choices();
    let get = |name: &str| choices.iter().find(|c| c.name == name).unwrap().clone();
    assert!(get("kiro").installed && !get("kiro").enabled && get("kiro").available);
    assert_eq!(get("kiro").harness.skills.as_deref(), Some("~/.kiro/skills"), "what enabling it syncs into");
    assert!(get("gemini").enabled && get("gemini").available);
    assert!(get("claude").enabled && !get("claude").available);
    assert!(!get("copilot").installed && !get("copilot").enabled);

    // Opting in is written explicitly, and stays so.
    edit(&path, HarnessChange::Enable { name: "kiro".into() }).unwrap();
    edit(&path, HarnessChange::Enable { name: "gemini".into() }).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("[harnesses.kiro]\nenabled = true\n"), "{text}");
    assert!(text.contains("[harnesses.gemini]\nskills = \"~/.gemini/skills\"\n"), "{text}");
    let eff = MachineConfig::load(&path).unwrap().effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["claude", "gemini", "kiro"]);
    assert_eq!(eff["gemini"].harness.skills.as_deref(), Some("~/.gemini/skills"));
    assert_eq!(eff["kiro"].harness.instructions.as_deref(), Some("~/.kiro/steering"));
    // Off again, and on: the entry says so each time.
    edit(&path, HarnessChange::Disable { name: "kiro".into() }).unwrap();
    assert!(!MachineConfig::load(&path).unwrap().effective().contains_key("kiro"));

    // Without machine.toml at all, the same.
    let bare = tempfile::tempdir().unwrap();
    let eff = MachineConfig::load(&bare.path().join(MACHINE_FILE)).unwrap().effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["claude", "gemini"]);
}

#[test]
fn first_run_setup_enables_the_opt_in_presets_it_finds() {
    let Some(_home) = isolated_home(
        "first_run_setup_enables_the_opt_in_presets_it_finds",
        &[".claude", ".gemini", ".kiro", ".cursor"],
    ) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    // Setup turned cursor off; the listing shows the rest as setup leaves them, writing nothing.
    MachineConfig::set_enabled(&path, "cursor", false, Path::new("/nonexistent-repo")).unwrap();
    let before = fs::read_to_string(&path).unwrap();
    let repo = dir.path().join("repo");
    let listed = MachineConfig::setup_choices(&path, &repo).unwrap();
    let on: Vec<_> = listed.iter().filter(|c| c.enabled).map(|c| c.name.as_str()).collect();
    assert_eq!(on, ["claude", "gemini", "kiro"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), before, "listing writes nothing");

    assert!(MachineConfig::adopt_detected_presets(&path, &repo).unwrap().is_empty());
    let text = fs::read_to_string(&path).unwrap();
    let eff = MachineConfig::load(&path).unwrap().effective();
    assert_eq!(eff.keys().collect::<Vec<_>>(), ["claude", "gemini", "kiro"], "{text}");
    assert_eq!(eff["gemini"].harness.skills.as_deref(), Some("~/.gemini/skills"));
    assert!(text.contains("[harnesses.cursor]\nenabled = false\n"), "{text}");
    // Taken up once: running it again changes nothing.
    MachineConfig::adopt_detected_presets(&path, &repo).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn setup_skips_adoption_when_destinations_overlap_harnesses_or_repo() {
    let Some(_home) = isolated_home(
        "setup_skips_adoption_when_destinations_overlap_harnesses_or_repo",
        &[".kiro", ".cursor", ".roo"],
    ) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, "[harnesses.local]\nskills = '~/.kiro/skills/nested'\n").unwrap();
    let repo = _home.join(".cursor/skills/repo");
    let choices = MachineConfig::setup_choices(&path, &repo).unwrap();
    let warning = |name| choices.iter().find(|choice| choice.name == name).unwrap().setup_warning.as_deref();
    assert_eq!(warning("kiro"), Some("not enabled: overlaps local"));
    assert_eq!(warning("cursor"), Some("not enabled: overlaps the skills repo"));
    assert_eq!(
        MachineConfig::adopt_detected_presets(&path, &repo).unwrap(),
        ["cursor: not enabled: overlaps the skills repo", "kiro: not enabled: overlaps local"]
    );
    let effective = MachineConfig::load(&path).unwrap().effective();
    assert_eq!(effective.keys().map(String::as_str).collect::<Vec<_>>(), ["local", "roo"]);
}

#[test]
fn a_custom_harness_named_like_an_opt_in_preset_keeps_its_paths() {
    let Some(_home) = isolated_home("a_custom_harness_named_like_an_opt_in_preset_keeps_its_paths", &[".kiro"]) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, "[harnesses.kiro]\nenabled = true\nskills = \"/my/skills\"\n").unwrap();
    let own = Harness { skills: Some("/my/skills".into()), ..Harness::default() };
    let cfg = MachineConfig::load(&path).unwrap();
    let eff = cfg.effective();
    assert_eq!(eff["kiro"].origin, HarnessOrigin::Local);
    assert_eq!(eff["kiro"].harness, own);
    let choices = cfg.choices();
    assert_eq!(choices.iter().filter(|c| c.name == "kiro").count(), 1);
    assert!(choices.iter().any(|c| c.name == "kiro" && !c.preset && c.enabled));
    // First-run setup leaves it alone.
    let before = fs::read(&path).unwrap();
    MachineConfig::adopt_detected_presets(&path, &dir.path().join("repo")).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);

    // Off and on again: still exactly its own paths.
    edit(&path, HarnessChange::Disable { name: "kiro".into() }).unwrap();
    let (_, cfg) = edit(&path, HarnessChange::Enable { name: "kiro".into() }).unwrap();
    assert_eq!(cfg.effective()["kiro"].harness, own);
    // Editing it keeps it custom: nothing of the preset comes in.
    let (_, cfg) = edit(
        &path,
        HarnessChange::Set {
            name: "kiro".into(),
            harness: Harness { skills: Some("/opt/kiro2".into()), mode: LinkMode::Copy, ..Harness::default() },
        },
    )
    .unwrap();
    assert_eq!(cfg.effective()["kiro"].harness.instructions, None);
    // Removing it leaves the preset available, still off.
    let (_, cfg) = edit(&path, HarnessChange::Remove { name: "kiro".into() }).unwrap();
    assert!(!cfg.effective().contains_key("kiro"));
    assert!(cfg.choices().iter().any(|c| c.name == "kiro" && c.preset && c.available));
}

#[test]
fn an_opt_in_preset_with_paths_of_its_own_reads_the_same_when_off() {
    let Some(_home) = isolated_home("an_opt_in_preset_with_paths_of_its_own_reads_the_same_when_off", &[".kiro"])
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let mut kiro = preset_harness("kiro");
    kiro.skills = Some("/opt/kiro-skills".into());
    // Setting it takes it up, written out in full.
    let (_, cfg) = edit(&path, HarnessChange::Set { name: "kiro".into(), harness: kiro.clone() }).unwrap();
    assert_eq!(cfg.effective()["kiro"].harness, kiro);
    edit(&path, HarnessChange::Disable { name: "kiro".into() }).unwrap();
    let (_, cfg) = edit(&path, HarnessChange::Enable { name: "kiro".into() }).unwrap();
    assert_eq!(cfg.effective()["kiro"].harness, kiro);
}

#[test]
fn setting_never_switches_off_a_harness_that_was_on() {
    // Not installed here, so on only through its entry.
    let Some(_home) = isolated_home("setting_never_switches_off_a_harness_that_was_on", &[]) else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, "[harnesses.codex]\nmode = \"symlink\"\n[harnesses.kiro]\nenabled = true\nmode = \"symlink\"\n")
        .unwrap();
    for name in ["codex", "kiro"] {
        let set = HarnessChange::Set { name: name.into(), harness: preset_harness(name) };
        let (text, cfg) = edit(&path, set).unwrap();
        assert!(cfg.effective().contains_key(name), "{name}: {text}");
        assert!(text.contains(&format!("[harnesses.{name}]\nenabled = true\n")), "{name}: {text}");
    }
}

#[test]
fn setting_a_preset_value_again_drops_the_override() {
    let Some(_home) = isolated_home("setting_a_preset_value_again_drops_the_override", &[".claude"]) else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let set = |harness: Harness| HarnessChange::Set { name: "claude".into(), harness };
    let mut claude = preset_harness("claude");
    claude.mode = LinkMode::Copy;
    claude.instructions_format = InstructionsFormat::Block;
    claude.instructions = Some("~/.claude/CLAUDE.md".into());
    let (text, _) = edit(&path, set(claude.clone())).unwrap();
    assert!(text.contains("mode = \"copy\"") && text.contains("instructions_format = \"block\""), "{text}");
    claude.mode = LinkMode::Symlink;
    let (text, _) = edit(&path, set(claude.clone())).unwrap();
    assert!(!text.contains("mode"), "{text}");
    let (text, cfg) = edit(&path, set(preset_harness("claude"))).unwrap();
    assert!(!text.contains("claude"), "{text}");
    assert_eq!(cfg.effective()["claude"].origin, HarnessOrigin::Detected);
}

#[cfg(unix)]
#[test]
fn paths_are_checked_where_they_lead() {
    let Some(_home) = isolated_home("paths_are_checked_where_they_lead", &[".claude"]) else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let t = dir.path();
    fs::create_dir_all(t.join("s/inner")).unwrap();
    std::os::unix::fs::symlink(&_home, t.join("home-alias")).unwrap();
    std::os::unix::fs::symlink(t.join("s"), t.join("alias")).unwrap();
    let p = |rel: &str| Some(t.join(rel).to_string_lossy().into_owned());
    let set = |name: &str, skills: Option<String>, instructions: Option<String>| HarnessChange::Set {
        name: name.into(),
        harness: Harness { skills, instructions, ..Harness::default() },
    };
    edit(&path, set("a", p("s"), None)).unwrap();
    let refused = [
        set("x", Some("~/alias/../x".into()), None),
        set("x", p("s/../x"), None),
        set("x", p("home-alias"), None),
        set("x", Some("/".into()), None),
        // Nested in another harness's location, either way, or by an alias.
        set("x", p("s/inner"), None),
        set("x", Some(t.to_string_lossy().into_owned()), None),
        set("x", None, p("s/AGENTS.md")),
        set("x", p("alias/inner"), None),
        set("x", p("alias"), None),
        // Or within one harness.
        set("x", p("y"), p("y/AGENTS.md")),
        set("x", Some("~/.claude/skills/x".into()), None),
    ];
    for change in refused {
        assert!(edit(&path, change.clone()).is_err(), "{change:?}");
    }
    edit(&path, set("x", p("y/skills"), p("y/AGENTS.md"))).unwrap();

    // An entry written by hand is checked again whenever it is turned
    // on, but can always be turned off or removed.
    fs::write(&path, format!("[harnesses.bad]\nskills = {:?}\nenabled = false\n", t.join("s/../s/x"))).unwrap();
    assert!(edit(&path, HarnessChange::Enable { name: "bad".into() }).is_err());
    edit(&path, HarnessChange::Disable { name: "bad".into() }).unwrap();
    edit(&path, HarnessChange::Remove { name: "bad".into() }).unwrap();
    // So is a preset reset to paths that now overlap another harness.
    fs::write(
        &path,
        format!("[harnesses.claude]\nskills = {:?}\n[harnesses.mine]\nskills = \"~/.claude/skills\"\n", t.join("c")),
    )
    .unwrap();
    assert!(edit(&path, HarnessChange::Remove { name: "claude".into() }).is_err());
}

/// Sets `name` as an instance of `kind` in `home`.
fn instance(name: &str, kind: &str, home: &str) -> HarnessChange {
    let skills = Some("/opt/skills".into());
    let harness = Harness { kind: Some(kind.into()), home: Some(home.into()), skills, ..Harness::default() };
    HarnessChange::Set { name: name.into(), harness }
}

fn preset_harness(name: &str) -> Harness {
    MachineConfig::default().choices().into_iter().find(|choice| choice.name == name).unwrap().harness
}

/// A missing file is this host with no harness entries; anything but a
/// regular file of known keys is refused, naming the file.
#[test]
fn machine_toml_reports_malformed_fields_at_the_config_path() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(MACHINE_FILE);
    let missing = MachineConfig::load(&path).unwrap();
    assert!(!missing.id.is_empty() && missing.harnesses.is_empty());
    #[cfg(unix)]
    {
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(MachineConfig::load(&path).unwrap_err().to_string().contains("not a regular file"));
        fs::remove_file(&path).unwrap();
    }
    for (text, detail) in [
        ("id = 17", "expected a string"),
        ("extra = true", "unknown field"),
        ("[notifications]\nenabled = 'yes'", "expected a boolean"),
        ("[notifications]\nother = true", "unknown field"),
        ("[harnesses.h]\nmode = 'link'", "unknown variant"),
        ("[harnesses.h]\ninstructions_format = 'file'", "unknown variant"),
        ("[harnesses.h]\nenabled = 1", "expected a boolean"),
        ("[harnesses.h]\nskill = '/tmp/skills'", "unknown field"),
        ("harnesses = []", "expected a map"),
        ("[harnesses.h]\npreset = 'nope'", "no preset `nope`"),
        ("[harnesses.claude]\npreset = 'codex'", "its `preset` can only be `claude`"),
        ("[harnesses.h]\nhome = '~/.h'", "`home` needs `preset`"),
        ("[harnesses.h]\npreset = 'claude'\nhome = ''", "`home` must be a directory path"),
        ("[harnesses.h]\npreset = 'claude'\nhome = '.h'", "`home` must be a directory path"),
        ("[harnesses.h]\npreset = 'claude'\nhome = '~/'", "`home` must be a directory path"),
        ("[harnesses.h]\npreset = 'claude'\nhome = '//'", "`home` must be a directory path"),
        ("[harnesses.h]\npreset = 'claude'\nhome = '~/a/../b'", "`home` must be a directory path"),
        ("[harnesses.claude]\nhome = ' ~/.c'", "`home` must be a directory path"),
    ] {
        fs::write(&path, text).unwrap();
        let error = MachineConfig::load(&path).unwrap_err();
        assert!(
            matches!(error, Error::Parse { path: ref at, ref message } if at == &path && message.contains(detail)),
            "{text}: {error}"
        );
    }
}

#[test]
fn invalid_harness_edits_name_the_problem_and_preserve_machine_toml() {
    let Some(home) = isolated_home("invalid_harness_edits_name_the_problem_and_preserve_machine_toml", &[]) else {
        return;
    };
    let repo = home.join("repo");
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(MACHINE_FILE);
    let before = "# mine\nid = 'box'\n";
    fs::write(&path, before).unwrap();
    let put = |name: &str, skills: Option<&str>| HarnessChange::Set {
        name: name.into(),
        harness: Harness { skills: skills.map(str::to_string), ..Harness::default() },
    };
    for (edit, detail) in [
        (put("Bad Name", Some("/somewhere")), "invalid harness name"),
        (put("work", None), "needs a skills directory, an instructions path or both"),
        (put("work", Some(" /home/skills")), "must be a plain path without surrounding spaces"),
        (put("work", Some("a/b")), "must be absolute or start with"),
        (put("work", Some("~/a/../b")), "must not contain"),
        (put("work", Some("~/")), "must not be the home directory"),
        (HarnessChange::Enable { name: "absent".into() }, "no harness `absent`"),
        (HarnessChange::Disable { name: "absent".into() }, "no harness `absent`"),
        (HarnessChange::Remove { name: "absent".into() }, "doesn't exist; nothing to remove"),
        (HarnessChange::Remove { name: "codex".into() }, "uses the built-in preset already"),
        (instance("work", "nope", "~/.work"), "no preset `nope`"),
        (instance("codex", "claude", "~/.work"), "can't be an instance of `claude`"),
        (instance("work", "claude", "~/"), "must not be the home directory"),
        (instance("work", "claude", "~/a/../b"), "must not contain"),
        (instance("work", "claude", "work"), "must be absolute or start with"),
        // Nothing syncs into the skills repo.
        (put("work", Some("~/repo/skills")), "overlaps the skills repo"),
        (
            HarnessChange::Set {
                name: "work".into(),
                harness: Harness { home: Some("~/.work".into()), skills: Some("/s".into()), ..Harness::default() },
            },
            "needs a preset",
        ),
    ] {
        let error = MachineConfig::write_change(&path, &edit, &repo).unwrap_err();
        assert!(error.to_string().contains(detail), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }
}

/// `preset` and `home`: an instance of a preset gets the preset's settings
/// under its own config directory, the paths derived rather than written, so
/// changes to the preset's defaults keep applying. `home` alone re-roots a
/// preset itself.
#[test]
fn preset_instances_derive_their_settings_from_the_preset_under_their_home() {
    let Some(_home) = isolated_home(
        "preset_instances_derive_their_settings_from_the_preset_under_their_home",
        &[".claude", ".codex"],
    ) else {
        return;
    };
    let cfg = config(
        r#"
        [harnesses.claude_2]
        preset = "claude"
        home = "~/.claude_2"
        [harnesses.claude_3]
        preset = "claude"
        home = "/opt/claude_3/"
        mode = "copy"
        instructions = ""
        [harnesses.gemini_2]
        preset = "gemini"
        home = "~/.gemini_2"
        [harnesses.gemini_3]
        preset = "gemini"
        home = "~/.gemini_3"
        skills = ""
        [harnesses.kiro_2]
        preset = "kiro"
        home = "~/.kiro_2"
        [harnesses.codex_2]
        preset = "codex"
        [harnesses.codex]
        enabled = false
        [harnesses.opencode]
        home = "~/.opencode"
        [harnesses.off]
        preset = "amp"
        home = "~/.amp_off"
        enabled = false
        "#,
    );
    let eff = cfg.effective();
    use InstructionsFormat::{Block, Rules};
    use LinkMode::{Copy, Symlink};
    /// Name, kind, home, skills, instructions, format, mode, origin.
    type Row<'a> =
        (&'a str, &'a str, &'a str, Option<&'a str>, Option<&'a str>, InstructionsFormat, LinkMode, HarnessOrigin);
    #[rustfmt::skip]
    let rows: [Row; 8] = [
        ("claude", "claude", "~/.claude", Some("~/.claude/skills"), Some("~/.claude/rules"), Rules, Symlink, HarnessOrigin::Detected),
        ("claude_2", "claude", "~/.claude_2", Some("~/.claude_2/skills"), Some("~/.claude_2/rules"), Rules, Symlink, HarnessOrigin::Local),
        ("claude_3", "claude", "/opt/claude_3/", Some("/opt/claude_3/skills"), None, Rules, Copy, HarnessOrigin::Local),
        // An instance's entry is explicit, so gemini's opt-in skills directory comes with it.
        ("gemini_2", "gemini", "~/.gemini_2", Some("~/.gemini_2/skills"), Some("~/.gemini_2/GEMINI.md"), Block, Symlink, HarnessOrigin::Local),
        ("gemini_3", "gemini", "~/.gemini_3", None, Some("~/.gemini_3/GEMINI.md"), Block, Symlink, HarnessOrigin::Local),
        // So is an opt-in preset's.
        ("kiro_2", "kiro", "~/.kiro_2", Some("~/.kiro_2/skills"), Some("~/.kiro_2/steering"), Rules, Copy, HarnessOrigin::Local),
        ("codex_2", "codex", "~/.codex", Some("~/.codex/skills"), Some("~/.codex/AGENTS.md"), Block, Copy, HarnessOrigin::Local),
        ("opencode", "opencode", "~/.opencode", Some("~/.opencode/skill"), Some("~/.opencode/AGENTS.md"), Block, Symlink, HarnessOrigin::Override),
    ];
    let mut names = rows.map(|r| r.0);
    names.sort();
    assert_eq!(eff.keys().map(String::as_str).collect::<Vec<_>>(), names);
    for (name, kind, home, skills, instructions, format, mode, origin) in rows {
        let want = Harness {
            kind: Some(kind.into()),
            home: Some(home.into()),
            skills: skills.map(Into::into),
            instructions: instructions.map(Into::into),
            instructions_format: format,
            mode,
        };
        assert_eq!(eff[name].harness, want, "{name}");
        assert_eq!(eff[name].origin, origin, "{name}");
    }
    let choices = cfg.choices();
    let choice = |name: &str| choices.iter().find(|c| c.name == name).unwrap();
    assert!(!choice("claude_2").preset && choice("claude_2").configured && choice("claude_2").enabled);
    assert_eq!(choice("off").harness.kind.as_deref(), Some("amp"));
    assert!(!choice("off").enabled);
    assert!(choice("opencode").preset, "re-rooted, still the preset");
    // A custom harness has no kind.
    let custom = config("[harnesses.agents]\nskills = \"/opt/agents\"\n").effective();
    assert_eq!((custom["agents"].harness.kind.as_deref(), custom["agents"].harness.home.as_deref()), (None, None));
}

/// Adding an instance (an `add` change, derived as `rebased` derives it)
/// writes `preset` and `home` and nothing it derives; its locations are
/// checked against every other harness like any.
#[test]
fn adding_a_preset_instance_writes_only_what_it_doesnt_derive() {
    let Some(_home) = isolated_home("adding_a_preset_instance_writes_only_what_it_doesnt_derive", &[".claude"]) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let added = |name: &str, kind: &str, home: &str| edit(&path, add(name, Some(kind), Some(home)));
    let (text, cfg) = added("claude_2", "claude", "~/.claude_2").unwrap();
    assert_eq!(text, "[harnesses.claude_2]\npreset = \"claude\"\nhome = \"~/.claude_2\"\n");
    assert_eq!(cfg.effective()["claude_2"].harness.skills.as_deref(), Some("~/.claude_2/skills"));
    // Overrides on top are written as for a preset, and setting them back drops them.
    let mut copy = cfg.effective()["claude_2"].harness.clone();
    copy.mode = LinkMode::Copy;
    let copy_mode = HarnessChange::Add {
        name: "claude_2".into(),
        preset: None,
        home: None,
        skills: None,
        instructions: None,
        instructions_format: None,
        mode: Some(LinkMode::Copy),
    };
    let (text, _) = edit(&path, copy_mode).unwrap();
    assert!(text.ends_with("home = \"~/.claude_2\"\nmode = \"copy\"\n"), "{text}");
    copy.mode = LinkMode::Symlink;
    let (text, _) = edit(&path, HarnessChange::Set { name: "claude_2".into(), harness: copy }).unwrap();
    assert!(!text.contains("mode"), "{text}");

    // Two instances in one home, or one in the preset's own, overlap.
    for home in ["~/.claude_2", "~/.claude"] {
        let error = added("claude_3", "claude", home).unwrap_err().to_string();
        assert!(error.contains("overlaps"), "{home}: {error}");
    }
    // Disabled, one may take its place; enabling it again is refused.
    edit(&path, HarnessChange::Disable { name: "claude_2".into() }).unwrap();
    added("claude_3", "claude", "~/.claude_2").unwrap();
    assert!(
        edit(&path, HarnessChange::Enable { name: "claude_2".into() }).unwrap_err().to_string().contains("overlaps")
    );
    // `home` alone re-roots the preset itself.
    let moved = MachineConfig::load(&path).unwrap().rebased("claude", None, Some("~/.config/claude")).unwrap();
    let (text, cfg) = edit(&path, HarnessChange::Set { name: "claude".into(), harness: moved }).unwrap();
    assert!(text.contains("[harnesses.claude]\nhome = \"~/.config/claude\"\n"), "{text}");
    assert_eq!(cfg.effective()["claude"].harness.instructions.as_deref(), Some("~/.config/claude/rules"));
}

/// `sk1ll harnesses add <name>`: an `add` change with only `preset` and `home`.
fn add(name: &str, preset: Option<&str>, home: Option<&str>) -> HarnessChange {
    HarnessChange::Add {
        name: name.into(),
        preset: preset.map(Into::into),
        home: home.map(Into::into),
        skills: None,
        instructions: None,
        instructions_format: None,
        mode: None,
    }
}

/// One rule names a preset instance and one derivation roots it, whether
/// an environment variable points at it or the user chose its home: the
/// directory's name without leading dots, lowercased, other characters as
/// `-`, at most 64; else (empty, a preset's name, or taken) `<kind>-<n>`.
/// What the suggestion derives is what the `add` change writes; its
/// overlaps are checked by the change.
#[test]
fn instances_are_named_and_derived_by_one_rule() {
    let Some(home) = isolated_home("instances_are_named_and_derived_by_one_rule", &[".claude", ".claude_2"]) else {
        return;
    };
    let choices = config("[harnesses.claude_3]\npreset = \"claude\"\nhome = \"~/.claude-3\"\n").choices();
    let long = format!("~/.{}", "a".repeat(80));
    for (kind, dir, name) in [
        ("claude", "~/.claude_2", "claude_2"),
        ("claude", "~/.claude_2/", "claude_2"),
        ("codex", "~/.Codex Work", "codex-work"),
        ("codex", "/opt/Tools/Codex@Home", "codex-home"),
        ("copilot", "~/..hidden.d", "hidden-d"),
        ("claude", "~/.Über", "ber"),
        ("claude", "~/...", "claude-2"),
        ("claude", long.as_str(), &"a".repeat(64)),
        // A preset's name, or one a harness has, falls back to the preset's.
        ("claude", "~/work/codex", "claude-2"),
        ("claude", "~/.claude_3", "claude-2"),
    ] {
        let suggested = sk1ll_core::machine::suggest_instance(&choices, kind, dir).unwrap();
        assert_eq!(suggested.name, name, "{dir}");
        let home = dir.trim_end_matches('/');
        assert_eq!(suggested.harness, sk1ll_core::machine::preset_instance(kind, Some(home)).unwrap(), "{dir}");
    }
    // The next free number.
    let taken = config("[harnesses.claude-2]\npreset = \"claude\"\nhome = \"~/x\"\n").choices();
    assert_eq!(sk1ll_core::machine::suggest_instance(&taken, "claude", "~/work/claude").unwrap().name, "claude-3");
    for (kind, dir, error) in
        [("nope", "~/.x", "no preset `nope`"), ("claude", "relative", "absolute"), ("claude", "~/a/../b", "..")]
    {
        let refused = sk1ll_core::machine::suggest_instance(&choices, kind, dir).unwrap_err().to_string();
        assert!(refused.contains(error), "{dir}: {refused}");
    }
    // A variable pointing at the same directory offers it under the same name and settings, spelled as the
    // variable is: absolute.
    let at = home.join(".claude_2").into_os_string();
    let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| {
        (var == "CLAUDE_CONFIG_DIR").then(|| at.clone())
    });
    let absolute = sk1ll_core::machine::suggest_instance(&choices, "claude", at.to_str().unwrap()).unwrap();
    assert_eq!((&found[0].name, &found[0].harness), (&absolute.name, &absolute.harness));
    let suggested = sk1ll_core::machine::suggest_instance(&choices, "claude", "~/.claude_2").unwrap();
    assert_eq!(suggested.name, absolute.name);
    // Added as suggested, the change writes `preset` and `home`, and syncs where the suggestion said.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, "[harnesses.claude_3]\npreset = \"claude\"\nhome = \"~/.claude-3\"\n").unwrap();
    let (text, cfg) = edit(&path, add(&suggested.name, Some("claude"), Some("~/.claude_2"))).unwrap();
    assert!(text.ends_with("[harnesses.claude_2]\npreset = \"claude\"\nhome = \"~/.claude_2\"\n"), "{text}");
    assert_eq!(cfg.effective()[&suggested.name].harness, suggested.harness);
    // Settings given replace what it derives; a path of "" is none.
    let overrides = HarnessChange::Add {
        name: "claude_2".into(),
        preset: None,
        home: None,
        skills: Some(String::new()),
        instructions: Some("~/.claude_2/CLAUDE.md".into()),
        instructions_format: Some(InstructionsFormat::Block),
        mode: None,
    };
    let (_, cfg) = edit(&path, overrides).unwrap();
    let h = &cfg.effective()["claude_2"].harness;
    assert_eq!((h.skills.as_deref(), h.instructions.as_deref()), (None, Some("~/.claude_2/CLAUDE.md")));
    assert_eq!((h.kind.as_deref(), h.home.as_deref()), (Some("claude"), Some("~/.claude_2")));
    // Overlapping an existing harness is refused by the change, whatever it is named.
    let error = edit(&path, add("other", Some("claude"), Some("~/.claude-3"))).unwrap_err().to_string();
    assert!(error.contains("overlaps"), "{error}");
    let error = edit(&path, add("x", Some("nope"), Some("~/.x"))).unwrap_err().to_string();
    assert!(error.contains("no preset `nope`"), "{error}");
    assert!(!fs::read_to_string(&path).unwrap().contains("other"));
}

/// A new instance starts from its preset as this machine has it, moved to
/// its home: a path inside the preset's home moves with it, one outside it
/// (or none) is the preset's own layout under the new home. Inside is
/// decided where the paths lead, so `~/` and the absolute path of the same
/// directory are one spelling. The mode is the preset's as this machine has
/// it, and so is the instructions format of moved instructions; fallen-back
/// instructions take the preset's own format. The suggestion, a candidate in
/// that home (spelled absolute, as the variable was) and the `add` change
/// all derive it so.
#[test]
fn a_new_instance_starts_from_the_preset_as_this_machine_has_it() {
    let Some(home) =
        isolated_home("a_new_instance_starts_from_the_preset_as_this_machine_has_it", &[".claude", ".claude-work"])
    else {
        return;
    };
    let abs = home.to_str().unwrap();
    let block = (InstructionsFormat::Block, LinkMode::Copy);
    let preset = (InstructionsFormat::Rules, LinkMode::Symlink);
    let copy = (InstructionsFormat::Rules, LinkMode::Copy);
    // The preset's entry, then the instance's skills, instructions, format and mode.
    type Row<'a> = (String, Option<&'a str>, Option<&'a str>, (InstructionsFormat, LinkMode));
    let rows: Vec<Row> = vec![
        (String::new(), Some("~/.claude-work/skills"), Some("~/.claude-work/rules"), preset),
        // A subpath of its own moves with the home.
        (
            "skills = '~/.claude/team-skills'".into(),
            Some("~/.claude-work/team-skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        // Spelled absolute while the home is `~/`, or the other way round: still inside.
        (
            format!("skills = '{abs}/.claude/team-skills'"),
            Some("~/.claude-work/team-skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        (
            format!("home = '{abs}/.claude'\nskills = '~/.claude/team-skills'"),
            Some("~/.claude-work/team-skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        (
            format!("home = '{abs}/.claude/'\ninstructions = '~/.claude/./CLAUDE.md'\ninstructions_format = 'block'"),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/CLAUDE.md"),
            (InstructionsFormat::Block, LinkMode::Symlink),
        ),
        // A sibling whose name starts like the home is outside it.
        (
            "skills = '~/.claude-team/skills'".into(),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        // Outside the preset's home, or none: the preset's layout.
        (
            "instructions = '~/.config/claude/rules'".into(),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        ("skills = ''".into(), Some("~/.claude-work/skills"), Some("~/.claude-work/rules"), preset),
        (
            "instructions = '~/.claude/CLAUDE.md'\ninstructions_format = 'block'\nmode = 'copy'".into(),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/CLAUDE.md"),
            block,
        ),
        // Instructions that fall back are the preset's rules directory, in its format; the mode still carries over.
        (
            "instructions = '/opt/shared/CLAUDE.md'\ninstructions_format = 'block'\nmode = 'copy'".into(),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/rules"),
            copy,
        ),
        (
            "instructions = ''\ninstructions_format = 'block'".into(),
            Some("~/.claude-work/skills"),
            Some("~/.claude-work/rules"),
            preset,
        ),
        // A re-rooted preset moves from where it is.
        (
            "home = '~/.config/claude'\nskills = '~/.config/claude/s'".into(),
            Some("~/.claude-work/s"),
            Some("~/.claude-work/rules"),
            preset,
        ),
    ];
    for (entry, skills, instructions, (format, mode)) in rows {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MACHINE_FILE);
        fs::write(&path, format!("[harnesses.claude]\n{entry}\n")).unwrap();
        let choices = MachineConfig::load(&path).unwrap().choices();
        let expected = |spelled: &dyn Fn(&str) -> String| Harness {
            kind: Some("claude".into()),
            home: Some(spelled("~/.claude-work")),
            skills: skills.map(spelled),
            instructions: instructions.map(spelled),
            instructions_format: format,
            mode,
        };
        let tilde = expected(&|p: &str| p.to_string());
        let suggested = sk1ll_core::machine::suggest_instance(&choices, "claude", "~/.claude-work").unwrap();
        assert_eq!(suggested.harness, tilde, "{entry}");
        // From the environment, the absolute path stays absolute.
        let at = home.join(".claude-work").into_os_string();
        let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| {
            (var == "CLAUDE_CONFIG_DIR").then(|| at.clone())
        });
        assert_eq!(found[0].harness, expected(&|p: &str| p.replacen('~', abs, 1)), "{entry}");
        let (_, cfg) = edit(&path, add("claude-work", Some("claude"), Some("~/.claude-work"))).unwrap();
        assert_eq!(cfg.effective()["claude-work"].harness, tilde, "{entry}");
    }
}

/// An instance rooted at a preset's own home owns it: the preset, found only
/// because that directory exists, yields instead of syncing the same files.
#[test]
fn a_detected_preset_yields_to_an_instance_in_its_home() {
    let Some(_home) = isolated_home("a_detected_preset_yields_to_an_instance_in_its_home", &[".claude", ".codex"])
    else {
        return;
    };
    let effective = config("[harnesses.second]\npreset = 'claude'\nhome = '~/.claude'\n").effective();
    assert!(!effective.contains_key("claude") && effective.contains_key("codex"), "{:?}", effective.keys());
    assert_eq!(effective["second"].harness.skills.as_deref(), Some("~/.claude/skills"));
    // An entry of the preset's own is explicit: both stay, for edits to refuse.
    let effective =
        config("[harnesses.claude]\nmode = 'copy'\n[harnesses.second]\npreset = 'claude'\nhome = '~/.claude'\n")
            .effective();
    assert!(effective.contains_key("claude") && effective.contains_key("second"));
    // `~//x` stays under the home directory.
    let effective = config("[harnesses.h]\npreset = 'claude'\nhome = '~//tmp/h'\n").effective();
    let home = dirs::home_dir().unwrap();
    assert_eq!(effective["h"].harness.skills_dir().unwrap(), home.join("tmp/h/skills"));
}

/// `rebased` works from what the entry sets, so moving a harness keeps its
/// own settings, never takes a derived or advertised path for one, and a
/// custom entry can become the preset it is named after; unchanged values
/// keep their comments.
#[test]
fn moving_a_harness_keeps_only_what_its_entry_sets() {
    let Some(_home) = isolated_home("moving_a_harness_keeps_only_what_its_entry_sets", &[]) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let set = |name: &str, kind: Option<&str>, home: Option<&str>, change: &dyn Fn(&mut Harness)| {
        let mut harness = MachineConfig::load(&path).unwrap().rebased(name, kind, home).unwrap();
        change(&mut harness);
        edit(&path, HarnessChange::Set { name: name.into(), harness })
    };
    // Nothing is installed, but `claude` would come on once `~/.claude` exists.
    let error = set("second", Some("claude"), Some("~/.claude"), &|_| {}).unwrap_err().to_string();
    assert!(error.contains("overlaps"), "{error}");
    // gemini isn't installed: its advertised opt-in skills directory isn't an override.
    let (text, cfg) = set("gemini", None, Some("~/.gemini_work"), &|_| {}).unwrap();
    assert!(!text.contains("skills"), "{text}");
    assert_eq!(cfg.effective()["gemini"].harness.skills, None);
    // An explicit setting equal to the derived one stays explicit across a move.
    fs::write(
        &path,
        "[harnesses.second]\npreset = 'claude'  # work\nhome = '~/.second'  # account\nskills = '~/.second/skills'\n",
    )
    .unwrap();
    let (text, cfg) = set("second", None, Some("~/.other"), &|_| {}).unwrap();
    assert_eq!(cfg.effective()["second"].harness.skills.as_deref(), Some("~/.second/skills"));
    assert_eq!(cfg.effective()["second"].harness.instructions.as_deref(), Some("~/.other/rules"));
    assert!(text.contains("preset = 'claude'  # work\n"), "{text}");
    assert!(text.contains("home = \"~/.other\"  # account\n"), "{text}");
    // Another setting leaves `preset` and `home` as written.
    let (text, _) = set("second", None, None, &|h| h.mode = LinkMode::Copy).unwrap();
    assert!(text.contains("preset = 'claude'  # work\nhome = \"~/.other\"  # account\n"), "{text}");
    // A custom harness named like an opt-in preset becomes an instance of it.
    fs::write(&path, "[harnesses.copilot]\nskills = '/opt/copilot'\n").unwrap();
    assert_eq!(MachineConfig::load(&path).unwrap().effective()["copilot"].harness.kind, None);
    let (text, cfg) = set("copilot", Some("copilot"), Some("~/.copilot_work"), &|_| {}).unwrap();
    assert!(text.contains("home = \"~/.copilot_work\""), "{text}");
    let copilot = &cfg.effective()["copilot"].harness;
    assert_eq!(copilot.kind.as_deref(), Some("copilot"));
    assert_eq!(copilot.instructions.as_deref(), Some("~/.copilot_work/copilot-instructions.md"));
}

/// The config directories environment variables point at, as candidates:
/// only a directory that is no harness's home yet, named after it (else
/// `<preset>-<n>`), with what it overlaps.
#[test]
fn environment_config_directories_become_candidates() {
    let dirs = [
        ".claude/skills",
        ".claude_2/skills",
        ".Codex Work",
        "work/claude",
        ".copilot-x",
        "repo",
        ".config",
        "work2",
        "cw/skills",
    ];
    let Some(home) = isolated_home("environment_config_directories_become_candidates", &dirs) else { return };
    // Its skills directory leads to ~/.config, around opencode's, which is detected once ~/.config/opencode exists.
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join(".config"), home.join("work2/skills")).unwrap();
    let cfg = config("id = \"box\"\n[harnesses.copilot_x]\npreset = \"copilot\"\nhome = \"~/.copilot-x\"\n");
    let choices = cfg.choices();
    let at = |rel: &str| home.join(rel).into_os_string().into_string().unwrap();
    let home_itself = at("");
    for (env, expected) in [
        (vec![("CLAUDE_CONFIG_DIR", at(".claude_2"))], vec![("claude_2", at(".claude_2"), None)]),
        (vec![("CLAUDE_CONFIG_DIR", format!("{}/", at(".claude_2")))], vec![("claude_2", at(".claude_2"), None)]),
        // A `~` is the client's home, which it expands itself: one left in, or a `..`, is skipped unresolved.
        (vec![("CLAUDE_CONFIG_DIR", "~/.claude_2/".into())], vec![]),
        (vec![("CLAUDE_CONFIG_DIR", at("work/../.claude_2"))], vec![]),
        (vec![("CODEX_HOME", at(".Codex Work"))], vec![("codex-work", at(".Codex Work"), None)]),
        // A preset's name, or one taken, falls back to the preset's.
        (
            vec![("CLAUDE_CONFIG_DIR", at("work/claude")), ("COPILOT_HOME", at(".claude_2"))],
            vec![("claude-2", at("work/claude"), None), ("claude_2", at(".claude_2"), None)],
        ),
        (
            vec![("CLAUDE_CONFIG_DIR", at(".claude_2")), ("CODEX_HOME", at(".claude_2"))],
            vec![("claude_2", at(".claude_2"), None)],
        ),
        (vec![("CODEX_HOME", at(".claude/skills"))], vec![("skills", at(".claude/skills"), Some("overlaps claude"))]),
        (vec![("CODEX_HOME", at("repo"))], vec![("repo", at("repo"), Some("overlaps the skills repo"))]),
        // One inside another offered before it: only the first is offered.
        (
            vec![("CLAUDE_CONFIG_DIR", at(".claude_2")), ("CODEX_HOME", at(".claude_2/skills"))],
            vec![("claude_2", at(".claude_2"), None), ("skills", at(".claude_2/skills"), Some("overlaps claude_2"))],
        ),
        // The preset's own home, a configured harness's, none, the home itself.
        (vec![("CLAUDE_CONFIG_DIR", at(".claude"))], vec![]),
        (vec![("COPILOT_HOME", at(".copilot-x"))], vec![]),
        (vec![("CLAUDE_CONFIG_DIR", at("missing"))], vec![]),
        (vec![("CLAUDE_CONFIG_DIR", "relative".into())], vec![]),
        (vec![("CLAUDE_CONFIG_DIR", home_itself.clone())], vec![]),
        (vec![("GEMINI_HOME", at(".claude_2"))], vec![]),
    ] {
        let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| {
            env.iter().find(|(name, _)| *name == var).map(|(_, value)| value.into())
        });
        let found: Vec<_> =
            found.iter().map(|c| (c.name.as_str(), c.harness.home.clone().unwrap(), c.warning.as_deref())).collect();
        assert_eq!(found, expected, "{env:?}");
    }
    // A preset that isn't installed yet comes on by itself once it is: the writer refuses to overlap it, so
    // it is never offered.
    #[cfg(unix)]
    {
        let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| {
            (var == "CLAUDE_CONFIG_DIR").then(|| at("work2").into())
        });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].warning.as_deref(), Some("overlaps opencode"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MACHINE_FILE);
        let refused = edit(&path, found[0].change()).unwrap_err().to_string();
        assert!(refused.contains("`opencode` uses"), "{refused}");
    }
    // One the writer refuses on its own (rules leads into skills) claims nothing: the next is still offered.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(home.join("cw/skills"), home.join("cw/rules")).unwrap();
        let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| match var {
            "CLAUDE_CONFIG_DIR" => Some(at("cw").into()),
            "CODEX_HOME" => Some(at("cw/skills").into()),
            _ => None,
        });
        let found: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.warning.as_deref())).collect();
        assert_eq!(found, [("cw", Some("its skills directory and instructions overlap")), ("skills", None)]);
    }
    // As setup adopts them: one not selected is still listed, but claims nothing from the ones after it, so
    // one selected inside it overlaps nothing.
    let vars = |var: &str| match var {
        "CLAUDE_CONFIG_DIR" => Some(at(".claude_2").into()),
        "CODEX_HOME" => Some(at(".claude_2/skills").into()),
        _ => None,
    };
    let found =
        sk1ll_core::machine::selected_candidates(&choices, &home.join("repo"), vars, |var, _| var == "CODEX_HOME");
    let found: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.warning.as_deref())).collect();
    assert_eq!(found, [("claude_2", None), ("skills", None)]);
    let all = sk1ll_core::machine::selected_candidates(&choices, &home.join("repo"), vars, |_, _| true);
    assert_eq!(all, sk1ll_core::machine::candidates(&choices, &home.join("repo"), vars));
    assert_eq!(all[1].warning.as_deref(), Some("overlaps claude_2"));
    // Nor a name: with CLAUDE_CONFIG_DIR and CODEX_HOME in one directory and COPILOT_HOME in one called
    // `codex-2`, the Copilot candidate is `codex-2` whether or not the Claude one is kept, though without it
    // the Codex one is offered too.
    for dir in ["shared", "codex-2"] {
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    let vars = |var: &str| match var {
        "CLAUDE_CONFIG_DIR" | "CODEX_HOME" => Some(at("shared").into()),
        "COPILOT_HOME" => Some(at("codex-2").into()),
        _ => None,
    };
    for keep_claude in [true, false] {
        let found = sk1ll_core::machine::selected_candidates(&choices, &home.join("repo"), vars, |var, _| {
            var == "COPILOT_HOME" || (keep_claude && var == "CLAUDE_CONFIG_DIR")
        });
        let names: Vec<_> = found.iter().map(|c| (c.var.as_str(), c.name.as_str())).collect();
        assert!(names.contains(&("COPILOT_HOME", "codex-2")), "keep claude: {keep_claude}: {names:?}");
    }
    // Added as it is offered: an instance of its preset in that home, spelled as the variable was, also inside
    // this home: `~/` would follow the home of whichever engine reads machine.toml later.
    let found = sk1ll_core::machine::candidates(&choices, &home.join("repo"), |var| {
        (var == "CLAUDE_CONFIG_DIR").then(|| at(".claude_2").into())
    });
    assert_eq!(found[0].var, "CLAUDE_CONFIG_DIR");
    assert_eq!(found[0].harness.skills, Some(at(".claude_2/skills")));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    let (text, _) = edit(&path, found[0].change()).unwrap();
    assert_eq!(text, format!("[harnesses.claude_2]\npreset = \"claude\"\nhome = \"{}\"\n", at(".claude_2")));
}
