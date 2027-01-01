import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { ListFilter, X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuGroup, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { TableCell, TableRow } from '@/components/ui/table';
import { api, errorMessage } from './api';
import { useResource } from './hooks';
import { daysLabel, isFiltered, placementLabels, typeLabels, type LibraryFilters } from './library';
import { plural } from './model';
import type { CollectionView, FileMatch, ItemMatches, LibraryPlacement, SearchResults } from './types';

const debounceMs = 200, minimumLength = 2;
type Answer = { query: string; results?: SearchResults; error?: string };
/** What the files hold for `search`. While the next letter of one is looked up, the matches of the last stay (`query` says
 * which), so the list doesn't shrink and grow again. Those of an unrelated search don't. */
export function useContentSearch(search: string, revision: string) {
  const typed = search.trim();
  const query = [...typed].length >= minimumLength ? typed : '';
  const [settled, setSettled] = useState(query);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(query), debounceMs);
    return () => clearTimeout(timer);
  }, [query]);
  const load = useCallback((): Promise<Answer> => api.searchSkills(settled)
    .then(results => ({ query: settled, results }), error => ({ query: settled, error: errorMessage(error) })), [settled]);
  // Drops the answers to earlier queries, whichever order they come in.
  const answer = useResource(load, revision, undefined, !!query && settled === query);
  const current = query && answer.data?.query === query ? answer.data : undefined;
  const last = answer.data, held = query && last && (query.startsWith(last.query) || last.query.startsWith(query)) ? last : undefined;
  return { results: held?.results, query: held?.query ?? query, error: current?.error, searching: !!query && !current, retry: answer.refresh };
}

/** `text` with every word of `search` marked, ignoring case. */
export function Highlight({ text, search }: { text: string; search: string }): ReactNode {
  const words = search.trim().split(/\s+/).filter(Boolean).sort((a, b) => b.length - a.length)
    .map(word => word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  if (!words.length) return text;
  // Splitting on one group leaves the matches at the odd places.
  return text.split(new RegExp(`(${words.join('|')})`, 'giu')).map((part, i) => i % 2
    ? <mark key={i} className="rounded-xs bg-warning/25 text-foreground">{part}</mark> : part);
}

const shownMatches = 3;
/** The row under an item with the places its files match. */
export function MatchRow({ name, found, search, columns, open }: { name: string; found: ItemMatches; search: string; columns: number; open: (match: FileMatch) => void }) {
  const more = found.more + Math.max(0, found.matches.length - shownMatches);
  return <TableRow aria-label={`Matches in ${name}`} className="hover:bg-transparent">
    <TableCell colSpan={columns} className="max-w-0 pt-0 pb-2.5">
      <ul className="flex flex-col gap-px border-l-2 pl-1.5 text-xs">
        {found.matches.slice(0, shownMatches).map((match, i) => {
          const place = match.line === null ? match.path : `${match.path}:${match.line}`;
          return <li key={i} className="min-w-0"><button type="button" title={`Open ${place}${match.harness ? ` in ${match.harness}` : ''}`} onClick={() => open(match)}
            className="flex w-full min-w-0 cursor-pointer items-baseline gap-2 rounded-sm px-1.5 py-0.5 text-left outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset">
            <span className="max-w-[45%] shrink-0 truncate font-mono text-muted-foreground">{match.line === null ? <Highlight text={match.path} search={search} /> : place}</span>
            {' '}{match.line !== null && <span className="min-w-0 truncate"><Highlight text={match.text} search={search} /></span>}
            {match.harness && <span className="ml-auto shrink-0 text-muted-foreground"> {match.harness}</span>}
          </button></li>;
        })}
        {more > 0 && <li className="px-1.5 py-0.5 text-muted-foreground">{more} more</li>}
      </ul>
    </TableCell>
  </TableRow>;
}

const marked = [['favorite', 'Favorites'], ['pinned', 'Pinned'], ['broken', 'Has errors']] as const;
const placementChoices: LibraryPlacement[] = ['unassigned', 'unplaced', 'unknown', 'placed'];
const dayChoices = [1, 7, 30];
/** The filters that are not a list to choose from in the toolbar. Those that are on show as chips (`FilterChips`). */
function FilterMenu({ filters, change, linked }: { filters: LibraryFilters; change: (filters: Partial<LibraryFilters>) => void; linked: boolean }) {
  const days = filters.days && !dayChoices.includes(filters.days) ? [...dayChoices, filters.days].sort((a, b) => a - b) : dayChoices;
  return <DropdownMenu><DropdownMenuTrigger render={<Button variant="outline" />}><ListFilter data-icon="inline-start" />Filters</DropdownMenuTrigger>
    <DropdownMenuContent className="max-w-72">
      <DropdownMenuGroup>{marked.map(([name, label]) => <DropdownMenuCheckboxItem key={name} checked={filters[name]} onCheckedChange={on => change({ [name]: on })}
        title={name === 'broken' ? 'Its findings include an error, such as a broken link or a required item that is missing' : undefined}>{label}</DropdownMenuCheckboxItem>)}</DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuRadioGroup value={filters.placement} onValueChange={(placement: '' | LibraryPlacement) => change({ placement })}>
        <DropdownMenuLabel>On this Machine{linked && <span className="block font-normal">Linked Machines don't count. An item's details say where it is on each.</span>}</DropdownMenuLabel>
        <DropdownMenuRadioItem value="">Any placement</DropdownMenuRadioItem>
        {placementChoices.map(placement => <DropdownMenuRadioItem key={placement} value={placement}>{placementLabels[placement]}</DropdownMenuRadioItem>)}</DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      <DropdownMenuRadioGroup value={filters.days} onValueChange={(days: number) => change({ days })}>
        <DropdownMenuLabel>Last changed</DropdownMenuLabel>
        <DropdownMenuRadioItem value={0}>At any time</DropdownMenuRadioItem>
        {days.map(days => <DropdownMenuRadioItem key={days} value={days}>{daysLabel(days).replace('Changed in', 'In')}</DropdownMenuRadioItem>)}</DropdownMenuRadioGroup>
    </DropdownMenuContent></DropdownMenu>;
}

/** The filters of the menu that are on, each with a button to take it off. */
export function FilterChips({ filters, change }: { filters: LibraryFilters; change: (filters: Partial<LibraryFilters>) => void }) {
  const on: [string, Partial<LibraryFilters>][] = [...marked.flatMap(([name, label]): [string, Partial<LibraryFilters>][] => filters[name] ? [[label, { [name]: false }]] : []),
    ...filters.placement ? [[placementLabels[filters.placement], { placement: '' }] as [string, Partial<LibraryFilters>]] : [],
    ...filters.days ? [[daysLabel(filters.days), { days: 0 }] as [string, Partial<LibraryFilters>]] : []];
  return on.map(([label, off]) => <Badge key={label} variant="secondary" className="h-6 text-foreground">{label}
    <button type="button" aria-label={`Remove filter ${label}`} title="Remove this filter" onClick={() => change(off)}
      className="-mr-1 grid size-4 shrink-0 cursor-pointer place-items-center rounded-full outline-none hover:bg-foreground/10 focus-visible:ring-2 focus-visible:ring-ring"><X aria-hidden className="size-3" /></button></Badge>);
}

export function FilterBar({ filters, change, tags, harnesses, collections, withDiagnostics, linked, clear }: {
  filters: LibraryFilters; change: (filters: Partial<LibraryFilters>) => void; tags: string[]; harnesses: string[]; collections: CollectionView[];
  /** How many items have diagnostics. */
  withDiagnostics: number; /** There are linked Machines. */ linked: boolean; clear: () => void;
}) {
  const choice = (id: string, label: string, any: string, value: string, options: { value: string; label: string }[], set: (value: string) => void) =>
    <Field className="w-36"><FieldLabel className="sr-only" htmlFor={id}>{label}</FieldLabel><NativeSelect id={id} className="w-full" value={value} onChange={event => set(event.target.value)}>
      <NativeSelectOption value="">{any}</NativeSelectOption>{options.map(option => <NativeSelectOption key={option.value} value={option.value}>{option.label}</NativeSelectOption>)}
    </NativeSelect></Field>;
  const same = (values: string[]) => values.map(value => ({ value, label: value }));
  const named = collections.map(({ id, name }) => ({ value: id, label: name }));
  // Kept while the collections can't be read, so the filter that hides everything can be taken off.
  if (filters.collection && !collections.some(({ id }) => id === filters.collection)) named.push({ value: filters.collection, label: 'Unknown collection' });
  return <>
    <Field className="w-36"><FieldLabel className="sr-only" htmlFor="skill-type">Type</FieldLabel><NativeSelect id="skill-type" value={filters.type} onChange={event => change({ type: event.target.value })}>
      <NativeSelectOption value="all">All Types</NativeSelectOption>
      {Object.entries(typeLabels).map(([type, label]) => <NativeSelectOption key={type} value={type}>{label}</NativeSelectOption>)}
    </NativeSelect></Field>
    {tags.length > 0 && choice('skill-tag', 'Tag', 'All tags', filters.tag, same(tags), tag => change({ tag }))}
    {harnesses.length > 0 && choice('skill-harness', 'Harness', 'All Harnesses', filters.harness, same(harnesses), harness => change({ harness }))}
    {named.length > 0 && choice('skill-collection', 'Collection', 'All collections', filters.collection, named, collection => change({ collection }))}
    {(withDiagnostics > 0 || filters.diagnostics) && <Button variant="outline" aria-pressed={filters.diagnostics} className="aria-pressed:border-ring aria-pressed:bg-accent aria-pressed:text-accent-foreground"
      title={`${plural(withDiagnostics, 'item')} with findings`} onClick={() => change({ diagnostics: !filters.diagnostics })}>Has findings</Button>}
    <FilterMenu filters={filters} change={change} linked={linked} />
    <FilterChips filters={filters} change={change} />
    {isFiltered(filters) && <Button variant="link" className="px-1" onClick={clear}>Clear filters</Button>}
  </>;
}
