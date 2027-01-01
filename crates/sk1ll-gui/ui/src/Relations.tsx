// What a Library item needs and what needs it (ADR 0019): declared requirements and recommendations, and what its text only mentions.
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { ArrowRight, Plus } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { api } from './api';
import { toastUndo, useAssignmentWrites, type Shown } from './assignments';
import { useMutation, useResource } from './hooks';
import { nameOf, namesOf } from './impact';
import { here } from './machines';
import { harnessOf, own, searchScore, splitItem } from './model';
import { ErrorNotice, Loading, Notice, SectionTitle } from './shared';
import { toast } from './toast';
import type { CachedAssignmentSnapshot, ContentEntry, Evidence, HarnessRequirements, Incoming, ItemRef, Outgoing, RelationKind, SetRelation, ToggleChange, Unmet } from './types';
import { forApp } from './wording';

const validName = (name: string) => /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name) && !name.includes('..');
const shownMatches = 6;

type Open = (item: ItemRef) => void;
// An item the repo has links to its Library entry.
function ItemName({ item, present = true, open }: { item: ItemRef; present?: boolean; open: Open }) {
  const { kind, name } = splitItem(item);
  return <span className="inline-flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
    {present ? <Button variant="link" className="h-auto max-w-full p-0 text-sm whitespace-normal [overflow-wrap:anywhere]" aria-label={`Open ${kind === 'rule' ? 'Rule' : 'Skill'} ${name}`} onClick={() => open(item)}>{name}</Button>
      : <span className="font-medium [overflow-wrap:anywhere]">{name}</span>}
    {kind === 'rule' && <span className="text-xs font-normal text-muted-foreground">Rule</span>}
    {!present && <Badge variant="warning">Not in the repo</Badge>}</span>;
}
// Where a text names another item. Lines of this item open in its files.
export function EvidenceLines({ evidence, openFile }: { evidence: Evidence[]; openFile?: (path: string, line: number) => void }) {
  return evidence.map(({ path, line, text }, i) => <p key={i} className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-xs text-muted-foreground">
    {openFile ? <Button variant="link" className="h-auto p-0 font-mono text-xs" aria-label={`Open ${path}:${line}`} onClick={() => openFile(path, line)}>{path}:{line}</Button> : <code className="font-mono">{path}:{line}</code>}
    <q className="min-w-0 [overflow-wrap:anywhere]">{text}</q></p>);
}
function Section({ title, hint, action, children }: { title: string; hint?: ReactNode; action?: ReactNode; children: ReactNode }) {
  return <section aria-label={title} className="flex min-w-0 flex-col gap-2">
    <div className="flex flex-wrap items-center justify-between gap-2"><div className="min-w-0"><SectionTitle>{title}</SectionTitle>{hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}</div>{action}</div>
    {children}</section>;
}
const list = 'flex flex-col divide-y rounded-lg border';
const row = 'flex flex-wrap items-start justify-between gap-x-4 gap-y-2 px-3 py-2';
const None = ({ children }: { children: ReactNode }) => <p className="text-sm text-muted-foreground">{children}</p>;

export function Relations({ entry, item, entries, revision, editable, disconnected, changed, open, openFile }: {
  entry: ContentEntry; item: ItemRef; entries: ContentEntry[]; revision: number;
  /** It is still there to edit. */
  editable: boolean;
  disconnected?: string; changed: () => void; open: Open; openFile: (path: string, line: number) => void;
}) {
  const relations = useResource(useCallback(() => api.itemRelations(item), [item]), revision);
  const edit = useMutation(changed, `Could not change the relations of ${entry.name}`);
  const [done, setDone] = useState('');
  const [adding, setAdding] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null), returning = useRef(false);
  useEffect(() => { if (!adding && returning.current) { returning.current = false; trigger.current?.focus(); } }, [adding]);
  const locked = !editable || !!disconnected;
  const change = (request: { set?: SetRelation[]; remove?: ItemRef[] }, said: string, after?: () => void) => {
    if (!locked && !edit.pending) void edit.run(() => api.editRelations({ item, ...request }), next => { relations.setData(next); setDone(said); after?.(); });
  };
  const declare = (target: ItemRef, kind: RelationKind, source?: string, after?: () => void) =>
    change({ set: [{ target, kind, ...source && { source } }] }, `${nameOf(target)} ${kind === 'requires' ? 'required' : 'recommended'}`, after);
  const data = relations.data;
  if (!data) return relations.error ? <ErrorNotice title="Could not read the relations" error={relations.error} read={relations} /> : <Loading />;
  const declared = data.outgoing.filter(link => link.kind !== 'refers'), suggestions = data.outgoing.filter(link => link.kind === 'refers');
  const requires = declared.some(link => link.kind === 'requires');
  // The same two choices wherever something isn't declared yet.
  const choices = (target: ItemRef, source?: string, after?: () => void) => <span className="flex shrink-0 gap-1.5">
    <Button size="sm" variant="outline" aria-label={`Require ${nameOf(target)}`} disabled={locked} aria-disabled={edit.pending} title={disconnected} onClick={() => declare(target, 'requires', source, after)}>Require</Button>
    <Button size="sm" variant="outline" aria-label={`Recommend ${nameOf(target)}`} disabled={locked} aria-disabled={edit.pending} title={disconnected} onClick={() => declare(target, 'recommends', source, after)}>Recommend</Button></span>;
  return <div className="flex min-w-0 flex-col gap-6">
    <ErrorNotice title="Could not read the relations" error={relations.error} read={relations} />
    {data.problem && <Notice tone="warning" title="Some of this may be missing">{forApp(data.problem)}</Notice>}
    {data.cycles.length > 0 && <Notice tone="warning" title="Requirements go in a circle">
      <ul className="flex flex-col gap-1">{data.cycles.map(cycle => <li key={cycle.join()} className="flex flex-wrap items-center gap-1 [overflow-wrap:anywhere]">{[...cycle, cycle[0]].map((step, i) => <span key={i} className="inline-flex items-center gap-1">{i > 0 && <ArrowRight aria-label="requires" className="size-3" />}{nameOf(step)}</span>)}</li>)}</ul>
      These items all need each other, so none works alone. Remove one of the requirements if that isn't meant.</Notice>}
    <Section title="Needs" hint={<>Saved in <code className="font-mono">relations.toml</code> in the Draft. {entry.type === 'import' ? "It is kept beside the Import, and the Import's own files aren't changed." : "The item's own files aren't changed."}</>}
      action={editable && !adding && <Button ref={trigger} size="sm" variant="outline" disabled={!!disconnected} title={disconnected} onClick={() => { setDone(''); edit.reset(); setAdding(true); }}><Plus data-icon="inline-start" />Add relation</Button>}>
      {adding && <AddRelation item={item} entries={entries} taken={declared.map(link => link.target)} choices={choices} close={() => { returning.current = true; setAdding(false); }} />}
      <ErrorNotice title="Could not change the relations" error={edit.error} />
      {declared.length ? <ul aria-label="Required and recommended" className={list}>{declared.map(link => <Declared key={link.target} link={link} open={open} openFile={openFile} locked={locked} busy={edit.pending}
        turn={kind => declare(link.target, kind, link.source)} remove={() => change({ remove: [link.target] }, `${nameOf(link.target)} removed`)} />)}</ul>
        : <None>Nothing is required or recommended.</None>}
      <span role="status" className="sr-only">{done}</span>
    </Section>
    {suggestions.length > 0 && <Section title="Mentioned in its text" hint="Only suggestions. Nothing counts as needed until you choose Require or Recommend.">
      <ul aria-label="Mentioned in its text" className={list}>{suggestions.map(link => <li key={link.target} className={row}>
        <div className="flex min-w-0 flex-1 basis-56 flex-col gap-1"><ItemName item={link.target} present={link.present} open={open} /><EvidenceLines evidence={link.evidence} openFile={openFile} /></div>
        {editable && choices(link.target)}</li>)}</ul></Section>}
    {requires && <InHarnesses entry={entry} entries={entries} harnesses={data.harnesses} revision={revision} disconnected={disconnected} changed={changed} />}
    <Section title="Referred to by">{data.incoming.length ? <ul aria-label="Referred to by" className={list}>{data.incoming.map(link => <NeededBy key={`${link.kind} ${link.item}`} link={link} open={open} />)}</ul> : <None>No other item requires, recommends or mentions it.</None>}</Section>
    <Section title="Collections">{data.collections.length ? <ul aria-label="Collections" className="flex flex-wrap gap-1.5">{data.collections.map(({ id, name }) => <li key={id}><Badge variant="outline">{name}</Badge></li>)}</ul> : <None>It is in no collection.</None>}</Section>
    {editable && <Section title={entry.type === 'import' ? 'If you remove it' : 'If you delete it'}><Deletion {...data.deletion} /></Section>}
  </div>;
}

function Declared({ link, open, openFile, locked, busy, turn, remove }: { link: Outgoing; open: Open; openFile: (path: string, line: number) => void; locked: boolean; busy: boolean; turn: (kind: RelationKind) => void; remove: () => void }) {
  const name = nameOf(link.target);
  return <li className={row}>
    <div className="flex min-w-0 flex-1 basis-56 flex-col gap-1"><ItemName item={link.target} present={link.present} open={open} />
      {link.source && <p className="text-xs text-muted-foreground [overflow-wrap:anywhere]">Get it from <code className="font-mono select-all">{link.source}</code></p>}
      <EvidenceLines evidence={link.evidence} openFile={openFile} /></div>
    <span className="flex shrink-0 items-center gap-1.5">
      <NativeSelect size="sm" aria-label={`How it needs ${name}`} value={link.kind} disabled={locked} aria-disabled={busy} onChange={event => turn(event.target.value as RelationKind)}>
        <NativeSelectOption value="requires">Required</NativeSelectOption><NativeSelectOption value="recommends">Recommended</NativeSelectOption></NativeSelect>
      <Button size="sm" variant="ghost" aria-label={`Remove the relation to ${name}`} disabled={locked} aria-disabled={busy} onClick={remove}>Remove</Button></span></li>;
}

const incomingLabels = { requires: 'Requires it', recommends: 'Recommends it', refers: 'Mentions it' } as const;
const NeededBy = ({ link, open }: { link: Incoming; open: Open }) => <li className={row}>
  <div className="flex min-w-0 flex-1 basis-56 flex-col gap-1"><ItemName item={link.item} open={open} /><EvidenceLines evidence={link.evidence} /></div>
  <Badge variant={link.kind === 'refers' ? 'outline' : 'secondary'}>{incomingLabels[link.kind]}</Badge></li>;

function Deletion({ required_by, recommended_by, referred_by, harnesses, collections }: { required_by: ItemRef[]; recommended_by: ItemRef[]; referred_by: ItemRef[]; harnesses: string[]; collections: { name: string }[] }) {
  const effects = ([[required_by.length, 'These need it, directly or through others', namesOf(required_by)], [recommended_by.length, 'These recommend it', namesOf(recommended_by)],
    [referred_by.length, 'These mention it', namesOf(referred_by)], [harnesses.length, 'It leaves these Harnesses', harnesses.join(', ')], [collections.length, 'These collections lose it', collections.map(({ name }) => name).join(', ')]] as const).filter(([count]) => count);
  if (!effects.length) return <None>Nothing else is affected.</None>;
  return <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[max-content_minmax(0,1fr)]">{effects.map(([, label, value]) => <div key={label} className="contents"><dt className="text-muted-foreground">{label}</dt><dd className="mb-1 [overflow-wrap:anywhere] sm:mb-0">{value}</dd></div>)}</dl>;
}

/** Finds an item to relate to, also one the repo doesn't have. */
function AddRelation({ item, entries, taken, choices, close }: { item: ItemRef; entries: ContentEntry[]; taken: ItemRef[]; choices: (target: ItemRef, source?: string, after?: () => void) => ReactNode; close: () => void }) {
  const [search, setSearch] = useState(''), [source, setSource] = useState(''), [kind, setKind] = useState<'skill' | 'rule'>('skill');
  const input = useRef<HTMLInputElement>(null);
  const name = search.trim(), target = `${kind}:${name}`;
  const known = entries.flatMap(entry => entry.item && entry.type !== 'unmanaged' && entry.draft !== 'deleted' ? [{ item: entry.item, name: entry.name, description: entry.description }] : []);
  const matches = known.map(value => ({ ...value, score: searchScore(name, value.name, value.description) }))
    .filter(value => value.score > 0 && value.item !== item && !taken.includes(value.item)).sort((a, b) => b.score - a.score || a.name.localeCompare(b.name));
  const free = validName(name) && target !== item && !taken.includes(target) && !known.some(value => value.item === target);
  // The button that was pressed goes away with its row.
  const after = () => { setSearch(''); setSource(''); input.current?.focus(); };
  return <div role="group" aria-label="Add relation" className="flex flex-col gap-3 rounded-lg border bg-muted/40 p-3" onKeyDown={event => { if (event.key === 'Escape') { event.stopPropagation(); close(); } }}>
    <Field><FieldLabel htmlFor="relation-search">Skill or Rule</FieldLabel><div className="flex gap-2"><Input ref={input} id="relation-search" type="search" autoFocus autoComplete="off" className="min-w-0 flex-1" placeholder="Search, or type the name of one you don't have" value={search} onChange={event => setSearch(event.target.value)} />
      <Button variant="outline" onClick={close}>Done</Button></div></Field>
    {matches.length > 0 && <ul aria-label="Items to relate to" className="flex max-h-72 flex-col divide-y overflow-y-auto rounded-lg border bg-popover">{matches.slice(0, shownMatches).map(value => <li key={value.item} className={row}>
      <div className="min-w-0 flex-1 basis-56"><span className="font-medium [overflow-wrap:anywhere]">{value.name}</span>{value.item.startsWith('rule:') && <span className="ml-2 text-xs text-muted-foreground">Rule</span>}
        {value.description && <p dir="auto" className="truncate text-xs text-muted-foreground" title={value.description}>{value.description}</p>}</div>{choices(value.item, undefined, after)}</li>)}</ul>}
    {matches.length > shownMatches && <p className="text-xs text-muted-foreground">{matches.length - shownMatches} more. Type to narrow them down.</p>}
    {!matches.length && !free && <p role="status" className="text-sm text-muted-foreground">{!name ? 'There is nothing left to relate to. Type a name to add one the repo lacks.' : taken.includes(target) ? 'It has this relation already.' : target === item ? "An item can't relate to itself." : 'Use letters, numbers, dots, underscores or hyphens; start with a letter or number.'}</p>}
    {free && <div role="group" aria-label={`${name} isn't in the repo`} className="flex flex-col gap-3 rounded-lg border bg-popover p-3">
      <p className="[overflow-wrap:anywhere]"><span className="font-medium">{name}</span> isn't in the repo. You can relate to it anyway, and get it later.</p>
      <div className="grid gap-3 sm:grid-cols-[8rem_minmax(0,1fr)]"><Field><FieldLabel htmlFor="relation-kind">Type</FieldLabel><NativeSelect id="relation-kind" className="w-full" value={kind} onChange={event => setKind(event.target.value as 'skill' | 'rule')}>
        <NativeSelectOption value="skill">Skill</NativeSelectOption><NativeSelectOption value="rule">Rule</NativeSelectOption></NativeSelect></Field>
        <Field><FieldLabel htmlFor="relation-source">Where to get it (optional)</FieldLabel><Input id="relation-source" autoComplete="off" placeholder="https://github.com/owner/repo" value={source} aria-describedby="relation-source-hint" onChange={event => setSource(event.target.value)} />
          <FieldDescription id="relation-source-hint" className="text-xs">Only shown as a note. Nothing is fetched.</FieldDescription></Field></div>
      <div className="flex justify-end">{choices(target, source.trim() || undefined, after)}</div></div>}
  </div>;
}

const why = { missing: "the repo doesn't have it", off: 'off here', not_applicable: "can't go here" } as const;
function InHarnesses({ entry, entries, harnesses, revision, disconnected, changed }: { entry: ContentEntry; entries: ContentEntry[]; harnesses: HarnessRequirements[]; revision: number; disconnected?: string; changed: () => void }) {
  const own_ = useResource(useCallback(async (): Promise<Record<string, Shown>> => ({ [here]: { ...await api.assignment(), name: 'this Machine' } }), []), revision);
  const { setData, refresh } = own_;
  const accept = useCallback((machine: string, snapshot: CachedAssignmentSnapshot) => setData(previous => previous && machine === here ? { [here]: { ...previous[here], ...snapshot } } : previous), [setData]);
  const { pending, write } = useAssignmentWrites({ assignments: own_.data, accept, refresh });
  const shown = own_.data?.[here];
  const turnOn = async (harness: string, needed: ContentEntry) => {
    if (!shown) return;
    const kind = needed.type === 'rule' ? 'rule' : 'skill', name = needed.name;
    const change: ToggleChange = { harness, kind, item_id: needed.id!, name, enabled: true };
    const before = own(harnessOf(shown.assignment, harness)[kind === 'rule' ? 'rules' : 'skills'], needed.id!) ?? null;
    const snapshot = await write(here, { changes: [change] }, { expected: { revision: shown.revision }, when: 'queue' });
    if (!snapshot) return;
    changed();
    toastUndo([here], { title: `Turned on ${name} in ${harness}`, undo: () => void (async () => {
      let conflict = false;
      const undone = await write(here, { changes: [{ ...change, enabled: before }] }, { expected: { revision: snapshot.revision }, when: 'idle', onConflict: () => { conflict = true; } });
      if (conflict) toast({ title: 'Undo is no longer available', description: 'Something else changed the Assignment since.' });
      if (undone) { toast({ title: `Undid turning on ${name} in ${harness}` }); changed(); }
    })() });
  };
  const line = (harness: string, { needs, why: reason, via }: Unmet) => {
    const needed = entries.find(value => value.item === needs && value.draft !== 'deleted');
    return <li key={needs} className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1"><span className="min-w-0 [overflow-wrap:anywhere]"><span className="font-medium">{nameOf(needs)}</span> <span className="text-muted-foreground">· {why[reason]}{via.length > 0 && `, needed through ${namesOf(via)}`}</span></span>
      {reason === 'off' && needed?.id && <Button size="sm" variant="outline" aria-label={`Turn on ${nameOf(needs)} in ${harness}`} disabled={!!disconnected || !shown} aria-disabled={pending.has(here)} title={disconnected} onClick={() => { if (!pending.has(here)) void turnOn(harness, needed); }}>Turn on</Button>}</li>;
  };
  return <Section title="Requirements in this Machine's Harnesses">
    <ErrorNotice title="Could not read the Assignment" error={own_.error} read={own_} />
    {harnesses.length ? <ul aria-label="Requirements by Harness" className={list}>{harnesses.map(({ harness, enabled, unmet }) => <li key={harness} aria-label={harness} className="flex flex-col gap-2 px-3 py-2">
      <div className="flex flex-wrap items-center gap-2"><span className="font-medium">{harness}</span>
        {unmet.length ? <Badge variant={enabled ? 'warning' : 'outline'}>{enabled ? 'Something is missing' : `${entry.name} is off here`}</Badge> : <Badge variant={enabled ? 'success' : 'outline'}>{enabled ? 'Has all it needs' : `${entry.name} is off here`}</Badge>}
        {!enabled && <span className="text-xs text-muted-foreground">{unmet.length ? 'If you turn it on, this is missing:' : 'If you turn it on, it has all it needs.'}</span>}</div>
      {unmet.length > 0 && <ul aria-label={`Missing in ${harness}`} className="flex flex-col gap-1.5">{unmet.map(value => line(harness, value))}</ul>}</li>)}</ul>
      : <None>No Harness is on. Turn one on in Settings.</None>}
  </Section>;
}
