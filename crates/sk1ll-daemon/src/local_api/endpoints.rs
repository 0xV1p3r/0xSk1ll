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
    /// Creates the repo, where there is none.
    Init: POST "/init", (), () => ();
    /// Takes the repo from a Git remote, where there is none.
    Clone: POST "/clone", (), CloneRequest => ();
    /// The inventory. Baseline membership comes from `HEAD`,
    /// never from the working tree.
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
    /// Unmanaged Adopt.
    AdoptUnmanaged: POST "/skills/adopt", (), ConflictTarget => ();
    CreateItem: POST "/items/create", (), CreateItemRequest => ();
    /// A Draft deletion.
    DeleteItem: POST "/items/delete", (), DeleteItemRequest => ();
    /// How many items got a fresh Item ID in the Draft (shared or missing).
    RepairIds: POST "/items/repair-ids", (), () => usize;
    RenameItem: POST "/items/rename", (), RenameItemRequest => RenameItemResponse;
    /// Adds and removes an item's tags, a Draft change of `tags.toml`.
    EditTags: POST "/items/tags", (), super::EditTags => ItemTags;
    /// The same for several items at once: all of them, or none.
    EditTagsOfMany: POST "/items/tags/bulk", (), super::EditTagsOfMany => Vec<ItemTags>;
    /// The repo's collections. One `collections.toml` nobody can read is a
    /// `problem` here, not a failure.
    Collections: GET "/collections", (), () => CollectionsView;
    /// Adds a collection, a Draft change of `collections.toml`.
    CreateCollection: POST "/collections", (), super::CreateCollection => CollectionView;
    EditCollection: POST "/collections/edit", (), super::EditCollection => CollectionView;
    /// None of its items are deleted, and no Assignment is changed.
    DeleteCollection: POST "/collections/delete", (), super::DeleteCollection => ();
    /// What every item requires, and where that isn't met.
    Relations: GET "/relations", (), () => RelationsView;
    /// What one item needs, what needs it, and what its text mentions.
    ItemRelations: GET "/relations/item", &'a RelationsQuery, () => super::ItemRelations;
    /// Declares and removes relations, a Draft change of `relations.toml`.
    EditRelations: POST "/relations/edit", (), super::EditRelations => super::ItemRelations;
    /// What a change would turn on and off, and which requirements it would
    /// break. Changes nothing.
    Impact: POST "/impact", (), PlannedChange => super::Impact;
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
    /// Names, drops or automates the Git backup.
    ChangeBackup: POST "/backup", (), BackupChange => Option<BackupView>;
    /// Fetches from the backup, applying nothing.
    CheckBackup: POST "/backup/check", (), () => Option<BackupView>;
    /// A preview of integrating a history that went apart; changes nothing.
    Divergence: GET "/divergence", &'a DivergenceQuery, () => MergePreview;
    /// Integrates it as settled, in one commit with both as parents.
    ResolveDivergence: POST "/divergence/resolve", (), ResolveRequest => PullResult;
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
    /// Ends the review of a repo that came from elsewhere, and syncs.
    ConfirmHarnesses: POST "/harnesses/confirm", (), () => ();
    SetupHarnesses: GET "/setup/harnesses", (), () => Vec<HarnessChoice>;
    /// While there is no repo, or its Harnesses are under review, only.
    SetSetupHarness: POST "/setup/harnesses/{name}", &'a str, SetHarnessEnabled => Vec<HarnessChoice>;
    /// Adds the [`HarnessCandidate`]s the client's variables point at that
    /// the user kept (by variable and home) or, unattended, every one that
    /// overlaps nothing; while there is no repo, or its Harnesses are under
    /// review, only.
    AdoptCandidates: POST "/setup/candidates/adopt", (), AdoptCandidatesRequest => Vec<AdoptedCandidate>;
    /// The preset instances the client's variables point at, not yet added;
    /// changes nothing.
    HarnessCandidates: POST "/harnesses/candidates", (), HarnessCandidatesRequest => Vec<HarnessCandidate>;
    /// A preset instance in a home the user chose, and the name it is
    /// offered under; changes nothing.
    SuggestInstance: POST "/harnesses/instance", (), InstanceRequest => InstanceSuggestion;
    /// The repo's imports and the upstream updates this Machine found.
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
    /// What skills of a resolved source mention, without fetching; the repo
    /// is not changed.
    RelatedImports: POST "/imports/related", (), RelatedImportsRequest => super::RelatedImports;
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
    /// One `GET /events` notification per server-sent event, see
    /// [`Client::events`](crate::client::Client::events).
    Events: GET "/events", (), () => EventStream;

    /// This Machine's Assignment and its revision, read together.
    Assignment: GET "/assignment", (), () => AssignmentSnapshot;
    SetAssignment: PUT "/assignment", (), AssignmentChanges => AssignmentUpdate;
    /// One of this Machine's Harnesses on or off.
    SetHarnessAssignment: POST "/assignment/harness/{harness}", &'a str, super::SetHarnessAssignment => AssignmentUpdate;
    RenameHarness: POST "/assignment/rename-harness", (), HarnessRenameRequest => HarnessRenameResult;
    /// A Harness here or on a linked Machine gets another's Assignment.
    CopyAssignment: POST "/assignment/copy", (), CopyAssignmentRequest => AssignmentUpdate;
    /// One of this Machine's Harnesses gets another's Assignment.
    CopyHarnessAssignment: POST "/assignment/copy-harness", (), HarnessCopyRequest => AssignmentUpdate;

    /// The linked Machines, as last heard of. `{id}` below is a Machine's
    /// identity, or its name if only one has it.
    Peers: GET "/peers", (), () => PeersView;
    /// Whether an SSH destination can be connected to and who answers there,
    /// or what stands in the way. Changes nothing; a link to that
    /// destination is tried again at once if all is well.
    ProbePeer: POST "/peers/probe", (), ProbePeerRequest => PeerCheck;
    /// Has SSH remember a host's key, then checks the connection again.
    TrustHost: POST "/peers/trust", (), TrustHostRequest => PeerCheck;
    /// 409 if SSH there makes no use of a key.
    SetUpKey: POST "/peers/key", (), SetUpKeyRequest => KeySetup;
    AddPeer: POST "/peers", (), AddPeerRequest => PeersView;
    AnswerPeer: POST "/peers/{id}/answer", &'a str, AnswerPeerRequest => PeersView;
    RemovePeer: DELETE "/peers/{id}", &'a str, () => PeersView;
    SetPeerDestinations: PUT "/peers/{id}/destinations", &'a str, super::SetPeerDestinations => PeersView;
    /// Returns once it listens there or can't, which `listener` says.
    ListenForPeers: PUT "/peers/listen", (), super::ListenForPeers => PeersView;
    /// Machines on this one's tailnet, as destinations to suggest.
    Tailnet: GET "/tailnet", (), () => TailnetView;
    LetPeerManage: POST "/peers/{id}/manage", &'a str, super::LetPeerManage => PeersView;
    /// 409 if its Assignment moved on, 503 if it isn't connected or didn't
    /// say whether it made the change.
    SetPeerAssignment: PUT "/peers/{id}/assignment", &'a str, AssignmentChanges => AssignmentUpdate;

    /// An item's revisions, newest first, across renames.
    ItemHistory: GET "/history", &'a super::HistoryQuery, () => super::ItemHistory;
    /// The items in history that the working tree doesn't have.
    DeletedItems: GET "/history/deleted", (), () => Vec<super::DeletedItem>;
    CompareRevisions: GET "/history/compare", &'a super::CompareQuery, () => super::Comparison;
    /// What restoring a revision into the Draft would do. It writes nothing.
    PreviewRestoreRevision: GET "/history/restore", &'a super::RestoreRevision, () => super::RestorePreview;
    /// 409 if it changed since its preview, or has Draft changes nobody said to replace.
    RestoreRevision: POST "/history/restore", (), super::RestoreRevisionRequest => super::RestoredRevision;
    /// This Machine's favorites, pins and saved searches, and when each item
    /// last changed.
    Library: GET "/library", (), () => super::LibraryView;
    EditLibrary: POST "/library/edit", (), super::EditLibrary => super::LibraryMarks;
    /// 409 if the name is taken, unless it says to replace.
    SaveSearch: POST "/library/searches", (), super::SaveSearch => super::LibraryMarks;
    DeleteSearch: POST "/library/searches/delete", (), super::DeleteSearch => super::LibraryMarks;
    /// This Machine's activity log, newest first.
    Activity: GET "/activity", &'a crate::local_api::ActivityQuery, () => crate::local_api::ActivityPage;
    /// The recorded changes of this Machine's Assignment, newest first.
    AssignmentHistory: GET "/assignment/history", &'a AssignmentHistoryQuery, () => super::AssignmentHistory;
    /// One recorded change, by the revision it made, with what it changed.
    AssignmentChange: GET "/assignment/history/{revision}", &'a str, () => AssignmentChangeDetails;
    CompareAssignments: POST "/assignment/history/compare", (), CompareAssignmentsRequest => AssignmentComparison;
    /// The Assignments kept under a name, newest first.
    NamedAssignments: GET "/assignment/snapshots", (), () => Vec<NamedAssignment>;
    /// 409 if the name is taken.
    SaveNamedAssignment: POST "/assignment/snapshots", (), super::SaveNamedAssignment => Vec<NamedAssignment>;
    RenameNamedAssignment: POST "/assignment/snapshots/rename", (), super::RenameNamedAssignment => Vec<NamedAssignment>;
    DeleteNamedAssignment: POST "/assignment/snapshots/delete", (), super::DeleteNamedAssignment => Vec<NamedAssignment>;
    /// What an undo or a restore would do; changes nothing.
    PreviewAssignmentRestore: POST "/assignment/restore/preview", (), RestoreAssignmentRequest => AssignmentRestorePreview;
    /// Makes a previewed undo or restore: 409 if anything changed since.
    RestoreAssignment: POST "/assignment/restore", (), RestoreAssignmentRequest => AssignmentUpdate;
    /// This Machine's configuration as a file's text. The client writes it.
    ExportConfig: POST "/config/export", (), ExportConfigRequest => ExportedConfig;
    /// What restoring such a file would do. Changes nothing.
    PreviewRestoreConfig: POST "/config/preview", (), RestoreConfigRequest => RestoreConfigPreview;
    /// 409 if anything it depends on changed since its preview.
    RestoreConfig: POST "/config/restore", (), RestoreConfigRequest => RestoredConfig;
    /// Recovered entries by the operation that set them aside.
    Recovery: GET "/recovery", &'a RecoveryQuery, () => RecoveryGroups;
    /// Where each entry would go, and what can't be restored; changes
    /// nothing.
    PreviewRecoveryRestore: POST "/recovery/restore/preview", (), RecoverySelection => sk1ll_core::recovery::RestorePlan;
    /// What became of each entry.
    RestoreRecovered: POST "/recovery/restore", (), super::RestoreRecovered => Vec<sk1ll_core::recovery::Restored>;
    /// What deleting the entries would lose; changes nothing.
    PreviewRecoveryDiscard: POST "/recovery/discard/preview", (), RecoverySelection => sk1ll_core::recovery::DiscardPlan;
    /// What became of each entry.
    DiscardReviewed: POST "/recovery/discard", (), super::DiscardReviewed => Vec<sk1ll_core::recovery::Discarded>;
    /// Copies entries into a new directory; they stay in recovery.
    ExportRecovered: POST "/recovery/export", (), super::ExportRecovered => RecoveryExport;
}
