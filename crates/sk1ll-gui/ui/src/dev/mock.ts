// Development-only fake Daemon for rendering the GUI in a plain browser (`?mock=<scenario>`), and the backend of
// the UI flow tests (`src/flows`), which drive the real App against it.
import { mockIPC } from '@tauri-apps/api/mocks';
import type * as T from '../types';
import { assignmentHistoryMock } from './assignmentHistoryMock';
import { collectionsFile, collectionsMock } from './collectionsMock';
import { historyMock } from './historyMock';
import { libraryAnswer, newLibraryMock, type LibraryMock } from './libraryMock';
import { cellState, harnessOf, own, uniformHarness, type Membership } from '../model';
import { activityMock } from './activityMock';
import { portableMock } from './portableMock';
import { relationsMock, relationTexts, type RelationsState } from './relationsMock';
import { recoveryAnswer, recoveryScenario, type RecoveryMock } from './recoveryMock';

export interface MockOptions {
  // Multiplies every simulated Daemon latency; tests pass 0.
  latency?: number;
  // A newer app release; without it the build can't update itself.
  update?: T.AvailableUpdate;
}
type Args = Record<string, unknown>;
// What a test can see and change of the fake Daemon while the App runs against it.
export interface MockDaemon {
  status: T.StatusView; peers: T.PeersView; items: T.ItemView[]; content: T.ContentEntry[];
  // This Machine's under `here`, a linked one's under its identity.
  assignments: Record<string, T.AssignmentSnapshot>; draft: T.DraftEntry[]; diffs: Record<string, string>;
  conflicts: T.ConflictView[]; recovered: T.ConflictView[]; imports: T.ImportsView & { imports: T.ImportEntry[] };
  setupHarnesses: T.HarnessChoice[];
  // This Machine's favorites, pins and saved searches.
  library: LibraryMock;
  // Config folders the app's environment points at (CLAUDE_CONFIG_DIR, ...); each is offered until a Harness has its name.
  harnessCandidates: T.HarnessCandidate[];
  // What the system folder chooser returns next; null: it was closed.
  pickedFolder: string | null;
  // What answers at an SSH destination, and how the two histories compare while one is diverged.
  found: T.FoundMachine; tailnet: T.TailnetView; merge: T.MergePreview;
  // What the items declare they need.
  relations: RelationsState;
  // Whether the Daemon answers, and whether the next sync would change anything.
  running: boolean; syncPending: boolean;
  // Every command the App sent, in order, without the event plugin's.
  calls: { cmd: string; args: Args }[];
  // The arguments of each call of one command.
  sent(cmd: string): Args[];
  // Answers `cmd` with `handler` instead (until `restore(cmd)`); return `undefined` to fall through to the mock.
  override(cmd: string, handler: (args: Args) => unknown): void;
  restore(cmd: string): void;
}

const now = Math.floor(Date.now() / 1000);
// Reported Harnesses, each the preset of its name.
const reported = (...names: string[]) => names.map(name => ({ name, kind: name }));
const report = (overrides: Partial<T.MachineReport> = {}): T.MachineReport => ({
  items: [], collections: [], inventory_complete: true, baseline: '9f3c2a17d4e1', drafts: [], unpushed: [], conflicts: [], harnesses: reported('claude', 'codex'),
  blocked: false, clashes: [], behind: false, diverged: false, ...overrides,
});
const harness = (skills: Record<string, boolean> = {}, rules: Record<string, boolean> = {}): T.HarnessAssignment =>
  ({ new_skills_default: true, new_rules_default: false, skills, rules });
// One change, as the engine's `Assignment::apply` makes it: from what the Harness has (without an entry, the
// Assignment's `new_harnesses_default`), nothing if it sets what is there, and a changed default first gives
// `existing` items of its kind without a toggle the earlier default, unless they follow a collection. Returns the earlier value; `undefined`: a no-op.
function applyChange(assignment: T.Assignment, change: T.ToggleChange, existing: Pick<T.ItemView, 'item' | 'id'>[], collections: Membership[]): { before: boolean | null } | undefined {
  const { harness, kind, item_id: id, enabled } = change;
  if (kind === 'collection') {
    const before = own(own(assignment.harnesses, harness)?.collections ?? {}, id!) ?? null;
    if (before === enabled) return undefined;
    const h = assignment.harnesses[harness] ??= uniformHarness(assignment.new_harnesses_default), set = h.collections ??= {};
    if (enabled === null) delete set[id!]; else set[id!] = enabled;
    if (!Object.keys(set).length) delete h.collections;
    return { before };
  }
  const toggles = kind === 'skill' || kind === 'new_skills_default' ? 'skills' : 'rules';
  const before = kind === 'skill' || kind === 'rule' ? own(own(assignment.harnesses, harness)?.[toggles] ?? {}, id!) ?? null
    : harnessOf(assignment, harness)[kind];
  if (before === enabled) return undefined;
  const h = assignment.harnesses[harness] ??= uniformHarness(assignment.new_harnesses_default);
  if (kind === 'skill' || kind === 'rule') {
    if (enabled === null) delete h[toggles][id!]; else h[toggles][id!] = enabled;
  } else {
    const follows = ({ item, id }: typeof existing[number]) => cellState(assignment, harness, item, id, collections).by === 'default';
    for (const item of existing) {
      if (item.id != null && item.item.startsWith(`${toggles.slice(0, -1)}:`) && follows(item)) h[toggles][item.id] = before!;
    }
    h[kind] = !!enabled;
  }
  return { before };
}

export function installMock(scenario: string, options: MockOptions = {}): MockDaemon {
  const firstRun = scenario === 'first-run';
  const alone = firstRun || scenario === 'alone' || scenario === 'backup' || scenario === 'review';
  const empty = scenario === 'empty' || firstRun;
  const diverged = scenario === 'diverged';
  const backedUp = !alone || scenario === 'backup' || scenario === 'review';
  const local = report({ drafts: empty ? [] : ['skill:release-notes', 'rule:style'], unpushed: empty || !backedUp ? [] : ['skill:release-notes'],
    conflicts: empty ? [] : [{ item: 'skill:code-review', harness: 'codex' }], diverged });
  const status: T.StatusView = {
    repo_ready: !firstRun, machine_id: 'workstation', repo: '/home/dev/.local/share/sk1ll/repo',
    headline: empty ? 'in_sync' : diverged ? 'diverged' : 'conflict',
    backup: backedUp ? { url: 'git@github.com:dev/skills.git', automatic: !alone && scenario !== 'backup-auth', on_commit: scenario === 'backup-auth', authorization_required: scenario === 'backup-auth', state: empty ? 'current' : 'pending', confirmed: { commit: '8e2b1f06c3d95a47', at: now - 5400 } } : null,
    divergences: diverged ? [{ source: 'peer-laptop', name: 'laptop', commit: '1b2c3d4e5f60' }] : [],
    review_harnesses: scenario === 'review', last_error: null, assignment_revision: 42, report: local, draft_commit_complete: false,
  };
  const peerView = (name: string, more: Partial<T.PeerView>): T.PeerView => ({ id: `peer-${name}`, name, link: 'connected',
    destinations: [{ destination: `dev@${name}`, in_use: !more.link || more.link === 'connected', own_key: false, problem: more.problem }],
    last_contact: now - 4, may_manage: false, manageable: true, sync: 'same', ...more });
  let keyInstalled = false;
  const hostKey: T.HostKey = { host: 'nas.tail1234.ts.net (100.64.0.9)', kind: 'ED25519', fingerprint: 'SHA256:uNiVztksCsDhcc0u9e8BrRJLT3vYtYKlQcV2zZ8bT5Q', known_as: [] };
  const noRoute = (host: string): T.PeerProblem => ({ step: 'reach', message: `ssh: connect to host ${host} port 22: No route to host`, lasting: false });
  const tailscaleCheck: T.PeerProblem = { step: 'login', lasting: true, message: `Tailscale SSH wants its user to sign in again, which a daemon can't do. Use the action "accept" for this Machine in the tailnet's SSH policy instead of "check"` };
  const elsewhere: T.PeerProblem = { step: 'machine', lasting: true, message: 'another Machine answers at dev@homelab.lan: printer (peer-printer), not homelab (peer-homelab). If that is intended, take this destination from the link and add that Machine' };
  const listens = scenario === 'unlinked';
  const peers: T.PeersView = { machine: { id: 'peer-workstation', name: 'workstation' }, ...listens && { listener: { address: '100.64.0.4:47600' } },
    requests: scenario === 'request' ? [{ id: 'request-tablet', machine: { id: 'peer-tablet', name: 'tablet' }, code: '482 913', at: now - 20, brings_repo: false }] : [],
    peers: alone ? [] : [
      peerView('laptop', { may_manage: true, destinations: listens ? [
        { destination: 'sk1ll://100.64.0.2:47600', in_use: true, own_key: false }, { destination: 'dev@laptop.tail1234.ts.net', in_use: false, own_key: false }] : [
        { destination: 'dev@laptop.lan', in_use: false, own_key: false, problem: noRoute('laptop.lan') }, { destination: 'dev@laptop.tail1234.ts.net', in_use: true, own_key: false }], sync: diverged ? 'diverged' : 'behind',
        report: report({ baseline: '1b2c3d4e5f60', harnesses: reported('claude') }) }),
      peerView('build-box', { destinations: [], manageable: false, last_contact: now - 12,
        report: report({ blocked: true, clashes: ['skill:deploy'], drafts: ['skill:deploy'] }) }),
      peerView('ci-runner', { link: 'offline', last_contact: now - 7200, problem: noRoute('ci-runner'),
        report: report({ harnesses: reported('codex') }) }),
      // What only a user can settle: a login Tailscale SSH holds up, and two links that are over.
      ...scenario === 'unlinked' ? [
        peerView('homelab', { link: 'offline', last_contact: now - 90000, problem: noRoute('homelab.lan'), sync: 'unknown', destinations: [
          { destination: 'dev@homelab.lan', in_use: false, own_key: false, problem: noRoute('homelab.lan') }, { destination: 'dev@homelab', in_use: false, own_key: false, problem: tailscaleCheck }] }),
        peerView('tablet', { link: 'declined', last_contact: undefined, manageable: false, sync: 'unknown' }),
        peerView('old-laptop', { link: 'removed', last_contact: now - 260000, manageable: false, sync: 'unknown' }),
      ] : [],
    ] };
  if (scenario === 'empty') peers.peers.length = 1;
  const items: T.ItemView[] = empty ? [] : [
    { item: 'skill:code-review', id: 'id-code-review', in_baseline: true, draft: null, unpushed: false, description: 'Reviews a diff for correctness bugs and suggests fixes.' },
    { item: 'skill:deploy', id: 'id-deploy', in_baseline: true, draft: null, unpushed: false, description: 'Builds and ships the server container.' },
    { item: 'skill:release-notes', id: 'id-release-notes', in_baseline: false, draft: 'added', unpushed: true, description: 'Drafts release notes from merged pull requests.' },
    { item: 'rule:style', id: 'id-style', in_baseline: true, draft: 'modified', unpushed: false, description: 'House code style rules shared by every Harness.' },
    { item: 'rule:security', id: 'id-security', in_baseline: true, draft: null, unpushed: false, description: null },
  ];
  const itemTags: Record<string, string[]> = { 'skill:code-review': ['git', 'quality', 'review', 'security'], 'skill:deploy': ['docker', 'ops'],
    'skill:release-notes': ['git', 'writing'], 'rule:style': ['quality'], 'skill:pdf': ['documents'] };
  let nextId = 0;
  const newId = () => `new-${++nextId}`;
  const content: T.ContentEntry[] = empty ? [] : [
    ...items.map((item): T.ContentEntry => {
      const [kind, name] = item.item.split(':');
      return { name, item: item.item, id: item.id, type: kind === 'rule' ? 'rule' : 'personal', description: item.description,
        draft: item.draft, in_baseline: item.in_baseline, path: `${status.repo}/${kind === 'rule' ? `instructions/${name}.md` : `personal/${name}`}`,
        enabled_harnesses: ['claude', 'codex'], clashes_with_repo: false, tags: itemTags[item.item] ?? [], variants: [] };
    }),
    { name: 'pdf', item: 'skill:pdf', id: 'id-pdf', type: 'import', description: 'Work with PDFs.', draft: null, in_baseline: true,
      path: `${status.repo}/imported/pdf`, enabled_harnesses: ['claude'], clashes_with_repo: false, tags: itemTags['skill:pdf'], variants: [] },
    { name: 'notes', item: null, id: null, type: 'unmanaged', description: 'Collect notes.', draft: null, in_baseline: false,
      path: null, enabled_harnesses: [], clashes_with_repo: false, tags: [], variants: [
        { hash: 'sha256:one', description: 'Collect notes.', locations: [{ harness: 'claude', path: '/home/dev/.claude/skills/notes' }] },
        { hash: 'sha256:two', description: 'Collect detailed notes.', locations: [{ harness: 'codex', path: '/home/dev/.codex/skills/notes' }] },
      ] },
  ];
  let preferredEditor = 'code';
  const assignments: Record<string, T.AssignmentSnapshot> = {
    here: { revision: 42, new_harnesses_default: true, harnesses: { claude: harness({ 'id-deploy': false, 'id-old-skill': true }, { 'id-style': true }), codex: harness({}, { 'id-security': true }) } },
    'peer-laptop': { revision: 17, new_harnesses_default: true, harnesses: { claude: harness({ 'id-code-review': true }) } },
    'peer-ci-runner': { revision: 9, new_harnesses_default: true, harnesses: { codex: harness({}, {}) } },
    'peer-build-box': { revision: 5, new_harnesses_default: true, harnesses: { claude: harness(), codex: harness() } },
  };
  // A linked Machine's Assignment is what it last sent.
  for (const peer of peers.peers) peer.assignment = assignments[peer.id];
  // The matrix lists Imports too; the other scenarios leave this one to the Library.
  if (scenario.startsWith('collections')) items.push({ item: 'skill:pdf', id: 'id-pdf', in_baseline: true, draft: null, unpushed: false, description: 'Work with PDFs.' });
  const collections = collectionsMock({ scenario, content, peers: peers.peers, assignments, report: local, newId, state: () => ({ draft, diffs }), changed: () => members().forEach(syncPlacements) });
  const members = () => [{ id: 'here', report: local as T.MachineReport | undefined, connected: true }, ...peers.peers.map(peer => ({ id: peer.id, report: peer.report, connected: peer.link === 'connected' }))];
  function syncPlacements(machine: Pick<ReturnType<typeof members>[number], 'id' | 'report'>) {
    const report = machine.report;
    if (!report) return;
    for (const entry of report.items) {
      const enabled = report.harnesses.map(h => h.name).filter(h => cellState(assignments[machine.id], h, entry.item, entry.id, collections.of(machine.id)).enabled);
      entry.placed_in = enabled.filter(h => !report.conflicts.some(c => c.item === entry.item && c.harness === h));
      const skill = report === local && content.find(c => c.id === entry.id);
      if (skill) skill.enabled_harnesses = enabled;
    }
  }
  function assignmentChanged(id: string) {
    assignments[id].revision++;
    if (id === 'here') { status.assignment_revision = assignments[id].revision; assignmentHistory.record(); }
    const machine = members().find(m => m.id === id);
    if (machine?.connected) syncPlacements(machine);
  }
  for (const machine of members()) {
    if (!machine.report) continue;
    machine.report.items = items.flatMap(({ item, id, in_baseline }) =>
      id && (in_baseline || machine.report === local) ? [{ item, id }] : []);
    syncPlacements(machine);
  }
  const theirs = (subject: string, commit: string, at: number, changed: string[]): T.CommitInfo => ({ id: commit, subject, author: 'laptop', at, items: changed });
  const merge: T.MergePreview = { ours: '9f3c2a17d4e1', theirs: '1b2c3d4e5f60', base: '55aa00112233',
    our_commits: [{ ...theirs('Ask for one comment per finding', '9f3c2a17d4e1', now - 3000, ['skill:code-review']), author: 'workstation' }],
    their_commits: [theirs('Review tests first', '1b2c3d4e5f60', now - 2400, ['skill:code-review']), theirs('Add a rollback step', '0a9b8c7d6e5f', now - 4000, ['skill:deploy'])],
    incoming: ['skill:code-review', 'skill:deploy'], draft_clashes: [],
    overlaps: [{ path: 'personal/code-review/SKILL.md', item: 'skill:code-review', binary: false,
      ours: '# Code review\n\nRead the diff.\nLeave one comment per finding.\n', theirs: '# Code review\n\nRead the diff.\nStart with the tests.\n',
      merged: '# Code review\n\nRead the diff.\n<<<<<<< ours\nLeave one comment per finding.\n=======\nStart with the tests.\n>>>>>>> theirs\n' }] };
  const found: T.FoundMachine = { machine: { id: 'peer-desktop', name: 'desktop' }, version: '0.5.0', brings_repo: firstRun, takes_repo: false, linked: false };
  const node = (name: string, more: Partial<T.TailnetMachine> = {}): T.TailnetMachine => ({ name, destination: `${name}.tail1234.ts.net`, online: true, tailscale_ssh: false, ...more });
  const tailnet: T.TailnetView = { state: 'up', machines: [node('desktop'), ...alone ? [] : [node('laptop', { peer: 'peer-laptop' })],
    node('nas', { tailscale_ssh: true }), node('attic', { online: false })] };
  const draft: T.DraftEntry[] = empty ? [] : [
    { item: 'skill:release-notes', change: 'added', paths: ['skills/release-notes/SKILL.md'], fingerprint: 'a1' },
    { item: 'rule:style', change: 'modified', paths: ['rules/style.md'], fingerprint: 'b2' },
  ];
  const quotedPath = String.raw`"bad\377.txt"`;
  if (scenario === 'unusual-draft-paths') {
    draft.push({ item: `other:${quotedPath}`, change: 'added', paths: [quotedPath], fingerprint: 'quoted-path' });
    draft.push({ item: 'other:nested', change: 'added', paths: ['nested'], fingerprint: 'nested-repo' });
    local.drafts.push(`other:${quotedPath}`, 'other:nested');
  }
  const diffs: Record<string, string> = {
    [`other:${quotedPath}`]: '@@ -0,0 +1 @@\n+Draft file',
    'skill:release-notes': '@@ -0,0 +1,6 @@\n+---\n+name: release-notes\n+description: Drafts release notes from merged pull requests.\n+---\n+\n+Group changes by area and link each pull request.',
    'rule:style': '@@ -3,4 +3,5 @@\n Prefer small functions.\n-Use tabs for indentation.\n+Use two spaces for indentation.\n+Wrap lines at 120 columns.\n Name things for what they do.',
  };
  const conflicts: T.ConflictView[] = empty ? [] : [
    { harness: 'codex', name: 'code-review', conflict_kind: 'skill', items: ['skill:code-review'], dest: '/home/dev/.codex/skills/code-review',
      reason: 'SKILL.md was edited in the Harness after the last sync.', adoptable: true, detected_at: now - 60 * 25 },
  ];
  if (scenario === 'same-name-conflicts') {
    conflicts.push({ harness: 'codex', name: 'code-review', conflict_kind: 'rule', items: ['rule:code-review'],
      dest: '/home/dev/.codex/rules/code-review.md', reason: 'Rule edited in the Harness.', adoptable: true });
    local.conflicts.push({ item: 'rule:code-review', harness: 'codex' });
  }
  const recovered: T.ConflictView[] = empty ? [] : [
    { kind: 'displaced', id: 'd-1', harness: 'claude', name: 'notes', items: [], dest: '/home/dev/.claude/skills/notes',
      path: '/home/dev/.local/share/sk1ll/recovered/d-1', displaced_at: now - 3600 * 5, reason: 'Unmanaged directory replaced by an assigned Skill.', adoptable: true,
      source: 'harness', state: 'unchanged' },
  ];
  // What a changed default gives an explicit toggle on a Machine: what that Machine knows, so its last report too.
  const existingFor = (machine: string): Pick<T.ItemView, 'item' | 'id'>[] =>
    [...items.filter(item => item.in_baseline), ...members().find(m => m.id === machine)?.report?.items ?? []];
  const change = (machine: string, { changes, replace = {}, expected }: T.AssignmentChanges) => {
    const snapshot = assignments[machine];
    if (expected && expected.revision !== snapshot.revision)
      return Promise.reject({ status: 409, message: `the Assignment changed since revision ${expected.revision} (now ${snapshot.revision}); reload it` });
    const existing = existingFor(machine);
    let altered = false;
    for (const [name, next] of Object.entries(replace)) {
      altered ||= JSON.stringify(own(snapshot.harnesses, name)) !== JSON.stringify(next);
      snapshot.harnesses[name] = structuredClone(next);
    }
    for (const one of changes) altered = applyChange(snapshot, one, existing, collections.of(machine)) !== undefined || altered;
    if (altered) assignmentChanged(machine);
    const { revision, ...assignment } = snapshot;
    return delay({ revision, assignment } satisfies T.AssignmentUpdate, 400);
  };
  const harnesses: T.HarnessView[] = [
    { name: 'claude', origin: 'detected', harness: { kind: 'claude', home: '~/.claude', skills: '~/.claude/skills', instructions: '~/.claude/CLAUDE.md', instructions_format: 'block', mode: 'symlink' } },
    { name: 'codex', origin: 'machine.toml', harness: { kind: 'codex', home: '~/.codex', skills: '~/.codex/skills', instructions: '~/.codex/AGENTS.md', instructions_format: 'block', mode: 'copy' } },
  ];
  const imports: T.ImportsView & { imports: T.ImportEntry[] } = { imports: empty ? [] : [{ name: 'pdf', source: 'github:example/skills', ref: 'main', path: 'skills/pdf', locked: '4e5f6a7b8c9d', state: scenario === 'imports-modified' ? 'modified' : 'clean' }, { name: 'anthropic-skills', source: 'https://github.com/anthropics/skills', ref: 'main', path: '', locked: '4e5f6a7b8c9d', state: 'clean' }, { name: 'internal-skills', source: 'github:example/internal-skills', ref: 'main', path: '', locked: '123456789abc', state: 'clean' }], checked_at: now - 900, errors: empty ? [] : [{ name: 'internal-skills', message: 'git fetch failed: repository not found' }],
    updates: empty ? [] : [{ name: 'anthropic-skills', source: 'https://github.com/anthropics/skills', ref: 'main', locked: '4e5f6a7b8c9d', upstream: 'c0ffee123456' }] };
  const setupHarnesses: T.HarnessChoice[] = [
    { name: 'claude', installed: true, enabled: true, preset: true, configured: false, harness: harnesses[0].harness },
    { name: 'codex', installed: true, enabled: true, preset: true, configured: true, harness: harnesses[1].harness },
    { name: 'gemini', installed: false, enabled: false, preset: true, configured: false, harness: { kind: 'gemini', home: '~/.gemini', skills: '~/.gemini/skills', instructions: '~/.gemini/GEMINI.md', instructions_format: 'block', mode: 'symlink' } },
    { name: 'kiro', installed: true, enabled: false, preset: true, configured: false, available: true, harness: { kind: 'kiro', home: '~/.kiro', skills: '~/.kiro/skills', instructions: '~/.kiro/steering', instructions_format: 'rules', mode: 'copy' } },
  ];
  const harnessCandidates: T.HarnessCandidate[] = [];
  const machineConfig = '/home/dev/.config/sk1ll/machine.toml';
  let notificationsEnabled = true;
  // As sk1ll-core names a preset instance: the folder's name without leading dots, lowercased, other characters as
  // `-`; else (empty, a preset's name, or taken) `<kind>-2`, `<kind>-3`…
  const presetNames = ['claude', 'codex', 'opencode', 'gemini', 'copilot', 'cursor', 'amp', 'kiro', 'cline', 'roo'];
  const instanceName = (home: string, kind: string) => {
    const taken = [...presetNames, ...setupHarnesses.map(h => h.name)];
    const base = (home.split('/').pop() ?? '').replace(/^\.+/, '').toLowerCase();
    const name = [...base].map(c => /[a-z0-9_]/.test(c) ? c : '-').join('').replace(/^[^a-z0-9]+/, '').slice(0, 64);
    if (name && !taken.includes(name)) return name;
    for (let n = 2; ; n++) if (!taken.includes(`${kind}-${n}`)) return `${kind}-${n}`;
  };
  // Each preset's own layout under its home (skills, instructions), as sk1ll-core declares it.
  const presetLayout: Record<string, [string | null, string | null]> = {
    claude: ['skills', 'rules'], codex: ['skills', 'AGENTS.md'], opencode: ['skill', 'AGENTS.md'], gemini: ['skills', 'GEMINI.md'],
    copilot: ['skills', 'copilot-instructions.md'], cursor: ['skills', null], amp: ['skills', 'AGENTS.md'], kiro: ['skills', 'steering'],
    cline: ['skills', null], roo: ['skills', null],
  };
  // The presets whose instructions are a rules directory; the others' are a block file.
  const rulesPresets = ['claude', 'kiro'];
  // Where a path leads, as sync expands it (the mock's home is /home/dev), lexically: `~/x` and `/home/dev/x` are one.
  const expanded = (path: string) => (path.startsWith('~/') ? `/home/dev/${path.slice(2)}` : path).split('/')
    .filter((part, i) => i === 0 || (part !== '' && part !== '.')).join('/');
  // As the Daemon derives a new instance: from the preset as this Machine has it (the mock's presets are its own
  // Harnesses), a path inside the preset's home moved to `home`; one outside it, or none, the preset's own layout
  // there. The mode carries over, and the format of moved instructions; fallen-back ones take the preset's format.
  const instanceOf = (kind: string, home: string): T.HarnessView['harness'] | undefined => {
    const own = setupHarnesses.find(h => h.name === kind && h.preset)?.harness;
    const layout = presetLayout[kind];
    if (!own || !layout) return undefined;
    const from = own.home ? expanded(own.home) : '';
    const inside = (path: string | null) => {
      const at = path && expanded(path);
      return at && from && (at === from || at.startsWith(`${from}/`)) ? home.replace(/\/+$/, '') + at.slice(from.length) : null;
    };
    const skills = inside(own.skills);
    const instructions = inside(own.instructions);
    const instructions_format = instructions ? own.instructions_format : rulesPresets.includes(kind) ? 'rules' : 'block';
    return { ...own, kind, home, skills: skills ?? (layout[0] && `${home}/${layout[0]}`), instructions: instructions ?? (layout[1] && `${home}/${layout[1]}`), instructions_format };
  };
  // What a change sets the Harness to, as the Daemon derives an `add` from the preset and the settings given.
  const changed = (change: T.HarnessChange): T.HarnessView['harness'] | undefined => {
    if (change.op === 'set') return change.harness;
    if (change.op !== 'add') return undefined;
    const base = change.preset && change.home ? instanceOf(change.preset, change.home) : setupHarnesses.find(h => h.name === change.name)?.harness;
    if (!base) return undefined;
    const path = (value: string | undefined, kept: string | null) => value === undefined ? kept : value || null;
    return { ...base, skills: path(change.skills, base.skills), instructions: path(change.instructions, base.instructions),
      instructions_format: change.instructions_format ?? base.instructions_format, mode: change.mode ?? base.mode };
  };
  const unresolved = (change: T.HarnessChange) => change.op === 'add' && !changed(change)
    ? Promise.reject({ status: 400, message: `no preset \`${change.preset ?? ''}\`` }) : undefined;
  // Every enabled Harness got `code-review`; a change previews it as left in place or placed.
  const harnessPreview = (change: T.HarnessChange): T.HarnessPreview => {
    const choice = setupHarnesses.find(h => h.name === change.name);
    const before = choice?.enabled ? choice.harness : null;
    const after = changed(change)
      ?? (change.op === 'disable' || (change.op === 'remove' && !choice?.preset) ? null : choice?.harness ?? null);
    const placement = (h: T.HarnessView['harness'], kind: T.PlacementView['kind']): T.PlacementView[] => h.skills ? [{ harness: change.name, kind, item: 'skill', name: 'code-review', dest: `${h.skills}/code-review`, reason: null }] : [];
    const moved = before && (!after || after.skills !== before.skills);
    return { fingerprint: JSON.stringify(setupHarnesses), path: machineConfig, name: change.name, before, after, placed: moved ? placement(before, 'remove') : [],
      warnings: [], sync: after && (!before || after.skills !== before.skills) ? placement(after, 'create') : [] };
  };
  const editedFiles = new Map<string, { text: string; fingerprint: string }>();
  let fileRevision = 0;
  // What an item's main file ends with, besides the text every item has.
  const ownText: Record<string, string> = {
    'skill:code-review': '\n\nFollow [the checklist](references/checklist.md) and leave one comment per finding.',
    'skill:deploy': '\n\nBuild the server container, then roll it out one Machine at a time.\nCheck the server log before the next one.',
    'skill:release-notes': '\n\nGroup changes by area and link each pull request.\nTODO: add an example.',
    'skill:pdf': '\n\nExtract tables before text, so columns stay together.',
    'rule:security': '\n\nNever print a token. Run scripts/scan-secrets.sh before you commit.',
    'unmanaged:notes': '\n\nWrite one line per decision and link the pull request.',
  };
  if (scenario === 'relations') for (const [item, text] of Object.entries(relationTexts)) ownText[item] += text;
  const mainFile = (item: string) => item.startsWith('rule:') ? `${item.slice(5)}.md` : 'SKILL.md';
  const fileText = (item: string, path: string, hash?: string) => (hash ? undefined : editedFiles.get(JSON.stringify([item, path]))?.text)
    ?? `---\nname: ${item.split(':')[1]}\ndescription: ${hash === 'sha256:two' ? 'Collect detailed notes.' : 'Work with this Skill.'}\n---\n# Instructions\n\nUse **careful review** before making changes.\n\n- Read the files.\n- Check the result.${path === mainFile(item) ? ownText[item] ?? '' : ''}`;
  // Every word must be on the line, or in the path, ignoring case.
  const search = (q: string): T.SearchResults => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    const matching = (text: string) => words.length > 0 && words.every(word => text.toLowerCase().includes(word));
    return { truncated: false, items: content.flatMap((entry): T.ItemMatches[] => {
      const item = entry.item ?? `unmanaged:${entry.name}`;
      const variants = entry.variants.length ? entry.variants.map(variant => ({ hash: variant.hash, harness: variant.locations[0].harness })) : [undefined];
      const found = variants.flatMap(variant => [mainFile(item), ...item.startsWith('rule:') ? [] : ['references/example.md']].flatMap((path): T.FileMatch[] => {
        const at = (line: number | null, text: string): T.FileMatch => ({ path, line, text, ...variant && { harness: variant.harness } });
        return [...matching(path) ? [at(null, path)] : [], ...fileText(item, path, variant?.hash).split('\n').flatMap((text, i) => matching(text) ? [at(i + 1, text.trim())] : [])];
      }));
      return found.length ? [{ item, matches: found.slice(0, 5), more: Math.max(0, found.length - 5) }] : [];
    }) };
  };
  // Each finding shows for as long as the item's main file holds the text it is about.
  const lint = (): T.LintReport => {
    const checks: (Omit<T.Finding, 'item' | 'path' | 'line'> & { item: string; about: string })[] = [
      { item: 'skill:code-review', about: 'references/checklist.md', code: 'broken-link', severity: 'error', uncertain: false, message: 'Links to references/checklist.md, which does not exist.', action: 'Add the file or fix the link.' },
      { item: 'skill:code-review', about: 'description: Work', code: 'vague-description', severity: 'warning', uncertain: true, message: 'The description may not say when to use this Skill.', action: 'Name the tasks that should trigger it.' },
      { item: 'skill:release-notes', about: 'TODO', code: 'placeholder', severity: 'warning', uncertain: false, message: 'Still has a TODO.', action: 'Finish or remove it before you Commit.' },
      { item: 'rule:security', about: 'scripts/scan-secrets.sh', code: 'missing-path', severity: 'warning', uncertain: true, message: 'Mentions scripts/scan-secrets.sh, which is not in the skills repo.', action: 'Ignore this if the path is meant for the project an agent works in.' },
    ];
    const present = content.filter(entry => entry.type !== 'unmanaged' && entry.draft !== 'deleted');
    const findings = checks.flatMap(({ item, about, ...check }): T.Finding[] => {
      const line = present.some(entry => entry.item === item) ? fileText(item, mainFile(item)).split('\n').findIndex(text => text.includes(about)) : -1;
      return line < 0 ? [] : [{ ...check, item, path: item.startsWith('rule:') ? `instructions/${mainFile(item)}` : `personal/${item.split(':')[1]}/${mainFile(item)}`, line: line + 1 }];
    });
    if (scenario === 'repo-findings') findings.unshift({ code: 'unknown-key', severity: 'warning', uncertain: false, item: null, path: 'sk1ll.toml', line: 4, message: 'Unknown key `harness`.', action: 'Remove it or correct its spelling.' });
    return { findings, checked: present.length };
  };
  // The Assignment's view of one item in this Machine's Harnesses; toggling it changes the answer.
  const explain = (entry: T.ContentEntry, only?: string): T.Explanation => {
    const item = entry.item!, [kind, name] = item.split(':');
    const snapshot = assignments.here;
    return { item, id: entry.id,
      harnesses: local.harnesses.filter(({ name }) => !only || name === only).map(({ name: harness }): T.HarnessExplanation => {
        const view = setupHarnesses.find(h => h.name === harness)?.harness;
        const cell = cellState(snapshot, harness, item, entry.id, collections.of('here'));
        // Items the reports don't track keep the Harnesses they came with, as if set by hand.
        const enabled = items.some(value => value.item === item) ? cell.enabled : entry.enabled_harnesses.includes(harness);
        const source = cell.explicit || enabled !== cell.enabled ? 'explicit' : cell.by === 'collection' ? 'collection' : own(snapshot.harnesses, harness) ? 'harness_default' : 'new_harness_default';
        const not_applicable = item === 'rule:security' && harness === 'claude' ? 'its `harnesses:` names only codex.' : kind === 'skill' && !view?.skills ? `${harness} has no skills directory.` : null;
        const conflict = conflicts.some(value => value.harness === harness && value.items.includes(item));
        const pending = daemon.syncPending && item === 'rule:style' && harness === 'claude';
        const state: T.PlacementState = not_applicable ? 'not_placed' : conflict ? 'conflict' : !enabled ? 'not_placed' : pending ? 'pending' : 'placed';
        const root = kind === 'skill' ? view?.skills && `${view.skills}/${name}` : view?.instructions;
        return { harness, setting: { source, enabled, collections: cell.setBy }, not_applicable,
          placement: { state, dest: root && state !== 'not_placed' ? expanded(root) : null, mode: kind === 'skill' && state !== 'not_placed' ? view?.mode ?? null : null },
          issues: conflict ? [{ message: 'Edited by hand in the Harness after the last sync.', action: 'Adopt the edit into the repo, or force a sync, which keeps it in recovery.', command: `sk1ll adopt ${harness} ${name}` }]
            : pending ? [{ message: 'The Draft holds a newer version.', action: 'Sync to place it.', command: 'sk1ll sync' }] : [] };
      }) };
  };
  // Tags as the Baseline has them; an edit is a Draft change of tags.toml until it is back to that.
  let baselineTags = new Map(content.map(entry => [entry.item, entry.tags]));
  const tagsFile = 'other:tags.toml';
  const editTags = ({ item, add, remove }: T.EditTags): T.ItemTags | string => {
    const entry = content.find(value => value.item === item && value.type !== 'unmanaged' && value.draft !== 'deleted');
    if (!entry) return `No item named \`${item}\``;
    const clean = (tag: string) => tag.trim().toLowerCase();
    const added = add.map(clean), removed = remove.map(clean);
    if (added.some(tag => !tag || [...tag].length > 40 || /[,\p{Cc}]/u.test(tag))) return 'a tag has 1 to 40 characters, without commas or control characters';
    const tags = [...new Set([...entry.tags.filter(tag => !removed.includes(tag)), ...added])].sort();
    if (tags.length > 20) return 'an item can have at most 20 tags';
    entry.tags = tags;
    const pending = draft.findIndex(value => value.item === tagsFile);
    if (pending >= 0) draft.splice(pending, 1);
    local.drafts = local.drafts.filter(value => value !== tagsFile);
    const line = (value: T.ContentEntry, list: string[]) => `"${value.item}" = [${list.map(tag => JSON.stringify(tag)).join(', ')}]`;
    const lines = content.filter(value => value.type !== 'unmanaged').map(value => [line(value, baselineTags.get(value.item) ?? []), line(value, value.tags)]).filter(([before, after]) => before !== after);
    if (lines.length) {
      draft.push({ item: tagsFile, change: 'modified', paths: ['tags.toml'], fingerprint: `tags-${++fileRevision}` }); local.drafts.push(tagsFile);
      diffs[tagsFile] = `@@ -1,${lines.length} +1,${lines.length} @@\n${lines.map(([before, after]) => `-${before}\n+${after}`).join('\n')}`;
    }
    return { item, tags };
  };
  // All or nothing: a refused item takes back what the ones before it got.
  const editTagsOfMany = ({ items, add = [], remove = [] }: T.EditTagsOfMany): T.ItemTags[] | string => {
    const before = content.map(entry => entry.tags), edited: T.ItemTags[] = [];
    for (const item of items) {
      const result = editTags({ item, add, remove });
      if (typeof result !== 'string') { edited.push(result); continue; }
      content.forEach((entry, i) => { entry.tags = before[i]; });
      if (edited.length) editTags({ item: edited[0].item, add: [], remove: [] });
      return result;
    }
    return edited;
  };
  const history = historyMock({ content, items, draft, drafts: () => local.drafts, diffs, now, repo: status.repo ?? '', read: item => fileText(item, mainFile(item)), blocked: () => !!status.stopped,
    write: (item, text) => { editedFiles.set(JSON.stringify([item, mainFile(item)]), { text, fingerprint: `file-${++fileRevision}` }); } });
  const relations = relationsMock({ seeded: scenario === 'relations', content, draft, report: local, diffs, assignments, peers: () => peers.peers, read: item => fileText(item, mainFile(item)),
    apply: (machine, assignment, { changes, replace = {} }) => { Object.assign(assignment.harnesses, structuredClone(replace)); for (const one of changes) applyChange(assignment, one, existingFor(machine), collections.of(machine)); }, collections: machine => collections.of(machine) });
  const activity = activityMock({ empty, alone, machine: peers.machine, now });
  const assignmentHistory = assignmentHistoryMock({ current: assignments.here, items, collections: () => collections.of('here'), active: () => local.harnesses.map(h => h.name), now, seeded: !empty && !alone,
    changed: () => assignmentChanged('here') });
  const portable = portableMock({ harnesses: setupHarnesses, here: assignments.here, path: machineConfig,
    marks: () => library.marks, notifications: () => notificationsEnabled, setNotifications: on => { notificationsEnabled = on; } });
  const library = newLibraryMock(now, scenario === 'marks');
  const recoveryState: RecoveryMock = { recovered, draft, operations: {}, sizes: {} };
  if (scenario === 'recovery') recoveryScenario(recoveryState);
  const latency = options.latency ?? 1;
  // Answers are copies, as if they crossed the wire: later changes to the mock's state don't reach what the App holds.
  // As the Daemon: only a Harness that isn't synced into yet takes another's Assignment with its change.
  const copyRefused = ({ change, copy_assignment_from: from }: T.HarnessChangeRequest) => from && setupHarnesses.some(h => h.name === change.name && h.enabled)
    ? Promise.reject({ status: 400, message: `\`${change.name}\` is on already, so a change to it can't copy an Assignment; make the change, then copy with \`sk1ll assign ${change.name} --copy-from ${from}\`` })
    : undefined;
  const delay = <V,>(value: V, ms = 250) => new Promise<V>(resolve => setTimeout(() => resolve(structuredClone(value)), ms * latency));
  const overrides = new Map<string, (args: Args) => unknown>();
  const daemon: MockDaemon = {
    status, peers, items, content, assignments, draft, diffs, conflicts, recovered, imports, found, tailnet, merge, setupHarnesses, library, harnessCandidates, relations: relations.state, pickedFolder: '~/.claude_2',
    running: scenario !== 'unreachable', syncPending: !empty, calls: [],
    sent: cmd => daemon.calls.filter(call => call.cmd === cmd).map(call => call.args),
    override: (cmd, handler) => { overrides.set(cmd, handler); },
    restore: cmd => { overrides.delete(cmd); },
  };
  let changeBeforeWrite = scenario === 'draft-changed';
  const staleReview = (reviewed: T.ReviewedDraftItem[] | undefined, selected: string[], all = false) => {
    if (!reviewed) return;
    if (changeBeforeWrite) {
      changeBeforeWrite = false;
      const edited = draft.find(entry => entry.item === 'rule:style' && selected.includes(entry.item));
      if (edited) { edited.fingerprint = 'b3'; diffs[edited.item] += '\n+Prefer early returns.'; }
    }
    const changed = reviewed.filter(entry => !draft.some(d => d.item === entry.item && d.fingerprint === entry.fingerprint)).map(entry => entry.item);
    if (all) changed.push(...selected.filter(item => !reviewed.some(entry => entry.item === item)));
    if (changed.length) return Promise.reject({ status: 409, message: `Draft changed since review: ${changed.join(', ')}` });
    if (selected.some(item => !reviewed.some(entry => entry.item === item)) || reviewed.some(entry => !selected.includes(entry.item)))
      return Promise.reject({ status: 400, message: 'the reviewed items must match the selected Draft items' });
  };
  // Drops Draft entries once committed or restored, as the Daemon's next Draft scan would.
  const settle = (done: string[], committed: boolean) => {
    for (let i = draft.length - 1; i >= 0; i--) if (done.includes(draft[i].item)) draft.splice(i, 1);
    local.drafts = local.drafts.filter(item => !done.includes(item));
    for (let i = items.length - 1; i >= 0; i--) {
      const item = items[i];
      if (!done.includes(item.item)) continue;
      if (!committed && item.draft === 'added') items.splice(i, 1);
      else Object.assign(item, { draft: null, in_baseline: committed ? item.draft !== 'deleted' : item.in_baseline });
    }
    if (done.includes(tagsFile)) {
      if (committed) baselineTags = new Map(content.map(entry => [entry.item, entry.tags]));
      else for (const entry of content) entry.tags = baselineTags.get(entry.item) ?? [];
    }
    if (done.includes(collectionsFile)) collections.settle(committed);
    if (done.includes('other:relations.toml')) relations.settled(committed);
    for (const entry of content) if (entry.item && done.includes(entry.item)) Object.assign(entry, { draft: null, in_baseline: true });
  };
  mockIPC((cmd, args) => {
    if (!cmd.startsWith('plugin:')) daemon.calls.push({ cmd, args: (args ?? {}) as Args });
    const override = overrides.get(cmd);
    if (override) {
      const answer = override((args ?? {}) as Args);
      if (answer !== undefined) return answer;
    }
    if (cmd === 'render_instructions') {
      if (empty) return [];
      const { name } = args as { name: string };
      const path = name === 'claude' ? '/home/dev/.claude/CLAUDE.md' : '/home/dev/.codex/AGENTS.md';
      const content = 'Use two spaces for indentation.\n';
      const diff = '--- on-disk\n+++ next-sync\n@@ -1 +1 @@\n-Use tabs for indentation.\n+Use two spaces for indentation.';
      return [{ path, format: 'block', content, next_content: content, differs: daemon.syncPending, diff: daemon.syncPending ? diff : '' }] satisfies T.InstructionPreview[];
    }
    const syncPreview = (): T.SyncResult => ({ fingerprint: JSON.stringify([daemon.syncPending, conflicts]), conflicts, actions: daemon.syncPending ? [
      { harness: 'claude', kind: 'update', item: 'instructions', name: 'style', dest: '/home/dev/.claude/CLAUDE.md', reason: null },
      { harness: 'codex', kind: 'conflict', item: 'skill', name: 'code-review', dest: '/home/dev/.codex/skills/code-review', reason: conflicts[0]?.reason ?? null },
    ] : [] });
    if (cmd === 'preview_sync') return syncPreview();
    if (cmd === 'sync_now') {
      if ((args as { fingerprint: string }).fingerprint !== syncPreview().fingerprint) return syncPreview();
      daemon.syncPending = false;
      return { conflicts } satisfies T.SyncResult;
    }
    const a = (args ?? {}) as Record<string, unknown>;
    if (cmd === 'daemon_service') return delay({ default_socket: true, binary: '/home/dev/.cargo/bin/sk1ll', manager: 'systemd', available: true, active: false, restartable: false, unit: null });
    if (cmd === 'start_daemon') { setTimeout(() => { daemon.running = true; }, 1500 * latency); return delay('systemd', 600); }
    if (cmd === 'updater_available') return delay(!!options.update, 10);
    if (cmd === 'check_update') return delay(options.update ?? null);
    if (cmd === 'install_update') return delay(undefined);
    if (!daemon.running && cmd !== 'connection_info' && !cmd.startsWith('plugin:'))
      return Promise.reject({ message: 'connect ECONNREFUSED /run/user/1000/sk1ll/daemon.sock', status: null, unreachable: true });
    if (!status.backup && ['push', 'check_backup'].includes(cmd) || cmd === 'pull' && !status.backup && !status.stopped) return Promise.reject({ message: 'there is no backup; name a Git remote for one', status: 409, unreachable: false });
    switch (cmd) {
      case 'init': status.repo_ready = true; return delay(undefined);
      // A repo that came from elsewhere: the user reviews the Harnesses before anything is placed.
      case 'clone_repo':
        Object.assign(status, { repo_ready: true, review_harnesses: true, backup: { url: a.url as string, automatic: false, on_commit: false, authorization_required: false, state: 'current', confirmed: { commit: local.baseline!, at: now } } satisfies T.BackupView });
        return delay(undefined, 500);
      case 'confirm_harnesses': status.review_harnesses = false; return delay(undefined, 500);
      case 'change_backup': {
        const change = a.change as T.BackupChange;
        if (change.do === 'remove') { status.backup = null; local.unpushed = []; }
        else if (change.do === 'automatic' || change.do === 'on_commit') {
          status.backup!.automatic = change.do === 'automatic' && change.enabled;
          status.backup!.on_commit = change.do === 'on_commit';
        }
        else status.backup = { url: change.url, automatic: status.backup?.automatic ?? false, on_commit: status.backup?.on_commit ?? false, authorization_required: false, state: 'pending' };
        return delay(status.backup);
      }
      case 'check_backup': if (status.backup) status.backup.authorization_required = false; return delay(status.backup, 500);
      case 'divergence': return delay(merge);
      case 'resolve_divergence': {
        const request = a.request as T.ResolveDivergenceRequest;
        if (request.ours !== merge.ours || request.theirs !== merge.theirs) return Promise.reject({ status: 409, message: 'one side moved on since the preview; review it again' });
        const open = merge.overlaps.find(overlap => !request.settled[overlap.path]);
        if (open) return Promise.reject({ status: 400, message: `\`${open.path}\` isn't settled` });
        status.divergences = []; local.diverged = false;
        const from = local.baseline; local.baseline = 'c4d5e6f70819';
        for (const peer of peers.peers) if (peer.sync === 'diverged') peer.sync = 'behind';
        return delay({ state: 'updated', from, to: local.baseline } satisfies T.PullResult, 500);
      }
      case 'peers': return delay(peers, 60);
      case 'probe_peer': return delay((a.machine && a.destination === 'dev@homelab.lan' ? { problem: elsewhere, offers_key: false } : a.destination === 'dev@homelab' ? { problem: tailscaleCheck, offers_key: false } : a.destination === 'nas.tail1234.ts.net' ? { problem: { step: 'host', message: 'Host key verification failed.', lasting: true }, host_key: hostKey, offers_key: false }
        : a.destination === 'attic.tail1234.ts.net' && !keyInstalled ? { problem: { step: 'login', message: "SSH can't log in without asking. dev@attic: Permission denied (publickey,password).", lasting: true }, offers_key: true } : { found, offers_key: !keyInstalled }) satisfies T.PeerCheck, 500);
      case 'trust_host': return delay({ found, offers_key: !keyInstalled } satisfies T.PeerCheck, 500);
      case 'set_up_key': {
        const { destination, answers } = a.request as T.SetUpKeyRequest;
        const asked = ["Enter passphrase for key '/home/dev/.ssh/id_ed25519': ", `${destination}'s password: `];
        if (!answers.some(answer => answer.answer === 'secret')) return delay({ asked, problem: 'Permission denied (publickey,password).',
          line: `command="sh -c 'exec sk1ll peer serve'",restrict ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB sk1ll@workstation` } satisfies T.KeySetup, 500);
        keyInstalled = true;
        for (const to of peers.peers.flatMap(peer => peer.destinations)) if (to.destination === destination) to.own_key = true;
        return delay({ asked: [], checked: { found, offers_key: false } } satisfies T.KeySetup, 500);
      }
      case 'add_peer': {
        const { destination, machine } = a.request as T.AddPeerRequest;
        const linked = peers.peers.find(peer => peer.id === machine);
        if (linked && found.linked) { linked.destinations[destination.startsWith('sk1ll://') ? 'unshift' : 'push']({ destination, in_use: false, own_key: false }); return delay(peers); }
        peers.peers = peers.peers.filter(peer => peer.id !== machine);
        peers.peers.push({ id: machine, name: found.machine.name, destinations: [{ destination, in_use: false, own_key: false }], link: 'waiting', code: '482 913', may_manage: false, manageable: false, sync: 'unknown' });
        return delay(peers);
      }
      case 'set_peer_destinations': {
        const peer = peers.peers.find(peer => peer.id === a.id)!, known = peer.destinations;
        peer.destinations = (a.destinations as string[]).map(destination => known.find(to => to.destination === destination) ?? { destination, in_use: false, own_key: false });
        return delay(peers);
      }
      case 'tailnet': return delay(tailnet, 60);
      case 'answer_peer': {
        const index = peers.requests.findIndex(request => request.machine.id === a.id);
        if (index < 0) return Promise.reject({ status: 404, message: 'that Machine no longer asks' });
        if (peers.requests[index].id !== a.request) return Promise.reject({ status: 409, message: `${peers.requests[index].machine.name} asks anew, with another code: compare the codes again` });
        const [request] = peers.requests.splice(index, 1);
        if (a.accept) peers.peers.push({ ...request.machine, destinations: [], link: 'connected', last_contact: now, may_manage: false, manageable: false, sync: 'same', report: report() });
        return delay(peers);
      }
      case 'remove_peer': peers.peers = peers.peers.filter(peer => peer.id !== a.id); return delay(peers);
      case 'let_peer_manage': peers.peers.find(peer => peer.id === a.id)!.may_manage = Boolean(a.allow); return delay(peers);
      case 'push': {
        const pushed = local.unpushed.length > 0; local.unpushed = [];
        Object.assign(status.backup!, { authorization_required: false, error: undefined, state: 'current', confirmed: { commit: local.baseline!, at: Math.floor(Date.now() / 1000) } });
        items.forEach(item => { item.unpushed = false; });
        return delay({ pushed });
      }
      case 'set_preferred_editor':
        if (!['code', 'nvim', 'file-manager'].includes(a.editorId as string)) return Promise.reject({ message: 'Editor is not available' });
        preferredEditor = a.editorId as string; return delay(undefined);
      case 'create_item': {
        const r = a.request as T.CreateItemRequest;
        if (!/^[a-zA-Z0-9_-][a-zA-Z0-9_.-]*$/.test(r.name) || !['skill', 'rule'].includes(r.kind)) return Promise.reject({ message: 'Invalid item name or kind' });
        const item = `${r.kind}:${r.name}`;
        if (content.some(e => e.item === item)) return Promise.reject({ message: 'Name is taken' });
        const path = r.kind === 'skill' ? `personal/${r.name}/SKILL.md` : `instructions/${r.name}.md`;
        const id = newId();
        content.push({ name: r.name, item, id, type: r.kind === 'skill' ? 'personal' : 'rule', description: r.description ?? null, draft: 'added', in_baseline: false, path: `${status.repo}/${path}`, enabled_harnesses: [], clashes_with_repo: false, tags: [], variants: [] });
        items.push({ item, id, in_baseline: false, draft: 'added', unpushed: false, description: r.description ?? null });
        draft.push({ item, change: 'added', paths: [path], fingerprint: `created-${r.name}` }); local.drafts.push(item);
        return delay(undefined);
      }
      case 'delete_item': case 'rename_item': {
        const r = a.request as T.RenameItemRequest;
        const item = `${r.kind}:${r.name}`;
        const entry = content.find(e => e.item === item && e.type === (r.kind === 'skill' ? 'personal' : 'rule'));
        if (!entry) return Promise.reject({ message: `No personal ${r.kind} named \`${r.name}\`` });
        const to = cmd === 'rename_item' ? `${r.kind}:${r.to}` : null;
        if (to && (!/^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/.test(r.to) || r.to.includes('..'))) return Promise.reject({ message: `invalid skill name \`${r.to}\`` });
        if (to && content.some(e => e.item === to || (r.kind === 'skill' && e.type === 'import' && e.name === r.to))) return Promise.reject({ message: `name \`${r.to}\` is taken` });
        const path = (name: string) => r.kind === 'skill' ? `personal/${name}/SKILL.md` : `instructions/${name}.md`;
        const pending = draft.findIndex(d => d.item === item);
        // Deleting a never-committed item leaves nothing in the Draft.
        const added = pending >= 0 && draft[pending].change === 'added';
        // What wasn't committed is kept.
        if (pending >= 0 && !to) recovered.push({ kind: 'displaced', id: `deleted-${recovered.length + 1}`, harness: 'draft', name: path(r.name), item, items: [item], dest: `/home/dev/skills/${path(r.name)}`,
          path: `/home/dev/skills/.git/sk1ll/displaced/${r.name}`, displaced_at: Math.floor(Date.now() / 1000), reason: null, adoptable: true, changed: true, overwritten: true, state: 'overwritten' });
        if (pending >= 0) draft.splice(pending, 1);
        if (!added) draft.push({ item, change: 'deleted', paths: [path(r.name)], fingerprint: `deleted-${r.name}` });
        local.drafts = local.drafts.filter(d => d !== item); if (!added) local.drafts.push(item);
        const index = items.findIndex(i => i.item === item);
        const id = items[index]?.id ?? newId();
        content.splice(content.indexOf(entry), 1);
        if (!to) {
          if (added) items.splice(index, 1); else if (index >= 0) items[index].draft = 'deleted';
          return delay(undefined);
        }
        content.push({ ...entry, name: r.to, item: to, draft: 'added', in_baseline: false, path: `${status.repo}/${path(r.to).replace(/\/SKILL\.md$/, '')}` });
        if (index >= 0) { if (added) items.splice(index, 1); else items[index].draft = 'deleted'; }
        items.push({ item: to, id, in_baseline: false, draft: 'added', unpushed: false, description: entry.description });
        draft.push({ item: to, change: 'added', paths: [path(r.to)], fingerprint: `renamed-${r.to}` }); local.drafts.push(to);
        return delay({ item: to });
      }
      case 'conflict_diff': {
        const r = a.request as T.ConflictDiffRequest;
        const v = r.id ? recovered.find(v => v.id === r.id) : conflicts.find(v => v.harness === r.harness && v.name === r.name && v.conflict_kind === r.kind);
        if (!v) return Promise.reject({ message: 'Conflict no longer exists' });
        return delay({ item: v.items[0] ?? `skill:${v.name}`, diff: `--- Harness\n+++ Draft\n@@ -1 +1 @@\n-${v.conflict_kind === 'rule' ? 'Harness rule' : 'Harness content'}\n+Draft content\n` });
      }
      case 'remove_import': {
        const { name, force } = a.request as T.RemoveImportRequest;
        const index = imports.imports.findIndex(i => i.name === name);
        if (index < 0) return Promise.reject({ message: 'Import no longer exists' });
        if (imports.imports[index].state === 'modified' && !force)
          return Promise.reject({ status: 400, message: `locally modified import \`${name}\`; use sk1ll fork to keep its files, or --force to discard them` });
        imports.imports.splice(index, 1); imports.updates = imports.updates.filter(i => i.name !== name);
        const item = `skill:${name}`;
        const ci = content.findIndex(e => e.item === item); if (ci >= 0) content.splice(ci, 1);
        draft.push({ item, change: 'deleted', paths: [`imported/${name}/SKILL.md`], fingerprint: 'removed' }); local.drafts.push(item);
        return delay(undefined);
      }
      case 'force_update_import':
      case 'update_import': {
        const entry = imports.imports.find(i => i.name === a.name);
        if (!entry) return Promise.reject({ message: 'Import no longer exists' });
        const update = imports.updates.find(i => i.name === a.name);
        if (a.expected && a.expected !== (update?.upstream ?? entry.locked))
          return Promise.reject({ status: 409, message: 'The upstream ref changed since the preview' });
        if (entry.state === 'modified' && cmd === 'update_import')
          return Promise.reject({ status: 400, message: `locally modified imports: ${entry.name}` });
        const old = entry.locked; entry.locked = update?.upstream ?? entry.locked; entry.state = 'clean';
        imports.updates = imports.updates.filter(i => i.name !== a.name);
        return delay({ name: entry.name, old_commit: old, new_commit: entry.locked ?? '', changed: old !== entry.locked });
      }
      case 'import_changes': {
        const update = imports.updates.find(i => i.name === a.name);
        if (!update || !update.locked) return Promise.reject({ status: 404, message: 'No upstream changes' });
        const upstream = String(a.upstream ?? update.upstream);
        return delay({ locked: update.locked, upstream, truncated: false, files: ['SKILL.md'],
          commits: [{ sha: upstream, date: '2026-11-19', subject: 'Update skill instructions' }] } satisfies T.ImportChanges);
      }
      case 'check_imports': imports.checked_at = Math.floor(Date.now() / 1000); return delay(structuredClone(imports));
      case 'status':
        local.items = items.flatMap(({ item, id, draft }) => id == null || draft === 'deleted' ? [] : [local.items.find(i => i.id === id && i.item === item) ?? { item, id }]);
        return delay(status, 60);
      case 'items': return delay(items);
      case 'skills': return delay(structuredClone(content));
      case 'skill_tree': {
        const query = a.query as T.ContentQuery;
        return delay(query.item.startsWith('rule:') ? [{ path: `${query.item.slice(5)}.md`, kind: 'file', size: 120 }]
          : [{ path: 'SKILL.md', kind: 'file', size: 120 }, { path: 'references', kind: 'directory', size: 0 }, { path: 'references/example.md', kind: 'file', size: 50 }]);
      }
      case 'skill_file': {
        const query = a.query as T.ContentQuery & { path: string };
        const edited = query.hash ? undefined : editedFiles.get(JSON.stringify([query.item, query.path]));
        if (edited) return delay({ path: query.path, ...edited, binary: false, too_large: false, size: new TextEncoder().encode(edited.text).length });
        return delay({ fingerprint: query.hash || !content.some(entry => entry.item === query.item && (entry.type === 'personal' || entry.type === 'rule')) ? null : "mock-file", path: query.path, text: fileText(query.item, query.path, query.hash), binary: false, too_large: false, size: 120 });
      }
      case 'search_skills': return delay(search((a.query as { q: string }).q));
      case 'lint': return delay(lint());
      case 'explain': {
        const query = a.query as T.ExplainQuery;
        const entry = content.find(value => value.item === query.item && value.type !== 'unmanaged');
        return entry ? delay(explain(entry, query.harness)) : Promise.reject({ status: 404, message: `No item named \`${query.item}\`` });
      }
      case 'edit_tags': {
        const result = editTags(a.request as T.EditTags);
        return typeof result === 'string' ? Promise.reject({ status: 400, message: result }) : delay(result);
      }
      case 'edit_tags_of_many': {
        const result = editTagsOfMany(a.request as T.EditTagsOfMany);
        return typeof result === 'string' ? Promise.reject({ status: 400, message: result }) : delay(result);
      }
      case 'collections': case 'create_collection': case 'edit_collection': case 'delete_collection': return collections.answer(cmd, a).then(answer => delay(answer));
      case 'write_skill_file': {
        const request = a.request as T.ContentQuery & { path: string; expected: string; content: string };
        const key = JSON.stringify([request.item, request.path]);
        if (request.expected !== (editedFiles.get(key)?.fingerprint ?? 'mock-file')) {
          return Promise.reject({ status: 409, message: 'File changed on disk' });
        }
        editedFiles.set(key, { text: request.content, fingerprint: `file-${++fileRevision}` });
        return delay(undefined);
      }
      case 'editors': return delay({ preferred_editor: preferredEditor, editors: [
        { id: 'code', name: 'VS Code', kind: 'gui' }, { id: 'nvim', name: 'Neovim', kind: 'terminal' }, { id: 'file-manager', name: 'File manager', kind: 'system' },
      ] });
      case 'open_in_editor': preferredEditor = a.editorId as string; return delay(undefined);
      case 'fork': case 'adopt_unmanaged': {
        const name = cmd === 'fork' ? a.name as string : (a.target as T.ConflictTarget).name;
        const entry = content.find(value => value.name === name && value.type === (cmd === 'fork' ? 'import' : 'unmanaged'));
        if (!entry) return Promise.reject({ message: 'Skill no longer exists' });
        if (cmd === 'fork') {
          imports.imports = imports.imports.filter(i => i.name !== name);
          imports.updates = imports.updates.filter(i => i.name !== name);
        }
        entry.type = 'personal'; entry.item = `skill:${name}`; entry.draft = cmd === 'fork' ? 'modified' : 'added';
        entry.path = `${status.repo}/personal/${name}`; entry.variants = []; entry.enabled_harnesses = ['claude'];
        if (!items.some(item => item.item === entry.item)) items.push({ item: entry.item, id: newId(), in_baseline: false, draft: entry.draft, unpushed: false, description: entry.description });
        draft.push({ item: entry.item, change: entry.draft, paths: [`personal/${name}/SKILL.md`], fingerprint: 'converted' });
        local.drafts.push(entry.item);
        return delay(undefined);
      }
      case 'assignment': return delay(assignments.here);
      case 'set_harness_assignment': {
        const snapshot = assignments.here;
        const enabled = Boolean(a.enabled);
        const h = snapshot.harnesses[a.harness as string] ??= uniformHarness(snapshot.new_harnesses_default);
        h.new_skills_default = enabled;
        h.new_rules_default = enabled;
        for (const toggles of [h.skills, h.rules, h.collections ?? {}]) {
          for (const id of Object.keys(toggles)) toggles[id] = enabled;
        }
        assignmentChanged('here');
        const { revision, ...assignment } = snapshot;
        return delay({ revision, assignment });
      }
      case 'set_assignment': return change('here', a.changes as T.AssignmentChanges);
      case 'set_peer_assignment': {
        const peer = peers.peers.find(peer => peer.id === a.id);
        if (!peer) return Promise.reject({ status: 404, message: 'no such linked Machine' });
        if (peer.link !== 'connected') return Promise.reject({ status: 503, message: `${peer.name} isn't connected` });
        if (!peer.manageable) return Promise.reject({ status: 400, message: `${peer.name} doesn't let this Machine change its Assignment; allow it there with \`sk1ll peer allow workstation\`` });
        return change(peer.id, a.changes as T.AssignmentChanges);
      }
      case 'draft': return delay(draft);
      case 'diff':
        if (scenario === 'unusual-draft-paths' && a.item === 'other:nested') return Promise.reject({ message: 'Git cannot compare this directory to an empty file.' });
        return delay({ item: a.item, diff: diffs[a.item as string] ?? '' }, 50);
      case 'commit_message': return delay({ items: a.items, message: `commit ${(a.items as string[]).map(item => item.slice(item.indexOf(':') + 1)).join(', ')} from ${status.machine_id}` });
      case 'commit': {
        const request = a.request as T.CommitRequest;
        const stale = staleReview(request.reviewed, request.items);
        if (stale) return stale;
        settle(request.items, true);
        status.draft_commit_complete = true;
        if (status.backup) {
          local.unpushed = [...new Set([...local.unpushed, ...request.items])];
          items.filter(entry => request.items.includes(entry.item)).forEach(entry => { entry.unpushed = true; });
        }
        return delay({ sha: '7d1e9a0b3c5f8e2d', items: request.items, message: request.message ?? '' } satisfies T.CommitResponse, 600);
      }
      case 'restore': {
        const request = a.request as T.RestoreRequest;
        const discarded = request.all ? draft.map(entry => entry.item) : request.items.filter(item => draft.some(entry => entry.item === item));
        const stale = staleReview(request.reviewed, request.all ? discarded : request.items, request.all);
        if (stale) return stale;
        settle(discarded, false);
        return delay({ discarded, overwritten: discarded.map((_, n) => `restored-${n}`) } satisfies T.RestoreResponse);
      }
      case 'pull': {
        if (!local.blocked) { local.behind = false; return delay({ state: 'up_to_date' }, 500); }
        return delay({ state: 'blocked', baseline: status.stopped?.commit ?? '', items: local.clashes } satisfies T.PullResult, 500);
      }
      // The whole file of each kept item wins over the new Baseline; the update goes through once nothing clashes.
      case 'pull_keep': {
        const request = a.request as T.PullKeepRequest;
        const kept = request.all ? local.clashes : local.clashes.filter(item => request.items.includes(item));
        local.clashes = local.clashes.filter(item => !kept.includes(item));
        const to = status.stopped?.commit ?? 'a1b2c3d4e5f6';
        if (local.clashes.length) return delay({ pull: { state: 'blocked', baseline: to, items: local.clashes } } satisfies T.PullKeepResult);
        local.blocked = false; local.behind = false; status.stopped = undefined;
        const from = local.baseline; local.baseline = to;
        return delay({ pull: { state: 'updated', from, to }, kept } satisfies T.PullKeepResult);
      }
      case 'dismiss_keep_notes': {
        const notes = (status.keep_report ?? []).filter(unkept => unkept.entry === null).length;
        status.keep_report = status.keep_report?.filter(unkept => unkept.entry !== null);
        return delay(notes);
      }
      case 'conflicts': return delay(conflicts);
      case 'recovered': return delay(recovered);
      case 'harnesses': return delay(harnesses);
      case 'setup_harnesses': return delay(setupHarnesses);
      case 'set_setup_harness': {
        const choice = setupHarnesses.find(h => h.name === a.name);
        if (choice) choice.enabled = a.enabled as boolean;
        local.harnesses = setupHarnesses.filter(h => h.enabled).map(h => ({ name: h.name, kind: h.harness.kind }));
        return delay(setupHarnesses);
      }
      case 'pick_folder': return delay(daemon.pickedFolder, 0);
      case 'harness_candidates': return delay(harnessCandidates.filter(c => !setupHarnesses.some(h => h.name === c.name)));
      // The Daemon derives the found folders again and adds those kept, each only if it is still found in the folder
      // that was reviewed; any other is left out, even one that is eligible now.
      case 'adopt_harness_candidates': {
        const kept = [...a.kept as T.ReviewedCandidate[]];
        const adopted = harnessCandidates.filter(c => !setupHarnesses.some(h => h.name === c.name)).map((candidate): T.AdoptedCandidate => {
          const at = kept.findIndex(k => k.var === candidate.var);
          const reviewed = at < 0 ? undefined : kept.splice(at, 1)[0];
          if (!reviewed) return { candidate, outcome: 'declined' };
          if (reviewed.home !== candidate.harness.home) return { candidate, outcome: 'refused', reason: `${candidate.var} now points at ${candidate.harness.home ?? ''}, not ${reviewed.home} as reviewed; review it again` };
          if (candidate.warning) return { candidate, outcome: 'skipped', warning: candidate.warning };
          setupHarnesses.push({ name: reviewed.name, installed: true, enabled: true, preset: false, configured: true, harness: candidate.harness });
          return { candidate: { ...candidate, name: reviewed.name }, outcome: 'added' };
        });
        local.harnesses = setupHarnesses.filter(h => h.enabled).map(h => ({ name: h.name, kind: h.harness.kind }));
        return delay(adopted);
      }
      case 'suggest_instance': {
        const { preset, home } = a.request as T.InstanceRequest;
        const trimmed = home.trim();
        const folder = trimmed.length > 1 ? trimmed.replace(/\/+$/, '') : trimmed;
        const rest = folder.startsWith('~/') ? folder.slice(2) : folder.startsWith('/') ? folder : undefined;
        if (rest === undefined || /[\0\n\r]/.test(folder) || !rest.split('/').some(Boolean) || rest.split('/').includes('..'))
          return Promise.reject({ status: 400, message: `\`${folder}\` can't be a config directory: it must be absolute or start with \`~/\`, without \`..\`` });
        const harness = instanceOf(preset, folder);
        return harness ? delay({ name: instanceName(folder, preset), harness } satisfies T.InstanceSuggestion, 50) : Promise.reject({ status: 400, message: `no preset \`${preset}\`` });
      }
      case 'notifications_enabled': return delay(notificationsEnabled);
      case 'set_notifications': notificationsEnabled = Boolean(a.enabled); return delay(notificationsEnabled);
      case 'harness_settings': return delay({ path: machineConfig, harnesses: setupHarnesses });
      case 'preview_harness': return copyRefused(a.request as T.HarnessChangeRequest) ?? unresolved((a.request as T.HarnessChangeRequest).change)
        ?? delay(harnessPreview((a.request as T.HarnessChangeRequest).change), 400);
      // Take out first turns the Harness's items off, so sync removes what it placed, then applies the change.
      case 'apply_harness': case 'take_out_harness': {
        const refused = copyRefused(a.request as T.HarnessChangeRequest) ?? unresolved((a.request as T.HarnessChangeRequest).change);
        if (refused) return refused;
        const { change, fingerprint, copy_assignment_from: from } = a.request as T.HarnessChangeRequest;
        const preview = harnessPreview(change);
        if (fingerprint !== preview.fingerprint)
          return Promise.reject({ status: 409, message: 'machine.toml changed since the preview — preview again' });
        // The Harness first gets the other one's Assignment, defaults and toggles, replacing its own.
        if (from) {
          const snapshot = assignments.here;
          snapshot.harnesses[change.name] = structuredClone(snapshot.harnesses[from] ?? uniformHarness(snapshot.new_harnesses_default));
          snapshot.revision++;
        }
        const index = setupHarnesses.findIndex(h => h.name === change.name);
        const harness = changed(change);
        if (harness) {
          if (index < 0) setupHarnesses.push({ name: change.name, installed: true, enabled: true, preset: false, configured: true, harness });
          else Object.assign(setupHarnesses[index], { harness, configured: true });
        } else if (change.op === 'remove' && index >= 0 && !setupHarnesses[index].preset) setupHarnesses.splice(index, 1);
        else if (index >= 0) Object.assign(setupHarnesses[index], change.op === 'remove' ? { configured: false, enabled: setupHarnesses[index].installed } : { enabled: change.op === 'enable', configured: true, available: change.op === 'enable' ? false : setupHarnesses[index].available });
        local.harnesses = setupHarnesses.filter(h => h.enabled).map(h => ({ name: h.name, kind: h.harness.kind }));
        syncPlacements(members()[0]);
        if (cmd === 'take_out_harness')
          return delay({ applied: true, taken_out: preview.placed.filter(p => p.kind === 'remove'), harnesses: setupHarnesses, errors: [] } satisfies T.HarnessTakenOut, 600);
        return delay({ harnesses: setupHarnesses, errors: [] }, 600);
      }
      case 'open_url':
      case 'open_machines_docs':
      case 'open_machine_config': return delay(undefined);
      case 'restart_daemon': return delay(undefined);
      case 'imports': return delay(structuredClone(imports));
      // A tree/blob link resolves one Skill; a repository link resolves several.
      case 'resolve_import': {
        const request = a.request as T.ResolveRequest;
        const single = /\/(tree|blob)\//.test(request.link);
        return delay({ source: 'github:example/skills', git_ref: request.ref ?? 'main', commit: 'c0ffee1234567890',
          candidates: (single ? ['pdf'] : ['pdf', 'writing']).map(name => ({ path: request.path || `skills/${name}`, total_bytes: 2048,
            warnings: name === 'pdf' ? [{ path: 'scripts/check.py', kinds: ['script', 'executable'] }] : [], default_name: name, description: `Tools for ${name}.`, taken: items.some(i => i.item === `skill:${name}` && i.draft !== 'deleted') })) });
      }
      case 'add_import': {
        const request = a.request as T.AddImportRequest;
        if (items.some(i => i.item === `skill:${request.name}` && i.draft !== 'deleted'))
          return Promise.reject({ message: 'Import name already exists', status: 409, unreachable: false });
        imports.imports.push({ name: request.name, source: request.source, ref: request.ref, path: request.path, locked: request.commit ?? 'c0ffee1234567890', state: 'clean' });
        const id = newId();
        content.push({ name: request.name, item: `skill:${request.name}`, id, type: 'import', description: null, draft: 'added', in_baseline: false, path: `${status.repo}/imported/${request.name}`, enabled_harnesses: [], clashes_with_repo: false, tags: [], variants: [] });
        items.push({ item: `skill:${request.name}`, id, in_baseline: false, draft: 'added', unpushed: false, description: null });
        draft.push({ item: `skill:${request.name}`, change: 'added', paths: [`imported/${request.name}/SKILL.md`], fingerprint: 'new' });
        return delay({ name: request.name, old_commit: null, new_commit: 'c0ffee1234567890', changed: true });
      }
      case 'connection_info': return delay('/run/user/1000/sk1ll/daemon.sock', 10);
      case 'adopt': case 'overwrite': {
        const target = a.target as T.ConflictTarget;
        const index = conflicts.findIndex(c => c.harness === target.harness && c.name === target.name && c.conflict_kind === target.kind);
        if (index < 0) return Promise.reject({ message: 'Conflict no longer exists' });
        if (cmd === 'adopt' && !conflicts[index].adoptable) return Promise.reject({ status: 400, message: 'Move edits into the repo’s rules by hand.' });
        const [resolved] = conflicts.splice(index, 1);
        local.conflicts = local.conflicts.filter(c => !(c.harness === resolved.harness && resolved.items.includes(c.item)));
        if (cmd === 'adopt') for (const item of resolved.items) if (!draft.some(entry => entry.item === item)) {
          draft.push({ item, change: 'modified', paths: [`personal/${resolved.name}/SKILL.md`], fingerprint: 'adopted' }); local.drafts.push(item);
        }
        status.headline = local.conflicts.length ? 'conflict' : 'drafting';
        return delay(undefined, 500);
      }
      case 'adopt_displaced': case 'discard_displaced': {
        const index = recovered.findIndex(r => r.id === a.id);
        if (index < 0) return Promise.reject({ message: 'Recovered content no longer exists' });
        const [entry] = recovered.splice(index, 1);
        return delay(cmd === 'adopt_displaced' ? `skill:${entry.name}` : undefined, 500);
      }
      case 'library': case 'edit_library': case 'save_search': case 'delete_search': {
        const answer = libraryAnswer(cmd, a, library, content);
        return 'refused' in answer ? Promise.reject(answer.refused) : delay(answer.value, 60);
      }
      case 'item_history': case 'deleted_items': case 'compare_revisions': case 'preview_restore_revision': case 'restore_revision': return delay(history(cmd, a));
      case 'relations': case 'item_relations': case 'edit_relations': case 'impact': case 'related_imports': {
        const answer = relations.answer(cmd, a) as { refused?: string };
        return answer.refused ? Promise.reject({ status: 400, message: answer.refused }) : delay(answer, 60);
      }
      case 'activity': return delay(activity(a.query as T.ActivityQuery));
      case 'assignment_history': case 'assignment_change': case 'compare_assignments': case 'named_assignments': case 'save_named_assignment':
      case 'rename_named_assignment': case 'delete_named_assignment': case 'preview_assignment_restore': case 'restore_assignment':
        return assignmentHistory.answer(cmd, a)!.then(answer => delay(answer));
      case 'export_config': case 'save_config_file': case 'open_config_file': case 'preview_restore_config': case 'restore_config': {
        const answer = portable(cmd, a);
        return 'refused' in answer ? Promise.reject(answer.refused) : delay(answer.value);
      }
      case 'recovery': case 'preview_recovery_restore': case 'restore_recovered': case 'preview_recovery_discard': case 'discard_reviewed': case 'export_recovered': {
        const answer = recoveryAnswer(cmd, a, recoveryState) as { reject?: unknown };
        return answer.reject ? Promise.reject(answer.reject) : delay(answer, 150);
      }
      default: return Promise.reject({ message: `Unhandled mock command: ${cmd}` });
    }
  }, { shouldMockEvents: true });
  return daemon;
}
