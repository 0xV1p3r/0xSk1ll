import { applyToggle, cellState, itemNames, type Membership } from './model';
import type { Member } from './machines';
import type { Assignment, CollectionSetting, CollectionView, ItemId, ItemRef, ReportedCollection, ToggleChange } from './types';

/** What decides of `collections`, as `cellState` needs it. */
export const memberships = (collections: readonly (CollectionView | ReportedCollection)[] | undefined): Membership[] =>
  (collections ?? []).map(({ id, name, items }) => ({ id, name, members: new Set(items.map(item => typeof item === 'string' ? item : item.id)) }));
/** Why a Machine can't take a change of its collections, whatever else it allows. */
export const collectionsRefused = ({ local, name, report }: Pick<Member, 'local' | 'name' | 'report'>): string | undefined =>
  local || report?.collections ? undefined : `${name} can't take collection changes: it runs a sk1ll that doesn't know collections, or it can't read them.`;

export const listed = (names: string[]) => names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;
const shortened = (items: ItemRef[]) => listed(items.length > 4 ? [...items.slice(0, 3).map(item => itemNames([item])), `${items.length - 3} more`] : items.map(item => itemNames([item])));
const named = (set: CollectionSetting[]) => `the collection${set.length === 1 ? '' : 's'} ${listed(set.map(c => c.name))}`;
/** Why an item without a toggle is on or off, from the collections set there (those that are on first). */
export function collectionReason(set: CollectionSetting[]): string {
  const on = set.filter(c => c.on), off = set.filter(c => !c.on);
  if (!on.length) return `Off because ${named(off)} ${off.length === 1 ? 'is' : 'are'} off here.`;
  return `On because ${named(on)} ${on.length === 1 ? 'is' : 'are'} on here.${off.length ? ` ${listed(off.map(c => c.name))} ${off.length === 1 ? 'is' : 'are'} off, but one that is on is enough.` : ''}`;
}
/** What an item's own toggle overrules. */
export const overruled = (set: CollectionSetting[]) => set.length === 1 ? `This overrules ${named(set)}, which is ${set[0].on ? 'on' : 'off'} here.`
  : `This overrules the collections ${listed(set.map(c => `${c.name} (${c.on ? 'on' : 'off'})`))}.`;

/** An item that a Machine has, as a member of a collection there. */
export type Present = { id: ItemId; item: ItemRef };
/** The members of a collection that a Machine has, as it knows both: its own working tree, or its last report. */
export function presentMembers(collection: CollectionView, { local, report }: Member): Present[] {
  if (local) return collection.items.flatMap(({ id, item }) => item ? [{ id, item }] : []);
  const ids = report?.collections?.find(c => c.id === collection.id)?.items ?? [];
  return ids.flatMap(id => report?.items.find(item => item.id === id) ?? []).map(({ id, item }) => ({ id, item }));
}
type State = { assignment: Assignment; collections: readonly Membership[] };
/** Which of `items` turn on and off in a Harness from `before` to `after`. */
export function turned(items: Present[], harness: string, before: State, after: State) {
  const enabled = ({ id, item }: Present, state: State) => cellState(state.assignment, harness, item, id, state.collections).enabled;
  const changed = items.filter(item => enabled(item, before) !== enabled(item, after));
  return { on: changed.filter(item => enabled(item, after)).map(({ item }) => item), off: changed.filter(item => !enabled(item, after)).map(({ item }) => item) };
}
export const withChanges = (assignment: Assignment, changes: ToggleChange[]) => changes.reduce(applyToggle, assignment);
/** What that does, to follow a subject: "turns on deploy and pdf". */
export const effect = ({ on, off }: ReturnType<typeof turned>) =>
  listed([on.length && `turns on ${shortened(on)}`, off.length && `turns off ${shortened(off)}`].filter(part => !!part) as string[]) || 'changes nothing';
