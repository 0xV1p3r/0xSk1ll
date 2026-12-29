import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronRight, History, Info, LoaderCircle, Lock, MoreHorizontal, RotateCcw } from 'lucide-react';
import { Switch } from '@base-ui/react/switch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { NativeSelect } from '@/components/ui/native-select';
import { Input } from '@/components/ui/input';
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuCheckboxItem, DropdownMenuSeparator } from '@/components/ui/dropdown-menu';
import { Checkbox } from '@/components/ui/checkbox';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { AssignmentHistory } from './AssignmentHistory';
import { CopyAssignment } from './CopyAssignment';
import { api } from './api';
import { ago, cellState, harnessOf, itemStateLabel, mergeAssignments, own, plural, searchScore, splitItem, terms } from './model';
import { defaultName, matrixCheckbox, toastUndo, useAssignmentWrites, type Edit, type Shown } from './assignments';
import { here, membersOf, type Member } from './machines';
import { useResource } from './hooks';
import { toast } from './toast';
import { cn } from '@/lib/utils';
import { CheckboxSwatch, ErrorNotice, KindBadge, Loading, Nothing, Panel, PanelToolbar } from './shared';
import { HarnessKindBadge, instanceKind, toolName } from './harnessKinds';
import type { CachedAssignmentSnapshot, HarnessAssignment, ItemView, StatusView, ToggleChange } from './types';

type Data = { members: Member[]; items: ItemView[]; assignments: Record<string, Shown> };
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
// This Machine's own Assignment, and what each linked one last said about its. All of it comes from the Daemon here, so it shows whoever is away.
function useMatrix(revision: number, latestStatus: { current: StatusView }) {
  const load = useCallback(async (): Promise<Data> => {
    const [peers, items, own] = await Promise.all([api.peers(), api.items(), api.assignment()]);
    const members = membersOf(latestStatus.current, peers).filter(member => member.local || member.assignment);
    return { members, items: inventory(items, members), assignments: Object.fromEntries(members.map(({ key, name, assignment }) => {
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
const defaultHint = 'Only affects items added later. Items here now stay on or off as they are, and are marked as set here.';
// Sticky header cells leave the collapsed table borders behind, so they draw their own edges.
const headEdge = 'sticky z-20 bg-muted shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border)]';
type MatrixProps = { revision: number; status: StatusView; target?: { item: string; harness: string } };
type Accepted = { machine: string; name: string; changes: number; previous: Edit; snapshot: CachedAssignmentSnapshot };
// Stays focusable while a Machine saves (`locked`), so the focus comes back to it after its action.
function Actions({ label, actions, disabled = false, locked }: { label: string; actions: { label: string; run: () => void }[]; disabled?: boolean; locked: boolean }) {
  return <DropdownMenu onOpenChange={(open, details) => { if (open && locked) details.cancel(); }}>
    <DropdownMenuTrigger render={<Button size="icon-xs" variant="ghost" className="aria-disabled:cursor-not-allowed aria-disabled:opacity-50" aria-label={label} disabled={disabled} aria-disabled={disabled || locked || undefined} />}><MoreHorizontal /></DropdownMenuTrigger>
    <DropdownMenuContent><DropdownMenuGroup>{actions.map(action =>
      <DropdownMenuItem key={action.label} onClick={action.run}>{action.label}</DropdownMenuItem>)}</DropdownMenuGroup></DropdownMenuContent>
  </DropdownMenu>;
}
export function Matrix({ revision, status, target }: MatrixProps) {
  const [search, setSearch] = useState('');
  const [kindFilter, setKindFilter] = useState('all');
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
  const { data, error, loading, refresh, accept } = useMatrix(revision, latestStatus);
  const { pending, write, assignment } = useAssignmentWrites({ assignments: data?.assignments, accept, refresh });
  const [copyTarget, setCopyTarget] = useState<{ machine: string; harness: string }>();
  const [historyOpen, setHistoryOpen] = useState(false);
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
  const linked = data.members.length > 1;
  const selected = data.members.filter(machine => !linked || machines === null || machines.includes(machine.key));
  const member = (machine: string) => data.members.find(m => m.key === machine)!;
  const nameOf = (machine: string) => member(machine).name;
  // Assignment keys keep settings for disabled or removed Harnesses. The report lists which ones are active.
  const reportedHarnesses = (machine: Member) => machine.local ? status.report.harnesses : machine.report?.harnesses ?? [];
  const activeHarnesses = (machine: Member) => reportedHarnesses(machine).map(h => h.name).sort();
  // A column's kind, as its Machine reports it: an instance's shows as a badge.
  const kindOf = (machine: string, harness: string) => reportedHarnesses(member(machine)).find(h => h.name === harness)?.kind ?? null;
  const groups = selected.map(machine => ({ machine, harnesses: activeHarnesses(machine), collapsed: collapsed.includes(machine.key) })).filter(g => g.harnesses.length);
  const columns = groups.flatMap(({ machine, harnesses, collapsed }) => collapsed ? [] : harnesses.map(harness => ({ machine: machine.key, harness })));
  const readOnly = (machine: string) => member(machine).readOnly;
  // A collapsed Machine keeps one summary column so it can be expanded.
  const segments = <T,>(column: (c: (typeof columns)[number]) => T, summary: (g: (typeof groups)[number]) => T) =>
    groups.flatMap(g => g.collapsed ? [summary(g)] : g.harnesses.map(harness => column({ machine: g.machine.key, harness })));
  const expectedFor = (machine: string) => ({ revision: own(data.assignments, machine)!.revision });
  const reportedName = (item: ItemView, machine: string) => member(machine).report?.items.find(entry => entry.id === item.id)?.item;
  // Settings go by Item ID, so an item in the Baseline can be set for a Machine before it gets there.
  const available = (item: ItemView, machine: string) =>
    item.id != null && (item.in_baseline || !!reportedName(item, machine) || machine === here);
  const cell = (item: ItemView, machine: string, harness: string) => {
    const state = cellState(assignment(machine), harness, item.item, item.id);
    const defaults = harnessOf(assignment(machine), harness);
    const differs = state.explicit && state.enabled !== defaults[splitItem(item.item).kind === 'skill' ? 'new_skills_default' : 'new_rules_default'];
    const localOnly = !available(item, machine), locked = readOnly(machine), disabled = localOnly || !!locked, where = `${nameOf(machine)} / ${harness}`;
    const { kind, name } = splitItem(reportedName(item, machine) ?? item.item);
    const reason = item.id == null ? 'This item uses the Harness default until it has an Item ID.' : localOnly ? `${state.explicit ? terms.explicit : terms.inherited}. ${itemStateLabel(item) ?? 'Not on this Machine'}. ${nameOf(machine)} has no report of the item yet.`
      : locked ? `${state.explicit ? terms.explicit : terms.inherited}. ${locked}`
      : state.explicit ? `${terms.explicit}, ${differs ? 'unlike' : 'same as'} the Harness default. Use the reset button to go back to the default.`
        : `${terms.inherited} of this Harness. Toggle to set it here.`;
    const note = differs ? 'Differs from the Harness default.' : undefined;
    const focused = target?.item === item.item && target.harness === harness && machine === here;
    return <TableCell key={`${machine}/${harness}`} data-highlighted={focused && highlighted || undefined} className={cn('border-l', focused && highlighted && 'bg-info/15 ring-2 ring-info ring-inset')}><div className="flex min-h-8 items-center justify-center gap-1">
      <Tooltip disableHoverablePopup><TooltipTrigger render={<label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center rounded-sm has-aria-disabled:cursor-not-allowed focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        tabIndex={disabled ? 0 : undefined} role={disabled ? 'group' : undefined}
        aria-label={disabled ? `${item.item} in ${where}, ${localOnly ? 'unavailable' : 'read-only'}` : undefined} aria-description={disabled ? reason : undefined} />}>
        <Checkbox ref={focused ? destination : undefined} className={matrixCheckbox(state.explicit, state.enabled)} checked={state.enabled} disabled={disabled}
          aria-label={`${item.item} in ${where}, ${state.explicit ? 'set here' : 'uses default'}`}
          aria-description={disabled ? reason : note}
          onCheckedChange={enabled => void write(machine, { changes: [{ harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled }] }, { expected: expectedFor(machine), when: 'queue' })} />
      </TooltipTrigger><TooltipContent className="pointer-events-none max-w-64">{reason}</TooltipContent></Tooltip>
      <span className="inline-flex size-6 shrink-0 items-center justify-center">{state.explicit && !disabled && <Tooltip disableHoverablePopup><TooltipTrigger render={<Button size="icon-xs" variant="ghost"
        aria-label={`Use default for ${item.item} in ${where}`}
        onClick={event => {
          // This button goes away with the explicit value.
          event.currentTarget.closest('td')?.querySelector<HTMLElement>('[role=checkbox]')?.focus();
          void write(machine, { changes: [{ harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled: null }] }, { expected: expectedFor(machine), when: 'queue' });
        }} />}>
        <RotateCcw /></TooltipTrigger><TooltipContent className="pointer-events-none">Use the Harness default</TooltipContent></Tooltip>}</span>
    </div></TableCell>;
  };
  // Puts back what `accepted` replaced, from any screen. Each Machine whose Assignment changed since refuses it.
  const undo = async (accepted: Accepted[], title: (changes: number) => string) => {
    const results = await Promise.all(accepted.map(async result => {
      let conflict = false;
      const restored = !!await write(result.machine, result.previous, { expected: { revision: result.snapshot.revision }, when: 'idle', onConflict: () => { conflict = true; } });
      return { ...result, restored, conflict };
    }));
    const kept = results.filter(result => result.conflict), restored = results.filter(result => result.restored);
    if (kept.length === results.length) { toast({ title: 'Undo is no longer available', description: 'Something else changed the Assignment since.' }); return; }
    // Every failed write has already said so.
    if (!restored.length) return;
    const failed = restored.length + kept.length < results.length;
    toast({ title: title(restored.reduce((sum, result) => sum + result.changes, 0)), tone: !failed && !kept.length ? 'default' : 'destructive',
      description: [failed && 'Some changes could not be undone.',
        kept.length > 0 && `${kept.map(result => result.name).join(', ')} changed since, so nothing was undone there.`].filter(Boolean).join(' ') || undefined });
  };
  // Writes once per Machine, then announces what each accepted. One that refuses or is gone says so itself and doesn't hold up the others.
  const bulk = async (selected: ItemView[], selectedColumns: typeof columns, enabled: boolean | null, title: (changes: number, machines: number) => string) => {
    const writes = groups.filter(({ machine }) => !machine.readOnly).flatMap(({ machine }) => {
      // The revision check makes the shown values safe to use for skipping no-ops and recording Undo.
      const shown = own(data.assignments, machine.key)!;
      const previous: ToggleChange[] = selectedColumns.filter(c => c.machine === machine.key).flatMap(c =>
        selected.filter(item => available(item, machine.key)).flatMap(item => {
          const { kind, name } = splitItem(reportedName(item, machine.key) ?? item.item);
          const state = cellState(shown.assignment, c.harness, item.item, item.id);
          const before = state.explicit ? state.enabled : null;
          return before === enabled ? [] : [{ harness: c.harness, kind: kind as 'skill' | 'rule', item_id: item.id!, name, enabled: before }];
        }));
      return previous.length ? [{ machine, previous }] : [];
    });
    const skipped = groups.filter(({ machine }) => machine.readOnly && selectedColumns.some(c => c.machine === machine.key)).map(g => g.machine.name);
    const unchanged = skipped.length ? `Skipped ${skipped.join(', ')}, which can't be changed from here now.` : undefined;
    if (!writes.length) { toast({ title: enabled === null ? 'Already on the default' : enabled ? 'Already on' : 'Already off', description: unchanged }); return; }
    const accepted: Accepted[] = (await Promise.all(writes.map(async ({ machine, previous }) => {
      const snapshot = await write(machine.key, { changes: previous.map(change => ({ ...change, enabled })) }, { expected: expectedFor(machine.key) });
      return snapshot ? { machine: machine.key, name: machine.name, changes: previous.length, previous: { changes: previous }, snapshot } : null;
    }))).filter(result => result !== null);
    if (!accepted.length) return;
    toastUndo(accepted.map(result => result.machine), { title: title(accepted.reduce((sum, result) => sum + result.changes, 0), accepted.length), description: unchanged,
      undo: () => void undo(accepted, n => `Undid ${plural(n, 'change')}`) });
  };
  const setDefault = async ({ machine, harness }: (typeof columns)[number], kind: 'skill' | 'rule', enabled: boolean) => {
    const change = { harness, kind: kind === 'skill' ? 'new_skills_default' : 'new_rules_default' } as const, toggles = kind === 'skill' ? 'skills' : 'rules';
    const name = nameOf(machine), before = harnessOf(own(data.assignments, machine)!.assignment, harness);
    const snapshot = await write(machine, { changes: [{ ...change, enabled }] }, { expected: expectedFor(machine) });
    if (!snapshot) return;
    // Items that followed the old default now have it as an explicit value.
    const kept = Object.entries(harnessOf(snapshot.assignment, harness)[toggles]).filter(([id, value]) => value === before[change.kind] && !Object.hasOwn(before[toggles], id)).length;
    const accepted = [{ machine, name, changes: 1, snapshot, previous: { replace: { [harness]: before }, changes: [] } }];
    toastUndo([machine], { title: `${defaultName(change.kind).replace(/^the d/, 'D')} ${enabled ? 'turned on' : 'turned off'} in ${name} / ${harness}`,
      description: kept ? `${plural(kept, kind === 'skill' ? 'existing Skill' : 'existing Rule')} kept ${kept === 1 ? 'its' : 'their'} value, now set here.` : undefined,
      undo: () => void undo(accepted, () => `Undid the change to ${defaultName(change.kind)} in ${name} / ${harness}`) });
  };
  const copy = async ({ machine, harness }: (typeof columns)[number], from: { label: string; assignment: HarnessAssignment }) => {
    const name = nameOf(machine), shown = own(data.assignments, machine)!, before = harnessOf(shown.assignment, harness);
    const snapshot = await write(machine, { replace: { [harness]: from.assignment }, changes: [] }, { expected: { revision: shown.revision } });
    if (!snapshot) return;
    const accepted = [{ machine, name, changes: 1, snapshot, previous: { replace: { [harness]: before }, changes: [] } }];
    toastUndo([machine], { title: `Copied the Assignment of ${from.label} to ${name} / ${harness}`,
      undo: () => void undo(accepted, () => `Undid the copy to ${name} / ${harness}`) });
  };
  const columnBulk = (c: (typeof columns)[number], enabled: boolean) => void bulk(items, [c], enabled, n => `${verb(enabled)} ${plural(n, 'item')} in ${nameOf(c.machine)} / ${c.harness}`);
  const rowBulk = (item: ItemView, enabled: boolean | null) => void bulk([item], columns, enabled,
    (n, machines) => `${verb(enabled)} ${splitItem(item.item).name}${enabled === null ? ' to the default' : ''} in ${harnessCount(n)}${machines > 1 ? ` on ${machines} Machines` : ''}`);
  const saving = [...pending.keys()].flatMap(machine => data.members.filter(m => m.key === machine).map(m => m.name));
  const columnLabel = ({ machine, harness }: (typeof columns)[number]) => {
    const kind = instanceKind({ name: harness, kind: kindOf(machine, harness) });
    return kind ? `${harness}, ${toolName(kind)}` : harness;
  };
  return <>
    <Panel>
    {copyTarget && <CopyAssignment target={{ ...copyTarget, label: `${nameOf(copyTarget.machine)} / ${copyTarget.harness}`, assignment: harnessOf(assignment(copyTarget.machine), copyTarget.harness) }}
      sources={data.members.flatMap(machine => activeHarnesses(machine).filter(harness => machine.key !== copyTarget.machine || harness !== copyTarget.harness)
        .map(harness => ({ machine: machine.key, harness, label: `${machine.name} / ${harness}`, assignment: harnessOf(assignment(machine.key), harness),
          note: machine.local || machine.connected ? undefined : `As ${machine.name} last reported it, ${ago(machine.lastContact).toLowerCase()}.` })))}
      items={data.items} close={() => setCopyTarget(undefined)} copy={from => { setCopyTarget(undefined); void copy(copyTarget, from); }} />}
    {historyOpen && <AssignmentHistory revision={revision} linked={linked} changed={() => void refresh()} close={() => setHistoryOpen(false)} />}

    <PanelToolbar>
      <Input aria-label="Search items" placeholder={terms.search} value={search} onChange={event => setSearch(event.target.value)} className="h-8 w-52" />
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
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch explicit enabled /><CheckboxSwatch explicit enabled={false} />{terms.explicit}</span>
        <span className="inline-flex items-center gap-1.5"><CheckboxSwatch explicit={false} enabled /><CheckboxSwatch explicit={false} enabled={false} />{terms.inherited}</span>
      </div>
    </PanelToolbar>
    <span id="default-hint" className="sr-only">{defaultHint}</span>
    {groups.length > 0 && <div ref={fitted.table} className="overflow-hidden [&_[data-slot=table-container]]:max-h-(--table-height) [&_[data-slot=table-frame]]:before:bottom-(--scrollbar-x)! [&_[data-slot=table-frame]]:after:right-(--scrollbar-y)! [&_[data-slot=table-frame]]:after:bottom-(--scrollbar-x)! [&_[data-slot=table-container]]:scroll-pt-[4.5rem]"><Table aria-label="Assignment matrix" stickyFirstColumn>
      <TableHeader><TableRow className="bg-muted hover:bg-muted">
        <TableHead rowSpan={2} scope="col" className="sticky top-0 left-0 z-30! min-w-48 bg-muted pb-2.5 align-bottom shadow-[inset_0_-1px_0_var(--color-border)] md:min-w-64">Skill / Rule</TableHead>
        {groups.map(({ machine, harnesses, collapsed }) => <TableHead key={machine.key} scope="colgroup" colSpan={collapsed ? 1 : harnesses.length}
          aria-label={[machine.name, machine.local && 'This Machine', !machine.connected && 'Offline', machine.connected && machine.readOnly && 'Read-only'].filter(Boolean).join(', ')} className={cn(headEdge, 'top-0 pl-1 text-sm text-foreground')}><div className="flex items-center gap-1.5">
          <Button size="icon-xs" variant="ghost" className="text-muted-foreground aria-expanded:bg-transparent aria-expanded:text-muted-foreground aria-expanded:hover:bg-muted" aria-expanded={!collapsed} aria-label={`${machine.name} Harnesses`}
            onClick={() => setCollapsed(old => collapsed ? old.filter(id => id !== machine.key) : [...old, machine.key])}>
            <ChevronRight className={cn('transition-transform', !collapsed && 'rotate-90')} /></Button>
          {machine.name}{machine.local && <Badge variant="brand">This Machine</Badge>}
          {machine.readOnly && <Tooltip><TooltipTrigger render={<span tabIndex={0} className="inline-flex items-center gap-1.5 rounded-sm text-xs font-normal text-muted-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring" />}>
            {machine.connected ? <><Lock aria-hidden className="size-3" />Read-only</> : <><span aria-hidden className="size-2 rounded-full border-[1.5px] border-muted-foreground" />Offline · {ago(machine.lastContact).toLowerCase()}</>}
          </TooltipTrigger><TooltipContent className="max-w-64">{machine.readOnly}</TooltipContent></Tooltip>}
        </div></TableHead>)}
      </TableRow><TableRow className="bg-muted hover:bg-muted">
        {segments(c => <TableHead key={`${c.machine}/${c.harness}`} scope="col" aria-label={columnLabel(c)} className={cn(headEdge, 'top-9 h-8 min-w-28 first:pl-2 text-xs font-normal text-muted-foreground')}><div className="flex items-center justify-between gap-1"><span className="inline-flex items-center gap-1">{c.harness}<HarnessKindBadge harness={{ name: c.harness, kind: kindOf(c.machine, c.harness) }} /></span><Actions label={`Actions for ${nameOf(c.machine)} / ${c.harness}`} actions={[
          { label: 'Turn on all visible items', run: () => columnBulk(c, true) },
          { label: 'Turn off all visible items', run: () => columnBulk(c, false) },
          { label: 'Copy Assignment from…', run: () => setCopyTarget(c) },
        ]} locked={pending.has(c.machine)} disabled={!!readOnly(c.machine) || !items.some(item => available(item, c.machine))} /></div></TableHead>,
        g => <TableHead key={`${g.machine.key}/collapsed`} scope="col" className={cn(headEdge, 'top-9 h-8 text-xs font-normal text-muted-foreground')}>{harnessCount(g.harnesses.length)}</TableHead>)}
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
              readOnly={pending.has(c.machine) || !!readOnly(c.machine)} aria-disabled={pending.has(c.machine) || !!readOnly(c.machine) || undefined} aria-label={`Default for new ${kind}s in ${nameOf(c.machine)} / ${c.harness}`} aria-describedby="default-hint"
              onCheckedChange={enabled => void setDefault(c, kind, enabled)}>
              <Switch.Thumb className="size-3.5 rounded-full bg-card shadow-sm transition-transform data-checked:translate-x-3.5" /></Switch.Root></label><span className="size-6 shrink-0" /></div></TableCell>,
          g => <TableCell key={`${g.machine.key}/collapsed`} className="border-l" />)}
        </TableRow>)}
        {items.map(item => <TableRow key={item.id ?? item.item} data-item-id={item.id ?? undefined}>
          <TableHead scope="row" aria-label={`${splitItem(item.item).name}, ${splitItem(item.item).kind === 'skill' ? 'Skill' : 'Rule'}`} className="sticky left-0 z-10 h-14 min-w-60 max-w-80 bg-background py-2 pr-9 font-normal whitespace-normal">
            <div className="flex flex-wrap items-center gap-2"><span className="text-sm font-medium" title={item.id ?? undefined}>{splitItem(item.item).name}</span><KindBadge kind={splitItem(item.item).kind} />
              <span className="absolute top-1/2 right-2 -translate-y-1/2"><Actions label={`Actions for ${item.item}`} actions={[
                { label: 'Turn on in all visible Harnesses', run: () => rowBulk(item, true) },
                { label: 'Turn off in all visible Harnesses', run: () => rowBulk(item, false) },
                { label: 'Use the default everywhere', run: () => rowBulk(item, null) },
              ]} locked={columns.some(c => pending.has(c.machine))} disabled={!columns.some(c => available(item, c.machine) && !readOnly(c.machine))} /></span>
              {item.draft === 'deleted' ? <Badge variant="info">Deleted in Draft</Badge> : itemStateLabel(item) && <Badge variant="info">{itemStateLabel(item)}</Badge>}
              {/* Takes its space beside the kind alone, so a toggle that mixes the row doesn't widen the column. After a state badge it would wrap and leave a gap. */}
              {new Set(columns.map(c => cellState(assignment(c.machine), c.harness, item.item, item.id).enabled)).size > 1
                ? <Tooltip disableHoverablePopup><TooltipTrigger render={<Badge variant="secondary" tabIndex={0} />}>Mixed</TooltipTrigger><TooltipContent className="pointer-events-none">On in some visible Harnesses and off in others.</TooltipContent></Tooltip>
                : columns.length > 1 && item.draft !== 'deleted' && !itemStateLabel(item) && <Badge aria-hidden variant="secondary" className="invisible">Mixed</Badge>}</div>
            {item.description && <p className="mt-1 text-xs text-muted-foreground">{item.description}</p>}
          </TableHead>
          {segments(c => cell(item, c.machine, c.harness), g => {
            const on = g.harnesses.filter(harness => cellState(assignment(g.machine.key), harness, item.item, item.id).enabled).length;
            return <TableCell key={`${g.machine.key}/collapsed`} className="border-l text-center text-xs text-muted-foreground tabular-nums">
              <span aria-hidden>{on}/{g.harnesses.length}</span><span className="sr-only">On in {on} of {harnessCount(g.harnesses.length)}</span></TableCell>;
          })}
        </TableRow>)}
      </TableBody>
    </Table></div>}
    {!items.length && <Nothing className="rounded-none border-0" title={search || kindFilter !== 'all' ? 'No matching items' : 'No Skills or Rules'}>
      {search || kindFilter !== 'all' ? 'Change the search or kind filter to see more items.' : "Add a Skill or Rule to get started."}</Nothing>}
    {!groups.length && <Nothing className="rounded-none border-0" title={selected.length ? 'No Harnesses' : 'No Machines selected'}>
      {selected.length ? 'No Harnesses reported. Check the Machine configuration in Settings.' : 'Choose Machines above to show their Harnesses.'}</Nothing>}
    {/* Below the table: these come later, and must not push the checkboxes down under the pointer. */}
    <div ref={fitted.below}>
      {error && <div className="border-t p-2"><ErrorNotice title="Could not refresh the Assignment" error={error} /></div>}
    </div>
    </Panel>
  </>;
}
