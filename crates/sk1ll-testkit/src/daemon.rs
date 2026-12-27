//! A `sk1ll-daemon` process per Machine, driven through its local API.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{CommitRequest, CommitResponse, StatusView};

use crate::{Harness, Home, InstructionsFormat, MachineToml};

/// The harness every [`DaemonMachine`] has.
pub const HARNESS: &str = "agent";

/// One Machine run by a `sk1ll-daemon` process, everything at the default
/// places under its own [`Home`]: `machine.toml` (with one copy-mode harness
/// [`HARNESS`], its skills in `<home>/agent/skills` and its rules in
/// `<home>/agent/rules`, presets off), the repo, the daemon's state and
/// socket. The daemon logs to `<home>/daemon.log`, which is printed when a
/// test panics and copied into `$SK1LL_TEST_LOG_DIR` when that is set. The
/// daemon is killed when dropped.
///
/// Its SSH client is a script that knows only the Machines
/// [`reaches`](Self::reaches) named: it runs their `peer-serve` in this
/// host's processes, with their HOME.
pub struct DaemonMachine {
    pub id: String,
    pub home: Home,
    pub client: Client,
    bin: PathBuf,
    child: Option<Child>,
    env: Vec<(String, String)>,
}

impl std::fmt::Debug for DaemonMachine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonMachine").field("id", &self.id).field("home", &self.home).finish_non_exhaustive()
    }
}

impl DaemonMachine {
    /// Machine `id`, whose daemon is the binary `bin`
    /// (`env!("CARGO_BIN_EXE_sk1ll-daemon")`). Not started.
    pub fn new(id: &str, bin: impl Into<PathBuf>) -> Self {
        let home = Home::new();
        let h = home.path();
        let harness = Harness::copy(HARNESS, h.join("agent/skills"))
            .instructions(h.join("agent/rules"), InstructionsFormat::Rules);
        MachineToml::new().id(id).harness(harness).write(&home.config_dir().join("machine.toml"));
        let ssh = h.join("ssh");
        script(
            &ssh,
            &format!(
                "while [ \"$1\" != -- ]; do shift; done\nhost='{}'/\"$2\"\n\
                 [ -x \"$host\" ] || {{ echo \"ssh: connect to host $2: No route to host\" >&2; exit 255; }}\n\
                 echo $$ >> \"$host.pids\"\nexec \"$host\"\n",
                h.join("hosts").display()
            ),
        );
        let client = Client::new(home.socket());
        Self { id: id.into(), client, bin: bin.into(), child: None, env: Vec::new(), home }
    }

    /// Sets `key` in the daemon's environment, over the defaults.
    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// The daemon binary with this Machine's HOME, quick debounce and
    /// retries, `RUST_LOG=info` and the environment added.
    pub fn command(&self) -> Command {
        let mut cmd = self.home.command(&self.bin);
        cmd.env("SK1LL_DEBOUNCE", "100ms").env("SK1LL_PEER_RETRY", "200ms").env("SK1LL_BACKUP_RETRY", "300ms");
        cmd.env("SK1LL_SSH", self.home.path().join("ssh")).env("RUST_LOG", "info");
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        cmd
    }

    pub fn machine_toml(&self) -> PathBuf {
        self.home.config_dir().join("machine.toml")
    }

    /// The repo the daemon manages (the default one).
    pub fn repo(&self) -> PathBuf {
        self.home.default_repo()
    }

    /// The harness's skills directory.
    pub fn skills(&self) -> PathBuf {
        self.home.path().join("agent/skills")
    }

    /// The harness's rules directory.
    pub fn rules(&self) -> PathBuf {
        self.home.path().join("agent/rules")
    }

    /// What the daemon remembers across restarts.
    pub fn state_path(&self) -> PathBuf {
        self.home.config_dir().join("daemon-state.json")
    }

    /// The Assignment file.
    pub fn assignment_path(&self) -> PathBuf {
        self.home.state_dir().join("assignment.json")
    }

    /// Gives the repo the bare Git remote at `bare`, made if it isn't there,
    /// as its backup.
    pub fn back_up_to(&self, bare: &Path) {
        if !bare.exists() {
            crate::git::init_bare(bare);
        }
        crate::git::git(&self.repo(), &["remote", "add", "origin", bare.to_str().unwrap()]);
    }

    /// Makes `other` answer at the SSH destination `host` from here.
    pub fn reaches(&self, host: &str, other: &DaemonMachine) {
        let mut serve = other.home.command(&other.bin);
        serve.arg("peer-serve");
        let env: Vec<String> = serve
            .get_envs()
            .filter_map(|(key, value)| Some(format!("{}='{}'", key.to_str()?, value?.to_str()?)))
            .collect();
        let line = format!("exec env {} '{}' peer-serve\n", env.join(" "), other.bin.display());
        script(&self.home.path().join("hosts").join(host), &line);
    }

    /// Makes the SSH destination `host` answer with `body`, a shell script.
    pub fn answers(&self, host: &str, body: &str) {
        script(&self.home.path().join("hosts").join(host), body);
    }

    /// Has the Tailscale client here answer `tailscale status --json` with
    /// `status`; there is none until then.
    pub fn tailscale(&self, status: &str) {
        let body = format!("[ \"$*\" = \"status --json\" ] || exit 2\ncat <<'STATUS'\n{status}\nSTATUS\n");
        script(&self.home.path().join("tailscale"), &body);
    }

    /// Cuts the way to `host`: nothing answers there any more, and the
    /// connections through it break.
    pub fn cut(&self, host: &str) {
        let hosts = self.home.path().join("hosts");
        std::fs::remove_file(hosts.join(host)).unwrap();
        let pids = hosts.join(format!("{host}.pids"));
        for pid in std::fs::read_to_string(&pids).unwrap_or_default().lines() {
            let _ = Command::new("kill").arg(pid).stderr(Stdio::null()).status();
        }
        let _ = std::fs::remove_file(pids);
    }

    /// What the daemon logged so far.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.log_path()).unwrap_or_default()
    }

    fn log_path(&self) -> PathBuf {
        self.home.path().join("daemon.log")
    }

    /// Starts the daemon process, without waiting for it.
    pub fn spawn(&mut self) {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(self.log_path()).unwrap();
        self.child = Some(self.command().stdout(Stdio::null()).stderr(log).spawn().unwrap());
    }

    /// Starts the daemon; returns once its local API answers.
    pub async fn start(&mut self) {
        self.spawn();
        crate::eventually(|| async { self.client.status().await.ok().map(drop) }).await;
    }

    /// Starts a daemon that must exit with an error; returns how it exited.
    pub async fn start_fails(&mut self) -> std::process::ExitStatus {
        self.spawn();
        let mut child = self.child.take().unwrap();
        let status = crate::eventually(|| {
            let status = child.try_wait().unwrap();
            async move { status }
        })
        .await;
        assert!(!status.success(), "the daemon was to fail");
        status
    }

    /// Kills the daemon, as a crash or a reboot would.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// The daemon's status, which must answer.
    pub async fn status(&self) -> StatusView {
        self.client.status().await.unwrap()
    }

    /// Writes `rel` in the repo; returns its path.
    pub fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.repo().join(rel);
        crate::write(&path, text);
        path
    }

    /// [`write`](Self::write), and a new personal skill gets the explicit
    /// Item ID [`skill_id`] names, so tests can toggle it before a refresh
    /// would write it one; IDs are never derived from names.
    pub fn write_repo(&self, rel: &str, body: &str) {
        let path = self.write(rel, body);
        if let Some(name) = rel.strip_prefix("personal/").and_then(|p| p.strip_suffix("/SKILL.md")) {
            let sidecar = path.parent().unwrap().join(".sk1ll-id");
            if sidecar.symlink_metadata().is_err() {
                std::fs::write(sidecar, format!("{}\n", skill_id(name))).unwrap();
            }
        }
    }

    /// The `SKILL.md` of `name` in the harness.
    pub fn harness_skill(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.skills().join(name).join("SKILL.md")).ok()
    }

    /// Commits every draft item. Reads the Draft fresh: the last Snapshot may
    /// have been taken between two edits made just before, and list only one.
    pub async fn commit_all(&self) -> CommitResponse {
        let draft = self.client.draft_fresh().await.unwrap();
        let items: Vec<String> = draft.into_iter().map(|d| d.item.to_string()).collect();
        self.commit(&items.iter().map(String::as_str).collect::<Vec<_>>()).await
    }

    pub async fn commit(&self, items: &[&str]) -> CommitResponse {
        let items = items.iter().map(|s| s.to_string()).collect();
        self.client.call::<ep::Commit>((), &CommitRequest { items, ..Default::default() }).await.unwrap()
    }

    /// The repo's committed tip.
    pub fn head(&self) -> String {
        crate::git::git(&self.repo(), &["rev-parse", "HEAD"])
    }
}

/// A fixed, explicit Item ID for the skill `name`
/// (see [`DaemonMachine::write_repo`]).
pub fn skill_id(name: &str) -> sk1ll_core::ItemId {
    sk1ll_core::ItemId::from_text(&format!("id-{name}")).unwrap()
}

impl Drop for DaemonMachine {
    fn drop(&mut self) {
        self.stop();
        let log = self.log_path();
        if let Some(dir) = std::env::var_os("SK1LL_TEST_LOG_DIR") {
            let name = format!("{}-{}.log", std::thread::current().name().unwrap_or("test"), self.id);
            let _ = std::fs::copy(&log, Path::new(&dir).join(name.replace("::", "-")));
        }
        if std::thread::panicking() {
            eprintln!("---- daemon log of {} ----\n{}", self.id, self.log());
        }
    }
}

fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    // Renamed into place: a running script is never rewritten, and nothing
    // executes a file still open for writing.
    let new = path.with_extension("new");
    crate::write(&new, &format!("#!/bin/sh\n{body}"));
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(new, path).unwrap();
}
