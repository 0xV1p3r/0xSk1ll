//! Every endpoint of the local API, declared once. Each line is
//! `Name: METHOD "/route", Path, Req => Resp`: what the URL carries
//! ([`Endpoint::Path`]), the JSON body and the JSON response, `()` for none
//! (a response of `()` is a 204). The router registers each handler against
//! its declaration and the client sends it, so neither spells a route.
//!
//! Send one with [`Client::call`](crate::client::Client::call):
//!
//! ```no_run
//! # async fn f(client: sk1ll_daemon::client::Client) -> sk1ll_daemon::client::Result<()> {
//! use sk1ll_daemon::local_api::endpoints as ep;
//! let path = client.call::<ep::AdoptDisplaced>("an/id", &()).await?;
//! # Ok(()) }
//! ```

use std::path::PathBuf;

use super::*;
use crate::Joined;

macro_rules! endpoints {
    ($(
        $(#[$doc:meta])*
        $name:ident: $method:ident $route:literal, $path:ty, $req:ty => $resp:ty;
    )*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy)]
            pub struct $name;

            impl Endpoint for $name {
                const METHOD: Method = Method::$method;
                const ROUTE: &'static str = $route;
                type Path<'a> = $path;
                type Req = $req;
                type Resp = $resp;
            }
        )*

        /// Every declared endpoint.
        pub const ALL: &[Route] = &[
            $(Route { name: stringify!($name), method: Method::$method, route: $route },)*
        ];
    };
}

endpoints! {
    /// This machine.
    Status: GET "/status", (), () => StatusView;
    /// Creates the repo; standalone without a repo only.
    Init: POST "/init", (), () => ();
    /// The inventory. Baseline membership comes from the applied
    /// origin/main commit, never from the working tree.
    Items: GET "/items", Fresh, () => Vec<ItemView>;
    /// The repo's skills, rules and imports as `sk1ll list` and `status`
    /// show them.
    Repo: GET "/repo", Fresh, () => RepoContent;
    /// The file an editor opens for a personal Skill or Rule.
    Editable: GET "/items/editable", &'a ItemQuery, () => PathBuf;
    Skills: GET "/skills", (), () => Vec<ContentEntry>;
    SkillTree: GET "/skills/tree", &'a ContentQuery, () => Vec<FileEntry>;
    SkillFile: GET "/skills/file", &'a FileQuery, () => FileContent;
    /// The Library's items whose text files match.
    SearchSkills: GET "/skills/search", &'a SearchQuery, () => SearchResults;
    /// Problems in the repo's Skills, Imports and Rules, even in a repo too
    /// damaged to open.
    Lint: GET "/lint", (), () => LintReport;
    /// Why an item is, or isn't, in this Machine's Harnesses.
    Explain: GET "/explain", &'a ExplainQuery, () => Explanation;
    /// 409 if the file changed.
    WriteSkillFile: POST "/skills/file", (), WriteFileRequest => ();
    /// Unmanaged Adopt; needs a Server connection when joined.
    AdoptUnmanaged: POST "/skills/adopt", (), ConflictTarget => ();
    CreateItem: POST "/items/create", (), CreateItemRequest => ();
    /// A Draft deletion.
    DeleteItem: POST "/items/delete", (), DeleteItemRequest => ();
    /// How many items got a fresh Item ID in the Draft (shared or missing).
    RepairIds: POST "/items/repair-ids", (), () => usize;
    RenameItem: POST "/items/rename", (), RenameItemRequest => RenameItemResponse;
    /// Adds and removes an item's tags, a Draft change of `tags.toml`.
    EditTags: POST "/items/tags", (), super::EditTags => ItemTags;
    /// The Draft; without `fresh`, from the daemon's last Snapshot: never
    /// waits, so it may lag behind an edit made a moment ago while an engine
    /// operation runs.
    Draft: GET "/draft", Fresh, () => Vec<DraftEntry>;
    Diff: GET "/draft/diff", &'a ItemQuery, () => DiffView;
    /// The message a commit of the items gets by default.
    CommitMessage: GET "/commit/message", &'a ItemsQuery, () => super::CommitMessage;
    Commit: POST "/commit", (), CommitRequest => CommitResponse;
    Restore: POST "/restore", (), RestoreRequest => RestoreResponse;
    Pull: POST "/pull", (), () => PullResult;
    /// A Blocked pull keeping the Draft's version of clashing items.
    PullKeep: POST "/pull/keep", (), PullKeepRequest => PullKeepResult;
    /// Harness content sk1ll won't overwrite on its own.
    Conflicts: GET "/conflicts", Fresh, () => Vec<ConflictView>;
    /// Every recovered entry.
    Recovered: GET "/conflicts/displaced", Fresh, () => Vec<ConflictView>;
    /// Adopts a recovered entry; answers where it went.
    AdoptDisplaced: POST "/conflicts/displaced/{id}/adopt", &'a str, () => PathBuf;
    DiscardDisplaced: POST "/conflicts/displaced/{id}/discard", &'a str, () => ();
    /// Deletes the recovered entries it names, and answers which stayed.
    DiscardRecovered: POST "/conflicts/displaced/discard", (), DiscardRecoveredRequest => DiscardRecoveredResult;
    /// How many notes of the keep report were dismissed.
    DismissKeepNotes: POST "/keep-report/dismiss-notes", (), () => usize;
    Adopt: POST "/conflicts/adopt", (), ConflictTarget => ();
    Overwrite: POST "/conflicts/overwrite", (), ConflictTarget => ();
    ConflictDiff: POST "/conflicts/diff", (), ConflictDiffRequest => DiffView;
    Harnesses: GET "/harnesses", (), () => Vec<HarnessView>;
    /// The desktop notification preference.
    NotificationsEnabled: GET "/notifications", (), () => bool;
    SetNotifications: POST "/notifications", (), bool => bool;
    /// Every harness this machine can sync into, and its `machine.toml`.
    HarnessSettings: GET "/harnesses/config", (), () => super::HarnessSettings;
    /// The daemon's `machine.toml`, absolute.
    MachineConfigPath: GET "/harnesses/config/path", (), () => PathBuf;
    /// What a harness change would do; changes nothing. An `add` change is
    /// derived from what `machine.toml` sets ([`HarnessChange::Add`]).
    PreviewHarness: POST "/harnesses/preview", (), HarnessChangeRequest => HarnessPreview;
    /// Makes a reviewed harness change, then syncs; never removes placed
    /// content; 409 if `machine.toml` changed while it was written.
    ApplyHarness: POST "/harnesses/apply", (), HarnessChangeRequest => HarnessApplied;
    /// A reviewed disable or remove: turns the harness's items off and
    /// syncs, then makes the change only if nothing it placed is left.
    TakeOutHarness: POST "/harnesses/take-out", (), HarnessChangeRequest => HarnessTakenOut;
    SetupHarnesses: GET "/setup/harnesses", (), () => Vec<HarnessChoice>;
    /// Standalone without a repo only.
    SetSetupHarness: POST "/setup/harnesses/{name}", &'a str, SetHarnessEnabled => Vec<HarnessChoice>;
    /// Adds the [`HarnessCandidate`]s the client's variables point at that
    /// the user kept (by variable and home) or, unattended, every one that
    /// overlaps nothing; standalone without a repo only.
    AdoptCandidates: POST "/setup/candidates/adopt", (), AdoptCandidatesRequest => Vec<AdoptedCandidate>;
    /// The preset instances the client's variables point at, not yet added;
    /// changes nothing.
    HarnessCandidates: POST "/harnesses/candidates", (), HarnessCandidatesRequest => Vec<HarnessCandidate>;
    /// A preset instance in a home the user chose, and the name it is
    /// offered under; changes nothing.
    SuggestInstance: POST "/harnesses/instance", (), InstanceRequest => InstanceSuggestion;
    /// The repo's imports and the upstream updates the server (or this
    /// machine) found.
    Imports: GET "/imports", (), () => ImportsView;
    /// Checks the imports for upstream updates here.
    CheckImports: POST "/imports/check", (), () => ImportsView;
    /// Re-vendors an import into the Draft.
    UpdateImport: POST "/imports/{name}/update", (&'a str, UpdateImportQuery), () => ImportUpdated;
    /// Re-vendors an import at the upstream commit the user reviewed.
    UpdateReviewedImport: POST "/imports/{name}/update-reviewed", &'a str, ReviewedImportUpdate => ImportUpdated;
    ImportChanges: GET "/imports/{name}/changes", (&'a str, &'a ImportChangesQuery), () => super::ImportChanges;
    /// What a pasted link leads to; the repo is not changed.
    ResolveImport: POST "/imports/resolve", (), ResolveImportRequest => ResolvedSource;
    AddImport: POST "/imports/add", (), AddImportRequest => ImportUpdated;
    /// Updates one import or all.
    UpdateImports: POST "/imports/update", (), UpdateImportsRequest => ImportsUpdated;
    RemoveImport: POST "/imports/remove", (), RemoveImportRequest => ();
    Fork: POST "/imports/fork", (), ImportName => ();
    RenderInstructions: GET "/harnesses/{name}/render", &'a str, () => Vec<InstructionPreview>;
    /// The sync plan.
    PreviewSync: GET "/sync", SyncPreviewQuery, () => SyncResult;
    /// Syncs now. With a reviewed plan's fingerprint, a plan that changed
    /// meanwhile is refused with 409 and a fresh preview.
    SyncNow: POST "/sync", (), SyncRequest => SyncResult;
    Push: POST "/push", (), () => PushResult;
    /// Joins again through the running daemon, which then restarts itself.
    Join: POST "/join", (), JoinApiRequest => Joined;
    /// One `GET /events` notification per server-sent event, see
    /// [`Client::events`](crate::client::Client::events).
    Events: GET "/events", (), () => EventStream;

    // Assignment: this Machine's is written here, another's at the server.

    /// The Server's current assignment and revision, read together.
    Assignment: GET "/machines/{id}/assignment", &'a str, () => AssignmentSnapshot;
    SetAssignment: PUT "/machines/{id}/assignment", &'a str, AssignmentChanges => AssignmentUpdate;
    /// [`SetHarnessAssignment`] of any Machine and Harness.
    SetMachineHarnessAssignment: POST "/machines/{id}/assignment/harness/{harness}", (&'a str, &'a str),
        super::SetHarnessAssignment => AssignmentUpdate;
    /// One of this Machine's Harnesses on or off.
    SetHarnessAssignment: POST "/assignment/harness/{harness}", &'a str, super::SetHarnessAssignment => AssignmentUpdate;
    RenameHarness: POST "/assignment/rename-harness", (), HarnessRenameRequest => HarnessRenameResult;
    /// One of this Machine's Harnesses gets another's Assignment.
    CopyHarnessAssignment: POST "/assignment/copy-harness", (), HarnessCopyRequest => AssignmentUpdate;

    // Server pass-throughs.

    Fleet: GET "/fleet", (), () => FleetView;
    RemoveMachine: DELETE "/machines/{id}", &'a str, () => ();
    Orphans: GET "/assignment/orphans", (), () => OrphansView;
    PruneOrphans: POST "/assignment/orphans/prune", (), super::PruneOrphans => OrphansPruned;
    CopyMachineAssignment: POST "/machines/{id}/assignment/copy-from", &'a str, MachineAssignmentCopy => AssignmentUpdate;
    PreviewAssignmentCopy: POST "/machines/{id}/assignment/copy-from/preview", &'a str, MachineAssignmentCopy
        => AssignmentCopyPreview;
    Log: GET "/log", &'a LogQuery, () => Vec<LogEntry>;
    /// The distinct machines, harnesses and authors in the whole log.
    LogFacets: GET "/log/facets", (), () => super::LogFacets;
    Undo: POST "/log/{id}/undo", i64, () => AssignmentUpdate;
    JoinCode: POST "/join-codes", (), JoinCodeRequest => super::JoinCode;
}
