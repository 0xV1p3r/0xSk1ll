// The mock Daemon's collections: collections.toml as the last commit and as the Draft have it, and what each Machine reports of them.
import type * as T from '../types';
import { memberships } from '../collections';
import { unifiedDiff } from '../textDiff';

type Stored = { id: string; name: string; description: string | null; items: string[] };
export const collectionsFile = 'other:collections.toml';
const refuse = (message: string) => ({ status: 400, message });
const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name);
const reported = (all: Stored[]): T.ReportedCollection[] => all.map(({ id, name, items }) => ({ id, name, items }));
const toml = (all: Stored[]) => all.length ? `# Collections of the Skills, Imports and Rules in this repo, by Item ID.\n\n${all.map(({ id, name, description, items }) =>
  [`[collections.${id}]`, `name = ${JSON.stringify(name)}`, ...description ? [`description = ${JSON.stringify(description)}`] : [], 'items = [', ...items.map(item => `  ${JSON.stringify(item)},`), ']'].join('\n')).join('\n\n')}\n` : null;

// `collections`: overlapping ones, one member that no item has, an item that overrules its collection, and a linked Machine that knows none.
const seeds: Stored[] = [
  { id: 'id-col-release', name: 'Release work', description: 'What a release needs, from the notes to the rollout.', items: ['id-deploy', 'id-release-notes', 'id-pdf', 'id-gone'] },
  { id: 'id-col-review', name: 'Review', description: null, items: ['id-code-review', 'id-security', 'id-style'] },
  { id: 'id-col-writing', name: 'Writing', description: 'Text for people to read.', items: ['id-release-notes', 'id-style'] },
];
function seed(assignments: Record<string, T.AssignmentSnapshot>, peers: T.PeerView[]) {
  const set = (machine: string, harness: string, collections: Record<string, boolean>) => { assignments[machine].harnesses[harness].collections = collections; };
  set('here', 'claude', { 'id-col-release': true, 'id-col-writing': false });
  set('here', 'codex', { 'id-col-review': true, 'id-col-writing': false });
  set('peer-laptop', 'claude', { 'id-col-release': true });
  for (const peer of peers) {
    if (peer.name === 'build-box') { delete peer.report!.collections; peer.manageable = true; } else if (peer.report) peer.report.collections = reported(seeds);
  }
}

/** `state` is read late: the mock makes some of it after this. `changed`: what the Harnesses get may differ now. */
export function collectionsMock({ scenario, content, peers, assignments, report, state, newId, changed }: {
  scenario: string; content: T.ContentEntry[]; peers: T.PeerView[]; assignments: Record<string, T.AssignmentSnapshot>; report: T.MachineReport;
  state: () => { draft: T.DraftEntry[]; diffs: Record<string, string> }; newId: () => string; changed: () => void;
}) {
  const problem = scenario === 'collections-unreadable' ? 'collections.toml: expected `]` at line 9' : null;
  if (scenario.startsWith('collections')) seed(assignments, peers);
  // One for the relations to be in, set in no Harness.
  const related: Stored[] = [{ id: 'col-release', name: 'Release work', description: null, items: ['id-deploy', 'id-release-notes'] }];
  if (scenario === 'relations') for (const { report } of peers) if (report) report.collections = reported(related);
  // For the Library to filter by and add to, set in no Harness.
  const marked: Stored[] = [{ id: 'col-release', name: 'Release', description: 'What a release needs', items: ['id-deploy', 'id-release-notes'] },
    { id: 'col-review', name: 'Review', description: null, items: ['id-code-review'] }];
  let baseline: Stored[] = scenario === 'collections' ? structuredClone(seeds) : scenario === 'relations' ? related : scenario === 'marks' ? marked : [], all = structuredClone(baseline), edits = 0;
  const present = () => content.filter(entry => entry.type !== 'unmanaged' && entry.draft !== 'deleted');
  const view = ({ items, ...rest }: Stored): T.CollectionView => ({ ...rest, items: items.map((id): T.AssignedItem => ({ id, item: present().find(entry => entry.id === id)?.item ?? null }))
    .sort((a, b) => Number(!a.item) - Number(!b.item) || (a.item ?? a.id).replace(/^\w+:/, '').localeCompare((b.item ?? b.id).replace(/^\w+:/, ''))) });
  const report_ = () => { if (!problem) report.collections = reported(all); };
  const publish = () => {
    const { draft, diffs } = state(), pending = draft.findIndex(entry => entry.item === collectionsFile);
    if (pending >= 0) draft.splice(pending, 1);
    report.drafts = report.drafts.filter(item => item !== collectionsFile);
    const diff = unifiedDiff('collections.toml', toml(baseline), toml(all));
    if (diff) {
      draft.push({ item: collectionsFile, change: baseline.length ? 'modified' : 'added', paths: ['collections.toml'], fingerprint: `collections-${++edits}` });
      report.drafts.push(collectionsFile);
      diffs[collectionsFile] = diff;
    }
    report_(); changed();
  };
  const idOf = (item: string) => {
    const entry = present().find(entry => entry.item === item);
    if (!entry) throw refuse(`no Skill or Rule \`${item}\` in the repo`);
    if (!entry.id) throw refuse(`\`${item}\` has no Item ID yet; a sync gives one to every Skill, Rule and Import in sk1ll.toml`);
    return entry.id;
  };
  const freeName = (text: string, own?: string) => {
    const name = text.trim();
    if (!name || [...name].length > 60) throw refuse(`invalid collection name ${JSON.stringify(name)}: use 1 to 60 characters, without control characters`);
    const other = all.find(c => c.id !== own && c.name.toLowerCase() === name.toLowerCase());
    if (other) throw refuse(`there is a collection named \`${other.name}\` already`);
    return name;
  };
  const find = (id: string) => {
    const found = all.find(c => c.id === id);
    if (!found) throw refuse(`no collection with the ID \`${id}\``);
    return found;
  };
  const replace = (next: Stored) => { all = [...all.filter(c => c.id !== next.id), { ...next, items: [...new Set(next.items)].sort() }].sort(byName); publish(); return view(find(next.id)); };
  const answers: Record<string, (args: Record<string, unknown>) => unknown> = {
    collections: (): T.CollectionsView => ({ collections: all.map(view), problem }),
    create_collection: args => {
      const { name, description, items = [] } = args.request as T.CreateCollection;
      return replace({ id: newId(), name: freeName(name), description: description?.trim() || null, items: items.map(idOf) });
    },
    edit_collection: args => {
      const { id, name, description, add = [], remove = [], remove_ids = [] } = args.request as T.EditCollection;
      const before = find(id), gone = [...remove.map(idOf), ...remove_ids];
      return replace({ id, name: name == null ? before.name : freeName(name, id), description: description == null ? before.description : description.trim() || null,
        items: [...before.items.filter(item => !gone.includes(item)), ...add.map(idOf)] });
    },
    delete_collection: args => { const { id } = find(args.id as string); all = all.filter(c => c.id !== id); publish(); },
  };
  report_();
  return {
    /** A Machine's collections: this one's as the Draft has them, a linked one's as it reports them. */
    of: (machine: string) => memberships(machine === 'here' ? all : peers.find(peer => peer.id === machine)?.report?.collections),
    /** The Draft of the file was committed, which linked Machines get at once, or discarded. */
    settle: (committed: boolean) => {
      if (committed) { baseline = all; for (const { link, report } of peers) if (link === 'connected' && report?.collections) report.collections = reported(all); }
      else { all = baseline; report_(); }
      changed();
    },
    answer: (cmd: string, args: Record<string, unknown>) => new Promise<unknown>(resolve => {
      if (problem && cmd !== 'collections') throw refuse(problem);
      resolve(answers[cmd](args));
    }),
  };
}
