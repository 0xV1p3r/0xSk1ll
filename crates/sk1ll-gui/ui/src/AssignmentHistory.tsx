import { createContext, useCallback, useContext, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { ArrowLeft, ChevronRight } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import { api } from './api';
import { useMutation, useResource } from './hooks';
import { plural, splitItem } from './model';
import { Confirm, ErrorNotice, KindBadge, Loading, Nothing, Notice, Pending, Segmented, When } from './shared';
import { toast } from './toast';
import type * as T from './types';

const originLabels: Record<T.AssignmentOriginKind, string> = {
  local: 'Changed on this Machine', hand_edit: 'Edited by hand', peer: 'Changed by a linked Machine', undo: 'Undo', restore: 'Restore',
  machine_config: 'From a configuration file', unknown: 'Unknown origin',
};
function originOf({ origin, previous }: T.AssignmentChange): string {
  if (!origin) return previous === null ? 'The history starts here' : originLabels.unknown;
  if (origin.by === 'peer') return `Changed by ${origin.machine.name}`;
  return origin.by === 'undo' ? `Undo of revision ${origin.revision}` : originLabels[origin.by];
}
const itemName = ({ id, item }: T.AssignedItem) => item ? splitItem(item).name : id;
// The repo's collections as they are now: their names, and which items may follow one.
const Collections = createContext<T.CollectionView[]>([]);
const follows = (collections: T.CollectionView[], id: string) => collections.some(({ items }) => items.some(item => item.id === id));
function summary(change: T.AssignmentChange): string {
  if (change.renamed) return `${change.renamed.from} renamed to ${change.renamed.to}`;
  if (change.previous === null) return 'The Assignment as it was then';
  if (!change.complete) return 'What changed could not be read';
  const names = [...change.collections.map(c => c.name ?? c.id), ...change.items.map(itemName)];
  const what = names.length ? names.join(', ') : change.values ? 'Defaults' : 'Settings';
  return change.harnesses.length ? `${what} in ${change.harnesses.join(', ')}` : 'Default for new Harnesses';
}
const onOff = (on: boolean) => on ? 'On' : 'Off';
const setting = (value: boolean | null) => value === null ? 'Not set' : onOff(value);
const shown = (value: boolean | null, on: boolean, unset = 'Default') => value === null ? `${unset} (${onOff(on).toLowerCase()})` : onOff(value);
const Arrow = () => <>{' '}<span aria-hidden>→</span><span className="sr-only">to</span>{' '}</>;

/** What differs between two Assignments, a table for each Harness. */
function Comparison({ comparison, empty }: { comparison: T.AssignmentComparison; empty: string }) {
  const { harnesses, new_harnesses_default: fallback, renamed } = comparison;
  const collections = useContext(Collections);
  // Whether it follows a collection or the default isn't said, so an item that is in one is only "not set".
  const unset = (item: T.ItemToggleChange) => follows(collections, item.id) ? 'Not set' : undefined;
  if (!harnesses.length && !fallback) return <p className="text-muted-foreground">{empty}</p>;
  const defaultRow = (label: string, change: T.DefaultChange | null) => change && <TableRow><TableCell className="whitespace-normal">{label}</TableCell>
    <TableCell>{onOff(change.before)}<Arrow />{onOff(change.after)}</TableCell><TableCell /></TableRow>;
  return <div className="flex min-w-0 flex-col gap-3">
    {renamed.map(({ from, to }) => <p key={`${from}/${to}`} className="text-muted-foreground">{to} was called {from}.</p>)}
    {fallback && <p>Default for new Harnesses: {onOff(fallback.before)}<Arrow />{onOff(fallback.after)}</p>}
    {harnesses.map(h => <section key={h.harness} aria-label={h.harness} className="min-w-0">
      <h3 className="mb-1 flex flex-wrap items-center gap-2 text-sm font-medium [overflow-wrap:anywhere]">{h.harness}{!h.here && <Badge variant="secondary">Not in use here now</Badge>}</h3>
      {h.own_before && !h.own_after && <p className="mb-1 text-xs text-muted-foreground">It loses its own settings and uses the default for new Harnesses.</p>}
      {!h.own_before && h.own_after && <p className="mb-1 text-xs text-muted-foreground">It gets settings of its own.</p>}
      {(h.items.length > 0 || h.collections.length > 0 || h.new_skills_default || h.new_rules_default) && <div className="overflow-hidden rounded-md border"><Table aria-label={`Changes in ${h.harness}`}>
        <TableHeader><TableRow><TableHead>Item</TableHead><TableHead>Setting</TableHead><TableHead>Effect</TableHead></TableRow></TableHeader>
        <TableBody>
          {defaultRow('Default for new Skills', h.new_skills_default)}{defaultRow('Default for new Rules', h.new_rules_default)}
          {h.collections.map(collection => <TableRow key={collection.id}>
            <TableCell className="whitespace-normal [overflow-wrap:anywhere]">{collection.name ?? collection.id} <KindBadge kind="collection" />{!collection.name && <> <Badge variant="outline">Deleted</Badge></>}</TableCell>
            <TableCell>{setting(collection.before)}<Arrow />{setting(collection.after)}</TableCell>
            <TableCell className="whitespace-normal text-muted-foreground">{collection.after === null ? "Members don't follow it any more" : 'Members follow it'}</TableCell></TableRow>)}
          {h.items.map(item => <TableRow key={`${item.kind}:${item.id}`}>
            <TableCell className="whitespace-normal [overflow-wrap:anywhere]">{itemName(item)} <KindBadge kind={item.kind} />{!item.item && <> <Badge variant="outline">Not in the Library</Badge></>}</TableCell>
            <TableCell>{shown(item.before, item.on_before, unset(item))}<Arrow />{shown(item.after, item.on_after, unset(item))}</TableCell>
            <TableCell>{item.on_before === item.on_after ? <span className="text-muted-foreground">Stays {onOff(item.on_after).toLowerCase()}</span>
              : <Badge variant={item.on_after ? 'success' : 'warning'}>Turns {onOff(item.on_after).toLowerCase()}</Badge>}</TableCell>
          </TableRow>)}
        </TableBody></Table></div>}
    </section>)}
  </div>;
}

function SaveSnapshot({ from, label, onSaved }: { from: T.AssignmentPoint; label: string; onSaved: () => void }) {
  const id = useId();
  const [name, setName] = useState('');
  const saving = useMutation(undefined, 'Could not save the snapshot');
  return <form className="flex flex-col gap-2" onSubmit={event => {
    event.preventDefault();
    if (name.trim()) void saving.run(() => api.saveNamedAssignment({ name, from }), () => { toast({ title: `Saved the snapshot ${name.trim()}` }); setName(''); onSaved(); });
  }}>
    <Field><FieldLabel htmlFor={id}>{label}</FieldLabel><div className="flex gap-2">
      <Input id={id} value={name} maxLength={80} placeholder="Name" autoComplete="off" onChange={event => { setName(event.target.value); saving.reset(); }} />
      <Button type="submit" variant="outline" disabled={!name.trim() || saving.pending}><Pending pending={saving.pending}>Save snapshot</Pending></Button></div></Field>
    <ErrorNotice title="Could not save the snapshot" error={saving.error} />
  </form>;
}

function ChangeDetails({ change, onSaved }: { change: T.AssignmentChange; onSaved: () => void }) {
  const load = useCallback(() => api.assignmentChange(change.revision), [change.revision]);
  const details = useResource(load, change.revision), { data, error, loading } = details;
  return <div className="mt-3 flex min-w-0 flex-col gap-3 border-t pt-3">
    <ErrorNotice title="Could not read this change" error={error} read={details} />
    {!data && loading && <Loading rows={2} />}
    {data && (data.comparison ? <Comparison comparison={data.comparison} empty="It changed no setting." />
      : <p className="text-muted-foreground">{change.previous === null ? 'Nothing before it was recorded.' : 'The Assignment before or after it could not be read.'}</p>)}
    {change.complete && <SaveSnapshot from={{ at: 'revision', revision: change.revision }} label={`Save the Assignment of revision ${change.revision} as`} onSaved={onSaved} />}
  </div>;
}

const pageSize = 50;
function Changes({ revision, restore, onSaved }: { revision: number | string; restore: (target: T.RestoreTarget) => void; onSaved: () => void }) {
  const [origin, setOrigin] = useState<T.AssignmentOriginKind | ''>('');
  const [wanted, setWanted] = useState(pageSize);
  const [open, setOpen] = useState<number>();
  const load = useCallback(async () => {
    const query = { ...origin && { origin }, limit: pageSize };
    const found = await api.assignmentHistory(query);
    while (found.more && found.changes.length < wanted) {
      const page = await api.assignmentHistory({ ...query, before: found.changes.at(-1)!.revision });
      found.changes.push(...page.changes); found.more = page.more;
    }
    return found;
  }, [origin, wanted]);
  const changes = useResource(load, revision), { data, error, loading } = changes;
  return <>
    <NativeSelect aria-label="Show changes" value={origin} onChange={event => { setOrigin(event.target.value as typeof origin); setWanted(pageSize); }}>
      <option value="">All changes</option>
      {Object.entries(originLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
    </NativeSelect>
    <ErrorNotice title="Could not load the history" error={error} read={changes} />
    {data?.problem && <Notice tone="warning" title="Part of the history is missing">{data.problem}. The Assignment itself is not affected.</Notice>}
    {!data && loading && <Loading />}
    {data && !data.changes.length && <Nothing title="No changes">{origin ? 'No recorded change was made this way.' : 'Changes to the Assignment show up here.'}</Nothing>}
    {!!data?.changes.length && <ul aria-label="Changes" className="flex flex-col divide-y rounded-lg border">{data.changes.map(change => {
      const expanded = open === change.revision, start = change.previous === null;
      return <li key={change.revision} className="min-w-0 p-3">
        <div className="flex flex-wrap items-center gap-2">
          <Button size="icon-xs" variant="ghost" aria-expanded={expanded} aria-label={`Details of revision ${change.revision}`} onClick={() => setOpen(expanded ? undefined : change.revision)}>
            <ChevronRight className={cn('transition-transform', expanded && 'rotate-90')} /></Button>
          <div className="min-w-40 flex-1"><p className="font-medium [overflow-wrap:anywhere]">{summary(change)}</p>
            <p className="text-xs text-muted-foreground">{originOf(change)} · <When seconds={change.at} /> · Revision {change.revision}{change.values > 1 && ` · ${plural(change.values, 'setting')}`}</p></div>
          <div className="flex items-center gap-2">
            {!start && change.complete && !change.renamed && <Button size="sm" variant="outline" aria-label={`Undo revision ${change.revision}`} onClick={() => restore({ what: 'undo', revision: change.revision })}>Undo…</Button>}
            {change.complete && (change.revision === data.revision ? <Badge variant="secondary">Now</Badge>
              : <Button size="sm" variant="outline" aria-label={`Restore revision ${change.revision}`} onClick={() => restore({ what: 'revision', revision: change.revision })}>Restore…</Button>)}
          </div>
        </div>
        {expanded && <ChangeDetails change={change} onSaved={onSaved} />}
      </li>;
    })}</ul>}
    {data?.more && <Button variant="outline" className="self-center" disabled={loading} onClick={() => setWanted(data.changes.length + pageSize)}><Pending pending={loading}>Show older changes</Pending></Button>}
  </>;
}

function Snapshot({ snapshot, revision, restore, changed }: { snapshot: T.NamedAssignment; revision: number | string; restore: () => void; changed: () => void }) {
  const { name } = snapshot;
  const [mode, setMode] = useState<'compare' | 'rename'>();
  const [to, setTo] = useState(name);
  const renaming = useMutation(undefined, 'Could not rename the snapshot');
  const load = useCallback(() => api.compareAssignments({ from: { at: 'now' }, to: { at: 'snapshot', name } }), [name]);
  const compared = useResource(load, revision, undefined, mode === 'compare');
  const toggle = (next: NonNullable<typeof mode>) => { setTo(name); renaming.reset(); setMode(mode === next ? undefined : next); };
  return <li className="min-w-0 p-3">
    <div className="flex flex-wrap items-center gap-2">
      <div className="min-w-40 flex-1"><p className="font-medium [overflow-wrap:anywhere]">{name}</p>
        <p className="text-xs text-muted-foreground">Saved <When seconds={snapshot.at} /> · Revision {snapshot.revision}</p></div>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="outline" aria-expanded={mode === 'compare'} aria-label={`Compare ${name} with now`} onClick={() => toggle('compare')}>Compare</Button>
        <Button size="sm" variant="outline" aria-label={`Restore ${name}`} onClick={restore}>Restore…</Button>
        <Button size="sm" variant="outline" aria-expanded={mode === 'rename'} aria-label={`Rename ${name}`} onClick={() => toggle('rename')}>Rename</Button>
        <Confirm label="Delete" ariaLabel={`Delete ${name}`} title={`Delete the snapshot ${name}?`} confirmLabel="Delete snapshot" failure="Could not delete the snapshot"
          description="The snapshot is gone for good. The Assignment stays as it is now." action={() => api.deleteNamedAssignment({ name })} onDone={changed} />
      </div>
    </div>
    {mode === 'rename' && <form className="mt-3 flex flex-col gap-2" onSubmit={event => { event.preventDefault(); void renaming.run(() => api.renameNamedAssignment({ name, to }), () => { setMode(undefined); changed(); }); }}>
      <div className="flex gap-2"><Input autoFocus aria-label={`New name of ${name}`} value={to} maxLength={80} autoComplete="off" onChange={event => { setTo(event.target.value); renaming.reset(); }} />
        <Button type="submit" variant="outline" disabled={!to.trim() || renaming.pending}><Pending pending={renaming.pending}>Rename</Pending></Button></div>
      <ErrorNotice title="Could not rename the snapshot" error={renaming.error} /></form>}
    {mode === 'compare' && <div className="mt-3 flex flex-col gap-3 border-t pt-3">
      <ErrorNotice title="Could not compare" error={compared.error} read={compared} />
      {compared.data ? <><p className="text-muted-foreground">From the Assignment now to this snapshot:</p><Comparison comparison={compared.data} empty="The Assignment is the same now." /></>
        : compared.loading && <Loading rows={2} />}</div>}
  </li>;
}
function Snapshots({ snapshots, revision, restore, changed }: {
  snapshots: ReturnType<typeof useResource<T.NamedAssignment[]>>; revision: number | string; restore: (target: T.RestoreTarget) => void; changed: () => void;
}) {
  const { data, error, loading } = snapshots;
  return <>
    <SaveSnapshot from={{ at: 'now' }} label="Save the Assignment as it is now" onSaved={changed} />
    <ErrorNotice title="Could not load the snapshots" error={error} read={snapshots} />
    {!data && loading && <Loading />}
    {data && !data.length && <Nothing title="No snapshots">Save the Assignment under a name to go back to it later.</Nothing>}
    {!!data?.length && <ul aria-label="Snapshots" className="flex flex-col divide-y rounded-lg border">{data.map(snapshot => <Snapshot key={snapshot.name} snapshot={snapshot}
      revision={revision} restore={() => restore({ what: 'snapshot', name: snapshot.name })} changed={changed} />)}</ul>}
  </>;
}

const toggleKey = ({ harness, kind, id }: T.AssignmentToggle) => JSON.stringify([harness, kind, id]);
/** Shows what an undo or a restore would do, and does exactly that. */
function Restore({ target, revision, back, done, busy }: { target: T.RestoreTarget; revision: number | string; back: () => void; done: () => void; busy: (busy: boolean) => void }) {
  const undo = target.what === 'undo';
  const collections = useContext(Collections);
  const [include, setInclude] = useState<T.AssignmentToggle[]>([]);
  const load = useCallback(() => api.previewAssignmentRestore({ target, include }), [target, include]);
  const { data, error, loading, refresh } = useResource(load, revision);
  const applying = useMutation(undefined, undo ? 'Could not undo the change' : 'Could not restore the Assignment');
  const { pending } = applying;
  useEffect(() => { busy(pending); return () => busy(false); }, [busy, pending]);
  const nothing = !!data && !data.changes.harnesses.length && !data.changes.new_harnesses_default;
  const count = (kinds: T.PlacementView['kind'][]) => data?.placements?.filter(placement => kinds.includes(placement.kind)).length ?? 0;
  const [placed, removed, left] = [count(['create', 'update']), count(['remove']), count(['conflict'])];
  const names = (list: string[]) => list.join(', ');
  return <>
    <ErrorNotice title="Could not work out what this changes" error={error} read={{ loading, refresh }} />
    {!data && loading && <Loading />}
    {data && <>
      <Comparison comparison={data.changes} empty={undo ? 'Nothing to undo: these settings are back already.' : 'Nothing to restore: the Assignment is the same now.'} />
      {data.changed_since.length > 0 && <fieldset className="flex flex-col gap-2 rounded-lg border p-3"><legend className="px-1 font-medium">Changed since</legend>
        <p className="text-muted-foreground">These were changed again later and stay as they are. Select those to undo too.</p>
        {data.changed_since.map(since => {
          const key = toggleKey(since), collection = since.kind === 'collection';
          const name = collection ? `the collection ${since.collection ?? since.id}` : itemName(since);
          const unset = collection || follows(collections, since.id) ? ['not set', 'not set'] : ['uses the default', 'used the default'];
          return <label key={key} className="flex items-start gap-2 [overflow-wrap:anywhere]">
          <Checkbox checked={include.some(toggle => toggleKey(toggle) === key)} disabled={pending}
            onCheckedChange={checked => setInclude(old => checked ? [...old, { harness: since.harness, kind: since.kind, id: since.id }] : old.filter(toggle => toggleKey(toggle) !== key))} />
          <span>{name} in {since.harness}: {since.now === null ? unset[0] : onOff(since.now).toLowerCase()} now, {since.before === null ? unset[1] : onOff(since.before).toLowerCase()} before</span></label>; })}
      </fieldset>}
      {data.missing_harnesses.length > 0 && <Notice title="Not in use here now">{names(data.missing_harnesses)}: the settings are saved, and apply once sk1ll uses the Harness again.</Notice>}
      {data.new_harnesses.length > 0 && <Notice title="Not part of it">{names(data.new_harnesses)} had no settings of its own then, so it uses the default for new Harnesses.</Notice>}
      {!nothing && <p role="status" className="text-muted-foreground">{data.placements === null ? "What this does to the files in your Harnesses can't be told now."
        : placed || removed || left ? [placed && `Adds or updates ${plural(placed, 'item')} in your Harnesses.`, removed && `Takes ${plural(removed, 'item')} out of your Harnesses.`,
          left && `Leaves ${plural(left, 'item')} alone that you changed there.`].filter(Boolean).join(' ') : 'No files in your Harnesses change.'}</p>}
    </>}
    <ErrorNotice title={undo ? 'Could not undo the change' : 'Could not restore the Assignment'} error={applying.error} />
    <DialogFooter>
      <Button variant="outline" disabled={pending} onClick={back}><ArrowLeft data-icon="inline-start" />Back</Button>
      <Button disabled={!data || !!error || loading || nothing || pending} onClick={() => void applying.run(async () => {
        try { return await api.restoreAssignment({ target, include, fingerprint: data!.fingerprint }); } catch (e) { void refresh(); throw e; }
      }, ({ errors }) => {
        const title = undo ? 'Change undone' : 'Assignment restored';
        toast(errors?.length ? { title: `${title}, but not everywhere`, description: errors.join('\n'), tone: 'destructive' } : { title, description: 'You can undo this in the history too.' });
        done();
      })}><Pending pending={pending}>{undo ? 'Undo change' : 'Restore Assignment'}</Pending></Button>
    </DialogFooter>
  </>;
}

/** What changed this Machine's Assignment, and the way back: undo one change, or restore a revision or a named snapshot. */
export function AssignmentHistory({ revision, linked, changed, close }: { revision: number; linked: boolean; changed: () => void; close: () => void }) {
  const [tab, setTab] = useState<'changes' | 'snapshots'>('changes');
  const [target, setTarget] = useState<T.RestoreTarget>();
  const [busy, setBusy] = useState(false);
  // Counts what this dialog changed itself, besides what the Daemon announces.
  const [own, setOwn] = useState(0);
  const read = `${revision}/${own}`;
  const snapshots = useResource(api.namedAssignments, read);
  const collections = useResource(api.collections, read);
  const saved = () => setOwn(n => n + 1);
  const title = useRef<HTMLHeadingElement>(null);
  const step = useRef(target);
  // The button that led to this step is gone.
  useEffect(() => { if (step.current !== target) title.current?.focus(); step.current = target; }, [target]);
  const { close: leave, ...exit } = useDialogExit(close);
  const describe = (): { title: string; description: ReactNode } => {
    if (target?.what === 'undo') return { title: `Undo revision ${target.revision}?`, description: 'This takes back what that change set and leaves the rest of the Assignment as it is now.' };
    if (target) return { title: target.what === 'revision' ? `Restore revision ${target.revision}?` : `Restore ${target.name}?`,
      description: "This replaces the whole Assignment of this Machine. The one you have now stays in the history." };
    return { title: 'Assignment history', description: `What changed the Skills and Rules this Machine's Harnesses get.${linked ? " A linked Machine keeps its own history: undo changes to its Assignment there." : ''}` };
  };
  const words = describe();
  return <Collections value={collections.data?.collections ?? []}><Dialog {...exit} onOpenChange={open => { if (!open && !busy) leave(); }}>
    <DialogContent busy={busy} className="sm:max-w-2xl">
      <DialogHeader><DialogTitle ref={title} tabIndex={-1} className="pr-8 leading-snug outline-none [overflow-wrap:anywhere]">{words.title}</DialogTitle><DialogDescription>{words.description}</DialogDescription></DialogHeader>
      {target ? <Restore key={JSON.stringify(target)} target={target} revision={read} busy={setBusy} back={() => setTarget(undefined)} done={() => { setTarget(undefined); setTab('changes'); saved(); changed(); }} />
        : <><Segmented label="Show" value={tab} onChange={setTab} className="justify-self-start" options={[{ value: 'changes', label: 'Changes' }, { value: 'snapshots', label: 'Snapshots', count: snapshots.data?.length }]} />
          {tab === 'changes' ? <Changes revision={read} restore={setTarget} onSaved={saved} /> : <Snapshots snapshots={snapshots} revision={read} restore={setTarget} changed={saved} />}</>}
    </DialogContent>
  </Dialog></Collections>;
}
