import { useCallback, useState } from 'react';
import { Tabs } from '@base-ui/react/tabs';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, useDialogExit } from '@/components/ui/dialog';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { useMutation, useResource } from './hooks';
import { DiffView, ErrorNotice, Loading, Pending } from './shared';
import { toast } from './toast';

export function InstructionsDialog({ harness, onClose }: { harness: string; onClose: () => void }) {
  const load = useCallback(() => api.renderInstructions(harness), [harness]);
  const preview = useResource(load, 0);
  const { close, ...exit } = useDialogExit(onClose);
  return <Dialog {...exit} onOpenChange={open => { if (!open) close(); }}>
    <DialogContent className="sm:max-w-3xl">
      <DialogHeader><DialogTitle>Preview instructions for {harness}</DialogTitle>
        <DialogDescription>See the proposed files and how they compare with what is on disk.</DialogDescription></DialogHeader>
      <ErrorNotice error={preview.error} />
      {preview.loading && <Loading rows={2} />}
      {preview.data?.length === 0 && <p>No instructions selected for this Harness.</p>}
      {!!preview.data?.length && <Tabs.Root defaultValue={preview.data[0].path}>
        <Tabs.List aria-label="Instruction files" className="flex gap-1 overflow-x-auto border-b">
          {preview.data.map(file => <Tabs.Tab key={file.path} value={file.path} title={file.path}
            className="shrink-0 border-b-2 border-transparent px-3 py-2 font-medium text-muted-foreground data-active:border-primary data-active:text-foreground">
            {file.path.split('/').at(-1)}
          </Tabs.Tab>)}
        </Tabs.List>
        {preview.data.map(file => <Tabs.Panel key={file.path} value={file.path} className="space-y-3 pt-3">
          <p className="break-all font-mono text-xs text-muted-foreground">{file.path}</p>
          <h3 className="font-medium">Rendered file</h3>
          <pre className="max-h-64 overflow-auto rounded-md border bg-card p-3 font-mono text-xs leading-5">{file.next_content}</pre>
          <h3 className="font-medium">On disk vs next update</h3>
          {file.differs ? <DiffView diff={file.diff} label="Instruction diff" className="max-h-64" />
            : <p className="text-muted-foreground">Matches the file on disk.</p>}
        </Tabs.Panel>)}
      </Tabs.Root>}
    </DialogContent>
  </Dialog>;
}

const actionKinds = ['create', 'update', 'remove', 'conflict'] as const;
const actionLabels: Record<(typeof actionKinds)[number], string> = { create: 'Add', update: 'Update', remove: 'Remove', conflict: 'Conflict' };
const itemKinds: Record<string, string> = { skill: 'Skill', rule: 'Rule', instructions: 'instructions' };

export function SyncDialog({ onClose, changed }: { onClose: () => void; changed: () => void }) {
  const preview = useResource(api.previewSync, 0);
  const apply = useMutation();
  const [replanned, setReplanned] = useState(false);
  const actions = preview.data?.actions;
  const changedPlacement = preview.data?.changed;
  const completed = preview.data?.completed?.length ?? 0;
  const { close, ...exit } = useDialogExit(onClose);
  return <Dialog {...exit} onOpenChange={open => { if (!open && !apply.pending) close(); }}>
    <DialogContent busy={apply.pending} className="sm:max-w-2xl">
      <DialogHeader><DialogTitle>Update Harnesses</DialogTitle>
        <DialogDescription>Writes your Skills and Rules into this Machine's Harnesses. It doesn't contact linked Machines or the backup.</DialogDescription></DialogHeader>
      <ErrorNotice error={preview.error} />
      {preview.error && <Button variant="outline" size="sm" className="justify-self-start" aria-disabled={preview.loading} onClick={() => { if (!preview.loading) void preview.refresh(); }}><Pending pending={preview.loading}>Preview again</Pending></Button>}
      {preview.loading && <Loading rows={2} />}
      {replanned && <p role="status">{changedPlacement
        ? `${completed} ${completed === 1 ? 'change was' : 'changes were'} applied, then ${changedPlacement.name} changed. Review what is left.`
        : 'Something changed since this list was made. Review the new list before you apply it.'}</p>}
      {!!preview.data?.errors?.length && <ul aria-label="Placement errors" className="text-destructive">
        {preview.data.errors.map((error, index) => <li key={index}>{error}</li>)}
      </ul>}
      {actions && <>
        <dl className="grid grid-cols-4 gap-2">
          {actionKinds.map(kind => {
            const count = actions.filter(action => action.kind === kind).length;
            return <div key={kind} className="rounded-md border p-2">
              <dt className="text-muted-foreground">{actionLabels[kind]}</dt>
              <dd className={cn('font-medium tabular-nums', !count ? 'text-muted-foreground' : kind === 'conflict' ? 'text-warning-foreground' : kind === 'remove' && 'text-destructive-foreground')}>{count}</dd>
            </div>;
          })}
        </dl>
        {actions.length ? <ul className="max-h-72 divide-y overflow-auto rounded-md border">
          {actions.map(action => <li key={JSON.stringify([action.harness, action.item, action.dest])} className="space-y-1 p-3">
            <p><span className="font-medium">{actionLabels[action.kind]}</span> {itemKinds[action.item]} {action.name} in {action.harness}</p>
            <p className="break-all font-mono text-xs text-muted-foreground">{action.dest}</p>
            {action.kind === 'conflict' && <p className="text-muted-foreground">Left as it is. Choose a version in Conflicts.</p>}
          </li>)}
        </ul> : <p>Every Harness is up to date.</p>}
      </>}
      <DialogFooter>
        <Button variant="outline" disabled={apply.pending} onClick={close}>Cancel</Button>
        <Button disabled={preview.loading || !preview.data?.fingerprint || !actions?.some(action => action.kind !== 'conflict') || apply.pending}
          onClick={() => void apply.run(async () => {
            try {
              const result = await api.syncNow(preview.data!.fingerprint!);
              if (result.fingerprint) {
                preview.setData(result);
                setReplanned(true);
                if (result.changed) changed();
                return;
              }
              toast(result.errors?.length
                ? { title: 'Harnesses updated with errors', description: result.errors.join('\n'), tone: 'destructive' }
                : { title: 'Harnesses updated', description: result.conflicts.length ? `${result.conflicts.length} ${result.conflicts.length === 1 ? 'conflict' : 'conflicts'} remaining.` : undefined });
            } catch (error) {
              toast({ title: 'Harnesses not updated', description: errorMessage(error), tone: 'destructive' });
              return;
            }
            changed();
            close();
          })}><Pending pending={apply.pending}>Apply</Pending></Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>;
}
