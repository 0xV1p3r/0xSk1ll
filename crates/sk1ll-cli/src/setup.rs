//! `sk1ll setup`: first-run setup on the command line, the same steps as the
//! GUI's setup wizard, through the running daemon or an engine in this process.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sk1ll_core::{HarnessChange, HarnessChoice};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AdoptCandidatesRequest, CandidateOutcome, CandidateSelection, HarnessCandidatesRequest, HarnessChangeRequest,
    LinkState, ReviewedCandidate, SetHarnessEnabled,
};
use sk1ll_daemon::service::{self, Manager, Started};

use crate::Cli;
use crate::session::{Access, Session, daemon_config, runtime};

/// Where the repo comes from on a Machine without one.
enum Start {
    New,
    Clone,
    Machine,
}

pub(crate) fn run(cli: &Cli) -> Result<()> {
    let cfg = daemon_config(cli)?;
    // The running daemon, else an engine in this process for the located repo.
    let mut session = Session::any(cli, Access::Write)?;
    let repo = session.status.repo.clone();
    sk1ll_core::git::require_git(sk1ll_core::git::MIN_VERSION)?;
    let mut input = Input::stdin();

    let start = if repo.join(".git").exists() {
        println!("Using the skills repo at {}.", repo.display());
        None
    } else {
        println!("Where does this machine's skills repo come from?");
        println!("  1) A new one here; you can connect other machines later");
        println!("  2) A Git remote that has it, such as your backup");
        println!("  3) Another machine that runs 0xSk1ll, over SSH");
        loop {
            match input.line("Choose [1]: ")?.as_str() {
                "" | "1" => break Some(Start::New),
                "2" => break Some(Start::Clone),
                "3" => break Some(Start::Machine),
                _ => println!("enter 1, 2 or 3"),
            }
        }
    };
    match start {
        Some(Start::Clone) => {
            let url = input.required("Git URL: ")?;
            crate::take_repo(&session, &crate::local_path(&url)?)?;
            println!("cloned the skills repo into {}", repo.display());
        }
        Some(Start::Machine) => {
            // Linking takes a running daemon.
            if session.in_process() {
                drop(session);
                if !start_daemon(&mut input, cli)? {
                    bail!("connecting to another machine needs the daemon; start it, then run `sk1ll setup` again");
                }
                session = wait_for_daemon(cli)?;
            }
            connect(&mut input, &session)?;
        }
        _ => {}
    }
    session.status = session.block(session.client.status())?;
    let review = session.status.review_harnesses;

    println!();
    choose_harnesses(&mut input, &cfg.machine_config, &session, start.is_none() && !review)?;
    println!();

    if !session.status.repo_ready {
        session.block(session.client.init())?;
        println!("created the skills repo at {}", repo.display());
    }
    if review {
        let content = session.block(session.client.repo(false))?;
        let question = format!(
            "Put {} and {} into these harnesses now?",
            crate::plural(content.skills.len(), "skill", "skills"),
            crate::plural(content.rules.len(), "rule", "rules")
        );
        if input.yes(&question, true)? {
            session.block(session.client.call::<ep::ConfirmHarnesses>((), &()))?;
            println!("done; turn single items off with `sk1ll assign`");
        } else {
            println!("nothing goes into your harnesses until you run `sk1ll harnesses confirm`");
        }
    }

    let backed_up = session.block(session.client.status())?.backup.is_some();
    if session.in_process() {
        // The daemon takes over from this process's engine.
        drop(session);
        println!();
        if !start_daemon(&mut input, cli)? {
            let overrides = path_overrides(cli, &repo);
            println!("Preview and apply changes to your harnesses manually:");
            println!("  sk1ll{overrides} sync --dry-run");
            println!("  sk1ll{overrides} sync");
        }
    }
    println!();
    println!("Next, let agents add skills for you:");
    println!("  sk1ll add https://github.com/0xV1p3r/0xSk1ll/tree/main/skills/sk1ll");
    if !matches!(start, Some(Start::Machine)) {
        println!("Connect another machine: sk1ll peer add <ssh destination>");
    }
    if !backed_up {
        println!("Back the repo up to a Git remote: sk1ll backup set <url>");
    }
    Ok(())
}

fn wait_for_daemon(cli: &Cli) -> Result<Session> {
    let rt = runtime()?;
    let client = crate::session::client(cli)?;
    let answers = rt.block_on(async {
        for _ in 0..60 {
            if client.status().await.is_ok() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    });
    if !answers {
        bail!("the daemon didn't start in time; run `sk1ll setup` again once it runs");
    }
    Session::any(cli, Access::Write)
}

/// Links another Machine and waits until its repo is here.
fn connect(input: &mut Input, session: &Session) -> Result<()> {
    println!("This machine has to reach the other one with `ssh`, without a password prompt.");
    let tailnet = session.block(session.client.call::<ep::Tailnet>((), &()))?;
    let online: Vec<_> = tailnet.machines.iter().filter(|machine| machine.online).collect();
    if !online.is_empty() {
        println!("Online on your tailnet:");
        for machine in online {
            println!("  {}", crate::terminal_text(&machine.destination));
        }
    }
    let destination = input.required("SSH destination (such as me@laptop): ")?;
    let machine = crate::peer::add(session, &destination, true, true)?;
    println!("waiting for that and for its skills repo (Ctrl-C to stop; `sk1ll setup` picks it up again)");
    let mut said = None;
    for _ in 0..600 {
        if session.block(session.client.status())?.repo_ready {
            println!("got its skills repo");
            return Ok(());
        }
        let view = session.block(session.client.call::<ep::Peers>((), &()))?;
        let Some(peer) = view.peers.into_iter().find(|p| p.id == machine) else {
            bail!("the link was removed meanwhile");
        };
        if matches!(peer.link, LinkState::Declined | LinkState::Removed) {
            bail!("the user of {} turned the link down", crate::terminal_text(&peer.name));
        }
        if let Some(problem) = peer.problem.as_ref().filter(|_| peer.problem != said) {
            println!("  {}", crate::peer::terminal_lines(&problem.message));
            said = peer.problem;
        }
        session.sleep(Duration::from_secs(1));
    }
    bail!("the other machine hasn't agreed yet; run `sk1ll setup` again once it has")
}

/// The path flags this run was given, so the printed commands act on the same repo and
/// harnesses from any directory.
fn path_overrides(cli: &Cli, repo: &Path) -> String {
    let mut flags = String::new();
    let mut push = |flag: &str, path: &Path| flags.push_str(&format!(" {flag} {}", shell_quote(path)));
    if cli.repo.is_some() {
        push("--repo", repo);
    }
    if let Some(path) = &cli.machine_config {
        push("--machine-config", path);
    }
    if let Some(path) = &cli.assignment {
        push("--assignment", path);
    }
    flags
}

fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@%,".contains(c)) {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// `existing`: the repo is there already, so a change is made as `sk1ll
/// harnesses enable|disable` makes it, and syncs.
fn choose_harnesses(input: &mut Input, machine_config: &Path, session: &Session, existing: bool) -> Result<()> {
    // The opt-in presets found here read as on: setup enables them as it ends.
    let choices: Vec<HarnessChoice> = session.block(session.client.call::<ep::SetupHarnesses>((), &()))?;
    // So do the config directories this environment points at, the first time.
    let candidates = crate::harnesses::env_candidates(session)?;
    let (shown, missing): (Vec<_>, Vec<_>) = choices.into_iter().partition(|c| c.installed || c.enabled);
    if shown.is_empty() && candidates.is_empty() {
        println!("No harnesses found. Install an agent tool or add one to {}.", machine_config.display());
    } else {
        println!("Choose the harnesses to sync into (saved in {}):", machine_config.display());
    }
    for choice in shown {
        if let Some(warning) = &choice.setup_warning {
            println!("  {}: {warning}", choice.name);
            if !choice.enabled {
                continue;
            }
        }
        let paths = [choice.harness.skills.as_deref(), choice.harness.instructions.as_deref()];
        let paths = paths.into_iter().flatten().collect::<Vec<_>>().join(", ");
        let enabled = input.yes(&format!("  Sync {} ({paths})?", choice.name), choice.enabled)?;
        if enabled == choice.enabled {
            continue;
        }
        if !existing {
            session.block(session.client.call::<ep::SetSetupHarness>(&choice.name, &SetHarnessEnabled { enabled }))?;
            continue;
        }
        let name = choice.name.clone();
        let change = if enabled { HarnessChange::Enable { name } } else { HarnessChange::Disable { name } };
        let placed = apply_change(session, change)?;
        if !enabled && placed {
            println!(
                "  what sk1ll placed in {0} stays there, no longer managed; to take it out, enable {0} again, then run \
                 `sk1ll harnesses disable {0} --take-out`",
                choice.name
            );
        }
    }
    // Kept by variable and the home shown, so the engine adds only what was reviewed here.
    let mut kept = Vec::new();
    for c in candidates {
        let what = crate::harnesses::describe(&c);
        if let Some(warning) = &c.warning {
            println!("  {} ({what}): not offered: {warning}", c.name);
            continue;
        }
        let paths = [c.harness.skills.as_deref(), c.harness.instructions.as_deref()];
        let paths = paths.into_iter().flatten().collect::<Vec<_>>().join(", ");
        if !input.yes(&format!("  Sync {} ({what}: {paths})?", c.name), !existing)? {
            continue;
        }
        kept.push(ReviewedCandidate::from(&c));
        // One that can't be added (it overlaps one kept before it) is skipped, not the rest.
        if existing && let Err(e) = apply_change(session, c.change()) {
            println!("  {} ({what}): not added: {e:#}", c.name);
        }
    }
    // The first time, the engine adds the kept ones in one step, and says why it didn't add any: refused, or
    // skipped for what it overlaps now (a harness turned on above, say).
    if !existing && !kept.is_empty() {
        let req = AdoptCandidatesRequest {
            vars: HarnessCandidatesRequest::from_env().vars,
            adopt: CandidateSelection::Kept(kept),
        };
        let adopted = session.block(session.client.adopt_candidates(&req))?;
        let not_added = adopted
            .iter()
            .filter(|a| matches!(a.outcome, CandidateOutcome::Refused { .. } | CandidateOutcome::Skipped { .. }));
        for a in not_added {
            if let Some(line) = crate::harnesses::adopted_line(a) {
                println!("  {line}");
            }
        }
    }
    if !missing.is_empty() {
        let names = missing.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
        println!("Not found on this machine: {names}");
    }
    Ok(())
}

/// Makes `change` as `sk1ll harnesses` does, after its preview, and syncs.
/// Whether sk1ll had placed anything where the change stops syncing.
fn apply_change(session: &Session, change: HarnessChange) -> Result<bool> {
    let mut request = HarnessChangeRequest { copy_assignment_from: None, change, fingerprint: None };
    let preview = session.block(session.client.preview_harness(&request))?;
    for warning in &preview.warnings {
        println!("  warning: {warning}");
    }
    request.fingerprint = Some(preview.fingerprint);
    let applied = session.block(session.client.apply_harness(&request))?;
    for error in &applied.errors {
        println!("  error: {error}");
    }
    Ok(!preview.placed.is_empty())
}

fn start_daemon(input: &mut Input, cli: &Cli) -> Result<bool> {
    let custom = cli.daemon_socket.is_some() || std::env::var_os("SK1LL_DAEMON_SOCKET").is_some_and(|v| !v.is_empty());
    if custom {
        println!("This uses a custom daemon socket; start that daemon with `sk1ll daemon`.");
        return Ok(false);
    }
    let manager = Manager::running();
    let installed = manager.and_then(Manager::path).is_some_and(|p| p.is_file());
    let question = match (manager, installed) {
        (None, _) => "Start the daemon in the background now (until you log out)?",
        (Some(Manager::Systemd), true) => "Enable and start the sk1ll-daemon user service?",
        (Some(Manager::Systemd), false) => {
            "Install and start the sk1ll-daemon user service (it starts again when you log in)?"
        }
    };
    if !input.yes(question, true)? {
        println!("The daemon keeps your harnesses in step; start it with `sk1ll daemon`.");
        return Ok(false);
    }
    let binary: PathBuf = std::env::current_exe().context("locating this sk1ll executable")?;
    match service::start(&binary)? {
        Started::Systemd => println!("started the sk1ll-daemon user service (logs: journalctl --user -u sk1ll-daemon)"),
        Started::Process => {
            let log = service::log_path().map(|p| p.display().to_string()).unwrap_or_default();
            println!("started the daemon in the background (log: {log})");
        }
    }
    Ok(true)
}

/// Answers come from standard input, so setup can also be scripted.
struct Input {
    stdin: std::io::StdinLock<'static>,
}

impl Input {
    fn stdin() -> Self {
        Self { stdin: std::io::stdin().lock() }
    }

    fn line(&mut self, prompt: &str) -> Result<String> {
        print!("{prompt}");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        if self.stdin.read_line(&mut answer)? == 0 {
            bail!("setup needs answers on standard input");
        }
        Ok(answer.trim().to_string())
    }

    fn yes(&mut self, question: &str, default: bool) -> Result<bool> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        loop {
            match self.line(&format!("{question} {hint} "))?.to_ascii_lowercase().as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => println!("answer y or n"),
            }
        }
    }

    fn required(&mut self, prompt: &str) -> Result<String> {
        let answer = self.line(prompt)?;
        if answer.is_empty() {
            bail!("{} is required", prompt.trim_end_matches([':', ' ']));
        }
        Ok(answer)
    }
}
