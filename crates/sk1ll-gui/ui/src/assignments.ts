import { useEffect, useMemo, useRef, useState } from 'react';
import { api, errorMessage, errorStatus } from './api';
import { applyToggle, own, plural, stamped } from './model';
import type { StampedSnapshot } from './model';
import { cn } from '@/lib/utils';
import { closeToast, toast } from './toast';
import type { AssignmentUpdate, Expected, ToggleChange } from './types';

// Explicit: solid box with a pinned corner dot. Inherited: hollow dashed outline with a ghost tick. Shape alone tells them apart.
export const matrixCheckbox = (explicit: boolean, enabled: boolean) => cn('size-[22px] rounded-[6px]', explicit
  ? 'before:absolute before:-top-[3px] before:-right-[3px] before:size-2 before:rounded-full before:bg-foreground before:ring-2 before:ring-card'
  : 'border-[1.5px] border-dashed bg-transparent data-checked:bg-transparent', !explicit && (enabled
  ? 'border-primary/70 data-checked:border-primary/70 data-checked:text-brand-ink dark:border-primary/60 dark:data-checked:border-primary/60'
  : 'border-control-border'));

export const defaultName = (kind: ToggleChange['kind']) => `the default for new ${kind === 'new_skills_default' ? 'Skills' : 'Rules'}`;
// Names a failed write by its one change, or by how many it had.
function failureTitle(machine: string, changes: ToggleChange[]) {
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

type Write = { changes: ToggleChange[]; onConflict?: () => void; settle: (accepted: StampedSnapshot | null) => void };
type Queue = { registration: StampedSnapshot['registration']; sending: Write[]; waiting: Write[]; done: Promise<void> };
type WriteOptions = {
  expected?: Expected;
  /** Called instead of showing an error when the authority refuses because the Assignment changed, or the Machine is gone. */
  onConflict?: () => void;
  /** `queue` (single toggles) waits behind this Machine's earlier writes, `exclusive` is refused while there are any, and `idle` waits for them and then checks its own `expected`. */
  when?: 'queue' | 'exclusive' | 'idle';
};
const changesOf = (writes: Write[]) => {
  // Only the last change of a value counts.
  const last = new Map(writes.flatMap(write => write.changes).map(change => [JSON.stringify([change.harness, change.kind, change.item_id]), change]));
  return [...last.values()];
};
// The writes outlive the screen that started them, so a screen opened meanwhile shows them and queues behind them.
const queues = new Map<string, Queue>();
type Screen = { read: () => void; accept: (machine: string, snapshot: StampedSnapshot) => void; publish: () => void };
const mounted = new Set<Screen>();
const publish = () => mounted.forEach(screen => screen.publish());
const unconfirmed = (): ReadonlyMap<string, ToggleChange[]> => new Map([...queues].map(([machine, queue]) => [machine, changesOf([...queue.sending, ...queue.waiting])]));
/** Whether closing the app now could lose changes that are already shown. */
export const savingAssignments = () => queues.size > 0;
/** For tests: forgets writes that are still running. */
export const resetAssignmentWrites = () => queues.clear();
/** Writes Assignments, one request at a time per Machine. `accept` keeps a reply unless the Machine left or joined again meanwhile. */
export function useAssignmentWrites({ assignments, accept, refresh }: {
  assignments: Record<string, StampedSnapshot> | undefined; accept: (machine: string, snapshot: StampedSnapshot) => void; refresh: () => Promise<void>;
}) {
  // A write started from an older render (an Undo, say) checks the data as it is now.
  const latest = useRef(assignments);
  useEffect(() => { latest.current = assignments; }, [assignments]);
  // Changes not confirmed yet. Keyed by Machine id in a Map, so no id can collide with an object's own properties.
  const [pending, setPending] = useState(unconfirmed);
  useEffect(() => {
    const screen = { read: () => void refresh(), accept, publish: () => setPending(unconfirmed()) };
    mounted.add(screen);
    return () => { mounted.delete(screen); };
  }, [accept, refresh]);
  const drain = async (machine: string, queue: Queue, expected: Expected | undefined) => {
    while (queue.waiting.length) {
      queue.sending = queue.waiting; queue.waiting = [];
      const sent = queue.sending;
      publish();
      try {
        const current = latest.current && own(latest.current, machine);
        if (!current || current.registration !== queue.registration) throw { message: `${machine} left the Fleet or joined it again`, status: 409 };
        const update = await stamped(() => api.setAssignment(machine, { changes: changesOf(sent), ...expected && { expected } }));
        const accepted = { ...update, registration: queue.registration };
        if (queues.get(machine) === queue) mounted.forEach(screen => screen.accept(machine, accepted));
        // Our own write moved the revision, so the next one builds on this reply.
        expected = expected && { ...expected, revision: update.revision };
        queue.sending = [];
        warnUnplaced(machine, update);
        sent.forEach(write => write.settle(accepted));
      } catch (error) {
        // Later changes were made on top of this one, so they go with it.
        const dropped = [...sent, ...queue.waiting];
        queue.sending = []; queue.waiting = [];
        const [first] = dropped, others = changesOf(dropped).length - first.changes.length;
        const conflict = errorStatus(error) === 409, title = failureTitle(machine, first.changes);
        const rolledBack = others > 0 && `${plural(others, 'later change')} on ${machine} ${others === 1 ? 'was' : 'were'} rolled back too.`;
        if (first.onConflict && (conflict || errorStatus(error) === 404)) {
          first.onConflict();
          if (rolledBack) toast({ tone: 'destructive', title: 'Assignment changed', description: rolledBack });
        } else toast({ tone: 'destructive', title: conflict ? 'Assignment changed' : title,
          description: [conflict ? `${title}. Review the refreshed Assignment and try again.` : others > 0 ? errorMessage(error).replace(/[^.!?]$/, '$&.') : errorMessage(error),
            rolledBack].filter(Boolean).join(' ') });
        dropped.forEach(write => write.settle(null));
      }
    }
    if (queues.get(machine) !== queue) return;
    queues.delete(machine); publish();
    mounted.forEach(screen => screen.read());
  };
  // Resolves to the accepted snapshot once the Server took the changes, otherwise null. A Machine whose Assignment never loaded (or left the Fleet) is never written.
  const write = async (machine: string, changes: ToggleChange[], { expected, onConflict, when = 'exclusive' }: WriteOptions = {}): Promise<StampedSnapshot | null> => {
    if (!changes.length) return null;
    if (when === 'idle') for (let queue; (queue = queues.get(machine));) await queue.done;
    const before = latest.current && own(latest.current, machine), queue = queues.get(machine);
    if (!before) { onConflict?.(); return null; }
    if (queue && when !== 'queue') return null;
    return new Promise(settle => {
      const entry = { changes, onConflict, settle };
      if (queue) { queue.waiting.push(entry); publish(); return; }
      // The registration the write was meant for; a reply arriving after the Machine joined again is dropped.
      const started: Queue = { registration: before.registration, sending: [], waiting: [entry], done: Promise.resolve() };
      queues.set(machine, started);
      started.done = drain(machine, started, expected);
    });
  };
  // What each Machine will have once its writes are confirmed, separate from refreshes arriving meanwhile.
  const optimistic = useMemo(() => new Map([...pending].flatMap(([machine, changes]) => {
    const snapshot = assignments && own(assignments, machine);
    return snapshot ? [[machine, changes.reduce(applyToggle, snapshot.assignment)] as const] : [];
  })), [pending, assignments]);
  // Only for Machines with a loaded Assignment.
  const assignment = (machine: string) => optimistic.get(machine) ?? own(assignments!, machine)!.assignment;
  return { pending, write, assignment };
}
