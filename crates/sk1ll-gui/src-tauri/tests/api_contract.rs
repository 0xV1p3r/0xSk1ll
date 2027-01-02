//! The contract between the local API types the GUI consumes and `ui/src/types.ts`.
//!
//! Representative values of every type (and every enum variant) are serialized and compared with the golden files
//! in `crates/sk1ll-gui/contract/`, then read back to prove they round-trip. Assignment changes and updates, which
//! linked Machines exchange too, have their sample in `crates/sk1ll-proto/tests/wire.json` instead, checked by that
//! crate's `wire.rs`. `ui/src/apiContract.ts` assigns the same files to the `types.ts` types, so
//! `pnpm tsc` fails when the two sides drift apart.
//!
//! Enums are written as objects keyed by their serialized name (a tagged enum by its tag), so the TypeScript side
//! sees each variant name as a literal key and can compare the set with its union. `SK1LL_BLESS=1` rewrites the files.
#![cfg(unix)]

#[path = "contract/activity.rs"]
mod contract_activity;
#[path = "contract/assignment_history.rs"]
mod contract_assignment_history;
#[path = "contract/collections.rs"]
mod contract_collections;
#[path = "contract/history.rs"]
mod contract_history;
#[path = "contract/library.rs"]
mod contract_library;
#[path = "contract/portable.rs"]
mod contract_portable;
#[path = "contract/recovery.rs"]
mod contract_recovery;
#[path = "contract/relations.rs"]
mod contract_relations;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use sk1ll_core::draft::Unkept;
use sk1ll_core::imports::{FileWarning, ImportCommit, ImportState, WarningKind};
use sk1ll_core::recovery::{Source as RecoverySource, State as RecoveryState};
use sk1ll_core::sync::unmanaged::{Location, Variant};
use sk1ll_core::{Change, Harness, HarnessAssignment, InstructionsFormat, ItemId, LinkMode};
use sk1ll_daemon::local_api::*;
use sk1ll_daemon::service::{Manager, Started};
use sk1ll_gui::commands::CommandError;
use sk1ll_gui::editors::{EditorKind, EditorView, EditorsView};
use sk1ll_gui::events::ConnectionEvent;
use sk1ll_gui::service::ServiceInfo;
use sk1ll_gui::updates::{AvailableUpdate, Progress};
use sk1ll_proto::{
    ConflictRef, ImportError, ReportedCollection, ReportedHarness, ReportedItem, ToggleChange, ToggleKind,
};

/// `value` as JSON, after checking that the JSON reads back as the same value.
fn sample<T: Serialize + DeserializeOwned>(value: T) -> Value {
    let json = serde_json::to_value(&value).expect("serializing a sample");
    let back: T = serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{json} does not read back: {e}"));
    assert_eq!(serde_json::to_value(&back).unwrap(), json, "a sample changed on its way back");
    json
}

/// For the few types that are only ever written (the Daemon's service enums).
fn written<T: Serialize>(value: T) -> Value {
    serde_json::to_value(&value).expect("serializing a sample")
}

/// Samples keyed by their serialized name, or by the value of their `tag` field.
fn keyed(samples: impl IntoIterator<Item = Value>, tag: Option<&str>) -> Value {
    let mut map = Map::new();
    for json in samples {
        let key = tag.map_or(&json, |tag| &json[tag]).as_str().unwrap_or_else(|| panic!("no key in {json}")).to_owned();
        assert!(map.insert(key.clone(), json).is_none(), "two samples of `{key}`");
    }
    Value::Object(map)
}

fn by_name<T: Serialize + DeserializeOwned>(values: impl IntoIterator<Item = T>) -> Value {
    keyed(values.into_iter().map(sample), None)
}

fn by_tag<T: Serialize + DeserializeOwned>(tag: &str, values: impl IntoIterator<Item = T>) -> Value {
    keyed(values.into_iter().map(sample), Some(tag))
}

fn item(text: &str) -> ItemRef {
    text.parse().unwrap()
}

fn id(text: &str) -> ItemId {
    text.parse().unwrap()
}

fn harness(
    skills: &str,
    instructions: Option<&str>,
    instructions_format: InstructionsFormat,
    mode: LinkMode,
) -> Harness {
    let (skills, instructions) = (Some(skills.into()), instructions.map(Into::into));
    Harness { kind: None, home: None, skills, instructions, instructions_format, mode }
}

fn claude() -> Harness {
    let paths = harness("~/.claude/skills", Some("~/.claude/CLAUDE.md"), InstructionsFormat::Block, LinkMode::Symlink);
    Harness { kind: Some("claude".into()), home: Some("~/.claude".into()), ..paths }
}

fn report() -> MachineReport {
    MachineReport {
        baseline: Some("9f3c2a17d4e1".into()),
        drafts: vec![item("skill:release-notes"), item("rule:style")],
        unpushed: vec![item("skill:release-notes")],
        items: vec![ReportedItem { placed_in: None, item: item("skill:deploy"), id: id("01J0DEPLOY") }],
        collections: Some(vec![ReportedCollection {
            id: id("01J0RELEASE"),
            name: "Release work".into(),
            items: vec![id("01J0DEPLOY")],
        }]),
        inventory_complete: false,
        inventory_error: Some("could not read ~/.codex/skills".into()),
        conflicts: vec![ConflictRef { item: item("skill:code-review"), harness: "codex".into() }],
        harnesses: vec![
            ReportedHarness { name: "claude".into(), kind: Some("claude".into()) },
            ReportedHarness { name: "claude_2".into(), kind: Some("claude".into()) },
            ReportedHarness { name: "agents".into(), kind: None },
        ],
        blocked: true,
        clashes: vec![item("skill:deploy")],
        pull_pending: None,
        behind: true,
        diverged: true,
        push_refused: Some("the backup refused the push".into()),
    }
}

fn assignment() -> Assignment {
    let claude = HarnessAssignment {
        new_skills_default: true,
        new_rules_default: false,
        skills: BTreeMap::from([(id("01J0DEPLOY"), false)]),
        rules: BTreeMap::from([(id("01J0STYLE"), true)]),
        collections: BTreeMap::from([(id("01J0RELEASE"), true)]),
    };
    Assignment { harnesses: BTreeMap::from([("claude".into(), claude)]), new_harnesses_default: true }
}

fn placement(kind: &str, reason: Option<&str>) -> PlacementView {
    PlacementView {
        harness: "claude".into(),
        kind: kind.into(),
        item: "skill".into(),
        name: "code-review".into(),
        dest: "/home/dev/.claude/skills/code-review".into(),
        reason: reason.map(Into::into),
    }
}

fn choice() -> HarnessChoice {
    HarnessChoice {
        name: "kiro".into(),
        installed: true,
        enabled: false,
        harness: harness("~/.kiro/skills", Some("~/.kiro/steering"), InstructionsFormat::Rules, LinkMode::Copy),
        preset: true,
        configured: true,
        available: true,
        setup_warning: Some("~/.kiro is not a directory".into()),
    }
}

fn conflict() -> ConflictView {
    ConflictView {
        kind: None,
        id: None,
        item: Some(item("skill:code-review")),
        path: None,
        displaced_at: None,
        detected_at: Some(1_760_000_000),
        harness: "codex".into(),
        conflict_kind: Some(ConflictKind::Skill),
        name: "code-review".into(),
        items: vec![item("skill:code-review")],
        dest: "/home/dev/.codex/skills/code-review".into(),
        reason: Some("SKILL.md was edited in the Harness after the last sync.".into()),
        adoptable: true,
        overwritable: Some(true),
        changed: false,
        overwritten: false,
        source: None,
        state: None,
    }
}

fn import_update() -> ImportUpdate {
    ImportUpdate {
        name: "pdf".into(),
        source: "github:example/skills".into(),
        git_ref: "main".into(),
        locked: "4e5f6a7b8c9d".into(),
        upstream: "c0ffee123456".into(),
    }
}

fn status_golden() -> Value {
    use MachineStatus as S;
    let statuses = [S::Blocked, S::Diverged, S::Conflict, S::Behind, S::Drafting, S::InSync];
    let _every = |s: MachineStatus| match s {
        S::Blocked | S::Diverged | S::Conflict | S::Behind | S::Drafting | S::InSync => (),
    };
    let events = [
        Event::Status,
        Event::Draft,
        Event::Assignment { revision: 43 },
        Event::Imports { updates: vec![import_update()] },
        Event::Peers,
        Event::Library,
    ];
    let _every = |e: &Event| match e {
        Event::Status
        | Event::Draft
        | Event::Assignment { .. }
        | Event::Imports { .. }
        | Event::Peers
        | Event::Library => (),
    };
    use BackupState as B;
    let states = [B::Current, B::Pending, B::Ahead, B::Diverged, B::Unrelated, B::Refused];
    let _every = |b: BackupState| match b {
        B::Current | B::Pending | B::Ahead | B::Diverged | B::Unrelated | B::Refused => (),
    };
    let backup = |state| BackupView {
        url: "git@github.com:dev/skills.git".into(),
        automatic: true,
        on_commit: false,
        authorization_required: false,
        state,
        confirmed: Some(Confirmed { commit: "9f3c2a17d4e1".into(), at: 1_760_000_000 }),
        error: Some("could not resolve host github.com".into()),
    };
    let changes = [
        BackupChange::Set { url: "git@github.com:dev/skills.git".into() },
        BackupChange::Remove,
        BackupChange::OnCommit,
        BackupChange::Automatic { enabled: false },
    ];
    let _every = |c: &BackupChange| match c {
        BackupChange::Set { .. } | BackupChange::Remove | BackupChange::OnCommit | BackupChange::Automatic { .. } => (),
    };
    let linked = StatusView {
        machine_id: "workstation".into(),
        backup: Some(backup(B::Pending)),
        divergences: vec![Divergence {
            source: Source::Peer("m-laptop".into()),
            name: "laptop".into(),
            commit: "c0ffee123456".into(),
        }],
        stopped: Some(StoppedUpdate { source: Some(Source::Backup), commit: "c0ffee123456".into() }),
        review_harnesses: true,
        repo_ready: true,
        repo: "/home/dev/.local/share/sk1ll/repo".into(),
        headline: MachineStatus::Conflict,
        last_error: Some("sync ~/.kiro/skills: permission denied".into()),
        assignment_revision: 42,
        report: report(),
        draft_commit_complete: true,
        version: "0.2.0 (abc1234567)".into(),
        keep_report: vec![
            Unkept { item: item("skill:deploy"), entry: Some("k-1".into()), error: "the Draft changed".into() },
            Unkept { item: item("rule:style"), entry: None, error: "deleted in the Draft".into() },
        ],
    };
    let alone = StatusView {
        machine_id: "laptop".into(),
        backup: None,
        divergences: vec![],
        stopped: None,
        review_harnesses: false,
        repo_ready: false,
        repo: "/home/dev/skills".into(),
        headline: MachineStatus::InSync,
        last_error: None,
        assignment_revision: 0,
        report: MachineReport::default(),
        draft_commit_complete: false,
        version: String::new(),
        keep_report: vec![],
    };
    json!({
        "status_view": { "linked": sample(linked), "alone": sample(alone) },
        "machine_status": by_name(statuses),
        "backup_view": by_tag("state", states.map(backup)),
        "backup_change": by_tag("do", changes),
        "event": by_tag("type", events),
        "daemon_connection": [
            sample(ConnectionEvent { reachable: true, message: None, retry_in_ms: 0 }),
            sample(ConnectionEvent { reachable: false, message: Some("connection refused".into()), retry_in_ms: 2000 }),
        ],
        "command_error": [
            sample(CommandError { message: "Assignment changed".into(), status: Some(409), unreachable: false }),
            sample(CommandError { message: "connection refused".into(), status: None, unreachable: true }),
        ],
    })
}

fn machines_golden() -> Value {
    use ToggleKind::*;
    let _every = |k: ToggleKind| match k {
        Skill | Rule | Collection | NewSkillsDefault | NewRulesDefault => (),
    };
    let toggles = [Skill, Rule, Collection, NewSkillsDefault, NewRulesDefault].map(|kind| ToggleChange {
        harness: "claude".into(),
        kind,
        item_id: kind.has_item().then(|| id("01J0DEPLOY")),
        name: kind.has_item().then(|| "deploy".into()),
        enabled: match kind {
            Skill => Some(true),
            Rule => None,
            _ => Some(false),
        },
    });
    use LinkState as L;
    let links = [L::Connected, L::Offline, L::Waiting, L::Declined, L::Removed];
    let _every = |l: LinkState| match l {
        L::Connected | L::Offline | L::Waiting | L::Declined | L::Removed => (),
    };
    use PeerSync as P;
    let syncs = [P::Same, P::Behind, P::Ahead, P::Diverged, P::Unknown];
    let _every = |s: PeerSync| match s {
        P::Same | P::Behind | P::Ahead | P::Diverged | P::Unknown => (),
    };
    let snapshot = AssignmentSnapshot { revision: 42, assignment: assignment() };
    let laptop = || MachineName { id: "m-laptop".into(), name: "laptop".into() };
    let problem = |step| PeerProblem {
        step,
        message: "ssh: connect to host laptop: No route to host".into(),
        lasting: step != CheckStep::Reach,
    };
    let known = |link, sync| PeerView {
        id: "m-laptop".into(),
        name: "laptop".into(),
        destinations: vec![PeerDestination {
            destination: "dev@laptop".into(),
            in_use: false,
            own_key: true,
            problem: Some(problem(CheckStep::Reach)),
        }],
        link,
        code: Some("482 913".into()),
        problem: Some(problem(CheckStep::Reach)),
        last_contact: Some(1_760_000_000),
        may_manage: true,
        manageable: true,
        sync,
        report: Some(report()),
        assignment: Some(snapshot.clone()),
    };
    let incoming = PeerView {
        destinations: Vec::new(),
        code: None,
        problem: None,
        last_contact: None,
        may_manage: false,
        manageable: false,
        report: None,
        assignment: None,
        ..known(LinkState::Waiting, P::Unknown)
    };
    use TailnetState as T;
    let _every = |t: TailnetState| match t {
        T::Missing | T::Down | T::Up => (),
    };
    let checked = || PeerCheck {
        problem: Some(problem(CheckStep::Login)),
        host_key: Some(HostKey {
            host: "laptop (192.0.2.7)".into(),
            kind: "ED25519".into(),
            fingerprint: "SHA256:0f1e".into(),
            known_as: vec!["laptop.lan".into()],
        }),
        offers_key: true,
        found: Some(FoundMachine {
            machine: laptop(),
            version: "0.5.0".into(),
            brings_repo: false,
            takes_repo: true,
            linked: false,
        }),
    };
    let on_tailnet = |peer| TailnetMachine {
        name: "laptop".into(),
        destination: "laptop.tail1234.ts.net".into(),
        online: true,
        tailscale_ssh: false,
        peer,
    };
    let tailnet = |state| TailnetView { state, machines: vec![on_tailnet(Some("m-laptop".into())), on_tailnet(None)] };
    json!({
        "tailnet_view": by_tag("state", [T::Missing, T::Down, T::Up].map(tailnet)),
        "assignment_snapshot": sample(snapshot.clone()),
        "toggle_kind": by_tag("kind", toggles),
        "peers_view": sample(PeersView {
            machine: MachineName { id: "m-workstation".into(), name: "workstation".into() },
            listener: Some(PeerListener {
                address: "100.64.0.4:47600".into(),
                problem: Some("can't listen on 100.64.0.4:47600".into()),
            }),
            peers: vec![known(LinkState::Offline, P::Behind), incoming],
            requests: vec![PeerRequestView { id: "sha256:0f1e".into(), machine: laptop(), code: "482 913".into(), at: 1_760_000_000, brings_repo: false }],
        }),
        "link_state": by_tag("link", links.map(|link| known(link, P::Same))),
        "peer_sync": by_tag("sync", syncs.map(|sync| known(LinkState::Connected, sync))),
        "peer_check": sample(checked()),
        "key_setup": sample(KeySetup {
            checked: Some(checked()),
            asked: vec!["dev@laptop's password: ".into()],
            problem: Some("Permission denied (password).".into()),
            line: Some("command=\"...\",restrict ssh-ed25519 AAAA sk1ll@workstation".into()),
        }),
        "set_up_key_request": sample(SetUpKeyRequest {
            destination: "dev@laptop".into(),
            answers: vec![KeyAnswer { question: "dev@laptop's password: ".into(), answer: "secret".into() }],
            machine: Some("m-laptop".into()),
        }),
        "check_step": by_tag("step", CheckStep::ALL.map(problem)),
        "trust_host_request": sample(TrustHostRequest {
            destination: "dev@laptop".into(),
            fingerprint: "SHA256:0f1e".into(),
            machine: Some("m-laptop".into()),
        }),
        "add_peer_request": sample(AddPeerRequest { destination: "dev@laptop".into(), machine: "m-laptop".into() }),
    })
}

fn draft_golden() -> Value {
    let _every = |c: ChangeKind| match c {
        ChangeKind::Added | ChangeKind::Modified | ChangeKind::Deleted => (),
    };
    let pulls = [
        PullResult::UpToDate,
        PullResult::Updated { from: None, to: "9f3c2a17d4e1".into() },
        PullResult::Blocked { baseline: "9f3c2a17d4e1".into(), items: vec![item("skill:deploy")], pending: true },
        PullResult::Diverged { incoming: "c0ffee123456".into() },
    ];
    let _every = |p: &PullResult| match p {
        PullResult::UpToDate
        | PullResult::Updated { .. }
        | PullResult::Blocked { .. }
        | PullResult::Diverged { .. } => (),
    };
    let entry = |change| DraftEntry {
        item: item("skill:release-notes"),
        change,
        paths: vec!["personal/release-notes/SKILL.md".into()],
        fingerprint: "a1b2c3".into(),
    };
    let reviewed = || Some(vec![ReviewedDraftItem { item: item("skill:deploy"), fingerprint: "a1b2c3".into() }]);
    let view = |draft| ItemView {
        item: item("skill:deploy"),
        id: Some(id("01J0DEPLOY")),
        in_baseline: true,
        draft,
        unpushed: false,
        description: Some("Builds and ships the container.".into()),
    };
    let commit = |subject: &str| CommitInfo {
        id: "c0ffee123456".into(),
        subject: subject.into(),
        author: "Dev".into(),
        at: 1_760_000_000,
        items: vec![item("skill:deploy")],
    };
    let settlements =
        [Settlement::Ours, Settlement::Theirs, Settlement::Content { text: "Ship it carefully.\n".into() }];
    let _every = |s: &Settlement| match s {
        Settlement::Ours | Settlement::Theirs | Settlement::Content { .. } => (),
    };
    let overlap = Overlap {
        path: "personal/deploy/SKILL.md".into(),
        item: item("skill:deploy"),
        ours: Some("Ship it fast.\n".into()),
        theirs: Some("Ship it slowly.\n".into()),
        merged: Some("<<<<<<< ours\nShip it fast.\n=======\nShip it slowly.\n>>>>>>> theirs\n".into()),
        binary: false,
    };
    json!({
        "merge_preview": sample(MergePreview {
            ours: "9f3c2a17d4e1".into(),
            theirs: "c0ffee123456".into(),
            base: "4e5f6a7b8c9d".into(),
            our_commits: vec![commit("Ship faster")],
            their_commits: vec![commit("Ship slower")],
            incoming: vec![item("skill:deploy"), item("rule:style")],
            overlaps: vec![
                overlap.clone(),
                Overlap { path: "personal/deploy/logo.png".into(), ours: None, theirs: None, merged: None, binary: true, ..overlap },
            ],
            draft_clashes: vec![item("rule:style")],
        }),
        "settlement": by_tag("take", settlements.clone()),
        "resolve_divergence_request": sample(ResolveRequest {
            ours: "9f3c2a17d4e1".into(),
            theirs: "c0ffee123456".into(),
            settled: BTreeMap::from([("personal/deploy/SKILL.md".into(), settlements[2].clone())]),
            message: Some("Merge laptop".into()),
        }),
        "item_view": [sample(view(Some(ChangeKind::Modified))), sample(ItemView { id: None, description: None, ..view(None) })],
        "draft_entry": by_tag("change", [ChangeKind::Added, ChangeKind::Modified, ChangeKind::Deleted].map(entry)),
        "diff_view": [
            sample(DiffView { item: item("rule:style"), target: Some("instructions/style.md".into()), diff: "@@ -1 +1 @@".into() }),
            sample(DiffView { item: item("skill:deploy"), target: None, diff: String::new() }),
        ],
        "commit_message": sample(CommitMessage { items: vec![item("skill:deploy")], message: "commit skill:deploy from workstation".into() }),
        "commit_request": sample(CommitRequest { items: vec!["skill:deploy".into()], message: Some("Ship faster".into()), author: Some("Dev <dev@example.com>".into()), reviewed: reviewed() }),
        "commit_response": sample(CommitResponse {
            sha: "7d1e9a0b3c5f8e2d".into(),
            items: vec![item("skill:deploy")],
            message: "Ship faster".into(),
        }),
        "restore_request": sample(RestoreRequest { items: vec!["skill:deploy".into()], all: false, reviewed: reviewed() }),
        "restore_response": sample(RestoreResponse {
            discarded: vec![item("skill:deploy")],
            kept: vec!["k-1".into()],
            overwritten: vec!["o-1".into()],
        }),
        "pull_result": by_tag("state", pulls.clone()),
        "pull_keep_request": sample(PullKeepRequest { items: vec![], all: true }),
        "pull_keep_result": sample(PullKeepResult { pull: pulls[1].clone(), kept: vec![item("skill:deploy")] }),
        "push_result": sample(PushResult { pushed: true }),
    })
}

fn harness_golden() -> Value {
    let _every = |f: InstructionsFormat| match f {
        InstructionsFormat::Block | InstructionsFormat::Rules => (),
    };
    let _every = |m: LinkMode| match m {
        LinkMode::Symlink | LinkMode::Copy => (),
    };
    let changes = [
        HarnessChange::Enable { name: "kiro".into() },
        HarnessChange::Disable { name: "claude".into() },
        HarnessChange::Set {
            name: "tool".into(),
            harness: harness("/opt/tool/skills", None, InstructionsFormat::Block, LinkMode::Copy),
        },
        HarnessChange::Add {
            name: "claude_2".into(),
            preset: Some("claude".into()),
            home: Some("~/.claude_2".into()),
            skills: Some("".into()),
            instructions: Some("~/.claude_2/rules".into()),
            instructions_format: Some(InstructionsFormat::Rules),
            mode: Some(LinkMode::Copy),
        },
        HarnessChange::Remove { name: "agents".into() },
    ];
    let _every = |c: &HarnessChange| match c {
        HarnessChange::Enable { .. }
        | HarnessChange::Disable { .. }
        | HarnessChange::Set { .. }
        | HarnessChange::Add { .. }
        | HarnessChange::Remove { .. } => (),
    };
    let _every = |o: &CandidateOutcome| match o {
        CandidateOutcome::Added
        | CandidateOutcome::Declined
        | CandidateOutcome::Skipped { .. }
        | CandidateOutcome::Refused { .. } => (),
    };
    let instance = HarnessCandidate {
        name: "claude_2".into(),
        var: "CLAUDE_CONFIG_DIR".into(),
        harness: Harness {
            home: Some("~/.claude_2".into()),
            skills: Some("~/.claude_2/skills".into()),
            instructions: Some("~/.claude_2/rules".into()),
            ..claude()
        },
        warning: None,
    };
    let vars = BTreeMap::from([("CLAUDE_CONFIG_DIR".to_string(), "/home/dev/.claude_2".to_string())]);
    let preview = |format| InstructionPreview {
        path: "/home/dev/.claude/CLAUDE.md".into(),
        format,
        content: "Use two spaces for indentation.\n".into(),
        next_content: "# Mine\nUse two spaces for indentation.\n".into(),
        differs: true,
        diff: "@@ -1 +1 @@".into(),
    };
    let displaced = ConflictView {
        kind: Some("displaced".into()),
        id: Some("d-1".into()),
        item: None,
        path: Some("/home/dev/.local/share/sk1ll/recovered/d-1".into()),
        displaced_at: Some(1_760_000_000),
        detected_at: None,
        harness: "claude".into(),
        conflict_kind: None,
        name: "notes".into(),
        items: vec![],
        dest: "/home/dev/.claude/skills/notes".into(),
        reason: Some("Unmanaged directory replaced by an assigned Skill.".into()),
        adoptable: true,
        overwritable: None,
        changed: false,
        overwritten: false,
        source: Some(RecoverySource::Harness),
        state: Some(RecoveryState::Unchanged),
    };
    // An overwritten hand edit: kept, but no Conflict; Adopt can't place a skill link.
    let kept = ConflictView {
        id: Some("d-2".into()),
        adoptable: false,
        changed: true,
        overwritten: true,
        state: Some(RecoveryState::Overwritten),
        ..displaced.clone()
    };
    // Someone's version a pull's Restore kept: it needs the user.
    let pulled = ConflictView {
        id: Some("d-3".into()),
        item: Some(item("rule:git")),
        items: vec![item("rule:git")],
        name: "git.md".into(),
        harness: "pull".into(),
        dest: "/home/dev/.local/share/sk1ll/repo/instructions/git.md".into(),
        path: Some("/home/dev/.local/share/sk1ll/repo/.git/.sk1ll-tmp/displaced/d-3/content".into()),
        reason: None,
        changed: true,
        source: Some(RecoverySource::Pull),
        state: Some(RecoveryState::Changed),
        ..displaced.clone()
    };
    let target = ConflictTarget { harness: "codex".into(), name: "code-review".into(), kind: ConflictKind::Skill };
    json!({
        "conflict_view": { "harness": sample(conflict()), "displaced": sample(displaced), "kept": sample(kept.clone()), "pulled": sample(pulled) },
        "conflict_target": sample(target.clone()),
        "conflict_diff_request": [
            sample(ConflictDiffRequest::Target(target)),
            sample(ConflictDiffRequest::Recovery { id: "d-1".into() }),
        ],
        "discard_recovered_request": sample(DiscardRecoveredRequest { ids: vec!["d-1".into()] }),
        "discard_recovered_result": sample(DiscardRecoveredResult { left: vec![Undiscarded { id: "d-1".into(), error: "belongs to another repo".into() }] }),
        "harness_view": sample(HarnessView { name: "claude".into(), harness: claude(), origin: "detected".into() }),
        "instructions_format": by_tag("instructions_format", [InstructionsFormat::Block, InstructionsFormat::Rules].map(|instructions_format| Harness { instructions_format, ..claude() })),
        "link_mode": by_tag("mode", [LinkMode::Symlink, LinkMode::Copy].map(|mode| Harness { mode, ..claude() })),
        "harness_settings": sample(HarnessSettings { path: "/home/dev/.config/sk1ll/machine.toml".into(), harnesses: vec![
            choice(),
            HarnessChoice { name: "claude".into(), installed: true, enabled: true, harness: Harness { skills: None, ..claude() }, preset: false, configured: false, available: false, setup_warning: None },
            HarnessChoice { name: "claude_2".into(), installed: true, enabled: true, harness: Harness { home: Some("~/.claude_2".into()), skills: Some("~/.claude_2/skills".into()), instructions: Some("~/.claude_2/CLAUDE.md".into()), ..claude() }, preset: false, configured: true, available: false, setup_warning: None },
        ] }),
        "harness_candidates_request": sample(HarnessCandidatesRequest { vars: vars.clone() }),
        "adopt_candidates_request": {
            "kept": sample(AdoptCandidatesRequest { vars: vars.clone(), adopt: CandidateSelection::Kept(vec![ReviewedCandidate { var: "CLAUDE_CONFIG_DIR".into(), home: "~/.claude_2".into(), name: "claude_2".into() }]) }),
            "all_eligible": sample(AdoptCandidatesRequest { vars, adopt: CandidateSelection::AllEligible }),
        },
        "adopted_candidate": by_tag("outcome", [
            CandidateOutcome::Added,
            CandidateOutcome::Declined,
            CandidateOutcome::Skipped { warning: "overlaps agents".into() },
            CandidateOutcome::Refused { reason: "`claude_3` uses ~/.claude_2/skills".into() },
        ].map(|outcome| AdoptedCandidate { candidate: instance.clone(), outcome })),
        "instance_request": sample(InstanceRequest { preset: "claude".into(), home: "~/.Claude Work".into() }),
        "instance_suggestion": sample(InstanceSuggestion { name: "claude-work".into(), harness: Harness { home: Some("~/.Claude Work".into()), skills: Some("~/.Claude Work/skills".into()), instructions: Some("~/.Claude Work/rules".into()), ..claude() } }),
        "harness_candidate": [
            sample(instance.clone()),
            sample(HarnessCandidate { name: "codex-2".into(), var: "CODEX_HOME".into(), harness: Harness { kind: Some("codex".into()), home: Some("~/.agents".into()), skills: Some("~/.agents/skills".into()), instructions: Some("~/.agents/AGENTS.md".into()), ..claude() }, warning: Some("overlaps agents".into()) }),
        ],
        "harness_change": by_tag("op", changes.clone()),
        "harness_change_request": sample(HarnessChangeRequest { fingerprint: Some("f-1".into()), change: changes[0].clone(), copy_assignment_from: Some("claude".into()) }),
        "placement_kind": keyed(["create", "update", "remove", "conflict"].map(|kind| sample(placement(kind, (kind == "conflict").then_some("edited")))), Some("kind")),
        "placement_item": keyed(["skill", "rule", "instructions"].map(|item| sample(PlacementView { item: item.into(), ..placement("create", None) })), Some("item")),
        "harness_preview": sample(HarnessPreview {
            fingerprint: "f-1".into(),
            path: "/home/dev/.config/sk1ll/machine.toml".into(),
            name: "claude".into(),
            before: Some(claude()),
            after: None,
            placed: vec![placement("remove", None), placement("conflict", Some("edited"))],
            warnings: vec!["~/.claude is a symlink".into()],
            sync: vec![],
        }),
        "harness_applied": sample(HarnessApplied { harnesses: vec![choice()], errors: vec!["sync ~/.kiro/skills: permission denied".into()] }),
        "harness_taken_out": sample(HarnessTakenOut {
            applied: false,
            taken_out: vec![placement("remove", None)],
            left: vec![placement("remove", None)],
            harnesses: vec![choice()],
            errors: vec!["remove ~/.claude/skills/code-review: permission denied".into()],
        }),
        "sync_result": [
            sample(SyncResult {
                fingerprint: Some("s-1".into()),
                conflicts: vec![conflict()],
                kept: vec![kept],
                actions: Some(vec![placement("update", None)]),
                completed: vec![placement("create", None)],
                changed: Some(placement("update", None)),
                errors: vec!["Could not place notes".into()],
            }),
            sample(SyncResult {
                fingerprint: None,
                conflicts: vec![],
                kept: vec![],
                actions: None,
                completed: vec![],
                changed: None,
                errors: vec![],
            }),
        ],
        "instruction_preview": by_tag("format", [InstructionsFormat::Block, InstructionsFormat::Rules].map(preview)),
    })
}

fn content_golden() -> Value {
    use sk1ll_core::content::{
        ContentEntry, ContentQuery, ContentType, FileContent, FileEntry, FileQuery, WriteFileRequest,
    };
    let _every = |t: ContentType| match t {
        ContentType::Personal | ContentType::Import | ContentType::Rule | ContentType::Unmanaged => (),
    };
    let _every = |c: Change| match c {
        Change::Added | Change::Modified | Change::Deleted => (),
    };
    let entry = |kind| {
        let unmanaged = kind == ContentType::Unmanaged;
        ContentEntry {
            name: "notes".into(),
            item: (!unmanaged).then(|| item("skill:notes")),
            id: (!unmanaged).then(|| id("01J0NOTES")),
            kind,
            description: Some("Collect notes.".into()),
            draft: (!unmanaged).then_some(Change::Modified),
            in_baseline: !unmanaged,
            path: (!unmanaged).then(|| "/home/dev/skills/personal/notes".into()),
            enabled_harnesses: vec!["claude".into()],
            clashes_with_repo: unmanaged,
            variants: if unmanaged {
                vec![Variant {
                    hash: "sha256:one".into(),
                    description: None,
                    locations: vec![Location {
                        harness: "claude".into(),
                        path: "/home/dev/.claude/skills/notes".into(),
                    }],
                    resumable: true,
                }]
            } else {
                vec![]
            },
            tags: if unmanaged { vec![] } else { vec!["writing".into()] },
        }
    };
    let _every = |s: Severity| match s {
        Severity::Error | Severity::Warning => (),
    };
    let _every = |s: SettingSource| match s {
        SettingSource::Explicit
        | SettingSource::Collection
        | SettingSource::HarnessDefault
        | SettingSource::NewHarnessDefault => (),
    };
    let _every = |s: PlacementState| match s {
        PlacementState::Placed
        | PlacementState::Pending
        | PlacementState::PendingRemoval
        | PlacementState::Conflict
        | PlacementState::NotPlaced
        | PlacementState::Unknown => (),
    };
    let query = ContentQuery {
        item: "unmanaged:notes".into(),
        hash: Some("sha256:one".into()),
        harness: Some("claude".into()),
    };
    let file = FileQuery { content: query.clone(), path: "SKILL.md".into() };
    json!({
        "content_type": by_tag("type", [ContentType::Personal, ContentType::Import, ContentType::Rule, ContentType::Unmanaged].map(entry)),
        "content_query": sample(query),
        "file_query": sample(file.clone()),
        "file_kind": keyed(["file", "directory", "symlink"].map(|kind| sample(FileEntry { path: "references".into(), kind: kind.into(), size: 120 })), Some("kind")),
        "file_content": [
            sample(FileContent { fingerprint: Some("mock-file".into()), path: "SKILL.md".into(), text: Some("# Notes".into()), binary: false, too_large: false, size: 7 }),
            sample(FileContent { fingerprint: None, path: "logo.png".into(), text: None, binary: true, too_large: false, size: 2048 }),
        ],
        "write_file_request": sample(WriteFileRequest { file, content: "# Notes".into(), expected: "mock-file".into() }),
        "create_item_request": sample(CreateItemRequest { kind: "skill".into(), name: "triage".into(), description: Some("Sorts issues.".into()), bundled: None }),
        "delete_item_request": sample(DeleteItemRequest { kind: "rule".into(), name: "style".into() }),
        "rename_item_request": sample(RenameItemRequest { kind: "skill".into(), name: "deploy".into(), to: "ship".into() }),
        "rename_item_response": sample(RenameItemResponse { item: item("skill:ship") }),
        "edit_tags": sample(EditTags { item: item("skill:notes"), add: vec!["writing".into()], remove: vec!["old".into()] }),
        "item_tags": sample(ItemTags { item: item("skill:notes"), tags: vec!["writing".into()] }),
        "search_results": sample(SearchResults {
            items: vec![ItemMatches {
                item: "unmanaged:notes".into(),
                matches: vec![
                    FileMatch { path: "SKILL.md".into(), line: Some(7), text: "Collect notes.".into(), harness: Some("claude".into()) },
                    FileMatch { path: "references/notes.md".into(), line: None, text: "references/notes.md".into(), harness: None },
                ],
                more: 2,
            }],
            truncated: true,
        }),
        "lint_report": sample(LintReport {
            findings: vec![
                Finding { code: "broken-link".into(), severity: Severity::Error, uncertain: false, item: Some(item("skill:notes")), path: "personal/notes/SKILL.md".into(), line: Some(7), message: "links to a missing file".into(), action: "Fix the link.".into() },
                Finding { code: "manifest".into(), severity: Severity::Warning, uncertain: true, item: None, path: "sk1ll.toml".into(), line: None, message: "does not parse".into(), action: "Fix it.".into() },
            ],
            checked: 3,
        }),
        "severity": by_name([Severity::Error, Severity::Warning]),
        "explain_query": sample(ExplainQuery { item: "skill:notes".into(), harness: Some("claude".into()) }),
        "explanation": sample(Explanation {
            item: item("skill:notes"),
            id: Some(id("01J0NOTES")),
            harnesses: vec![
                HarnessExplanation {
                    harness: "claude".into(),
                    setting: Setting {
                        source: SettingSource::Explicit,
                        enabled: true,
                        collections: vec![CollectionSetting { id: id("01J0RELEASE"), name: "Release work".into(), on: false }],
                    },
                    not_applicable: None,
                    placement: Placement { state: PlacementState::Conflict, dest: Some("/home/dev/.claude/skills/notes".into()), mode: Some(LinkMode::Copy) },
                    issues: vec![Issue { message: "edited by hand in the harness".into(), action: Some("Adopt it.".into()), command: Some("sk1ll adopt claude notes".into()) }],
                },
                HarnessExplanation {
                    harness: "codex".into(),
                    setting: Setting { source: SettingSource::NewHarnessDefault, enabled: false, collections: vec![] },
                    not_applicable: Some("codex has no skills directory".into()),
                    placement: Placement { state: PlacementState::Unknown, dest: None, mode: None },
                    issues: vec![Issue { message: "could not read the Harness".into(), action: None, command: None }],
                },
            ],
        }),
        "setting_source": by_name([SettingSource::Explicit, SettingSource::Collection, SettingSource::HarnessDefault, SettingSource::NewHarnessDefault]),
        "placement_state": by_name([PlacementState::Placed, PlacementState::Pending, PlacementState::PendingRemoval, PlacementState::Conflict, PlacementState::NotPlaced, PlacementState::Unknown]),
    })
}

fn imports_golden() -> Value {
    use WarningKind::*;
    let _every = |k: WarningKind| match k {
        Executable | Script | Binary | Large => (),
    };
    let candidate = SkillCandidate {
        path: "skills/pdf".into(),
        default_name: "pdf".into(),
        description: Some("Tools for pdf.".into()),
        taken: false,
        total_bytes: 2048,
        warnings: vec![FileWarning { path: "scripts/check.py".into(), kinds: vec![Executable, Script, Binary, Large] }],
    };
    json!({
        "imports_view": sample(ImportsView {
            checked_at: Some(1_760_000_000),
            updates: vec![import_update()],
            errors: vec![ImportError { name: "internal-skills".into(), message: "git fetch failed".into() }],
            imports: vec![ImportEntry { name: "pdf".into(), source: "github:example/skills".into(), git_ref: "main".into(), path: "skills/pdf".into(), locked: Some("4e5f6a7b8c9d".into()), state: ImportState::Modified }],
        }),
        "import_state": by_name([ImportState::Clean, ImportState::Modified, ImportState::Missing]),
        "remove_import_request": sample(RemoveImportRequest { name: "pdf".into(), force: true }),
        "import_updated": sample(ImportUpdated { name: "pdf".into(), old_commit: Some("4e5f6a7b8c9d".into()), new_commit: "c0ffee123456".into(), changed: true }),
        "resolve_request": sample(ResolveImportRequest { link: "https://github.com/example/skills".into(), path: "skills/pdf".into(), git_ref: "v2".into() }),
        "resolved_source": sample(ResolvedSource { source: "github:example/skills".into(), git_ref: "main".into(), commit: "c0ffee1234567890".into(), candidates: vec![candidate] }),
        "warning_kind": by_name([Executable, Script, Binary, Large]),
        "add_import_request": sample(AddImportRequest {
            name: "pdf".into(),
            source: "github:example/skills".into(),
            path: Some("skills/pdf".into()),
            git_ref: Some("main".into()),
            commit: Some("c0ffee1234567890".into()),
        }),
        "import_changes": sample(ImportChanges {
            locked: "4e5f6a7b8c9d".into(),
            upstream: "c0ffee123456".into(),
            commits: vec![ImportCommit { sha: "c0ffee1".into(), date: "2026-11-01".into(), subject: "Fix PDF tables".into() }],
            truncated: false,
            files: vec!["SKILL.md".into()],
        }),
    })
}

fn app_golden() -> Value {
    let kinds = [EditorKind::Gui, EditorKind::Terminal, EditorKind::System];
    let _every = |k: EditorKind| match k {
        EditorKind::Gui | EditorKind::Terminal | EditorKind::System => (),
    };
    let progress = [
        Progress::Downloading { percent: Some(40) },
        Progress::Installing,
        Progress::RestartingDaemon,
        Progress::Relaunching,
    ];
    let _every = |p: &Progress| match p {
        Progress::Downloading { .. } | Progress::Installing | Progress::RestartingDaemon | Progress::Relaunching => (),
    };
    let _every = |s: Started| match s {
        Started::Systemd | Started::Process => (),
    };
    let _every = |m: Manager| match m {
        Manager::Systemd => (),
    };
    let editors = EditorsView {
        preferred_editor: "code".into(),
        editors: kinds
            .iter()
            .map(|&kind| EditorView { id: format!("{kind:?}").to_lowercase(), name: format!("{kind:?}"), kind })
            .collect(),
    };
    let service = ServiceInfo {
        default_socket: true,
        binary: Some(PathBuf::from("/home/dev/.cargo/bin/sk1ll")),
        manager: Manager::Systemd,
        available: true,
        active: false,
        restartable: false,
        unit: Some("sk1ll-daemon.service".into()),
    };
    json!({
        "editors_view": sample(editors),
        "editor_kind": by_tag("kind", kinds.map(|kind| EditorView { id: "code".into(), name: "VS Code".into(), kind })),
        "service_info": written(service),
        "service_manager": keyed([Manager::Systemd].map(written), None),
        "daemon_started": keyed([Started::Systemd, Started::Process].map(written), None),
        "available_update": [
            sample(AvailableUpdate { version: "0.2.0".into(), current_version: "0.1.0".into(), notes: Some("### Added".into()), date: Some("2026-11-01T00:00:00Z".into()) }),
            sample(AvailableUpdate { version: "0.2.0".into(), current_version: "0.1.0".into(), notes: None, date: None }),
        ],
        "update_progress": by_tag("stage", progress),
    })
}

#[test]
fn every_api_type_the_gui_consumes_matches_its_golden_json_and_round_trips() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../contract");
    let bless = std::env::var_os("SK1LL_BLESS").is_some_and(|v| v == "1");
    let goldens = [
        ("status", status_golden()),
        ("machines", machines_golden()),
        ("draft", draft_golden()),
        ("harness", harness_golden()),
        ("content", content_golden()),
        ("imports", imports_golden()),
        ("app", app_golden()),
        ("history", contract_history::golden()),
        ("activity", contract_activity::golden()),
        ("assignment_history", contract_assignment_history::golden()),
        ("library", contract_library::golden()),
        ("portable", contract_portable::golden()),
        ("recovery", contract_recovery::golden()),
        ("collections", contract_collections::golden()),
        ("relations", contract_relations::golden()),
    ];
    let mut drifted = vec![];
    for (name, golden) in goldens {
        let path = dir.join(format!("{name}.json"));
        let text = serde_json::to_string_pretty(&golden).unwrap() + "\n";
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, text).unwrap();
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(&text) {
            drifted.push(path.display().to_string());
        }
    }
    assert!(
        drifted.is_empty(),
        "the API's JSON no longer matches {drifted:?}. If the change is intended, run with SK1LL_BLESS=1, check the \
         diff, and update ui/src/types.ts until `pnpm tsc --noEmit` passes"
    );
}
