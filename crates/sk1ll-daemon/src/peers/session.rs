//! A connected link: each side says how its Machine is whenever that
//! changes ([`Message::State`]), which also offers the commit it has
//! applied. A side that lacks an offered commit asks for it, and moves onto
//! it if it contains its own history ([`Daemon::advance`]). Its next state
//! then says so, which is the acknowledgement. Nothing is sent while nothing
//! changes, but a ping.
//!
//! Commit never waits for any of this: it changes `HEAD`, the reconcile
//! publishes that, and the session notices.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use sk1ll_core::draft::Relation;
use sk1ll_core::git::{exchange, plumbing};
use tempfile::TempPath;
use tokio::io::{AsyncBufRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

use super::protocol::{self, MAX_BUNDLE, Message, Outcome, PeerState};
use super::{Command, Link};
use crate::daemon::{Daemon, now};
use crate::error::Error;
use crate::local_api::{AssignmentOrigin, Event, MachineName};
use crate::store::AssignmentWrite;

/// A side with nothing to say pings this often.
const PING: Duration = Duration::from_secs(20);

/// A side that hears nothing for this long takes the other for gone.
const SILENCE: Duration = Duration::from_secs(75);

/// Changes this close together are said once.
const COALESCE: Duration = Duration::from_millis(50);

/// How many recent commits a request for history names, besides the tips:
/// after two Machines went apart, the newest of them both have is among them.
const RECENT: usize = 256;

/// How many bundles may wait to be sent. A Machine asks for the next one only
/// once it has the last, whose file may not be gone here yet.
const BUNDLES: usize = 2;

enum Outgoing {
    Message(Message),
    Bundle { tip: String, file: TempPath, _slot: OwnedSemaphorePermit },
}

enum Incoming {
    Message(Message),
    Bundle { tip: String, file: TempPath },
}

struct Session {
    d: Arc<Daemon>,
    id: String,
    out: mpsc::UnboundedSender<Outgoing>,
    said: Option<PeerState>,
    /// The commit asked for, until it came or was refused.
    wanted: Option<String>,
    /// The newest one offered meanwhile, looked at after that.
    next: Option<String>,
    /// The offered commit looked at last: an offer repeated is no news.
    seen: Option<String>,
    requests: u64,
    waiting: HashMap<u64, oneshot::Sender<Outcome>>,
    bundles: Arc<Semaphore>,
}

/// How long an answer that is still missing, and then what was said last, has
/// to arrive before a better connection takes over.
const PARTING: Duration = Duration::from_secs(30);

/// Runs the session of link `id` until either side ends it: `Ok` if this one
/// did (the link was removed, or can be reached a better way).
pub(crate) async fn run<R, W>(
    d: Arc<Daemon>,
    id: &str,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    reader: R,
    writer: W,
) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, outgoing) = mpsc::unbounded_channel();
    let (into, mut incoming) = mpsc::channel(16);
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(write_all(writer, outgoing));
    tasks.spawn(read_all(reader, into));
    let mut session = Session {
        d: d.clone(),
        id: id.to_string(),
        out,
        said: None,
        wanted: None,
        next: None,
        seen: None,
        requests: 0,
        waiting: HashMap::new(),
        bundles: Arc::new(Semaphore::new(BUNDLES)),
    };
    d.event(Event::Peers);
    let mut view = d.subscribe_view();
    let mut links = d.peers.changes();
    // The first tick is at once. Later ones catch what no change announced.
    let mut tick = tokio::time::interval(d.cfg.reconcile_every);
    let mut leaving: Option<tokio::time::Instant> = None;
    loop {
        if leaving.is_some() && session.wanted.is_none() && session.waiting.is_empty() {
            break;
        }
        tokio::select! {
            // An answer still missing is reported as unknown. A transfer may take long.
            () = tokio::time::sleep_until(leaving.unwrap_or_else(tokio::time::Instant::now)),
                if leaving.is_some() && !session.waiting.is_empty() => session.waiting.clear(),
            _ = tick.tick() => session.say().await?,
            changed = view.changed() => {
                changed?;
                tokio::time::sleep(COALESCE).await;
                view.borrow_and_update();
                session.say().await?;
            }
            changed = links.changed() => {
                changed?;
                session.say().await?;
            }
            command = commands.recv() => match command {
                Some(Command::Set { changes, reply }) => {
                    session.requests += 1;
                    let request = session.requests;
                    session.waiting.insert(request, reply);
                    session.send(Message::Set { request, changes: *changes });
                }
                Some(Command::HandOver) => leaving = Some(tokio::time::Instant::now() + PARTING),
                Some(Command::Close) | None => return Ok(()),
            },
            incoming = incoming.recv() => match incoming {
                Some(incoming) => session.take(incoming).await?,
                None => return match tasks.join_next().await {
                    Some(Ok(Err(e))) => Err(e),
                    _ => bail!("the connection ended"),
                },
            },
        }
    }
    // What was said still goes out, then the other side hears the end and
    // closes: nothing is lost that would have to be told as unknown.
    commands.close();
    drop(session);
    let _ = tokio::time::timeout(PARTING, async { while incoming.recv().await.is_some() {} }).await;
    Ok(())
}

async fn write_all<W: AsyncWrite + Unpin>(
    mut to: W,
    mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
) -> anyhow::Result<()> {
    loop {
        match tokio::time::timeout(PING, outgoing.recv()).await {
            Err(_) => protocol::write(&mut to, &Message::Ping).await?,
            Ok(None) => return Ok(()),
            Ok(Some(Outgoing::Message(message))) => protocol::write(&mut to, &message).await?,
            Ok(Some(Outgoing::Bundle { tip, file, _slot })) => {
                let mut bytes = tokio::fs::File::open(&file).await?;
                let size = bytes.metadata().await?.len();
                protocol::write(&mut to, &Message::Bundle { tip, size }).await?;
                tokio::io::copy(&mut bytes, &mut to).await?;
                tokio::io::AsyncWriteExt::flush(&mut to).await?;
            }
        }
    }
}

async fn read_all<R: AsyncBufRead + Unpin>(mut from: R, into: mpsc::Sender<Incoming>) -> anyhow::Result<()> {
    loop {
        let message = tokio::time::timeout(SILENCE, protocol::read::<Message, _>(&mut from))
            .await
            .context("nothing was heard for too long")??;
        let Some(message) = message else { bail!("the other Machine closed the connection") };
        let incoming = match message {
            Message::Ping => continue,
            Message::Bundle { tip, size } => {
                let file = tempfile::NamedTempFile::new()?.into_temp_path();
                protocol::read_bundle(&mut from, size, &file).await?;
                Incoming::Bundle { tip, file }
            }
            message => Incoming::Message(message),
        };
        if into.send(incoming).await.is_err() {
            return Ok(());
        }
    }
}

/// After `link`'s ref was written: takes it back if the link was removed
/// meanwhile. Removing one forgets its ref after the link itself, so one of
/// the two sees the other.
fn still_linked(d: &Daemon, link: &Link) -> Result<(), Error> {
    if d.peers.link(&link.id).is_some_and(|now| now.key == link.key) {
        return Ok(());
    }
    if d.require_repo().is_ok() {
        exchange::forget_peer(d.repo_root(), &link.id)?;
    }
    Err(Error::Conflict("the link was removed".into()))
}

impl Session {
    fn send(&self, message: Message) {
        // The writer is gone only when the connection is; the reader says so.
        let _ = self.out.send(Outgoing::Message(message));
    }

    fn link(&self) -> anyhow::Result<Link> {
        self.d.peers.link(&self.id).context("the link was removed")
    }

    /// Says how this Machine is, if that is news.
    async fn say(&mut self) -> anyhow::Result<()> {
        let link = self.link()?;
        let d = &self.d;
        let state = PeerState {
            machine: MachineName { id: d.peers.id().to_string(), name: d.machine_id.clone() },
            report: d.view().report,
            assignment: (*d.applied()).clone(),
            may_manage: link.may_manage,
        };
        if self.said.as_ref() != Some(&state) {
            self.said = Some(state.clone());
            self.send(Message::State(Box::new(state)));
        }
        Ok(())
    }

    async fn take(&mut self, incoming: Incoming) -> anyhow::Result<()> {
        match incoming {
            Incoming::Message(Message::State(state)) => {
                if !protocol::is_name(&state.machine.name) {
                    bail!("the other Machine has no proper name");
                }
                let tip = state.report.baseline.clone();
                self.d.peers.update(&self.id, |link| {
                    link.name = state.machine.name.clone();
                    link.last_contact = Some(now());
                    link.state = Some(*state);
                })?;
                self.d.event(Event::Peers);
                match tip {
                    Some(tip) if self.seen.as_ref() != Some(&tip) => self.consider(tip).await,
                    _ => Ok(()),
                }
            }
            Incoming::Message(Message::Want { tip, have }) => self.offer(tip, have).await,
            Incoming::Message(Message::Gone { tip }) => {
                if self.wanted.as_ref() == Some(&tip) {
                    self.wanted = None;
                    self.seen = None;
                }
                self.look_at_next().await
            }
            Incoming::Bundle { tip, file } => self.receive(tip, file).await,
            Incoming::Message(Message::Set { request, changes }) => {
                let outcome = self.set_assignment(changes).await?;
                self.send(Message::Done { request, outcome });
                Ok(())
            }
            Incoming::Message(Message::Done { request, outcome }) => {
                if let Some(reply) = self.waiting.remove(&request) {
                    let _ = reply.send(outcome);
                }
                Ok(())
            }
            Incoming::Message(Message::Ping | Message::Bundle { .. }) => Ok(()),
        }
    }

    /// The other Machine is at `tip`: asks for it if it isn't here, else
    /// moves on to it where that is a step forward.
    async fn consider(&mut self, tip: String) -> anyhow::Result<()> {
        if self.wanted.is_some() {
            self.next = Some(tip);
            return Ok(());
        }
        self.seen = Some(tip.clone());
        if !exchange::is_commit_id(&tip) {
            bail!("the other Machine offered an invalid commit");
        }
        let (id, commit) = (self.id.clone(), tip.clone());
        let have = self
            .d
            .reading(move |d| {
                let root = d.repo_root();
                if d.require_repo().is_err() {
                    return Ok(Some(Vec::new()));
                }
                if exchange::has_commit(root, &commit)? {
                    return Ok(None);
                }
                let mut have: Vec<String> = exchange::peer_tip(root, &id)?.into_iter().collect();
                have.extend(plumbing::remote_head(root)?);
                if plumbing::rev(root, "HEAD")?.is_some() {
                    let recent = format!("--max-count={RECENT}");
                    have.extend(plumbing::run(root, &["rev-list", &recent, "HEAD"])?.lines().map(String::from));
                }
                Ok(Some(have))
            })
            .await?;
        match have {
            Some(have) => {
                self.wanted = Some(tip.clone());
                self.send(Message::Want { tip, have });
                Ok(())
            }
            None => {
                let link = self.link()?;
                self.d
                    .exchange(move |d| {
                        exchange::note_peer_tip(d.repo_root(), &link.id, &tip)?;
                        still_linked(d, &link)
                    })
                    .await?;
                self.arrived().await
            }
        }
    }

    /// Sends the history of `tip` if this Machine's branch holds it: nothing
    /// else can be asked for.
    async fn offer(&mut self, tip: String, have: Vec<String>) -> anyhow::Result<()> {
        let Ok(slot) = self.bundles.clone().try_acquire_owned() else {
            bail!("the other Machine asks for more history than it takes");
        };
        let commit = tip.clone();
        let made = self
            .d
            .reading(move |d| {
                let root = d.repo_root();
                let head = plumbing::rev(root, "HEAD")?;
                let ours = exchange::has_commit(root, &commit)?
                    && head.is_some_and(|head| plumbing::is_ancestor(root, &commit, &head).unwrap_or(false));
                if !ours {
                    return Ok(None);
                }
                let file = tempfile::NamedTempFile::new().context("making a temporary file")?.into_temp_path();
                let have: Vec<String> = have.iter().take(RECENT + 8).cloned().collect();
                exchange::create_bundle(root, &commit, &have, &file)?;
                let size = std::fs::metadata(&file).context("reading the bundle")?.len();
                if size > MAX_BUNDLE {
                    return Err(Error::Conflict("the history is too large to send".into()));
                }
                Ok(Some(file))
            })
            .await?;
        match made {
            Some(file) => {
                tracing::info!("sending {tip} to {}", self.link()?.name);
                let _ = self.out.send(Outgoing::Bundle { tip, file, _slot: slot });
            }
            None => self.send(Message::Gone { tip }),
        }
        Ok(())
    }

    /// Takes in what was asked for. A Machine without a repo starts with it.
    async fn receive(&mut self, tip: String, file: TempPath) -> anyhow::Result<()> {
        if self.wanted.as_ref() != Some(&tip) {
            bail!("the other Machine sent history nobody asked for");
        }
        self.wanted = None;
        let link = self.link()?;
        let name = link.name.clone();
        let commit = tip.clone();
        let seeded = self
            .d
            .exchange(move |d| {
                let root = d.repo_root();
                if d.require_repo().is_ok() {
                    exchange::take_bundle(root, &link.id, &commit, &file)?;
                    return still_linked(d, &link).map(|()| false);
                }
                d.require_no_repo()?;
                still_linked(d, &link)?;
                plumbing::seed(root, &link.id, &commit, &file)?;
                still_linked(d, &link).map(|()| true)
            })
            .await?;
        tracing::info!("received {tip} from {name}");
        if seeded {
            let (source, tip) = (crate::local_api::Source::Peer(self.id.clone()), tip.clone());
            self.d
                .blocking(move |d, eng| {
                    d.lock_repo(eng)?;
                    d.record_incoming(Some(&source), None, &tip);
                    d.reconcile(eng).map(drop)
                })
                .await?;
        }
        self.arrived().await?;
        self.look_at_next().await
    }

    async fn look_at_next(&mut self) -> anyhow::Result<()> {
        match self.next.take() {
            Some(next) => self.consider(next).await,
            None => Ok(()),
        }
    }

    /// The other Machine's tip is here. One from an unrelated history ends
    /// the exchange; one that went apart is left for the user.
    async fn arrived(&mut self) -> anyhow::Result<()> {
        let id = self.id.clone();
        let related = self
            .d
            .reading(move |d| {
                let root = d.repo_root();
                let Some(tip) = exchange::peer_tip(root, &id)? else { return Ok(true) };
                if sk1ll_core::Repo::open_git_only(root)?.relation(&tip)? == Relation::Unrelated {
                    exchange::forget_peer(root, &id)?;
                    return Ok(false);
                }
                Ok(true)
            })
            .await?;
        if !related {
            bail!("its repo shares no history with this one");
        }
        self.d.advance().await;
        Ok(())
    }

    /// Changes this Machine's Assignment for the other one, if the user
    /// allowed it: against the revision it saw, in this Machine's own Engine.
    async fn set_assignment(&self, changes: crate::local_api::AssignmentChanges) -> anyhow::Result<Outcome> {
        let refused = |stale, message: String| Ok(Outcome::Refused { stale, message });
        let link = self.link()?;
        if !link.may_manage {
            return refused(false, format!("{} doesn't let this Machine change its Assignment", self.d.machine_id));
        }
        if changes.expected.is_none() {
            return refused(false, "the change names no revision".into());
        }
        let origin = AssignmentOrigin::Peer { machine: MachineName { id: link.id, name: link.name } };
        Ok(match self.d.write_assignment(AssignmentWrite::Changes(changes), origin).await {
            Ok(update) => Outcome::Changed { update },
            Err(Error::Conflict(message)) => Outcome::Refused { stale: true, message },
            Err(e) => Outcome::Refused { stale: false, message: crate::auth::redact(&e.to_string()) },
        })
    }
}
