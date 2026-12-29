// Recovered content by the operation that set it aside: what it takes on disk, and several copies brought back, deleted or
// exported at once. Each copy's own diff and actions are the entry card's, which the Conflicts screen renders.
import { useCallback, useMemo, useState, type ReactNode } from 'react';
import { ChevronRight } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { api, errorMessage } from './api';
import { itemLabel } from './draftReview';
import { useMutation, useResource } from './hooks';
import { plural } from './model';
import { ErrorNotice, Loading, Notice, Pending, SectionTitle, When } from './shared';
import { toast } from './toast';
import type { ConflictView, RecoveryGroup, RecoveryQuery, RecoveryReason, RestoreStep, StorageUsage } from './types';
import { forApp } from './wording';

const REASON: Record<RecoveryReason, string> = {
  sync: 'Replaced when Harnesses were updated',
  forced_sync: 'Replaced with the Draft version',
  adopt: 'Replaced when another version went into the Draft',
  pull: 'Replaced by newer commits',
  restore: 'Changes you discarded',
  item_restore: 'Replaced by an earlier version',
  unknown: 'Kept by sk1ll, reason not recorded',
};
const DAY = 86400;
const WHEN = { any: 'Any time', day: 'Last 24 hours', week: 'Last 7 days', month: 'Last 30 days', older: 'Older than 30 days' };
type Filters = { when: keyof typeof WHEN; item: string; reason: '' | RecoveryReason; needsUser: boolean };
const NO_FILTERS: Filters = { when: 'any', item: '', reason: '', needsUser: false };
const EVERYTHING: RecoveryQuery = { sizes: true };

function queryOf({ when, item, reason, needsUser }: Filters): RecoveryQuery {
  const now = Math.floor(Date.now() / 1000);
  const days = { any: undefined, day: 1, week: 7, month: 30, older: 30 }[when];
  return { sizes: true, needs_user: needsUser, ...item && { item }, ...reason && { reason },
    ...days && (when === 'older' ? { until: now - days * DAY } : { since: now - days * DAY }) };
}
function sizeOf(bytes: number): string {
  let value = bytes;
  for (const unit of ['bytes', 'KiB', 'MiB']) {
    if (value < 1024) return unit === 'bytes' ? plural(value, 'byte') : `${value.toFixed(1)} ${unit}`;
    value /= 1024;
  }
  return `${value.toFixed(1)} GiB`;
}
/** What copies take on disk, and what isn't known of it. */
function usageText({ bytes, shared, unknown }: StorageUsage): string {
  if (unknown && !bytes) return 'Size unknown';
  return sizeOf(bytes) + (shared ? `, ${sizeOf(shared)} of it shared with other files` : '') + (unknown ? `, and ${plural(unknown, 'copy', 'copies')} of unknown size` : '');
}
const copies = (count: number) => plural(count, 'copy', 'copies');
const nameOf = (item: string) => itemLabel(item, [item]);

/** The dialog every group action opens: `children` show what it does to the `ids` it opened with. */
function SelectionDialog({ label, ids, variant = 'outline', children }: {
  label: string; ids: string[]; variant?: 'outline' | 'destructive-outline'; children: (ids: string[], close: () => void, busy: (busy: boolean) => void) => ReactNode;
}) {
  const [opened, setOpened] = useState<string[]>();
  const [busy, setBusy] = useState(false);
  const close = () => { setBusy(false); setOpened(undefined); };
  return <Dialog open={!!opened} onOpenChange={open => { if (!busy) setOpened(open ? ids : undefined); }}>
    <DialogTrigger render={<Button variant={variant} size="sm" />}>{label}</DialogTrigger>
    <DialogContent busy={busy} className="sm:max-w-xl">{opened && children(opened, close, setBusy)}</DialogContent></Dialog>;
}
type Body = { ids: string[]; close: () => void; busy: (busy: boolean) => void; done: () => void };

function stepNote(step: RestoreStep): string {
  if (step.refused) return `Can't be brought back: ${forApp(step.refused)}`;
  if (step.same_place?.length) return `Goes to the same place as ${step.same_place.length === 1 ? 'another copy' : 'other copies'} you selected. Choose which one to use.`;
  if (step.holds === 'vacant') return 'Nothing is there now.';
  if (step.holds === 'harness') return 'Replaces the file in the Harness. A copy of that file is kept.';
  return step.changed_since ? "Replaces the last commit's version, which is newer than this copy." : "Replaces the last commit's version.";
}
function RestoreBody({ ids, close, busy, done, keptAt }: Body & { keptAt: Map<string, number | undefined> }) {
  // Of copies that go to the same place, those the user didn't pick.
  const [dropped, setDropped] = useState<string[]>([]);
  const [again, setAgain] = useState(0);
  const load = useCallback(() => api.previewRecoveryRestore({ ids: ids.filter(id => !dropped.includes(id)) }), [ids, dropped]);
  const { data: plan, error, loading } = useResource(load, again);
  const mutation = useMutation(done, 'Copies not brought back');
  const ready = plan?.entries.filter(step => !step.refused && !step.same_place?.length).length ?? 0;
  const run = () => {
    busy(true);
    void mutation.run(() => api.restoreRecovered({ ids: plan!.entries.map(step => step.id), fingerprint: plan!.fingerprint }), results => {
      const left = results.filter(result => !result.target), back = results.length - left.length;
      if (back) toast({ title: `${copies(back)} brought back`, description: 'Review the changes in the Draft, then commit.' });
      if (left.length) toast({ title: `${copies(left.length)} not brought back`, description: left.map(result => `${nameOf(result.item)}: ${forApp(result.error ?? '')}`).join('\n'), tone: 'warning' });
      close();
    }).finally(() => busy(false));
  };
  return <><DialogHeader><DialogTitle>Bring back {copies(ids.length)}?</DialogTitle>
    <DialogDescription>Each copy replaces its item in this Machine's Draft, and goes into every Harness where the item is on. Items with changes in the Draft are left alone.</DialogDescription></DialogHeader>
    <ErrorNotice error={error} title="Could not read the copies" />
    {loading && !plan && <Loading rows={2} />}
    {plan && <ul className="flex max-h-80 flex-col gap-3 overflow-y-auto" aria-label="What happens to each copy">{plan.entries.map(step => <li key={step.id} className="flex items-start justify-between gap-3 text-sm">
      <div className="min-w-0"><p className="font-medium [overflow-wrap:anywhere]">{nameOf(step.item)} <Badge variant="outline">{step.harness}</Badge>
          {keptAt.get(step.id) !== undefined && <span className="text-xs font-normal text-muted-foreground"> Kept <When seconds={keptAt.get(step.id)!} /></span>}</p>
        {step.target && <p className="font-mono text-xs break-all text-muted-foreground">{step.target}</p>}
        <p className={step.refused || step.same_place?.length ? 'text-warning-foreground' : 'text-muted-foreground'}>{stepNote(step)}</p></div>
      {!step.refused && !!step.same_place?.length && <Button variant="outline" size="sm" disabled={mutation.pending || loading} aria-label={`Use the copy of ${nameOf(step.item)} from ${step.harness}, ${step.id}`}
        onClick={() => setDropped([...dropped, ...step.same_place!])}>Use this one</Button>}</li>)}</ul>}
    {dropped.length > 0 && <p className="text-xs text-muted-foreground">{copies(dropped.length)} you didn't choose stay in Recovered content. <Button variant="link" size="sm" disabled={mutation.pending} onClick={() => setDropped([])}>Choose again</Button></p>}
    <ErrorNotice error={mutation.error} title="Copies not brought back" />
    <DialogFooter><Button variant="outline" disabled={mutation.pending} onClick={close}>Cancel</Button>
      {mutation.error ? <Button disabled={mutation.pending} onClick={() => { mutation.reset(); setAgain(again + 1); }}>Review again</Button>
        : <Button disabled={!ready || loading || mutation.pending} onClick={run}><Pending pending={mutation.pending}>Bring back {ready > 0 ? copies(ready) : ''}</Pending></Button>}</DialogFooter></>;
}

function DeleteBody({ ids, close, busy, done }: Body) {
  const [agreed, setAgreed] = useState(false);
  const [again, setAgain] = useState(0);
  const load = useCallback(() => api.previewRecoveryDiscard({ ids }), [ids]);
  const { data: plan, error, loading } = useResource(load, again);
  const mutation = useMutation(done, 'Copies not deleted');
  const listed = plan?.entries.filter(step => !step.refused) ?? [], refused = plan?.entries.filter(step => step.refused) ?? [];
  const only = plan?.only_copies ?? 0;
  const run = () => {
    busy(true);
    void mutation.run(() => api.discardReviewed({ entries: listed.map(({ id, fingerprint }) => ({ id, fingerprint })), only_copies: only > 0 && agreed }), results => {
      const left = results.filter(result => result.error);
      if (results.length > left.length) toast({ title: `${copies(results.length - left.length)} deleted` });
      if (left.length) toast({ title: `${copies(left.length)} not deleted`, description: [...new Set(left.map(result => forApp(result.error!)))].join('\n'), tone: 'warning' });
      close();
    }).finally(() => busy(false));
  };
  return <><DialogHeader><DialogTitle>Delete {copies(plan ? listed.length : ids.length)}?</DialogTitle>
    <DialogDescription>This can't be undone. {plan ? `It deletes copies that take ${usageText(plan.usage)}` : 'It deletes the selected copies'}; the Draft and your Harnesses stay as they are.</DialogDescription></DialogHeader>
    <ErrorNotice error={error} title="Could not read the copies" />
    {loading && !plan && <Loading rows={2} />}
    {plan && <ul className="flex max-h-60 flex-col gap-1.5 overflow-y-auto text-sm" aria-label="Copies to delete">{listed.map(step => <li key={step.id} className="flex flex-wrap items-center gap-2">
      <span className="[overflow-wrap:anywhere]">{nameOf(step.item)}</span><Badge variant="outline">{step.harness}</Badge>{step.only_copy && <Badge variant="warning">May be the only copy</Badge>}
      <span className="ml-auto text-xs text-muted-foreground">{usageText(step.usage)}</span></li>)}</ul>}
    {refused.length > 0 && <Notice title={`${copies(refused.length)} can't be deleted`} tone="warning"><ul>{refused.map(step => <li key={step.id}>{nameOf(step.item)}: {forApp(step.refused!)}</li>)}</ul></Notice>}
    {only > 0 && <Field orientation="horizontal"><Checkbox id="delete-only-copies" checked={agreed} disabled={mutation.pending} onCheckedChange={setAgreed} />
      <FieldLabel htmlFor="delete-only-copies">{only === 1 ? 'Delete the 1 copy that may be the only one of a change' : `Delete the ${only} copies that may be the only ones of a change`}</FieldLabel></Field>}
    <ErrorNotice error={mutation.error} title="Copies not deleted" />
    <DialogFooter><Button variant="outline" disabled={mutation.pending} onClick={close}>Cancel</Button>
      {mutation.error ? <Button variant="outline" onClick={() => { mutation.reset(); setAgain(again + 1); }}>Review again</Button>
        : <Button variant="destructive" disabled={!listed.length || loading || mutation.pending || (only > 0 && !agreed)} onClick={run}><Pending pending={mutation.pending}>Delete {copies(plan ? listed.length : ids.length)}</Pending></Button>}</DialogFooter></>;
}

const exportName = () => { const now = new Date(), two = (n: number) => String(n).padStart(2, '0'); return `sk1ll-recovered-${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`; };
function ExportBody({ ids, close, busy, done }: Body) {
  const [folder, setFolder] = useState('');
  const [name, setName] = useState(exportName);
  const [browsing, setBrowsing] = useState(false);
  const [chooserError, setChooserError] = useState('');
  const mutation = useMutation(done, 'Copies not exported');
  const dest = `${folder.replace(/\/+$/, '')}/${name.trim()}`;
  const valid = !!name.trim() && !/[/\\]/.test(name) && !['.', '..'].includes(name.trim());
  const browse = () => {
    setBrowsing(true); setChooserError('');
    api.pickFolder(folder || undefined).then(picked => { if (picked) { setFolder(picked); mutation.reset(); } }).catch((e: unknown) => setChooserError(errorMessage(e))).finally(() => setBrowsing(false));
  };
  const run = () => {
    busy(true);
    void mutation.run(() => api.exportRecovered({ select: { ids }, dest }), result => {
      const left = result.entries.flatMap(entry => entry.left_out ?? []);
      toast({ title: `${copies(result.entries.length)} exported`, description: `${result.dest}${left.length ? `\nLeft out, as they are no files: ${left.join(', ')}` : ''}` });
      close();
    }).finally(() => busy(false));
  };
  return <><DialogHeader><DialogTitle>Export {copies(ids.length)}</DialogTitle>
    <DialogDescription>This writes the copies to a new folder, with a list of what each one is. They also stay in Recovered content.</DialogDescription></DialogHeader>
    <Field><FieldLabel htmlFor="export-folder">Create it in</FieldLabel><div className="flex gap-2"><Input id="export-folder" readOnly value={folder} placeholder="No folder chosen" />
      <Button variant="outline" disabled={browsing || mutation.pending} onClick={browse}>Choose folder</Button></div></Field>
    <Field><FieldLabel htmlFor="export-name">Name of the new folder</FieldLabel><Input id="export-name" value={name} disabled={mutation.pending} aria-invalid={!valid} onChange={event => { setName(event.target.value); mutation.reset(); }} />
      <FieldDescription>{valid ? 'Only you will be able to open it.' : 'Enter a name without slashes.'}</FieldDescription></Field>
    <ErrorNotice error={chooserError} title="The folder chooser could not open" /><ErrorNotice error={mutation.error} title="Copies not exported" />
    <DialogFooter><Button variant="outline" disabled={mutation.pending} onClick={close}>Cancel</Button>
      <Button disabled={!folder || !valid || mutation.pending} onClick={run}><Pending pending={mutation.pending}>Export</Pending></Button></DialogFooter></>;
}

type RenderEntry = (entry: ConflictView) => ReactNode;
function Group({ group, selected, select, expanded, renderEntry }: {
  group: RecoveryGroup; selected: Set<string>; select: (ids: string[], on: boolean) => void; expanded: boolean; renderEntry: RenderEntry;
}) {
  const several = group.entries.length + group.hidden > 1;
  const [open, setOpen] = useState(expanded);
  const ids = group.entries.map(entry => entry.id!);
  const count = ids.filter(id => selected.has(id)).length;
  const waiting = group.entries.filter(entry => entry.state === 'changed').length;
  const title = REASON[group.reason] ?? REASON.unknown;
  const what = several ? `${title} (${copies(ids.length)})` : `${group.entries[0].name} from ${group.entries[0].harness}`;
  const entries = <div className="flex flex-col gap-3">{group.entries.map(entry => several ? <div key={entry.id} className="flex items-start gap-3">
    <Checkbox className="mt-4" aria-label={`Select ${entry.name} from ${entry.harness}`} checked={selected.has(entry.id!)} onCheckedChange={on => select([entry.id!], on)} />
    <div className="min-w-0 flex-1">{renderEntry(entry)}</div></div> : <div key={entry.id}>{renderEntry(entry)}</div>)}
    {group.hidden > 0 && <p className="text-xs text-muted-foreground">{plural(group.hidden, 'more copy', 'more copies')} of this group {group.hidden === 1 ? "doesn't" : "don't"} match the filters.</p>}</div>;
  return <Collapsible open={!several || open} onOpenChange={setOpen} render={<section aria-label={what} />} className="flex flex-col gap-2">
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
      <Checkbox aria-label={`Select ${what}`} checked={count === ids.length} indeterminate={count > 0 && count < ids.length} onCheckedChange={on => select(ids, on)} />
      {several ? <CollapsibleTrigger render={<Button variant="ghost" size="sm" className="group/copies -ml-2.5 h-auto min-w-0 shrink py-1 text-left text-sm font-medium whitespace-normal text-foreground" />}>
        <ChevronRight className="transition-transform group-data-panel-open/copies:rotate-90" />{title}</CollapsibleTrigger> : <span className="font-medium">{title}</span>}
      <span className="text-xs text-muted-foreground"><When seconds={group.at} /></span>
      {several && <Badge variant="secondary">{copies(ids.length)}</Badge>}
      {several && waiting > 0 && <Badge variant="warning">{waiting === 1 ? '1 needs a decision' : `${waiting} need a decision`}</Badge>}
      {group.usage && <span className="ml-auto text-xs text-muted-foreground">{usageText(group.usage)}</span>}
    </div>
    {several && !open && <p className="pl-7 text-xs text-muted-foreground [overflow-wrap:anywhere]">{group.items.map(nameOf).join(', ')}</p>}
    {several ? <CollapsibleContent>{entries}</CollapsibleContent> : entries}
  </Collapsible>;
}

/** Everything in Recovery, for the screen that shows it. */
export const useRecovery = (revision: number) => useResource(useCallback(() => api.recovery(EVERYTHING), []), revision);

export function Recovery({ all, revision, changed, expanded, action, renderEntry }: {
  all: ReturnType<typeof useRecovery>; revision: number; changed: () => void; expanded: boolean; action?: ReactNode; renderEntry: RenderEntry;
}) {
  const [filters, setFilters] = useState(NO_FILTERS);
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const filtering = filters !== NO_FILTERS;
  const load = useCallback(() => api.recovery(queryOf(filters)), [filters]);
  const matching = useResource(load, revision, undefined, filtering);
  const set = (change: Partial<Filters>) => {
    const next = { ...filters, ...change };
    setFilters(Object.entries(NO_FILTERS).every(([key, value]) => next[key as keyof Filters] === value) ? NO_FILTERS : next);
  };
  const items = useMemo(() => [...new Set(all.data?.groups.flatMap(group => group.items) ?? [])].sort(), [all.data]);
  // Until the first filtered answer, or if there is none, everything stays listed.
  const data = (filtering ? matching.data : undefined) ?? all.data;
  if (!all.data || (!all.data.total && !all.data.unreadable)) return null;
  const { total, total_usage: usage, unreadable } = all.data;
  const listed = (data?.groups ?? []).flatMap(group => group.entries.map(entry => entry.id!));
  const keptAt = new Map(all.data.groups.flatMap(group => group.entries.map(entry => [entry.id!, entry.displaced_at] as const)));
  // Only what is on screen is acted on.
  const selected = new Set(listed.filter(id => chosen.has(id)));
  const select = (ids: string[], on: boolean) => setChosen(previous => { const next = new Set(previous); for (const id of ids) if (on) next.add(id); else next.delete(id); return next; });
  const ids = [...selected], body = { done: () => { setChosen(new Set()); changed(); } };
  return <section className="flex flex-col gap-3">
    <div className="flex items-start justify-between gap-4"><div><SectionTitle>Recovered content</SectionTitle>
      <p className="text-sm text-muted-foreground">Copies sk1ll kept when it replaced a file or you discarded changes. Bring one back into the Draft, or delete it for good.</p>
      <p className="mt-1 text-xs text-muted-foreground">{copies(total)}{usage && ` on disk: ${usageText(usage)}`}</p></div>{action && <div className="shrink-0">{action}</div>}</div>
    {(total > 3 || filtering) && <div className="flex flex-wrap items-center gap-2" role="group" aria-label="Filter recovered content">
      <NativeSelect aria-label="Date" value={filters.when} onChange={event => set({ when: event.target.value as Filters['when'] })}>{Object.entries(WHEN).map(([value, label]) => <NativeSelectOption key={value} value={value}>{label}</NativeSelectOption>)}</NativeSelect>
      <NativeSelect aria-label="Item" className="max-w-56" value={filters.item} onChange={event => set({ item: event.target.value })}><NativeSelectOption value="">All items</NativeSelectOption>
        {(filters.item && !items.includes(filters.item) ? [filters.item, ...items] : items).map(item => <NativeSelectOption key={item} value={item}>{itemLabel(item, items)}</NativeSelectOption>)}</NativeSelect>
      <NativeSelect aria-label="Reason" className="max-w-72" value={filters.reason} onChange={event => set({ reason: event.target.value as Filters['reason'] })}><NativeSelectOption value="">All reasons</NativeSelectOption>
        {Object.entries(REASON).map(([value, label]) => <NativeSelectOption key={value} value={value}>{label}</NativeSelectOption>)}</NativeSelect>
      <label className="flex items-center gap-2 text-sm"><Checkbox checked={filters.needsUser} onCheckedChange={needsUser => set({ needsUser })} />Only undecided</label>
      {filtering && <Button variant="ghost" size="sm" onClick={() => setFilters(NO_FILTERS)}>Clear filters</Button>}
    </div>}
    {listed.length > 1 && <div className="flex min-h-8 flex-wrap items-center gap-2 text-sm" role="group" aria-label="Selected copies">
      <label className="flex items-center gap-2"><Checkbox checked={selected.size === listed.length} indeterminate={selected.size > 0 && selected.size < listed.length} onCheckedChange={on => select(listed, on)} />{selected.size ? `${selected.size} of ${listed.length} selected` : 'Select all'}</label>
      {selected.size > 0 && <><SelectionDialog label="Bring back…" ids={ids}>{(ids, close, busy) => <RestoreBody ids={ids} close={close} busy={busy} keptAt={keptAt} {...body} />}</SelectionDialog>
        <SelectionDialog label="Export…" ids={ids}>{(ids, close, busy) => <ExportBody ids={ids} close={close} busy={busy} {...body} />}</SelectionDialog>
        <SelectionDialog label="Delete…" ids={ids} variant="destructive-outline">{(ids, close, busy) => <DeleteBody ids={ids} close={close} busy={busy} {...body} />}</SelectionDialog></>}
    </div>}
    {unreadable > 0 && <Notice title={`${copies(unreadable)} can't be read`} tone="warning">Another version of sk1ll may have kept {unreadable === 1 ? 'it' : 'them'}. Nothing here changes or deletes {unreadable === 1 ? 'it' : 'them'}.</Notice>}
    {filtering && <ErrorNotice error={matching.error} title="Could not filter recovered content" />}
    {!listed.length && filtering && <p className="text-sm text-muted-foreground">No copies match these filters.</p>}
    {data?.groups.map(group => <Group key={group.id} group={group} selected={selected} select={select} expanded={expanded} renderEntry={renderEntry} />)}
  </section>;
}
