//! The key of a host SSH doesn't know yet: shown to the user, and trusted if
//! they say so. SSH itself asks, checks the answer and writes `known_hosts`,
//! with the user's own configuration ([`super::ssh`]).

use std::time::Duration;

use super::ssh::{self, Answers};
use crate::Config;
use crate::local_api::HostKey;

/// How long SSH has to get to its question.
const ANSWER: Duration = Duration::from_secs(30);

/// Connects up to the host key, and answers the question about it, if there
/// is one, with `answer`. Returns the question and what SSH said.
async fn ask(cfg: &Config, destination: &str, answer: Option<&str>) -> anyhow::Result<(Option<HostKey>, String)> {
    let client = ssh::client(
        cfg,
        &[
            "StrictHostKeyChecking=ask",
            "FingerprintHash=sha256",
            "VisualHostKey=no",
            // The host key comes first. Logging in is not what this is about.
            "PreferredAuthentications=none",
            "ControlPath=none",
        ],
    );
    let answers = Answers { host_key: answer, to: &[] };
    let ran = ssh::run(cfg, client, destination, "true", "", answers, ANSWER).await?;
    Ok((ran.asked.iter().find_map(|question| read_question(question)), ran.said))
}

/// What SSH asks about, from its words:
///
/// ```text
/// The authenticity of host 'laptop (192.0.2.7)' can't be established.
/// ED25519 key fingerprint is: SHA256:...
/// This host key is known by the following other names/addresses:
///     ~/.ssh/known_hosts:4: laptop.lan
/// ```
fn read_question(question: &str) -> Option<HostKey> {
    let host = question.split_once("host '")?.1.split_once('\'')?.0.to_string();
    let line = question.lines().find(|line| line.contains("key fingerprint is"))?;
    let kind = line.split_whitespace().next()?.to_string();
    let fingerprint =
        line.split_whitespace().find(|word| word.starts_with("SHA256:"))?.trim_end_matches('.').to_string();
    let others = question.lines().skip_while(|line| !line.contains("following other names")).skip(1);
    let known_as = others
        .take_while(|line| line.starts_with("    "))
        .filter_map(|line| line.rsplit_once(": ").map(|(_, name)| name.trim().to_string()))
        .collect();
    Some(HostKey { host, kind, fingerprint, known_as })
}

/// The key SSH asks about at `destination`. `None` if it asks nothing: the
/// host is known, or its key is another one than before, which SSH refuses.
pub(crate) async fn unknown(cfg: &Config, destination: &str) -> Option<HostKey> {
    match ask(cfg, destination, None).await {
        Ok((key, _)) => key,
        Err(e) => {
            tracing::info!("looking at the host key of {destination}: {e:#}");
            None
        }
    }
}

/// Has SSH trust the key with `fingerprint` at `destination`, and no other:
/// the fingerprint is the answer, which SSH compares itself. Returns what
/// SSH said.
pub(crate) async fn trust(cfg: &Config, destination: &str, fingerprint: &str) -> anyhow::Result<String> {
    Ok(ask(cfg, destination, Some(fingerprint)).await?.1)
}

/// Whether it is a fingerprint, so no `yes` to whatever key is there.
pub(crate) fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|hash| {
        hash.len() == 43 && hash.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
    })
}
