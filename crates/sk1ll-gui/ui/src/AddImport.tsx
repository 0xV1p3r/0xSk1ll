import { toast } from './toast';
import { useCallback, useEffect, useRef, useState } from 'react';
import { Check, CircleAlert, ChevronRight } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api, errorMessage } from './api';
import { useResource } from './hooks';
import { RelatedSkills, type RelatedRow } from './RelatedSkills';
import { ErrorNotice, Pending } from './shared';
import { plural, shortSha } from './model';
import type { ImportEntry, ItemView, RelatedImport, ResolvedSource } from './types';
import { forApp } from './wording';

function importError(error: unknown) {
  const message = errorMessage(error);
  return /fetch|clone|repository|remote|authentication|credentials|access denied|permission denied|could not resolve host|connection|network|https?:\/\//i.test(message)
    ? `${message} Check this import's repository URL and access credentials.` : message;
}

// Per selected candidate: added (`confirmed` when only the Daemon's Imports showed it landed), failed, or not attempted (the batch was stopped).
type Outcome = { name: string } & ({ state: 'added'; confirmed?: boolean } | { state: 'failed'; error: string } | { state: 'skipped' });
// Per requirement to declare, by its owner's place in the list and the related Skill's name.
type Link = { text: string } & ({ state: 'added' } | { state: 'failed'; error: string } | { state: 'skipped'; reason: string });
const linkMessage = (link: Link) => link.state === 'added' ? `${link.text}: declared.` : `${link.text}: not declared${link.state === 'failed' ? `: ${forApp(link.error)}` : `, ${link.reason}.`}`;
// Like the Daemon's own check: any Skill in the inventory or recorded Import goes by the name.
const takenNames = (inventory: ItemView[], imports: ImportEntry[] = []) => [...new Set([
  ...inventory.filter(i => i.item.startsWith('skill:') && i.draft !== 'deleted').map(i => i.item.slice(6)), ...imports.map(i => i.name)])];
const outcomeMessage = (outcome: Outcome) => outcome.state === 'added' ? `${outcome.name} added${outcome.confirmed ? ' (confirmed after an error response)' : ''}.`
  : outcome.state === 'failed' ? `${outcome.name} not added: ${forApp(outcome.error)}` : `${outcome.name} not attempted.`;

export function AddImport({ changed, reviewDraft, initiallyOpen = false }: {
  changed: () => void; reviewDraft: () => void; initiallyOpen?: boolean | number;
}) {
  const [open, setOpen] = useState(!!initiallyOpen);
  // A new truthy request (a counter from App) reopens the dialog on a mounted screen.
  useEffect(() => { if (initiallyOpen) setOpen(true); }, [initiallyOpen]);
  // The form keeps its state until the exit animation is over, then starts afresh.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);
  const trigger = useRef<HTMLButtonElement>(null);
  const busy = useRef(false);
  return <><Button ref={trigger} onClick={() => setOpen(true)}>Add Import</Button>
    <Dialog open={open} onOpenChange={value => { if (!busy.current) setOpen(value); }} onOpenChangeComplete={value => { if (!value) setShown(false); }}>{shown && <AddImportForm finalFocus={trigger} busy={busy} changed={changed}
      reviewDraft={() => { setOpen(false); reviewDraft(); }} />}</Dialog></>;
}
function AddImportForm({ busy, changed, reviewDraft, finalFocus }: {
  finalFocus: React.RefObject<HTMLButtonElement | null>; busy: { current: boolean }; changed: () => void; reviewDraft: () => void;
}) {
  const [link, setLink] = useState('');
  const [path, setPath] = useState('');
  const [gitRef, setGitRef] = useState('');
  const [resolved, setResolved] = useState<ResolvedSource>();
  const [taken, setTaken] = useState<string[]>([]);
  const [names, setNames] = useState<string[]>([]);
  const [selected, setSelected] = useState<boolean[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const [outcomes, setOutcomes] = useState<Record<number, Outcome>>({});
  // Candidates from here on weren't asked for: they are related Skills the user chose too. Those among the others are in `via`.
  const [listed, setListed] = useState(0);
  const [via, setVia] = useState<string[]>([]);
  const [requiring, setRequiring] = useState<string[]>([]);
  const [links, setLinks] = useState<Record<string, Link>>({});
  // Completed batches; each one moves focus to its result.
  const [runs, setRuns] = useState(0);
  const linkInput = useRef<HTMLInputElement>(null);
  const candidates = useRef<HTMLDivElement>(null);
  const [announcement, setAnnouncement] = useState('');
  const reviewButton = useRef<HTMLButtonElement>(null);
  const errorSummary = useRef<HTMLDivElement>(null);
  // Set by Stop, or when the dialog goes away mid-batch: the Skills not yet attempted stay so.
  const stopped = useRef(false);
  // The latest link lookup. It writes nothing, so Cancel or closing the dialog just ignores its reply.
  const lookup = useRef(0);
  const [cancelled, setCancelled] = useState(0);
  useEffect(() => () => { stopped.current = true; lookup.current = -1; }, []);
  useEffect(() => { if (cancelled) linkInput.current?.focus(); }, [cancelled]);
  useEffect(() => {
    if (runs) (error ? errorSummary.current : reviewButton.current)?.focus();
  }, [runs, error]);
  useEffect(() => {
    if (resolved) (candidates.current?.querySelector<HTMLElement>('[role=checkbox], input') ?? candidates.current?.querySelector('h2'))?.focus();
    else linkInput.current?.focus();
  }, [resolved]);
  const resolve = async () => {
    if (pending) return;
    const asked = ++lookup.current;
    setPending(true); setError(''); setAnnouncement(''); setResolved(undefined);
    try {
      const [source, inventory] = await Promise.all([api.resolveImport({ link: link.trim(), path: path.trim(), ...(gitRef.trim() ? { ref: gitRef.trim() } : {}) }), api.items()]);
      if (asked !== lookup.current) return;
      setTaken(takenNames(inventory));
      setResolved(source); setListed(source.candidates.length); setAnnouncement(source.candidates.length ? `${source.candidates.length} ${source.candidates.length === 1 ? 'Skill' : 'Skills'} found` : ''); setNames(source.candidates.map(c => c.default_name));
      setSelected(source.candidates.map(() => source.candidates.length === 1));
    } catch (e) { if (asked === lookup.current) setError(importError(e)); }
    if (asked === lookup.current) setPending(false);
  };
  const added = (i: number) => outcomes[i]?.state === 'added';
  // Selected candidates still to add: never attempted, failed, or not attempted in an earlier batch.
  const candidateList = resolved?.candidates ?? [];
  const asked = selected.flatMap((on, i) => on && i < listed ? [i] : []), roots = asked.filter(i => !via.includes(candidateList[i].path));
  const paths = JSON.stringify((roots.length ? roots : asked).map(i => candidateList[i].path));
  const { source, git_ref, commit } = resolved ?? {};
  const lookUp = useResource(useCallback(async () => source === undefined ? undefined : { paths, ...await api.relatedImports({ source, git_ref: git_ref!, commit: commit!, paths: JSON.parse(paths) as string[] }) },
    [source, git_ref, commit, paths]), 0, undefined, source !== undefined && paths !== '[]');
  // An answer for another choice of Skills says nothing about this one.
  const current = paths !== '[]' && lookUp.data?.paths === paths;
  const related = current ? lookUp.data!.related : [];
  // A related Skill that nothing chosen mentions any more isn't added either.
  const on = (i: number) => selected[i] && (i < listed || added(i) || related.some(value => value.path === candidateList[i].path));
  const waiting = !current && !lookUp.error && selected.some((chosen, i) => chosen && i >= listed && !added(i));
  const todo = selected.flatMap((_, i) => on(i) && !added(i) ? [i] : []);
  const placeOf = (value: RelatedImport) => value.path === null ? -1 : candidateList.findIndex(candidate => candidate.path === value.path);
  const ownersOf = (value: RelatedImport) => candidateList.flatMap((candidate, i) => on(i) && value.mentioned_by.includes(candidate.default_name) ? [i] : []);
  // The requirements the user asked for, between what is added now and what is there already.
  const wanted = related.filter(value => requiring.includes(value.name) && (value.installed || (placeOf(value) >= 0 && on(placeOf(value)))))
    .flatMap(value => ownersOf(value).map(owner => ({ key: `${owner} ${value.name}`, owner, target: value.installed ? undefined : placeOf(value), installed: value.installed })));
  const undeclared = wanted.filter(link => links[link.key]?.state !== 'added');
  const choose = (value: RelatedImport, chosen: boolean) => {
    const at = placeOf(value), path = value.path!;
    setVia(previous => [...previous.filter(other => other !== path), ...chosen ? [path] : []]);
    if (at >= 0) { setSelected(previous => previous.map((old, i) => i === at ? chosen : old)); return; }
    setResolved(previous => previous && { ...previous, candidates: [...previous.candidates, { path, default_name: value.name, description: value.description, taken: false }] });
    setNames(previous => [...previous, value.name]); setSelected(previous => [...previous, chosen]);
  };
  // Wrong names block adding; a clash with what the Daemon last reported only blocks the first batch, since every retry checks again.
  const invalid = names.map((name, i) => added(i) ? '' : !name ? 'Enter a name.'
    : !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name) ? 'Start with a letter or number; use only letters, numbers, dots, underscores and hyphens.'
    : names.some((other, j) => j !== i && on(j) && other === name) ? 'This name is already taken.' : '');
  const clashes = names.map((name, i) => !added(i) && (taken.includes(name) || (!!resolved?.candidates[i].taken && name === resolved.candidates[i].default_name)));
  const problems = names.map((_, i) => invalid[i] || (clashes[i] ? 'This name is already taken.' : ''));
  const blocked = waiting || todo.some(i => !!invalid[i] || (runs === 0 && clashes[i]));
  // Only an Import of exactly this request counts as landed: same name, source, path, ref and locked commit.
  const landed = (imports: ImportEntry[] | undefined, i: number) => !!resolved && !!imports?.some(entry => entry.name === names[i]
    && entry.source === resolved.source && entry.path === resolved.candidates[i].path && entry.ref === resolved.git_ref && entry.locked === resolved.commit);
  // Declares the requirements between what is there now, one request per Skill that gets some.
  const declare = async (reached: Record<number, Outcome>) => {
    const next = { ...links };
    const nameAt = (i: number) => names[i];
    for (const owner of new Set(undeclared.map(link => link.owner))) {
      const mine = undeclared.filter(link => link.owner === owner).map(link => ({ ...link, item: link.installed ?? `skill:${nameAt(link.target!)}`, name: link.installed ? link.installed.slice(link.installed.indexOf(':') + 1) : nameAt(link.target!) }));
      const ready = mine.filter(link => reached[owner]?.state === 'added' && (link.installed || reached[link.target!]?.state === 'added'));
      const say = (link: typeof mine[number]) => `${nameAt(owner)} requires ${link.name}`;
      for (const link of mine) if (!ready.includes(link)) next[link.key] = { text: say(link), state: 'skipped', reason: `because ${reached[owner]?.state === 'added' ? link.name : nameAt(owner)} wasn't added` };
      if (!ready.length) continue;
      if (stopped.current) { for (const link of ready) next[link.key] = { text: say(link), state: 'skipped', reason: 'because you stopped' }; continue; }
      try {
        await api.editRelations({ item: `skill:${nameAt(owner)}`, set: ready.map(link => ({ target: link.item, kind: 'requires' })) });
        for (const link of ready) next[link.key] = { text: say(link), state: 'added' };
      } catch (e) { for (const link of ready) next[link.key] = { text: say(link), state: 'failed', error: errorMessage(e) }; }
    }
    setLinks(next);
    return undeclared.filter(link => next[link.key].state !== 'added').length;
  };
  // Attempts every selected candidate still to add, each on its own, then reads back from the Daemon what landed.
  const add = async () => {
    if (!resolved || busy.current || !(todo.length || (runs && undeclared.length)) || blocked) return;
    busy.current = true; stopped.current = false; setPending(true); setError(''); setAnnouncement('');
    const next = { ...outcomes };
    let batch = todo;
    if (runs > 0) {
      // Names may have been taken since the last batch; a retry checks them against the Daemon first.
      try {
        const [inventory, view] = await Promise.all([api.items(), api.imports()]);
        const now = takenNames(inventory, view.imports);
        setTaken(now);
        for (const i of batch) if (landed(view.imports, i)) next[i] = { name: names[i], state: 'added', confirmed: true };
        batch = batch.filter(i => next[i]?.state !== 'added');
        // A name taken now fails on its own; the others still go ahead.
        for (const i of batch) if (now.includes(names[i])) next[i] = { name: names[i], state: 'failed', error: 'This name is taken now. Pick another, then retry.' };
        batch = batch.filter(i => !now.includes(names[i]));
      } catch { /* The Daemon checks every name again as it adds. */ }
    }
    for (const i of batch) {
      const name = names[i];
      if (stopped.current) { next[i] = { name, state: 'skipped' }; continue; }
      try {
        await api.addImport({ name, source: resolved.source, path: resolved.candidates[i].path, ref: resolved.git_ref, commit: resolved.commit });
        next[i] = { name, state: 'added' };
        setAnnouncement(`Added ${name}.`); toast({ title: `Added ${name}` });
      } catch (e) {
        // Even an unreachable Daemon is tried again for the next one: it may be back.
        next[i] = { name, state: 'failed', error: importError(e) };
      }
      setOutcomes({ ...next });
    }
    let checked = true;
    try {
      // A failed response may follow a successful write.
      const [inventory, view] = await Promise.all([api.items(), api.imports()]);
      setTaken(takenNames(inventory, view.imports));
      for (const i of batch) if (next[i].state === 'failed' && landed(view.imports, i)) next[i] = { name: names[i], state: 'added', confirmed: true };
    } catch { checked = false; }
    setOutcomes(next);
    const unlinked = await declare(next);
    const left = todo.filter(i => next[i].state !== 'added').length;
    if (left || unlinked) setAnnouncement('');
    setError([left && `${plural(left, 'Skill')} not added. Fix ${left === 1 ? 'its name' : 'their names'} if needed, then retry.${checked ? '' : ' Could not check what reached the Draft; review it before retrying.'}`,
      unlinked && `${plural(unlinked, 'requirement')} not declared. Retry, or declare ${unlinked === 1 ? 'it' : 'them'} later under Relations in the Library.`].filter(Boolean).join(' '));
    busy.current = false; setPending(false); setRuns(n => n + 1); changed();
  };
  const ran = runs > 0;
  const extra = todo.filter(i => i >= listed || via.includes(candidateList[i].path)).length, main = todo.length - extra;
  const counted = [main && plural(main, 'Skill'), extra && (main ? `${extra} related` : plural(extra, 'related Skill'))].filter(Boolean).join(' and ');
  const nameField = (i: number, label: string) => <><FieldLabel htmlFor={`import-name-${i}`}>{label}</FieldLabel>
    <Input id={`import-name-${i}`} value={names[i]} disabled={pending || added(i)} aria-invalid={!!problems[i]} aria-describedby={problems[i] ? `import-name-error-${i}` : undefined}
      onChange={e => setNames(n => n.map((v, j) => j === i ? e.target.value : v))} />
    {problems[i] && <FieldError id={`import-name-error-${i}`}>{problems[i]}</FieldError>}</>;
  const rows = related.map((value): RelatedRow => {
    const at = placeOf(value), chosen = at >= 0 && on(at);
    return { related: value, chosen, owners: ownersOf(value).map(i => names[i]), required: requiring.includes(value.name), settled: at >= 0 && added(at),
      name: chosen && at >= listed && <Field data-invalid={!!problems[at]}>{nameField(at, `Name for ${value.path}`)}</Field> };
  });
  const shownLinks = Object.entries(links).filter(([key, link]) => link.state === 'added' || wanted.some(value => value.key === key));
  return <DialogContent className="top-[8dvh] max-h-[calc(92dvh-1rem)] translate-y-0 sm:max-w-2xl" finalFocus={finalFocus} busy={pending && !!resolved}>
    <DialogHeader><DialogTitle>Add Import</DialogTitle><DialogDescription>Find the Skills in another git repo and choose which to add. They are available right away in Harnesses where new Skills are on.</DialogDescription></DialogHeader>
    {!resolved && <form onSubmit={event => { event.preventDefault(); if (link.trim()) void resolve(); }}><FieldGroup><Field><FieldLabel htmlFor="import-link">Link</FieldLabel>
      <Input ref={linkInput} id="import-link" placeholder="https://github.com/owner/repo" value={link} disabled={pending} onChange={e => setLink(e.target.value)} /></Field>
      <Collapsible><CollapsibleTrigger render={<Button variant="ghost" className="group/advanced -ml-2.5" disabled={pending} />}><ChevronRight className="transition-transform group-data-panel-open/advanced:rotate-90" />Advanced</CollapsibleTrigger>
        <CollapsibleContent><FieldGroup><Field><FieldLabel htmlFor="import-ref">Branch, tag or commit (optional)</FieldLabel>
          <Input id="import-ref" value={gitRef} disabled={pending} onChange={e => setGitRef(e.target.value)} /></Field><Field><FieldLabel htmlFor="import-path">Path (subdirectory for other git URLs)</FieldLabel>
          <Input id="import-path" value={path} disabled={pending} onChange={e => setPath(e.target.value)} /></Field></FieldGroup></CollapsibleContent></Collapsible>
      <div className="flex gap-2"><Button type="submit" className="flex-1" disabled={pending || !link.trim()}><Pending pending={pending}>{pending ? 'Looking for Skills…' : 'Find Skills'}</Pending></Button>
        {pending && <Button type="button" variant="outline" onClick={() => { lookup.current++; setPending(false); setCancelled(n => n + 1); }}>Cancel</Button>}</div></FieldGroup></form>}
    {resolved && <form id="add-import" onSubmit={event => { event.preventDefault(); void add(); }}><dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 rounded-xl border border-border bg-muted/40 p-3 text-xs break-all [&_dt]:text-muted-foreground [&_dd]:font-mono"><dt>Source</dt><dd>{resolved.source}</dd><dt>Branch or tag</dt><dd>{resolved.git_ref}</dd><dt>Commit</dt><dd>{shortSha(resolved.commit)}</dd></dl>
      <FieldGroup className="mt-4 rounded-xl border border-border bg-card p-4" ref={candidates}><h2 tabIndex={-1} className="font-medium outline-none">Skills found</h2>{resolved.candidates.slice(0, listed).map((candidate, i) => <Field key={candidate.path} data-invalid={selected[i] && !!problems[i]}>
        {listed > 1 && <FieldLabel><Checkbox aria-label={`Select ${candidate.path || 'root'}`} checked={selected[i]} disabled={pending || added(i)}
          onCheckedChange={checked => { setVia(v => v.filter(path => path !== candidate.path)); setSelected(s => s.map((v, j) => j === i ? !!checked : v)); }} />{candidate.path || '(root)'}</FieldLabel>}
        <p>{candidate.description}</p>
        {candidate.total_bytes !== undefined && <p className="text-xs text-muted-foreground">{candidate.total_bytes.toLocaleString()} bytes total</p>}
        {!!candidate.warnings?.length && <ul aria-label={`File warnings for ${candidate.path || 'root'}`} className="max-h-28 overflow-auto text-xs break-all">
          {candidate.warnings.map(warning => <li key={warning.path}><code>{warning.path}</code> · {warning.kinds.map(kind => kind === 'large' ? 'large (> 1 MiB)' : kind).join(', ')}</li>)}
        </ul>}
        {selected[i] && nameField(i, listed > 1 ? `Name for ${candidate.path || 'root'}` : 'Name')}
      </Field>)}</FieldGroup>{!listed && <p className="rounded-xl bg-muted p-4 text-sm">No Skills found at this source. Try a subdirectory under Advanced → Path using Change source.</p>}
      {paths !== '[]' && <div className="mt-4 empty:hidden"><RelatedSkills rows={rows} looking={lookUp.loading} error={current ? undefined : lookUp.error} disabled={pending} choose={choose}
        require={(value, required) => setRequiring(previous => [...previous.filter(name => name !== value.name), ...required ? [value.name] : []])} /></div>}</form>}
    <div ref={errorSummary} tabIndex={-1} className="outline-none empty:hidden"><ErrorNotice error={error || undefined} /></div>
    {Object.keys(outcomes).length > 0 && <ul aria-label="Import results" className="space-y-2 text-sm">{Object.entries(outcomes).map(([i, outcome]) => <li key={i} className="flex items-start gap-2">
      {outcome.state === 'added' ? <Check aria-hidden="true" className="size-4 shrink-0 text-success-foreground" /> : <CircleAlert aria-hidden="true" className={outcome.state === 'failed' ? 'size-4 shrink-0 text-destructive' : 'size-4 shrink-0 text-muted-foreground'} />}
      <span className="min-w-0 break-words">{outcomeMessage(outcome)}</span></li>)}
      {shownLinks.map(([key, link]) => <li key={key} className="flex items-start gap-2">{link.state === 'added' ? <Check aria-hidden="true" className="size-4 shrink-0 text-success-foreground" /> : <CircleAlert aria-hidden="true" className={link.state === 'failed' ? 'size-4 shrink-0 text-destructive' : 'size-4 shrink-0 text-muted-foreground'} />}
        <span className="min-w-0 break-words">{linkMessage(link)}</span></li>)}</ul>}
    <p role="status" aria-live="polite" aria-atomic="true" className="sr-only">{announcement}</p>
    {resolved && <DialogFooter>{!ran && <Button variant="outline" disabled={pending} onClick={() => { setResolved(undefined); setTaken([]); setNames([]); setSelected([]); setError(''); setOutcomes({}); setAnnouncement(''); setVia([]); setRequiring([]); setLinks({}); }}>Change source</Button>}
      {ran && <Button ref={reviewButton} variant={todo.length || undeclared.length ? 'outline' : 'default'} disabled={pending} onClick={reviewDraft}>Review in Draft</Button>}
      {pending && todo.length > 1 && <Button variant="outline" onClick={() => { stopped.current = true; }}>Stop after this Skill</Button>}
      {(!ran || todo.length > 0 || undeclared.length > 0) && <Button type="submit" form="add-import" disabled={pending || !(todo.length || (ran && undeclared.length)) || blocked}><Pending pending={pending}>{pending ? 'Adding…' : ran ? todo.length ? `Retry ${plural(todo.length, 'Skill')}` : 'Retry the requirements' : todo.length ? `Add ${counted}` : 'Add Skills'}</Pending></Button>}</DialogFooter>}
  </DialogContent>;
}
