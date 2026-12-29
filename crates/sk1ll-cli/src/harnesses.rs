//! `sk1ll harnesses`: list this machine's harnesses, and change them in
//! `machine.toml` after showing what sk1ll placed where the change stops
//! syncing (it stays there) and what sync does next. The engine makes the
//! change and syncs.
//!
//! A daemon running as a user service rarely has the shell's variables, so
//! this process reads the ones that point a tool at another config directory
//! and passes them to the engine, which derives the preset instances they
//! name ([`HarnessCandidatesRequest::from_env`]).

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use sk1ll_core::{Harness, HarnessCandidate, HarnessChange, HarnessChoice, InstructionsFormat, LinkMode};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AdoptCandidatesRequest, AdoptedCandidate, CandidateOutcome, CandidateSelection, HarnessCandidatesRequest,
    HarnessChangeRequest, HarnessView, PlacementView,
};

use crate::confirm;
use crate::session::Session;

#[derive(Subcommand)]
pub(crate) enum HarnessCmd {
    /// Let a repo that came from elsewhere into the harnesses that are on
    Confirm {
        #[command(flatten)]
        opts: ChangeOpts,
    },
    /// Rename a harness and move its Assignment
    Rename {
        old: String,
        new: String,
        /// Replace an Assignment still stored for the new name (of a harness that is gone)
        #[arg(long)]
        replace: bool,
        /// Accepted as for the other changes; a rename asks no confirmation
        #[arg(long, short)]
        yes: bool,
    },
    /// Sync into a harness again
    Enable {
        name: String,
        #[command(flatten)]
        opts: ChangeOpts,
    },
    /// Stop syncing into a harness (what sk1ll placed there stays, unless --take-out)
    Disable {
        name: String,
        #[command(flatten)]
        take: TakeOut,
        #[command(flatten)]
        opts: ChangeOpts,
    },
    /// Add a custom harness or preset instance, or change one (or a preset's paths) in machine.toml; options left out keep their value
    #[command(after_help = "Examples:\n  sk1ll harnesses add agents --skills ~/.agents/skills\n  \
                            sk1ll harnesses add mytool --skills /opt/mytool/skills --mode copy \\\n    \
                            --instructions ~/.mytool/AGENTS.md\n  \
                            sk1ll harnesses add claude_2 --preset claude --home ~/.claude_2 \\\n    \
                            --copy-assignment-from claude")]
    Add {
        name: String,
        /// Make it an instance of this preset (e.g. claude), whose paths follow from --home
        #[arg(long)]
        preset: Option<String>,
        /// The instance's config directory (e.g. ~/.claude_2), which the preset's paths are relative to
        #[arg(long)]
        home: Option<String>,
        /// Skills directory: absolute or ~/-relative; '' for none
        #[arg(long)]
        skills: Option<String>,
        /// Global instructions file (block format) or rules directory (rules format); '' for none
        #[arg(long)]
        instructions: Option<String>,
        /// Instructions format (default for a new harness: block)
        #[arg(long, value_enum)]
        format: Option<Format>,
        /// How skills are placed: symlinks to the repo, or marked copies (default for a new harness: symlink)
        #[arg(long, value_enum)]
        mode: Option<Mode>,
        /// First give it this harness's Assignment (both defaults and every toggle), so its first sync places that
        #[arg(long, value_name = "HARNESS")]
        copy_assignment_from: Option<String>,
        #[command(flatten)]
        opts: ChangeOpts,
    },
    /// Remove a harness's machine.toml entry: a custom harness goes away, a preset returns to its defaults
    Remove {
        name: String,
        #[command(flatten)]
        take: TakeOut,
        #[command(flatten)]
        opts: ChangeOpts,
    },
}

#[derive(Args)]
pub(crate) struct ChangeOpts {
    /// Don't ask for confirmation
    #[arg(long, short)]
    yes: bool,
}

#[derive(Args)]
pub(crate) struct TakeOut {
    /// First turn the harness's items off and sync, taking out what sk1ll placed there; the change is made only if that worked
    #[arg(long)]
    take_out: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Format {
    Block,
    Rules,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Mode {
    Symlink,
    Copy,
}

impl HarnessCmd {
    /// The change and its options, and whether to take out what sk1ll
    /// placed first. `add` is derived by the engine from what the
    /// harness's `machine.toml` entry sets ([`HarnessChange::Add`]).
    fn split(self) -> (HarnessChange, ChangeOpts, bool) {
        match self {
            Self::Rename { .. } | Self::Confirm { .. } => unreachable!("applied separately"),
            Self::Enable { name, opts } => (HarnessChange::Enable { name }, opts, false),
            Self::Disable { name, take, opts } => (HarnessChange::Disable { name }, opts, take.take_out),
            Self::Remove { name, take, opts } => (HarnessChange::Remove { name }, opts, take.take_out),
            Self::Add { name, preset, home, skills, instructions, format, mode, opts, .. } => {
                let instructions_format = format.map(|f| match f {
                    Format::Block => InstructionsFormat::Block,
                    Format::Rules => InstructionsFormat::Rules,
                });
                let mode = mode.map(|m| match m {
                    Mode::Symlink => LinkMode::Symlink,
                    Mode::Copy => LinkMode::Copy,
                });
                (
                    HarnessChange::Add { name, preset, home, skills, instructions, instructions_format, mode },
                    opts,
                    false,
                )
            }
        }
    }
}

/// The preset instances this process's environment points at, as the
/// engine derives them.
pub(crate) fn env_candidates(s: &Session) -> Result<Vec<HarnessCandidate>> {
    s.block(s.client.call::<ep::HarnessCandidates>((), &HarnessCandidatesRequest::from_env()))
}

/// What a candidate is, for a prompt or a message: `claude in ~/.claude_2,
/// from CLAUDE_CONFIG_DIR`.
pub(crate) fn describe(c: &HarnessCandidate) -> String {
    let kind = c.harness.kind.as_deref().unwrap_or_default();
    format!("{kind} in {}, from {}", c.harness.home.as_deref().unwrap_or_default(), c.var)
}

/// First-run setup outside `sk1ll setup` (`init`, `clone`):
/// the engine adds the candidates that overlap nothing, as setup takes up
/// the opt-in presets it finds.
pub(crate) fn adopt_candidates(s: &Session) -> Result<()> {
    let vars = HarnessCandidatesRequest::from_env().vars;
    let req = AdoptCandidatesRequest { vars, adopt: CandidateSelection::AllEligible };
    for adopted in s.block(s.client.adopt_candidates(&req))? {
        if let Some(line) = adopted_line(&adopted) {
            eprintln!("{line}");
        }
    }
    Ok(())
}

/// What became of a candidate first-run setup offered, unless the user
/// didn't keep it.
pub(crate) fn adopted_line(a: &AdoptedCandidate) -> Option<String> {
    let (name, what) = (&a.candidate.name, describe(&a.candidate));
    match &a.outcome {
        CandidateOutcome::Added => Some(format!("added harness {name} ({what})")),
        CandidateOutcome::Declined => None,
        CandidateOutcome::Skipped { warning: why } | CandidateOutcome::Refused { reason: why } => {
            Some(format!("{name} ({what}): not added: {why}"))
        }
    }
}

/// `sk1ll harnesses [--all] [<command>]`.
pub(crate) fn run(s: &Session, all: bool, command: Option<HarnessCmd>) -> Result<()> {
    let Some(command) = command else {
        let settings = s.block(s.client.call::<ep::HarnessSettings>((), &()))?;
        let effective = s.block(s.client.harnesses())?;
        let candidates = env_candidates(s)?;
        let listing = Listing {
            machine: &s.status.machine_id,
            config: &settings.path,
            effective,
            choices: settings.harnesses,
            candidates,
        };
        return list(&listing, all, &mut std::io::stdout());
    };
    if let HarnessCmd::Confirm { opts } = &command {
        return confirm_harnesses(s, opts);
    }
    if let HarnessCmd::Rename { old, new, replace, .. } = command {
        let request = sk1ll_core::harness_rename::RenameRequest { from: old, to: new, replace };
        let (from, to) = (request.from.clone(), request.to.clone());
        let renamed = s.block(s.client.call::<ep::RenameHarness>((), &request))?;
        print_routed_rules(&renamed.routed_rules, &from);
        println!("renamed harness {from} to {to}");
        for error in &renamed.update.errors {
            eprintln!("{error}");
        }
        if !renamed.update.errors.is_empty() {
            bail!("could not apply all placements");
        }
        return Ok(());
    }
    let settings = match &command {
        HarnessCmd::Enable { .. } => Some(s.block(s.client.call::<ep::HarnessSettings>((), &()))?),
        _ => None,
    };
    let copy_assignment_from = match &command {
        HarnessCmd::Add { copy_assignment_from, .. } => copy_assignment_from.clone(),
        _ => None,
    };
    let choices = settings.map(|s| s.harnesses).unwrap_or_default();
    let (mut change, opts, take_out) = command.split();
    // A candidate found in the environment is added as the instance it is.
    if let HarnessChange::Enable { name } = &change
        && !choices.iter().any(|c| c.name == *name)
        && let Some(c) = env_candidates(s)?.into_iter().find(|c| c.name == *name)
    {
        println!("adds {} ({})", c.name, describe(&c));
        change = c.change();
    }
    let view = |p: &PlacementView, placed: bool| Row {
        kind: p.kind.clone(),
        harness: p.harness.clone(),
        what: format!("{} {}", p.item, p.name),
        dest: p.dest.clone(),
        reason: p.reason.clone(),
        placed,
    };
    let mut req = HarnessChangeRequest { change, fingerprint: None, copy_assignment_from };
    let preview = s.block(s.client.preview_harness(&req))?;
    let rows: Vec<Row> =
        preview.placed.iter().map(|p| view(p, true)).chain(preview.sync.iter().map(|p| view(p, false))).collect();
    for warning in &preview.warnings {
        eprintln!("warning: {warning}");
    }
    if let Some(from) = &req.copy_assignment_from {
        let name = req.change.name();
        println!("first {name} gets {from}'s Assignment: both defaults and every toggle, replacing its own");
    }
    print_preview(&preview.path, &req.change, &rows, take_out);
    decide(&opts)?;
    req.fingerprint = Some(preview.fingerprint);
    if take_out {
        return take_out_and_apply(s, &req);
    }
    let applied = s.block(s.client.apply_harness(&req))?;
    for e in &applied.errors {
        eprintln!("error: {e}");
    }
    if !applied.errors.is_empty() {
        bail!("machine.toml changed, but {} failed", crate::plural(applied.errors.len(), "step", "steps"));
    }
    println!("harnesses in sync");
    Ok(())
}

/// `sk1ll harnesses confirm`: ends the review of a repo that came from
/// elsewhere, once the user has seen what goes where.
fn confirm_harnesses(s: &Session, opts: &ChangeOpts) -> Result<()> {
    if !s.status.repo_ready {
        bail!("this Machine has no skills repo yet");
    }
    if !s.status.review_harnesses {
        println!("nothing to confirm: this repo's content goes into your harnesses already");
        return Ok(());
    }
    let repo = s.block(s.client.repo(false))?;
    let count = |n, one: &str| crate::plural(n, one, &format!("{one}s"));
    println!(
        "{} and {} from {} go into:",
        count(repo.skills.len(), "skill"),
        count(repo.rules.len(), "rule"),
        s.status.repo.display()
    );
    for e in s.block(s.client.harnesses())? {
        println!("  {}", line(&e.name, &e.origin, &e.harness));
    }
    println!("turn one off first with `sk1ll harnesses disable`, or single items with `sk1ll assign`");
    decide(opts)?;
    s.block(s.client.call::<ep::ConfirmHarnesses>((), &()))?;
    println!("confirmed; `sk1ll status` shows what was placed");
    Ok(())
}

/// `--take-out`: the engine turns the items off and syncs, then makes the
/// change only if nothing it placed is left.
fn take_out_and_apply(s: &Session, req: &HarnessChangeRequest) -> Result<()> {
    let name = req.change.name();
    let done = s.block(s.client.take_out_harness(req))?;
    if !done.taken_out.is_empty() {
        println!("took out {} from {name}", crate::plural(done.taken_out.len(), "placed item", "placed items"));
    }
    for e in &done.errors {
        eprintln!("error: {e}");
    }
    if !done.applied {
        for p in &done.left {
            eprintln!("still placed: {} {} at {}", p.item, p.name, p.dest.display());
        }
        let why = match done.left.len() {
            0 => "see the errors above".to_string(),
            n => format!("{} still in {name}", crate::plural(n, "placed item is", "placed items are")),
        };
        bail!(
            "left machine.toml as it is: {why}. Its items stay off; fix what failed, then run `sk1ll harnesses {} \
             {name} --take-out` again",
            if matches!(req.change, HarnessChange::Remove { .. }) { "remove" } else { "disable" }
        );
    }
    if !done.errors.is_empty() {
        bail!("machine.toml changed, but {} failed", crate::plural(done.errors.len(), "step", "steps"));
    }
    println!("harnesses in sync");
    Ok(())
}

fn print_routed_rules(rules: &[String], old: &str) {
    if !rules.is_empty() {
        eprintln!("Rules still routed to {old}. Update their harnesses frontmatter: {}", rules.join(", "));
    }
}

/// What `sk1ll harnesses` lists.
struct Listing<'a> {
    machine: &'a str,
    config: &'a Path,
    /// The harnesses sync writes into.
    effective: Vec<HarnessView>,
    choices: Vec<HarnessChoice>,
    /// Preset instances the environment points at, not yet added.
    candidates: Vec<HarnessCandidate>,
}

/// The harnesses sync writes into; with `all`, also those it doesn't.
fn list(listing: &Listing, all: bool, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "machine {} ({})", listing.machine, listing.config.display())?;
    for e in &listing.effective {
        writeln!(out, "{}", line(&e.name, &e.origin, &e.harness))?;
    }
    let choices = &listing.choices;
    let available: Vec<_> = choices.iter().filter(|c| c.available && (c.installed || c.enabled)).collect();
    let candidates = &listing.candidates;
    if !all {
        if !available.is_empty() {
            let names = available.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
            eprintln!("presets available, off until enabled: {names} (see `sk1ll harnesses --all`)");
        }
        if !candidates.is_empty() {
            let names = candidates.iter().map(|c| format!("{} ({})", c.name, c.var)).collect::<Vec<_>>().join(", ");
            eprintln!(
                "config directories found in the environment, off until enabled: {names} (see `sk1ll harnesses --all`)"
            );
        }
        return Ok(());
    }
    for c in choices.iter().filter(|c| !c.enabled) {
        let state = match (c.installed, c.available) {
            (false, _) => "not found",
            (true, true) => "available",
            (true, false) => "disabled",
        };
        writeln!(out, "{}", line(&c.name, state, &c.harness))?;
    }
    for c in candidates {
        writeln!(out, "{}", line(&c.name, "found", &c.harness))?;
    }
    for c in &available {
        let what = if c.enabled { "can also sync its skills directory" } else { "is an opt-in preset" };
        writeln!(out, "note: {} {what}, off until `sk1ll harnesses enable {}` (which previews it)", c.name, c.name)?;
    }
    for c in candidates {
        match &c.warning {
            Some(warning) => writeln!(out, "note: {} is {}; it {warning}, so it isn't offered", c.name, describe(c))?,
            None => writeln!(
                out,
                "note: {} is {}, off until `sk1ll harnesses enable {}` (which previews it)",
                c.name,
                describe(c),
                c.name
            )?,
        }
    }
    Ok(())
}

pub(crate) fn line(name: &str, origin: &str, h: &Harness) -> String {
    let mode = match h.mode {
        LinkMode::Symlink => "symlink",
        LinkMode::Copy => "copy",
    };
    let format = match h.instructions_format {
        InstructionsFormat::Block => "block",
        InstructionsFormat::Rules => "rules",
    };
    let skills = h.skills.as_deref().map(|s| format!("skills {s} ({mode})")).unwrap_or_default();
    let instr = h.instructions.as_deref().map(|i| format!("instructions {i} ({format})"));
    // A preset instance, or a preset moved to another config directory: of what, and where.
    let default_home =
        h.kind.as_deref().and_then(|k| sk1ll_core::machine::preset_instance(k, None)).and_then(|p| p.home);
    let of = match (h.kind.as_deref(), h.home.as_deref()) {
        (Some(kind), Some(home)) if kind != name => format!("  [{kind} in {home}]"),
        (Some(_), Some(home)) if Some(home) != default_home.as_deref() => format!("  [in {home}]"),
        _ => String::new(),
    };
    format!("{name:<10} {origin:<9} {skills:<40} {}{of}", instr.unwrap_or_default())
}

/// One line of a preview: `kind` is `create`, `update`, `remove` or `conflict`.
struct Row {
    kind: String,
    harness: String,
    what: String,
    dest: PathBuf,
    reason: Option<String>,
    /// Placed where the change stops syncing, rather than what sync does next.
    placed: bool,
}

fn print_rows(rows: &[&Row]) {
    for r in rows {
        let sym = match r.kind.as_str() {
            "create" => "+",
            "update" => "~",
            "remove" => "-",
            _ => "!",
        };
        let reason = r.reason.as_deref().map(|r| format!("  ({r})")).unwrap_or_default();
        println!("  {sym} {:<10} {:<24} {}{reason}", r.harness, r.what, r.dest.display());
    }
}

fn print_preview(config: &Path, change: &HarnessChange, rows: &[Row], take_out: bool) {
    println!("changes {}", config.display());
    let placed: Vec<_> = rows.iter().filter(|r| r.placed).collect();
    let (managed, edited): (Vec<&Row>, Vec<&Row>) = placed.iter().partition(|r| r.kind == "remove");
    if take_out {
        let name = change.name();
        if !managed.is_empty() {
            println!(
                "first {name}'s items are turned off and sync takes out what sk1ll placed there (into recovery, as \
                 any removal):"
            );
            print_rows(&managed);
        }
        if !edited.is_empty() {
            println!("edited by hand, so it stays there, no longer managed:");
            print_rows(&edited);
        }
        if !placed.is_empty() {
            println!("the change is made only once that is done");
        }
    } else if !placed.is_empty() {
        println!("sk1ll placed this where the harness stops syncing; it stays there, no longer managed:");
        print_rows(&placed);
        if !managed.is_empty() {
            let name = change.name();
            let verb = if matches!(change, HarnessChange::Remove { .. }) { "remove" } else { "disable" };
            println!("to take it out instead, cancel and run `sk1ll harnesses {verb} {name} --take-out`");
        }
    }
    let sync: Vec<_> = rows.iter().filter(|r| !r.placed).collect();
    if !sync.is_empty() {
        println!("then sync does:");
        print_rows(&sync);
    }
}

/// Confirms the change.
fn decide(opts: &ChangeOpts) -> Result<()> {
    if opts.yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        bail!("not a terminal: pass --yes to make this change");
    }
    if !confirm("make this change?")? {
        bail!("aborted");
    }
    Ok(())
}
