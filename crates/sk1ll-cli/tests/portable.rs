//! `sk1ll config`: a Machine's configuration through a file, from one
//! Machine with a home of its own to another.

mod common;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;

use common::{command, failure, path, run};
use sk1ll_core::{Assignment, MachineConfig};
use sk1ll_testkit::{Machine, Skill, read, write};

/// Two skills, and `claude_2` in the Machine's own home, spelled out.
fn machine() -> Machine {
    let m = Machine::new();
    for name in ["pdf", "web"] {
        m.repo.skill(Skill::new(name).id(&format!("id-{name}")));
    }
    m.repo.commit_all("items");
    m
}

#[test]
fn a_configuration_goes_to_a_machine_with_another_home() {
    let (there, here) = (machine(), machine());
    let config = format!(
        "{}[harnesses.claude_2]\npreset = \"claude\"\nhome = \"{}/.claude_2\"\n[harnesses.far]\nskills = \"/data/far\"\n",
        read(&there.machine_toml()),
        there.home.path().display()
    );
    write(&there.machine_toml(), &config.replace("skills = \"/data/far\"", "skills = \"/data/far\"\nenabled = false"));
    run(&there, &["assign", "claude_2", "skill", "web", "off"]).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("laptop.toml");
    let output = command(&there, &["config", "export", path(&file)]).output().unwrap();
    let said = sk1ll_testkit::text(&output);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("app's preferences") && said.contains("far uses /data/far"), "{said}");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let text = read(&file);
    assert!(text.contains("home = \"~/.claude_2\""), "{text}");
    assert!(!text.contains(path(there.home.path())), "{text}");
    // Never over a file without --force; stdout has the same text.
    let error = failure(command(&there, &["config", "export", path(&file)]).output().unwrap());
    assert!(error.contains("--force"), "{error}");
    run(&there, &["config", "export", path(&file), "--force"]).unwrap();
    let stdout = command(&there, &["config", "export"]).output().unwrap().stdout;
    assert_eq!(String::from_utf8(stdout).unwrap(), text);

    // The preview and a refusal to go on without an answer change nothing.
    let before = read(&here.machine_toml());
    let map = ["--map", "/data=~/data"];
    let seen = run(&here, &[&["config", "restore", path(&file), "--dry-run"], &map[..]].concat()).unwrap();
    for shown in ["claude_2: added", "claude in ~/.claude_2", "path /data -> ~/data", "off web", "+ claude_2", "pdf"] {
        assert!(seen.contains(shown), "{shown}: {seen}");
    }
    let error = failure(command(&here, &["config", "restore", path(&file)]).output().unwrap());
    assert!(error.contains("pass --yes"), "{error}");
    assert_eq!(read(&here.machine_toml()), before);
    assert!(!here.assignment().exists() && !here.home.path().join(".claude_2").exists());

    let done = run(&here, &[&["config", "restore", path(&file), "--yes"], &map[..]].concat()).unwrap();
    assert!(done.contains("configuration restored"), "{done}");
    let skills = here.home.path().join(".claude_2/skills");
    assert!(skills.join("pdf").exists() && !skills.join("web").exists());
    let restored = MachineConfig::load(&here.machine_toml()).unwrap();
    assert_eq!(restored.harnesses["far"].skills.as_deref(), Some("~/data/far"));
    let again = run(&here, &[&["config", "restore", path(&file), "--yes"], &map[..]].concat()).unwrap();
    assert!(again.contains("nothing to change"), "{again}");
}

#[test]
fn a_restore_takes_parts_and_stdin_and_names_problems() {
    let m = machine();
    let file = format!(
        "kind = \"{}\"\nversion = 1\n[harnesses.bad]\nskills = \"nowhere\"\n[notifications]\nenabled = false\n\
         [assignment]\nnew_harnesses_default = false\n[app]\ntheme = \"dark\"\n",
        sk1ll_core::portable::KIND
    );
    let restore = |args: &[&str], text: &str| {
        let mut child = command(&m, &[&["config", "restore", "-"], args].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let output = restore(&["--yes"], &file);
    assert!(String::from_utf8_lossy(&output.stdout).contains("bad: can't be restored"));
    let error = failure(output);
    assert!(error.contains("1 problem to solve") && error.contains("app's preferences"), "{error}");
    assert!(MachineConfig::load(&m.machine_toml()).unwrap().notifications.enabled);

    let output = restore(&["--yes", "--only", "notifications"], &file);
    assert!(output.status.success(), "{}", sk1ll_testkit::text(&output));
    assert!(!MachineConfig::load(&m.machine_toml()).unwrap().notifications.enabled);
    assert!(Assignment::load(&m.assignment()).unwrap().new_harnesses_default);
    let output = restore(&["--yes", "--only", "notifications,assignment"], &file);
    assert!(output.status.success(), "{}", sk1ll_testkit::text(&output));
    assert!(!Assignment::load(&m.assignment()).unwrap().new_harnesses_default);

    let error = failure(restore(&["--yes"], &file.replace("version = 1", "version = 7")));
    assert!(error.contains("format version 7") && error.contains("update sk1ll"), "{error}");
    let usage = command(&m, &["config", "restore", "x", "--map", "nothing"]).output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
}
