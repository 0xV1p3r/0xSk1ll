import { useId, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldLabel } from '@/components/ui/field';
import { NativeSelect } from '@/components/ui/native-select';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { KindBadge } from './shared';
import { own, plural, splitItem } from './model';
import type { HarnessAssignment, ItemView } from './types';

export interface HarnessColumn { machine: string; harness: string; label: string; assignment: HarnessAssignment; note?: string }
type Change = { key: string; label: string; kind?: 'skill' | 'rule'; before: boolean | null; after: boolean | null };
// What replacing `to` with `from` sets differently: both defaults, and every toggle either has, by Item ID.
function changes(from: HarnessAssignment, to: HarnessAssignment, items: ItemView[]): Change[] {
  const defaults = (['new_skills_default', 'new_rules_default'] as const).map((key): Change =>
    ({ key, label: `Default for new ${key === 'new_skills_default' ? 'Skills' : 'Rules'}`, before: to[key], after: from[key] }));
  const toggles = (['skill', 'rule'] as const).flatMap(kind => {
    const [a, b] = kind === 'skill' ? [to.skills, from.skills] : [to.rules, from.rules];
    return [...new Set([...Object.keys(a), ...Object.keys(b)])].map((id): Change => {
      const item = items.find(entry => entry.id === id);
      return { key: `${kind}:${id}`, kind, label: item ? splitItem(item.item).name : id, before: own(a, id) ?? null, after: own(b, id) ?? null };
    });
  });
  return [...defaults, ...toggles].filter(change => change.before !== change.after);
}
const shown = (value: boolean | null) => value === null ? 'Default' : value ? 'On' : 'Off';

/** Picks another Harness, here or on a linked Machine, whose Assignment `target` gets, and shows what that changes. */
export function CopyAssignment({ target, sources, items, close, copy }: {
  target: HarnessColumn; sources: HarnessColumn[]; items: ItemView[]; close: () => void; copy: (from: HarnessColumn) => void;
}) {
  const id = useId();
  const [picked, setPicked] = useState('');
  const source = sources.find(column => JSON.stringify([column.machine, column.harness]) === picked);
  const preview = source && changes(source.assignment, target.assignment, items);
  const { close: leave, ...exit } = useDialogExit(close);
  return <Dialog {...exit} onOpenChange={open => { if (!open) leave(); }}>
    <DialogContent>
      <DialogTitle>Copy Assignment from…</DialogTitle>
      <DialogDescription>{target.label} gets the other Harness's defaults and toggles in place of its own, matched by Item ID. Skills and Rules themselves are not copied.</DialogDescription>
      <Field><FieldLabel htmlFor={`${id}-source`}>Copy from</FieldLabel>
        <NativeSelect id={`${id}-source`} value={picked} onChange={event => setPicked(event.target.value)}>
          <option value="">Select a Harness</option>
          {sources.map(column => <option key={JSON.stringify([column.machine, column.harness])} value={JSON.stringify([column.machine, column.harness])}>{column.label}</option>)}
        </NativeSelect></Field>
      {source?.note && <p className="text-sm text-muted-foreground">{source.note}</p>}
      {preview && <p role="status">{preview.length ? `${plural(preview.length, 'change')} to item toggles and defaults` : 'Both have the same Assignment already.'}</p>}
      {!!preview?.length && <div className="max-h-64 overflow-auto rounded-md border"><Table aria-label="Changes">
        <TableHeader><TableRow><TableHead>Item</TableHead><TableHead>Change</TableHead></TableRow></TableHeader>
        <TableBody>{preview.map(({ key, label, kind, before, after }) => <TableRow key={key}>
          <TableCell className="whitespace-normal [overflow-wrap:anywhere]">{label} {kind && <KindBadge kind={kind} />}</TableCell>
          <TableCell>{shown(before)} <span aria-hidden>→</span><span className="sr-only">to</span> {shown(after)}</TableCell>
        </TableRow>)}</TableBody>
      </Table></div>}
      <DialogFooter>
        <Button variant="outline" onClick={leave}>Cancel</Button>
        <Button disabled={!source || !preview?.length} onClick={() => { if (source) copy(source); }}>Copy Assignment</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
