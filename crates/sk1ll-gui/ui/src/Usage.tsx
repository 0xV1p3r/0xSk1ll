import { useCallback, useState, type ReactNode } from 'react';
import { ChevronDown } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { api } from './api';
import { useResource, type Resource } from './hooks';
import { Action, ErrorNotice, Loading, When } from './shared';
import { shortSha, splitItem } from './model';
import type { ContentEntry, Explanation, FleetView, HarnessExplanation, MachineReport, MachineRow, PlacementState, StatusView } from './types';

const placements: Record<PlacementState, { label: string; tone: 'success' | 'info' | 'warning' | 'secondary' | 'outline' }> = {
  placed: { label: 'Placed', tone: 'success' }, pending: { label: 'Placed at next sync', tone: 'info' }, pending_removal: { label: 'Removed at next sync', tone: 'info' },
  conflict: { label: 'Conflict', tone: 'warning' }, not_placed: { label: 'Not placed', tone: 'secondary' }, unknown: { label: 'Unknown', tone: 'outline' },
};
const onOff = (enabled: boolean | null) => enabled === null ? 'Unknown' : enabled ? 'On' : 'Off';
function settingReason({ source }: HarnessExplanation['setting'], rule: boolean) {
  if (source === 'explicit') return 'set for this item';
  if (source === 'harness_default') return `follows this Harness's default for new ${rule ? 'Rules' : 'Skills'}`;
  if (source === 'new_harness_default') return 'default for new Harnesses';
  return 'no Assignment to read';
}

const harnessColumns = 'grid items-baseline gap-x-4 gap-y-1 sm:grid-cols-[minmax(7rem,0.6fr)_minmax(0,1.2fr)_minmax(0,1.6fr)]';
function HarnessRow({ value, rule }: { value: HarnessExplanation; rule: boolean }) {
  const { label, tone } = placements[value.placement.state];
  return <li aria-label={value.harness} className="flex flex-col gap-2 px-3 py-2 [overflow-wrap:anywhere]">
    <div className={harnessColumns}>
      <span className="font-medium">{value.harness}</span>
      <div className="min-w-0"><span className="font-medium">{onOff(value.setting.enabled)}</span> <span className="text-muted-foreground">· {settingReason(value.setting, rule)}</span>
        {value.not_applicable && <p className="mt-0.5">Doesn't apply here: {value.not_applicable}</p>}</div>
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"><Badge variant={tone}>{label}</Badge>
        {value.placement.dest && <code className="min-w-0 font-mono text-[11px] text-muted-foreground">{value.placement.dest}</code>}
        {value.placement.mode && <span className="text-muted-foreground">{value.placement.mode}</span>}</div>
    </div>
    {value.issues.length > 0 && <ul aria-label={`Issues in ${value.harness}`} className="flex flex-col gap-2 border-l-2 border-warning/60 pl-2.5">{value.issues.map((issue, i) => <li key={i} className="flex flex-col gap-1">
      <p>{issue.message}{issue.action && <span className="text-muted-foreground"> {issue.action}</span>}</p>
      {issue.command && <div className="flex flex-wrap items-center gap-2"><code className="rounded-md border bg-muted px-2 py-1 font-mono break-all select-all">{issue.command}</code>
        <Action size="xs" label="Copy" ariaLabel={`Copy command ${issue.command}`} doneLabel="Copied" action={() => navigator.clipboard.writeText(issue.command!)} /></div>}
    </li>)}</ul>}
  </li>;
}

function ThisMachine({ explanation, rule }: { explanation: Explanation; rule: boolean }) {
  return <>
    {explanation.assignment === 'stale' && <p className="border-t px-3 py-2 text-warning-foreground">This is the last Assignment the Server sent. It may have changed since. Reconnect to the Server to update it.</p>}
    {explanation.assignment === 'awaiting' && <p className="border-t px-3 py-2 text-warning-foreground">This Machine hasn't received its Assignment from the Server yet. Its Harnesses stay unchanged until it arrives.</p>}
    {explanation.harnesses.length ? <ul aria-label="Harnesses on this Machine" className="divide-y border-t">{explanation.harnesses.map(value => <HarnessRow key={value.harness} value={value} rule={rule} />)}</ul>
      : <p className="border-t px-3 py-2 text-muted-foreground">No Harness is on. Turn one on in Settings.</p>}
  </>;
}

// Only the machine that ran sync can report the result. Reports match by item ID, so a renamed item still matches and
// a reused name does not. `machine` null: this one, by its own report.
type ReportRow = { id: string; machine: MachineRow | null; report: MachineReport | null };
const reportColumns = 'grid items-baseline gap-x-4 gap-y-1 sm:grid-cols-[minmax(9rem,0.9fr)_minmax(0,1fr)_minmax(0,1.3fr)]';
function readReport(entry: ContentEntry, { report }: ReportRow) {
  const known = !!entry.id && report?.inventory_complete === true;
  const match = known ? report.items.find(value => value.id === entry.id) : undefined;
  const unknown = !known || (!!match && !match.placed_in);
  return { match, unknown, conflicts: match ? report!.conflicts.filter(conflict => conflict.item === match.item) : [] };
}

function MachineReportRow({ entry, row, baseline, saved }: { entry: ContentEntry; row: ReportRow; baseline: string | null; saved: boolean }) {
  const { machine, report } = row;
  const { match, unknown, conflicts } = readReport(entry, row);
  const offline = !!machine && (!machine.connected || machine.status === 'offline');
  const old = offline || saved;
  const behind = !!report && (report.behind || (!!baseline && report.baseline !== baseline));
  const clashes = !!match && !!report?.clashes.includes(match.item);
  const placed = match?.placed_in ?? [];
  const empty = !report ? 'Unknown · No report yet' : report.inventory_complete !== true ? 'Unknown · Report incomplete' : unknown ? 'Unknown'
    : !match ? old ? 'Not in its last report' : 'Not in repo' : old ? 'None in its last report' : 'None';
  // With the Server away nothing here is current, so the notice above says what to do instead.
  const advice = saved || !machine ? '' : offline ? 'Bring this Machine online to update its report.'
    : !report ? 'It reports once its Daemon has synced.'
    : report.inventory_complete === undefined ? 'Update sk1ll on this Machine; its release does not report placements.'
    : !report.inventory_complete ? 'Check the Daemon on this Machine; it could not read every placement.'
    : clashes ? 'Pull is Blocked there. Keep or restore its Draft of this item on that Machine.'
    : conflicts.length ? 'Resolve the Conflict on that Machine.'
    : report.blocked ? 'Pull is Blocked there. Resolve its Draft on that Machine first.'
    : behind ? 'Pull on that Machine to get the latest Baseline.' : '';
  return <li aria-label={row.id} className="flex flex-col gap-1 px-3 py-2 [overflow-wrap:anywhere]">
    <div className={reportColumns}>
      <div className="min-w-0"><span className="font-medium">{row.id}</span>
        {!machine ? <span className="text-muted-foreground"> This Machine</span> : (offline || saved) && <p className="text-muted-foreground">{offline ? 'Offline' : 'Saved report'} · {report ? 'last report, ' : ''}last seen <When seconds={machine.last_seen} /></p>}</div>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        {match && match.item !== entry.item && <span title={`Named ${splitItem(match.item).name} there`}>as {splitItem(match.item).name}</span>}
        {report?.baseline ? <code title={report.baseline} className="text-muted-foreground">{shortSha(report.baseline)}</code> : <span className="text-muted-foreground">—</span>}
        {behind && <Badge variant="info" title="On an older Baseline">Behind</Badge>}
        {match && report?.drafts.includes(match.item) && <Badge variant="drafting">Draft</Badge>}
        {match && report?.unpushed.includes(match.item) && <Badge variant="info">Unpushed</Badge>}
        {clashes && <Badge variant="warning">Blocked</Badge>}
      </div>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        {placed.map(harness => <Badge key={harness} variant="outline" className={old ? 'border-dashed text-muted-foreground' : undefined}>{harness}</Badge>)}
        {!placed.length && !conflicts.length && <span className="text-muted-foreground" title={report?.inventory_error}>{empty}</span>}
        {conflicts.map(conflict => <Badge key={conflict.harness} variant="warning">Conflict · {conflict.harness}</Badge>)}
      </div>
    </div>
    {advice && <p className="text-muted-foreground">{advice}</p>}
  </li>;
}

const Heading = ({ children }: { children: ReactNode }) => <h3 className="border-t bg-muted px-3 py-1.5 font-medium text-muted-foreground">{children}</h3>;

export function Usage({ entry, item, missing, status, fleet, revision }: { entry: ContentEntry; item: string; missing: boolean; status: StatusView; fleet: Resource<FleetView>; revision: number }) {
  const [open, setOpen] = useState(false);
  const explanation = useResource(useCallback(() => api.explain({ item }), [item]), revision, undefined, open && !missing);
  // Settings read from an Assignment this Machine no longer has say nothing about now.
  const explained = status.awaiting_assignment && explanation.data?.assignment !== 'awaiting' ? undefined : explanation.data;
  const joined = status.mode === 'joined';
  const saved = joined && (!!fleet.error || status.connection !== 'connected');
  const here: ReportRow = { id: status.machine_id, machine: null, report: status.report };
  const others: ReportRow[] = (joined ? fleet.data?.machines ?? [] : []).filter(machine => machine.id !== status.machine_id)
    .sort((a, b) => a.id.localeCompare(b.id)).map(machine => ({ id: machine.id, machine, report: machine.report }));
  const read = [here, ...others].map(row => readReport(entry, row));
  const placed = read.filter(({ match }) => match?.placed_in?.length).length, unknown = read.filter(value => value.unknown).length;
  const summary = unknown ? `${placed} confirmed · ${unknown} unknown at last sync` : `Placed on ${placed} of ${read.length} ${read.length === 1 ? 'Machine' : 'Machines'} at last sync`;
  const row = (value: ReportRow) => <MachineReportRow key={value.id} entry={entry} row={value} baseline={joined ? fleet.data?.baseline ?? null : null} saved={saved && !!value.machine} />;
  return <details open={open} className="shrink-0 rounded-lg border text-xs">
    <summary onClick={event => { event.preventDefault(); setOpen(!open); }} className="flex cursor-pointer list-none items-center gap-2 rounded-lg px-3 py-2.5 hover:bg-muted/50 focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
      <ChevronDown className={`size-4 shrink-0 text-muted-foreground transition-transform ${open ? '' : '-rotate-90'}`} />
      <span className="font-medium">Where it’s used</span>
      <span className="ml-auto text-right text-muted-foreground">{summary}{joined && !fleet.data ? ' · other Machines unknown' : saved ? ' · saved reports' : ''}</span>
    </summary>
    {open && <>
      <Heading>This Machine · {status.machine_id}</Heading>
      {explanation.error && <div className="border-t p-2"><ErrorNotice title="Could not explain this Machine's Harnesses" error={explanation.error} /></div>}
      {explained && explanation.error && <p className="border-t px-3 py-2 text-warning-foreground">This is the last answer and may be out of date.</p>}
      {explained ? <ThisMachine explanation={explained} rule={entry.type === 'rule'} />
        : explanation.error || missing ? <ul className="border-t">{row(here)}</ul> : <div className="border-t p-3"><Loading rows={2} /></div>}
      {joined && <>
        <Heading>Other Machines, as of their last sync</Heading>
        {saved && <p className="border-t px-3 py-2 text-warning-foreground">{fleet.data ? 'The Server is unreachable. These are saved reports and may be out of date. Check the Server connection in Settings.' : 'The Server is unreachable, so other Machines are unknown. Check the connection in Settings.'}</p>}
        {!saved && !fleet.data && fleet.loading && <p className="border-t px-3 py-2" role="status">Loading Machines…</p>}
        {fleet.data && (others.length ? <ul aria-label="Other Machines" className="divide-y border-t">{others.map(row)}</ul> : <p className="border-t px-3 py-2 text-muted-foreground">No other Machines in this Fleet.</p>)}
      </>}
    </>}
  </details>;
}
