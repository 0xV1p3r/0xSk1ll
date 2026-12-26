//! The local API's request and response types, with the server's and core's
//! types it carries re-exported. The JSON the GUI reads is pinned by the
//! golden samples in `crates/sk1ll-gui/contract`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use sk1ll_core::content::{
    ContentEntry, ContentQuery, ContentType, FileContent, FileEntry, FileQuery, WriteFileRequest,
};
pub use sk1ll_core::explain::{
    AssignmentState, Explanation, HarnessExplanation, Issue, Placement, PlacementState, Setting, SettingSource,
};
pub use sk1ll_core::harness_rename::RenameRequest as HarnessRenameRequest;
pub use sk1ll_core::imports::ImportChanges;
pub use sk1ll_core::lint::{Finding, LintReport, Severity};
pub use sk1ll_core::search::{FileMatch, ItemMatches, SearchQuery, SearchResults};
pub use sk1ll_core::tags::{EditTags, ItemTags};
pub use sk1ll_core::{HarnessCandidate, HarnessChange, HarnessChoice, InstanceSuggestion};
pub use sk1ll_proto::{
    Assignment, AssignmentChanges, AssignmentCopyPreview, AssignmentSnapshot, AssignmentUpdate, ErrorBody, FleetView,
    ImportSkipped, ImportUpdate, ItemRef, JoinCode, JoinCodeRequest, LogEntry, LogFacets, LogQuery,
    MachineAssignmentCopy, MachineReport, MachineStatus, OrphansPruned, OrphansView, PruneOrphans, Scope,
    SetHarnessAssignment,
};

/// The daemon's connection to the server, or standalone operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Standalone,
    Connecting,
    Connected,
    /// The server is unreachable; the machine keeps working from its cache.
    Offline,
    /// The server (or something in front of it) answers 401 to the machine's
    /// token. Like Offline, the machine keeps working and keeps retrying;
    /// only the server's explicit `revoked` message removes it.
    AuthRejected,
    /// The server speaks another protocol version ([`StatusView::server`]
    /// says which release it runs). Like Offline, the machine keeps working
    /// from its cache and retrying, until one side is upgraded.
    Incompatible,
    /// The machine was removed from the fleet; the daemon no longer manages it.
    Revoked,
}

/// The server's versions, from the headers of its last handshake response
/// (a refused one included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerVersion {
    /// Its release (`0.2.0`), or `None` if it didn't say.
    pub version: Option<String>,
    /// Its [`sk1ll_proto::PROTOCOL_VERSION`].
    pub protocol: Option<u32>,
}

/// Whether this machine manages its own repo or belongs to a fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonMode {
    Joined,
    Standalone,
}

/// `GET /status`: this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusView {
    pub machine_id: String,
    pub server_url: Option<String>,
    pub mode: DaemonMode,
    pub has_origin: bool,
    pub repo_ready: bool,
    pub repo: PathBuf,
    /// Computed locally; standalone never becomes Offline.
    pub headline: MachineStatus,
    pub connection: Connection,
    pub last_error: Option<String>,
    pub revoked: bool,
    /// The server's baseline as last announced (nudge or our own push).
    pub server_baseline: Option<String>,
    /// Revision of the applied assignment snapshot.
    pub assignment_revision: u64,
    /// No assignment snapshot is stored (lost or never received): harnesses
    /// are left alone until the server sends one.
    #[serde(default)]
    pub awaiting_assignment: bool,
    /// Since when (Unix seconds) the server has been rejecting the token.
    #[serde(default)]
    pub auth_rejected_since: Option<i64>,
    /// What the daemon reports to the server.
    pub report: MachineReport,
    /// A Draft was committed here (and pushed to the server when joined).
    pub draft_commit_complete: bool,
    /// The daemon's build ([`sk1ll_core::VERSION`]).
    #[serde(default)]
    pub version: String,
    /// The daemon's [`sk1ll_proto::PROTOCOL_VERSION`].
    #[serde(default)]
    pub protocol: u32,
    /// What the server last said about its versions; `None` before the
    /// first answer, and on a standalone machine.
    #[serde(default)]
    pub server: Option<ServerVersion>,
    /// What interrupted keeps left in recovery, until the user adopts or
    /// discards each version: read from the repo on every reconcile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep_report: Vec<sk1ll_core::draft::Unkept>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

/// Read-only inventory (`GET /items`). Baseline membership comes from the
/// applied origin/main commit, never from the working tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemView {
    pub item: ItemRef,
    pub id: Option<sk1ll_core::ItemId>,
    pub in_baseline: bool,
    pub draft: Option<ChangeKind>,
    pub unpushed: bool,
    /// A cheap, single-line SKILL.md frontmatter description, when available.
    pub description: Option<String>,
}

/// `GET /repo`: the repo's content as `sk1ll list` and `sk1ll status` show
/// it, read from the working tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoContent {
    pub skills: Vec<sk1ll_core::Skill>,
    pub rules: Vec<sk1ll_core::Rule>,
    pub imports: Vec<sk1ll_core::ImportStatus>,
    /// A pull stopped half-way and has to finish first.
    pub pull_pending: bool,
}

/// One draft item (`GET /draft`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftEntry {
    pub item: ItemRef,
    pub change: ChangeKind,
    /// Repo-relative display paths. Non-UTF-8 paths use Git-style quoting.
    pub paths: Vec<String>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedDraftItem {
    pub item: ItemRef,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffView {
    pub item: ItemRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<PathBuf>,
    pub diff: String,
}

/// `GET /commit/message`: the message a commit of `items` gets by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitMessage {
    pub items: Vec<ItemRef>,
    pub message: String,
}

/// Items are `kind:name` or a bare skill/rule name that is in the draft.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRequest {
    pub items: Vec<String>,
    /// Default: `commit <items> from <machine>`.
    #[serde(default)]
    pub message: Option<String>,
    /// `"Name <email>"`. Default: git's identity, else the machine id.
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<Vec<ReviewedDraftItem>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitResponse {
    pub sha: String,
    pub items: Vec<ItemRef>,
    pub message: String,
    /// Pushed to the server; otherwise queued until the daemon reconnects.
    pub pushed: bool,
    pub push_error: Option<String>,
    /// The server refused the push for good: pushing again won't help.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub push_refused: bool,
    /// The pull before the push turned the commit back into Draft changes:
    /// it conflicts with the new Baseline (nothing is lost).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
}

/// `POST /conflicts/displaced/discard`: the entries the user was shown, by
/// id, so one set aside since stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardRecoveredRequest {
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscardRecoveredResult {
    /// Entries that couldn't be discarded (another repo's, or a pull is pending).
    pub left: Vec<Undiscarded>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undiscarded {
    pub id: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreRequest {
    #[serde(default)]
    pub items: Vec<String>,
    /// Restore the whole draft (`items` must be empty).
    #[serde(default)]
    pub all: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<Vec<ReviewedDraftItem>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreResponse {
    /// Items that left the Draft after Restore.
    pub discarded: Vec<ItemRef>,
    /// Recovery entries that keep the restored version of items a pull is
    /// Blocked on, to adopt (`sk1ll recover adopt`) once the pull is done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
    /// Recovery entries with the restored version of the other items: they
    /// stay until adopted or discarded, but are no Conflict.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overwritten: Vec<String>,
}

/// `POST /pull`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PullResult {
    UpToDate,
    /// `from` is `None` when the machine had no baseline yet.
    Updated {
        from: Option<String>,
        to: String,
    },
    /// The new baseline clashes with `items`; the machine stays on its old one.
    /// `uncommitted`: unpushed commits (short id and subject) that conflicted
    /// with it and were turned back into Draft changes, nothing lost.
    Blocked {
        baseline: String,
        items: Vec<ItemRef>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pending: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        uncommitted: Vec<String>,
    },
}

/// `POST /pull/keep`: pull, keeping the Draft's version of the clashing
/// `items` (or of every one, with `all`) on top of the new Baseline. The
/// pull stays Blocked while it clashes with an item not named.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullKeepRequest {
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullKeepResult {
    pub pull: PullResult,
    /// The items whose Draft version is back on top of the new Baseline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<ItemRef>,
}

/// What clears a pull Blocked on `items`, as every message about it says:
/// keep this Machine's version with `sk1ll pull --keep`, or take the new
/// Baseline's by restoring them.
pub fn blocked_hint(items: &[ItemRef]) -> String {
    let names: Vec<String> = items.iter().map(ToString::to_string).collect();
    let names = names.join(" ");
    format!(
        "the new baseline also changes {names}, which this machine changed too. Keep your version (the whole file, \
         over the other change) with `sk1ll pull --keep {names}`, or take the new baseline's with `sk1ll restore \
         {names}` and then `sk1ll pull`"
    )
}

/// `GET /conflicts`: harness content sk1ll won't overwrite on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displaced_at: Option<u64>,
    /// Harness conflicts: the newest modification time (Unix seconds) of the
    /// Harness content, i.e. when it was last edited, not a first-seen time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_at: Option<u64>,
    pub harness: String,
    /// The kind of Harness content to pass to adopt/overwrite. Recovery uses its ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_kind: Option<ConflictKind>,
    /// A skill name, a rule name, or "instructions" for a block.
    pub name: String,
    pub items: Vec<ItemRef>,
    pub dest: PathBuf,
    pub reason: Option<String>,
    /// Only copied skills and rule files can be adopted, not `block` instructions.
    pub adoptable: bool,
    /// A recovered entry that holds a change (written to while sk1ll
    /// replaced it, a Draft edit Adopt replaced, ...): a conflict, unless
    /// `overwritten`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// A recovered entry that is the hand edit the user chose to overwrite,
    /// as it was: kept until adopted or discarded, but no conflict.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overwritten: bool,
    /// Recovered content only: what set it aside, `harness` (a sync or an
    /// Adopt, `harness` naming where) or `pull` (from the skills repo's
    /// working tree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<sk1ll_core::recovery::Source>,
    /// Recovered content only: what it is to the user, from `changed` and
    /// `overwritten`: `unchanged`, `changed` (it needs the user: adopt or
    /// discard it) or `overwritten` (kept, but no conflict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<sk1ll_core::recovery::State>,
}

impl ConflictView {
    /// [`Self::state`] of recovered content; from `changed` and
    /// `overwritten` where a daemon older than that field sent none.
    /// `None` for a Harness conflict.
    pub fn recovered_state(&self) -> Option<sk1ll_core::recovery::State> {
        use sk1ll_core::recovery::State;
        let older = || match (self.overwritten, self.changed) {
            (true, _) => State::Overwritten,
            (false, true) => State::Changed,
            (false, false) => State::Unchanged,
        };
        self.id.as_ref().map(|_| self.state.unwrap_or_else(older))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictTarget {
    pub harness: String,
    pub name: String,
    pub kind: ConflictKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    Skill,
    Rule,
    Instructions,
}

impl ConflictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Rule => "rule",
            Self::Instructions => "instructions",
        }
    }
}

/// `GET /harnesses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessView {
    pub name: String,
    pub harness: sk1ll_core::Harness,
    /// `detected`, `override` or `local`.
    pub origin: String,
}

/// `POST /setup/harnesses/{name}` body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetHarnessEnabled {
    pub enabled: bool,
}

/// `POST /harnesses/candidates`: the variables of
/// [`HOME_VARS`](sk1ll_core::machine::HOME_VARS) as the client's environment
/// has them (an empty or non-UTF-8 value is left out), with `~` expanded by
/// the client: the engine's home may not be the client's, so it skips a
/// value that isn't absolute.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCandidatesRequest {
    pub vars: BTreeMap<String, String>,
}

impl HarnessCandidatesRequest {
    /// The variables as this process's environment has them.
    pub fn from_env() -> Self {
        let vars = sk1ll_core::machine::HOME_VARS.iter().filter_map(|(var, _)| Some((*var, std::env::var(var).ok()?)));
        Self::from_vars(vars, dirs::home_dir().as_deref())
    }

    /// `vars` as a client with the home directory `home` sends them: `~`
    /// and `~/` expanded against `home` (left as they are without one, so
    /// the engine skips them), empty values left out.
    pub fn from_vars<'a>(vars: impl IntoIterator<Item = (&'a str, String)>, home: Option<&Path>) -> Self {
        let expand = |value: String| match (value.strip_prefix('~'), home) {
            (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
                home.join(rest.trim_start_matches('/')).to_str().map_or(value.clone(), String::from)
            }
            _ => value,
        };
        let vars = vars.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), expand(v))).collect();
        Self { vars }
    }
}

/// A candidate the user reviewed and kept: found by the variable it was
/// found in and the `home` it was shown with ([`HarnessCandidate::harness`]),
/// not by its name, which a concurrent change may give to another directory;
/// and added under the `name` it was shown with, whatever the candidates the
/// user didn't keep would make of it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedCandidate {
    pub var: String,
    pub home: String,
    pub name: String,
}

impl From<&HarnessCandidate> for ReviewedCandidate {
    fn from(c: &HarnessCandidate) -> Self {
        Self { var: c.var.clone(), home: c.harness.home.clone().unwrap_or_default(), name: c.name.clone() }
    }
}

/// Which candidates `POST /setup/candidates/adopt` adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSelection {
    /// Unattended setup (`sk1ll init`, `sk1ll join`): every one that
    /// overlaps nothing, as setup takes up the opt-in presets it finds.
    AllEligible,
    /// Interactive setup: only these, each only if the engine derives it
    /// again as it was reviewed; any other is left out.
    Kept(Vec<ReviewedCandidate>),
}

/// `POST /setup/candidates/adopt`: first-run setup adds the candidates
/// `vars` (as [`HarnessCandidatesRequest`] has them) point at that `adopt`
/// selects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptCandidatesRequest {
    pub vars: BTreeMap<String, String>,
    pub adopt: CandidateSelection,
}

/// What `POST /setup/candidates/adopt` did with one candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptedCandidate {
    pub candidate: HarnessCandidate,
    #[serde(flatten)]
    pub outcome: CandidateOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CandidateOutcome {
    /// Added to `machine.toml`, on.
    Added,
    /// Not selected: the user didn't keep it (or never saw it).
    Declined,
    /// Not offered: what it overlaps (the candidate's warning).
    Skipped { warning: String },
    /// The engine refused to add it: it overlaps one added before it, its
    /// name was taken meanwhile, or it is no longer what the user reviewed.
    Refused { reason: String },
}

/// `POST /harnesses/instance`: an instance of `preset` in `home`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceRequest {
    pub preset: String,
    pub home: String,
}

/// `GET /harnesses/config`: every harness this machine can sync into, and
/// the `machine.toml` they come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessSettings {
    /// The daemon's `machine.toml` (it may not exist yet).
    pub path: PathBuf,
    pub harnesses: Vec<HarnessChoice>,
}

/// `POST /harnesses/preview`, `POST /harnesses/apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessChangeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    pub change: HarnessChange,
    /// With a `set` or `enable`: first give the Harness the Assignment of
    /// this other Harness of the Machine (both defaults and every toggle,
    /// replacing its own), so its first sync places that. The preview's
    /// `sync` plans with the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_assignment_from: Option<String>,
}

/// `POST /assignment/copy-harness`: `to` gets `from`'s Assignment, both
/// defaults and every toggle, replacing its own. Both are Harnesses of this
/// Machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCopyRequest {
    pub from: String,
    pub to: String,
}

/// One thing sync placed, or would place, in a harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementView {
    pub harness: String,
    /// `create`, `update`, `remove` or `conflict` (left alone). In
    /// [`HarnessPreview::placed`], `remove` is managed content and
    /// `conflict` a copy edited by hand.
    pub kind: String,
    /// `skill`, `rule` or `instructions` (a block).
    pub item: String,
    /// A skill name, a rule file, or the rules a block holds.
    pub name: String,
    pub dest: PathBuf,
    pub reason: Option<String>,
}

/// `POST /harnesses/preview`: what a harness change would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessPreview {
    pub fingerprint: String,
    pub path: PathBuf,
    pub name: String,
    /// The harness as synced into now (`None`: it isn't).
    pub before: Option<sk1ll_core::Harness>,
    /// The harness once the change is made (`None`: no longer synced into).
    pub after: Option<sk1ll_core::Harness>,
    /// Content sk1ll placed where the change stops syncing. The change
    /// leaves it in place, unmanaged; `POST /harnesses/take-out` takes it
    /// out first instead.
    pub placed: Vec<PlacementView>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// What the sync after the change does in this harness.
    pub sync: Vec<PlacementView>,
    /// No assignment yet (a joined machine waiting for the server's), so
    /// `sync` is empty and the harness is left alone until it arrives.
    pub awaiting_assignment: bool,
}

/// `POST /harnesses/apply`: `machine.toml` was changed and the harnesses synced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessApplied {
    pub harnesses: Vec<HarnessChoice>,
    /// What the sync after the change failed to place; `machine.toml` was
    /// changed either way.
    pub errors: Vec<String>,
}

/// `POST /harnesses/take-out`: the harness's items were turned off and
/// synced; `machine.toml` was changed (`applied`) only if that took out
/// everything sk1ll placed there. Else `left` lists what is still placed
/// and the items stay off, so the same request can be retried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessTakenOut {
    pub applied: bool,
    /// What sync took out (into the recovery area where its rules say so).
    pub taken_out: Vec<PlacementView>,
    /// Managed content still placed: why the change wasn't made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<PlacementView>,
    pub harnesses: Vec<HarnessChoice>,
    /// What the syncs failed to place or remove.
    pub errors: Vec<String>,
}

/// `POST /imports/{name}/update`: the import was re-vendored into the draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportUpdated {
    pub name: String,
    pub old_commit: Option<String>,
    pub new_commit: String,
    pub changed: bool,
}

/// `POST /imports/update`: each import re-vendored into the draft, and each
/// that couldn't be fetched, which stays as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportsUpdated {
    pub updated: Vec<ImportUpdated>,
    pub failed: Vec<sk1ll_proto::ImportError>,
}

/// `POST /imports/resolve`: what a pasted link leads to. Fetches it into the
/// import cache; the repo is not changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveImportRequest {
    /// A GitHub repo, folder (`/tree/<ref>/<path>`) or file (`/blob/...`)
    /// link, `github:owner/repo`, or any git URL or local path.
    pub link: String,
    /// Overrides the link's path when non-empty (`""` keeps the link's,
    /// since a resolve lists every skill under it anyway).
    #[serde(default)]
    pub path: String,
    #[serde(rename = "ref", default, skip_serializing_if = "String::is_empty")]
    pub git_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSource {
    /// What an import from it records: `github:owner/repo`, or the URL/path.
    pub source: String,
    /// The link's ref, `HEAD` if it names none.
    pub git_ref: String,
    pub commit: String,
    /// One entry when the link points at a skill directory; otherwise every
    /// directory with a `SKILL.md` under it, sorted by path.
    pub candidates: Vec<SkillCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidate {
    /// Repo-relative directory; `""` for the repo root. Pass it as
    /// [`AddImportRequest::path`].
    pub path: String,
    pub default_name: String,
    pub description: Option<String>,
    /// An import or personal skill already has `default_name`.
    pub taken: bool,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub warnings: Vec<sk1ll_core::imports::FileWarning>,
}

/// `POST /imports/add`. `source` may be any link [`ResolveImportRequest`]
/// takes, and must lead to exactly one skill. A given `path` or `ref`
/// overrides what the link names; a `ref` must equal the link's own ref
/// unless `path` is given too. To add a previewed candidate, send
/// [`ResolvedSource::git_ref`], [`SkillCandidate::path`] and
/// [`ResolvedSource::commit`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddImportRequest {
    /// Empty: the skill's default name.
    pub name: String,
    pub source: String,
    /// Absent: the link's path. `""` is the repo root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Absent (or empty): the link's ref, else `HEAD`.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    /// Vendor exactly this commit (it must be in the fetched source), e.g.
    /// the one a resolve previewed; the manifest still records `ref`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// `POST /imports/update`: one import (`name`) or all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateImportsRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Overwrite local edits to vendored imports.
    #[serde(default)]
    pub force: bool,
}

/// `POST /imports/fork`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportName {
    pub name: String,
}

/// `POST /imports/remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveImportRequest {
    pub name: String,
    #[serde(default)]
    pub force: bool,
}

/// `POST /sync`: re-sync the harnesses now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// Also overwrite hand edits sk1ll would otherwise report as conflicts
    /// (content it doesn't manage is still never replaced).
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Conflicts left after the sync.
    pub conflicts: Vec<ConflictView>,
    /// Recovery entries holding a change (an edit a forced sync overwrote,
    /// a save during a swap), to adopt or discard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<ConflictView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<PlacementView>>,
    /// Placements completed before a reviewed apply stopped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completed: Vec<PlacementView>,
    /// The placement whose staged copy no longer matched the reviewed digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<PlacementView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// One instruction file in a harness's render preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionPreview {
    pub path: PathBuf,
    pub format: sk1ll_core::machine::InstructionsFormat,
    /// Rendered rules, as printed by the CLI.
    pub content: String,
    /// Complete proposed file, including any surrounding user content.
    pub next_content: String,
    pub differs: bool,
    pub diff: String,
}

/// `POST /push`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushResult {
    /// Whether there was anything to push.
    pub pushed: bool,
}

/// `POST /join`: like `sk1ll join`, done by the running daemon.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinApiRequest {
    pub server_url: String,
    /// Empty when `admin_token` is set.
    #[serde(default)]
    pub code: String,
    /// The server's admin token, used once to create a join code for the
    /// first machine of a new fleet. Never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_token: Option<String>,
    #[serde(default)]
    pub machine_id: Option<String>,
    #[serde(default)]
    pub copy_from: Option<String>,
    /// Absolute path of the clone; default: the daemon's current repo.
    #[serde(default)]
    pub repo: Option<PathBuf>,
}

impl std::fmt::Debug for JoinApiRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinApiRequest")
            .field("server_url", &crate::auth::redact(&self.server_url))
            .field("code", &"<redacted>")
            .field("admin_token", &self.admin_token.as_ref().map(|_| "<redacted>"))
            .field("machine_id", &self.machine_id)
            .field("copy_from", &self.copy_from)
            .field("repo", &self.repo)
            .finish()
    }
}

/// One `GET /events` notification; the SSE event name is its `type`.
/// Notifications carry no state: re-fetch what changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// `GET /status` changed. Also invalidates `/items` when a pull or
    /// commit changes the applied Baseline or unpushed commits.
    Status,
    /// The draft's item list changed.
    Draft,
    /// A new assignment was applied.
    Assignment { revision: u64 },
    /// The server's set of imports with upstream updates changed.
    Imports { updates: Vec<ImportUpdate> },
    /// The fleet view may have changed (connection, baseline, removals).
    Fleet,
}

impl Event {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Draft => "draft",
            Self::Assignment { .. } => "assignment",
            Self::Imports { .. } => "imports",
            Self::Fleet => "fleet",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportsView {
    pub checked_at: Option<i64>,
    pub updates: Vec<ImportUpdate>,
    pub errors: Vec<sk1ll_proto::ImportError>,
    /// Imports the server's settings kept it from checking, with the reason.
    #[serde(default)]
    pub skipped: Vec<ImportSkipped>,
    #[serde(default)]
    pub imports: Vec<ImportEntry>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportEntry {
    pub name: String,
    pub source: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub path: String,
    pub locked: Option<String>,
    pub state: sk1ll_core::ImportState,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateItemRequest {
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
    /// A skill shipped with sk1ll ([`sk1ll_core::bundled`]) to copy instead
    /// of starting empty; `description` is then ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundled: Option<String>,
}
/// A personal Skill or Rule (`kind` is `skill` or `rule`); Imports use `/imports/remove`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteItemRequest {
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessRenameResult {
    pub update: AssignmentUpdate,
    pub routed_rules: Vec<String>,
}

/// Renames an item in the Draft while keeping its Item ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameItemRequest {
    pub kind: String,
    pub name: String,
    pub to: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameItemResponse {
    pub item: ItemRef,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConflictDiffRequest {
    Target(ConflictTarget),
    Recovery { id: String },
}

/// `POST /imports/{name}/update-reviewed`: update to the upstream commit
/// the user reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedImportUpdate {
    pub expected: String,
    pub force: bool,
}

// Queries: what a URL carries after its path, read by the router's handlers
// and written by `Endpoint::path` (see `super::Url`).

/// `?fresh=true`: the caller acts on what it reads (`sk1ll restore --all`),
/// so the read waits for a running engine operation and reconciles first
/// instead of answering from the last Snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fresh {
    #[serde(default)]
    pub fresh: bool,
}

/// `?item=`: one item, `kind:name` or a bare name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemQuery {
    pub item: String,
}

/// `?item=&harness=`: one item, in one Harness of this Machine or in all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplainQuery {
    /// `skill:<name>`, `rule:<name>` or a bare name.
    pub item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

/// `?items=a,b`: items, comma-separated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemsQuery {
    pub items: String,
}

impl ItemsQuery {
    pub fn new(items: &[String]) -> Self {
        Self { items: items.join(",") }
    }
}

/// `POST /imports/{name}/update`: `?force=true` overwrites local edits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateImportQuery {
    #[serde(default)]
    pub force: bool,
}

/// `GET /sync`: `?force=true` previews a forced sync.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPreviewQuery {
    #[serde(default)]
    pub force: bool,
}

/// `GET /imports/{name}/changes`: `?upstream=<commit>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportChangesQuery {
    pub upstream: Option<String>,
}
