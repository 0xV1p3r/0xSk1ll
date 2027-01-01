import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { Plus, X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { api } from './api';
import { activeHarnesses, useAssignments } from './assignmentData';
import { toastUndo, undoWrites, useAssignmentWrites } from './assignments';
import { collectionsRefused, effect, listed, presentMembers, turned, withChanges, type Present } from './collections';
import { useMutation } from './hooks';
import { ConfirmImpact, useGuardedWrites, useImpactConfirm } from './impact';
import { typeLabels } from './library';
import type { Member } from './machines';
import { cellState, harnessOf, own, plural, searchScore, splitItem, type Membership } from './model';
import { ErrorNotice, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, SectionTitle, Segmented } from './shared';
import { forApp } from './wording';
import { forgetTyped } from './typed';
import type { Assignment, CollectionView, ContentEntry, StatusView, ToggleChange } from './types';

const nameOf = (item: string) => splitItem(item).name;
type Value = 'on' | 'off' | 'unset';
const valueOf = (setting: boolean | null): Value => setting === null ? 'unset' : setting ? 'on' : 'off';
const settingIn = (assignment: Assignment, harness: string, id: string) => own(harnessOf(assignment, harness).collections ?? {}, id) ?? null;
const choices = [{ value: 'on', label: 'On', enabled: true, doing: 'Turning it on' }, { value: 'off', label: 'Off', enabled: false, doing: 'Turning it off' },
  { value: 'unset', label: 'Not set', enabled: null, doing: 'Choosing Not set' }] as const;

/** Skills, Imports and Rules of the Library to choose from, by a search. */
function ItemPicker({ entries, chosen, choose, autoFocus = false }: { entries: ContentEntry[]; chosen: string[]; choose: (items: string[]) => void; autoFocus?: boolean }) {
  const id = useId();
  const [search, setSearch] = useState('');
  const shown = entries.filter(entry => searchScore(search, entry.name, entry.description, ...entry.tags) > 0);
  const all = shown.filter(entry => entry.id != null).map(entry => entry.item!);
  const missing = all.filter(item => !chosen.includes(item));
  return <div className="flex min-w-0 flex-col gap-2">
    <div className="flex flex-wrap items-center gap-2">
      <Field className="min-w-48 flex-1"><FieldLabel className="sr-only" htmlFor={id}>Search Skills, Imports and Rules</FieldLabel>
        <Input id={id} type="search" autoFocus={autoFocus} autoComplete="off" value={search} placeholder="Search Skills, Imports and Rules" onChange={event => setSearch(event.target.value)}
          onKeyDown={event => { if (event.key === 'Enter') event.preventDefault(); }} /></Field>
      {all.length > 1 && <Button type="button" variant="outline" size="sm" onClick={() => choose(missing.length ? [...chosen, ...missing] : chosen.filter(item => !all.includes(item)))}>{missing.length ? `Select all ${all.length}` : 'Select none'}</Button>}
    </div>
    {shown.length ? <ul aria-label="Items to add" className="max-h-56 divide-y overflow-auto rounded-lg border">{shown.map(entry => <li key={entry.item}>
      <label className="flex cursor-pointer items-center gap-3 px-3 py-2 hover:bg-muted/50 has-data-disabled:cursor-not-allowed">
        <Checkbox checked={chosen.includes(entry.item!)} disabled={entry.id == null} aria-label={`${entry.name}, ${typeLabels[entry.type]}`}
          onCheckedChange={checked => choose(checked ? [...chosen, entry.item!] : chosen.filter(item => item !== entry.item))} />
        <span className="min-w-0 flex-1"><span className="font-medium [overflow-wrap:anywhere]">{entry.name}</span>
          {(entry.id == null || entry.description) && <span className="block truncate text-xs text-muted-foreground">{entry.id == null ? 'Can be added once sk1ll has given it an Item ID.' : entry.description}</span>}</span>
        <span className="text-xs text-muted-foreground">{typeLabels[entry.type]}</span></label></li>)}</ul>
      : <p role="status" className="rounded-lg border px-3 py-4 text-center text-muted-foreground">{entries.length ? 'Nothing matches this search.' : 'Every Skill, Import and Rule is in it already.'}</p>}
  </div>;
}

const maxName = 60, maxDescription = 500;
function nameProblem(name: string, others: CollectionView[]): string {
  const text = name.trim();
  if (!text) return 'Enter a name.';
  if ([...text].length > maxName) return `Use at most ${maxName} characters.`;
  return others.some(other => other.name.toLowerCase() === text.toLowerCase()) ? 'Another collection has this name.' : '';
}
function Words({ autoFocus = false, name, setName, description, setDescription, problem, readOnly }: {
  name: string; setName: (name: string) => void; description: string; setDescription: (description: string) => void; problem: string; readOnly: boolean; /** In a dialog, the dialog moves the focus and brings it back. */ autoFocus?: boolean;
}) {
  const id = useId();
  const [touched, setTouched] = useState(false);
  const shown = touched && !!problem;
  return <>
    <Field data-invalid={shown}><FieldLabel htmlFor={`${id}-name`}>Name</FieldLabel>
      <Input id={`${id}-name`} autoFocus={autoFocus} autoComplete="off" value={name} readOnly={readOnly} aria-invalid={shown} aria-describedby={`${id}-problem`} onBlur={() => { if (name) setTouched(true); }} onChange={event => { setName(event.target.value); setTouched(true); }} />
      {shown && <FieldError id={`${id}-problem`}>{problem}</FieldError>}</Field>
    <Field><FieldLabel htmlFor={`${id}-description`}>Description (optional)</FieldLabel>
      <Input id={`${id}-description`} autoComplete="off" value={description} maxLength={maxDescription} readOnly={readOnly} onChange={event => setDescription(event.target.value)} /></Field>
  </>;
}
function NewCollection({ collections, entries, created, close: closed }: { collections: CollectionView[]; entries: ContentEntry[]; created: (collection: CollectionView) => void; close: () => void }) {
  const { close, ...exit } = useDialogExit(closed);
  const [name, setName] = useState(''), [description, setDescription] = useState(''), [items, setItems] = useState<string[]>([]);
  const creating = useMutation(undefined, 'Could not create the collection');
  const problem = nameProblem(name, collections);
  return <Dialog {...exit} onOpenChange={open => { if (!open && !creating.pending) close(); }}><DialogContent busy={creating.pending} className="sm:max-w-xl">
    <DialogHeader><DialogTitle>New collection</DialogTitle><DialogDescription>It changes nothing in your Harnesses until you turn it on in one.</DialogDescription></DialogHeader>
    <form className="flex min-w-0 flex-col gap-4" onSubmit={event => {
      event.preventDefault();
      if (!problem) void creating.run(() => api.createCollection({ name: name.trim(), description: description.trim() || null, items }), created);
    }}>
      <Words name={name} setName={setName} description={description} setDescription={setDescription} problem={problem} readOnly={creating.pending} />
      <div role="group" aria-label="Members" className="flex min-w-0 flex-col gap-2"><span className="text-sm font-medium">Members{items.length > 0 && ` (${items.length})`}</span><ItemPicker entries={entries} chosen={items} choose={setItems} /></div>
      <ErrorNotice title="Could not create the collection" error={creating.error} />
      <DialogFooter><Button type="button" variant="outline" disabled={creating.pending} onClick={close}>Cancel</Button>
        <Button type="submit" disabled={!!problem || creating.pending}><Pending pending={creating.pending}>Create</Pending></Button></DialogFooter>
    </form>
  </DialogContent></Dialog>;
}

type Setting = { machine: Member; harness: string; assignment: Assignment; held: Membership[]; members: Present[]; refused?: string };
type Choose = (setting: Setting, enabled: boolean | null, clear: Present[]) => void;
const changesFor = ({ harness, assignment }: Setting, { id, name }: CollectionView, enabled: boolean | null, clear: Present[]): ToggleChange[] => [
  ...settingIn(assignment, harness, id) === enabled ? [] : [{ harness, kind: 'collection' as const, item_id: id, name, enabled }],
  ...clear.map(({ id, item }) => ({ harness, kind: splitItem(item).kind as 'skill' | 'rule', item_id: id, name: nameOf(item), enabled: null }))];

/** A collection in one Harness: whether it is on there, what each choice would do, and the members that don't follow it. */
function HarnessSetting({ setting, collection, label, choose }: { setting: Setting; collection: CollectionView; label: string; choose: Choose }) {
  const { harness, assignment, held, members, refused } = setting;
  // A choice that waits for what becomes of the members' own toggles.
  const [asking, setAsking] = useState<boolean>();
  const row = useRef<HTMLLIElement>(null), question = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (asking !== undefined) question.current?.focus(); }, [asking]);
  const value = settingIn(assignment, harness, collection.id), state = (item: Present) => cellState(assignment, harness, item.item, item.id, held);
  const toggles = members.filter(item => state(item).explicit);
  const does = (enabled: boolean | null, clear: Present[] = []) => effect(turned(members, harness, { assignment, collections: held },
    { assignment: withChanges(assignment, changesFor(setting, collection, enabled, clear)), collections: held }));
  const back = () => { setAsking(undefined); row.current?.querySelector<HTMLElement>('[aria-pressed=true]')?.focus(); };
  const pick = (enabled: boolean | null, clear: Present[] = []) => { if (asking !== undefined) back(); choose(setting, enabled, clear); };
  const toggled = toggles.map(item => `${nameOf(item.item)} (${state(item).enabled ? 'on' : 'off'})`), one = toggles.length === 1;
  const own = toggled.length > 4 ? plural(toggled.length, 'member') : listed(toggled);
  const on = members.filter(item => state(item).enabled).length;
  return <li ref={row} aria-label={label} className="flex min-w-0 flex-col gap-1.5 px-3 py-2.5">
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5"><span className="font-medium">{harness}</span>
      <span className="text-xs text-muted-foreground">{members.length ? `${on} of ${members.length} members on` : 'No members here'}</span>
      {refused ? <Badge variant="secondary" className="ml-auto">{choices.find(choice => choice.enabled === value)!.label}</Badge>
        : <Segmented label={`${collection.name} in ${label}`} value={valueOf(value)} className="ml-auto" options={choices.map(({ value, label }) => ({ value, label }))}
          onChange={next => { const { enabled } = choices.find(choice => choice.value === next)!; if (enabled !== null && toggles.length) setAsking(enabled); else pick(enabled); }} />}</div>
    {asking === undefined ? <>
      {!refused && members.length > 0 && <p className="text-xs text-muted-foreground">{choices.filter(choice => choice.enabled !== value).map(({ enabled, doing }) => `${doing} ${does(enabled)}.`).join(' ')}</p>}
      {toggles.length > 0 && <p className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{own} {one ? 'is' : 'are'} set here on {one ? 'its' : 'their'} own, so {one ? "it doesn't" : "they don't"} follow the collection.
 {!refused && value !== null && <>{' '}Clearing {one ? 'that setting' : 'those settings'} {does(value, toggles)}. <Button variant="link" className="h-auto p-0 text-xs" aria-label={`Clear ${plural(toggles.length, 'own setting')} in ${label}`} onClick={() => pick(value, toggles)}>Clear {plural(toggles.length, 'own setting')}</Button></>}</p>}
    </> : <div role="group" aria-label={`Turn ${asking ? 'on' : 'off'} in ${label}`} className="flex flex-col gap-2 rounded-lg border bg-muted/40 p-3"
      onKeyDown={(event: KeyboardEvent) => { if (event.key === 'Escape') { event.stopPropagation(); back(); } }}>
      <p className="[overflow-wrap:anywhere]">{own} {one ? 'is' : 'are'} set here on {one ? 'its' : 'their'} own, which overrules the collection.</p>
      <p className="text-xs text-muted-foreground">{does(asking) === does(asking, toggles) ? `Either way, turning the collection ${asking ? 'on' : 'off'} ${does(asking)}.`
        : `Turning the collection ${asking ? 'on' : 'off'} ${does(asking)}. With ${one ? 'that setting' : 'those settings'} cleared too, it ${does(asking, toggles)}.`}</p>
      <div className="flex flex-wrap gap-2"><Button ref={question} size="sm" onClick={() => pick(asking, toggles)}>Turn {asking ? 'on' : 'off'} and clear {plural(toggles.length, 'own setting')}</Button>
        <Button size="sm" variant="outline" onClick={() => pick(asking)}>Turn {asking ? 'on' : 'off'} only</Button><Button size="sm" variant="ghost" onClick={back}>Cancel</Button></div>
    </div>}
  </li>;
}

function CollectionDetail({ gone, collection, collections, entries, settings, linked, choose, changed, reviewDraft, close, busy }: {
  /** Why it isn't there any more. What was typed stays readable. */ gone?: string;
  collection: CollectionView; collections: CollectionView[]; entries: ContentEntry[]; settings: { machine: Member; refused?: string; harnesses: Setting[] }[]; linked: boolean;
  choose: Choose; changed: () => void; reviewDraft: (item: string) => void; close: () => void; busy: (busy: boolean) => void;
}) {
  const { id, name, description, items } = collection;
  const [mode, setMode] = useState<'words' | 'add'>();
  // What is typed or chosen in one form stays while the other shows.
  const [words, setWords] = useState<{ name: string; description: string }>();
  const newName = words?.name ?? name, newDescription = words?.description ?? description ?? '';
  const [chosen, setChosen] = useState<string[]>([]);
  const [search, setSearch] = useState('');
  const editing = useMutation(changed, `Could not change the collection ${name}`);
  const { pending } = editing;
  useEffect(() => { busy(pending); return () => busy(false); }, [busy, pending]);
  const title = useRef<HTMLHeadingElement>(null), adding = useRef<HTMLDivElement>(null);
  // The picker opens below the button, which can be at the bottom of the dialog.
  useEffect(() => { if (mode === 'add') adding.current?.scrollIntoView?.({ block: 'nearest' }); }, [mode]);
  const start = (next: NonNullable<typeof mode>) => { editing.reset(); setMode(mode === next ? undefined : next); };
  const dropWords = () => { setWords(undefined); if (!chosen.length) forgetTyped(title.current); };
  const dropChosen = () => { setChosen([]); if (!words) forgetTyped(title.current); };
  const problem = nameProblem(newName, collections.filter(other => other.id !== id));
  const { ask, dialog: impactDialog } = useImpactConfirm();
  const asking = useRef(false);
  const edit = async (change: Omit<Parameters<typeof api.editCollection>[0], 'id'>) => {
    if (asking.current) return;
    // Other members can only turn something on or off here where the collection is set.
    if (onHere.length && (change.add || change.remove || change.remove_ids)) {
      asking.current = true;
      const agreed = await ask([{ change: { do: 'edit_collection', edit: { id, ...change } } }], { title: `Change the members of ${name}?`, confirm: 'Change anyway' });
      asking.current = false;
      if (!agreed) return;
    }
    void editing.run(() => api.editCollection({ id, ...change }), () => {
      setMode(undefined);
      if (change.add) dropChosen(); else if (change.name !== undefined) dropWords();
      // The control that was used goes away.
      title.current?.focus();
    });
  };
  const entryOf = (item: string | null) => entries.find(entry => entry.item === item);
  const own = settings.find(({ machine }) => machine.local)?.harnesses ?? [];
  const onHere = own.filter(({ assignment, harness }) => settingIn(assignment, harness, id) !== null).map(({ harness }) => harness);
  const deletion = own.flatMap(({ harness, assignment, held, members }) => {
    const change = turned(members, harness, { assignment, collections: held }, { assignment, collections: held.filter(c => c.id !== id) });
    return change.on.length || change.off.length ? [`In ${harness}, that ${effect(change)}.`] : [];
  });
  const shown = items.filter(member => searchScore(search, member.item ? nameOf(member.item) : member.id) > 0);
  const draftNote = `Saved to collections.toml in this Machine's Draft.${linked ? ' Linked Machines get it after you commit.' : ''}`;
  return <>
    <DialogHeader><DialogTitle ref={title} tabIndex={-1} className="pr-8 leading-snug outline-none [overflow-wrap:anywhere]">{name}</DialogTitle>
      <DialogDescription className="[overflow-wrap:anywhere]">{description ?? 'No description.'}</DialogDescription></DialogHeader>
    {gone && <Notice tone="warning" title={gone} action={<Button size="sm" variant="outline" onClick={() => { close(); reviewDraft('other:collections.toml'); }}>Review in Draft</Button>}>{mode === 'words' && words ? 'What you typed is still here, so you can copy it.' : 'Nothing here can be changed now.'}</Notice>}
    {mode === 'words' && <form aria-label="Edit name and description" className="flex flex-col gap-3 rounded-lg border p-3" onSubmit={event => { event.preventDefault(); if (!problem) void edit({ name: newName.trim(), description: newDescription.trim() }); }}>
      <Words autoFocus name={newName} setName={name => setWords({ name, description: newDescription })} description={newDescription} setDescription={description => setWords({ name: newName, description })} problem={gone ? '' : problem} readOnly={pending || !!gone} />
      {!gone && <><p className="text-xs text-muted-foreground">It stays on or off where it is now. {draftNote}</p>
      <div className="flex gap-2"><Button type="submit" size="sm" disabled={!!problem || pending}><Pending pending={pending}>Save</Pending></Button><Button type="button" size="sm" variant="outline" disabled={pending} onClick={() => { dropWords(); setMode(undefined); }}>Cancel</Button></div></>}
    </form>}
    <ErrorNotice title="Could not change the collection" error={editing.error} />
    {!gone && <>
    <section aria-label="Where it is on" className="flex min-w-0 flex-col gap-2">
      <div><SectionTitle>Where it is on</SectionTitle>
        <p className="text-xs text-muted-foreground">Members follow the collection, unless they are set in the Harness on their own. With several collections, one that is on is enough.</p></div>
      {settings.map(({ machine, refused, harnesses }) => <div key={machine.key} className="min-w-0 overflow-hidden rounded-lg border">
        {linked && <div className="border-b bg-muted px-3 py-1.5 text-xs text-muted-foreground"><span className="font-medium text-foreground">{machine.name}</span>{machine.local && ' · This Machine'}{refused && <p className="mt-0.5 [overflow-wrap:anywhere]">{refused}</p>}</div>}
        {refused && harnesses.every(({ assignment, harness }) => settingIn(assignment, harness, id) === null) ? <p className="px-3 py-2 text-xs text-muted-foreground">Not set in any Harness there.</p>
          : harnesses.length ? <ul className="divide-y">{harnesses.map(setting => <HarnessSetting key={setting.harness} setting={setting} collection={collection} label={`${machine.name} / ${setting.harness}`} choose={choose} />)}</ul>
          : <p className="px-3 py-2 text-muted-foreground">No Harnesses.</p>}
      </div>)}
    </section>
    <section aria-label="Members" className="flex min-w-0 flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2"><SectionTitle>Members ({items.length})</SectionTitle>
        <Button size="sm" variant="outline" className="ml-auto" aria-expanded={mode === 'add'} disabled={pending} onClick={() => start('add')}><Plus data-icon="inline-start" />Add members</Button></div>
      {mode === 'add' && <div ref={adding} role="group" aria-label="Add members" className="flex min-w-0 flex-col gap-3 rounded-lg border p-3">
        <ItemPicker autoFocus entries={entries.filter(entry => !items.some(member => member.item === entry.item))} chosen={chosen} choose={setChosen} />
        <p className="text-xs text-muted-foreground">{onHere.length > 0 && `The collection is set in ${listed(onHere)}, so what you add follows it there at once. `}{draftNote}</p>
        <div className="flex gap-2"><Button size="sm" disabled={!chosen.length || pending} onClick={() => void edit({ add: chosen })}><Pending pending={pending}>{chosen.length ? `Add ${plural(chosen.length, 'member')}` : 'Add'}</Pending></Button>
          <Button size="sm" variant="outline" disabled={pending} onClick={() => { dropChosen(); setMode(undefined); }}>Cancel</Button></div></div>}
      {items.length > 8 && <Input type="search" aria-label="Search members" placeholder="Search members" value={search} onChange={event => setSearch(event.target.value)} className="max-w-xs" />}
      {shown.length ? <ul aria-label="Members" className="divide-y rounded-lg border">{shown.map(member => {
        const entry = entryOf(member.item), label = member.item ? nameOf(member.item) : member.id;
        return <li key={member.id} className="flex min-w-0 items-center gap-3 py-1.5 pr-1.5 pl-3">
          <span className="min-w-0 flex-1"><span className={member.item ? 'font-medium [overflow-wrap:anywhere]' : 'font-mono text-xs [overflow-wrap:anywhere]'}>{label}</span>
            {!member.item ? <span className="block text-xs text-muted-foreground">No item has this ID now. It does nothing, and is a member again if the item comes back.</span>
              : entry?.description && <span className="block truncate text-xs text-muted-foreground">{entry.description}</span>}</span>
          {member.item ? <span className="text-xs text-muted-foreground">{entry ? typeLabels[entry.type] : splitItem(member.item).kind === 'rule' ? 'Rule' : 'Skill'}</span> : <Badge variant="outline">Not in the Library</Badge>}
          <Button size="icon-sm" variant="ghost" aria-label={`Remove ${label}`} title={`Remove ${label} from the collection`} disabled={pending} onClick={() => void edit(member.item ? { remove: [member.item] } : { remove_ids: [member.id] })}><X /></Button></li>;
      })}</ul> : <p className="rounded-lg border px-3 py-4 text-center text-muted-foreground">{items.length ? 'No member matches this search.' : 'No members yet.'}</p>}
    </section></>}
    <DialogFooter className="sm:justify-between">
      {gone ? <span /> : <ConfirmImpact change={{ do: 'delete_collection', id }} label="Delete…" size="default" title={`Delete the collection ${name}?`} confirmLabel="Delete collection" failure="Could not delete the collection" disabled={pending}
        description={`${items.length ? `Its ${items.length === 1 ? 'member stays' : `${items.length} members stay`} in the Library, and ${items.length === 1 ? 'keeps its' : 'keep their'} own settings. ` : ''}${deletion.length ? `They stop following the collection. ${deletion.join(' ')}` : "Nothing turns on or off in this Machine's Harnesses."} ${linked ? 'Linked Machines lose it after you commit. ' : ''}Discard the change in Draft to get it back.`}
        action={() => api.deleteCollection(id)} onDone={() => { close(); changed(); }} />}
      <div className="flex flex-col-reverse gap-2 sm:flex-row">{!gone && <><Button variant="outline" onClick={() => { close(); reviewDraft('other:collections.toml'); }}>Review in Draft</Button>
        <Button variant="outline" aria-expanded={mode === 'words'} disabled={pending} onClick={() => start('words')}>Edit…</Button></>}<Button variant="outline" onClick={close} disabled={pending}>Close</Button></div>
    </DialogFooter>
    {impactDialog}
  </>;
}

/** The collections of the skills repo: what is in each, and the Harnesses it is on in. */
export function Collections({ revision, status, entries, changed, reviewDraft, target }: { /** A collection to open, or a new one to make. Every new object is applied. */ target?: { id?: string }; revision: number; status: StatusView; entries: ContentEntry[]; changed: () => void; reviewDraft: (item: string) => void }) {
  const latestStatus = useRef(status);
  useEffect(() => { latestStatus.current = status; }, [status]);
  const { data, error, loading, refresh, accept } = useAssignments(revision, latestStatus);
  const { write, assignment } = useAssignmentWrites({ assignments: data?.assignments, accept, refresh });
  const { write: save, dialog: impactDialog } = useGuardedWrites(write, { assignments: data?.assignments, revision });
  const [search, setSearch] = useState('');
  const [creating, setCreating] = useState(false);
  const [opened, setOpened] = useState<string>();
  useEffect(() => { if (target?.id) setOpened(target.id); else if (target) setCreating(true); }, [target]);
  const [busy, setBusy] = useState(false);
  const closeDetail = useCallback(() => setOpened(undefined), []);
  const content = useRef<HTMLDivElement>(null), lastOpened = useRef<string>(undefined);
  useEffect(() => { if (opened) lastOpened.current = opened; }, [opened]);
  const present = data?.collections.collections.find(({ id }) => id === opened);
  // The open one as last seen, which stays open if it goes away meanwhile.
  const [seen, setSeen] = useState<CollectionView>();
  useEffect(() => { if (present) setSeen(present); }, [present]);
  if (!data) return <><ErrorNotice title="Could not load the collections" error={error} read={{ loading, refresh }} />{loading && <Loading />}</>;
  const { members, held, collections: { collections, problem } } = data;
  const linked = members.length > 1;
  const available = entries.filter(entry => entry.type !== 'unmanaged' && entry.item && entry.draft !== 'deleted').sort((a, b) => a.name.localeCompare(b.name));
  const settings = (collection: CollectionView) => members.map(machine => {
    const reported = machine.report?.collections?.some(c => c.id === collection.id);
    const refused = machine.readOnly ?? collectionsRefused(machine) ?? (machine.local || reported ? undefined : `${machine.name} doesn't have this collection yet. It gets it after you commit.`);
    return { machine, refused, harnesses: activeHarnesses(machine, status).map((harness): Setting =>
      ({ machine, harness, refused, assignment: assignment(machine.key), held: held[machine.key], members: presentMembers(collection, machine) })) };
  });
  const choose = (collection: CollectionView): Choose => async (setting, enabled, clear) => {
    const { machine, harness, assignment: before } = setting, changes = changesFor(setting, collection, enabled, clear);
    const previous = changes.map((change): ToggleChange => ({ ...change, enabled: change.kind === 'collection' ? settingIn(before, harness, collection.id)
      : own(harnessOf(before, harness)[change.kind === 'skill' ? 'skills' : 'rules'], change.item_id!) ?? null }));
    const snapshot = await save(machine.key, { changes }, { expected: { revision: own(data.assignments, machine.key)!.revision }, when: 'queue' });
    if (!snapshot) return;
    const where = `${machine.name} / ${harness}`, cleared = plural(clear.length, 'own setting');
    const switched = changes.some(change => change.kind === 'collection');
    toastUndo([machine.key], { title: !switched ? `Cleared ${cleared} in ${where}` : enabled === null ? `${collection.name} is not set in ${where} any more` : `Turned ${enabled ? 'on' : 'off'} ${collection.name} in ${where}`,
      description: switched && clear.length ? `Cleared ${cleared} of its members.` : undefined,
      undo: () => void undoWrites(write, [{ machine: machine.key, name: machine.name, changes: changes.length, previous: { changes: previous }, snapshot }], () => `Undid the change to ${collection.name} in ${where}`) });
  };
  const shown = collections.filter(({ name, description, items }) => searchScore(search, name, description, ...items.map(({ item }) => item && nameOf(item))) > 0);
  const current = present ?? (opened !== undefined && seen?.id === opened ? seen : undefined);
  const anySet = Object.values(assignment('here').harnesses).some(h => Object.keys(h.collections ?? {}).length > 0);
  const newButton = <Button disabled={!!problem} onClick={() => setCreating(true)}>New collection</Button>;
  return <div className="flex min-w-0 flex-col gap-4">
    <ErrorNotice title="Could not refresh the collections" error={error} read={{ loading, refresh }} />
    {problem && <Notice tone="warning" title="Collections can't be read" action={<Button size="sm" variant="outline" onClick={() => reviewDraft('other:collections.toml')}>Review in Draft</Button>}>
      <span className="[overflow-wrap:anywhere]">{forApp(problem)}</span><br />Fix <code className="font-mono">collections.toml</code> in the skills repo, or discard its change in Draft.
      {anySet && " Until then this Machine's Harnesses aren't updated, because one of them has a collection set."}</Notice>}
    {!problem && <Panel label="Collections">
      {collections.length > 0 && <PanelToolbar>
        <Input type="search" aria-label="Search collections" aria-keyshortcuts="/" placeholder="Search collections and members" className="h-8 w-64" value={search} onChange={event => setSearch(event.target.value)}
          onKeyDown={event => {
            const row = event.key === 'ArrowDown' && event.currentTarget.closest('section')?.querySelector<HTMLElement>('tbody tr');
            if (row) { event.preventDefault(); row.focus(); }
          }} />
        <div className="ml-auto">{newButton}</div></PanelToolbar>}
      {shown.length ? <Table aria-label="Collections" stickyFirstColumn>
        <TableHeader><TableRow><TableHead>Name</TableHead><TableHead>Members</TableHead><TableHead title="Harnesses where the collection is set">Set in</TableHead></TableRow></TableHeader>
        <TableBody>{shown.map(collection => {
          const { id, name, description, items } = collection, present = items.filter(({ item }) => item), absent = items.length - present.length;
          const set = settings(collection).flatMap(({ machine, harnesses }) => harnesses.flatMap(({ harness, assignment }) => {
            const on = settingIn(assignment, harness, id);
            return on === null ? [] : [{ where: machine.local ? harness : `${machine.name} / ${harness}`, on }];
          }));
          return <TableRow key={id} data-collection={id} tabIndex={0} aria-label={`View collection ${name}, ${plural(items.length, 'member')}`} className="cursor-pointer focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
            onClick={() => setOpened(id)} onKeyDown={event => { if (event.target === event.currentTarget && ['Enter', ' '].includes(event.key)) { event.preventDefault(); setOpened(id); } }}>
            <TableCell className="h-14 max-w-md min-w-48 whitespace-normal [overflow-wrap:anywhere]"><span className="font-medium">{name}</span>
              {description && <p dir="auto" className="mt-0.5 truncate text-xs text-muted-foreground" title={description}>{description}</p>}</TableCell>
            <TableCell className="max-w-72 min-w-40 whitespace-normal"><span className="tabular-nums">{items.length}</span>{absent > 0 && <> <Badge variant="outline">{absent} not in the Library</Badge></>}
              {present.length > 0 && <p className="mt-0.5 truncate text-xs text-muted-foreground">{present.map(({ item }) => nameOf(item!)).join(', ')}</p>}</TableCell>
            <TableCell><div className="flex max-w-sm flex-wrap gap-1">{set.map(({ where, on }) => <Badge key={where} variant={on ? 'brand' : 'secondary'}>{where}{on ? '' : ' · off'}</Badge>)}
              {!set.length && <span className="text-xs text-muted-foreground">Not set anywhere</span>}</div></TableCell>
          </TableRow>;
        })}</TableBody></Table>
        : collections.length ? <Nothing className="rounded-none border-0" title="No matching collections" action={<Button variant="outline" onClick={() => setSearch('')}>Clear search</Button>}>No name, description or member matches this search.</Nothing>
          : <Nothing className="rounded-none border-0" title="No collections yet" action={newButton}>Group Skills, Imports and Rules that belong together, then turn them on or off in a Harness as one.</Nothing>}
    </Panel>}
    {creating && <NewCollection collections={collections} entries={available} close={() => setCreating(false)} created={({ id }) => { setCreating(false); setOpened(id); changed(); }} />}
    <Dialog open={!!current} onOpenChange={open => { if (!open && !busy) closeDetail(); }}>
      <DialogContent ref={content} initialFocus={content} finalFocus={() => document.querySelector<HTMLElement>(`tr[data-collection="${CSS.escape(lastOpened.current ?? '')}"]`) ?? true} busy={busy} className="sm:max-w-2xl">
        {current && <CollectionDetail key={current.id} gone={present ? undefined : problem ? 'Collections can\'t be read now' : 'This collection was deleted'} collection={current} collections={collections} entries={available} settings={settings(current)} linked={linked} choose={choose(current)}
          changed={changed} reviewDraft={reviewDraft} close={closeDetail} busy={setBusy} />}
        {impactDialog}
      </DialogContent>
    </Dialog>
  </div>;
}
