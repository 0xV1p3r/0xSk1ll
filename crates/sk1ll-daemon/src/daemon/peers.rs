use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use sk1ll_core::draft::Relation;
use sk1ll_core::git::exchange;
use sk1ll_proto::AssignmentUpdate;

use crate::local_api::{
    ActivityAction, AddPeerRequest, AssignmentChanges, AssignmentOrigin, CheckStep, CopyAssignmentRequest,
    FoundMachine, KeySetup, MachineName, PeerCheck, PeerRequestView, PeerSync, PeerView, PeersView, SetUpKeyRequest,
    TailnetView, is_direct,
};
use sk1ll_proto::ToggleKind;

use crate::peers::protocol::Outcome;
use crate::peers::{self, Command, Link, Stage, direct, hostkey, key, link, ssh, tailnet};

/// How long another Machine has to answer a change of its Assignment.
const REPLY: Duration = Duration::from_secs(30);

/// How long the listener has to take up another address.
const LISTENING: Duration = Duration::from_secs(2);

/// How many ways to one Machine are kept.
const MAX_DESTINATIONS: usize = 8;

fn offline(name: &str) -> Error {
    Error::Unavailable(format!("{name} isn't connected; its Assignment can be changed once it is"))
}

fn check_ssh_destination(destination: &str) -> Result<()> {
    if is_direct(destination) {
        return Err(Error::BadRequest(format!("`{destination}` is no SSH destination")));
    }
    link::check_destination(destination)
}

fn check_destinations(destinations: &[String]) -> Result<()> {
    destinations.iter().try_for_each(|to| link::check_destination(to))?;
    if destinations.len() > MAX_DESTINATIONS {
        return Err(Error::BadRequest(format!("a Machine can have {MAX_DESTINATIONS} destinations at most")));
    }
    if destinations.iter().collect::<BTreeSet<_>>().len() != destinations.len() {
        return Err(Error::BadRequest("the same destination is given twice".into()));
    }
    Ok(())
}

impl Daemon {
    /// The linked Machines as last heard of. A reader: no engine mutex.
    pub(crate) fn peers_view(&self) -> Result<PeersView> {
        let root = self.repo_root();
        let repo = if self.require_repo().is_ok() { Some(Repo::open_git_only(root)?) } else { None };
        let sync = |tip: Option<&String>| match (tip, &repo) {
            (Some(tip), Some(repo)) if exchange::has_commit(root, tip).unwrap_or(false) => match repo.relation(tip) {
                Ok(Relation::Same) => PeerSync::Same,
                Ok(Relation::Contained) => PeerSync::Behind,
                Ok(Relation::Newer) => PeerSync::Ahead,
                Ok(Relation::Diverged { .. }) => PeerSync::Diverged,
                Ok(Relation::Unrelated) | Err(_) => PeerSync::Unknown,
            },
            _ => PeerSync::Unknown,
        };
        let own_key = key::destinations(&self.cfg);
        let peers = self
            .peers
            .links()
            .into_iter()
            .map(|link| {
                let (state, problem) = self.peers.link_state(&link);
                let destinations = self.peers.destinations(&link, &own_key);
                let (report, assignment, manageable) = match link.state {
                    Some(state) => (Some(state.report), Some(state.assignment), state.may_manage),
                    None => (None, None, false),
                };
                PeerView {
                    id: link.id,
                    name: link.name,
                    destinations,
                    code: (link.stage == Stage::Asked).then(|| peers::code(&link.key)),
                    link: state,
                    problem,
                    last_contact: link.last_contact,
                    may_manage: link.may_manage,
                    manageable,
                    sync: sync(report.as_ref().and_then(|report| report.baseline.as_ref())),
                    report,
                    assignment,
                }
            })
            .collect();
        let requests = self.peers.requests(|request| PeerRequestView {
            id: request.id(),
            machine: request.machine.clone(),
            code: peers::code(&request.key),
            at: request.at,
            brings_repo: !request.roots.is_empty() && repo.is_none(),
        });
        let machine = MachineName { id: self.peers.id().to_string(), name: self.machine_id.clone() };
        Ok(PeersView { machine, listener: self.peers.listener(), peers, requests })
    }

    /// The link `peer` names, by identity or by a name only one has.
    pub(crate) fn find_peer(&self, peer: &str) -> Result<Link> {
        let links = self.peers.links();
        if let Some(link) = links.iter().find(|link| link.id == peer) {
            return Ok(link.clone());
        }
        let named: Vec<&Link> = links.iter().filter(|link| link.name == peer).collect();
        match named[..] {
            [link] => Ok(link.clone()),
            [] => Err(Error::NotFound(format!("no linked Machine `{peer}`"))),
            _ => Err(Error::BadRequest(format!("several linked Machines are named `{peer}`; use the identity"))),
        }
    }

    /// Who answers at a destination, for the user to confirm, or what
    /// stands in the way. The daemon connects, not the caller: what counts is
    /// whether it can, with its own environment and nobody there to answer.
    /// With `machine`, the identity of a linked one, only that one will do.
    pub(crate) async fn probe_peer(self: &Arc<Self>, destination: &str, machine: Option<&str>) -> Result<PeerCheck> {
        self.require_writer()?;
        link::check_destination(destination)?;
        let no_link = |id| Error::NotFound(format!("no linked Machine `{id}`"));
        let meant = machine.map(|id| self.peers.link(id).ok_or_else(|| no_link(id))).transpose()?;
        let mut probed = link::probe(self, destination, meant.as_ref()).await;
        let ssh = !is_direct(destination);
        let refused = ssh && probed.as_ref().is_err_and(link::needs_key);
        let mut offers_key = false;
        if ssh && (probed.is_ok() || refused) && key::options(&self.cfg, destination).is_empty() {
            offers_key = !key::recognized(&self.cfg, destination).await;
            if refused && !offers_key {
                probed = link::probe(self, destination, meant.as_ref()).await;
            }
        }
        // It was installed there, and was removed since.
        offers_key |= ssh && probed.as_ref().is_err_and(link::needs_key);
        let hello = match probed {
            Ok(hello) => hello,
            Err(mut problem) => {
                if problem.step == CheckStep::Reach
                    && let Some(why) = tailnet::explain(&self.cfg, destination).await
                {
                    problem.message = format!("{why}. {}", problem.message);
                }
                let host_key = match problem.step {
                    CheckStep::Host => hostkey::unknown(&self.cfg, destination).await,
                    _ => None,
                };
                return Ok(PeerCheck { problem: Some(problem), host_key, offers_key, found: None });
            }
        };
        let links = self.peers.links();
        // Not connected, or over another destination than this one, which
        // may be the preferred one.
        let waits = |link: &Link| {
            link.destinations.iter().any(|to| to == destination)
                && (self.peers.session(&link.id).is_none()
                    || self.peers.connected_to(&link.id).is_some_and(|to| to != destination))
        };
        if links.iter().any(waits) {
            self.peers.try_again();
        }
        let has_repo = self.require_repo().is_ok();
        let found = FoundMachine {
            linked: links.iter().any(|link| link.id == hello.machine.id && link.stage.dials()),
            machine: hello.machine,
            version: hello.version,
            brings_repo: !has_repo && !hello.roots.is_empty(),
            takes_repo: has_repo && hello.roots.is_empty(),
        };
        Ok(PeerCheck { problem: None, host_key: None, offers_key, found: Some(found) })
    }

    /// Installs the dedicated key at a destination and checks the connection
    /// with it, or says what SSH asks first.
    pub(crate) async fn set_up_key(self: &Arc<Self>, req: SetUpKeyRequest) -> Result<KeySetup> {
        self.require_writer()?;
        let destination = req.destination.trim();
        check_ssh_destination(destination)?;
        if req.answers.len() > ssh::MAX_ANSWERS {
            return Err(Error::BadRequest(format!("{} answers at most", ssh::MAX_ANSWERS)));
        }
        // Neither can be in an environment, and SSH reads one line.
        let bad = |text: &str| text.contains(['\0', '\n', '\r']);
        if req.answers.iter().any(|a| a.question.contains('\0') || bad(&a.answer)) {
            return Err(Error::BadRequest("an answer is one line".into()));
        }
        if req.answers.iter().any(|a| a.answer.len() > ssh::MAX_ANSWER) {
            return Err(Error::BadRequest(format!("an answer has {} bytes at most", ssh::MAX_ANSWER)));
        }
        match key::set_up(&self.cfg, &self.machine_id, destination, &req.answers).await? {
            key::Setup::Done => {
                let checked = Some(self.probe_peer(destination, req.machine.as_deref()).await?);
                self.event(Event::Peers);
                Ok(KeySetup { checked, asked: Vec::new(), problem: None, line: None })
            }
            key::Setup::Stopped { line, asked, problem } => {
                let problem = Some(crate::auth::redact(&problem)).filter(|problem| !problem.is_empty());
                Ok(KeySetup { checked: None, asked, problem, line: Some(line) })
            }
            key::Setup::Pointless(why) => Err(Error::Conflict(why)),
        }
    }

    /// Trusts the host key the user saw at `destination`, and goes on with
    /// the check. If another key answers by now, the check shows that one.
    pub(crate) async fn trust_host(
        self: &Arc<Self>,
        destination: &str,
        fingerprint: &str,
        machine: Option<&str>,
    ) -> Result<PeerCheck> {
        self.require_writer()?;
        check_ssh_destination(destination)?;
        if !hostkey::is_fingerprint(fingerprint) {
            return Err(Error::BadRequest(format!("`{fingerprint}` is no fingerprint of a host key")));
        }
        let said = hostkey::trust(&self.cfg, destination, fingerprint).await?;
        let checked = self.probe_peer(destination, machine).await?;
        if checked.host_key.as_ref().is_some_and(|key| key.fingerprint == fingerprint) {
            return Err(Error::Internal(anyhow::anyhow!("SSH didn't keep the host key: {said}")));
        }
        Ok(checked)
    }

    /// Links the Machine the user confirmed, from this side. It is asked,
    /// and answers once its user agrees. One that is linked, or asked at
    /// other destinations, gets this one as the last to try, or the first if
    /// it is a direct one: SSH is then there for when that fails.
    pub(crate) async fn add_peer(self: &Arc<Self>, req: AddPeerRequest) -> Result<PeersView> {
        let destination = req.destination.trim().to_string();
        self.require_writer()?;
        link::check_destination(&destination)?;
        let found = link::probe(self, &destination, None).await.map_err(|problem| match problem.step {
            CheckStep::Machine | CheckStep::Repo => Error::Conflict(problem.message),
            _ => Error::Unavailable(problem.message),
        })?;
        if found.machine.id != req.machine {
            return Err(Error::Conflict(format!(
                "another Machine answers at {destination} now: {} ({})",
                found.machine.name, found.machine.id
            )));
        }
        let (d, id) = (self.clone(), found.machine.id.clone());
        self.blocking(move |_, _| {
            let before = d.peers.link(&id);
            let mut destinations = before.as_ref().map(|link| link.destinations.clone()).unwrap_or_default();
            let known = destinations.contains(&destination);
            if !known {
                let at = if is_direct(&destination) { 0 } else { destinations.len() };
                destinations.insert(at, destination);
                check_destinations(&destinations)?;
            }
            match before.as_ref().map(|link| link.stage) {
                Some(Stage::Linked) if known => {
                    d.peers.try_again();
                    return Ok(());
                }
                Some(Stage::Linked | Stage::Asked) if !known => {
                    return Ok(d.peers.set_destinations(&id, destinations)?);
                }
                // Asked again, or a link the other side has ended: it starts over.
                _ => d.peers.remove(&id)?,
            };
            Ok(d.peers.put(Link {
                id,
                name: found.machine.name,
                key: peers::random_hex(32)?,
                destinations,
                stage: Stage::Asked,
                root: None,
                may_manage: before.is_some_and(|link| link.may_manage),
                last_contact: None,
                state: None,
            })?)
        })
        .await?;
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Agrees to the request the user saw, or declines it.
    pub(crate) async fn answer_peer(self: &Arc<Self>, id: &str, request: &str, accept: bool) -> Result<PeersView> {
        self.require_writer()?;
        let request = self.peers.take_request(id, request, accept)?;
        if accept {
            // A link of its own to that Machine keeps how to reach it.
            let before = self.peers.link(id);
            self.peers.remove(id)?;
            let name = request.machine.name.clone();
            self.peers.put(Link {
                id: request.machine.id,
                name: request.machine.name,
                key: request.key,
                destinations: before.map(|link| link.destinations).unwrap_or_default(),
                stage: Stage::Linked,
                root: None,
                may_manage: false,
                last_contact: None,
                state: None,
            })?;
            self.record_link(ActivityAction::LinkAdded, id, &name);
        }
        // If it left meanwhile, it finds the answer when it is back.
        let _ = request.answer.send(accept);
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Ends a link: its session closes, and that Machine is a stranger until
    /// the two are linked again. Commits it sent and this Machine applied stay.
    pub(crate) async fn remove_peer(self: &Arc<Self>, peer: &str) -> Result<PeersView> {
        let link = self.find_peer(peer)?;
        self.blocking(move |d, eng| {
            d.peers.remove(&link.id)?;
            // One that was only asked was never linked, and one the other side ended is recorded already.
            if link.stage == Stage::Linked {
                d.record_link(ActivityAction::LinkRemoved, &link.id, &link.name);
            }
            if d.require_repo().is_ok() {
                d.lock_repo(eng)?;
                exchange::forget_peer(d.repo_root(), &link.id)?;
                d.note(|lc| lc.forget_peer(&link.id));
                d.reconcile(eng)?;
            }
            Ok(())
        })
        .await?;
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Where to reach `peer` from now on, the preferred first.
    pub(crate) async fn set_peer_destinations(
        self: &Arc<Self>,
        peer: &str,
        destinations: Vec<String>,
    ) -> Result<PeersView> {
        self.require_writer()?;
        let link = self.find_peer(peer)?;
        let destinations: Vec<String> = destinations.iter().map(|to| to.trim().to_string()).collect();
        check_destinations(&destinations)?;
        // Without one it is only reached if it connects here, which it does
        // for a link that is agreed. A direct one is no use before that.
        if link.stage != Stage::Linked && destinations.iter().all(|to| is_direct(to)) {
            return Err(Error::BadRequest(format!("{} has to be reached over SSH to be asked", link.name)));
        }
        self.peers.set_destinations(&link.id, destinations)?;
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Lets linked Machines connect at `address` without SSH, or nowhere.
    pub(crate) async fn listen_for_peers(self: &Arc<Self>, address: Option<&str>) -> Result<PeersView> {
        self.require_writer()?;
        let at = address.map(direct::listen_address).transpose()?;
        self.peers.listen_at(at)?;
        // Nobody listens in an engine that isn't a daemon's.
        let _ = tokio::time::timeout(LISTENING, self.peers.listening_at(at)).await;
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Machines on this one's tailnet that could be linked, or are.
    pub(crate) async fn tailnet(&self) -> TailnetView {
        tailnet::view(&self.cfg, &self.peers.links()).await
    }

    /// Whether `peer` may change this Machine's Assignment.
    pub(crate) async fn let_peer_manage(self: &Arc<Self>, peer: &str, allow: bool) -> Result<PeersView> {
        self.require_writer()?;
        let link = self.find_peer(peer)?;
        self.peers.let_manage(&link.id, allow)?;
        self.event(Event::Peers);
        self.reading(|d| d.peers_view()).await
    }

    /// Changes another Machine's Assignment, in its own Engine and against
    /// the revision the user saw. Nothing is queued for one that is away, and
    /// a change whose answer never came is not sent again.
    pub(crate) async fn set_peer_assignment(
        self: &Arc<Self>,
        peer: &str,
        changes: AssignmentChanges,
    ) -> Result<AssignmentUpdate> {
        if changes.expected.is_none() {
            return Err(Error::BadRequest("a change of another Machine's Assignment names its revision".into()));
        }
        let link = self.find_peer(peer)?;
        let session = self.peers.session(&link.id).ok_or_else(|| offline(&link.name))?;
        if !link.state.as_ref().is_some_and(|state| state.may_manage) {
            return Err(Error::BadRequest(format!(
                "{0} doesn't let this Machine change its Assignment; allow it on {0} with `sk1ll peer allow {1}`",
                link.name, self.machine_id
            )));
        }
        let collections = changes.changes.iter().any(|c| c.kind == ToggleKind::Collection)
            || changes.replace.values().any(|h| !h.collections.is_empty());
        if collections && link.state.as_ref().is_some_and(|state| state.report.collections.is_none()) {
            return Err(Error::BadRequest(format!(
                "{0} reports no collections, so none can be turned on or off there: its sk1ll is too old to know \
                 them, or its collections.toml can't be read. Update sk1ll on {0}, or run `sk1ll lint` there",
                link.name
            )));
        }
        let (reply, answered) = tokio::sync::oneshot::channel();
        session.send(Command::Set { changes: Box::new(changes), reply }).map_err(|_| offline(&link.name))?;
        let unknown = || {
            Error::Unavailable(format!(
                "{0} didn't confirm the change before the connection ended, so it may or may not have been made; look \
                 at its Assignment once it is connected again",
                link.name
            ))
        };
        match tokio::time::timeout(REPLY, answered).await.map_err(|_| unknown())?.map_err(|_| unknown())? {
            Outcome::Changed { update } => Ok(update),
            Outcome::Refused { stale: true, message } => Err(Error::Conflict(format!("{}: {message}", link.name))),
            Outcome::Refused { stale: false, message } => Err(Error::BadRequest(format!("{}: {message}", link.name))),
        }
    }

    /// Gives a Harness the Assignment of another, on this Machine or a
    /// linked one, by Item ID: both defaults and every toggle, also of items
    /// one of the two doesn't have.
    pub(crate) async fn copy_assignment(self: &Arc<Self>, req: CopyAssignmentRequest) -> Result<AssignmentUpdate> {
        // One without an entry follows what its Machine gives a new Harness.
        let has = match req.from.machine.as_deref() {
            None => self.known_harness(&req.from.harness).is_ok(),
            Some(peer) => self
                .find_peer(peer)?
                .state
                .is_some_and(|state| state.report.harnesses.iter().any(|h| h.name == req.from.harness)),
        };
        let from = self.assignment_of(req.from.machine.as_deref())?.assignment;
        if !has && !from.harnesses.contains_key(&req.from.harness) {
            return Err(Error::NotFound(format!("no Harness `{}` there", req.from.harness)));
        }
        let source = from.harness(&req.from.harness);
        let to = self.assignment_of(req.to.machine.as_deref())?;
        if to.revision != req.expected.revision {
            return Err(Error::Conflict("the Assignment changed meanwhile; look at it again".into()));
        }
        let changes = AssignmentChanges {
            replace: BTreeMap::from([(req.to.harness, source.clone())]),
            expected: Some(req.expected),
            ..Default::default()
        };
        match req.to.machine {
            Some(peer) => self.set_peer_assignment(&peer, changes).await,
            None => {
                self.write_assignment(crate::store::AssignmentWrite::Changes(changes), AssignmentOrigin::Local).await
            }
        }
    }

    fn assignment_of(&self, machine: Option<&str>) -> Result<AssignmentSnapshot> {
        match machine {
            None => self.store.get(self),
            Some(peer) => {
                let link = self.find_peer(peer)?;
                let state =
                    link.state.ok_or_else(|| Error::Conflict(format!("nothing is known of {} yet", link.name)))?;
                Ok(state.assignment)
            }
        }
    }

    /// At startup: refs of Machines that are linked no more, whose removal
    /// stopped half-way.
    pub(crate) fn forget_strangers(&self) -> Result<()> {
        let root = self.repo_root();
        if self.require_repo().is_err() {
            return Ok(());
        }
        let linked: BTreeSet<String> = self.peers.links().into_iter().map(|link| link.id).collect();
        for (id, _) in exchange::peer_tips(root)? {
            if !linked.contains(&id) {
                exchange::forget_peer(root, &id)?;
                self.note(|lc| lc.forget_peer(&id));
            }
        }
        Ok(())
    }
}
