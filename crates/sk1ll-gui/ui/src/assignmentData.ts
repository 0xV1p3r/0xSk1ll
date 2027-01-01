import { useCallback } from 'react';
import { api } from './api';
import type { Shown } from './assignments';
import { memberships } from './collections';
import { useResource } from './hooks';
import { membersOf, type Member } from './machines';
import { mergeAssignments, own, type Membership } from './model';
import type { CachedAssignmentSnapshot, CollectionsView, ItemView, StatusView } from './types';

// `held`: each Machine's collections, by its key: this one's own, and what a linked one last reported.
type Data = { members: Member[]; items: ItemView[]; assignments: Record<string, Shown>; collections: CollectionsView; held: Record<string, Membership[]> };
// Every item of this Machine, by Item ID where it has one, then those only linked Machines have.
function inventory(localItems: ItemView[], members: Member[]): ItemView[] {
  const byId = new Map<string, ItemView>();
  for (const item of localItems) {
    if (item.id == null) continue;
    const previous = byId.get(item.id);
    if (!previous || item.draft !== 'deleted') byId.set(item.id, { ...item, in_baseline: item.in_baseline || !!previous?.in_baseline });
    else if (item.in_baseline) byId.set(item.id, { ...previous, in_baseline: true });
  }
  for (const { local, report } of members) if (!local) for (const { item, id } of report?.items ?? [])
    if (!byId.has(id)) byId.set(id, { item, id, in_baseline: false, draft: null, unpushed: false, description: null });
  return [...byId.values(), ...localItems.filter(item => item.id == null)];
}
const mergeData = (previous: Data | undefined, next: Data): Data => ({ ...next, assignments: mergeAssignments(previous?.assignments ?? {}, next.assignments) });
/** This Machine's own Assignment and collections, and what each linked one last said about its. All of it comes from the Daemon here, so it shows whoever is away. */
export function useAssignments(revision: number, latestStatus: { current: StatusView }) {
  const load = useCallback(async (): Promise<Data> => {
    const [peers, items, own, collections] = await Promise.all([api.peers(), api.items(), api.assignment(), api.collections()]);
    const members = membersOf(latestStatus.current, peers).filter(member => member.local || member.assignment);
    return { members, items: inventory(items, members), collections,
      held: Object.fromEntries(members.map(({ key, local, report }) => [key, memberships(local ? collections.collections : report?.collections)])),
      assignments: Object.fromEntries(members.map(({ key, name, assignment }) => {
        if (!assignment) return [key, { ...own, name }];
        const { revision, ...rest } = assignment;
        return [key, { assignment: rest, revision, name }];
      })) };
  }, [latestStatus]);
  const { data, setData, error, loading, refresh } = useResource(load, revision, mergeData);
  const accept = useCallback((machine: string, snapshot: CachedAssignmentSnapshot) => setData(previous => {
    const shown = previous && own(previous.assignments, machine);
    return shown ? { ...previous, assignments: { ...previous.assignments, [machine]: { ...shown, ...snapshot } } } : previous;
  }), [setData]);
  return { data, error, loading, refresh, accept };
}
/** The Harnesses a Machine syncs into. Assignments keep settings for disabled or removed ones too. */
export const activeHarnesses = ({ local, report }: Member, status: StatusView) =>
  ((local ? status.report : report)?.harnesses ?? []).map(harness => harness.name).sort();
