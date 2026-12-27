//! `sk1ll resolve`: integrates a history that went apart from this
//! Machine's, once the user has settled every file both sides changed.

use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use sk1ll_core::draft::{CommitInfo, MergePreview, Overlap, Settlement};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{Divergence, DivergenceQuery, PullResult, ResolveRequest, Source, blocked_hint};

use crate::session::{Session, shell_arg, utc};
use crate::{confirm, names, short, spaced, terminal_text};

#[derive(clap::Args)]
#[command(after_help = "Examples:\n  sk1ll resolve\n  sk1ll resolve laptop --ours personal/pdf/SKILL.md\n  \
                        sk1ll resolve backup --file instructions/git.md=merged.md --yes")]
pub(crate) struct ResolveArgs {
    /// `backup` or a linked Machine (default: the only one that went apart)
    source: Option<String>,
    /// Keep this Machine's version of these files
    #[arg(long, num_args = 1.., value_name = "PATH")]
    ours: Vec<String>,
    /// Take the other side's version of these files
    #[arg(long, num_args = 1.., value_name = "PATH")]
    theirs: Vec<String>,
    /// Settle a file with the contents of another
    #[arg(long, value_name = "PATH=FILE")]
    file: Vec<String>,
    /// Commit message of the merge
    #[arg(long, short)]
    message: Option<String>,
    /// Only show what it would do
    #[arg(long)]
    dry_run: bool,
    /// Don't ask for confirmation
    #[arg(long, short)]
    yes: bool,
}

pub(crate) fn run(s: &Session, args: ResolveArgs) -> Result<()> {
    let Some(divergence) = select(&s.status.divergences, args.source.as_deref())? else {
        println!("nothing to resolve: no history went apart from this Machine's");
        return Ok(());
    };
    let query = DivergenceQuery { source: divergence.source.clone() };
    let preview = s.block(s.client.call::<ep::Divergence>(&query, &()))?;
    let theirs = terminal_text(&divergence.name).into_owned();
    print(&preview, &theirs);
    let mut settled = settlements(&args, &preview.overlaps)?;
    if args.dry_run {
        return Ok(());
    }
    if !preview.draft_clashes.is_empty() {
        bail!(
            "the draft changes {} too; commit or restore {} first, then run this again",
            names(&preview.draft_clashes),
            if preview.draft_clashes.len() == 1 { "it" } else { "them" }
        );
    }
    let open: Vec<&Overlap> = preview.overlaps.iter().filter(|o| !settled.contains_key(&o.path)).collect();
    let terminal = std::io::stdin().is_terminal();
    if !open.is_empty() && !terminal {
        let paths: Vec<_> = open.iter().map(|o| format!("  {}", o.path)).collect();
        bail!("settle each of these with --ours, --theirs or --file:\n{}", paths.join("\n"));
    }
    for overlap in open {
        settled.insert(overlap.path.clone(), ask(overlap, &theirs)?);
    }
    if !args.yes {
        if !terminal {
            bail!("integrating a history requires terminal confirmation or `--yes`");
        }
        if !confirm("commit the merge?")? {
            bail!("aborted");
        }
    }
    let request = ResolveRequest { ours: preview.ours, theirs: preview.theirs, settled, message: args.message.clone() };
    match s.block(s.client.call::<ep::ResolveDivergence>((), &request))? {
        PullResult::Updated { to, .. } => println!("both histories are one again at {}", short(&to)),
        PullResult::UpToDate => println!("nothing to resolve any more"),
        PullResult::Blocked { items, pending: true, .. } => bail!(
            "merged, but {} changed while it was being updated; run `sk1ll pull --keep {}` to keep your version, or \
             `sk1ll restore {}` and then `sk1ll pull`",
            names(&items),
            spaced(&items),
            spaced(&items)
        ),
        PullResult::Blocked { items, .. } => bail!("blocked: {}", blocked_hint(&items)),
        PullResult::Diverged { .. } => bail!("the histories moved on meanwhile; run this again"),
    }
    Ok(())
}

fn select<'a>(all: &'a [Divergence], source: Option<&str>) -> Result<Option<&'a Divergence>> {
    let list = || all.iter().map(argument).collect::<Vec<_>>().join(", ");
    match source {
        None => match all {
            [] => Ok(None),
            [only] => Ok(Some(only)),
            _ => bail!("several histories went apart; name one: {}", list()),
        },
        Some(name) => {
            let wanted = Source::from(name);
            if let Some(found) = all.iter().find(|d| d.source == wanted) {
                return Ok(Some(found));
            }
            let named: Vec<_> = all.iter().filter(|d| d.name == name).collect();
            match named[..] {
                [found] => Ok(Some(found)),
                [] if all.is_empty() => Ok(None),
                [] => bail!("`{name}` didn't go apart from this Machine; these did: {}", list()),
                _ => bail!("several Machines are named `{name}`; use the identity `sk1ll peer list` shows"),
            }
        }
    }
}

/// How `sk1ll resolve` names it.
pub(crate) fn argument(divergence: &Divergence) -> String {
    match divergence.source {
        Source::Backup => "backup".into(),
        Source::Peer(_) => shell_arg(&divergence.name),
    }
}

fn print(preview: &MergePreview, theirs: &str) {
    let commits = |whose: &str, commits: &[CommitInfo]| {
        println!("{whose}:");
        for c in commits {
            println!(
                "  {} {} {} ({})",
                short(&c.id),
                utc(c.at),
                terminal_text(&c.subject),
                terminal_text(&names(&c.items))
            );
        }
    };
    commits("only on this Machine", &preview.our_commits);
    commits(&format!("only on {theirs}"), &preview.their_commits);
    println!(
        "this Machine gets: {}",
        if preview.incoming.is_empty() { "nothing".into() } else { names(&preview.incoming) }
    );
    if preview.overlaps.is_empty() {
        println!("no file was changed on both sides in ways that clash");
    } else {
        println!("changed on both sides:");
        for o in &preview.overlaps {
            println!("  {}{}", o.path, note(o));
        }
    }
}

fn note(o: &Overlap) -> &'static str {
    match (o.binary, &o.ours, &o.theirs) {
        (true, ..) => " (not text: take one side)",
        (_, None, _) => " (deleted here)",
        (_, _, None) => " (deleted there)",
        _ => "",
    }
}

/// What the flags settle.
fn settlements(args: &ResolveArgs, overlaps: &[Overlap]) -> Result<BTreeMap<String, Settlement>> {
    let mut settled = BTreeMap::new();
    let mut settle = |path: &str, how: Settlement| {
        let Some(overlap) = overlaps.iter().find(|o| o.path == path) else {
            bail!("`{path}` is not one of the files changed on both sides");
        };
        if overlap.binary && matches!(how, Settlement::Content { .. }) {
            bail!("`{path}` isn't text; take a side with --ours or --theirs");
        }
        if settled.insert(path.to_string(), how).is_some() {
            bail!("`{path}` is settled twice");
        }
        Ok(())
    };
    for path in &args.ours {
        settle(path, Settlement::Ours)?;
    }
    for path in &args.theirs {
        settle(path, Settlement::Theirs)?;
    }
    for pair in &args.file {
        let (path, file) = pair.rsplit_once('=').with_context(|| format!("`{pair}`: use PATH=FILE"))?;
        let text = std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?;
        settle(path, Settlement::Content { text })?;
    }
    Ok(settled)
}

fn ask(overlap: &Overlap, theirs: &str) -> Result<Settlement> {
    let edit = if overlap.binary { "" } else { ", (e)dit" };
    loop {
        write!(std::io::stdout(), "{}{}: (o)urs, (t)heirs from {theirs}{edit}, (q)uit? ", overlap.path, note(overlap))?;
        std::io::stdout().flush()?;
        let mut answer = String::new();
        if std::io::stdin().lock().read_line(&mut answer)? == 0 {
            bail!("aborted");
        }
        match answer.trim() {
            "o" | "ours" => return Ok(Settlement::Ours),
            "t" | "theirs" => return Ok(Settlement::Theirs),
            "e" | "edit" if !overlap.binary => {
                if let Some(text) = edit_text(overlap)? {
                    return Ok(Settlement::Content { text });
                }
            }
            "q" | "quit" => bail!("aborted"),
            _ => {}
        }
    }
}

/// Opens Git's attempt in the user's editor. `None`: markers are left.
fn edit_text(overlap: &Overlap) -> Result<Option<String>> {
    let start = overlap.merged.as_ref().or(overlap.ours.as_ref()).or(overlap.theirs.as_ref());
    let start = start.cloned().unwrap_or_default();
    let dir = tempfile::Builder::new().prefix("sk1ll-resolve-").tempdir()?;
    let name = PathBuf::from(&overlap.path);
    let file = dir.path().join(name.file_name().unwrap_or("file".as_ref()));
    std::fs::write(&file, start)?;
    crate::open_editor(&file)?;
    let text = std::fs::read_to_string(&file)?;
    if text.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ")) {
        println!("conflict markers are left in it; edit it again or take a side");
        return Ok(None);
    }
    Ok(Some(text))
}
