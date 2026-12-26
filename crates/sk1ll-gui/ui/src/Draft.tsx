import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { ArrowUpFromLine, Check, ChevronRight, TriangleAlert } from 'lucide-react';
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
import { plural, pullToast, pushToast, splitItem } from './model';
import { Action, ChangeBadge, DiffView, ErrorNotice, KindBadge, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, diffCounts } from './shared';
import { captureReview, confirmReview, itemLabel, itemLabels, loadDraft, reconcileReview, reviewedItems, type DraftReview } from './draftReview';
import type { DraftEntry, CommitResponse, PullKeepResult, PullResult, StatusView } from './types';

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
function DraftItem({ item, change, paths, diff, diffError, checked, toggle, disabled, open, onOpenChange, unpushed }: {
  item: string; change: DraftEntry['change']; paths: string[]; diff: string; diffError?: string; checked: boolean; toggle: () => void; disabled: boolean; open: boolean; onOpenChange: (open: boolean) => void; unpushed: boolean;
}) {
  const { kind, name } = splitItem(item);
  return <Collapsible open={open} onOpenChange={onOpenChange} data-item={item} className="min-w-0 max-w-full scroll-mt-14 px-3.5 py-3">
    <div className="flex flex-wrap items-center gap-3">
      <Checkbox aria-label={`Select ${item}`} checked={checked} onCheckedChange={toggle} disabled={disabled} />
      {/* For the pointer: the keyboard has the Diff button. */}
      <CollapsibleTrigger tabIndex={-1} className="min-w-0 cursor-pointer text-left text-sm font-medium [overflow-wrap:anywhere] outline-none hover:underline hover:underline-offset-4">{name}</CollapsibleTrigger>
      <KindBadge kind={kind} /><ChangeBadge change={change} />{unpushed && <Badge variant="info">Unpushed</Badge>}<Counts diff={diff} />
      <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground" title={paths.join(', ')}>{paths.join(', ')}</span>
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
// What Draft returns to after another screen; the App holds it. `message` is the unsent commit message for `items`,
// kept only once it was edited.
export type DraftSession = { excluded: string[]; expanded: string[]; message?: { items: string[]; text: string } };
export type DraftTarget = { item: string };
// The last commit. `offline`: the connection was down, so the Daemon pushes it later.
type Result = CommitResponse & { offline: boolean };
// A pull before the push turned the commit back into Draft changes. A standalone push reports that only as an error.
const turnedBack = (value: Result, report: StatusView['report']) => !value.pushed && !value.uncommitted
  && value.items.some(item => report.clashes.includes(item) && !report.unpushed.includes(item));
// `target` is a request from another screen to show that item's diff; every new object is applied. `statusAt`: when the
// last status arrived, as one that finds nothing new keeps the same `status`.
export function Draft({ revision, status, statusAt, changed, target, session }: { revision: number; status: StatusView; statusAt?: number; changed: () => void; target?: DraftTarget; session?: RefObject<DraftSession> }) {
  const standalone = status.mode === 'standalone';
  const noOrigin = standalone && !status.has_origin;
  const disconnected = !standalone && status.connection !== 'connected';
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
  // What a commit left unpushed, until a status read after it says what still is.
  const [awaiting, setAwaiting] = useState<{ status: StatusView; statusAt?: number; items: string[]; late?: boolean }>();
  const [pull, setPull] = useState<PullResult>();
  const [keep, setKeep] = useState<{ items: string[]; all: boolean }>();
  const [kept, setKept] = useState<PullKeepResult>();
  const keepTrigger = useRef<HTMLButtonElement>(null);
  const committing = useMutation(changed, 'Commit failed');
  const restoring = useMutation(changed, 'Restore failed');
  const keeping = useMutation(changed, 'Keep mine failed');
  const prefill = useMutation(undefined, 'Commit message failed');
  const push = useMutation(changed, 'Push failed');
  const saving = committing.pending || restoring.pending;
  const pushNow = () => void push.run(api.push, value => { setResult(undefined); setAwaiting(undefined); toast(pushToast(value)); });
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
  useEffect(() => {
    if (!awaiting || (status === awaiting.status && statusAt === awaiting.statusAt)) return;
    // A read that was already running still has the items in Draft: wait for the next one, once.
    const before = !awaiting.late && awaiting.items.some(item => status.report.drafts.includes(item) && !status.report.unpushed.includes(item));
    setAwaiting(before ? { ...awaiting, status, statusAt, late: true } : undefined);
  }, [awaiting, status, statusAt]);
  // Latched: resolving the clash doesn't make the commit complete.
  useEffect(() => {
    if (!result || awaiting || !turnedBack(result, status.report)) return;
    setResult({ ...result, uncommitted: true });
    memory.current.message ??= { items: result.items, text: result.message };
  }, [result, awaiting, status, memory]);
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
  const blocked = status.report.blocked || status.report.clashes.length > 0;
  const clashes = status.report.clashes;
  const keepItems = keep?.all ? clashes : keep?.items ?? [];
  const allExpanded = !!data?.length && data.every(entry => expanded.includes(entry.item));
  const pullAction = (size: 'sm' | 'default') => !noOrigin && <Action label="Pull Baseline" failure="Pull failed" size={size} action={async () => { const value = await api.pull(); setPull(value); setKept(undefined); toast(pullToast(value)); }} onDone={changed} />;
  // Without an origin there is nowhere to push to.
  const unpushed = noOrigin ? [] : [...new Set([...status.report.unpushed, ...awaiting?.items ?? []])];
  // The commit still waits for its push, unless the Daemon or another window pushed it since.
  const notPushed = result && !result.uncommitted && !result.pushed && (!standalone || !!result.push_error) && result.items.some(item => unpushed.includes(item)) ? result : undefined;
  const refused = notPushed ? !!notPushed.push_refused : !!status.report.push_refused;
  const reason = notPushed ? notPushed.offline ? 'It goes to the Server when this Machine reconnects.' : notPushed.push_error
    : refused ? `The Server refused the last push: ${status.report.push_refused}. Fix what it names and commit the fix.` : undefined;
  const waiting = !!notPushed || refused;

  // An edited message belongs to the items it was written for, also once some more are checked.
  const editedFor = (items: string[]) => { const edited = memory.current.message; return edited?.items.some(item => items.includes(item)) ? edited : undefined; };
  const openCommit = () => {
    if (!data) return;
    setResult(undefined); committing.reset(); push.reset();
    const review = captureReview(data, items), edited = editedFor(review.items);
    if (edited) { prefill.reset(); setCommit({ review, message: edited.text }); }
    else void prefill.run(() => api.commitMessage(review.items), value => setCommit({ review, message: value.message }));
  };
  const closeCommit = () => { prefill.reset(); setCommit(undefined); };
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
      void prefill.run(() => api.commitMessage(review.items), value => { if (!editedFor(review.items)) setCommit(previous => previous && { ...previous, message: value.message }); });
  };
  const canCommit = !!commit?.message.trim() && !!commitReview?.items.length && !commitReview.changes.length && !reviewDisabled && !prefill.pending;
  const submitCommit = () => {
    if (!canCommit || !commit || !commitReview) return;
    void committing.run(async (): Promise<Result | undefined> => {
      const committed = await saveReviewed(commitReview, review => setCommit(value => value && { ...value, review }),
        () => api.commit({ items: commitReview.items, message: commit.message, reviewed: reviewedItems(commitReview) }));
      if (!committed) return;
      const value: Result = { ...committed, offline: false };
      if (standalone && status.has_origin && pushAfterCommit) {
        try { await api.push(); return { ...value, pushed: true, push_error: null }; } catch (e) {
          const failed = { ...value, push_error: errorMessage(e) }, after = await api.status().catch(() => undefined);
          return { ...failed, uncommitted: !!after && turnedBack(failed, after.report) };
        }
      }
      return { ...value, offline: !value.push_refused && (disconnected || !!value.push_error?.startsWith('offline:')) };
    }, value => {
      if (!value) return;
      setResult(value); setCommit(undefined);
      if (value.uncommitted) return;
      memory.current.message = undefined;
      leave(value.items);
      if (!value.pushed) setAwaiting({ status, statusAt, items: value.items });
      if (value.push_error && !value.offline) toast({ title: 'Committed, not pushed', description: value.push_error, tone: 'warning' });
    });
  };
  const submitRestore = () => {
    if (!restoreReview || restoreReview.changes.length || !restoreCount || reviewDisabled) return;
    void restoring.run(async () => {
      return saveReviewed(restoreReview, review => setRestore(value => value && { review }),
        () => api.restore({ items: restoreReview.items, all: false, reviewed: reviewedItems(restoreReview) }));
    }, done => {
      if (!done) return;
      toast({ title: 'Restore complete', description: done.kept?.length || done.overwritten?.length ? 'What you discarded is kept in Recovered content.' : undefined }); leave(restoreReview.items); setRestore(undefined);
      setResult(previous => previous?.uncommitted ? undefined : previous);
    });
  };
  const openRestore = (trigger: HTMLButtonElement, restored: string[]) => { if (data) { restoring.reset(); restoreTrigger.current = trigger; setRestore({ review: captureReview(data, restored) }); } };
  const openKeep = (trigger: HTMLButtonElement, value: { items: string[]; all: boolean }) => { keeping.reset(); keepTrigger.current = trigger; setKeep(value); };
  const dismissResult = <Button variant="ghost" size="sm" onClick={() => setResult(undefined)}>Dismiss</Button>;
  return <>
    {!!status.keep_report?.length && <Notice title="Interrupted Keep mine" tone="destructive">
      An interrupted Keep mine left your versions in Recovery. Adopt each one you want back in Conflicts → Recovered content, or run the command shown.
      <ul className="flex flex-col gap-1" aria-label="Kept versions in recovery">{status.keep_report.map(u => <li key={`${u.item}:${u.entry ?? u.error}`} className="text-xs">
        <span className="font-medium">{splitItem(u.item).name}</span>: {u.error}{u.entry && <> <code className="font-mono">sk1ll recover adopt {u.entry}</code></>}</li>)}</ul>
      {status.keep_report.some(u => !u.entry) && <div><Action label="Dismiss notes" failure="Notes not dismissed" action={api.dismissKeepNotes} onDone={changed} /></div>}</Notice>}
    {result?.uncommitted && <div ref={completion} tabIndex={-1} className="outline-none"><Notice title="Not committed" tone="warning" action={dismissResult}>
      The new Baseline conflicts with these items. Your changes are back in Draft.{blocked && ' Choose Keep mine or Restore for each item below.'}</Notice></div>}
    {blocked && <Notice title="Blocked" tone="destructive"><div className="mt-0! flex flex-col gap-3">
      <p>The new Baseline also changes these items, which this Machine changed too. <strong>Keep mine</strong> pulls the new Baseline and puts your version back on top as Draft: the whole file wins, so the other Machine's change to it is overwritten. <strong>Restore</strong> takes the Baseline's version instead (yours is kept in Recovery), then Pull.</p>
      <ul className="flex flex-col gap-2" aria-label="Clashing items">{clashes.map(item => <li key={item} className="flex flex-wrap items-center gap-2">
        <span className="flex min-w-0 flex-1 items-center gap-2"><span className="truncate font-medium" title={splitItem(item).name}>{splitItem(item).name}</span><KindBadge kind={splitItem(item).kind} /></span>
        <Button size="sm" variant="outline" disabled={noOrigin || busy} aria-label={`Keep mine: ${item}`} onClick={event => openKeep(event.currentTarget, { items: [item], all: false })}>Keep mine</Button>
        <Button size="sm" variant="destructive-outline" aria-label={`Restore ${item}`} disabled={!data?.some(entry => entry.item === item) || reviewDisabled}
          onClick={event => openRestore(event.currentTarget, [item])}>Restore</Button>
      </li>)}</ul>
      <div className="flex flex-wrap gap-2">{clashes.length > 1 && <Button size="sm" variant="outline" disabled={noOrigin || busy} onClick={event => openKeep(event.currentTarget, { items: [], all: true })}>Keep mine for all</Button>}{pullAction('sm')}</div></div></Notice>}
    {kept && !!kept.kept?.length && <Notice title="Kept your version" action={<Button variant="ghost" size="sm" onClick={() => setKept(undefined)}>Dismiss</Button>}>
      Your version of {itemLabels(kept.kept)} is back on top of {kept.pull.state === 'updated' ? `Baseline ${kept.pull.to}` : 'the new Baseline'} as Draft, replacing the other Machine's change. Review its diff below (or run <code className="font-mono text-xs">sk1ll diff {kept.kept.join(' ')}</code>), then Commit.</Notice>}
    <Panel label="Draft">{(standalone || data?.length !== 0 || (status.report.behind && !blocked)) && <PanelToolbar>
      {standalone && !noOrigin && <><Button variant="outline" disabled={push.pending} onClick={pushNow}>Push</Button>{pullAction('default')}</>}
      {data?.length !== 0 && <><Button ref={commitTrigger} disabled={!items.length || prefill.pending || reviewDisabled} onClick={openCommit}>
        <Pending pending={prefill.pending && !commit}>Commit {items.length > 0 ? `(${items.length})` : ''}</Pending></Button>
      <Button variant="destructive-outline" disabled={!items.length || reviewDisabled}
        onClick={event => openRestore(event.currentTarget, items)}>Restore {items.length > 0 ? `(${items.length})` : ''}</Button></>}
      {!!data?.length && <Button variant="outline" onClick={() => setExpanded(allExpanded ? [] : data.map(entry => entry.item))}>{allExpanded ? 'Collapse all' : 'Expand all diffs'}</Button>}
      {noOrigin && <span className="text-xs text-muted-foreground">Add an origin remote to push and pull.</span>}
      {!standalone && status.report.behind && !blocked && <div className="ml-auto">{pullAction('default')}</div>}
    </PanelToolbar>}
    {error && <Inset><ErrorNotice error={error} title="Could not read the Draft" /></Inset>}
    {prefill.error && !commit && <Inset><ErrorNotice error={prefill.error} title="Could not suggest a commit message" /></Inset>}
    {push.error && <Inset><ErrorNotice error={push.error} title="Push failed" /></Inset>}
    {result && !result.uncommitted && !notPushed && (result.pushed || standalone) && <Inset focusRef={completion}><Notice title="Commit complete" tone="success" action={dismissResult}>
      <code className="font-mono text-xs">{result.sha}</code>{!noOrigin && ` ${!result.pushed ? 'Saved to the local repository.' : standalone ? 'Pushed to origin.' : 'Pushed to the Server.'}`}</Notice></Inset>}
    {unpushed.length > 0 && <Inset focusRef={notPushed && completion}><Alert role="status" variant={waiting ? 'warning' : 'default'} className={`px-3 py-2.5 has-[>svg]:grid-cols-[auto_1fr_auto] ${waiting ? '' : 'border-info/30 bg-brand-soft'}`}>
      {waiting ? <TriangleAlert /> : <ArrowUpFromLine />}<AlertTitle>{notPushed ? `Committed, not pushed${notPushed.offline ? ' yet' : ''}` : plural(unpushed.length, 'unpushed item')}</AlertTitle>
      <AlertDescription className="col-start-2 min-w-0">{notPushed && <p><code className="font-mono text-xs">{notPushed.sha}</code></p>}{reason && <p className="text-foreground/85 [overflow-wrap:anywhere]">{reason}</p>}
        <ul className="mt-1 flex flex-wrap gap-1" aria-label="Unpushed items">{unpushed.map(item => <li className="max-w-full truncate rounded border bg-background/40 px-1.5 py-0.5 font-mono text-xs text-foreground/85" key={item} title={item}>{itemLabel(item, unpushed)}</li>)}</ul></AlertDescription>
      <div className="col-start-3 row-span-2 row-start-1 flex items-center gap-2 self-center pl-2">{notPushed && dismissResult}{!refused && <Button size="sm" variant={data?.length ? 'outline' : 'default'} disabled={push.pending} onClick={pushNow}>Push now</Button>}</div></Alert></Inset>}
    {pull?.state === 'updated' && !kept?.kept?.length && <Inset><Notice title="Pull complete">Baseline {pull.to}</Notice></Inset>}
    {loading && !data && <Loading />}{data?.length === 0 && <Nothing className="rounded-none border-0" icon={Check} title="Draft is clean">This Machine has no Draft changes.</Nothing>}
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
          disabled={busy} toggle={() => setExcluded(previous => previous.includes(entry.item) ? previous.filter(item => item !== entry.item) : [...previous, entry.item])} />)}
      </div>
    </FieldSet>}</Panel>
    <Dialog open={!!commit} onOpenChange={open => { if (!open && !committing.pending) closeCommit(); }}>
      <DialogContent className="sm:max-w-2xl" finalFocus={() => { if (!completion.current) return commitTrigger.current; completion.current.focus(); return false; }} busy={committing.pending}
        onKeyDown={(event: KeyboardEvent) => { if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); if (!event.repeat) submitCommit(); } }}><DialogHeader><DialogTitle>{standalone ? 'Commit to local repository' : 'Commit to Baseline'}</DialogTitle>
        <DialogDescription>{commitReview?.items.length ? `${plural(commitReview.items.length, 'Draft item')} selected. Expand an item to review its diff.${standalone ? '' : disconnected ? ' Server disconnected: this commit stays on this Machine until it reconnects.' : ' Commit also pushes to the Server, so other Machines pick it up.'}` : 'No selected items remain in Draft.'}</DialogDescription></DialogHeader>
        {commitReview && <ReviewNotice review={commitReview} disabled={reviewDisabled || loading} accept={acceptCommit} />}
        <ErrorNotice error={error} title="Could not read the Draft" />
        <Field><FieldLabel htmlFor="commit-message">Message</FieldLabel><Textarea id="commit-message"
          value={commit?.message ?? ''} disabled={committing.pending} onChange={e => editMessage(e.target.value)} /></Field>
        {standalone && status.has_origin && <Field orientation="horizontal"><Checkbox id="push-after-commit" checked={pushAfterCommit} onCheckedChange={setPushAfterCommit} disabled={committing.pending} /><FieldLabel htmlFor="push-after-commit">Push after commit</FieldLabel></Field>}
        <ErrorNotice error={prefill.error} title="Could not suggest a commit message" /><ErrorNotice error={committing.error} title="Commit failed" /><DialogFooter>
          <span className="mr-auto hidden self-center text-xs text-muted-foreground sm:inline"><kbd className="rounded border px-1 font-mono text-[10px]">Ctrl Enter</kbd> to commit</span>
          <Button variant="outline" disabled={committing.pending} onClick={closeCommit}>Cancel</Button>
          <Button disabled={!canCommit} aria-keyshortcuts="Control+Enter Meta+Enter" onClick={submitCommit}><Pending pending={committing.pending}>Commit</Pending></Button>
        </DialogFooter></DialogContent></Dialog>
    <Dialog open={!!keep} onOpenChange={open => { if (!open && !keeping.pending) setKeep(undefined); }}>
      <DialogContent finalFocus={keepTrigger} busy={keeping.pending}><DialogHeader>
        <DialogTitle className="[overflow-wrap:anywhere]">Keep your version of {keep?.all ? 'every clashing item' : itemLabels(keepItems)}?</DialogTitle>
        <DialogDescription className="[overflow-wrap:anywhere]">Pull the new Baseline, then put your version of {itemLabels(keepItems)} back on top as a Draft change. The whole file wins: the other Machine's change to {keep?.all || keepItems.length > 1 ? 'these items' : 'this item'} is overwritten in your Draft. Review the diff (or <code className="font-mono text-xs">sk1ll diff</code>) before you Commit.</DialogDescription>
      </DialogHeader>
        <ErrorNotice error={keeping.error} title="Keep mine failed" /><DialogFooter>
          <Button variant="outline" disabled={keeping.pending} onClick={() => setKeep(undefined)}>Cancel</Button>
          <Button variant="destructive" disabled={keeping.pending} onClick={() => {
            if (keep) void keeping.run(() => api.pullKeep(keep), value => {
              setPull(value.pull); setKept(value); setKeep(undefined); setResult(previous => previous?.uncommitted ? undefined : previous);
              if (value.kept?.length) { setExpanded(previous => [...new Set([...previous, ...value.kept ?? []])]); toast({ title: 'Kept your version' }); }
              else toast(pullToast(value.pull));
            });
          }}><Pending pending={keeping.pending}>Keep mine</Pending></Button>
        </DialogFooter></DialogContent>
    </Dialog>
    <Dialog open={!!restore} onOpenChange={open => { if (!open && !restoring.pending) setRestore(undefined); }}>
      <DialogContent className="sm:max-w-2xl" finalFocus={restoreTrigger} busy={restoring.pending}><DialogHeader>
        <DialogTitle>Restore {plural(restoreCount, 'Draft item')}?</DialogTitle>
        <DialogDescription className="[overflow-wrap:anywhere]">Return {restoreReview && restoreCount ? itemLabels(restoreReview.items) : 'no items'} to Baseline. Your {restoreCount === 1 ? 'version is' : 'versions are'} kept in Recovery, where you can still Adopt {restoreCount === 1 ? 'it' : 'them'}.</DialogDescription>
      </DialogHeader>
        {restoreReview && <ReviewNotice review={restoreReview} disabled={reviewDisabled || loading}
          accept={() => setRestore({ review: confirmReview(restoreReview) })} />}
        <ErrorNotice error={error} title="Could not read the Draft" /><ErrorNotice error={restoring.error} title="Restore failed" /><DialogFooter>
          <Button variant="outline" disabled={restoring.pending} onClick={() => setRestore(undefined)}>Cancel</Button>
          <Button variant="destructive" disabled={!restoreCount || !!restoreReview?.changes.length || reviewDisabled} onClick={submitRestore}><Pending pending={restoring.pending}>Restore {restoreCount > 0 ? plural(restoreCount, 'item') : ''}</Pending></Button>
        </DialogFooter></DialogContent>
    </Dialog>
  </>;
}
