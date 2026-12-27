//! A key of this daemon's own, dedicated to links: made here, installed on
//! the other Machine with the user's own login, and held there to the one
//! command a link needs. With it, nobody has to unlock an agent for a daemon,
//! and a copy of it opens no shell.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use tokio::process::Command;

use super::ssh::{self, Answers, Ran};
use crate::Config;
use crate::local_api::KeyAnswer;
use crate::state::write_private;

/// How long the user's own login may take: an agent may ask them first.
const LOGIN: Duration = Duration::from_secs(90);

const PATIENCE: Duration = Duration::from_secs(30);

/// Printed by a login that runs whatever it is told to.
const OPEN: &str = "sk1ll-this-login-is-open";

/// Printed once the key is in place.
const DONE: &str = "sk1ll-key-installed";

/// One at a time, so that two never make the key.
static SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn dir(cfg: &Config) -> PathBuf {
    cfg.state.with_file_name("ssh")
}

fn path(cfg: &Config) -> PathBuf {
    dir(cfg).join("sk1ll_ed25519")
}

fn destinations_path(cfg: &Config) -> PathBuf {
    dir(cfg).join("destinations.json")
}

/// The destinations known to take the key.
pub(crate) fn destinations(cfg: &Config) -> Vec<String> {
    let bytes = std::fs::read(destinations_path(cfg)).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn note(cfg: &Config, destination: &str) -> anyhow::Result<()> {
    let mut all = destinations(cfg);
    if !all.iter().any(|to| to == destination) {
        all.push(destination.to_string());
        write_private(&destinations_path(cfg), &serde_json::to_vec(&all)?)?;
    }
    Ok(())
}

/// Options that log in with this key alone and ask no agent; none for a
/// destination that isn't known to take it.
pub(crate) fn options(cfg: &Config, destination: &str) -> Vec<String> {
    if destinations(cfg).iter().any(|to| to == destination) { own(cfg) } else { Vec::new() }
}

fn own(cfg: &Config) -> Vec<String> {
    // In quotes, as SSH splits the value at spaces, and `%` starts a token.
    let key = format!("IdentityFile=\"{}\"", path(cfg).display().to_string().replace('%', "%%"));
    let only = ["IdentitiesOnly=yes", "IdentityAgent=none", "PreferredAuthentications=publickey", "ControlPath=none"];
    [key].into_iter().chain(only.map(String::from)).collect()
}

/// What the line in `authorized_keys` with the public `key` prints before
/// anything else. The user's configuration may name keys of their own, which
/// SSH tries too: this tells whose login it was.
fn mark(key: &str) -> String {
    let hash = sk1ll_core::hash::hash_str(key);
    format!("sk1ll-key-{}", hash.rsplit(':').next().unwrap_or_default().get(..16).unwrap_or_default())
}

/// What a login may do.
#[derive(Debug, PartialEq, Eq)]
enum Login {
    /// It is refused, for this reason.
    Refused(String),
    /// It is the dedicated key's, and runs what its line says.
    Held,
    /// It runs something else, whatever it is told to: another key's.
    Other,
    /// It is a shell.
    Open,
}

/// Logs in with `options`, asking nobody, and sees what that may do. `key`:
/// the public one it should be the login of.
async fn login(cfg: &Config, destination: &str, options: &[String], key: &str) -> anyhow::Result<Login> {
    let mut all = vec!["BatchMode=yes", "StrictHostKeyChecking=yes"];
    all.extend(options.iter().map(String::as_str));
    let ssh = ssh::client(cfg, &all);
    let ran = ssh::run(cfg, ssh, destination, &format!("echo {OPEN}"), "", Answers::default(), PATIENCE).await?;
    Ok(match ran.code {
        _ if ran.out.contains(OPEN) => Login::Open,
        _ if !key.is_empty() && ran.out.contains(&mark(key)) => Login::Held,
        Some(0..=254) => Login::Other,
        _ => Login::Refused(ran.said),
    })
}

/// Whether `destination` takes the key already, if there is one: another
/// address of a Machine it was installed on does.
pub(crate) async fn recognized(cfg: &Config, destination: &str) -> bool {
    if !path(cfg).exists() {
        return false;
    }
    let Ok(key) = public_key(cfg).await else { return false };
    if !matches!(login(cfg, destination, &own(cfg), &key).await, Ok(Login::Held)) {
        return false;
    }
    note(cfg, destination).inspect_err(|e| tracing::warn!("noting where the key is used: {e:#}")).is_ok()
}

/// The public key, made if there is none.
async fn public_key(cfg: &Config) -> anyhow::Result<String> {
    let path = path(cfg);
    if !path.exists() {
        // Made before, so that it is private.
        write_private(&destinations_path(cfg), &serde_json::to_vec(&destinations(cfg))?)?;
        let mut keygen = Command::new("ssh-keygen");
        keygen.args(["-q", "-t", "ed25519", "-N", "", "-C", "sk1ll", "-f"]).arg(&path);
        let out = keygen.stdin(Stdio::null()).output().await.context("running ssh-keygen")?;
        if !out.status.success() {
            anyhow::bail!("ssh-keygen made no key: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
    }
    let public = path.with_extension("pub");
    let text = std::fs::read_to_string(&public).with_context(|| format!("reading {}", public.display()))?;
    let mut words = text.split_whitespace();
    match (words.next(), words.next()) {
        (Some(kind), Some(key)) => Ok(format!("{kind} {key}")),
        _ => anyhow::bail!("{} holds no public key", public.display()),
    }
}

/// The line for the other Machine's `authorized_keys`: the key may run what
/// a link needs and nothing else. sk1ll is looked for as in [`super::link`],
/// which reads past the [`mark`].
fn authorized(key: &str, machine: &str) -> String {
    let name: String =
        machine.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    format!(
        "command=\"sh -c 'echo {}; PATH=$PATH:$HOME/.local/bin:$HOME/.cargo/bin; exec sk1ll peer serve'\",restrict {key} \
         sk1ll@{name}",
        mark(key)
    )
}

/// Adds `line` on the other side, unless the key is there. Nothing in the
/// file is changed or removed.
fn install(key: &str, line: &str) -> String {
    format!(
        r#"set -eu
umask 077
cd "$HOME"
mkdir -p .ssh
file=.ssh/authorized_keys
if ! grep -qF '{key}' "$file" 2>/dev/null; then
    if [ -s "$file" ] && [ -n "$(tail -c 1 "$file")" ]; then echo >>"$file"; fi
    cat >>"$file" <<'SK1LL_KEY'
{line}
SK1LL_KEY
fi
echo {DONE}
"#
    )
}

/// How setting the key up went.
pub(crate) enum Setup {
    /// The destination takes the key, and holds it to its command.
    Done,
    /// It isn't in use yet. SSH asked this, or can't log in for this reason.
    /// The line is what a user can add by hand.
    Stopped { line: String, asked: Vec<String>, problem: String },
    /// It makes no sense there.
    Pointless(String),
}

/// Installs the key at `destination`, logging in the way the user does.
pub(crate) async fn set_up(
    cfg: &Config,
    machine: &str,
    destination: &str,
    answers: &[KeyAnswer],
) -> anyhow::Result<Setup> {
    let _one = SETUP.lock().await;
    // sshd shuts out an address for a while after a few refused logins, so
    // none is tried that is likely to be refused: a key that isn't known to
    // be there is looked for by [`recognized`], as part of a check.
    let known = !options(cfg, destination).is_empty();
    let key = public_key(cfg).await?;
    if known && login(cfg, destination, &own(cfg), &key).await? == Login::Held {
        return Ok(Setup::Done);
    }
    let none = ["PreferredAuthentications=none".to_string(), "ControlPath=none".to_string()];
    if answers.is_empty() && !matches!(login(cfg, destination, &none, "").await?, Login::Refused(_)) {
        return Ok(Setup::Pointless(
            "SSH there lets this Machine in without any key, as Tailscale SSH does, so a dedicated key would change \
             nothing"
                .into(),
        ));
    }
    let line = authorized(&key, machine);
    let options = ["StrictHostKeyChecking=yes", "NumberOfPasswordPrompts=1", "ControlPath=none"];
    let answers = Answers { host_key: None, to: answers };
    let ssh = ssh::client(cfg, &options);
    let Ran { code, out, said, mut asked } =
        ssh::run(cfg, ssh, destination, "sh", &install(&key, &line), answers, LOGIN).await?;
    if !out.contains(DONE) {
        let mut seen = std::collections::BTreeSet::new();
        asked.retain(|question| !question.contains("authenticity of host") && seen.insert(question.clone()));
        let problem = match code {
            Some(255) | None if said.starts_with("Connection closed by") => format!(
                "{said}. An SSH server may shut a Machine out for a while after a few refused logins: wait a minute, \
                 then try again"
            ),
            Some(255) | None => said,
            _ => format!("the login there can't add a key. {said}").trim().to_string(),
        };
        return Ok(Setup::Stopped { line, asked, problem });
    }
    match login(cfg, destination, &own(cfg), &key).await? {
        Login::Held => {
            note(cfg, destination)?;
            tracing::info!("{destination} takes the dedicated key");
            Ok(Setup::Done)
        }
        Login::Open | Login::Other => Ok(Setup::Pointless(
            "SSH there doesn't take the dedicated key, or doesn't hold it to sk1ll, so it isn't used. Look at the \
             line with it in ~/.ssh/authorized_keys on the other Machine"
                .into(),
        )),
        Login::Refused(why) => Ok(Setup::Stopped {
            line,
            asked: Vec::new(),
            problem: format!("the key is in ~/.ssh/authorized_keys there, but SSH doesn't take it: {why}"),
        }),
    }
}
