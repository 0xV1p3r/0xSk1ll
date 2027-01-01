// Several items of the Library at once: which are selected, and what can be done with them.
import { useMemo, useRef, useState } from 'react';
import { X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { api } from './api';
import { dialogBusy, useMutation, type Resource } from './hooks';
import { useImpactConfirm } from './impact';
import { markable } from './library';
import { plural } from './model';
import { ErrorNotice, Loading, Nothing, Notice, Pending } from './shared';
import { maxTags, normalized, suggestedTags, tagProblem } from './Tags';
import { toast } from './toast';
import type { CollectionsView, ContentEntry, ItemId } from './types';

export type Selectable = ContentEntry & { id: ItemId; item: string };
/** The selected items by ID, so they stay selected when the list is read again or one is renamed. One that leaves the Library is no longer selected, also when it comes back. */
export function useSelection(entries: ContentEntry[]) {
  const [chosen, setChosen] = useState<ReadonlySet<ItemId>>(new Set());
  const byId = useMemo(() => new Map(entries.filter(markable).map(entry => [entry.id, entry])), [entries]);
  const gone = [...chosen].filter(id => !byId.has(id));
  const selected = gone.length ? new Set([...chosen].filter(id => byId.has(id))) : chosen;
  if (gone.length) setChosen(selected);
  const set = (ids: readonly ItemId[], on: boolean) => setChosen(previous => { const next = new Set(previous); for (const id of ids) if (on) next.add(id); else next.delete(id); return next; });
  return { selected, byId, set, clear: () => setChosen(new Set()) };
}
export type Selection = ReturnType<typeof useSelection>;

const nameList = (items: readonly Selectable[], most = 8) => items.slice(0, most).map(item => item.name).join(', ') + (items.length > most ? ` and ${items.length - most} more` : '');
type Shared = { targets: Selectable[]; linked: boolean; close: () => void; changed: () => void };
const afterCommit = (linked: boolean) => linked ? ' Linked Machines get this after you commit.' : ' Commit to save it to history.';

function TagsDialog({ targets, known, linked, close, changed }: Shared & { known: string[] }) {
  const [adding, setAdding] = useState<string[]>([]), [removing, setRemoving] = useState<string[]>([]), [text, setText] = useState('');
  const mutation = useMutation(changed, 'Tags not changed');
  const typed = normalized(text);
  const problem = tagProblem(text, []) || (adding.includes(typed) ? 'This tag is in the list already.' : typed && targets.every(item => item.tags.includes(typed) && !removing.includes(typed)) ? 'Every selected item has this tag.' : '');
  // What is typed counts without pressing Add.
  const add = typed && !problem ? [...adding, typed] : adding, remove = removing.filter(tag => !add.includes(tag));
  const tooMany = targets.filter(item => new Set([...item.tags.filter(tag => !remove.includes(tag)), ...add]).size > maxTags);
  const present = [...new Set(targets.flatMap(item => item.tags))].sort((a, b) => a.localeCompare(b));
  const suggestions = known.filter(tag => !add.includes(tag) && tag.includes(typed) && !targets.every(item => item.tags.includes(tag))).slice(0, suggestedTags);
  const stage = (tag: string) => { setAdding(previous => [...previous, tag]); setRemoving(previous => previous.filter(value => value !== tag)); setText(''); };
  const save = () => void mutation.run(() => api.editTagsOfMany({ items: targets.map(item => item.item), add, remove }), answers => {
    const now = new Map(answers.map(answer => [answer.item, answer.tags]));
    const unanswered = targets.filter(item => !now.has(item.item));
    const different = targets.filter(item => now.has(item.item) && JSON.stringify([...now.get(item.item)!].sort()) !== JSON.stringify([...item.tags].sort()));
    const same = targets.length - unanswered.length - different.length;
    toast({ title: different.length ? `Tags changed on ${plural(different.length, 'item')}` : 'No tags changed', tone: unanswered.length ? 'warning' : 'default',
      description: [same > 0 && `${plural(same, 'item')} had them like that already.`, unanswered.length > 0 && `Not changed: ${nameList(unanswered)}.`].filter(Boolean).join(' ') || undefined });
    close();
  });
  const blocked = mutation.pending || !targets.length;
  return <DialogContent busy={mutation.pending}><DialogHeader><DialogTitle>Edit tags of {plural(targets.length, 'item')}</DialogTitle><DialogDescription className="[overflow-wrap:anywhere]">{nameList(targets)}</DialogDescription></DialogHeader>
    <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); if (typed && !problem) stage(typed); }}>
      <Field data-invalid={!!problem}><FieldLabel htmlFor="new-tag">Add to all of them</FieldLabel>
        <div className="flex gap-2"><Input id="new-tag" autoComplete="off" className="min-w-0 flex-1" placeholder="New tag" value={text} readOnly={mutation.pending} aria-invalid={!!problem} onChange={event => setText(event.target.value)} />
          <Button type="submit" variant="outline" disabled={!typed || !!problem || blocked}>Add</Button></div>
        {problem && <FieldError className="text-xs">{problem}</FieldError>}</Field>
      {adding.length > 0 && <div role="group" aria-label="Tags to add" className="flex flex-wrap gap-1.5">{adding.map(tag => <Badge key={tag} variant="success" className="max-w-64"><span className="truncate">{tag}</span>
        <button type="button" aria-label={`Don't add ${tag}`} disabled={blocked} onClick={() => setAdding(previous => previous.filter(value => value !== tag))} className="-mr-1 grid size-4 shrink-0 cursor-pointer place-items-center rounded-full outline-none hover:bg-foreground/10 focus-visible:ring-2 focus-visible:ring-ring"><X aria-hidden className="size-3" /></button></Badge>)}</div>}
      {suggestions.length > 0 && <div role="group" aria-label="Suggested tags" className="flex flex-wrap gap-1.5">{suggestions.map(tag => <Button key={tag} type="button" variant="outline" size="xs" className="max-w-48" aria-label={`Add tag ${tag}`} disabled={blocked} onClick={() => stage(tag)}><span className="truncate">{tag}</span></Button>)}</div>}
      {present.length > 0 && <div role="group" aria-labelledby="remove-tags" className="flex flex-col gap-2"><p id="remove-tags" className="text-sm font-medium">Remove from those that have it</p>
        <div className="flex flex-wrap gap-1.5">{present.map(tag => { const out = remove.includes(tag), count = targets.filter(item => item.tags.includes(tag)).length;
          return <Button key={tag} type="button" variant="outline" size="xs" aria-pressed={out} aria-label={`Remove tag ${tag}, on ${count} of ${targets.length}`} disabled={blocked} className={`max-w-64 ${out ? 'border-destructive text-destructive-foreground line-through' : ''}`}
            onClick={() => { setAdding(previous => previous.filter(value => value !== tag)); setRemoving(previous => out ? previous.filter(value => value !== tag) : [...previous, tag]); }}><span className="truncate">{tag}</span><span className="text-muted-foreground tabular-nums">{count}/{targets.length}</span></Button>; })}</div></div>}
      {tooMany.length > 0 && <Notice title="Too many tags" tone="warning">An item can have at most {maxTags} tags. These would have more: {nameList(tooMany)}.</Notice>}
      {(add.length > 0 || remove.length > 0) && <p className="[overflow-wrap:anywhere]">{[add.length > 0 && `Adds ${add.join(', ')}.`, remove.length > 0 && `Removes ${remove.join(', ')}.`].filter(Boolean).join(' ')}</p>}
      <p className="text-xs text-muted-foreground">Tags are saved to <code className="font-mono">tags.toml</code> in this Machine's Draft, for all of these items or for none.{afterCommit(linked)}</p>
      <ErrorNotice error={mutation.error} title="No tags changed" />
      <DialogFooter><Button type="button" variant="outline" disabled={mutation.pending} onClick={close}>Cancel</Button>
        <Button type="button" disabled={blocked || !!problem || tooMany.length > 0 || !(add.length || remove.length)} onClick={save}><Pending pending={mutation.pending}>Save tags</Pending></Button></DialogFooter></form></DialogContent>;
}

function CollectionDialog({ targets, collections, linked, close, changed }: Shared & { collections: Resource<CollectionsView> }) {
  const [chosen, setChosen] = useState('');
  const [doing, setDoing] = useState<'add' | 'remove'>();
  const mutation = useMutation(changed, 'Collection not changed');
  const list = collections.data?.collections ?? [], collection = list.find(({ id }) => id === chosen) ?? list[0];
  const members = new Set(collection?.items.map(item => item.id)), inside = targets.filter(item => members.has(item.id)), outside = targets.filter(item => !members.has(item.id));
  const { ask, dialog: impactDialog } = useImpactConfirm();
  const asking = useRef(false);
  const save = async (what: 'add' | 'remove') => {
    if (asking.current) return;
    const change = what === 'add' ? outside : inside, rest = what === 'add' ? inside : outside;
    const edit = { id: collection.id, [what]: change.map(item => item.item) };
    asking.current = true;
    const agreed = await ask([{ change: { do: 'edit_collection', edit } }], { title: `Change the members of ${collection.name}?`, confirm: 'Change anyway' });
    asking.current = false;
    if (!agreed) return;
    setDoing(what);
    void mutation.run(() => api.editCollection(edit), answer => {
      const now = new Set(answer.items.map(item => item.id)), done = change.filter(item => now.has(item.id) === (what === 'add')), failed = change.filter(item => !done.includes(item));
      const verb = what === 'add' ? 'added to' : 'removed from';
      toast({ title: done.length ? `${plural(done.length, 'item')} ${verb} ${answer.name}` : `Nothing ${verb} ${answer.name}`, tone: failed.length ? 'warning' : 'default',
        description: [rest.length > 0 && `${plural(rest.length, 'item')} ${rest.length === 1 ? 'was' : 'were'} ${what === 'add' ? 'in it already' : 'not in it'}.`, failed.length > 0 && `Not ${verb} it: ${nameList(failed)}.`].filter(Boolean).join(' ') || undefined });
      collections.setData(previous => previous && { ...previous, collections: previous.collections.map(value => value.id === answer.id ? answer : value) });
      close();
    });
  };
  const problem = collections.data?.problem ?? (collections.data ? '' : collections.error);
  return <DialogContent busy={mutation.pending}><DialogHeader><DialogTitle>Add to or remove from a collection</DialogTitle><DialogDescription className="[overflow-wrap:anywhere]">{plural(targets.length, 'item')}: {nameList(targets)}</DialogDescription></DialogHeader>
    {problem ? <ErrorNotice error={problem} title="Collections can't be read" /> : !collections.data ? <Loading rows={2} />
      : !collection ? <Nothing title="No collections yet">A collection is a named group of Skills, Imports and Rules. Create one, then add these items to it.</Nothing> : <>
        <Field><FieldLabel htmlFor="bulk-collection">Collection</FieldLabel><NativeSelect id="bulk-collection" className="w-full max-w-full" value={collection.id} disabled={mutation.pending} onChange={event => { mutation.reset(); setChosen(event.target.value); }}>
          {list.map(({ id, name }) => <NativeSelectOption key={id} value={id}>{name}</NativeSelectOption>)}</NativeSelect></Field>
        <p role="status">{!inside.length ? `None of them is in ${collection.name}.` : !outside.length ? `All of them are in ${collection.name}.` : `In ${collection.name}: ${nameList(inside)}. Not in it: ${nameList(outside)}.`}</p>
        <p className="text-xs text-muted-foreground">Where a collection is on, its items are too, unless an item has a setting of its own.{afterCommit(linked)}</p></>}
    <ErrorNotice error={mutation.error} title="Collection not changed" />
    <DialogFooter><Button variant="outline" disabled={mutation.pending} onClick={close}>{collection ? 'Cancel' : 'Close'}</Button>
      {collection && !problem && <><Button variant="outline" disabled={mutation.pending || !inside.length} onClick={() => void save('remove')}><Pending pending={mutation.pending && doing === 'remove'}>{inside.length ? `Remove ${inside.length}` : 'Remove'}</Pending></Button>
        <Button disabled={mutation.pending || !outside.length} onClick={() => void save('add')}><Pending pending={mutation.pending && doing === 'add'}>{outside.length ? `Add ${outside.length}` : 'Add'}</Pending></Button></>}</DialogFooter>{impactDialog}</DialogContent>;
}

/** What is selected, and the changes to it. They go to the items in `shown` only. */
export function BulkBar({ selection, shown, showAll, known, collections, linked, disconnected, changed }: {
  selection: Selection; shown: ItemId[]; showAll: () => void; known: string[]; collections: Resource<CollectionsView>; linked: boolean; disconnected?: string; changed: () => void;
}) {
  // The items as they were shown when the dialog opened: a list that changes behind it adds none.
  const [dialog, setDialog] = useState<{ what: 'tags' | 'collection'; ids: ItemId[] }>();
  const close = () => setDialog(undefined);
  const count = selection.selected.size, hidden = count - shown.length;
  const targets = dialog?.ids.flatMap(id => selection.byId.get(id) ?? []) ?? [];
  const shared = { targets, linked, close, changed };
  const body = dialog?.what === 'tags' ? <TagsDialog {...shared} known={known} /> : dialog && <CollectionDialog {...shared} collections={collections} />;
  return <>{count > 0 && <div role="group" aria-label="Selected items" className="sticky bottom-3 z-20 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border bg-popover px-3.5 py-2.5 text-sm shadow-lg">
    <span role="status" className="font-medium">{count} selected</span>
    {hidden > 0 && <span className="text-muted-foreground">{shown.length ? `${hidden} of them` : count === 1 ? 'It' : 'All of them'} {hidden === 1 ? 'is' : 'are'} hidden by the search or filters and won't be changed. <Button variant="link" className="h-auto p-0" onClick={showAll}>Show all</Button></span>}
    <div className="flex flex-wrap gap-2"><Button variant="outline" size="sm" disabled={!shown.length || !!disconnected} title={disconnected} onClick={() => setDialog({ what: 'tags', ids: shown })}>Edit tags…</Button>
      <Button variant="outline" size="sm" disabled={!shown.length || !!disconnected} title={disconnected} onClick={() => setDialog({ what: 'collection', ids: shown })}>Collection…</Button>
      <Button variant="ghost" size="sm" onClick={selection.clear}>Clear selection</Button></div></div>}
    <Dialog open={!!dialog} onOpenChange={open => { if (!open && !dialogBusy()) close(); }}>{body}</Dialog></>;
}
