//! `sk1ll lint`.
use anyhow::{Result, bail};

use crate::fleet::Session;

#[derive(clap::Args)]
#[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>")]
pub(crate) struct LintArgs {
    /// Check only these items (default: everything)
    items: Vec<String>,
    /// Print the findings as JSON
    #[arg(long)]
    json: bool,
    /// Exit non-zero on certain warnings too, not only on errors
    #[arg(long)]
    strict: bool,
}

pub(crate) fn run(_s: &Session, args: LintArgs) -> Result<()> {
    let _ = (args.items, args.json, args.strict);
    bail!("not implemented")
}
