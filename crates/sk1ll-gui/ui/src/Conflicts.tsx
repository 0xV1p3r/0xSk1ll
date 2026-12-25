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

type Adopted = { name: string; item?: string };

// The Daemon's diff turns the Harness content into the Draft's. Here the other content is what's new: green, against the Draft in red.
function ConflictDiff({ diff: { data, error, loading }, displaced, adoptable }: { diff: Resource<DiffResponse>; displaced: boolean; adoptable: boolean }) {
  return <div className="mt-1.5 flex flex-col gap-1.5"><div className="text-xs">
    <p className="text-success-foreground">+ {displaced ? 'Recovered content' : 'Harness edit'}{adoptable && ' (Adopt keeps this)'}</p>
    <p className="text-destructive-foreground">− Draft ({displaced ? 'Discard' : 'Overwrite'} keeps this)</p></div>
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
const STATE_LABEL: Record<RecoveryState, string> = { unchanged: 'Unchanged', changed: 'Changed', overwritten: 'Overwritten' };
const STATE_BADGE = { unchanged: 'secondary', changed: 'warning', overwritten: 'info' } as const satisfies Record<RecoveryState, string>;
const STATE_NOTE: Record<RecoveryState, string> = {
  overwritten: 'Overwritten: your edit is kept here. Adopt it to bring it back into the Draft, or Discard it once you no longer need it.',
  changed: 'It holds a change no other copy may have. Adopt it, or Discard it once you no longer need it.',
  unchanged: 'Unchanged since sk1ll set it aside. A routine copy is removed on its own after a while.',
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
  const view = <ConflictDiff diff={diff} displaced={displaced} adoptable={entry.adoptable} />;
  const attention = !displaced || state === 'changed';
  const canAdopt = entry.adoptable;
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
      {entry.reason && <p>{entry.reason}</p>}
      {displaced && <p className="text-xs text-muted-foreground">{STATE_NOTE[state]}</p>}
      {(entry.path || entry.displaced_at !== undefined) && <Details className="text-xs" rows={[
        ...entry.path ? [['Recovery path', <code className="font-mono break-all">{entry.path}</code>] as [string, ReactNode]] : [],
        ...entry.displaced_at !== undefined ? [['Recovered', <When seconds={entry.displaced_at} />] as [string, ReactNode]] : [],
      ]} />}
      <Collapsible open={open} onOpenChange={setOpen}><CollapsibleTrigger render={<Button variant="ghost" className="group/diff" aria-label={`${open ? 'Hide' : 'Show'} diff for ${entry.name} in ${entry.harness}`} />}><ChevronRight className="transition-transform group-data-panel-open/diff:rotate-90" />{open ? 'Hide diff' : 'Show diff'}</CollapsibleTrigger><CollapsibleContent>{open && view}</CollapsibleContent></Collapsible>
      {!entry.adoptable && <p className="text-xs text-muted-foreground">{displaced
        ? 'sk1ll can\'t tell which item this came from, so it can\'t be adopted. Copy what you need from the recovery path by hand.'
        : 'This Harness combines Rules in one file. Move its edits into the Draft by hand before Overwrite.'}</p>}
    </CardContent>
    <CardFooter className="flex-wrap gap-2 border-t">
      {canAdopt && <Decision label="Adopt" variant="default" triggerVariant="outline" confirmLabel="Adopt into Draft" ariaLabel={`Adopt ${entry.name} from ${entry.harness}`}
        disabled={!entry.adoptable || (displaced && !entry.id)} failure="Adopt failed" diff={{ data: diff.data, view }} onOpenChange={setDeciding}
        title={`Adopt ${entry.name} into the Draft?`}
        description={<>{displaced ? 'The recovered content' : `The ${entry.harness} Harness edit`} at <code className="font-mono break-all">{displaced ? entry.path ?? entry.dest : entry.dest}</code> replaces
          this item in this Machine's Draft. Any existing Draft changes to {entry.items.length ? itemLabels(entry.items) : entry.name} are overwritten.</>}
        action={async () => {
          const path = displaced ? await api.adoptDisplaced(entry.id!) : undefined;
          if (!displaced) await api.adopt(target);
          const name = path?.split(/[/\\]/).at(-1) ?? entry.name;
          return () => { adopted({ name, item: (path && itemAt(path)) ?? entry.item ?? entry.items[0] }); toast({ title: `${name} adopted into Draft`, description: path }); };
        }} done={changed} />}
      <Decision label={displaced ? 'Discard' : 'Overwrite'} variant="destructive" triggerVariant="destructive-outline" failure={displaced ? 'Discard failed' : 'Overwrite failed'}
        diff={displaced ? undefined : { data: diff.data, view }} onOpenChange={displaced ? undefined : setDeciding}
        ariaLabel={`${displaced ? 'Discard' : 'Overwrite'} ${entry.name} in ${entry.harness}`} title={`${displaced ? 'Discard' : 'Overwrite'} ${entry.name} in ${entry.harness}?`}
        description={displaced ? <>Permanently remove recovered content for {entry.name} from {entry.harness} at <code className="font-mono break-all">{entry.path ?? entry.dest}</code>. The Draft is unchanged.</>
          : <>Replace {entry.name} in {entry.harness} at <code className="font-mono break-all">{entry.dest}</code> with the content in this Machine's Draft and Baseline. Your Harness edit moves to Recovered content, where you can still Adopt it.</>}
        action={async () => {
          await (displaced ? api.discardDisplaced(entry.id!) : api.overwrite(target));
          return () => { toast({ title: `${entry.name} ${displaced ? 'discarded' : 'overwritten'}`, description: displaced ? undefined : 'Your edit is kept in Recovered content.' }); };
        }} done={changed} disabled={displaced && !entry.id} />
    </CardFooter>
  </Card>;
}
// Discards what was listed when its dialog opened: an entry that arrives meanwhile stays.
function DiscardAll({ entries, changed }: { entries: ConflictView[]; changed: () => void }) {
  const [listed, setListed] = useState(entries);
  const undecided = listed.filter(entry => stateOf(entry) === 'changed').length;
  return <Decision label="Discard all" ariaLabel="Discard all recovered content" variant="destructive" triggerVariant="destructive-outline" failure="Discard failed" disabled={false}
    title={`Discard ${plural(listed.length, 'recovered entry', 'recovered entries')}?`} onOpenChange={open => { if (open) setListed(entries); }}
    description={<>Permanently remove everything listed under Recovered content. The Draft is unchanged.{undecided > 0
      && <> <strong>{undecided === 1 ? '1 entry holds a change' : `${undecided} entries hold changes`} no other copy may have.</strong></>}</>}
    action={async () => {
      const { left } = await api.discardRecovered({ ids: listed.flatMap(entry => entry.id ?? []) });
      return () => left.length
        ? toast({ title: `${plural(left.length, 'entry', 'entries')} not discarded`, description: [...new Set(left.map(entry => entry.error))].join('\n'), tone: 'warning' })
        : toast({ title: 'Recovered content discarded' });
    }} done={changed} />;
}
function Section({ title, description, action, children }: { title: string; description: string; action?: ReactNode; children: ReactNode }) {
  return <section className="flex flex-col gap-3"><div className="flex items-start justify-between gap-4"><div><SectionTitle>{title}</SectionTitle>
    <p className="text-sm text-muted-foreground">{description}</p></div>{action && <div className="shrink-0">{action}</div>}</div>{children}</section>;
}
export function InDraft({ name, item, reviewDraft }: { name?: string; item?: string; reviewDraft: (item?: string) => void }) {
  return name ? <Notice title={`${name} is in the Draft`}>Review it in the Draft, then Commit it to the Baseline.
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
    {ready && conflicts.data?.length === 0 && displaced.data?.length === 0 && <Nothing icon={Check} title="No Conflicts">Every Harness matches this Machine's Draft.</Nothing>}
    {ready && !!conflicts.data?.length && <Section title="Harness conflicts" description="Adopt copies a Harness edit into the Draft. Overwrite replaces it with the Draft.">
      {conflicts.data.map(entry => <Conflict key={`${entry.harness}/${entry.name}/${entry.dest}`} entry={entry} revision={revision} expanded={total <= 3} displaced={false} changed={changed} adopted={setAdopted} />)}
    </Section>}
    {ready && !!displaced.data?.length && <Section title="Recovered content" description="Content saved when a Harness file was replaced or a Draft item was restored. Changed content needs your decision; an edit you overwrote or restored waits here until you adopt or discard it. Adopt copies it into the Draft. Discard permanently removes the saved content."
      action={displaced.data.length > 1 && <DiscardAll entries={displaced.data} changed={changed} />}>
      {displaced.data.map(entry => <Conflict key={entry.id} entry={entry} revision={revision} expanded={total <= 3} displaced changed={changed} adopted={setAdopted} />)}
    </Section>}
  </>;
}
