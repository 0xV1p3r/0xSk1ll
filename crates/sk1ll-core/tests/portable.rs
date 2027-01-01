//! A Machine's configuration as a file: what it holds and leaves out, what
//! reading one refuses, and what restoring one plans.

use sk1ll_core::assignment::ToggleKind;
use sk1ll_core::config_file::Snapshot;
use sk1ll_core::machine::MACHINE_FILE;
use sk1ll_core::portable::{
    AppPreferences, Document, HarnessEffect, KIND, MAX_BYTES, Parts, PathMapping, Plan, Request, Theme, plan,
    read_file, write_file,
};
use sk1ll_core::{Assignment, Collection, Collections, HarnessAssignment, ItemId, MachineConfig, Repo, Result};
use sk1ll_testkit::{Home, Rule, Skill, SkillsRepo, child, write};
use std::fs;
use std::path::{Path, PathBuf};

/// Paths are relative to the process HOME: each case runs in a child with
/// one of its own, with `dirs` in it.
fn at_home(test: &str, dirs: &[&str]) -> Option<PathBuf> {
    if let Some(home) = child::dir() {
        for dir in dirs {
            fs::create_dir_all(home.join(dir)).unwrap();
        }
        return Some(home);
    }
    let home = Home::new();
    let out = home.apply(&mut child::command(test, home.path())).output().unwrap();
    let result = sk1ll_testkit::text(&out);
    assert!(out.status.success() && result.contains("1 passed"), "{result}");
    None
}

fn id(text: &str) -> ItemId {
    ItemId::from_text(text).unwrap()
}

fn load(text: &str) -> MachineConfig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MACHINE_FILE);
    fs::write(&path, text).unwrap();
    MachineConfig::load(&path).unwrap()
}

fn export(config: &str, assignment: &Assignment) -> String {
    Document::of(&load(config), assignment, &[], &Collections::default(), None).export().unwrap().text
}

#[test]
fn the_librarys_marks_are_a_part_of_their_own() {
    use sk1ll_core::content::ContentType;
    use sk1ll_core::library::{Library, LibraryFilters, LibraryPlacement, SavedSearch};
    let search = |name: &str, text: &str| SavedSearch { name: name.into(), search: text.into(), ..Default::default() };
    let filters = LibraryFilters {
        kind: Some(ContentType::Import),
        tag: Some("a \"b\"".into()),
        collection: Some(id("id-work")),
        placement: Some(LibraryPlacement::Unplaced),
        changed_days: Some(7),
        broken: true,
        ..LibraryFilters::default()
    };
    let there = Library {
        favorites: [id("id-pdf"), id("id-gone")].into(),
        pins: vec![id("id-web"), id("id-git")],
        searches: vec![search("Docs", "pdf"), SavedSearch { filters, ..search("Mine", "") }],
    };
    let items = [("skill:pdf", "id-pdf"), ("skill:web", "id-web"), ("rule:git", "id-git"), ("rule:x", "id-x")]
        .map(|(item, i)| (item.parse().unwrap(), Some(id(i))));
    let made = Document::of(&load(""), &Assignment::default(), &[], &sk1ll_core::Collections::default(), None)
        .with_library(there.clone(), &items);
    let text = made.export().unwrap().text;
    assert_eq!(Document::parse(&text).unwrap(), made, "{text}");
    assert!(text.contains("\n  { name = \"web\", id = \"id-web\" },") && !text.contains("id-x"), "{text}");

    // Restoring adds to what is here, and takes nothing away.
    let here = Library {
        favorites: [id("id-pdf")].into(),
        pins: vec![id("id-git"), id("id-x")],
        searches: vec![search("docs", "word"), search("Own", "")],
    };
    let (next, change) = here.restored(&there, &items, &made.names).unwrap();
    assert_eq!(next.pins, [id("id-git"), id("id-x"), id("id-web")]);
    assert_eq!(next.favorites.len(), 2);
    assert_eq!(next.searches.iter().map(|s| &*s.name).collect::<Vec<_>>(), ["Docs", "Mine", "Own"]);
    assert_eq!(change.favorites.iter().map(|m| (&m.id, &m.item)).collect::<Vec<_>>(), [(&id("id-gone"), &None)]);
    assert_eq!(change.pins[0].item, Some("skill:web".parse().unwrap()));
    assert_eq!((change.searches, change.replaced), (vec!["Mine".to_string()], vec!["Docs".to_string()]));
    assert!(!next.restored(&there, &items, &made.names).unwrap().1.changes());

    // A file with nothing else can be restored; a broken one is refused.
    let plan = Here::new("").plan(&document("[library]\npins = [{ id = \"id-pdf\" }]\n"));
    assert_eq!(plan.problems, [""; 0]);
    for bad in [
        "[library]\nstars = []\n",
        "[library]\npins = [{ id = \"\" }]\n",
        "[[library.searches]]\nname = \"\"\n",
        "[[library.searches]]\nname = \"a\"\n[[library.searches]]\nname = \"A\"\n",
        "[[library.searches]]\nname = \"a\"\nfilters = { placement = \"lost\" }\n",
    ] {
        assert!(Document::parse(&document(bad)).is_err(), "{bad}");
    }
}

struct Here {
    repo: SkillsRepo,
    dir: tempfile::TempDir,
    assignment: Assignment,
}

impl Here {
    fn new(machine_toml: &str) -> Self {
        let repo = SkillsRepo::new();
        repo.skill(Skill::new("pdf").id("id-pdf"));
        repo.skill(Skill::new("web").id("id-web"));
        repo.rule(Rule::new("git").id("id-git"));
        repo.commit_all("items");
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join(MACHINE_FILE), machine_toml);
        Self { repo, dir, assignment: Assignment::default() }
    }

    fn machine_toml(&self) -> PathBuf {
        self.dir.path().join(MACHINE_FILE)
    }

    fn open(&self) -> Repo {
        self.repo.open()
    }

    fn request(&self, request: &Request) -> Result<Plan> {
        plan(&self.open(), &self.machine_toml(), &self.assignment, request, "here")
    }

    fn plan(&self, document: &str) -> Plan {
        self.request(&Request { document: document.into(), ..Request::default() }).unwrap()
    }
}

fn effects(plan: &Plan) -> Vec<(&str, HarnessEffect)> {
    plan.harnesses.iter().map(|h| (h.name.as_str(), h.effect)).collect()
}

/// A document with `body` after its header.
fn document(body: &str) -> String {
    format!("kind = \"{KIND}\"\nversion = 1\n{body}")
}

#[test]
fn a_document_reads_back_as_it_was_and_holds_only_what_is_allowed() {
    let Some(home) = at_home("a_document_reads_back_as_it_was_and_holds_only_what_is_allowed", &[".codex"]) else {
        return;
    };
    let config = load(&format!(
        "id = \"secret-machine\"\n[backup]\nautomatic = true\n[notifications]\nenabled = false\n\
         [harnesses.claude]\nenabled = false\nmode = \"copy\"\n\
         [harnesses.work]\npreset = \"claude\"\nhome = \"{}/.claude-work\"\ninstructions = \"\"\n\
         [harnesses.tool]\nskills = \"/opt/tool/skills\"\ninstructions = \"~/.tool/rules\"\ninstructions_format = \"rules\"\n",
        home.display()
    ));
    let mut assignment = Assignment { new_harnesses_default: false, ..Assignment::default() };
    let mut work = HarnessAssignment { new_rules_default: false, ..HarnessAssignment::uniform(true) };
    work.skills.extend([(id("id-pdf"), false), (id("id-gone"), true)]);
    work.rules.insert(id("id-git"), true);
    assignment.harnesses.insert("work".into(), work);
    let app = AppPreferences {
        theme: Some(Theme::Dark),
        sidebar: Some(false),
        editor: Some("zed".into()),
        check_updates: Some(true),
    };
    let items = [("skill:pdf", "id-pdf"), ("rule:git", "id-git"), ("skill:untoggled", "id-other")]
        .map(|(item, i)| (item.parse().unwrap(), Some(id(i))));
    let made = Document::of(&config, &assignment, &items, &Collections::default(), Some(app));
    let exported = made.export().unwrap();
    let text = &exported.text;
    assert_eq!(Document::parse(text).unwrap(), made, "{text}");
    assert_eq!(made.assignment.as_ref(), Some(&assignment));
    assert_eq!(made.detected.iter().collect::<Vec<_>>(), ["codex"], "listed, not pinned");
    assert!(text.contains("home = \"~/.claude-work\""), "{text}");
    assert!(text.contains("\n  { name = \"pdf\", id = \"id-pdf\", enabled = false },"), "{text}");
    let values: String = text.lines().filter(|line| !line.starts_with('#')).collect();
    for left_out in ["secret-machine", "backup", "automatic", "untoggled", home.to_str().unwrap()] {
        assert!(!values.contains(left_out), "{left_out} in {text}");
    }
    assert_eq!(exported.warnings.len(), 1, "{:?}", exported.warnings);
    assert!(exported.warnings[0].contains("/opt/tool/skills"));
}

#[test]
fn a_document_from_elsewhere_is_refused_unless_it_is_one() {
    let toggle = |id: &str| {
        document(&format!(
            "[assignment]\nnew_harnesses_default = true\n[assignment.harnesses.claude]\nnew_skills_default = true\n\
             new_rules_default = true\nskills = [{{ id = {id}, enabled = true }}]\n"
        ))
    };
    assert!(Document::parse(&toggle("\"01J\"")).is_ok());
    let cases = [
        ("", "not a sk1ll configuration file"),
        ("id = \"box\"\n", "not a sk1ll configuration file"),
        ("{\"kind\": 1}", "not a sk1ll configuration file"),
        (&format!("kind = \"{KIND}\"\n"), "no valid format version"),
        (&format!("kind = \"{KIND}\"\nversion = \"1\"\n"), "no valid format version"),
        (&format!("kind = \"{KIND}\"\nversion = 0\n"), "no valid format version"),
        // A newer one says so, whatever else is new in it.
        (&format!("kind = \"{KIND}\"\nversion = 2\nshiny = true\n"), "format version 2, and this sk1ll reads up to 1"),
        (&document("backup = \"git@host:x\"\n"), "unknown field `backup`"),
        (&document("[harnesses.x]\nrun = \"rm\"\n"), "unknown field `run`"),
        (&document("[harnesses.x]\nmode = \"hardlink\"\n"), "unknown variant `hardlink`"),
        (&document("harnesses = 3\n"), "can't be read"),
        (&document("[app]\ntheme = \"pink\"\n"), "unknown variant `pink`"),
        (&document("[harnesses.x]\nskills = \"~/a\\u001b[2J\"\n"), "control characters"),
        (&document("[harnesses.\"x\\u001b[2J\"]\nskills = \"~/a\"\n"), "control characters"),
        (&document("\"\\u001b[2J\" = 1\n"), "\\u{1b}[2J"),
        (&document("detected = [\"\\u202eedualc\"]\n"), "control characters"),
        (&toggle("\"\""), "invalid Item ID"),
        (&toggle("\" 01J \""), "invalid Item ID"),
        (&toggle("\"01J\\n\""), "control characters"),
        (&toggle("\"01J\", name = \"\\u0007\""), "control characters"),
        (&toggle("\"01J\", enabled = false }, { name = \"a\", id = \"01J\""), "listed twice"),
        (&document(&format!("x = {}", "[".repeat(100_000))), "can't be read"),
        (&" ".repeat(MAX_BYTES + 1), "too large"),
    ];
    for (text, why) in cases {
        let error = Document::parse(text).unwrap_err().to_string();
        let shown: String = text.chars().take(200).collect();
        assert!(error.contains(why), "{shown}\n{error}");
        assert!(!error.contains('\u{1b}'), "{error:?}");
        assert!(error.len() < 2000, "{}", error.len());
    }
}

#[test]
fn restoring_what_was_exported_here_changes_nothing() {
    let Some(home) = at_home("restoring_what_was_exported_here_changes_nothing", &[".claude", ".tool"]) else { return };
    // One path spelled out, which the file has as `~/`.
    let toml = format!("[harnesses.tool]\nskills = \"{}/.tool/skills\"\n[harnesses.codex]\n", home.display());
    let here = Here::new(&toml);
    let plan = here.plan(&export(&toml, &here.assignment));
    assert_eq!(effects(&plan), [("codex", HarnessEffect::Unchanged), ("tool", HarnessEffect::Unchanged)]);
    assert_eq!(plan.after, toml);
    assert!(plan.next.is_none() && plan.paused.is_none() && plan.notifications.is_none());
    assert!(!plan.assignment.as_ref().unwrap().changed);
    assert_eq!(plan.blocked(), None);
}

#[test]
fn restoring_keeps_comments_other_keys_and_harnesses_the_file_does_not_have() {
    let Some(_home) =
        at_home("restoring_keeps_comments_other_keys_and_harnesses_the_file_does_not_have", &[".claude", ".codex"])
    else {
        return;
    };
    let mut here = Here::new(
        "# mine\nid = \"box\" # stays\n[backup]\nautomatic = true\n\n# why claude copies\n[harnesses.claude]\n\
         mode = \"copy\" # slow disk\nskills = \"~/.claude/s\"\n\n[harnesses.own]\nskills = \"~/own\"\n",
    );
    // `own` follows this Machine's default for new Harnesses, which the file changes.
    here.assignment.harnesses.insert("codex".into(), HarnessAssignment::all_off());
    let there = Assignment { new_harnesses_default: false, ..Assignment::default() };
    let file = export(
        "id = \"other\"\n[notifications]\nenabled = false\n[harnesses.claude]\nmode = \"symlink\"\n\
         [harnesses.codex]\nenabled = false\n[harnesses.new]\nskills = \"~/new\"\n",
        &there,
    );
    let plan = here.plan(&file);
    assert_eq!(plan.blocked(), None);
    assert_eq!(
        effects(&plan),
        [("claude", HarnessEffect::Changed), ("codex", HarnessEffect::Disabled), ("new", HarnessEffect::Added)]
    );
    assert_eq!(plan.kept, ["own"]);
    for kept in ["# mine\nid = \"box\" # stays\n", "automatic = true", "# why claude copies", "# slow disk"] {
        assert!(plan.after.contains(kept), "{kept}: {}", plan.after);
    }
    assert!(!plan.after.contains("~/.claude/s\""), "{}", plan.after);
    let after = load(&plan.after);
    assert_eq!(after.id, "box");
    assert!(after.backup.automatic && !after.notifications.enabled);
    let next = plan.next.unwrap();
    assert!(!next.new_harnesses_default);
    assert_eq!(next.harness("own"), &HarnessAssignment::uniform(true), "keeps what it had");
    assert!(!next.harnesses.contains_key("codex"), "as in the file: it follows the default");

    // Each part by itself.
    let only = |parts: Parts| here.request(&Request { document: file.clone(), parts, ..Request::default() }).unwrap();
    let none = Parts { harnesses: false, assignment: false, notifications: false, library: false };
    let notifications = only(Parts { notifications: true, ..none });
    assert!(notifications.harnesses.is_empty() && notifications.next.is_none() && notifications.assignment.is_none());
    assert_eq!(load(&notifications.after).harnesses, load(&here.toml()).harnesses);
    let assignment = only(Parts { assignment: true, ..none });
    assert_eq!(assignment.after, here.toml());
    assert!(assignment.next.is_some());
    let harnesses = only(Parts { harnesses: true, ..none });
    assert!(harnesses.next.is_none() && harnesses.paused.is_none());
    assert!(load(&harnesses.after).notifications.enabled);
}

impl Here {
    fn toml(&self) -> String {
        fs::read_to_string(self.machine_toml()).unwrap()
    }
}

#[test]
fn what_cannot_be_restored_is_a_problem_of_its_harness() {
    let Some(home) = at_home("what_cannot_be_restored_is_a_problem_of_its_harness", &[".claude"]) else { return };
    let here = Here::new("[harnesses.mine]\nskills = \"~/mine\"\n");
    let repo = here.repo.root().display().to_string();
    let cases = [
        ("[harnesses.x]\npreset = \"nope\"\n", "no preset `nope`"),
        ("[harnesses.x]\nenabled = true\n", "needs a skills directory"),
        ("[harnesses.x]\nskills = \"relative\"\n", "must be absolute or start with `~/`"),
        ("[harnesses.x]\nskills = \"~/a/../../etc\"\n", "must not contain `..`"),
        ("[harnesses.x]\nskills = \"~/a/../../etc\"\nenabled = false\n", "must not contain `..`"),
        ("[harnesses.x]\nskills = \"/\"\n", "must not be the home directory or `/`"),
        ("[harnesses.x]\npreset = \"claude\"\nhome = \"/a/../b\"\n", "`home` must be a directory path"),
        ("[harnesses.\"../x\"]\nskills = \"~/x\"\n", "invalid Harness name"),
        ("[harnesses.x]\nskills = \"~/.claude/skills\"\n", "overlaps"),
        ("[harnesses.x]\nskills = \"~/mine/inside\"\n", "overlaps"),
        ("[harnesses.x]\nskills = \"~/same\"\n[harnesses.y]\nskills = \"~/same\"\n", "overlaps"),
        (
            "[harnesses.mine]\npreset = \"claude\"\nhome = \"~/.claude-2\"\n",
            "a custom Harness here and a claude Harness",
        ),
        (&format!("[harnesses.x]\nskills = \"{repo}/x\"\n"), "overlaps the skills repo"),
    ];
    for (body, why) in cases {
        let plan = here.plan(&document(body));
        let blocked = plan.blocked().unwrap_or_else(|| panic!("{body}: not refused"));
        assert!(blocked.contains(why), "{body}\n{blocked}");
        assert!(plan.sync.is_empty());
        let row = plan.harnesses.iter().find(|h| h.problem.is_some()).unwrap();
        assert!(row.after.is_none());
    }
    // The other parts can still be restored.
    let request = Request {
        document: document("[harnesses.x]\nskills = \"relative\"\n[notifications]\nenabled = false\n"),
        parts: Parts { harnesses: false, ..Parts::default() },
        ..Request::default()
    };
    assert_eq!(here.request(&request).unwrap().blocked(), None);
    assert!(here.plan(&document("")).blocked().unwrap().contains("nothing to restore"));
    assert!(!home.join("same").exists());
}

#[test]
fn paths_of_another_machine_are_shown_and_mapped() {
    let Some(_home) = at_home("paths_of_another_machine_are_shown_and_mapped", &[".tool", "data"]) else { return };
    let here = Here::new("");
    let file = document(
        "[harnesses.away]\nskills = \"/home/alice/.away/skills\"\ninstructions = \"/home/alice/.away/A.md\"\n\
         [harnesses.disk]\npreset = \"claude\"\nhome = \"/mnt/big/claude\"\n\
         [harnesses.tool]\nskills = \"~/.tool/skills\"\n[harnesses.missing]\nskills = \"~/.missing/skills\"\n",
    );
    let plan = here.plan(&file);
    let paths: Vec<_> = plan.paths.iter().map(|p| (p.from.as_str(), p.exists, p.suggested.as_deref())).collect();
    assert_eq!(
        paths,
        [("/home/alice/.away", false, Some("~/.away")), ("/mnt/big/claude", false, None), ("~/.missing", false, None)]
    );
    let map = |from: &str, to: &str| PathMapping { from: from.into(), to: to.into() };
    let request = |mappings| Request { document: file.clone(), mappings, ..Request::default() };
    let mapped = here
        .request(&request(vec![map("/home/alice/", "~"), map("/mnt/big", "/x"), map("/mnt/big/claude", "~/data")]))
        .unwrap();
    let after = load(&mapped.after);
    assert_eq!(after.harnesses["away"].skills.as_deref(), Some("~/.away/skills"));
    assert_eq!(after.harnesses["disk"].home.as_deref(), Some("~/data"), "the longest prefix wins");
    let disk = mapped.paths.iter().find(|p| p.from == "/mnt/big/claude").unwrap();
    assert!(disk.exists && disk.to == "~/data");
    // Whole components only.
    let partial = here.request(&request(vec![map("/mnt/bi", "~/no")])).unwrap();
    assert_eq!(load(&partial.after).harnesses["disk"].home.as_deref(), Some("/mnt/big/claude"));
    for bad in [map("mnt", "~/x"), map("/mnt", ""), map("/mnt", "~/../x"), map("/mnt", "~x")] {
        assert!(here.request(&request(vec![bad])).unwrap_err().to_string().contains("can't be mapped"));
    }
    let twice = request(vec![map("/mnt", "~/a"), map("/mnt/", "~/b")]);
    assert!(here.request(&twice).unwrap_err().to_string().contains("mapped twice"));
}

#[test]
fn a_harness_that_moves_with_a_new_assignment_is_off_in_between() {
    let Some(_home) = at_home("a_harness_that_moves_with_a_new_assignment_is_off_in_between", &[".claude"]) else {
        return;
    };
    // `w` holds the preset's own place, so the preset comes on once `w` goes off.
    let here =
        Here::new("# c\n[harnesses.w]\npreset = \"claude\"\nhome = \"~/.claude\"\n[harnesses.s]\nskills = \"~/s\"\n");
    assert_eq!(load(&here.toml()).harnesses().keys().collect::<Vec<_>>(), ["s", "w"]);
    let mut there = Assignment::default();
    for name in ["w", "s"] {
        there.harnesses.insert(name.into(), HarnessAssignment::all_off());
    }
    let file = document("[harnesses.w]\npreset = \"claude\"\nhome = \"~/w\"\n[harnesses.s]\nskills = \"~/s\"\n");
    // The Assignment as it is: nothing could go wrong in between.
    assert_eq!(here.plan(&file).paused, None);
    let assignment = export("", &there);
    let file = format!("{file}{}", &assignment[assignment.find("[assignment]").unwrap()..]);
    let plan = here.plan(&file);
    let paused = load(plan.paused.as_deref().unwrap());
    assert_eq!(paused.harnesses().keys().collect::<Vec<_>>(), ["s"], "neither `w` nor the preset under it");
    assert_eq!(plan.paused_names, ["w"]);
    let missing = &here.plan(&file).assignment.unwrap();
    assert_eq!(missing.harnesses.iter().map(|h| h.off.len()).collect::<Vec<_>>(), [3, 3]);
}

#[test]
fn toggles_of_items_this_repo_does_not_have_are_kept() {
    let Some(_home) = at_home("toggles_of_items_this_repo_does_not_have_are_kept", &[]) else { return };
    let here = Here::new("[harnesses.s]\nskills = \"~/s\"\n");
    let file = document(
        "[assignment]\nnew_harnesses_default = true\n[assignment.harnesses.s]\nnew_skills_default = true\n\
         new_rules_default = true\nskills = [{ id = \"id-pdf\", enabled = false }, { name = \"far\", id = \"id-far\", \
         enabled = false }]\n[assignment.harnesses.nowhere]\nnew_skills_default = false\nnew_rules_default = true\n",
    );
    let plan = here.plan(&file);
    let assignment = plan.assignment.unwrap();
    assert_eq!(assignment.missing.len(), 1);
    assert_eq!(assignment.missing[0].name.as_deref(), Some("far"));
    let rows: Vec<_> = assignment.harnesses.iter().map(|h| (h.harness.as_str(), h.synced)).collect();
    assert_eq!(rows, [("nowhere", false), ("s", true)]);
    assert_eq!(assignment.harnesses[1].off.iter().map(ToString::to_string).collect::<Vec<_>>(), ["skill:pdf"]);
    assert_eq!(plan.next.unwrap().harness("s").skills.get(&id("id-far")), Some(&false));
}

/// What a collection's setting does here is previewed by what it holds here.
#[test]
fn collections_go_by_name_and_id_and_are_previewed_per_harness() {
    let Some(_home) = at_home("collections_go_by_name_and_id_and_are_previewed_per_harness", &[]) else { return };
    let toml = "[harnesses.s]\nskills = \"~/s\"\n";
    let mut there = Assignment::default();
    let mut s = HarnessAssignment::all_off();
    s.collections.extend([(id("c-docs"), true), (id("c-far"), false)]);
    there.harnesses.insert("s".into(), s);
    let named = ["c-docs", "c-far", "c-unset"].into_iter().fold(Collections::default(), |all, c| {
        let (name, items) = (c.trim_start_matches("c-").to_uppercase(), Default::default());
        all.with(Collection { id: id(c), name, description: None, items })
    });
    let document = Document::of(&load(toml), &there, &[], &named, None);
    let text = document.export().unwrap().text;
    assert_eq!(Document::parse(&text).unwrap(), document);
    assert!(text.contains("{ name = \"DOCS\", id = \"c-docs\", enabled = true }"), "{text}");
    assert!(text.contains("version = 1\n") && !text.contains("UNSET"), "{text}");

    let here = Here::new(toml);
    let holds = |items: &str| {
        here.repo.write("collections.toml", &format!("[collections.c-docs]\nname = \"Docs here\"\nitems = [{items}]\n"))
    };
    holds("\"id-pdf\", \"id-git\"");
    let plan = here.plan(&text);
    let assignment = plan.assignment.as_ref().unwrap();
    let [row] = &assignment.harnesses[..] else { panic!("{assignment:?}") };
    let set: Vec<_> = row.collections.iter().map(|c| (c.name.as_deref(), c.before, c.after)).collect();
    assert_eq!(set, [(Some("Docs here"), None, Some(true)), (None, None, Some(false))]);
    assert_eq!(row.off.iter().map(ToString::to_string).collect::<Vec<_>>(), ["skill:web"]);
    let missing: Vec<_> = assignment.missing.iter().map(|m| (m.kind, m.name.as_deref())).collect();
    assert_eq!(missing, [(ToggleKind::Collection, Some("FAR"))]);
    assert_eq!(here.plan(&text).fingerprint, plan.fingerprint);
    holds("\"id-pdf\", \"id-git\", \"later\"");
    assert_ne!(here.plan(&text).fingerprint, plan.fingerprint, "it holds something else now");
}

#[test]
fn a_file_is_private_and_replaced_only_when_asked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    write_file(&path, "one", false).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(write_file(&path, "two", false).unwrap_err().to_string().contains("exists already"));
    assert_eq!(read_file(&path).unwrap(), "one");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(write_file(&link, "two", false).is_err());
    write_file(&link, "two", true).unwrap();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(read_file(&link).unwrap(), "two");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(write_file(dir.path(), "x", true).is_err());

    assert!(read_file(dir.path()).unwrap_err().to_string().contains("not a file"));
    fs::write(&path, vec![b' '; MAX_BYTES + 1]).unwrap();
    assert!(read_file(&path).unwrap_err().to_string().contains("too large"));
    fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(read_file(&path).unwrap_err().to_string().contains("not a text file"));
    assert!(read_file(Path::new("/dev/zero")).unwrap_err().to_string().contains("not a file"));
    assert_eq!(Snapshot::take(&path).unwrap().path(), path);
}
