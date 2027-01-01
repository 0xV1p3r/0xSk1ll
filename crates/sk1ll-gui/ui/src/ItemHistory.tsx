// An item's commits, comparing two of them or one with the Draft, and bringing one back into the Draft (ADR 0017).
import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { ArchiveRestore, ArrowLeft, GitMerge, History } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { api, errorStatus } from './api';
import { useMutation, useResource } from './hooks';
import { plural, shortSha, splitItem, time } from './model';
import { DiffView, ErrorNotice, Loading, Nothing, Notice, Pending, When } from './shared';
import { typeLabels } from './library';
import { toast } from './toast';
import type { DeletedItem, ItemHistory, RestoredRevision, Revision } from './types';
import { forApp } from './wording';

const nameOf = (item: string) => splitItem(item).name;
const changeLabels = { added: 'Added', modified: 'Changed', renamed: 'Renamed', deleted: 'Deleted' } as const;
const changeTones = { added: 'success', modified: 'info', renamed: 'secondary', deleted: 'destructive' } as const;
const draftVersion = 'draft';
const revisionLabel = (revision: Revision) => `${time(revision.at)}: ${revision.subject || shortSha(revision.commit)}`;

function Who({ revision }: { revision: Revision }) {
  const { machine } = revision;
  return <><span title={revision.email}>{revision.author}</span>
    {machine && <span title={machine.source === 'author' ? 'The Machine that is the author of this commit' : 'The Machine named in the message sk1ll wrote for this commit'}> on {machine.name}</span>}</>;
}

/** The item's history with as many pages as asked for, always read from the start: a new commit moves every page. */
async function loadHistory(item: string, pages: number) {
  let history = await api.itemHistory({ item });
  for (let page = 1; page < pages && history.next; page++) {
    const older = await api.itemHistory({ item, after: history.next });
    history = { ...older, revisions: [...history.revisions, ...older.revisions] };
  }
  return history;
}

type ViewProps = {
  /** What names the item for the Daemon: its Item ID, or else its name. */
  item: string; revision: number; disconnected?: string; changed: () => void; reviewDraft: (item: string) => void;
  restored?: (result: RestoredRevision) => void;
};
export function HistoryView({ item, revision, disconnected, changed, reviewDraft, restored }: ViewProps) {
  const [pages, setPages] = useState(1);
  const history = useResource(useCallback(() => loadHistory(item, pages), [item, pages]), revision);
  const [picked, setPicked] = useState<string>();
  const [against, setAgainst] = useState<string>();
  const [restoring, setRestoring] = useState<string>();
  const restoreButton = useRef<HTMLButtonElement>(null);
  const data = history.data;
  const revisions = data?.revisions ?? [];
  // A deleted item opens on the last commit that had it, which is the one to bring back.
  const selected = revisions.find(value => value.commit === picked) ?? revisions.find(value => value.change !== 'deleted') ?? revisions[0];
  const index = selected ? revisions.indexOf(selected) : -1;
  const last = !!data?.next && index === revisions.length - 1;
  // The commit before the last one listed is on the next page, and there is nothing to compare it with until then.
  const loading = history.loading;
  useEffect(() => { if (last && !loading && !history.error) setPages(value => value + 1); }, [last, loading, history.error]);
  if (!data) return history.error ? <ErrorNotice title="Could not read the history" error={history.error} read={history} /> : <Loading />;
  const older = revisions[index + 1];
  const other = against === draftVersion ? draftVersion
    : revisions.some(value => value.commit === against && value !== selected) ? against! : older?.commit ?? draftVersion;
  return <div className="flex min-w-0 flex-col gap-4">
    <ErrorNotice title="Could not read the history" error={history.error} read={history} />
    {data.ambiguous && <Notice title="Older commits are left out">They have an item with this name from before items had IDs, and more than one item could have come from it.</Notice>}
    {!selected ? <Nothing icon={History} title="No commits yet">Commit this item to start its history.</Nothing>
      : <div className="grid min-w-0 gap-4 md:grid-cols-[minmax(15rem,20rem)_minmax(0,1fr)]">
        <div className="flex min-w-0 flex-col gap-2">
          <ol aria-label="Commits, newest first" className="flex max-h-72 min-w-0 flex-col divide-y overflow-y-auto rounded-md border md:max-h-[calc(100dvh-18rem)]">
            {revisions.map(value => <Entry key={value.commit} revision={value} name={data.item} selected={value === selected} pick={() => { setPicked(value.commit); setAgainst(undefined); }} />)}
          </ol>
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground"><span role="status">{revisions.length < data.total ? `${revisions.length} of ${plural(data.total, 'commit')}` : plural(data.total, 'commit')}</span>
            {data.next && <Button variant="outline" size="sm" aria-disabled={loading} onClick={() => { if (!loading) setPages(value => value + 1); }}><Pending pending={loading}>Show older</Pending></Button>}</div>
        </div>
        <section aria-label="Selected commit" className="flex min-w-0 flex-col gap-3">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 flex-1 basis-56"><h3 className="font-medium [overflow-wrap:anywhere]">{selected.subject || 'No message'}</h3>
              <p className="mt-0.5 text-xs text-muted-foreground [overflow-wrap:anywhere]"><Who revision={selected} /> · {time(selected.at)} · <code className="font-mono select-all">{shortSha(selected.commit)}</code></p></div>
            {selected.change !== 'deleted' && <Button ref={restoreButton} variant="outline" disabled={!!disconnected} title={disconnected} onClick={() => setRestoring(selected.commit)}>Restore into Draft…</Button>}
          </div>
          {selected.change === 'deleted' && <p className="text-sm text-muted-foreground">This commit deleted the item. Choose an older one to bring it back.</p>}
          {selected.matched_by === 'path' && <p className="text-xs text-muted-foreground">This commit is from before items had IDs. It was matched by its path.</p>}
          <Compare history={data} selected={selected} other={other} setOther={setAgainst} revision={revision} />
        </section>
      </div>}
    <RestoreDialog item={data.key} commit={restoring} revision={revision} opener={restoreButton} close={() => setRestoring(undefined)} changed={changed}
      done={result => { restored?.(result); announce(result, () => reviewDraft(result.item)); }} />
  </div>;
}

function Entry({ revision, name, selected, pick }: { revision: Revision; name: string; selected: boolean; pick: () => void }) {
  return <li><button type="button" aria-current={selected || undefined} onClick={pick}
    className="flex w-full min-w-0 flex-col gap-1 px-3 py-2 text-left outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset aria-[current]:bg-muted">
    <span className="flex min-w-0 items-baseline justify-between gap-2"><span className="min-w-0 truncate font-medium" title={revision.subject}>{revision.subject || 'No message'}</span></span>
    <span className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground"><Badge variant={changeTones[revision.change]}>{changeLabels[revision.change]}</Badge>
      {revision.merge && <Badge variant="outline" title="A merge that changed this item"><GitMerge aria-hidden />Merge</Badge>}
      <When seconds={revision.at} focusable={false} /></span>
    <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]"><Who revision={revision} /></span>
    {revision.previous ? <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{nameOf(revision.previous)} → {nameOf(revision.item)}</span>
      : revision.item !== name && <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">as {nameOf(revision.item)}</span>}
  </button></li>;
}

function Compare({ history, selected, other, setOther, revision }: { history: ItemHistory; selected: Revision; other: string; setOther: (value: string) => void; revision: number }) {
  const { revisions, key: item } = history;
  const at = revisions.indexOf(selected), otherAt = revisions.findIndex(value => value.commit === other);
  // Always from the older to the newer version.
  const [from, to] = otherAt > at ? [revisions[otherAt], selected] : [selected, revisions[otherAt]];
  const comparison = useResource(useCallback(async () => ({ from: from.commit, to: to?.commit, ...await api.compareRevisions({ item, from: from.commit, to: to?.commit }) }), [item, from.commit, to?.commit]), revision);
  const current = history.exists ? history.draft ? 'The Draft' : 'The version you have now' : 'The Draft, where it is deleted';
  // While another pair loads, the last one's diff would be under the wrong names.
  const shown = comparison.data?.from === from.commit && comparison.data.to === to?.commit ? comparison.data : undefined;
  return <>
    <Field><FieldLabel htmlFor="compare-revision">Compare with</FieldLabel>
      <NativeSelect id="compare-revision" className="w-full max-w-full" value={other} onChange={event => setOther(event.target.value)}>
        <NativeSelectOption value={draftVersion}>{current}</NativeSelectOption>
        {revisions.map((value, i) => value !== selected && <NativeSelectOption key={value.commit} value={value.commit}>{i === at + 1 ? 'The commit before it, ' : ''}{revisionLabel(value)}</NativeSelectOption>)}
      </NativeSelect></Field>
    <p className="text-xs text-muted-foreground"><span className="text-destructive-foreground">−</span> lines are only in {shortSha(from.commit)}; <span className="text-success-foreground">+</span> lines are only in {to ? shortSha(to.commit) : history.draft ? 'the Draft' : 'the version you have now'}.
      {shown?.before && shown.after && shown.before !== shown.after && ` It was renamed from ${nameOf(shown.before)} to ${nameOf(shown.after)}.`}</p>
    <ErrorNotice title="Could not compare them" error={comparison.error} read={comparison} />
    <TooLarge files={shown?.too_large} />
    {shown ? <DiffView diff={shown.diff} label="Changes between the two versions" empty={shown.too_large.length ? 'No other differences.' : 'No differences.'} /> : !comparison.error && <Loading rows={2} />}
  </>;
}
const TooLarge = ({ files }: { files?: string[] }) => files?.length ? <p className="text-xs text-muted-foreground [overflow-wrap:anywhere]">Too large to show: {files.join(', ')}</p> : null;

function announce({ item, recovered, left }: RestoredRevision, run: () => void) {
  const copies = recovered.length ? 'A copy of what it replaced is under Conflicts → Recovered content. ' : '';
  toast({
    title: `${nameOf(item)} restored into Draft`, action: { label: 'Review in Draft', run },
    ...left.length ? { tone: 'warning' as const, description: `${copies}${left.join(', ')} changed while this ran, so it stays as it was saved.` }
      : { description: `${copies}Review it, then commit to keep it.` },
  });
}

type RestoreProps = { item: string; commit?: string; revision: number; opener: RefObject<HTMLButtonElement | null>; close: () => void; changed: () => void; done: (result: RestoredRevision) => void };
function RestoreDialog({ commit, close, opener, ...props }: RestoreProps) {
  const [busy, setBusy] = useState(false);
  return <Dialog open={!!commit} onOpenChange={open => { if (!open && !busy) close(); }}>
    <DialogContent finalFocus={opener} busy={busy} className="sm:max-w-2xl">{commit && <RestoreForm {...props} commit={commit} close={close} setBusy={setBusy} />}</DialogContent>
  </Dialog>;
}

function RestoreForm({ item, commit, revision, close, changed, done, setBusy }: Omit<RestoreProps, 'opener' | 'commit'> & { commit: string; setBusy: (busy: boolean) => void }) {
  // The name typed for a deleted item, and the one the preview is for.
  const [typed, setTyped] = useState<string>();
  const [name, setName] = useState<string>();
  useEffect(() => { const timer = setTimeout(() => setName(typed?.trim() || undefined), 300); return () => clearTimeout(timer); }, [typed]);
  const preview = useResource(useCallback(async () => ({ name, ...await api.previewRestoreRevision({ item, commit, as: name }) }), [item, commit, name]), revision);
  // Agreeing to replace Draft changes counts for the ones that were shown.
  const [agreed, setAgreed] = useState<string>();
  const restore = useMutation(changed, 'Could not restore this version');
  useEffect(() => { setBusy(restore.pending); return () => setBusy(false); }, [restore.pending, setBusy]);
  const data = preview.data;
  const settled = !!data && !preview.loading && !preview.error && data.name === (typed?.trim() || undefined);
  const replacing = !!data && agreed === data.fingerprint;
  const ready = settled && !data.blockers.length && (!data.replaces_draft || replacing);
  const submit = () => { if (ready && !restore.pending) void restore.run(async () => {
    try { return await api.restoreRevision({ item, commit, as: data.name, fingerprint: data.fingerprint, replace_draft: data.replaces_draft }); } catch (error) {
      // It changed since the preview, so show it as it is now.
      if (errorStatus(error) === 409) void preview.refresh();
      throw error;
    }
  }, result => { close(); done(result); }); };
  const files = data ? ([['Added', data.added], ['Changed', data.changed], ['Removed', data.removed]] as const).filter(([, paths]) => paths.length) : [];
  const unchanged = data?.blockers.some(blocker => blocker.kind === 'unchanged');
  return <form className="contents" onSubmit={event => { event.preventDefault(); submit(); }}>
    <DialogHeader><DialogTitle>Restore {data ? nameOf(data.item) : 'this version'} into Draft?</DialogTitle>
      <DialogDescription>This puts the version from commit {shortSha(commit)} into this Machine's Draft and its Harnesses. It makes no commit, and the history stays as it is.{data?.deleted && ' The item is on or off where it was before it was deleted.'}</DialogDescription></DialogHeader>
    <ErrorNotice title="Could not preview this" error={preview.error} read={preview} />
    {(data?.deleted || typed !== undefined) && <Field><FieldLabel htmlFor="restore-name">Name</FieldLabel>
      <Input id="restore-name" value={typed ?? (data ? nameOf(data.item) : '')} readOnly={restore.pending} autoComplete="off" aria-describedby="restore-name-hint" onChange={event => setTyped(event.target.value)} />
      <FieldDescription id="restore-name-hint">Change it if something else has this name now.</FieldDescription></Field>}
    {!data ? !preview.error && <Loading rows={2} /> : <>
      {data.blockers.length > 0 && <Notice tone={unchanged ? 'default' : 'warning'} title={unchanged ? 'Nothing to restore' : "This can't be restored yet"}>
        <ul className="flex flex-col gap-1">{data.blockers.map((blocker, i) => <li key={i}>{unchanged ? 'The item is the same as in this commit already.' : `${forApp(blocker.message)}.`}</li>)}</ul></Notice>}
      {nameOf(data.was) !== nameOf(data.item) && <p>It was called {nameOf(data.was)} in this commit. {data.deleted ? `It comes back as ${nameOf(data.item)}.` : `It keeps the name ${nameOf(data.item)}.`}</p>}
      {data.import_entry && <p>The Import's source and commit go back to what they were too.</p>}
      {files.length > 0 && <dl aria-label="Files" className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">{files.map(([label, paths]) => <div key={label} className="contents"><dt className="text-muted-foreground">{label}</dt>
        <dd className="max-h-24 overflow-auto font-mono text-xs leading-5 [overflow-wrap:anywhere]">{paths.join(', ')}</dd></div>)}</dl>}
      <TooLarge files={data.too_large} />
      {(data.diff || files.length > 0) && <DiffView diff={data.diff} label="What this changes" empty="No textual differences." className="max-h-72" />}
      {data.replaces_draft && !data.blockers.length && <Field orientation="horizontal"><Checkbox id="replace-draft" checked={replacing} disabled={restore.pending} onCheckedChange={value => setAgreed(value ? data.fingerprint : undefined)} />
        <FieldLabel htmlFor="replace-draft" className="font-normal">Replace my uncommitted changes to {nameOf(data.item)}. A copy is kept under Conflicts → Recovered content.</FieldLabel></Field>}
    </>}
    <ErrorNotice title="Could not restore this version" error={restore.error} />
    <DialogFooter><Button type="button" variant="outline" disabled={restore.pending} onClick={close}>Cancel</Button>
      <Button type="submit" disabled={!ready || restore.pending}><Pending pending={restore.pending}>Restore into Draft</Pending></Button></DialogFooter>
  </form>;
}

/** The Library's way to what it no longer lists. */
/** `request`: another place asks to open it; each new object does. */
export function DeletedItems({ request, revision, disconnected, changed, reviewDraft }: Pick<ViewProps, 'revision' | 'disconnected' | 'changed' | 'reviewDraft'> & { request?: object }) {
  const [open, setOpen] = useState(false);
  useEffect(() => { if (request) setOpen(true); }, [request]);
  return <Dialog open={open} onOpenChange={setOpen}>
    <Button variant="outline" onClick={() => setOpen(true)}><ArchiveRestore data-icon="inline-start" />Deleted items</Button>
    <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-[min(64rem,calc(100%-4rem))]">
      {open && <DeletedList revision={revision} disconnected={disconnected} changed={changed} close={() => setOpen(false)} reviewDraft={item => { setOpen(false); reviewDraft(item); }} />}
    </DialogContent>
  </Dialog>;
}

function DeletedList({ revision, close, ...props }: Omit<ViewProps, 'item' | 'restored'> & { close: () => void }) {
  const items = useResource(api.deletedItems, revision);
  const [opened, setOpened] = useState<DeletedItem>();
  const [search, setSearch] = useState('');
  const list = useRef<HTMLUListElement>(null);
  const back = useRef<HTMLButtonElement>(null);
  const returnTo = useRef<string>(undefined);
  useEffect(() => {
    if (opened) back.current?.focus();
    else if (returnTo.current) list.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(returnTo.current)}"]`)?.focus();
  }, [opened]);
  if (opened) return <>
    <DialogHeader><DialogTitle className="[overflow-wrap:anywhere]">{nameOf(opened.item)}</DialogTitle><DialogDescription>{typeLabels[opened.type]}, deleted. Choose a commit to read it or bring it back.</DialogDescription></DialogHeader>
    <Button ref={back} variant="ghost" size="sm" className="self-start" onClick={() => { returnTo.current = opened.key; setOpened(undefined); }}><ArrowLeft data-icon="inline-start" />All deleted items</Button>
    <HistoryView {...props} key={opened.key} item={opened.key} revision={revision} restored={close} />
  </>;
  const found = items.data?.filter(value => nameOf(value.item).toLowerCase().includes(search.trim().toLowerCase())) ?? [];
  return <>
    <DialogHeader><DialogTitle>Deleted items</DialogTitle><DialogDescription>Skills, Imports and Rules that a commit still has. Open one to bring it back into the Draft.</DialogDescription></DialogHeader>
    <ErrorNotice title="Could not read the history" error={items.error} read={items} />
    {!items.data ? !items.error && <Loading /> : !items.data.length ? <Nothing icon={ArchiveRestore} title="Nothing was deleted">Items you delete after committing them show up here.</Nothing> : <>
      <Field><FieldLabel className="sr-only" htmlFor="deleted-search">Search deleted items by name</FieldLabel><Input id="deleted-search" type="search" placeholder="Search names" value={search} onChange={event => setSearch(event.target.value)} /></Field>
      {found.length ? <ul ref={list} aria-label="Deleted items" className="flex flex-col divide-y rounded-md border">{found.map(value => <li key={value.key}>
        <button type="button" data-key={value.key} onClick={() => setOpened(value)} className="flex w-full min-w-0 flex-wrap items-baseline justify-between gap-x-4 gap-y-1 px-3 py-2.5 text-left outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset">
          <span className="min-w-0 [overflow-wrap:anywhere]"><span className="font-medium">{nameOf(value.item)}</span> <span className="text-xs text-muted-foreground">{typeLabels[value.type]}</span></span>
          <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{value.deleted ? <>Deleted <When seconds={value.deleted.at} focusable={false} /> by <Who revision={value.deleted} /></>
            : value.in_draft ? 'Deleted in the Draft, not committed yet' : 'No longer in the repo'}</span>
        </button></li>)}</ul> : <p className="py-6 text-center text-sm text-muted-foreground">No deleted item has this name.</p>}
    </>}
  </>;
}
