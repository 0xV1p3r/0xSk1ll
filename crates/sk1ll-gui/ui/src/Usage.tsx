import { useCallback, useState, type ReactNode } from 'react';
import { ChevronDown } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { api } from './api';
import { listed } from './collections';
import { useResource, type Resource } from './hooks';
import { Action, ErrorNotice, Loading, When } from './shared';
import { shortSha, splitItem } from './model';
import { membersOf, type Member } from './machines';
import type { ContentEntry, Explanation, HarnessExplanation, PeersView, PlacementState, StatusView } from './types';
import { forApp } from './wording';

const placements: Record<PlacementState, { label: string; tone: 'success' | 'info' | 'warning' | 'secondary' | 'outline' }> = {
  placed: { label: 'Placed', tone: 'success' }, pending: { label: 'About to be added', tone: 'info' }, pending_removal: { label: 'About to be removed', tone: 'info' },
  conflict: { label: 'Conflict', tone: 'warning' }, not_placed: { label: 'Not placed', tone: 'secondary' }, unknown: { label: 'Unknown', tone: 'outline' },
};
function settingReason({ source, collections }: HarnessExplanation['setting'], rule: boolean) {
  const named = (set: typeof collections) => `the collection${set.length === 1 ? '' : 's'} ${listed(set.map(c => c.name))}`;
  if (source === 'explicit') return `set for this item${collections.length ? `, which overrules ${named(collections)}` : ''}`;
  if (source === 'collection') {
    // Any that is on decides; those that are off have no say then.
    const deciding = collections.some(c => c.on) ? collections.filter(c => c.on) : collections, others = collections.filter(c => !deciding.includes(c));
    return `follows ${named(deciding)}${others.length ? ` (${listed(others.map(c => c.name))} ${others.length === 1 ? 'is' : 'are'} off, but one that is on is enough)` : ''}`;
  }
  if (source === 'harness_default') return `follows this Harness's default for new ${rule ? 'Rules' : 'Skills'}`;
  return 'default for new Harnesses';
}

const harnessColumns = 'grid items-baseline gap-x-4 gap-y-1 sm:grid-cols-[minmax(7rem,0.6fr)_minmax(0,1.2fr)_minmax(0,1.6fr)]';
function HarnessRow({ value, rule }: { value: HarnessExplanation; rule: boolean }) {
  const { label, tone } = placements[value.placement.state];
  return <li aria-label={value.harness} className="flex flex-col gap-2 px-3 py-2 [overflow-wrap:anywhere]">
    <div className={harnessColumns}>
      <span className="font-medium">{value.harness}</span>
      <div className="min-w-0"><span className="font-medium">{value.setting.enabled ? 'On' : 'Off'}</span> <span className="text-muted-foreground">· {settingReason(value.setting, rule)}</span>
        {value.not_applicable && <p className="mt-0.5">Doesn't apply here: {value.not_applicable}</p>}</div>
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"><Badge variant={tone}>{label}</Badge>
        {value.placement.dest && <code className="min-w-0 font-mono text-[11px] text-muted-foreground">{value.placement.dest}</code>}
        {value.placement.mode && <span className="text-muted-foreground">{value.placement.mode}</span>}</div>
    </div>
    {value.issues.length > 0 && <ul aria-label={`Issues in ${value.harness}`} className="flex flex-col gap-2 border-l-2 border-warning/60 pl-2.5">{value.issues.map((issue, i) => <li key={i} className="flex flex-col gap-1">
      <p>{forApp(issue.message)}{issue.action && <span className="text-muted-foreground"> {forApp(issue.action)}</span>}</p>
      {issue.command && <div className="flex flex-wrap items-center gap-2"><code className="rounded-md border bg-muted px-2 py-1 font-mono break-all select-all">{issue.command}</code>
        <Action size="xs" label="Copy" ariaLabel={`Copy command ${issue.command}`} doneLabel="Copied" action={() => navigator.clipboard.writeText(issue.command!)} /></div>}
    </li>)}</ul>}
  </li>;
}

function ThisMachine({ explanation, rule }: { explanation: Explanation; rule: boolean }) {
  return <>
    {explanation.harnesses.length ? <ul aria-label="Harnesses on this Machine" className="divide-y border-t">{explanation.harnesses.map(value => <HarnessRow key={value.harness} value={value} rule={rule} />)}</ul>
      : <p className="border-t px-3 py-2 text-muted-foreground">No Harness is on. Turn one on in Settings.</p>}
  </>;
}

// Only the machine that ran sync can report the result. Reports match by item ID, so a renamed item still matches and
// a reused name does not.
const reportColumns = 'grid items-baseline gap-x-4 gap-y-1 sm:grid-cols-[minmax(9rem,0.9fr)_minmax(0,1fr)_minmax(0,1.3fr)]';
function readReport(entry: ContentEntry, { report }: Member) {
  const known = !!entry.id && report?.inventory_complete === true;
  const match = known ? report.items.find(value => value.id === entry.id) : undefined;
  const unknown = !known || (!!match && !match.placed_in);
  return { match, unknown, conflicts: match ? report!.conflicts.filter(conflict => conflict.item === match.item) : [] };
}

function MachineReportRow({ entry, row, baseline }: { entry: ContentEntry; row: Member; baseline: string | null }) {
  const { report, local } = row;
  const { match, unknown, conflicts } = readReport(entry, row);
  const old = !row.connected;
  // Another commit than this Machine's: it has yet to get, or send, the difference.
  const differs = !!report && !local && report.baseline !== baseline;
  const clashes = !!match && !!report?.clashes.includes(match.item);
  const placed = match?.placed_in ?? [];
  const empty = !report ? 'Unknown · No report yet' : report.inventory_complete !== true ? 'Unknown · Report incomplete' : unknown ? 'Unknown'
    : !match ? old ? 'Not in its last report' : 'Not in repo' : old ? 'None in its last report' : 'None';
  const advice = local ? '' : old ? 'It updates its report once it is connected.'
    : !report ? 'It reports once its Daemon has updated its Harnesses.'
    : !report.inventory_complete ? 'Check the Daemon on this Machine; it could not read every placement.'
    : clashes ? 'An update is blocked there. On that Machine, choose which version of this item to keep.'
    : conflicts.length ? 'Resolve the Conflict on that Machine.'
    : report.blocked ? 'An update is blocked there. Open Draft on that Machine to continue it.' : '';
  return <li aria-label={row.name} className="flex flex-col gap-1 px-3 py-2 [overflow-wrap:anywhere]">
    <div className={reportColumns}>
      <div className="min-w-0"><span className="font-medium">{row.name}</span>
        {local ? <span className="text-muted-foreground"> This Machine</span> : old && <p className="text-muted-foreground">Offline · last seen <When seconds={row.lastContact} /></p>}</div>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        {match && match.item !== entry.item && <span title={`Named ${splitItem(match.item).name} there`}>as {splitItem(match.item).name}</span>}
        {report?.baseline ? <code title={report.baseline} className="text-muted-foreground">{shortSha(report.baseline)}</code> : <span className="text-muted-foreground">—</span>}
        {differs && <Badge variant="info" title="It is on another commit than this Machine">Different commit</Badge>}
        {match && report?.drafts.includes(match.item) && <Badge variant="drafting">Draft</Badge>}
        {local && match && report?.unpushed.includes(match.item) && <Badge variant="info">Not backed up</Badge>}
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

export function Usage({ entry, item, missing, status, peers, revision }: { entry: ContentEntry; item: string; missing: boolean; status: StatusView; peers: Resource<PeersView>; revision: number }) {
  const [open, setOpen] = useState(false);
  const explanation = useResource(useCallback(() => api.explain({ item }), [item]), revision, undefined, open && !missing);
  const explained = explanation.data;
  const [self, ...others] = membersOf(status, peers.data);
  const read = [self, ...others].map(row => readReport(entry, row));
  const placed = read.filter(({ match }) => match?.placed_in?.length).length, unknown = read.filter(value => value.unknown).length;
  const summary = unknown ? `Placed on ${placed} of ${read.length} Machines · ${unknown} unknown` : `Placed on ${placed} of ${read.length} ${read.length === 1 ? 'Machine' : 'Machines'}`;
  const row = (value: Member) => <MachineReportRow key={value.key} entry={entry} row={value} baseline={status.report.baseline} />;
  return <details open={open} className="shrink-0 rounded-lg border text-xs">
    <summary onClick={event => { event.preventDefault(); setOpen(!open); }} className="flex cursor-pointer list-none items-center gap-2 rounded-lg px-3 py-2.5 hover:bg-muted/50 focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
      <ChevronDown className={`size-4 shrink-0 text-muted-foreground transition-transform ${open ? '' : '-rotate-90'}`} />
      <span className="font-medium">Where it’s used</span>
      <span className="ml-auto text-right text-muted-foreground">{summary}{peers.error && !peers.data ? ' · linked Machines unknown' : ''}</span>
    </summary>
    {open && <>
      <Heading>This Machine · {status.machine_id}</Heading>
      {explanation.error && <div className="border-t p-2"><ErrorNotice title="Could not explain this Machine's Harnesses" error={explanation.error} read={explanation} /></div>}
      {explained && explanation.error && <p className="border-t px-3 py-2 text-warning-foreground">This is the last answer and may be out of date.</p>}
      {explained ? <ThisMachine explanation={explained} rule={entry.type === 'rule'} />
        : explanation.error || missing ? <ul className="border-t">{row(self)}</ul> : <div className="border-t p-3"><Loading rows={2} /></div>}
      {peers.error && !peers.data && <div className="border-t p-2"><ErrorNotice title="Could not read the linked Machines" error={peers.error} read={peers} /></div>}
      {others.length > 0 && <><Heading>Linked Machines, as each last reported</Heading>
        <ul aria-label="Linked Machines" className="divide-y border-t">{others.map(row)}</ul></>}
    </>}
  </details>;
}
