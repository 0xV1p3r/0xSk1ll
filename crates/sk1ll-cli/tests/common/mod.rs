// Each integration test target shares these helpers and uses its own subset.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sk1ll_core::{ItemId, ItemRef};
use sk1ll_testkit::{Machine, Skill, SkillsRepo, outcome};

pub const BIN: &str = env!("CARGO_BIN_EXE_sk1ll");

pub fn command(machine: &Machine, args: &[&str]) -> Command {
    machine.sk1ll(BIN, args)
}

pub fn command_for(machine: &Machine, repo: &Path, socket: &Path, args: &[&str]) -> Command {
    let mut command = machine.home.command(BIN);
    command
        .env("SK1LL_REPO", repo)
        .env("SK1LL_MACHINE_CONFIG", machine.machine_toml())
        .env("SK1LL_ASSIGNMENT", machine.assignment())
        .env("SK1LL_DAEMON_STATE", machine.daemon_state())
        .env("SK1LL_DAEMON_SOCKET", socket)
        .args(args);
    command
}

/// Like [`command`], with the Assignment at its default place in the
/// machine's `Home`, as is everything else in the state and cache directories.
pub fn command_at_defaults(machine: &Machine, args: &[&str]) -> Command {
    let mut command = command_for(machine, machine.repo.root(), &machine.no_daemon(), args);
    command.env_remove("SK1LL_ASSIGNMENT");
    command
}

pub fn run(machine: &Machine, args: &[&str]) -> Result<String, String> {
    outcome(command(machine, args).output().unwrap())
}

pub fn run_on(machine: &Machine, socket: &Path, args: &[&str]) -> Result<String, String> {
    outcome(command_for(machine, machine.repo.root(), socket, args).output().unwrap())
}

#[track_caller]
pub fn failure(output: Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{}", sk1ll_testkit::text(&output));
    String::from_utf8(output.stderr).unwrap()
}

pub fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn with_pdf() -> Machine {
    let mut machine = Machine::new();
    machine.repo.skill(Skill::new("pdf").description(None).body("PDFs."));
    machine.harness("h");
    machine
}

pub fn with_harnesses() -> Machine {
    let mut machine = Machine::new();
    for name in ["a", "b", "c"] {
        machine.harness(name);
    }
    machine
}

pub fn other_repo(machine: &Machine) -> PathBuf {
    let repo = SkillsRepo::init(machine.root().join("other"));
    repo.skill(Skill::new("web").description(None).body("Web."));
    repo.commit_all("web");
    repo.root().to_path_buf()
}

pub fn daemon_config(machine: &Machine, repo: &Path) -> sk1ll_daemon::Config {
    sk1ll_daemon::Config {
        repo: Some(repo.into()),
        state: machine.daemon_state(),
        machine_config: machine.machine_toml(),
        assignment: machine.assignment(),
        socket: machine.no_daemon(),
        state_dir: machine.home.state_dir(),
        cache_dir: machine.home.cache_dir(),
        ..sk1ll_daemon::Config::new().unwrap()
    }
}

pub fn item_id(machine: &Machine, item: ItemRef) -> ItemId {
    let repo = machine.repo.open();
    repo.assign_missing_ids().unwrap();
    repo.item_ids()
        .unwrap()
        .into_iter()
        .find(|(found, _)| *found == item)
        .and_then(|(_, id)| id)
        .expect("an item with an Item ID")
}

/// Runs the CLI's daemon command until the test drops it.
pub struct RunningDaemon {
    child: std::process::Child,
    pub socket: PathBuf,
}

impl RunningDaemon {
    pub async fn start(machine: &Machine, repo: &Path) -> Self {
        Self::start_with(machine, repo, &[]).await
    }

    pub async fn start_with(machine: &Machine, repo: &Path, env: &[(&str, &Path)]) -> Self {
        use std::process::Stdio;
        let socket = machine.home.path().join("run/daemon.sock");
        let child = command_for(machine, repo, &socket, &["daemon"])
            .envs(env.iter().copied())
            .env("SK1LL_PEER_RETRY", "200ms")
            .env("SK1LL_NOTIFICATIONS", "0")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let daemon = Self { child, socket };
        let client = sk1ll_daemon::client::Client::new(&daemon.socket);
        sk1ll_testkit::eventually(|| async { client.status().await.ok() }).await;
        daemon
    }
}

impl Drop for RunningDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}
