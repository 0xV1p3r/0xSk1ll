// Says what a change would take from items that need it, before it is made (`POST /impact`).
import { useCallback, useEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { api, errorMessage } from './api';
import type { Edit, Shown, useAssignmentWrites } from './assignments';
import { useResource } from './hooks';
import { here } from './machines';
import { own, plural, splitItem } from './model';
import { Confirm, Notice } from './shared';
import type { Impact, ItemId, ItemRef, PlannedChange, RelationsView } from './types';
import { forApp } from './wording';

/** An item in a sentence; a Skill is the usual case, and a Rule can have a Skill's name. */
export const nameOf = (item: ItemRef) => splitItem(item).kind === 'rule' ? `${splitItem(item).name} (Rule)` : splitItem(item).name;
export const namesOf = (items: ItemRef[]) => items.map(nameOf).join(', ');

/** What a change would do, or why that isn't known. `machine`: its name, where the change may be elsewhere. */
type Checked = { machine?: string; impact?: Impact; failed?: string };
export type Planned = { change: PlannedChange; machine?: string };
// An answer that never comes must not hold up the change.
const patience = 5000;
async function check({ change, machine }: Planned): Promise<Checked> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('The Daemon took too long to answer.')), patience); });
  try { return { machine, impact: await Promise.race([api.impact(change), late]) }; } catch (error) { return { machine, failed: errorMessage(error) }; } finally { clearTimeout(timer); }
}
const breaks = ({ impact }: Checked) => !!impact && (impact.required_by.length > 0 || impact.harnesses.some(harness => harness.unmet.length > 0));
const unknown = ({ impact, failed }: Checked) => failed ?? impact?.problem ?? undefined;
const matters = (result: Checked) => breaks(result) || !!unknown(result);

function ImpactDetails({ results }: { results: Checked[] }) {
  const unmet = results.flatMap(({ machine, impact }) => (impact?.harnesses ?? []).filter(harness => harness.unmet.length).map(harness => ({ where: machine ? `${machine} / ${harness.harness}` : harness.harness, unmet: harness.unmet })));
  const requiredBy = [...new Set(results.flatMap(({ impact }) => impact?.required_by ?? []))];
  const problems = results.flatMap(result => { const problem = unknown(result); return problem ? [result.machine && results.length > 1 ? `${result.machine}: ${problem}` : problem] : []; });
  return <>
    {requiredBy.length > 0 && <p className="[overflow-wrap:anywhere]">Required by <span className="font-medium">{namesOf(requiredBy)}</span>.</p>}
    {unmet.length > 0 && <dl aria-label="What would be missing" className="max-h-64 divide-y overflow-y-auto rounded-md border">{unmet.map(({ where, unmet }) => <div key={where} className="flex flex-col gap-1 px-3 py-2 [overflow-wrap:anywhere]">
      <dt className="text-xs text-muted-foreground">{where}</dt>
      {unmet.map(({ item, needs, via }) => <dd key={`${item} ${needs}`}><span className="font-medium">{nameOf(item)}</span> needs <span className="font-medium">{nameOf(needs)}</span>{via.length > 0 && <span className="text-muted-foreground">, through {namesOf(via)}</span>}</dd>)}
    </div>)}</dl>}
    {problems.length > 0 && <Notice tone="warning" title={unmet.length || requiredBy.length ? 'There may be more' : 'Could not work out what needs it'}>
      <ul className="flex flex-col gap-1">{problems.map(problem => <li key={problem}>{forApp(problem)}</li>)}</ul></Notice>}
  </>;
}

type Wording = { title: string; /** The button that goes ahead. */ confirm: string };
type Question = Wording & { results: Checked[]; answer: (goAhead: boolean) => void };
/** Asks before a change that leaves something without what it needs. `ask` resolves to true at once if nothing is lost,
 *  and otherwise to what the user chooses in `dialog`, which the caller renders. */
export function useImpactConfirm() {
  // Two changes can ask at once; their dialogs come one after the other.
  const [questions, setQuestions] = useState<Question[]>([]);
  const waiting = useRef(questions);
  useEffect(() => { waiting.current = questions; }, [questions]);
  const mounted = useRef(false);
  // A screen that goes away with its question open makes no change.
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; waiting.current.forEach(question => question.answer(false)); }; }, []);
  const ask = useCallback(async (planned: Planned[], wording: Wording): Promise<boolean> => {
    const results = (await Promise.all(planned.map(check))).filter(matters);
    if (!results.length) return true;
    if (!mounted.current) return false;
    return new Promise(answer => setQuestions(previous => [...previous, { ...wording, results, answer }]));
  }, []);
  const [question] = questions;
  const settle = (goAhead: boolean) => { question?.answer(goAhead); setQuestions(previous => previous.filter(other => other !== question)); };
  const dialog: ReactNode = <Dialog open={!!question} onOpenChange={open => { if (!open) settle(false); }}><DialogContent>{question && <>
    <DialogHeader><DialogTitle className="[overflow-wrap:anywhere]">{question.title}</DialogTitle>
      <DialogDescription>{question.results.some(breaks) ? 'Other items need what this takes away. They stay on, but may not work as they should.' : 'This may take away something other items need.'}</DialogDescription></DialogHeader>
    <ImpactDetails results={question.results} />
    <DialogFooter><Button variant="outline" onClick={() => settle(false)}>Cancel</Button><Button onClick={() => settle(true)}>{question.confirm}</Button></DialogFooter></>}</DialogContent></Dialog>;
  return { ask, dialog };
}

/** The Item IDs that something in the repo requires. Undefined: not known, so any change may matter. */
function requiredIds(relations: RelationsView | undefined): ReadonlySet<ItemId> | undefined {
  if (!relations || relations.problem) return undefined;
  const required = new Set(relations.items.flatMap(item => item.requires));
  return new Set(relations.items.flatMap(({ item, id }) => id && required.has(item) ? [id] : []));
}
// Turning something on takes nothing away, and nor does turning off what nothing requires.
function mayTakeAway({ changes, replace }: Edit, required: ReadonlySet<ItemId> | undefined): boolean {
  if (!replace && changes.every(change => change.enabled)) return false;
  if (!required) return true;
  return required.size > 0 && (!!replace || changes.some(({ kind, item_id, enabled }) => !enabled && (kind !== 'skill' && kind !== 'rule' || !item_id || required.has(item_id))));
}
function wordingOf(edits: Edit[]): Wording {
  const changes = edits.flatMap(edit => edit.changes).filter(change => !change.enabled);
  const names = new Map(changes.map(({ kind, name, item_id }) => [`${kind} ${item_id}`, kind === 'new_skills_default' ? 'the default for new Skills' : kind === 'new_rules_default' ? 'the default for new Rules' : name ?? item_id]));
  if (edits.some(edit => edit.replace)) return { title: 'Replace this Assignment?', confirm: 'Replace anyway' };
  // A collection goes with the toggles of its members that are cleared for it.
  const sets = edits.flatMap(edit => edit.changes).filter(change => change.kind === 'collection');
  if (new Set(sets.map(change => change.item_id)).size === 1) {
    const [{ name, item_id, enabled }] = sets, to = enabled ? 'on' : 'off';
    return enabled === null ? { title: `Clear ${name ?? item_id}?`, confirm: 'Clear anyway' } : { title: `Turn ${to} ${name ?? item_id}?`, confirm: `Turn ${to} anyway` };
  }
  const what = names.size === 1 ? [...names.values()][0] : plural(names.size, 'item');
  return changes.every(change => change.enabled === null) ? { title: `Use the default for ${what}?`, confirm: 'Use the default anyway' } : { title: `Turn off ${what}?`, confirm: 'Turn off anyway' };
}
type Save = ReturnType<typeof useAssignmentWrites>['write'];
/** Puts the question of `useImpactConfirm` before the writes of an Assignment screen. A change that can't take anything
 *  away is written at once, without asking the Daemon first. `save` itself stays for an Undo, which goes back to what was. */
export function useGuardedWrites(save: Save, { assignments, revision }: { assignments: Record<string, Shown> | undefined; revision: number }) {
  const relations = useResource(api.relations, revision);
  const required = useMemo(() => relations.error ? undefined : requiredIds(relations.data), [relations.error, relations.data]);
  const latest = useRef(assignments);
  useEffect(() => { latest.current = assignments; }, [assignments]);
  const { ask, dialog } = useImpactConfirm();
  /** Whether to go on with `edits`, by Machine, as one question. */
  const agreed = async (edits: { machine: string; edit: Edit }[]) => {
    const risky = edits.filter(({ edit }) => mayTakeAway(edit, required));
    return !risky.length || ask(risky.map(({ machine, edit }) => ({ machine: latest.current && own(latest.current, machine)?.name,
      change: { do: 'assignment', ...machine !== here && { machine }, changes: edit } })), wordingOf(risky.map(({ edit }) => edit)));
  };
  const write: Save = async (machine, edit, options) => {
    if (!mayTakeAway(edit, required)) return save(machine, edit, options);
    if (!await agreed([{ machine, edit }])) return null;
    // Meanwhile other writes may have gone out. A toggle joins them; anything else is checked against what was shown.
    const now = latest.current && own(latest.current, machine)?.revision;
    return save(machine, edit, options.when === 'queue' && now !== undefined ? { ...options, expected: { revision: now } } : { ...options, when: 'idle' });
  };
  return { write, agreed, dialog };
}

function ImpactCheck({ change, found }: { change: PlannedChange; found: (check: { result: Promise<Checked>; shown: boolean }) => void }) {
  const [result, setResult] = useState<Checked>();
  const key = JSON.stringify(change);
  useEffect(() => {
    let alive = true;
    const running = { result: check({ change: JSON.parse(key) as PlannedChange }), shown: false };
    found(running);
    void running.result.then(value => { if (alive) { running.shown = true; setResult(value); } });
    return () => { alive = false; };
  }, [key, found]);
  return <div role="status" className="flex flex-col gap-3 empty:hidden">{!result ? <p className="text-xs text-muted-foreground">Checking what needs it…</p> : matters(result) && <ImpactDetails results={[result]} />}</div>;
}
/** A `Confirm` that also says who needs what `change` takes away. */
export function ConfirmImpact({ change, body, action, ...props }: ComponentProps<typeof Confirm> & { change: PlannedChange }) {
  const running = useRef<{ result: Promise<Checked>; shown: boolean }>(undefined);
  const found = useCallback((check: { result: Promise<Checked>; shown: boolean }) => { running.current = check; }, []);
  return <Confirm {...props} body={<><ImpactCheck change={change} found={found} />{body}</>} action={async () => {
    // Confirmed before the answer was there: that is no agreement to what it says.
    const unseen = running.current && !running.current.shown ? running.current : undefined;
    if (unseen && matters(await unseen.result)) throw new Error('Look at what needs it first, then confirm again.');
    return action();
  }} />;
}
