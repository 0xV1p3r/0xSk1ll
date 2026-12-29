//! `sk1ll activity`.
use anyhow::{Context, Result, bail};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{ActivityAction, ActivityEntry, ActivityFailure, ActivityPage, ActivityQuery};

use crate::session::{Session, utc};
use crate::{answer, short, terminal_text};

pub(crate) const HELP: &str = "Dates: YYYY-MM-DD in UTC, or how long ago: 90m, 12h, 7d, 2w. --until includes the day it \
                               names.\n\nThe log is this Machine's alone. It holds the names of items, Harnesses and \
                               Machines, and no content.\n\nExamples:\n  sk1ll activity --item pdf --since 7d\n  \
                               sk1ll activity --action backup_failed --action backup_succeeded";

/// How many entries one request brings at most.
const PAGE: usize = 500;

const DAY: i64 = 24 * 60 * 60;

#[derive(clap::Args)]
pub(crate) struct ActivityArgs {
    /// Only what came from this linked Machine, by name or identity; this Machine's own: what it did alone
    #[arg(long)]
    machine: Option<String>,
    /// Only what is about this item: a name, skill:<name>, rule:<name>, manifest or an Item ID
    #[arg(long)]
    item: Option<String>,
    /// Only this kind of entry; can be given several times
    #[arg(long, value_parser = action_parser())]
    action: Vec<ActivityAction>,
    /// Not before this date, or this long ago
    #[arg(long, value_name = "DATE")]
    since: Option<String>,
    /// Not after this date, or this long ago
    #[arg(long, value_name = "DATE")]
    until: Option<String>,
    /// How many entries to show
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
    limit: u32,
    /// Print the entries as JSON
    #[arg(long)]
    json: bool,
}

fn action_parser() -> impl clap::builder::TypedValueParser<Value = ActivityAction> {
    use clap::builder::TypedValueParser;
    let find = |name: &str| ActivityAction::ALL.into_iter().find(|action| action.name() == name);
    clap::builder::PossibleValuesParser::new(ActivityAction::ALL.map(ActivityAction::name))
        .try_map(move |name| find(&name).ok_or("unknown action"))
}

pub(crate) fn run(s: &Session, args: ActivityArgs) -> Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
    let fetch = |query: &ActivityQuery| answer(s.block(s.client.call::<ep::Activity>(query, &())));
    let mut query = ActivityQuery {
        item: args.item,
        action: args.action,
        from: args.since.as_deref().map(|text| date(text, now, false)).transpose()?,
        to: args.until.as_deref().map(|text| date(text, now, true)).transpose()?,
        ..Default::default()
    };
    if let Some(machine) = &args.machine {
        let known = fetch(&ActivityQuery { limit: Some(1), ..Default::default() })?;
        query.machine = Some(identity(&known, machine)?);
    }
    let filtered = query != ActivityQuery::default();
    let limit = args.limit as usize;
    let mut entries: Vec<ActivityEntry> = Vec::new();
    loop {
        query.limit = Some((limit - entries.len()).min(PAGE));
        let page = fetch(&query)?;
        entries.extend(page.entries);
        query.before = page.next;
        if page.next.is_none() || entries.len() >= limit {
            break;
        }
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }
    for entry in &entries {
        // To the minute.
        println!("{}  {}", &utc(entry.at)[..16], terminal_text(&sentence(entry)));
    }
    if entries.is_empty() {
        println!("no activity {}", if filtered { "matches" } else { "yet" });
    }
    if query.before.is_some() {
        eprintln!("note: there are older entries; show more with --limit");
    }
    Ok(())
}

/// The identity of the Machine called `name`, or with that identity: this one,
/// or one the log knows, even if its link is gone.
fn identity(known: &ActivityPage, name: &str) -> Result<String> {
    let all = || std::iter::once(&known.machine).chain(&known.machines);
    if let Some(machine) = all().find(|machine| machine.id == name) {
        return Ok(machine.id.clone());
    }
    match all().filter(|machine| machine.name == name).collect::<Vec<_>>()[..] {
        [machine] => Ok(machine.id.clone()),
        [] => bail!("the log has nothing about a Machine `{name}`"),
        _ => bail!("several Machines are named `{name}`; use the identity `sk1ll peer` shows"),
    }
}

/// `text` in Unix seconds: a day, or a span before `now`. `end`: the day's end.
fn date(text: &str, now: i64, end: bool) -> Result<i64> {
    let span = || {
        let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
        let unit = match unit {
            "m" => 60,
            "h" => 60 * 60,
            "d" => DAY,
            "w" => 7 * DAY,
            _ => return None,
        };
        now.checked_sub(i64::from(number.parse::<u32>().ok()?).checked_mul(unit)?)
    };
    let day = || {
        let [year, month, day] = text.split('-').collect::<Vec<_>>()[..] else { return None };
        if (year.len(), month.len(), day.len()) != (4, 2, 2) {
            return None;
        }
        let (year, month, day): (i64, i64, i64) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
        // The inverse of `utc`, which also tells a day that doesn't exist.
        let shifted = year - i64::from(month <= 2);
        let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
        let of_era = shifted.rem_euclid(400);
        let days = shifted.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
        utc(days * DAY).starts_with(text).then_some(days * DAY + if end { DAY } else { 0 })
    };
    span()
        .or_else(day)
        .with_context(|| format!("`{text}` is no date; use YYYY-MM-DD, or 12h, 7d or 2w for how long ago"))
}

/// What happened, in one line.
fn sentence(entry: &ActivityEntry) -> String {
    use ActivityAction as A;
    let ActivityEntry { action, machine, items, harnesses, commit, revision, count, failure, .. } = entry;
    let items = match &items[..] {
        [] => String::new(),
        items => {
            let shown: Vec<_> = items.iter().take(6).map(|item| item.item.to_string()).collect();
            let more = items.len() - shown.len();
            shown.join(", ") + &(if more > 0 { format!(" and {more} more") } else { String::new() })
        }
    };
    let harnesses = harnesses.join(", ");
    let machine = machine.as_ref().map(|machine| machine.name.as_str());
    let plural = |n: u64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let with = |text: String, detail: &str| if detail.is_empty() { text } else { format!("{text}: {detail}") };
    let into = |text: &str| if harnesses.is_empty() { text.to_string() } else { format!("{text} in {harnesses}") };
    let copies = count.map_or_else(|| "content".into(), |n| plural(n, "copy", "copies"));
    let mut text = match action {
        A::CommitCreated => with("committed".into(), &items),
        A::CommitsReceived => {
            let commits = count.map_or_else(|| "commits".into(), |n| plural(n, "commit", "commits"));
            with(format!("received {commits} from {}", machine.unwrap_or("the backup")), &items)
        }
        A::AssignmentChanged => {
            let by = machine.map(|machine| format!(" by {machine}")).unwrap_or_default();
            with(into("Assignment changed") + &by, &items)
        }
        A::AssignmentRestored => with(into("Assignment restored"), &items),
        A::ImportAdded => with("Import added".into(), &items),
        A::ImportUpdated => with("Import updated".into(), &items),
        A::ImportRemoved => with("Import removed".into(), &items),
        A::ImportForked => with("Import forked".into(), &items),
        A::HarnessAdded => with("Harness added".into(), &harnesses),
        A::HarnessChanged => with("Harness changed".into(), &harnesses),
        A::HarnessEnabled => with("Harness turned on".into(), &harnesses),
        A::HarnessDisabled => with("Harness turned off".into(), &harnesses),
        A::HarnessRemoved => with("Harness removed".into(), &harnesses),
        A::HarnessRenamed => with("Harness renamed".into(), &entry.harnesses.join(" -> ")),
        A::BackupSucceeded => match count {
            Some(n) => format!("pushed {} to the backup", plural(*n, "commit", "commits")),
            None => "backup works again".into(),
        },
        A::BackupFailed => {
            let why = match failure {
                Some(ActivityFailure::Unreachable) => "it could not be reached or refused the login",
                Some(ActivityFailure::Refused) => "it refused the commits",
                Some(ActivityFailure::OutOfStep) => "it has commits this Machine lacks",
                Some(ActivityFailure::Unrelated) => "it holds another repo",
                Some(ActivityFailure::Other) | None => "see `sk1ll backup`",
            };
            format!("BACKUP FAILED: {why}")
        }
        A::LinkAdded => format!("linked with {}", machine.unwrap_or("a Machine")),
        A::LinkRemoved => format!("link with {} removed", machine.unwrap_or("a Machine")),
        A::RecoveryKept => with(format!("{copies} kept in Recovery"), &items),
        A::RecoveryAdopted => with("adopted from Recovery".into(), &items),
        A::RecoveryDiscarded => with(format!("{copies} discarded from Recovery"), &items),
        A::RecoveryExported => with(format!("{copies} exported from Recovery"), &items),
        A::ItemRestored => with("earlier version restored".into(), &items),
        A::ConfigExported => "Machine configuration exported".into(),
        A::ConfigRestored => "Machine configuration restored".into(),
    };
    if let Some(commit) = commit {
        text += &format!(" ({})", short(commit));
    }
    if let Some(revision) = revision {
        text += &format!(" (revision {revision})");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::date;

    #[test]
    fn dates_are_days_or_spans() {
        let now = 1_700_000_000;
        for (text, since, until) in [
            ("7d", now - 7 * 86400, now - 7 * 86400),
            ("90m", now - 5400, now - 5400),
            ("2w", now - 14 * 86400, now - 14 * 86400),
            ("1970-01-02", 86400, 2 * 86400),
            ("2024-02-29", 1_709_164_800, 1_709_251_200),
            ("2026-12-28", 1_798_416_000, 1_798_502_400),
        ] {
            assert_eq!((date(text, now, false).unwrap(), date(text, now, true).unwrap()), (since, until), "{text}");
        }
        for text in ["", "d", "7", "-7d", "7y", "2023-02-29", "2023-13-01", "2023-1-1", "yesterday", "\u{e9}"] {
            assert!(date(text, now, false).is_err(), "{text}");
        }
    }
}
