//! `sk1ll relations`, `requires` and `recommends`, and the question before a
//! change that leaves a requirement unmet ([`confirm_impact`]).
use std::io::IsTerminal;

use anyhow::{Result, bail};
use sk1ll_core::ItemRef;
use sk1ll_daemon::local_api::{
    EditRelations, Impact, ItemRelations, LinkKind, PlannedChange, RelationKind, RelationsQuery, RelationsView,
    SetRelation, Unmet, UnmetWhy, endpoints as ep,
};

use crate::session::{Session, shell_arg};
use crate::{answer, confirm, names, terminal_text};

pub(crate) const REQUIRES_HELP: &str = "Items: a skill or rule name, or skill:<name>, rule:<name>\n\nExamples:\n  \
    sk1ll requires deploy                      # list what it requires\n  sk1ll requires deploy grilling\n  \
    sk1ll requires deploy handoff --source github:owner/repo   # one the repo doesn't have yet\n  \
    sk1ll requires deploy --remove grilling";
pub(crate) const RECOMMENDS_HELP: &str = "Items: a skill or rule name, or skill:<name>, rule:<name>\n\nExamples:\n  \
    sk1ll recommends deploy                    # list what it recommends\n  sk1ll recommends deploy rule:style\n  \
    sk1ll recommends deploy --remove rule:style";

#[derive(clap::Args)]
#[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>\n\nWhat an item only mentions is a \
                        suggestion. Accept it with `sk1ll requires` or `sk1ll recommends`.")]
pub(crate) struct RelationsArgs {
    /// Default: every item that has relations
    item: Option<String>,
    /// Print as JSON
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
pub(crate) struct DeclareArgs {
    item: String,
    /// Items to add (default: list them)
    #[arg(value_name = "TARGET")]
    add: Vec<String>,
    /// Items to remove
    #[arg(long, value_name = "TARGET", value_delimiter = ',')]
    remove: Vec<String>,
    /// Where to import it from, for a target the repo doesn't have; only noted
    #[arg(long, value_name = "LINK", requires = "add")]
    source: Option<String>,
}

impl DeclareArgs {
    pub(crate) fn only_lists(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

pub(crate) fn run(s: &Session, args: RelationsArgs) -> Result<()> {
    let Some(item) = &args.item else {
        let view = answer(s.block(s.client.call::<ep::Relations>((), &())))?;
        return if args.json { json(serde_json::to_string_pretty(&view)) } else { overview(&view) };
    };
    let found = of(s, item)?;
    if args.json { json(serde_json::to_string_pretty(&found)) } else { details(&found) }
}

fn json(text: serde_json::Result<String>) -> Result<()> {
    println!("{}", text?);
    Ok(())
}

fn of(s: &Session, item: &str) -> Result<ItemRelations> {
    answer(s.block(s.client.call::<ep::ItemRelations>(&RelationsQuery { item: item.into() }, &())))
}

/// One line, safe to print.
fn line(text: &str) {
    println!("{}", terminal_text(text).trim_end());
}

fn overview(view: &RelationsView) -> Result<()> {
    if let Some(problem) = &view.problem {
        eprintln!("{}", terminal_text(problem));
    }
    let mut suggestions = 0;
    let mut shown = false;
    for item in &view.items {
        suggestions += item.suggestions;
        if item.requires.is_empty() {
            continue;
        }
        shown = true;
        line(&format!("{} requires {}", item.item, names(&item.requires)));
        if !item.missing.is_empty() {
            line(&format!("  not in the repo: {}", names(&item.missing)));
        }
        if !item.unmet_in.is_empty() {
            line(&format!("  not met in {}; see `sk1ll relations {}`", item.unmet_in.join(", "), arg(&item.item)));
        }
    }
    for cycle in &view.cycles {
        line(&format!("in a circle: {}", circle(cycle)));
    }
    if !shown {
        println!("no item requires another");
    }
    if suggestions > 0 {
        let of: Vec<_> = view.items.iter().filter(|i| i.suggestions > 0).map(|i| i.item.clone()).collect();
        line(&format!("mention others without requiring them: {}", names(&of)));
        println!("see what with `sk1ll relations <item>`");
    }
    Ok(())
}

fn circle(cycle: &[ItemRef]) -> String {
    cycle.iter().chain(cycle.first()).map(ToString::to_string).collect::<Vec<_>>().join(" requires ")
}

fn details(found: &ItemRelations) -> Result<()> {
    if let Some(problem) = &found.problem {
        eprintln!("{}", terminal_text(problem));
    }
    line(&found.item.to_string());
    if found.outgoing.is_empty() && found.incoming.is_empty() {
        println!("  no relations");
    }
    for link in &found.outgoing {
        let verb = match link.kind {
            LinkKind::Requires => "requires",
            LinkKind::Recommends => "recommends",
            LinkKind::Refers => "mentions",
        };
        let from = link.source.as_ref().map(|source| format!(" (from {source})")).unwrap_or_default();
        let missing = if link.present { String::new() } else { format!("  not in the repo{from}") };
        line(&format!("  {verb:<15} {}{missing}", link.target));
        // What is declared needs no proof.
        for e in link.evidence.iter().filter(|_| link.kind == LinkKind::Refers) {
            line(&format!("    {}:{}: {}", e.path, e.line, e.text));
        }
    }
    for link in &found.incoming {
        let verb = match link.kind {
            LinkKind::Requires => "required by",
            LinkKind::Recommends => "recommended by",
            LinkKind::Refers => "mentioned by",
        };
        line(&format!("  {verb:<15} {}", link.item));
    }
    if !found.collections.is_empty() {
        let names: Vec<_> = found.collections.iter().map(|c| c.name.as_str()).collect();
        line(&format!("  in collections  {}", names.join(", ")));
    }
    for cycle in &found.cycles {
        line(&format!("  in a circle     {}", circle(cycle)));
    }
    if found.outgoing.iter().any(|link| link.kind == LinkKind::Requires) {
        for h in &found.harnesses {
            let state = if h.enabled { "on" } else { "off" };
            let unmet = match h.unmet.is_empty() {
                true => "has all it requires".into(),
                false => format!("lacks {}", h.unmet.iter().map(lacks).collect::<Vec<_>>().join(", ")),
            };
            line(&format!("  {} ({state}): {unmet}", h.harness));
        }
    }
    let (required, on) = (&found.deletion.required_by, &found.deletion.harnesses);
    if !required.is_empty() {
        let places = if on.is_empty() { String::new() } else { format!("; it is on in {}", on.join(", ")) };
        line(&format!("  without it, {} would lack what they require{places}", names(required)));
    }
    if let Some(link) = found.outgoing.iter().find(|link| link.kind == LinkKind::Refers) {
        let (item, target) = (arg(&found.item), arg(&link.target));
        line(&format!("accept a mention with `sk1ll requires {item} {target}` or `sk1ll recommends {item} {target}`"));
    }
    Ok(())
}

/// An item as an argument that never means another.
pub(crate) fn arg(item: &ItemRef) -> String {
    shell_arg(&item.to_string())
}

fn lacks(unmet: &Unmet) -> String {
    let why = match unmet.why {
        UnmetWhy::Missing => "not in the repo",
        UnmetWhy::Off => "off",
        UnmetWhy::NotApplicable => "can't go there",
    };
    format!("{} ({why}{})", unmet.needs, through(unmet))
}

fn through(unmet: &Unmet) -> String {
    if unmet.via.is_empty() { String::new() } else { format!(", through {}", names(&unmet.via)) }
}

pub(crate) fn declare(s: &Session, kind: RelationKind, args: DeclareArgs) -> Result<()> {
    let (verb, wanted) = match kind {
        RelationKind::Requires => ("requires", LinkKind::Requires),
        RelationKind::Recommends => ("recommends", LinkKind::Recommends),
    };
    if args.source.is_some() && args.add.len() != 1 {
        bail!("--source is about one target; name only that one");
    }
    let before = of(s, &args.item)?;
    let found = if args.only_lists() {
        before
    } else {
        let repo = s.block(s.client.repo(false))?;
        let skills = repo.skills.iter().map(|skill| ItemRef::Skill(skill.name.clone()));
        let items: Vec<_> = skills.chain(repo.rules.iter().map(|rule| ItemRef::Rule(rule.name.clone()))).collect();
        let mut remove = Vec::new();
        for name in &args.remove {
            let named = |item: &ItemRef| item.to_string() == *name || item.name() == name;
            let declared = before.outgoing.iter().filter(|link| link.kind != LinkKind::Refers);
            let links: Vec<_> = declared.filter(|link| named(&link.target)).collect();
            match links.iter().find(|link| link.kind == wanted) {
                Some(link) => remove.push(link.target.clone()),
                None if links.is_empty() => bail!("{} {verb} no `{}`", before.item, terminal_text(name)),
                None => {
                    let other = if kind == RelationKind::Requires { "recommends" } else { "requires" };
                    bail!("{0} {other} `{1}`; remove it with `sk1ll {other}`", before.item, terminal_text(name));
                }
            }
        }
        let mut set = Vec::new();
        for name in &args.add {
            set.push(SetRelation { target: target(&items, name)?, kind, source: args.source.clone() });
        }
        let request = EditRelations { item: before.item.clone(), set, remove };
        answer(s.block(s.client.call::<ep::EditRelations>((), &request)))?
    };
    if let Some(problem) = &found.problem {
        eprintln!("{}", terminal_text(problem));
    }
    let links: Vec<_> = found
        .outgoing
        .iter()
        .filter(|link| link.kind == wanted)
        .map(|link| format!("{}{}", link.target, if link.present { "" } else { " (not in the repo)" }))
        .collect();
    let links = if links.is_empty() { "nothing".into() } else { links.join(", ") };
    line(&format!("{} {verb} {links}", found.item));
    Ok(())
}

/// The item `name` means; a skill of that name if the repo has neither.
fn target(items: &[ItemRef], name: &str) -> Result<ItemRef> {
    let found: Vec<_> = items.iter().filter(|item| item.to_string() == name || item.name() == name).collect();
    match found[..] {
        [item] => Ok(item.clone()),
        [] if name.starts_with("skill:") || name.starts_with("rule:") => answer(name.parse()),
        [] => Ok(ItemRef::Skill(name.into())),
        _ => bail!("`{0}` is both a skill and a rule; say `skill:{0}` or `rule:{0}`", terminal_text(name)),
    }
}

/// Before a change that turns something off or takes it out: if an item
/// would lack what it requires, says so and asks, or refuses without a
/// terminal. `yes`: only says so.
pub(crate) fn confirm_impact(s: &Session, change: &PlannedChange, yes: bool) -> Result<()> {
    if !show_impact(s, change)? || yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        bail!("nothing was changed: it would take away what other items require. Pass `--yes` to do it anyway");
    }
    if !confirm("Do it anyway?")? {
        bail!("aborted");
    }
    Ok(())
}

/// Prints which requirements `change` would leave unmet; whether there are any.
pub(crate) fn show_impact(s: &Session, change: &PlannedChange) -> Result<bool> {
    let Impact { harnesses, required_by, problem } = answer(s.block(s.client.call::<ep::Impact>((), change)))?;
    if let Some(problem) = problem {
        eprintln!("what this would break isn't known in full: {}", terminal_text(&problem));
    }
    for h in &harnesses {
        for lost in &h.unmet {
            let unmet = &lost.unmet;
            let why = match unmet.why {
                UnmetWhy::Missing => "would be gone",
                UnmetWhy::Off => "would be off",
                UnmetWhy::NotApplicable => "can't go there",
            };
            let text = format!("{}: {} requires {}, which {why}{}", h.harness, lost.item, unmet.needs, through(unmet));
            eprintln!("{}", terminal_text(&text));
        }
    }
    // Those already named need no second line.
    let named = |item: &ItemRef| harnesses.iter().flat_map(|h| &h.unmet).any(|lost| lost.item == *item);
    let others: Vec<_> = required_by.iter().filter(|item| !named(item)).cloned().collect();
    if !others.is_empty() {
        eprintln!("{}", terminal_text(&format!("required by {}", names(&others))));
    }
    Ok(!required_by.is_empty() || harnesses.iter().any(|h| !h.unmet.is_empty()))
}
