//! `sk1ll recover`: recovered content, by operation.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Args;
use sk1ll_core::recovery::{Destination, DiscardPlan, Listed, Reason, RestorePlan, RestoreStep, State, Usage};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    DiscardReviewed, ExportRecovered, RecoveryGroup, RecoveryGroups, RecoveryQuery, RecoverySelection, RestoreRecovered,
};

use crate::session::{self, Session};
use crate::{confirm, plural, print_recovered, terminal_text};

#[derive(Args, Debug)]
pub(crate) struct ListArgs {
    /// Also print where each entry's content was and where it is kept
    #[arg(long)]
    pub(crate) paths: bool,
    /// List by the operation that set the entries aside, newest first, as every option below does
    #[arg(long)]
    groups: bool,
    /// Only the group with this id
    #[arg(long, value_name = "ID")]
    group: Option<String>,
    /// Only what this set aside
    #[arg(long, value_name = "REASON", value_parser = REASONS.map(|(name, _, _)| name))]
    reason: Option<String>,
    /// Only this item's entries, also from before it was renamed: `kind:name`, a name or an Item ID
    #[arg(long, value_name = "ITEM")]
    item: Option<String>,
    /// Only what was set aside since a date (2026-01-31) or for an age (12h, 7d, 2w)
    #[arg(long, value_name = "WHEN")]
    since: Option<String>,
    /// Only what was set aside up to and including a date, or before an age
    #[arg(long, value_name = "WHEN")]
    until: Option<String>,
    /// Only entries that need your decision
    #[arg(long)]
    changed: bool,
    /// Also print what each entry takes on disk
    #[arg(long)]
    sizes: bool,
    /// Print JSON
    #[arg(long)]
    json: bool,
}

impl ListArgs {
    /// The plain listing, as it was before there were groups.
    pub(crate) fn plain(&self) -> bool {
        let filtered = [&self.group, &self.reason, &self.item, &self.since, &self.until].iter().any(|f| f.is_some());
        !(self.groups || filtered || self.changed || self.sizes || self.json)
    }
}

/// Which entries a command acts on.
#[derive(Args, Debug)]
pub(crate) struct Selection {
    /// The entries' ids, as `sk1ll recover list` or `sk1ll conflicts` prints them
    #[arg(value_name = "ID", required_unless_present_any = ["group", "all"])]
    ids: Vec<String>,
    /// Every entry of this group, as `sk1ll recover list --groups` prints it (repeatable)
    #[arg(long, value_name = "ID")]
    group: Vec<String>,
}

impl Selection {
    fn request(self, all: bool) -> RecoverySelection {
        RecoverySelection { ids: self.ids, groups: self.group, all }
    }

    fn one(&self) -> Option<&str> {
        match (&self.ids[..], &self.group[..]) {
            ([id], []) => Some(id),
            _ => None,
        }
    }
}

#[derive(Args, Debug)]
pub(crate) struct AdoptArgs {
    #[command(flatten)]
    select: Selection,
    /// Every entry
    #[arg(long, conflicts_with_all = ["ids", "group"])]
    all: bool,
    /// Print where each entry would go and change nothing
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Don't ask
    #[arg(long)]
    yes: bool,
}

impl AdoptArgs {
    /// The one entry of `recover adopt ID`, which goes in without a preview.
    pub(crate) fn single(&self) -> Option<&str> {
        self.select.one().filter(|_| !self.dry_run && !self.yes)
    }
}

#[derive(Args, Debug)]
pub(crate) struct DiscardArgs {
    #[command(flatten)]
    select: Selection,
    /// Discard every entry, after listing them and asking
    #[arg(long, conflicts_with_all = ["ids", "group"])]
    all: bool,
    /// Print what would be deleted and change nothing
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Don't ask. Entries that may hold a change that exists nowhere else also need `--include-changed`
    /// (not with `--all`)
    #[arg(long)]
    pub(crate) yes: bool,
    /// With `--yes`, also delete entries that may hold a change that exists nowhere else
    #[arg(long, requires = "yes")]
    include_changed: bool,
}

impl DiscardArgs {
    /// The one entry of `recover discard ID`, which goes without asking.
    pub(crate) fn single(&self) -> Option<&str> {
        self.select.one().filter(|_| !self.dry_run && !self.yes)
    }

    /// `recover discard --all`.
    pub(crate) fn everything(&self) -> bool {
        self.all && !self.dry_run
    }
}

#[derive(Args, Debug)]
pub(crate) struct ExportArgs {
    /// The directory to create
    #[arg(value_name = "DIR")]
    dir: PathBuf,
    #[command(flatten)]
    select: Selection,
    /// Every entry
    #[arg(long, conflicts_with_all = ["ids", "group"])]
    all: bool,
}

/// Each reason: its name as an argument, and what it did.
const REASONS: [(&str, Reason, &str); 7] = [
    ("sync", Reason::Sync, "replaced by a sync"),
    ("forced-sync", Reason::ForcedSync, "overwritten by a forced sync"),
    ("adopt", Reason::Adopt, "replaced by an adopt"),
    ("pull", Reason::Pull, "replaced by a pull"),
    ("restore", Reason::Restore, "discarded from the draft"),
    ("item-restore", Reason::ItemRestore, "replaced by an earlier revision"),
    ("unknown", Reason::Unknown, "set aside; no reason recorded"),
];

/// `recover list` with any option but `--paths`.
pub(crate) fn list(s: &Session, args: ListArgs) -> Result<()> {
    let reason = args.reason.as_deref().and_then(|name| REASONS.iter().find(|(known, _, _)| *known == name));
    let query = RecoveryQuery {
        since: args.since.as_deref().map(|when| moment(when, false)).transpose()?,
        until: args.until.as_deref().map(|when| moment(when, true)).transpose()?,
        item: args.item,
        reason: reason.map(|(_, reason, _)| *reason),
        needs_user: args.changed,
        sizes: args.sizes,
        fresh: true,
    };
    let mut found = s.block(s.client.call::<ep::Recovery>(&query, &()))?;
    if let Some(id) = &args.group {
        found.groups.retain(|group| group.id == *id);
        // The total was of every group listed.
        found.usage = found.groups.first().and_then(|group| group.usage);
        if found.groups.is_empty() {
            bail!("no group `{id}` in recovery (or the other options leave nothing of it)");
        }
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&found)?);
        return Ok(());
    }
    print_groups(&found, args.paths);
    Ok(())
}

fn print_groups(found: &RecoveryGroups, paths: bool) {
    for group in &found.groups {
        println!("{}", heading(group));
        for entry in &group.entries {
            print_recovered(&entry.view, paths);
            if let Some(usage) = &entry.usage {
                println!("  takes    {}", size(usage));
            }
        }
        if group.hidden > 0 {
            println!("  and {} not listed", plural(group.hidden, "more entry", "more entries"));
        }
        println!();
    }
    if found.groups.is_empty() {
        println!("{}", if found.total == 0 { "nothing in recovery" } else { "nothing in recovery matches" });
    }
    if let Some(usage) = &found.usage {
        println!("listed: {}", size(usage));
    }
    if let Some(usage) = &found.total_usage {
        println!("all of recovery: {} in {}", size(usage), plural(found.total, "entry", "entries"));
    }
    if found.unreadable > 0 {
        let entries = plural(found.unreadable, "entry", "entries");
        println!("{entries} can't be read (set aside by another version of sk1ll?) and stay where they are");
    }
}

fn heading(group: &RecoveryGroup) -> String {
    let what = REASONS.iter().find(|(_, reason, _)| *reason == group.reason).map_or("set aside", |(_, _, what)| what);
    let size = group.usage.as_ref().map(|usage| format!(", {}", size(usage))).unwrap_or_default();
    let entries = plural(group.entries.len() + group.hidden, "entry", "entries");
    format!("{}  {what} {}: {entries}{size}", group.id, session::since(group.at as i64))
}

/// `1.2 MiB`, and what is behind it where that isn't all there is to say.
fn size(usage: &Usage) -> String {
    let mut text = match usage.unknown {
        0 => bytes(usage.bytes),
        _ if usage.bytes == 0 => "unknown size".into(),
        n => format!("{} and {} of unknown size", bytes(usage.bytes), plural(n, "entry", "entries")),
    };
    if usage.shared > 0 {
        text += &format!(" ({} shared with files elsewhere)", bytes(usage.shared));
    }
    text
}

fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if value < 1024.0 || unit == "GiB" {
            return if unit == "B" { format!("{n} B") } else { format!("{value:.1} {unit}") };
        }
        value /= 1024.0;
    }
    unreachable!("the last unit takes any size")
}

/// The Unix time `when` means: a local date (its first second; its last with
/// `end`), or an age before now.
fn moment(when: &str, end: bool) -> Result<u64> {
    let invalid = || format!("`{when}` is neither a date (2026-01-31) nor an age (12h, 7d, 2w)");
    let unit = when.chars().last().and_then(|unit| match unit {
        'm' => Some(60),
        'h' => Some(3600),
        'd' => Some(86400),
        'w' => Some(7 * 86400),
        _ => None,
    });
    if let Some(unit) = unit {
        let count: u64 = when[..when.len() - 1].parse().ok().with_context(invalid)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
        return Ok(now.saturating_sub(count.saturating_mul(unit)));
    }
    let parts: Vec<i32> = when.split('-').map(str::parse).collect::<Result<_, _>>().ok().with_context(invalid)?;
    let [year @ 1970..=9999, month @ 1..=12, day @ 1..=31] = parts[..] else { bail!(invalid()) };
    // SAFETY: `tm` is plain data, for which zeros are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (year - 1900, month - 1, day, -1);
    if end {
        (tm.tm_hour, tm.tm_min, tm.tm_sec) = (23, 59, 59);
    }
    // SAFETY: `tm` is a valid, exclusive reference for the whole call.
    let at = unsafe { libc::mktime(&mut tm) };
    // A day the month doesn't have became one of the next.
    if tm.tm_mday != day {
        bail!(invalid());
    }
    u64::try_from(at).ok().with_context(invalid)
}

/// `recover adopt` of several entries, or with `--dry-run` or `--yes`.
pub(crate) fn adopt(s: &Session, args: AdoptArgs) -> Result<()> {
    let select = args.select.request(args.all);
    let RestorePlan { entries, fingerprint } = s.block(s.client.call::<ep::PreviewRecoveryRestore>((), &select))?;
    if entries.is_empty() {
        println!("nothing in recovery");
        return Ok(());
    }
    entries.iter().for_each(print_step);
    let ready = entries.iter().filter(|step| step.refused.is_none() && step.same_place.is_empty()).count();
    if args.dry_run {
        return Ok(());
    }
    if ready == 0 {
        bail!("none of these can be adopted");
    }
    let count = plural(ready, "entry", "entries");
    if !args.yes {
        if !std::io::stdin().is_terminal() {
            bail!("adopting several entries requires terminal confirmation or `--yes`");
        }
        if !confirm(&format!("adopt {count}?"))? {
            bail!("aborted");
        }
    }
    let ids = entries.into_iter().map(|step| step.id).collect();
    let results = s.block(s.client.call::<ep::RestoreRecovered>((), &RestoreRecovered { ids, fingerprint }))?;
    let mut left = Vec::new();
    for result in &results {
        match (&result.target, &result.error) {
            (Some(target), None) => println!("adopted into {}", terminal_text(target)),
            (Some(target), Some(note)) => println!("adopted into {}: {note}", terminal_text(target)),
            (None, error) => left.push(format!("  {}: {}", result.id, error.as_deref().unwrap_or("not adopted"))),
        }
    }
    if !left.is_empty() {
        bail!("left {} in recovery:\n{}", plural(left.len(), "entry", "entries"), left.join("\n"));
    }
    Ok(())
}

fn print_step(step: &RestoreStep) {
    let RestoreStep { id, item, harness, target, holds, changed_since, refused, same_place } = step;
    let item = item.to_string();
    println!("{id:<28} {:<24} {harness}", terminal_text(&item));
    if let Some(target) = target {
        println!("  to {}", terminal_text(target));
    }
    if let Some(why) = refused {
        println!("  can't be adopted: {}", terminal_text(why));
        return;
    }
    if !same_place.is_empty() {
        println!("  won't be adopted: {} goes to the same place; name only one of them", same_place.join(", "));
        return;
    }
    let what = match holds {
        Some(Destination::Vacant) => "nothing is there now",
        Some(Destination::Harness) => "replaces the file in the harness, which goes to recovery",
        _ if *changed_since == Some(true) => {
            "replaces the committed version, which is newer than this copy and goes to recovery"
        }
        _ => "replaces the committed version, which goes to recovery",
    };
    println!("  {what}");
}

/// `recover discard` of several entries, or with `--dry-run` or `--yes`.
pub(crate) fn discard(s: &Session, args: DiscardArgs) -> Result<()> {
    let select = args.select.request(args.all);
    let plan = s.block(s.client.call::<ep::PreviewRecoveryDiscard>((), &select))?;
    let DiscardPlan { entries, usage, only_copies } = plan;
    if entries.is_empty() {
        println!("nothing in recovery");
        return Ok(());
    }
    for step in &entries {
        let what = match (&step.refused, step.state) {
            (Some(why), _) => format!("stays: {}", terminal_text(why)),
            (None, State::Unchanged) => "unchanged".into(),
            (None, State::Changed) => "changed: may hold a change that exists nowhere else".into(),
            (None, State::Overwritten) => "your edit, which may exist nowhere else".into(),
        };
        let item = step.item.to_string();
        println!("{:<28} {:<24} {:<10} {}  {what}", step.id, terminal_text(&item), step.harness, size(&step.usage));
    }
    let listed: Vec<Listed> = entries
        .into_iter()
        .filter(|step| step.refused.is_none())
        .map(|step| Listed { id: step.id, fingerprint: step.fingerprint })
        .collect();
    let count = plural(listed.len(), "entry", "entries");
    println!("{count}, {}", size(&usage));
    let warning = format!("{only_copies} of them may hold a change that exists nowhere else");
    if only_copies > 0 {
        println!("{warning}");
    }
    if args.dry_run {
        return Ok(());
    }
    if listed.is_empty() {
        bail!("none of these can be discarded");
    }
    if args.yes {
        if only_copies > 0 && !args.include_changed {
            bail!("{warning}; add `--include-changed` to delete them too, or leave them out");
        }
    } else if !std::io::stdin().is_terminal() {
        bail!("discarding several entries requires terminal confirmation or `--yes`");
    } else if only_copies > 0 {
        if !confirm_word(&format!("delete {count} for good?"), "delete")? {
            bail!("aborted");
        }
    } else if !confirm(&format!("delete {count} for good?"))? {
        bail!("aborted");
    }
    let request = DiscardReviewed { entries: listed, only_copies: only_copies > 0 };
    let results = s.block(s.client.call::<ep::DiscardReviewed>((), &request))?;
    let left: Vec<_> = results.iter().filter_map(|r| Some(format!("  {}: {}", r.id, r.error.as_deref()?))).collect();
    println!("discarded {}", plural(results.len() - left.len(), "entry", "entries"));
    if !left.is_empty() {
        bail!("left {} in recovery:\n{}", plural(left.len(), "entry", "entries"), left.join("\n"));
    }
    Ok(())
}

/// Asks for `word`, spelled out: a bare `y` is too easily given.
fn confirm_word(question: &str, word: &str) -> Result<bool> {
    write!(std::io::stdout(), "{question} Type `{word}` to go on: ")?;
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(answer.trim() == word)
}

/// `recover export`.
pub(crate) fn export(s: &Session, args: ExportArgs) -> Result<()> {
    let dest = std::path::absolute(&args.dir).with_context(|| args.dir.display().to_string())?;
    let request = ExportRecovered { select: args.select.request(args.all), dest };
    let exported = s.block(s.client.call::<ep::ExportRecovered>((), &request))?;
    for entry in &exported.entries {
        for path in &entry.left_out {
            println!("left out {}: not a file, directory or symlink", terminal_text(path));
        }
    }
    let count = plural(exported.entries.len(), "entry", "entries");
    println!("exported {count} to {}; they also stay in recovery", exported.dest.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_local_dates_or_ages() {
        let day = moment("2026-03-04", false).unwrap();
        assert_eq!(moment("2026-03-04", true).unwrap() - day, 86399);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        for (age, secs) in [("30m", 1800), ("12h", 43200), ("7d", 604_800), ("2w", 1_209_600)] {
            assert!(moment(age, false).unwrap().abs_diff(now - secs) <= 2, "{age}");
        }
        for wrong in ["", "yesterday", "2026-02-30", "2026-13-01", "2026", "d", "-1d", "7é"] {
            assert!(moment(wrong, false).is_err(), "{wrong}");
        }
    }

    #[test]
    fn sizes_say_what_is_unknown() {
        let usage = |bytes, shared, unknown| size(&Usage { bytes, shared, unknown });
        assert_eq!(usage(512, 0, 0), "512 B");
        assert_eq!(usage(1536, 0, 0), "1.5 KiB");
        assert_eq!(usage(0, 0, 1), "unknown size");
        assert_eq!(usage(1536, 1024, 2), "1.5 KiB and 2 entries of unknown size (1.0 KiB shared with files elsewhere)");
    }
}
