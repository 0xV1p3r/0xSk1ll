// The Library's saved searches: a name for a search text and filters, kept on this Machine.
import { useState } from 'react';
import { Bookmark, Trash2 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api } from './api';
import { useMutation } from './hooks';
import { describeSearch, savedAs } from './library';
import { ErrorNotice, Notice, Pending } from './shared';
import { toast } from './toast';
import type { ItemId, LibraryMarks, SavedSearch } from './types';

const maxName = 60;
/** `current`: what the Library is searched by now; `undefined` if by nothing. `run`: search by a saved one. */
export function SavedSearches({ searches, current, collection, disabled, run, saved }: {
  searches: SavedSearch[]; current?: Pick<SavedSearch, 'search' | 'filters'>; collection: (id: ItemId) => string | undefined;
  /** They can't be changed, or aren't there yet. */
  disabled: boolean; run: (search: SavedSearch) => void; saved: (marks: LibraryMarks) => void;
}) {
  const [open, setOpen] = useState<'save' | 'manage'>();
  const [name, setName] = useState('');
  const saving = useMutation(undefined, 'Search not saved'), deleting = useMutation(undefined, 'Saved search not deleted');
  const taken = savedAs(searches, name);
  const save = () => { if (current && name.trim() && !disabled) void saving.run(() => api.saveSearch({ search: { ...current, name: name.trim() }, replace: !!taken }), marks => {
    saved(marks); setOpen(undefined); toast({ title: taken ? `Saved search ${name.trim()} replaced` : `Search saved as ${name.trim()}` });
  }); };
  const close = (next: boolean) => { if (!next && !saving.pending && !deleting.pending) setOpen(undefined); };
  return <><DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" />}><Bookmark data-icon="inline-start" />Saved searches</DropdownMenuTrigger>
    <DropdownMenuContent className="max-w-80">
      {searches.length ? <DropdownMenuGroup>{searches.map(search => <DropdownMenuItem key={search.name} onClick={() => run(search)}><span className="min-w-0"><span className="block truncate">{search.name}</span>
        <span className="block truncate text-xs text-muted-foreground">{describeSearch(search, collection)}</span></span></DropdownMenuItem>)}</DropdownMenuGroup>
        : <DropdownMenuGroup><DropdownMenuLabel className="font-normal">None yet. Search or filter the Library, then save that here.</DropdownMenuLabel></DropdownMenuGroup>}
      <DropdownMenuSeparator />
      <DropdownMenuGroup><DropdownMenuItem disabled={!current || disabled} onClick={() => { setName(''); saving.reset(); setOpen('save'); }}>Save this search…</DropdownMenuItem>
        {searches.length > 0 && <DropdownMenuItem disabled={disabled} onClick={() => { deleting.reset(); setOpen('manage'); }}>Delete saved searches…</DropdownMenuItem>}</DropdownMenuGroup>
    </DropdownMenuContent></DropdownMenu>
    <Dialog open={open === 'save'} onOpenChange={close}><DialogContent busy={saving.pending}><DialogHeader><DialogTitle>Save this search</DialogTitle>
      <DialogDescription>Finds: {current && describeSearch(current, collection)}. Only this Machine has it.</DialogDescription></DialogHeader>
      <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); save(); }}>
        <Field><FieldLabel htmlFor="search-name">Name</FieldLabel><Input id="search-name" autoComplete="off" maxLength={maxName} value={name} readOnly={saving.pending} onChange={event => setName(event.target.value)} /></Field>
        {taken && <Notice title={`${taken.name} is taken`} tone="warning">It finds: {describeSearch(taken, collection)}. Replace it, or use another name.</Notice>}
        <ErrorNotice error={saving.error} title="Search not saved" />
        <DialogFooter><Button type="button" variant="outline" disabled={saving.pending} onClick={() => setOpen(undefined)}>Cancel</Button>
          <Button type="submit" disabled={!name.trim() || saving.pending}><Pending pending={saving.pending}>{taken ? 'Replace' : 'Save'}</Pending></Button></DialogFooter></form></DialogContent></Dialog>
    <Dialog open={open === 'manage'} onOpenChange={close}><DialogContent busy={deleting.pending}><DialogHeader><DialogTitle>Delete saved searches</DialogTitle>
      <DialogDescription>Deleting one changes no item.</DialogDescription></DialogHeader>
      {searches.length ? <ul className="flex max-h-[50vh] flex-col divide-y overflow-y-auto">{searches.map(search => <li key={search.name} className="flex items-center gap-3 py-2"><div className="min-w-0 flex-1"><p className="font-medium [overflow-wrap:anywhere]">{search.name}</p>
        <p className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{describeSearch(search, collection)}</p></div>
        <Button variant="ghost" size="icon-sm" aria-label={`Delete ${search.name}`} title="Delete" disabled={deleting.pending || disabled} onClick={() => void deleting.run(() => api.deleteSearch(search.name), saved)}><Trash2 /></Button></li>)}</ul>
        : <p role="status" className="text-sm text-muted-foreground">No saved searches left.</p>}
      <ErrorNotice error={deleting.error} title="Saved search not deleted" />
      <DialogFooter><Button variant="outline" disabled={deleting.pending} onClick={() => setOpen(undefined)}>Done</Button></DialogFooter></DialogContent></Dialog></>;
}
