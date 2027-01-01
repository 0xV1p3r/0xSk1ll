//! `sk1ll config`: this Machine's configuration, exported to a file and
//! restored from one. The engine makes the text and the changes; the file is
//! read and written here. The app's own preferences are the app's: an export
//! made here has none, and a restore leaves them out.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use sk1ll_core::HarnessChoice;
use sk1ll_core::assignment::ToggleKind;
use sk1ll_core::portable::{MAX_BYTES, Request, read_file, write_file};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AssignmentRestore, ExportConfigRequest, HarnessEffect, HarnessRestore, LibraryRestore, PathMapping,
    RestoreConfigPreview, RestoreConfigRequest, RestoreParts, RestoredMark, Switched,
};

use crate::session::Session;
use crate::{confirm, names_only, plural, terminal_text};

#[derive(Subcommand)]
pub(crate) enum ConfigCmd {
    /// Write this Machine's Harnesses, Assignment, notification setting and Library marks to a file (default: stdout)
    #[command(after_help = "The file has no credentials, and nothing of this Machine's name, links or backup.")]
    Export {
        file: Option<PathBuf>,
        /// Replace the file if it exists
        #[arg(long, requires = "file")]
        force: bool,
    },
    /// Restore a file `config export` or the app made, after showing what it changes
    #[command(after_help = "Examples:\n  sk1ll config restore laptop.toml --dry-run\n  \
                            sk1ll config restore laptop.toml --only assignment\n  \
                            sk1ll config restore laptop.toml --map /mnt/data=~/data")]
    Restore {
        /// The file, or `-` for stdin
        file: PathBuf,
        /// Take paths at or inside FROM to be at TO on this Machine; can be repeated
        #[arg(long, value_name = "FROM=TO", value_parser = mapping)]
        map: Vec<PathMapping>,
        /// Restore only these parts; can be repeated (default: all)
        #[arg(long, value_enum, value_delimiter = ',')]
        only: Vec<Part>,
        /// Show what it would change, and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Don't ask for confirmation
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Part {
    Harnesses,
    Assignment,
    Notifications,
    /// Favorites, pins and saved searches
    Library,
}

impl ConfigCmd {
    /// An export records that it was made, so it isn't one.
    pub(crate) fn only_reads(&self) -> bool {
        matches!(self, Self::Restore { dry_run: true, .. })
    }
}

/// A shell expands `~` only at the start of a word, so `/x=~/y` arrives as
/// written; the engine knows what it means.
fn mapping(text: &str) -> Result<PathMapping, String> {
    match text.split_once('=') {
        Some((from, to)) if !from.is_empty() && !to.is_empty() => Ok(PathMapping { from: from.into(), to: to.into() }),
        _ => Err("expected FROM=TO, e.g. /mnt/data=~/data".into()),
    }
}

pub(crate) fn run(s: &Session, command: ConfigCmd) -> Result<()> {
    match command {
        ConfigCmd::Export { file, force } => export(s, file.as_deref().filter(|f| *f != Path::new("-")), force),
        ConfigCmd::Restore { file, map, only, dry_run, yes } => {
            let part = |part| only.is_empty() || only.contains(&part);
            let parts = RestoreParts {
                harnesses: part(Part::Harnesses),
                assignment: part(Part::Assignment),
                notifications: part(Part::Notifications),
                library: part(Part::Library),
            };
            let request = Request { document: read(&file)?, parts, mappings: map };
            restore(s, request, dry_run, yes)
        }
    }
}

fn export(s: &Session, file: Option<&Path>, force: bool) -> Result<()> {
    if let Some(file) = file.filter(|file| !force && file.symlink_metadata().is_ok()) {
        bail!("{} exists already; pass --force to replace it", file.display());
    }
    let exported = s.block(s.client.call::<ep::ExportConfig>((), &ExportConfigRequest::default()))?;
    match file {
        Some(file) => {
            write_file(file, &exported.text, force)?;
            println!("wrote {}", file.display());
        }
        None => print!("{}", exported.text),
    }
    for warning in &exported.warnings {
        eprintln!("warning: {}", terminal_text(warning));
    }
    eprintln!(
        "the app's preferences (theme, sidebar, editor, update check) are left out; export in the app to have them"
    );
    Ok(())
}

fn read(file: &Path) -> Result<String> {
    if file != Path::new("-") {
        return Ok(read_file(file)?);
    }
    let mut text = String::new();
    // One byte more than fits: the engine says it is too large.
    std::io::stdin().lock().take(MAX_BYTES as u64 + 1).read_to_string(&mut text).context("reading stdin")?;
    Ok(text)
}

fn restore(s: &Session, request: Request, dry_run: bool, yes: bool) -> Result<()> {
    let mut req = RestoreConfigRequest { request, fingerprint: None };
    let preview = s.block(s.client.call::<ep::PreviewRestoreConfig>((), &req))?;
    let changes = print_preview(s, &preview, req.request.parts);
    let problems = preview.problems.len() + preview.harnesses.iter().filter(|h| h.problem.is_some()).count();
    if problems > 0 {
        bail!(
            "nothing was restored: {} to solve first (map a path with --map, leave a part out with --only, or edit the file)",
            plural(problems, "problem", "problems")
        );
    }
    if !changes {
        println!("nothing to change: this Machine is configured like that already");
        return Ok(());
    }
    if dry_run {
        return Ok(());
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("not a terminal: pass --yes to restore this");
        }
        if !confirm("restore this?")? {
            bail!("aborted");
        }
    }
    req.fingerprint = Some(preview.fingerprint);
    let done = s.block(s.client.call::<ep::RestoreConfig>((), &req))?;
    for e in &done.errors {
        eprintln!("error: {}", terminal_text(e));
    }
    if let Some(previous) = &done.previous {
        println!("machine.toml as it was before is in {}", previous.display());
    }
    if !done.complete {
        let off = match done.paused.as_slice() {
            [] => String::new(),
            names => format!("; off until then: {}", names.join(", ")),
        };
        bail!("the restore stopped half-way{off}. Run it again to finish it");
    }
    if !done.errors.is_empty() {
        bail!("the configuration is restored, but {} failed", plural(done.errors.len(), "step", "steps"));
    }
    println!("configuration restored");
    Ok(())
}

/// Prints what a restore does; whether it changes anything.
fn print_preview(s: &Session, p: &RestoreConfigPreview, parts: RestoreParts) -> bool {
    for warning in &p.warnings {
        eprintln!("warning: {}", terminal_text(warning));
    }
    for problem in &p.problems {
        eprintln!("problem: {}", terminal_text(problem));
    }
    if p.app.is_some() {
        eprintln!("the app's preferences in this file are left out; restore them in the app, in Settings");
    }
    let mut changes = p.unfinished;
    if parts.harnesses && !p.harnesses.is_empty() {
        println!("Harnesses in {}:", p.path.display());
        for h in &p.harnesses {
            changes |= h.problem.is_none() && h.effect != HarnessEffect::Unchanged;
            print_harness(h);
        }
        if !p.kept.is_empty() {
            println!("not in the file, so left as they are: {}", p.kept.join(", "));
        }
    }
    if parts.harnesses && !p.not_detected.is_empty() {
        let names = p.not_detected.iter().map(|name| terminal_text(name)).collect::<Vec<_>>().join(", ");
        println!("on where the file comes from, because they were found there, and not here: {names}");
    }
    for path in &p.paths {
        let now = if path.to == path.from { String::new() } else { format!(" -> {}", path.to) };
        let what = if path.exists { "exists here" } else { "doesn't exist here" };
        let hint = match &path.suggested {
            Some(to) => format!("; try --map {}={to}", path.from),
            None => String::new(),
        };
        println!("path {}{now}: {what}{hint}", path.from);
    }
    if let Some(assignment) = &p.assignment {
        changes |= assignment.changed;
        print_assignment(assignment);
    }
    if let Some(Switched { after, .. }) = p.notifications {
        changes = true;
        println!("notifications: turned {}", on_off(after));
    }
    if let Some(library) = &p.library {
        changes |= library.changes();
        print_library(library);
    }
    if !p.placed.is_empty() {
        println!("sk1ll placed this where a Harness stops syncing; it stays there, no longer managed:");
        for placed in &p.placed {
            println!("  {:<10} {} {}  {}", placed.harness, placed.item, placed.name, placed.dest.display());
        }
    }
    if !p.sync.is_empty() {
        println!("then sync does:");
        crate::print_plan(s, &p.sync, "");
    }
    changes
}

fn print_harness(h: &HarnessRestore) {
    let effect = match h.effect {
        HarnessEffect::Added => "added",
        HarnessEffect::Changed => "changed",
        HarnessEffect::Enabled => "turned on",
        HarnessEffect::Disabled => "turned off",
        HarnessEffect::Unchanged => "unchanged",
    };
    if let Some(problem) = &h.problem {
        println!("  {}: can't be restored: {}", terminal_text(&h.name), terminal_text(problem));
        return;
    }
    println!("  {}: {effect}", h.name);
    if h.effect == HarnessEffect::Unchanged {
        return;
    }
    for (when, choice) in [("before", &h.before), ("after", &h.after)] {
        if let Some(HarnessChoice { name, enabled, harness, .. }) = choice {
            println!("    {when:<6} {}", crate::harnesses::line(name, on_off(*enabled), harness));
        }
    }
}

fn print_assignment(a: &AssignmentRestore) {
    if a.changed {
        println!("Assignment:");
    }
    if let Some(Switched { after, .. }) = a.new_harnesses_default {
        println!("  a Harness without an Assignment starts with everything {}", on_off(after));
    }
    for h in &a.harnesses {
        let mut what = Vec::new();
        for (kind, default) in [("skills", h.new_skills_default), ("rules", h.new_rules_default)] {
            if let Some(Switched { after, .. }) = default {
                what.push(format!("new {kind} {}", on_off(after)));
            }
        }
        for c in &h.collections {
            let name = c.name.as_ref().or_else(|| {
                let missing = a.missing.iter().find(|m| m.kind == ToggleKind::Collection && m.id == c.id)?;
                missing.name.as_ref()
            });
            let name = name.map_or_else(|| c.id.to_string(), ToString::to_string);
            what.push(format!("collection {} {}", terminal_text(&name), c.after.map_or("not set any more", on_off)));
        }
        for (items, on) in [(&h.on, true), (&h.off, false)] {
            if !items.is_empty() {
                what.push(format!("{} {}", on_off(on), names_only(items)));
            }
        }
        let absent = if h.synced { "" } else { " (not synced into here; kept for when it is)" };
        println!("  {}: {}{absent}", h.harness, what.join("; "));
    }
    if !a.missing.is_empty() {
        println!("  toggles kept for what this repo doesn't have:");
        for item in &a.missing {
            let kind = if item.kind == ToggleKind::Collection { "collection " } else { "" };
            println!("    {kind}{}", terminal_text(&item.name.clone().unwrap_or_else(|| item.id.to_string())));
        }
    }
}

fn print_library(l: &LibraryRestore) {
    if l.changes() {
        println!("Library, added to what this Machine has:");
    }
    for (what, marks) in [("favorites", &l.favorites), ("pinned", &l.pins)] {
        if marks.is_empty() {
            continue;
        }
        let name = |mark: &RestoredMark| match (&mark.item, &mark.name) {
            (Some(item), _) => item.name().to_string(),
            (None, name) => format!("{} (not in this repo)", name.clone().unwrap_or_else(|| mark.id.to_string())),
        };
        println!("  {what}: {}", terminal_text(&marks.iter().map(name).collect::<Vec<_>>().join(", ")));
    }
    for (what, names) in [("saved searches", &l.searches), ("saved searches replaced", &l.replaced)] {
        if !names.is_empty() {
            println!("  {what}: {}", terminal_text(&names.join(", ")));
        }
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}
