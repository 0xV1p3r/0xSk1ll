import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react';
import { ArrowDown, ArrowUp, ChevronDown, Code, File, Folder, SquareTerminal } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Input } from '@/components/ui/input';
import { Field, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { toast } from './toast';
import { api, errorMessage } from './api';
import { useMutation, useResource, type Resource } from './hooks';
import { ChangeBadge, Confirm, DiffView, ErrorNotice, Loading, Nothing, Notice, Panel, PanelToolbar, Pending } from './shared';
import { searchScore, shortSha, splitItem, terms } from './model';
import { SkillFile, canLeaveFile, type FileEditState, type FileLinks } from './SkillFile';
import { unifiedDiff } from './textDiff';
import type { ContentEntry, ContentQuery, ContentType, ContentVariant, Editor, EditorsView, FleetView, MachineReport, StatusView } from './types';

const typeLabels: Record<ContentType, string> = { personal: 'Personal', import: 'Import', rule: 'Rule', unmanaged: 'Unmanaged' };
const loadEditors = () => api.editors(true);
const keyFor = (entry: ContentEntry) => entry.item ?? `unmanaged:${entry.name}`;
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
const rowLabel = (entry: ContentEntry) => [`View ${typeLabels[entry.type]} ${entry.name}`, entry.draft && draftLabels[entry.draft],
  entry.variants.length > 1 && 'Differs', entry.clashes_with_repo && 'Clashes with repo'].filter(Boolean).join(', ');
function DraftBadge({ entry }: { entry: ContentEntry }) {
  return entry.draft ? <ChangeBadge change={entry.draft} /> : <span className="text-muted-foreground">—</span>;
}

// A request from another screen; every new object is applied, even when the Library is already open.
// `open` is an item key (`entry.item ?? 'unmanaged:' + name`) whose dialog to open.
export type SkillsHandoff = { search?: string; filter?: ContentType; create?: 'skill' | 'rule'; open?: string };
export type LibrarySort = { column: 'name' | 'type'; descending: boolean };
// What the Library returns to after another screen; the App holds it. `filter` is 'all' or a ContentType.
export type LibrarySession = { search: string; filter: string; sort: LibrarySort; scroll: number };
const noHandoff: SkillsHandoff = {};
// How long to wait for a write to show up in a fresh list of the Library.
const settleMs = 10000;
// The open item. `entry` is what to show until the list has it (`arrived`): a read that began before the write can
// come in after it. `type` is the type to wait for, since a fork keeps its key. A new `visit` starts the dialog afresh.
type Selection = { key: string; visit: number; harness?: string; type?: ContentType; entry?: ContentEntry; arrived?: boolean };
export function Skills({ fileEditState, entries, revision, changed, reviewDraft, assignment, addImport, status, fleet, handoff = noHandoff, session, checklist = false, disconnected }: {
  fileEditState?: RefObject<FileEditState>; handoff?: SkillsHandoff; session?: RefObject<LibrarySession>; status: StatusView; fleet: Resource<FleetView>; entries: ContentEntry[]; revision: number; changed: () => void; reviewDraft: (item?: string) => void; assignment: (item: string, harness: string) => void; addImport: () => void;
  /** The getting-started checklist shows, with its own buttons for an empty Library. */
  checklist?: boolean;
  /** Why nothing can be saved right now. */
  disconnected?: string;
}) {
  const localSession = useRef<LibrarySession>({ search: '', filter: 'all', sort: { column: 'name', descending: false }, scroll: 0 });
  const memory = session ?? localSession;
  const [filter, setFilter] = useState<string>(memory.current.filter);
  const [search, setSearch] = useState(memory.current.search);
  const [sort, setSort] = useState<LibrarySort>(memory.current.sort);
  useEffect(() => { memory.current = { ...memory.current, search, filter, sort }; }, [memory, search, filter, sort]);
  const returnTo = useRef(handoff.search === undefined && handoff.filter === undefined ? memory.current.scroll : 0);
  useLayoutEffect(() => {
    const save = () => { memory.current = { ...memory.current, scroll: window.scrollY }; };
    // After the App has moved the focus to the heading, which scrolls to the top.
    const frame = returnTo.current > 0 ? requestAnimationFrame(() => window.scrollTo(0, returnTo.current)) : 0;
    window.addEventListener('scroll', save, { passive: true });
    return () => { cancelAnimationFrame(frame); window.removeEventListener('scroll', save); };
  }, [memory]);
  const editors = useResource(loadEditors, 0);

  const [creating, setCreating] = useState<'skill' | 'rule'>();
  const [created, setCreated] = useState<{ key: string; kind: 'skill' | 'rule' }>();
  const [name, setName] = useState(''), [description, setDescription] = useState('');
  const creation = useMutation(changed, `Could not create the ${kindLabel(creating)}`);
  const resetCreation = creation.reset;
  const createPending = creation.pending || !!created;
  const [nameTouched, setNameTouched] = useState(false);
  // The list can already hold the new item while its creation is still pending.
  const nameError = createPending ? '' : !name ? 'Enter a name' : !validName(name) ? nameRule : creating && nameTaken(entries, creating, name) ? 'This name is already taken.' : '';
  const startCreate = useCallback((kind: 'skill' | 'rule') => { setName(''); setNameTouched(false); setDescription(''); resetCreation(); setCreating(kind); }, [resetCreation]);

  const [selected, setSelected] = useState<Selection>();
  const visits = useRef(0);
  const open = useCallback((key: string, harness?: string) => setSelected({ key, harness, visit: ++visits.current }), []);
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
    const replaces = !!handoff.open || !!handoff.create;
    if (replaces && !canLeaveFile(editState.current)) return;
    if (handoff.search !== undefined || handoff.filter !== undefined) { setSearch(handoff.search ?? ''); setFilter(handoff.filter ?? 'all'); }
    if (replaces) {
      guard('clean');
      if (handoff.open) open(handoff.open); else setSelected(undefined);
    }
    if (handoff.create) startCreate(handoff.create);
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
      setCreated(undefined); setCreating(undefined); setSearch(''); setFilter('all');
      open(created.key);
      toast({ title: `${kindLabel(created.kind)} created` });
    };
    if (createdArrived) { finish(); return; }
    const timer = setTimeout(finish, settleMs);
    return () => clearTimeout(timer);
  }, [created, createdArrived, open]);

  const visible = entries.filter(value => (filter === 'all' || value.type === filter) && searchScore(search, value.name, value.description) > 0)
    .sort((a, b) => ((sort.column === 'type' ? typeLabels[a.type].localeCompare(typeLabels[b.type]) : 0) || a.name.localeCompare(b.name)) * (sort.descending ? -1 : 1));
  const sortBy = (column: 'name' | 'type') => setSort(previous => ({ column, descending: previous.column === column && !previous.descending }));
  return <div className="flex min-w-0 flex-col gap-4">
    <Panel label="Library contents"><PanelToolbar>
      <Field className="relative min-w-48 max-w-xs flex-1"><FieldLabel className="sr-only" htmlFor="skill-search">Search by name or description</FieldLabel>
        <Input id="skill-search" type="search" className="peer" aria-keyshortcuts="/" value={search} onChange={event => setSearch(event.target.value)} placeholder={terms.search}
          onKeyDown={event => {
            if (event.key !== 'ArrowDown') return;
            const row = event.currentTarget.closest('section')?.querySelector<HTMLElement>('tbody tr');
            if (row) { event.preventDefault(); row.focus(); }
          }} />
        {!search && <kbd aria-hidden className="pointer-events-none absolute top-1/2 right-2 w-auto! -translate-y-1/2 rounded border px-1 font-mono text-[10px] text-muted-foreground peer-focus:hidden">/</kbd>}</Field>
      <Field className="w-36"><FieldLabel className="sr-only" htmlFor="skill-type">Type</FieldLabel><NativeSelect id="skill-type" value={filter} onChange={event => setFilter(event.target.value)}>
        <NativeSelectOption value="all">All Types</NativeSelectOption>
        {Object.entries(typeLabels).map(([type, label]) => <NativeSelectOption key={type} value={type}>{label}</NativeSelectOption>)}
      </NativeSelect></Field>
      <DropdownMenu><DropdownMenuTrigger render={<Button className="ml-auto" />}>New<ChevronDown data-icon="inline-end" /></DropdownMenuTrigger><DropdownMenuContent align="end"><DropdownMenuGroup><DropdownMenuItem onClick={() => startCreate('skill')}>New Skill</DropdownMenuItem><DropdownMenuItem onClick={() => startCreate('rule')}>New Rule</DropdownMenuItem></DropdownMenuGroup><DropdownMenuSeparator /><DropdownMenuGroup><DropdownMenuItem onClick={addImport}>Add Import…</DropdownMenuItem></DropdownMenuGroup></DropdownMenuContent></DropdownMenu>
    </PanelToolbar>
    {visible.length ? <Table aria-label="Skills" stickyFirstColumn>
      <TableHeader><TableRow>{(['name', 'type'] as const).map(column => <TableHead key={column}
        aria-sort={sort.column === column ? sort.descending ? 'descending' : 'ascending' : 'none'}>
        <Button variant="ghost" size="sm" className="-ml-2.5 text-xs font-medium text-muted-foreground hover:text-foreground" onClick={() => sortBy(column)}>{column === 'name' ? 'Name' : 'Type'}
          {sort.column === column && (sort.descending ? <ArrowDown data-icon="inline-end" /> : <ArrowUp data-icon="inline-end" />)}</Button>
      </TableHead>)}<TableHead className="w-32">Draft state</TableHead><TableHead title="Harnesses this item is assigned to on this Machine. Where it was actually placed is in its details.">Enabled in</TableHead></TableRow></TableHeader>
      <TableBody>{visible.map(value => {
        const harnesses = value.type === 'unmanaged' ? [...new Set(value.variants.flatMap(variant => variant.locations.map(location => location.harness)))] : value.enabled_harnesses;
        return <TableRow key={keyFor(value)} tabIndex={0} aria-label={rowLabel(value)} className="cursor-pointer focus-visible:outline-2 focus-visible:outline-ring focus-visible:-outline-offset-2"
          onMouseDown={event => { pressed.current = { x: event.clientX, y: event.clientY }; }} onClick={event => {
            // Dragging over the text selects it; only a plain click opens the item.
            const selection = window.getSelection();
            const dragged = Math.hypot(event.clientX - pressed.current.x, event.clientY - pressed.current.y) > 3;
            if (dragged && !selection?.isCollapsed && selection?.containsNode(event.currentTarget, true)) return;
            open(keyFor(value));
          }} onKeyDown={event => { if (event.target === event.currentTarget && ['Enter', ' '].includes(event.key)) { event.preventDefault(); open(keyFor(value)); } }}>
          <TableCell className="h-14 min-w-56 max-w-md whitespace-normal [overflow-wrap:anywhere]"><span className="font-medium" title={value.name}>{value.name}</span>
            {value.description && <p className="mt-0.5 truncate text-xs text-muted-foreground" title={value.description}>{value.description}</p>}</TableCell>
          <TableCell className="text-muted-foreground">{typeLabels[value.type]}</TableCell><TableCell><DraftBadge entry={value} /></TableCell>
          <TableCell><div className="flex max-w-sm flex-wrap gap-1">
            {harnesses.map(name => <Badge key={name} variant="outline" className="cursor-pointer underline decoration-dotted underline-offset-2 hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring" title={value.type === 'unmanaged' ? `View in ${name}` : 'Open in Assignment matrix'} render={<button type="button" aria-label={`${value.type === 'unmanaged' ? 'View' : 'Assignment for'} ${value.name} in ${name}`}
              onClick={event => { event.stopPropagation(); if (value.type === 'unmanaged') open(keyFor(value), name); else if (value.item) assignment(value.item, name); }} />}>{name}</Badge>)}
            {value.variants.length > 1 && <DiffersBadge count={value.variants.length} />}
            {value.clashes_with_repo && <Badge variant="warning">Clashes with repo</Badge>}
            {value.variants.some(variant => variant.resumable) && <Badge variant="info">Adoption interrupted</Badge>}
          </div></TableCell>
        </TableRow>;
      })}</TableBody>
    </Table> : <Nothing className="rounded-none border-0" title={entries.length ? 'No matching Skills or Rules' : 'Nothing in the Library yet'} action={!entries.length && !checklist && <div className="flex gap-2"><Button onClick={() => startCreate('skill')}>New Skill</Button><Button variant="outline" onClick={addImport}>Add Import</Button></div>}>{entries.length ? 'Choose another Type or search.' : 'Personal Skills, Imports, Rules, and Unmanaged skills will appear here.'}</Nothing>}</Panel>
    <Dialog open={!!creating} onOpenChange={open => { if (!open && !createPending) setCreating(undefined); }}><DialogContent busy={createPending}><DialogHeader><DialogTitle>New {kindLabel(creating)}</DialogTitle>
      <DialogDescription>Added to this Machine's Draft.{status.mode !== 'standalone' && ' Other Machines get it after you Commit.'}</DialogDescription></DialogHeader>
      <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); setNameTouched(true); if (creating && !nameError && !createPending) void creation.run(() => api.createItem({ kind: creating, name, description: description.trim() || undefined }), () => setCreated({ key: `${creating}:${name}`, kind: creating })); }}>
      <FieldGroup><Field data-invalid={nameTouched && !!nameError}><FieldLabel htmlFor="new-name">Name</FieldLabel><Input id="new-name" value={name} readOnly={createPending} onBlur={() => setNameTouched(true)} onChange={event => { setName(event.target.value); setNameTouched(true); }} aria-invalid={nameTouched && !!nameError} aria-describedby="name-error" />{nameTouched && nameError ? <FieldError id="name-error">{nameError}</FieldError> : <p id="name-error" className="text-xs text-muted-foreground">{nameRule}</p>}</Field>
      <Field><FieldLabel htmlFor="new-description">Description (optional)</FieldLabel><Input id="new-description" value={description} readOnly={createPending} onChange={event => setDescription(event.target.value)} /></Field></FieldGroup>
      <p className="text-sm text-muted-foreground">{creating === 'rule' ? "New Rules follow each Harness's default for new Rules; change it in the Assignment matrix." : "New Skills follow each Harness's default for new Skills; change it in the Assignment matrix."}</p><ErrorNotice error={creation.error} />
      <DialogFooter><Button type="button" variant="outline" disabled={createPending} onClick={() => setCreating(undefined)}>Cancel</Button><Button type="submit" disabled={!!nameError || createPending}><Pending pending={createPending}>Create</Pending></Button></DialogFooter></form></DialogContent>
    </Dialog>
    <Dialog open={!!entry} onOpenChange={open => { if (!open) leave(() => setSelected(undefined)); }}>
      <DialogContent ref={sheet} initialFocus={sheet} busy={edit === 'saving'} className="flex h-[calc(100dvh-2rem)] flex-col gap-0 overflow-hidden p-0 sm:h-[calc(100dvh-4rem)] sm:max-w-[min(72rem,calc(100%-4rem))]">
        {entry && <SkillDetail key={`${visit}:${entry.type === 'rule' ? 'rule' : 'skill'}:${entry.name}`} entry={entry} entries={entries} missing={missing} converting={setConverting} disconnected={disconnected} editors={editors} guard={guard} canLeave={canLeave} close={() => setSelected(undefined)} initialHarness={selected?.harness} status={status} fleet={fleet} revision={revision} changed={changed} reviewDraft={item => leave(() => { setSelected(undefined); reviewDraft(item); })}
          assignment={(item, harness) => leave(() => assignment(item, harness))} converted={next => setSelected(value => value && { key: keyFor(next), visit: value.visit, type: next.type, entry: next })} />}
      </DialogContent>
    </Dialog>
  </div>;
}

type BrowserEditor = { writable: boolean; missing: boolean; disconnected?: string; changed: () => void; guard: (state: FileEditState) => void };
function SkillFilePreview({ query, path, revision, editor, links }: { query: () => ContentQuery; path: string; revision: number; editor?: BrowserEditor & { setEditing: (editing: boolean) => void }; links: FileLinks }) {
  const file = useResource(useCallback(() => api.skillFile({ ...query(), path }), [query, path]), revision);
  return <>{!editor?.missing && <ErrorNotice error={file.error} />}{file.data ? <SkillFile file={file.data} links={links} editor={editor && { ...editor, query: query(), reload: file.setData }} /> : file.loading && <Loading />}</>;
}

function SkillBrowser({ query, revision, editor, canLeave }: { query: () => ContentQuery; revision: number; editor?: BrowserEditor; canLeave: () => boolean }) {
  const [editing, setEditing] = useState(false);
  const tree = useResource(useCallback(() => api.skillTree(query()), [query]), revision, undefined, !editing);
  const [selectedPath, setSelectedPath] = useState('');
  const path = tree.data?.some(file => file.path === selectedPath && file.kind !== 'directory') ? selectedPath
    : tree.data?.find(file => file.path === 'SKILL.md')?.path ?? tree.data?.find(file => file.kind !== 'directory')?.path;
  const select = (next: string) => { if (next !== path && canLeave()) setSelectedPath(next); };
  const multiple = (tree.data?.filter(file => file.kind !== 'directory').length ?? 0) > 1;
  if (tree.loading && !tree.data) return <Loading rows={2} />;
  if (!tree.data?.length) return <><ErrorNotice error={tree.error} />{!tree.error && <p className="text-sm text-muted-foreground">No files.</p>}</>;
  return <>
      <ErrorNotice error={tree.error} />
      <div className={multiple ? 'grid min-w-0 flex-1 grid-rows-[auto_1fr] gap-4 md:grid-cols-[13rem_minmax(0,1fr)] md:grid-rows-[1fr]' : 'flex min-w-0 flex-1 flex-col'}>
        {multiple && <nav aria-label="Files" className="flex max-h-64 min-w-0 flex-col gap-1 overflow-auto md:sticky md:top-0 md:max-h-[calc(100dvh-16rem)] md:self-start">
          {tree.data.map(value => value.kind === 'directory'
            ? <span key={value.path} title={value.path} className="flex h-8 items-center gap-1.5 text-sm text-muted-foreground" style={{ paddingLeft: 8 + (value.path.split('/').length - 1) * 12 }}><Folder className="size-4 shrink-0" /><span className="truncate">{value.path.split('/').pop()}</span></span>
            : <Button key={value.path} variant={path === value.path ? 'secondary' : 'ghost'} size="default" className="justify-start" aria-current={path === value.path ? 'page' : undefined}
              style={{ paddingLeft: 8 + (value.path.split('/').length - 1) * 12 }} title={value.path} onClick={() => select(value.path)}><File data-icon="inline-start" /><span className="truncate">{value.path.split('/').pop()}</span></Button>)}
        </nav>}
        <div className="flex min-w-0 flex-1 flex-col">{path && <SkillFilePreview key={path} links={{ has: target => tree.data!.some(file => file.path === target && file.kind !== 'directory'), open: select }} editor={editor && { ...editor, setEditing }} query={query} path={path} revision={revision} />}</div>
      </div>
  </>;
}

function DiffersBadge({ count }: { count: number }) {
  return <Tooltip><TooltipTrigger render={<Badge variant="warning" tabIndex={0} className="cursor-help" />}>Differs</TooltipTrigger>
    <TooltipContent>Your Harnesses hold {count} different versions of this skill. Open it and choose Compare variants to see what differs.</TooltipContent></Tooltip>;
}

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
    <ErrorNotice error={diff.error} />
    {diff.loading && diff.data === undefined ? <Loading rows={2} /> : diff.data !== undefined && <DiffView diff={diff.data} label="Variant diff" empty="No textual differences." />}
  </div>;
}

function ServerRequired({ needed, children }: { needed: boolean; children: ReactNode }) {
  return needed ? <Tooltip><TooltipTrigger render={<span tabIndex={0} className="inline-flex" />}>{children}</TooltipTrigger>
    <TooltipContent>Needs a connection to the Server</TooltipContent></Tooltip> : children;
}

function SkillDetail({ entry, entries, missing, converting, disconnected, editors, close, initialHarness, revision, changed, reviewDraft, converted, status, fleet, assignment, guard, canLeave }: {
  missing: boolean; converting: (pending: boolean) => void; disconnected?: string; editors: Resource<EditorsView>;
  guard: BrowserEditor['guard']; canLeave: () => boolean; entries: ContentEntry[]; close: () => void; assignment: (item: string, harness: string) => void; status: StatusView; fleet: Resource<FleetView>; entry: ContentEntry; initialHarness?: string; revision: number; changed: () => void; reviewDraft: (item?: string) => void; converted: (entry: ContentEntry) => void;
}) {
  const { connection } = status;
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
  const [comparing, setComparing] = useState(false);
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
  const needsServer = entry.type === 'unmanaged' && connection !== 'connected' && connection !== 'standalone';
  const resuming = !!choice?.resumable;
  const clash = entry.clashes_with_repo || (!resuming && entry.variants.some(variant => variant.resumable));
  const canAdopt = !needsServer && !clash && !!choice;
  const adoptLabel = resuming ? 'Resume adoption' : 'Adopt';
  const execute = (editorId?: string) => void mutation.run(async () => {
    let destination = entry.item;
    if (entry.type === 'import') { await api.fork(entry.name); destination = `skill:${entry.name}`; }
    if (entry.type === 'unmanaged') {
      if (needsServer) throw new Error('Adopt needs a connection to the Server');
      if (!choice || clash) throw new Error('Choose a Harness variant with an available name before Adopt.');
      await api.adoptUnmanaged({ name: entry.name, harness: choice.harness, kind: 'skill' }); destination = `skill:${entry.name}`;
    }
    if (needsConversion) {
      // Keep the new Personal Skill selectable even before the next SSE event.
      converted({ ...entry, item: destination, type: 'personal', variants: [], clashes_with_repo: false, draft: entry.type === 'unmanaged' ? 'added' : entry.draft ?? 'modified' });
      changed();
    }
    setConfirmation(undefined);
    const adopted = () => { if (entry.type === 'unmanaged') toast({ title: `${entry.name} adopted into Draft`, description: `${entry.variants.length > 1 ? `This is the version from ${choice?.harness}. The others stay unmanaged. ` : ''}The original is kept in Recovery when sync replaces it.` }); };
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
  const disabledReason = needsServer ? 'Needs a connection to the Server' : entry.clashes_with_repo ? 'Name clashes with a repo Skill'
    : clash ? 'This variant differs from the personal copy of an interrupted Adopt' : !editors.data ? '' : !preferred ? 'No editors found' : '';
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
        <DialogDescription>{choice?.description ?? entry.description ?? `${typeLabels[entry.type]} ${entry.type === 'rule' ? '' : 'Skill'}`}</DialogDescription>
        <div className="mt-1 flex flex-wrap items-center gap-2 text-xs"><Badge variant="secondary">{typeLabels[entry.type]}</Badge>{entry.draft && <ChangeBadge change={entry.draft} />}
          {entry.variants.length > 1 && <DiffersBadge count={entry.variants.length} />}{entry.clashes_with_repo && <Badge variant="warning">Clashes with repo</Badge>}
          {entry.type !== 'unmanaged' && <><span className="text-muted-foreground" title="Assigned on this Machine. Placement happens when it syncs.">Enabled on this Machine: {entry.enabled_harnesses.join(', ') || 'None'}</span><Button variant="link" size="default" className="h-auto p-0 text-xs" onClick={() => assignment(item, entry.enabled_harnesses[0] ?? 'all')}>{status.mode === 'standalone' ? 'Open Assignment' : 'Open in Assignment matrix'}</Button></>}</div>
      </DialogHeader>
      {!missing && <div className="flex flex-col items-end gap-1.5"><div className="flex flex-wrap justify-end gap-2">
        {(entry.type === 'personal' || entry.type === 'rule') && entry.draft !== 'deleted' && <>
          <Button variant="outline" onClick={() => { setRenameTo(entry.name); setRenameTouched(false); rename.reset(); setRenaming(true); }}>Rename…</Button>
          <Confirm label="Delete…" confirmLabel="Delete" failure={`Could not delete ${entry.name}`} size="default" title={`Delete ${kindLabel(kind)} ${entry.name}?`} description={renamedFrom ? `Your uncommitted edits will be lost. Restore ${renamedFrom} in Draft brings back the Baseline version.`
            : !restorable ? "This was never committed. Deleting it can't be undone." : entry.draft ? 'Your uncommitted edits will be lost. Restore in Draft brings back the Baseline version.'
            : connection === 'standalone' ? "This removes it from this Machine's Draft. Commit saves the deletion to the local repository." : "This removes it from this Machine's Draft. The deletion reaches other Machines after you commit and push it and they sync."} action={async () => { if (!canLeave()) throw new Error('Save or cancel your edits before deleting this item.'); await api.deleteItem({ kind, name: entry.name }); }} onDone={() => {
            toast({ title: `${entry.name} deleted in Draft`, ...restorable && { description: `Restore ${renamedFrom ?? 'it'} in Draft to bring back the Baseline version.`, action: { label: 'Review in Draft', run: () => reviewDraft(renamedFrom ? `${kind}:${renamedFrom}` : item) } } });
            close(); changed();
          }} />
        </>}
        {(entry.draft || fileSaved) && <Button ref={reviewButton} variant="outline" size="default" onClick={() => reviewDraft(item)}>Review in Draft</Button>}
        {entry.draft !== 'deleted' && <>
          <ServerRequired needed={needsServer}><div className="flex" role="group" aria-label="Edit Skill">
            <Button variant="outline" size="default" className="rounded-r-none" disabled={(entry.type !== 'unmanaged' && !preferred) || mutation.pending || (entry.type === 'unmanaged' && !canAdopt)}
              onClick={event => { actionTrigger.current = event.currentTarget; if (entry.type === 'unmanaged') execute(); else if (preferred) edit(preferred.id); }}><Pending pending={mutation.pending}>
                {!mutation.pending && entry.type !== 'import' && entry.type !== 'unmanaged' && preferred && <EditorIcon editor={preferred} />}
                {entry.type === 'import' ? 'Fork to edit' : entry.type === 'unmanaged' ? resuming ? 'Resume adoption' : 'Adopt into Draft' : `Open in ${preferred?.name ?? 'editor'}`}
              </Pending></Button>
            <DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" size="icon" className="-ml-px rounded-l-none" ref={editorTrigger} aria-label="Choose editor" disabled={!editors.data?.editors.length || mutation.pending || (entry.type === 'unmanaged' && !canAdopt)} />}><ChevronDown /></DropdownMenuTrigger>
              <DropdownMenuContent align="end">{(['gui', 'terminal', 'system'] as const).map(kind => {
                const choices = editors.data?.editors.filter(editor => editor.kind === kind) ?? [];
                return choices.length > 0 && <DropdownMenuGroup key={kind}><DropdownMenuLabel>{kind === 'gui' ? 'GUI' : kind === 'terminal' ? 'Terminal' : 'System'}</DropdownMenuLabel>
                  {choices.map(editor => <DropdownMenuItem key={editor.id} onClick={() => { actionTrigger.current = editorTrigger.current; edit(editor.id); }}><EditorIcon editor={editor} />{entry.type === 'unmanaged' ? `${adoptLabel} and open in ${editor.name}` : editor.name}</DropdownMenuItem>)}
                </DropdownMenuGroup>;
              })}<DropdownMenuSeparator /><DropdownMenuGroup><DropdownMenuItem onClick={() => void editors.refresh()}>Refresh editors</DropdownMenuItem></DropdownMenuGroup></DropdownMenuContent>
            </DropdownMenu>
          </div></ServerRequired>
        </>}
      </div>
      {disabledReason && entry.draft !== 'deleted' && <p className="text-xs text-muted-foreground">{disabledReason}</p>}</div>}
    </div>
    {/* Outside the scrolled content, so a failure shows wherever the text is scrolled to. */}
    {mutation.error && !confirmation && <div className="shrink-0 px-5 pt-4"><ErrorNotice error={mutation.error} /></div>}
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
      {entry.type !== 'unmanaged' && <Usage entry={entry} status={status} fleet={fleet} />}
      <ErrorNotice error={editors.error} />
      {entry.draft === 'deleted' && <Notice title="Deleted in Draft">Browse the read-only Baseline files below.</Notice>}
      {entry.clashes_with_repo && <Notice title="Clashes with repo">A repo Skill already has this name. Adopt is unavailable.</Notice>}
      {entry.type === 'unmanaged' && resuming && <Notice title="Adoption interrupted">An earlier Adopt copied this variant into the Draft but did not finish. Resume adoption enables it in the Harnesses where it was found and replaces their copies.</Notice>}
      {entry.type === 'unmanaged' && clash && !entry.clashes_with_repo && <Notice title="Clashes with an interrupted adoption">The personal copy left by an interrupted Adopt matches another variant. Choose that variant to resume adoption; this one stays unmanaged.</Notice>}
      {entry.type === 'unmanaged' && choices.length > 1 && <Field><FieldLabel htmlFor="skill-variant">Harness location{entry.variants.length > 1 ? ' and variant' : ''}</FieldLabel>
        <NativeSelect className="w-full max-w-full" id="skill-variant" value={choice ? `${choice.hash}:${choice.harness}` : ''} onChange={event => setLocation(event.target.value)}>
          {choices.map(value => <NativeSelectOption key={`${value.hash}:${value.harness}`} value={`${value.hash}:${value.harness}`}>{value.harness}: {value.path}</NativeSelectOption>)}
        </NativeSelect></Field>}
      {entry.variants.length > 1 && <div className="flex flex-wrap items-center gap-1" role="group" aria-label="View">
        <Button size="default" variant={comparing ? 'ghost' : 'secondary'} aria-pressed={!comparing} onClick={() => setComparing(false)}>Files</Button>
        <Button size="default" variant={comparing ? 'secondary' : 'ghost'} aria-pressed={comparing} onClick={() => setComparing(true)}>Compare variants</Button>
      </div>}
      {comparing && hash && harness ? <VariantCompare item={item} base={{ hash, harness }} variants={entry.variants} revision={revision} />
        : <SkillBrowser canLeave={canLeave} editor={(entry.type === 'personal' || entry.type === 'rule') ? { writable: entry.draft !== 'deleted', missing: missing || entry.draft === 'deleted', disconnected, changed: () => { setFileSaved(true); changed(); }, guard } : undefined} key={`${item}:${hash}:${harness}`} query={query} revision={revision} />}
    </div>
    <Dialog open={renaming} onOpenChange={open => { if (!rename.pending) setRenaming(open); }}><DialogContent busy={rename.pending}><DialogHeader><DialogTitle>Rename {entry.name}</DialogTitle><DialogDescription>Rename this item in Draft.</DialogDescription></DialogHeader>
      <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); if (!renameError && !rename.pending && canLeave()) submitRename(); }}>
        <FieldGroup><Field data-invalid={renameTouched && !!renameError}><FieldLabel htmlFor="rename-name">Name</FieldLabel><Input id="rename-name" value={renameTo} readOnly={rename.pending} onChange={event => { setRenameTo(event.target.value); setRenameTouched(true); }} aria-invalid={renameTouched && !!renameError} aria-describedby="rename-error" />{renameTouched && renameError && <FieldError id="rename-error">{renameError}</FieldError>}</Field></FieldGroup>
        <ErrorNotice error={rename.error} />
        <DialogFooter><Button type="button" variant="outline" disabled={rename.pending} onClick={() => setRenaming(false)}>Cancel</Button>
          <Button type="submit" disabled={!!renameError || rename.pending}><Pending pending={rename.pending}>Rename</Pending></Button></DialogFooter>
      </form></DialogContent></Dialog>
    <Dialog open={!!confirmation} onOpenChange={open => { if (!open && !mutation.pending) { mutation.reset(); setConfirmation(undefined); } }}>
      <DialogContent finalFocus={() => needsConversion ? actionTrigger.current : reviewButton.current} busy={mutation.pending}><DialogHeader><DialogTitle>Fork {entry.name}?</DialogTitle>
        <DialogDescription>Fork turns this Import into a Personal Skill in the Draft. It will no longer receive updates from its source.</DialogDescription>
      </DialogHeader><ErrorNotice error={mutation.error} /><DialogFooter>
        <Button variant="outline" disabled={mutation.pending} onClick={() => { mutation.reset(); setConfirmation(undefined); }}>Cancel</Button>
        <Button disabled={mutation.pending} onClick={() => execute(confirmation?.editorId)}><Pending pending={mutation.pending}>Fork and open</Pending></Button>
      </DialogFooter></DialogContent>
    </Dialog>
  </>;
}

// An assignment is a request. Only the machine that ran sync can report the result.
// Reports match by item ID, so a renamed item still matches and a reused name does not.
const usageColumns = 'grid grid-cols-[minmax(9rem,0.9fr)_minmax(0,1fr)_minmax(0,1.3fr)] gap-4';
type UsageRow = { machine: string; report: MachineReport | null; state: string; stateTitle?: string };
function Usage({ entry, status, fleet }: { entry: ContentEntry; status: StatusView; fleet: Resource<FleetView> }) {
  const joined = status.mode === 'joined';
  const stale = joined && (!!fleet.error || status.connection !== 'connected');
  const rows: UsageRow[] = [
    { machine: status.machine_id, report: status.report, state: 'This machine' },
    ...(joined ? fleet.data?.machines ?? [] : []).filter(m => m.id !== status.machine_id).sort((a, b) => a.id.localeCompare(b.id))
      .map(m => !m.connected || m.status === 'offline'
        ? { machine: m.id, report: m.report, state: 'Offline', stateTitle: 'Showing the last report this Machine sent' }
        : { machine: m.id, report: m.report, state: stale ? 'Last report' : '', stateTitle: stale ? 'The Server is unreachable, so this may be out of date' : undefined }),
  ];
  const usage = rows.map(row => {
    const known = !!entry.id && row.report?.inventory_complete === true;
    const match = known ? row.report?.items.find(i => i.id === entry.id) : undefined;
    return { ...row, known, match };
  });
  const placed = usage.filter(({ match }) => match?.placed_in?.length).length;
  const unknown = usage.filter(({ known, match }) => !known || (match && !match.placed_in)).length;
  const row = ({ machine, report, state, stateTitle, known, match }: typeof usage[number]) => {
    const item = match?.item;
    const conflicts = item ? report?.conflicts.filter(c => c.item === item) ?? [] : [];
    const tools = match?.placed_in;
    const empty = !report ? 'No report yet'
      : report.inventory_complete !== true ? 'Report incomplete'
      : !known ? 'Unknown' : !match ? 'Not in repo' : tools ? 'None' : 'Unknown';
    return <li key={machine} aria-label={machine} className={`${usageColumns} items-start px-3 py-2 [overflow-wrap:anywhere]`}>
      <div className="min-w-0"><span className="font-medium">{machine}</span>
        {state && <span className="ml-1.5 text-muted-foreground" title={stateTitle}>{state}</span>}</div>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        {item && item !== entry.item && <span title={`Named ${splitItem(item).name} there`}>as {splitItem(item).name}</span>}
        {report?.baseline ? <code title={report.baseline} className="text-muted-foreground">{shortSha(report.baseline)}</code> : <span className="text-muted-foreground">—</span>}
        {item && report?.drafts.includes(item) && <Badge variant="drafting">Draft</Badge>}
        {item && report?.unpushed.includes(item) && <Badge variant="info">Unpushed</Badge>}
        {item && report?.clashes.includes(item) && <Badge variant="warning">Blocked</Badge>}
      </div>
      <div className="flex min-w-0 flex-wrap items-center gap-1.5">
        {tools?.map(tool => <Badge key={tool} variant="outline">{tool}</Badge>)}
        {!tools?.length && !conflicts.length && <span className="text-muted-foreground" title={report?.inventory_error}>{empty}</span>}
        {conflicts.map(c => <Badge key={c.harness} variant="warning">Conflict · {c.harness}</Badge>)}
      </div>
    </li>;
  };
  return <details className="group/usage shrink-0 rounded-lg border text-xs">
    <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2.5 hover:bg-muted/50 focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
      <ChevronDown className="size-4 shrink-0 -rotate-90 text-muted-foreground transition-transform group-open/usage:rotate-0" />
      <span className="font-medium">Where it’s used</span>
      <span className="ml-auto text-muted-foreground">{unknown ? `${placed} confirmed · ${unknown} unknown at last sync` : `Placed on ${placed} of ${rows.length} ${rows.length === 1 ? 'Machine' : 'Machines'} at last sync`}{stale ? ' · saved reports' : ''}</span>
    </summary>
    {joined && fleet.error && <p className="border-t px-3 py-2 text-warning-foreground">Fleet unavailable. Showing saved reports only.</p>}
    {joined && fleet.loading && !fleet.data && <p className="border-t px-3 py-2" role="status">Loading machines…</p>}
    <div className={`${usageColumns} border-t bg-muted px-3 py-1.5 text-muted-foreground`} aria-hidden>
      <span>Machine</span><span>Baseline and changes</span><span title="Enabled is what this Machine assigns; placed is what each Machine reported after its last sync">Placed at last sync</span>
    </div>
    <ul className="divide-y border-t">{usage.map(row)}</ul>
  </details>;
}
