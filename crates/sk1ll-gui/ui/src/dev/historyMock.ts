// The mock Daemon's item history: a few commits per item, what was deleted, and restoring a revision into the Draft.
import type * as T from '../types';
import { unifiedDiff } from '../textDiff';

type Version = T.Revision & { text: string | null };
type Past = { id: string; item: T.ItemRef; type: T.ContentType; versions: Version[] };
// What restoring changes of the mock Daemon, which holds it.
type State = {
  content: T.ContentEntry[]; items: T.ItemView[]; draft: T.DraftEntry[]; drafts: () => T.ItemRef[]; diffs: Record<string, string>; now: number; repo: string;
  /** The text of an item's main file now. */
  read: (item: T.ItemRef) => string; write: (item: T.ItemRef, text: string) => void;
  blocked: () => boolean;
};
const sha = (text: string) => [...Array(5).keys()].map(n => [...`${n}${text}`].reduce((hash, c) => Math.imul(hash ^ c.charCodeAt(0), 16777619) >>> 0, 2166136261).toString(16).padStart(8, '0')).join('');
const nameOf = (item: string) => item.slice(item.indexOf(':') + 1);
const mainFile = (item: string) => item.startsWith('rule:') ? `${nameOf(item)}.md` : 'SKILL.md';
const document = (name: string, ...lines: string[]) => `---\nname: ${name}\ndescription: Work with this Skill.\n---\n# Instructions\n\n${lines.join('\n')}\n`;

export function historyMock(state: State) {
  const { content, items, draft, now } = state;
  const day = 86400;
  const commit = (item: T.ItemRef, type: T.ContentType, days: number, subject: string, text: string | null, more: Partial<T.Revision> = {}): Version => ({
    commit: sha(`${item}${days}${subject}`), at: now - days * day, subject, author: 'Dev', email: 'dev@example.com', machine: null,
    change: 'modified', item, type, previous: null, matched_by: 'id', merge: false, text, ...more,
  });
  const from = (name: string, source: 'author' | 'message'): Partial<T.Revision> => ({ machine: { name, source }, ...source === 'author' && { author: 'sk1ll', email: `sk1ll@${name}` } });
  const old = (name: string) => document(name, 'Read the whole diff.', 'Check the result.');
  const pasts: Past[] = !content.length ? [] : [
    { id: 'id-code-review', item: 'skill:code-review', type: 'personal', versions: [
      commit('skill:code-review', 'personal', 2, 'commit code-review from laptop', state.read('skill:code-review'), from('laptop', 'message')),
      commit('skill:code-review', 'personal', 9, 'Merge the review checklists', document('code-review', 'Read the whole diff.', 'Use the checklist.', 'Check the result.'), { merge: true }),
      commit('skill:code-review', 'personal', 20, 'Say what it reviews', old('code-review'), { change: 'renamed', previous: 'skill:review' }),
      commit('skill:review', 'personal', 41, 'commit review from workstation', document('review', 'Read the diff.'), from('workstation', 'author')),
      commit('skill:review', 'personal', 60, 'Start a review Skill', document('review', 'TODO'), { change: 'added', matched_by: 'path' }),
    ] },
    { id: 'id-deploy', item: 'skill:deploy', type: 'personal', versions: Array.from({ length: 61 }, (_, n) =>
      commit('skill:deploy', 'personal', 3 + n, `Deploy step ${61 - n}`, n ? document('deploy', `Build image ${61 - n}.`) : state.read('skill:deploy'), n === 60 ? { change: 'added' } : {})) },
    { id: 'id-style', item: 'rule:style', type: 'rule', versions: [commit('rule:style', 'rule', 30, 'House style', 'Prefer small functions.\nUse tabs for indentation.\n', { change: 'added' })] },
    { id: 'id-security', item: 'rule:security', type: 'rule', versions: [commit('rule:security', 'rule', 25, 'Scan for secrets', state.read('rule:security'), { change: 'added' })] },
    { id: 'id-pdf', item: 'skill:pdf', type: 'import', versions: [
      commit('skill:pdf', 'import', 5, 'commit pdf from workstation', state.read('skill:pdf'), from('workstation', 'message')),
      commit('skill:pdf', 'import', 50, 'Import pdf', document('pdf', 'Read the PDF.'), { change: 'added' }),
    ] },
    { id: 'id-changelog', item: 'skill:changelog', type: 'personal', versions: [
      commit('skill:changelog', 'personal', 6, 'commit changelog from laptop', null, { change: 'deleted', ...from('laptop', 'message') }),
      commit('skill:changelog', 'personal', 35, 'Group entries by type', document('changelog', 'List what changed.', 'Group entries by type.')),
      commit('skill:changelog', 'personal', 70, 'Write a changelog', document('changelog', 'List what changed.'), { change: 'added' }),
    ] },
    { id: 'id-tone', item: 'rule:tone', type: 'rule', versions: [
      commit('rule:tone', 'rule', 80, 'Drop the tone Rule', null, { change: 'deleted' }),
      commit('rule:tone', 'rule', 90, 'Add a tone Rule', 'Write plainly.\n', { change: 'added' }),
    ] },
  ];
  const past = (item: string) => {
    const known = content.find(entry => entry.type !== 'unmanaged' && (entry.item === item || entry.id === item) && entry.draft !== 'deleted');
    return pasts.find(value => value.id === (known?.id ?? item) || (!known && value.item === item))
      ?? (known && { id: known.id!, item: known.item!, type: known.type, versions: [] } satisfies Past);
  };
  const entryOf = (value: Past) => content.find(entry => entry.id === value.id && entry.draft !== 'deleted');
  const strip = (version: Version): T.Revision => { const revision: Partial<Version> = { ...version }; delete revision.text; return revision as T.Revision; };
  const refuse = (message: string, status = 400) => Promise.reject({ status, message });
  const versionOf = (value: Past, commit: string) => value.versions.find(version => version.commit === commit);
  const diff = (item: string, before: string | null, after: string | null) => unifiedDiff(mainFile(item), before, after);

  const preview = (value: Past, version: Version, name?: string): T.RestorePreview => {
    const entry = entryOf(value), kind = value.type === 'rule' ? 'rule' : 'skill';
    const item = entry?.item ?? `${kind}:${name ?? nameOf(version.item)}`;
    const text = version.text!.replace(`name: ${nameOf(version.item)}\n`, `name: ${nameOf(item)}\n`);
    const current = entry ? state.read(entry.item!) : null;
    const changes = diff(item, current, text);
    const replaces_draft = !!entry && draft.some(value => value.item === item);
    const blockers: T.Blocker[] = [];
    if (state.blocked()) blockers.push({ kind: 'pull_pending', message: 'pull pending. Finish `sk1ll pull` before syncing Harnesses' });
    if (!entry && content.some(value => value.item === item && value.draft !== 'deleted')) blockers.push({ kind: 'name_taken', message: `The name \`${nameOf(item)}\` is taken. Give it another` });
    if (!changes) blockers.push({ kind: 'unchanged', message: `\`${item}\` is like commit ${version.commit.slice(0, 12)} already` });
    return {
      item, type: entry?.type ?? value.type, id: value.id, commit: version.commit, was: version.item, deleted: !entry, added: entry ? [] : [mainFile(item)], changed: entry && changes ? [mainFile(item)] : [],
      removed: [], import_entry: value.type === 'import' && !!changes, diff: changes, too_large: [], replaces_draft, blockers, fingerprint: sha(JSON.stringify([item, current, text, replaces_draft])),
    };
  };
  const restore = (value: Past, version: Version, shown: T.RestorePreview): T.RestoredRevision => {
    const { item } = shown, name = nameOf(item);
    const text = version.text!.replace(`name: ${nameOf(version.item)}\n`, `name: ${name}\n`);
    const path = value.type === 'rule' ? `instructions/${name}.md` : `${value.type === 'import' ? 'imported' : 'personal'}/${name}`;
    const committed = value.versions[0].text;
    state.write(item, text);
    const entry = entryOf(value);
    const change = entry ? 'modified' : 'added';
    if (entry) entry.draft = change;
    else content.push({ name, item, id: value.id, type: value.type, description: 'Work with this Skill.', draft: change, in_baseline: false, path: `${state.repo}/${path}`, enabled_harnesses: ['claude'], clashes_with_repo: false, tags: [], variants: [] });
    const listed = items.find(value => value.item === item);
    if (listed) listed.draft = change; else items.push({ item, id: value.id, in_baseline: false, draft: change, unpushed: false, description: null });
    const pending = draft.findIndex(value => value.item === item);
    if (pending >= 0) draft.splice(pending, 1); else state.drafts().push(item);
    draft.push({ item, change, paths: [value.type === 'rule' ? path : `${path}/SKILL.md`], fingerprint: `history-${shown.fingerprint}` });
    state.diffs[item] = diff(item, committed, text);
    return { item, id: value.id, commit: version.commit, recovered: shown.replaces_draft ? ['r-history'] : [], left: [] };
  };

  return (cmd: string, args: Record<string, unknown>): unknown => {
    if (cmd === 'deleted_items') return pasts.filter(value => !entryOf(value)).map((value): T.DeletedItem => {
      const [newest] = value.versions, gone = newest.change === 'deleted';
      return { key: value.id, id: value.id, item: newest.item, type: value.type, in_draft: !gone, deleted: gone ? strip(newest) : null, last_commit: value.versions.find(version => version.text !== null)!.commit };
    });
    const request = (args.query ?? args.revision ?? args.request) as T.HistoryQuery & T.CompareQuery & T.RestoreRevisionRequest;
    const value = past(request.item);
    if (!value) return refuse(`no commit has \`${request.item}\` (see \`sk1ll list\`, or \`sk1ll history --deleted\`)`);
    const entry = entryOf(value);
    if (cmd === 'item_history') {
      const start = request.after ? value.versions.findIndex(version => version.commit === request.after) + 1 : 0;
      const page = value.versions.slice(start, start + (request.limit ?? 50));
      return { key: value.id, id: value.id, item: entry?.item ?? value.versions[0]?.item ?? value.item, type: value.type, exists: !!entry, draft: draft.some(d => d.item === entry?.item),
        total: value.versions.length, revisions: page.map(strip), next: start + page.length < value.versions.length ? page.at(-1)!.commit : null, ambiguous: false } satisfies T.ItemHistory;
    }
    if (cmd === 'compare_revisions') {
      const before = versionOf(value, request.from), after = request.to ? versionOf(value, request.to) : undefined;
      if (!before || (request.to && !after)) return refuse("that commit doesn't have this item");
      const now = after ? after.text : entry ? state.read(entry.item!) : null;
      return { before: before.text === null ? null : before.item, after: now === null ? null : after?.item ?? entry!.item, diff: diff(before.item, before.text, now), too_large: [] } satisfies T.Comparison;
    }
    const version = versionOf(value, request.commit);
    if (!version || version.text === null) return refuse("that commit doesn't have this item. Pick an earlier one");
    const shown = preview(value, version, request.as);
    if (cmd === 'preview_restore_revision') return shown;
    if (shown.fingerprint !== request.fingerprint) return refuse(`\`${shown.item}\` changed since you looked. Nothing was restored. Look again`, 409);
    if (shown.blockers.length) return refuse(shown.blockers.map(blocker => blocker.message).join('. '));
    if (shown.replaces_draft && !request.replace_draft) return refuse(`\`${shown.item}\` has Draft changes.`, 409);
    return restore(value, version, shown);
  };
}
