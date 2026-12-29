// The mock Daemon's recovered content by operation (`/recovery`), over the entries the rest of the mock has.
import type * as T from '../types';

// Which operation set an entry aside; an entry without one is a group of its own.
export type Operation = { id: string; reason: T.RecoveryReason; at: number };
export interface RecoveryMock {
  recovered: T.ConflictView[]; draft: T.DraftEntry[]; operations: Record<string, Operation>; sizes: Record<string, T.StorageUsage>;
}
type Reply<V> = V | { reject: { status: number; message: string } };
const now = Math.floor(Date.now() / 1000);
const noUsage = (): T.StorageUsage => ({ bytes: 0, shared: 0, unknown: 0 });
const itemOf = (entry: T.ConflictView) => entry.item ?? entry.items[0] ?? `skill:${entry.name}`;
const refuse = (message: string, status = 400) => ({ reject: { status, message } });
const stateOf = (entry: T.ConflictView) => entry.state ?? 'unchanged';

/** Several operations' entries, for `?mock=recovery`. */
export function recoveryScenario(state: RecoveryMock) {
  const add = (id: string, name: string, operation: Operation | undefined, more: Partial<T.ConflictView> = {}, bytes = 8192) => {
    const at = operation?.at ?? now - 86400 * 40;
    state.recovered.push({ kind: 'displaced', id, harness: 'claude', name, item: `skill:${name}`, items: [`skill:${name}`], dest: `/home/dev/.claude/skills/${name}`,
      path: `/home/dev/.claude/skills/.sk1ll-tmp/displaced/${id}/content`, displaced_at: at, reason: null, adoptable: true, source: 'harness', state: 'unchanged', ...more });
    if (operation) state.operations[id] = operation;
    state.sizes[id] = { bytes, shared: 0, unknown: 0 };
  };
  const forced: Operation = { id: 'op-forced', reason: 'forced_sync', at: now - 60 * 20 };
  const restored: Operation = { id: 'op-restore', reason: 'restore', at: now - 86400 * 2 };
  const mine = { changed: true, overwritten: true, state: 'overwritten' } as const;
  add('r-1', 'code-review', forced, mine, 24576);
  add('r-2', 'deploy', forced, { ...mine, harness: 'codex', dest: '/home/dev/.codex/skills/deploy' }, 1_310_720);
  const pulled = { source: 'pull', harness: 'pull' } as const;
  add('r-3', 'SKILL.md', restored, { ...mine, ...pulled, item: 'skill:release-notes', items: ['skill:release-notes'], dest: '/home/dev/skills/personal/release-notes/SKILL.md' });
  add('r-4', 'style.md', restored, { ...pulled, item: 'rule:style', items: ['rule:style'], changed: true, state: 'changed', dest: '/home/dev/skills/instructions/style.md' });
  add('r-5', 'code-review', undefined, { changed: true, state: 'changed' }, 12288);
}

/** Answers the recovery commands; `undefined` for any other. */
export function recoveryAnswer(cmd: string, args: Record<string, unknown>, state: RecoveryMock): Reply<unknown> | undefined {
  const { recovered, draft, operations, sizes } = state;
  const operation = (entry: T.ConflictView): Operation => operations[entry.id!] ?? { id: entry.id!, reason: 'unknown', at: entry.displaced_at ?? 0 };
  const total = (entries: T.ConflictView[]) => entries.reduce((sum, entry) => {
    const usage = sizes[entry.id!] ?? { bytes: 4096, shared: 0, unknown: 0 };
    return { bytes: sum.bytes + usage.bytes, shared: sum.shared + usage.shared, unknown: sum.unknown + usage.unknown };
  }, noUsage());
  const selected = ({ ids = [], groups = [], all }: T.RecoverySelection) =>
    recovered.filter(entry => all || ids.includes(entry.id!) || groups.includes(operation(entry).id));
  const fingerprint = (entry: T.ConflictView) => JSON.stringify([entry.id, stateOf(entry)]);
  const plan = (select: T.RecoverySelection): T.RestorePlan => {
    const chosen = selected(select);
    const entries = chosen.map((entry): T.RestoreStep => {
      const item = itemOf(entry);
      const step = { id: entry.id!, item, harness: entry.harness };
      if (!entry.adoptable) return { ...step, refused: 'no item with that Item ID' };
      const target = entry.source === 'pull' ? entry.dest : `/home/dev/skills/personal/${item.split(':')[1]}`;
      if (draft.some(d => d.item === item)) return { ...step, target, holds: 'draft', refused: `${item} has Draft changes, which this would replace. Commit or restore them before adopting \`${entry.id}\`` };
      const same = chosen.filter(other => other !== entry && other.adoptable && itemOf(other) === item).map(other => other.id!);
      return { ...step, target, holds: 'committed', changed_since: stateOf(entry) === 'unchanged', ...same.length ? { same_place: same } : {} };
    });
    return { entries, fingerprint: JSON.stringify([chosen.map(fingerprint), entries]) };
  };
  const drop = (id: string) => { const at = recovered.findIndex(entry => entry.id === id); if (at >= 0) recovered.splice(at, 1); };
  switch (cmd) {
    case 'recovery': {
      const query = args.query as T.RecoveryQuery;
      const groups = new Map<string, T.RecoveryGroup>();
      for (const entry of recovered) {
        const { id, reason, at } = operation(entry);
        if (query.since && at < query.since || query.until && at > query.until || query.reason && query.reason !== reason) continue;
        const group = groups.get(id) ?? { id, reason, at, harnesses: [], items: [], entries: [], hidden: 0 };
        groups.set(id, group);
        if (query.item && query.item !== itemOf(entry) || query.needs_user && stateOf(entry) !== 'changed') { group.hidden++; continue; }
        group.entries.push({ ...entry, usage: total([entry]) });
        if (!group.harnesses.includes(entry.harness)) group.harnesses.push(entry.harness);
        if (!group.items.includes(itemOf(entry))) group.items.push(itemOf(entry));
        group.usage = total(group.entries);
      }
      const listed = [...groups.values()].filter(group => group.entries.length).sort((a, b) => b.at - a.at);
      return { groups: listed, total: recovered.length, unreadable: 0, usage: total(listed.flatMap(group => group.entries)), total_usage: total(recovered) } satisfies T.RecoveryGroups;
    }
    case 'preview_recovery_restore': return plan(args.select as T.RecoverySelection);
    case 'restore_recovered': {
      const { ids, fingerprint: reviewed } = args.request as T.RestoreRecovered;
      const current = plan({ ids });
      if (current.fingerprint !== reviewed) return refuse('the recovered copies, or where they go, changed since the preview; preview again', 409);
      return current.entries.map((step): T.Restored => {
        const error = step.refused ?? (step.same_place ? `it goes to the same place as ${step.same_place.join(', ')}; restore only one of them` : undefined);
        if (error) return { id: step.id, item: step.item, error, kept: true };
        drop(step.id);
        if (!draft.some(d => d.item === step.item)) draft.push({ item: step.item, change: 'modified', paths: [`personal/${step.item}/SKILL.md`], fingerprint: 'restored' });
        return { id: step.id, item: step.item, target: step.target };
      });
    }
    case 'preview_recovery_discard': {
      const chosen = selected(args.select as T.RecoverySelection);
      const entries = chosen.map((entry): T.DiscardStep => ({ id: entry.id!, item: itemOf(entry), harness: entry.harness, state: stateOf(entry), only_copy: stateOf(entry) !== 'unchanged', usage: total([entry]), fingerprint: fingerprint(entry) }));
      return { entries, usage: total(chosen), only_copies: entries.filter(entry => entry.only_copy).length } satisfies T.DiscardPlan;
    }
    case 'discard_reviewed': {
      const request = args.request as T.DiscardReviewed;
      return request.entries.map(({ id, fingerprint: reviewed }): T.Discarded => {
        const entry = recovered.find(entry => entry.id === id);
        if (entry && fingerprint(entry) !== reviewed) return { id, error: 'it was written to since it was listed, so it is kept' };
        if (entry && stateOf(entry) !== 'unchanged' && !request.only_copies) return { id, error: "it may hold a change that exists nowhere else, which wasn't confirmed" };
        drop(id);
        return { id };
      });
    }
    case 'export_recovered': {
      const { select, dest } = args.request as T.ExportRecovered;
      const chosen = selected(select);
      return { dest, entries: chosen.map((entry): T.ExportedEntry => ({ id: entry.id!, item: itemOf(entry), kind: 'skill', harness: entry.harness, reason: operation(entry).reason,
        displaced_at: entry.displaced_at ?? 0, state: stateOf(entry), original_path: entry.dest, path: `${entry.id}/${entry.name}` })) } satisfies T.RecoveryExport;
    }
    default: return undefined;
  }
}
