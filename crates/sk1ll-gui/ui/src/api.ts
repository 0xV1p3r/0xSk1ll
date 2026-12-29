import { invoke } from '@tauri-apps/api/core';
import type * as T from './types';

export const api = {
  renderInstructions: (name: string) => invoke<T.InstructionPreview[]>('render_instructions', { name }),
  previewSync: () => invoke<T.SyncResult>('preview_sync'),
  syncNow: (fingerprint: string) => invoke<T.SyncResult>('sync_now', { fingerprint }),
  init: () => invoke<void>('init'),
  cloneRepo: (url: string) => invoke<void>('clone_repo', { url }),
  changeBackup: (change: T.BackupChange) => invoke<T.BackupView | null>('change_backup', { change }),
  checkBackup: () => invoke<T.BackupView | null>('check_backup'),
  divergence: (source: T.Source) => invoke<T.MergePreview>('divergence', { source }),
  resolveDivergence: (request: T.ResolveDivergenceRequest) => invoke<T.PullResult>('resolve_divergence', { request }),
  // Ends the review of a repo that came from elsewhere, and syncs.
  confirmHarnesses: () => invoke<void>('confirm_harnesses'),
  push: () => invoke<T.PushResult>('push'),
  createItem: (request: T.CreateItemRequest) => invoke<void>('create_item', { request }),
  deleteItem: (request: T.DeleteItemRequest) => invoke<void>('delete_item', { request }),
  renameItem: (request: T.RenameItemRequest) => invoke<T.RenameItemResponse>('rename_item', { request }),
  checkImports: () => invoke<T.ImportsView>('check_imports'),
  removeImport: (request: T.RemoveImportRequest) => invoke<void>('remove_import', { request }),
  conflictDiff: (request: T.ConflictDiffRequest) => invoke<T.DiffView>('conflict_diff', { request }),
  setPreferredEditor: (editorId: string) => invoke<void>('set_preferred_editor', { editorId }),
  skills: () => invoke<T.ContentEntry[]>('skills'),
  skillTree: (query: T.ContentQuery) => invoke<T.FileEntry[]>('skill_tree', { query }),
  writeSkillFile: (request: T.WriteFileRequest) => invoke<void>('write_skill_file', { request }),
  skillFile: (query: T.ContentQuery & { path: string }) => invoke<T.FileContent>('skill_file', { query }),
  searchSkills: (q: string) => invoke<T.SearchResults>('search_skills', { query: { q } }),
  lint: () => invoke<T.LintReport>('lint'),
  explain: (query: T.ExplainQuery) => invoke<T.Explanation>('explain', { query }),
  editTags: (request: T.EditTags) => invoke<T.ItemTags>('edit_tags', { request }),
  adoptUnmanaged: (target: T.ConflictTarget) => invoke<void>('adopt_unmanaged', { target }),
  fork: (name: string) => invoke<void>('fork', { name }),
  editors: (refresh = false) => invoke<T.EditorsView>('editors', { refresh }),
  openInEditor: (editorId: string, item: string) => invoke<void>('open_in_editor', { editorId, item }),
  status: () => invoke<T.StatusView>('status'),
  items: () => invoke<T.ItemView[]>('items'),
  draft: () => invoke<T.DraftEntry[]>('draft'),
  diff: (item: string) => invoke<T.DiffView>('diff', { item }),
  commitMessage: (items: string[]) => invoke<T.CommitMessage>('commit_message', { items }),
  commit: (request: T.CommitRequest) => invoke<T.CommitResponse>('commit', { request }),
  restore: (request: T.RestoreRequest) => invoke<T.RestoreResponse>('restore', { request }),
  pull: () => invoke<T.PullResult>('pull'),
  pullKeep: (request: T.PullKeepRequest) => invoke<T.PullKeepResult>('pull_keep', { request }),
  conflicts: () => invoke<T.ConflictView[]>('conflicts'),
  recovered: () => invoke<T.ConflictView[]>('recovered'),
  adopt: (target: T.ConflictTarget) => invoke<void>('adopt', { target }),
  overwrite: (target: T.ConflictTarget) => invoke<void>('overwrite', { target }),
  adoptDisplaced: (id: string) => invoke<string>('adopt_displaced', { id }),
  discardDisplaced: (id: string) => invoke<void>('discard_displaced', { id }),
  discardRecovered: (request: T.DiscardRecoveredRequest) => invoke<T.DiscardRecoveredResult>('discard_recovered', { request }),
  dismissKeepNotes: () => invoke<number>('dismiss_keep_notes'),
  harnesses: () => invoke<T.HarnessView[]>('harnesses'),
  setupHarnesses: () => invoke<T.HarnessChoice[]>('setup_harnesses'),
  setSetupHarness: (name: string, enabled: boolean) => invoke<T.HarnessChoice[]>('set_setup_harness', { name, enabled }),
  // First-run setup: the Daemon adds the config folders this app's environment points at that the user kept, each only
  // if it still derives it as it was reviewed.
  adoptHarnessCandidates: (kept: T.ReviewedCandidate[]) => invoke<T.AdoptedCandidate[]>('adopt_harness_candidates', { kept }),
  // The system folder chooser, opened by the app (the webview has no dialog permission); null if closed.
  pickFolder: (start?: string) => invoke<string | null>('pick_folder', { start: start || null }),
  // The config folders this app's environment points at, as the Daemon offers them.
  harnessCandidates: () => invoke<T.HarnessCandidate[]>('harness_candidates'),
  suggestInstance: (request: T.InstanceRequest) => invoke<T.InstanceSuggestion>('suggest_instance', { request }),
  notificationsEnabled: () => invoke<boolean>('notifications_enabled'),
  setNotifications: (enabled: boolean) => invoke<boolean>('set_notifications', { enabled }),
  harnessSettings: () => invoke<T.HarnessSettings>('harness_settings'),
  previewHarness: (request: T.HarnessChangeRequest) => invoke<T.HarnessPreview>('preview_harness', { request }),
  setHarnessAssignment: (harness: string, enabled: boolean) => invoke<T.AssignmentUpdate>('set_harness_assignment', { harness, enabled }),
  applyHarness: (request: T.HarnessChangeRequest) => invoke<T.HarnessApplied>('apply_harness', { request }),
  takeOutHarness: (request: T.HarnessChangeRequest) => invoke<T.HarnessTakenOut>('take_out_harness', { request }),
  // Opens the Daemon's own machine.toml; the app opens no other configuration file.
  openMachineConfig: (editorId: string) => invoke<void>('open_machine_config', { editorId }),
  openMachinesDocs: () => invoke<void>('open_machines_docs'),
  daemonService: () => invoke<T.ServiceInfo>('daemon_service'),
  // Opens an http(s) link in the system browser; the app refuses any other.
  openUrl: (url: string) => invoke<void>('open_url', { url }),
  restartDaemon: () => invoke<void>('restart_daemon'),
  updaterAvailable: () => invoke<boolean>('updater_available'),
  checkUpdate: () => invoke<T.AvailableUpdate | null>('check_update'),
  // Resolves only if the app didn't relaunch; progress arrives as `app-update-progress`.
  installUpdate: (version: string) => invoke<void>('install_update', { version }),
  startDaemon: () => invoke<T.DaemonStarted>('start_daemon'),
  imports: () => invoke<T.ImportsView>('imports'),
  resolveImport: (request: T.ResolveRequest) => invoke<T.ResolvedSource>('resolve_import', { request }),
  addImport: (request: T.AddImportRequest) => invoke<T.ImportUpdated>('add_import', { request }),
  forceUpdateImport: (name: string, expected?: string) => invoke<T.ImportUpdated>('force_update_import', { name, expected }),
  importChanges: (name: string, upstream: string) => invoke<T.ImportChanges>('import_changes', { name, upstream }),
  updateImport: (name: string, expected?: string) => invoke<T.ImportUpdated>('update_import', { name, expected }),
  assignment: async (): Promise<T.CachedAssignmentSnapshot> => {
    const { revision, ...assignment } = await invoke<T.AssignmentSnapshot>('assignment');
    return { assignment, revision };
  },
  setAssignment: (changes: T.AssignmentChanges) => invoke<T.AssignmentUpdate>('set_assignment', { changes }),
  peers: () => invoke<T.PeersView>('peers'),
  // `machine`: the identity of the linked Machine that has to answer there; without it, whoever does.
  probePeer: (destination: string, machine?: string) => invoke<T.PeerCheck>('probe_peer', { destination, machine }),
  trustHost: (request: T.TrustHostRequest) => invoke<T.PeerCheck>('trust_host', { request }),
  setUpKey: (request: T.SetUpKeyRequest) => invoke<T.KeySetup>('set_up_key', { request }),
  addPeer: (request: T.AddPeerRequest) => invoke<T.PeersView>('add_peer', { request }),
  setPeerDestinations: (id: string, destinations: string[]) => invoke<T.PeersView>('set_peer_destinations', { id, destinations }),
  tailnet: () => invoke<T.TailnetView>('tailnet'),
  answerPeer: (id: string, request: string, accept: boolean) => invoke<T.PeersView>('answer_peer', { id, request, accept }),
  removePeer: (id: string) => invoke<T.PeersView>('remove_peer', { id }),
  letPeerManage: (id: string, allow: boolean) => invoke<T.PeersView>('let_peer_manage', { id, allow }),
  setPeerAssignment: (id: string, changes: T.AssignmentChanges) => invoke<T.AssignmentUpdate>('set_peer_assignment', { id, changes }),
  itemHistory: (query: T.HistoryQuery) => invoke<T.ItemHistory>('item_history', { query }),
  deletedItems: () => invoke<T.DeletedItem[]>('deleted_items'),
  compareRevisions: (query: T.CompareQuery) => invoke<T.Comparison>('compare_revisions', { query }),
  previewRestoreRevision: (revision: T.RestoreRevision) => invoke<T.RestorePreview>('preview_restore_revision', { revision }),
  restoreRevision: (request: T.RestoreRevisionRequest) => invoke<T.RestoredRevision>('restore_revision', { request }),
  activity: (query: T.ActivityQuery) => invoke<T.ActivityPage>('activity', { query }),
  assignmentHistory: (query: T.AssignmentHistoryQuery) => invoke<T.AssignmentHistory>('assignment_history', { query }),
  assignmentChange: (revision: number) => invoke<T.AssignmentChangeDetails>('assignment_change', { revision }),
  compareAssignments: (request: T.CompareAssignmentsRequest) => invoke<T.AssignmentComparison>('compare_assignments', { request }),
  namedAssignments: () => invoke<T.NamedAssignment[]>('named_assignments'),
  saveNamedAssignment: (request: { name: string; from: T.AssignmentPoint }) => invoke<T.NamedAssignment[]>('save_named_assignment', { request }),
  renameNamedAssignment: (request: { name: string; to: string }) => invoke<T.NamedAssignment[]>('rename_named_assignment', { request }),
  deleteNamedAssignment: (request: { name: string }) => invoke<T.NamedAssignment[]>('delete_named_assignment', { request }),
  previewAssignmentRestore: (request: T.RestoreAssignmentRequest) => invoke<T.AssignmentRestorePreview>('preview_assignment_restore', { request }),
  restoreAssignment: (request: T.RestoreAssignmentRequest) => invoke<T.AssignmentUpdate>('restore_assignment', { request }),
  // The Daemon makes the file's text; the app saves and opens the file with the system's dialogs. null: closed.
  exportConfig: (request: T.ExportConfigRequest) => invoke<T.ExportedConfig>('export_config', { request }),
  saveConfigFile: (text: string) => invoke<string | null>('save_config_file', { text }),
  openConfigFile: () => invoke<T.ConfigFile | null>('open_config_file'),
  previewRestoreConfig: (request: T.RestoreConfigRequest) => invoke<T.RestoreConfigPreview>('preview_restore_config', { request }),
  restoreConfig: (request: T.RestoreConfigRequest) => invoke<T.RestoredConfig>('restore_config', { request }),
  recovery: (query: T.RecoveryQuery) => invoke<T.RecoveryGroups>('recovery', { query }),
  previewRecoveryRestore: (select: T.RecoverySelection) => invoke<T.RestorePlan>('preview_recovery_restore', { select }),
  restoreRecovered: (request: T.RestoreRecovered) => invoke<T.Restored[]>('restore_recovered', { request }),
  previewRecoveryDiscard: (select: T.RecoverySelection) => invoke<T.DiscardPlan>('preview_recovery_discard', { select }),
  discardReviewed: (request: T.DiscardReviewed) => invoke<T.Discarded[]>('discard_reviewed', { request }),
  exportRecovered: (request: T.ExportRecovered) => invoke<T.RecoveryExport>('export_recovered', { request }),
  connectionInfo: () => invoke<string>('connection_info'),
};

// The Daemon's HTTP status, when the command reached it.
export function errorStatus(error: unknown): number | undefined {
  if (typeof error === 'object' && error && 'status' in error && typeof error.status === 'number') return error.status;
  return undefined;
}

export function errorMessage(error: unknown): string {
  if (typeof error === 'object' && error && 'message' in error) return String(error.message);
  return String(error);
}
