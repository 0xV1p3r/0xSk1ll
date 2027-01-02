// Daemon serde contract: sk1ll-daemon/src/client.rs and sk1ll-proto/src/lib.rs.
// ItemRef and PathBuf serialize as strings; timestamps are Unix seconds.
export type ItemRef = string;
export type ItemId = string;
export type MachineStatus = 'blocked' | 'diverged' | 'conflict' | 'behind' | 'drafting' | 'in_sync';
export interface MachineReport {
  items: { item: ItemRef; id: ItemId; placed_in?: string[] }[];
  // Its working tree's collections. Absent: a sk1ll that knows none, or they can't be read.
  collections?: ReportedCollection[];
  inventory_complete?: boolean; inventory_error?: string;
  baseline: string | null; drafts: ItemRef[]; unpushed: ItemRef[];
  // `kind`: the preset a Harness is, or is an instance of (`claude` for a second Claude Code config directory); null for a custom one.
  conflicts: { item: ItemRef; harness: string }[]; harnesses: { name: string; kind: string | null }[];
  blocked: boolean; clashes: ItemRef[]; behind: boolean; diverged: boolean;
  // An update stopped half-way: the items it waits for, if known.
  pull_pending?: ItemRef[];
  push_refused?: string;
}
export interface ReportedCollection { id: ItemId; name: string; items: ItemId[] }
// Where commits come from besides this Machine: `backup`, or a linked Machine's identity.
export type Source = string;
export interface StatusView {
  machine_id: string; repo_ready: boolean; repo: string; headline: MachineStatus;
  // The optional Git backup.
  backup: BackupView | null;
  // Histories that went apart from this Machine's.
  divergences?: Divergence[];
  // The update this Machine is Blocked on, or has yet to finish. `source` null: a merge made here.
  stopped?: { source: Source | null; commit: string };
  // The repo came from elsewhere: nothing goes into a Harness until the user confirms which ones.
  review_harnesses?: boolean;
  last_error: string | null; assignment_revision: number; report: MachineReport; draft_commit_complete: boolean;
  version?: string;
  // What interrupted keeps left in recovery, until each version is adopted or discarded.
  keep_report?: Unkept[];
}
export interface Divergence { source: Source; name: string; commit: string }
// `ahead`: it has newer commits to pull; `unrelated`: it holds another repo; `refused`: it refused this Machine's commits for good.
export type BackupState = 'current' | 'pending' | 'ahead' | 'diverged' | 'unrelated' | 'refused';
// `confirmed`: the newest commit of this Machine the backup is known to have, and when it had it.
export interface BackupView { url: string; automatic: boolean; on_commit: boolean; authorization_required: boolean; state: BackupState; confirmed?: { commit: string; at: number }; error?: string }
export type BackupChange = { do: 'set'; url: string } | { do: 'remove' } | { do: 'on_commit' } | { do: 'automatic'; enabled: boolean };
// A kept version still in recovery (`entry`, its recovery id), or a note (`entry` null).
export interface Unkept { item: ItemRef; entry: string | null; error: string }
export interface MachineName { id: string; name: string }
// `declined`, `removed`: the other user's answer. Nothing is sent until this one asks again.
export type LinkState = 'connected' | 'offline' | 'waiting' | 'declined' | 'removed';
// What has to work to connect, in the order it is found out: a failure at one says that those before it passed.
export type CheckStep = 'reach' | 'host' | 'login' | 'program' | 'protocol' | 'daemon' | 'machine' | 'repo';
// `lasting`: it takes a user to fix, so it is tried again only now and then.
export interface PeerProblem { step: CheckStep; message: string; lasting: boolean }
// Where the commit it last said it applied stands against this Machine's. `unknown`: that commit isn't here.
export type PeerSync = 'same' | 'behind' | 'ahead' | 'diverged' | 'unknown';
// One way to reach a linked Machine over SSH. `own_key`: with the key dedicated to sk1ll. `problem`: why the last try there failed, also while another is in use.
export interface PeerDestination { destination: string; in_use: boolean; own_key: boolean; problem?: PeerProblem }
// A linked Machine. Unless it is connected, its report and Assignment are as of `last_contact`.
export interface PeerView extends MachineName {
  // Where this Machine reaches it, the preferred first; empty if it connects here.
  destinations: PeerDestination[];
  link: LinkState;
  // While it has yet to agree: the code its user sees too.
  code?: string;
  problem?: PeerProblem; last_contact?: number;
  // `may_manage`: it may change this Machine's Assignment; `manageable`: this Machine may change its.
  may_manage: boolean; manageable: boolean;
  sync: PeerSync; report?: MachineReport; assignment?: AssignmentSnapshot;
}
// `id` names this very request: an answer to it answers no other.
export interface PeerRequest { id: string; machine: MachineName; code: string; at: number; brings_repo: boolean }
// Where linked Machines may connect without SSH, and why none can right now.
export interface PeerListener { address: string; problem?: string }
export interface PeersView { machine: MachineName; listener?: PeerListener; peers: PeerView[]; requests: PeerRequest[] }
// The key of a host SSH has never seen. `known_as`: other hosts it already trusts with this very key.
export interface HostKey { host: string; kind: string; fingerprint: string; known_as: string[] }
// `machine`: the identity of the linked Machine meant, so that another one that answers is a problem.
export interface TrustHostRequest { destination: string; fingerprint: string; machine?: string }
// `asked`: what SSH asks, in its words; an answer to one can be enough. `line`: what to add to authorized_keys by hand.
export interface KeySetup { checked?: PeerCheck; asked: string[]; problem?: string; line?: string }
export interface SetUpKeyRequest { destination: string; answers: { question: string; answer: string }[]; machine?: string }
// Where connecting stopped, or who answers. `offers_key`: the key dedicated to sk1ll could be set up there. With `host_key`, trusting that key goes on.
export interface PeerCheck { problem?: PeerProblem; host_key?: HostKey; offers_key: boolean; found?: FoundMachine }
// `brings_repo`: this Machine has no repo and gets its; `takes_repo`: the other way round.
// `linked`: it is linked or asked already, and adding it adds the destination.
export interface FoundMachine { machine: MachineName; version: string; brings_repo: boolean; takes_repo: boolean; linked: boolean }
// What Tailscale here knows. `missing`: it isn't installed; `down`: it isn't connected.
export type TailnetState = 'missing' | 'down' | 'up';
// `peer`: the linked Machine it is.
export interface TailnetMachine { name: string; destination: string; online: boolean; tailscale_ssh: boolean; peer?: string }
export interface TailnetView { state: TailnetState; machines: TailnetMachine[] }
export interface AddPeerRequest { destination: string; machine: string }
export interface HarnessAssignment {
  new_skills_default: boolean; new_rules_default: boolean;
  skills: Record<string, boolean>; rules: Record<string, boolean>;
  // By collection ID: on or off; one that isn't there decides nothing.
  collections?: Record<string, boolean>;
}
// `new_harnesses_default`: what a Harness without an entry has.
export interface Assignment { harnesses: Record<string, HarnessAssignment>; new_harnesses_default: boolean }
// `collection`: `item_id` is the collection's.
export type ToggleKind = 'skill' | 'rule' | 'collection' | 'new_skills_default' | 'new_rules_default';
export interface ToggleChange { harness: string; kind: ToggleKind; item_id?: ItemId; name?: string; enabled: boolean | null }
// `expected`: apply only to this revision, else HTTP 409 and nothing changes.
export interface Expected { revision: number }
// `replace`: Harnesses whose whole Assignment is replaced before `changes` (a copy, or its undo).
export interface AssignmentChanges { changes: ToggleChange[]; replace?: Record<string, HarnessAssignment>; expected?: Expected | null }
export interface AssignmentSnapshot extends Assignment { revision: number }
export interface CachedAssignmentSnapshot { assignment: Assignment; revision: number }
export interface AssignmentUpdate extends CachedAssignmentSnapshot { errors?: string[] }
// The GUI bridge adds a byte fingerprint to the Daemon's Draft entry.
export interface DraftEntry { item: ItemRef; change: 'added' | 'modified' | 'deleted'; paths: string[]; fingerprint: string }
export interface DiffView { item: ItemRef; diff: string; target?: string }
export interface CommitMessage { items: ItemRef[]; message: string }
export interface ReviewedDraftItem { item: ItemRef; fingerprint: string }
export interface CommitRequest { items: string[]; message?: string; author?: string; reviewed?: ReviewedDraftItem[] }
export interface CommitResponse { sha: string; items: ItemRef[]; message: string }
export interface RestoreRequest { items: string[]; all: boolean; reviewed?: ReviewedDraftItem[] }
export interface RestoreResponse { discarded: ItemRef[]; kept?: string[]; overwritten?: string[] }
export type PullResult = { state: 'up_to_date' } | { state: 'updated'; from: string | null; to: string }
  | { state: 'blocked'; baseline: string; items: ItemRef[]; pending?: boolean } | { state: 'diverged'; incoming: string };
export interface CommitInfo { id: string; subject: string; author: string; at: number; items: ItemRef[] }
// A file both sides changed. `ours` or `theirs` null: that side deleted it, or it isn't text (`binary`: take a side).
// `merged`: Git's attempt, with conflict markers.
export interface Overlap { path: string; item: ItemRef; ours: string | null; theirs: string | null; merged: string | null; binary: boolean }
// What integrating `theirs` gives. `draft_clashes`: Draft items to commit or restore first.
export interface MergePreview {
  ours: string; theirs: string; base: string; our_commits: CommitInfo[]; their_commits: CommitInfo[];
  incoming: ItemRef[]; overlaps: Overlap[]; draft_clashes: ItemRef[];
}
export type Settlement = { take: 'ours' } | { take: 'theirs' } | { take: 'content'; text: string };
export interface ResolveDivergenceRequest { ours: string; theirs: string; settled: Record<string, Settlement>; message?: string }
export interface PullKeepRequest { items: string[]; all: boolean }
export interface PullKeepResult { pull: PullResult; kept?: ItemRef[] }
export interface ConflictView {
  kind?: string; id?: string; item?: ItemRef; path?: string; displaced_at?: number;
  // Harness conflicts only: newest mtime of the Harness content (when it was last edited), not a first-seen time.
  detected_at?: number | null;
  harness: string; name: string; items: ItemRef[]; dest: string; reason: string | null;
  // Harness conflicts: false for `block` instructions. Recovered content: false where Adopt can't tell where it goes.
  adoptable: boolean;
  // Harness conflicts only: false where sk1ll didn't put the content there, so it won't replace it with the Draft's.
  overwritable?: boolean;
  // Recovered content only: it holds a change (a save during a swap, a Draft edit Adopt replaced), so it needs the user.
  // Absent: unchanged since sk1ll set it aside.
  changed?: boolean;
  // Recovered content only: the hand edit the user chose to overwrite, as it was. Kept (`changed`), but no Conflict.
  overwritten?: boolean;
  // Recovered content only: what set it aside. `harness`: a sync or an Adopt (`harness` names where); `pull`: a pull,
  // or a Restore, in the skills repo's working tree.
  source?: 'harness' | 'pull';
  // Recovered content only, what it is to the user: `changed` needs them (adopt or discard it); `overwritten` is an edit
  // they chose to overwrite, kept but no Conflict; `unchanged` is a routine copy, removed on its own after a while.
  state?: RecoveryState;
  conflict_kind?: ConflictKind;
}
export interface DiscardRecoveredRequest { ids: string[] }
// `left`: entries that couldn't be discarded, and why.
export interface DiscardRecoveredResult { left: { id: string; error: string }[] }
export type RecoveryState = 'unchanged' | 'changed' | 'overwritten';
export type ConflictKind = 'skill' | 'rule' | 'instructions';
export interface ConflictTarget { harness: string; name: string; kind: ConflictKind }
export interface HarnessView {
  name: string; origin: string;
  // `kind`: the preset it is, or is an instance of; `home`: that preset's config directory (both null for a custom Harness).
  harness: { kind: string | null; home: string | null; skills: string | null; instructions: string | null; instructions_format: 'block' | 'rules'; mode: 'symlink' | 'copy' };
}
// `preset`: built in (machine.toml can only override or disable it); `configured`: machine.toml has an entry;
// `available`: an opt-in preset (added after 0.1.0) that machine.toml doesn't enable, or gemini without its opt-in
// skills directory; enabling it takes that up (`harness` shows what it then syncs into).
export interface HarnessChoice { name: string; installed: boolean; enabled: boolean; harness: HarnessView['harness']; preset?: boolean; configured?: boolean; available?: boolean; setup_warning?: string }
export interface HarnessSettings { path: string; harnesses: HarnessChoice[] }
// A config directory an environment variable of the app's points at (`var`, e.g. CLAUDE_CONFIG_DIR), not yet a Harness:
// `harness` is the preset instance adding it makes, and `name` the one the Daemon offers it under. `warning`: what it
// overlaps, so it isn't offered as on.
export interface HarnessCandidate { name: string; var: string; harness: HarnessView['harness']; warning?: string }
// What first-run setup did with a candidate: added, declined (not kept), skipped for its warning, or refused by the Daemon
// (it overlaps one added before it, its name was taken meanwhile, or it is no longer what was reviewed).
export type AdoptedCandidate = { candidate: HarnessCandidate } & ({ outcome: 'added' | 'declined' } | { outcome: 'skipped'; warning: string } | { outcome: 'refused'; reason: string });
// A found config folder the user kept in first-run setup: found by the variable and the home it was shown with, not its
// name, and added under the name it was shown with.
export interface ReviewedCandidate { var: string; home: string; name: string }
// Which found folders first-run setup adds: every eligible one (unattended), or only those kept, each as reviewed.
export type CandidateSelection = 'all_eligible' | { kept: ReviewedCandidate[] };
export interface InstanceRequest { preset: string; home: string }
// A preset instance in a config folder the user chose, and the name the Daemon offers it under.
export interface InstanceSuggestion { name: string; harness: HarnessView['harness'] }
// `add`: the Daemon derives the Harness from what machine.toml sets for `name`: `preset` and `home` make it that preset
// (or an instance of it) in `home`, and each other setting given replaces that one (a path of '': none).
export type HarnessChange = { op: 'enable' | 'disable' | 'remove'; name: string } | { op: 'set'; name: string; harness: HarnessView['harness'] }
  | { op: 'add'; name: string; preset?: string; home?: string; skills?: string; instructions?: string; instructions_format?: HarnessView['harness']['instructions_format']; mode?: HarnessView['harness']['mode'] };
// Apply answers 409 if machine.toml changed while it was written; it never removes what sk1ll placed.
// `copy_assignment_from`: with a `set` or `enable`, the Harness first gets this other Harness's Assignment (both
// defaults and every toggle, replacing its own); the preview plans with it.
export interface HarnessChangeRequest { change: HarnessChange; fingerprint?: string; copy_assignment_from?: string }
export interface InstructionPreview {
  path: string; format: 'block' | 'rules'; content: string; next_content: string; differs: boolean; diff: string;
}
export interface SyncResult { fingerprint?: string; conflicts: ConflictView[]; kept?: ConflictView[]; actions?: PlacementView[]; completed?: PlacementView[]; changed?: PlacementView; errors?: string[] }
export interface PlacementView {
  harness: string; kind: 'create' | 'update' | 'remove' | 'conflict'; item: 'skill' | 'rule' | 'instructions';
  name: string; dest: string; reason: string | null;
}
// `placed`: what sk1ll placed where the change stops syncing, which stays there (`remove`: managed, `conflict`: edited
// by hand); turning the Harness's items off first lets sync take it out. `sync`: what the sync after the change does.
export interface HarnessPreview {
  fingerprint: string;
  path: string; name: string; before: HarnessView['harness'] | null; after: HarnessView['harness'] | null;
  placed: PlacementView[]; warnings?: string[]; sync: PlacementView[];
}
// `errors`: what the sync after the change failed to place; machine.toml changed either way.
export interface HarnessApplied { harnesses: HarnessChoice[]; errors: string[] }
// `left`: managed content still placed, so machine.toml was not changed (`applied` false) and the items stay off.
export interface HarnessTakenOut { applied: boolean; taken_out: PlacementView[]; left?: PlacementView[]; harnesses: HarnessChoice[]; errors: string[] }
// How the app can start the Daemon itself; not a Daemon type.
export type ServiceManager = 'systemd';
export interface ServiceInfo { default_socket: boolean; binary: string | null; manager: ServiceManager; available: boolean; active: boolean; restartable: boolean; unit: string | null }
export type DaemonStarted = ServiceManager | 'process';
export interface ImportUpdate { name: string; source: string; ref: string; locked: string; upstream: string }
export interface ImportsView { imports?: ImportEntry[]; checked_at: number | null; updates: ImportUpdate[]; errors: { name: string; message: string }[] }
export interface ImportUpdated { name: string; old_commit: string | null; new_commit: string; changed: boolean }
export interface CommandError { message: string; status: number | null; unreachable: boolean }
export interface DaemonConnection { reachable: boolean; message: string | null; retry_in_ms: number }
export type DaemonEvent = { type: 'status' | 'draft' | 'peers' | 'library' } | { type: 'assignment'; revision: number }
  | { type: 'imports'; updates: ImportUpdate[] };

export interface ItemView { id: ItemId | null;
  item: ItemRef; in_baseline: boolean; draft: DraftEntry['change'] | null; unpushed: boolean; description: string | null;
}

export interface SkillCandidate { path: string; default_name: string; description: string | null; taken: boolean; total_bytes?: number; warnings?: { path: string; kinds: ('executable' | 'script' | 'binary' | 'large')[] }[] }
export interface ResolvedSource { source: string; git_ref: string; commit: string; candidates: SkillCandidate[] }
export interface ResolveRequest { link: string; path?: string; ref?: string }
export interface ImportChanges {
  locked: string; upstream: string; truncated: boolean; files: string[];
  commits: { sha: string; date: string; subject: string }[];
}
export interface AddImportRequest { name: string; source: string; path: string; ref: string; commit?: string }

export type ContentType = 'personal' | 'import' | 'rule' | 'unmanaged';
// `resumable`: identical to the existing personal copy, so Adopt resumes an interrupted adoption.
export interface ContentVariant {
  hash: string; description: string | null; locations: { harness: string; path: string }[]; resumable?: boolean;
}
export interface ContentEntry {
  name: string; item: ItemRef | null; id: ItemId | null; type: ContentType; description: string | null;
  draft: DraftEntry['change'] | null; in_baseline: boolean; path: string | null;
  enabled_harnesses: string[]; clashes_with_repo: boolean; variants: ContentVariant[];
  // The user's own tags, lowercase and sorted; none for Unmanaged skills.
  tags: string[];
}
// Changes, not the whole list, so two clients editing one item don't undo each other. `item`: skill:<name> or rule:<name>.
export interface EditTags { item: ItemRef; add: string[]; remove: string[] }
export interface ItemTags { item: ItemRef; tags: string[] }
// Items whose text files match. `item`: skill:, rule: or unmanaged:<name>. `line` null: the path matches. `more`: further matching
// lines. `harness`: Unmanaged skills, a Harness that has the variant. `truncated`: it stopped at its limit.
export interface FileMatch { path: string; line: number | null; text: string; harness?: string }
export interface ItemMatches { item: string; matches: FileMatch[]; more: number }
export interface SearchResults { items: ItemMatches[]; truncated: boolean }
// `uncertain`: the check guesses, so it may be no problem at all. `item` null: about the repo itself. `path`: repo-relative.
export type Severity = 'error' | 'warning';
export interface Finding { code: string; severity: Severity; uncertain: boolean; item: ItemRef | null; path: string; line: number | null; message: string; action: string }
export interface LintReport { findings: Finding[]; checked: number }
// Why an item is, or isn't, in this Machine's Harnesses (one, or all).
export interface ExplainQuery { item: string; harness?: string }
export type SettingSource = 'explicit' | 'collection' | 'harness_default' | 'new_harness_default';
export type PlacementState = 'placed' | 'pending' | 'pending_removal' | 'conflict' | 'not_placed' | 'unknown';
export interface ExplainIssue { message: string; action: string | null; command: string | null }
// A collection the item is in that is set in the Harness; those that are on come first.
export interface CollectionSetting { id: ItemId; name: string; on: boolean }
export interface HarnessExplanation {
  harness: string; setting: { source: SettingSource; enabled: boolean; collections: CollectionSetting[] };
  // Why it can't go there whatever its Assignment says; null: it applies.
  not_applicable: string | null;
  placement: { state: PlacementState; dest: string | null; mode: 'symlink' | 'copy' | null };
  issues: ExplainIssue[];
}
export interface Explanation { item: ItemRef; id: ItemId | null; harnesses: HarnessExplanation[] }
export interface ContentQuery { item: string; hash?: string; harness?: string }
export interface FileEntry { path: string; kind: 'file' | 'directory' | 'symlink'; size: number }
export type WriteFileRequest = ContentQuery & { path: string; content: string; expected: string };
export interface FileContent { fingerprint: string | null; path: string; text: string | null; binary: boolean; too_large: boolean; size: number }
export interface Editor { id: string; name: string; kind: 'gui' | 'terminal' | 'system' }
export interface EditorsView { editors: Editor[]; preferred_editor: string }

export interface PushResult { pushed: boolean }
export interface CreateItemRequest { kind: 'skill' | 'rule'; name: string; description?: string; bundled?: 'sk1ll' }
// Personal Skills and Rules only; Imports use removeImport. Both are Draft changes.
export interface DeleteItemRequest { kind: 'skill' | 'rule'; name: string }
export interface RenameItemRequest { kind: 'skill' | 'rule'; name: string; to: string }
export interface RenameItemResponse { item: ItemRef }
export type ConflictDiffRequest = (ConflictTarget & { id?: never }) | { id: string; harness?: never; name?: never; kind?: never };
export type ImportState = 'clean' | 'modified' | 'missing';
export interface ImportEntry { name: string; source: string; ref: string; path: string; locked: string | null; state: ImportState }
export interface RemoveImportRequest { name: string; force: boolean }

// A newer app release (sk1ll-gui/src-tauri/src/updates.rs). `notes`: its CHANGELOG section; `date`: RFC 3339.
export interface AvailableUpdate { version: string; current_version: string; notes: string | null; date: string | null }
export type UpdateProgress = { stage: 'downloading'; percent: number | null } | { stage: 'installing' | 'restarting_daemon' | 'relaunching' };

// `item` in a request: an Item ID, an ItemRef, or the `key` of a history. Commits are full ids, newest first.
export type RevisionChange = 'added' | 'modified' | 'renamed' | 'deleted';
// `source`: what the commit says it by; a commit that says nothing has no known Machine.
export interface CommitMachine { name: string; source: 'author' | 'message' }
export interface Revision {
  commit: string; at: number; subject: string; author: string; email: string; machine: CommitMachine | null; change: RevisionChange;
  // The name it had then, and before a rename.
  item: ItemRef; type: ContentType; previous: ItemRef | null;
  // `path`: the commit is older than the Item ID, and has the item at the same path.
  matched_by: 'id' | 'path'; merge: boolean;
}
export interface HistoryQuery { item: string; after?: string; limit?: number }
// `next`: the `after` of the next page. `ambiguous`: older commits that several items could continue are left out.
export interface ItemHistory {
  key: string; id: ItemId | null; item: ItemRef; type: ContentType; exists: boolean; draft: boolean; total: number;
  revisions: Revision[]; next: string | null; ambiguous: boolean;
}
// `deleted` is null while only the Draft deletes it (`in_draft`).
export interface DeletedItem { key: string; id: ItemId | null; item: ItemRef; type: ContentType; in_draft: boolean; deleted: Revision | null; last_commit: string }
// Without `to`: the Draft.
export interface CompareQuery { item: string; from: string; to?: string }
export interface Comparison { before: ItemRef | null; after: ItemRef | null; diff: string; too_large: string[] }
// `as`: the name for a deleted item.
export interface RestoreRevision { item: string; commit: string; as?: string }
export type BlockerKind = 'pull_pending' | 'name_taken' | 'in_the_way' | 'staged' | 'unsupported' | 'unchanged';
export interface Blocker { kind: BlockerKind; message: string }
export interface RestorePreview {
  item: ItemRef; type: ContentType; id: ItemId | null; commit: string; was: ItemRef; deleted: boolean;
  added: string[]; changed: string[]; removed: string[]; import_entry: boolean; diff: string; too_large: string[];
  replaces_draft: boolean; blockers: Blocker[]; fingerprint: string;
}
export interface RestoreRevisionRequest extends RestoreRevision { fingerprint: string; replace_draft: boolean }
// `recovered`: the copies of what was replaced. `left`: files someone wrote meanwhile, which stay.
export interface RestoredRevision { item: ItemRef; id: ItemId | null; commit: string; recovered: string[]; left: string[] }
// What happened on this Machine (sk1ll-daemon/src/local_api/activity.rs), newest first.
export type ActivityAction = 'commit_created' | 'commits_received' | 'assignment_changed' | 'assignment_restored' | 'import_added' | 'import_updated' | 'import_removed' | 'import_forked'
  | 'harness_added' | 'harness_changed' | 'harness_enabled' | 'harness_disabled' | 'harness_removed' | 'harness_renamed' | 'backup_succeeded' | 'backup_failed' | 'link_added' | 'link_removed'
  | 'recovery_kept' | 'recovery_adopted' | 'recovery_discarded' | 'recovery_exported' | 'item_restored' | 'config_exported' | 'config_restored';
export type ActivityFailure = 'unreachable' | 'refused' | 'out_of_step' | 'unrelated' | 'other';
export interface ActivityItem { item: ItemRef; id?: ItemId }
export interface ActivityEntry {
  id: number; at: number; action: ActivityAction;
  // The linked Machine it came from or is about; absent: this one alone.
  machine?: MachineName; items?: ActivityItem[]; harnesses?: string[]; commit?: string; revision?: number; count?: number; failure?: ActivityFailure;
}
// `action`: names separated by commas; `from` inclusive, `to` exclusive (Unix seconds); `before`: `next` of the page before.
export interface ActivityQuery { machine?: string; item?: string; action?: string; from?: number; to?: number; before?: number; limit?: number }
// `machines` and `actions`: those in the whole log, whatever the query.
export interface ActivityPage { entries: ActivityEntry[]; next?: number; machine: MachineName; machines: MachineName[]; actions: ActivityAction[] }
export type AssignmentOrigin = { by: 'local' | 'hand_edit' | 'restore' | 'machine_config' } | { by: 'peer'; machine: MachineName } | { by: 'undo'; revision: number };
export type AssignmentOriginKind = AssignmentOrigin['by'] | 'unknown';
export interface AssignmentHistoryQuery { before?: number; limit?: number; origin?: AssignmentOriginKind; harness?: string; item?: string }
export interface HarnessRenamed { from: string; to: string }
// `item` null: no item in the repo has this ID now.
export interface AssignedItem { id: ItemId; item: ItemRef | null }
// `previous` null: the history starts here. `origin` null: not recorded. `values`: how many toggles and defaults it changed.
export interface AssignmentChange {
  revision: number; previous: number | null; at: number; origin: AssignmentOrigin | null; renamed: HarnessRenamed | null;
  harnesses: string[]; items: AssignedItem[]; collections: { id: ItemId; name: string | null }[]; values: number; complete: boolean;
}
// `revision`: the Assignment's now. `problem`: why some of the history can't be shown.
export interface AssignmentHistory { changes: AssignmentChange[]; more: boolean; revision: number; problem: string | null }
export type AssignmentPoint = { at: 'now' } | { at: 'revision'; revision: number } | { at: 'snapshot'; name: string };
export interface CompareAssignmentsRequest { from: AssignmentPoint; to: AssignmentPoint }
export interface DefaultChange { before: boolean; after: boolean }
// `before`, `after`: the explicit toggle, or null where it follows the default. `on_…`: whether it is on either way.
export interface ItemToggleChange extends AssignedItem { kind: ToggleKind; before: boolean | null; after: boolean | null; on_before: boolean; on_after: boolean }
// A collection's setting. `name` null: the repo has no such collection now.
export interface CollectionChange { id: ItemId; name: string | null; before: boolean | null; after: boolean | null }
// `here`: sk1ll syncs into it now. `own_…`: it has an entry; without one it has the default for new Harnesses.
export interface HarnessComparison {
  harness: string; here: boolean; own_before: boolean; own_after: boolean;
  new_skills_default: DefaultChange | null; new_rules_default: DefaultChange | null; collections: CollectionChange[]; items: ItemToggleChange[];
}
export interface AssignmentComparison { from: number; to: number; renamed: HarnessRenamed[]; new_harnesses_default: DefaultChange | null; harnesses: HarnessComparison[] }
export interface AssignmentChangeDetails { change: AssignmentChange; comparison: AssignmentComparison | null }
export interface NamedAssignment { name: string; at: number; revision: number }
export type RestoreTarget = { what: 'undo'; revision: number } | { what: 'revision'; revision: number } | { what: 'snapshot'; name: string };
export interface AssignmentToggle { harness: string; kind: ToggleKind; id: ItemId }
// `include`: toggles changed again since that an undo takes back too. `fingerprint`: the preview's, which a restore needs.
export interface RestoreAssignmentRequest { target: RestoreTarget; include?: AssignmentToggle[]; fingerprint?: string }
export interface ChangedSince extends AssignedItem { harness: string; kind: ToggleKind; collection: string | null; before: boolean | null; now: boolean | null; included: boolean }
// `placements`: what the sync does because of it; null if that can't be told now.
export interface AssignmentRestorePreview {
  fingerprint: string; changes: AssignmentComparison; changed_since: ChangedSince[];
  missing_harnesses: string[]; new_harnesses: string[]; placements: PlacementView[] | null;
}
// The app's own preferences in a configuration file. The Daemon only carries them; one left out was never set.
export type ThemePreference = 'system' | 'light' | 'dark';
export interface AppPreferences { theme?: ThemePreference; sidebar?: boolean; editor?: string; check_updates?: boolean }
export interface ExportConfigRequest { app: AppPreferences | null }
export interface ExportedConfig { text: string; warnings: string[] }
export interface ConfigFile { path: string; text: string }
export interface RestoreParts { harnesses: boolean; assignment: boolean; notifications: boolean; library: boolean }
// Paths in the file at `from`, or inside it, are at `to` here.
export interface PathMapping { from: string; to: string }
// `fingerprint`: the preview's, to restore; 409 if what it was made from changed since.
export interface RestoreConfigRequest { document: string; parts: RestoreParts; mappings: PathMapping[]; fingerprint?: string | null }
export type HarnessEffect = 'added' | 'changed' | 'enabled' | 'disabled' | 'unchanged';
// `before` null: no Harness here has that name. `after` null: `problem` keeps it from being restored.
export interface HarnessRestore { name: string; effect: HarnessEffect; before: HarnessChoice | null; after: HarnessChoice | null; problem: string | null }
// `portable`: inside the home directory. `suggested`: a `to` that probably fits better.
export interface PathReview { from: string; to: string; harnesses: string[]; exists: boolean; portable: boolean; suggested: string | null }
export interface Switched { before: boolean; after: boolean }
// Only what differs. `synced` false: no such Harness is in use here, and its Assignment is kept for when one is.
export interface HarnessAssignmentRestore { harness: string; synced: boolean; new_skills_default: Switched | null; new_rules_default: Switched | null; collections: CollectionChange[]; on: ItemRef[]; off: ItemRef[] }
// `missing`: items this repo doesn't have; their toggles are kept and do nothing until it does.
export interface AssignmentRestore { changed: boolean; new_harnesses_default: Switched | null; harnesses: HarnessAssignmentRestore[]; missing: { kind: ToggleKind; id: ItemId; name: string | null }[] }
// A favorite or pin in the file. `item` null: this repo has no such item; `name`: what the file calls it. It is kept until the item is back.
export interface RestoredMark { id: ItemId; item: ItemRef | null; name: string | null }
// What the file adds to this Machine's marks; nothing is removed. `replaced`: saved searches whose name is taken here.
export interface LibraryRestore { favorites: RestoredMark[]; pins: RestoredMark[]; searches: string[]; replaced: string[] }
// `contents`: the parts the file has. `kept`: Harnesses only this Machine has, left alone. `not_detected`: built-in ones that
// were on there because their folder was found, and aren't here. `unfinished`: an earlier restore stopped half-way.
export interface RestoreConfigPreview {
  fingerprint: string; path: string; contents: RestoreParts; harnesses: HarnessRestore[]; kept: string[]; not_detected: string[];
  paths: PathReview[]; assignment: AssignmentRestore | null; notifications: Switched | null; library: LibraryRestore | null; app: AppPreferences | null;
  placed: PlacementView[]; sync: PlacementView[]; problems: string[]; warnings: string[]; unfinished: boolean;
}
// `complete` false: the Assignment is restored, machine.toml is not, and `paused` Harnesses are off. `previous`: a copy of
// machine.toml as it was.
export interface RestoredConfig { complete: boolean; paused: string[]; previous: string | null; errors: string[] }
// Why content was set aside: a sync, a sync or **Use Draft version** over a hand edit, an Adopt, newer commits, discarded
// Draft changes, an earlier revision brought back; `unknown`: an older sk1ll didn't record it.
export type RecoveryReason = 'sync' | 'forced_sync' | 'adopt' | 'pull' | 'restore' | 'item_restore' | 'unknown';
// Bytes on disk. `shared`: of these, what other hard links keep on disk; `unknown`: entries whose size isn't known, not in `bytes`.
export interface StorageUsage { bytes: number; shared: number; unknown: number }
// `since`, `until`: Unix seconds, both inclusive. `item`: an Item ID, `kind:name` or a bare name, followed across renames.
export interface RecoveryQuery { since?: number; until?: number; item?: string; reason?: RecoveryReason; needs_user?: boolean; sizes?: boolean; fresh?: boolean }
export type RecoveredEntry = ConflictView & { item_id?: string; usage?: StorageUsage };
// What one operation set aside. `hidden`: its entries the query left out.
export interface RecoveryGroup { id: string; reason: RecoveryReason; at: number; harnesses: string[]; items: ItemRef[]; entries: RecoveredEntry[]; hidden: number; usage?: StorageUsage }
// `total`, `total_usage`: all of Recovery, whatever the query. `unreadable`: entries kept that can't be read.
export interface RecoveryGroups { groups: RecoveryGroup[]; total: number; unreadable: number; usage?: StorageUsage; total_usage?: StorageUsage }
export interface RecoverySelection { ids?: string[]; groups?: string[]; all?: boolean }
export type RestoreDestination = 'vacant' | 'committed' | 'draft' | 'harness';
// `holds`: what is there now. `refused`: why it can't be brought back. `same_place`: selected entries that go to the same place;
// none of them does until the user picks one.
export interface RestoreStep { id: string; item: ItemRef; harness: string; target?: string; holds?: RestoreDestination; changed_since?: boolean; refused?: string; same_place?: string[] }
export interface RestorePlan { entries: RestoreStep[]; fingerprint: string }
export interface RestoreRecovered { ids: string[]; fingerprint: string }
// Without `target` it wasn't brought back, and `error` says why. `kept`: it is still in Recovery.
export interface Restored { id: string; item: ItemRef; target?: string; error?: string; kept?: boolean }
// `only_copy`: it may hold a change that exists nowhere else.
export interface DiscardStep { id: string; item: ItemRef; harness: string; state: RecoveryState; only_copy: boolean; usage: StorageUsage; refused?: string; fingerprint: string }
// `usage`, `only_copies`: without the refused ones.
export interface DiscardPlan { entries: DiscardStep[]; usage: StorageUsage; only_copies: number }
export interface DiscardReviewed { entries: { id: string; fingerprint: string }[]; only_copies: boolean }
export interface Discarded { id: string; error?: string }
export interface ExportRecovered { select: RecoverySelection; dest: string }
export interface ExportedEntry {
  id: string; item: ItemRef; item_id?: string; kind: 'skill' | 'rule' | 'instructions' | 'draft'; harness: string; reason: RecoveryReason; operation?: string;
  displaced_at: number; state: RecoveryState; original_path: string; path: string; left_out?: string[];
}
export interface RecoveryExport { dest: string; entries: ExportedEntry[] }

// Collections (`local_api/collections.rs`). Where one is on is in the Assignment.
export interface CollectionView { id: ItemId; name: string; description: string | null; items: AssignedItem[] }
// `problem`: collections.toml can't be read; sync then waits if the Assignment has any set.
export interface CollectionsView { collections: CollectionView[]; problem: string | null }
export interface CreateCollection { name: string; description?: string | null; items?: ItemRef[] }
// `description` '' clears it. `remove_ids`: members no item has any more.
export interface EditCollection { id: ItemId; name?: string | null; description?: string | null; add?: ItemRef[]; remove?: ItemRef[]; remove_ids?: ItemId[] }
export interface EditTagsOfMany { items: ItemRef[]; add?: string[]; remove?: string[] }

// This Machine's own marks on the Library (`local_api/library.rs`): never in git, and by Item ID.
export type LibraryPlacement = 'unassigned' | 'unplaced' | 'unknown' | 'placed';
// Unset fields are left out. `harness`, `placement`: on this Machine. `collection`: its ID. `broken`: has findings that are errors.
export interface SavedFilters {
  type?: ContentType; tag?: string; harness?: string; collection?: ItemId; placement?: LibraryPlacement; changed_days?: number;
  favorite?: boolean; pinned?: boolean; findings?: boolean; broken?: boolean;
}
export interface SavedSearch { name: string; search: string; filters: SavedFilters }
// `pins`: in the order they show. IDs no item has are kept. `problem`: the file couldn't be read, so none show; the next change keeps it aside.
export interface LibraryMarks { favorites: ItemId[]; pins: ItemId[]; searches: SavedSearch[]; problem: string | null }
export type ChangedSource = 'draft' | 'commit' | 'unknown';
// When an item last changed, from its Draft files or the last commit that changed it. `at` null: unknown.
export interface ItemChanged { item: ItemRef; id: ItemId | null; source: ChangedSource; at: number | null }
// `sync_error`: the last sync failed, so the report of where items are is from before it.
export interface LibraryView extends LibraryMarks { changed: ItemChanged[]; changed_problem: string | null; sync_error: string | null }
export interface EditLibrary { favorite?: ItemId[]; unfavorite?: ItemId[]; pin?: ItemId[]; unpin?: ItemId[]; move_pin?: { id: ItemId; before: ItemId | null } | null }
// `replace` false: 409 if the name is taken.
export interface SaveSearch { search: SavedSearch; replace: boolean }

// Relations (`local_api/relations.rs`). `refers`: only found in the text, a suggestion until the user declares it.
export type RelationKind = 'requires' | 'recommends';
export type LinkKind = RelationKind | 'refers';
export interface Evidence { path: string; line: number; text: string }
export interface Outgoing { kind: LinkKind; target: ItemRef; id: ItemId | null; present: boolean; source?: string; evidence: Evidence[] }
export interface Incoming { kind: LinkKind; item: ItemRef; id: ItemId | null; evidence: Evidence[] }
export type UnmetWhy = 'missing' | 'off' | 'not_applicable';
// `via`: the items between the two; empty if it is required directly.
export interface Unmet { needs: ItemRef; why: UnmetWhy; via: ItemRef[] }
// `enabled` false: `unmet` is what turning it on there would lack.
export interface HarnessRequirements { harness: string; enabled: boolean; unmet: Unmet[] }
export interface CollectionName { id: ItemId; name: string }
export interface DeletionImpact { required_by: ItemRef[]; recommended_by: ItemRef[]; referred_by: ItemRef[]; harnesses: string[]; collections: CollectionName[] }
export interface ItemRelations {
  item: ItemRef; id: ItemId | null; outgoing: Outgoing[]; incoming: Incoming[]; collections: CollectionName[];
  // Each starts with this item.
  cycles: ItemRef[][]; harnesses: HarnessRequirements[]; deletion: DeletionImpact; problem: string | null;
}
export interface RelationSummary { item: ItemRef; id: ItemId | null; requires: ItemRef[]; missing: ItemRef[]; unmet_in: string[]; suggestions: number }
export interface RelationsView { items: RelationSummary[]; cycles: ItemRef[][]; problem: string | null }
export interface SetRelation { target: ItemRef; kind: RelationKind; source?: string }
export interface EditRelations { item: ItemRef; set?: SetRelation[]; remove?: ItemRef[] }
export type PlannedChange = { do: 'assignment'; machine?: string; changes: AssignmentChanges } | { do: 'harness'; harness: string; enabled: boolean }
  | { do: 'delete_item'; item: ItemRef } | { do: 'edit_collection'; edit: EditCollection } | { do: 'delete_collection'; id: ItemId };
export interface HarnessImpact { harness: string; on: ItemRef[]; off: ItemRef[]; unmet: (Unmet & { item: ItemRef })[] }
export interface Impact { harnesses: HarnessImpact[]; required_by: ItemRef[]; problem: string | null }
export interface RelatedImportsRequest { source: string; git_ref: string; commit: string; paths: string[] }
// `path` null: the source doesn't have it.
export interface RelatedImport { name: string; path: string | null; description: string | null; installed: ItemRef | null; mentioned_by: string[]; evidence: Evidence[] }
export interface RelatedImports { related: RelatedImport[] }
