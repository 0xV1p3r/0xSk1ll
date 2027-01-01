// Adding a preset instance: another config folder of a built-in preset's tool, a Harness of its own.
import { useRef, useState } from 'react';
import { FolderOpen } from 'lucide-react';
import { api } from './api';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter, useDialogExit } from '@/components/ui/dialog';
import { harnessNamePattern, harnessNameRule, toolName } from './harnessKinds';
import type { HarnessChange, HarnessChoice } from './types';


// What the form held, so a rejected preview can lead back to it.
export interface InstanceForm { home: string; name: string; named: boolean; copy: boolean }

// Asks for the folder and a name (the Daemon suggests one from the folder), and whether to start from the preset's
// Assignment. The Daemon derives the instance from the preset as this Machine has it when it previews the change.
/** The rule for a name from the start, and what is wrong with it once refused, in the same place. */
export function HarnessNameHint({ id, error }: { id: string; error: string }) {
  return error ? <FieldError id={id}>{error}</FieldError> : <FieldDescription id={id}>{harnessNameRule}</FieldDescription>;
}

export function InstanceDialog({ preset, initial, taken, onClose, onSubmit }: {
  preset: HarnessChoice; initial?: InstanceForm; taken: string[]; onClose: () => void;
  onSubmit: (change: HarnessChange, form: InstanceForm) => void;
}) {
  const [home, setHome] = useState(initial?.home ?? '');
  const [name, setName] = useState(initial?.name ?? '');
  const [named, setNamed] = useState(initial?.named ?? false);
  // Only a preset that is on has an Assignment to start from; one that is off would copy all off.
  const [copy, setCopy] = useState(initial?.copy ?? preset.enabled);
  const [nameError, setNameError] = useState('');
  const [error, setError] = useState('');
  const kind = preset.harness.kind ?? preset.name;
  const tool = toolName(kind);
  // Only the answer to the latest folder counts, and none once the name was typed. Until it is back, the name shown is
  // the last folder's, so Preview waits.
  const asked = useRef(0);
  const [suggesting, setSuggesting] = useState(false);
  const changeHome = (value: string) => {
    setHome(value);
    if (named) return;
    const ask = ++asked.current;
    if (!value.trim()) { setSuggesting(false); return setName(''); }
    setSuggesting(true);
    const answered = (name: string) => { if (ask === asked.current) { setName(name); setSuggesting(false); } };
    api.suggestInstance({ preset: kind, home: value }).then(suggestion => answered(suggestion.name), () => answered(''));
  };
  const [browsing, setBrowsing] = useState(false);
  const browse = () => {
    setBrowsing(true);
    api.pickFolder(home.trim() || preset.harness.home || undefined)
      .then(folder => { if (folder) { changeHome(folder); setError(''); } })
      .catch((e: unknown) => setError(`The folder chooser could not open: ${e instanceof Error ? e.message : (e as { message?: string })?.message ?? String(e)}`))
      .finally(() => setBrowsing(false));
  };
  const submit = () => {
    setNameError(''); setError('');
    const refuseName = (why: string) => { setNameError(why); document.getElementById('instance-name')?.focus(); };
    const folder = home.trim().replace(/(.)\/+$/, '$1');
    if (!folder.startsWith('~/') && !folder.startsWith('/')) return setError('The config folder must be absolute or start with ~/.');
    if (folder === preset.harness.home) return setError(`${folder} is ${preset.name}'s own config folder; choose another one.`);
    if (!harnessNamePattern.test(name)) return refuseName(harnessNameRule);
    if (taken.includes(name)) return refuseName(`${name} already exists. Choose another name.`);
    if (suggesting) return;
    // The Daemon starts it from the preset as this Machine has it: its paths in the preset's folder move to this one.
    onSubmit({ op: 'add', name, preset: kind, home: folder }, { home, name, named, copy });
  };
  const { close, ...exit } = useDialogExit(onClose);
  return <Dialog {...exit} onOpenChange={next => { if (!next) close(); }}>
    <DialogContent><DialogHeader><DialogTitle>Add another {tool} config folder</DialogTitle>
      <DialogDescription>Another config folder of {tool}, for a second account say, is a Harness of its own with {preset.name}'s settings under that folder. It is saved in machine.toml; the next step shows what changes in the Harness.</DialogDescription></DialogHeader>
      <form onSubmit={e => { e.preventDefault(); submit(); }}><FieldGroup>
        <Field><FieldLabel htmlFor="instance-home">Config folder</FieldLabel><div className="flex gap-2"><Input id="instance-home" className="font-mono" required value={home} onChange={e => changeHome(e.target.value)} placeholder={`${preset.harness.home ?? '~/.tool'}_2`} aria-describedby="instance-home-hint" />
            <Button type="button" variant="outline" disabled={browsing} onClick={browse}><FolderOpen data-icon="inline-start" />Browse…</Button></div>
          <FieldDescription id="instance-home-hint">Choose it with Browse… or type it, absolute or starting with ~/: the folder the tool runs with{preset.name === 'claude' ? ' (CLAUDE_CONFIG_DIR)' : preset.name === 'codex' ? ' (CODEX_HOME)' : preset.name === 'copilot' ? ' (COPILOT_HOME)' : ''}.</FieldDescription></Field>
        <Field data-invalid={!!nameError}><FieldLabel htmlFor="instance-name">Name</FieldLabel><Input id="instance-name" required value={name} onChange={e => { asked.current++; setSuggesting(false); setName(e.target.value); setNamed(true); setNameError(''); }} placeholder={`${preset.name}_2`} aria-invalid={!!nameError} aria-describedby="instance-name-hint" />
          <HarnessNameHint id="instance-name-hint" error={nameError} /></Field>
        <Field orientation="horizontal"><Checkbox id="instance-copy" checked={copy} onCheckedChange={on => setCopy(on)} />
          <FieldLabel htmlFor="instance-copy" className="font-normal">Copy Assignment from {preset.name}</FieldLabel></Field>
        <FieldDescription>{copy ? `It starts with ${preset.name}'s Skills and Rules on and off, defaults included.` : 'It starts with the default for new Harnesses: all Skills and Rules on, unless you changed it.'}</FieldDescription>
        <FieldError>{error}</FieldError>
        <DialogFooter><Button type="button" variant="outline" onClick={close}>Cancel</Button><Button type="submit" disabled={suggesting}>Preview change</Button></DialogFooter>
      </FieldGroup></form></DialogContent></Dialog>;
}
