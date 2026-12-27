//! `sk1ll lint`.
use std::collections::BTreeSet;

use anyhow::{Result, bail};
use sk1ll_core::ItemRef;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{Finding, LintReport, Severity};

use crate::session::Session;
use crate::{answer, plural, terminal_text};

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

pub(crate) fn run(s: &Session, args: LintArgs) -> Result<()> {
    let mut report = answer(s.block(s.client.call::<ep::Lint>((), &())))?;
    if !args.items.is_empty() {
        report = only(s, report, &args.items)?;
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        report.findings.iter().for_each(print);
    }
    let count = |matches: fn(&Finding) -> bool| report.findings.iter().filter(|f| matches(f)).count();
    let errors = count(|f| f.severity == Severity::Error && !f.uncertain);
    let warnings = count(|f| f.severity == Severity::Warning && !f.uncertain);
    let possible = count(|f| f.uncertain);
    let checked = plural(report.checked, "item", "items");
    let summary = if report.findings.is_empty() {
        format!("no problems in {checked}")
    } else {
        format!(
            "{}, {}, {} in {checked}",
            plural(errors, "error", "errors"),
            plural(warnings, "warning", "warnings"),
            plural(possible, "possible problem", "possible problems")
        )
    };
    // The summary is the error a failing run ends with, said once.
    if errors > 0 || args.strict && warnings > 0 {
        bail!(summary);
    }
    if !args.json {
        println!("{summary}");
    }
    Ok(())
}

fn print(finding: &Finding) {
    let path = terminal_text(&finding.path);
    let line = finding.line.map(|line| format!(":{line}")).unwrap_or_default();
    let severity = match (finding.severity, finding.uncertain) {
        (Severity::Error, false) => "error",
        (Severity::Error, true) => "possible error",
        (Severity::Warning, false) => "warning",
        (Severity::Warning, true) => "possible warning",
    };
    let (code, message) = (terminal_text(&finding.code), terminal_text(&finding.message));
    println!("{path}{line}: {severity}: {message} [{code}]");
    println!("    {}", terminal_text(&finding.action));
}

/// The part of `report` about the items `named` says: `skill:<name>`,
/// `rule:<name>`, or a bare name for either.
fn only(s: &Session, report: LintReport, named: &[String]) -> Result<LintReport> {
    // Listed without opening the repo, which may be too damaged for that. An
    // item without its SKILL.md or files is only in the findings.
    let inventory = sk1ll_core::item_id::working_inventory(&s.status.repo);
    let mut known: BTreeSet<ItemRef> = inventory.items.into_iter().map(|(item, _)| item).collect();
    known.extend(inventory.unlisted.into_iter().map(|(item, ..)| item));
    known.extend(report.findings.iter().filter_map(|f| f.item.clone()));
    let mut chosen = BTreeSet::new();
    for name in named {
        let wanted = match name.split_once(':') {
            Some(("skill", name)) => vec![ItemRef::Skill(name.into())],
            Some(("rule", name)) => vec![ItemRef::Rule(name.into())],
            _ => vec![ItemRef::Skill(name.clone()), ItemRef::Rule(name.clone())],
        };
        let found: Vec<ItemRef> = wanted.into_iter().filter(|item| known.contains(item)).collect();
        if found.is_empty() {
            bail!("no skill or rule named `{}` (see `sk1ll list`)", terminal_text(name));
        }
        chosen.extend(found);
    }
    let about_repo = report.findings.iter().filter(|f| f.item.is_none()).count();
    if about_repo > 0 {
        let problems = plural(about_repo, "problem", "problems");
        eprintln!("note: {problems} with the repo itself not shown; run `sk1ll lint` without items");
    }
    let findings = report.findings.into_iter().filter(|f| f.item.as_ref().is_some_and(|i| chosen.contains(i)));
    Ok(LintReport { findings: findings.collect(), checked: chosen.len() })
}
