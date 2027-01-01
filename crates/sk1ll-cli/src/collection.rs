//! `sk1ll collection`: named groups of items in the repo, and the Harnesses
//! they are on in, on this Machine or a linked one.

use std::collections::BTreeMap;
use std::io::IsTerminal;

use anyhow::{Result, bail};
use clap::Subcommand;
use sk1ll_core::collections::{CreateCollection, EditCollection, find};
use sk1ll_core::{HarnessAssignment, ItemId, ItemRef};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{AssignedItem, CollectionView, DeleteCollection, PlannedChange};
use sk1ll_proto::{ToggleChange, ToggleKind};

use crate::assign::Target;
use crate::relations::{confirm_impact, show_impact};
use crate::session::Session;
use crate::{answer, confirm, plural, tag, terminal_text};

#[derive(Subcommand)]
pub(crate) enum CollectionCmd {
    /// List the collections and the harnesses of this Machine they are on or off in
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show what a collection holds and where it is on
    Show {
        collection: String,
        #[arg(long)]
        json: bool,
    },
    /// Create a collection in the Draft. It is on nowhere until you turn it on
    Create {
        name: String,
        /// Its first items
        #[arg(value_name = "ITEM")]
        items: Vec<String>,
        #[arg(long)]
        description: Option<String>,
    },
    /// Rename a collection; where it is on stays as it is
    Rename {
        collection: String,
        #[arg(value_name = "NEW_NAME")]
        to: String,
    },
    /// Set a collection's description
    Describe {
        collection: String,
        /// Its description ('' for none)
        text: String,
    },
    /// Add items to a collection
    Add {
        collection: String,
        #[arg(value_name = "ITEM", required = true)]
        items: Vec<String>,
        /// Even if that takes away what an item that stays on requires
        #[arg(long, short)]
        yes: bool,
    },
    /// Take items out of a collection; the items themselves stay
    Remove {
        collection: String,
        /// Items, or the Item IDs of those the repo has no more
        #[arg(value_name = "ITEM", required = true)]
        items: Vec<String>,
        /// Even if that takes away what an item that stays on requires
        #[arg(long, short)]
        yes: bool,
    },
    /// Delete a collection in the Draft, and none of its items
    Delete {
        collection: String,
        /// Delete without asking for confirmation
        #[arg(long, short)]
        yes: bool,
    },
    /// Turn a collection on in a harness
    ///
    /// Its items are on there, now and whenever one is added, unless one has
    /// a setting of its own.
    On(SetArgs),
    /// Turn a collection off in a harness
    ///
    /// Its items are off there unless another of their collections is on, or
    /// one has a setting of its own.
    Off(SetArgs),
    /// Let a collection decide nothing in a harness any more
    Unset(SetArgs),
}

#[derive(clap::Args)]
pub(crate) struct SetArgs {
    /// Its name or ID
    collection: String,
    #[arg(long)]
    harness: String,
    /// A linked Machine, by name or ID, that lets this one change its Assignment (default: this Machine)
    #[arg(long)]
    machine: Option<String>,
    /// Remove the settings its items have of their own in that harness, so that they follow the collection
    #[arg(long)]
    clear_items: bool,
    /// Even if that takes away what an item that stays on requires
    #[arg(long, short)]
    yes: bool,
}

pub(crate) const HELP: &str = "Collections: a name, or the ID `sk1ll collection show` prints. Two can share a name \
                               after a merge, and then only the ID will do.\nItems: a skill or rule name, or \
                               skill:<name>, rule:<name>\n\nExamples:\n  \
                               sk1ll collection create 'Rust development' clippy rule:style\n  \
                               sk1ll collection on 'Rust development' --harness claude --clear-items";

impl CollectionCmd {
    pub(crate) fn reads_only(&self) -> bool {
        matches!(self, Self::List { .. } | Self::Show { .. })
    }
}

pub(crate) fn run(s: &Session, command: CollectionCmd) -> Result<()> {
    match command {
        CollectionCmd::List { json } => list(s, json),
        CollectionCmd::Show { collection, json } => show(s, &collection, json),
        CollectionCmd::Create { name, items, description } => {
            let request = CreateCollection { name, description, items: tag::find_items(s, &items)? };
            let made = answer(s.block(s.client.call::<ep::CreateCollection>((), &request)))?;
            say(&format!("created {} with {} in the draft", titled(&made), count(&made)));
            say(&format!("turn it on with `sk1ll collection on {} --harness <harness>`", made.id));
            Ok(())
        }
        CollectionCmd::Rename { collection, to } => {
            let found = one(s, &collection)?;
            let edited = edit(s, EditCollection { name: Some(to), ..EditCollection::new(found.id) })?;
            say(&format!("renamed `{}` to `{}` in the draft; it is on where it was", found.name, edited.name));
            Ok(())
        }
        CollectionCmd::Describe { collection, text } => {
            let found = one(s, &collection)?;
            let edited = edit(s, EditCollection { description: Some(text), ..EditCollection::new(found.id) })?;
            let what = if edited.description.is_some() { "described" } else { "removed the description of" };
            say(&format!("{what} {} in the draft", titled(&edited)));
            Ok(())
        }
        CollectionCmd::Add { collection, items, yes } => {
            let found = one(s, &collection)?;
            let add = tag::find_items(s, &items)?;
            let edited = edit_members(s, EditCollection { add, ..EditCollection::new(found.id) }, yes)?;
            say(&format!("{} holds {} now, in the draft", titled(&edited), count(&edited)));
            Ok(())
        }
        CollectionCmd::Remove { collection, items, yes } => {
            let found = one(s, &collection)?;
            let mut change = EditCollection::new(found.id.clone());
            for item in &items {
                let member = member(&found, item)?;
                match &member.item {
                    Some(item) => change.remove.push(item.clone()),
                    None => change.remove_ids.push(member.id.clone()),
                }
            }
            let edited = edit_members(s, change, yes)?;
            say(&format!("{} holds {} now, in the draft", titled(&edited), count(&edited)));
            Ok(())
        }
        CollectionCmd::Delete { collection, yes } => delete(s, &collection, yes),
        CollectionCmd::On(args) => set(s, &args, Some(true)),
        CollectionCmd::Off(args) => set(s, &args, Some(false)),
        CollectionCmd::Unset(args) => set(s, &args, None),
    }
}

fn say(text: &str) {
    println!("{}", terminal_text(text));
}

fn titled(c: &CollectionView) -> String {
    format!("collection `{}` ({})", c.name, c.id)
}

fn count(c: &CollectionView) -> String {
    plural(c.items.len(), "item", "items")
}

/// Every collection, or why none can be read.
pub(crate) fn all(s: &Session) -> Result<Vec<CollectionView>> {
    let view = answer(s.block(s.client.call::<ep::Collections>((), &())))?;
    match view.problem {
        Some(problem) => bail!("the collections can't be read: {} (see `sk1ll lint`)", terminal_text(&problem)),
        None => Ok(view.collections),
    }
}

pub(crate) fn one(s: &Session, wanted: &str) -> Result<CollectionView> {
    let all = all(s)?;
    answer(find(all.iter().map(|c| (&c.id, c.name.as_str(), c)), wanted)).cloned()
}

fn edit(s: &Session, change: EditCollection) -> Result<CollectionView> {
    answer(s.block(s.client.call::<ep::EditCollection>((), &change)))
}

/// An [`edit`] of the members, which can turn items off where the collection
/// is set.
fn edit_members(s: &Session, change: EditCollection, yes: bool) -> Result<CollectionView> {
    confirm_impact(s, &PlannedChange::EditCollection { edit: change.clone() }, yes)?;
    edit(s, change)
}

/// The member `wanted` names, which may be one no item has any more.
fn member<'a>(collection: &'a CollectionView, wanted: &str) -> Result<&'a AssignedItem> {
    if let Some(found) = collection.items.iter().find(|i| i.id.to_string() == wanted) {
        return Ok(found);
    }
    let named = |item: &ItemRef| item.to_string() == wanted || item.name() == wanted;
    let found: Vec<_> = collection.items.iter().filter(|i| i.item.as_ref().is_some_and(named)).collect();
    let (wanted, name) = (terminal_text(wanted), terminal_text(&collection.name));
    match found.as_slice() {
        [] => bail!("`{wanted}` isn't in the collection `{name}`"),
        [one] => Ok(one),
        _ => bail!("`{wanted}` is both a skill and a rule; say `skill:{wanted}` or `rule:{wanted}`"),
    }
}

/// Where a collection is set: `on in claude; off in codex`.
fn places(harnesses: &BTreeMap<String, HarnessAssignment>, id: &ItemId) -> Option<String> {
    let set = |on: bool| {
        let names = harnesses.iter().filter(|(_, h)| h.collections.get(id) == Some(&on));
        let names: Vec<_> = names.map(|(name, _)| name.as_str()).collect();
        (!names.is_empty()).then(|| format!("{} in {}", if on { "on" } else { "off" }, names.join(", ")))
    };
    let set: Vec<_> = [set(true), set(false)].into_iter().flatten().collect();
    (!set.is_empty()).then(|| set.join("; "))
}

fn list(s: &Session, json: bool) -> Result<()> {
    if json {
        let view = answer(s.block(s.client.call::<ep::Collections>((), &())))?;
        println!("{}", serde_json::to_string_pretty(&view)?);
        return Ok(());
    }
    let all = all(s)?;
    let harnesses = s.block(s.client.assignment())?.assignment.harnesses;
    if all.is_empty() {
        println!("no collections; `sk1ll collection create <name> [item...]` makes one");
    }
    for c in &all {
        let twin = all.iter().filter(|other| other.name.to_lowercase() == c.name.to_lowercase()).count() > 1;
        let id = if twin { format!("  {}", c.id) } else { String::new() };
        let places = places(&harnesses, &c.id).unwrap_or_else(|| "not set in any harness".into());
        say(&format!("{:<24} {:<9} {places}{id}", c.name, count(c)));
    }
    let set: std::collections::BTreeSet<_> = harnesses.values().flat_map(|h| h.collections.keys()).collect();
    for id in set.into_iter().filter(|id| all.iter().all(|c| c.id != **id)) {
        let places = places(&harnesses, id).unwrap_or_default();
        say(&format!("no collection here has the ID {id}, which is {places}: that does nothing until one has"));
    }
    Ok(())
}

fn show(s: &Session, wanted: &str, json: bool) -> Result<()> {
    let c = one(s, wanted)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&c)?);
        return Ok(());
    }
    say(&format!("{} ({})", c.name, c.id));
    for line in c.description.iter().flat_map(|text| text.lines()) {
        say(&format!("  {line}"));
    }
    println!("items:");
    if c.items.is_empty() {
        println!("  none");
    }
    for i in &c.items {
        match &i.item {
            Some(item) => say(&format!("  {item}")),
            None => say(&format!("  {} (no item here has this ID; it is a member again once one does)", i.id)),
        }
    }
    let harnesses = s.block(s.client.assignment())?.assignment.harnesses;
    println!("harnesses:");
    let mut any = false;
    for (name, h) in &harnesses {
        let Some(on) = h.collections.get(&c.id) else { continue };
        any = true;
        let own = own_toggles(h, c.items.iter().map(|i| &i.id)).len();
        let kept = match own {
            0 => String::new(),
            n => format!(", but {} there", keeps(n)),
        };
        say(&format!("  {name}: {}{kept}", if *on { "on" } else { "off" }));
    }
    if !any {
        println!("  set in none, so it decides nothing on this Machine");
    }
    Ok(())
}

/// `1 item keeps a setting of its own`
fn keeps(n: usize) -> String {
    match n {
        1 => "1 item keeps a setting of its own".into(),
        n => format!("{n} items keep a setting of their own"),
    }
}

/// The members with a toggle of their own in `harness`, which wins over
/// every collection's.
fn own_toggles<'a>(
    harness: &HarnessAssignment,
    members: impl Iterator<Item = &'a ItemId>,
) -> Vec<(ToggleKind, ItemId)> {
    members
        .flat_map(|id| {
            let skill = harness.skills.contains_key(id).then(|| (ToggleKind::Skill, id.clone()));
            let rule = harness.rules.contains_key(id).then(|| (ToggleKind::Rule, id.clone()));
            skill.into_iter().chain(rule)
        })
        .collect()
}

fn delete(s: &Session, wanted: &str, yes: bool) -> Result<()> {
    let c = one(s, wanted)?;
    if !yes && !std::io::stdin().is_terminal() {
        bail!("deleting a collection requires terminal confirmation or `--yes`");
    }
    let places = places(&s.block(s.client.assignment())?.assignment.harnesses, &c.id);
    if let Some(places) = &places {
        say(&format!("`{}` is {places} on this Machine; its items follow the rest of the Assignment then", c.name));
    }
    show_impact(s, &PlannedChange::DeleteCollection { id: c.id.clone() })?;
    let question = format!("delete {}? Its {} stay", titled(&c), count(&c));
    if !yes && !confirm(&terminal_text(&question))? {
        bail!("deleted nothing");
    }
    answer(s.block(s.client.call::<ep::DeleteCollection>((), &DeleteCollection { id: c.id.clone() })))?;
    say(&format!("deleted {} in the draft; its items stay", titled(&c)));
    println!("if it was committed, `sk1ll restore other:collections.toml` brings it back, and where it was on");
    Ok(())
}

fn set(s: &Session, args: &SetArgs, value: Option<bool>) -> Result<()> {
    let target = Target::find(s, args.machine.as_deref())?;
    target.require_harness(s, &args.harness)?;
    // Each collection as the Machine that gets the change has it.
    let (all, assignment) = match &target.peer {
        None => {
            let all = all(s)?.into_iter().map(|c| (c.id, c.name, c.items.into_iter().map(|i| i.id).collect()));
            (all.collect::<Vec<(ItemId, String, Vec<ItemId>)>>(), s.block(s.client.assignment())?.assignment)
        }
        Some(peer) => {
            let Some(reported) = peer.report.as_ref().and_then(|report| report.collections.as_ref()) else {
                bail!(
                    "{0} reports no collections: its sk1ll is too old to know them, or its collections.toml can't be \
                     read. Update sk1ll on {0}, or run `sk1ll lint` there",
                    target.name
                );
            };
            let all = reported.iter().map(|c| (c.id.clone(), c.name.clone(), c.items.clone())).collect();
            (all, peer.assignment.clone().map(|a| a.assignment).unwrap_or_default())
        }
    };
    let harness = assignment.harness(&args.harness);
    let found =
        find(all.iter().map(|(id, name, items)| (id, name.as_str(), (id, name.as_str(), items))), &args.collection);
    let none = Vec::new();
    let (id, name, members) = match found {
        Ok((id, name, members)) => (id, name, members),
        // What a deleted collection left behind can still be taken away.
        Err(e) => match harness.collections.keys().find(|id| id.to_string() == args.collection.trim()) {
            Some(id) if value.is_none() => (id, args.collection.trim(), &none),
            _ => return answer(Err(e)),
        },
    };
    let toggle = |kind, id: ItemId, name: Option<&str>, enabled| ToggleChange {
        harness: args.harness.clone(),
        kind,
        item_id: Some(id),
        name: name.map(str::to_string),
        enabled,
    };
    let own = own_toggles(harness, members.iter());
    let mut changes = vec![toggle(ToggleKind::Collection, id.clone(), Some(name), value)];
    if args.clear_items {
        changes.extend(own.iter().map(|(kind, id)| toggle(*kind, id.clone(), None, None)));
    }
    let (_, update) = target.write(s, changes, args.yes)?;
    if update.errors.is_empty() {
        let state = match value {
            Some(true) => "on",
            Some(false) => "off",
            None => "not set any more",
        };
        let already = if update.revision == target.revision { " (already)" } else { "" };
        say(&format!("{}: collection `{name}` {state}{already}", args.harness));
        match (own.len(), args.clear_items) {
            (0, _) => {}
            (n, true) => {
                println!("{}: removed the setting {} had of their own", args.harness, plural(n, "item", "items"))
            }
            (n, false) if value.is_some() => {
                println!("{}: {}, which wins; `--clear-items` removes that", args.harness, keeps(n));
            }
            (n, false) => println!("{}: {}", args.harness, keeps(n)),
        }
    }
    target.report(&update)
}
