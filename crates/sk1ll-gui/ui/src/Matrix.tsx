import { memo, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { ChevronDown, ChevronRight, History, Info, LoaderCircle, Lock, MoreHorizontal, RotateCcw } from 'lucide-react';
import { Switch } from '@base-ui/react/switch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { NativeSelect } from '@/components/ui/native-select';
import { Input } from '@/components/ui/input';
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuCheckboxItem, DropdownMenuLabel, DropdownMenuSeparator } from '@/components/ui/dropdown-menu';
import { Checkbox } from '@/components/ui/checkbox';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { AssignmentHistory } from './AssignmentHistory';
import { CopyAssignment } from './CopyAssignment';
import { activeHarnesses as harnessesOf, useAssignments } from './assignmentData';
import { ago, cellState, harnessOf, itemStateLabel, own, plural, searchScore, splitItem, terms, type DecidedBy } from './model';
import { defaultName, matrixCheckbox, toastUndo, undoWrites, useAssignmentWrites, type Accepted } from './assignments';
import { collectionReason, collectionsRefused, overruled } from './collections';
import { here, type Member } from './machines';
import { useGuardedWrites } from './impact';
import { toast } from './toast';
import { cn } from '@/lib/utils';
import { CheckboxSwatch, ErrorNotice, KindBadge, Loading, Nothing, Notice, Panel, PanelToolbar } from './shared';
import { HarnessKindBadge, instanceKind, toolName } from './harnessKinds';
import type { ContentEntry, HarnessAssignment, ItemView, StatusView, ToggleChange } from './types';

// What the Assignment returns to after another screen; the App holds it.
export type MatrixSession = { search: string; kind: string; left: number; top: number };
export const newMatrixSession: MatrixSession = { search: '', kind: 'all', left: 0, top: 0 };
// Limits the table to what is left of the window, so its horizontal scrollbar stays in view.
function useFittedTable(memory: RefObject<MatrixSession>, returns: boolean) {
  // The table comes and goes with the chosen Machines.
  const [frame, table] = useState<HTMLDivElement | null>(null), below = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = frame?.querySelector<HTMLElement>('[data-slot=table-container]');
    if (!frame || !container) return;
    const save = () => { memory.current = { ...memory.current, left: container.scrollLeft, top: container.scrollTop }; };
    container.addEventListener('scroll', save, { passive: true });
    const fit = () => {
      // The page's bottom padding and the Panel's border.
      const room = window.innerHeight - frame.getBoundingClientRect().top - window.scrollY - 18;
      frame.style.setProperty('--table-height', `${Math.max(160, Math.min(224, room), room - (below.current?.offsetHeight ?? 0))}px`);
      // The edge shadows end where the scrollbars start.
      frame.style.setProperty('--scrollbar-x', `${container.offsetHeight - container.clientHeight}px`);
      frame.style.setProperty('--scrollbar-y', `${container.offsetWidth - container.clientWidth}px`);
    };
    fit();
    if (returns) container.scrollTo?.(memory.current.left, memory.current.top);
    window.addEventListener('resize', fit);
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(fit);
    for (const element of [document.body, container, below.current]) if (element) observer?.observe(element);
    return () => { container.removeEventListener('scroll', save); window.removeEventListener('resize', fit); observer?.disconnect(); };
  }, [frame, memory, returns]);
  return { table, below };
}
const readIds = (key: string) => {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(key) ?? 'null');
    return Array.isArray(stored) && stored.every(id => typeof id === 'string') ? stored as string[] : null;
  } catch { return null; }
};
const saveIds = (key: string, ids: string[] | null) => {
  try { localStorage.setItem(key, JSON.stringify(ids)); } catch { /* Storage may be unavailable. */ }
};
const harnessCount = (n: number) => plural(n, 'Harness', 'Harnesses');
const verb = (enabled: boolean | null) => enabled === null ? 'Reset' : enabled ? 'Enabled' : 'Disabled';
const defaultHint = 'Only affects items added later. Items here now stay on or off as they are, and are marked as set here. Those that follow a collection keep following it.';
// Sticky header cells leave the collapsed table borders behind, so they draw their own edges.
const headEdge = 'sticky z-20 bg-muted shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border)]';
const stateWords: Record<DecidedBy, string> = { toggle: 'set here', collection: 'follows a collection', default: 'uses default' };
/** `target`: the cell to go to, or the item's first one here if it names no Harness. `openHistory`: each new object opens the history. */
type MatrixProps = { revision: number; status: StatusView; entries?: ContentEntry[]; target?: { item: string; harness?: string }; openHistory?: object; session?: RefObject<MatrixSession> };
const control = '[role=checkbox]:not([data-disabled]), [role=switch], label[tabindex]';
// Whether `active` has been true for so long that the user may wonder.
function useLate(active: boolean) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!active) return;
    const timer = setTimeout(() => setLate(true), 400);
    return () => { clearTimeout(timer); setLate(false); };
  }, [active]);
  return active && late;
}
// Stays focusable while a Machine saves (`locked`), so the focus comes back to it after its action. Most saves are
// over at once, so it only looks unavailable when one takes long (`dim`).
function Actions({ label, actions, where, disabled = false, locked, dim }: { /** What the actions change, when the row or column doesn't say. */ where?: string; label: string; actions: { label: string; run: () => void }[]; disabled?: boolean; locked: boolean | (() => boolean); dim: boolean }) {
  return <DropdownMenu onOpenChange={(open, details) => { if (open && (typeof locked === 'function' ? locked() : locked)) details.cancel(); }}>
    <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className={cn(dim && 'cursor-not-allowed opacity-50')} aria-label={label} disabled={disabled} aria-disabled={disabled || dim || locked === true || undefined} />}><MoreHorizontal /></DropdownMenuTrigger>
    <DropdownMenuContent className={where && 'max-w-80'}><DropdownMenuGroup>{where && <DropdownMenuLabel className="font-normal whitespace-normal">In {where}</DropdownMenuLabel>}{actions.map(action =>
      <DropdownMenuItem key={action.label} onClick={action.run}>{action.label}</DropdownMenuItem>)}</DropdownMenuGroup></DropdownMenuContent>
  </DropdownMenu>;
}
// What a row's controls do. Rows keep an old closure while nothing in them changed, so they go through these.
type RowActions = { set: (item: ItemView, machine: string, harness: string, enabled: boolean | null) => void; bulk: (item: ItemView, enabled: boolean | null) => void; /** Whether a Machine the table shows still saves. */ saving: () => boolean };
/** `shows`: everything `render` reads, as text. A toggle then draws one row again, not hundreds. */
type RowView = { key: string; shows: string; render: (act: RowActions) => ReactNode };
const mixedHint = 'On in some of the Harnesses shown and off in others.';
const Row = memo(function Row({ render, act }: RowView & { act: RowActions }) { return render(act); }, (before, after) => before.shows === after.shows);
function Rows({ rows, actions }: { rows: (Omit<RowView, 'key'> & { id: string })[]; actions: RowActions }) {
  const latest = useRef(actions);
  useLayoutEffect(() => { latest.current = actions; }, [actions]);
  const [act] = useState<RowActions>(() => ({ set: (...args) => latest.current.set(...args), bulk: (...args) => latest.current.bulk(...args), saving: () => latest.current.saving() }));
  return rows.map(({ id, ...row }) => <Row key={id} {...row} act={act} />);
}
export function Matrix({ revision, status, entries, target, openHistory, session }: MatrixProps) {
  const localSession = useRef(newMatrixSession), memory = session ?? localSession;
  const [search, setSearch] = useState(memory.current.search);
  const [kindFilter, setKindFilter] = useState(memory.current.kind);
  useEffect(() => { memory.current = { ...memory.current, search, kind: kindFilter }; }, [memory, search, kindFilter]);
  const [machines, setMachines] = useState<string[] | null>(() => readIds('assignment-machines'));
  const [collapsed, setCollapsed] = useState<string[]>(() => readIds('assignment-collapsed') ?? []);
  useEffect(() => saveIds('assignment-machines', machines), [machines]);
  useEffect(() => saveIds('assignment-collapsed', collapsed), [collapsed]);
  useEffect(() => {
    if (!target) return;
    setSearch(''); setKindFilter('all');
    setMachines(old => old === null || old.includes(here) ? old : [...old, here]);
    setCollapsed(old => old.includes(here) ? old.filter(id => id !== here) : old);
  }, [target]);
  const destination = useRef<HTMLButtonElement>(null);
  const visited = useRef<typeof target>(undefined);
  const [highlighted, setHighlighted] = useState(false);
  const latestStatus = useRef(status);
  useEffect(() => { latestStatus.current = status; }, [status]);
  const { data, error, loading, refresh, accept } = useAssignments(revision, latestStatus);
  const { pending, write, assignment } = useAssignmentWrites({ assignments: data?.assignments, accept, refresh });
  // Every change but an Undo first says what it takes from items that need it.
  const { write: save, agreed, dialog: impactDialog } = useGuardedWrites(write, { assignments: data?.assignments, revision });
  const slow = useLate(pending.size > 0);
  const [copyTarget, setCopyTarget] = useState<{ machine: string; harness: string }>();
  const [historyOpen, setHistoryOpen] = useState(false);
  useEffect(() => { if (openHistory) setHistoryOpen(true); }, [openHistory]);
  useEffect(() => {
    if (!target || visited.current === target || !destination.current) return;
    visited.current = target;
    destination.current.scrollIntoView?.({ block: 'center', inline: 'nearest' });
    destination.current.focus();
    setHighlighted(true);
  }, [target, data, machines, collapsed, search, kindFilter]);
  useEffect(() => {
    if (!highlighted) return;
    const timer = setTimeout(() => setHighlighted(false), 2500);
    return () => clearTimeout(timer);
  }, [highlighted]);
  const fitted = useFittedTable(memory, !target);
  const searchInput = useRef<HTMLInputElement>(null);
  if (!data) return <><ErrorNotice title="Could not read the Assignment" error={error} read={{ loading, refresh }} />{loading && !error && <Loading />}</>;
  const tags = new Map(entries?.map(entry => [entry.item, entry.tags]));
  const items = data.items.filter(i => ['skill', 'rule'].includes(splitItem(i.item).kind)
    && (kindFilter === 'all' || splitItem(i.item).kind === kindFilter)
    && searchScore(search, splitItem(i.item).name, i.description, ...tags.get(i.item) ?? []) > 0);
  const linked = data.members.length > 1;
  const selected = data.members.filter(machine => !linked || machines === null || machines.includes(machine.key));
  const member = (machine: string) => data.members.find(m => m.key === machine)!;
  const nameOf = (machine: string) => member(machine).name;
  const reportedHarnesses = (machine: Member) => machine.local ? status.report.harnesses : machine.report?.harnesses ?? [];
  const activeHarnesses = (machine: Member) => harnessesOf(machine, status);
  const localHarnesses = data.members.filter(machine => machine.local).flatMap(activeHarnesses);
  const aimed = target?.harness && localHarnesses.includes(target.harness) ? target.harness : localHarnesses[0];
  // A column's kind, as its Machine reports it: an instance's shows as a badge.
  const kindOf = (machine: string, harness: string) => reportedHarnesses(member(machine)).find(h => h.name === harness)?.kind ?? null;
  const groups = selected.map(machine => ({ machine, harnesses: activeHarnesses(machine), collapsed: collapsed.includes(machine.key) })).filter(g => g.harnesses.length);
  const columns = groups.flatMap(({ machine, harnesses, collapsed }) => collapsed ? [] : harnesses.map(harness => ({ machine: machine.key, harness })));
  const readOnly = (machine: string) => member(machine).readOnly;
  // A collapsed Machine keeps one summary column so it can be expanded.
  const shownItems = plural(items.length, 'item');
  const segments = <T,>(column: (c: (typeof columns)[number]) => T, summary: (g: (typeof groups)[number]) => T) =>
    groups.flatMap(g => g.collapsed ? [summary(g)] : g.harnesses.map(harness => column({ machine: g.machine.key, harness })));
  const expectedFor = (machine: string) => ({ revision: own(data.assignments, machine)!.revision });
  const reportedName = (item: ItemView, machine: string) => member(machine).report?.items.find(entry => entry.id === item.id)?.item;
  const stateOf = (item: ItemView, machine: string, harness: string, from = assignment(machine)) => cellState(from, harness, item.item, item.id, data.held[machine]);
  // Settings go by Item ID, so an item in the Baseline can be set for a Machine before it gets there.
  const available = (item: ItemView, machine: string) =>
    item.id != null && (item.in_baseline || !!reportedName(item, machine) || machine === here);
  const setItem: RowActions['set'] = (item, machine, harness, enabled) => {
    const { kind, name } = splitItem(reportedName(item, machine) ?? item.item);
    void save(machine, { changes: [{ harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled }] }, { expected: expectedFor(machine), when: 'queue' });
  };
  const isAimed = (item: ItemView) => target?.item === item.item;
  const cell = (item: ItemView, machine: string, harness: string, act: RowActions) => {
    const state = stateOf(item, machine, harness), followed = state.setBy.length > 0;
    const defaults = harnessOf(assignment(machine), harness);
    const differs = state.explicit && state.enabled !== (followed ? state.setBy[0].on : defaults[splitItem(item.item).kind === 'skill' ? 'new_skills_default' : 'new_rules_default']);
    const localOnly = !available(item, machine), locked = readOnly(machine), disabled = localOnly || !!locked, where = `${nameOf(machine)} / ${harness}`;
    const current = state.by === 'collection' ? collectionReason(state.setBy) : `${state.explicit ? terms.explicit : terms.inherited}.${followed ? ` ${overruled(state.setBy)}` : ''}`;
    const reason = item.id == null ? 'This item uses the Harness default until it has an Item ID.' : localOnly ? `${current} ${itemStateLabel(item) ?? 'Not on this Machine'}. ${nameOf(machine)} has no report of the item yet.`
      : locked ? `${current} ${locked}`
      : state.by === 'collection' ? `${current} Toggle to set it here, which overrules ${state.setBy.length === 1 ? 'the collection' : 'the collections'}.`
      : followed ? `${current} Use the reset button to follow ${state.setBy.length === 1 ? 'it' : 'them'} again.`
      : state.explicit ? `${terms.explicit}, ${differs ? 'unlike' : 'same as'} the Harness default. Use the reset button to go back to the default.`
        : `${terms.inherited} of this Harness. Toggle to set it here.`;
    const note = state.by === 'collection' ? current : followed ? overruled(state.setBy) : differs ? 'Differs from the Harness default.' : undefined;
    const focused = isAimed(item) && harness === aimed && machine === here;
    return <TableCell key={`${machine}/${harness}`} data-highlighted={focused && highlighted || undefined} className={cn('border-l', focused && highlighted && 'bg-info/15 ring-2 ring-info ring-inset')}><div className="-ml-2 flex min-h-8 items-center gap-1">
      <Tooltip disableHoverablePopup><TooltipTrigger render={<label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center rounded-sm has-aria-disabled:cursor-not-allowed focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        tabIndex={disabled ? 0 : undefined} role={disabled ? 'group' : undefined}
        aria-label={disabled ? `${item.item} in ${where}, ${localOnly ? 'unavailable' : 'read-only'}` : undefined} aria-description={disabled ? reason : undefined} />}>
        <Checkbox ref={focused ? destination : undefined} className={cn(matrixCheckbox(state.by, state.enabled), locked && 'data-disabled:opacity-80')} checked={state.enabled} disabled={disabled}
          aria-label={`${item.item} in ${where}, ${stateWords[state.by]}`}
          aria-description={disabled ? reason : note}
          onCheckedChange={enabled => act.set(item, machine, harness, enabled)} />
      </TooltipTrigger><TooltipContent className="pointer-events-none max-w-64">{reason}</TooltipContent></Tooltip>
      <span className="inline-flex size-6 shrink-0 items-center justify-center">{state.explicit && !disabled && <Tooltip disableHoverablePopup><TooltipTrigger render={<Button size="icon-xs" variant="ghost"
        aria-label={`${followed ? 'Follow the collection again' : 'Use default'} for ${item.item} in ${where}`}
        onClick={event => {
          // This button goes away with the explicit value.
          event.currentTarget.closest('td')?.querySelector<HTMLElement>('[role=checkbox]')?.focus();
          act.set(item, machine, harness, null);
        }} />}>
        <RotateCcw /></TooltipTrigger><TooltipContent className="pointer-events-none">{followed ? `Follow ${state.setBy.map(c => c.name).join(', ')}` : 'Use the Harness default'}</TooltipContent></Tooltip>}</span>
    </div></TableCell>;
  };
  const undo = (accepted: Accepted[], title: (changes: number) => string) => undoWrites(write, accepted, title);
  // Writes once per Machine, then announces what each accepted. One that refuses or is gone says so itself and doesn't hold up the others.
  const bulk = async (selected: ItemView[], selectedColumns: typeof columns, enabled: boolean | null, title: (changes: number, cells: typeof columns) => string) => {
    const writes = groups.filter(({ machine }) => !machine.readOnly).flatMap(({ machine }) => {
      // The revision check makes the shown values safe to use for skipping no-ops and recording Undo.
      const shown = own(data.assignments, machine.key)!;
      const previous: ToggleChange[] = selectedColumns.filter(c => c.machine === machine.key).flatMap(c =>
        selected.filter(item => available(item, machine.key)).flatMap(item => {
          const { kind, name } = splitItem(reportedName(item, machine.key) ?? item.item);
          const state = stateOf(item, c.machine, c.harness, shown.assignment);
          const before = state.explicit ? state.enabled : null;
          return before === enabled ? [] : [{ harness: c.harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled: before }];
        }));
      return previous.length ? [{ machine, previous }] : [];
    });
    const skipped = groups.filter(({ machine }) => machine.readOnly && selectedColumns.some(c => c.machine === machine.key)).map(g => g.machine.name);
    const unchanged = skipped.length ? `Skipped ${skipped.join(', ')}, which can't be changed from here now.` : undefined;
    if (!writes.length) { toast({ title: enabled === null ? 'Nothing is set here to reset' : enabled ? 'Already on' : 'Already off', description: unchanged }); return; }
    if (!await agreed(writes.map(({ machine, previous }) => ({ machine: machine.key, edit: { changes: previous.map(change => ({ ...change, enabled })) } })))) return;
    const accepted: Accepted[] = (await Promise.all(writes.map(async ({ machine, previous }) => {
      const snapshot = await write(machine.key, { changes: previous.map(change => ({ ...change, enabled })) }, { expected: expectedFor(machine.key), when: 'idle' });
      return snapshot ? { machine: machine.key, name: machine.name, changes: previous.length, previous: { changes: previous }, snapshot } : null;
    }))).filter(result => result !== null);
    if (!accepted.length) return;
    toastUndo(accepted.map(result => result.machine), { title: title(accepted.reduce((sum, result) => sum + result.changes, 0), selectedColumns.filter(c => accepted.some(result => result.machine === c.machine && result.previous.changes.some(change => change.harness === c.harness)))), description: unchanged,
      undo: () => void undo(accepted, n => `Undid ${plural(n, 'change')}`) });
  };
  // The switch moves at once. The items below wait, since the Daemon first keeps each at its value.
  const defaultOf = ({ machine, harness }: (typeof columns)[number], kind: 'new_skills_default' | 'new_rules_default') =>
    pending.get(machine)?.changes.find(change => change.harness === harness && change.kind === kind)?.enabled ?? harnessOf(assignment(machine), harness)[kind];
  const setDefault = async ({ machine, harness }: (typeof columns)[number], kind: 'skill' | 'rule', enabled: boolean) => {
    const change = { harness, kind: kind === 'skill' ? 'new_skills_default' : 'new_rules_default' } as const, toggles = kind === 'skill' ? 'skills' : 'rules';
    const name = nameOf(machine), before = harnessOf(own(data.assignments, machine)!.assignment, harness);
    const snapshot = await save(machine, { changes: [{ ...change, enabled }] }, { expected: expectedFor(machine) });
    if (!snapshot) return;
    // Items that followed the old default now have it as an explicit value.
    const kept = Object.entries(harnessOf(snapshot.assignment, harness)[toggles]).filter(([id, value]) => value === before[change.kind] && !Object.hasOwn(before[toggles], id)).length;
    const following = data.items.filter(item => splitItem(item.item).kind === kind && stateOf(item, machine, harness, snapshot.assignment).by === 'collection').length;
    const accepted = [{ machine, name, changes: 1, snapshot, previous: { replace: { [harness]: before }, changes: [] } }];
    toastUndo([machine], { title: `${defaultName(change.kind).replace(/^the d/, 'D')} ${enabled ? 'turned on' : 'turned off'} in ${name} / ${harness}`,
      description: [kept && `${plural(kept, kind === 'skill' ? 'existing Skill' : 'existing Rule')} kept ${kept === 1 ? 'its' : 'their'} value, now set here.`,
        following && `${following} ${following === 1 ? 'follows a collection and stays as it is' : 'follow a collection and stay as they are'}.`].filter(Boolean).join(' ') || undefined,
      undo: () => void undo(accepted, () => `Undid the change to ${defaultName(change.kind)} in ${name} / ${harness}`) });
  };
  const copy = async ({ machine, harness }: (typeof columns)[number], from: { label: string; assignment: HarnessAssignment }) => {
    const name = nameOf(machine), shown = own(data.assignments, machine)!, before = harnessOf(shown.assignment, harness);
    const snapshot = await save(machine, { replace: { [harness]: from.assignment }, changes: [] }, { expected: { revision: shown.revision } });
    if (!snapshot) return;
    const accepted = [{ machine, name, changes: 1, snapshot, previous: { replace: { [harness]: before }, changes: [] } }];
    toastUndo([machine], { title: `Copied the Assignment of ${from.label} to ${name} / ${harness}`,
      undo: () => void undo(accepted, () => `Undid the copy to ${name} / ${harness}`) });
  };
  const columnBulk = (c: (typeof columns)[number], enabled: boolean) => void bulk(items, [c], enabled, n => `${verb(enabled)} ${plural(n, 'item')} in ${nameOf(c.machine)} / ${c.harness}`);
  const followsIn = (item: ItemView) => columns.some(c => stateOf(item, c.machine, c.harness).setBy.length > 0);
  // Harnesses by Machine, so a change never reaches one that wasn't named: several columns are usually out of view.
  const places = (cells: typeof columns) => [...new Set(cells.map(c => c.machine))].map(machine => {
    const names = cells.filter(c => c.machine === machine).map(c => c.harness), all = groups.find(g => g.machine.key === machine)!.harnesses;
    return `${nameOf(machine)} / ${names.length > 3 && names.length === all.length ? `all ${all.length} Harnesses` : names.join(', ')}`;
  }).join('; ');
  const rowColumns = (item: ItemView) => columns.filter(c => available(item, c.machine) && !readOnly(c.machine));
  const rowBulk = (item: ItemView, enabled: boolean | null) => void bulk([item], columns, enabled,
    (_, cells) => `${verb(enabled)} ${splitItem(item.item).name}${enabled === null ? followsIn(item) ? ' to its collections or the default' : ' to the default' : ''} in ${places(cells)}`);
  // A row only looks locked once that takes long: otherwise each toggle would draw all of them again.
  const saves = () => columns.some(c => pending.has(c.machine));
  // All that a row and its cells read.
  const shownIn = (item: ItemView) => JSON.stringify([item, isAimed(item) && [aimed, highlighted], slow && saves(),
    groups.map(({ machine, harnesses, collapsed }) => [machine.key, machine.name, collapsed, machine.readOnly, available(item, machine.key), harnesses.map(harness => {
      const { new_skills_default, new_rules_default } = harnessOf(assignment(machine.key), harness);
      return [harness, new_skills_default, new_rules_default, stateOf(item, machine.key, harness)];
    })])]);
  const setsCollections = (machine: string) => Object.values(assignment(machine).harnesses).some(h => Object.keys(h.collections ?? {}).length > 0);
  const anySet = selected.some(machine => setsCollections(machine.key));
  const saving = [...pending.keys()].flatMap(machine => data.members.filter(m => m.key === machine).map(m => m.name));
  const columnLabel = ({ machine, harness }: (typeof columns)[number]) => {
    const kind = instanceKind({ name: harness, kind: kindOf(machine, harness) });
    return kind ? `${harness}, ${toolName(kind)}` : harness;
  };
  // Arrow keys go from cell to cell, past those with nothing to press. Up from the first row goes back to the search.
  const gridKey = (event: KeyboardEvent<HTMLTableElement>) => {
    const from = (event.target as HTMLElement).closest('td'), row = from?.parentElement;
    const [down, right] = ({ ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] } as Record<string, [number, number]>)[event.key] ?? [0, 0];
    if (!from || !row || !(down || right) || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
    event.preventDefault();
    const rows = [...row.parentElement!.children];
    let y = rows.indexOf(row), x = from.cellIndex, cell: Element | undefined;
    do { y += down; x += right; cell = rows[y]?.children[x]; } while (cell && !cell.querySelector(control));
    if (cell) cell.querySelector<HTMLElement>(control)!.focus();
    else if (down < 0) searchInput.current?.focus();
  };
  return <>
    <Panel>
    {copyTarget && <CopyAssignment collections={data.held} refused={collectionsRefused(member(copyTarget.machine))} target={{ ...copyTarget, label: `${nameOf(copyTarget.machine)} / ${copyTarget.harness}`, assignment: harnessOf(assignment(copyTarget.machine), copyTarget.harness) }}
      sources={data.members.flatMap(machine => activeHarnesses(machine).filter(harness => machine.key !== copyTarget.machine || harness !== copyTarget.harness)
        .map(harness => ({ machine: machine.key, harness, label: `${machine.name} / ${harness}`, assignment: harnessOf(assignment(machine.key), harness),
          note: machine.local || machine.connected ? undefined : `As ${machine.name} last reported it, ${ago(machine.lastContact).toLowerCase()}.` })))}
      items={data.items} close={() => setCopyTarget(undefined)} copy={from => { setCopyTarget(undefined); void copy(copyTarget, from); }} />}
    {impactDialog}
    {historyOpen && <AssignmentHistory revision={revision} linked={linked} changed={() => void refresh()} close={() => setHistoryOpen(false)} />}

    <PanelToolbar>
      <Input ref={searchInput} type="search" aria-label="Search items" aria-keyshortcuts="/" placeholder={terms.search} value={search} onChange={event => setSearch(event.target.value)} className="h-8 w-52"
        onKeyDown={event => {
          const first = event.key === 'ArrowDown' && [...document.querySelectorAll('#assignment-items tr[data-item]')].map(row => row.querySelector<HTMLElement>(`td :is(${control})`)).find(Boolean);
          if (first) { event.preventDefault(); first.focus(); }
        }} />
      <NativeSelect aria-label="Item kind" value={kindFilter} onChange={event => setKindFilter(event.target.value)}>
        <option value="all">All</option><option value="skill">Skills</option><option value="rule">Rules</option>
      </NativeSelect>
      {linked && <DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" className="bg-card" />}>Machines ({selected.length})<ChevronDown data-icon="inline-end" /></DropdownMenuTrigger>
        <DropdownMenuContent><DropdownMenuGroup>
          <DropdownMenuItem onClick={() => setMachines(null)}>All Machines</DropdownMenuItem>
          <DropdownMenuItem onClick={() => setMachines([here])}>Only this Machine</DropdownMenuItem>
        </DropdownMenuGroup><DropdownMenuSeparator /><DropdownMenuGroup>{data.members.map(machine => <DropdownMenuCheckboxItem key={machine.key}
          checked={machines === null || machines.includes(machine.key)} closeOnClick={false}
          onCheckedChange={checked => setMachines(old => {
            const current = old ?? data.members.map(m => m.key);
            return checked ? [...current, machine.key] : current.filter(id => id !== machine.key);
          })}>{machine.name}</DropdownMenuCheckboxItem>)}</DropdownMenuGroup></DropdownMenuContent>
      </DropdownMenu>}
      <Button variant="outline" className="bg-card" onClick={() => setHistoryOpen(true)}><History data-icon="inline-start" />History</Button>
      {/* A fixed slot: saving must not wrap the toolbar and move the table. */}
      <span role="status" className="inline-flex size-4 shrink-0">{saving.length > 0 && <><LoaderCircle aria-hidden className="size-4 animate-spin" /><span className="sr-only">Saving Assignment for {saving.join(', ')}…</span></>}</span>
      <div className="ml-auto flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch by="toggle" enabled /><CheckboxSwatch by="toggle" enabled={false} />{terms.explicit}</span>
        {anySet && <span className="inline-flex items-center gap-1.5"><CheckboxSwatch by="collection" enabled /><CheckboxSwatch by="collection" enabled={false} />{terms.followed}</span>}
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch by="default" enabled /><CheckboxSwatch by="default" enabled={false} />{terms.inherited}</span>
      </div>
    </PanelToolbar>
    <span id="default-hint" className="sr-only">{defaultHint}</span>
    {groups.length > 0 && <div ref={fitted.table} className="overflow-hidden [&_[data-slot=table-container]]:max-h-(--table-height) [&_[data-slot=table-frame]]:before:bottom-(--scrollbar-x)! [&_[data-slot=table-frame]]:after:right-(--scrollbar-y)! [&_[data-slot=table-frame]]:after:bottom-(--scrollbar-x)! [&_[data-slot=table-container]]:scroll-pt-[4.5rem]"><Table aria-label="Assignment matrix" stickyFirstColumn onKeyDown={gridKey}>
      <TableHeader><TableRow className="bg-muted hover:bg-muted">
        <TableHead rowSpan={2} scope="col" className="sticky top-0 left-0 z-30! min-w-48 bg-muted pb-2.5 align-bottom shadow-[inset_0_-1px_0_var(--color-border)] md:min-w-64">Skill / Rule</TableHead>
        {groups.map(({ machine, harnesses, collapsed }) => <TableHead key={machine.key} scope="colgroup" colSpan={collapsed ? 1 : harnesses.length}
          aria-label={[machine.name, machine.local && 'This Machine', !machine.connected && 'Offline', machine.connected && machine.readOnly && 'Read-only'].filter(Boolean).join(', ')} className={cn(headEdge, 'top-0 pl-1 text-sm text-foreground')}><div className="flex items-center gap-1.5">
          <Button size="icon-xs" variant="ghost" className="text-muted-foreground aria-expanded:bg-transparent aria-expanded:text-muted-foreground aria-expanded:hover:bg-muted" aria-expanded={!collapsed} aria-label={`${machine.name} Harnesses`}
            onClick={() => setCollapsed(old => collapsed ? old.filter(id => id !== machine.key) : [...old, machine.key])}>
            <ChevronRight className={cn('transition-transform', !collapsed && 'rotate-90')} /></Button>
          {machine.name}{machine.local && <Badge variant="brand">This Machine</Badge>}
          {machine.readOnly && <Tooltip><TooltipTrigger render={<span tabIndex={0} aria-description={machine.readOnly} className="inline-flex items-center gap-1.5 rounded-sm text-xs font-normal text-muted-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring" />}>
            {machine.connected ? <><Lock aria-hidden className="size-3" />Read-only</> : <><span aria-hidden className="size-2 rounded-full border-[1.5px] border-muted-foreground" />Offline · {ago(machine.lastContact).toLowerCase()}</>}
          </TooltipTrigger><TooltipContent className="max-w-64">{machine.readOnly}</TooltipContent></Tooltip>}
        </div></TableHead>)}
      </TableRow><TableRow className="bg-muted hover:bg-muted">
        {segments(c => <TableHead key={`${c.machine}/${c.harness}`} scope="col" aria-label={columnLabel(c)} className={cn(headEdge, 'top-9 h-8 min-w-28 first:pl-2 text-xs font-normal text-muted-foreground')}><div className="flex items-center justify-between gap-1"><span className="inline-flex items-center gap-1">{c.harness}<HarnessKindBadge harness={{ name: c.harness, kind: kindOf(c.machine, c.harness) }} /></span><Actions label={`Actions for ${nameOf(c.machine)} / ${c.harness}`} actions={[
          { label: `Turn on the ${shownItems} shown`, run: () => columnBulk(c, true) },
          { label: `Turn off the ${shownItems} shown`, run: () => columnBulk(c, false) },
          { label: 'Copy Assignment from…', run: () => setCopyTarget(c) },
        ]} locked={pending.has(c.machine)} dim={slow && pending.has(c.machine)} disabled={!!readOnly(c.machine) || !items.some(item => available(item, c.machine))} /></div></TableHead>,
        g => <TableHead key={`${g.machine.key}/collapsed`} scope="col" className={cn(headEdge, 'top-9 h-8 text-xs font-normal text-muted-foreground')}>{harnessCount(g.harnesses.length)}</TableHead>)}
      </TableRow></TableHeader>
      <TableBody id="assignment-items">
        {(['skill', 'rule'] as const).map(kind => <TableRow key={kind} className={cn('bg-muted/40 hover:bg-muted/40', kind === 'rule' && 'border-b-2')}>
          <TableHead scope="row" aria-label={`Default for new ${kind === 'skill' ? 'Skills' : 'Rules'}`} className="sticky left-0 z-10 h-auto bg-muted py-2 font-normal whitespace-normal"><div className="flex items-center gap-1">
            <span className="text-sm">Default for new {kind === 'skill' ? 'Skills' : 'Rules'}</span>
            <Tooltip><TooltipTrigger render={<Button size="icon-xs" variant="ghost" className="text-muted-foreground" aria-label={`About the default for new ${kind}s`} />}><Info /></TooltipTrigger>
              <TooltipContent className="max-w-64">{defaultHint}</TooltipContent></Tooltip></div></TableHead>
          {segments(c => <TableCell key={`${c.machine}/${c.harness}`} className="border-l"><div className="flex min-h-8 items-center gap-1"><label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center">
            <Switch.Root className={cn('inline-flex h-[18px] w-8 shrink-0 cursor-pointer items-center rounded-full bg-control-border p-0.5 transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring data-checked:bg-foreground/75', readOnly(c.machine) ? 'cursor-not-allowed opacity-65' : slow && pending.has(c.machine) && 'cursor-not-allowed opacity-50')}
              checked={defaultOf(c, kind === 'skill' ? 'new_skills_default' : 'new_rules_default')}
              readOnly={pending.has(c.machine) || !!readOnly(c.machine)} aria-disabled={pending.has(c.machine) || !!readOnly(c.machine) || undefined} aria-label={`Default for new ${kind}s in ${nameOf(c.machine)} / ${c.harness}`} aria-describedby="default-hint"
              onCheckedChange={enabled => void setDefault(c, kind, enabled)}>
              <Switch.Thumb className="size-3.5 rounded-full bg-card shadow-sm transition-transform data-checked:translate-x-3.5" /></Switch.Root></label><span className="size-6 shrink-0" /></div></TableCell>,
          g => <TableCell key={`${g.machine.key}/collapsed`} className="border-l" />)}
        </TableRow>)}
        <Rows actions={{ set: setItem, bulk: rowBulk, saving: saves }} rows={items.map(item => ({ id: item.id ?? item.item, shows: shownIn(item), render: act => <TableRow data-item data-item-id={item.id ?? undefined}>
          <TableHead scope="row" aria-label={`${splitItem(item.item).name}, ${splitItem(item.item).kind === 'skill' ? 'Skill' : 'Rule'}`} className="sticky left-0 z-10 h-14 min-w-60 max-w-80 bg-background py-2 pr-9 font-normal whitespace-normal">
            <div className="flex flex-wrap items-center gap-2"><span className="text-sm font-medium" title={item.id ?? undefined}>{splitItem(item.item).name}</span><KindBadge kind={splitItem(item.item).kind} />
              <span className="absolute top-1/2 right-2 -translate-y-1/2"><Actions label={`Actions for ${item.item}`} actions={[
                { label: 'Turn on', run: () => act.bulk(item, true) },
                { label: 'Turn off', run: () => act.bulk(item, false) },
                { label: followsIn(item) ? 'Use its collections or the default' : 'Use the default', run: () => act.bulk(item, null) },
              ]} where={places(rowColumns(item))} locked={act.saving} dim={slow && saves()} disabled={!columns.some(c => available(item, c.machine) && !readOnly(c.machine))} /></span>
              {item.draft === 'deleted' ? <Badge variant="info">Deleted in Draft</Badge> : itemStateLabel(item) && <Badge variant="info">{itemStateLabel(item)}</Badge>}
              {/* Takes its space beside the kind alone, so a toggle that mixes the row doesn't widen the column. After a state badge it would wrap and leave a gap. */}
              {new Set(columns.map(c => stateOf(item, c.machine, c.harness).enabled)).size > 1
                ? <Tooltip disableHoverablePopup><TooltipTrigger render={<Badge variant="secondary" tabIndex={0} aria-description={mixedHint} />}>Mixed</TooltipTrigger><TooltipContent className="pointer-events-none">{mixedHint}</TooltipContent></Tooltip>
                : columns.length > 1 && item.draft !== 'deleted' && !itemStateLabel(item) && <Badge aria-hidden variant="secondary" className="invisible">Mixed</Badge>}</div>
            {item.description && <p dir="auto" className="mt-1 line-clamp-2 text-xs text-muted-foreground" title={item.description}>{item.description}</p>}
          </TableHead>
          {segments(c => cell(item, c.machine, c.harness, act), g => {
            const on = g.harnesses.filter(harness => stateOf(item, g.machine.key, harness).enabled).length;
            return <TableCell key={`${g.machine.key}/collapsed`} className="border-l text-xs text-muted-foreground tabular-nums">
              <span aria-hidden>{on}/{g.harnesses.length}</span><span className="sr-only">On in {on} of {harnessCount(g.harnesses.length)}</span></TableCell>;
          })}
        </TableRow> }))} />
      </TableBody>
    </Table></div>}
    {!items.length && <Nothing className="rounded-none border-0" title={search || kindFilter !== 'all' ? 'No matching items' : 'No Skills or Rules'}>
      {search || kindFilter !== 'all' ? 'Change the search or kind filter to see more items.' : "Add a Skill or Rule to get started."}</Nothing>}
    {!groups.length && <Nothing className="rounded-none border-0" title={selected.length ? 'No Harnesses' : 'No Machines selected'}>
      {selected.length ? 'No Harnesses reported. Check the Machine configuration in Settings.' : 'Choose Machines above to show their Harnesses.'}</Nothing>}
    {/* Below the table: these come later, and must not push the checkboxes down under the pointer. */}
    <div ref={fitted.below}>
      {data.collections.problem && setsCollections(here) && <div className="border-t p-2"><Notice tone="warning" title="Collections can't be read">Items that follow one are shown as if it weren't set, and this Machine's Harnesses aren't updated until <code className="font-mono">collections.toml</code> is fixed. See Collections.</Notice></div>}
      {error && <div className="border-t p-2"><ErrorNotice title="Could not refresh the Assignment" error={error} read={{ loading, refresh }} /></div>}
    </div>
    </Panel>
  </>;
}
