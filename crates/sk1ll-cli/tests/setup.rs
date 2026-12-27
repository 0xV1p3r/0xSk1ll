mod common;

use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    path::Path,
    process::{Output, Stdio},
};

use sk1ll_testkit::{Harness, Home, outcome, text, write};

use common::{BIN, path, run, with_pdf};

struct Setup {
    home: Home,
}

impl Setup {
    fn new() -> Self {
        let home = Home::new();
        let root = home.path();
        let mut config = "# my machine\nid = \"box\"\n".to_string();
        for name in ["a", "b"] {
            config.push_str(&Harness::copy(name, root.join(name)).toml());
        }
        write(&root.join("machine.toml"), &config);
        Self { home }
    }

    fn setup(&self, answers: &str) -> Output {
        self.setup_at(&self.home.path().join("repo"), answers)
    }

    fn setup_at(&self, repo: &Path, answers: &str) -> Output {
        self.setup_env(repo, answers, &[])
    }

    /// With these environment variables set, as a user's shell may have them.
    fn setup_env(&self, repo: &Path, answers: &str, env: &[(&str, &Path)]) -> Output {
        let root = self.home.path();
        let mut child = self
            .home
            .command(BIN)
            .envs(env.iter().copied())
            .arg("--repo")
            .arg(repo)
            .arg("--machine-config")
            .arg(root.join("machine.toml"))
            .arg("--assignment")
            .arg(root.join("assignment.json"))
            .arg("--daemon-state")
            .arg(root.join("daemon.json"))
            .arg("--daemon-socket")
            .arg(root.join("absent.sock"))
            .arg("setup")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(answers.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }
}

#[test]
fn setup_creates_a_repo_with_the_chosen_harnesses() {
    let fixture = Setup::new();
    // A new repo, keep `a`, drop `b`.
    let out = fixture.setup("1\n\nn\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(fixture.home.path().join("repo/sk1ll.toml").is_file());
    assert!(stdout.contains("Sync a ("), "{stdout}");
    assert!(stdout.contains("custom daemon socket"), "{stdout}");
    // The printed commands keep this run's path flags, so they act on the same repo from anywhere.
    let root = fixture.home.path().display();
    let flags = format!("--repo {root}/repo --machine-config {root}/machine.toml --assignment {root}/assignment.json");
    assert!(stdout.contains(&format!("  sk1ll {flags} sync --dry-run\n  sk1ll {flags} sync\n")), "{stdout}");
    let config = std::fs::read_to_string(fixture.home.path().join("machine.toml")).unwrap();
    assert!(config.starts_with("# my machine\n"), "{config}");
    let machine = sk1ll_core::MachineConfig::load(&fixture.home.path().join("machine.toml")).unwrap();
    assert_eq!(machine.harnesses["b"].enabled, Some(false));
    assert_eq!(machine.harnesses["a"].enabled, None);

    // With the repo there (as after `sk1ll init`), setup still offers the harnesses and the daemon.
    std::fs::create_dir_all(fixture.home.path().join("repo/personal/pdf")).unwrap();
    std::fs::write(fixture.home.path().join("repo/personal/pdf/SKILL.md"), "PDFs.").unwrap();
    let again = fixture.setup("\ny\n");
    let stdout = String::from_utf8_lossy(&again.stdout);
    assert!(again.status.success(), "{stdout}{}", String::from_utf8_lossy(&again.stderr));
    assert!(stdout.contains("Using the skills repo at") && !stdout.contains("Where does this machine"), "{stdout}");
    assert!(stdout.contains("Sync b (") && stdout.contains("custom daemon socket"), "{stdout}");
    let machine = sk1ll_core::MachineConfig::load(&fixture.home.path().join("machine.toml")).unwrap();
    assert_ne!(machine.harnesses["b"].enabled, Some(false));
    assert!(fixture.home.path().join("b/pdf/SKILL.md").is_file(), "enabling a harness syncs it");
}

/// First-run setup offers the opt-in presets it finds as on, and enables
/// the ones kept on in machine.toml.
#[test]
fn setup_offers_and_enables_opt_in_presets() {
    let fixture = Setup::new();
    std::fs::create_dir_all(fixture.home.path().join(".kiro")).unwrap();
    let out = fixture.setup("1\n\n\nn\n");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("Sync kiro (~/.kiro/skills, ~/.kiro/steering)? [Y/n]"), "{stdout}");
    let config = std::fs::read_to_string(fixture.home.path().join("machine.toml")).unwrap();
    assert!(config.starts_with("# my machine\n") && config.contains("[harnesses.kiro]\nenabled = true\n"), "{config}");
    assert!(!fixture.home.path().join("presets.toml").exists());
}

/// First-run setup offers the config directory an environment variable
/// points at as on (a `~` in it is this shell's home), and adds it as a
/// preset instance when kept; one that overlaps a harness is shown with why,
/// and not offered. Only what was offered and kept is added: turning the
/// harness it overlapped off doesn't add it unseen.
#[test]
fn setup_offers_config_directories_from_the_environment() {
    let fixture = Setup::new();
    let root = fixture.home.path();
    for dir in [".claude_2/skills", "a"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    // `a` is the custom harness's skills directory: CODEX_HOME would sync around it. COPILOT_HOME would
    // sync inside claude_2's skills, so only claude_2 is offered and added.
    let env = [
        ("CLAUDE_CONFIG_DIR", "~/.claude_2".into()),
        ("CODEX_HOME", root.join("a")),
        ("COPILOT_HOME", root.join(".claude_2/skills")),
    ];
    let env: Vec<_> = env.iter().map(|(var, dir)| (*var, dir.as_path())).collect();
    // `a` off, `b` and claude_2 kept.
    let out = fixture.setup_env(&root.join("repo"), "1\nn\n\n\n", &env);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    // The `~` expanded, it stays absolute: another engine's home can't move it.
    let r = root.display();
    let offered = format!(
        "Sync claude_2 (claude in {r}/.claude_2, from CLAUDE_CONFIG_DIR: {r}/.claude_2/skills, {r}/.claude_2/rules)? [Y/n]"
    );
    assert!(stdout.contains(&offered), "{stdout}");
    // `a` is taken, so it is offered under the preset's name.
    assert!(
        stdout.contains(&format!("codex-2 (codex in {r}/a, from CODEX_HOME): not offered: overlaps a\n")),
        "{stdout}"
    );
    let nested =
        format!("skills (copilot in {r}/.claude_2/skills, from COPILOT_HOME): not offered: overlaps claude_2\n");
    assert!(stdout.contains(&nested), "{stdout}");
    let config = std::fs::read_to_string(root.join("machine.toml")).unwrap();
    let added = format!("[harnesses.claude_2]\npreset = \"claude\"\nhome = \"{r}/.claude_2\"\n");
    assert!(config.contains(&added), "{config}");
    assert!(!config.contains("codex") && !config.contains("copilot"), "{config}");
    assert!(config.contains("[harnesses.a]\n") && config.contains("enabled = false\n"), "{config}");
}

/// `sk1ll init` on a machine that already has a machine.toml (set up with
/// an older sk1ll, say) takes up no opt-in preset and adds no config
/// directory from the environment; on a new one it does both, the config
/// directories through an engine in its own process, which says what became
/// of each.
#[test]
fn init_adopts_opt_in_presets_only_without_a_machine_toml() {
    let fixture = Setup::new();
    let root = fixture.home.path();
    std::fs::create_dir_all(root.join(".kiro")).unwrap();
    std::fs::create_dir_all(root.join(".claude_2/skills")).unwrap();
    let init = |config: &str, repo: &str| {
        let out = fixture
            .home
            .command(BIN)
            .env("CLAUDE_CONFIG_DIR", root.join(".claude_2"))
            .env("CODEX_HOME", root.join(".claude_2/skills"))
            .arg("--machine-config")
            .arg(root.join(config))
            .arg("init")
            .arg(root.join(repo))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{stderr}");
        stderr
    };
    let before = std::fs::read_to_string(root.join("machine.toml")).unwrap();
    let stderr = init("machine.toml", "repo");
    assert_eq!(std::fs::read_to_string(root.join("machine.toml")).unwrap(), before);
    assert!(!stderr.contains("claude_2"), "{stderr}");
    let stderr = init("new/machine.toml", "repo2");
    let config = std::fs::read_to_string(root.join("new/machine.toml")).unwrap();
    assert!(config.contains("[harnesses.kiro]\nenabled = true\n"), "{config}");
    let r = root.display();
    let added = format!("[harnesses.claude_2]\npreset = \"claude\"\nhome = \"{r}/.claude_2\"\n");
    assert!(config.contains(&added), "{config}");
    assert!(!config.contains("codex"), "{config}");
    let added = format!("added harness claude_2 (claude in {r}/.claude_2, from CLAUDE_CONFIG_DIR)\n");
    assert!(stderr.contains(&added), "{stderr}");
    let skipped = format!("skills (codex in {r}/.claude_2/skills, from CODEX_HOME): not added: overlaps claude_2\n");
    assert!(stderr.contains(&skipped), "{stderr}");
}

/// A kept config directory that overlaps a harness turned on in the same
/// run is skipped by the engine, and setup says so, as it says why one was
/// refused.
#[test]
fn setup_reports_a_kept_config_directory_it_skipped() {
    let fixture = Setup::new();
    let root = fixture.home.path();
    std::fs::create_dir_all(root.join("a")).unwrap();
    let path = root.join("machine.toml");
    let config = std::fs::read_to_string(&path).unwrap().replace("[harnesses.a]\n", "[harnesses.a]\nenabled = false\n");
    std::fs::write(&path, config).unwrap();
    // With `a` off, CODEX_HOME at `a` overlaps nothing and is offered; turning `a` on makes it overlap.
    let env = [("CODEX_HOME", root.join("a"))];
    let env: Vec<_> = env.iter().map(|(var, dir)| (*var, dir.as_path())).collect();
    let out = fixture.setup_env(&root.join("repo"), "1\ny\n\n\n", &env);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    let r = root.display();
    assert!(stdout.contains(&format!("Sync codex-2 (codex in {r}/a, from CODEX_HOME:")), "{stdout}");
    let skipped = format!("  codex-2 (codex in {r}/a, from CODEX_HOME): not added: overlaps a\n");
    assert!(stdout.contains(&skipped), "{stdout}");
    let config = std::fs::read_to_string(&path).unwrap();
    assert!(!config.contains("codex"), "{config}");
}

#[test]
fn setup_validates_answers() {
    for (answers, prompts, error) in [
        ("4\n1\nmaybe\n", &["enter 1, 2 or 3", "answer y or n"][..], "setup needs answers on standard input"),
        ("2\n\n", &["Git URL"], "Git URL is required"),
        ("2\n/nonexistent/backup.git\n", &["Git URL"], "/nonexistent/backup.git"),
        ("3\n", &["custom daemon socket"], "needs the daemon"),
    ] {
        let fixture = Setup::new();
        let output = fixture.setup(answers);
        assert_eq!(output.status.code(), Some(1), "{}", text(&output));
        let stdout = String::from_utf8(output.stdout).unwrap();
        for expected in prompts {
            assert!(stdout.contains(expected), "{stdout}");
        }
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(error), "{stderr}");
        assert!(!fixture.home.path().join("repo/.git").exists());
    }
}

#[test]
fn setup_prints_a_shell_command_that_accepts_spaces_and_apostrophes() {
    let fixture = Setup::new();
    let root = fixture.home.path();
    let repo = root.join("the machine's skills");
    let out = outcome(fixture.setup_at(&repo, "1\n\n\n")).unwrap();
    write(&repo.join("personal/pdf/SKILL.md"), "PDFs.");
    let preview = out
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("sk1ll ") && line.ends_with(" sync --dry-run"))
        .unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    symlink(BIN, bin.join("sk1ll")).unwrap();
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let search_path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&old_path))).unwrap();
    let output =
        fixture.home.command("sh").current_dir(root).env("PATH", search_path).args(["-c", preview]).output().unwrap();
    assert!(outcome(output).unwrap().contains("pdf"), "{preview}");
    assert!(!root.join("a/pdf").exists(), "the printed command previews only");
}

/// From a Git remote, the harnesses are chosen before anything goes into
/// one; declined, that waits, and setup picks it up again.
#[test]
fn setup_takes_the_repo_from_a_git_remote_and_reviews_the_harnesses() {
    let source = with_pdf();
    let bare = source.root().join("backup.git");
    sk1ll_testkit::git::init_bare(&bare);
    run(&source, &["commit", "--all"]).unwrap();
    run(&source, &["backup", "set", path(&bare)]).unwrap();
    run(&source, &["push"]).unwrap();

    let fixture = Setup::new();
    let placed = |harness: &str| fixture.home.path().join(harness).join("pdf/SKILL.md").is_file();
    // Keep `a`, drop `b`, and not yet.
    let out = outcome(fixture.setup(&format!("2\n{}\n\nn\nn\n", bare.display()))).unwrap();
    assert!(out.contains("Put 1 skill and 0 rules into these harnesses now?"), "{out}");
    assert!(out.contains("until you run `sk1ll harnesses confirm`") && !out.contains("backup set"), "{out}");
    assert!(!placed("a") && !placed("b"));
    let out = outcome(fixture.setup("\n\n\n")).unwrap();
    assert!(out.contains("Using the skills repo at") && out.contains("[Y/n]"), "{out}");
    assert!(placed("a") && !placed("b"), "{out}");
}
