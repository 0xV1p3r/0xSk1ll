import { useId, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { NativeSelect } from '@/components/ui/native-select';
import { api, errorMessage, errorStatus } from './api';
import { ErrorNotice, KindBadge, Pending } from './shared';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { plural } from './model';
import type { AssignmentCopyPreview, AssignmentUpdate, Expected, MachineAssignmentCopy } from './types';

interface Props {
  target: string;
  expected: Expected;
  targetHarnesses: string[];
  sources: { id: string; harnesses: string[] }[];
  close: () => void;
  refreshed?: () => Promise<void>;
  copied: (update: AssignmentUpdate) => void;
}

const shown = (value: boolean | null) => value === null ? 'Default' : value ? 'On' : 'Off';
export function CopyAssignment({ target, expected, targetHarnesses, sources, close, copied, refreshed }: Props) {
  const id = useId();
  const [latest, setLatest] = useState<Expected>();
  const [source, setSource] = useState('');
  const [mode, setMode] = useState<MachineAssignmentCopy['mode']>('replace');
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [preview, setPreview] = useState<{ result: AssignmentCopyPreview; body: MachineAssignmentCopy }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const sourceHarnesses = sources.find(machine => machine.id === source)?.harnesses ?? [];
  const fromFor = (to: string) => mapping[to] !== undefined ? (sourceHarnesses.includes(mapping[to]) ? mapping[to] : '') : (sourceHarnesses.includes(to) ? to : '');
  const harnesses = targetHarnesses.flatMap(to => {
    const from = fromFor(to);
    return from ? [{ from, to }] : [];
  });
  const previewHarnesses = preview?.body.harnesses;
  const currentPreview = previewHarnesses?.length === harnesses.length
    && previewHarnesses.every(({ from, to }, i) => from === harnesses[i].from && to === harnesses[i].to) ? preview : undefined;
  const reset = () => { setPreview(undefined); setError(undefined); };

  const submit = async () => {
    setBusy(true);
    setError(undefined);
    const body: MachineAssignmentCopy = { source, mode, expected: latest ?? expected, harnesses };
    try {
      if (currentPreview) copied(await api.copyMachineAssignment(target, {
        ...currentPreview.body, expected: currentPreview.result.target, source_expected: currentPreview.result.source,
      }));
      else setPreview({ result: await api.previewAssignmentCopy(target, body), body });
    } catch (error) {
      setError(errorMessage(error));
      setPreview(undefined);
      if (errorStatus(error) === 409) {
        try {
          const snapshot = await api.assignment(target);
          await refreshed?.();
          setLatest({ revision: snapshot.revision, registration: snapshot.registration });
          setMapping({});
        } catch (reloadError) {
          setError(errorMessage(reloadError));
        }
      }
    } finally {
      setBusy(false);
    }
  };

  const { close: leave, ...exit } = useDialogExit(close);
  return <Dialog {...exit} onOpenChange={open => { if (!open && !busy) leave(); }}>
    <DialogContent busy={busy} className="sm:max-w-lg">
      <DialogTitle>Copy Assignment from…</DialogTitle>
      <DialogDescription>Copy to {target}. Replace copies defaults and explicit toggles. Merge fills unset toggles and keeps the target defaults.</DialogDescription>
      <FieldGroup className="gap-4">
      <Field><FieldLabel htmlFor={`${id}-source`}>Source Machine</FieldLabel>
        <NativeSelect id={`${id}-source`} value={source} disabled={busy} onChange={event => { setSource(event.target.value); setMapping({}); reset(); }}>
          <option value="">Select a Machine</option>
          {sources.map(machine => <option key={machine.id}>{machine.id}</option>)}
        </NativeSelect>
      </Field>
      <Field><FieldLabel htmlFor={`${id}-mode`}>Mode</FieldLabel>
        <NativeSelect id={`${id}-mode`} value={mode} disabled={busy} onChange={event => { setMode(event.target.value === 'merge' ? 'merge' : 'replace'); reset(); }}>
          <option value="replace">Replace</option><option value="merge">Merge</option>
        </NativeSelect>
      </Field>
      {source && targetHarnesses.map(to => <Field key={to}><FieldLabel htmlFor={`${id}-harness-${to}`}>Source Harness for {to}</FieldLabel>
        <NativeSelect id={`${id}-harness-${to}`} value={fromFor(to)} disabled={busy} onChange={event => {
          setMapping(old => ({ ...old, [to]: event.target.value }));
          reset();
        }}>
          <option value="">Skip {to}</option>
          {sourceHarnesses.map(from => <option key={from}>{from}</option>)}
        </NativeSelect>
      </Field>)}
      </FieldGroup>
      {currentPreview && <p role="status">{plural(currentPreview.result.count, 'change')} to item toggles and defaults</p>}
      {!!currentPreview?.result.changes.length && <div className="max-h-64 overflow-auto rounded-md border"><Table aria-label="Changes">
        <TableHeader><TableRow><TableHead>Harness</TableHead><TableHead>Item</TableHead><TableHead>Change</TableHead></TableRow></TableHeader>
        <TableBody>{currentPreview.result.changes.map(({ harness, kind, item_id, name, before, after }) => <TableRow key={JSON.stringify([harness, kind, item_id])}>
          <TableCell>{harness}</TableCell>
          <TableCell title={item_id} className="whitespace-normal [overflow-wrap:anywhere]">{kind === 'skill' || kind === 'rule' ? <>{name ?? item_id} <KindBadge kind={kind} /></> : `Default for new ${kind === 'new_skills_default' ? 'Skills' : 'Rules'}`}</TableCell>
          <TableCell>{shown(before)} <span aria-hidden>→</span><span className="sr-only">to</span> {shown(after)}</TableCell>
        </TableRow>)}</TableBody>
      </Table></div>}
      <ErrorNotice error={error} />
      <DialogFooter>
        <Button variant="outline" disabled={busy} onClick={leave}>Cancel</Button>
        <Button disabled={busy || !source || !harnesses.length || currentPreview?.result.count === 0}
          onClick={() => void submit()}><Pending pending={busy}>{currentPreview ? 'Copy Assignment' : 'Preview changes'}</Pending></Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
