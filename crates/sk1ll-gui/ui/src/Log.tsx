import { useCallback, useEffect, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { toast } from './toast';
import { api } from './api';
import { useResource } from './hooks';
import { terms, time } from './model';
import type { FleetView, LogCause, LogEntry } from './types';
import { Confirm, KindBadge, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, When } from './shared';


const causeLabel = (cause: LogCause) => cause.type === 'undo' ? `Undo of #${cause.entry}` : ({ change: 'Changed', orphan_pruned: 'Orphan cleared', harness_renamed: 'Harness renamed', default_materialized: 'Default applied', machine_removed: 'Machine removed', harness_added: 'Harness added' })[cause.type];
const subject = (entry: LogEntry) => `${entry.item_id === null ? `the ${entry.kind.replaceAll('_', ' ')}` : entry.name ?? entry.item_id} in ${entry.machine} / ${entry.harness}`;
const toggleLabel = (value: boolean | null) => value === null ? 'Default' : value ? 'On' : 'Off';
export function Log({ revision, fleet, changed }: { fleet: FleetView | undefined; revision: number; changed: () => void }) {
  const log = useRef<HTMLDivElement>(null);
  const restoreFocus = useRef(false);
  const [filters, setFilters] = useState({ machine: '', harness: '', author: '', item: '' });
  const { machine, harness, author, item } = filters;
  const filtering = Object.values(filters).some(Boolean);
  const [before, setBefore] = useState<number>();
  const [pages, setPages] = useState<(number | undefined)[]>([]);
  const [search, setSearch] = useState(item);
  // Committing the search resets paging, so a cursor taken from older results is never reused.
  useEffect(() => { if (item === search) return; const timer = setTimeout(() => { setSearch(item); setBefore(undefined); setPages([]); }, 250); return () => clearTimeout(timer); }, [item, search]);
  const settling = item !== search;
  const updateFilters = (next: typeof filters) => { setFilters(next); setBefore(undefined); setPages([]); };
  const query = JSON.stringify([before, machine, harness, author, search]);
  const load = useCallback(async () => ({ query, entries: await api.log({ before, limit: 50, machine, harness, author, item: search }) }), [query, before, machine, harness, author, search]);
  const facets = useResource(api.logFacets, revision);
  const { data: page, error, loading, refresh } = useResource(load, revision);
  // Entries another filter or page asked for stay up while the next ones load, but not once those failed.
  const failed = !!error && page?.query !== query;
  const data = failed ? undefined : page?.entries;
  // The Server logs nothing when the value was already the one Undo sets.
  const nothingChanged = useRef(false);
  const removed = (machine: string) => !!fleet && !fleet.machines.some(row => row.id === machine);
  useEffect(() => {
    if (restoreFocus.current && document.activeElement === document.body) {
      (log.current?.querySelector<HTMLElement>('[role="region"]') ?? log.current)?.focus();
      restoreFocus.current = false;
    }
  }, [data]);
  return <>
    {error && <Notice tone="destructive" title={failed ? 'Could not load these log entries' : 'Could not refresh the Assignment log'}
      action={<Button variant="outline" size="sm" disabled={loading} onClick={() => void refresh()}><Pending pending={loading}>Retry</Pending></Button>}>{error}</Notice>}
    <Panel label="Assignment log" className="@container/log"><PanelToolbar><Input className="min-w-36 flex-1 basis-36" aria-label="Search items" placeholder={terms.search} value={item} onChange={e => setFilters({ ...filters, item: e.target.value })} />{(['machine', 'harness', 'author'] as const).map(key => <NativeSelect key={key} aria-label={`Filter by ${key}`} value={filters[key]} onChange={e => updateFilters({ ...filters, [key]: e.target.value })}>
      <NativeSelectOption value="">All {key === 'machine' ? 'Machines' : key === 'harness' ? 'Harnesses' : 'Authors'}</NativeSelectOption>{[...new Set([...(!facets.error && facets.data ? facets.data[({ machine: 'machines', harness: 'harnesses', author: 'authors' } as const)[key]] : data?.map(entry => entry[key]) ?? []), ...(filters[key] ? [filters[key]] : [])])].sort().map(value => <NativeSelectOption key={value} value={value}>{value}</NativeSelectOption>)}</NativeSelect>)}
      </PanelToolbar>
    {loading && !data && !failed && <Loading />}
    <div ref={log} tabIndex={-1} role={!data?.length ? 'region' : undefined} aria-label={!data?.length ? 'Assignment log' : undefined} className="outline-none">{data?.length === 0 && filtering ? <Nothing title="No entries match these filters"><Button variant="outline" size="sm" onClick={() => updateFilters({ machine: '', harness: '', author: '', item: '' })}>Clear filters</Button></Nothing> : data?.length === 0 ? <Nothing title="No log entries">{before === undefined ? 'Assignment changes will appear here.' : 'There are no older entries.'}</Nothing> : data && <Table aria-label="Assignment log">
      <TableHeader><TableRow>{['Time', 'Assignment', 'Change', 'Cause', 'Author'].map(label =>
        <TableHead key={label} className={label === 'Author' ? 'hidden @min-[760px]/log:table-cell' : undefined}>{label}</TableHead>)}<TableHead><span className="sr-only">Actions</span></TableHead></TableRow></TableHeader>
      <TableBody>{data.map(entry => <TableRow className="group" key={entry.id}>
        <TableCell className="text-muted-foreground"><When seconds={entry.at} focusable={false} /><span className="mt-0.5 block text-xs">{time(entry.at)} · <span>#{entry.id}</span></span><span className="block text-xs @min-[760px]/log:hidden">{entry.author}</span></TableCell>
        <TableCell className="min-w-40 whitespace-normal [overflow-wrap:anywhere]"><span className="text-xs text-muted-foreground">{entry.machine} / {entry.harness}</span>
          <p className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-sm font-medium">{entry.item_id === null ? <span className="first-letter:uppercase">{entry.kind.replaceAll('_', ' ')}</span> : <><span title={entry.item_id}>{entry.name ?? entry.item_id}</span><KindBadge kind={entry.kind} /></>}</p></TableCell>
        <TableCell className="whitespace-nowrap">{toggleLabel(entry.before)} <span className="text-muted-foreground">→</span> {toggleLabel(entry.after)}</TableCell>
        <TableCell>{entry.cause.type === 'change' ? <span className="text-muted-foreground">—</span> : <Badge variant="secondary">{causeLabel(entry.cause)}</Badge>}</TableCell>
        <TableCell className="hidden text-muted-foreground @min-[760px]/log:table-cell">{entry.author}</TableCell>
        <TableCell data-log-id={entry.id} className="w-24 min-w-24 max-w-24 whitespace-normal text-right">{removed(entry.machine) ? <span className="text-xs text-muted-foreground" title="This Machine was removed. Join it again to change its Assignment.">Machine removed</span> : <Confirm label="Undo" title="Undo this change?" confirmLabel="Undo" variant="default" triggerVariant="outline"
          description={`Sets ${subject(entry)} back to ${toggleLabel(entry.before)}. Log entry #${entry.id} changed it from ${toggleLabel(entry.before)} to ${toggleLabel(entry.after)}.`}
          ariaLabel={`Undo log entry ${entry.id}: ${entry.item_id === null ? entry.kind.replaceAll('_', ' ') : `${entry.kind}:${entry.name ?? entry.item_id}`} on ${entry.machine} / ${entry.harness}`}
          action={async () => { restoreFocus.current = true; nothingChanged.current = !(await api.undo(entry.id)).entries.length; }} onDone={() => {
            toast(nothingChanged.current ? { title: `Already ${toggleLabel(entry.before)}, nothing changed` } : { title: `Set ${subject(entry)} back to ${toggleLabel(entry.before)}` }); changed();
          }} />}</TableCell>
      </TableRow>)}</TableBody></Table>}</div></Panel>
    {(before !== undefined || pages.length > 0 || (data?.length ?? 0) >= 50) && <div className="flex items-center justify-end gap-2">
      {before !== undefined && <Button variant="ghost" size="default" disabled={settling} onClick={() => { setBefore(undefined); setPages([]); }}>Latest</Button>}
      <span className="text-sm text-muted-foreground">Page {pages.length + 1}</span>
      <Button variant="outline" size="default" disabled={!pages.length || loading || settling} onClick={() => {
        setBefore(pages.at(-1)); setPages(p => p.slice(0, -1));
      }}><ChevronLeft data-icon="inline-start" />Newer</Button>
      <Button variant="outline" size="default" disabled={!data?.length || data.length < 50 || loading || settling} onClick={() => {
        setPages(p => [...p, before]); setBefore(data?.at(-1)?.id);
      }}>Older<ChevronRight data-icon="inline-end" /></Button>
    </div>}
  </>;
}
