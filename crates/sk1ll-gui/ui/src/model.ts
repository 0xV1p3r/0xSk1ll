import type { Assignment, StatusView, CachedAssignmentSnapshot, HarnessAssignment, ItemId, ItemRef, ItemView, MachineReport, MachineStatus, PullResult, PushResult, ToggleChange } from './types';

export const statusLabels: Record<MachineStatus, string> = {
  blocked: 'Blocked', diverged: 'Diverged', conflict: 'Conflict', behind: 'Behind', drafting: 'Drafting', in_sync: 'In sync',
};
export const statusHints: Record<MachineStatus, string> = {
  blocked: "An update changes the same items as this Machine's Draft. Choose a version of each to continue.",
  diverged: "This Machine and another one, or the backup, each have commits the other doesn't. Merge them on one Machine.",
  conflict: 'A Skill or Rule was changed directly in a Harness. Choose which version to keep.',
  behind: "Newer commits are available that aren't applied here yet.",
  drafting: 'There are changes that are not committed yet.',
  in_sync: 'Nothing is waiting to be committed, applied or decided.',
};
export const statusTone: Record<MachineStatus, 'destructive' | 'warning' | 'info' | 'success' | 'drafting'> = {
  blocked: 'destructive', diverged: 'warning', conflict: 'warning', behind: 'info', drafting: 'drafting', in_sync: 'success',
};
export const plural = (count: number, one: string, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;
export function pullToast(result: PullResult) {
  if (result.state === 'diverged') return { title: 'Nothing was pulled', description: "The backup and this Machine have diverged: each has commits the other doesn't. Review and merge them." };
  if (result.state !== 'blocked') return { title: result.state === 'up_to_date' ? 'Already up to date' : 'Pull complete' };
  const description = result.items.length ? `The update also changes ${itemNames(result.items)}, which this Machine changed too. Choose a version in Draft.`
    : result.pending ? 'An interrupted pull still needs to finish.' : "The update clashes with this Machine's Draft.";
  return { title: 'Pull blocked', description };
}
/** A push that had nothing to send succeeded too. */
export const pushToast = (result: PushResult) => ({ title: result.pushed ? 'Push complete' : 'Nothing to push' });
// Shared vocabulary so every screen names the same things the same way.
export const terms = { explicit: 'Set here', followed: 'Follows a collection', inherited: 'Uses default', search: 'Search Skills and Rules' } as const;
// The most severe status a report has, as the Daemon's `headline`.
export function headline(report: MachineReport): MachineStatus {
  return report.blocked || report.pull_pending ? 'blocked' : report.diverged ? 'diverged' : report.conflicts.length ? 'conflict' : report.behind ? 'behind'
    : report.drafts.length ? 'drafting' : 'in_sync';
}
// A Harness's entry, or what it has without one (as the Daemon's `Assignment::harness`).
export function harnessOf(assignment: Assignment, harness: string): HarnessAssignment {
  return own(assignment.harnesses, harness) ?? uniformHarness(assignment.new_harnesses_default);
}
export function uniformHarness(enabled: boolean): HarnessAssignment {
  return { new_skills_default: enabled, new_rules_default: enabled, skills: {}, rules: {} };
}
export function splitItem(item: ItemRef): { kind: string; name: string } {
  const at = item.indexOf(':');
  return at < 0 ? { kind: item, name: item } : { kind: item.slice(0, at), name: item.slice(at + 1) };
}
// Item IDs as people read them: `skill:pdf` → `pdf`. Commands keep the full ID.
export const itemNames = (items: ItemRef[]) => items.map(item => splitItem(item).name).join(', ');
export type DecidedBy = 'toggle' | 'collection' | 'default';
/** What of a collection decides whether its members are on. */
export type Membership = { id: ItemId; name: string; members: ReadonlySet<ItemId> };
/** Whether an item is on in a Harness and why, as the Daemon's `Collections::resolve`: its own toggle, else the collections it is in that are set there (on if any is), else the default.
 *  `collections`: that Machine's. `setBy`: those that are set there, on first, also when its own toggle overrules them. */
export function cellState(assignment: Assignment, harness: string, item: ItemRef, id: ItemId | null | undefined, collections: readonly Membership[] = []) {
  const h = harnessOf(assignment, harness);
  const { kind } = splitItem(item);
  const items = kind === 'skill' ? h.skills : h.rules;
  const set = h.collections ?? {};
  const setBy = id == null ? [] : collections.filter(c => Object.hasOwn(set, c.id) && c.members.has(id))
    .map(c => ({ id: c.id, name: c.name, on: set[c.id] })).sort((a, b) => Number(b.on) - Number(a.on));
  const explicit = id != null && Object.hasOwn(items, id);
  const by: DecidedBy = explicit ? 'toggle' : setBy.length ? 'collection' : 'default';
  const enabled = explicit ? items[id!] : setBy.length ? setBy[0].on : kind === 'skill' ? h.new_skills_default : h.new_rules_default;
  return { explicit, enabled, by, setBy };
}
export function applyToggle(assignment: Assignment, change: ToggleChange): Assignment {
  const next = structuredClone(assignment);
  const h = next.harnesses[change.harness] ??= uniformHarness(next.new_harnesses_default);
  // Default changes are rendered only after the Daemon materializes existing items.
  if ((change.kind === 'skill' || change.kind === 'rule' || change.kind === 'collection') && change.item_id !== undefined) {
    const map = change.kind === 'skill' ? h.skills : change.kind === 'rule' ? h.rules : h.collections ??= {};
    if (change.enabled === null) delete map[change.item_id];
    else Object.defineProperty(map, change.item_id, { value: change.enabled, writable: true, enumerable: true, configurable: true });
  }
  return next;
}
export const shortSha = (sha: string | null | undefined) => sha?.slice(0, 8) ?? 'None';
export const time = (seconds: number | null) => seconds === null ? 'Never' : new Date(seconds * 1000).toLocaleString();

// Machine ids are data: `constructor` or `__proto__` must not read or write the object's prototype.
export const own = <T,>(record: Record<string, T>, key: string): T | undefined => Object.hasOwn(record, key) ? record[key] : undefined;
// Every Machine's Assignment as shown, by the Machine's key (see `Member`). A reply that crossed a write is older: the higher revision stays.
export function mergeAssignments<S extends CachedAssignmentSnapshot>(current: Record<string, S>, incoming: Record<string, S>): Record<string, S> {
  return Object.fromEntries(Object.entries(incoming).map(([machine, snapshot]) => {
    const cached = own(current, machine);
    return [machine, cached && cached.revision > snapshot.revision ? cached : snapshot];
  }));
}
export function itemStateLabel(item: Pick<ItemView, 'in_baseline' | 'unpushed'>): string | undefined {
  return item.unpushed ? 'Not backed up' : !item.in_baseline ? 'Draft only' : undefined;
}
const searchable = (text: string) => text.toLowerCase().replace(/[\s_-]+/g, ' ').trim();
const matchTier = (text: string, query: string) => text === query ? 4 : text.startsWith(query) ? 3
  : !text.includes(query) ? 0 : new RegExp(`[^\\p{L}\\p{N}]${query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`, 'u').test(text) ? 2 : 1;
/** How well `fields` match a search: 0 is no match, higher is better, and an empty search matches everything alike.
 *  Every word must occur in some field; the first field (the name) outweighs all others. */
export function searchScore(query: string, ...fields: (string | null | undefined)[]): number {
  const wanted = searchable(query);
  if (!wanted) return 1;
  const texts = fields.map(field => searchable(field ?? ''));
  const best = (part: string) => Math.max(0, ...texts.map((text, i) => matchTier(text, part) * (i ? 1 / i : 10)));
  const words = wanted.split(' ').map(best);
  return words.includes(0) ? 0 : best(wanted) + words.reduce((sum, score) => sum + score, 0) / words.length;
}
const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });
export function ago(seconds: number | null, now = Date.now() / 1000): string {
  if (seconds === null) return 'Never';
  const delta = seconds - now;
  for (const [unit, size] of [['day', 86400], ['hour', 3600], ['minute', 60]] as const) {
    if (Math.abs(delta) >= size) return relative.format(Math.round(delta / size), unit);
  }
  return Math.abs(delta) < 10 ? 'Just now' : relative.format(Math.round(delta), 'second');
}

type Release = { core: number[]; pre: string[] | null };
function parseRelease(value: string | null | undefined): Release | null {
  // `0.2.0`, `0.2.0-rc.1`, or the Daemon's `0.2.0 (abc1234567)`.
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\s|$)/.exec(value?.trim() ?? '');
  return match ? { core: match.slice(1, 4).map(Number), pre: match[4]?.split('.') ?? null } : null;
}
const numeric = (part: string) => /^\d+$/.test(part);
// Orders two releases (negative: `a` is older); a pre-release comes before its release. `null`: not both releases.
export function releaseOrder(a: string | null | undefined, b: string | null | undefined): number | null {
  const x = parseRelease(a), y = parseRelease(b);
  if (!x || !y) return null;
  for (let i = 0; i < 3; i++) if (x.core[i] !== y.core[i]) return x.core[i] - y.core[i];
  if (!x.pre || !y.pre) return x.pre ? -1 : y.pre ? 1 : 0;
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i], q = y.pre[i];
    if (p === undefined || q === undefined) return p === undefined ? -1 : 1;
    if (p === q) continue;
    if (numeric(p) && numeric(q)) return Number(p) - Number(q);
    if (numeric(p) !== numeric(q)) return numeric(p) ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return 0;
}
// The release part of a version, without the Daemon's `(commit)`.
export const releaseOf = (value: string | null | undefined) => /^\S+/.exec(value?.trim() ?? '')?.[0] ?? '';
// Set when the Daemon is older than this app: an update it wasn't restarted into yet.
export function olderDaemon(status: Pick<StatusView, 'version'>, app: string): string | null {
  const daemon = releaseOf(status.version);
  return (releaseOrder(daemon, app) ?? 0) < 0 ? daemon : null;
}
