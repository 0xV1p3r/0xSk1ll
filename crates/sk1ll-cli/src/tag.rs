//! `sk1ll tag`.
use anyhow::{Result, bail};
use sk1ll_core::ItemRef;
use sk1ll_daemon::local_api::{ContentEntry, EditTagsOfMany, ItemTags, endpoints as ep};

use crate::session::Session;
use crate::{answer, terminal_text};

#[derive(clap::Args)]
#[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>\n\nExamples:\n  \
                        sk1ll tag pdf                       # list its tags\n  sk1ll tag pdf docs 'office files'\n  \
                        sk1ll tag pdf --remove docs,writing\n  \
                        sk1ll tag pdf docs --also web,rule:style   # all three, or none")]
pub(crate) struct TagArgs {
    item: String,
    /// Tags to add (default: list the item's tags)
    #[arg(value_name = "TAG", value_delimiter = ',')]
    add: Vec<String>,
    /// Tags to remove
    #[arg(long, value_name = "TAG", value_delimiter = ',')]
    remove: Vec<String>,
    /// More items to do the same to
    #[arg(long, value_name = "ITEM", value_delimiter = ',')]
    also: Vec<String>,
}

impl TagArgs {
    pub(crate) fn only_lists(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

pub(crate) fn run(s: &Session, args: TagArgs) -> Result<()> {
    let entries = answer(s.block(s.client.call::<ep::Skills>((), &())))?;
    let mut found = Vec::new();
    for wanted in std::iter::once(&args.item).chain(&args.also) {
        let (item, entry) = find_item(&entries, wanted)?;
        if !found.iter().any(|tags: &ItemTags| tags.item == *item) {
            found.push(ItemTags { item: item.clone(), tags: entry.tags.clone() });
        }
    }
    if !args.only_lists() {
        let items = found.into_iter().map(|tags| tags.item).collect();
        let request = EditTagsOfMany { items, add: args.add, remove: args.remove };
        found = answer(s.block(s.client.call::<ep::EditTagsOfMany>((), &request)))?;
    }
    for ItemTags { item, tags } in &found {
        let tags = if tags.is_empty() { "no tags".into() } else { tags.join(", ") };
        println!("{}", terminal_text(&format!("{item}: {tags}")));
    }
    Ok(())
}

/// The items of the repo that `names` name, by name or as `skill:<name>`.
pub(crate) fn find_items(s: &Session, names: &[String]) -> Result<Vec<ItemRef>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let entries = answer(s.block(s.client.call::<ep::Skills>((), &())))?;
    names.iter().map(|name| Ok(find_item(&entries, name)?.0.clone())).collect()
}

fn find_item<'a>(entries: &'a [ContentEntry], wanted: &str) -> Result<(&'a ItemRef, &'a ContentEntry)> {
    let named = |item: &ItemRef| item.to_string() == wanted || item.name() == wanted;
    let found: Vec<_> = entries
        .iter()
        .filter_map(|entry| Some((entry.item.as_ref()?, entry)))
        .filter(|(item, _)| named(item))
        .collect();
    let name = terminal_text(wanted);
    match found.as_slice() {
        [] => bail!("no skill or rule named `{name}` (see `sk1ll list`)"),
        [one] => Ok(*one),
        _ => bail!("`{name}` is both a skill and a rule; say `skill:{name}` or `rule:{name}`"),
    }
}
