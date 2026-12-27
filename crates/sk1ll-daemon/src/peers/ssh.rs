//! Running the user's own SSH client. What it would ask on a terminal, which
//! a daemon doesn't have, it asks a small program ([`ASKPASS`]) instead,
//! which knows only the answers the user gave to those very questions.

use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::Config;
use crate::local_api::KeyAnswer;
use crate::state::write_private;

/// How many questions can be answered at once.
pub(crate) const MAX_ANSWERS: usize = 4;

/// The longest answer: one that surely fits a pipe nobody reads yet.
pub(crate) const MAX_ANSWER: usize = 1024;

/// Notes each question, and answers those it was given an answer to, each
/// once. An answer waits in a named pipe in a directory of the user's own:
/// so it is on no disk, in no command line, and not in the environment, which
/// SSH may be configured to send to the other side (`SendEnv`).
const ASKPASS: &str = r#"#!/bin/sh
# Passes what SSH asks to the sk1ll daemon, and the user's answers back.
# "none": SSH only tells the user to touch a security key.
[ "$SSH_ASKPASS_PROMPT" = none ] && exit 0
printf '%s\0' "$1" >>"$SK1LL_ASKED/asked"
case "$1" in *"authenticity of host"*)
    printf '%s\n' "$SK1LL_HOST_KEY"
    exit
    ;;
esac
answer() {
    [ -n "$2" ] && [ "$1" = "$2" ] || return 0
    mv "$SK1LL_ASKED/$3" "$SK1LL_ASKED/$3.used" 2>/dev/null || return 0
    IFS= read -r said <"$SK1LL_ASKED/$3.used"
    printf '%s\n' "$said"
    exit 0
}
answer "$1" "$SK1LL_PROMPT_0" 0
answer "$1" "$SK1LL_PROMPT_1" 1
answer "$1" "$SK1LL_PROMPT_2" 2
answer "$1" "$SK1LL_PROMPT_3" 3
exit 1
"#;

fn askpass(cfg: &Config) -> anyhow::Result<PathBuf> {
    let path = cfg.state.with_file_name("ssh-askpass");
    if std::fs::read(&path).ok().as_deref() != Some(ASKPASS.as_bytes()) {
        write_private(&path, ASKPASS.as_bytes())?;
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("making {} executable", path.display()))?;
    Ok(path)
}

/// An SSH client with what holds for every connection, and `options`. Those
/// on the command line win over the user's configuration.
pub(crate) fn client(cfg: &Config, options: &[&str]) -> Command {
    let mut ssh = Command::new(&cfg.ssh);
    ssh.args(["-T", "-x", "-a"]);
    for option in ["ClearAllForwardings=yes", "RemoteCommand=none", "ConnectTimeout=15"].iter().chain(options) {
        ssh.args(["-o", option]);
    }
    ssh.kill_on_drop(true);
    ssh
}

/// What the user says to SSH's questions.
#[derive(Default)]
pub(crate) struct Answers<'a> {
    /// The fingerprint of the one new host key to trust.
    pub(crate) host_key: Option<&'a str>,
    pub(crate) to: &'a [KeyAnswer],
}

/// Makes a named pipe at `path` that holds the line `answer` as long as the
/// returned file is open.
fn pipe_with(path: &Path, answer: &str) -> anyhow::Result<std::fs::File> {
    anyhow::ensure!(answer.len() <= MAX_ANSWER, "an answer is too long");
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `name` is a valid C string for the whole call.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error()).context("making a pipe");
    }
    // For both, so that opening it waits for nobody.
    let mut pipe = std::fs::OpenOptions::new().read(true).write(true).open(path).context("opening a pipe")?;
    pipe.write_all(format!("{answer}\n").as_bytes()).context("writing to a pipe")?;
    Ok(pipe)
}

/// How a run of SSH ended.
pub(crate) struct Ran {
    pub(crate) code: Option<i32>,
    pub(crate) out: String,
    pub(crate) said: String,
    /// What it asked, in order.
    pub(crate) asked: Vec<String>,
}

/// Runs `ssh`, made by [`client`], for one `command` at `destination`.
pub(crate) async fn run(
    cfg: &Config,
    mut ssh: Command,
    destination: &str,
    command: &str,
    input: &str,
    answers: Answers<'_>,
    patience: Duration,
) -> anyhow::Result<Ran> {
    // Only its user can look into it.
    let exchange = tempfile::tempdir().context("making a temporary directory")?;
    let asked = exchange.path().join("asked");
    std::fs::write(&asked, "").context("making a temporary file")?;
    ssh.args(["--", destination, command]);
    ssh.env("SSH_ASKPASS", askpass(cfg)?)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SK1LL_ASKED", exchange.path())
        .env("SK1LL_HOST_KEY", answers.host_key.unwrap_or("no"));
    // Open until SSH is done: what nobody read is gone then.
    let mut pipes = Vec::new();
    for i in 0..MAX_ANSWERS {
        let answer = answers.to.get(i);
        ssh.env(format!("SK1LL_PROMPT_{i}"), answer.map_or("", |a| &a.question));
        if let Some(answer) = answer {
            pipes.push(pipe_with(&exchange.path().join(i.to_string()), &answer.answer)?);
        }
    }
    ssh.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = async {
        let mut child = ssh.spawn().with_context(|| format!("running {}", cfg.ssh.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            // If it is gone already, how it ended says why.
            let _ = stdin.write_all(input.as_bytes()).await;
        }
        child.wait_with_output().await.context("waiting for SSH")
    };
    let out = tokio::time::timeout(patience, out).await.context("SSH didn't answer in time")??;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    let questions = std::fs::read_to_string(&asked).context("reading what SSH asked")?;
    Ok(Ran {
        code: out.status.code(),
        out: text(&out.stdout),
        said: text(&out.stderr),
        asked: questions.split_terminator('\0').map(String::from).collect(),
    })
}
