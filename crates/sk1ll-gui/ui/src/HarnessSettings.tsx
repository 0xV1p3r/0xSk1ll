import { useCallback, useState } from 'react';
import { ChevronRight, MoreHorizontal } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { NativeSelect } from '@/components/ui/native-select';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter, useDialogExit } from '@/components/ui/dialog';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import { toast } from './toast';
import { api, errorStatus } from './api';
import { useMutation, useResource } from './hooks';
import { useImpactConfirm } from './impact';
import { plural } from './model';
import { ErrorNotice, Loading, Pending } from './shared';
import { HarnessNameHint, InstanceDialog, type InstanceForm } from './HarnessInstance';
import { formatLabels, harnessNamePattern, harnessNameRule, modeLabels, toolName } from './harnessKinds';
import type { HarnessChange, HarnessChoice, HarnessTakenOut, HarnessView, PlacementView } from './types';

type HarnessPaths = HarnessView['harness'];

// What the table says about where a Harness comes from.
export function harnessOrigin(h: HarnessChoice): string {
  // A preset instance: another config folder of a preset's tool.
  if (!h.preset && h.harness.kind) return `${toolName(h.harness.kind)} · ${h.harness.home}`;
  if (!h.preset) return 'Custom';
  if (h.available && !h.enabled) return h.installed ? 'Built in, off by default' : 'Built in, not detected';
  if (h.configured) return 'Built in, changed by you';
  return h.installed ? 'Detected' : 'Not detected';
}

const placesPath = (value: string) => value === '' || value.startsWith('~/') || value.startsWith('/');
const loadCandidates = () => api.harnessCandidates();

// The Mode column gives way in a narrow window so the actions stay in view; Edit still shows the mode.
const wideOnly = 'hidden @min-[800px]/harnesses:table-cell';

// The Harnesses of this Machine, switched and edited in its machine.toml.
export function HarnessPanel({ revision, editorId, changed, previewInstructions }: {
  revision: number; editorId?: string; changed: () => void; previewInstructions: (harness: string) => void;
}) {
  const settings = useResource(api.harnessSettings, revision);
  // Other config folders of a tool that this app's environment points at (CLAUDE_CONFIG_DIR, ...), not Harnesses yet.
  const candidates = useResource(loadCandidates, revision);
  const [showAll, setShowAll] = useState(false);
  const [editing, setEditing] = useState<{ name: string; harness: HarnessPaths; existing: boolean }>();
  const [change, setChange] = useState<HarnessChange>();
  // A new preset instance: the preset it copies, and the Harness whose Assignment its change copies first.
  const [instanceOf, setInstanceOf] = useState<{ preset: HarnessChoice; form?: InstanceForm }>();
  const [copyFrom, setCopyFrom] = useState<string>();
  // Reopens the form a change came from, as it was submitted; a change without a form has none.
  const [back, setBack] = useState<{ form: () => void }>();
  const endChange = () => { setChange(undefined); setCopyFrom(undefined); setBack(undefined); };
  const open = useMutation(undefined, 'Configuration not opened');
  const edit = (h: HarnessChoice) => setEditing({ name: h.name, harness: h.harness, existing: true });
  const all = settings.data?.harnesses ?? [];
  const visible = all.filter(h => showAll || h.enabled || h.installed || h.configured);
  const hidden = all.length - visible.length;
  return <div className="flex flex-col gap-3 p-3.5">
    <div className="flex flex-wrap items-start justify-between gap-3"><div><h3 className="text-sm font-medium">Harnesses on this Machine</h3>
      <p className="text-sm text-muted-foreground">Saved in {settings.data ? <code className="font-mono text-xs break-all">{settings.data.path}</code> : <code className="font-mono">machine.toml</code>}. Every change is previewed before it is applied.</p></div>
      <div className="flex gap-2"><Button variant="outline" size="sm" disabled={!editorId || open.pending} title={editorId ? undefined : 'Choose a preferred editor below first'}
        onClick={() => void open.run(() => api.openMachineConfig(editorId!))}><Pending pending={open.pending}>Open configuration</Pending></Button>
        <Button size="sm" variant="outline" onClick={() => setEditing({ name: '', existing: false, harness: { kind: null, home: null, skills: null, instructions: null, instructions_format: 'block', mode: 'symlink' } })}>Add Harness</Button></div></div>
    <ErrorNotice title="Could not read the Harnesses" error={settings.error} read={settings} /><ErrorNotice title="Configuration not opened" error={open.error} />
    {settings.loading && !settings.data && <Loading rows={5} />}
    {settings.data && <div id="harness-table" className="@container/harnesses overflow-hidden rounded-lg border"><Table aria-label="Harnesses on this Machine"><TableHeader><TableRow>
      {['On', 'Harness', 'Skills', 'Rules', 'Placed as', 'Source', ''].map((label, i) => <TableHead key={i} className={label === 'Placed as' ? wideOnly : undefined}>{label}</TableHead>)}
    </TableRow></TableHeader><TableBody>{visible.map(h => <TableRow key={h.name}>
      <TableCell><label className="inline-flex min-h-8 min-w-8 cursor-pointer items-center justify-center"><Checkbox checked={h.enabled} aria-label={`Turn on ${h.name}`}
        onCheckedChange={on => setChange({ op: on ? 'enable' : 'disable', name: h.name })} /></label></TableCell>
      <TableCell className="font-medium">{h.name}</TableCell><TableCell><Path value={h.harness.skills} /></TableCell>
      <TableCell><Path value={h.harness.instructions} />
        <p className="text-xs text-muted-foreground">{h.harness.instructions && formatLabels[h.harness.instructions_format]}</p></TableCell>
      <TableCell className={wideOnly}>{modeLabels[h.harness.mode]}</TableCell>
      <TableCell><Badge variant="secondary">{harnessOrigin(h)}</Badge>
        {h.available && <p className="max-w-36 whitespace-normal text-xs text-muted-foreground @min-[800px]/harnesses:max-w-none">{h.enabled ? 'Gets Rules only. It can also get Skills.' : 'Off until you turn it on.'}</p>}</TableCell>
      <TableCell><div className="flex items-center justify-end gap-1">
        {h.available ? <Button variant="outline" size="sm" aria-label={h.enabled ? `Also place Skills in ${h.name}` : `Turn on ${h.name}`} onClick={() => setChange({ op: 'enable', name: h.name })}>{h.enabled ? 'Add Skills' : 'Turn on'}</Button>
          : <Button variant="outline" size="sm" aria-label={`Edit ${h.name}`} onClick={() => edit(h)}>Edit</Button>}
        <DropdownMenu><DropdownMenuTrigger render={<Button size="icon-sm" variant="ghost" aria-label={`Actions for ${h.name}`} />}><MoreHorizontal /></DropdownMenuTrigger>
          <DropdownMenuContent align="end"><DropdownMenuGroup>
            {h.available && <DropdownMenuItem onClick={() => edit(h)}>Edit</DropdownMenuItem>}
            {h.enabled && h.harness.instructions && <DropdownMenuItem onClick={() => previewInstructions(h.name)}>Preview instructions</DropdownMenuItem>}
            {h.preset && <DropdownMenuItem onClick={() => setInstanceOf({ preset: h })}>Add another config folder</DropdownMenuItem>}
          </DropdownMenuGroup>{h.configured && <><DropdownMenuSeparator /><DropdownMenuGroup>
            <DropdownMenuItem variant="destructive" onClick={() => setChange({ op: 'remove', name: h.name })}>{h.preset ? 'Reset to built-in settings' : 'Remove'}</DropdownMenuItem>
          </DropdownMenuGroup></>}</DropdownMenuContent></DropdownMenu></div></TableCell>
    </TableRow>)}</TableBody></Table></div>}
    {!!candidates.data?.length && <section aria-label="Found in the environment" className="flex flex-col gap-2"><div><h4 className="text-sm font-medium">Config folders found in the environment</h4>
      <p className="text-sm text-muted-foreground">Another config folder of a tool, set by a variable in this app's environment. Nothing goes into it until you turn it on.</p></div>
      <ul className="flex flex-col divide-y rounded-lg border">{candidates.data.map(c => <li key={c.name} className="flex flex-wrap items-center justify-between gap-2 p-2.5">
        <div className="flex min-w-0 flex-col gap-0.5"><span className="font-medium">{c.name}</span>
          <span className="text-xs text-muted-foreground">{c.harness.kind} in <code className="font-mono break-all">{c.harness.home}</code>, from {c.var}</span>
          {c.warning && <span className="text-xs text-muted-foreground">Can't be turned on: it {c.warning}.</span>}</div>
        <Button variant="outline" size="sm" disabled={!!c.warning} aria-label={`Turn on ${c.name}`} onClick={() => setChange({ op: 'set', name: c.name, harness: c.harness })}>Turn on</Button></li>)}</ul></section>}
    {(hidden > 0 || showAll) && <div><Button variant="ghost" size="sm" aria-expanded={showAll} aria-controls="harness-table" onClick={() => setShowAll(value => !value)}><ChevronRight data-icon="inline-start" className={cn('transition-transform', showAll && 'rotate-90')} />{showAll ? 'Hide Harnesses not found on this Machine' : `Show ${hidden} more Harness${hidden === 1 ? '' : 'es'}`}</Button></div>}
    {editing && <HarnessDialog initial={editing} preset={all.find(h => h.name === editing.name)?.preset ?? false} taken={all.map(h => h.name)}
      onClose={() => setEditing(undefined)} onSubmit={(next, harness) => { setEditing(undefined); setBack({ form: () => setEditing({ ...editing, name: next.name, harness }) }); setChange(next); }} />}
    {instanceOf && <InstanceDialog preset={instanceOf.preset} initial={instanceOf.form} taken={all.map(h => h.name)} onClose={() => setInstanceOf(undefined)}
      onSubmit={(next, form) => { setInstanceOf(undefined); setBack({ form: () => setInstanceOf({ preset: instanceOf.preset, form }) }); setCopyFrom(form.copy ? instanceOf.preset.name : undefined); setChange(next); }} />}
    {change && <ChangeDialog change={change} preset={all.find(h => h.name === change.name)?.preset} copyFrom={copyFrom} onClose={endChange} onBack={back && (() => { endChange(); back.form(); })} onApplied={() => { endChange(); void settings.refresh(); void candidates.refresh(); changed(); }} />}
  </div>;
}

function HarnessDialog({ initial, preset, taken, onClose, onSubmit }: {
  initial: { name: string; harness: HarnessPaths; existing: boolean }; preset: boolean; taken: string[];
  onClose: () => void; onSubmit: (change: HarnessChange, harness: HarnessPaths) => void;
}) {
  const [name, setName] = useState(initial.name);
  const [skills, setSkills] = useState(initial.harness.skills ?? '');
  const [instructions, setInstructions] = useState(initial.harness.instructions ?? '');
  const [format, setFormat] = useState(initial.harness.instructions_format);
  const [mode, setMode] = useState(initial.harness.mode);
  const [nameError, setNameError] = useState('');
  const [error, setError] = useState('');
  const { close, ...exit } = useDialogExit(onClose);
  const submit = () => {
    setNameError(''); setError('');
    const refuseName = (why: string) => { setNameError(why); document.getElementById('harness-name')?.focus(); };
    const [s, i] = [skills.trim(), instructions.trim()];
    if (!initial.existing && !harnessNamePattern.test(name)) return refuseName(harnessNameRule);
    if (!initial.existing && taken.includes(name)) return refuseName(`${name} already exists. Edit it instead.`);
    if (!s && !i) return setError('Set a skills directory, a Rules path, or both.');
    if (!placesPath(s) || !placesPath(i)) return setError('Paths must be absolute or start with ~/.');
    // A preset or preset instance keeps its kind and config directory; the dialog edits the rest.
    const harness = { kind: initial.harness.kind, home: initial.harness.home, skills: s || null, instructions: i || null, instructions_format: format, mode };
    onSubmit({ op: 'set', name, harness }, harness);
  };
  return <Dialog {...exit} onOpenChange={next => { if (!next) close(); }}>
    <DialogContent><DialogHeader><DialogTitle>{initial.existing ? `Edit ${initial.name}` : 'Add a Harness'}</DialogTitle>
      <DialogDescription>{preset ? 'This Harness is built in. Your changes are saved in machine.toml. Reset to built-in settings undoes them.'
        : initial.harness.kind ? <>Another {toolName(initial.harness.kind)} config folder (<code className="font-mono text-xs break-all">{initial.harness.home}</code>): it keeps its tool and folder, and changes here are saved in machine.toml.</>
        : 'A custom Harness is saved in machine.toml.'} The next step shows what changes in the Harness.</DialogDescription></DialogHeader>
      <form onSubmit={e => { e.preventDefault(); submit(); }}><FieldGroup>
        <Field data-invalid={!!nameError}><FieldLabel htmlFor="harness-name">Name</FieldLabel><Input id="harness-name" required value={name} disabled={initial.existing} onChange={e => { setName(e.target.value); setNameError(''); }} placeholder="agents" aria-invalid={!!nameError} aria-describedby={initial.existing ? undefined : 'harness-name-hint'} />
          {!initial.existing && <HarnessNameHint id="harness-name-hint" error={nameError} />}</Field>
        <Field><FieldLabel htmlFor="harness-skills">Skills directory</FieldLabel><Input id="harness-skills" className="font-mono" value={skills} onChange={e => setSkills(e.target.value)} placeholder="~/.agents/skills" aria-describedby="harness-skills-hint" />
          <FieldDescription id="harness-skills-hint">Absolute, or starting with ~/. Leave empty for none.</FieldDescription></Field>
        <Field><FieldLabel htmlFor="harness-instructions">Rules path</FieldLabel><Input id="harness-instructions" className="font-mono" value={instructions} onChange={e => setInstructions(e.target.value)} placeholder="~/.agents/AGENTS.md" /></Field>
        <Field><FieldLabel htmlFor="harness-format">Rules format</FieldLabel><NativeSelect id="harness-format" value={format} onChange={e => setFormat(e.target.value as HarnessPaths['instructions_format'])}>
          <option value="block">{formatLabels.block}, with all Rules in a section sk1ll manages</option><option value="rules">{formatLabels.rules}, one per Rule in a directory</option></NativeSelect></Field>
        <Field><FieldLabel htmlFor="harness-mode">Place skills as</FieldLabel><NativeSelect id="harness-mode" value={mode} onChange={e => setMode(e.target.value as HarnessPaths['mode'])}>
          <option value="symlink">{modeLabels.symlink} to your skills repo (edits there show up at once)</option><option value="copy">{modeLabels.copy} (updated by sk1ll)</option></NativeSelect></Field>
        <FieldError>{error}</FieldError>
        <DialogFooter><Button type="button" variant="outline" onClick={close}>Cancel</Button><Button type="submit">Preview change</Button></DialogFooter>
      </FieldGroup></form></DialogContent></Dialog>;
}

const changeTitle = (change: HarnessChange, preset: boolean) => ({
  enable: `Turn on ${change.name}?`, disable: `Turn off ${change.name}?`, set: `Save ${change.name}?`, add: `Save ${change.name}?`, remove: preset ? `Reset ${change.name} to its built-in settings?` : `Remove ${change.name} from machine.toml?`,
})[change.op];

// The confirmation step: what sk1ll placed where the change stops syncing, and what sync does next. A disable or
// remove can take that content out first (Take out), or leave it in place, unmanaged. With `copyFrom`, the changed
// Harness first gets that Harness's Assignment, and the preview plans with it. `onBack` returns to the form the change
// came from, offered when the preview refuses it.
export function ChangeDialog({ change, preset = false, copyFrom, onClose, onBack, onApplied }: { change: HarnessChange; preset?: boolean; copyFrom?: string; onClose: () => void; onBack?: () => void; onApplied: () => void }) {
  const copy = copyFrom ? { copy_assignment_from: copyFrom } : {};
  const load = useCallback(() => api.previewHarness(copyFrom ? { change, copy_assignment_from: copyFrom } : { change }), [change, copyFrom]);
  const preview = useResource(load, 0);
  const [failed, setFailed] = useState<string[]>();
  const [notTakenOut, setNotTakenOut] = useState<HarnessTakenOut>();
  const apply = useMutation(undefined, 'Harness change failed');
  const takeOut = useMutation(undefined, 'Files not removed');
  const [applied, setApplied] = useState(false);
  const { close, ...exit } = useDialogExit(() => (applied ? onApplied : onClose)());
  const finish = () => { setApplied(true); close(); };
  // What an earlier attempt said no longer holds.
  const clearAttempt = () => { apply.reset(); takeOut.reset(); setNotTakenOut(undefined); };
  const refreshPreview = () => {
    clearAttempt();
    preview.setData(undefined);
    return preview.refresh();
  };
  const managed = preview.data?.placed.filter(p => p.kind === 'remove').length ?? 0;
  const edited = preview.data?.placed.filter(p => p.kind === 'conflict').length ?? 0;
  const offersTakeOut = (change.op === 'disable' || change.op === 'remove') && managed > 0 && !!preview.data?.before;
  const busy = apply.pending || takeOut.pending;
  const verb = change.op === 'remove' ? preset ? 'reset' : 'remove Harness' : 'turn off';
  const ready = !!preview.data?.fingerprint && !preview.error && !preview.loading && !busy;
  const conflictAware = async <T,>(run: () => Promise<T>) => {
    try {
      return await run();
    } catch (error) {
      if (errorStatus(error) === 409) preview.setData(undefined);
      throw error;
    }
  };
  const impact = useImpactConfirm();
  // Only a change that leaves the Harness off takes its items away.
  const agreed = async () => !preview.data || !!preview.data.after || impact.ask([{ change: { do: 'harness', harness: change.name, enabled: false } }], { title: `Turn off ${change.name}?`, confirm: 'Turn off anyway' });
  const applyChange = async () => { if (!await agreed()) return; clearAttempt(); void apply.run(() => conflictAware(() => api.applyHarness({ change, fingerprint: preview.data?.fingerprint, ...copy })), result => {
    if (result.errors.length) return setFailed(result.errors);
    toast({ title: 'Harness changed', description: 'Its Skills and Rules are up to date.' });
    finish();
  }); };
  const takeOutAndApply = async () => { if (!await agreed()) return; clearAttempt(); void takeOut.run(() => conflictAware(() => api.takeOutHarness({ change, fingerprint: preview.data?.fingerprint })), result => {
    if (!result.applied) return setNotTakenOut(result);
    if (result.errors.length) return setFailed(result.errors);
    toast({ title: change.op === 'remove' ? `${preset ? 'Reset' : 'Removed'} ${change.name}` : `Turned off ${change.name}`, description: `Removed ${plural(result.taken_out.length, 'item')} from it.` });
    finish();
  }); };
  return <Dialog {...exit} onOpenChange={next => { if (!next && !busy) close(); }}>
    <DialogContent busy={busy} className="sm:max-w-2xl"><DialogHeader><DialogTitle>{changeTitle(change, preset)}</DialogTitle>
      <DialogDescription>{preview.data ? <>Changes <code className="font-mono text-xs break-all">{preview.data.path}</code>, then updates the Harness.{!offersTakeOut && ' Files sk1ll placed at paths it no longer uses stay where they are.'}</> : preview.error && !preview.loading ? 'Nothing was changed.' : 'Checking what this change does…'}</DialogDescription></DialogHeader>
      {copyFrom && <p className="text-sm">{change.name} starts with the same Skills and Rules on and off as {copyFrom}, defaults included.</p>}
      <ErrorNotice error={preview.error} title="This change can't be made" />
      {preview.loading && !preview.data && <Loading rows={2} />}
      {preview.data && <div className="flex max-h-[50vh] flex-col gap-4 overflow-y-auto">
        <section aria-label="Already placed"><h3 className="text-sm font-medium">Already placed by sk1ll</h3>
          {preview.data.warnings?.map(warning => <p key={warning} role="status" className="text-sm text-muted-foreground">{warning}</p>)}
          {preview.data.placed.length === 0 ? !preview.data.warnings?.length && <p className="text-sm text-muted-foreground">{preview.data.before ? 'Nothing that sk1ll placed is left behind by this change.' : 'Nothing: this Harness is not in use yet.'}</p> : <>
            <p className="text-sm text-muted-foreground">{offersTakeOut
              ? `Remove files takes them out of ${change.name} and turns its items off under Assignment. They stay in your Library. Keep files leaves them there, and sk1ll no longer updates them.${edited > 0 ? ` ${edited} edited by hand ${edited === 1 ? 'stays' : 'stay'} either way.` : ''}`
              : `These stay where they are, and sk1ll no longer updates them.${edited > 0 ? ` ${edited} edited by hand.` : ''}`}</p>
            <Placements rows={preview.data.placed} placed /></>}
        </section>
        {(!offersTakeOut || preview.data.sync.length > 0) && <section aria-label="What changes in the Harness"><h3 className="text-sm font-medium">What changes in the Harness</h3>
          {preview.data.sync.length === 0 ? <p className="text-sm text-muted-foreground">{preview.data.after ? 'Nothing: the Harness already matches.' : 'Nothing: sk1ll no longer updates this Harness.'}</p>
            : <Placements rows={preview.data.sync} />}
        </section>}</div>}
      <ErrorNotice error={apply.error} /><ErrorNotice error={takeOut.error} />
      {notTakenOut && <section aria-label="Files not removed" className="text-sm"><p className="font-medium">machine.toml was not changed{notTakenOut.left?.length ? `: ${notTakenOut.left.length} placed ${notTakenOut.left.length === 1 ? 'item is' : 'items are'} still there` : ''}. {change.name}'s items are off under Assignment now. Fix what failed, then remove the files again.</p>
        <ul className="mt-1 list-disc pl-5 text-destructive">{[...notTakenOut.errors, ...(notTakenOut.left ?? []).map(p => `Still placed: ${p.dest}`)].map(e => <li key={e} className="break-all">{e}</li>)}</ul></section>}
      {failed && <section aria-label="What failed" className="text-sm"><p className="font-medium">machine.toml was changed, but not everything went through:</p>
        <ul className="mt-1 list-disc pl-5 text-destructive">{failed.map(e => <li key={e} className="break-all">{e}</li>)}</ul></section>}
      <DialogFooter>{failed ? <Button onClick={finish}>Done</Button> : <>
        <Button variant="outline" disabled={busy} onClick={close}>Cancel</Button>
        {preview.error && !preview.loading && onBack && <Button variant="outline" onClick={onBack}>Back</Button>}
        {(apply.error || takeOut.error || preview.error) && !preview.loading && !busy && <Button variant="outline" onClick={() => void refreshPreview()}>Preview again</Button>}
        {offersTakeOut ? <>
          <Button variant="outline" disabled={!ready} onClick={() => void applyChange()}><Pending pending={apply.pending}>Keep files and {verb}</Pending></Button>
          <Button disabled={!ready} onClick={() => void takeOutAndApply()}><Pending pending={takeOut.pending}>Remove files and {verb}</Pending></Button></>
          : <Button disabled={!ready} onClick={() => void applyChange()}><Pending pending={apply.pending}>Apply</Pending></Button>}</>}</DialogFooter>{impact.dialog}
    </DialogContent></Dialog>;
}

const kindLabel: Record<PlacementView['kind'], string> = { create: 'Add', update: 'Update', remove: 'Remove', conflict: 'Edited by hand' };

export function Placements({ rows, placed = false }: { rows: PlacementView[]; placed?: boolean }) {
  return <ul className="mt-2 flex flex-col gap-1.5">{rows.map(p => <li key={`${p.kind}:${p.dest}`} className="flex flex-wrap items-baseline gap-x-2 text-sm">
    <Badge variant={p.kind === 'conflict' ? 'outline' : 'secondary'}>{placed && p.kind === 'remove' ? 'Placed' : kindLabel[p.kind]}</Badge>
    <span>{p.item === 'instructions' ? `Instructions${p.name ? ` (${p.name})` : ''}` : `${p.item === 'skill' ? 'Skill' : 'Rule'} ${p.name}`}</span>
    <code className="font-mono text-xs break-all text-muted-foreground">{p.dest}</code></li>)}</ul>;
}

export function Path({ value }: { value: string | null }) {
  return value ? <code className="font-mono text-xs break-all">{value}</code> : <span className="text-muted-foreground">Not configured</span>;
}
