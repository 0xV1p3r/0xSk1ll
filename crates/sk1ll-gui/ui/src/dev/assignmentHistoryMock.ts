// The mock Daemon's history of this Machine's Assignment, and what the engine's compare, undo and restore make of it.
import type * as T from '../types';
import { cellState, harnessOf, own, type Membership } from '../model';

type Past = { revision: number; assignment: T.Assignment };
type Change = { revision: number; previous: Past | null; at: number; origin: T.AssignmentOrigin | null; after: T.Assignment };
const refuse = (status: number, message: string) => ({ status, message });
const without = ({ harnesses, new_harnesses_default }: T.AssignmentSnapshot): T.Assignment => structuredClone({ harnesses, new_harnesses_default });
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** `current` is the Assignment the mock's other commands change; `changed` tells it that a restore did. */
export function assignmentHistoryMock({ current, items, collections, active, now, changed, seeded }: {
  current: T.AssignmentSnapshot; items: T.ItemView[]; collections: () => Membership[]; active: () => string[]; now: number; changed: () => void; seeded: boolean;
}) {
  const changes: Change[] = [];
  let snapshots: (T.NamedAssignment & { assignment: T.Assignment })[] = [];
  if (seeded) {
    // Backwards from the Assignment as it is.
    const steps: { origin: T.AssignmentOrigin; ago: number; before: (assignment: T.Assignment) => void }[] = [
      { origin: { by: 'local' }, ago: 60 * 12, before: a => {
        delete a.harnesses.claude.skills['id-deploy'];
        delete a.harnesses.claude.collections?.['id-col-release'];
      } },
      { origin: { by: 'peer', machine: { id: 'peer-laptop', name: 'laptop' } }, ago: 3600 * 3, before: a => { delete a.harnesses.codex.collections; delete a.harnesses.codex.rules['id-security']; a.harnesses.codex.skills['id-code-review'] = false; } },
      { origin: { by: 'hand_edit' }, ago: 3600 * 26, before: a => { a.harnesses.claude.new_rules_default = true; delete a.harnesses.claude.skills['id-old-skill']; } },
    ];
    let after: Past = { revision: current.revision, assignment: without(current) };
    for (const { origin, ago, before } of steps) {
      const previous: Past = { revision: after.revision - 1, assignment: structuredClone(after.assignment) };
      before(previous.assignment);
      changes.unshift({ revision: after.revision, previous, at: now - ago, origin, after: after.assignment });
      after = previous;
    }
    changes.unshift({ revision: after.revision, previous: null, at: now - 86400 * 9, origin: null, after: after.assignment });
    snapshots = [{ name: 'Before the review rules', at: now - 86400 * 2, revision: after.revision, assignment: after.assignment }];
  } else changes.push({ revision: current.revision, previous: null, at: now - 600, origin: null, after: without(current) });

  // Takes up what another command made of the Assignment.
  let restoring: T.AssignmentOrigin | undefined;
  const record = () => {
    const last = changes.at(-1)!;
    if (current.revision !== last.revision)
      changes.push({ revision: current.revision, previous: { revision: last.revision, assignment: last.after }, at: Math.floor(Date.now() / 1000), origin: restoring ?? { by: 'local' }, after: without(current) });
  };
  const named = (id: string): T.AssignedItem => ({ id, item: items.find(item => item.id === id)?.item ?? null });
  const compare = (before: Past, after: Past, everything = true): T.AssignmentComparison => {
    const [b, a] = [before.assignment, after.assignment];
    const differs = (x: boolean, y: boolean) => x === y ? null : { before: x, after: y };
    const held = everything ? collections() : [], on = (assignment: T.Assignment, harness: string, kind: string, id: string) => cellState(assignment, harness, `${kind}:`, id, held).enabled;
    const names = [...new Set([...Object.keys(b.harnesses), ...Object.keys(a.harnesses), ...everything ? active() : []])].sort();
    const harnesses = names.map((harness): T.HarnessComparison => {
      const [x, y] = [harnessOf(b, harness), harnessOf(a, harness)];
      const toggles = (['skill', 'rule'] as const).flatMap(kind => {
        const map = kind === 'skill' ? 'skills' : 'rules';
        const known = everything ? items.filter(item => item.id != null && item.item.startsWith(`${kind}:`)).map(item => item.id!) : [];
        return [...new Set([...Object.keys(x[map]), ...Object.keys(y[map]), ...known])].map((id): T.ItemToggleChange => {
          const [before, after] = [own(x[map], id) ?? null, own(y[map], id) ?? null];
          return { ...named(id), kind, before, after, on_before: on(b, harness, kind, id), on_after: on(a, harness, kind, id) };
        });
      });
      return { harness, here: active().includes(harness), own_before: !!own(b.harnesses, harness), own_after: !!own(a.harnesses, harness),
        new_skills_default: differs(x.new_skills_default, y.new_skills_default), new_rules_default: differs(x.new_rules_default, y.new_rules_default),
        collections: [...new Set([...Object.keys(x.collections ?? {}), ...Object.keys(y.collections ?? {})])]
          .map(id => ({ id, name: collections().find(c => c.id === id)?.name ?? null, before: own(x.collections ?? {}, id) ?? null, after: own(y.collections ?? {}, id) ?? null })).filter(c => c.before !== c.after),
        items: toggles.filter(toggle => toggle.before !== toggle.after || toggle.on_before !== toggle.on_after) };
    });
    return { from: before.revision, to: after.revision, renamed: [], new_harnesses_default: differs(b.new_harnesses_default, a.new_harnesses_default),
      harnesses: harnesses.filter(h => h.own_before !== h.own_after || h.new_skills_default || h.new_rules_default || h.collections.length || h.items.length) };
  };
  const view = (change: Change): T.AssignmentChange => {
    const comparison = change.previous && compare(change.previous, { revision: change.revision, assignment: change.after }, false);
    const toggles = comparison?.harnesses.flatMap(h => h.items.filter(item => item.before !== item.after)) ?? [];
    return { revision: change.revision, previous: change.previous?.revision ?? null, at: change.at, origin: change.origin, renamed: null, complete: true,
      harnesses: comparison?.harnesses.map(h => h.harness) ?? [], items: [...new Set(toggles.map(item => item.id))].slice(0, 3).map(named),
      collections: [...new Map(comparison?.harnesses.flatMap(h => h.collections).map(({ id, name }) => [id, { id, name }])).values()].slice(0, 3),
      values: toggles.length + (comparison?.harnesses.flatMap(h => [...h.collections, h.new_skills_default, h.new_rules_default]).filter(Boolean).length ?? 0) };
  };
  const find = (revision: number) => {
    const change = changes.find(change => change.revision === revision);
    if (!change) throw refuse(404, `the Assignment history has no change that made revision ${revision}`);
    return change;
  };
  const snapshot = (name: string) => {
    const found = snapshots.find(snapshot => snapshot.name === name.trim());
    if (!found) throw refuse(404, `no Assignment snapshot is called \`${name.trim()}\``);
    return found;
  };
  const present = (): Past => ({ revision: current.revision, assignment: without(current) });
  const point = (at: T.AssignmentPoint): Past => at.at === 'now' ? present() : at.at === 'snapshot' ? snapshot(at.name)
    : { revision: at.revision, assignment: find(at.revision).after };
  const freeName = (name: string) => {
    if (!name.trim()) throw refuse(400, "an Assignment snapshot's name has 1 to 80 characters and no control characters");
    if (snapshots.some(snapshot => snapshot.name === name.trim())) throw refuse(409, `an Assignment snapshot is called \`${name.trim()}\` already`);
    return name.trim();
  };
  const listed = (): T.NamedAssignment[] => snapshots.map(({ name, at, revision }) => ({ name, at, revision }));

  const restored = ({ target, include = [] }: T.RestoreAssignmentRequest) => {
    const since: T.ChangedSince[] = [];
    let result: T.Assignment;
    if (target.what === 'undo') {
      const change = find(target.revision);
      if (!change.previous) throw refuse(400, `the history starts at revision ${target.revision}, so there is nothing before it to go back to`);
      const before = change.previous.assignment, made = change.after;
      result = without(current);
      for (const name of new Set([...Object.keys(before.harnesses), ...Object.keys(made.harnesses)])) {
        const [was, set] = [harnessOf(before, name), harnessOf(made, name)];
        const h = structuredClone(harnessOf(result, name));
        for (const key of ['new_skills_default', 'new_rules_default'] as const) if (was[key] !== set[key]) h[key] = was[key];
        for (const kind of ['skill', 'rule', 'collection'] as const) {
          const of = (values: T.HarnessAssignment) => kind === 'skill' ? values.skills : kind === 'rule' ? values.rules : values.collections ?? {};
          for (const id of new Set([...Object.keys(of(was)), ...Object.keys(of(set))])) {
            const [old, made, now] = [of(was), of(set), of(h)].map(values => own(values, id) ?? null);
            if (old === made || now === old) continue;
            if (now !== made) {
              const included = include.some(toggle => toggle.harness === name && toggle.kind === kind && toggle.id === id);
              since.push({ ...named(id), harness: name, kind, collection: kind === 'collection' ? collections().find(c => c.id === id)?.name ?? null : null, before: old, now, included });
              if (!included) continue;
            }
            if (kind === 'collection') h.collections ??= {};
            if (old === null) delete of(h)[id]; else of(h)[id] = old;
            if (kind === 'collection' && !Object.keys(of(h)).length) delete h.collections;
          }
        }
        if (!same(h, harnessOf(result, name))) result.harnesses[name] = h;
      }
    } else result = structuredClone(point(target.what === 'revision' ? { at: 'revision', revision: target.revision } : { at: 'snapshot', name: target.name }).assignment);
    return { result, since, fingerprint: JSON.stringify([current, result, target]) };
  };
  const preview = (request: T.RestoreAssignmentRequest): T.AssignmentRestorePreview => {
    const { result, since, fingerprint } = restored(request);
    const comparison = compare(present(), { revision: current.revision, assignment: result });
    return { fingerprint, changes: comparison, changed_since: since, missing_harnesses: comparison.harnesses.filter(h => !h.here).map(h => h.harness),
      new_harnesses: request.target.what === 'undo' ? [] : active().filter(name => own(current.harnesses, name) && !own(result.harnesses, name)),
      placements: comparison.harnesses.filter(h => h.here).flatMap(h => h.items.filter(item => item.item && item.on_before !== item.on_after).map((item): T.PlacementView => {
        const name = item.item!.slice(item.item!.indexOf(':') + 1);
        return { harness: h.harness, kind: item.on_after ? 'create' : 'remove', item: item.kind as 'skill' | 'rule', name, dest: `/home/dev/.${h.harness}/${item.kind}s/${name}`, reason: null };
      })) };
  };

  const answers = {
    assignment_history: ({ query }: { query: T.AssignmentHistoryQuery }): T.AssignmentHistory => {
      const matching = [...changes].reverse().filter(change => (query.before === undefined || change.revision < query.before)
        && (!query.origin || query.origin === (change.origin?.by ?? 'unknown')));
      const limit = query.limit ?? 50;
      return { changes: matching.slice(0, limit).map(view), more: matching.length > limit, revision: current.revision, problem: null };
    },
    assignment_change: ({ revision }: { revision: number }): T.AssignmentChangeDetails => {
      const change = find(revision);
      return { change: view(change), comparison: change.previous && compare(change.previous, { revision, assignment: change.after }) };
    },
    compare_assignments: ({ request }: { request: T.CompareAssignmentsRequest }) => compare(point(request.from), point(request.to)),
    named_assignments: () => listed(),
    save_named_assignment: ({ request }: { request: { name: string; from: T.AssignmentPoint } }) => {
      const { revision, assignment } = point(request.from);
      snapshots.unshift({ name: freeName(request.name), at: Math.floor(Date.now() / 1000), revision, assignment: structuredClone(assignment) });
      return listed();
    },
    rename_named_assignment: ({ request }: { request: { name: string; to: string } }) => {
      const found = snapshot(request.name);
      if (found.name !== request.to.trim()) found.name = freeName(request.to);
      return listed();
    },
    delete_named_assignment: ({ request }: { request: { name: string } }) => {
      const found = snapshot(request.name);
      snapshots = snapshots.filter(snapshot => snapshot !== found);
      return listed();
    },
    preview_assignment_restore: ({ request }: { request: T.RestoreAssignmentRequest }) => preview(request),
    restore_assignment: ({ request }: { request: T.RestoreAssignmentRequest }): T.AssignmentUpdate => {
      const { result, fingerprint } = restored(request);
      if (request.fingerprint !== fingerprint) throw refuse(409, 'the Assignment changed since the preview; preview again');
      if (!same(result, without(current))) {
        Object.assign(current, result);
        restoring = request.target.what === 'undo' ? { by: 'undo', revision: request.target.revision } : { by: 'restore' };
        changed();
        restoring = undefined;
      }
      return { revision: current.revision, assignment: without(current) };
    },
  };
  return {
    record,
    /** The answer to one of the history's commands; `undefined` for any other. */
    answer: (cmd: string, args: Record<string, unknown>): Promise<unknown> | undefined => {
      const handler = own(answers as unknown as Record<string, (args: Record<string, unknown>) => unknown>, cmd);
      if (!handler) return undefined;
      record();
      return new Promise(resolve => resolve(handler(args)));
    },
  };
}
