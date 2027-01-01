//! `sk1ll peer`: the Machines linked to this one, which exchange commits
//! with it directly, over SSH or a port opened for them.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use clap::Subcommand;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AddPeerRequest, AnswerPeerRequest, CheckStep, DIRECT, FoundMachine, KeyAnswer, LetPeerManage, LinkState,
    ListenForPeers, MachineStatus, PeerCheck, PeerProblem, PeerRequestView, PeerSync, PeerView, PeersView,
    ProbePeerRequest, SetPeerDestinations, SetUpKeyRequest, TailnetState, TrustHostRequest, is_direct,
};

use crate::session::{Session, shell_arg, since};
use crate::{confirm, names, plural, terminal_text};

#[derive(Subcommand)]
pub(crate) enum PeerCmd {
    /// List the linked Machines, and those that ask to be
    List,
    /// Link the Machine at an SSH destination, or give a linked one another destination
    #[command(after_help = "Example:\n  sk1ll peer add me@laptop\n\nThe destination is anything `ssh` takes: a host \
                            from ~/.ssh/config, or user@host. `sk1ll peer tailnet` lists the Machines on your \
                            tailnet. A linked Machine that listens (`sk1ll peer listen`) also has a destination \
                            like sk1ll://100.64.0.2:47600, which is tried first.")]
    Add {
        destination: String,
        /// Don't ask for confirmation of who answers there
        #[arg(long, short)]
        yes: bool,
    },
    /// Check step by step whether the daemon can connect to a Machine, and what stands in the way
    #[command(
        after_help = "Examples:\n  sk1ll peer check me@laptop\n  sk1ll peer check laptop\n\nChanges nothing. If \
                            all is well, a linked Machine that was offline is connected at once."
    )]
    Check {
        /// A linked Machine, or an SSH destination
        machine: String,
    },
    /// Set the destinations to reach a linked Machine at, the preferred first
    #[command(
        after_help = "Example:\n  sk1ll peer reach laptop me@laptop.lan me@laptop.example.ts.net\n\nReplaces the \
                            destinations it had. They are tried in this order, and a preferred one takes over again \
                            once the Machine answers there."
    )]
    Reach {
        machine: String,
        #[arg(required_unless_present = "none")]
        destinations: Vec<String>,
        /// No destination: it connects to this Machine
        #[arg(long, conflicts_with = "destinations")]
        none: bool,
    },
    /// Set up a key dedicated to sk1ll at an SSH destination, which can do nothing else there
    #[command(after_help = "Example:\n  sk1ll peer key me@laptop\n\nLogs in once the way you do, asking for your \
                            password or passphrase if SSH needs it, and adds the key to ~/.ssh/authorized_keys there, \
                            restricted to `sk1ll peer serve`. What you type is used once and not kept.")]
    Key { destination: String },
    /// Let linked Machines connect to this one without SSH, at an IP address of its own
    #[command(
        after_help = "Examples:\n  sk1ll peer listen 100.64.0.4\n  sk1ll peer listen --off\n\nOnly Machines that \
                            are linked get an answer there, and everything is encrypted. Without an address, this \
                            shows where sk1ll listens. Nothing listens until you turn it on."
    )]
    Listen {
        /// An IP address of this Machine, with or without a port
        address: Option<String>,
        /// Stop listening
        #[arg(long, conflicts_with = "address")]
        off: bool,
    },
    /// List the Machines on your tailnet that can be linked, with the destination of each
    Tailnet,
    /// Agree to a Machine that asks to be linked
    Accept {
        machine: String,
        /// Don't ask for confirmation of the code
        #[arg(long, short)]
        yes: bool,
    },
    /// Turn down a Machine that asks to be linked
    Decline { machine: String },
    /// End the link to a Machine (its SSH key is removed separately, from ~/.ssh/authorized_keys)
    Remove { machine: String },
    /// Let a linked Machine change this one's Assignment
    Allow { machine: String },
    /// Stop a linked Machine from changing this one's Assignment
    Disallow { machine: String },
    /// What a linked Machine runs here over SSH: pipes its connection to the running daemon
    Serve,
}

impl PeerCmd {
    pub(crate) fn only_lists(command: Option<&Self>) -> bool {
        matches!(command, None | Some(Self::List))
    }
}

pub(crate) fn run(s: &Session, command: Option<PeerCmd>) -> Result<()> {
    let peers = || s.block(s.client.call::<ep::Peers>((), &()));
    match command {
        None | Some(PeerCmd::List) => print(&peers()?),
        Some(PeerCmd::Add { destination, yes }) => {
            add(s, &destination, yes, false)?;
        }
        Some(PeerCmd::Check { machine }) => {
            s.require_daemon()?;
            let view = peers()?;
            let linked = view.peers.iter().any(|p| p.id == machine || p.name == machine);
            let (meant, destinations): (_, Vec<String>) = match linked {
                false => (None, vec![machine]),
                true => {
                    let peer = find(&view.peers, &machine)?;
                    if peer.destinations.is_empty() {
                        bail!("{machine} connects to this Machine, not the other way round; run the check there");
                    }
                    (Some(&*peer.id), peer.destinations.iter().map(|to| to.destination.clone()).collect())
                }
            };
            let mut failed = Vec::new();
            for destination in &destinations {
                match check(s, destination, meant, true) {
                    Ok(found) => {
                        let version = terminal_text(&found.version);
                        println!("{} answers, sk1ll {version}", terminal_text(&found.machine.name));
                    }
                    Err(e) if destinations.len() == 1 => return Err(e),
                    Err(e) => {
                        println!("{e}");
                        failed.push(terminal_text(destination).into_owned());
                    }
                }
            }
            if !failed.is_empty() {
                bail!("can't connect to {}", failed.join(", "));
            }
        }
        Some(PeerCmd::Reach { machine, destinations, none: _ }) => {
            s.require_daemon()?;
            let view = peers()?;
            let peer = find(&view.peers, &machine)?;
            let view =
                s.block(s.client.call::<ep::SetPeerDestinations>(&peer.id, &SetPeerDestinations { destinations }))?;
            let peer = find(&view.peers, &peer.id)?;
            let name = terminal_text(&peer.name);
            match &peer.destinations[..] {
                [] => println!("{name} is reached only when it connects here"),
                all => println!(
                    "{name} is reached at {}",
                    all.iter().map(|to| terminal_text(&to.destination)).collect::<Vec<_>>().join(", then ")
                ),
            }
        }
        Some(PeerCmd::Key { destination }) => {
            s.require_daemon()?;
            set_up_key(s, destination.trim(), None)?;
            println!("sk1ll now logs in there with its dedicated key, which can do nothing else");
        }
        Some(PeerCmd::Listen { address, off }) => {
            s.require_daemon()?;
            let view = match address.is_some() || off {
                true => s.block(s.client.call::<ep::ListenForPeers>((), &ListenForPeers { address }))?,
                false => peers()?,
            };
            let Some(listener) = &view.listener else {
                println!("linked Machines can connect to this one over SSH only");
                return Ok(());
            };
            print_listener(&view);
            if listener.problem.is_none() {
                println!("have a linked Machine use it: run `sk1ll peer add {DIRECT}{}` there", listener.address);
            }
        }
        Some(PeerCmd::Tailnet) => {
            s.require_daemon()?;
            let view = peers()?;
            print_tailnet(s, &view)?;
        }
        Some(PeerCmd::Accept { machine, yes }) => {
            s.require_daemon()?;
            let view = peers()?;
            let request = find_request(&view.requests, &machine)?;
            let name = terminal_text(&request.machine.name);
            println!("{name} ({}) asks to be linked, with the code {}", request.machine.id, request.code);
            if request.brings_repo {
                println!("this Machine has no skills repo and gets {name}'s");
            }
            println!("a linked Machine gets every commit made here, and its commits are applied here: Skills and");
            println!("Rules are instructions for your agents, so link only Machines you trust");
            if !yes {
                if !std::io::stdin().is_terminal() {
                    bail!("linking a Machine requires terminal confirmation or `--yes`");
                }
                if !confirm(&format!("does {name} show the same code?"))? {
                    bail!("not linked; `sk1ll peer decline {}` turns it down", shell_arg(&request.machine.name));
                }
            }
            s.block(s.client.call::<ep::AnswerPeer>(&request.machine.id, &answer(request, true)))?;
            println!("linked {name}");
            if request.brings_repo {
                println!("once its repo is here, choose the harnesses with `sk1ll setup`");
            }
        }
        Some(PeerCmd::Decline { machine }) => {
            s.require_daemon()?;
            let view = peers()?;
            let request = find_request(&view.requests, &machine)?;
            s.block(s.client.call::<ep::AnswerPeer>(&request.machine.id, &answer(request, false)))?;
            println!("turned down {}", terminal_text(&request.machine.name));
        }
        Some(PeerCmd::Remove { machine }) => {
            let view = peers()?;
            let peer = find(&view.peers, &machine)?;
            s.block(s.client.call::<ep::RemovePeer>(&peer.id, &()))?;
            let name = terminal_text(&peer.name);
            println!("ended the link to {name}; the commits it sent stay");
            match peer.destinations.is_empty() {
                false => println!(
                    "your SSH access to {name} is as before; to end that too, remove this Machine's key from \
                     ~/.ssh/authorized_keys there"
                ),
                true => println!(
                    "its SSH access to this Machine is as before; to end that too, remove its key from \
                     ~/.ssh/authorized_keys here"
                ),
            }
        }
        Some(PeerCmd::Allow { machine }) => manage(s, &peers()?, &machine, true)?,
        Some(PeerCmd::Disallow { machine }) => manage(s, &peers()?, &machine, false)?,
        Some(PeerCmd::Serve) => unreachable!("served before any session"),
    }
    Ok(())
}

/// An answer to what the user was shown, and to nothing that came since.
fn answer(request: &PeerRequestView, accept: bool) -> AnswerPeerRequest {
    AnswerPeerRequest { request: request.id.clone(), accept }
}

/// Has the daemon connect to `destination`, where the linked Machine with the
/// identity `meant` has to answer, or any if `None`. Prints how far that got
/// if it failed, or always if `verbose`.
fn check(s: &Session, destination: &str, meant: Option<&str>, verbose: bool) -> Result<FoundMachine> {
    let machine = meant.map(String::from);
    let probe = ProbePeerRequest { destination: destination.into(), machine: machine.clone() };
    let mut checked = s.block(s.client.call::<ep::ProbePeer>((), &probe))?;
    // Once for each host on the way there. `--yes` is no answer to this.
    while let Some(key) = checked.host_key.as_ref().filter(|_| std::io::stdin().is_terminal()) {
        println!("SSH has never connected to {}", terminal_text(&key.host));
        println!("  its {} key: {}", terminal_text(&key.kind), terminal_text(&key.fingerprint));
        if key.known_as.is_empty() {
            println!("  compare it there: ssh-keygen -lf /etc/ssh/ssh_host_{}_key.pub", key.kind.to_ascii_lowercase());
        } else {
            let names: Vec<_> = key.known_as.iter().map(|name| terminal_text(name)).collect();
            println!("  you trust the same key already for {}", names.join(", "));
        }
        if !confirm("trust this host?")? {
            bail!("not connected: the host isn't trusted");
        }
        let trust = TrustHostRequest {
            destination: destination.into(),
            fingerprint: key.fingerprint.clone(),
            machine: machine.clone(),
        };
        checked = s.block(s.client.call::<ep::TrustHost>((), &trust))?;
    }
    let refused = checked.problem.as_ref().is_some_and(|problem| problem.step == CheckStep::Login);
    if refused && checked.offers_key && std::io::stdin().is_terminal() {
        println!("SSH can't log in to {} without asking you", terminal_text(destination));
        if confirm("add a key there that can only be used by sk1ll?")? {
            checked = set_up_key(s, destination, meant)?;
        }
    }
    if verbose || checked.problem.is_some() {
        println!("connecting to {}:", terminal_text(destination));
        let direct = is_direct(destination);
        for step in CheckStep::of(destination) {
            let mark = match checked.problem.as_ref().map(|problem| step.cmp(&problem.step)) {
                None | Some(std::cmp::Ordering::Less) => "ok",
                Some(std::cmp::Ordering::Equal) => "FAILED",
                Some(std::cmp::Ordering::Greater) => "-",
            };
            println!("  {mark:<7} {}", describe_step(step, direct, meant.is_some()));
        }
    }
    match (checked.problem, checked.found) {
        (Some(problem), _) => bail!("{}", terminal_lines(&problem.message)),
        (None, Some(found)) => Ok(found),
        (None, None) => bail!("the daemon didn't say who answers there"),
    }
}

/// Installs the dedicated key at `destination`, passing on what SSH asks.
fn set_up_key(s: &Session, destination: &str, meant: Option<&str>) -> Result<PeerCheck> {
    let mut answers: Vec<KeyAnswer> = Vec::new();
    loop {
        let request = SetUpKeyRequest {
            destination: destination.into(),
            answers: answers.clone(),
            machine: meant.map(String::from),
        };
        let setup = s.block(s.client.call::<ep::SetUpKey>((), &request))?;
        if let Some(checked) = setup.checked {
            return Ok(checked);
        }
        let problem = setup.problem.as_deref().map(terminal_lines).unwrap_or_default();
        let by_hand = setup.line.map(|line| {
            format!(
                "\nto add the key by hand, put this line into ~/.ssh/authorized_keys there, then run `sk1ll peer check \
                 {}`:\n{}",
                terminal_text(destination),
                terminal_text(&line)
            )
        });
        let by_hand = by_hand.unwrap_or_default();
        // Asked again for what was answered: it was wrong.
        let wrong = answers.iter().any(|answer| setup.asked.contains(&answer.question));
        let news = setup.asked.iter().any(|question| !answers.iter().any(|answer| answer.question == *question));
        if setup.asked.is_empty() || (wrong && !news) || !std::io::stdin().is_terminal() {
            bail!("the key wasn't added. {problem}{by_hand}");
        }
        if answers.is_empty() {
            println!("SSH asks for these to log in once; leave out what you don't use:");
        }
        let mut given = Vec::new();
        for question in setup.asked.into_iter().filter(|q| !answers.iter().any(|a| a.question == *q)) {
            let answer = read_secret(&format!("  {} ", terminal_text(question.trim())))?;
            if !answer.is_empty() {
                given.push(KeyAnswer { question, answer });
            }
        }
        if given.is_empty() {
            bail!("the key wasn't added{by_hand}");
        }
        answers.extend(given);
    }
}

/// Reads a line from the terminal without showing it.
fn read_secret(prompt: &str) -> Result<String> {
    use std::io::{BufRead, Write};
    /// Shows typing again, however this ends.
    struct Shown(libc::termios);
    impl Drop for Shown {
        fn drop(&mut self) {
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &self.0) };
        }
    }
    print!("{prompt}");
    std::io::stdout().flush()?;
    // SAFETY: plain libc calls on stdin with a termios that tcgetattr filled in.
    let shown = unsafe {
        let mut now: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(libc::STDIN_FILENO, &mut now) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut hidden = now;
        hidden.c_lflag &= !libc::ECHO;
        if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &hidden) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Shown(now)
    };
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    drop(shown);
    println!();
    read?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// [`terminal_text`] of what SSH said, which can be several lines.
pub(crate) fn terminal_lines(text: &str) -> String {
    text.lines().map(|line| terminal_text(line.trim_end())).collect::<Vec<_>>().join("\n")
}

fn describe_step(step: CheckStep, direct: bool, linked: bool) -> &'static str {
    match step {
        CheckStep::Reach if direct => "a daemon listens there",
        CheckStep::Login if direct => "it knows the link with this Machine",
        CheckStep::Reach => "the host is reachable over SSH",
        CheckStep::Host => "its host key is verified",
        CheckStep::Login => "it lets this Machine log in without asking",
        CheckStep::Program => "sk1ll starts there",
        CheckStep::Protocol => "both speak the same protocol",
        CheckStep::Daemon => "the daemon runs there",
        CheckStep::Machine if linked => "it is the linked Machine",
        CheckStep::Machine => "it is another Machine",
        CheckStep::Repo => "the skills repos fit together",
    }
}

fn manage(s: &Session, view: &PeersView, machine: &str, allow: bool) -> Result<()> {
    let peer = find(&view.peers, machine)?;
    s.block(s.client.call::<ep::LetPeerManage>(&peer.id, &LetPeerManage { allow }))?;
    let name = terminal_text(&peer.name);
    println!("{name} {} change this Machine's Assignment", if allow { "may now" } else { "may no longer" });
    Ok(())
}

/// Asks the Machine at `destination` to be linked; returns its identity.
/// With `for_repo`, only one that brings this Machine a repo.
pub(crate) fn add(s: &Session, destination: &str, yes: bool, for_repo: bool) -> Result<String> {
    s.require_daemon()?;
    let destination = destination.trim().to_string();
    let found = check(s, &destination, None, false)?;
    let name = terminal_text(&found.machine.name).into_owned();
    println!("{} answers as {name} ({}), sk1ll {}", destination, found.machine.id, terminal_text(&found.version));
    let request = AddPeerRequest { destination: destination.clone(), machine: found.machine.id.clone() };
    if found.linked && (found.brings_repo || !for_repo) {
        let view = s.block(s.client.call::<ep::Peers>((), &()))?;
        let peer = find(&view.peers, &found.machine.id)?;
        let known = peer.destinations.iter().any(|to| to.destination == destination);
        // A link already agreed to, or asked for elsewhere: only a way there is new.
        if !known || !matches!(peer.link, LinkState::Waiting) {
            s.block(s.client.call::<ep::AddPeer>((), &request))?;
            match known {
                true => println!("{name} is linked already, and reached there"),
                false if peer.destinations.is_empty() => println!("{name} is linked already; it is now reached there"),
                false if peer.link == LinkState::Waiting => {
                    println!("{name} is asked already; it is now reached there too, after its other destinations")
                }
                false if is_direct(&destination) => {
                    println!("{name} is now reached there first, and at its other destinations if that fails")
                }
                false => println!(
                    "{name} is linked already; it is now reached there too, after its other destinations (`sk1ll peer \
                     reach` changes the order)"
                ),
            }
            return Ok(found.machine.id);
        }
    }
    if found.brings_repo {
        println!("this Machine has no skills repo and gets {name}'s");
    } else if for_repo {
        bail!("{name} has no skills repo either; set one up there first");
    } else if found.takes_repo {
        println!("{name} has no skills repo and gets this Machine's");
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("linking a Machine requires terminal confirmation or `--yes`");
        }
        println!("a linked Machine gets every commit made here, and its commits are applied here: Skills and");
        println!("Rules are instructions for your agents, so link only Machines you trust");
        if !confirm(&format!("link {name}?"))? {
            bail!("aborted");
        }
    }
    let view = s.block(s.client.call::<ep::AddPeer>((), &request))?;
    let code = view.peers.iter().find(|p| p.id == found.machine.id).and_then(|p| p.code.clone()).unwrap_or_default();
    println!("asked {name} to be linked, with the code {code}");
    println!("agree there: `sk1ll peer accept {}`, or in the app", shell_arg(&view.machine.name));
    Ok(found.machine.id)
}

/// The linked Machine `machine` names, by identity or by a name only one has.
pub(crate) fn find<'a>(peers: &'a [PeerView], machine: &str) -> Result<&'a PeerView> {
    if let Some(peer) = peers.iter().find(|p| p.id == machine) {
        return Ok(peer);
    }
    let named: Vec<_> = peers.iter().filter(|p| p.name == machine).collect();
    match named[..] {
        [peer] => Ok(peer),
        [] => bail!("no linked Machine `{machine}` (see `sk1ll peer list`)"),
        _ => bail!("several linked Machines are named `{machine}`; use the identity `sk1ll peer list` shows"),
    }
}

fn find_request<'a>(requests: &'a [PeerRequestView], machine: &str) -> Result<&'a PeerRequestView> {
    let named: Vec<_> = requests.iter().filter(|r| r.machine.id == machine || r.machine.name == machine).collect();
    match named[..] {
        [request] => Ok(request),
        [] => bail!("no Machine `{machine}` asks to be linked (see `sk1ll peer list`)"),
        _ => bail!("several Machines named `{machine}` ask to be linked; use the identity `sk1ll peer list` shows"),
    }
}

fn print_listener(view: &PeersView) {
    if let Some(listener) = &view.listener {
        match &listener.problem {
            None => println!("linked Machines can connect to {DIRECT}{}, without SSH", listener.address),
            Some(problem) => println!("{}; sk1ll keeps trying", first_line(problem)),
        }
    }
}

fn print(view: &PeersView) {
    println!("this Machine: {} ({})", terminal_text(&view.machine.name), view.machine.id);
    print_listener(view);
    for request in &view.requests {
        let name = terminal_text(&request.machine.name);
        println!(
            "{name} ({}) asks to be linked, with the code {}; `sk1ll peer accept {}` agrees",
            request.machine.id,
            request.code,
            shell_arg(&request.machine.name)
        );
    }
    if view.peers.is_empty() {
        println!("no linked Machines; link one with `sk1ll peer add <ssh destination>`");
    }
    for peer in &view.peers {
        println!("{:<20} {}", terminal_text(&peer.name), describe(peer));
        let connected = peer.link == LinkState::Connected;
        match &peer.destinations[..] {
            [] => println!("  {}, connects here", peer.id),
            [only] => println!("  {}, at {}", peer.id, terminal_text(&only.destination)),
            several => {
                println!("  {}, at", peer.id);
                for to in several {
                    let how = match (&to.problem, to.in_use) {
                        (_, true) => ", in use".to_string(),
                        (Some(problem), false) => format!(": {}", first_line(&problem.message)),
                        (None, false) => String::new(),
                    };
                    println!("    {}{how}", terminal_text(&to.destination));
                }
            }
        }
        if let Some(problem) = peer.problem.as_ref().filter(|_| !connected && peer.destinations.len() < 2) {
            println!("  {}", first_line(&problem.message));
        }
        let fixable = |problem: &Option<PeerProblem>| problem.as_ref().is_some_and(|problem| problem.lasting);
        if !connected && (fixable(&peer.problem) || peer.destinations.iter().any(|to| fixable(&to.problem))) {
            println!("  once that is fixed, `sk1ll peer check {}` connects at once", shell_arg(&peer.name));
        }
        if let (LinkState::Declined | LinkState::Removed, Some(to)) =
            (peer.link, peer.destinations.iter().find(|to| !is_direct(&to.destination)))
        {
            println!("  `sk1ll peer add {}` asks again", shell_arg(&to.destination));
        }
        let allowed = match (peer.may_manage, peer.manageable) {
            (true, true) => "each may change the other's Assignment",
            (true, false) => "it may change this Machine's Assignment",
            (false, true) => "this Machine may change its Assignment",
            (false, false) => continue,
        };
        println!("  {allowed}");
    }
}

fn first_line(text: &str) -> std::borrow::Cow<'_, str> {
    terminal_text(text.lines().next().unwrap_or_default())
}

fn print_tailnet(s: &Session, view: &PeersView) -> Result<()> {
    let tailnet = s.block(s.client.call::<ep::Tailnet>((), &()))?;
    match tailnet.state {
        TailnetState::Missing => bail!("Tailscale isn't installed here; `sk1ll peer add` takes any SSH destination"),
        TailnetState::Down => bail!("Tailscale isn't connected on this Machine: run `tailscale up`"),
        TailnetState::Up if tailnet.machines.is_empty() => println!("no other Machine of yours is on this tailnet"),
        TailnetState::Up => {}
    }
    for machine in &tailnet.machines {
        let mut parts = vec![if machine.online { "online" } else { "offline" }.to_string()];
        if machine.tailscale_ssh {
            parts.push("Tailscale SSH".into());
        }
        if let Some(peer) = view.peers.iter().find(|p| Some(&p.id) == machine.peer.as_ref()) {
            parts.push(format!("linked as {}", terminal_text(&peer.name)));
        }
        println!("{:<20} {}", terminal_text(&machine.name), parts.join(", "));
        println!("  {}", terminal_text(&machine.destination));
    }
    if tailnet.machines.iter().any(|machine| machine.peer.is_none()) {
        println!(
            "link one with `sk1ll peer add <destination>`; put `user@` in front if your user has another name there"
        );
    }
    Ok(())
}

/// How a linked Machine is, on one line.
pub(crate) fn describe(peer: &PeerView) -> String {
    let mut parts = vec![match peer.link {
        LinkState::Connected => "connected".to_string(),
        LinkState::Waiting => {
            format!("waiting for its user to agree to the code {}", peer.code.as_deref().unwrap_or(""))
        }
        LinkState::Declined => "its user turned the link down".into(),
        LinkState::Removed => "its user ended the link".into(),
        LinkState::Offline => match peer.last_contact {
            Some(at) => format!("offline, last seen {}", since(at)),
            None => "offline, never seen".into(),
        },
    }];
    if let Some(report) = &peer.report {
        parts.push(
            match peer.sync {
                PeerSync::Same => "on the same commit",
                PeerSync::Behind => "lacks commits of this Machine",
                PeerSync::Ahead => "has newer commits",
                PeerSync::Diverged => "diverged from this Machine",
                PeerSync::Unknown => "on a commit that isn't here",
            }
            .into(),
        );
        match sk1ll_proto::headline(report) {
            MachineStatus::Blocked => parts.push(format!("blocked on {}", names(&report.clashes))),
            MachineStatus::Conflict => parts.push(plural(report.conflicts.len(), "conflict", "conflicts")),
            _ => {}
        }
        if !report.drafts.is_empty() {
            parts.push(plural(report.drafts.len(), "draft item", "draft items"));
        }
    }
    parts.join(", ")
}
