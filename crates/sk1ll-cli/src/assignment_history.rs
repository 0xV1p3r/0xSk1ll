//! `sk1ll assignments`: the Assignment's history and snapshots.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use clap::Subcommand;
use sk1ll_core::ItemId;
use sk1ll_core::assignment::ToggleKind;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AssignedItem, AssignmentChangeView, AssignmentComparison, AssignmentHistoryQuery, AssignmentOrigin,
    AssignmentPoint, AssignmentRestorePreview, AssignmentToggle, CompareAssignmentsRequest, DefaultChange,
    DeleteNamedAssignment, HarnessComparison, NamedAssignment, RenameNamedAssignment, RestoreAssignmentRequest,
    RestoreTarget, SaveNamedAssignment,
};

use crate::session::{Session, since, utc};
use crate::{answer, confirm, plural, print_plan, terminal_text};

const POINTS: &str = "Points: a revision, a snapshot's name, or now. For a snapshot whose name is a number or \
                      `now`, write snapshot:<name>.";

#[derive(Subcommand)]
pub(crate) enum AssignmentsCmd {
    /// List the recorded changes, newest first
    History {
        #[arg(long, value_name = "N", default_value_t = 20, value_parser = clap::value_parser!(u16).range(1..=200))]
        limit: u16,
        /// Only changes older than this revision
        #[arg(long, value_name = "REVISION")]
        before: Option<u64>,
        /// Only changes made this way
        #[arg(long, value_parser = ["local", "hand-edit", "peer", "undo", "restore", "machine-config", "unknown"])]
        origin: Option<String>,
        /// Only changes of this harness, under its earlier names too
        #[arg(long)]
        harness: Option<String>,
        /// Only changes of this item and the collections it is in now, or of one collection: skill:<name>,
        /// rule:<name>, collection:<name> or an ID
        #[arg(long)]
        item: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show what one change changed
    Show {
        /// The revision it made
        revision: u64,
        #[arg(long)]
        json: bool,
    },
    /// Compare the Assignment at two points
    #[command(after_help = POINTS)]
    Diff {
        from: String,
        #[arg(default_value = "now")]
        to: String,
        #[arg(long)]
        json: bool,
    },
    /// Take back what one change changed, and leave the rest as it is now
    ///
    /// An undo is a change too, so undoing it brings the change back.
    Undo {
        /// The revision the change made (default: the latest change)
        revision: Option<u64>,
        /// Take back toggles that were changed again since, too
        #[arg(long)]
        include_changed: bool,
        #[command(flatten)]
        opts: RestoreOpts,
    },
    /// Go back to the whole Assignment of a revision or a snapshot
    #[command(after_help = POINTS)]
    Restore {
        #[arg(value_name = "REVISION|SNAPSHOT")]
        point: String,
        #[command(flatten)]
        opts: RestoreOpts,
    },
    /// Keep an Assignment under a name
    Snapshot {
        #[command(subcommand)]
        command: SnapshotCmd,
    },
}

#[derive(clap::Args)]
pub(crate) struct RestoreOpts {
    /// Show what it would do and change nothing
    #[arg(long)]
    dry_run: bool,
    /// Don't ask
    #[arg(long, short, conflicts_with = "dry_run")]
    yes: bool,
    /// Print the preview as JSON
    #[arg(long, requires = "dry_run")]
    json: bool,
}

#[derive(Subcommand)]
pub(crate) enum SnapshotCmd {
    /// Save the Assignment as it is now, or as a revision left it
    Save {
        name: String,
        #[arg(long)]
        revision: Option<u64>,
    },
    /// List the snapshots, newest first
    List {
        #[arg(long)]
        json: bool,
    },
    /// Rename a snapshot
    Rename { name: String, to: String },
    /// Delete a snapshot; the Assignment stays as it is
    Delete {
        name: String,
        /// Don't ask
        #[arg(long, short)]
        yes: bool,
    },
}

impl AssignmentsCmd {
    pub(crate) fn reads_only(&self) -> bool {
        match self {
            Self::History { .. } | Self::Show { .. } | Self::Diff { .. } => true,
            Self::Undo { opts, .. } | Self::Restore { opts, .. } => opts.dry_run,
            Self::Snapshot { command } => matches!(command, SnapshotCmd::List { .. }),
        }
    }
}

pub(crate) fn run(s: &Session, command: AssignmentsCmd) -> Result<()> {
    let c = &s.client;
    match command {
        AssignmentsCmd::History { limit, before, origin, harness, item, json } => {
            let origin = origin.map(|origin| serde_json::from_value(origin.replace('-', "_").into())).transpose()?;
            let query = AssignmentHistoryQuery { before, limit: Some(limit.into()), origin, harness, item };
            let page = answer(s.block(c.call::<ep::AssignmentHistory>(&query, &())))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&page)?);
                return Ok(());
            }
            if let Some(problem) = &page.problem {
                eprintln!("warning: {}", terminal_text(problem));
            }
            if page.changes.is_empty() {
                println!("no such change is recorded");
            }
            page.changes.iter().for_each(print_change);
            if let Some(last) = page.changes.last().filter(|_| page.more) {
                println!("older ones: `--before {}`", last.revision);
            }
        }
        AssignmentsCmd::Show { revision, json } => {
            let details = answer(s.block(c.call::<ep::AssignmentChange>(&revision.to_string(), &())))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&details)?);
                return Ok(());
            }
            print_change(&details.change);
            println!("  recorded {}", utc(details.change.at));
            match &details.comparison {
                Some(comparison) => print_comparison(comparison),
                None if details.change.previous.is_none() => println!("  there is nothing recorded before it"),
                None => println!("  the Assignment before or after it could not be read"),
            }
        }
        AssignmentsCmd::Diff { from, to, json } => {
            let request = CompareAssignmentsRequest { from: point(&from), to: point(&to) };
            let comparison = answer(s.block(c.call::<ep::CompareAssignments>((), &request)))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&comparison)?);
            } else {
                print_comparison(&comparison);
            }
        }
        AssignmentsCmd::Undo { revision, include_changed, opts } => {
            let revision = match revision {
                Some(revision) => revision,
                None => {
                    let query = AssignmentHistoryQuery { limit: Some(1), ..Default::default() };
                    let page = answer(s.block(c.call::<ep::AssignmentHistory>(&query, &())))?;
                    match page.changes.first() {
                        Some(change) if change.previous.is_some() => change.revision,
                        _ => bail!("no change of the Assignment is recorded yet"),
                    }
                }
            };
            restore(s, RestoreTarget::Undo { revision }, include_changed, &opts)?;
        }
        AssignmentsCmd::Restore { point: text, opts } => {
            let target = match point(&text) {
                AssignmentPoint::Now => bail!("the Assignment is as it is now already; give a revision or a snapshot"),
                AssignmentPoint::Revision { revision } => RestoreTarget::Revision { revision },
                AssignmentPoint::Snapshot { name } => RestoreTarget::Snapshot { name },
            };
            restore(s, target, false, &opts)?;
        }
        AssignmentsCmd::Snapshot { command } => snapshot(s, command)?,
    }
    Ok(())
}

fn snapshot(s: &Session, command: SnapshotCmd) -> Result<()> {
    let c = &s.client;
    match command {
        SnapshotCmd::Save { name, revision } => {
            let from = revision.map_or(AssignmentPoint::Now, |revision| AssignmentPoint::Revision { revision });
            let saved = answer(s.block(c.call::<ep::SaveNamedAssignment>((), &SaveNamedAssignment { name, from })))?;
            if let Some(NamedAssignment { name, revision, .. }) = saved.first() {
                println!("saved revision {revision} as `{}`", terminal_text(name));
            }
        }
        SnapshotCmd::List { json } => {
            let snapshots = answer(s.block(c.call::<ep::NamedAssignments>((), &())))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&snapshots)?);
            } else if snapshots.is_empty() {
                println!("no Assignment snapshots; `sk1ll assignments snapshot save <name>` makes one");
            } else {
                for NamedAssignment { name, at, revision } in &snapshots {
                    println!("{:<24} revision {revision}, saved {}", terminal_text(name), since(*at));
                }
            }
        }
        SnapshotCmd::Rename { name, to } => {
            answer(s.block(c.call::<ep::RenameNamedAssignment>((), &RenameNamedAssignment { name, to })))?;
            println!("renamed");
        }
        SnapshotCmd::Delete { name, yes } => {
            if !yes && !std::io::stdin().is_terminal() {
                bail!("deleting a snapshot requires terminal confirmation or `--yes`");
            }
            let question = format!("delete the Assignment snapshot `{}` for good?", terminal_text(&name));
            if !yes && !confirm(&question)? {
                bail!("deleted nothing");
            }
            answer(s.block(c.call::<ep::DeleteNamedAssignment>((), &DeleteNamedAssignment { name })))?;
            println!("deleted; the Assignment is as it was");
        }
    }
    Ok(())
}

fn point(text: &str) -> AssignmentPoint {
    if let Some(name) = text.strip_prefix("snapshot:") {
        return AssignmentPoint::Snapshot { name: name.into() };
    }
    match text.parse() {
        Ok(revision) => AssignmentPoint::Revision { revision },
        Err(_) if text == "now" => AssignmentPoint::Now,
        Err(_) => AssignmentPoint::Snapshot { name: text.into() },
    }
}

fn restore(s: &Session, target: RestoreTarget, include_changed: bool, opts: &RestoreOpts) -> Result<()> {
    let preview =
        |req: &RestoreAssignmentRequest| answer(s.block(s.client.call::<ep::PreviewAssignmentRestore>((), req)));
    let mut req = RestoreAssignmentRequest { target, include: Vec::new(), fingerprint: None };
    let mut shown = preview(&req)?;
    if include_changed && !shown.changed_since.is_empty() {
        let toggles = shown.changed_since.iter();
        req.include = toggles
            .map(|c| AssignmentToggle { harness: c.harness.clone(), kind: c.kind, id: c.item.id.clone() })
            .collect();
        shown = preview(&req)?;
    }
    if opts.json {
        println!("{}", serde_json::to_string_pretty(&shown)?);
        return Ok(());
    }
    print_preview(s, &shown);
    let changes = &shown.changes;
    if opts.dry_run || (changes.harnesses.is_empty() && changes.new_harnesses_default.is_none()) {
        return Ok(());
    }
    if !opts.yes {
        if !std::io::stdin().is_terminal() {
            bail!("changing the Assignment requires terminal confirmation or `--yes`");
        }
        if !confirm("change the Assignment so?")? {
            bail!("changed nothing");
        }
    }
    req.fingerprint = Some(shown.fingerprint);
    let update = answer(s.block(s.client.call::<ep::RestoreAssignment>((), &req)))?;
    println!("the Assignment is at revision {}; `sk1ll assignments undo` takes this back", update.revision);
    for error in &update.errors {
        eprintln!("error: {}", terminal_text(error));
    }
    if !update.errors.is_empty() {
        bail!("the Assignment is saved, but not all of it could be synced");
    }
    Ok(())
}

fn print_preview(s: &Session, preview: &AssignmentRestorePreview) {
    print_comparison(&preview.changes);
    for since in &preview.changed_since {
        let what = if since.included { "goes back too" } else { "left alone; `--include-changed` takes it back too" };
        let item = match since.kind {
            ToggleKind::Collection => collection(since.collection.as_deref(), &since.item.id),
            kind => item(&since.item, kind),
        };
        let line = format!("changed since: {item} in {} is {} now, {what}", since.harness, toggle(since.now));
        println!("{}", terminal_text(&line));
    }
    if !preview.new_harnesses.is_empty() {
        let line = format!("it has nothing for {}: the default for new harnesses", preview.new_harnesses.join(", "));
        println!("{}", terminal_text(&line));
    }
    match &preview.placements {
        Some(placements) if !placements.is_empty() => {
            println!("the sync after it:");
            print_plan(s, placements, "");
        }
        Some(_) => {}
        None => println!("what the sync after it does can't be told now; see `sk1ll status`"),
    }
}

/// `12  3h ago   this Machine            agent: skill:pdf and 2 more`
fn print_change(change: &AssignmentChangeView) {
    let origin = match &change.origin {
        Some(AssignmentOrigin::Local) => "this Machine".to_string(),
        Some(AssignmentOrigin::HandEdit) => "edited by hand".into(),
        Some(AssignmentOrigin::Peer { machine }) => format!("linked Machine {}", machine.name),
        Some(AssignmentOrigin::Undo { revision }) => format!("undo of {revision}"),
        Some(AssignmentOrigin::Restore) => "restore".into(),
        Some(AssignmentOrigin::MachineConfig) => "configuration file".into(),
        None if change.previous.is_none() => "the history starts".into(),
        None => "unknown origin".into(),
    };
    let what = match &change.renamed {
        Some(renamed) => format!("harness {} renamed to {}", renamed.from, renamed.to),
        None if !change.complete => "what it changed could not be read".into(),
        None if change.previous.is_none() => String::new(),
        None => {
            let harnesses =
                if change.harnesses.is_empty() { "new harnesses".into() } else { change.harnesses.join(", ") };
            let collections = change.collections.iter().map(|c| collection(c.name.as_deref(), &c.id));
            let items = change.items.iter().map(|i| i.item.as_ref().map_or(i.id.to_string(), ToString::to_string));
            let names: Vec<_> = collections.chain(items).collect();
            format!("{harnesses}: {} {}", plural(change.values, "value", "values"), names.join(", "))
        }
    };
    let line = format!("{:>5}  {:<9} {origin:<24} {what}", change.revision, since(change.at));
    println!("{}", terminal_text(line.trim_end()));
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A toggle, or a collection's setting. Without one, an item follows its
/// collections or the default, and a collection decides nothing.
fn toggle(value: Option<bool>) -> &'static str {
    value.map_or("not set", on_off)
}

/// A collection by its name, or its ID if the repo has none by it now.
fn collection(name: Option<&str>, id: &ItemId) -> String {
    name.map_or_else(|| format!("unknown collection {id}"), |name| format!("collection:{name}"))
}

/// An item by its name, or its ID if none has it.
fn item(item: &AssignedItem, kind: ToggleKind) -> String {
    let kind = if kind == ToggleKind::Rule { "rule" } else { "skill" };
    item.item.as_ref().map_or_else(|| format!("unknown {kind} {}", item.id), ToString::to_string)
}

fn print_comparison(comparison: &AssignmentComparison) {
    let line = |text: String| println!("{}", terminal_text(&text));
    let default = |what: &str, change: Option<DefaultChange>| {
        if let Some(DefaultChange { before, after }) = change {
            println!("  {what}: {} -> {}", on_off(before), on_off(after));
        }
    };
    for renamed in &comparison.renamed {
        line(format!("harness {} was called {}", renamed.to, renamed.from));
    }
    if comparison.harnesses.is_empty() && comparison.new_harnesses_default.is_none() {
        println!("no difference");
    }
    default("harnesses without an Assignment of their own", comparison.new_harnesses_default);
    for harness in &comparison.harnesses {
        let note = if harness.here { "" } else { " (sk1ll doesn't sync into it now)" };
        line(format!("{}{note}", harness.harness));
        match (harness.own_before, harness.own_after) {
            (true, false) => println!("  follows the default for new harnesses again"),
            (false, true) => println!("  gets an Assignment of its own"),
            _ => {}
        }
        default("new skills", harness.new_skills_default);
        default("new rules", harness.new_rules_default);
        for c in &harness.collections {
            let name = collection(c.name.as_deref(), &c.id);
            line(format!("  {name}: {} -> {}", toggle(c.before), toggle(c.after)));
        }
        for i in &harness.items {
            let effect = if i.on_before == i.on_after { "stays" } else { "is then" };
            let toggles = match i.before == i.after {
                true => {
                    let rule = i.kind == ToggleKind::Rule;
                    let default = if rule { harness.new_rules_default } else { harness.new_skills_default };
                    match (harness.collections.is_empty(), default.is_some()) {
                        (true, _) => "follows the default",
                        (false, false) => "follows its collections",
                        (false, true) => "follows its collections or the default",
                    }
                    .into()
                }
                false => format!("{} -> {}", toggle(i.before), toggle(i.after)),
            };
            line(format!("  {}: {toggles} ({effect} {})", item(&i.item, i.kind), on_off(i.on_after)));
        }
    }
    let moved = |h: &HarnessComparison| !h.collections.is_empty() && h.items.iter().any(|i| i.before == i.after);
    if comparison.harnesses.iter().any(moved) {
        println!("what a collection holds is not recorded: these are its items as they are now");
    }
}
