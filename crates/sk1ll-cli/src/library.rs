//! `sk1ll list` with filters, `sk1ll favorite`, `sk1ll pin` and
//! `sk1ll searches`.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use sk1ll_core::library::{LibraryFilters, LibraryPlacement, MAX_DAYS, Reported, placement};
use sk1ll_core::search::{SearchQuery, matches_known};
use sk1ll_core::{Change, ItemId, Origin};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    ChangedSource, ContentEntry, ContentType, DeleteSearch, EditLibrary, ItemChanged, LibraryView, MovePin, SaveSearch,
    SavedSearch,
};

use crate::session::{Session, since};
use crate::{answer, collection, plural, terminal_text};

#[derive(clap::Args)]
#[command(after_help = "Filters are about this Machine, and an item has to pass all of them.\n\nExamples:\n  \
                        sk1ll list --sort changed\n  sk1ll list --type import --changed-within 7\n  \
                        sk1ll list --placement unplaced")]
pub(crate) struct ListArgs {
    /// List unmanaged skills in this machine's harnesses
    #[arg(long, conflicts_with_all = ["Filters", "sort", "reverse"])]
    pub(crate) unmanaged: bool,
    /// Print repo Skills and Rules as JSON
    #[arg(long, conflicts_with = "unmanaged")]
    json: bool,
    #[command(flatten)]
    filters: Filters,
    #[command(flatten)]
    order: Order,
}

#[derive(clap::Args)]
pub(crate) struct Order {
    /// Put them in this order (default: Skills, then Rules, by name; pins in the order they are pinned)
    #[arg(long, value_enum, value_name = "BY")]
    sort: Option<Sort>,
    /// Turn the order around; what isn't known stays last
    #[arg(long, requires = "sort")]
    reverse: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Sort {
    Name,
    Type,
    /// Last changed first
    Changed,
}

#[derive(clap::Args)]
#[group(id = "Filters", multiple = true)]
pub(crate) struct Filters {
    /// Only items with all of these words in their name, description, tags or files
    #[arg(long, value_name = "WORDS")]
    search: Option<String>,
    /// Only items of this type
    #[arg(long = "type", value_enum, value_name = "TYPE")]
    kind: Option<Type>,
    /// Only items with this tag
    #[arg(long)]
    tag: Option<String>,
    /// Only items that are on in this Harness
    #[arg(long)]
    harness: Option<String>,
    /// Only items in this collection
    #[arg(long, value_name = "NAME")]
    collection: Option<String>,
    /// Only items with this placement on this Machine
    #[arg(long, value_enum, value_name = "STATE")]
    placement: Option<Placement>,
    /// Only items changed in the last so many days
    #[arg(long, value_name = "DAYS", value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_DAYS)))]
    changed_within: Option<u32>,
    /// Only favorites
    #[arg(long)]
    favorites: bool,
    /// Only pinned items
    #[arg(long)]
    pinned: bool,
    /// Only items `sk1ll lint` has findings for
    #[arg(long)]
    findings: bool,
    /// Only items `sk1ll lint` finds errors in, such as a required item that is missing
    #[arg(long)]
    broken: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Type {
    Personal,
    Import,
    Rule,
    Unmanaged,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Placement {
    /// On in no Harness
    Unassigned,
    /// On in a Harness that doesn't have it, as the last sync found
    Unplaced,
    /// On, and not known to be there or not: the last sync failed, or no Daemon runs
    Unknown,
    /// In every Harness it is on in
    Placed,
}

#[derive(clap::Args)]
#[command(
    after_help = "Favorites are this Machine's own. They go by Item ID, so a rename keeps them.\n\nExamples:\n  \
                        sk1ll favorite              # list them\n  sk1ll favorite pdf rule:style\n  \
                        sk1ll favorite pdf --remove"
)]
pub(crate) struct FavoriteArgs {
    /// Items to make favorites (default: list them)
    #[arg(value_name = "ITEM")]
    items: Vec<String>,
    /// Take the items out of the favorites
    #[arg(long, requires = "items")]
    remove: bool,
    /// Print them as JSON
    #[arg(long, conflicts_with = "items")]
    json: bool,
}

#[derive(clap::Args)]
#[command(after_help = "Pinned items come first in the app's Library. Pins are this Machine's own.\n\nExamples:\n  \
                        sk1ll pin                    # list them in order\n  sk1ll pin pdf\n  \
                        sk1ll pin pdf --before docs  # also moves one that is pinned\n  sk1ll pin pdf --remove")]
pub(crate) struct PinArgs {
    /// Items to pin after the others (default: list the pinned items)
    #[arg(value_name = "ITEM")]
    items: Vec<String>,
    /// Unpin the items
    #[arg(long, requires = "items")]
    remove: bool,
    /// Put them before this pinned item instead
    #[arg(long, value_name = "ITEM", requires = "items", conflicts_with = "remove")]
    before: Option<String>,
    /// Print them as JSON
    #[arg(long, conflicts_with = "items")]
    json: bool,
}

#[derive(Subcommand)]
pub(crate) enum SearchesCmd {
    /// Keep a search text and filters under a name
    Save {
        name: String,
        /// Replace the saved search of that name
        #[arg(long)]
        replace: bool,
        #[command(flatten)]
        filters: Filters,
    },
    /// List the items a saved search finds now
    Run {
        name: String,
        /// Print them as JSON
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        order: Order,
    },
    /// Delete a saved search
    Delete { name: String },
}

#[derive(clap::Args)]
pub(crate) struct SearchesArgs {
    /// Print the saved searches as JSON
    #[arg(long)]
    json: bool,
    #[command(subcommand)]
    command: Option<SearchesCmd>,
}

impl FavoriteArgs {
    pub(crate) fn only_lists(&self) -> bool {
        self.items.is_empty()
    }
}

impl PinArgs {
    pub(crate) fn only_lists(&self) -> bool {
        self.items.is_empty()
    }
}

impl SearchesArgs {
    pub(crate) fn only_reads(&self) -> bool {
        matches!(self.command, None | Some(SearchesCmd::Run { .. }))
    }
}

pub(crate) fn list(s: &Session, args: ListArgs) -> Result<()> {
    let wanted = args.filters.saved(s, String::new())?;
    if wanted == SavedSearch::default() && args.order.sort.is_none() && !args.json {
        return crate::list_repo(s);
    }
    show(s, &wanted, &args.order, args.json)
}

pub(crate) fn searches(s: &Session, args: SearchesArgs) -> Result<()> {
    let Some(command) = args.command else {
        let searches = marks(s)?.marks.searches;
        if args.json {
            println!("{}", serde_json::to_string_pretty(&searches)?);
            return Ok(());
        }
        let names = collection_names(s, &searches)?;
        for search in &searches {
            println!("{}", terminal_text(&format!("{:<24} {}", search.name, describe(search, &names))));
        }
        if searches.is_empty() {
            println!("no saved searches; `sk1ll searches save NAME` with filters makes one");
        }
        return Ok(());
    };
    match command {
        SearchesCmd::Save { name, replace, filters } => {
            let search = filters.saved(s, name)?;
            if search.search.is_empty() && search.filters == LibraryFilters::default() {
                bail!("nothing to save: give --search or a filter (see `sk1ll searches save --help`)");
            }
            let name = search.name.trim().to_string();
            if !replace && marks(s)?.marks.searches.iter().any(|s| s.name.to_lowercase() == name.to_lowercase()) {
                bail!("there is a saved search named `{}` already; pass --replace to change it", terminal_text(&name));
            }
            answer(s.block(s.client.call::<ep::SaveSearch>((), &SaveSearch { search, replace })))?;
            println!("saved `{name}`");
        }
        SearchesCmd::Run { name, json, order } => {
            let searches = marks(s)?.marks.searches;
            let folded = name.trim().to_lowercase();
            let Some(search) = searches.iter().find(|s| s.name.to_lowercase() == folded) else {
                bail!("no saved search named `{}` (see `sk1ll searches`)", terminal_text(&name));
            };
            show(s, search, &order, json)?;
        }
        SearchesCmd::Delete { name } => {
            answer(s.block(s.client.call::<ep::DeleteSearch>((), &DeleteSearch { name: name.clone() })))?;
            println!("deleted `{}`", terminal_text(name.trim()));
        }
    }
    Ok(())
}

pub(crate) fn favorite(s: &Session, args: FavoriteArgs) -> Result<()> {
    if args.only_lists() {
        return print_marks(s, args.json, "favorites", |view| view.marks.favorites);
    }
    let ids = resolve(s, &args.items)?;
    let edit = match args.remove {
        true => EditLibrary { unfavorite: ids, ..EditLibrary::default() },
        false => EditLibrary { favorite: ids, ..EditLibrary::default() },
    };
    answer(s.block(s.client.call::<ep::EditLibrary>((), &edit)))?;
    let what = if args.remove { "no longer" } else { "now" };
    println!("{what} {}", plural(args.items.len(), "favorite", "favorites"));
    Ok(())
}

pub(crate) fn pin(s: &Session, args: PinArgs) -> Result<()> {
    if args.only_lists() {
        return print_marks(s, args.json, "pinned items", |view| view.marks.pins);
    }
    let ids = resolve(s, &args.items)?;
    if args.remove {
        answer(s.block(s.client.call::<ep::EditLibrary>((), &EditLibrary { unpin: ids, ..EditLibrary::default() })))?;
        println!("unpinned {}", plural(args.items.len(), "item", "items"));
        return Ok(());
    }
    let before = args.before.map(|item| resolve(s, &[item])).transpose()?.and_then(|ids| ids.into_iter().next());
    if let Some(before) = &before {
        if ids.contains(before) {
            bail!("an item can't go before itself");
        }
        if !marks(s)?.marks.pins.contains(before) {
            bail!("the item given with --before isn't pinned");
        }
    }
    answer(s.block(s.client.call::<ep::EditLibrary>((), &EditLibrary { pin: ids.clone(), ..EditLibrary::default() })))?;
    for id in ids.iter().filter(|_| before.is_some()) {
        let move_pin = Some(MovePin { id: id.clone(), before: before.clone() });
        answer(s.block(s.client.call::<ep::EditLibrary>((), &EditLibrary { move_pin, ..EditLibrary::default() })))?;
    }
    println!("pinned {}", plural(ids.len(), "item", "items"));
    Ok(())
}

/// The marks, saying so if their file can't be read.
fn marks(s: &Session) -> Result<LibraryView> {
    let view = answer(s.block(s.client.call::<ep::Library>((), &())))?;
    if let Some(problem) = &view.marks.problem {
        eprintln!("warning: {}", terminal_text(problem));
    }
    Ok(view)
}

fn entries(s: &Session) -> Result<Vec<ContentEntry>> {
    answer(s.block(s.client.call::<ep::Skills>((), &())))
}

/// The Item IDs of items given by name, or by Item ID for one that is gone.
fn resolve(s: &Session, items: &[String]) -> Result<Vec<ItemId>> {
    let entries = entries(s)?;
    let marked = marks(s)?.marks;
    items
        .iter()
        .map(|wanted| {
            let found: Vec<&ContentEntry> = entries
                .iter()
                .filter(|entry| {
                    entry.item.as_ref().is_some_and(|item| item.to_string() == *wanted || item.name() == wanted)
                })
                .collect();
            let name = terminal_text(wanted);
            match found.as_slice() {
                [entry] => entry.id.clone().ok_or_else(|| {
                    anyhow::anyhow!("`{name}` has no Item ID yet; a sync gives one to every item (`sk1ll sync`)")
                }),
                [] => ItemId::from_text(wanted)
                    .filter(|id| marked.favorites.contains(id) || marked.pins.contains(id))
                    .ok_or_else(|| anyhow::anyhow!("no skill or rule named `{name}` (see `sk1ll list`)")),
                _ => bail!("`{name}` is both a skill and a rule; say `skill:{name}` or `rule:{name}`"),
            }
        })
        .collect()
}

fn print_marks(s: &Session, json: bool, what: &str, ids: impl FnOnce(LibraryView) -> Vec<ItemId>) -> Result<()> {
    let ids = ids(marks(s)?);
    let entries = entries(s)?;
    let item = |id: &ItemId| {
        let entry = entries.iter().find(|entry| entry.id.as_ref() == Some(id) && entry.draft != Some(Change::Deleted));
        entry.and_then(|entry| entry.item.as_ref()).map(ToString::to_string)
    };
    if json {
        let rows: Vec<_> = ids.iter().map(|id| serde_json::json!({ "id": id, "item": item(id) })).collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for id in &ids {
        println!("{}", terminal_text(&item(id).unwrap_or_else(|| format!("{id} (not in this repo; kept)"))));
    }
    if ids.is_empty() {
        println!("no {what}");
    }
    Ok(())
}

impl Filters {
    fn saved(self, s: &Session, name: String) -> Result<SavedSearch> {
        let collection = self.collection.map(|name| collection::one(s, &name).map(|c| c.id)).transpose()?;
        let kind = self.kind.map(|kind| match kind {
            Type::Personal => ContentType::Personal,
            Type::Import => ContentType::Import,
            Type::Rule => ContentType::Rule,
            Type::Unmanaged => ContentType::Unmanaged,
        });
        let placement = self.placement.map(|state| match state {
            Placement::Unassigned => LibraryPlacement::Unassigned,
            Placement::Unplaced => LibraryPlacement::Unplaced,
            Placement::Unknown => LibraryPlacement::Unknown,
            Placement::Placed => LibraryPlacement::Placed,
        });
        let filters = LibraryFilters {
            kind,
            // As tags are stored.
            tag: self.tag.map(|tag| tag.trim().to_lowercase()),
            harness: self.harness,
            collection,
            placement,
            changed_days: self.changed_within,
            favorite: self.favorites,
            pinned: self.pinned,
            findings: self.findings,
            broken: self.broken,
        };
        Ok(SavedSearch { name, search: self.search.unwrap_or_default().trim().into(), filters })
    }
}

/// The names of the collections `searches` filter by.
fn collection_names(s: &Session, searches: &[SavedSearch]) -> Result<BTreeMap<ItemId, String>> {
    if searches.iter().all(|search| search.filters.collection.is_none()) {
        return Ok(BTreeMap::new());
    }
    Ok(collection::all(s)?.iter().map(|c| (c.id.clone(), c.name.clone())).collect())
}

/// A saved search as the options that make it.
fn describe(search: &SavedSearch, collections: &BTreeMap<ItemId, String>) -> String {
    let quoted = crate::session::shell_arg;
    let LibraryFilters { kind, tag, harness, collection, placement, changed_days, favorite, pinned, findings, broken } =
        &search.filters;
    let mut out = Vec::new();
    if !search.search.is_empty() {
        out.push(format!("--search {}", quoted(&search.search)));
    }
    out.extend(kind.map(|kind| format!("--type {}", label(&serde_json::json!(kind)))));
    out.extend(tag.as_ref().map(|tag| format!("--tag {}", quoted(tag))));
    out.extend(harness.as_ref().map(|harness| format!("--harness {}", quoted(harness))));
    out.extend(collection.as_ref().map(|id| {
        let name = collections.get(id).map_or_else(|| format!("{id} (gone)"), |name| quoted(name));
        format!("--collection {name}")
    }));
    out.extend(placement.map(|placement| format!("--placement {}", label(&serde_json::json!(placement)))));
    out.extend(changed_days.map(|days| format!("--changed-within {days}")));
    for (on, flag) in [(favorite, "favorites"), (pinned, "pinned"), (findings, "findings"), (broken, "broken")] {
        out.extend(on.then(|| format!("--{flag}")));
    }
    out.join(" ")
}

/// A plain enum's name in the local API.
fn label(value: &serde_json::Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// One item of a filtered list.
struct Row {
    entry: ContentEntry,
    changed: Option<ItemChanged>,
    placement: Option<LibraryPlacement>,
    favorite: bool,
    pin: Option<usize>,
}

fn show(s: &Session, wanted: &SavedSearch, order: &Order, json: bool) -> Result<()> {
    let SavedSearch { search, filters, .. } = wanted;
    let view = marks(s)?;
    if (order.sort == Some(Sort::Changed) || filters.changed_days.is_some())
        && let Some(problem) = &view.changed_problem
    {
        bail!("when the items changed can't be read: {}", terminal_text(problem));
    }
    let report = &s.status.report;
    let on_disk = |entry: &ContentEntry| entry.draft != Some(Change::Deleted);
    let rows = entries(s)?.into_iter().filter(on_disk).map(|entry| {
        let id = entry.id.as_ref();
        let placed = report.items.iter().find(|item| Some(&item.id) == id).and_then(|item| item.placed_in.as_deref());
        let reported =
            Reported { stale: view.sync_error.is_some(), complete: report.inventory_complete, placed_in: placed };
        let managed = entry.kind != ContentType::Unmanaged;
        Row {
            changed: view.changed.iter().find(|c| Some(&c.item) == entry.item.as_ref()).cloned(),
            placement: managed.then(|| placement(&entry.enabled_harnesses, reported)),
            favorite: id.is_some_and(|id| view.marks.favorites.contains(id)),
            pin: id.and_then(|id| view.marks.pins.iter().position(|pin| pin == id)),
            entry,
        }
    });
    let mut rows: Vec<Row> = rows.collect();
    if filters.placement.is_some() && rows.iter().any(|row| row.placement == Some(LibraryPlacement::Unknown)) {
        let why = match &view.sync_error {
            Some(e) => format!("the last sync failed: {}", terminal_text(e)),
            None if s.in_process() => "no Daemon runs, and this command doesn't sync".into(),
            None => "the last sync didn't get to all of them".into(),
        };
        eprintln!("note: where some items are isn't known ({why})");
    }
    retain(s, &mut rows, search, filters)?;
    sort(&mut rows, order, filters.pinned);
    if json {
        print_json(s, &rows)
    } else {
        print_rows(s, &rows, order.sort == Some(Sort::Changed) || filters.changed_days.is_some())
    }
}

/// Keeps the rows that pass every filter.
fn retain(s: &Session, rows: &mut Vec<Row>, search: &str, filters: &LibraryFilters) -> Result<()> {
    let LibraryFilters { kind, tag, harness, collection, placement, changed_days, favorite, pinned, findings, broken } =
        filters;
    // Unmanaged skills are not in the repo, so they are listed only when asked for.
    rows.retain(|row| kind.map_or(row.entry.kind != ContentType::Unmanaged, |kind| row.entry.kind == kind));
    rows.retain(|Row { entry, .. }| {
        tag.as_ref().is_none_or(|tag| entry.tags.contains(tag))
            && harness.as_ref().is_none_or(|harness| {
                entry.enabled_harnesses.contains(harness)
                    || entry.variants.iter().flat_map(|v| &v.locations).any(|l| l.harness == *harness)
            })
    });
    rows.retain(|row| placement.is_none_or(|wanted| row.placement == Some(wanted)));
    rows.retain(|row| (!favorite || row.favorite) && (!pinned || row.pin.is_some()));
    if let Some(days) = changed_days {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let since = since as i64 - i64::from(*days) * 86_400;
        rows.retain(|row| row.changed.as_ref().and_then(|c| c.at).is_some_and(|at| at >= since));
    }
    if let Some(id) = collection {
        let collections = collection::all(s)?;
        let Some(collection) = collections.iter().find(|c| c.id == *id) else {
            bail!("the collection this search filters by is gone ({id})");
        };
        rows.retain(|row| {
            row.entry.id.as_ref().is_some_and(|id| collection.items.iter().any(|member| member.id == *id))
        });
    }
    if *findings || *broken {
        let report = answer(s.block(s.client.call::<ep::Lint>((), &())))?;
        let errors = |f: &&sk1ll_core::lint::Finding| !broken || f.severity == sk1ll_core::lint::Severity::Error;
        let found: BTreeSet<_> = report.findings.iter().filter(errors).filter_map(|f| f.item.as_ref()).collect();
        rows.retain(|row| row.entry.item.as_ref().is_some_and(|item| found.contains(item)));
    }
    if !search.is_empty() {
        let found = answer(s.block(s.client.call::<ep::SearchSkills>(&SearchQuery { q: search.into() }, &())))?;
        if found.truncated {
            eprintln!("note: the search stopped at its limit, so some file contents may be missing");
        }
        let found: BTreeSet<String> = found.items.into_iter().map(|item| item.item).collect();
        rows.retain(|Row { entry, .. }| {
            let description = entry.description.as_deref().unwrap_or_default();
            let known = [&*entry.name, description, &entry.tags.join(" ")].join(" ");
            found.contains(&key(entry)) || matches_known(search, &known)
        });
    }
    Ok(())
}

fn key(entry: &ContentEntry) -> String {
    entry.item.as_ref().map_or_else(|| format!("unmanaged:{}", entry.name), ToString::to_string)
}

fn sort(rows: &mut [Row], order: &Order, pinned: bool) {
    let kind = |row: &Row| match row.entry.kind {
        ContentType::Rule => 1,
        ContentType::Unmanaged => 2,
        _ => 0,
    };
    rows.sort_by(|a, b| kind(a).cmp(&kind(b)).then_with(|| a.entry.name.cmp(&b.entry.name)));
    let turned = |ordering: std::cmp::Ordering| if order.reverse { ordering.reverse() } else { ordering };
    match order.sort {
        None if pinned => rows.sort_by_key(|row| row.pin),
        None => {}
        Some(Sort::Name) => rows.sort_by(|a, b| turned(a.entry.name.cmp(&b.entry.name))),
        Some(Sort::Type) => rows.sort_by(|a, b| turned(a.entry.kind.cmp(&b.entry.kind))),
        Some(Sort::Changed) => {
            let at = |row: &Row| row.changed.as_ref().and_then(|c| c.at);
            rows.sort_by(|a, b| match (at(a), at(b)) {
                (Some(a), Some(b)) => turned(b.cmp(&a)),
                (a, b) => b.is_some().cmp(&a.is_some()),
            });
        }
    }
}

fn print_rows(s: &Session, rows: &[Row], times: bool) -> Result<()> {
    let repo = s.block(s.client.repo(false))?;
    for Row { entry, changed, .. } in rows {
        let skill = repo.skills.iter().find(|skill| entry.kind != ContentType::Rule && skill.name == entry.name);
        let kind = match (entry.kind, skill) {
            (ContentType::Rule, _) => "rule",
            (ContentType::Unmanaged, _) => "unmanaged",
            (ContentType::Import, _) => "imported",
            (_, Some(skill)) if skill.origin == Origin::Personal && skill.shadows_import => "personal*",
            _ => "personal",
        };
        let time = match changed.as_ref().map(|c| (c.source, c.at)) {
            _ if !times => String::new(),
            Some((ChangedSource::Draft, Some(at))) => format!("{:<18} ", format!("{} (Draft)", since(at))),
            Some((_, Some(at))) => format!("{:<18} ", since(at)),
            _ => format!("{:<18} ", "unknown"),
        };
        let description = terminal_text(entry.description.as_deref().unwrap_or_default());
        println!("{}", format!("{:<24} {kind:<10} {time}{description}", terminal_text(&entry.name)).trim_end());
    }
    if rows.is_empty() {
        eprintln!("nothing matches");
    }
    Ok(())
}

/// The repo's Skills and Rules in the shape of a plain `sk1ll list --json`,
/// each with what this Machine knows about it under `library`.
fn print_json(s: &Session, rows: &[Row]) -> Result<()> {
    let repo = s.block(s.client.repo(false))?;
    let skills: BTreeMap<&str, serde_json::Value> =
        repo.skills.iter().map(|skill| Ok((&*skill.name, serde_json::to_value(skill)?))).collect::<Result<_>>()?;
    let rules: BTreeMap<&str, serde_json::Value> =
        repo.rules.iter().map(|rule| Ok((&*rule.name, serde_json::to_value(rule)?))).collect::<Result<_>>()?;
    let mut out = [Vec::new(), Vec::new(), Vec::new()];
    for Row { entry, changed, placement, favorite, pin } in rows {
        let (list, value) = match entry.kind {
            ContentType::Rule => (1, rules.get(&*entry.name).cloned()),
            ContentType::Unmanaged => (2, Some(serde_json::to_value(entry)?)),
            _ => (0, skills.get(&*entry.name).cloned()),
        };
        // Gone since the other read.
        let Some(mut value) = value else { continue };
        if entry.kind != ContentType::Unmanaged {
            value["library"] = serde_json::json!({
                "favorite": favorite,
                "pinned": pin.is_some(),
                "placement": placement,
                "changed": changed.as_ref().map(|c| serde_json::json!({ "at": c.at, "source": c.source })),
            });
        }
        out[list].push(value);
    }
    let [skills, rules, unmanaged] = out;
    let mut content = serde_json::json!({ "skills": skills, "rules": rules });
    if !unmanaged.is_empty() {
        content["unmanaged"] = unmanaged.into();
    }
    println!("{}", serde_json::to_string_pretty(&content)?);
    Ok(())
}
