//! What an import mentions: shown after `add`, `add --list` and `update`,
//! and imported only if the user names it or says yes.
use std::io::IsTerminal;

use anyhow::{Result, bail};
use sk1ll_core::ItemRef;
use sk1ll_core::source::default_name;
use sk1ll_daemon::local_api::{
    AddImportRequest, EditRelations, ImportUpdated, RelatedImport, RelatedImportsRequest, RelationKind,
    ResolveImportRequest, ResolvedSource, SetRelation, endpoints as ep,
};

use crate::relations::arg;
use crate::session::{Session, shell_arg};
use crate::{answer, confirm, fetch_hint, short, terminal_text};

/// The skill whose mentions are looked at, as it is in its source.
struct Import {
    /// Its name in the repo; the source may call it something else.
    name: String,
    source: String,
    git_ref: String,
    path: String,
    commit: String,
}

impl Import {
    /// An import the repo has, at the commit it is locked to.
    fn find(s: &Session, name: &str) -> Result<Option<Self>> {
        let imports = answer(s.block(s.client.call::<ep::Imports>((), &())))?.imports;
        Ok(imports.into_iter().find(|import| import.name == name).and_then(|i| {
            Some(Self { name: i.name, source: i.source, git_ref: i.git_ref, path: i.path, commit: i.locked? })
        }))
    }

    fn related(&self, s: &Session, commit: &str) -> Result<Vec<RelatedImport>> {
        let request = RelatedImportsRequest {
            source: self.source.clone(),
            git_ref: self.git_ref.clone(),
            commit: commit.into(),
            paths: vec![self.path.clone()],
        };
        Ok(answer(s.block(s.client.call::<ep::RelatedImports>((), &request)))?.related)
    }

    /// Whether the skill itself mentions it, and not only through others.
    fn mentions(&self, related: &RelatedImport) -> bool {
        related.mentioned_by.contains(&default_name(&self.source, &self.path))
    }

    /// Imports `related` from the same commit.
    fn add(&self, s: &Session, related: &[&RelatedImport]) -> Result<()> {
        for skill in related.iter().filter(|skill| skill.installed.is_none()) {
            let request = AddImportRequest {
                name: skill.name.clone(),
                source: self.source.clone(),
                path: skill.path.clone(),
                git_ref: Some(self.git_ref.clone()),
                commit: Some(self.commit.clone()),
            };
            let added = s.block(s.client.call::<ep::AddImport>((), &request)).map_err(fetch_hint)?;
            println!("added {} @ {}", added.name, short(&added.new_commit));
        }
        Ok(())
    }

    /// Declares `related` as required by what mentions it, if that is here.
    fn require(&self, s: &Session, related: &[&RelatedImport]) -> Result<()> {
        let own = default_name(&self.source, &self.path);
        let mut by = vec![(own, self.name.clone())];
        by.extend(related.iter().map(|skill| (skill.name.clone(), skill.name.clone())));
        for (called, name) in by {
            let needed: Vec<_> = related.iter().filter(|skill| skill.mentioned_by.contains(&called)).collect();
            if needed.is_empty() {
                continue;
            }
            let set = needed.iter().map(|skill| SetRelation {
                target: ItemRef::Skill(skill.name.clone()),
                kind: RelationKind::Requires,
                source: None,
            });
            let request = EditRelations { item: ItemRef::Skill(name.clone()), set: set.collect(), remove: vec![] };
            answer(s.block(s.client.call::<ep::EditRelations>((), &request)))?;
            let needed: Vec<_> = needed.iter().map(|skill| skill.name.as_str()).collect();
            println!("{} requires {}", terminal_text(&name), terminal_text(&needed.join(", ")));
        }
        Ok(())
    }
}

fn print(related: &[&RelatedImport]) {
    for skill in related {
        let place = match (&skill.installed, &skill.path) {
            (Some(_), _) => "in the repo",
            (None, Some(_)) => "in the source",
            (None, None) => "not in the source",
        };
        let description = skill.description.as_deref().unwrap_or_default();
        println!("{}", terminal_text(&format!("  {:<24} {place:<18} {description}", skill.name)).trim_end());
        let by = skill.mentioned_by.join(", ");
        if let Some(e) = skill.evidence.first() {
            println!("{}", terminal_text(&format!("    {by}, {}:{}: {}", e.path, e.line, e.text)));
        }
    }
}

/// After `add --list`: what the one skill there mentions.
pub(crate) fn list(s: &Session, resolved: &ResolvedSource) {
    let [candidate] = &resolved.candidates[..] else {
        if resolved.candidates.len() > 1 {
            println!("add `--path <path>` to see which other skills one of them mentions");
        }
        return;
    };
    let import = Import {
        name: candidate.default_name.clone(),
        source: resolved.source.clone(),
        git_ref: resolved.git_ref.clone(),
        path: candidate.path.clone(),
        commit: resolved.commit.clone(),
    };
    match import.related(s, &import.commit) {
        Ok(related) if related.is_empty() => {}
        Ok(related) => {
            println!("it mentions these skills:");
            print(&related.iter().collect::<Vec<_>>());
        }
        Err(e) => eprintln!("could not look for the skills it mentions: {e}"),
    }
}

/// `sk1ll add --with`: all that is named, or nothing.
pub(crate) fn add_with(s: &Session, mut request: AddImportRequest, with: &[String], require: bool) -> Result<()> {
    let resolve = ResolveImportRequest {
        link: request.source.clone(),
        path: request.path.clone().unwrap_or_default(),
        git_ref: request.git_ref.clone().unwrap_or_default(),
    };
    let resolved = s.block(s.client.call::<ep::ResolveImport>((), &resolve)).map_err(fetch_hint)?;
    let [candidate] = &resolved.candidates[..] else {
        // The engine says what to do about several, or none.
        s.block(s.client.call::<ep::AddImport>((), &request)).map_err(fetch_hint)?;
        bail!("the link changed meanwhile; try again");
    };
    let mut import = Import {
        name: String::new(),
        source: resolved.source,
        git_ref: resolved.git_ref,
        path: candidate.path.clone(),
        commit: resolved.commit,
    };
    let related = import.related(s, &import.commit)?;
    let mut chosen: Vec<&RelatedImport> = Vec::new();
    for name in with {
        match related.iter().find(|skill| skill.name == *name) {
            Some(skill) if skill.path.is_some() || skill.installed.is_some() => {
                if !chosen.iter().any(|other| other.name == *name) {
                    chosen.push(skill);
                }
            }
            Some(_) => bail!("nothing was added: the source has no skill `{}`", terminal_text(name)),
            None => {
                let names: Vec<_> = related.iter().map(|skill| skill.name.as_str()).collect();
                let names = if names.is_empty() { "no other skill".into() } else { names.join(", ") };
                bail!(
                    "nothing was added: it doesn't mention `{}`; it mentions {}",
                    terminal_text(name),
                    terminal_text(&names)
                );
            }
        }
    }
    request.commit = Some(import.commit.clone());
    let added = s.block(s.client.call::<ep::AddImport>((), &request)).map_err(fetch_hint)?;
    println!("added {} @ {}", added.name, short(&added.new_commit));
    import.name = added.name;
    import.add(s, &chosen)?;
    if require {
        import.require(s, &chosen)?;
    } else if chosen.iter().any(|skill| import.mentions(skill)) {
        suggest_requiring(&import, &chosen);
    }
    Ok(())
}

fn suggest_requiring(import: &Import, related: &[&RelatedImport]) {
    let names = related.iter().filter(|skill| import.mentions(skill)).map(|skill| shell_arg(&skill.name));
    let item = arg(&ItemRef::Skill(import.name.clone()));
    let names = names.collect::<Vec<_>>().join(" ");
    println!("{}", terminal_text(&format!("if it doesn't work without them: `sk1ll requires {item} {names}`")));
}

/// After an `add`: shows what the new import mentions, and asks on a
/// terminal whether to import that too. The add is done, so failing to look
/// is only a note.
pub(crate) fn after_add(s: &Session, name: &str) -> Result<()> {
    let looked = Import::find(s, name).and_then(|import| {
        import.map(|import| import.related(s, &import.commit).map(|related| (import, related))).transpose()
    });
    let (import, related) = match looked {
        Ok(Some((import, related))) if !related.is_empty() => (import, related),
        Ok(_) => return Ok(()),
        Err(e) => {
            eprintln!("could not look for the skills it mentions: {e}");
            return Ok(());
        }
    };
    println!("it mentions these skills:");
    print(&related.iter().collect::<Vec<_>>());
    let offered: Vec<_> = related.iter().filter(|skill| skill.installed.is_none() && skill.path.is_some()).collect();
    let here: Vec<_> = related.iter().filter(|skill| skill.installed.is_some()).collect();
    if !std::io::stdin().is_terminal() {
        for skill in &offered {
            println!("{}", terminal_text(&command(&import, skill)));
        }
        if related.iter().any(|skill| import.mentions(skill) && (skill.installed.is_some() || skill.path.is_some())) {
            suggest_requiring(&import, &[offered, here].concat());
        }
        return Ok(());
    }
    let names = |skills: &[&RelatedImport]| {
        terminal_text(&skills.iter().map(|skill| skill.name.as_str()).collect::<Vec<_>>().join(", ")).into_owned()
    };
    let mut chosen = here;
    if !offered.is_empty() && confirm(&format!("Import {} too?", names(&offered)))? {
        import.add(s, &offered)?;
        chosen.extend(offered);
    }
    if !chosen.is_empty() && confirm(&format!("Declare {} as required, so that sk1ll warns without?", names(&chosen)))?
    {
        import.require(s, &chosen)?;
    }
    Ok(())
}

/// What imports one of them later.
fn command(import: &Import, skill: &RelatedImport) -> String {
    let path = skill.path.as_deref().filter(|path| !path.is_empty()).unwrap_or(".");
    let git_ref = match import.git_ref.as_str() {
        "HEAD" => String::new(),
        git_ref => format!(" --ref {}", shell_arg(git_ref)),
    };
    format!("  sk1ll add {} --path {}{git_ref}", shell_arg(&import.source), shell_arg(path))
}

/// After an `update`: the skills the new version mentions and the old one
/// didn't. Only a note, from what was fetched.
pub(crate) fn after_update(s: &Session, updated: &[ImportUpdated]) {
    for report in updated.iter().filter(|report| report.changed) {
        let Some(old) = &report.old_commit else { continue };
        let Ok(Some(import)) = Import::find(s, &report.name) else { continue };
        let direct = |commit: &str| {
            let related = import.related(s, commit).ok()?;
            Some(related.into_iter().filter(|skill| import.mentions(skill)).collect::<Vec<_>>())
        };
        let (Some(before), Some(after)) = (direct(old), direct(&report.new_commit)) else { continue };
        let new: Vec<_> = after.iter().filter(|skill| !before.iter().any(|old| old.name == skill.name)).collect();
        if !new.is_empty() {
            println!("{} now mentions:", terminal_text(&report.name));
            print(&new);
        }
    }
}
