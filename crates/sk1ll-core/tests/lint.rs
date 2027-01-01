//! `lint::lint` on real skills repos, whole and damaged.

mod common;

use common::{Scratch, snapshot, write};
use sk1ll_core::lint::{Finding, LintReport, Severity, lint};
use sk1ll_testkit::{Rule, Skill, SkillsRepo};
use std::{fs, os::unix::fs::symlink, path::Path};

const IMPORT: &str = "[import.web]\nid = 'web-id'\nsource = 'github:o/r'\n";

struct Fixture {
    _scratch: Scratch,
    repo: SkillsRepo,
}

impl Fixture {
    fn new() -> Self {
        let scratch = Scratch::new();
        let repo = SkillsRepo::init(scratch.join("repo"));
        Self { _scratch: scratch, repo }
    }

    /// Lints, and checks that this changed nothing.
    #[track_caller]
    fn lint(&self) -> LintReport {
        let before = snapshot(self.repo.root());
        let report = lint(self.repo.root()).unwrap();
        assert_eq!(snapshot(self.repo.root()), before, "lint only reads");
        report
    }
}

/// `error code path:line`, with `warning` or `possible` for the others.
fn brief(finding: &Finding) -> String {
    let grade = match (finding.severity, finding.uncertain) {
        (Severity::Error, false) => "error",
        (Severity::Warning, false) => "warning",
        (Severity::Warning, true) => "possible",
        (Severity::Error, true) => panic!("an uncertain error: {finding:?}"),
    };
    let line = finding.line.map(|line| format!(":{line}")).unwrap_or_default();
    format!("{grade} {} {}{line}", finding.code, finding.path)
}

fn briefs(report: &LintReport) -> Vec<String> {
    report.findings.iter().map(brief).collect()
}

fn skill(name: &str) -> Skill {
    Skill::new(name).id(&format!("{name}-id"))
}

const REALISTIC: &str = r##"# PDF

Read [the guide](references/guide.md#forms), its [German version](<references/guide de.md> "Deutsch"),
[again](references/guide%20de.md?raw=1) and [the folder](./references/).
See [the site](https://example.com/missing.md), [mail](mailto:a@example.com), <https://example.com>,
[below](#usage), [a system file](/etc/hosts), [a template](references/{topic}.md) and [by reference][guide].

![logo](assets/logo.svg)

[guide]: references/guide.md
[^1]: footnote.md

<!-- [old](references/old.md) `scripts/old.py`

still a comment: [old](old.md) -->

## Usage

Links look like `[text](gone.md)`.

```markdown
[an example](gone.md) and scripts/gone.py
```

```sh
python scripts/check.py --out "$OUT/scripts/out.py" assets/*.svg
python ./scripts/check.py references/<topic>.md
```

Run `scripts/check.py`, `scripts/your-script.py`, `scripts/{name}.py`, `src/main.rs`, `and/or`, `path/to/x.md`,
`https://example.com/scripts/x.py` or `scripts/build`. [`scripts/remote.py`](https://example.com/remote.py)
"##;

#[test]
fn healthy_items_have_no_findings() {
    let f = Fixture::new();
    f.repo.skill(
        skill("pdf")
            .body(REALISTIC)
            .file("references/guide.md", "Back to [the skill](../SKILL.md) and `scripts/check.py`. [de](guide%20de.md)")
            .file("references/guide de.md", "Hallo")
            .file("assets/logo.svg", "<svg/>")
            .file("scripts/check.py", "print()"),
    );
    f.repo.write("personal/sk1ll/SKILL.md", sk1ll_core::bundled::skill("sk1ll").unwrap());
    f.repo.write("personal/sk1ll/.sk1ll-id", "sk1ll-id\n");
    f.repo
        .write("personal/crlf/SKILL.md", "---\r\nname: crlf\r\ndescription: >\r\n  Two\r\n  lines\r\n---\r\nBody\r\n");
    f.repo.write("personal/crlf/.sk1ll-id", "crlf-id\n");
    f.repo.write("personal/README.md", "Not an item: [x](gone.md)");
    f.repo.write("personal/.sk1ll-stage-x/SKILL.md", "being written");
    f.repo
        .rule(Rule::new("git").id("git-id").body("Use [Conventional Commits](https://example.com) and `src/x.rs`.\n"));
    f.repo
        .write("instructions/scoped.md", "---\nid: scoped-id\nharnesses: [claude]\npaths: ['*.rs']\n---\nBe terse.\n");
    // A locally modified Import isn't lint.
    f.repo.write("sk1ll.toml", IMPORT);
    f.repo.write("imported/web/SKILL.md", "---\nname: web\ndescription: Web\n---\n");
    let report = f.lint();
    assert_eq!(briefs(&report), Vec::<String>::new());
    assert_eq!(report.checked, 6);
}

#[test]
fn problems_with_one_item() {
    type Files = &'static [(&'static str, &'static str)];
    let cases: &[(&str, Files, &[&str])] = &[
        ("no SKILL.md", &[("personal/a/notes.md", "[x](gone.md)")], &["error missing-skill-md personal/a"]),
        ("misspelled SKILL.md", &[("personal/a/skill.md", "x")], &["error missing-skill-md personal/a"]),
        ("a tool's own folder", &[("personal/.idea/x.xml", "x")], &[]),
        (
            "no frontmatter",
            &[("personal/a/SKILL.md", "# A\n[x](gone.md)\n")],
            &["error missing-frontmatter personal/a/SKILL.md:1", "error broken-link personal/a/SKILL.md:2"],
        ),
        (
            "unterminated frontmatter",
            &[("personal/a/SKILL.md", "---\nname: a\n")],
            &["error unterminated-frontmatter personal/a/SKILL.md:1"],
        ),
        (
            "frontmatter harnesses accept that isn't YAML",
            &[("personal/a/SKILL.md", "---\nname: a\ndescription: Use this: always\n---\n")],
            &["possible frontmatter-not-yaml personal/a/SKILL.md:3"],
        ),
        (
            "empty description, another name",
            &[("personal/a/SKILL.md", "---\nname: b\ndescription: ''\n---\n")],
            &["error missing-description personal/a/SKILL.md:3", "warning name-mismatch personal/a/SKILL.md:2"],
        ),
        (
            "a skill only the user starts",
            &[("personal/a/SKILL.md", "---\nname: a\ndisable-model-invocation: true\n---\n")],
            &["warning missing-description personal/a/SKILL.md:1"],
        ),
        (
            "no name",
            &[("personal/a/SKILL.md", "---\ndescription: A\n---\n")],
            &["warning missing-name personal/a/SKILL.md:1"],
        ),
        (
            "an odd folder name",
            &[("personal/a b/SKILL.md", "---\nname: a b\ndescription: A\n---\n"), ("personal/a b/.sk1ll-id", "x")],
            &["warning invalid-name personal/a b"],
        ),
        (
            "an unreadable Item ID",
            &[("personal/a/SKILL.md", "---\nname: a\ndescription: A\n---\n"), ("personal/a/.sk1ll-id", "\n")],
            &["error invalid-item-id personal/a/.sk1ll-id"],
        ),
        (
            "a Rule sync refuses",
            &[("instructions/r.md", "---\nid: r\nharnesses: 1\n---\nx")],
            &["error invalid-rule-frontmatter instructions/r.md:1"],
        ),
        (
            "a Rule with bad YAML",
            &[("instructions/r.md", "---\nid: r\nx: y: z\n---\nx")],
            &["error invalid-rule-frontmatter instructions/r.md:3"],
        ),
        (
            "an unterminated Rule",
            &[("instructions/r.md", "---\nid: r\n")],
            &["error unterminated-frontmatter instructions/r.md:1"],
        ),
        ("an empty Rule", &[("instructions/r.md", "---\nid: r\n---\n\n")], &["warning empty-rule instructions/r.md"]),
        ("no Item ID", &[("instructions/r.md", "Be terse.")], &["warning missing-item-id instructions/r.md"]),
        (
            "links in a Rule",
            &[("instructions/r.md", "---\nid: r\n---\n[a](other.md)\n[b](https://x.y/z.md) [c](#c)\n[text](url)\n")],
            &[
                "warning relative-link-in-rule instructions/r.md:4",
                "possible relative-link-in-rule instructions/r.md:6",
            ],
        ),
    ];
    for (case, files, expected) in cases {
        let f = Fixture::new();
        for (path, text) in *files {
            f.repo.write(path, text);
            // Item IDs are a case of their own.
            if let Some(dir) = path.strip_suffix("SKILL.md")
                && !f.repo.root().join(dir).join(".sk1ll-id").exists()
            {
                f.repo.write(&format!("{dir}.sk1ll-id"), "a-id");
            }
        }
        let report = f.lint();
        assert_eq!(briefs(&report), *expected, "{case}: {report:#?}");
        assert!(report.findings.iter().all(|f| f.item.is_some() && !f.message.is_empty() && !f.action.is_empty()));
    }
}

#[test]
fn references_that_lead_nowhere() {
    let body = "[a](references/gone.md)\n![b](gone.png \"t\")\n\n[c][ref]\n\n[d](../other/SKILL.md) [e](References/Real.md)\n\
                [text](url)\n\nRun `scripts/gone.py`, `python scripts/gone.py` and `extra/gone.txt`.\n\n\
                ```bash\ncd x\npython scripts/run.py\n```\n\n[ref]: <references/not here.md>\n";
    let f = Fixture::new();
    f.repo.skill(
        skill("a")
            .body(body)
            .file("references/real.md", "[up](../SKILL.md) [gone](SKILL.md) [out](../../b/SKILL.md)\n")
            .file("extra/x.txt", ""),
    );
    let report = f.lint();
    // The body starts at line 5.
    assert_eq!(
        briefs(&report),
        [
            "error broken-link personal/a/SKILL.md:5",
            "error broken-link personal/a/SKILL.md:6",
            "error broken-link personal/a/SKILL.md:8",
            "error broken-link personal/a/SKILL.md:10",
            "error broken-link personal/a/references/real.md:1",
            "warning link-leaves-item personal/a/SKILL.md:10",
            "possible broken-link personal/a/SKILL.md:11",
            "possible missing-file personal/a/SKILL.md:13",
            "possible missing-file personal/a/SKILL.md:13",
            "possible missing-file personal/a/SKILL.md:17",
            "warning link-leaves-item personal/a/references/real.md:1",
        ]
    );
    assert!(report.findings[3].action.contains("references/real.md"), "{:?}", report.findings[3]);
}

/// Errors with the repo and with single items at once: each is reported,
/// and so is what is wrong with the rest.
#[test]
fn requirements_must_be_there_and_not_go_in_a_circle() {
    let f = Fixture::new();
    for name in ["a", "b", "c"] {
        f.repo.skill(skill(name));
    }
    let relations = r#"
[relations.a-id]
requires = [{ item = "skill:b", id = "b-id" }, { item = "skill:gone", source = "github:o/r" }]
[relations.b-id]
requires = [{ item = "skill:a", id = "a-id" }]
recommends = [{ item = "skill:not-there" }]
[relations.c-id]
requires = [{ item = "skill:$(x)", id = "x" }]
[relations.deleted-id]
requires = [{ item = "skill:gone" }]
"#;
    f.repo.write("relations.toml", relations);
    let report = f.lint();
    assert_eq!(
        briefs(&report),
        [
            "error missing-requirement relations.toml",
            "error missing-requirement relations.toml",
            "warning requirement-cycle relations.toml",
        ]
    );
    let [gone, hostile, cycle] = &report.findings[..] else { unreachable!() };
    assert_eq!(gone.item, Some("skill:a".parse().unwrap()));
    assert!(gone.action.contains("github:o/r") && gone.action.contains("sk1ll requires skill:a --remove skill:gone"));
    assert!(!hostile.action.contains("$("), "{hostile:?}");
    assert!(cycle.message.ends_with("`skill:a` requires `skill:b` requires `skill:a`"), "{cycle:?}");
}

#[test]
fn a_damaged_repo_is_linted_whole() {
    let f = Fixture::new();
    f.repo.write("sk1ll.toml", "[import.web]\nsource = \n");
    f.repo.write("sk1ll.lock", "skills = 1\n");
    f.repo.write("tags.toml", "[tags]\na = 'docs'\n");
    f.repo.write("collections.toml", "[collections.c]\nname = 1\n");
    f.repo.write("relations.toml", "[relations.a]\nrequires = 'x'\n");
    f.repo.skill(Skill::new("a").id("same"));
    f.repo.skill(Skill::new("b").id("same"));
    f.repo.skill(skill("c").body("[x](gone.md)"));
    f.repo.write("imported/web/SKILL.md", "---\nname: web\ndescription: Web\n---\n[x](gone.md)\n");
    f.repo.write("instructions/bad.md", "---\n{: \n---\nx");
    f.repo.write("instructions/latin.md", "");
    fs::write(f.repo.root().join("instructions/latin.md"), b"caf\xe9").unwrap();
    f.repo.write("instructions/plain.md", "Be terse.");
    f.repo.write("personal/.sk1ll-stage-rename-1-x/SKILL.md", "x");
    assert!(sk1ll_core::Repo::open(f.repo.root()).is_err());
    let report = f.lint();
    let found = briefs(&report);
    assert_eq!(
        found.iter().filter(|line| !line.contains("instructions/bad.md")).collect::<Vec<_>>(),
        [
            "error invalid-collections collections.toml:2",
            "error stranded-rename personal/.sk1ll-stage-rename-1-x",
            "error invalid-relations relations.toml:2",
            "error invalid-lock sk1ll.lock:1",
            "error invalid-manifest sk1ll.toml:2",
            "error invalid-tags tags.toml:2",
            "error shared-item-id personal/a/.sk1ll-id",
            "error shared-item-id personal/b/.sk1ll-id",
            "error broken-link personal/c/SKILL.md:5",
            "error not-utf8 instructions/latin.md",
            "warning broken-link imported/web/SKILL.md:5",
            "warning missing-item-id instructions/plain.md",
        ]
    );
    assert!(
        found.iter().any(|line| line.starts_with("error invalid-rule-frontmatter instructions/bad.md")),
        "{found:?}"
    );
    assert_eq!(report.checked, 7);
    let shared = report.findings.iter().find(|f| f.code == "shared-item-id").unwrap();
    assert!(shared.message.contains("`skill:b`") && shared.action.contains("sk1ll repair-ids"), "{shared:?}");
    assert!(report.findings.iter().all(|f| !f.message.contains(['\n', '|'])), "{report:#?}");

    fs::remove_file(f.repo.root().join("sk1ll.toml")).unwrap();
    assert!(briefs(&f.lint()).contains(&"error invalid-manifest sk1ll.toml".into()));
    assert!(lint(&f.repo.root().join("nowhere")).is_err());
}

#[test]
fn collections_a_merge_left_odd_are_warnings_at_most() {
    let f = Fixture::new();
    f.repo.skill(skill("a"));
    f.repo.write(
        "collections.toml",
        "[collections.c1]\nname = \"Docs\"\nitems = [\"a-id\"]\n[collections.c2]\nname = \"docs\"\nitems = [\"gone\"]\n",
    );
    let report = f.lint();
    assert_eq!(
        briefs(&report),
        ["possible absent-member collections.toml", "warning duplicate-collection collections.toml"]
    );
    assert!(report.findings[1].message.contains("`Docs` (c1), `docs` (c2)"), "{report:?}");
    assert!(report.findings[0].message.contains("gone"), "{report:?}");
}

#[test]
fn an_imports_content_is_a_warning_at_most() {
    let f = Fixture::new();
    f.repo.write(
        "sk1ll.toml",
        &format!("{IMPORT}[import.gone]\nid = 'gone-id'\nsource = 'github:o/gone'\n[import.new]\nsource = 'x'\n"),
    );
    f.repo.write("imported/web/SKILL.md", "---\nname: other\n---\n[x](gone.md) `scripts/gone.py`\n");
    f.repo.write("imported/new/README.md", "x");
    f.repo.write("imported/stray/SKILL.md", "---\nname: stray\ndescription: S\n---\n");
    let report = f.lint();
    assert_eq!(
        briefs(&report),
        [
            "error missing-import imported/gone",
            "error undeclared-import imported/stray",
            "warning missing-skill-md imported/new",
            "warning missing-description imported/web/SKILL.md:1",
            "possible name-mismatch imported/web/SKILL.md:2",
            "warning broken-link imported/web/SKILL.md:4",
            "possible missing-file imported/web/SKILL.md:4",
        ]
    );
    for finding in report.findings.iter().filter(|f| f.path.starts_with("imported/web")) {
        assert!(finding.action.contains("upstream") && finding.action.contains("sk1ll fork web"), "{finding:?}");
    }
    assert_eq!(report.checked, 4);
}

/// Nothing outside an item is read or looked for, and nothing but regular
/// files of up to 1 MiB is opened.
#[test]
fn reading_stays_inside_the_item() {
    let f = Fixture::new();
    let outside = f.repo.root().parent().unwrap().join("outside");
    write(&outside.join("SKILL.md"), "[secret](gone.md)");
    let dir = f.repo.skill(
        skill("a")
            .body("[a](linked.md) [b](folder/any.md) [c](loop.md)\n[d](../../../outside/SKILL.md) [e](pipe.md)\n")
            .file("big.md", &format!("[x](gone.md){}", " ".repeat(1024 * 1024))),
    );
    symlink(outside.join("SKILL.md"), dir.join("linked.md")).unwrap();
    symlink(&outside, dir.join("folder")).unwrap();
    symlink("loop.md", dir.join("loop.md")).unwrap();
    let mkfifo = |path: &Path| assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    mkfifo(&dir.join("pipe.md"));
    let personal = f.repo.root().join("personal");
    symlink(&outside, personal.join("away")).unwrap();
    symlink("a", personal.join("alias")).unwrap();
    // SKILL.md as a symlink: to a file of the skill, and out of it.
    for (name, target) in [("b", "real.md".into()), ("c", outside.join("SKILL.md"))] {
        let dir = personal.join(name);
        write(&dir.join("real.md"), "---\nname: b\n---\n");
        write(&dir.join(".sk1ll-id"), &format!("{name}-id"));
        symlink(target, dir.join("SKILL.md")).unwrap();
    }
    symlink(outside.join("SKILL.md"), f.repo.root().join("instructions/r.md")).unwrap();
    let report = lint(f.repo.root()).unwrap();
    let found: Vec<String> = briefs(&report).into_iter().filter(|line| !line.contains("personal/alias")).collect();
    assert_eq!(
        found,
        [
            // `alias` is `a` again, so it shares its Item ID.
            "error shared-item-id personal/a/.sk1ll-id",
            "error missing-description personal/b/SKILL.md:1",
            "error not-a-file instructions/r.md",
            "warning link-leaves-item personal/a/SKILL.md:6",
            "possible file-too-large personal/a/big.md",
            "warning not-a-file personal/a/pipe.md",
            "warning symlink-out-of-repo personal/away",
            "warning missing-item-id personal/away/SKILL.md",
            "warning skill-md-symlink personal/c/SKILL.md",
        ],
        "{report:#?}"
    );
}

#[test]
fn a_declared_import_without_files_is_missing_whatever_is_in_its_place() {
    for place in ["file", "empty folders"] {
        let f = Fixture::new();
        f.repo.write("sk1ll.toml", IMPORT);
        let path = f.repo.root().join("imported/web");
        if place == "file" {
            write(&path, "not a folder");
        } else {
            fs::create_dir_all(path.join("references")).unwrap();
        }
        assert_eq!(briefs(&f.lint()), ["error missing-import imported/web"], "{place}");
    }
}

/// Advice is copied into a shell, and a folder can have any name.
#[test]
fn advice_never_puts_an_invalid_name_into_a_command() {
    let f = Fixture::new();
    f.repo.write("imported/demo; echo demo/SKILL.md", "[x](gone.md)\n");
    let report = f.lint();
    assert!(report.findings.iter().any(|finding| finding.code == "undeclared-import"), "{report:?}");
    for finding in &report.findings {
        assert!(!finding.action.contains("; echo"), "{finding:?}");
    }
}
