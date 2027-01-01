// What the Library shows and in which order: its filters, saved searches, pins and where items are on this Machine.
import { ago, plural } from './model';
import type { ContentEntry, ContentType, EditLibrary, Finding, ItemChanged, ItemId, LibraryMarks, LibraryPlacement, LibraryView, MachineReport, SavedFilters, SavedSearch } from './types';

export const typeLabels: Record<ContentType, string> = { personal: 'Personal', import: 'Import', rule: 'Rule', unmanaged: 'Unmanaged' };
export const placementLabels: Record<LibraryPlacement, string> = {
  unassigned: 'Not on in any Harness', unplaced: 'On but not placed', unknown: 'Placement unknown', placed: 'Placed',
};

/** What a report says about one item. `stale`: the last sync failed, so it is from before that. `placedIn` undefined: it doesn't say. */
export type Reported = { stale: boolean; complete: boolean; placedIn?: readonly string[] };
/** Where an item that is on in the Harnesses `on` is, as sk1ll-core's `library::placement`. What isn't known never counts as absent. */
export function placementOf(on: readonly string[], { stale, complete, placedIn }: Reported): LibraryPlacement {
  if (!on.length) return 'unassigned';
  if (stale || !complete || !placedIn) return 'unknown';
  return on.every(harness => placedIn.includes(harness)) ? 'placed' : 'unplaced';
}
/** Every item's placement on this Machine, by Item ID. Until the Library's own view is there, whether the last sync failed isn't known. */
export function placements(entries: readonly ContentEntry[], report: MachineReport, view: Pick<LibraryView, 'sync_error'> | undefined): Map<ItemId, LibraryPlacement> {
  const placed = new Map(report.items.map(item => [item.id, item.placed_in]));
  const known = { stale: !view || view.sync_error !== null, complete: report.inventory_complete === true };
  return new Map(entries.filter(markable).map(entry => [entry.id, placementOf(entry.enabled_harnesses, { ...known, placedIn: placed.get(entry.id) })]));
}

/** An item marks and bulk changes work on: of the repo, with an ID, and not deleted in the Draft. */
/** What the App knows an entry of the Library by. */
export const keyOf = (entry: ContentEntry) => entry.item ?? `unmanaged:${entry.name}`;
export const markable = (entry: ContentEntry): entry is ContentEntry & { id: ItemId; item: string } =>
  entry.type !== 'unmanaged' && entry.id !== null && entry.item !== null && entry.draft !== 'deleted';

/** `type` is 'all' or a ContentType; empty text is any, since a tag or Harness can be named "all". `days` 0: changed at any time. `diagnostics`: has findings. */
export type LibraryFilters = {
  type: string; tag: string; harness: string; collection: string; placement: '' | LibraryPlacement; days: number;
  favorite: boolean; pinned: boolean; broken: boolean; diagnostics: boolean;
};
export const noFilters: LibraryFilters = { type: 'all', tag: '', harness: '', collection: '', placement: '', days: 0, favorite: false, pinned: false, broken: false, diagnostics: false };
const names = Object.keys(noFilters) as (keyof LibraryFilters)[];
export const isFiltered = (filters: LibraryFilters) => names.some(name => filters[name] !== noFilters[name]);

export const toSaved = (filters: LibraryFilters): SavedFilters => ({
  ...filters.type !== 'all' && { type: filters.type as ContentType }, ...filters.tag && { tag: filters.tag }, ...filters.harness && { harness: filters.harness },
  ...filters.collection && { collection: filters.collection }, ...filters.placement && { placement: filters.placement }, ...filters.days && { changed_days: filters.days },
  ...filters.favorite && { favorite: true }, ...filters.pinned && { pinned: true }, ...filters.diagnostics && { findings: true }, ...filters.broken && { broken: true },
});
export const fromSaved = (saved: SavedFilters): LibraryFilters => ({
  type: saved.type ?? 'all', tag: saved.tag ?? '', harness: saved.harness ?? '', collection: saved.collection ?? '', placement: saved.placement ?? '', days: saved.changed_days ?? 0,
  favorite: !!saved.favorite, pinned: !!saved.pinned, diagnostics: !!saved.findings, broken: !!saved.broken,
});

export const daysLabel = (days: number) => `Changed in the last ${days === 1 ? '24 hours' : plural(days, 'day')}`;
/** A search in words. `collection`: the name of one by ID. */
export function describeSearch({ search, filters }: Pick<SavedSearch, 'search' | 'filters'>, collection: (id: ItemId) => string | undefined): string {
  const parts = [search && `"${search}"`, filters.type && typeLabels[filters.type], filters.tag && `tag ${filters.tag}`, filters.harness && `in ${filters.harness}`,
    filters.collection && `collection ${collection(filters.collection) ?? 'that is gone'}`, filters.favorite && 'Favorites', filters.pinned && 'Pinned',
    filters.broken && 'Has errors', filters.findings && 'Has findings', filters.placement && placementLabels[filters.placement], filters.changed_days && daysLabel(filters.changed_days)];
  return parts.filter(Boolean).join(', ') || 'Everything';
}
/** The saved search that has `name`, in any case. */
export const savedAs = (searches: readonly SavedSearch[], name: string) => searches.find(saved => saved.name.toLowerCase() === name.trim().toLowerCase());

export const isBroken = (findings: readonly Finding[]) => findings.some(finding => finding.severity === 'error');
/** What the filters go by, besides the item itself. Without `findings` or `changed`, they aren't there yet, and filter nothing. */
export type LibraryFacts = {
  marks: Pick<LibraryMarks, 'favorites' | 'pins'>; placements: ReadonlyMap<ItemId, LibraryPlacement>; changed?: ReadonlyMap<string, ItemChanged>;
  findings?: (entry: ContentEntry) => readonly Finding[]; members?: ReadonlySet<ItemId>; now: number;
};
/** The Harnesses an item is enabled in, or found in when it is Unmanaged. */
export const harnessesOf = (entry: ContentEntry) => entry.type === 'unmanaged'
  ? [...new Set(entry.variants.flatMap(variant => variant.locations.map(location => location.harness)))] : entry.enabled_harnesses;
/** Whether an item passes every filter. An item whose placement or last change isn't known passes neither as absent nor as old. */
export function passes(entry: ContentEntry, filters: LibraryFilters, { marks, placements, changed, findings, members, now }: LibraryFacts): boolean {
  const { id } = entry, at = entry.item ? changed?.get(entry.item)?.at : undefined;
  return (filters.type === 'all' || entry.type === filters.type) && (!filters.tag || entry.tags.includes(filters.tag))
    && (!filters.harness || harnessesOf(entry).includes(filters.harness)) && (!filters.collection || (markable(entry) && !!members?.has(entry.id)))
    && (!filters.favorite || (markable(entry) && marks.favorites.includes(entry.id))) && (!filters.pinned || (markable(entry) && marks.pins.includes(entry.id)))
    && (!filters.placement || (!!id && markable(entry) && placements.get(id) === filters.placement))
    && (!filters.days || !changed || (at != null && at >= now - filters.days * 86400))
    && (!findings || ((!filters.diagnostics || findings(entry).length > 0) && (!filters.broken || isBroken(findings(entry)))));
}

export type LibrarySort = { column: 'name' | 'type' | 'changed'; descending: boolean };
/** Pinned items first, in their order whatever the sort; then by `sort`, with an unknown last change after all others either way. */
export function inOrder<E extends ContentEntry>(entries: readonly E[], sort: LibrarySort, pins: readonly ItemId[], changed: ReadonlyMap<string, ItemChanged> | undefined): E[] {
  const pin = new Map(pins.map((id, i) => [id, i]));
  const pinOf = (entry: E) => markable(entry) ? pin.get(entry.id) ?? Infinity : Infinity;
  const at = (entry: E) => (entry.item ? changed?.get(entry.item)?.at : undefined) ?? null;
  const by = (a: E, b: E) => {
    const [x, y] = [at(a), at(b)];
    if (sort.column === 'changed' && x !== y) return x === null ? 1 : y === null ? -1 : (x - y) * (sort.descending ? -1 : 1);
    return ((sort.column === 'type' ? typeLabels[a.type].localeCompare(typeLabels[b.type]) : 0) || a.name.localeCompare(b.name)) * (sort.descending && sort.column !== 'changed' ? -1 : 1);
  };
  return [...entries].sort((a, b) => (pinOf(a) === pinOf(b) ? 0 : pinOf(a) - pinOf(b)) || by(a, b));
}
/** `marks` with `edit` made, as sk1ll-core's `edited`, to show before the Daemon answers. */
export function withEdit<M extends Pick<LibraryMarks, 'favorites' | 'pins'>>(marks: M, { favorite = [], unfavorite = [], pin = [], unpin = [], move_pin }: EditLibrary): M {
  const pins = [...new Set([...marks.pins.filter(id => !unpin.includes(id)), ...pin])];
  if (move_pin && pins.includes(move_pin.id) && move_pin.before !== move_pin.id) {
    pins.splice(pins.indexOf(move_pin.id), 1);
    const to = move_pin.before === null ? -1 : pins.indexOf(move_pin.before);
    pins.splice(to < 0 ? pins.length : to, 0, move_pin.id);
  }
  return { ...marks, favorites: [...new Set([...marks.favorites.filter(id => !unfavorite.includes(id)), ...favorite])], pins };
}
/** Where a pinned item goes one step `up` or down among the pins in `shown`: before which one (null: last). Undefined: nowhere. */
export function pinStep(pins: readonly ItemId[], shown: (id: ItemId) => boolean, id: ItemId, up: boolean): { before: ItemId | null } | undefined {
  const order = pins.filter(pin => pin === id || shown(pin)), from = order.indexOf(id), to = from + (up ? -1 : 1);
  if (from < 0 || to < 0 || to >= order.length) return undefined;
  return { before: up ? order[to] : pins[pins.indexOf(order[to]) + 1] ?? null };
}

/** When an item last changed, in words, and where that comes from. */
export function changedText(changed: ItemChanged | undefined): { text: string; source: string } {
  if (!changed || changed.at === null) return { text: 'Unknown', source: changed?.source === 'draft' ? 'Changed in the Draft, and its files have no time' : 'When this last changed is not known' };
  const sources = { draft: 'From its files in the Draft, which has changes to it', commit: 'From the last commit that changed it', unknown: '' };
  return { text: ago(changed.at), source: sources[changed.source] };
}
