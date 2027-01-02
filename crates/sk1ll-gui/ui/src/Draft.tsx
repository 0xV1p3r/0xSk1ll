import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { Check, ChevronRight, CloudUpload, TriangleAlert } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldLabel, FieldSet, FieldLegend } from '@/components/ui/field';
import { Textarea } from '@/components/ui/textarea';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from '@/components/ui/dialog';
import { Badge } from '@/components/ui/badge';
import { toast } from './toast';
import { api, errorMessage, errorStatus } from './api';
import { useMutation, useResource } from './hooks';
import { sourceName } from './machines';
import { plural, pullToast, pushToast, splitItem } from './model';
import { Action, ChangeBadge, DiffView, ErrorNotice, KindBadge, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, diffCounts } from './shared';
import { captureReview, confirmReview, itemLabel, itemLabels, loadDraft, reconcileReview, reviewedItems, type DraftReview } from './draftReview';
import type { DraftEntry, CommitResponse, PeersView, PullKeepResult, PullResult, Source, StatusView } from './types';
import { forApp } from './wording';

function Diff({ item, diff, className }: { item: string; diff: string; className?: string }) {
  return <DiffView diff={diff} label={`Unified diff for ${item}`} empty="No textual diff." className={className} />;
}
function Counts({ diff }: { diff: string }) {
  const { additions, deletions } = diffCounts(diff);
  return <span className="text-xs whitespace-nowrap tabular-nums" aria-label={`+${additions} / −${deletions}`}><span className={additions ? 'text-success-foreground' : 'text-muted-foreground'}>+{additions}</span><span className="text-muted-foreground">{' / '}</span><span className={deletions ? 'text-destructive-foreground' : 'text-muted-foreground'}>−{deletions}</span></span>;
}
// Notices inside the Panel, spaced from its edges.
function Inset({ children, focusRef }: { children: ReactNode; focusRef?: RefObject<HTMLDivElement | null> }) {
  return <div ref={focusRef} tabIndex={focusRef && -1} className="border-b px-3.5 py-3 outline-none">{children}</div>;
}
function DraftItem({ item, change, paths, diff, diffError, checked, toggle, disabled, open, onOpenChange, unpushed, commitOnly }: {
  /** Commits this item and leaves the others, when the user came for it alone. */ commitOnly?: () => void;
  item: string; change: DraftEntry['change']; paths: string[]; diff: string; diffError?: string; checked: boolean; toggle: () => void; disabled: boolean; open: boolean; onOpenChange: (open: boolean) => void; unpushed: boolean;
}) {
  const { kind, name } = splitItem(item);
  return <Collapsible open={open} onOpenChange={onOpenChange} data-item={item} className="min-w-0 max-w-full scroll-mt-14 px-3.5 py-3">
    <div className="flex flex-wrap items-center gap-3">
      <Checkbox aria-label={`Select ${item}`} checked={checked} onCheckedChange={toggle} disabled={disabled} />
      {/* For the pointer: the keyboard has the Diff button. */}
      <CollapsibleTrigger tabIndex={-1} className="min-w-0 cursor-pointer text-left text-sm font-medium [overflow-wrap:anywhere] outline-none hover:underline hover:underline-offset-4">{name}</CollapsibleTrigger>
      <KindBadge kind={kind} /><ChangeBadge change={change} />{unpushed && <Badge variant="info">Not backed up</Badge>}<Counts diff={diff} />
      <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground" title={paths.join(', ')}>{paths.join(', ')}</span>
      {commitOnly && <Button variant="outline" size="sm" disabled={disabled} onClick={commitOnly}>Commit only this</Button>}
      <CollapsibleTrigger render={<Button variant="ghost" size="default" className="group/diff" data-diff aria-label={`Diff for ${item}`} />}>
        <ChevronRight className="transition-transform group-data-panel-open/diff:rotate-90" />Diff</CollapsibleTrigger>
    </div>
    <CollapsibleContent className="min-w-0 max-w-full">{diffError ? <ErrorNotice error={diffError} title="Could not read the diff" /> : <Diff item={item} diff={diff} className="mt-3 ml-7" />}</CollapsibleContent>
  </Collapsible>;
}
function ReviewNotice({ review, disabled, accept }: { review: DraftReview; disabled: boolean; accept: () => void }) {
  const [expanded, setExpanded] = useState<string[]>([]);
  const entries = review.snapshot.filter(entry => review.items.includes(entry.item));
  const allExpanded = entries.length > 0 && entries.every(entry => expanded.includes(entry.item));
  return <><Button variant="outline" size="sm" className="self-start justify-self-start" onClick={() => setExpanded(allExpanded ? [] : entries.map(entry => entry.item))}>{allExpanded ? 'Collapse all' : 'Expand all diffs'}</Button>{review.changes.length > 0 && <Notice title="Draft changed. Review required" tone="destructive">
    <ul className="list-disc pl-4 [overflow-wrap:anywhere]">{review.changes.map(change => <li key={change}>{change}</li>)}</ul>
    <p>Review the updated items below.</p>
    <div><Button variant="outline" size="default" disabled={disabled} onClick={accept}>Review updated Draft</Button></div>
  </Notice>}{entries.map(entry =>
    <Collapsible key={entry.item} open={expanded.includes(entry.item)} onOpenChange={open => setExpanded(previous => open ? [...previous, entry.item] : previous.filter(item => item !== entry.item))} className="min-w-0 max-w-full"><CollapsibleTrigger render={<Button variant="ghost" size="default" className="group/diff -ml-2 h-auto min-h-8 max-w-full shrink flex-wrap justify-start py-1 text-left whitespace-normal" />}>
      <ChevronRight className="transition-transform group-data-panel-open/diff:rotate-90" /><span className="max-w-[calc(100%-2rem)] min-w-0 text-foreground [overflow-wrap:anywhere]">{splitItem(entry.item).name}</span><KindBadge kind={splitItem(entry.item).kind} /><ChangeBadge change={entry.change} /><Counts diff={entry.diff} />
    </CollapsibleTrigger><CollapsibleContent className="min-w-0 max-w-full">{entry.diffError ? <ErrorNotice error={entry.diffError} title="Could not read the diff" /> : <Diff item={entry.item} diff={entry.diff} className="mt-1 mb-2" />}</CollapsibleContent></Collapsible>)}</>;
}
// What discarding does to each kind of change: an item that was never committed goes away.
function discardEffect(review: DraftReview) {
  const of = (change: DraftEntry['change']) => review.snapshot.filter(entry => entry.change === change && review.items.includes(entry.item)).map(entry => entry.item);
  const added = of('added'), modified = of('modified'), deleted = of('deleted'), copies = added.length + modified.length;
  const verb = (items: string[], one: string, many: string) => `${itemLabels(items)} ${items.length === 1 ? one : many}`;
  return [
    modified.length && `${verb(modified, 'goes', 'go')} back to the last commit.`,
    added.length && `${verb(added, 'was never committed, so this removes it', 'were never committed, so this removes them')} from the Library and your Harnesses.`,
    deleted.length && `${verb(deleted, 'comes', 'come')} back as last committed.`,
    copies && `A copy of your ${copies === 1 ? 'version' : 'versions'} is kept under Conflicts → Recovered content.`,
  ].filter(Boolean).join(' ');
}
// What Draft returns to after another screen; the App holds it. `message` is the unsent commit message for `items`,
// kept only once it was edited.
export type DraftSession = { excluded: string[]; expanded: string[]; message?: { items: string[]; text: string } };
export type DraftTarget = { item: string };
// The last commit; `pushed` or `pushError` if it was pushed along with it.
type Result = CommitResponse & { pushed?: boolean; pushError?: string };
// `target` is a request from another screen to show that item's diff; every new object is applied.
export function Draft({ revision, status, peers, changed, target, session, resolve }: { /** Opens the review of a history that diverged. */ resolve?: (source: Source) => void; revision: number; status: StatusView; peers?: PeersView; changed: () => void; target?: DraftTarget; session?: RefObject<DraftSession> }) {
  const { backup, stopped } = status, linked = !!peers?.peers.length;
  // A Machine that diverged applies nothing until the two are merged.
  const apart = status.divergences?.filter(value => value.source !== 'backup') ?? [], apartNames = apart.map(value => sourceName(value.source, peers));
  const reaches = apart.length ? `${apartNames.join(' and ')} ${apart.length === 1 ? 'gets' : 'get'} it after you merge.${(peers?.peers.length ?? 0) > apart.length ? ' Other linked Machines apply it as soon as they are connected.' : ''}`
    : linked ? 'Linked Machines apply it as soon as they are connected.' : '';
  // An update that came from a linked Machine is finished without the backup.
  const fromPeer = !!stopped && stopped.source !== 'backup';
  const canPull = !!backup || fromPeer;
  const incoming = stopped ? sourceName(stopped.source, peers) : 'the backup';
  const theirVersion = stopped?.source === null ? 'the merged version' : `${incoming}'s version`;
  const [pushAfterCommit, setPushAfterCommit] = useState(false);
  // Reads that began before a commit or Restore still hold its items.
  const clock = useRef(0);
  const gone = useRef<{ at: number; items: string[] }>(undefined);
  const load = useCallback(async () => {
    const sent = ++clock.current, entries = await loadDraft(), done = gone.current;
    return done && sent < done.at ? entries.filter(entry => !done.items.includes(entry.item)) : entries;
  }, []);
  const { data, setData, error, loading, refresh } = useResource(load, revision);
  const ownSession = useRef<DraftSession>({ excluded: [], expanded: [] });
  const memory = session ?? ownSession;
  const [excluded, setExcluded] = useState(() => memory.current.excluded);
  const [expanded, setExpanded] = useState(() => memory.current.expanded);
  useEffect(() => { memory.current.excluded = excluded; memory.current.expanded = expanded; }, [memory, excluded, expanded]);
  const [commit, setCommit] = useState<{ review: DraftReview; message: string }>();
  const restoreTrigger = useRef<HTMLButtonElement>(null);
  const commitTrigger = useRef<HTMLButtonElement>(null);
  const completion = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [restore, setRestore] = useState<{ review: DraftReview }>();
  const [result, setResult] = useState<Result>();
  const [pull, setPull] = useState<PullResult>();
  const [keep, setKeep] = useState<{ items: string[]; all: boolean }>();
  const [kept, setKept] = useState<PullKeepResult>();
  const keepTrigger = useRef<HTMLButtonElement>(null);
  const committing = useMutation(changed, 'Commit failed');
  const restoring = useMutation(changed, 'Changes not discarded');
  const keeping = useMutation(changed, 'Your version was not kept');
  // The suggested message fills an open dialog, unless the user writes one first.
  const [suggestion, setSuggestion] = useState({ pending: false, error: '' });
  const asked = useRef(0);
  const suggest = (items: string[]) => {
    const id = ++asked.current;
    setSuggestion({ pending: true, error: '' });
    api.commitMessage(items).then(value => {
      if (id !== asked.current) return;
      setSuggestion({ pending: false, error: '' });
      if (!editedFor(items)) setCommit(previous => previous && { ...previous, message: value.message });
    }, error => { if (id === asked.current) setSuggestion({ pending: false, error: errorMessage(error) }); });
  };
  const stopSuggesting = () => { asked.current++; setSuggestion({ pending: false, error: '' }); };
  const push = useMutation(changed, 'Push failed');
  const saving = committing.pending || restoring.pending;
  const resetPush = push.reset, backedUp = !status.report.unpushed.length;
  // Everything went out meanwhile, whoever pushed it.
  useEffect(() => { if (backedUp) resetPush(); }, [backedUp, resetPush]);
  const pushNow = () => void push.run(api.push, value => { setResult(undefined); toast({ id: 'push', ...pushToast(value) }); });
  // Latch changes across refreshes, even if an item later returns to its reviewed content. A running commit or Restore
  // changes the Draft itself; when it fails, this looks again.
  useEffect(() => {
    if (!data || saving) return;
    setCommit(value => value && { ...value, review: reconcileReview(value.review, data) });
    setRestore(value => value && { review: reconcileReview(value.review, data) });
  }, [data, saving]);
  // An item that comes back to the Draft is a new one: selected and closed.
  useEffect(() => {
    if (!data) return;
    const present = (items: string[]) => items.every(item => data.some(entry => entry.item === item)) ? items : items.filter(item => data.some(entry => entry.item === item));
    setExcluded(present); setExpanded(present);
  }, [data]);
  const shown = useRef<DraftTarget>(undefined);
  useEffect(() => {
    if (!target || !data || shown.current === target) return;
    // An item just adopted may only come with the read that is still running.
    if (!data.some(entry => entry.item === target.item)) { if (!loading) shown.current = target; return; }
    shown.current = target;
    setExpanded(previous => previous.includes(target.item) ? previous : [...previous, target.item]);
    // Once its diff is there, so the page is long enough to scroll.
    requestAnimationFrame(() => {
      const row = [...list.current?.querySelectorAll<HTMLElement>('[data-item]') ?? []].find(element => element.dataset.item === target.item);
      row?.scrollIntoView?.({ block: 'start' });
      row?.querySelector<HTMLElement>('[data-diff]')?.focus({ preventScroll: true });
    });
  }, [target, data, loading]);
  const commitReview = commit && (data && !saving ? reconcileReview(commit.review, data) : commit.review);
  const restoreReview = restore && (data && !saving ? reconcileReview(restore.review, data) : restore.review);
  const restoreCount = restoreReview?.items.length ?? 0;
  const busy = saving || keeping.pending;
  const reviewDisabled = !data || !!error || busy;
  // A click can land while the Draft is being read again: look at what is there now before sending anything.
  const stillReviewed = async (review: DraftReview, latch: (review: DraftReview) => void) => {
    if (!loading) return true;
    const entries = await load();
    setData(entries);
    const next = reconcileReview(review, entries);
    if (next.changes.length) latch(next);
    return !next.changes.length;
  };
  const saveReviewed = async <T,>(review: DraftReview, latch: (review: DraftReview) => void, save: () => Promise<T>) => {
    if (!await stillReviewed(review, latch)) return;
    try { return await save(); }
    catch (error) {
      const message = errorMessage(error);
      if (errorStatus(error) !== 409 || !message.startsWith('Draft changed since review:')) throw error;
      try {
        const entries = await load();
        const next = reconcileReview(review, entries);
        setData(entries);
        latch(next.changes.length ? next : { ...next, changes: [message] });
      } catch {
        latch({ ...review, changes: [message] });
        await refresh();
      }
    }
  };
  // What a finished commit or Restore took out of the Draft leaves the list at once.
  const leave = (items: string[]) => { gone.current = { at: ++clock.current, items }; setData(previous => previous?.filter(entry => !items.includes(entry.item))); };
  const items = data?.map(entry => entry.item).filter(item => !excluded.includes(item)) ?? [];
  const all = !!data?.length && items.length === data.length;
  const pendingItems = status.report.pull_pending;
  const blocked = status.report.blocked || status.report.clashes.length > 0 || !!pendingItems;
  const clashes = status.report.clashes;
  const keepItems = keep?.all ? clashes : keep?.items ?? [];
  const allExpanded = !!data?.length && data.every(entry => expanded.includes(entry.item));
  const pullAction = (size: 'sm' | 'default') => canPull && <Action label={fromPeer ? 'Finish update' : 'Pull from backup'} failure={fromPeer ? 'Update not finished' : 'Pull failed'} size={size} action={async () => { const value = await api.pull(); setPull(value); setKept(undefined); toast({ id: 'pull', ...pullToast(value) }); }} onDone={changed} />;
  const { unpushed, push_refused: refused } = status.report;
  const pushFailed = !!result?.pushError && unpushed.some(item => result.items.includes(item));
  const reason = refused ? `The backup refused the last push: ${refused}. Fix what it names and commit the fix.`
    : backup?.authorization_required ? 'Backup needs authorization.' : pushFailed ? result.pushError : backup?.error ? `The backup is out of reach: ${backup.error}`
    : backup?.automatic ? 'On the way to the backup in the background.' : undefined;
  const pushButton = <Button size="sm" variant="outline" disabled={push.pending} onClick={pushNow}>Push to backup</Button>;
  const waiting = !!refused || pushFailed || !!backup?.authorization_required || !!backup?.error;

  // An edited message belongs to the items it was written for, also once some more are checked.
  const editedFor = (items: string[]) => { const edited = memory.current.message; return edited?.items.some(item => items.includes(item)) ? edited : undefined; };
  const openCommit = (chosen: string[]) => {
    if (!data) return;
    setResult(undefined); committing.reset(); push.reset();
    const review = captureReview(data, chosen), edited = editedFor(review.items);
    setCommit({ review, message: edited?.text ?? '' });
    if (edited) stopSuggesting(); else suggest(review.items);
  };
  const closeCommit = () => { stopSuggesting(); setCommit(undefined); };
  const editMessage = (message: string) => {
    if (!commit) return;
    memory.current.message = message.trim() ? { items: commit.review.items, text: message } : undefined;
    setCommit({ ...commit, message });
  };
  const acceptCommit = () => {
    if (!commitReview) return;
    const review = confirmReview(commitReview);
    setCommit(value => value && { ...value, review });
    // The suggested message names the items.
    if (!editedFor(review.items) && review.items.length && review.items.length !== commitReview.items.length)
      suggest(review.items);
  };
  const canCommit = !!commit?.message.trim() && !!commitReview?.items.length && !commitReview.changes.length && !reviewDisabled && (!suggestion.pending || !!editedFor(commitReview.items));
  const submitCommit = () => {
    if (!canCommit || !commit || !commitReview) return;
    void committing.run(async (): Promise<Result | undefined> => {
      const committed = await saveReviewed(commitReview, review => setCommit(value => value && { ...value, review }),
        () => api.commit({ items: commitReview.items, message: commit.message, reviewed: reviewedItems(commitReview) }));
      if (!committed) return;
      if (!backup || backup.automatic || backup.authorization_required || (!backup.on_commit && !pushAfterCommit)) return committed;
      // The commit stands whatever becomes of the push.
      try { await api.push(); return { ...committed, pushed: true }; } catch (e) { return { ...committed, pushError: errorMessage(e) }; }
    }, value => {
      if (!value) return;
      setResult(value); setCommit(undefined);
      memory.current.message = undefined;
      leave(value.items);
      if (value.pushError) toast({ title: 'Committed, not pushed', description: value.pushError, tone: 'warning' });
    });
  };
  const submitRestore = () => {
    if (!restoreReview || restoreReview.changes.length || !restoreCount || reviewDisabled) return;
    void restoring.run(async () => {
      return saveReviewed(restoreReview, review => setRestore(value => value && { review }),
        () => api.restore({ items: restoreReview.items, all: false, reviewed: reviewedItems(restoreReview) }));
    }, done => {
      if (!done) return;
      toast({ title: 'Changes discarded', description: done.kept?.length || done.overwritten?.length ? 'A copy is kept under Conflicts → Recovered content.' : undefined }); leave(restoreReview.items); setRestore(undefined);
    });
  };
  const openRestore = (trigger: HTMLButtonElement, restored: string[]) => { if (data) { restoring.reset(); restoreTrigger.current = trigger; setRestore({ review: captureReview(data, restored) }); } };
  const openKeep = (trigger: HTMLButtonElement, value: { items: string[]; all: boolean }) => { keeping.reset(); keepTrigger.current = trigger; setKeep(value); };
  const dismissResult = <Button variant="ghost" size="sm" onClick={() => setResult(undefined)}>Dismiss</Button>;
  return <>
    {!!status.keep_report?.length && <Notice title="Keeping your version was interrupted" tone="destructive">
      Your versions of these items are safe, but not back in the Draft. Bring back each one you want under Conflicts → Recovered content.
      <ul className="flex flex-col gap-1" aria-label="Versions not back in the Draft">{status.keep_report.map(u => <li key={`${u.item}:${u.entry ?? u.error}`} className="text-xs">
        <span className="font-medium">{splitItem(u.item).name}</span>: {forApp(u.error)}</li>)}</ul>
      {status.keep_report.some(u => !u.entry) && <div><Action label="Dismiss" ariaLabel="Dismiss items without a copy" failure="Not dismissed" action={api.dismissKeepNotes} onDone={changed} /></div>}</Notice>}
    {blocked && <Notice title="Update blocked" tone="destructive"><div className="mt-0! flex flex-col gap-3">
      {clashes.length > 0 ? <><p>An update from {incoming} changes items you also changed here. Nothing is applied until you choose a version of each.</p>
        <ul className="list-disc pl-4"><li><strong>Keep my version</strong> applies the update, but your whole file replaces the updated one. You can review the difference before you commit.</li>
          <li><strong>Use {theirVersion}</strong> discards your changes to the item. A copy is kept under Conflicts → Recovered content.</li></ul></>
        : <p>An update from {incoming} stopped half-way{pendingItems?.length ? ` at ${itemLabels(pendingItems)}` : ''}. {fromPeer ? 'Finish update' : 'Pull from backup'} continues it.</p>}
      {clashes.length > 0 && <ul className="flex flex-col gap-2" aria-label="Clashing items">{clashes.map(item => <li key={item} className="flex flex-wrap items-center gap-2">
        <span className="flex min-w-0 flex-1 items-center gap-2"><span className="truncate font-medium" title={splitItem(item).name}>{splitItem(item).name}</span><KindBadge kind={splitItem(item).kind} /></span>
        <Button size="sm" variant="outline" disabled={!canPull || busy} aria-label={`Keep my version of ${item}`} onClick={event => openKeep(event.currentTarget, { items: [item], all: false })}>Keep my version</Button>
        <Button size="sm" variant="destructive-outline" aria-label={`Use ${theirVersion} of ${item}`} disabled={!data?.some(entry => entry.item === item) || reviewDisabled}
          onClick={event => openRestore(event.currentTarget, [item])}>Use {theirVersion}</Button>
      </li>)}</ul>}
      <div className="flex flex-wrap gap-2">{clashes.length > 1 && <Button size="sm" variant="outline" disabled={!canPull || busy} onClick={event => openKeep(event.currentTarget, { items: [], all: true })}>Keep my version of all</Button>}{pullAction('sm')}</div></div></Notice>}
    {kept && !!kept.kept?.length && <Notice title="Kept your version" action={<Button variant="ghost" size="sm" onClick={() => setKept(undefined)}>Dismiss</Button>}>
      Your version of {itemLabels(kept.kept)} is in the Draft, on top of the update. It replaces the other change to {kept.kept.length > 1 ? 'these items' : 'this item'}. Review the diff below, then commit.</Notice>}
    <Panel label="Draft">{(!!backup || data?.length !== 0) && <PanelToolbar>
      {backup && <>{(!unpushed.length || refused) && <Button variant="outline" disabled={push.pending} onClick={pushNow}>Push to backup</Button>}{!blocked && pullAction('default')}</>}
      {data?.length !== 0 && <><Button ref={commitTrigger} disabled={!items.length || reviewDisabled} onClick={() => openCommit(items)}>Commit {items.length > 0 ? `(${items.length})` : ''}</Button>
      <Button variant="destructive-outline" disabled={!items.length || reviewDisabled}
        onClick={event => openRestore(event.currentTarget, items)}>Discard changes {items.length > 0 ? `(${items.length})` : ''}</Button></>}
      {!!data?.length && <Button variant="outline" onClick={() => setExpanded(allExpanded ? [] : data.map(entry => entry.item))}>{allExpanded ? 'Collapse all' : 'Expand all diffs'}</Button>}
    </PanelToolbar>}
    {error && <Inset><ErrorNotice error={error} title="Could not read the Draft" read={{ loading, refresh }} /></Inset>}
    {push.error && <Inset><ErrorNotice error={push.error} title="Push failed" /></Inset>}
    {result && <Inset focusRef={completion}><Notice title="Commit complete" tone="success" action={<div className="flex gap-2">{resolve && apart.map((value, i) => <Button key={value.source} size="sm" variant="outline" onClick={() => resolve(value.source)}>Review and merge{apart.length > 1 ? ` ${apartNames[i]}` : ''}</Button>)}{dismissResult}</div>}>
      <code className="font-mono text-xs">{result.sha}</code>{result.pushed ? ' Pushed to the backup.' : ' Saved on this Machine.'}{reaches && ` ${reaches}`}</Notice></Inset>}
    {unpushed.length > 0 && (waiting ? <Inset><Alert role="status" variant="warning" className="px-3 py-2.5 has-[>svg]:grid-cols-[auto_1fr_auto]">
      <TriangleAlert /><AlertTitle>{plural(unpushed.length, 'item')} not backed up yet</AlertTitle>
      <AlertDescription className="col-start-2 min-w-0">{reason && <p className="text-foreground/85 [overflow-wrap:anywhere]">{reason}</p>}
        <ul className="mt-1 flex flex-wrap gap-1" aria-label="Items not backed up">{unpushed.map(item => <li className="max-w-full truncate rounded border bg-background/40 px-1.5 py-0.5 font-mono text-xs text-foreground/85" key={item} title={item}>{itemLabel(item, unpushed)}</li>)}</ul></AlertDescription>
      <div className="col-start-3 row-span-2 row-start-1 flex items-center gap-2 self-center pl-2">{!refused && pushButton}</div></Alert></Inset>
      // Nothing to do about it, so one quiet line.
      : <div role="status" className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b px-3.5 py-2 text-xs text-muted-foreground"><CloudUpload aria-hidden className="size-3.5 shrink-0" />
        <span title={itemLabels(unpushed)}>{plural(unpushed.length, 'item')} not backed up yet</span>{reason && <span>{reason}</span>}<span className="ml-auto">{pushButton}</span></div>)}
    {pull?.state === 'updated' && !kept?.kept?.length && <Inset><Notice title="Pull complete">Now at commit <code className="font-mono text-xs">{pull.to}</code></Notice></Inset>}
    {loading && !data && <Loading />}{data?.length === 0 && <Nothing className="rounded-none border-0" icon={Check} title="No changes">Everything on this Machine is committed.</Nothing>}
    {!!data?.length && <FieldSet className="min-w-0 w-full max-w-full gap-0"><FieldLegend className="sr-only">Draft items</FieldLegend>
      <div ref={list} className="divide-y divide-border">
        <div className="flex items-center gap-3 bg-muted/50 px-3.5 py-2 text-sm">
          <Checkbox aria-label={all ? 'Clear checkboxes' : 'Check all items'} checked={all}
            indeterminate={items.length > 0 && !all} disabled={busy}
            onCheckedChange={() => setExcluded(all ? data.map(entry => entry.item) : [])} />
          <span className="text-muted-foreground">{items.length ? `${items.length} of ${data.length} selected` : plural(data.length, 'Draft item')}</span>
        </div>
        {data.map(entry => <DraftItem key={entry.item} {...entry} checked={items.includes(entry.item)}
          open={expanded.includes(entry.item)} onOpenChange={open => setExpanded(previous => open ? [...previous, entry.item] : previous.filter(item => item !== entry.item))} unpushed={unpushed.includes(entry.item)}
          commitOnly={target?.item === entry.item && data.length > 1 ? () => openCommit([entry.item]) : undefined}
          disabled={busy} toggle={() => setExcluded(previous => previous.includes(entry.item) ? previous.filter(item => item !== entry.item) : [...previous, entry.item])} />)}
      </div>
    </FieldSet>}</Panel>
    <Dialog open={!!commit} onOpenChange={open => { if (!open && !committing.pending) closeCommit(); }}>
      <DialogContent className="sm:max-w-2xl" finalFocus={() => { if (!completion.current) return commitTrigger.current; completion.current.focus(); return false; }} busy={committing.pending}
        onKeyDown={(event: KeyboardEvent) => { if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); if (!event.repeat) submitCommit(); } }}><DialogHeader><DialogTitle>Commit changes</DialogTitle>
        <DialogDescription>{commitReview?.items.length ? `Saves ${plural(commitReview.items.length, 'Draft item')} to this Machine's history.${apart.length ? ` ${reaches}` : linked ? ' Linked Machines apply the commit automatically, without asking.' : ''} Expand an item to review its diff.` : 'No selected items remain in Draft.'}</DialogDescription></DialogHeader>
        {commitReview && <ReviewNotice review={commitReview} disabled={reviewDisabled || loading} accept={acceptCommit} />}
        <ErrorNotice error={error} title="Could not read the Draft" read={{ loading, refresh }} />
        <Field><FieldLabel htmlFor="commit-message">Message</FieldLabel><Textarea id="commit-message" placeholder={suggestion.pending ? 'Suggesting a message…' : undefined} aria-busy={suggestion.pending || undefined}
          value={commit?.message ?? ''} disabled={committing.pending} onChange={e => editMessage(e.target.value)} /></Field>
        {backup?.authorization_required ? <p className="text-sm">Backup is paused until you retry authorization.</p>
          : backup?.on_commit ? <p className="text-sm">After committing, 0xSk1ll will try once to push all pending commits.</p>
          : backup && !backup.automatic && <Field orientation="horizontal"><Checkbox id="push-after-commit" checked={pushAfterCommit} onCheckedChange={setPushAfterCommit} disabled={committing.pending} /><FieldLabel htmlFor="push-after-commit">Push to backup after the commit</FieldLabel></Field>}
        <ErrorNotice error={suggestion.error} title="Could not suggest a commit message" /><ErrorNotice error={committing.error} title="Commit failed" /><DialogFooter>
          <span className="mr-auto hidden self-center text-xs text-muted-foreground sm:inline"><kbd className="rounded border px-1 font-mono text-[10px]">Ctrl Enter</kbd> to commit</span>
          <Button variant="outline" disabled={committing.pending} onClick={closeCommit}>Cancel</Button>
          <Button disabled={!canCommit} aria-keyshortcuts="Control+Enter Meta+Enter" onClick={submitCommit}><Pending pending={committing.pending}>Commit</Pending></Button>
        </DialogFooter></DialogContent></Dialog>
    <Dialog open={!!keep} onOpenChange={open => { if (!open && !keeping.pending) setKeep(undefined); }}>
      <DialogContent finalFocus={keepTrigger} busy={keeping.pending}><DialogHeader>
        <DialogTitle className="[overflow-wrap:anywhere]">Keep your version of {keep?.all ? 'every clashing item' : itemLabels(keepItems)}?</DialogTitle>
        <DialogDescription className="[overflow-wrap:anywhere]">This applies the update from {incoming}, then puts your whole version of {itemLabels(keepItems)} back into the Draft. It replaces the change from {incoming} to {keep?.all || keepItems.length > 1 ? 'these items' : 'this item'}. Review the diff before you commit: linked Machines get your version once you do.</DialogDescription>
      </DialogHeader>
        <ErrorNotice error={keeping.error} title="Your version was not kept" /><DialogFooter>
          <Button variant="outline" disabled={keeping.pending} onClick={() => setKeep(undefined)}>Cancel</Button>
          <Button variant="destructive" disabled={keeping.pending} onClick={() => {
            if (keep) void keeping.run(() => api.pullKeep(keep), value => {
              setPull(value.pull); setKept(value); setKeep(undefined);
              if (value.kept?.length) { setExpanded(previous => [...new Set([...previous, ...value.kept ?? []])]); toast({ title: 'Kept your version' }); }
              else toast(pullToast(value.pull));
            });
          }}><Pending pending={keeping.pending}>Keep my version</Pending></Button>
        </DialogFooter></DialogContent>
    </Dialog>
    <Dialog open={!!restore} onOpenChange={open => { if (!open && !restoring.pending) setRestore(undefined); }}>
      <DialogContent className="sm:max-w-2xl" finalFocus={restoreTrigger} busy={restoring.pending}><DialogHeader>
        <DialogTitle>Discard changes to {plural(restoreCount, 'item')}?</DialogTitle>
        <DialogDescription className="[overflow-wrap:anywhere]">{restoreReview && restoreCount ? discardEffect(restoreReview) : 'No selected items remain in Draft.'}</DialogDescription>
      </DialogHeader>
        {restoreReview && <ReviewNotice review={restoreReview} disabled={reviewDisabled || loading}
          accept={() => setRestore({ review: confirmReview(restoreReview) })} />}
        <ErrorNotice error={error} title="Could not read the Draft" read={{ loading, refresh }} /><ErrorNotice error={restoring.error} title="Changes not discarded" /><DialogFooter>
          <Button variant="outline" disabled={restoring.pending} onClick={() => setRestore(undefined)}>Cancel</Button>
          <Button variant="destructive" disabled={!restoreCount || !!restoreReview?.changes.length || reviewDisabled} onClick={submitRestore}><Pending pending={restoring.pending}>Discard changes</Pending></Button>
        </DialogFooter></DialogContent>
    </Dialog>
  </>;
}
