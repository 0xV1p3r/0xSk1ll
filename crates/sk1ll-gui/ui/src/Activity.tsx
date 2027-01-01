import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from 'react';
import { ArchiveRestore, ArrowDownToLine, Cable, CircleAlert, CloudUpload, FileCog, GitCommitHorizontal, History, LayoutGrid, Monitor, SearchX, type LucideIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOptGroup, NativeSelectOption } from '@/components/ui/native-select';
import { cn } from '@/lib/utils';
import { api } from './api';
import { useResource } from './hooks';
import { plural, shortSha, splitItem, time } from './model';
import { ErrorNotice, Loading, Nothing, Panel, PanelToolbar, Pending, SectionTitle } from './shared';
import type { ActivityAction, ActivityEntry, ActivityFailure, ActivityItem, ActivityPage, ActivityQuery, ContentEntry } from './types';

const groups: { name: string; icon: LucideIcon; actions: Partial<Record<ActivityAction, string>> }[] = [
  { name: 'Commits', icon: GitCommitHorizontal, actions: { commit_created: 'Commit created', commits_received: 'Commits received', item_restored: 'Earlier version restored' } },
  { name: 'Assignment', icon: LayoutGrid, actions: { assignment_changed: 'Assignment changed', assignment_restored: 'Assignment restored' } },
  { name: 'Imports', icon: ArrowDownToLine, actions: { import_added: 'Import added', import_updated: 'Import updated', import_removed: 'Import removed', import_forked: 'Import forked' } },
  { name: 'Harnesses', icon: Cable, actions: { harness_added: 'Harness added', harness_changed: 'Harness changed', harness_enabled: 'Harness turned on', harness_disabled: 'Harness turned off', harness_removed: 'Harness removed', harness_renamed: 'Harness renamed' } },
  { name: 'Backup', icon: CloudUpload, actions: { backup_succeeded: 'Backup succeeded', backup_failed: 'Backup failed' } },
  { name: 'Links', icon: Monitor, actions: { link_added: 'Machine linked', link_removed: 'Link removed' } },
  { name: 'Recovered content', icon: ArchiveRestore, actions: { recovery_kept: 'Copy kept', recovery_adopted: 'Copy brought back', recovery_discarded: 'Copy deleted', recovery_exported: 'Copy exported' } },
  { name: 'Machine configuration', icon: FileCog, actions: { config_exported: 'Configuration exported', config_restored: 'Configuration restored' } },
];
const failures: Record<ActivityFailure, string> = {
  unreachable: 'it could not be reached or refused the login', refused: 'it refused the commits', out_of_step: "it has commits this Machine doesn't have",
  unrelated: 'it holds another skills repo', other: 'Settings shows the backup and its state',
};
const pageSize = 50, requestLimit = 500, shownItems = 6;

// The newest `count` entries. Reading them all again also shows what was recorded since.
async function newest(query: ActivityQuery, count: number): Promise<ActivityPage> {
  const page = await api.activity({ ...query, limit: Math.min(count, requestLimit) });
  while (page.next !== undefined && page.entries.length < count) {
    const older = await api.activity({ ...query, before: page.next, limit: Math.min(count - page.entries.length, requestLimit) });
    page.entries.push(...older.entries);
    page.next = older.next;
  }
  return page;
}
// The start of a local day (`YYYY-MM-DD`), `later` days on, in Unix seconds.
function dayStart(day: string, later = 0) {
  const [year, month, date] = day.split('-').map(Number);
  return Math.floor(new Date(year, month - 1, date + later).getTime() / 1000);
}
const dayName = (at: Date) => {
  const now = new Date();
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  const date = at.toLocaleDateString(undefined, { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' });
  return at.toDateString() === now.toDateString() ? `Today, ${date}` : at.toDateString() === yesterday.toDateString() ? `Yesterday, ${date}` : date;
};

const noFilters = { machine: '', item: '', action: '', from: '', to: '' };
// What Activity returns to after another screen; the App holds it.
export type ActivitySession = { filters: typeof noFilters; item: string; count: number; scroll: number };
export const newActivitySession: ActivitySession = { filters: noFilters, item: '', count: pageSize, scroll: 0 };

export function Activity({ revision, entries: library, open, session }: { revision: number; entries?: ContentEntry[]; open: (item: string) => void; session?: RefObject<ActivitySession> }) {
  const localSession = useRef(newActivitySession), memory = session ?? localSession;
  const [filters, setFilters] = useState(memory.current.filters);
  const [item, setItem] = useState(memory.current.item);
  const [count, setCount] = useState(memory.current.count);
  useEffect(() => { memory.current = { ...memory.current, filters, item, count }; }, [memory, filters, item, count]);
  const filter = useCallback((change: Partial<typeof noFilters>) => { setFilters(previous => ({ ...previous, ...change })); setCount(pageSize); }, []);
  const clear = () => { setItem(''); filter(noFilters); };
  // What is typed filters once typing pauses. `skill:` alone names nothing yet.
  useEffect(() => {
    const name = item.trim();
    if (name === filters.item || name.endsWith(':')) return;
    const timer = setTimeout(() => filter({ item: name }), 300);
    return () => clearTimeout(timer);
  }, [item, filters.item, filter]);
  const load = useCallback(async () => ({ filters, count, ...await newest({
    machine: filters.machine || undefined, item: filters.item || undefined, action: filters.action || undefined,
    from: filters.from ? dayStart(filters.from) : undefined, to: filters.to ? dayStart(filters.to, 1) : undefined,
  }, count) }), [filters, count]);
  const entriesRead = useResource(load, revision), { data, error, loading } = entriesRead;
  // Once the entries are there, so the page is long enough to scroll.
  const ready = !!data;
  useLayoutEffect(() => {
    if (!ready) return;
    const save = () => { memory.current = { ...memory.current, scroll: window.scrollY }; };
    const frame = memory.current.scroll > 0 ? requestAnimationFrame(() => window.scrollTo(0, memory.current.scroll)) : 0;
    window.addEventListener('scroll', save, { passive: true });
    return () => { cancelAnimationFrame(frame); window.removeEventListener('scroll', save); };
  }, [memory, ready]);
  // The background reads say nothing: only what the user asked for and doesn't see yet.
  const waiting = loading && !!data && (data.filters !== filters || data.count !== count);
  const filtered = Object.values(filters).some(Boolean) || !!item;

  const days = useMemo(() => {
    const days: { day: string; name: string; entries: ActivityEntry[] }[] = [];
    for (const entry of data?.entries ?? []) {
      const at = new Date(entry.at * 1000), day = at.toDateString();
      if (days.at(-1)?.day !== day) days.push({ day, name: dayName(at), entries: [] });
      days.at(-1)!.entries.push(entry);
    }
    return days;
  }, [data]);
  // An item is found by its Item ID, so an entry links to it under its present name.
  const present = useMemo(() => {
    const found = new Map<string, string>();
    for (const entry of library ?? []) if (entry.item) { found.set(entry.item, entry.item); if (entry.id) found.set(`id ${entry.id}`, entry.item); }
    return found;
  }, [library]);
  const target = ({ item, id }: ActivityItem) => id ? present.get(`id ${id}`) : present.get(item);

  if (!data) return error ? <ErrorNotice title="Could not read the activity" error={error} read={entriesRead} /> : <Loading rows={6} />;
  const offered = groups.map(group => ({ ...group, actions: (Object.entries(group.actions) as [ActivityAction, string][]).filter(([action]) => data.actions.includes(action)) })).filter(group => group.actions.length);
  // The log is empty as a whole, not just for these filters.
  const nothing = !data.actions.length && !filtered;
  return <>
    <ErrorNotice title="Could not read the activity" error={error} read={entriesRead} />
    {nothing ? <Nothing title="No activity yet" icon={History}>Commits, Assignment changes, Imports, Harness settings, backups and links show here from now on.</Nothing> : <Panel label="Activity">
      <PanelToolbar className="items-end gap-x-3">
        <Filter id="activity-machine" label="Machine"><NativeSelect id="activity-machine" className="w-full" value={filters.machine} onChange={event => filter({ machine: event.target.value })}>
          <NativeSelectOption value="">All</NativeSelectOption>
          <NativeSelectOption value={data.machine.id}>{data.machine.name} (this Machine)</NativeSelectOption>
          {data.machines.map(machine => <NativeSelectOption key={machine.id} value={machine.id}>{machine.name}</NativeSelectOption>)}
        </NativeSelect></Filter>
        <Filter id="activity-item" label="Skill or Rule"><Input id="activity-item" type="search" list="activity-items" autoComplete="off" spellCheck={false} placeholder="Full name" value={item} onChange={event => setItem(event.target.value)} />
          <datalist id="activity-items">{[...new Set((library ?? []).filter(entry => entry.item).map(entry => entry.name))].map(name => <option key={name} value={name} />)}</datalist></Filter>
        <Filter id="activity-action" label="Action"><NativeSelect id="activity-action" className="w-full" value={filters.action} onChange={event => filter({ action: event.target.value })}>
          <NativeSelectOption value="">All</NativeSelectOption>
          {offered.map(group => <NativeSelectOptGroup key={group.name} label={group.name}>
            {group.actions.length > 1 && <NativeSelectOption value={group.actions.map(([action]) => action).join(',')}>{group.name}: all</NativeSelectOption>}
            {group.actions.map(([action, label]) => <NativeSelectOption key={action} value={action}>{label}</NativeSelectOption>)}
          </NativeSelectOptGroup>)}
        </NativeSelect></Filter>
        <Filter id="activity-from" label="From"><Input id="activity-from" type="date" max={filters.to || undefined} value={filters.from} onChange={event => filter({ from: event.target.value })} /></Filter>
        <Filter id="activity-to" label="To"><Input id="activity-to" type="date" min={filters.from || undefined} value={filters.to} onChange={event => filter({ to: event.target.value })} /></Filter>
        {filtered && <Button variant="ghost" onClick={clear}>Clear filters</Button>}
      </PanelToolbar>
      <p className="sr-only" role="status">{waiting ? 'Loading activity' : `${plural(data.entries.length, 'entry', 'entries')} shown`}</p>
      <div aria-busy={waiting} className={cn('transition-opacity', waiting && 'opacity-60')}>
        {days.map(({ day, name, entries }) => <section key={day} aria-label={name}>
          <SectionTitle className="border-b bg-muted/40 px-3.5 py-2">{name}</SectionTitle>
          <ul>{entries.map(entry => <Row key={entry.id} entry={entry} target={target} open={open} />)}</ul>
        </section>)}
        {!data.entries.length && <Nothing title="Nothing matches" icon={SearchX} className="m-3.5" action={<Button variant="outline" size="sm" onClick={clear}>Clear filters</Button>}>No recorded activity matches these filters.</Nothing>}
      </div>
      {data.next !== undefined && <div className="flex justify-center px-3.5 py-3"><Button variant="outline" size="sm" aria-disabled={waiting} onClick={() => { if (!waiting) setCount(value => value + pageSize); }}><Pending pending={waiting}>Show more</Pending></Button></div>}
    </Panel>}
  </>;
}

function Filter({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return <div className="flex min-w-36 flex-1 flex-col gap-1 sm:max-w-56"><label htmlFor={id} className="text-xs text-muted-foreground">{label}</label>{children}</div>;
}

function Row({ entry, target, open }: { entry: ActivityEntry; target: (item: ActivityItem) => string | undefined; open: (item: string) => void }) {
  const failed = entry.action === 'backup_failed';
  const Icon = failed ? CircleAlert : groups.find(group => entry.action in group.actions)?.icon ?? History;
  const at = new Date(entry.at * 1000);
  return <li className="flex items-start gap-3 border-b px-3.5 py-2.5 text-sm last:border-b-0">
    <time dateTime={at.toISOString()} title={time(entry.at)} className="w-16 shrink-0 text-xs leading-5 text-muted-foreground tabular-nums">{at.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}</time>
    <Icon aria-hidden className={cn('mt-0.5 size-4 shrink-0', failed ? 'text-destructive' : 'text-muted-foreground')} />
    <div className="min-w-0 flex-1 leading-5 [overflow-wrap:anywhere]">
      {failed && <><Badge variant="destructive">Failed</Badge> </>}<Sentence entry={entry} />
      {!!entry.items?.length && <>: <Items items={entry.items} target={target} open={open} /></>}
    </div>
    {entry.commit && <code className="shrink-0 font-mono text-xs leading-5 text-muted-foreground max-sm:hidden" title="Commit">{shortSha(entry.commit)}</code>}
  </li>;
}

function Sentence({ entry }: { entry: ActivityEntry }) {
  const { count, harnesses = [] } = entry;
  const machine = <Badge variant="secondary"><Monitor aria-hidden />{entry.machine?.name ?? 'a Machine'}</Badge>;
  const harness = <strong className="font-medium">{harnesses.join(', ')}</strong>;
  const into = harnesses.length ? <> in {harness}</> : null;
  const copies = count === undefined ? 'Copies' : plural(count, 'copy', 'copies');
  switch (entry.action) {
    case 'commit_created': return <>Committed</>;
    case 'commits_received': return <>Received {count === undefined ? 'commits' : plural(count, 'commit')} from {entry.machine ? machine : 'the backup'}</>;
    case 'assignment_changed': return entry.machine ? <>{machine} changed the Assignment{into}</> : <>Assignment changed{into}</>;
    case 'assignment_restored': return <>Earlier Assignment restored{into}</>;
    case 'import_added': return <>Import added</>;
    case 'import_updated': return <>Import updated</>;
    case 'import_removed': return <>Import removed</>;
    case 'import_forked': return <>Import forked</>;
    case 'harness_added': return <>Harness {harness} added</>;
    case 'harness_changed': return <>Settings of Harness {harness} changed</>;
    case 'harness_enabled': return <>Harness {harness} turned on</>;
    case 'harness_disabled': return <>Harness {harness} turned off</>;
    case 'harness_removed': return <>Harness {harness} removed</>;
    case 'harness_renamed': return <>Harness <strong className="font-medium">{harnesses[0]}</strong> renamed to <strong className="font-medium">{harnesses[1]}</strong></>;
    case 'backup_succeeded': return count === undefined ? <>The backup works again</> : <>Pushed {plural(count, 'commit')} to the backup</>;
    case 'backup_failed': return <>Could not push to the backup: {failures[entry.failure ?? 'other']}</>;
    case 'link_added': return <>Linked with {machine}</>;
    case 'link_removed': return <>Link with {machine} removed</>;
    case 'recovery_kept': return <>{copies} kept in Recovered content under Conflicts</>;
    case 'recovery_adopted': return <>Brought back from Recovered content</>;
    case 'recovery_discarded': return <>{copies} deleted from Recovered content</>;
    case 'recovery_exported': return <>{copies} exported from Recovered content</>;
    case 'item_restored': return <>Earlier version restored into the Draft</>;
    case 'config_exported': return <>Machine configuration exported</>;
    case 'config_restored': return <>Machine configuration restored</>;
  }
}

function Items({ items, target, open }: { items: ActivityItem[]; target: (item: ActivityItem) => string | undefined; open: (item: string) => void }) {
  const [all, setAll] = useState(false);
  const shown = all ? items : items.slice(0, shownItems);
  return <>{shown.map((item, i) => {
    const { kind, name } = splitItem(item.item);
    const present = target(item);
    // The comma stays with its name when the line wraps.
    return <span key={i}>{i > 0 && ' '}<span className="inline-block max-w-full">{kind !== 'skill' && kind !== 'rule' ? (kind === 'manifest' ? <code className="font-mono text-[13px]">sk1ll.toml</code> : 'another file')
      : present ? <button type="button" title={`Open ${splitItem(present).name} in the Library`} className="rounded-sm text-left font-mono text-[13px] underline decoration-dotted underline-offset-4 outline-none hover:decoration-solid focus-visible:ring-2 focus-visible:ring-ring" onClick={() => open(present)}>{name}</button>
        : <span className="font-mono text-[13px]">{name}</span>}{i < shown.length - 1 && ','}</span></span>;
  })}{items.length > shown.length && <> <Button variant="link" size="sm" className="h-auto p-0" onClick={() => setAll(true)}>and {items.length - shown.length} more</Button></>}</>;
}
