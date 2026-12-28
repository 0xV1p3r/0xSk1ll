// Daemon serde contract: sk1ll-daemon/src/client.rs and sk1ll-proto/src/lib.rs.
// ItemRef and PathBuf serialize as strings; timestamps are Unix seconds.
export type ItemRef = string;
export type ItemId = string;
export type MachineStatus = 'blocked' | 'diverged' | 'conflict' | 'behind' | 'drafting' | 'in_sync';
export interface MachineReport {
  items: { item: ItemRef; id: ItemId; placed_in?: string[] }[];
  inventory_complete?: boolean; inventory_error?: string;
  baseline: string | null; drafts: ItemRef[]; unpushed: ItemRef[];
  // `kind`: the preset a Harness is, or is an instance of (`claude` for a second Claude Code config directory); null for a custom one.
  conflicts: { item: ItemRef; harness: string }[]; harnesses: { name: string; kind: string | null }[];
  blocked: boolean; clashes: ItemRef[]; behind: boolean; diverged: boolean;
  // An update stopped half-way: the items it waits for, if known.
  pull_pending?: ItemRef[];
  push_refused?: string;
}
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
export interface BackupView { url: string; automatic: boolean; state: BackupState; confirmed?: { commit: string; at: number }; error?: string }
export type BackupChange = { do: 'set'; url: string } | { do: 'remove' } | { do: 'automatic'; enabled: boolean };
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
export interface PeersView { machine: MachineName; peers: PeerView[]; requests: PeerRequest[] }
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
}
// `new_harnesses_default`: what a Harness without an entry has.
export interface Assignment { harnesses: Record<string, HarnessAssignment>; new_harnesses_default: boolean }
export type ToggleKind = 'skill' | 'rule' | 'new_skills_default' | 'new_rules_default';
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
export type DaemonEvent = { type: 'status' | 'draft' | 'peers' } | { type: 'assignment'; revision: number }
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
export type SettingSource = 'explicit' | 'harness_default' | 'new_harness_default';
export type PlacementState = 'placed' | 'pending' | 'pending_removal' | 'conflict' | 'not_placed' | 'unknown';
export interface ExplainIssue { message: string; action: string | null; command: string | null }
export interface HarnessExplanation {
  harness: string; setting: { source: SettingSource; enabled: boolean };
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
export interface CreateItemRequest { kind: 'skill' | 'rule'; name: string; description?: string }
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
