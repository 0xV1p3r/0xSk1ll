// Daemon serde contract: sk1ll-daemon/src/client.rs and sk1ll-proto/src/lib.rs.
// ItemRef and PathBuf serialize as strings; timestamps are Unix seconds.
export type ItemRef = string;
export type ItemId = string;
export type MachineStatus = 'offline' | 'blocked' | 'conflict' | 'behind' | 'drafting' | 'in_sync';
export type Connection = 'connecting' | 'connected' | 'offline' | 'auth_rejected' | 'incompatible' | 'revoked' | 'standalone';
// The Server's release and protocol, from the headers of its last handshake response.
export interface ServerVersion { version: string | null; protocol: number | null }
export interface MachineReport {
  seq: number; items: { item: ItemRef; id: ItemId; placed_in?: string[] }[];
  inventory_complete?: boolean; inventory_error?: string;
  baseline: string | null; drafts: ItemRef[]; unpushed: ItemRef[];
  // `kind`: the preset a Harness is, or is an instance of (`claude` for a second Claude Code config directory); null for a custom one.
  conflicts: { item: ItemRef; harness: string }[]; harnesses: { name: string; kind: string | null }[];
  blocked: boolean; clashes: ItemRef[]; behind: boolean;
  push_refused?: string;
}
export interface StatusView {
  mode: 'joined' | 'standalone'; has_origin: boolean; repo_ready: boolean;
  machine_id: string; server_url: string | null; repo: string; headline: MachineStatus; connection: Connection;
  last_error: string | null; revoked: boolean; server_baseline: string | null; assignment_revision: number;
  awaiting_assignment: boolean; auth_rejected_since: number | null; report: MachineReport;
  draft_commit_complete: boolean;
  version?: string;
  // The Daemon's protocol version, and what the Server last said about its versions.
  protocol?: number; server?: ServerVersion | null;
  // What interrupted keeps left in recovery, until each version is adopted or discarded.
  keep_report?: Unkept[];
}
// A kept version still in recovery (`entry`, its recovery id), or a note (`entry` null).
export interface Unkept { item: ItemRef; entry: string | null; error: string }
// What a Machine may manage, from its join code.
export type Scope = 'fleet' | 'self';
// `registration`: random and new for every join (two joins can share a `joined_at` second).
export interface MachineRow {
  id: string; status: MachineStatus; connected: boolean; joined_at: number; last_seen: number | null;
  report: MachineReport | null; scope?: Scope; registration?: string | null;
}
export interface FleetView { baseline: string | null; machines: MachineRow[] }
export interface HarnessAssignment {
  new_skills_default: boolean; new_rules_default: boolean;
  skills: Record<string, boolean>; rules: Record<string, boolean>;
}
// `new_harnesses_default`: what a Harness without an entry has, everything on (standalone) or off (a Fleet).
export interface Assignment { harnesses: Record<string, HarnessAssignment>; new_harnesses_default: boolean }
export type ToggleKind = 'skill' | 'rule' | 'new_skills_default' | 'new_rules_default';
export interface ToggleChange { harness: string; kind: ToggleKind; item_id?: ItemId; name?: string; enabled: boolean | null }
// `expected`: apply only to this revision (and registration, when given), else HTTP 409 and nothing changes.
export interface Expected { revision: number; registration?: string | null }
export interface AssignmentChanges { changes: ToggleChange[]; expected?: Expected | null }
// `registration` comes with a Server's GET of one Machine's Assignment.
export interface AssignmentSnapshot extends Assignment { revision: number; registration?: string | null }
// `registration`: which registration of the Machine it was read for (see `registrationOf`).
export interface CachedAssignmentSnapshot { assignment: Assignment; revision: number; registration?: string | null }
export interface AssignmentUpdate extends Omit<CachedAssignmentSnapshot, 'registration'> { entries: LogEntry[]; errors?: string[] }
export type LogCause = { type: 'change' | 'orphan_pruned' | 'default_materialized' | 'machine_removed' | 'harness_added' }
  | { type: 'undo'; entry: number } | { type: 'harness_renamed'; from: string; to: string };
export interface LogEntry {
  id: number; at: number; author: string; machine: string; harness: string; kind: ToggleKind;
  item_id: ItemId | null; name: string | null; before: boolean | null; after: boolean | null; cause: LogCause;
}
// Filters run on the Server before `limit`, so the last id of a page is the next `before`.
// `item` matches a substring of `<kind>:<name>` ignoring ASCII case; empty strings match everything.
export interface Orphan { machine: string; harness: string; kind: 'skill' | 'rule'; item_id: ItemId; name: string | null }
export interface OrphansView { orphans: Orphan[] }
export interface OrphansPruned { entries: LogEntry[] }
export interface LogQuery { machine?: string; harness?: string; author?: string; item?: string; before?: number; limit?: number }
// Distinct values over the whole Assignment log, sorted.
export interface LogFacets { machines: string[]; harnesses: string[]; authors: string[] }
// The GUI bridge adds a byte fingerprint to the Daemon's Draft entry.
export interface DraftEntry { item: ItemRef; change: 'added' | 'modified' | 'deleted'; paths: string[]; fingerprint: string }
export interface DiffView { item: ItemRef; diff: string; target?: string }
export interface CommitMessage { items: ItemRef[]; message: string }
export interface ReviewedDraftItem { item: ItemRef; fingerprint: string }
export interface CommitRequest { items: string[]; message?: string; author?: string; reviewed?: ReviewedDraftItem[] }
export interface CommitResponse { sha: string; items: ItemRef[]; message: string; pushed: boolean; push_error: string | null; push_refused?: boolean; uncommitted?: boolean }
export interface RestoreRequest { items: string[]; all: boolean; reviewed?: ReviewedDraftItem[] }
export interface RestoreResponse { discarded: ItemRef[]; kept?: string[]; overwritten?: string[] }
export type PullResult = { state: 'up_to_date' } | { state: 'updated'; from: string | null; to: string }
  | { state: 'blocked'; baseline: string; items: ItemRef[]; pending?: boolean; uncommitted?: string[] };
export interface PullKeepRequest { items: string[]; all: boolean }
export interface PullKeepResult { pull: PullResult; kept?: ItemRef[] }
export interface ConflictView {
  kind?: string; id?: string; item?: ItemRef; path?: string; displaced_at?: number;
  // Harness conflicts only: newest mtime of the Harness content (when it was last edited), not a first-seen time.
  detected_at?: number | null;
  harness: string; name: string; items: ItemRef[]; dest: string; reason: string | null;
  // Harness conflicts: false for `block` instructions. Recovered content: false where Adopt can't tell where it goes.
  adoptable: boolean;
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
  placed: PlacementView[]; warnings?: string[]; sync: PlacementView[]; awaiting_assignment: boolean;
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
// `skipped`: Imports the Server's import check settings kept it from checking.
export interface ImportsView { imports?: ImportEntry[]; checked_at: number | null; updates: ImportUpdate[]; errors: { name: string; message: string }[]; skipped?: { name: string; reason: string }[] }
export interface ImportUpdated { name: string; old_commit: string | null; new_commit: string; changed: boolean }
// `admin_token` replaces `code` for the first Machine of a new Fleet.
export interface JoinApiRequest { server_url: string; code: string; admin_token?: string; machine_id?: string; copy_from?: string; repo?: string }
export interface Joined { machine_id: string; repo: string; setup: 'cloned' | 'adopted'; harnesses: string[]; revision: number }
export interface JoinCode { code: string; expires_at: number; scope: Scope }
export interface CommandError { message: string; status: number | null; unreachable: boolean }
export interface DaemonConnection { reachable: boolean; message: string | null; retry_in_ms: number }
export type DaemonEvent = { type: 'status' | 'draft' | 'fleet' } | { type: 'assignment'; revision: number }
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
// `stale`: the last Assignment the Server sent, which may have changed since; `awaiting`: none yet.
export type AssignmentState = 'current' | 'stale' | 'awaiting';
export type SettingSource = 'explicit' | 'harness_default' | 'new_harness_default' | 'unknown';
export type PlacementState = 'placed' | 'pending' | 'pending_removal' | 'conflict' | 'not_placed' | 'unknown';
export interface ExplainIssue { message: string; action: string | null; command: string | null }
export interface HarnessExplanation {
  harness: string; setting: { source: SettingSource; enabled: boolean | null };
  // Why it can't go there whatever its Assignment says; null: it applies.
  not_applicable: string | null;
  placement: { state: PlacementState; dest: string | null; mode: 'symlink' | 'copy' | null };
  issues: ExplainIssue[];
}
export interface Explanation { item: ItemRef; id: ItemId | null; assignment: AssignmentState; harnesses: HarnessExplanation[] }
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

export interface MachineAssignmentCopy {
  source: string;
  mode: 'replace' | 'merge';
  harnesses?: { from: string; to: string }[];
  expected?: Expected;
  source_expected?: Expected;
}
// `changes`: what the copy would toggle on the target.
export interface CopyChange { harness: string; kind: ToggleKind; item_id?: ItemId; name?: string; before: boolean | null; after: boolean | null }
export interface AssignmentCopyPreview { count: number; changes: CopyChange[]; target: Expected; source: Expected }
// A newer app release (sk1ll-gui/src-tauri/src/updates.rs). `notes`: its CHANGELOG section; `date`: RFC 3339.
export interface AvailableUpdate { version: string; current_version: string; notes: string | null; date: string | null }
export type UpdateProgress = { stage: 'downloading'; percent: number | null } | { stage: 'installing' | 'restarting_daemon' | 'relaunching' };
