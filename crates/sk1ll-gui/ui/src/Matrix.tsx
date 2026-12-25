import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ChevronDown, ChevronRight, Info, LoaderCircle, MoreHorizontal, RotateCcw } from 'lucide-react';
import { Switch } from '@base-ui/react/switch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { NativeSelect } from '@/components/ui/native-select';
import { Input } from '@/components/ui/input';
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuCheckboxItem, DropdownMenuSeparator } from '@/components/ui/dropdown-menu';
import { Checkbox } from '@/components/ui/checkbox';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { CopyAssignment } from './CopyAssignment';
import { Skeleton } from '@/components/ui/skeleton';
import { api, errorMessage } from './api';
import { cellState, harnessOf, itemStateLabel, mergeAssignments, own, plural, registrationOf, searchScore, splitItem, stamped, terms } from './model';
import type { StampedSnapshot } from './model';
import { defaultName, matrixCheckbox, toastUndo, useAssignmentWrites, warnUnplaced } from './assignments';
import { useResource } from './hooks';
import { toast } from './toast';
import { cn } from '@/lib/utils';
import { CheckboxSwatch, Confirm, ErrorNotice, KindBadge, Loading, Nothing, Panel, PanelToolbar, Pending } from './shared';
import { HarnessKindBadge, instanceKind, toolName } from './harnessKinds';
import type { ItemView, MachineRow, StatusView, ToggleChange } from './types';

const loadFleet = async (status: StatusView) => {
  const [fleet, localItems] = await Promise.all([status.mode === 'standalone' ? Promise.resolve({ baseline: status.report.baseline, machines: [{ id: status.machine_id, status: status.headline, connected: true, joined_at: 0, last_seen: null, scope: undefined, report: status.report, registration: null }] }) : api.fleet(), api.items()]);
  const byId = new Map<string, ItemView>();
  for (const item of localItems) {
    if (item.id == null) continue;
    const previous = byId.get(item.id);
    if (!previous || item.draft !== 'deleted') byId.set(item.id, { ...item, in_baseline: item.in_baseline || !!previous?.in_baseline });
    else if (item.in_baseline) byId.set(item.id, { ...previous, in_baseline: true });
  }
  for (const machine of fleet.machines) {
    for (const { item, id } of machine.report?.items ?? []) {
      if (!byId.has(id)) byId.set(id, { item, id, in_baseline: false, draft: null, unpushed: machine.report!.unpushed.includes(item), description: null });
    }
  }
  const items = [...byId.values(), ...localItems.filter(item => item.id == null)];
  return { fleet, items };
};
type Member = Pick<MachineRow, 'id' | 'registration' | 'joined_at'>;
// Tagged with the registration it was requested for. A reply for another one (the Machine joined again meanwhile) is refused.
async function loadAssignment(machine: Member) {
  const snapshot = await stamped(() => api.assignment(machine.id));
  if (machine.registration && snapshot.registration && snapshot.registration !== machine.registration) throw new Error(`${machine.id} joined the Fleet again meanwhile; refresh to load its Assignment`);
  return { ...snapshot, registration: registrationOf(machine) };
}
const without = (record: Record<string, string>, key: string) => Object.fromEntries(Object.entries(record).filter(([id]) => id !== key));
type Columns = { assignments: Record<string, StampedSnapshot>; failed: Record<string, string> };
// The Fleet and its items load first, then each Machine's Assignment on its own: one that is slow or fails (removed meanwhile, say) leaves the others usable.
function useMatrix({ mode, server_url, machine_id }: StatusView, revision: number, latestStatus: { current: StatusView }) {
  const [columns, setColumns] = useState<Columns>({ assignments: {}, failed: {} });
  const members = useRef(new Map<string, string | null>());
  const reads = useRef(new Map<string, { registration: string | null; again: boolean; done: Promise<void> }>());
  const loads = useRef(0);
  const read = useCallback((machine: Member) => {
    const registration = registrationOf(machine), running = reads.current.get(machine.id);
    // One read at a time, so a slow Machine isn't asked again with every refresh.
    if (running?.registration === registration) { running.again = true; return running.done; }
    const job = { registration, again: false, done: Promise.resolve() };
    reads.current.set(machine.id, job);
    const wanted = () => reads.current.get(machine.id) === job && members.current.get(machine.id) === registration;
    job.done = (async () => {
      do {
        job.again = false;
        try {
          const snapshot = await loadAssignment(machine);
          if (wanted()) setColumns(old => ({ assignments: mergeAssignments(old.assignments, { [machine.id]: snapshot }), failed: without(old.failed, machine.id) }));
        } catch (error) {
          if (wanted()) setColumns(old => ({ ...old, failed: { ...old.failed, [machine.id]: errorMessage(error) } }));
        }
      } while (job.again && wanted());
      if (reads.current.get(machine.id) === job) reads.current.delete(machine.id);
    })();
    return job.done;
  }, []);
  const load = useCallback(async () => {
    const turn = ++loads.current;
    const next = await loadFleet({ ...latestStatus.current, mode, server_url, machine_id });
    // Only the latest load decides who is in the Fleet.
    if (turn !== loads.current) return next;
    const joined = members.current = new Map(next.fleet.machines.map(machine => [machine.id, registrationOf(machine)]));
    // A Machine that left the Fleet, or joined again (a new registration starts its revisions over), keeps no cached snapshot.
    setColumns(old => ({
      assignments: Object.fromEntries(Object.entries(old.assignments).filter(([id, snapshot]) => joined.has(id) && snapshot.registration === joined.get(id))),
      failed: Object.fromEntries(Object.entries(old.failed).filter(([id]) => joined.has(id))),
    }));
    for (const machine of next.fleet.machines) void read(machine);
    return next;
  }, [mode, server_url, machine_id, latestStatus, read]);
  const { data: base, error, loading, refresh: refreshFleet } = useResource(load, revision);
  const data = useMemo(() => base && { ...base, failed: columns.failed, assignments: Object.fromEntries(base.fleet.machines.flatMap(machine => {
    const snapshot = own(columns.assignments, machine.id);
    return snapshot && snapshot.registration === registrationOf(machine) ? [[machine.id, snapshot]] : [];
  })) as Columns['assignments'] }, [base, columns]);
  const accept = useCallback((machine: string, snapshot: StampedSnapshot) => setColumns(old => own(old.assignments, machine)?.registration === snapshot.registration
    ? { ...old, assignments: mergeAssignments(old.assignments, { [machine]: snapshot }) } : old), []);
  const refresh = useCallback(async () => {
    await refreshFleet();
    await Promise.all([...reads.current.values()].map(running => running.done));
  }, [refreshFleet]);
  return { data, error, loading, refresh, read, accept };
}
// Limits the table to what is left of the window, so its horizontal scrollbar stays in view.
function useFittedTable() {
  // The table comes and goes with the chosen Machines.
  const [frame, table] = useState<HTMLDivElement | null>(null), below = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = frame?.querySelector<HTMLElement>('[data-slot=table-container]');
    if (!frame || !container) return;
    const fit = () => {
      // The page's bottom padding and the Panel's border.
      const room = window.innerHeight - frame.getBoundingClientRect().top - window.scrollY - 18;
      frame.style.setProperty('--table-height', `${Math.max(160, Math.min(224, room), room - (below.current?.offsetHeight ?? 0))}px`);
      // The edge shadows end where the scrollbars start.
      frame.style.setProperty('--scrollbar-x', `${container.offsetHeight - container.clientHeight}px`);
      frame.style.setProperty('--scrollbar-y', `${container.offsetWidth - container.clientWidth}px`);
    };
    fit();
    window.addEventListener('resize', fit);
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(fit);
    for (const element of [document.body, container, below.current]) if (element) observer?.observe(element);
    return () => { window.removeEventListener('resize', fit); observer?.disconnect(); };
  }, [frame]);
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
const defaultHint = 'Changing a default for new Skills or Rules applies to items added later. Existing items keep their current value as an explicit Assignment.';
// Sticky header cells leave the collapsed table borders behind, so they draw their own edges.
const headEdge = 'sticky z-20 bg-muted shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border)]';
const authorityOf = ({ mode, server_url, machine_id }: StatusView) => JSON.stringify([mode, server_url, machine_id]);
type MatrixProps = { revision: number; status: StatusView; openLog?: () => void; target?: { item: string; harness: string } };
export function Matrix(props: MatrixProps) {
  // Revisions and optimistic writes belong to one assignment authority.
  return <AuthorityMatrix key={authorityOf(props.status)} {...props} />;
}
type Accepted = { machine: string; registration: string | null; changes: number; previous: ToggleChange[]; snapshot: StampedSnapshot };
// Stays focusable while a Machine saves (`locked`), so the focus comes back to it after its action.
function Actions({ label, actions, disabled = false, locked }: { label: string; actions: { label: string; run: () => void }[]; disabled?: boolean; locked: boolean }) {
  return <DropdownMenu onOpenChange={(open, details) => { if (open && locked) details.cancel(); }}>
    <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="aria-disabled:cursor-not-allowed aria-disabled:opacity-50" aria-label={label} disabled={disabled} aria-disabled={disabled || locked || undefined} />}><MoreHorizontal /></DropdownMenuTrigger>
    <DropdownMenuContent className="w-max"><DropdownMenuGroup>{actions.map(action =>
      <DropdownMenuItem key={action.label} onClick={action.run}>{action.label}</DropdownMenuItem>)}</DropdownMenuGroup></DropdownMenuContent>
  </DropdownMenu>;
}
function AuthorityMatrix({ revision, status, target, openLog }: MatrixProps) {
  const [search, setSearch] = useState('');
  const [kindFilter, setKindFilter] = useState('all');
  const [machines, setMachines] = useState<string[] | null>(() => readIds('assignment-matrix-machines'));
  const [collapsed, setCollapsed] = useState<string[]>(() => readIds('assignment-matrix-collapsed') ?? []);
  useEffect(() => saveIds('assignment-matrix-machines', machines), [machines]);
  useEffect(() => saveIds('assignment-matrix-collapsed', collapsed), [collapsed]);
  useEffect(() => {
    if (!target) return;
    setSearch(''); setKindFilter('all');
    setMachines(old => old === null || old.includes(status.machine_id) ? old : [...old, status.machine_id]);
    setCollapsed(old => old.includes(status.machine_id) ? old.filter(id => id !== status.machine_id) : old);
  }, [target, status.machine_id]);
  const destination = useRef<HTMLButtonElement>(null);
  const visited = useRef<typeof target>(undefined);
  const [highlighted, setHighlighted] = useState(false);
  const standalone = status.mode === 'standalone';
  const latestStatus = useRef(status);
  useEffect(() => { latestStatus.current = status; }, [status]);
  const { data, error, loading, refresh, read, accept } = useMatrix(status, revision, latestStatus);
  const { pending, write, assignment } = useAssignmentWrites({ assignments: data?.assignments, accept, refresh });
  const [copyTarget, setCopyTarget] = useState<{ id: string; snapshot: StampedSnapshot }>();
  const [retrying, setRetrying] = useState<ReadonlySet<string>>(new Set());
  const retry = async (machine: Member) => {
    setRetrying(old => new Set(old).add(machine.id));
    await read(machine);
    setRetrying(old => { const next = new Set(old); next.delete(machine.id); return next; });
  };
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
  const fitted = useFittedTable();
  if (!data) return <><ErrorNotice error={error} />{loading && <Loading />}</>;
  const items = data.items.filter(i => ['skill', 'rule'].includes(splitItem(i.item).kind)
    && (kindFilter === 'all' || splitItem(i.item).kind === kindFilter)
    && searchScore(search, splitItem(i.item).name, i.description) > 0);
  const selected = data.fleet.machines.filter(machine => standalone || machines === null || machines.includes(machine.id));
  // Assignment keys keep settings for disabled or removed Harnesses. The report lists which ones are active.
  const reportedHarnesses = (machine: MachineRow) => machine.id === status.machine_id ? status.report.harnesses : machine.report?.harnesses ?? [];
  const activeHarnesses = (machine: MachineRow) => reportedHarnesses(machine).map(h => h.name).sort();
  // A column's kind, as its Machine reports it: an instance's shows as a badge.
  const kindOf = (machine: string, harness: string) => reportedHarnesses(data.fleet.machines.find(m => m.id === machine)!).find(h => h.name === harness)?.kind ?? null;
  // Nothing reads or writes an Assignment that isn't loaded. While it loads, its columns are placeholders; if that failed, there is only its error.
  const groups = selected.map(machine => ({ machine, loaded: !!own(data.assignments, machine.id), failed: !own(data.assignments, machine.id) && Object.hasOwn(data.failed, machine.id), harnesses: activeHarnesses(machine),
    collapsed: collapsed.includes(machine.id), offline: !machine.connected || machine.status === 'offline' })).filter(g => g.harnesses.length || g.failed);
  const copyHarnesses = (machine: MachineRow) => {
    const harnesses = own(data.assignments, machine.id)?.assignment.harnesses ?? {};
    return activeHarnesses(machine).filter(harness => Object.hasOwn(harnesses, harness));
  };
  const offline = new Set(groups.filter(g => g.offline).map(g => g.machine.id));
  const columns = groups.flatMap(({ machine, harnesses, collapsed, loaded }) => collapsed || !loaded ? [] : harnesses.map(harness => ({ machine: machine.id, harness })));
  // A collapsed or failed Machine keeps one summary column so it can be expanded or retried.
  const segments = <T,>(column: (c: (typeof columns)[number]) => T, summary: (g: (typeof groups)[number]) => T, waiting: (c: (typeof columns)[number]) => T = column) =>
    groups.flatMap(g => g.collapsed || g.failed ? [summary(g)] : g.harnesses.map(harness => (g.loaded ? column : waiting)({ machine: g.machine.id, harness })));
  const expectedFor = (machine: string) => {
    const registration = data.fleet.machines.find(row => row.id === machine)?.registration;
    return { revision: own(data.assignments, machine)!.revision, ...(registration && { registration }) };
  };
  const reportedName = (item: ItemView, machine: string) =>
    data.fleet.machines.find(row => row.id === machine)?.report?.items?.find(entry => entry.id === item.id)?.item;
  const available = (item: ItemView, machine: string) =>
    item.id != null && (item.in_baseline || !!reportedName(item, machine) || machine === status.machine_id);
  const cell = (item: ItemView, machine: string, harness: string) => {
    const state = cellState(assignment(machine), harness, item.item, item.id);
    const defaults = harnessOf(assignment(machine), harness);
    const differs = state.explicit && state.enabled !== defaults[splitItem(item.item).kind === 'skill' ? 'new_skills_default' : 'new_rules_default'];
    const localOnly = !available(item, machine);
    const { kind, name } = splitItem(reportedName(item, machine) ?? item.item);
    const later = offline.has(machine) ? ` Applies when ${machine} reconnects.` : '';
    const reason = item.id == null ? 'This item uses the Harness default until it has an Item ID.' : localOnly ? `${state.explicit ? `${terms.explicit} Assignment` : terms.inheritedLong}. ${itemStateLabel(item)}. This Machine has no report of the item yet.`
      : state.explicit ? `${terms.explicit} Assignment, ${differs ? 'overriding' : 'same as'} the Harness default. Use the reset button to inherit the default.${later}`
        : `${terms.inheritedLong}. Toggle to set an explicit Assignment.${later}`;
    const note = [differs && 'Overrides the Harness default.', later.trim()].filter(Boolean).join(' ');
    const focused = target?.item === item.item && target.harness === harness && machine === status.machine_id;
    return <TableCell key={`${machine}/${harness}`} data-highlighted={focused && highlighted || undefined} className={cn('border-l', focused && highlighted && 'bg-info/15 ring-2 ring-info ring-inset')}><div className="flex min-h-8 items-center justify-center gap-1">
      <Tooltip disableHoverablePopup><TooltipTrigger render={<label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center rounded-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        tabIndex={localOnly ? 0 : undefined} role={localOnly ? 'group' : undefined}
        aria-label={localOnly ? `${item.item} in ${machine} / ${harness}, unavailable` : undefined} aria-description={localOnly ? reason : undefined} />}>
        <Checkbox ref={focused ? destination : undefined} className={matrixCheckbox(state.explicit, state.enabled)} checked={state.enabled} disabled={localOnly}
          aria-label={`${item.item} in ${machine} / ${harness}, ${state.explicit ? 'explicit' : 'inherited'}`}
          aria-description={localOnly ? reason : note || undefined}
          onCheckedChange={enabled => void write(machine, [{ harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled }], { expected: expectedFor(machine), when: 'queue' })} />
      </TooltipTrigger><TooltipContent className="pointer-events-none max-w-64">{reason}</TooltipContent></Tooltip>
      <span className="inline-flex size-6 shrink-0 items-center justify-center">{state.explicit && !localOnly && <Tooltip disableHoverablePopup><TooltipTrigger render={<Button size="icon-xs" variant="ghost"
        aria-label={`Use default for ${item.item} in ${machine} / ${harness}`}
        onClick={event => {
          // This button goes away with the explicit value.
          event.currentTarget.closest('td')?.querySelector<HTMLElement>('[role=checkbox]')?.focus();
          void write(machine, [{ harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled: null }], { expected: expectedFor(machine), when: 'queue' });
        }} />}>
        <RotateCcw /></TooltipTrigger><TooltipContent className="pointer-events-none">Inherit the Harness default</TooltipContent></Tooltip>}</span>
    </div></TableCell>;
  };
  // Puts back what `accepted` replaced, from any screen. The authority refuses each Machine whose Assignment or registration changed since.
  const undo = async (accepted: Accepted[], title: (changes: number) => string) => {
    const unavailable = () => { toast({ title: 'Undo is no longer available', description: 'The Assignment or the Fleet changed since this update.' }); };
    // Revisions belong to one authority, and the Machine may have joined another Fleet meanwhile.
    try { if (authorityOf(await api.status()) !== authorityOf(status)) { unavailable(); return; } } catch (e) { toast({ title: "Couldn't undo the change", description: errorMessage(e), tone: 'destructive' }); return; }
    const results = await Promise.all(accepted.map(async result => {
      let conflict = false;
      const expected = { revision: result.snapshot.revision, ...result.registration && { registration: result.registration } };
      const restored = !!await write(result.machine, result.previous, { expected, when: 'idle', onConflict: () => { conflict = true; } });
      return { ...result, restored, conflict };
    }));
    const kept = results.filter(result => result.conflict).length, restored = results.filter(result => result.restored);
    if (kept === results.length) { unavailable(); return; }
    // Every failed write has already said so.
    if (!restored.length) return;
    const failed = restored.length + kept < results.length;
    toast({ title: title(restored.reduce((sum, result) => sum + result.changes, 0)), tone: !failed && !kept ? 'default' : 'destructive',
      description: [failed && 'Some Assignments could not be restored.',
        kept && `${plural(kept, 'Machine')} changed since this update and kept the current Assignment.`].filter(Boolean).join(' ') || undefined });
  };
  // Writes once per Machine, then announces what the Server accepted.
  const bulk = async (selected: ItemView[], selectedColumns: typeof columns, enabled: boolean | null, title: (changes: number, machines: number) => string, skipped: string[] = []) => {
    const writes = groups.filter(g => g.loaded).flatMap(({ machine }) => {
      // The revision check makes the shown values safe to use for skipping no-ops and recording Undo.
      const shown = own(data.assignments, machine.id)!;
      const previous: ToggleChange[] = selectedColumns.filter(c => c.machine === machine.id).flatMap(c =>
        selected.filter(item => available(item, machine.id)).flatMap(item => {
          const { kind, name } = splitItem(reportedName(item, machine.id) ?? item.item);
          const state = cellState(shown.assignment, c.harness, item.item, item.id);
          const before = state.explicit ? state.enabled : null;
          return before === enabled ? [] : [{ harness: c.harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled: before }];
        }));
      return previous.length ? [{ machine, previous }] : [];
    });
    const unloaded = skipped.length ? `Skipped ${skipped.join(', ')}, not loaded yet.` : undefined;
    if (!writes.length) { toast({ title: enabled === null ? 'Already on the default' : enabled ? 'Already enabled' : 'Already disabled', description: unloaded }); return; }
    const accepted: Accepted[] = (await Promise.all(writes.map(async ({ machine, previous }) => {
      const snapshot = await write(machine.id, previous.map(change => ({ ...change, enabled })), { expected: expectedFor(machine.id) });
      return snapshot ? { machine: machine.id, registration: registrationOf(machine), changes: previous.length, previous, snapshot } : null;
    }))).filter(result => result !== null);
    if (!accepted.length) return;
    const done = accepted.map(result => result.machine), later = done.filter(machine => offline.has(machine));
    toastUndo(done, { title: title(accepted.reduce((sum, result) => sum + result.changes, 0), done.length),
      description: [later.length && `Applies when ${later.join(', ')} ${later.length === 1 ? 'reconnects' : 'reconnect'}.`, unloaded].filter(Boolean).join(' ') || undefined,
      undo: () => void undo(accepted, n => `Restored ${plural(n, 'Assignment')}`) });
  };
  const setDefault = async ({ machine, harness }: (typeof columns)[number], kind: 'skill' | 'rule', enabled: boolean) => {
    const change = { harness, kind: kind === 'skill' ? 'new_skills_default' : 'new_rules_default' } as const, toggles = kind === 'skill' ? 'skills' : 'rules';
    const before = harnessOf(own(data.assignments, machine)!.assignment, harness);
    const snapshot = await write(machine, [{ ...change, enabled }], { expected: expectedFor(machine) });
    if (!snapshot) return;
    // Items that followed the old default now have it as an explicit value.
    const kept = Object.entries(harnessOf(snapshot.assignment, harness)[toggles]).flatMap(([id, value]) => value === before[change.kind] && !Object.hasOwn(before[toggles], id) ? [id] : []);
    const title = `${defaultName(change.kind)} ${enabled ? 'turned on' : 'turned off'} in ${machine} / ${harness}`;
    const nameOf = (id: string) => { const item = data.items.find(entry => entry.id === id); return item && splitItem(reportedName(item, machine) ?? item.item).name; };
    const accepted = [{ machine, registration: snapshot.registration ?? null, changes: 1, snapshot,
      // The default first: while the items are still explicit, changing it gives them no new values.
      previous: [{ ...change, enabled: before[change.kind] }, ...kept.map(id => ({ harness, kind, item_id: id, name: nameOf(id), enabled: null }))] }];
    toastUndo([machine], { title: title.replace(/^the d/, 'D'),
      description: [kept.length && `${plural(kept.length, kind === 'skill' ? 'existing Skill' : 'existing Rule')} kept ${kept.length === 1 ? 'its' : 'their'} value as explicit.`,
        offline.has(machine) && `Applies when ${machine} reconnects.`].filter(Boolean).join(' ') || undefined,
      undo: () => void undo(accepted, () => `Restored ${defaultName(change.kind)} in ${machine} / ${harness}`) });
  };
  const columnBulk = (c: (typeof columns)[number], enabled: boolean) => void bulk(items, [c], enabled, n => `${verb(enabled)} ${plural(n, 'item')} in ${c.machine} / ${c.harness}`);
  const rowBulk = (item: ItemView, enabled: boolean | null) => void bulk([item], columns, enabled,
    (n, machines) => `${verb(enabled)} ${splitItem(item.item).name}${enabled === null ? ' to the default' : ''} in ${harnessCount(n)}${machines > 1 ? ` on ${machines} Machines` : ''}`,
    groups.filter(g => !g.loaded).map(g => g.machine.id));
  const saving = [...pending.keys()];
  const columnLabel = ({ machine, harness }: (typeof columns)[number]) => {
    const kind = instanceKind({ name: harness, kind: kindOf(machine, harness) });
    return kind ? `${harness}, ${toolName(kind)}` : harness;
  };
  const waitingCell = (c: (typeof columns)[number]) => <TableCell key={`${c.machine}/${c.harness}`} className="border-l"><div className="flex min-h-8 items-center justify-center gap-1">
    <span className="inline-flex min-w-8 justify-center"><Skeleton className="size-[22px]" /></span><span className="size-6 shrink-0" /></div></TableCell>;
  return <>
    <Panel>
    {copyTarget && <CopyAssignment target={copyTarget.id}
      expected={{ revision: copyTarget.snapshot.revision, registration: copyTarget.snapshot.registration }}
      targetHarnesses={data.fleet.machines.filter(machine => machine.id === copyTarget.id).flatMap(copyHarnesses)}
      sources={data.fleet.machines.flatMap(machine => {
        const snapshot = own(data.assignments, machine.id);
        return machine.id !== copyTarget.id && snapshot ? [{ id: machine.id, harnesses: copyHarnesses(machine) }] : [];
      })}
      close={() => setCopyTarget(undefined)}
      refreshed={refresh}
      copied={update => {
        setCopyTarget(undefined);
        const machine = data.fleet.machines.find(row => row.id === copyTarget.id);
        if (machine) void retry(machine);
        warnUnplaced(copyTarget.id, update);
        toast({ title: `Copied Assignment to ${copyTarget.id}`,
          description: `${plural(update.entries.length, 'change')}. Undo individual changes in the Assignment log.`,
          action: openLog && { label: 'View log', run: openLog } });
      }} />}

    <PanelToolbar>
      <Input aria-label="Search items" placeholder={terms.search} value={search} onChange={event => setSearch(event.target.value)} className="h-8 w-52" />
      <NativeSelect aria-label="Item kind" value={kindFilter} onChange={event => setKindFilter(event.target.value)}>
        <option value="all">All</option><option value="skill">Skills</option><option value="rule">Rules</option>
      </NativeSelect>
      {!standalone && <DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" className="bg-card" />}>Machines ({selected.length})<ChevronDown data-icon="inline-end" /></DropdownMenuTrigger>
        <DropdownMenuContent><DropdownMenuGroup>
          <DropdownMenuItem onClick={() => setMachines(null)}>All Machines</DropdownMenuItem>
          <DropdownMenuItem onClick={() => setMachines([status.machine_id])}>Only this Machine</DropdownMenuItem>
        </DropdownMenuGroup><DropdownMenuSeparator /><DropdownMenuGroup>{data.fleet.machines.map(machine => <DropdownMenuCheckboxItem key={machine.id}
          checked={standalone || machines === null || machines.includes(machine.id)} closeOnClick={false}
          onCheckedChange={checked => setMachines(old => {
            const current = old ?? data.fleet.machines.map(m => m.id);
            return checked ? [...current, machine.id] : current.filter(id => id !== machine.id);
          })}>{machine.id}</DropdownMenuCheckboxItem>)}</DropdownMenuGroup></DropdownMenuContent>
      </DropdownMenu>}
      {/* A fixed slot: saving must not wrap the toolbar and move the table. */}
      <span role="status" className="inline-flex size-4 shrink-0">{saving.length > 0 && <><LoaderCircle aria-hidden className="size-4 animate-spin" /><span className="sr-only">Saving Assignment for {saving.join(', ')}…</span></>}</span>
      <div className="ml-auto flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch explicit enabled /><CheckboxSwatch explicit enabled={false} />{terms.explicit}</span>
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch explicit={false} enabled /><CheckboxSwatch explicit={false} enabled={false} />{terms.inheritedLong}</span>
      </div>
    </PanelToolbar>
    <span id="default-hint" className="sr-only">{defaultHint}</span>
    {groups.length > 0 && <div ref={fitted.table} className="overflow-hidden [&_[data-slot=table-container]]:max-h-(--table-height) [&_[data-slot=table-frame]]:before:bottom-(--scrollbar-x)! [&_[data-slot=table-frame]]:after:right-(--scrollbar-y)! [&_[data-slot=table-frame]]:after:bottom-(--scrollbar-x)! [&_[data-slot=table-container]]:scroll-pt-[4.5rem]"><Table aria-label="Assignment matrix" stickyFirstColumn>
      <TableHeader><TableRow className="bg-muted hover:bg-muted">
        <TableHead rowSpan={2} scope="col" className="sticky top-0 left-0 z-30! min-w-48 bg-muted pb-2.5 align-bottom shadow-[inset_0_-1px_0_var(--color-border)] md:min-w-64">Skill / Rule</TableHead>
        {groups.map(g => <TableHead key={g.machine.id} scope="colgroup" colSpan={g.collapsed || g.failed ? 1 : g.harnesses.length}
          aria-label={[g.machine.id, g.machine.id === status.machine_id && 'This Machine', g.offline && 'Offline', !g.loaded && !g.failed && 'Loading'].filter(Boolean).join(', ')} className={cn(headEdge, 'top-0 pl-1 text-sm text-foreground')}><div className="flex items-center gap-1.5">
          {!g.failed ? <Button size="icon-xs" variant="ghost" className="text-muted-foreground aria-expanded:bg-transparent aria-expanded:text-muted-foreground aria-expanded:hover:bg-muted" aria-expanded={!g.collapsed} aria-label={`${g.machine.id} Harnesses`}
            onClick={() => setCollapsed(old => g.collapsed ? old.filter(id => id !== g.machine.id) : [...old, g.machine.id])}>
            <ChevronRight className={cn('transition-transform', !g.collapsed && 'rotate-90')} /></Button> : <span aria-hidden className="size-6" />}
          {g.machine.id}{g.machine.id === status.machine_id && <Badge variant="brand">This Machine</Badge>}
          {!standalone && g.loaded && data.fleet.machines.length > 1 &&
            (g.machine.id === status.machine_id || data.fleet.machines.find(machine => machine.id === status.machine_id)?.scope !== 'self') &&
            <Actions label={`Actions for ${g.machine.id}`} locked={pending.has(g.machine.id)} actions={[{ label: 'Copy Assignment from…', run: () => {
              const snapshot = own(data.assignments, g.machine.id);
              if (snapshot) setCopyTarget({ id: g.machine.id, snapshot });
            } }]} />}
          {!g.loaded && !g.failed && <LoaderCircle aria-hidden className="mx-1 size-4 animate-spin text-muted-foreground" />}
          {g.offline && <span className="inline-flex items-center gap-1.5 text-xs font-normal text-muted-foreground"><span aria-hidden className="size-2 rounded-full border-[1.5px] border-muted-foreground" />Offline</span>}
        </div></TableHead>)}
      </TableRow><TableRow className="bg-muted hover:bg-muted">
        {segments(c => <TableHead key={`${c.machine}/${c.harness}`} scope="col" aria-label={columnLabel(c)} className={cn(headEdge, 'top-9 h-8 min-w-28 first:pl-2 text-xs font-normal text-muted-foreground')}><div className="flex items-center justify-between gap-1"><span className="inline-flex items-center gap-1">{c.harness}<HarnessKindBadge harness={{ name: c.harness, kind: kindOf(c.machine, c.harness) }} /></span><Actions label={`Actions for ${c.machine} / ${c.harness}`} actions={[
          { label: 'Enable all visible items', run: () => columnBulk(c, true) },
          { label: 'Disable all visible items', run: () => columnBulk(c, false) },
        ]} locked={pending.has(c.machine)} disabled={!own(data.assignments, c.machine) || !items.some(item => available(item, c.machine))} /></div></TableHead>,
        g => !g.failed ? <TableHead key={`${g.machine.id}/collapsed`} scope="col" className={cn(headEdge, 'top-9 h-8 text-xs font-normal text-muted-foreground')}>{harnessCount(g.harnesses.length)}</TableHead>
          : <TableHead key={`${g.machine.id}/unavailable`} scope="col" className={cn(headEdge, 'top-9 h-auto min-w-56 py-1.5 text-xs font-normal whitespace-normal')}>
            <div role="alert" className="flex items-start justify-between gap-2"><span className="min-w-0 break-words text-destructive-foreground">Assignment not loaded: {own(data.failed, g.machine.id)}</span>
              <Button size="xs" variant="outline" className="shrink-0" disabled={retrying.has(g.machine.id)} aria-label={`Retry loading the Assignment of ${g.machine.id}`}
                onClick={() => void retry(g.machine)}><Pending pending={retrying.has(g.machine.id)}>Retry</Pending></Button></div></TableHead>)}
      </TableRow></TableHeader>
      <TableBody>
        {(['skill', 'rule'] as const).map(kind => <TableRow key={kind} className={cn('bg-muted/40 hover:bg-muted/40', kind === 'rule' && 'border-b-2')}>
          <TableHead scope="row" aria-label={`Default for new ${kind === 'skill' ? 'Skills' : 'Rules'}`} className="sticky left-0 z-10 h-auto bg-muted py-2 font-normal whitespace-normal"><div className="flex items-center gap-1">
            <span className="text-sm">Default for new {kind === 'skill' ? 'Skills' : 'Rules'}</span>
            <Tooltip><TooltipTrigger render={<Button size="icon-xs" variant="ghost" className="text-muted-foreground" aria-label={`About the default for new ${kind}s`} />}><Info /></TooltipTrigger>
              <TooltipContent className="max-w-64">{defaultHint}</TooltipContent></Tooltip></div></TableHead>
          {segments(c => <TableCell key={`${c.machine}/${c.harness}`} className="border-l"><div className="flex min-h-8 items-center justify-center gap-1"><label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center has-aria-disabled:cursor-not-allowed">
            <Switch.Root className="inline-flex h-[18px] w-8 shrink-0 cursor-pointer items-center rounded-full bg-control-border p-0.5 transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring data-checked:bg-foreground/75 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
              checked={harnessOf(assignment(c.machine), c.harness)[kind === 'skill' ? 'new_skills_default' : 'new_rules_default']}
              readOnly={pending.has(c.machine)} aria-disabled={pending.has(c.machine) || undefined} aria-label={`Default for new ${kind}s in ${c.machine} / ${c.harness}`} aria-describedby="default-hint"
              onCheckedChange={enabled => void setDefault(c, kind, enabled)}>
              <Switch.Thumb className="size-3.5 rounded-full bg-card shadow-sm transition-transform data-checked:translate-x-3.5" /></Switch.Root></label><span className="size-6 shrink-0" /></div></TableCell>,
          g => <TableCell key={`${g.machine.id}/${g.failed ? 'unavailable' : 'collapsed'}`} className="border-l" />, waitingCell)}
        </TableRow>)}
        {items.map(item => <TableRow key={item.id ?? item.item} data-item-id={item.id ?? undefined}>
          <TableHead scope="row" aria-label={`${splitItem(item.item).name}, ${splitItem(item.item).kind === 'skill' ? 'Skill' : 'Rule'}`} className="sticky left-0 z-10 h-14 min-w-60 max-w-80 bg-background py-2 pr-9 font-normal whitespace-normal">
            <div className="flex flex-wrap items-center gap-2"><span className="text-sm font-medium" title={item.id ?? undefined}>{splitItem(item.item).name}</span><KindBadge kind={splitItem(item.item).kind} />
              <span className="absolute top-1/2 right-2 -translate-y-1/2"><Actions label={`Actions for ${item.item}`} actions={[
                { label: 'Enable in all visible Harnesses', run: () => rowBulk(item, true) },
                { label: 'Disable in all visible Harnesses', run: () => rowBulk(item, false) },
                { label: 'Reset all to default', run: () => rowBulk(item, null) },
              ]} locked={columns.some(c => pending.has(c.machine))} disabled={!columns.some(c => available(item, c.machine))} /></span>
              {item.draft === 'deleted' ? <Badge variant="info">Deleted in Draft</Badge> : itemStateLabel(item) && <Badge variant="info">{itemStateLabel(item)}</Badge>}
              {/* Always takes its space, so a toggle that mixes the row doesn't widen the column or wrap the name. */}
              {new Set(columns.map(c => cellState(assignment(c.machine), c.harness, item.item, item.id).enabled)).size > 1
                ? <Tooltip disableHoverablePopup><TooltipTrigger render={<Badge variant="secondary" tabIndex={0} />}>Mixed</TooltipTrigger><TooltipContent className="pointer-events-none">Enabled in some visible Harnesses and disabled in others.</TooltipContent></Tooltip>
                : columns.length > 1 && <Badge aria-hidden variant="secondary" className="invisible">Mixed</Badge>}</div>
            {item.description && <p className="mt-1 text-xs text-muted-foreground">{item.description}</p>}
          </TableHead>
          {segments(c => cell(item, c.machine, c.harness), g => {
            if (!g.loaded) return <TableCell key={`${g.machine.id}/${g.failed ? 'unavailable' : 'collapsed'}`} className="border-l text-center">{!g.failed && <Skeleton className="mx-auto h-4 w-8" />}</TableCell>;
            const on = g.harnesses.filter(harness => cellState(assignment(g.machine.id), harness, item.item, item.id).enabled).length;
            return <TableCell key={`${g.machine.id}/collapsed`} className="border-l text-center text-xs text-muted-foreground tabular-nums">
              <span aria-hidden>{on}/{g.harnesses.length}</span><span className="sr-only">Enabled in {on} of {harnessCount(g.harnesses.length)}</span></TableCell>;
          }, waitingCell)}
        </TableRow>)}
      </TableBody>
    </Table></div>}
    {!items.length && <Nothing className="rounded-none border-0" title={search || kindFilter !== 'all' ? 'No matching items' : 'No Skills or Rules'}>
      {search || kindFilter !== 'all' ? 'Change the search or kind filter to see more items.' : "Add a Skill or Rule to this Machine's Draft to get started."}</Nothing>}
    {!groups.length && <Nothing className="rounded-none border-0" title={selected.length ? 'No Harnesses' : 'No Machines selected'}>
      {selected.length ? 'No Harnesses reported. Check the Machine configuration in Settings.' : 'Choose Machines above to show their Harnesses.'}</Nothing>}
    {/* Below the table: these come later, and must not push the checkboxes down under the pointer. */}
    <div ref={fitted.below}>
      {/* A failed refresh keeps the last snapshot usable; a first load that failed shows in the Machine's column. */}
      {(error || Object.keys(data.failed).some(id => own(data.assignments, id))) && <div className="flex flex-col gap-2 border-t p-2">
        <ErrorNotice title="Could not refresh the Fleet" error={error} />
        {Object.entries(data.failed).filter(([id]) => own(data.assignments, id)).map(([id, message]) =>
          <ErrorNotice key={id} title="Could not refresh Assignment" error={`${id}: ${message}`} />)}</div>}
      {!standalone && <OrphanToggles revision={revision} machine={data.fleet.machines.find(row => row.id === status.machine_id)} changed={() => void refresh()} />}
    </div>
    </Panel>
  </>;
}


function OrphanToggles({ revision, machine, changed }: { revision: number; machine?: MachineRow; changed: () => void }) {
  const resource = useResource(api.orphans, revision);
  const orphans = resource.data?.orphans ?? [];
  if (orphans.length === 0) return resource.error ? <ErrorNotice error={resource.error} /> : null;
  const self = machine?.scope === 'self';
  const clearable = self ? orphans.filter(orphan => orphan.machine === machine.id) : orphans;
  return <PanelToolbar className="border-t border-b-0">
    <span className="text-sm">{orphans.length} {orphans.length === 1 ? 'toggle' : 'toggles'} for items that no longer exist</span>
    {clearable.length > 0 && <Confirm label="Clear" failure="Orphan toggles not cleared" title="Clear orphan toggles?"
      description={self ? 'Clear these orphan toggles for this Machine.' : 'Clear these orphan toggles across the Fleet.'}
      body={<div className="max-h-64 overflow-auto"><Table aria-label="Orphan toggles">
        <TableHeader><TableRow><TableHead>Item</TableHead><TableHead>Machine</TableHead><TableHead>Harness</TableHead></TableRow></TableHeader>
        <TableBody>{clearable.map(orphan => <TableRow key={JSON.stringify([orphan.machine, orphan.harness, orphan.kind, orphan.item_id])}>
          <TableCell title={orphan.item_id}>{orphan.name ?? orphan.item_id} <KindBadge kind={orphan.kind} /></TableCell>
          <TableCell>{orphan.machine}</TableCell><TableCell>{orphan.harness}</TableCell>
        </TableRow>)}</TableBody>
      </Table></div>}
      confirmLabel="Clear" triggerVariant="outline" action={() => api.pruneOrphans()}
      onDone={() => { void resource.refresh(); changed(); }} />}
  </PanelToolbar>;
}
