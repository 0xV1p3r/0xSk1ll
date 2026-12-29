//! `sk1ll history`.
use std::io::IsTerminal;

use anyhow::{Result, bail};
use sk1ll_daemon::local_api::{
    CompareQuery, Comparison, HistoryQuery, ItemHistory, MachineSource, MatchedBy, RestorePreview, RestoreRevision,
    RestoreRevisionRequest, Revision, RevisionChange, endpoints as ep,
};

use crate::session::{Session, shell_arg, utc};
use crate::{answer, confirm, plural, short, terminal_text};

const ITEMS: &str = "Items: a skill or rule name, skill:<name>, rule:<name>, or an Item ID, which also finds what was \
                     deleted\n\nExamples:\n  sk1ll history pdf\n  sk1ll history --deleted\n  \
                     sk1ll history diff pdf 1a2b3c4            # that commit against the Draft\n  \
                     sk1ll history restore pdf 1a2b3c4 --dry-run\n\nFor an item named `diff` or `restore`, say \
                     skill:diff";

#[derive(clap::Args)]
#[command(after_help = ITEMS, args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub(crate) struct HistoryArgs {
    #[arg(required_unless_present = "deleted", conflicts_with = "deleted")]
    item: Option<String>,
    /// List the items that are in history but not in the repo any more
    #[arg(long)]
    deleted: bool,
    /// How many commits to list, newest first (0: all of them)
    #[arg(long, short = 'n', default_value_t = 50, conflicts_with = "deleted")]
    limit: usize,
    /// Print it as JSON
    #[arg(long)]
    json: bool,
    #[command(subcommand)]
    command: Option<HistoryCmd>,
}

#[derive(clap::Subcommand)]
enum HistoryCmd {
    /// Compare two revisions of an item, or one with the Draft
    Diff {
        item: String,
        /// A commit of the item's history
        from: String,
        /// Another one (default: the Draft)
        to: Option<String>,
    },
    /// Bring a revision of an item back as a Draft change; it keeps its Item ID, and with it its Assignment
    Restore {
        item: String,
        /// A commit that has the item
        commit: String,
        /// The name for a deleted item (default: the last one it had)
        #[arg(long = "as", value_name = "NAME")]
        name: Option<String>,
        /// Replace the item's Draft changes, keeping them in recovery
        #[arg(long)]
        replace_draft: bool,
        /// Show what it would change, and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Don't ask for confirmation
        #[arg(long, short)]
        yes: bool,
    },
}

impl HistoryArgs {
    pub(crate) fn only_reads(&self) -> bool {
        !matches!(self.command, Some(HistoryCmd::Restore { dry_run: false, .. }))
    }
}

pub(crate) fn run(s: &Session, args: HistoryArgs) -> Result<()> {
    match args.command {
        Some(HistoryCmd::Diff { item, from, to }) => {
            let query = CompareQuery { item, from, to };
            print_comparison(&answer(s.block(s.client.call::<ep::CompareRevisions>(&query, &())))?);
            Ok(())
        }
        Some(HistoryCmd::Restore { item, commit, name, replace_draft, dry_run, yes }) => {
            restore(s, RestoreRevision { item, commit, name }, replace_draft, dry_run, yes)
        }
        None if args.deleted => deleted(s, args.json),
        None => list(s, args.item.unwrap_or_default(), args.limit, args.json),
    }
}

fn list(s: &Session, item: String, limit: usize, json: bool) -> Result<()> {
    let all = if limit == 0 { usize::MAX } else { limit };
    let mut query = HistoryQuery { item, after: None, limit: Some(all.min(200)) };
    let mut history = answer(s.block(s.client.call::<ep::ItemHistory>(&query, &())))?;
    // Later pages are of the item the first one found.
    query.item = history.key.clone();
    while history.revisions.len() < all && history.next.is_some() {
        query.after = history.next.take();
        query.limit = Some((all - history.revisions.len()).min(200));
        let page = answer(s.block(s.client.call::<ep::ItemHistory>(&query, &())))?;
        history.next = page.next;
        history.revisions.extend(page.revisions);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&history)?);
        return Ok(());
    }
    print_history(&history);
    Ok(())
}

fn print_history(history: &ItemHistory) {
    let id = history.id.as_ref().map_or("no Item ID".to_string(), |id| format!("Item ID {id}"));
    let state = match (history.exists, history.draft) {
        (false, _) => ", deleted",
        (true, true) => ", with Draft changes",
        (true, false) => "",
    };
    println!("{}{state}", terminal_text(&format!("{} ({id})", history.item)));
    if history.revisions.is_empty() {
        println!("no commit has it yet");
    }
    for revision in &history.revisions {
        println!();
        print_revision(revision);
    }
    let left = history.total.saturating_sub(history.revisions.len());
    if left > 0 {
        println!("\n{} not listed; `--limit 0` lists all", plural(left, "older commit is", "older commits are"));
    }
    if history.ambiguous {
        println!(
            "\nolder commits have an item without an Item ID at the same path, which more than one item continues; they \
             are left out"
        );
    }
}

fn print_revision(r: &Revision) {
    let change = match (r.change, &r.previous) {
        (RevisionChange::Added, _) => "added".to_string(),
        (RevisionChange::Modified, _) => "changed".into(),
        (RevisionChange::Renamed, Some(previous)) => format!("renamed from {}", previous.name()),
        (RevisionChange::Renamed, None) => "renamed".into(),
        (RevisionChange::Deleted, _) => "deleted".into(),
    };
    let merge = if r.merge { " (merge)" } else { "" };
    let machine = match &r.machine {
        Some(m) if m.source == MachineSource::Author => format!(", on {}", m.name),
        Some(m) => format!(", on {} (from the message)", m.name),
        None => String::new(),
    };
    println!("{}  {}  {}", short(&r.commit), utc(r.at), terminal_text(&format!("{change}, as {}{merge}", r.item)));
    println!("  {}", terminal_text(&r.subject));
    println!("  {}", terminal_text(&format!("{} <{}>{machine}", r.author, r.email)));
    if r.matched_by == MatchedBy::Path {
        println!("  matched by path: this commit is older than the Item ID");
    }
}

fn deleted(s: &Session, json: bool) -> Result<()> {
    let items = answer(s.block(s.client.call::<ep::DeletedItems>((), &())))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    if items.is_empty() {
        println!("nothing was deleted: the repo has every item its history has");
    }
    for item in &items {
        let when = match &item.deleted {
            Some(r) => format!("deleted {} by {}", utc(r.at), r.author),
            None if item.in_draft => "deleted in the Draft".into(),
            None => "deleted".into(),
        };
        println!("{}", terminal_text(&format!("{:<24} {when}", item.item.to_string())));
        println!("  sk1ll history restore {} {}", terminal_text(&shell_arg(&item.key)), short(&item.last_commit));
    }
    Ok(())
}

fn print_comparison(c: &Comparison) {
    if let (Some(before), Some(after)) = (&c.before, &c.after)
        && before != after
    {
        println!("{}", terminal_text(&format!("{before} -> {after}")));
    }
    print!("{}", diff_text(&c.diff));
    print_too_large(&c.too_large);
}

/// A diff, safe to print: its lines and tabs stay, and so do Windows line ends.
fn diff_text(diff: &str) -> String {
    let safe = |line: &str| line.split('\t').map(terminal_text).collect::<Vec<_>>().join("\t");
    let lines = diff.split('\n').map(|line| match line.strip_suffix('\r') {
        Some(line) => safe(line) + "\r",
        None => safe(line),
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn print_too_large(files: &[String]) {
    for file in files {
        println!("{} differs, and is too large to show", terminal_text(file));
    }
}

fn restore(s: &Session, revision: RestoreRevision, replace: bool, dry_run: bool, yes: bool) -> Result<()> {
    let preview = answer(s.block(s.client.call::<ep::PreviewRestoreRevision>(&revision, &())))?;
    print_preview(&preview);
    if dry_run {
        return Ok(());
    }
    if !preview.blockers.is_empty() {
        bail!("nothing was restored");
    }
    if preview.replaces_draft && !replace {
        bail!(
            "nothing was restored: {} has Draft changes. Commit them first, or pass `--replace-draft` to replace them \
             and keep them in recovery",
            preview.item
        );
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("restoring a revision requires terminal confirmation or `--yes`");
        }
        if !confirm("restore it into the Draft?")? {
            bail!("aborted");
        }
    }
    let request = RestoreRevisionRequest { revision, fingerprint: preview.fingerprint, replace_draft: replace };
    let done = answer(s.block(s.client.call::<ep::RestoreRevision>((), &request)))?;
    println!("restored {} from {} into the Draft", terminal_text(&done.item.to_string()), short(&done.commit));
    for id in &done.recovered {
        println!("  replaced content is in recovery as {}", terminal_text(id));
    }
    for path in &done.left {
        println!("  {} was written to meanwhile, so it was left as it is", terminal_text(path));
    }
    println!("review it with `sk1ll diff {}`, then commit it", shell_arg(&done.item.to_string()));
    Ok(())
}

fn print_preview(p: &RestorePreview) {
    let was = if p.was == p.item { String::new() } else { format!(", where it was {}", p.was) };
    println!("{}", terminal_text(&format!("{} from {}{was}", p.item, short(&p.commit))));
    for (sign, files) in [("+", &p.added), ("~", &p.changed), ("-", &p.removed)] {
        for file in files {
            println!("  {sign} {}", terminal_text(file));
        }
    }
    if p.import_entry {
        println!("  ~ its entries in sk1ll.toml and sk1ll.lock");
    }
    if !p.diff.is_empty() {
        println!();
        print!("{}", diff_text(&p.diff));
    }
    print_too_large(&p.too_large);
    if p.replaces_draft {
        println!("\n! it has Draft changes, which this replaces; what no commit has is kept in recovery");
    }
    for blocker in &p.blockers {
        println!("\n! {}", terminal_text(&blocker.message));
    }
}
