//! `sk1ll assign`: which Skills and Rules go into which Harness, on this
//! Machine or, where it allows that, a linked one.

use anyhow::{Result, bail};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AssignmentSnapshot, CopyAssignmentRequest, Expected, HarnessCopyRequest, HarnessOf, PeerView, PlannedChange,
    RepoContent,
};
use sk1ll_proto::{AssignmentChanges, AssignmentUpdate, ItemId, ToggleChange, ToggleKind};

use crate::relations::confirm_impact;
use crate::session::Session;
use crate::{Kind, Switch, peer, require_harness};

/// The Machine whose Assignment is changed, as this one knows it.
pub(crate) struct Target {
    /// `None`: this Machine.
    pub(crate) peer: Option<PeerView>,
    pub(crate) name: String,
    /// The revision the user acts on.
    pub(crate) revision: u64,
}

impl Target {
    /// `machine` by name or identity; `None` is this one.
    pub(crate) fn find(s: &Session, machine: Option<&str>) -> Result<Self> {
        let own = &s.status.machine_id;
        let here = || Self { peer: None, name: own.clone(), revision: s.status.assignment_revision };
        let Some(machine) = machine else { return Ok(here()) };
        let view = s.block(s.client.call::<ep::Peers>((), &()))?;
        if machine == view.machine.id {
            return Ok(here());
        }
        match peer::find(&view.peers, machine) {
            Ok(peer) => {
                s.require_daemon()?;
                let Some(AssignmentSnapshot { revision, .. }) = peer.assignment else {
                    bail!("nothing is known of {}'s Assignment yet; it has to connect first", peer.name);
                };
                Ok(Self { name: peer.name.clone(), revision, peer: Some(peer.clone()) })
            }
            Err(_) if machine == own => Ok(here()),
            Err(e) => Err(e),
        }
    }

    fn id(&self) -> Option<String> {
        self.peer.as_ref().map(|peer| peer.id.clone())
    }

    pub(crate) fn require_harness(&self, s: &Session, harness: &str) -> Result<()> {
        let Some(peer) = &self.peer else { return require_harness(s, harness) };
        let names: Vec<_> = peer.report.iter().flat_map(|r| &r.harnesses).map(|h| h.name.as_str()).collect();
        if !names.contains(&harness) {
            bail!("{} has no harness `{harness}`; it has {}", self.name, names.join(", "));
        }
        Ok(())
    }

    /// Makes `changes` as one write, on another Machine only if its
    /// Assignment is still the one this one knows. Asks first if that takes
    /// away what an item requires, unless told `yes`.
    pub(crate) fn write(
        &self,
        s: &Session,
        changes: Vec<ToggleChange>,
        yes: bool,
    ) -> Result<(AssignmentChanges, AssignmentUpdate)> {
        let expected = self.peer.is_some().then_some(Expected { revision: self.revision });
        let request = AssignmentChanges { changes, expected, ..Default::default() };
        // Clearing a setting can turn something off too.
        if request.changes.iter().any(|c| c.enabled != Some(true)) {
            let planned = PlannedChange::Assignment { machine: self.id(), changes: request.clone() };
            confirm_impact(s, &planned, yes)?;
        }
        let update = match &self.peer {
            None => s.block(s.client.set_assignment(&request))?,
            Some(peer) => s.block(s.client.call::<ep::SetPeerAssignment>(&peer.id, &request))?,
        };
        Ok((request, update))
    }

    /// Says how the write went.
    pub(crate) fn report(&self, update: &AssignmentUpdate) -> Result<()> {
        let name = &self.name;
        if !update.errors.is_empty() {
            println!("Assignment of {name} was saved at revision {}.", update.revision);
            for error in &update.errors {
                eprintln!("{error}");
            }
            bail!("Could not apply all placements");
        }
        match update.revision == self.revision {
            true => println!("assignment of {name} unchanged at revision {}", update.revision),
            false => println!("assignment of {name} is now revision {}", update.revision),
        }
        Ok(())
    }
}

/// What `sk1ll assign <harness>` was asked to set.
pub(crate) struct Change {
    pub(crate) kind: Option<Kind>,
    pub(crate) name: Option<String>,
    pub(crate) state: Option<Switch>,
    pub(crate) default_skills: Option<Switch>,
    pub(crate) default_rules: Option<Switch>,
    pub(crate) all: Option<Switch>,
    /// Without asking about requirements it would break.
    pub(crate) yes: bool,
}

pub(crate) fn assign(s: &Session, machine: Option<&str>, harness: &str, change: Change) -> Result<()> {
    let item = change.item()?;
    let target = Target::find(s, machine)?;
    target.require_harness(s, harness)?;
    if let (Some(state), None) = (change.all, &target.peer) {
        if !state.on() {
            confirm_impact(s, &PlannedChange::Harness { harness: harness.into(), enabled: false }, change.yes)?;
        }
        let update = s.block(s.client.set_harness_assignment(harness, state.on()))?;
        if update.errors.is_empty() {
            println!("{harness}: skills and rules {}, and both defaults", state.label());
        }
        return target.report(&update);
    }
    let toggle =
        |kind, item_id, name, on| ToggleChange { harness: harness.into(), kind, item_id, name, enabled: Some(on) };
    let mut changes = Vec::new();
    if let Some((kind, name, state)) = item {
        // As of now: missing Item IDs are written first.
        let repo = s.block(s.client.repo(true))?;
        let id = item_id(&repo, kind, &name)?;
        changes.push(toggle(kind.into(), Some(id), Some(name), state.on()));
    }
    if let Some(state) = change.default_skills {
        changes.push(toggle(ToggleKind::NewSkillsDefault, None, None, state.on()));
    }
    if let Some(state) = change.default_rules {
        changes.push(toggle(ToggleKind::NewRulesDefault, None, None, state.on()));
    }
    if let (Some(state), Some(peer)) = (change.all, &target.peer) {
        changes = everything(peer, harness, state.on());
    }
    if changes.is_empty() {
        return Ok(());
    }
    let (request, update) = target.write(s, changes, change.yes)?;
    if update.errors.is_empty() {
        if let Some(state) = change.all {
            println!("{harness}: skills and rules {}, and both defaults", state.label());
        } else {
            let already = if update.revision == target.revision { " (already)" } else { "" };
            for c in &request.changes {
                println!("{harness}: {}{already}", toggle_text(c.kind, c.name.as_deref(), c.enabled));
            }
        }
    }
    target.report(&update)
}

/// Both defaults, each collection set there, and each item the Machine has or
/// has a toggle for. An item that follows a collection set there goes on
/// following it.
fn everything(peer: &PeerView, harness: &str, on: bool) -> Vec<ToggleChange> {
    let toggle = |kind, item_id| ToggleChange { harness: harness.into(), kind, item_id, name: None, enabled: Some(on) };
    let mut items: std::collections::BTreeSet<(bool, ItemId)> = std::collections::BTreeSet::new();
    let set = peer.assignment.as_ref().and_then(|a| a.assignment.harnesses.get(harness));
    // One that reports no collections takes no change of them either.
    let known = peer.report.as_ref().and_then(|report| report.collections.as_ref());
    let collections: Vec<ItemId> = match (set, known) {
        (Some(set), Some(_)) => set.collections.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let follows = |id| known.into_iter().flatten().any(|c| collections.contains(&c.id) && c.items.contains(id));
    for item in peer.report.iter().flat_map(|report| &report.items).filter(|item| !follows(&item.id)) {
        match item.item {
            sk1ll_core::ItemRef::Skill(_) => items.insert((true, item.id.clone())),
            sk1ll_core::ItemRef::Rule(_) => items.insert((false, item.id.clone())),
            _ => false,
        };
    }
    if let Some(set) = set {
        items.extend(set.skills.keys().map(|id| (true, id.clone())));
        items.extend(set.rules.keys().map(|id| (false, id.clone())));
    }
    // Defaults first: changing one gives existing items toggles of the old value.
    [toggle(ToggleKind::NewSkillsDefault, None), toggle(ToggleKind::NewRulesDefault, None)]
        .into_iter()
        .chain(collections.iter().map(|id| toggle(ToggleKind::Collection, Some(id.clone()))))
        .chain(items.into_iter().map(|(skill, id)| {
            let kind = if skill { ToggleKind::Skill } else { ToggleKind::Rule };
            toggle(kind, Some(id))
        }))
        .collect()
}

/// `sk1ll assign <to> --copy-from <from>`: `to` gets what `from` has, on
/// the same Machine or, with `from_machine`, another.
pub(crate) fn copy(s: &Session, machine: Option<&str>, from_machine: Option<&str>, from: &str, to: &str) -> Result<()> {
    let target = Target::find(s, machine)?;
    let source = Target::find(s, from_machine.or(machine))?;
    target.require_harness(s, to)?;
    source.require_harness(s, from)?;
    let update = if target.peer.is_none() && source.peer.is_none() {
        s.block(
            s.client.call::<ep::CopyHarnessAssignment>((), &HarnessCopyRequest { from: from.into(), to: to.into() }),
        )?
    } else {
        let request = CopyAssignmentRequest {
            from: HarnessOf { machine: source.id(), harness: from.into() },
            to: HarnessOf { machine: target.id(), harness: to.into() },
            expected: Expected { revision: target.revision },
        };
        s.block(s.client.call::<ep::CopyAssignment>((), &request))?
    };
    if update.errors.is_empty() {
        let whose = if source.id() == target.id() { String::new() } else { format!(" on {}", source.name) };
        println!("{to}: {from}'s Assignment{whose}, both defaults and every toggle");
    }
    target.report(&update)
}

/// One Assignment toggle as `assign` echoes it: `skill pdf off`, `rules default on`.
fn toggle_text(kind: ToggleKind, name: Option<&str>, value: Option<bool>) -> String {
    let what = match (kind, name) {
        (ToggleKind::NewSkillsDefault, _) => "skills default".to_string(),
        (ToggleKind::NewRulesDefault, _) => "rules default".to_string(),
        (ToggleKind::Skill, name) => format!("skill {}", name.unwrap_or("?")),
        (ToggleKind::Rule, name) => format!("rule {}", name.unwrap_or("?")),
        (ToggleKind::Collection, name) => format!("collection {}", name.unwrap_or("?")),
    };
    let value = match value {
        Some(true) => "on",
        Some(false) => "off",
        None => "not set",
    };
    format!("{what} {value}")
}

impl Change {
    /// The item it toggles (`None` when only defaults, or `--all`, change).
    fn item(&self) -> Result<Option<(Kind, String, Switch)>> {
        match (self.kind, &self.name, self.state) {
            (Some(kind), Some(name), Some(state)) => Ok(Some((kind, name.clone(), state))),
            (None, None, None)
                if self.default_skills.is_some() || self.default_rules.is_some() || self.all.is_some() =>
            {
                Ok(None)
            }
            _ => bail!(
                "usage: sk1ll assign <harness> <skill|rule> <name> <on|off>, \
                 or sk1ll assign <harness> --default-skills|--default-rules|--all <on|off>"
            ),
        }
    }
}

impl From<Kind> for ToggleKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Skill => Self::Skill,
            Kind::Rule => Self::Rule,
        }
    }
}

/// The Item ID `assign` toggles.
fn item_id(repo: &RepoContent, kind: Kind, name: &str) -> Result<ItemId> {
    let found = match kind {
        Kind::Skill => repo.skills.iter().find(|s| s.name == name).map(|s| &s.id),
        Kind::Rule => repo.rules.iter().find(|r| r.name == name).map(|r| &r.id),
    };
    match found {
        Some(Some(id)) => Ok(id.clone()),
        // The engine writes missing IDs first, except into a pending pull.
        Some(None) => {
            bail!("{} {name} has no Item ID yet; finish the pending pull with `sk1ll pull` first", kind.label())
        }
        None => bail!("no {} named `{name}` in the repo", kind.label()),
    }
}
