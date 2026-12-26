//! `sk1ll explain`.
use anyhow::Result;
use sk1ll_core::LinkMode;
use sk1ll_core::explain::{
    AssignmentState, Explanation, HarnessExplanation, Issue, PlacementState, Setting, SettingSource,
};
use sk1ll_daemon::local_api::{ExplainQuery, endpoints as ep};

use crate::fleet::Session;
use crate::terminal_text;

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
    let explanation = s
        .block(s.client.call::<ep::Explain>(&query, &()))
        .map_err(|e| anyhow::anyhow!("{}", terminal_text(&e.to_string())))?;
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
    match e.assignment {
        AssignmentState::Current => {}
        AssignmentState::Stale => println!(
            "STALE ASSIGNMENT: not connected to the Server, so on and off below are as it last sent them and may have \
             changed since"
        ),
        AssignmentState::Awaiting => {
            println!("NO ASSIGNMENT YET: the Server hasn't sent one, so whether it is on or off is unknown");
        }
    }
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
    let state = match setting.enabled {
        Some(true) => "on",
        Some(false) => "off",
        None => return "on or off: unknown, no Assignment received yet".into(),
    };
    let why = match setting.source {
        SettingSource::Explicit => "set for this item",
        SettingSource::HarnessDefault => "the harness's default for new items",
        SettingSource::NewHarnessDefault => "the default for a harness without an Assignment",
        SettingSource::Unknown => "unknown",
    };
    format!("{state}: {why}")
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
