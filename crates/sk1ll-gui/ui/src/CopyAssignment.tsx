import { useId, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { KindBadge, Notice } from './shared';
import { cellState, own, plural, splitItem, type Membership } from './model';
import type { HarnessAssignment, ItemView } from './types';

export interface HarnessColumn { machine: string; harness: string; label: string; assignment: HarnessAssignment; note?: string }
type Change = { key: string; label: string; kind?: 'skill' | 'rule' | 'collection'; before: string; after: string };
const shown = (value: boolean | null, unset = 'Default') => value === null ? unset : value ? 'On' : 'Off';
// What replacing `to` with `from` sets differently: both defaults, every collection and every toggle either has, by ID.
// `collections`: every Machine's, to name them; `held`: those of the Machine that gets it, which decide there.
function changes(from: HarnessAssignment, to: HarnessAssignment, items: ItemView[], collections: Membership[], held: Membership[]): Change[] {
  const defaults = (['new_skills_default', 'new_rules_default'] as const).map((key): Change =>
    ({ key, label: `Default for new ${key === 'new_skills_default' ? 'Skills' : 'Rules'}`, before: shown(to[key]), after: shown(from[key]) }));
  const sets = [...new Set([...Object.keys(to.collections ?? {}), ...Object.keys(from.collections ?? {})])].map((id): Change =>
    ({ key: `collection:${id}`, kind: 'collection', label: collections.find(c => c.id === id)?.name ?? id, before: shown(own(to.collections ?? {}, id) ?? null, 'Not set'), after: shown(own(from.collections ?? {}, id) ?? null, 'Not set') }));
  const value = (harness: HarnessAssignment, kind: 'skill' | 'rule', id: string) => {
    const { by, explicit, enabled } = cellState({ harnesses: { harness }, new_harnesses_default: false }, 'harness', `${kind}:`, id, held);
    return shown(explicit ? enabled : null, by === 'collection' ? 'Follows a collection' : undefined);
  };
  const toggles = (['skill', 'rule'] as const).flatMap(kind => {
    const [a, b] = kind === 'skill' ? [to.skills, from.skills] : [to.rules, from.rules];
    return [...new Set([...Object.keys(a), ...Object.keys(b)])].map((id): Change => {
      const item = items.find(entry => entry.id === id);
      return { key: `${kind}:${id}`, kind, label: item ? splitItem(item.item).name : id, before: value(to, kind, id), after: value(from, kind, id) };
    });
  });
  return [...defaults, ...sets, ...toggles].filter(change => change.before !== change.after);
}

/** Picks another Harness, here or on a linked Machine, whose Assignment `target` gets, and shows what that changes. */
export function CopyAssignment({ target, sources, items, collections, refused, close, copy }: {
  target: HarnessColumn; sources: HarnessColumn[]; items: ItemView[]; close: () => void;
  /** Each Machine's, by its key. */
  collections: Record<string, Membership[]>;
  /** Why the Machine of `target` takes no change of its collections. */
  refused?: string; copy: (from: HarnessColumn) => void;
}) {
  const id = useId();
  const [picked, setPicked] = useState('');
  const source = sources.find(column => JSON.stringify([column.machine, column.harness]) === picked);
  const preview = source && changes(source.assignment, target.assignment, items, Object.values(collections).flat(), collections[target.machine]);
  const blocked = refused && preview?.some(change => change.kind === 'collection') ? refused : undefined;
  const { close: leave, ...exit } = useDialogExit(close);
  return <Dialog {...exit} onOpenChange={open => { if (!open) leave(); }}>
    <DialogContent>
      <DialogTitle>Copy Assignment from…</DialogTitle>
      <DialogDescription>{target.label} gets the same Skills, Rules and collections turned on and off as the Harness you choose, defaults included. This replaces its current Assignment.</DialogDescription>
      <Field><FieldLabel htmlFor={`${id}-source`}>Copy from</FieldLabel>
        <NativeSelect id={`${id}-source`} value={picked} onChange={event => setPicked(event.target.value)}>
          <option value="">Select a Harness</option>
          {sources.map(column => <option key={JSON.stringify([column.machine, column.harness])} value={JSON.stringify([column.machine, column.harness])}>{column.label}</option>)}
        </NativeSelect></Field>
      {source?.note && <p className="text-sm text-muted-foreground">{source.note}</p>}
      {preview && <p role="status">{preview.length ? `${plural(preview.length, 'change')} ` : 'Both have the same Assignment already.'}</p>}
      {!!preview?.length && <div className="max-h-64 overflow-auto rounded-md border"><Table aria-label="Changes">
        <TableHeader><TableRow><TableHead>Item</TableHead><TableHead>Change</TableHead></TableRow></TableHeader>
        <TableBody>{preview.map(({ key, label, kind, before, after }) => <TableRow key={key}>
          <TableCell className="whitespace-normal [overflow-wrap:anywhere]">{label} {kind && <KindBadge kind={kind} />}</TableCell>
          <TableCell>{before} <span aria-hidden>→</span><span className="sr-only">to</span> {after}</TableCell>
        </TableRow>)}</TableBody>
      </Table></div>}
      {blocked && <Notice tone="warning" title="This Assignment can't be copied there">{blocked}</Notice>}
      <DialogFooter>
        <Button variant="outline" onClick={leave}>Cancel</Button>
        <Button disabled={!source || !preview?.length || !!blocked} onClick={() => { if (source) copy(source); }}>Copy Assignment</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
