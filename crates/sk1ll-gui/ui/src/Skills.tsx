import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { ArrowDown, ArrowUp, ChevronDown, Code, File, Folder, LoaderCircle, SquareTerminal } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { toast } from './toast';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { useMutation, useResource, type Resource } from './hooks';
import { ChangeBadge, DiffView, ErrorNotice, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, When } from './shared';
import { plural, searchScore } from './model';
import { changedText, fromSaved, harnessesOf, inOrder, isFiltered, markable, noFilters, passes, placements, toSaved, typeLabels, withEdit, type LibraryFacts, type LibraryFilters, type LibrarySort } from './library';
import { keyOf as keyFor } from './library';
import { MarkButtons, movePin, type Marking } from './LibraryMarks';
import { FilterBar, MatchRow, useContentSearch } from './LibrarySearch';
import { BulkBar, useSelection } from './LibrarySelection';
import { SavedSearches } from './SavedSearches';
import { FindingsBadge, ItemFindings, RepoFindings, findingsLabel } from './Diagnostics';
import { RowTags, TagEditor } from './Tags';
import { Usage } from './Usage';
import { DeletedItems, HistoryView } from './ItemHistory';
import { Relations } from './Relations';
import { ConfirmImpact } from './impact';
import { SkillFile, canLeaveFile, type FileEditState, type FileLinks, type FileTarget } from './SkillFile';
import { unifiedDiff } from './textDiff';
import type { CollectionView, ContentEntry, ContentQuery, ContentType, ContentVariant, Editor, EditorsView, EditLibrary, Finding, ItemChanged, LibraryMarks, LibraryView, PeersView, SavedSearch, StatusView } from './types';

const loadEditors = () => api.editors(true);
// Bundled brand icons for the known editors; anything else gets a generic icon for its kind.
const editorIcons = import.meta.glob<string>('./assets/editors/*.svg', { eager: true, import: 'default', query: '?url' });
// Monochrome marks are masked so they take the text colour in both themes.
const monochromeIcons = new Set(['cursor', 'zed']);
function EditorIcon({ editor }: { editor: Editor }) {
  const src = editorIcons[`./assets/editors/${editor.id}.svg`];
  if (src && monochromeIcons.has(editor.id)) return <span aria-hidden data-icon="inline-start" className="size-4 shrink-0 bg-current" style={{ mask: `url("${src}") center / contain no-repeat` }} />;
  if (src) return <img src={src} alt="" data-icon="inline-start" className="size-4 shrink-0" />;
  const Icon = editor.id === 'file-manager' ? Folder : editor.kind === 'system' ? File : editor.kind === 'terminal' ? SquareTerminal : Code;
  return <Icon data-icon="inline-start" />;
}
const nameRule = 'Use letters, numbers, dots, underscores or hyphens; start with a letter or number.';
const validName = (name: string) => /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name) && !name.includes('..');
// Skills and Rules have separate namespaces; Imports and Unmanaged skills take Skill names.
const nameTaken = (entries: ContentEntry[], kind: 'skill' | 'rule', name: string) =>
  entries.some(entry => (entry.type === 'rule') === (kind === 'rule') && entry.name.toLowerCase() === name.toLowerCase());
const kindLabel = (kind?: 'skill' | 'rule') => kind === 'rule' ? 'Rule' : 'Skill';
const draftLabels = { added: 'Added', modified: 'Modified', deleted: 'Deleted' };
const rowLabel = (entry: ContentEntry, findings: Finding[]) => [`View ${typeLabels[entry.type]} ${entry.name}`, entry.draft && draftLabels[entry.draft],
  entry.variants.length > 1 && 'Differs', entry.clashes_with_repo && 'Name taken', findingsLabel(findings)].filter(Boolean).join(', ');
function DraftBadge({ entry }: { entry: ContentEntry }) {
  return entry.draft ? <ChangeBadge change={entry.draft} /> : <span className="text-muted-foreground">—</span>;
}

// A request from another screen; every new object is applied, even when the Library is already open.
// `open` is an item key (`entry.item ?? 'unmanaged:' + name`) whose dialog to open.
export type SkillsHandoff = { search?: string; filter?: ContentType; create?: 'skill' | 'rule'; open?: string; /** The items that were deleted. */ deleted?: boolean };
// What the Library returns to after another screen; the App holds it.
// `view`: the pins and times as last read, so the rows are in their places at once.
export type LibrarySession = { search: string; filters: LibraryFilters; sort: LibrarySort; scroll: number; view?: LibraryView };
export const newLibrarySession: LibrarySession = { search: '', filters: noFilters, sort: { column: 'name', descending: false }, scroll: 0 };
const noHandoff: SkillsHandoff = {};
// How long to wait for a write to show up in a fresh list of the Library.
const settleMs = 10000;
// The open item. `entry` is what to show until the list has it (`arrived`): a read that began before the write can
// come in after it. `type` is the type to wait for, since a fork keeps its key. A new `visit` starts the dialog afresh.
type Selection = { key: string; visit: number; harness?: string; path?: string; line?: number | null; type?: ContentType; entry?: ContentEntry; arrived?: boolean };
export function Skills({ fileEditState, entries, revision, changed, reviewDraft, assignment, addImport, openImports, status, peers, marksRevision = 0, handoff = noHandoff, session, checklist = false, disconnected }: {
  fileEditState?: RefObject<FileEditState>; handoff?: SkillsHandoff; session?: RefObject<LibrarySession>; status: StatusView; peers: Resource<PeersView>; entries: ContentEntry[]; revision: number; /** Moves on with each change of the favorites, pins and saved searches. */ marksRevision?: number; changed: () => void; reviewDraft: (item?: string) => void; assignment: (item: string, harness?: string) => void; addImport: () => void; openImports?: () => void;
  /** The getting-started checklist shows, with its own buttons for an empty Library. */
  checklist?: boolean;
  /** Why nothing can be saved right now. */
  disconnected?: string;
}) {
  const localSession = useRef(newLibrarySession);
  const searchInput = useRef<HTMLInputElement>(null);
  const memory = session ?? localSession;
  const [filters, setFilters] = useState(memory.current.filters);
  const changeFilters = useCallback((change: Partial<LibraryFilters>) => setFilters(previous => ({ ...previous, ...change })), []);
  const [search, setSearch] = useState(memory.current.search);
  const [sort, setSort] = useState<LibrarySort>(memory.current.sort);
  useEffect(() => { memory.current = { ...memory.current, search, filters, sort }; }, [memory, search, filters, sort]);
  const returnTo = useRef(handoff.search === undefined && handoff.filter === undefined ? memory.current.scroll : 0);
  useLayoutEffect(() => {
    const save = () => { memory.current = { ...memory.current, scroll: window.scrollY }; };
    // After the App has moved the focus to the heading, which scrolls to the top.
    const frame = returnTo.current > 0 ? requestAnimationFrame(() => window.scrollTo(0, returnTo.current)) : 0;
    window.addEventListener('scroll', save, { passive: true });
    return () => { cancelAnimationFrame(frame); window.removeEventListener('scroll', save); };
  }, [memory]);
  const editors = useResource(loadEditors, 0);

  const [creationMode, setCreating] = useState<'skill' | 'rule' | 'sk1ll'>();
  const bundled = creationMode === 'sk1ll';
  const creating = bundled ? 'skill' : creationMode;
  const [created, setCreated] = useState<{ key: string; kind: 'skill' | 'rule' }>();
  const [name, setName] = useState(''), [description, setDescription] = useState('');
  const creation = useMutation(changed, `Could not create the ${kindLabel(creating)}`);
  const resetCreation = creation.reset;
  const createPending = creation.pending || !!created;
  const [nameTouched, setNameTouched] = useState(false);
  // The list can already hold the new item while its creation is still pending.
  // Without one, a new Skill starts out with an error and its Harness can't tell when to load it.
  const describe = creationMode === 'skill' && !description.trim();
  const nameError = createPending ? '' : !name ? 'Enter a name' : !validName(name) ? nameRule : creating && nameTaken(entries, creating, name) ? 'This name is already taken.' : '';
  const startCreate = useCallback((kind: 'skill' | 'rule' | 'sk1ll') => { setName(kind === 'sk1ll' ? kind : ''); setNameTouched(false); setDescription(''); resetCreation(); setCreating(kind); }, [resetCreation]);

  const [selected, setSelected] = useState<Selection>();
  const visits = useRef(0);
  const open = useCallback((key: string, harness?: string, path?: string, line?: number | null) => setSelected({ key, harness, path, line, visit: ++visits.current }), []);
  const localEditState = useRef<FileEditState>('clean');
  const editState = fileEditState ?? localEditState;
  const [edit, setEdit] = useState<FileEditState>('clean');
  const guard = useCallback((state: FileEditState) => { editState.current = state; setEdit(state); }, [editState]);
  const canLeave = () => canLeaveFile(editState.current);
  const leave = (action: () => void) => {
    if (!canLeave()) return;
    guard('clean');
    action();
  };
  useEffect(() => {
    // The palette opens over an item that is being edited, and the App leaves asking about its edits to the Library.
    const replaces = !!handoff.open || !!handoff.create || !!handoff.deleted || handoff.search !== undefined;
    if (replaces && !canLeaveFile(editState.current)) return;
    if (handoff.search !== undefined || handoff.filter !== undefined) { setSearch(handoff.search ?? ''); setFilters({ ...noFilters, type: handoff.filter ?? 'all' }); }
    if (replaces) {
      guard('clean');
      if (handoff.open) open(handoff.open); else setSelected(undefined);
    }
    if (handoff.create) startCreate(handoff.create);
    // After the App has moved the focus to the heading.
    if (handoff.search !== undefined) requestAnimationFrame(() => searchInput.current?.focus());
  }, [handoff, editState, guard, open, startCreate]);

  const pressed = useRef({ x: 0, y: 0 });
  const sheet = useRef<HTMLDivElement>(null);
  const found = selected && entries.find(value => keyFor(value) === selected.key && (!selected.type || value.type === selected.type));
  // An item that left the Library stays open while its text has unsaved edits, or while a rename or Adopt that takes
  // its old name away is still to be answered.
  const [converting, setConverting] = useState(false);
  const entry = found ?? (selected && (!selected.arrived || converting || edit !== 'clean') ? selected.entry : undefined);
  const missing = !!entry && !found && !!selected?.arrived && !converting;
  useEffect(() => {
    if (found) setSelected(value => value?.key === keyFor(found) && (!value.type || value.type === found.type) ? { ...value, entry: found, type: undefined, arrived: true } : value);
  }, [found]);
  const { visit, arrived } = selected ?? {};
  useEffect(() => { if (arrived && !found && !converting && edit === 'clean') setSelected(value => value?.arrived ? undefined : value); }, [arrived, found, converting, edit]);
  useEffect(() => {
    if (visit === undefined || arrived) return;
    const timer = setTimeout(() => setSelected(value => value && { ...value, type: undefined, arrived: true }), settleMs);
    return () => clearTimeout(timer);
  }, [visit, arrived]);
  const createdArrived = !!created && entries.some(value => keyFor(value) === created.key);
  useEffect(() => {
    if (!created) return;
    const finish = () => {
      setCreated(undefined); setCreating(undefined); setSearch(''); setFilters(noFilters);
      open(created.key);
      toast({ title: `${kindLabel(created.kind)} created` });
    };
    if (createdArrived) { finish(); return; }
    const timer = setTimeout(finish, settleMs);
    return () => clearTimeout(timer);
  }, [created, createdArrived, open]);

  const lint = useResource(api.lint, revision);
  const findings = useMemo(() => {
    const byItem = new Map<string | null, Finding[]>();
    for (const finding of lint.data?.findings ?? []) byItem.set(finding.item, [...byItem.get(finding.item) ?? [], finding]);
    return byItem;
  }, [lint.data]);
  const findingsOf = (value: ContentEntry) => value.item && findings.get(value.item) || noFindings;
  // An item too broken to be listed has no row, so its findings show with the repo's.
  const unlisted = (lint.data?.findings ?? noFindings).filter(finding => !finding.item || !entries.some(value => value.item === finding.item));
  // Unmanaged skills change without a new revision; the list, which is read again now and then, tells.
  const unmanaged = JSON.stringify(entries.flatMap(value => value.variants.map(variant => [value.name, variant.hash, variant.locations])));
  const contents = useContentSearch(search, `${revision} ${unmanaged}`);
  const matches = new Map(contents.results?.items.map(value => [value.item, value]));
  const tags = [...new Set(entries.flatMap(value => value.tags))].sort((a, b) => a.localeCompare(b));
  const harnesses = [...new Set([...status.report.harnesses.map(harness => harness.name), ...entries.flatMap(harnessesOf)])].sort((a, b) => a.localeCompare(b));
  const library = useResource(api.library, `${revision} ${marksRevision}`), collections = useResource(api.collections, revision);
  const [lastView] = useState(memory.current.view);
  const view = library.data ?? lastView, groups = collections.data?.collections ?? noCollections;
  // A tag, Harness or collection that is gone can't be chosen any more, so it stops filtering too.
  const goneFilters = (wanted: LibraryFilters): Partial<LibraryFilters> => ({ ...wanted.tag && !tags.includes(wanted.tag) && { tag: '' }, ...wanted.harness && !harnesses.includes(wanted.harness) && { harness: '' },
    ...wanted.collection && collections.data && !collections.data.problem && !groups.some(({ id }) => id === wanted.collection) && { collection: '' } });
  const active = { ...filters, ...goneFilters(filters) }, gone = Object.keys(goneFilters(filters)).join(' ');
  useEffect(() => { if (gone) changeFilters(Object.fromEntries(gone.split(' ').map(name => [name, '']))); }, [gone, changeFilters]);
  useEffect(() => { if (library.data) memory.current = { ...memory.current, view: library.data }; }, [memory, library.data]);
  // Edits show at once. Each leaves when the Daemon has answered, and its answer holds the edits before it.
  const [edits, setEdits] = useState<EditLibrary[]>([]), lastEdit = useRef(Promise.resolve());
  const marks = useMemo(() => edits.reduce(withEdit<LibraryMarks>, view ?? noMarks), [edits, view]), setLibrary = library.setData;
  const setMarks = useCallback((next: LibraryMarks) => setLibrary(previous => previous && { ...previous, ...next }), [setLibrary]);
  const changes = useMemo(() => view && new Map((view.changed_problem ? [] : view.changed).map(value => [value.item, value])), [view]);
  const places = useMemo(() => placements(entries, status.report, view), [entries, status.report, view]);
  const members = useMemo(() => new Set(groups.find(({ id }) => id === filters.collection)?.items.map(item => item.id)), [groups, filters.collection]);
  const selection = useSelection(entries);
  const marking: Marking = { marks, present: id => selection.byId.has(id), disabled: disconnected ?? (library.data ? undefined : 'The favorites and pins are not there yet'),
    edit: request => {
      setEdits(previous => [...previous, request]);
      lastEdit.current = lastEdit.current.then(() => api.editLibrary(request))
        .then(setMarks, error => { toast({ title: 'Favorites and pins not changed', description: errorMessage(error), tone: 'destructive' }); })
        .then(() => setEdits(previous => previous.filter(edit => edit !== request)));
    } };
  // Until the diagnostics or the times are there, there is nothing to filter by.
  const facts: LibraryFacts = { marks, placements: places, changed: changes, findings: lint.data && findingsOf, members, now: (library.updatedAt ?? 0) };
  const named = new Set(entries.filter(value => searchScore(search, value.name, value.description, ...value.tags) > 0));
  const searched = entries.filter(value => named.has(value) || matches.has(keyFor(value)));
  const ordered = inOrder(searched.filter(value => passes(value, active, facts)), sort, marks.pins, changes);
  // Items only their files match come later, so they go below and move nothing.
  const visible = [...ordered.filter(value => named.has(value)), ...ordered.filter(value => !named.has(value))];
  // Without the pins and times, the rows would move once they come.
  const ordering = !view && library.loading && !library.error;
  // Items a filter leaves out only because what it asks isn't known.
  const unplacedUnknown = active.placement === 'unplaced' || active.placement === 'placed' ? searched.filter(value => passes(value, { ...active, placement: 'unknown' }, facts)).length : 0;
  const undated = active.days && changes ? searched.filter(value => passes(value, { ...active, days: 0 }, facts) && (value.item ? changes.get(value.item)?.at : null) == null).length : 0;
  const shownIds = visible.filter(markable).map(value => value.id), shownSelected = shownIds.filter(id => selection.selected.has(id));
  const anchor = useRef<string>(undefined), shift = useRef(false);
  // With Shift, everything from the item selected last up to this one goes the same way.
  const select = (id: string, on: boolean) => {
    const [from, to] = [shownIds.indexOf(anchor.current ?? id), shownIds.indexOf(id)];
    selection.set(shift.current && from >= 0 ? shownIds.slice(Math.min(from, to), Math.max(from, to) + 1) : [id], on);
    anchor.current = id; shift.current = false;
  };
  const rowKey = (event: KeyboardEvent<HTMLTableRowElement>, value: ContentEntry) => {
    // Its checkbox, star, pin and links keep what presses them; the other keys work from there too.
    if (event.target !== event.currentTarget && ['Enter', ' '].includes(event.key)) return;
    const id = markable(value) ? value.id : undefined, command = event.metaKey || event.ctrlKey;
    const arrow = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
    if (['Enter', ' '].includes(event.key)) open(keyFor(value));
    else if (arrow && event.altKey) { if (!id) return; movePin(marking, id, arrow < 0); }
    else if (arrow && !command) {
      const rows = [...event.currentTarget.parentElement!.querySelectorAll<HTMLElement>('tr[tabindex]')], next = rows[rows.indexOf(event.currentTarget) + arrow];
      const reached = visible[visible.indexOf(value) + arrow];
      if (event.shiftKey) { selection.set([value, reached].flatMap(item => item && markable(item) ? [item.id] : []), true); if (reached && markable(reached)) anchor.current = reached.id; }
      (next ?? (arrow < 0 ? searchInput.current : undefined))?.focus();
    } else if (event.key === 'x' && !command && !event.altKey) { if (id) select(id, !selection.selected.has(id)); }
    else if (event.key.toLowerCase() === 'a' && command && !event.shiftKey) selection.set(shownIds, true);
    else if (event.key === 'Escape' && selection.selected.size) selection.clear();
    else return;
    event.preventDefault();
  };
  const run = ({ name, search, filters: saved }: SavedSearch) => {
    const wanted = fromSaved(saved), gone = goneFilters(wanted);
    setSearch(search); setFilters({ ...wanted, ...gone });
    const lost = ['tag' in gone && `the tag ${wanted.tag}`, 'harness' in gone && `the Harness ${wanted.harness}`, 'collection' in gone && 'its collection'].filter(Boolean).join(' and ');
    if (lost) toast({ title: `${name} finds more than it did`, description: `There is no longer ${lost}, so the search goes on without.`, tone: 'warning' });
  };
  // The first column to go where the panel is narrow, unless the list is about it.
  const changedColumn = sort.column === 'changed' || active.days > 0 ? undefined : '@max-[46rem]/library:hidden';
  const current = { search: search.trim(), filters: toSaved(active) };
  const collectionName = (id: string) => groups.find(group => group.id === id)?.name;
  const linked = !!peers.data?.peers.length;
  // The button that was pressed goes away, so the focus moves to the search.
  const clear = (all: boolean) => { setFilters(noFilters); if (all) setSearch(''); searchInput.current?.focus(); };
  const filterTag = (tag: string) => changeFilters({ tag });
  // The most recent change comes first at first.
  const sortBy = (column: LibrarySort['column']) => setSort(previous => ({ column, descending: previous.column === column ? !previous.descending : column === 'changed' }));
  return <div className="flex min-w-0 flex-col gap-4">
    <RepoFindings findings={unlisted} />
    <Panel label="Library contents" className="@container/library"><PanelToolbar>
      <Field className="relative min-w-48 max-w-xs flex-1"><FieldLabel className="sr-only" htmlFor="skill-search">Search names, descriptions, tags and file contents</FieldLabel>
        <Input ref={searchInput} id="skill-search" type="search" className="peer" aria-keyshortcuts="/" value={search} onChange={event => setSearch(event.target.value)} placeholder="Search Library"
          onKeyDown={event => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing && !event.repeat && search.trim() && visible[0] && !ordering) { event.preventDefault(); open(keyFor(visible[0])); }
            if (event.key !== 'ArrowDown') return;
            const row = event.currentTarget.closest('section')?.querySelector<HTMLElement>('tbody tr');
            if (row) { event.preventDefault(); row.focus(); }
          }} />
        {!search && <kbd aria-hidden className="pointer-events-none absolute top-1/2 right-2 w-auto! -translate-y-1/2 rounded border px-1 font-mono text-[10px] text-muted-foreground peer-focus:hidden">/</kbd>}
        {contents.searching && <LoaderCircle aria-hidden className="pointer-events-none absolute top-1/2 right-7 size-3.5 w-3.5! -translate-y-1/2 animate-spin text-muted-foreground" />}
        <span role="status" className="sr-only">{contents.searching ? 'Searching file contents' : search.trim() ? `${plural(visible.length, 'item')} found` : ''}</span></Field>
      <FilterBar filters={active} change={changeFilters} tags={tags} harnesses={harnesses} collections={groups} linked={linked} withDiagnostics={entries.filter(value => findingsOf(value).length > 0).length} clear={() => clear(false)} />
      <div className="ml-auto flex flex-wrap gap-2"><SavedSearches searches={marks.searches} current={current.search || isFiltered(active) ? current : undefined} collection={collectionName} disabled={!view || !!disconnected} run={run} saved={setMarks} /><DeletedItems request={handoff.deleted ? handoff : undefined} revision={revision} disconnected={disconnected} changed={changed} reviewDraft={reviewDraft} />
      <DropdownMenu><DropdownMenuTrigger render={<Button />}>New<ChevronDown data-icon="inline-end" /></DropdownMenuTrigger><DropdownMenuContent align="end"><DropdownMenuGroup><DropdownMenuItem onClick={() => startCreate('skill')}>New Skill</DropdownMenuItem><DropdownMenuItem onClick={() => startCreate('rule')}>New Rule</DropdownMenuItem>
        {!nameTaken(entries, 'skill', 'sk1ll') && <DropdownMenuItem onClick={() => startCreate('sk1ll')}>Add sk1ll skill…</DropdownMenuItem>}
      </DropdownMenuGroup><DropdownMenuSeparator /><DropdownMenuGroup><DropdownMenuItem onClick={addImport}>Add Import…</DropdownMenuItem></DropdownMenuGroup></DropdownMenuContent></DropdownMenu></div>
    </PanelToolbar>
    {contents.error && <LibraryNote retry={contents.retry}>Could not search file contents: {contents.error} Names, descriptions and tags are still searched.</LibraryNote>}
    {contents.results?.truncated && <LibraryNote>The search stopped at its limit, so some file contents may be missing. Search for something more specific.</LibraryNote>}
    {lint.error && !disconnected && <LibraryNote retry={lint.refresh}>Findings are {lint.data ? 'out of date' : 'unavailable'}: {lint.error}</LibraryNote>}
    {library.error && !disconnected && <LibraryNote retry={library.refresh}>Favorites, pins, saved searches and the times of changes are {view ? 'out of date' : 'unavailable'}: {library.error}</LibraryNote>}
    {view?.problem && <LibraryNote>{view.problem}</LibraryNote>}
    {view?.changed_problem && (sort.column === 'changed' || active.days > 0) && <LibraryNote retry={library.refresh}>When the items last changed can't be read: {view.changed_problem}</LibraryNote>}
    {active.collection && (collections.data?.problem ?? collections.error) && <LibraryNote retry={collections.refresh}>Collections can't be read, so no item can be found by one: {collections.data?.problem ?? collections.error}</LibraryNote>}
    {active.placement && active.placement !== 'unassigned' && view?.sync_error && <LibraryNote>The last sync failed, so it is unknown where items are now: {view.sync_error}</LibraryNote>}
    {unplacedUnknown > 0 && <LibraryNote action={{ label: unplacedUnknown === 1 ? 'Show it' : 'Show them', run: () => changeFilters({ placement: 'unknown' }) }}>{plural(unplacedUnknown, 'more item')} {unplacedUnknown === 1 ? 'has' : 'have'} an unknown placement and {unplacedUnknown === 1 ? "isn't" : "aren't"} listed here.</LibraryNote>}
    {undated > 0 && <LibraryNote>{plural(undated, 'more item')} {undated === 1 ? "isn't" : "aren't"} listed here, because it isn't known when {undated === 1 ? 'it' : 'they'} last changed.</LibraryNote>}
    {ordering && entries.length ? <div className="p-3.5"><Loading rows={6} /></div> : visible.length ? <Table aria-label="Skills and Rules" stickyFirstColumn>
      <TableHeader><TableRow>{(['name', 'type', 'changed'] as const).map(column => <TableHead key={column} className={column === 'changed' ? cn(changedColumn, '@min-[50rem]/library:w-32') : column === 'type' ? '@min-[50rem]/library:w-28' : undefined} title={column === 'changed' ? 'From its files in the Draft if it has changes there, else from the last commit that changed it' : undefined}
        aria-sort={sort.column === column ? sort.descending ? 'descending' : 'ascending' : 'none'}>
        {column === 'name' && <Checkbox className="mr-3 inline-flex align-middle" aria-label="Select all items shown" disabled={!shownIds.length} checked={shownIds.length > 0 && shownSelected.length === shownIds.length} indeterminate={shownSelected.length > 0 && shownSelected.length < shownIds.length}
          onCheckedChange={on => selection.set(shownIds, on)} />}
        <Button variant="ghost" size="sm" className="-ml-2.5 text-xs font-medium text-muted-foreground hover:text-foreground" onClick={() => sortBy(column)}>{columnLabels[column]}
          {sort.column === column && (sort.descending ? <ArrowDown data-icon="inline-end" /> : <ArrowUp data-icon="inline-end" />)}</Button>
      </TableHead>)}<TableHead className="w-32" title="Changes that are not committed yet">Draft</TableHead><TableHead className="@min-[50rem]/library:w-48" title="Harnesses on this Machine where this item is on. Its details say where it was placed.">On in</TableHead></TableRow></TableHeader>
      <TableBody>{visible.map(value => {
        const key = keyFor(value), found = matches.get(key), issues = findingsOf(value), when = changedText(value.item ? changes?.get(value.item) : undefined);
        const id = markable(value) ? value.id : undefined, chosen = !!id && selection.selected.has(id);
        return <Fragment key={key}><TableRow tabIndex={0} aria-label={rowLabel(value, issues)} data-state={chosen ? 'selected' : undefined} aria-keyshortcuts="x Shift+ArrowDown Shift+ArrowUp" className={`${found ? 'border-b-0 ' : ''}group/item cursor-pointer focus-visible:outline-2 focus-visible:outline-ring focus-visible:-outline-offset-2`}
          onMouseDown={event => { pressed.current = { x: event.clientX, y: event.clientY }; }} onClick={event => {
            // The first click of a double-click can have moved this row under the pointer.
            if (event.detail > 1) return;
            // Dragging over the text selects it; only a plain click opens the item.
            const selection = window.getSelection();
            const dragged = Math.hypot(event.clientX - pressed.current.x, event.clientY - pressed.current.y) > 3;
            if (dragged && !selection?.isCollapsed && selection?.containsNode(event.currentTarget, true)) return;
            open(key);
          }} onKeyDown={event => rowKey(event, value)}>
          <TableCell className="h-14 min-w-56 max-w-md whitespace-normal [overflow-wrap:anywhere]"><div className="flex items-center gap-3">
            {/* A near miss of the checkbox must not open the item. */}
            <span className="-my-2 -ml-3.5 flex shrink-0 self-stretch py-2 pl-3.5" onMouseDown={event => { shift.current = event.shiftKey; if (event.shiftKey) event.preventDefault(); }} onClick={event => event.stopPropagation()}>
              <Checkbox className="self-center" aria-label={`Select ${value.name}`} title={id ? undefined : value.type === 'unmanaged' ? 'Adopt this skill to tag it or add it to a collection' : undefined} disabled={!id} checked={chosen} onCheckedChange={on => { if (id) select(id, on); }} /></span>
            <div className="min-w-0 flex-1"><div className="flex flex-wrap items-center gap-x-2 gap-y-1"><span className="font-medium" title={value.name}>{value.name}</span>
              <FindingsBadge findings={issues} /><RowTags tags={value.tags} filter={filterTag} /></div>
            {value.description && <p dir="auto" className="mt-0.5 w-0 min-w-full truncate text-xs text-muted-foreground" title={value.description}>{value.description}</p>}</div>
            {id && <MarkButtons id={id} name={value.name} marking={marking} inRow />}</div></TableCell>
          <TableCell className="text-muted-foreground">{typeLabels[value.type]}</TableCell><TableCell className={cn('text-muted-foreground', changedColumn)} title={when.source}>{value.type === 'unmanaged' ? '—' : when.text}</TableCell><TableCell><DraftBadge entry={value} /></TableCell>
          <TableCell><div className="flex w-max max-w-sm flex-wrap gap-1">
            {harnessesOf(value).map(name => <Badge key={name} variant="outline" className="cursor-pointer underline decoration-dotted underline-offset-2 hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring" title={value.type === 'unmanaged' ? `View in ${name}` : 'Open in Assignment matrix'} render={<button type="button" aria-label={`${value.type === 'unmanaged' ? 'View' : 'Assignment for'} ${value.name} in ${name}`}
              onClick={event => { event.stopPropagation(); if (value.type === 'unmanaged') open(key, name); else if (value.item) assignment(value.item, name); }} />}>{name}</Badge>)}
            {value.variants.length > 1 && <DiffersBadge count={value.variants.length} />}
            {value.clashes_with_repo && <Badge variant="warning" title="The Library already has a Skill with this name">Name taken</Badge>}
            {value.variants.some(variant => variant.resumable) && <Badge variant="info">Adoption interrupted</Badge>}
          </div></TableCell>
        </TableRow>
          {found && <MatchRow name={value.name} found={found} search={contents.query} columns={5} open={match => open(key, match.harness, match.path, match.line)} />}</Fragment>;
      })}</TableBody>
    </Table> : contents.searching && entries.length ? <p className="px-3.5 py-10 text-center text-sm text-muted-foreground">No names match. Searching file contents…</p>
      : <Nothing className="rounded-none border-0" title={entries.length ? 'No matching Skills or Rules' : 'Nothing in the Library yet'} action={entries.length ? <Button variant="outline" onClick={() => clear(true)}>{!isFiltered(active) ? 'Clear search' : search ? 'Clear search and filters' : 'Clear all filters'}</Button>
        : !checklist && <div className="flex gap-2"><Button onClick={() => startCreate('skill')}>New Skill</Button><Button variant="outline" onClick={() => startCreate('rule')}>New Rule</Button><Button variant="outline" onClick={addImport}>Add Import</Button></div>}>{!entries.length ? 'Create a Skill or Rule, or import Skills from a git repo.'
        : isFiltered(active) ? 'Change the search or the filters.' : 'No name, description, tag or file matches this search.'}</Nothing>}</Panel>
    <BulkBar selection={selection} shown={shownSelected} showAll={() => { setFilters(noFilters); setSearch(''); }} known={tags} collections={collections} linked={linked} disconnected={disconnected} changed={changed} />
    <Dialog open={!!creating} onOpenChange={open => { if (!open && !createPending) setCreating(undefined); }}><DialogContent busy={createPending}><DialogHeader><DialogTitle>{bundled ? 'Add sk1ll skill' : `New ${kindLabel(creating)}`}</DialogTitle>
      <DialogDescription>Available right away in Harnesses where new {creating === 'rule' ? 'Rules' : 'Skills'} are on.{!!peers.data?.peers.length && ' Linked Machines get it after you commit.'}</DialogDescription></DialogHeader>
      <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); setNameTouched(true); if (creating && !nameError && !describe && !createPending) void creation.run(() => api.createItem({ kind: creating, name, ...(bundled ? { bundled: 'sk1ll' } : { description: description.trim() || undefined }) }), () => setCreated({ key: `${creating}:${name}`, kind: creating })); }}>
      {bundled ? <p className="text-sm">This skill teaches agents to manage skills with the sk1ll CLI. You’ll get an editable Personal Skill in your Draft. It won’t update when you upgrade 0xSk1ll.</p> :
      <FieldGroup><Field data-invalid={nameTouched && !!nameError}><FieldLabel htmlFor="new-name">Name</FieldLabel><Input id="new-name" value={name} readOnly={createPending} onBlur={() => setNameTouched(true)} onChange={event => { setName(event.target.value); setNameTouched(true); }} aria-invalid={nameTouched && !!nameError} aria-describedby="name-error" />{nameTouched && nameError ? <FieldError id="name-error">{nameError}</FieldError> : <p id="name-error" className="text-xs text-muted-foreground">{nameRule}</p>}</Field>
      <Field><FieldLabel htmlFor="new-description">{creating === 'rule' ? 'Description (optional)' : 'Description'}</FieldLabel><Input id="new-description" value={description} required={creating !== 'rule'} readOnly={createPending} aria-describedby={creating === 'rule' ? undefined : 'new-description-hint'} onChange={event => setDescription(event.target.value)} />
        {creating !== 'rule' && <p id="new-description-hint" className="text-xs text-muted-foreground">Say what it does and when to use it. Harnesses use this to decide when to load it.</p>}</Field></FieldGroup>}
      {bundled && nameError && <FieldError>{nameError}</FieldError>}
      <p className="text-sm text-muted-foreground">You can turn it on or off for each Harness under Assignment.</p><ErrorNotice error={creation.error} />
      <DialogFooter><Button type="button" variant="outline" disabled={createPending} onClick={() => setCreating(undefined)}>Cancel</Button><Button type="submit" disabled={!!nameError || describe || createPending}><Pending pending={createPending}>{bundled ? 'Add to Draft' : 'Create'}</Pending></Button></DialogFooter></form></DialogContent>
    </Dialog>
    <Dialog open={!!entry} onOpenChange={open => { if (!open) leave(() => setSelected(undefined)); }}>
      <DialogContent ref={sheet} initialFocus={sheet} busy={edit === 'saving'} className="flex h-[calc(100dvh-2rem)] flex-col gap-0 overflow-hidden p-0 sm:h-[calc(100dvh-4rem)] sm:max-w-[min(72rem,calc(100%-4rem))]">
        {entry && <SkillDetail key={`${visit}:${entry.type === 'rule' ? 'rule' : 'skill'}:${entry.name}`} entry={entry} entries={entries} missing={missing} converting={setConverting} disconnected={disconnected} editors={editors} guard={guard} canLeave={canLeave} close={() => setSelected(undefined)} initialHarness={selected?.harness} initialPath={selected?.path} initialLine={selected?.line} findings={findingsOf(entry)} marking={marking} lastChange={entry.item ? changes?.get(entry.item) : undefined} tags={tags} filterTag={tag => leave(() => { setSelected(undefined); filterTag(tag); })} status={status} peers={peers} revision={revision} changed={changed} reviewDraft={item => leave(() => { setSelected(undefined); reviewDraft(item); })}
          openItem={item => leave(() => open(item))} assignment={(item, harness) => leave(() => assignment(item, harness))} openImports={openImports && (() => leave(openImports))} converted={next => setSelected(value => value && { key: keyFor(next), visit: value.visit, type: next.type, entry: next })} />}
      </DialogContent>
    </Dialog>
  </div>;
}

const keptCopy = 'What you changed since the last commit is kept under Conflicts → Recovered content.';
const noFindings: Finding[] = [], noCollections: CollectionView[] = [];
const noMarks: LibraryMarks = { favorites: [], pins: [], searches: [], problem: null };
const columnLabels: Record<LibrarySort['column'], string> = { name: 'Name', type: 'Type', changed: 'Changed' };
function LibraryNote({ children, retry, action = retry && { label: 'Retry', run: () => void retry() } }: { children: ReactNode; retry?: () => Promise<void>; action?: { label: string; run: () => void } }) {
  return <div role="status" className="flex flex-wrap items-center gap-x-3 border-b px-3.5 py-2 text-xs text-muted-foreground"><span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
    {action && <Button variant="link" className="h-auto p-0 text-xs" onClick={action.run}>{action.label}</Button>}</div>;
}

type BrowserEditor = { footer: HTMLElement | null; setEditing: (editing: boolean) => void; writable: boolean; missing: boolean; disconnected?: string; changed: () => void; guard: (state: FileEditState) => void };
function SkillFilePreview({ query, path, target, revision, editor, links }: { query: () => ContentQuery; path: string; target?: FileTarget; revision: number; editor?: BrowserEditor; links: FileLinks }) {
  const file = useResource(useCallback(() => api.skillFile({ ...query(), path }), [query, path]), revision);
  return <>{!editor?.missing && <ErrorNotice title="Could not read the file" error={file.error} read={file} />}{file.data ? <SkillFile file={file.data} target={target} links={links} editor={editor && { ...editor, query: query(), reload: file.setData }} /> : file.loading && <Loading />}</>;
}

function SkillBrowser({ selectedPath, target, setSelectedPath, query, revision, editor, canLeave }: { selectedPath: string; /** In the file at `selectedPath`. */ target?: FileTarget; setSelectedPath: (path: string) => void; query: () => ContentQuery; revision: number; editor?: BrowserEditor; canLeave: () => boolean }) {
  const [editing, setEditing] = useState(false), report = editor?.setEditing;
  const edits = useCallback((value: boolean) => { setEditing(value); report?.(value); }, [report]);
  const tree = useResource(useCallback(() => api.skillTree(query()), [query]), revision, undefined, !editing);
  const path = tree.data?.some(file => file.path === selectedPath && file.kind !== 'directory') ? selectedPath
    : tree.data?.find(file => file.path === 'SKILL.md')?.path ?? tree.data?.find(file => file.kind !== 'directory')?.path;
  const select = (next: string) => { if (next !== path && canLeave()) setSelectedPath(next); };
  const multiple = (tree.data?.filter(file => file.kind !== 'directory').length ?? 0) > 1;
  if (tree.loading && !tree.data) return <Loading rows={2} />;
  if (!tree.data?.length) return <><ErrorNotice title="Could not list the files" error={tree.error} read={tree} />{!tree.error && <p className="text-sm text-muted-foreground">No files.</p>}</>;
  return <>
      <ErrorNotice title="Could not list the files" error={tree.error} read={tree} />
      <div className={multiple ? 'grid min-w-0 flex-1 grid-rows-[auto_1fr] gap-4 md:grid-cols-[13rem_minmax(0,1fr)] md:grid-rows-[1fr]' : 'flex min-w-0 flex-1 flex-col'}>
        {multiple && <nav aria-label="Files" className="flex max-h-64 min-w-0 flex-col gap-1 overflow-auto md:sticky md:top-0 md:max-h-[calc(100dvh-16rem)] md:self-start">
          {tree.data.map(value => value.kind === 'directory'
            ? <span key={value.path} title={value.path} className="flex h-8 items-center gap-1.5 text-sm text-muted-foreground" style={{ paddingLeft: 8 + (value.path.split('/').length - 1) * 12 }}><Folder className="size-4 shrink-0" /><span className="truncate">{value.path.split('/').pop()}</span></span>
            : <Button key={value.path} variant={path === value.path ? 'secondary' : 'ghost'} size="default" className="justify-start" aria-current={path === value.path ? 'page' : undefined}
              style={{ paddingLeft: 8 + (value.path.split('/').length - 1) * 12 }} title={value.path} onClick={() => select(value.path)}><File data-icon="inline-start" /><span className="truncate">{value.path.split('/').pop()}</span></Button>)}
        </nav>}
        <div className="flex min-w-0 flex-1 flex-col">{path && <SkillFilePreview key={path} links={{ has: target => tree.data!.some(file => file.path === target && file.kind !== 'directory'), open: select }} editor={editor && { ...editor, setEditing: edits }} query={query} path={path} target={path === selectedPath ? target : undefined} revision={revision} />}</div>
      </div>
  </>;
}

function DiffersBadge({ count }: { count: number }) {
  const hint = `Your Harnesses hold ${count} different versions of this skill. Open it and choose Compare variants to see what differs.`;
  return <Tooltip><TooltipTrigger render={<Badge variant="warning" tabIndex={0} className="cursor-help" aria-description={hint} />}>Differs</TooltipTrigger>
    <TooltipContent>{hint}</TooltipContent></Tooltip>;
}

const itemViews = { files: 'Files', history: 'History', relations: 'Relations' };
const variantLabel = (variant: ContentVariant) => variant.locations.map(location => location.harness).join(', ');

async function loadVariant(item: string, hash: string, harness: string) {
  const query = { item, hash, harness };
  const files = (await api.skillTree(query)).filter(file => file.kind !== 'directory');
  return new Map(await Promise.all(files.map(async file => {
    if (file.kind === 'symlink') return [file.path, `symlink (${file.size} bytes)`] as const;
    const content = await api.skillFile({ ...query, path: file.path });
    return [file.path, content.binary ? `binary file (${content.size} bytes)` : content.too_large ? `file too large to compare (${content.size} bytes)` : content.text ?? ''] as const;
  })));
}

function VariantCompare({ item, base, variants, revision }: { item: string; base: { hash: string; harness: string }; variants: ContentVariant[]; revision: number }) {
  const others = variants.filter(variant => variant.hash !== base.hash);
  const [otherHash, setOtherHash] = useState(others[0]?.hash ?? '');
  const other = others.find(variant => variant.hash === otherHash) ?? others[0];
  const otherHarness = other?.locations[0]?.harness;
  const diff = useResource(useCallback(async () => {
    if (!other || !otherHarness) return '';
    const [left, right] = await Promise.all([loadVariant(item, base.hash, base.harness), loadVariant(item, other.hash, otherHarness)]);
    const paths = [...new Set([...left.keys(), ...right.keys()])].sort();
    return paths.map(path => unifiedDiff(path, left.get(path) ?? null, right.get(path) ?? null)).filter(Boolean).join('\n');
  }, [item, base.hash, base.harness, other, otherHarness]), revision);
  const baseLabel = variantLabel(variants.find(variant => variant.hash === base.hash)!);
  return <div className="flex min-w-0 flex-col gap-3">
    <Field><FieldLabel htmlFor="compare-variant">Compare {baseLabel} with</FieldLabel>
      <NativeSelect className="w-full max-w-full" id="compare-variant" value={other?.hash ?? ''} onChange={event => setOtherHash(event.target.value)}>
        {others.map(variant => <NativeSelectOption key={variant.hash} value={variant.hash}>{variantLabel(variant)}: {variant.locations[0]?.path}</NativeSelectOption>)}
      </NativeSelect></Field>
    <p className="text-xs text-muted-foreground"><span className="text-destructive-foreground">−</span> lines are only in {baseLabel}; <span className="text-success-foreground">+</span> lines are only in {other ? variantLabel(other) : 'the other variant'}.</p>
    <ErrorNotice title="Could not compare them" error={diff.error} read={diff} />
    {diff.loading && diff.data === undefined ? <Loading rows={2} /> : diff.data !== undefined && <DiffView diff={diff.data} label="Variant diff" empty="No textual differences." />}
  </div>;
}

function SkillDetail({ findings, marking, lastChange, tags, filterTag, initialPath = '', initialLine, entry, entries, missing, converting, disconnected, editors, close, initialHarness, revision, changed, reviewDraft, converted, status, peers, assignment, openImports, openItem, guard, canLeave }: {
  findings: Finding[]; marking: Marking; /** When it last changed, if that is known by now. */ lastChange?: ItemChanged; tags: string[]; filterTag: (tag: string) => void; openItem: (item: string) => void; initialPath?: string; initialLine?: number | null;
  missing: boolean; converting: (pending: boolean) => void; disconnected?: string; editors: Resource<EditorsView>;
  guard: BrowserEditor['guard']; canLeave: () => boolean; openImports?: () => void; entries: ContentEntry[]; close: () => void; assignment: (item: string, harness?: string) => void; status: StatusView; peers: Resource<PeersView>; entry: ContentEntry; initialHarness?: string; revision: number; changed: () => void; reviewDraft: (item?: string) => void; converted: (entry: ContentEntry) => void;
}) {
  const [location, setLocation] = useState(() => {
    const variant = entry.variants.find(value => value.locations.some(loc => loc.harness === initialHarness));
    return variant ? `${variant.hash}:${initialHarness}` : '';
  });
  const choices = entry.variants.flatMap(variant => variant.locations.map(loc => ({ ...loc, hash: variant.hash, description: variant.description, resumable: !!variant.resumable })));
  // An interrupted Adopt can only be resumed with the variant its personal copy matches.
  const choice = choices.find(value => `${value.hash}:${value.harness}` === location) ?? choices.find(value => value.resumable) ?? choices[0];
  const hash = choice?.hash, harness = choice?.harness;
  const item = keyFor(entry);
  const query = useCallback(() => ({ item, ...(hash ? { hash, harness } : {}) }), [item, hash, harness]);
  // The Library keeps the last list, so the header doesn't move while this one loads.
  const refreshEditors = editors.refresh;
  useEffect(() => { void refreshEditors(); }, [refreshEditors, revision]);
  const mutation = useMutation(undefined, `Could not ${entry.type === 'import' ? 'fork' : entry.type === 'unmanaged' ? 'adopt' : 'open'} ${entry.name}`);
  const [fileSaved, setFileSaved] = useState(false);
  // The editor gets the room of what only describes the item.
  const [editing, setEditing] = useState(false), [footer, setFooter] = useState<HTMLDivElement | null>(null);
  const [comparing, setComparing] = useState(false);
  // What shows in place of the item's files.
  const [view, setView] = useState<keyof typeof itemViews>('files');
  const [selectedPath, setPath] = useState(initialPath);
  const [target, setTarget] = useState<FileTarget | undefined>(initialLine ? { line: initialLine } : undefined);
  const setSelectedPath = (path: string, line?: number | null) => { setPath(path); setTarget(line ? { line } : undefined); };
  const files = useRef<HTMLDivElement>(null);
  const openFile = (path: string, line: number | null) => {
    // Staying in the open file keeps its edits.
    if (path !== (selectedPath || (entry.type === 'rule' ? `${entry.name}.md` : 'SKILL.md')) && !canLeave()) return;
    setComparing(false); setView('files'); setSelectedPath(path, line);
    requestAnimationFrame(() => {
      // The editor has put its cursor on the line.
      if (!files.current?.contains(document.activeElement)) files.current?.focus({ preventScroll: true });
      if (!line) files.current?.scrollIntoView?.({ block: 'start' });
    });
  };
  const [renaming, setRenaming] = useState(false), [renameTo, setRenameTo] = useState(entry.name), [renameTouched, setRenameTouched] = useState(false);
  const rename = useMutation(undefined, `Could not rename ${entry.name}`);
  const kind = entry.type === 'rule' ? 'rule' : 'skill';
  const working = mutation.pending || rename.pending;
  useEffect(() => { converting(working); return () => converting(false); }, [converting, working]);
  const renameError = rename.pending ? '' : !renameTo ? 'Enter a name' : !validName(renameTo) ? nameRule : renameTo === entry.name ? 'Choose a different name.' : nameTaken(entries, kind, renameTo) ? 'This name is already taken.' : '';
  // Deleting a renamed item can still be undone: its committed version is under the old name.
  const renamedFrom = entry.draft === 'added' && !entry.in_baseline && entry.id ? entries.find(value => value.id === entry.id && value.draft === 'deleted')?.name : undefined;
  const restorable = entry.draft !== 'added' || entry.in_baseline || !!renamedFrom;
  const [confirmation, setConfirmation] = useState<{ editorId: string }>();
  const actionTrigger = useRef<HTMLButtonElement>(null);
  const reviewButton = useRef<HTMLButtonElement>(null);
  const editorTrigger = useRef<HTMLButtonElement>(null);
  const preferred = editors.data?.editors.find(editor => editor.id === editors.data?.preferred_editor);
  const needsConversion = entry.type === 'import' || entry.type === 'unmanaged';
  const resuming = !!choice?.resumable;
  const clash = entry.clashes_with_repo || (!resuming && entry.variants.some(variant => variant.resumable));
  const canAdopt = !clash && !!choice;
  const adoptLabel = resuming ? 'Resume adoption' : 'Adopt';
  const execute = (editorId?: string) => void mutation.run(async () => {
    let destination = entry.item;
    if (entry.type === 'import') { await api.fork(entry.name); destination = `skill:${entry.name}`; }
    if (entry.type === 'unmanaged') {
      if (!choice || clash) throw new Error('Choose a version whose name is free before you adopt it.');
      await api.adoptUnmanaged({ name: entry.name, harness: choice.harness, kind: 'skill' }); destination = `skill:${entry.name}`;
    }
    if (needsConversion) {
      // Keep the new Personal Skill selectable even before the next SSE event.
      converted({ ...entry, item: destination, type: 'personal', variants: [], clashes_with_repo: false, draft: entry.type === 'unmanaged' ? 'added' : entry.draft ?? 'modified' });
      changed();
    }
    setConfirmation(undefined);
    const adopted = () => { if (entry.type === 'unmanaged') toast({ title: `${entry.name} adopted into Draft`, description: `${entry.variants.length > 1 ? `This is the version from ${choice?.harness}. The others stay unmanaged. ` : ''}The original in the Harness is replaced, and a copy is kept under Conflicts → Recovered content.` }); };
    if (!editorId || !destination) { adopted(); return; }
    try {
      await api.setPreferredEditor(editorId);
      await api.openInEditor(editorId, destination);
      adopted();
    } catch (error) {
      if (!needsConversion) throw error;
      // The item did become Personal; only the editor failed.
      const editor = editors.data?.editors.find(value => value.id === editorId)?.name ?? 'the editor';
      toast({ title: `${entry.name} ${entry.type === 'import' ? 'forked' : 'adopted'} into Draft, but ${editor} didn't open`, description: errorMessage(error), tone: 'destructive' });
    }
    await editors.refresh();
  });
  const disabledReason = entry.clashes_with_repo ? 'The Library already has a Skill with this name'
    : clash ? 'This version differs from the one an interrupted adoption copied' : !editors.data ? '' : !preferred ? 'No editors found' : '';
  // Adopt disables the button it was started from: focus goes on to Review in Draft, or back to the button if it failed.
  const adopting = useRef(false);
  useEffect(() => {
    if (mutation.pending) { adopting.current = entry.type === 'unmanaged'; return; }
    if (!adopting.current) return;
    adopting.current = false;
    (entry.type === 'unmanaged' ? actionTrigger.current : reviewButton.current)?.focus();
  // Only the end of the action moves focus.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mutation.pending]);
  // Fork cuts an Import off from its source, so it asks first. Adopt keeps the original in Recovery and goes ahead.
  const edit = (editorId: string) => { if (entry.type === 'import') { mutation.reset(); setConfirmation({ editorId }); } else execute(editorId); };
  const submitRename = () => void rename.run(async (): Promise<{ item: string; problem?: string }> => {
    try { return await api.renameItem({ kind, name: entry.name, to: renameTo }); } catch (e) {
      // The rename can go through and only what follows it fail. The old name is gone then, and this dialog with it.
      const item = `${kind}:${renameTo}`, items = await api.items().catch(() => []);
      const has = (name: string) => items.some(value => value.item === name && value.draft !== 'deleted');
      if (has(item) && !has(entry.item ?? keyFor(entry))) return { item, problem: errorMessage(e) };
      throw e;
    }
  }, result => {
    toast({ title: `Renamed to ${renameTo}`, ...result.problem && { description: result.problem, tone: 'warning' as const } });
    setRenaming(false);
    converted({ ...entry, name: renameTo, item: result.item, draft: 'added', in_baseline: false });
    changed();
  });
  return <>
    <div className="flex shrink-0 flex-wrap items-start justify-between gap-x-6 gap-y-3 border-b border-border px-5 py-4 pr-12">
      <DialogHeader className="min-w-0 flex-1 basis-80 gap-1.5"><DialogTitle className="text-lg [overflow-wrap:anywhere]">{entry.name}</DialogTitle>
        <DialogDescription dir="auto" className={editing ? 'sr-only' : undefined}>{choice?.description ?? entry.description ?? `${typeLabels[entry.type]} ${entry.type === 'rule' ? '' : 'Skill'}`}</DialogDescription>
        <div className="mt-1 flex flex-wrap items-center gap-2 text-xs"><span className="text-muted-foreground">{typeLabels[entry.type]}</span>{entry.draft && <ChangeBadge change={entry.draft} />}
          {entry.variants.length > 1 && <DiffersBadge count={entry.variants.length} />}{entry.clashes_with_repo && <Badge variant="warning" title="The Library already has a Skill with this name">Name taken</Badge>}
          {entry.type !== 'unmanaged' && <><span className="text-muted-foreground" title="Harnesses on this Machine where this item is on">On in: {entry.enabled_harnesses.join(', ') || 'None'}</span><Button variant="link" size="default" className="h-auto p-0 text-xs" onClick={() => assignment(item, entry.enabled_harnesses[0])}>Open Assignment</Button>{entry.type === 'import' && openImports && <Button variant="link" size="default" className="h-auto p-0 text-xs" onClick={openImports}>Manage in Imports</Button>}</>}</div>
        {markable(entry) && !missing && !editing && <div role="group" aria-label="Marks on this Machine" className="-ml-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"><MarkButtons id={entry.id} name={entry.name} marking={marking} />
          <span className="text-muted-foreground" title={changedText(lastChange).source}>{lastChange?.at != null ? <>Changed <When seconds={lastChange.at} />, {lastChange.source === 'draft' ? 'in the Draft' : 'committed'}</> : 'Last change unknown'}</span></div>}
        {entry.item && entry.type !== 'unmanaged' && !editing && <TagEditor entry={entry} item={entry.item} known={tags} editable={!missing && entry.draft !== 'deleted'} linked={!!peers.data?.peers.length} disconnected={disconnected} changed={changed} filter={filterTag} />}
      </DialogHeader>
      {!missing && <div className="flex flex-col items-end gap-1.5"><div className="flex flex-wrap justify-end gap-2">
        {(entry.type === 'personal' || entry.type === 'rule') && entry.draft !== 'deleted' && <>
          <Button variant="outline" onClick={() => { setRenameTo(entry.name); setRenameTouched(false); rename.reset(); setRenaming(true); }}>Rename…</Button>
          <ConfirmImpact change={{ do: 'delete_item', item }} label="Delete…" confirmLabel="Delete" failure={`Could not delete ${entry.name}`} size="default" title={`Delete ${kindLabel(kind)} ${entry.name}?`} description={renamedFrom ? `This removes it from this Machine's Harnesses now. ${keptCopy} To get the last committed version back, discard the changes to ${renamedFrom} in Draft.`
            : !restorable ? `This removes it from this Machine's Harnesses now. It was never committed, so its files are kept under Conflicts → Recovered content.` : entry.draft ? `This removes it from this Machine's Harnesses now. ${keptCopy} To get the last committed version back, discard the deletion in Draft.`
            : `This removes it from this Machine's Harnesses now.${peers.data?.peers.length ? ' Linked Machines keep it until you commit.' : ''} Until you commit, you can get it back by discarding the deletion in Draft.`} action={async () => { if (!canLeave()) throw new Error('Save or cancel your edits before deleting this item.'); await api.deleteItem({ kind, name: entry.name }); }} onDone={() => {
            toast({ title: `${entry.name} deleted`, ...!restorable && { description: 'Its files are kept under Conflicts → Recovered content.' }, ...restorable && { description: `Commit to keep the deletion, or discard ${renamedFrom ? `the changes to ${renamedFrom}` : 'it'} in Draft to get the last committed version back.`, action: { label: 'Review in Draft', run: () => reviewDraft(renamedFrom ? `${kind}:${renamedFrom}` : item) } } });
            close(); changed();
          }} />
        </>}
        {(entry.draft || fileSaved) && <Button ref={reviewButton} variant="outline" size="default" onClick={() => reviewDraft(item)}>Review in Draft</Button>}
        {entry.draft !== 'deleted' && <>
          <div className="flex" role="group" aria-label={`Edit ${kindLabel(kind)}`}>
            <Button variant="outline" size="default" className="rounded-r-none" disabled={(entry.type !== 'unmanaged' && !preferred) || mutation.pending || (entry.type === 'unmanaged' && !canAdopt)}
              onClick={event => { actionTrigger.current = event.currentTarget; if (entry.type === 'unmanaged') execute(); else if (preferred) edit(preferred.id); }}><Pending pending={mutation.pending}>
                {!mutation.pending && entry.type !== 'import' && entry.type !== 'unmanaged' && preferred && <EditorIcon editor={preferred} />}
                {entry.type === 'import' ? 'Fork to edit' : entry.type === 'unmanaged' ? resuming ? 'Resume adoption' : 'Adopt into Draft' : `Open in ${preferred?.name ?? 'editor'}`}
              </Pending></Button>
            <DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" size="icon" className="-ml-px rounded-l-none" ref={editorTrigger} aria-label="Choose editor" disabled={!editors.data?.editors.length || mutation.pending || (entry.type === 'unmanaged' && !canAdopt)} />}><ChevronDown /></DropdownMenuTrigger>
              <DropdownMenuContent align="end"><DropdownMenuGroup><DropdownMenuLabel className="font-normal">Your choice becomes the preferred editor.</DropdownMenuLabel></DropdownMenuGroup>{(['gui', 'terminal', 'system'] as const).map(kind => {
                const choices = editors.data?.editors.filter(editor => editor.kind === kind) ?? [];
                return choices.length > 0 && <DropdownMenuGroup key={kind}><DropdownMenuLabel>{kind === 'gui' ? 'GUI' : kind === 'terminal' ? 'Terminal' : 'System'}</DropdownMenuLabel>
                  {choices.map(editor => <DropdownMenuItem key={editor.id} onClick={() => { actionTrigger.current = editorTrigger.current; edit(editor.id); }}><EditorIcon editor={editor} />{entry.type === 'unmanaged' ? `${adoptLabel} and open in ${editor.name}` : editor.name}</DropdownMenuItem>)}
                </DropdownMenuGroup>;
              })}<DropdownMenuSeparator /><DropdownMenuGroup><DropdownMenuItem onClick={() => void editors.refresh()}>Refresh editors</DropdownMenuItem></DropdownMenuGroup></DropdownMenuContent>
            </DropdownMenu>
          </div>
        </>}
      </div>
      {disabledReason && entry.draft !== 'deleted' && <p className="text-xs text-muted-foreground">{disabledReason}</p>}</div>}
    </div>
    {/* Outside the scrolled content, so a failure shows wherever the text is scrolled to. */}
    {mutation.error && !confirmation && <div className="shrink-0 px-5 pt-4"><ErrorNotice error={mutation.error} /></div>}
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
      <ItemFindings entry={entry} findings={findings} open={openFile} editing={editing} />
      {entry.item && entry.type !== 'unmanaged' && !editing && <Usage entry={entry} item={entry.item} missing={missing} status={status} peers={peers} revision={revision} />}
      <ErrorNotice error={editors.error} />
      {entry.draft === 'deleted' && <Notice title="Deleted, not committed yet">These are the files as last committed. You can read them, but not edit them.</Notice>}
      {entry.clashes_with_repo && <Notice title="Name taken">The Library already has a Skill with this name, so this one can't be adopted. Rename its folder in the Harness to adopt it.</Notice>}
      {entry.type === 'unmanaged' && resuming && <Notice title="Adoption interrupted">An earlier adoption copied this version into the Draft but did not finish. Resume adoption turns it on in the Harnesses where it was found and replaces their copies.</Notice>}
      {entry.type === 'unmanaged' && clash && !entry.clashes_with_repo && <Notice title="Another version is being adopted">An interrupted adoption copied a different version. Choose that version to resume; this one stays unmanaged.</Notice>}
      {entry.type === 'unmanaged' && choices.length > 1 && <Field><FieldLabel htmlFor="skill-variant">Harness location{entry.variants.length > 1 ? ' and version' : ''}</FieldLabel>
        <NativeSelect className="w-full max-w-full" id="skill-variant" value={choice ? `${choice.hash}:${choice.harness}` : ''} onChange={event => setLocation(event.target.value)}>
          {choices.map(value => <NativeSelectOption key={`${value.hash}:${value.harness}`} value={`${value.hash}:${value.harness}`}>{value.harness}: {value.path}</NativeSelectOption>)}
        </NativeSelect></Field>}
      {entry.variants.length > 1 && <div className="flex flex-wrap items-center gap-1" role="group" aria-label="View">
        <Button size="default" variant={comparing ? 'ghost' : 'secondary'} aria-pressed={!comparing} onClick={() => setComparing(false)}>Files</Button>
        <Button size="default" variant={comparing ? 'secondary' : 'ghost'} aria-pressed={comparing} onClick={() => setComparing(true)}>Compare variants</Button>
      </div>}
      {entry.item && entry.type !== 'unmanaged' && <div className="flex flex-wrap items-center gap-1" role="group" aria-label="View">
        {(Object.keys(itemViews) as (keyof typeof itemViews)[]).map(value => (value !== 'relations' || entry.draft !== 'deleted') && <Button key={value} size="default" variant={view === value ? 'secondary' : 'ghost'} aria-pressed={view === value}
          onClick={() => { if (value === 'files' || view !== 'files' || canLeave()) setView(value); }}>{itemViews[value]}</Button>)}
      </div>}
      {view === 'relations' && entry.item && entry.draft !== 'deleted' ? <Relations entry={entry} item={entry.item} entries={entries} revision={revision} editable={!missing} disconnected={disconnected} changed={changed} open={openItem} openFile={openFile} />
        : view === 'history' && entry.item ? <HistoryView key={entry.id ?? entry.item} item={entry.id ?? entry.item} revision={revision} disconnected={disconnected} changed={changed} reviewDraft={reviewDraft} />
        : comparing && hash && harness ? <VariantCompare item={item} base={{ hash, harness }} variants={entry.variants} revision={revision} />
        : <div ref={files} tabIndex={-1} role="group" aria-label="Item files" className="flex min-w-0 flex-1 flex-col gap-4 outline-none"><SkillBrowser selectedPath={selectedPath} target={target} setSelectedPath={setSelectedPath} canLeave={canLeave} editor={(entry.type === 'personal' || entry.type === 'rule') ? { writable: entry.draft !== 'deleted', missing: missing || entry.draft === 'deleted', disconnected, changed: () => { setFileSaved(true); /* Its line can be another one now. */ setTarget(undefined); changed(); }, guard, setEditing, footer } : undefined} key={`${item}:${hash}:${harness}`} query={query} revision={revision} /></div>}
    </div>
    {/* Outside the scrolled content, so it never covers the text. */}
    <div ref={setFooter} className="shrink-0 border-t bg-popover px-5 py-3 empty:hidden" />
    <Dialog open={renaming} onOpenChange={open => { if (!rename.pending) setRenaming(open); }}><DialogContent busy={rename.pending}><DialogHeader><DialogTitle>Rename {entry.name}</DialogTitle><DialogDescription>The new name takes effect in this Machine's Harnesses now.{!!peers.data?.peers.length && ' Linked Machines get it after you commit.'} It stays on or off where it is now.</DialogDescription></DialogHeader>
      <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); if (!renameError && !rename.pending && canLeave()) submitRename(); }}>
        <FieldGroup><Field data-invalid={renameTouched && !!renameError}><FieldLabel htmlFor="rename-name">Name</FieldLabel><Input id="rename-name" value={renameTo} readOnly={rename.pending} onChange={event => { setRenameTo(event.target.value); setRenameTouched(true); }} aria-invalid={renameTouched && !!renameError} aria-describedby="rename-error" />{renameTouched && renameError && <FieldError id="rename-error">{renameError}</FieldError>}</Field></FieldGroup>
        <ErrorNotice error={rename.error} />
        <DialogFooter><Button type="button" variant="outline" disabled={rename.pending} onClick={() => setRenaming(false)}>Cancel</Button>
          <Button type="submit" disabled={!!renameError || rename.pending}><Pending pending={rename.pending}>Rename</Pending></Button></DialogFooter>
      </form></DialogContent></Dialog>
    <Dialog open={!!confirmation} onOpenChange={open => { if (!open && !mutation.pending) { mutation.reset(); setConfirmation(undefined); } }}>
      <DialogContent finalFocus={() => needsConversion ? actionTrigger.current : reviewButton.current} busy={mutation.pending}><DialogHeader><DialogTitle>Fork {entry.name}?</DialogTitle>
        <DialogDescription>This makes it a Personal Skill you can edit, and opens it in your editor. It no longer gets updates from its source.</DialogDescription>
      </DialogHeader><ErrorNotice error={mutation.error} /><DialogFooter>
        <Button variant="outline" disabled={mutation.pending} onClick={() => { mutation.reset(); setConfirmation(undefined); }}>Cancel</Button>
        <Button disabled={mutation.pending} onClick={() => execute(confirmation?.editorId)}><Pending pending={mutation.pending}>Fork and open</Pending></Button>
      </DialogFooter></DialogContent>
    </Dialog>
  </>;
}
