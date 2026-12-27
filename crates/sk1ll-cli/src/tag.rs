//! `sk1ll tag`.
use anyhow::{Result, bail};
use sk1ll_core::ItemRef;
use sk1ll_daemon::local_api::{EditTags, endpoints as ep};

use crate::session::Session;
use crate::{answer, terminal_text};

#[derive(clap::Args)]
#[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>\n\nExamples:\n  \
                        sk1ll tag pdf                       # list its tags\n  sk1ll tag pdf docs 'office files'\n  \
                        sk1ll tag pdf --remove docs,writing")]
pub(crate) struct TagArgs {
    item: String,
    /// Tags to add (default: list the item's tags)
    #[arg(value_name = "TAG", value_delimiter = ',')]
    add: Vec<String>,
    /// Tags to remove
    #[arg(long, value_name = "TAG", value_delimiter = ',')]
    remove: Vec<String>,
}

impl TagArgs {
    pub(crate) fn only_lists(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

pub(crate) fn run(s: &Session, args: TagArgs) -> Result<()> {
    let entries = answer(s.block(s.client.call::<ep::Skills>((), &())))?;
    let named = |item: &ItemRef| item.to_string() == args.item || item.name() == args.item;
    let found: Vec<_> = entries
        .iter()
        .filter_map(|entry| Some((entry.item.as_ref()?, entry)))
        .filter(|(item, _)| named(item))
        .collect();
    let name = terminal_text(&args.item);
    let (item, entry) = match found.as_slice() {
        [] => bail!("no skill or rule named `{name}` (see `sk1ll list`)"),
        [one] => *one,
        _ => bail!("`{name}` is both a skill and a rule; say `skill:{name}` or `rule:{name}`"),
    };
    let tags = if args.only_lists() {
        entry.tags.clone()
    } else {
        let request = EditTags { item: item.clone(), add: args.add, remove: args.remove };
        answer(s.block(s.client.call::<ep::EditTags>((), &request)))?.tags
    };
    let tags = if tags.is_empty() { "no tags".into() } else { tags.join(", ") };
    println!("{}", terminal_text(&format!("{item}: {tags}")));
    Ok(())
}
