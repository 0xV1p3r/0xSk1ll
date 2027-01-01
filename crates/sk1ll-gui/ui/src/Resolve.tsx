import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { api, errorStatus } from './api';
import { useMutation, useResource } from './hooks';
import { itemNames, plural, shortSha, splitItem } from './model';
import { DiffView, ErrorNotice, KindBadge, Loading, Notice, Pending, Segmented, When } from './shared';
import { unifiedDiff } from './textDiff';
import { toast } from './toast';
import { discardTyped } from './typed';
import type { CommitInfo, Divergence, Overlap, PullResult, Settlement } from './types';

// A choice belongs to both versions it was made between: when either moves on, it is asked again.
const keyOf = (overlap: Overlap) => JSON.stringify([overlap.path, overlap.ours, overlap.theirs]);
// Text the user wrote for a file, and the versions (`keyOf`) it merges. It outlives them: only the user throws it away.
type Written = { path: string; key: string; text: string };
const markers = /^(<{7}|>{7}) /m;

function Commits({ title, commits }: { title: string; commits: CommitInfo[] }) {
  return <section className="min-w-0 rounded-md border"><h3 className="border-b px-3 py-2 text-sm font-medium">{title}</h3>
    <ul className="divide-y">{commits.map(commit => <li key={commit.id} className="px-3 py-2 text-sm"><p className="[overflow-wrap:anywhere]">{commit.subject}</p>
      <p className="text-xs text-muted-foreground"><code className="font-mono">{shortSha(commit.id)}</code> · <When seconds={commit.at} focusable={false} />{commit.items.length > 0 && ` · ${itemNames(commit.items)}`}</p></li>)}</ul></section>;
}
function Earlier({ written, id, children }: { written: Written; id: string; children: ReactNode }) {
  return <Field className="rounded-md border border-warning/40 p-3"><FieldLabel htmlFor={id}>Your earlier merge</FieldLabel>{children}
    <Textarea id={id} readOnly className="max-h-60 font-mono text-xs" spellCheck={false} value={written.text} /></Field>;
}
function Settle({ overlap, theirs, settled, earlier, disabled, choose, write, reuse }: { overlap: Overlap; theirs: string; settled?: Settlement; /** Written for versions that have moved on. */ earlier?: Written; disabled: boolean; choose: (take: Settlement['take']) => void; write: (text: string) => void; reuse: (earlier: Written) => void }) {
  const { kind, name } = splitItem(overlap.item);
  const note = overlap.binary ? "Not text, so take one side's file." : overlap.ours === null ? `Deleted on this Machine, changed on ${theirs}.` : overlap.theirs === null ? `Changed on this Machine, deleted on ${theirs}.` : undefined;
  const id = `merge-${encodeURIComponent(overlap.path)}`;
  return <li className="flex flex-col gap-2 p-3"><div className="flex flex-wrap items-center gap-2"><span className="font-medium [overflow-wrap:anywhere]">{name}</span><KindBadge kind={kind} />
    <code className="min-w-0 flex-1 font-mono text-xs [overflow-wrap:anywhere] text-muted-foreground">{overlap.path}</code>
    <fieldset disabled={disabled}><Segmented label={`Version of ${overlap.path}`} value={settled?.take ?? null} options={[{ value: 'ours', label: 'This Machine' }, { value: 'theirs', label: theirs.charAt(0).toUpperCase() + theirs.slice(1) },
      ...(overlap.binary ? [] : [{ value: 'content' as const, label: 'Edit' }])]}
      onChange={choose} /></fieldset></div>
    {note && <p className="text-sm text-muted-foreground">{note}</p>}
    {earlier && <Earlier written={earlier} id={`${id}-earlier`}><p className="text-sm text-muted-foreground">This file changed after you wrote this. Compare it with the versions below before you use it.</p>
      {!overlap.binary && <Button className="self-start" size="sm" variant="outline" disabled={disabled} onClick={() => reuse(earlier)}>Use my earlier merge</Button>}</Earlier>}
    {settled?.take === 'content' ? <Field><FieldLabel htmlFor={id}>Merged text</FieldLabel>
      <Textarea id={id} className="max-h-96 min-h-48 font-mono text-xs" spellCheck={false} disabled={disabled} value={settled.text} aria-invalid={markers.test(settled.text)} onChange={event => write(event.target.value)} />
      {markers.test(settled.text) && <p className="text-sm text-warning-foreground">{'Lines starting with <<<<<<<, ======= or >>>>>>> mark where the versions differ. Keep the text you want between them, then remove those lines.'}</p>}</Field>
      : !overlap.binary && <><p className="text-xs"><span className="text-destructive-foreground">− This Machine</span> · <span className="text-success-foreground">+ {theirs.charAt(0).toUpperCase() + theirs.slice(1)}</span></p><DiffView className="max-h-72" label={`${overlap.path}: this Machine's version against ${theirs}`} diff={unifiedDiff(overlap.path, overlap.ours, overlap.theirs)} /></>}
  </li>;
}
/** Reviews a history that diverged from this Machine's, and merges it. */
export function ResolveDialog({ divergence, gone, name, onClose, changed, reviewDraft }: { divergence: Divergence; /** The two no longer diverge: someone else merged them. */ gone: boolean; name: string; onClose: () => void; changed: () => void; reviewDraft: () => void }) {
  const load = useCallback(() => api.divergence(divergence.source), [divergence.source]);
  const preview = useResource(load, divergence.commit), merge = useMutation(changed, 'Merge failed');
  const [taken, setTaken] = useState<Record<string, Settlement['take']>>({});
  const [written, setWritten] = useState<Written[]>([]);
  const [message, setMessage] = useState('');
  const [moved, setMoved] = useState(false);
  const { close, ...exit } = useDialogExit(onClose);
  const data = preview.data;
  // The commits the choices were made for. New ones are announced as soon as they are read.
  const sides = data && `${data.ours} ${data.theirs}`;
  const [reviewed, setReviewed] = useState<string>();
  if (sides && reviewed === undefined) setReviewed(sides);
  const arrived = moved || (!!sides && reviewed !== undefined && sides !== reviewed);
  const settled: Record<string, Settlement | undefined> = Object.fromEntries((data?.overlaps ?? []).map(overlap => {
    const key = keyOf(overlap), take = taken[key];
    return [key, take === 'content' ? { take, text: written.find(value => value.key === key)?.text ?? overlap.merged ?? overlap.ours ?? overlap.theirs ?? '' } : take && { take }];
  }));
  const earlierOf = (path: string, key?: string) => written.filter(value => value.path === path && value.key !== key).at(-1);
  const write = (overlap: Overlap, text: string) => {
    const key = keyOf(overlap);
    setTaken(previous => ({ ...previous, [key]: 'content' }));
    setWritten(previous => [...previous.filter(value => value.key !== key), { path: overlap.path, key, text }]);
  };
  // What it replaces becomes the earlier text in turn.
  const reuse = (overlap: Overlap, earlier: Written) => {
    const key = keyOf(overlap);
    setTaken(previous => ({ ...previous, [key]: 'content' }));
    setWritten(previous => [...previous.flatMap(value => value === earlier ? [] : value.key === key ? { ...value, key: `${key} replaced` } : value), { ...earlier, key }]);
  };
  const leaving = useRef(false);
  const leave = (action: () => void) => { if (!merge.pending && !leaving.current && ((!written.length && !message.trim()) || discardTyped())) { leaving.current = true; action(); } };
  const noLonger = gone && !merge.pending;
  const open = data?.overlaps.filter(overlap => { const choice = settled[keyOf(overlap)]; return !choice || (choice.take === 'content' && markers.test(choice.text)); }).length ?? 0;
  // Written for a file that no longer differs on both sides.
  const orphans = [...new Map(written.map(value => [value.path, value])).values()].filter(value => !data?.overlaps.some(overlap => overlap.path === value.path));
  const finish = (result: PullResult | undefined) => {
    if (!result) return;
    if (result.state === 'diverged') { setMoved(true); void preview.refresh(); return; }
    toast(result.state === 'blocked' ? { title: 'Merged, but not finished here', description: `${result.items.length ? itemNames(result.items) : 'A file'} changed meanwhile. Choose a version in Draft.`, tone: 'warning' }
      : { title: `Merged with ${name}` });
    onClose();
  };
  return <Dialog {...exit} onOpenChange={next => { if (!next) leave(close); }}><DialogContent busy={merge.pending} className="sm:max-w-[min(56rem,calc(100%-4rem))]">
    <DialogHeader><DialogTitle>Merge changes from {name}</DialogTitle>
      <DialogDescription>This Machine and {name} have diverged: each has commits the other doesn't. Merging makes one commit with the changes of both, which linked Machines then apply. Until then, nothing changes on either side.</DialogDescription></DialogHeader>
    <ErrorNotice title="Could not read both sides" error={preview.error} read={preview} />{preview.loading && !data && <Loading />}
    {noLonger ? <Notice title="Nothing left to merge" tone="warning">This Machine and {name} no longer diverge.{written.length > 0 && ' What you wrote is below. Copy what you still need before you close.'}</Notice>
      : arrived && <Notice title="New commits arrived" tone="warning">Review the merge again. Choices for unchanged files are kept, and so is the text you wrote.</Notice>}
    {data && <><div className="grid gap-3 sm:grid-cols-2"><Commits title="Only on this Machine" commits={data.our_commits} /><Commits title={`Only on ${name}`} commits={data.their_commits} /></div>
      <p className="text-sm">{data.incoming.length ? <>This Machine gets changes to <span className="font-medium">{itemNames(data.incoming)}</span>.</> : 'No item changes on this Machine.'}</p>
      {data.draft_clashes.length > 0 && <Notice title="Your Draft changes the same items" tone="warning" action={<Button size="sm" variant="outline" onClick={() => leave(() => { onClose(); reviewDraft(); })}>Review Draft</Button>}>Commit or discard your changes to {itemNames(data.draft_clashes)} first.</Notice>}
      {data.overlaps.length > 0 && <section><h3 className="mb-2 text-sm font-medium">Changed on both sides</h3><ul aria-label="Files changed on both sides" className="divide-y rounded-md border">
        {data.overlaps.map(overlap => <Settle key={overlap.path} overlap={overlap} theirs={name} settled={settled[keyOf(overlap)]} earlier={earlierOf(overlap.path, keyOf(overlap))} disabled={merge.pending}
          choose={take => setTaken(previous => ({ ...previous, [keyOf(overlap)]: take }))} write={text => write(overlap, text)} reuse={earlier => reuse(overlap, earlier)} />)}</ul></section>}
      {orphans.map(value => <Earlier key={value.path} written={value} id={`merge-${encodeURIComponent(value.path)}-earlier`}><p className="text-sm text-muted-foreground"><code className="font-mono text-xs [overflow-wrap:anywhere]">{value.path}</code> no longer differs on both sides, so this text isn't part of the merge.</p></Earlier>)}
      <Field><FieldLabel htmlFor="merge-message">Message</FieldLabel><Input id="merge-message" value={message} disabled={merge.pending} placeholder="Optional" onChange={event => setMessage(event.target.value)} /></Field></>}
    <ErrorNotice title="Merge failed" error={merge.error} />
    <DialogFooter>{open > 0 && <span className="mr-auto self-center text-sm text-muted-foreground" role="status">{plural(open, 'file')} left to decide</span>}
      <Button variant="outline" disabled={merge.pending} onClick={() => leave(close)}>{noLonger ? 'Close' : 'Cancel'}</Button>
      <Button disabled={!data || noLonger || preview.loading || open > 0 || data.draft_clashes.length > 0 || merge.pending} onClick={() => void merge.run(async () => {
        setMoved(false); setReviewed(sides);
        try {
          return await api.resolveDivergence({ ours: data!.ours, theirs: data!.theirs, message: message.trim() || undefined,
            settled: Object.fromEntries(data!.overlaps.map(overlap => [overlap.path, settled[keyOf(overlap)]!])) });
        } catch (error) {
          if (errorStatus(error) !== 409) throw error;
          await preview.refresh(); setMoved(true);
        }
      }, finish)}><Pending pending={merge.pending}>Merge and commit</Pending></Button></DialogFooter>
  </DialogContent></Dialog>;
}
