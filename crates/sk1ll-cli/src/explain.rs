//! `sk1ll explain`.
use anyhow::Result;
use sk1ll_core::LinkMode;
use sk1ll_core::explain::{Explanation, HarnessExplanation, Issue, PlacementState, Setting, SettingSource};
use sk1ll_daemon::local_api::{ExplainQuery, endpoints as ep};

use crate::session::Session;
use crate::{answer, terminal_text};

#[derive(clap::Args)]
#[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>")]
pub(crate) struct ExplainArgs {
    item: String,
    /// Only this harness (default: every harness of this Machine)
    #[arg(long)]
    harness: Option<String>,
    /// Print the explanation as JSON
    #[arg(long)]
    json: bool,
}

pub(crate) fn run(s: &Session, args: ExplainArgs) -> Result<()> {
    let query = ExplainQuery { item: args.item, harness: args.harness };
    let explanation = answer(s.block(s.client.call::<ep::Explain>(&query, &())))?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&explanation)?);
    } else {
        print_explanation(&explanation);
    }
    Ok(())
}

fn print_explanation(e: &Explanation) {
    let id = e.id.as_ref().map_or("no Item ID yet".to_string(), |id| format!("Item ID {id}"));
    println!("{} ({})", terminal_text(&e.item.to_string()), terminal_text(&id));
    if e.harnesses.is_empty() {
        println!("sync writes into no harness on this Machine; `sk1ll harnesses --all` lists those to turn on");
    }
    // Said once, not under each harness.
    let shared: Vec<&Issue> = match e.harnesses.as_slice() {
        [first, rest @ ..] if !rest.is_empty() => {
            first.issues.iter().filter(|issue| rest.iter().all(|h| h.issues.contains(issue))).collect()
        }
        _ => Vec::new(),
    };
    if !shared.is_empty() {
        println!("\nin every harness below");
        shared.iter().for_each(|issue| print_issue(issue));
    }
    for h in &e.harnesses {
        println!("\n{}", terminal_text(&h.harness));
        println!("  {}", setting(&h.setting));
        if let Some(why) = &h.not_applicable {
            println!("  does not apply: {}", terminal_text(why));
        }
        println!("  {}", terminal_text(&placement(h)));
        h.issues.iter().filter(|issue| !shared.contains(issue)).for_each(print_issue);
    }
}

fn setting(setting: &Setting) -> String {
    let state = if setting.enabled { "on" } else { "off" };
    let why = match setting.source {
        SettingSource::Explicit if setting.collections.is_empty() => "set for this item".into(),
        SettingSource::Explicit => {
            format!("set for this item, which wins over its collections ({})", collections(setting, None))
        }
        // One that is on decides; the others only count if none is.
        SettingSource::Collection => {
            let deciding = collections(setting, Some(setting.enabled));
            let others = collections(setting, Some(!setting.enabled));
            let wins = if others.is_empty() { String::new() } else { format!(", and on wins over off ({others})") };
            format!("by its collection {deciding}{wins}; nothing is set for the item itself")
        }
        SettingSource::HarnessDefault => "the harness's default for new items".into(),
        SettingSource::NewHarnessDefault => "the default for a harness without an Assignment".into(),
    };
    terminal_text(&format!("{state}: {why}")).into_owned()
}

/// The item's collections that are set in the harness, or those that are `on`.
fn collections(setting: &Setting, on: Option<bool>) -> String {
    let named = setting.collections.iter().filter(|c| on.is_none_or(|on| c.on == on)).map(|c| match on {
        Some(_) => format!("`{}`", c.name),
        None => format!("`{}` {}", c.name, if c.on { "on" } else { "off" }),
    });
    named.collect::<Vec<_>>().join(", ")
}

fn placement(h: &HarnessExplanation) -> String {
    let state = match h.placement.state {
        PlacementState::Placed => "placed, up to date",
        PlacementState::Pending => "pending, the next sync places or updates it",
        PlacementState::PendingRemoval => "pending removal, the next sync takes it out",
        PlacementState::Conflict => "conflict, sync leaves it alone",
        PlacementState::NotPlaced => return "not placed".into(),
        PlacementState::Unknown => "placement unknown",
    };
    let mode = match h.placement.mode {
        Some(LinkMode::Copy) => " (copy)",
        Some(LinkMode::Symlink) => " (symlink)",
        None => "",
    };
    match &h.placement.dest {
        Some(dest) => format!("{state}: {}{mode}", dest.display()),
        None => state.into(),
    }
}

fn print_issue(issue: &Issue) {
    println!("  ! {}", terminal_text(&issue.message));
    if let Some(action) = &issue.action {
        println!("    {}", terminal_text(action));
    }
    if let Some(command) = &issue.command {
        println!("    $ {}", terminal_text(command));
    }
}
