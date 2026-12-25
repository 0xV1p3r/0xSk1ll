import { useCallback, useEffect, useRef, useState } from 'react';
import { ChevronRight } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import type { ImportsView, ImportUpdate } from './types';
import { Check, CircleAlert } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { toast } from './toast';
import { api, errorMessage, errorStatus } from './api';
import { AddImport } from './AddImport';
import { useResource, type Resource } from './hooks';
import { Action, Confirm, ErrorNotice, Loading, Nothing, Panel, PanelToolbar, SectionTitle, When } from './shared';
import { InDraft } from './Conflicts';
import { shortSha } from './model';

const localEdits = (message?: string) => message?.includes('locally modified imports:');

function UpstreamChanges({ update }: { update: ImportUpdate }) {
  const [open, setOpen] = useState(false);
  const load = useCallback(() => api.importChanges(update.name, update.upstream), [update.name, update.upstream]);
  const { data, error, loading } = useResource(load, 0, undefined, open);
  return <Collapsible open={open} onOpenChange={setOpen}>
    <CollapsibleTrigger render={<Button variant="ghost" size="sm" className="group/changes" />}><ChevronRight className="transition-transform group-data-panel-open/changes:rotate-90" />Upstream changes</CollapsibleTrigger>
    <CollapsibleContent className="flex flex-col gap-2 text-xs break-all">
      {loading ? <p role="status">Loading upstream changes…</p> : <ErrorNotice error={error} />}
      {!loading && !error && data && (data.locked !== update.locked ? <p>Check again to see changes for the current locked commit.</p> : <>
        <p className="font-medium">Commits{data.truncated && ' (first 50)'}</p>
        {data.commits.length ? <ul>{data.commits.map(commit => <li key={commit.sha}><code>{commit.sha}</code> · <time>{commit.date}</time> · {commit.subject}</li>)}</ul> : <p>No upstream commits in this range.</p>}
        <p className="font-medium">Changed files</p>
        {data.files.length ? <ul>{data.files.map(file => <li key={file}><code>{file}</code></li>)}</ul> : <p>No changed files for this Skill.</p>}
      </>)}
    </CollapsibleContent>
  </Collapsible>;
}

export function Imports({ imports, changed, reviewDraft, openAdd = false }: { imports: Resource<ImportsView>; changed: () => void; reviewDraft: (item?: string) => void; openAdd?: boolean | number }) {
  const { data, setData, error, loading } = imports;
  const [updated, setUpdated] = useState<{ name: string; item?: string }>();
  const [refused, setRefused] = useState<Record<string, string>>({});
  const [batchPending, setBatchPending] = useState(false);
  const [results, setResults] = useState<{ name: string; error?: string }[]>([]);
  const here = useRef(false);
  useEffect(() => { here.current = true; return () => { here.current = false; }; }, []);
  const updateReviewed = async (name: string, upstream: string, force = false) => {
    try {
      await (force ? api.forceUpdateImport(name, upstream) : api.updateImport(name, upstream));
    } catch (error) {
      if (errorStatus(error) === 409 && !localEdits(errorMessage(error))) {
        setData(previous => previous && { ...previous, updates: previous.updates.filter(update => update.name !== name) });
        toast({ title: 'Upstream changed', description: 'Review the refreshed Import before updating.' });
        setData(await api.checkImports());
      }
      throw error;
    }
  };
  const updateAll = async () => {
    setBatchPending(true); setResults([]);
    const successes: string[] = [], failures: string[] = [];
    try {
      for (const entry of data?.updates ?? []) {
        try { await updateReviewed(entry.name, entry.upstream); successes.push(entry.name); setResults(r => [...r, { name: entry.name }]); }
        catch (e) { failures.push(`${entry.name}: ${errorMessage(e)}`); setResults(r => [...r, { name: entry.name, error: errorMessage(e) }]); }
      }
      if (successes.length) { setUpdated({ name: successes.join(', '), item: successes.length === 1 ? `skill:${successes[0]}` : undefined }); changed(); }
      if (failures.length && !here.current) toast({ title: 'Import update failed', description: failures.join(' '), tone: 'destructive' });
    } finally { setBatchPending(false); }
  };
  const rows = data?.imports ?? data?.updates.map(update => ({ ...update, path: '', state: undefined })) ?? [];
  return <>
    <Panel label="Imports"><PanelToolbar><SectionTitle>Imports</SectionTitle>{data && <p className="text-xs text-muted-foreground">Last checked <When seconds={data.checked_at} /></p>}
      <Action size="default" label="Check now" failure="Import check failed" disabled={batchPending} action={async () => setData(await api.checkImports())} />
      {(data?.updates.length ?? 0) >= 2 && <Action size="default" label="Update all into Draft" failure="Import update failed" disabled={batchPending} action={updateAll} />}
      <div className="ml-auto"><AddImport initiallyOpen={openAdd} changed={changed} reviewDraft={reviewDraft} /></div></PanelToolbar>
    {results.length > 0 && <ul aria-label="Update results" className="space-y-2 p-4 text-sm">{results.map(result => <li key={result.name} className="flex items-start gap-2">{result.error ? <CircleAlert aria-hidden="true" className="size-4 shrink-0 text-destructive" /> : <Check aria-hidden="true" className="size-4 shrink-0 text-success-foreground" />}<span>{result.name}: {result.error ? `Failed: ${result.error}` : 'Updated into Draft.'}</span></li>)}</ul>}
    <InDraft {...updated} reviewDraft={reviewDraft} />
    <ErrorNotice error={error} />{loading && !data && <Loading rows={2} />}
    {data && (!rows.length ? <Nothing className="rounded-none border-0" title="No Imports yet">Add an Import to bring Skills from a git source into the Draft.</Nothing> : <div className="overflow-x-auto"><Table aria-label="Imports">
      <TableHeader><TableRow>{['Import'].map(label => <TableHead key={label}>{label}</TableHead>)}<TableHead className="text-right">Actions</TableHead></TableRow></TableHeader>
      <TableBody>{rows.map(entry => {
        const update = data.updates.find(u => u.name === entry.name), failure = data.errors.find(e => e.name === entry.name), skipped = data.skipped?.find(s => s.name === entry.name);
        const modified = entry.state === 'modified';
        const refusal = update && (modified || refused[entry.name] === update.locked || localEdits(results.find(r => r.name === entry.name)?.error));
        const done = () => {
          setUpdated({ name: entry.name, item: `skill:${entry.name}` });
          setRefused(previous => Object.fromEntries(Object.entries(previous).filter(([name]) => name !== entry.name)));
          setResults(previous => previous.filter(result => result.name !== entry.name));
          changed();
        };
        return <TableRow className="h-14" key={entry.name}><TableCell className="whitespace-normal"><div className="flex flex-wrap items-center gap-2"><span className="font-medium">{entry.name}</span>{modified && <Badge variant="secondary">Modified locally</Badge>}{failure ? <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"><Badge variant="destructive">Check failed</Badge><span className="break-words text-xs text-muted-foreground" title={failure.message}>{failure.message}</span></div>
            : update ? <div className="flex flex-wrap items-center gap-x-2 gap-y-1"><Badge variant="info">Update available</Badge><code className="font-mono text-xs text-muted-foreground">{shortSha(update.locked)} → {shortSha(update.upstream)}</code></div>
            : skipped ? <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"><Badge variant="secondary">Not checked by Server</Badge><span className="break-words text-xs text-muted-foreground" title={skipped.reason}>{skipped.reason}. Check now checks it from this Machine.</span></div>
            : <Badge variant={data.checked_at === null ? 'secondary' : 'success'}>{data.checked_at === null ? 'Not checked' : 'Up to date'}</Badge>}</div>
          <p className="mt-1 text-xs text-muted-foreground [overflow-wrap:anywhere]">Source: {entry.source} · Ref: {entry.ref} · Path: <code>{entry.path || '—'}</code> · Locked commit: <code className="whitespace-nowrap" title={entry.locked ?? undefined}>{shortSha(entry.locked)}</code></p>
          {update && <UpstreamChanges key={`${update.locked}:${update.upstream}`} update={update} />}
          {refusal && <p role="alert" className="mt-1 text-sm text-destructive">This Import has local edits. Fork it to keep them, or overwrite them with the upstream version.</p>}</TableCell>
          <TableCell className="align-top"><div className="flex justify-end gap-2">{update && !refusal && <Action size="default" disabled={batchPending} label="Update into Draft" failure={`${entry.name} not updated`} ariaLabel={`Update ${entry.name} into Draft`} action={async () => {
              try { await updateReviewed(entry.name, update.upstream); done(); toast({ title: `${entry.name} updated into Draft` }); }
              catch (e) {
                if (!here.current || !localEdits(errorMessage(e))) throw e;
                setRefused(previous => ({ ...previous, [entry.name]: update.locked }));
              }
            }} />}
            {(modified || refusal) &&
              <Action size="default" disabled={batchPending} label="Fork to keep my edits" failure={`${entry.name} not forked`} action={async () => { await api.fork(entry.name); done(); toast({ title: `${entry.name} forked into Draft` }); }} />}
            {refusal &&
              <Confirm key={update?.upstream} size="default" disabled={batchPending} label="Overwrite my edits" failure={`${entry.name} not overwritten`} title={`Overwrite edits to ${entry.name}?`}
                description={`This replaces your local edits with upstream commit ${shortSha(update?.upstream)} in this Machine’s Draft.`}
                action={() => updateReviewed(entry.name, update!.upstream, true)} onDone={done} />}
            <Confirm key={entry.state ?? 'unknown'} size="default" disabled={batchPending} label="Remove" confirmLabel={modified ? 'Discard edits and remove' : 'Remove'} failure={`${entry.name} not removed`} ariaLabel={`Remove ${entry.name}`} title={`Remove ${entry.name}?`} description={modified
              ? 'This Import is marked as modified. Removing it discards its local files, including edits. Cancel and fork the Import to keep them.'
              : `Removes ${entry.name} in this Machine's Draft. Review and Commit the removal to update the Baseline.`}
              action={() => api.removeImport({ name: entry.name, force: modified })} onDone={() => { setUpdated({ name: `${entry.name} removal`, item: `skill:${entry.name}` }); setData(previous => previous && { ...previous, imports: previous.imports?.filter(row => row.name !== entry.name), updates: previous.updates.filter(row => row.name !== entry.name), errors: previous.errors.filter(row => row.name !== entry.name), skipped: previous.skipped?.filter(row => row.name !== entry.name) }); toast({ title: `${entry.name} removal is in the Draft` }); changed(); }} /></div></TableCell></TableRow>;
      })}</TableBody></Table></div>)}
    </Panel>
  </>;
}
