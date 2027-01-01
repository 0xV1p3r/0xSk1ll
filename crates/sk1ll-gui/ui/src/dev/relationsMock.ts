// The mock Daemon's relations: what its items need of each other, and what a change would do to that. Everything is worked
// out from the mock's own content and Assignments, so it changes as they do. Only the `relations` scenario declares any.
import type * as T from '../types';
import { cellState, type Membership } from '../model';

type Declared = { id: T.ItemId | null; item: T.ItemRef; kind: T.RelationKind; source?: string };
// By the Item ID of the item that declares them.
type Declarations = Record<T.ItemId, Declared[]>;
export interface RelationsState { declared: Declarations; problem: string | null }
type Daemon = {
  seeded: boolean; content: T.ContentEntry[]; draft: T.DraftEntry[]; report: T.MachineReport; diffs: Record<string, string>;
  assignments: Record<string, T.AssignmentSnapshot>; peers: () => T.PeerView[];
  /** The text of an item's main file now. */
  read: (item: T.ItemRef) => string;
  /** Makes the changes to a Machine's Assignment, as a write of them would. */
  apply: (machine: string, assignment: T.Assignment, changes: T.AssignmentChanges) => void;
  /** A Machine's collections. */
  collections: (machine: string) => Membership[];
};
const file = 'other:relations.toml';
// What the scenario's items say of others, after the text they have anyway.
export const relationTexts: Record<T.ItemRef, string> = {
  'skill:code-review': '\nHand the result to the `release-notes` Skill.',
  'skill:deploy': '\nRun the `code-review` Skill before you start.',
  'skill:release-notes': '\nFollow the `changelog` Skill for the wording.',
  'skill:pdf': '\nCheck the extracted text with the `code-review` Skill.',
};
const seed = (): Declarations => ({
  'id-code-review': [{ id: 'id-style', item: 'rule:style', kind: 'requires' }, { id: 'id-pdf', item: 'skill:pdf', kind: 'recommends' }],
  'id-deploy': [{ id: 'id-code-review', item: 'skill:code-review', kind: 'requires' }, { id: 'id-release-notes', item: 'skill:release-notes', kind: 'requires' },
    { id: null, item: 'skill:rollback', kind: 'requires', source: 'github:example/skills' }, { id: 'id-security', item: 'rule:security', kind: 'recommends' }],
  'id-release-notes': [{ id: 'id-deploy', item: 'skill:deploy', kind: 'requires' }],
});
// The Skills of `github:example/skills`, each with the line that mentions another.
const source: Record<string, { description: string; mentions: [name: string, line: number, text: string][] }> = {
  pdf: { description: 'Tools for pdf.', mentions: [['forms', 14, 'Use the `forms` Skill to fill one in.'], ['deploy', 21, 'Ship it with `/deploy`.'], ['ocr', 9, 'Run `/ocr` on a scan first.'], ['writing', 30, 'Sum it up with `/writing`.']] },
  forms: { description: 'Fills in PDF forms.', mentions: [['layout', 6, 'Keep the page as it is with `/layout`.']] },
  layout: { description: 'Keeps the layout of a page.', mentions: [] },
  writing: { description: 'Tools for writing.', mentions: [] },
};

export function relationsMock(daemon: Daemon) {
  const { content, draft, report, assignments } = daemon;
  const state: RelationsState = { declared: daemon.seeded ? seed() : {}, problem: null };
  let baseline = structuredClone(state.declared), edits = 0;
  const entries = () => content.filter(entry => entry.type !== 'unmanaged' && entry.draft !== 'deleted');
  const byRef = (item: T.ItemRef) => entries().find(entry => entry.item === item);
  const byId = (id: T.ItemId | null) => id === null ? undefined : entries().find(entry => entry.id === id);
  const evidence = (item: T.ItemRef, name: string): T.Evidence[] => daemon.read(item).split('\n')
    .flatMap((text, i) => text.includes(`\`${name}\``) ? [{ path: item.startsWith('rule:') ? `${item.slice(5)}.md` : 'SKILL.md', line: i + 1, text: text.trim() }] : []);
  const mentioned = (item: T.ItemRef) => [...daemon.read(item).matchAll(/the `([a-z][\w-]*)` Skill/g)].map(match => `skill:${match[1]}`).filter(other => other !== item);

  const outgoing = (entry: T.ContentEntry): T.Outgoing[] => {
    const declared = (state.declared[entry.id!] ?? []).map((value): T.Outgoing => {
      const now = byId(value.id) ?? byRef(value.item), target = now?.item ?? value.item;
      return { kind: value.kind, target, id: now?.id ?? value.id, present: !!now, ...!now && value.source && { source: value.source }, evidence: evidence(entry.item!, target.slice(target.indexOf(':') + 1)) };
    });
    const found = daemon.seeded ? [...new Set(mentioned(entry.item!))].filter(item => !declared.some(value => value.target === item)) : [];
    const order: T.LinkKind[] = ['requires', 'recommends', 'refers'];
    return [...declared, ...found.map((target): T.Outgoing => ({ kind: 'refers', target, id: byRef(target)?.id ?? null, present: !!byRef(target), evidence: evidence(entry.item!, target.slice(6)) }))]
      .sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind));
  };
  const requires = (item: T.ItemRef) => { const entry = byRef(item); return entry ? outgoing(entry).filter(link => link.kind === 'requires').map(link => link.target) : []; };
  // Everything an item needs, itself or through others, each by the shortest way there.
  const needs = (item: T.ItemRef) => {
    const found = new Map<T.ItemRef, T.ItemRef[]>(), queue: { at: T.ItemRef; via: T.ItemRef[] }[] = [{ at: item, via: [] }];
    for (let next; (next = queue.shift());) for (const target of requires(next.at)) {
      if (target === item || found.has(target)) continue;
      found.set(target, next.via);
      queue.push({ at: target, via: [...next.via, target] });
    }
    return found;
  };
  const cyclesOf = (item: T.ItemRef) => {
    const cycles: T.ItemRef[][] = [];
    const walk = (path: T.ItemRef[]) => { for (const target of requires(path.at(-1)!)) if (target === item) cycles.push(path); else if (!path.includes(target)) walk([...path, target]); };
    walk([item]);
    return cycles;
  };

  // A Machine as `/impact` looks at it: what is in its repo, its Assignment and its collections.
  type World = { assignment: T.Assignment; collections: Membership[]; gone?: T.ItemRef };
  const applies = (item: T.ItemRef, harness: string) => !(item === 'rule:security' && harness === 'claude');
  const isOn = (world: World, harness: string, item: T.ItemRef) => {
    const entry = byRef(item);
    return !!entry && item !== world.gone && applies(item, harness) && cellState(world.assignment, harness, item, entry.id, world.collections).enabled;
  };
  const unmet = (world: World, harness: string, item: T.ItemRef): T.Unmet[] => [...needs(item)].flatMap(([target, via]): T.Unmet[] => {
    if (isOn(world, harness, target)) return [];
    return [{ needs: target, via, why: !byRef(target) || target === world.gone ? 'missing' : !applies(target, harness) ? 'not_applicable' : 'off' }];
  });
  const here = (): World => ({ assignment: assignments.here, collections: daemon.collections('here') });

  const itemRelations = (entry: T.ContentEntry): T.ItemRelations => {
    const item = entry.item!, others = entries().filter(other => other !== entry);
    const incoming = others.flatMap((other): T.Incoming[] => outgoing(other).filter(link => link.target === item).map(link => ({ kind: link.kind, item: other.item!, id: other.id, evidence: link.evidence })));
    const by = (kind: T.LinkKind) => incoming.filter(link => link.kind === kind).map(link => link.item);
    const collections = daemon.collections('here').filter(value => value.members.has(entry.id!)).map(({ id, name }) => ({ id, name }));
    return { item, id: entry.id, outgoing: outgoing(entry), incoming, collections, cycles: cyclesOf(item), problem: state.problem,
      harnesses: report.harnesses.map(({ name }) => ({ harness: name, enabled: isOn(here(), name, item), unmet: unmet(here(), name, item) })),
      deletion: { required_by: others.filter(other => needs(other.item!).has(item)).map(other => other.item!), recommended_by: by('recommends'), referred_by: by('refers'),
        harnesses: report.harnesses.map(({ name }) => name).filter(name => isOn(here(), name, item)), collections } };
  };
  const view = (): T.RelationsView => {
    const cycles = new Map(entries().flatMap(entry => cyclesOf(entry.item!).map(cycle => [[...cycle].sort().join(), cycle] as const)));
    return { cycles: [...cycles.values()], problem: state.problem, items: entries().map((entry): T.RelationSummary => {
      const links = outgoing(entry), required = links.filter(link => link.kind === 'requires');
      return { item: entry.item!, id: entry.id, requires: required.map(link => link.target), missing: required.filter(link => !link.present).map(link => link.target),
        unmet_in: report.harnesses.map(({ name }) => name).filter(name => isOn(here(), name, entry.item!) && unmet(here(), name, entry.item!).length > 0), suggestions: links.filter(link => link.kind === 'refers').length };
    }) };
  };

  const impact = (change: T.PlannedChange): T.Impact | { refused: string } => {
    const machine = change.do === 'assignment' ? change.machine ?? 'here' : 'here';
    const peer = machine === 'here' ? undefined : daemon.peers().find(value => value.id === machine);
    if (machine !== 'here' && !peer?.assignment) return { refused: 'no such linked Machine' };
    const harnesses = (peer ? peer.report?.harnesses ?? [] : report.harnesses).map(harness => harness.name);
    const before: World = { assignment: assignments[machine], collections: daemon.collections(machine) };
    const after: World = { assignment: structuredClone(before.assignment), collections: structuredClone(before.collections) };
    if (change.do === 'assignment') daemon.apply(machine, after.assignment, change.changes);
    else if (change.do === 'harness') after.assignment.harnesses[change.harness] = { new_skills_default: change.enabled, new_rules_default: change.enabled, skills: {}, rules: {} };
    else if (change.do === 'delete_item') after.gone = change.item;
    else if (change.do === 'delete_collection') after.collections = after.collections.filter(value => value.id !== change.id);
    else {
      const edited = after.collections.find(value => value.id === change.edit.id);
      if (!edited) return { refused: 'no such collection' };
      const { add = [], remove = [], remove_ids = [] } = change.edit;
      edited.members = new Set([...[...edited.members].filter(id => !remove.includes(byId(id)?.item ?? '') && !remove_ids.includes(id)), ...add.flatMap(item => byRef(item)?.id ?? [])]);
    }
    const items = entries().map(entry => entry.item!);
    const unknown = !!peer && !peer.report?.collections && Object.values(after.assignment.harnesses).some(value => Object.keys(value.collections ?? {}).length > 0);
    return {
      problem: state.problem ?? (unknown ? `the collections of ${peer.name} are not known` : null),
      required_by: change.do === 'delete_item' ? items.filter(item => item !== change.item && needs(item).has(change.item)) : [],
      harnesses: harnesses.map((harness): T.HarnessImpact => ({ harness,
        on: items.filter(item => !isOn(before, harness, item) && isOn(after, harness, item)), off: items.filter(item => isOn(before, harness, item) && !isOn(after, harness, item)),
        unmet: items.filter(item => isOn(after, harness, item)).flatMap(item => {
          const lacked = unmet(before, harness, item).map(value => value.needs);
          return unmet(after, harness, item).filter(value => !lacked.includes(value.needs)).map(value => ({ item, ...value }));
        }) })).filter(value => value.on.length || value.off.length || value.unmet.length),
    };
  };

  const line = (id: string, links: Declared[] = []) => `"${id}" = [${links.map(link => `{ ${link.kind} = ${JSON.stringify(link.item)}${link.source ? `, source = ${JSON.stringify(link.source)}` : ''} }`).join(', ')}]`;
  const unlist = () => {
    const pending = draft.findIndex(value => value.item === file);
    if (pending >= 0) draft.splice(pending, 1);
    report.drafts = report.drafts.filter(value => value !== file);
  };
  const edit = ({ item, set = [], remove = [] }: T.EditRelations): T.ItemRelations | { refused: string } => {
    const entry = byRef(item);
    if (!entry?.id) return { refused: `No item named \`${item}\`` };
    if (set.some(value => value.target === item)) return { refused: 'an item has no relation to itself' };
    const named = (link: Declared) => byId(link.id)?.item ?? link.item;
    const kept = (state.declared[entry.id] ?? []).filter(link => !remove.includes(named(link)) && !set.some(value => value.target === named(link)));
    state.declared[entry.id] = [...kept, ...set.map((value): Declared => ({ id: byRef(value.target)?.id ?? null, item: value.target, kind: value.kind, ...value.source && { source: value.source } }))];
    unlist();
    const changed = [...new Set([...Object.keys(baseline), ...Object.keys(state.declared)])].map(id => [line(id, baseline[id]), line(id, state.declared[id])]).filter(([old, now]) => old !== now);
    if (changed.length) {
      draft.push({ item: file, change: 'modified', paths: ['relations.toml'], fingerprint: `relations-${++edits}` });
      report.drafts.push(file);
      daemon.diffs[file] = `@@ -1,${changed.length} +1,${changed.length} @@\n${changed.map(([old, now]) => `-${old}\n+${now}`).join('\n')}`;
    }
    return itemRelations(entry);
  };
  const related = ({ paths }: T.RelatedImportsRequest): T.RelatedImports => {
    const chosen = paths.map(path => path.split('/').at(-1)!), found = new Map<string, T.RelatedImport>();
    const queue = daemon.seeded ? [...chosen] : [], seen = new Set(queue);
    for (let name; (name = queue.shift());) for (const [target, at, text] of source[name]?.mentions ?? []) {
      if (chosen.includes(target)) continue;
      const known = found.get(target), seenIn = { path: 'SKILL.md', line: at, text };
      if (known) { known.mentioned_by.push(name); known.evidence.push(seenIn); }
      else found.set(target, { name: target, path: source[target] ? `skills/${target}` : null, description: source[target]?.description ?? null, installed: byRef(`skill:${target}`)?.item ?? null, mentioned_by: [name], evidence: [seenIn] });
      if (!seen.has(target)) { seen.add(target); queue.push(target); }
    }
    return { related: [...found.values()].sort((a, b) => Number(!a.path) - Number(!b.path)) };
  };

  return {
    state,
    /** `relations.toml` was committed, or its changes were discarded. */
    settled: (committed: boolean) => { if (committed) baseline = structuredClone(state.declared); else state.declared = structuredClone(baseline); },
    answer: (cmd: string, args: Record<string, unknown>): object => {
      if (cmd === 'relations') return view();
      if (cmd === 'item_relations') {
        const entry = byRef(args.item as string);
        return entry ? itemRelations(entry) : { refused: `No item named \`${args.item as string}\`` };
      }
      if (cmd === 'edit_relations') return edit(args.request as T.EditRelations);
      if (cmd === 'impact') return impact(args.change as T.PlannedChange);
      return related(args.request as T.RelatedImportsRequest);
    },
  };
}
