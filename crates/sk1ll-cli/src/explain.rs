//! `sk1ll explain`.
use anyhow::{Result, bail};

use crate::fleet::Session;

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

pub(crate) fn run(_s: &Session, args: ExplainArgs) -> Result<()> {
    let _ = (args.item, args.harness, args.json);
    bail!("not implemented")
}
