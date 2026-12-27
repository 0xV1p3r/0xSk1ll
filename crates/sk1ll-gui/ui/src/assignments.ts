import { useEffect, useMemo, useRef, useState } from 'react';
import { api, errorMessage, errorStatus } from './api';
import { applyToggle, own, plural } from './model';
import { here } from './machines';
import { cn } from '@/lib/utils';
import { closeToast, toast } from './toast';
import type { Assignment, AssignmentUpdate, CachedAssignmentSnapshot, Expected, HarnessAssignment, ToggleChange } from './types';

// Explicit: solid box with a pinned corner dot. Inherited: hollow dashed outline with a ghost tick. Shape alone tells them apart.
export const matrixCheckbox = (explicit: boolean, enabled: boolean) => cn('size-[22px] rounded-[6px]', explicit
  ? 'before:absolute before:-top-[3px] before:-right-[3px] before:size-2 before:rounded-full before:bg-foreground before:ring-2 before:ring-card'
  : 'border-[1.5px] border-dashed bg-transparent data-checked:bg-transparent', !explicit && (enabled
  ? 'border-primary/70 data-checked:border-primary/70 data-checked:text-brand-ink dark:border-primary/60 dark:data-checked:border-primary/60'
  : 'border-control-border'));

export const defaultName = (kind: ToggleChange['kind']) => `the default for new ${kind === 'new_skills_default' ? 'Skills' : 'Rules'}`;
/** A Machine's Assignment as shown, with its name for messages. */
export type Shown = CachedAssignmentSnapshot & { name: string };
// One write: whole Harnesses replaced (a copy, or its undo), then toggles and defaults.
export type Edit = { replace?: Record<string, HarnessAssignment>; changes: ToggleChange[] };
// Names a failed write by its one change, or by how many it had.
function failureTitle(machine: string, { changes, replace }: Edit) {
  if (replace) return `Couldn't change the Assignment of ${machine} / ${Object.keys(replace).join(', ')}`;
  if (changes.length !== 1) return `Couldn't change ${plural(changes.length, 'Assignment')} on ${machine}`;
  const [{ kind, name, item_id, harness, enabled }] = changes;
  const what = kind === 'skill' || kind === 'rule' ? name ?? item_id : defaultName(kind), where = `in ${machine} / ${harness}`;
  return enabled === null ? `Couldn't use the default for ${what} ${where}` : `Couldn't turn ${enabled ? 'on' : 'off'} ${what} ${where}`;
}
/** The Assignment was saved, but the Daemon could not place some of it. */
export function warnUnplaced(machine: string, update: AssignmentUpdate) {
  if (update.errors?.length) toast({ id: `unplaced:${machine}`, title: 'Saved, but not placed', description: `${machine}: ${update.errors.join(' ')}`, tone: 'warning' });
}
let undoable: { id: string; machines: string[] }[] = [];
// Announces a change with its Undo. An older one goes once every Machine it covers has changed again, since its Undo would be refused.
export function toastUndo(machines: string[], options: { title: string; description?: string; undo: () => void }) {
  const over = undoable.filter(old => old.machines.every(machine => machines.includes(machine)));
  const id = over.pop()?.id;
  over.forEach(old => closeToast(old.id));
  undoable = undoable.filter(old => !old.machines.every(machine => machines.includes(machine)));
  undoable.push({ machines, id: toast({ id, title: options.title, description: options.description, action: { label: 'Undo', run: options.undo } }) });
}

type Write = Edit & { onConflict?: () => void; settle: (accepted: CachedAssignmentSnapshot | null) => void };
type Queue = { sending: Write[]; waiting: Write[]; done: Promise<void> };
type WriteOptions = {
  expected: Expected;
  /** Called instead of showing an error when the Machine refuses because its Assignment changed, or it is linked no more. */
  onConflict?: () => void;
  /** `queue` (single toggles) waits behind this Machine's earlier writes, `exclusive` is refused while there are any, and `idle` waits for them and then checks its own `expected`. */
  when?: 'queue' | 'exclusive' | 'idle';
};
// A write that replaces Harnesses starts a queue, so it is always sent alone.
const editOf = (writes: Write[]): Edit => {
  // Only the last change of a value counts.
  const last = new Map(writes.flatMap(write => write.changes).map(change => [JSON.stringify([change.harness, change.kind, change.item_id]), change]));
  const replace = writes.find(write => write.replace)?.replace;
  return { ...replace && { replace }, changes: [...last.values()] };
};
const applyEdit = (assignment: Assignment, { replace, changes }: Edit) =>
  changes.reduce(applyToggle, replace ? { ...assignment, harnesses: { ...assignment.harnesses, ...replace } } : assignment);
// The writes outlive the screen that started them, so a screen opened meanwhile shows them and queues behind them. Keyed by Machine.
const queues = new Map<string, Queue>();
type Screen = { read: () => void; accept: (machine: string, snapshot: CachedAssignmentSnapshot) => void; publish: () => void };
const mounted = new Set<Screen>();
const publish = () => mounted.forEach(screen => screen.publish());
const unconfirmed = (): ReadonlyMap<string, Edit> => new Map([...queues].map(([machine, queue]) => [machine, editOf([...queue.sending, ...queue.waiting])]));
/** Whether closing the app now could lose changes that are already shown. */
export const savingAssignments = () => queues.size > 0;
/** For tests: forgets writes that are still running. */
export const resetAssignmentWrites = () => queues.clear();
/** Writes the Assignments of this Machine and linked ones, one request at a time per Machine and each against the revision shown. Nothing is kept for one that is away. */
export function useAssignmentWrites({ assignments, accept, refresh }: {
  assignments: Record<string, Shown> | undefined; accept: (machine: string, snapshot: CachedAssignmentSnapshot) => void; refresh: () => Promise<void>;
}) {
  // A write started from an older render (an Undo, say) checks the data as it is now.
  const latest = useRef(assignments);
  useEffect(() => { latest.current = assignments; }, [assignments]);
  // Changes not confirmed yet.
  const [pending, setPending] = useState(unconfirmed);
  useEffect(() => {
    const screen = { read: () => void refresh(), accept, publish: () => setPending(unconfirmed()) };
    mounted.add(screen);
    return () => { mounted.delete(screen); };
  }, [accept, refresh]);
  const drain = async (machine: string, name: string, queue: Queue, expected: Expected) => {
    while (queue.waiting.length) {
      queue.sending = queue.waiting; queue.waiting = [];
      const sent = queue.sending;
      publish();
      try {
        const body = { ...editOf(sent), expected };
        const update = await (machine === here ? api.setAssignment(body) : api.setPeerAssignment(machine, body));
        const accepted = { assignment: update.assignment, revision: update.revision };
        if (queues.get(machine) === queue) mounted.forEach(screen => screen.accept(machine, accepted));
        // Our own write moved the revision, so the next one builds on this reply.
        expected = { revision: update.revision };
        queue.sending = [];
        warnUnplaced(name, update);
        sent.forEach(write => write.settle(accepted));
      } catch (error) {
        // Later changes were made on top of this one, so they go with it.
        const dropped = [...sent, ...queue.waiting];
        queue.sending = []; queue.waiting = [];
        const [first] = dropped, others = editOf(dropped).changes.length - first.changes.length;
        const status = errorStatus(error), conflict = status === 409, title = failureTitle(name, first);
        const rolledBack = others > 0 && `${plural(others, 'later change')} on ${name} ${others === 1 ? 'was' : 'were'} rolled back too.`;
        if (first.onConflict && (conflict || status === 404)) {
          first.onConflict();
          if (rolledBack) toast({ tone: 'destructive', title: 'Assignment changed', description: rolledBack });
        } else toast({ tone: 'destructive', title: conflict ? 'Assignment changed' : status === 503 && machine !== here ? `No confirmation from ${name}` : title,
          description: [conflict ? `${title}. Review the refreshed Assignment and try again.` : errorMessage(error).replace(/[^.!?]$/, '$&.'), rolledBack].filter(Boolean).join(' ') });
        dropped.forEach(write => write.settle(null));
      }
    }
    if (queues.get(machine) !== queue) return;
    queues.delete(machine); publish();
    mounted.forEach(screen => screen.read());
  };
  // Resolves to the accepted snapshot once the Machine took the changes, otherwise null. One whose Assignment isn't known is never written.
  const write = async (machine: string, edit: Edit, { expected, onConflict, when = 'exclusive' }: WriteOptions): Promise<CachedAssignmentSnapshot | null> => {
    if (!edit.changes.length && !edit.replace) return null;
    if (when === 'idle') for (let queue; (queue = queues.get(machine));) await queue.done;
    const before = latest.current && own(latest.current, machine), queue = queues.get(machine);
    if (!before) { onConflict?.(); return null; }
    if (queue && when !== 'queue') return null;
    return new Promise(settle => {
      const entry = { ...edit, onConflict, settle };
      if (queue) { queue.waiting.push(entry); publish(); return; }
      const started: Queue = { sending: [], waiting: [entry], done: Promise.resolve() };
      queues.set(machine, started);
      started.done = drain(machine, before.name, started, expected);
    });
  };
  // What each Machine will have once its writes are confirmed, separate from refreshes arriving meanwhile.
  const optimistic = useMemo(() => new Map([...pending].flatMap(([machine, edit]) => {
    const snapshot = assignments && own(assignments, machine);
    return snapshot ? [[machine, applyEdit(snapshot.assignment, edit)] as const] : [];
  })), [pending, assignments]);
  // Only for Machines with a known Assignment.
  const assignment = (machine: string) => optimistic.get(machine) ?? own(assignments!, machine)!.assignment;
  return { pending, write, assignment };
}
