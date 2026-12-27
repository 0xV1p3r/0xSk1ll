//! `sk1ll search`.
use std::collections::BTreeMap;

use anyhow::Result;
use sk1ll_core::search::{ItemMatches, SearchQuery, SearchResults, matches_known};
use sk1ll_daemon::local_api::endpoints as ep;

use crate::session::Session;
use crate::{answer, terminal_text};

#[derive(clap::Args)]
pub(crate) struct SearchArgs {
    /// Words to look for; an item has to have all of them
    #[arg(required = true, value_name = "WORD")]
    words: Vec<String>,
    /// Print the matches as JSON
    #[arg(long)]
    json: bool,
}

pub(crate) fn run(s: &Session, args: SearchArgs) -> Result<()> {
    let query = SearchQuery { q: args.words.join(" ") };
    let found = answer(s.block(s.client.call::<ep::SearchSkills>(&query, &())))?;
    let entries = answer(s.block(s.client.call::<ep::Skills>((), &())))?;
    let mut by_item: BTreeMap<String, ItemMatches> =
        found.items.into_iter().map(|item| (item.item.clone(), item)).collect();
    // In the order of the Library, with those only a name, description or tag matches.
    let mut items = Vec::new();
    for entry in &entries {
        let key = entry.item.as_ref().map_or_else(|| format!("unmanaged:{}", entry.name), ToString::to_string);
        let known = [&*entry.name, entry.description.as_deref().unwrap_or_default(), &entry.tags.join(" ")].join(" ");
        let item = by_item.remove(&key).or_else(|| {
            matches_known(&query.q, &known).then(|| ItemMatches { item: key, matches: Vec::new(), more: 0 })
        });
        items.extend(item.map(|item| (item, entry)));
    }
    if args.json {
        let items = items.into_iter().map(|(item, _)| item).collect();
        println!("{}", serde_json::to_string_pretty(&SearchResults { items, truncated: found.truncated })?);
        return Ok(());
    }
    for (item, entry) in &items {
        let mut line = item.item.clone();
        if !entry.tags.is_empty() {
            line += &format!(" [{}]", entry.tags.join(", "));
        }
        if let Some(description) = &entry.description {
            line += &format!("  {description}");
        }
        println!("{}", terminal_text(&line));
        for m in &item.matches {
            let harness = m.harness.as_ref().map(|harness| format!(" ({harness})")).unwrap_or_default();
            let place = match m.line {
                Some(line) => format!("{}:{line}{harness}: {}", m.path, m.text),
                None => format!("{}{harness}", m.path),
            };
            println!("    {}", terminal_text(&place));
        }
        if item.more > 0 {
            println!("    {} more", item.more);
        }
    }
    if items.is_empty() {
        println!("nothing matches");
    }
    if found.truncated {
        eprintln!("note: the search stopped at its limit, so some file contents may be missing; search for more words");
    }
    Ok(())
}
