use super::*;

use sk1ll_gui::commands::ConfigFile;

pub fn golden() -> Value {
    let app = || AppPreferences {
        theme: Some(Theme::Dark),
        sidebar: Some(false),
        editor: Some("zed".into()),
        check_updates: Some(true),
    };
    let choice = |enabled| HarnessChoice {
        name: "claude".into(),
        installed: true,
        enabled,
        harness: claude(),
        preset: true,
        configured: true,
        available: false,
        setup_warning: None,
    };
    let row = |effect, before, after, problem: Option<&str>| HarnessRestore {
        name: "claude".into(),
        effect,
        before,
        after,
        problem: problem.map(Into::into),
    };
    let request = |fingerprint: Option<&str>| RestoreConfigRequest {
        request: sk1ll_core::portable::Request {
            document: "kind = \"sk1ll-machine-configuration\"\n".into(),
            parts: RestoreParts { notifications: false, ..RestoreParts::default() },
            mappings: vec![PathMapping { from: "/mnt/data".into(), to: "~/data".into() }],
        },
        fingerprint: fingerprint.map(Into::into),
    };
    let on = Switched { before: false, after: true };
    let assignment = AssignmentRestore {
        changed: true,
        new_harnesses_default: Some(on),
        harnesses: vec![HarnessAssignmentRestore {
            harness: "claude".into(),
            synced: true,
            new_skills_default: Some(on),
            new_rules_default: None,
            collections: vec![CollectionChange {
                id: id("01J0RELEASE"),
                name: Some("Release work".into()),
                before: None,
                after: Some(true),
            }],
            on: vec![item("skill:deploy")],
            off: vec![item("rule:style")],
        }],
        missing: vec![
            MissingItem { kind: ToggleKind::Skill, id: id("01J0GONE"), name: Some("gone".into()) },
            MissingItem { kind: ToggleKind::Rule, id: id("01J0OTHER"), name: None },
            MissingItem { kind: ToggleKind::Collection, id: id("01J0ELSEWHERE"), name: Some("Elsewhere".into()) },
        ],
    };
    let placement = |kind: &str| PlacementView {
        harness: "claude".into(),
        kind: kind.into(),
        item: "skill".into(),
        name: "deploy".into(),
        dest: "/home/dev/.claude/skills/deploy".into(),
        reason: None,
    };
    json!({
        "app_preferences": [sample(app()), sample(AppPreferences::default())],
        "theme": by_name([Theme::System, Theme::Light, Theme::Dark]),
        "export_request": [
            sample(ExportConfigRequest { app: Some(app()) }), sample(ExportConfigRequest::default()),
        ],
        "exported": sample(ExportedConfig {
            text: "kind = \"sk1ll-machine-configuration\"\n".into(),
            warnings: vec!["tool uses /opt/tool".into()],
        }),
        "config_file": sample(ConfigFile { path: "~/laptop.toml".into(), text: "version = 1\n".into() }),
        "restore_request": [sample(request(None)), sample(request(Some("sha256:12")))],
        "harness_effect": by_tag("effect", [
            row(HarnessEffect::Added, None, Some(choice(true)), None),
            row(HarnessEffect::Changed, Some(choice(true)), None, Some("`claude` overlaps")),
            row(HarnessEffect::Enabled, Some(choice(false)), Some(choice(true)), None),
            row(HarnessEffect::Disabled, Some(choice(true)), Some(choice(false)), None),
            row(HarnessEffect::Unchanged, Some(choice(true)), Some(choice(true)), None),
        ]),
        "preview": sample(RestoreConfigPreview {
            fingerprint: "sha256:12".into(),
            path: "/home/dev/.config/sk1ll/machine.toml".into(),
            contents: RestoreParts::default(),
            harnesses: vec![row(HarnessEffect::Enabled, Some(choice(false)), Some(choice(true)), None)],
            kept: vec!["agents".into()],
            not_detected: vec!["codex".into()],
            paths: vec![PathReview {
                from: "/home/ada/tool".into(),
                to: "/home/ada/tool".into(),
                harnesses: vec!["tool".into()],
                exists: false,
                portable: false,
                suggested: Some("~/tool".into()),
            }],
            assignment: Some(assignment),
            notifications: Some(on),
            library: Some(LibraryRestore {
                favorites: vec![RestoredMark {
                    id: id("01J0DEPLOY"),
                    item: Some(item("skill:deploy")),
                    name: Some("deploy".into()),
                }],
                pins: vec![RestoredMark { id: id("01J0GONE"), item: None, name: None }],
                searches: vec!["Drafts".into()],
                replaced: vec!["Docs".into()],
            }),
            app: Some(app()),
            placed: vec![placement("remove")],
            sync: vec![placement("create")],
            problems: vec!["nothing to restore".into()],
            warnings: vec!["an earlier restore stopped half-way".into()],
            unfinished: true,
        }),
        "restored": [
            sample(RestoredConfig { complete: true, paused: vec![], previous: None, errors: vec![] }),
            sample(RestoredConfig {
                complete: false,
                paused: vec!["claude".into()],
                previous: Some("/home/dev/.local/state/sk1ll/machine-before-restore.pending.toml".into()),
                errors: vec!["machine.toml was edited meanwhile".into()],
            }),
        ],
    })
}
