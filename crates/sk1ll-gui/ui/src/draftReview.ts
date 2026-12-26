import { api, errorMessage } from './api';
import { splitItem } from './model';
import type { DraftEntry } from './types';

export interface DraftSnapshotEntry extends DraftEntry { diff: string; diffError?: string }
export interface DraftReview {
  items: string[];
  snapshot: DraftSnapshotEntry[];
  changes: string[];
}
// Capture both byte fingerprints and readable diffs for each review.
export async function loadDraft(): Promise<DraftSnapshotEntry[]> {
  const entries = await api.draft();
  return Promise.all(entries.map(async entry => {
    try { return { ...entry, diff: (await api.diff(entry.item)).diff }; }
    catch (error) { return { ...entry, diff: '', diffError: errorMessage(error) }; }
  }));
}
export function captureReview(snapshot: DraftSnapshotEntry[], items: string[]): DraftReview {
  return { items: [...items], snapshot, changes: [] };
}
export function reviewedItems(review: DraftReview) {
  return review.snapshot.filter(entry => review.items.includes(entry.item)).map(({ item, fingerprint }) => ({ item, fingerprint }));
}
const kinds: Record<string, string> = { skill: 'Skill', rule: 'Rule', other: 'File' };
/** An item's name, with its kind when another of `items` has the same name. */
export function itemLabel(item: string, items: string[]): string {
  const { kind, name } = splitItem(item);
  return items.some(other => other !== item && splitItem(other).name === name) ? `${name} (${kinds[kind] ?? kind})` : name;
}
export const itemLabels = (items: string[]) => items.map(item => itemLabel(item, items)).join(', ');
export function reconcileReview(review: DraftReview, snapshot: DraftSnapshotEntry[]): DraftReview {
  const previous = new Map(review.snapshot.map(entry => [entry.item, entry]));
  const current = new Map(snapshot.map(entry => [entry.item, entry]));
  const changes = [...review.changes];
  for (const item of review.items) {
    const before = previous.get(item), after = current.get(item);
    const signature = (entry: DraftSnapshotEntry | undefined) => entry && JSON.stringify([
      entry.change, [...entry.paths].sort(), entry.fingerprint, entry.diff, entry.diffError,
    ]);
    if (signature(before) === signature(after)) continue;
    const reason = !after ? 'no longer in Draft' : 'Draft content changed';
    const change = `${itemLabel(item, review.items)}: ${reason}`;
    if (!changes.includes(change)) changes.push(change);
  }
  return { ...review, snapshot, changes };
}
export function confirmReview(review: DraftReview): DraftReview {
  const existing = new Set(review.snapshot.map(entry => entry.item));
  return { ...review, items: review.items.filter(item => existing.has(item)), changes: [] };
}
