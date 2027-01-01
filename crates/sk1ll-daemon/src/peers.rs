//! The Machines linked to this one ([`Peers`]): who they are, how to reach
//! them, what each may do here and what it last said about itself. All of it
//! is this Machine's own state, outside Git, in files only the user can read.
//!
//! - [`protocol`]: what two daemons say to each other, over any byte stream.
//! - [`link`]: getting such a stream, and pairing.
//! - [`direct`]: such a stream without SSH, between Machines that are linked.
//! - [`hostkey`]: trusting a host SSH doesn't know yet.
//! - [`key`]: a key of its own, dedicated to links.
//! - [`ssh`]: the user's SSH client, and what it asks.
//! - [`session`]: a connected pair keeping each other up to date.
//! - [`tailnet`]: destinations to suggest, if Tailscale runs here.

pub(crate) mod direct;
pub(crate) mod hostkey;
pub(crate) mod key;
pub(crate) mod link;
pub(crate) mod protocol;
pub(crate) mod session;
pub(crate) mod ssh;
pub(crate) mod tailnet;

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::Config;
use crate::daemon::lock;
use crate::error::Error;
use crate::local_api::{LinkState, MachineName, PeerDestination, PeerListener, PeerProblem, is_direct};
use crate::state::write_private;
use protocol::{PeerState, Refusal};

pub use link::serve;

/// How many unanswered requests to link are kept.
const MAX_REQUESTS: usize = 16;

/// How many requests that were turned down are remembered.
const MAX_DECLINED: usize = 256;

/// Where a link stands, for this Machine. A link has one key all its life,
/// and moves only like this:
///
/// ```text
/// add ----> Asked --it agreed--> Linked --it ended the link--> Removed
///             |                    ^
///             |                    +---- this user accepted its request
///             +--it declined--> Declined
/// ```
///
/// `Asked` and `Linked` are dialed, again and again while the network or
/// the other daemon is away. `Declined` and `Removed` are the other user's
/// answer: nothing is sent any more. Asking again makes a new link, with a
/// new key, in place of the old one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    Asked,
    Linked,
    Declined,
    Removed,
}

impl Stage {
    /// Whether this Machine still tries to connect.
    pub(crate) fn dials(self) -> bool {
        matches!(self, Self::Asked | Self::Linked)
    }

    fn may_become(self, next: Self) -> bool {
        match next {
            Self::Asked => false,
            Self::Declined => self == Self::Asked,
            Self::Removed => self.dials(),
            Self::Linked => self.dials(),
        }
    }
}

/// A Machine linked to this one, as saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Link {
    pub(crate) id: String,
    /// What it calls itself, for display.
    pub(crate) name: String,
    /// Made when the link was, known to the two Machines only: a session
    /// proves with it that it is this link's.
    pub(crate) key: String,
    /// The destinations to reach it at, over SSH or [`direct`], the
    /// preferred first. Empty: it connects here.
    #[serde(default)]
    pub(crate) destinations: Vec<String>,
    pub(crate) stage: Stage,
    /// The first commit of the repo the link is about, once there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) root: Option<String>,
    /// It may change this Machine's Assignment.
    #[serde(default)]
    pub(crate) may_manage: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_contact: Option<i64>,
    /// What it last reported; its Baseline is the last commit it is known to
    /// have applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) state: Option<PeerState>,
}

/// A Machine that asked to be linked and waits for the user.
pub(crate) struct Request {
    pub(crate) machine: MachineName,
    pub(crate) key: String,
    pub(crate) roots: Vec<String>,
    pub(crate) at: i64,
    /// Its waiting session.
    pub(crate) answer: mpsc::UnboundedSender<bool>,
}

impl Request {
    /// Names what the user is asked: the same after a reconnect, another
    /// once the key, and so the code, or anything else shown differs. Says
    /// nothing about the key.
    pub(crate) fn id(&self) -> String {
        let asked = (&self.machine.id, &self.machine.name, &self.key, &self.roots);
        sk1ll_core::hash::hash_str(&serde_json::to_string(&asked).unwrap_or_default())
    }
}

/// What a session is asked from outside.
pub(crate) enum Command {
    Set {
        changes: Box<crate::local_api::AssignmentChanges>,
        reply: tokio::sync::oneshot::Sender<protocol::Outcome>,
    },
    /// End once nothing is under way: a better connection takes over.
    HandOver,
    Close,
}

/// A connected link.
struct Connection {
    commands: mpsc::UnboundedSender<Command>,
    /// The destination dialed. `None`: it connected here.
    to: Option<String>,
}

#[derive(Default)]
struct Live {
    sessions: BTreeMap<String, Connection>,
    /// By Machine, each with the number of the connection it came in on.
    requests: BTreeMap<String, (u64, Request)>,
    connections: u64,
    /// The keys of requests that were turned down, for one whose connection
    /// broke before it heard. A restart forgets them: it may ask once more.
    declined: VecDeque<String>,
    /// Why the last connection failed, by link and destination; with none,
    /// of one that came from there.
    problems: BTreeMap<(String, Option<String>), PeerProblem>,
}

impl Live {
    fn forget_problems(&mut self, id: &str) {
        self.problems.retain(|(link, _), _| link != id);
    }
}

/// What came of listening on an address, or of not listening.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Listening {
    pub(crate) at: Option<SocketAddr>,
    pub(crate) problem: Option<String>,
}

pub(crate) struct Peers {
    path: PathBuf,
    listen_path: PathBuf,
    /// This Machine's identity: random, made once, independent of its
    /// hostname and repo. `None` in a read-only engine that found none.
    id: Option<String>,
    links: Mutex<Vec<Link>>,
    live: Mutex<Live>,
    /// Counts changes to the links, for the dialer.
    changed: watch::Sender<u64>,
    /// Where the user wants direct connections taken.
    listen: watch::Sender<Option<SocketAddr>>,
    listening: watch::Sender<Listening>,
}

#[derive(Serialize, Deserialize)]
struct Identity {
    id: String,
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> anyhow::Result<Option<T>> {
    use anyhow::Context;
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// `bytes` random bytes in hex.
pub(crate) fn random_hex(bytes: usize) -> anyhow::Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(buffer.iter().map(|b| format!("{b:02x}")).collect())
}

/// Six digits both ends show for one pairing, so the user can tell the
/// request they accept is the one they made.
pub(crate) fn code(key: &str) -> String {
    let hash = sk1ll_core::hash::hash_str(&format!("sk1ll pairing {key}"));
    // Past the `sha256:` in front. 60 bits make all codes equally likely.
    let digest = hash.rsplit(':').next().unwrap_or_default();
    let number = digest.chars().take(15).filter_map(|c| c.to_digit(16)).fold(0, |n, d| n * 16 + u64::from(d));
    format!("{:03} {:03}", number / 1000 % 1000, number % 1000)
}

impl Peers {
    /// Loads the links; an engine that may write makes this Machine's
    /// identity if it has none.
    pub(crate) fn load(cfg: &Config, writer: bool) -> anyhow::Result<Self> {
        let id = match read_json::<Identity>(&cfg.identity_path())? {
            Some(identity) => Some(identity.id),
            None if writer => {
                let identity = Identity { id: random_hex(16)? };
                write_private(&cfg.identity_path(), &serde_json::to_vec(&identity)?)?;
                Some(identity.id)
            }
            None => None,
        };
        let path = cfg.peers_path();
        let links = read_json::<Vec<Link>>(&path)?.unwrap_or_default();
        let listen_path = cfg.peer_listen_path();
        let listen = read_json::<Option<SocketAddr>>(&listen_path)?.flatten();
        Ok(Self {
            path,
            listen_path,
            id,
            links: Mutex::new(links),
            live: Mutex::default(),
            changed: watch::channel(0).0,
            listen: watch::channel(listen).0,
            listening: watch::channel(Listening::default()).0,
        })
    }

    pub(crate) fn id(&self) -> &str {
        self.id.as_deref().unwrap_or_default()
    }

    pub(crate) fn links(&self) -> Vec<Link> {
        lock(&self.links).clone()
    }

    pub(crate) fn link(&self, id: &str) -> Option<Link> {
        lock(&self.links).iter().find(|link| link.id == id).cloned()
    }

    pub(crate) fn name(&self, id: &str) -> Option<String> {
        self.link(id).map(|link| link.name)
    }

    /// Fires when a link was added, changed or removed.
    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Fires when the address to take direct connections on changed.
    pub(crate) fn listen_changes(&self) -> watch::Receiver<Option<SocketAddr>> {
        self.listen.subscribe()
    }

    /// Takes direct connections at `at` from now on, or none.
    pub(crate) fn listen_at(&self, at: Option<SocketAddr>) -> anyhow::Result<()> {
        write_private(&self.listen_path, &serde_json::to_vec(&at)?)?;
        self.listen.send_if_modified(|now| std::mem::replace(now, at) != at);
        Ok(())
    }

    pub(crate) fn set_listening(&self, listening: Listening) {
        self.listening.send_replace(listening);
    }

    /// Returns once it is known what came of [`listen_at`](Self::listen_at).
    pub(crate) async fn listening_at(&self, at: Option<SocketAddr>) {
        let _ = self.listening.subscribe().wait_for(|now| now.at == at).await;
    }

    pub(crate) fn listener(&self) -> Option<PeerListener> {
        let at = (*self.listen.borrow())?;
        let problem =
            Some(self.listening.borrow()).filter(|now| now.at == Some(at)).and_then(|now| now.problem.clone());
        Some(PeerListener { address: at.to_string(), problem })
    }

    /// Changes the links and saves them; nothing changes if that fails.
    /// `retry`: what changed may be worth dialing again for.
    fn change<T>(&self, retry: bool, f: impl FnOnce(&mut Vec<Link>) -> T) -> anyhow::Result<T> {
        let mut links = lock(&self.links);
        let mut next = links.clone();
        let out = f(&mut next);
        if next != *links {
            write_private(&self.path, &serde_json::to_vec_pretty(&next)?)?;
            *links = next;
        }
        drop(links);
        if retry {
            self.changed.send_modify(|n| *n += 1);
        }
        Ok(out)
    }

    pub(crate) fn put(&self, link: Link) -> anyhow::Result<()> {
        lock(&self.live).forget_problems(&link.id);
        self.change(true, |links| {
            links.retain(|other| other.id != link.id);
            links.push(link);
            links.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        })
    }

    /// Changes the link `id` if there is one.
    pub(crate) fn update(&self, id: &str, f: impl FnOnce(&mut Link)) -> anyhow::Result<()> {
        self.change(false, |links| {
            if let Some(link) = links.iter_mut().find(|link| link.id == id) {
                f(link);
            }
        })
    }

    /// Whether the Machine may change this one's Assignment; its session says so.
    pub(crate) fn let_manage(&self, id: &str, allow: bool) -> anyhow::Result<()> {
        self.change(true, |links| {
            if let Some(link) = links.iter_mut().find(|link| link.id == id) {
                link.may_manage = allow;
            }
        })
    }

    /// Where to reach the Machine from now on. A connection to a destination
    /// that isn't among them ends.
    pub(crate) fn set_destinations(&self, id: &str, destinations: Vec<String>) -> anyhow::Result<()> {
        lock(&self.live)
            .problems
            .retain(|(link, to), _| link != id || to.as_ref().is_some_and(|to| destinations.contains(to)));
        self.change(true, |links| {
            if let Some(link) = links.iter_mut().find(|link| link.id == id) {
                link.destinations = destinations;
            }
        })
    }

    /// Moves the link with `key` on to `stage`, if it may.
    pub(crate) fn settle(&self, id: &str, key: &str, stage: Stage) -> anyhow::Result<Option<Stage>> {
        let before = self.change(false, |links| {
            let link = links.iter_mut().find(|link| link.id == id && link.key == key);
            link.filter(|link| link.stage.may_become(stage)).map(|link| std::mem::replace(&mut link.stage, stage))
        })?;
        // One that is connected may still have destinations that fail.
        if !stage.dials() {
            lock(&self.live).forget_problems(id);
        }
        Ok(before)
    }

    /// Has the dialer try every link again now that isn't connected.
    pub(crate) fn try_again(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Forgets the link and closes its session: from now on it is a stranger.
    pub(crate) fn remove(&self, id: &str) -> anyhow::Result<bool> {
        let removed = self.change(true, |links| {
            let before = links.len();
            links.retain(|link| link.id != id);
            links.len() != before
        })?;
        let mut live = lock(&self.live);
        live.forget_problems(id);
        if let Some(session) = live.sessions.remove(id) {
            let _ = session.commands.send(Command::Close);
        }
        Ok(removed)
    }

    // -------------------------------------------------------------------
    // Sessions and requests

    fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }

    /// Registers the one session the link with `key` may have, over the
    /// destination `to` or from there. Refused if it has one, or if there is
    /// no such link (any more), or the other side has ended it.
    pub(crate) fn begin(
        &self,
        id: &str,
        key: &str,
        to: Option<&str>,
    ) -> Result<mpsc::UnboundedReceiver<Command>, Refusal> {
        // Held to the end: a link removed meanwhile must not get a session.
        let links = lock(&self.links);
        if !links.iter().any(|link| link.id == id && link.key == key && link.stage.dials()) {
            return Err(Refusal::NotLinked);
        }
        let mut live = self.live();
        if live.sessions.get(id).is_some_and(|session| !session.commands.is_closed()) {
            return Err(Refusal::Busy);
        }
        let (commands, rx) = mpsc::unbounded_channel();
        let to = to.map(String::from);
        live.problems.remove(&(id.to_string(), None));
        live.problems.remove(&(id.to_string(), to.clone()));
        live.sessions.insert(id.to_string(), Connection { commands, to });
        // Both users asked at once, and one of the two was accepted: the
        // other request would only replace this link.
        live.requests.remove(id);
        Ok(rx)
    }

    /// The session `begin` returned `commands` for is over.
    pub(crate) fn end(&self, id: &str, mut commands: mpsc::UnboundedReceiver<Command>) {
        commands.close();
        let mut live = self.live();
        if live.sessions.get(id).is_some_and(|session| session.commands.is_closed()) {
            live.sessions.remove(id);
        }
    }

    pub(crate) fn session(&self, id: &str) -> Option<mpsc::UnboundedSender<Command>> {
        let live = self.live();
        live.sessions.get(id).map(|session| session.commands.clone()).filter(|commands| !commands.is_closed())
    }

    /// The destination the link's connection goes to, if this Machine made it.
    pub(crate) fn connected_to(&self, id: &str) -> Option<String> {
        self.live().sessions.get(id).filter(|session| !session.commands.is_closed()).and_then(|s| s.to.clone())
    }

    /// Notes why the connection to destination `to` (`None`: one from
    /// there) failed; `None` if it didn't.
    pub(crate) fn set_problem(&self, id: &str, to: Option<&str>, problem: Option<PeerProblem>) -> bool {
        let mut live = self.live();
        let key = (id.to_string(), to.map(String::from));
        match problem {
            Some(problem) => live.problems.insert(key, problem.clone()) != Some(problem),
            None => live.problems.remove(&key).is_some(),
        }
    }

    /// `own_key`: the destinations the dedicated key is used at.
    pub(crate) fn destinations(&self, link: &Link, own_key: &[String]) -> Vec<PeerDestination> {
        let in_use = self.connected_to(&link.id);
        let live = self.live();
        let view = |to: &String| PeerDestination {
            destination: to.clone(),
            in_use: in_use.as_ref() == Some(to),
            own_key: own_key.contains(to),
            problem: live.problems.get(&(link.id.clone(), Some(to.clone()))).cloned(),
        };
        link.destinations.iter().map(view).collect()
    }

    pub(crate) fn link_state(&self, link: &Link) -> (LinkState, Option<PeerProblem>) {
        let connected = self.session(&link.id).is_some();
        let problem = if connected {
            None
        } else if link.destinations.is_empty() {
            self.live().problems.get(&(link.id.clone(), None)).cloned()
        } else {
            // One that wasn't tried yet, or waits for an answer, may do. A
            // direct one is tried only once the link is agreed.
            let all = self.destinations(link, &[]).into_iter();
            let used = all.filter(|to| link.stage != Stage::Asked || !is_direct(&to.destination));
            let tried: Option<Vec<_>> = used.map(|to| to.problem).collect();
            tried.and_then(|problems| problems.into_iter().next())
        };
        let state = match link.stage {
            _ if connected => LinkState::Connected,
            Stage::Linked => LinkState::Offline,
            Stage::Asked => LinkState::Waiting,
            Stage::Declined => LinkState::Declined,
            Stage::Removed => LinkState::Removed,
        };
        (state, problem)
    }

    /// Keeps a request for the user; returns the number to [withdraw](Self::withdraw)
    /// it with. One the same Machine made before is over.
    pub(crate) fn request(&self, request: Request) -> u64 {
        let mut live = self.live();
        if !live.requests.contains_key(&request.machine.id) && live.requests.len() >= MAX_REQUESTS {
            let oldest = live.requests.values().min_by_key(|(_, r)| r.at).map(|(_, r)| r.machine.id.clone());
            oldest.and_then(|id| live.requests.remove(&id));
        }
        live.connections += 1;
        let connection = live.connections;
        live.requests.insert(request.machine.id.clone(), (connection, request));
        connection
    }

    pub(crate) fn requests<T>(&self, mut f: impl FnMut(&Request) -> T) -> Vec<T> {
        self.live().requests.values().map(|(_, request)| f(request)).collect()
    }

    /// Takes the request the user answers: the one they saw, or none.
    pub(crate) fn take_request(&self, id: &str, request: &str, accept: bool) -> Result<Request, Error> {
        let mut live = self.live();
        match live.requests.get(id) {
            None => return Err(Error::NotFound("that Machine isn't asking to be linked any more".into())),
            Some((_, now)) if now.id() != request => {
                return Err(Error::Conflict(format!(
                    "{} asks anew, with another code: compare the codes again",
                    now.machine.name
                )));
            }
            Some(_) => {}
        }
        let (_, request) = live.requests.remove(id).ok_or_else(|| Error::NotFound("the request is gone".into()))?;
        if !accept {
            live.declined.push_back(request.key.clone());
            let excess = live.declined.len().saturating_sub(MAX_DECLINED);
            live.declined.drain(..excess);
        }
        Ok(request)
    }

    /// Whether the user turned the request with `key` down.
    pub(crate) fn declined(&self, key: &str) -> bool {
        self.live().declined.iter().any(|declined| declined == key)
    }

    /// Drops the request that came in on `connection`, if it still waits. A
    /// connection that broke may be noticed long after its successor asked.
    pub(crate) fn withdraw(&self, id: &str, connection: u64) {
        let mut live = self.live();
        if live.requests.get(id).is_some_and(|(theirs, _)| *theirs == connection) {
            live.requests.remove(id);
        }
    }
}
