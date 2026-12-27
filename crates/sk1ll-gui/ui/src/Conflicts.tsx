import { useCallback, useState, type ReactNode } from 'react';
import { Check, ChevronRight } from 'lucide-react';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from '@/components/ui/card';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog';
import { toast } from './toast';
import { api } from './api';
import { useMutation, useResource, type Resource } from './hooks';
import { itemLabels } from './draftReview';
import { plural } from './model';
import { reverseUnified } from './textDiff';
import { Details, DiffView, ErrorNotice, Loading, Nothing, Notice, Pending, SectionTitle, When } from './shared';
import type { ConflictView, DiffView as DiffResponse, RecoveryState } from './types';
import { forApp } from './wording';

type Adopted = { name: string; item?: string };

// The Daemon's diff turns the Harness content into the Draft's. Here the other content is what's new: green, against the Draft in red.
function ConflictDiff({ diff: { data, error, loading }, displaced }: { diff: Resource<DiffResponse>; displaced: boolean }) {
  return <div className="mt-1.5 flex flex-col gap-1.5"><div className="text-xs">
    <p className="text-success-foreground">+ {displaced ? 'Recovered copy' : 'Harness version'}</p>
    <p className="text-destructive-foreground">− Draft version</p></div>
    <ErrorNotice error={error} title="Could not read the diff" />{loading && !data && <Loading rows={2} />}
    {data?.target && <p className="text-xs break-all">Draft destination <code className="font-mono">{data.target}</code></p>}
    {data && <DiffView diff={reverseUnified(data.diff)} label="Conflict diff" />}</div>;
}
const contentOf = (diff?: DiffResponse) => diff && JSON.stringify([diff.target, diff.diff]);
// Confirms one way out of an entry. `diff` is what the choice is about: if it changes while the dialog is open, it needs
// another look first.
function Decision({ label, ariaLabel, title, description, confirmLabel = label, variant, triggerVariant, disabled, failure, action, done, diff, onOpenChange }: {
  label: string; ariaLabel: string; title: string; description: ReactNode; confirmLabel?: string; variant: 'default' | 'destructive'; triggerVariant: 'outline' | 'destructive-outline';
  disabled: boolean; failure: string; action: () => Promise<() => void>; done: () => void; diff?: { data?: DiffResponse; view: ReactNode }; onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [reviewed, setReviewed] = useState<string>();
  const [showDiff, setShowDiff] = useState(false);
  const mutation = useMutation(done, failure);
  const change = (next: boolean) => {
    if (mutation.pending) return;
    if (next) { mutation.reset(); setReviewed(contentOf(diff?.data)); setShowDiff(false); }
    setOpen(next); onOpenChange?.(next);
  };
  const current = contentOf(diff?.data);
  // The card's diff was closed, so the first one read is the one to compare with.
  if (open && reviewed === undefined && current !== undefined) setReviewed(current);
  const stale = open && !mutation.pending && reviewed !== undefined && current !== undefined && reviewed !== current;
  return <Dialog open={open} onOpenChange={change}>
    <DialogTrigger render={<Button variant={triggerVariant} size="sm" aria-label={ariaLabel} disabled={disabled} />}>{label}</DialogTrigger>
    <DialogContent busy={mutation.pending} className={showDiff ? 'sm:max-w-2xl' : undefined}><DialogHeader><DialogTitle className="[overflow-wrap:anywhere]">{title}</DialogTitle>
      <DialogDescription>{description}</DialogDescription></DialogHeader>
      {stale && <Notice title="Content changed. Review required" tone="destructive"><p>The diff is no longer the one you saw.</p>
        <div><Button variant="outline" onClick={() => { setReviewed(current); setShowDiff(true); }}>Review updated diff</Button></div></Notice>}
      {showDiff && !stale && diff?.view}
      <ErrorNotice error={mutation.error} title={failure} /><DialogFooter>
        <Button variant="outline" disabled={mutation.pending} onClick={() => change(false)}>Cancel</Button>
        <Button variant={variant} disabled={disabled || stale || mutation.pending} onClick={() => void mutation.run(action, finish => { setOpen(false); onOpenChange?.(false); finish(); })}>
          <Pending pending={mutation.pending}>{confirmLabel}</Pending></Button>
      </DialogFooter></DialogContent></Dialog>;
}
// The item a recovered copy went into, from the path Adopt wrote to.
function itemAt(path: string): string | undefined {
  const rule = /(?:^|[/\\])instructions[/\\]([^/\\]+)\.md$/.exec(path), skill = /(?:^|[/\\])(?:personal|imported)[/\\]([^/\\]+)[/\\]?$/.exec(path);
  return rule ? `rule:${rule[1]}` : skill ? `skill:${skill[1]}` : undefined;
}
const STATE_LABEL: Record<RecoveryState, string> = { unchanged: 'Automatic copy', changed: 'Needs a decision', overwritten: 'Your replaced edit' };
const STATE_BADGE = { unchanged: 'secondary', changed: 'warning', overwritten: 'info' } as const satisfies Record<RecoveryState, string>;
const STATE_NOTE: Record<RecoveryState, string> = {
  overwritten: 'You chose to replace or discard this edit. The copy stays until you bring it back or delete it.',
  changed: 'This may be the only copy of a change. Bring it back into the Draft, or delete it if you no longer need it.',
  unchanged: 'sk1ll kept this when it replaced the file. It may be deleted automatically after 10 minutes.',
};
// A Daemon older than `state` sends only the flags it is made from.
const stateOf = (entry: ConflictView): RecoveryState => entry.state ?? (entry.overwritten ? 'overwritten' : entry.changed ? 'changed' : 'unchanged');
function Conflict({ entry, displaced, revision, changed, adopted, expanded }: {
  entry: ConflictView; displaced: boolean; revision: number; expanded: boolean; changed: () => void; adopted: (adopted: Adopted) => void;
}) {
  const { harness, name, conflict_kind: kind } = entry;
  const target = { harness, name, kind: kind! };
  // Recovered content needs the user only while it holds a change they didn't choose to overwrite;
  // Adopt is offered only where it can tell where it goes.
  const state = stateOf(entry);
  const [open, setOpen] = useState(expanded && !(displaced && state === 'unchanged'));
  const [deciding, setDeciding] = useState(false);
  const load = useCallback(() => api.conflictDiff(displaced ? { id: entry.id! } : { harness, name, kind: kind! }), [entry.id, harness, name, kind, displaced]);
  // Read only while it matters, also behind a closed diff once a dialog asks about it.
  const diff = useResource(load, revision, undefined, open || deciding);
  // sk1ll never replaces what it didn't put there. Such a rule file can still go into the Draft; a skill can't.
  const overwritable = entry.overwritable !== false, canAdopt = entry.adoptable && (displaced || overwritable || kind === 'rule');
  const view = <ConflictDiff diff={diff} displaced={displaced} />;
  const attention = !displaced || state === 'changed';
  return <Card size="default" className="relative border pt-0 ring-0">
    {attention && <span aria-hidden className="absolute inset-y-0 left-0 w-1 bg-warning" />}
    <CardHeader className="border-b border-border bg-muted/40 py-3">
      <CardTitle className="flex flex-wrap items-center gap-2"><h3 className="min-w-0 font-medium [overflow-wrap:anywhere]">{entry.name}</h3>
        <Badge variant="outline">{entry.harness}</Badge>
        {displaced && <Badge variant={STATE_BADGE[state]}>{STATE_LABEL[state]}</Badge>}</CardTitle>
      <CardDescription className="font-mono text-xs break-all">{entry.dest}</CardDescription>
      {!displaced && typeof entry.detected_at === 'number' && <p className="text-xs text-muted-foreground">Edited <When seconds={entry.detected_at} /></p>}
    </CardHeader>
    <CardContent className="flex flex-col gap-2">
      {entry.reason && <p>{forApp(entry.reason)}</p>}
      {displaced && <p className="text-xs text-muted-foreground">{STATE_NOTE[state]}</p>}
      {(entry.path || entry.displaced_at !== undefined) && <Details className="text-xs" rows={[
        ...entry.path ? [['Kept at', <code className="font-mono break-all">{entry.path}</code>] as [string, ReactNode]] : [],
        ...entry.displaced_at !== undefined ? [['Kept since', <When seconds={entry.displaced_at} />] as [string, ReactNode]] : [],
      ]} />}
      <Collapsible open={open} onOpenChange={setOpen}><CollapsibleTrigger render={<Button variant="ghost" className="group/diff" aria-label={`${open ? 'Hide' : 'Show'} diff for ${entry.name} in ${entry.harness}`} />}><ChevronRight className="transition-transform group-data-panel-open/diff:rotate-90" />{open ? 'Hide diff' : 'Show diff'}</CollapsibleTrigger><CollapsibleContent>{open && view}</CollapsibleContent></Collapsible>
      {!canAdopt && (displaced || overwritable) && <p className="text-xs text-muted-foreground">{displaced
        ? 'sk1ll can\'t tell which item this came from, so it can\'t bring it back. Copy what you need from the path above by hand.'
        : 'This Harness combines Rules in one file, so its version can\'t be kept from here. Copy the edits you want into the Rules in the Library first.'}</p>}
      {!displaced && !overwritable && <p className="text-xs text-muted-foreground">sk1ll didn't put this here, so it won't replace it. To use the Draft version, move or rename what is at this path.</p>}
    </CardContent>
    <CardFooter className="flex-wrap gap-2 border-t">
      {canAdopt && <Decision label={displaced ? 'Bring back into Draft' : 'Keep Harness version'} variant="default" triggerVariant="outline" ariaLabel={displaced ? `Bring back ${entry.name} from ${entry.harness}` : `Keep Harness version of ${entry.name} in ${entry.harness}`}
        disabled={displaced && !entry.id} failure={displaced ? 'Not brought back' : 'Harness version not kept'} diff={{ data: diff.data, view }} onOpenChange={setDeciding}
        title={displaced ? `Bring ${entry.name} back into the Draft?` : `Keep the version of ${entry.name} from ${entry.harness}?`}
        description={<>{displaced ? 'The copy' : `The ${entry.harness} version`} at <code className="font-mono break-all">{displaced ? entry.path ?? entry.dest : entry.dest}</code> replaces
          {entry.items.length ? itemLabels(entry.items) : entry.name} in this Machine's Draft, and goes into every Harness where it is on. If the item has uncommitted changes, they are kept as a copy in Recovered content.</>}
        action={async () => {
          const path = displaced ? await api.adoptDisplaced(entry.id!) : undefined;
          if (!displaced) await api.adopt(target);
          const name = path?.split(/[/\\]/).at(-1) ?? entry.name;
          return () => { adopted({ name, item: (path && itemAt(path)) ?? entry.item ?? entry.items[0] }); toast({ title: displaced ? `${name} is back in the Draft` : `Harness version of ${name} is in the Draft`, description: path }); };
        }} done={changed} />}
      {(displaced || overwritable) && <Decision label={displaced ? 'Delete copy' : 'Use Draft version'} variant="destructive" triggerVariant="destructive-outline" failure={displaced ? 'Copy not deleted' : 'Harness version not replaced'}
        diff={displaced ? undefined : { data: diff.data, view }} onOpenChange={displaced ? undefined : setDeciding}
        ariaLabel={displaced ? `Delete copy of ${entry.name} from ${entry.harness}` : `Use Draft version of ${entry.name} in ${entry.harness}`} title={displaced ? `Delete the copy of ${entry.name}?` : `Use the Draft version of ${entry.name} in ${entry.harness}?`}
        description={displaced ? <>This can't be undone. It deletes the copy kept at <code className="font-mono break-all">{entry.path ?? entry.dest}</code>; the Draft and your Harnesses stay as they are.</>
          : <>This replaces the edit at <code className="font-mono break-all">{entry.dest}</code> with the version in this Machine's Draft. A copy of the edit is kept under Recovered content.</>}
        action={async () => {
          await (displaced ? api.discardDisplaced(entry.id!) : api.overwrite(target));
          return () => { toast(displaced ? { title: `Copy of ${entry.name} deleted` } : { title: `${entry.harness} has the Draft version of ${entry.name}`, description: 'A copy of the edit is kept under Recovered content.' }); };
        }} done={changed} disabled={displaced && !entry.id} />}
    </CardFooter>
  </Card>;
}
// Discards what was listed when its dialog opened: an entry that arrives meanwhile stays.
function DiscardAll({ entries, changed }: { entries: ConflictView[]; changed: () => void }) {
  const [listed, setListed] = useState(entries);
  const undecided = listed.filter(entry => stateOf(entry) === 'changed').length;
  return <Decision label="Delete all copies" ariaLabel="Delete all recovered copies" variant="destructive" triggerVariant="destructive-outline" failure="Copies not deleted" disabled={false}
    title={`Delete ${plural(listed.length, 'copy', 'copies')}?`} onOpenChange={open => { if (open) setListed(entries); }}
    description={<>This can't be undone. It deletes everything listed under Recovered content; the Draft and your Harnesses stay as they are.{undecided > 0
      && <> <strong>{undecided === 1 ? '1 of them may be the only copy of a change' : `${undecided} of them may be the only copies of a change`}.</strong></>}</>}
    action={async () => {
      const { left } = await api.discardRecovered({ ids: listed.flatMap(entry => entry.id ?? []) });
      return () => left.length
        ? toast({ title: `${plural(left.length, 'copy', 'copies')} not deleted`, description: [...new Set(left.map(entry => entry.error))].join('\n'), tone: 'warning' })
        : toast({ title: 'Copies deleted' });
    }} done={changed} />;
}
function Section({ title, description, action, children }: { title: string; description: string; action?: ReactNode; children: ReactNode }) {
  return <section className="flex flex-col gap-3"><div className="flex items-start justify-between gap-4"><div><SectionTitle>{title}</SectionTitle>
    <p className="text-sm text-muted-foreground">{description}</p></div>{action && <div className="shrink-0">{action}</div>}</div>{children}</section>;
}
export function InDraft({ name, item, reviewDraft }: { name?: string; item?: string; reviewDraft: (item?: string) => void }) {
  return name ? <Notice title={`${name} is in the Draft`}>Review it, then commit.
    <div><Button variant="outline" size="default" onClick={() => reviewDraft(item)}>Review Draft</Button></div></Notice> : null;
}
export function Conflicts({ revision, changed, reviewDraft }: { revision: number; changed: () => void; reviewDraft: (item?: string) => void }) {
  const [adopted, setAdopted] = useState<Adopted>();
  const conflicts = useResource(api.conflicts, revision);
  const displaced = useResource(api.recovered, revision);
  const ready = (!conflicts.loading || !!conflicts.data) && (!displaced.loading || !!displaced.data);
  const total = (conflicts.data?.length ?? 0) + (displaced.data?.length ?? 0);
  return <>
    <InDraft {...adopted} reviewDraft={reviewDraft} />
    <ErrorNotice error={conflicts.error} /><ErrorNotice error={displaced.error} />
    {!ready && <Loading rows={2} />}
    {ready && conflicts.data?.length === 0 && displaced.data?.length === 0 && <Nothing icon={Check} title="No Conflicts">Every Harness has what this Machine's Draft says.</Nothing>}
    {ready && !!conflicts.data?.length && <Section title="Harness conflicts" description="These were changed outside sk1ll, so it left them alone. Choose which version to keep.">
      {conflicts.data.map(entry => <Conflict key={`${entry.harness}/${entry.name}/${entry.dest}`} entry={entry} revision={revision} expanded={total <= 3} displaced={false} changed={changed} adopted={setAdopted} />)}
    </Section>}
    {ready && !!displaced.data?.length && <Section title="Recovered content" description="Copies sk1ll kept when it replaced a file or you discarded changes. Bring one back into the Draft, or delete it for good."
      action={displaced.data.length > 1 && <DiscardAll entries={displaced.data} changed={changed} />}>
      {displaced.data.map(entry => <Conflict key={entry.id} entry={entry} revision={revision} expanded={total <= 3} displaced changed={changed} adopted={setAdopted} />)}
    </Section>}
  </>;
}
