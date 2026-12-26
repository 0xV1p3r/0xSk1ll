import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { TableCell, TableRow } from '@/components/ui/table';
import { api, errorMessage } from './api';
import { useResource } from './hooks';
import { plural } from './model';
import type { ContentEntry, ContentType, FileMatch, ItemMatches, SearchResults } from './types';

export const typeLabels: Record<ContentType, string> = { personal: 'Personal', import: 'Import', rule: 'Rule', unmanaged: 'Unmanaged' };

const debounceMs = 200, minimumLength = 2;
type Answer = { query: string; results?: SearchResults; error?: string };
/** What the files hold for `search`. The answer names its query, so nothing shows under a search it doesn't belong to. */
export function useContentSearch(search: string, revision: number) {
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
  return { results: current?.results, error: current?.error, searching: !!query && !current, retry: answer.refresh };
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

/** `type` is 'all' or a ContentType; an empty `tag` or `harness` is any, since either can be named "all". */
export type LibraryFilters = { type: string; tag: string; harness: string; diagnostics: boolean };
export const noFilters: LibraryFilters = { type: 'all', tag: '', harness: '', diagnostics: false };
export const isFiltered = (filters: LibraryFilters) => filters.type !== 'all' || !!filters.tag || !!filters.harness || filters.diagnostics;

/** The Harnesses an item is enabled in, or found in when it is Unmanaged. */
export const harnessesOf = (entry: ContentEntry) => entry.type === 'unmanaged'
  ? [...new Set(entry.variants.flatMap(variant => variant.locations.map(location => location.harness)))] : entry.enabled_harnesses;

export function FilterBar({ filters, change, tags, harnesses, withDiagnostics, clear }: {
  filters: LibraryFilters; change: (filters: Partial<LibraryFilters>) => void; tags: string[]; harnesses: string[];
  /** How many items have diagnostics. */
  withDiagnostics: number; clear: () => void;
}) {
  const choice = (id: string, label: string, any: string, value: string, options: string[], set: (value: string) => void) =>
    <Field className="w-36"><FieldLabel className="sr-only" htmlFor={id}>{label}</FieldLabel><NativeSelect id={id} className="w-full" value={value} onChange={event => set(event.target.value)}>
      <NativeSelectOption value="">{any}</NativeSelectOption>{options.map(option => <NativeSelectOption key={option} value={option}>{option}</NativeSelectOption>)}
    </NativeSelect></Field>;
  return <>
    <Field className="w-36"><FieldLabel className="sr-only" htmlFor="skill-type">Type</FieldLabel><NativeSelect id="skill-type" value={filters.type} onChange={event => change({ type: event.target.value })}>
      <NativeSelectOption value="all">All Types</NativeSelectOption>
      {Object.entries(typeLabels).map(([type, label]) => <NativeSelectOption key={type} value={type}>{label}</NativeSelectOption>)}
    </NativeSelect></Field>
    {tags.length > 0 && choice('skill-tag', 'Tag', 'All tags', filters.tag, tags, tag => change({ tag }))}
    {harnesses.length > 0 && choice('skill-harness', 'Harness', 'All Harnesses', filters.harness, harnesses, harness => change({ harness }))}
    {(withDiagnostics > 0 || filters.diagnostics) && <Button variant="outline" aria-pressed={filters.diagnostics} className="aria-pressed:border-ring aria-pressed:bg-accent aria-pressed:text-accent-foreground"
      title={`${plural(withDiagnostics, 'item')} with diagnostics`} onClick={() => change({ diagnostics: !filters.diagnostics })}>Has diagnostics</Button>}
    {isFiltered(filters) && <Button variant="link" className="px-1" onClick={clear}>Clear filters</Button>}
  </>;
}
