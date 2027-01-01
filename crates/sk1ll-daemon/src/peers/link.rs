//! Connections between Machines. One dials the other with the user's own
//! SSH client, whose host check says it is the right host; over there, the
//! one command it runs (`sk1ll peer serve`, best forced in
//! `authorized_keys`) pipes the connection to that Machine's daemon, on a
//! socket of its own beside the local API's, which is never exposed. Once
//! linked, it may also dial the daemon itself ([`direct`]).
//!
//! SSH says which host and account answer. Which Machine it is, and that
//! both users agreed to the link, is settled here: a link has a key only the
//! two Machines know, made when it was asked for, and each user approves the
//! other Machine once. [`Stage`] says how a link gets from one to the other.
//!
//! Nobody watches a daemon dial, so why it can't connect decides what it
//! does next ([`PeerProblem`]): what passes by itself is tried again soon,
//! what a user has to fix only now and then, and the other user's No ends it.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use tokio::io::{AsyncBufRead, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::Child;
use tokio::sync::mpsc;

use super::protocol::{self, Answer, Claim, Hello, PROTOCOL, Purpose, Refusal, Side, Verdict, proof};
use super::{Link, Request, Stage, direct, key, session, ssh};
use crate::daemon::{Daemon, now};
use crate::error::Error;
use crate::local_api::{CheckStep, Event, MachineName, PeerProblem, is_direct};
use sk1ll_core::git::plumbing;

/// How long the other side has to answer, SSH's own connecting included.
const ANSWER: Duration = Duration::from_secs(30);

/// A session that lasted this long was a good one: the next try comes soon.
const GOOD: Duration = Duration::from_secs(30);

/// A problem somebody has to fix is looked at again after this many times
/// the first wait, ten minutes by default. Trying often would only fill logs,
/// or lock this Machine out where failed logins are counted.
const LASTING: u32 = 200;

/// Lines a login script may print before the answer.
const NOISE: usize = 50;

/// What is run on the other Machine, unless its `authorized_keys` forces a
/// command. SSH gives it a short `PATH`, without the directories sk1ll is
/// usually installed in. In quotes that every login shell reads alike.
const SERVE: &str = r#"sh -c 'PATH="$PATH:$HOME/.local/bin:$HOME/.cargo/bin"; exec sk1ll peer serve'"#;

/// Why there is no connection.
enum Fault {
    Problem(PeerProblem),
    /// The other user's answer: the link is at this stage now.
    Over(Stage),
    /// Another destination is no better now: the connection was up and broke,
    /// or the other side has one, which it may not know to be dead yet.
    Later(String),
    /// No answer came, for SSH to say why.
    Silent(String),
}

impl From<PeerProblem> for Fault {
    fn from(problem: PeerProblem) -> Self {
        Self::Problem(problem)
    }
}

/// Anything else that breaks a connection is no worse than a broken one.
impl From<anyhow::Error> for Fault {
    fn from(e: anyhow::Error) -> Self {
        PeerProblem::at(CheckStep::Reach, format!("{e:#}")).into()
    }
}

/// The other side of a connection.
struct Dialed {
    to: Box<dyn AsyncWrite + Send + Unpin>,
    from: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    /// `None`: it was dialed directly.
    ssh: Option<Ssh>,
}

/// An `ssh` running it.
struct Ssh {
    child: Child,
    /// The end of what it said on stderr.
    said: tokio::task::JoinHandle<String>,
}

/// An SSH destination, `host`, `user@host` or `ssh://...`, never an option;
/// or a direct one.
pub(crate) fn check_destination(destination: &str) -> Result<(), Error> {
    if is_direct(destination) {
        return direct::address(destination).map(drop);
    }
    if destination.is_empty()
        || destination.starts_with('-')
        || destination.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Error::BadRequest(format!("`{destination}` is no SSH destination, such as laptop or me@laptop")));
    }
    Ok(())
}

/// Connects to `destination`; a direct one takes the `key` of the link.
async fn dial(d: &Daemon, destination: &str, key: &str) -> Result<Dialed, PeerProblem> {
    if is_direct(destination) {
        let (from, to) = direct::connect(destination, key).await?.into_split();
        return Ok(Dialed { to: Box::new(to), from: BufReader::new(Box::new(from)), ssh: None });
    }
    dial_ssh(d, destination).map_err(|e| PeerProblem::at(CheckStep::Reach, format!("{e:#}")))
}

fn dial_ssh(d: &Daemon, destination: &str) -> anyhow::Result<Dialed> {
    let own = key::options(&d.cfg, destination);
    let mut options = vec![
        "BatchMode=yes",
        // Never a host nobody checked.
        "StrictHostKeyChecking=yes",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        // Tailscale SSH says in a banner why it lets nobody in.
        "LogLevel=INFO",
    ];
    options.extend(own.iter().map(String::as_str));
    let mut ssh = ssh::client(&d.cfg, &options);
    ssh.args(["--", destination, SERVE]);
    let mut child = ssh
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {}", d.cfg.ssh.display()))?;
    let (to, from) = (child.stdin.take().context("no stdin")?, child.stdout.take().context("no stdout")?);
    let mut stderr = child.stderr.take().context("no stderr")?;
    let said = tokio::spawn(async move {
        let (mut tail, mut buffer) = (Vec::new(), [0; 1024]);
        while let Ok(n @ 1..) = stderr.read(&mut buffer).await {
            tail.extend_from_slice(&buffer[..n]);
            let excess = tail.len().saturating_sub(4096);
            tail.drain(..excess);
        }
        String::from_utf8_lossy(&tail).trim().to_string()
    });
    let ssh = Some(Ssh { child, said });
    Ok(Dialed { to: Box::new(to), from: BufReader::new(Box::new(from)), ssh })
}

impl Dialed {
    /// Why no answer came. `heard`: one had, so the way there works.
    async fn why(self, silence: String, heard: bool) -> PeerProblem {
        drop(self.to);
        drop(self.from);
        let Some(Ssh { mut child, mut said }) = self.ssh else { return PeerProblem::at(CheckStep::Reach, silence) };
        let patience = Duration::from_secs(2);
        // It ends by itself unless it was the one not to answer.
        let ended = tokio::time::timeout(patience, child.wait()).await.ok().and_then(Result::ok);
        let _ = child.start_kill();
        let said = tokio::time::timeout(patience, &mut said).await;
        let said = said.ok().and_then(Result::ok).unwrap_or_default();
        if heard {
            return PeerProblem::at(CheckStep::Reach, if said.is_empty() { silence } else { said });
        }
        diagnose(&said, ended.and_then(|status| status.code()), silence)
    }
}

/// What SSH's words and exit code say about a connection that got no answer.
/// Only what is certain to need somebody is said to; the rest may pass.
fn diagnose(said: &str, code: Option<i32>, silence: String) -> PeerProblem {
    let says = |texts: &[&str]| texts.iter().any(|text| said.contains(text));
    let (step, hint) = if says(&["requires an additional check", "https://login.tailscale.com/"]) {
        let hint = "Tailscale SSH wants its user to sign in again, which a Daemon can't do. Use the action \"accept\" \
                    for this Machine in the tailnet's SSH policy instead of \"check\"";
        (CheckStep::Login, hint.to_string())
    } else if says(&["tailnet policy does not permit", "tailscale: failed to"]) {
        let hint = "Tailscale SSH answers there and refused this login: the tailnet's SSH policy decides who gets in \
                    as which user, not authorized_keys";
        (CheckStep::Login, hint.to_string())
    } else if says(&["Host key verification failed", "REMOTE HOST IDENTIFICATION HAS CHANGED"]) {
        let hint = "SSH can't verify the host: its key isn't in known_hosts, or is another one than before";
        (CheckStep::Host, hint.to_string())
    } else if says(&["Permission denied (", "Too many authentication failures"]) {
        let hint = "SSH can't log in without asking: the Daemon needs a dedicated key (`sk1ll peer key`), one without \
                    a passphrase, or an agent it can reach";
        (CheckStep::Login, hint.to_string())
    } else if matches!(code, Some(126 | 127)) {
        let hint = "sk1ll doesn't start there: it is looked for in the PATH, ~/.local/bin and ~/.cargo/bin, or where \
                    the command in authorized_keys says";
        (CheckStep::Program, hint.to_string())
    } else if says(&["unrecognized subcommand"]) {
        (CheckStep::Program, "the sk1ll there is too old to be linked: install the same release on both".to_string())
    } else if matches!(code, Some(0..=254)) {
        (CheckStep::Daemon, silence)
    } else {
        // SSH exits with 255 and its reason last. Otherwise what it said may be
        // no more than the host's greeting.
        (CheckStep::Reach, if code == Some(255) && !said.is_empty() { String::new() } else { silence })
    };
    let message = [hint.as_str(), said].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(". ");
    PeerProblem::at(step, crate::auth::redact(&message))
}

/// Whether a dedicated key would get past `problem`: Tailscale SSH looks at no key.
pub(crate) fn needs_key(problem: &PeerProblem) -> bool {
    problem.step == CheckStep::Login && !problem.message.starts_with("Tailscale SSH")
}

/// Reads the answer, past what a login script printed before it.
async fn answer<R: AsyncBufRead + Unpin>(from: &mut R) -> Result<Answer, Fault> {
    for _ in 0..NOISE {
        let line = protocol::read_line(from).await.map_err(|e| Fault::Silent(format!("{e:#}")))?;
        let Some(line) = line else { return Err(Fault::Silent("the other side ended the connection".into())) };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let Some(theirs) = value.get("sk1ll_peer").and_then(serde_json::Value::as_u64) else { continue };
        let protocol = |message: String| Fault::Problem(PeerProblem::at(CheckStep::Protocol, message));
        if theirs != u64::from(PROTOCOL) {
            return Err(protocol(format!(
                "it speaks peer protocol {theirs}, this Machine speaks {PROTOCOL}: run the same sk1ll on both"
            )));
        }
        return serde_json::from_value(value).map_err(|e| protocol(format!("reading its answer: {e}")));
    }
    Err(PeerProblem::at(CheckStep::Program, "something other than sk1ll answers there").into())
}

/// Says `hello` and reads the first answer.
async fn greet(dialed: &mut Dialed, hello: &Hello) -> Result<Answer, Fault> {
    let greeting = async {
        // If this fails, what SSH says is why.
        let _ = protocol::write(&mut dialed.to, hello).await;
        answer(&mut dialed.from).await
    };
    let late = |_| Fault::Silent("no answer in time".into());
    tokio::time::timeout(ANSWER, greeting).await.map_err(late)?
}

impl Daemon {
    pub(crate) fn hello(&self, purpose: Purpose, nonce: &str) -> Hello {
        let root = self.repo_root();
        Hello {
            sk1ll_peer: PROTOCOL,
            version: sk1ll_core::VERSION.to_string(),
            machine: MachineName { id: self.peers.id().to_string(), name: self.machine_id.clone() },
            roots: if self.require_repo().is_ok() { plumbing::roots(root).unwrap_or_default() } else { Vec::new() },
            purpose,
            nonce: nonce.to_string(),
        }
    }

    async fn our_hello(self: &Arc<Self>, purpose: Purpose, nonce: &str) -> anyhow::Result<Hello> {
        let nonce = nonce.to_string();
        Ok(self.reading(move |d| Ok(d.hello(purpose, &nonce))).await?)
    }
}

/// Whether two repos can be one: they share a first commit, or one of them
/// has none yet. A link's `root` holds both to the repo it was made for.
fn same_repo(ours: &[String], theirs: &[String], root: Option<&String>) -> bool {
    let held = |roots: &[String]| roots.is_empty() || root.is_none_or(|root| roots.contains(root));
    held(ours) && held(theirs) && (ours.is_empty() || theirs.is_empty() || ours.iter().any(|r| theirs.contains(r)))
}

const OTHER_REPO: &str = "the two Machines have different skills repos, which can't be put together; a Machine takes \
                          part in another's repo by starting without one of its own";

/// A refusal that isn't the other user's answer to the link.
fn refusal(reason: Refusal, message: String) -> PeerProblem {
    let step = match reason {
        Refusal::Incompatible => CheckStep::Protocol,
        Refusal::NotRunning => CheckStep::Daemon,
        Refusal::OtherRepo => CheckStep::Repo,
        Refusal::NotLinked | Refusal::Declined => CheckStep::Machine,
        // The session it means ends, or is this link's.
        Refusal::Busy => CheckStep::Reach,
    };
    PeerProblem::at(step, message)
}

/// Asks who answers at `destination`, and changes nothing. If that is to be
/// the Machine of `link`, another one is a problem.
pub(crate) async fn probe(d: &Arc<Daemon>, destination: &str, link: Option<&Link>) -> Result<Hello, PeerProblem> {
    let broken = |e: anyhow::Error| PeerProblem::at(CheckStep::Reach, format!("{e:#}"));
    let hello = d.our_hello(Purpose::Probe, "").await.map_err(broken)?;
    let mut dialed = match link {
        None if is_direct(destination) => dial_known(d, destination).await?,
        _ => dial(d, destination, link.map_or("", |link| &link.key)).await?,
    };
    let theirs = match greet(&mut dialed, &hello).await {
        Ok(Answer { verdict: Verdict::Refused { reason, message }, .. }) => return Err(refusal(reason, message)),
        Ok(Answer { hello: Some(hello), .. }) => hello,
        Ok(_) => return Err(PeerProblem::at(CheckStep::Protocol, "the other side didn't say who it is")),
        Err(Fault::Problem(problem)) => return Err(problem),
        Err(Fault::Silent(silence)) => return Err(dialed.why(silence, false).await),
        Err(Fault::Over(_) | Fault::Later(_)) => {
            return Err(PeerProblem::at(CheckStep::Machine, "it has no such link"));
        }
    };
    if !theirs.is_proper() {
        return Err(PeerProblem::at(CheckStep::Protocol, "the other side doesn't say properly who it is"));
    }
    if theirs.machine.id == hello.machine.id {
        return Err(PeerProblem::at(CheckStep::Machine, format!("{destination} is this Machine")));
    }
    // Before the repos: those of another Machine say nothing about the link.
    if let Some(link) = link.filter(|link| link.id != theirs.machine.id) {
        return Err(another(destination, &theirs, link));
    }
    if !same_repo(&hello.roots, &theirs.roots, None) {
        return Err(PeerProblem::at(CheckStep::Repo, OTHER_REPO));
    }
    Ok(theirs)
}

/// Connects to a direct destination as whichever link is known there.
async fn dial_known(d: &Daemon, destination: &str) -> Result<Dialed, PeerProblem> {
    for link in d.peers.links().iter().filter(|link| link.stage == Stage::Linked) {
        match dial(d, destination, &link.key).await {
            Err(problem) if problem.step == CheckStep::Login => {}
            dialed => return dialed,
        }
    }
    let message = format!(
        "no Machine linked with this one answers at {destination}. Linking takes an SSH destination; a direct one can \
         be added after that"
    );
    Err(PeerProblem::at(CheckStep::Login, message))
}

/// Keeps every link this Machine dials connected.
pub(crate) async fn dial_all(d: Arc<Daemon>) {
    let mut changes = d.peers.changes();
    let mut dialing: BTreeMap<String, (String, tokio::task::JoinHandle<()>)> = BTreeMap::new();
    loop {
        changes.borrow_and_update();
        // By key: a link made anew is another one, and what still waits for
        // the old one's answer is to end.
        let links = d.peers.links().into_iter().filter(|link| link.stage.dials());
        let wanted: BTreeMap<String, String> = links.map(|link| (link.id, link.key)).collect();
        dialing.retain(|id, (key, task)| {
            let keep = wanted.get(id) == Some(key) && !task.is_finished();
            if !keep {
                task.abort();
            }
            keep
        });
        for (id, key) in wanted {
            let (d, link) = (d.clone(), id.clone());
            dialing.entry(id).or_insert_with(|| (key.clone(), tokio::spawn(keep(d, link, key))));
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

/// Dials the link again and again, less and less often while it fails, until
/// it is replaced or the other user has ended it. Its destinations are tried
/// in their order; one whose problem lasts is held back by itself, so that
/// it doesn't hold up the others.
async fn keep(d: Arc<Daemon>, id: String, key: String) {
    let retry = d.cfg.peer_retry;
    let mut wait = retry;
    let mut changes = d.peers.changes();
    let mut held: BTreeMap<String, Instant> = BTreeMap::new();
    'again: while let Some(link) = d.peers.link(&id).filter(|link| link.key == key && link.stage.dials()) {
        held.retain(|to, until| link.destinations.contains(to) && *until > Instant::now());
        for to in &link.destinations {
            // The other Machine may have connected here.
            if d.peers.session(&id).is_some() {
                break;
            }
            if held.contains_key(to) {
                continue;
            }
            // It has the link's key only once its user agreed.
            if link.stage == Stage::Asked && is_direct(to) {
                continue;
            }
            let started = Instant::now();
            let ended = connect_best(&d, &link, to).await;
            if started.elapsed() >= GOOD {
                wait = retry;
            }
            match ended {
                Ended::Moved { better } => {
                    if let Some(better) = better {
                        held.remove(&better);
                    }
                    continue 'again;
                }
                Ended::Connection(Ok(())) => break,
                Ended::Connection(Err(Fault::Over(stage))) => {
                    tracing::info!("{} says the link is {stage:?}", link.name);
                    match d.settle_link(&link, &link.name, stage) {
                        Ok(()) => {
                            d.event(Event::Peers);
                            return;
                        }
                        Err(e) => tracing::warn!("saving that: {e:#}"),
                    }
                    break;
                }
                // From the preferred one again, after a moment.
                Ended::Connection(Err(Fault::Later(message))) => {
                    problem(&d, &link, to, PeerProblem::at(CheckStep::Reach, message));
                    break;
                }
                Ended::Connection(Err(Fault::Silent(message))) => {
                    problem(&d, &link, to, PeerProblem::at(CheckStep::Reach, message));
                }
                Ended::Connection(Err(Fault::Problem(why))) => {
                    if why.lasting {
                        held.insert(to.clone(), Instant::now() + retry * LASTING);
                    }
                    problem(&d, &link, to, why);
                }
            }
        }
        let first = held.values().min().filter(|_| held.len() == link.destinations.len());
        let pause = async {
            match first {
                Some(until) => tokio::time::sleep_until((*until).into()).await,
                None if link.destinations.is_empty() => std::future::pending().await,
                None => tokio::time::sleep(wait).await,
            }
        };
        tokio::select! {
            () = pause => wait = (wait * 2).min(retry * 20),
            // The user changed something: worth a try at once.
            _ = changes.changed() => {
                wait = retry;
                held.clear();
            }
        }
    }
}

/// How a connection to a destination came to its end.
enum Ended {
    Connection(Result<(), Fault>),
    /// This Machine ended it: for a better destination, or because the link
    /// or this destination is gone.
    Moved {
        better: Option<String>,
    },
}

/// Connects `link` over `to`, until that ends or a preferred destination
/// works again.
async fn connect_best(d: &Arc<Daemon>, link: &Link, to: &str) -> Ended {
    let connection = connect(d, link, to);
    let dropped = dropped(d, link, to);
    tokio::pin!(connection, dropped);
    let better = tokio::select! {
        ended = &mut connection => return Ended::Connection(ended),
        () = &mut dropped => None,
        better = better(d, link, to) => Some(better),
    };
    if let (Some(better), Some(session)) = (&better, d.peers.session(&link.id)) {
        tracing::info!("moving the connection to {} from {to} to {better}", link.name);
        let _ = session.send(super::Command::HandOver);
        tokio::select! {
            _ = &mut connection => {}
            () = &mut dropped => {}
        }
    }
    d.event(Event::Peers);
    Ended::Moved { better }
}

/// Returns once `link` isn't to be reached at `to` any more.
async fn dropped(d: &Daemon, link: &Link, to: &str) {
    let mut changes = d.peers.changes();
    let wanted = || {
        let now = d.peers.link(&link.id);
        now.is_some_and(|now| now.key == link.key && now.stage.dials() && now.destinations.iter().any(|at| at == to))
    };
    while wanted() {
        if changes.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// Returns a destination the user prefers to `to` once the Machine answers
/// there, while the link is connected over `to`. Looks now and then, and at
/// once when the user changed or checked something.
async fn better(d: &Arc<Daemon>, link: &Link, to: &str) -> String {
    let mut changes = d.peers.changes();
    loop {
        tokio::select! {
            () = tokio::time::sleep(d.cfg.peer_retry * LASTING) => {}
            changed = changes.changed() => if changed.is_err() { std::future::pending().await },
        }
        if d.peers.connected_to(&link.id).as_deref() != Some(to) {
            continue;
        }
        let destinations = d.peers.link(&link.id).map(|link| link.destinations).unwrap_or_default();
        for preferred in destinations.iter().take_while(|at| *at != to) {
            match probe(d, preferred, Some(link)).await {
                Ok(_) => return preferred.clone(),
                Err(why) => problem(d, link, preferred, why),
            }
        }
    }
}

fn problem(d: &Daemon, link: &Link, to: &str, problem: PeerProblem) {
    let problem = PeerProblem { message: crate::auth::redact(&problem.message), ..problem };
    if d.peers.set_problem(&link.id, Some(to), Some(problem.clone())) {
        tracing::info!("can't reach {} at {to}: {}", link.name, problem.message);
    }
    d.event(Event::Peers);
}

fn another(destination: &str, theirs: &Hello, link: &Link) -> PeerProblem {
    let message = format!(
        "another Machine answers at {destination}: {} ({}), not {} ({}). If that is intended, take this destination from \
         the link and add that Machine",
        theirs.machine.name, theirs.machine.id, link.name, link.id
    );
    PeerProblem::at(CheckStep::Machine, message)
}

/// One connection of `link`, from dialing to its end.
async fn connect(d: &Arc<Daemon>, link: &Link, destination: &str) -> Result<(), Fault> {
    let purpose = if link.stage == Stage::Linked { Purpose::Connect } else { Purpose::Pair };
    let hello = d.our_hello(purpose, &super::random_hex(32)?).await?;
    let mut dialed = dial(d, destination, &link.key).await?;
    let mut heard = false;
    let theirs = match agree(d, link, destination, &hello, &mut dialed, &mut heard).await {
        Ok(theirs) => theirs,
        Err(Fault::Silent(silence)) => return Err(dialed.why(silence, heard).await.into()),
        Err(fault) => return Err(fault),
    };
    // Refused: it connected here meanwhile, or the link was removed.
    let Ok(commands) = d.peers.begin(&link.id, &link.key, Some(destination)) else { return Ok(()) };
    let Dialed { to, from, ssh: _ssh } = dialed;
    converse(d, link, &hello, &theirs, commands, from, to).await.map_err(|e| Fault::Later(format!("{e:#}")))
}

/// Greets the other Machine and waits until it takes the connection.
async fn agree(
    d: &Arc<Daemon>,
    link: &Link,
    destination: &str,
    hello: &Hello,
    dialed: &mut Dialed,
    heard: &mut bool,
) -> Result<Hello, Fault> {
    let mut answered = greet(dialed, hello).await?;
    // It knows the link's key, or was just told it.
    let mut shares_key = false;
    loop {
        *heard = true;
        if let Some(theirs) = &answered.hello
            && theirs.machine.id != link.id
        {
            return Err(another(destination, theirs, link).into());
        }
        match (answered.verdict, answered.hello) {
            (Verdict::Prove { nonce, proof: shown }, Some(theirs)) if !shares_key => {
                let (dials, answers) = ((&*hello.machine.id, &*hello.nonce), (&*theirs.machine.id, &*nonce));
                let knows = shown == proof(&link.key, Side::Answers, dials, answers);
                let claim = match hello.purpose {
                    _ if knows => Claim { proof: proof(&link.key, Side::Dials, dials, answers), key: String::new() },
                    Purpose::Pair => Claim { proof: String::new(), key: link.key.clone() },
                    // It is linked with this Machine by another key: this link is over.
                    _ => return Err(Fault::Over(Stage::Removed)),
                };
                shares_key = true;
                // If this fails, what SSH says is why.
                let _ = protocol::write(&mut dialed.to, &claim).await;
                let late = |_| Fault::Silent("no answer in time".into());
                answered = tokio::time::timeout(ANSWER, answer(&mut dialed.from)).await.map_err(late)??;
            }
            (Verdict::Connected, Some(theirs)) if shares_key => {
                // Checked on both ends: each trusts only itself.
                if !same_repo(&hello.roots, &theirs.roots, link.root.as_ref()) {
                    return Err(PeerProblem::at(CheckStep::Repo, OTHER_REPO).into());
                }
                return Ok(theirs);
            }
            (Verdict::Waiting, _) if shares_key => {
                d.peers.set_problem(&link.id, Some(destination), None);
                d.event(Event::Peers);
                answered = answer(&mut dialed.from).await?;
            }
            // Only the Machine itself, whose identity was just checked, ends a link.
            (Verdict::Refused { reason: Refusal::Declined, .. }, Some(_)) => return Err(Fault::Over(Stage::Declined)),
            (Verdict::Refused { reason: Refusal::NotLinked, .. }, Some(_)) if hello.purpose == Purpose::Connect => {
                return Err(Fault::Over(Stage::Removed));
            }
            (Verdict::Refused { reason: Refusal::Busy, message }, _) => return Err(Fault::Later(message)),
            (Verdict::Refused { reason, message }, _) => return Err(refusal(reason, message).into()),
            (Verdict::Connected | Verdict::Waiting | Verdict::Prove { .. } | Verdict::Here, _) => {
                return Err(PeerProblem::at(CheckStep::Protocol, "the other side didn't take the connection").into());
            }
        }
    }
}

/// Runs the session of an agreed connection.
async fn converse<R, W>(
    d: &Arc<Daemon>,
    link: &Link,
    ours: &Hello,
    theirs: &Hello,
    mut commands: mpsc::UnboundedReceiver<super::Command>,
    from: R,
    to: W,
) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let id = link.id.as_str();
    let shared = ours.roots.iter().find(|root| theirs.roots.contains(root)).cloned();
    d.settle_link(link, &theirs.machine.name, Stage::Linked)?;
    d.peers.update(id, |link| {
        link.name = theirs.machine.name.clone();
        link.last_contact = Some(now());
        link.root = link.root.take().or(shared);
    })?;
    tracing::info!("connected to {}", theirs.machine.name);
    if link.stage == Stage::Asked && link.destinations.iter().any(|to| is_direct(to)) {
        // Worth a try from now on.
        d.peers.try_again();
    }
    let result = session::run(d.clone(), id, &mut commands, from, to).await;
    d.peers.end(id, commands);
    d.event(Event::Peers);
    result
}

/// Answers the connections `sk1ll peer serve` pipes to the daemon.
pub(crate) async fn listen(d: Arc<Daemon>, mut listener: crate::api::PeerChecked) {
    loop {
        let (stream, _) = axum::serve::Listener::accept(&mut listener).await;
        let d = d.clone();
        tokio::spawn(async move {
            if let Err(e) = take_call(&d, stream, None).await {
                tracing::info!("a peer connection ended: {e:#}");
            }
        });
    }
}

/// Answers one connection. `direct`: the link whose key let it in, if it came
/// without SSH; it is for that link only.
pub(super) async fn take_call(d: &Arc<Daemon>, stream: UnixStream, direct: Option<&Link>) -> anyhow::Result<()> {
    let (from, mut to) = stream.into_split();
    let mut from = BufReader::new(from);
    let line = tokio::time::timeout(ANSWER, protocol::read_line(&mut from)).await.context("no hello in time")??;
    let Some(line) = line else { return Ok(()) };
    let value: serde_json::Value = serde_json::from_str(&line).context("reading its hello")?;
    let ours = d.our_hello(Purpose::Connect, "").await?;
    let answer = |verdict| Answer { sk1ll_peer: PROTOCOL, hello: Some(ours.clone()), verdict };
    let refused = |reason, message: &str| answer(Verdict::Refused { reason, message: message.to_string() });

    if value.get("sk1ll_peer").and_then(serde_json::Value::as_u64) != Some(u64::from(PROTOCOL)) {
        let message = format!("{} speaks another peer protocol: run the same sk1ll on both", d.machine_id);
        return protocol::write(&mut to, &refused(Refusal::Incompatible, &message)).await;
    }
    let theirs: Hello = serde_json::from_value(value).context("reading its hello")?;
    let id = theirs.machine.id.clone();
    if theirs.purpose == Purpose::Probe {
        return protocol::write(&mut to, &answer(Verdict::Here)).await;
    }
    if id == ours.machine.id || !theirs.is_proper() {
        return protocol::write(&mut to, &refused(Refusal::NotLinked, "that is no Machine to link")).await;
    }
    if direct.is_some_and(|link| link.id != id) {
        return protocol::write(&mut to, &refused(Refusal::NotLinked, "the connection is another Machine's")).await;
    }
    // One the other side has ended needs a new agreement.
    let link = d.peers.link(&id).filter(|link| link.stage.dials());
    let nonce = super::random_hex(32)?;
    let shows = |side| {
        let of = |link: &Link| proof(&link.key, side, (&id, &theirs.nonce), (&ours.machine.id, &nonce));
        link.as_ref().map(of).unwrap_or_default()
    };
    protocol::write(&mut to, &answer(Verdict::Prove { nonce: nonce.clone(), proof: shows(Side::Answers) })).await?;
    let claim =
        tokio::time::timeout(ANSWER, protocol::read::<Claim, _>(&mut from)).await.context("no proof in time")??;
    let Some(claim) = claim else { return Ok(()) };
    let proven = !claim.proof.is_empty() && claim.proof == shows(Side::Dials);
    let ours_too = link.as_ref().filter(|link| proven || link.key == claim.key);
    let key = ours_too.map_or(claim.key, |link| link.key.clone());
    if key.is_empty() {
        return protocol::write(&mut to, &refused(Refusal::NotLinked, "that is no Machine to link")).await;
    }
    if !same_repo(&ours.roots, &theirs.roots, ours_too.and_then(|link| link.root.as_ref())) {
        return protocol::write(&mut to, &refused(Refusal::OtherRepo, OTHER_REPO)).await;
    }
    if ours_too.is_none() {
        if theirs.purpose == Purpose::Connect || direct.is_some() {
            let message = format!("{} has no such link", d.machine_id);
            return protocol::write(&mut to, &refused(Refusal::NotLinked, &message)).await;
        }
        if d.peers.declined(&key) {
            let message = format!("the user of {} declined", d.machine_id);
            return protocol::write(&mut to, &refused(Refusal::Declined, &message)).await;
        }
        let (answered, mut waiting) = mpsc::unbounded_channel();
        let connection = d.peers.request(Request {
            machine: theirs.machine.clone(),
            key: key.clone(),
            roots: theirs.roots.clone(),
            at: now(),
            answer: answered,
        });
        d.event(Event::Peers);
        protocol::write(&mut to, &answer(Verdict::Waiting)).await?;
        let agreed = tokio::select! {
            agreed = waiting.recv() => agreed,
            // It says nothing until it is answered: this is its end.
            _ = protocol::read_line(&mut from) => None,
        };
        d.peers.withdraw(&id, connection);
        d.event(Event::Peers);
        match agreed {
            Some(true) => {}
            Some(false) => {
                let message = format!("the user of {} declined", d.machine_id);
                return protocol::write(&mut to, &refused(Refusal::Declined, &message)).await;
            }
            None => return Ok(()),
        }
    }
    let commands = match d.peers.begin(&id, &key, None) {
        Ok(commands) => commands,
        Err(Refusal::Busy) => {
            return protocol::write(&mut to, &refused(Refusal::Busy, "the link has a connection already")).await;
        }
        Err(reason) => return protocol::write(&mut to, &refused(reason, "the link was removed")).await,
    };
    let Some(link) = d.peers.link(&id) else { return Ok(()) };
    if let Err(e) = protocol::write(&mut to, &answer(Verdict::Connected)).await {
        d.peers.end(&id, commands);
        return Err(e);
    }
    let result = converse(d, &link, &ours, &theirs, commands, from, to).await;
    if let Err(e) = &result {
        d.peers.set_problem(&id, None, Some(PeerProblem::at(CheckStep::Reach, format!("{e:#}"))));
    }
    result
}

/// `sk1ll peer serve`: pipes this process's stdin and stdout to the daemon's
/// peer socket. The only thing an SSH key for a linked Machine needs to run.
pub fn serve(socket: &Path) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(pipe(socket));
    // Not dropped: that waits for the thread reading stdin, which ends only
    // when SSH closes it, and SSH waits for this process.
    runtime.shutdown_background();
    result
}

async fn pipe(socket: &Path) -> anyhow::Result<()> {
    let mut stdout = tokio::io::stdout();
    let stream = match UnixStream::connect(socket).await {
        Ok(stream) => stream,
        Err(e) => {
            let message = format!("the sk1ll Daemon isn't running there ({}: {e})", socket.display());
            let verdict = Verdict::Refused { reason: Refusal::NotRunning, message };
            return protocol::write(&mut stdout, &Answer { sk1ll_peer: PROTOCOL, hello: None, verdict }).await;
        }
    };
    let (mut from, mut to) = stream.into_split();
    let mut stdin = tokio::io::stdin();
    let inward = async {
        let copied = tokio::io::copy(&mut stdin, &mut to).await;
        let _ = to.shutdown().await;
        copied
    };
    let outward = async {
        let copied = tokio::io::copy(&mut from, &mut stdout).await;
        let _ = stdout.flush().await;
        copied
    };
    // Either end's end is the connection's.
    tokio::select! {
        copied = inward => copied.map(drop)?,
        copied = outward => copied.map(drop)?,
    }
    Ok(())
}
