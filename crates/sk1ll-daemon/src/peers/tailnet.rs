//! What the Tailscale client on this Machine says about the tailnet, to
//! suggest destinations and to explain why one can't be reached. Nothing
//! depends on it: a link is dialed with SSH whether Tailscale is there or
//! not, and no Machine is dialed because it is on the tailnet.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;

use super::Link;
use crate::Config;
use crate::local_api::{DIRECT, TailnetMachine, TailnetState, TailnetView, is_direct};

/// How long the Tailscale client has to answer.
const ANSWER: Duration = Duration::from_secs(5);

/// The systems sk1ll's daemon runs on, as Tailscale names them.
const SYSTEMS: [&str; 5] = ["linux", "macOS", "freebsd", "openbsd", "netbsd"];

/// The part of `tailscale status --json` used here. Its format may change
/// between releases, so everything can be missing.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Status {
    backend_state: String,
    #[serde(rename = "Self")]
    this: Option<Node>,
    current_tailnet: Option<Tailnet>,
    peer: Option<BTreeMap<String, Node>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Tailnet {
    #[serde(rename = "MagicDNSEnabled")]
    magic_dns: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Node {
    host_name: String,
    #[serde(rename = "DNSName")]
    dns_name: String,
    #[serde(rename = "OS")]
    os: String,
    #[serde(rename = "UserID")]
    user: u64,
    #[serde(rename = "TailscaleIPs")]
    addresses: Option<Vec<IpAddr>>,
    tags: Option<Vec<String>>,
    online: bool,
    sharee_node: bool,
    /// Those of Tailscale SSH, so it is on there.
    #[serde(rename = "sshHostKeys")]
    ssh_host_keys: Option<Vec<String>>,
}

impl Node {
    fn dns(&self) -> &str {
        self.dns_name.trim_end_matches('.')
    }

    /// Its short MagicDNS name, unlike the hostname its own on the tailnet.
    fn name(&self) -> &str {
        match self.dns().split('.').next() {
            Some(name) if !name.is_empty() => name,
            _ => &self.host_name,
        }
    }

    fn is_at(&self, host: &str) -> bool {
        host.eq_ignore_ascii_case(self.dns())
            || host.eq_ignore_ascii_case(self.name())
            || host.parse().is_ok_and(|ip: IpAddr| self.addresses.iter().flatten().any(|address| *address == ip))
    }

    /// Whether it can be one of the user's Machines: theirs or a tagged one,
    /// and neither a phone nor an exit node someone sells.
    fn could_be_linked(&self, user: u64) -> bool {
        let tags = self.tags.as_deref().unwrap_or_default();
        !self.sharee_node
            && (self.user == user || !tags.is_empty())
            && !self.dns().ends_with(".mullvad.ts.net")
            && SYSTEMS.iter().any(|system| system.eq_ignore_ascii_case(&self.os))
    }
}

/// `Err`: there is no answer, for this reason.
async fn status(cfg: &Config) -> Result<Status, TailnetState> {
    let mut command = Command::new(&cfg.tailscale);
    command.args(["status", "--json"]).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let out = match tokio::time::timeout(ANSWER, command.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) if e.kind() == ErrorKind::NotFound => return Err(TailnetState::Missing),
        Ok(Err(e)) => {
            tracing::info!("running {}: {e}", cfg.tailscale.display());
            return Err(TailnetState::Missing);
        }
        Err(_) => return Err(TailnetState::Down),
    };
    if !out.status.success() {
        return Err(TailnetState::Down);
    }
    let status: Status = serde_json::from_slice(&out.stdout).map_err(|e| {
        tracing::info!("reading what {} says: {e}", cfg.tailscale.display());
        TailnetState::Down
    })?;
    if status.backend_state == "Running" { Ok(status) } else { Err(TailnetState::Down) }
}

/// The host a destination names.
fn host(destination: &str) -> &str {
    let (url, rest) = match destination.strip_prefix("ssh://").or_else(|| destination.strip_prefix(DIRECT)) {
        Some(rest) => (true, rest.split('/').next().unwrap_or_default()),
        None => (false, destination),
    };
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    if let Some(bracketed) = host.strip_prefix('[') {
        return bracketed.split(']').next().unwrap_or_default();
    }
    if url { host.split(':').next().unwrap_or_default() } else { host }
}

/// Whether only Tailscale leads to `host`.
fn is_tailnet_host(host: &str) -> bool {
    match host.parse() {
        Ok(IpAddr::V4(ip)) => ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64,
        Ok(IpAddr::V6(ip)) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        Err(_) => host.to_ascii_lowercase().ends_with(".ts.net"),
    }
}

/// The Machines on the tailnet that could be linked, or are.
pub(crate) async fn view(cfg: &Config, links: &[Link]) -> TailnetView {
    let status = match status(cfg).await {
        Ok(status) => status,
        Err(state) => return TailnetView { state, machines: Vec::new() },
    };
    let user = status.this.unwrap_or_default().user;
    let magic_dns = status.current_tailnet.is_some_and(|tailnet| tailnet.magic_dns);
    let mut machines: Vec<TailnetMachine> = status
        .peer
        .unwrap_or_default()
        .into_values()
        .filter(|node| node.could_be_linked(user))
        .filter_map(|node| {
            let address = node.addresses.iter().flatten().next().map(IpAddr::to_string);
            let destination = if magic_dns && !node.dns().is_empty() { node.dns().to_string() } else { address? };
            let leads_there = |link: &&Link| link.destinations.iter().any(|to| node.is_at(host(to)));
            Some(TailnetMachine {
                name: node.name().to_string(),
                destination,
                online: node.online,
                tailscale_ssh: node.ssh_host_keys.as_ref().is_some_and(|keys| !keys.is_empty()),
                peer: links.iter().find(leads_there).map(|link| link.id.clone()),
            })
        })
        .collect();
    machines.sort_by(|a, b| (!a.online, &a.name, &a.destination).cmp(&(!b.online, &b.name, &b.destination)));
    TailnetView { state: TailnetState::Up, machines }
}

/// What Tailscale knows about why `destination` can't be reached.
pub(crate) async fn explain(cfg: &Config, destination: &str) -> Option<String> {
    let host = host(destination);
    match status(cfg).await {
        Ok(status) => {
            let nodes = status.peer.unwrap_or_default();
            let node = nodes.values().find(|node| node.is_at(host))?;
            Some(match node.online {
                false => format!("Tailscale says {} is offline", node.name()),
                true if is_direct(destination) => format!(
                    "Tailscale says {} is online, so sk1ll isn't listening there, or its firewall or the tailnet's \
                     access rules don't let this Machine reach it",
                    node.name()
                ),
                true => format!(
                    "Tailscale says {} is online, so SSH isn't running there or the tailnet's access rules don't let \
                     this Machine reach it",
                    node.name()
                ),
            })
        }
        Err(TailnetState::Down) if is_tailnet_host(host) => {
            Some("Tailscale isn't connected on this Machine: run `tailscale up`".into())
        }
        Err(_) => None,
    }
}
