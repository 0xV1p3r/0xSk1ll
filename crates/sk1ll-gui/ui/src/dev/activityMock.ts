import type * as T from '../types';

type Entry = Omit<T.ActivityEntry, 'id' | 'at'>;
const laptop = { id: 'peer-laptop', name: 'laptop' };
const item = (ref: T.ItemRef): T.ActivityItem => ({ item: ref, id: `id-${ref.slice(ref.indexOf(':') + 1)}` });
// Minutes ago, and what happened. `skill:old-notes` is in no Library any more.
const local: [number, Entry][] = [
  [6, { action: 'assignment_changed', items: [item('skill:deploy')], harnesses: ['claude'], revision: 42 }],
  [55, { action: 'backup_failed', failure: 'unreachable' }],
  [90, { action: 'backup_succeeded', count: 2, commit: '8e2b1f06c3d95a478e2b1f06c3d95a478e2b1f06' }],
  [92, { action: 'commit_created', items: [item('skill:code-review'), item('rule:style'), { item: 'manifest' }], commit: '8e2b1f06c3d95a478e2b1f06c3d95a478e2b1f06' }],
  [1500, { action: 'import_updated', items: [item('skill:pdf')] }],
  [1510, { action: 'recovery_kept', items: [item('skill:deploy')], count: 1 }],
  [1600, { action: 'harness_renamed', harnesses: ['claude-work', 'claude'] }],
  [3000, { action: 'commit_created', items: [{ item: 'skill:old-notes', id: 'id-old-notes' }], commit: '51aa90cd3f7751aa90cd3f7751aa90cd3f7751aa' }],
  [3020, { action: 'harness_enabled', harnesses: ['codex'] }],
];
const linked: [number, Entry][] = [
  [20, { action: 'commits_received', machine: laptop, count: 3, commit: '1b2c3d4e5f601b2c3d4e5f601b2c3d4e5f601b2c',
    items: ['skill:deploy', 'skill:code-review', 'rule:security', 'rule:style', 'skill:pdf', 'skill:release-notes', 'skill:old-notes'].map(item) }],
  [1700, { action: 'assignment_changed', machine: laptop, items: [item('rule:security')], harnesses: ['codex'], revision: 41 }],
  [4400, { action: 'link_added', machine: laptop }],
];

export function activityMock({ empty, alone, machine, now }: { empty: boolean; alone: boolean; machine: T.MachineName; now: number }) {
  const recorded = empty ? [] : [...local, ...alone ? [] : linked].sort(([a], [b]) => a - b);
  // Enough older entries for a second page.
  const older = empty ? [] : Array.from({ length: 60 }, (_, i): [number, Entry] => [6000 + i * 700, { action: 'commit_created', items: [item('rule:style')], commit: `${i}`.padStart(40, '0') }]);
  const all = [...recorded, ...older];
  const log = all.map(([minutes, entry], i): T.ActivityEntry => ({ id: all.length - i, at: now - minutes * 60, ...entry }));
  return (query: T.ActivityQuery): T.ActivityPage => {
    const actions = query.action?.split(',');
    const found = log.filter(entry => (!query.machine || (entry.machine ?? machine).id === query.machine)
      && (!query.item || entry.items?.some(({ item, id }) => [item, id, item.slice(item.indexOf(':') + 1)].includes(query.item)))
      && (!actions || actions.includes(entry.action)) && (query.from === undefined || entry.at >= query.from)
      && (query.to === undefined || entry.at < query.to) && (query.before === undefined || entry.id < query.before));
    const entries = found.slice(0, query.limit ?? 50);
    return { entries, next: found.length > entries.length ? entries.at(-1)!.id : undefined, machine,
      machines: log.some(entry => entry.machine) ? [laptop] : [], actions: [...new Set(log.map(entry => entry.action))] };
  };
}
