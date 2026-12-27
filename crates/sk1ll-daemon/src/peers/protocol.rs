//! What two daemons say to each other, over any byte stream: one JSON value
//! per line, a [`Message::Bundle`]'s bytes following its line. The side that
//! connected says [`Hello`] first and gets an [`Answer`]; once that is
//! [`Verdict::Connected`], both send [`Message`]s as they like. Before that,
//! each proves that it knows the link's key ([`proof`]) without sending it:
//! an address may lead to another Machine by now. Only one that asks to be
//! linked sends the key, which is new to the other side.
//!
//! There is no message to run something, to read a file or to list anything:
//! a peer can only offer and ask for commits of the shared branch, say how
//! its Machine is, and, where the user allowed it, change the Assignment.

use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::local_api::{AssignmentChanges, AssignmentSnapshot, AssignmentUpdate, MachineName, MachineReport};

/// Both sides must speak the same one.
pub(crate) const PROTOCOL: u32 = 1;

/// The longest line taken: a report of thousands of items fits.
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// The largest bundle taken.
pub(crate) const MAX_BUNDLE: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Purpose {
    /// Only to see who answers.
    Probe,
    /// To be linked, once the user there agrees.
    Pair,
    /// The link's session.
    Connect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Hello {
    /// [`PROTOCOL`]. First, so that it can be read off a hello of any version.
    pub(crate) sk1ll_peer: u32,
    /// The sk1ll release, for messages.
    pub(crate) version: String,
    pub(crate) machine: MachineName,
    /// The first commits of its repo's history: two repos are one if they
    /// share one. Empty: it has no repo yet.
    pub(crate) roots: Vec<String>,
    pub(crate) purpose: Purpose,
    /// Random, for the other side's [`proof`]; empty in a probe, and in an answer.
    #[serde(default)]
    pub(crate) nonce: String,
}

/// Follows [`Verdict::Prove`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Claim {
    #[serde(default)]
    pub(crate) proof: String,
    /// In a request to be linked, unless the other side has the key already.
    #[serde(default)]
    pub(crate) key: String,
}

/// The side of a connection a [`proof`] is from.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) enum Side {
    Dials,
    Answers,
}

/// Shows that `side` knows the link's `key`, in this connection only.
/// `dials` and `answers`: each side's identity and nonce.
pub(crate) fn proof(key: &str, side: Side, dials: (&str, &str), answers: (&str, &str)) -> String {
    // JSON keeps the parts apart.
    sk1ll_core::hash::hash_str(&serde_json::json!(["sk1ll link", side, dials, answers, key]).to_string())
}

impl Hello {
    /// Whether who it says it is can be kept and shown: a valid identity,
    /// and a name of ordinary length without control characters.
    pub(crate) fn is_proper(&self) -> bool {
        sk1ll_core::git::exchange::peer_ref(&self.machine.id).is_ok() && is_name(&self.machine.name)
    }
}

pub(crate) fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.contains(char::is_control)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Answer {
    pub(crate) sk1ll_peer: u32,
    /// Who answers; `None` if it can't say (no daemon runs there).
    #[serde(default)]
    pub(crate) hello: Option<Hello>,
    pub(crate) verdict: Verdict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub(crate) enum Verdict {
    /// Answers a probe.
    Here,
    /// Asks for a [`Claim`]. `proof`: this side's, if it has a link with
    /// that Machine.
    Prove {
        nonce: String,
        #[serde(default)]
        proof: String,
    },
    /// The user there has yet to agree; another answer follows.
    Waiting,
    Connected,
    Refused {
        reason: Refusal,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Refusal {
    /// Another protocol version.
    Incompatible,
    /// No link with that key: never made, or removed.
    NotLinked,
    /// The user there said no.
    Declined,
    /// The two repos share no history.
    OtherRepo,
    /// The link has a session already.
    Busy,
    /// No daemon runs there.
    NotRunning,
}

/// How a Machine is: names, ids and commits, never content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PeerState {
    pub(crate) machine: MachineName,
    /// Its Baseline is the commit it has applied, and offers.
    pub(crate) report: MachineReport,
    pub(crate) assignment: AssignmentSnapshot,
    /// The other side may change that Assignment.
    pub(crate) may_manage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Message {
    State(Box<PeerState>),
    /// Asks for the history of `tip`, which a [`Message::State`] offered.
    /// `have`: commits already there.
    Want {
        tip: String,
        have: Vec<String>,
    },
    /// `size` bytes of a Git bundle follow the line.
    Bundle {
        tip: String,
        size: u64,
    },
    /// `tip` is not offered any more.
    Gone {
        tip: String,
    },
    /// Asks for a change of the Assignment, against the revision it names.
    Set {
        request: u64,
        changes: AssignmentChanges,
    },
    Done {
        request: u64,
        outcome: Outcome,
    },
    /// Still here.
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum Outcome {
    Changed {
        update: AssignmentUpdate,
    },
    /// Nothing was changed: `stale` if the Assignment had moved on.
    Refused {
        stale: bool,
        message: String,
    },
}

/// Reads one line; `None` at the end of the stream.
pub(crate) async fn read_line<R: AsyncBufRead + Unpin>(from: &mut R) -> anyhow::Result<Option<String>> {
    let mut line = Vec::new();
    let mut limited = from.take(MAX_LINE);
    limited.read_until(b'\n', &mut line).await?;
    match line.pop() {
        None => Ok(None),
        Some(b'\n') => Ok(Some(String::from_utf8(line)?)),
        Some(_) if limited.limit() == 0 => anyhow::bail!("a line is too long"),
        Some(_) => anyhow::bail!("the connection ended in the middle of a line"),
    }
}

pub(crate) async fn read<T: DeserializeOwned, R: AsyncBufRead + Unpin>(from: &mut R) -> anyhow::Result<Option<T>> {
    Ok(match read_line(from).await? {
        Some(line) => Some(serde_json::from_str(&line)?),
        None => None,
    })
}

pub(crate) async fn write<T: Serialize, W: AsyncWrite + Unpin>(to: &mut W, value: &T) -> anyhow::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    to.write_all(&line).await?;
    to.flush().await?;
    Ok(())
}

/// Reads the `size` bytes that follow a [`Message::Bundle`] into `file`.
pub(crate) async fn read_bundle<R: AsyncRead + Unpin>(from: &mut R, size: u64, file: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(size <= MAX_BUNDLE, "the history sent is too large ({size} bytes)");
    let mut out = tokio::fs::File::create(file).await?;
    let copied = tokio::io::copy(&mut from.take(size), &mut out).await?;
    out.flush().await?;
    anyhow::ensure!(copied == size, "the connection ended during a transfer");
    Ok(())
}
