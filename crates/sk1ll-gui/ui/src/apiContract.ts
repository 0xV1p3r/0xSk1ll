// The contract between the Rust API types and `types.ts`, checked by `pnpm tsc --noEmit`; nothing imports it.
// The golden files are written by crates/sk1ll-gui/src-tauri/tests/api_contract.rs, which fails when the Rust
// types serialize differently; the Assignment bodies linked Machines exchange too come from
// crates/sk1ll-proto/tests/wire.json, which crates/sk1ll-proto/tests/wire.rs checks the same way. Here each sample must fit its `types.ts` type, so tsc fails when this side drifts:
// a field missing, renamed or of another type, a field types.ts doesn't know, or an enum variant added or removed.
import activity from '../../contract/activity.json';
import app from '../../contract/app.json';
import assignmentHistory from '../../contract/assignment_history.json';
import collections from '../../contract/collections.json';
import content from '../../contract/content.json';
import draft from '../../contract/draft.json';
import harness from '../../contract/harness.json';
import history from '../../contract/history.json';
import imports from '../../contract/imports.json';
import library from '../../contract/library.json';
import machines from '../../contract/machines.json';
import portable from '../../contract/portable.json';
import recovery from '../../contract/recovery.json';
import relations from '../../contract/relations.json';
import status from '../../contract/status.json';
import wire from '../../../sk1ll-proto/tests/wire.json';
import type * as T from './types';

// A JSON import types every string as `string`, so samples are compared with literal unions widened. The variant
// sets are compared exactly instead: the golden files key each enum's samples by variant name.
type Widen<V> = V extends string ? string : V extends number ? number : V extends boolean ? boolean
  : V extends readonly (infer E)[] ? Widen<E>[] : V extends object ? { [K in keyof V]: Widen<V[K]> } : V;
type Keys<V> = V extends unknown ? keyof V : never;
type At<V, K> = V extends unknown ? K extends keyof V ? V[K] : never : never;
type Element<V> = V extends readonly (infer E)[] ? E : never;
// The fields of `J` (a sample) that `V` doesn't declare, at any depth.
type Unknown<J, V> = J extends readonly (infer E)[] ? Unknown<E, Element<NonNullable<V>>>
  : J extends object ? { [K in keyof J]-?: K extends Keys<NonNullable<V>> ? Unknown<J[K], At<NonNullable<V>, K>> : K }[keyof J]
  : never;
type Known<J, V> = [Unknown<J, V>] extends [never] ? unknown : { unknownFields: Unknown<J, V> };
type Differ<A, B> = Exclude<A, B> | Exclude<B, A>;
type Same<J, U> = [Differ<keyof J, U>] extends [never] ? unknown : { variantsDiffer: Differ<keyof J, U> };
// The member of `V` whose `tag` is `K`, or `V` itself when the tag is an ordinary field.
type Member<V, Tag extends PropertyKey, K> = [Extract<V, Record<Tag, K>>] extends [never] ? V : Extract<V, Record<Tag, K>>;
type KnownEach<J, V, Tag extends PropertyKey> = [{ [K in keyof J]: Unknown<J[K], Member<V, Tag, K>> }[keyof J]] extends [never] ? unknown
  : { unknownFields: { [K in keyof J]: Unknown<J[K], Member<V, Tag, K>> }[keyof J] };

// `json` is a `V`.
const value = <V>() => <J extends Widen<V>>(json: J & Known<J, V>) => json;
// An enum written as `{ variant: variant }`: exactly the variants of `U`.
const names = <U extends string>() => <J extends { [K in U]: string }>(json: J & Same<J, U>) => json;
// Samples keyed by their `tag`: one for each value `V[tag]` can take, each a `V` (its member of `V`, for a union).
const tagged = <V, Tag extends keyof V & string>() =>
  <J extends { [K in V[Tag] & string]: Widen<Member<V, Tag, K>> }>(json: J & Same<J, V[Tag]> & KnownEach<J, V, Tag>) => json;

export const contract = [
  value<{ linked: T.StatusView; alone: T.StatusView }>()(status.status_view),
  names<T.MachineStatus>()(status.machine_status),
  tagged<T.BackupView, 'state'>()(status.backup_view),
  tagged<T.BackupChange, 'do'>()(status.backup_change),
  tagged<T.DaemonEvent, 'type'>()(status.event),
  value<T.DaemonConnection[]>()(status.daemon_connection),
  value<T.CommandError[]>()(status.command_error),

  value<T.PeersView>()(machines.peers_view),
  tagged<T.PeerView, 'link'>()(machines.link_state),
  tagged<T.PeerView, 'sync'>()(machines.peer_sync),
  value<T.PeerCheck>()(machines.peer_check),
  tagged<T.PeerProblem, 'step'>()(machines.check_step),
  value<T.TrustHostRequest>()(machines.trust_host_request),
  value<T.KeySetup>()(machines.key_setup),
  value<T.SetUpKeyRequest>()(machines.set_up_key_request),
  value<T.AddPeerRequest>()(machines.add_peer_request),
  tagged<T.TailnetView, 'state'>()(machines.tailnet_view),
  value<T.AssignmentSnapshot>()(machines.assignment_snapshot),
  tagged<T.ToggleChange, 'kind'>()(machines.toggle_kind),
  value<T.AssignmentChanges>()(wire.assignment_changes),
  value<T.AssignmentUpdate>()(wire.assignment_update),

  value<T.MergePreview>()(draft.merge_preview),
  tagged<T.Settlement, 'take'>()(draft.settlement),
  value<T.ResolveDivergenceRequest>()(draft.resolve_divergence_request),
  value<T.ItemView[]>()(draft.item_view),
  tagged<T.DraftEntry, 'change'>()(draft.draft_entry),
  value<T.DiffView[]>()(draft.diff_view),
  value<T.CommitMessage>()(draft.commit_message),
  value<T.CommitRequest>()(draft.commit_request),
  value<T.CommitResponse>()(draft.commit_response),
  value<T.RestoreRequest>()(draft.restore_request),
  value<T.RestoreResponse>()(draft.restore_response),
  tagged<T.PullResult, 'state'>()(draft.pull_result),
  value<T.PullKeepRequest>()(draft.pull_keep_request),
  value<T.PullKeepResult>()(draft.pull_keep_result),
  value<T.PushResult>()(draft.push_result),

  value<{ harness: T.ConflictView; displaced: T.ConflictView; kept: T.ConflictView; pulled: T.ConflictView }>()(harness.conflict_view),
  value<T.ConflictTarget>()(harness.conflict_target),
  value<T.ConflictDiffRequest[]>()(harness.conflict_diff_request),
  value<T.DiscardRecoveredRequest>()(harness.discard_recovered_request),
  value<T.DiscardRecoveredResult>()(harness.discard_recovered_result),
  value<T.HarnessView>()(harness.harness_view),
  tagged<T.HarnessView['harness'], 'instructions_format'>()(harness.instructions_format),
  tagged<T.HarnessView['harness'], 'mode'>()(harness.link_mode),
  value<T.HarnessSettings>()(harness.harness_settings),
  value<T.HarnessCandidate[]>()(harness.harness_candidate),
  value<{ vars: Record<string, string> }>()(harness.harness_candidates_request),
  value<{ vars: Record<string, string>; adopt: T.CandidateSelection }>()(harness.adopt_candidates_request.kept),
  value<{ vars: Record<string, string>; adopt: T.CandidateSelection }>()(harness.adopt_candidates_request.all_eligible),
  tagged<T.AdoptedCandidate, 'outcome'>()(harness.adopted_candidate),
  value<T.InstanceRequest>()(harness.instance_request),
  value<T.InstanceSuggestion>()(harness.instance_suggestion),
  tagged<T.HarnessChange, 'op'>()(harness.harness_change),
  value<T.HarnessChangeRequest>()(harness.harness_change_request),
  tagged<T.PlacementView, 'kind'>()(harness.placement_kind),
  tagged<T.PlacementView, 'item'>()(harness.placement_item),
  value<T.HarnessPreview>()(harness.harness_preview),
  value<T.HarnessApplied>()(harness.harness_applied),
  value<T.HarnessTakenOut>()(harness.harness_taken_out),
  value<T.SyncResult[]>()(harness.sync_result),
  tagged<T.InstructionPreview, 'format'>()(harness.instruction_preview),

  tagged<T.ContentEntry, 'type'>()(content.content_type),
  value<T.ContentQuery>()(content.content_query),
  value<T.ContentQuery & { path: string }>()(content.file_query),
  tagged<T.FileEntry, 'kind'>()(content.file_kind),
  value<T.FileContent[]>()(content.file_content),
  value<T.WriteFileRequest>()(content.write_file_request),
  value<T.CreateItemRequest>()(content.create_item_request),
  value<T.DeleteItemRequest>()(content.delete_item_request),
  value<T.RenameItemRequest>()(content.rename_item_request),
  value<T.RenameItemResponse>()(content.rename_item_response),
  value<T.EditTags>()(content.edit_tags),
  value<T.ItemTags>()(content.item_tags),
  value<T.SearchResults>()(content.search_results),
  value<T.LintReport>()(content.lint_report),
  names<T.Severity>()(content.severity),
  value<T.ExplainQuery>()(content.explain_query),
  value<T.Explanation>()(content.explanation),
  names<T.SettingSource>()(content.setting_source),
  names<T.PlacementState>()(content.placement_state),

  value<T.ImportsView>()(imports.imports_view),
  names<T.ImportState>()(imports.import_state),
  value<T.RemoveImportRequest>()(imports.remove_import_request),
  value<T.ImportUpdated>()(imports.import_updated),
  value<T.ResolveRequest>()(imports.resolve_request),
  value<T.ResolvedSource>()(imports.resolved_source),
  names<NonNullable<T.SkillCandidate['warnings']>[number]['kinds'][number]>()(imports.warning_kind),
  value<T.AddImportRequest>()(imports.add_import_request),
  value<T.ImportChanges>()(imports.import_changes),

  value<T.EditorsView>()(app.editors_view),
  tagged<T.Editor, 'kind'>()(app.editor_kind),
  value<T.ServiceInfo>()(app.service_info),
  names<T.ServiceManager>()(app.service_manager),
  names<T.DaemonStarted>()(app.daemon_started),
  value<T.AvailableUpdate[]>()(app.available_update),
  tagged<T.UpdateProgress, 'stage'>()(app.update_progress),

  value<T.ItemHistory[]>()(history.item_history),
  names<T.RevisionChange>()(history.revision_change),
  names<T.Revision['matched_by']>()(history.matched_by),
  names<T.CommitMachine['source']>()(history.machine_source),
  value<T.HistoryQuery>()(history.history_query),
  value<T.DeletedItem[]>()(history.deleted_item),
  value<T.CompareQuery>()(history.compare_query),
  value<T.Comparison>()(history.comparison),
  value<T.RestoreRevision>()(history.restore_revision),
  names<T.BlockerKind>()(history.blocker_kind),
  value<T.RestorePreview>()(history.restore_preview),
  value<T.RestoreRevisionRequest>()(history.restore_revision_request),
  value<T.RestoredRevision>()(history.restored_revision),
  names<T.ActivityAction>()(activity.activity_action),
  names<T.ActivityFailure>()(activity.activity_failure),
  value<T.ActivityQuery>()(activity.activity_query),
  value<T.ActivityPage>()(activity.activity_page),
  tagged<T.AssignmentOrigin, 'by'>()(assignmentHistory.origin),
  names<T.AssignmentOriginKind>()(assignmentHistory.origin_kind),
  value<T.AssignmentHistoryQuery>()(assignmentHistory.query),
  value<T.AssignmentHistory>()(assignmentHistory.history),
  value<T.AssignmentChangeDetails>()(assignmentHistory.details),
  tagged<T.AssignmentPoint, 'at'>()(assignmentHistory.point),
  value<T.NamedAssignment[]>()(assignmentHistory.snapshots),
  tagged<T.RestoreTarget, 'what'>()(assignmentHistory.target),
  value<T.RestoreAssignmentRequest>()(assignmentHistory.restore),
  value<T.AssignmentRestorePreview>()(assignmentHistory.preview),
  value<T.AppPreferences[]>()(portable.app_preferences),
  names<T.ThemePreference>()(portable.theme),
  value<T.ExportConfigRequest[]>()(portable.export_request),
  value<T.ExportedConfig>()(portable.exported),
  value<T.ConfigFile>()(portable.config_file),
  value<T.RestoreConfigRequest[]>()(portable.restore_request),
  tagged<T.HarnessRestore, 'effect'>()(portable.harness_effect),
  value<T.RestoreConfigPreview>()(portable.preview),
  value<T.RestoredConfig[]>()(portable.restored),
  names<T.RecoveryReason>()(recovery.reason),
  value<T.RecoveryQuery>()(recovery.recovery_query),
  value<T.RecoveryGroups>()(recovery.recovery_groups),
  value<T.RecoverySelection>()(recovery.recovery_selection),
  names<T.RestoreDestination>()(recovery.destination),
  value<T.RestorePlan>()(recovery.restore_plan),
  value<T.RestoreRecovered>()(recovery.restore_recovered),
  value<T.Restored[]>()(recovery.restored),
  value<T.DiscardPlan>()(recovery.discard_plan),
  value<T.DiscardReviewed>()(recovery.discard_reviewed),
  value<T.Discarded[]>()(recovery.discarded),
  value<T.ExportRecovered>()(recovery.export_recovered),
  value<T.RecoveryExport>()(recovery.recovery_export),
  value<T.CollectionsView>()(collections.collections_view),
  value<T.CreateCollection>()(collections.create_collection),
  value<T.EditCollection>()(collections.edit_collection),
  value<T.EditTagsOfMany>()(collections.edit_tags_of_many),
  value<T.LibraryView>()(library.view),
  value<T.LibraryMarks>()(library.marks),
  tagged<T.ItemChanged, 'source'>()(library.changed_source),
  names<T.LibraryPlacement>()(library.placement),
  value<T.EditLibrary[]>()(library.edit),
  value<T.SaveSearch>()(library.save_search),
  names<T.RelationKind>()(relations.relation_kind),
  names<T.LinkKind>()(relations.link_kind),
  names<T.UnmetWhy>()(relations.unmet_why),
  value<T.ItemRelations>()(relations.item_relations),
  value<T.RelationsView>()(relations.relations_view),
  value<T.EditRelations>()(relations.edit_relations),
  tagged<T.PlannedChange, 'do'>()(relations.planned_change),
  value<T.Impact>()(relations.impact),
  value<T.RelatedImportsRequest>()(relations.related_imports_request),
  value<T.RelatedImports>()(relations.related_imports),
];
