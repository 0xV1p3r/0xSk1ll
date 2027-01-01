// This Machine's configuration as a file: exporting it, and restoring one after a review.
import { useCallback, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter, useDialogExit } from '@/components/ui/dialog';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api, errorStatus } from './api';
import { applyPreferences, readPreferences } from './appPreferences';
import { Path, Placements } from './HarnessSettings';
import { formatLabels, modeLabels } from './harnessKinds';
import { useMutation, useResource } from './hooks';
import { plural } from './model';
import { ErrorNotice, Loading, Notice, Panel, PanelToolbar, Pending, SectionTitle } from './shared';
import { toast } from './toast';
import type { AppPreferences, AssignmentRestore, ConfigFile, Editor, HarnessChoice, HarnessEffect, HarnessRestore, LibraryRestore, PathMapping, RestoredMark, RestoreParts, Switched, ToggleKind } from './types';

export function ConfigurationPanel({ preferredEditor, editors, changed }: {
  // Undefined until the app has looked for editors.
  preferredEditor?: string; editors?: Editor[]; changed: () => void;
}) {
  const exporting = useMutation(undefined, 'Configuration not exported');
  const opening = useMutation(undefined, 'Configuration file not opened');
  const [exported, setExported] = useState<{ path: string; warnings: string[] }>();
  const [file, setFile] = useState<ConfigFile>();
  const run = () => { setExported(undefined); void exporting.run(async () => {
    const { text, warnings } = await api.exportConfig({ app: readPreferences(preferredEditor) });
    const path = await api.saveConfigFile(text);
    return path === null ? undefined : { path, warnings };
  }, setExported); };
  return <Panel label="Export and restore"><PanelToolbar><SectionTitle>Export and restore</SectionTitle></PanelToolbar>
    <div className="flex flex-col gap-3 p-3.5">
      <p className="text-sm text-muted-foreground">Save this Machine's Harnesses, Assignment, notifications, favorites, pins, saved searches and app preferences to a file, to restore them here or on another Machine. The file has no credentials, and leaves out the Git backup and linked Machines.</p>
      <div className="flex flex-wrap gap-2">
        <Button id="export-configuration" variant="outline" size="sm" disabled={exporting.pending || opening.pending || !editors} onClick={run}><Pending pending={exporting.pending}>Export configuration</Pending></Button>
        <Button id="restore-configuration" variant="outline" size="sm" disabled={exporting.pending || opening.pending} onClick={() => void opening.run(api.openConfigFile, chosen => { if (chosen) setFile(chosen); })}>
          <Pending pending={opening.pending}>Restore configuration…</Pending></Button>
      </div>
      <ErrorNotice error={exporting.error} title="Configuration not exported" />
      <ErrorNotice error={opening.error} title="Can't open this file" />
      {exported && <Notice title="Configuration exported" tone={exported.warnings.length ? 'warning' : 'success'}>
        <p>Saved to <Path value={exported.path} />.</p>
        {exported.warnings.map(warning => <p key={warning} className="break-words">{warning}</p>)}</Notice>}
      {file && <RestoreDialog file={file} editors={editors ?? []} preferredEditor={preferredEditor}
        onClose={() => setFile(undefined)} onRestored={() => { setFile(undefined); changed(); }} />}
    </div>
  </Panel>;
}

type Part = keyof RestoreParts | 'app';
const partLabel: Record<Part, string> = { harnesses: 'Harnesses', assignment: 'Assignment', notifications: 'Desktop notifications', library: 'Favorites, pins and saved searches', app: 'App preferences' };
const effectLabel: Record<HarnessEffect, string> = { added: 'Added', changed: 'Changed', enabled: 'Turned on', disabled: 'Turned off', unchanged: 'No change' };
const themeLabel = { system: 'System', light: 'Light', dark: 'Dark' };
const onOff = (on: boolean) => on ? 'on' : 'off';

// What restoring the app's preferences changes, as text. An editor that isn't here is left out of `apply`.
function appChanges(wanted: AppPreferences, current: AppPreferences, editors: Editor[]): { rows: string[]; apply: AppPreferences } {
  const rows: string[] = [], apply: AppPreferences = {};
  if (wanted.theme && wanted.theme !== current.theme) { rows.push(`Theme: ${themeLabel[wanted.theme]}`); apply.theme = wanted.theme; }
  if (wanted.sidebar !== undefined && wanted.sidebar !== (current.sidebar ?? true)) { rows.push(`Sidebar: ${wanted.sidebar ? 'open' : 'closed'}`); apply.sidebar = wanted.sidebar; }
  if (wanted.check_updates !== undefined && wanted.check_updates !== current.check_updates) {
    rows.push(`Look for app updates at startup: ${onOff(wanted.check_updates)}`); apply.check_updates = wanted.check_updates;
  }
  if (wanted.editor && wanted.editor !== current.editor) {
    const editor = editors.find(editor => editor.id === wanted.editor);
    rows.push(editor ? `Preferred editor: ${editor.name}` : `Preferred editor: stays as it is, because ${wanted.editor} isn't on this Machine`);
    if (editor) apply.editor = editor.id;
  }
  return { rows, apply };
}

function RestoreDialog({ file, editors, preferredEditor, onClose, onRestored }: {
  file: ConfigFile; editors: Editor[]; preferredEditor?: string; onClose: () => void; onRestored: () => void;
}) {
  const [parts, setParts] = useState<Record<Part, boolean>>({ harnesses: true, assignment: true, notifications: true, library: true, app: true });
  const [mappings, setMappings] = useState<PathMapping[]>([]);
  // What the user typed and hasn't previewed yet, by the path in the file.
  const [typed, setTyped] = useState<Record<string, string>>({});
  const { harnesses, assignment, notifications, library } = parts;
  const load = useCallback(() => api.previewRestoreConfig({ document: file.text, parts: { harnesses, assignment, notifications, library }, mappings }),
    [file, harnesses, assignment, notifications, library, mappings]);
  const preview = useResource(load, 0);
  const restore = useMutation(undefined, 'Configuration not restored');
  const [stopped, setStopped] = useState<{ complete: boolean; paused: string[]; errors: string[]; previous: string | null }>();
  const [done, setDone] = useState(false);
  const { close, ...exit } = useDialogExit(() => (done ? onRestored : onClose)());
  const finish = () => { setDone(true); close(); };
  const data = preview.data;
  const has: Record<Part, boolean> = { harnesses: false, assignment: false, notifications: false, library: false, ...data?.contents, app: !!data?.app };
  const app = data?.app && parts.app ? appChanges(data.app, readPreferences(preferredEditor), editors) : undefined;
  const unpreviewed = Object.entries(typed).some(([from, to]) => data?.paths.find(path => path.from === from)?.to !== to);
  const problems = (data?.problems.length ?? 0) + (data?.harnesses.filter(h => h.problem).length ?? 0);
  // The Daemon has something to do besides what the app does itself.
  const daemonWork = !!data && (data.unfinished || !!data.assignment?.changed || !!data.notifications || marksAdded(data.library) || data.harnesses.some(h => h.effect !== 'unchanged'));
  const changes = daemonWork || Object.keys(app?.apply ?? {}).length > 0;
  const ready = !!data && !preview.error && !preview.loading && !restore.pending && !unpreviewed && problems === 0 && changes;
  const map = (from: string, to: string) => {
    restore.reset();
    setTyped(current => ({ ...current, [from]: to }));
    setMappings(current => [...current.filter(mapping => mapping.from !== from), ...(to === from ? [] : [{ from, to }])]);
  };
  const previewTyped = () => {
    restore.reset();
    // An emptied field means the path as the file has it.
    const next = Object.entries(typed).map(([from, to]) => ({ from, to: to.trim() || from }));
    setTyped(Object.fromEntries(next.map(({ from, to }) => [from, to])));
    setMappings(next.filter(({ from, to }) => from !== to));
  };
  const apply = () => void restore.run(async () => {
    try {
      const result = daemonWork
        ? await api.restoreConfig({ document: file.text, parts: { harnesses, assignment, notifications, library }, mappings, fingerprint: data!.fingerprint })
        : { complete: true, paused: [], errors: [], previous: null };
      // The app's own go last: with the rest refused, nothing changed.
      if (app && result.complete) {
        applyPreferences(app.apply);
        if (app.apply.editor) {
          try { await api.setPreferredEditor(app.apply.editor); } catch { result.errors.push('The preferred editor could not be saved'); }
        }
      }
      return result;
    } catch (error) {
      if (errorStatus(error) === 409) preview.setData(undefined);
      throw error;
    }
  }, result => {
    if (!result.complete || result.errors.length) return setStopped(result);
    toast({ title: 'Configuration restored' });
    finish();
  });
  return <Dialog {...exit} onOpenChange={next => { if (!next && !restore.pending) { if (stopped) finish(); else close(); } }}>
    <DialogContent busy={restore.pending} className="sm:max-w-2xl"><DialogHeader><DialogTitle>Restore configuration</DialogTitle>
      <DialogDescription>From <code className="font-mono text-xs break-all">{file.path}</code>. {stopped ? '' : 'Nothing changes until you choose Restore.'}</DialogDescription></DialogHeader>
      {!stopped && <>
        <ErrorNotice error={preview.error} title="This file can't be restored" />
        {!data && preview.loading && <Loading rows={3} />}
        {data && <div className="flex max-h-[55vh] flex-col gap-4 overflow-y-auto" aria-busy={preview.loading}>
          <fieldset className="flex flex-wrap gap-x-5 gap-y-2"><legend className="mb-1.5 text-sm font-medium">What to restore</legend>
            {(Object.keys(partLabel) as Part[]).map(part => <label key={part} className="flex items-center gap-2 text-sm">
              <Checkbox checked={has[part] && parts[part]} disabled={!has[part] || restore.pending} onCheckedChange={on => { restore.reset(); setParts(current => ({ ...current, [part]: on })); }} />
              {partLabel[part]}{!has[part] && <span className="text-muted-foreground"> (not in this file)</span>}</label>)}
          </fieldset>
          {data.warnings.map(warning => <Notice key={warning} title="Good to know" tone="warning">{warning[0].toUpperCase() + warning.slice(1)}.</Notice>)}
          {data.problems.map(problem => <ErrorNotice key={problem} error={problem} title="This file can't be restored" />)}
          {data.paths.length > 0 && <section aria-label="Paths" className="flex flex-col gap-3"><div><h3 className="text-sm font-medium">Paths to check</h3>
            <p className="text-sm text-muted-foreground">These folders are outside your home folder or don't exist here. Change where they are on this Machine, or leave them: sk1ll creates a missing folder when it first needs it.</p></div>
            {data.paths.map((path, index) => { const id = `restore-path-${index}`; return <Field key={path.from}>
              <FieldLabel htmlFor={id}><code className="font-mono text-xs break-all">{path.from}</code><span className="font-normal text-muted-foreground">{path.harnesses.join(', ')}</span></FieldLabel>
              <div className="flex items-center gap-2"><Input id={id} value={typed[path.from] ?? path.to} disabled={restore.pending} aria-describedby={`${id}-hint`} spellCheck={false}
                onChange={event => { const to = event.target.value; setTyped(current => ({ ...current, [path.from]: to })); }}
                onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); previewTyped(); } }} />
              {path.suggested && <Button variant="outline" size="sm" disabled={restore.pending} onClick={() => map(path.from, path.suggested!)}>Use {path.suggested}</Button>}</div>
              <FieldDescription id={`${id}-hint`}>{path.exists ? 'Exists on this Machine' : "Doesn't exist on this Machine"}</FieldDescription></Field>; })}
            {unpreviewed && <Button variant="outline" size="sm" className="self-start" disabled={restore.pending} onClick={previewTyped}>Update preview</Button>}
          </section>}
          {parts.harnesses && data.harnesses.length > 0 && <section aria-label="Harnesses"><h3 className="text-sm font-medium">Harnesses</h3>
            <ul className="mt-2 flex flex-col gap-2.5">{data.harnesses.map(row => <HarnessRow key={row.name} row={row} />)}</ul>
            {data.kept.length > 0 && <p className="mt-2 text-sm text-muted-foreground">Not in the file, so left as they are: {data.kept.join(', ')}.</p>}
            {data.not_detected.length > 0 && <p className="mt-2 text-sm text-muted-foreground">Detected on the Machine the file comes from, but not here: {data.not_detected.join(', ')}.</p>}
          </section>}
          {data.assignment && <AssignmentChanges assignment={data.assignment} />}
          {data.notifications && <section aria-label="Notifications"><h3 className="text-sm font-medium">Desktop notifications</h3><p className="text-sm">Turned {onOff(data.notifications.after)}.</p></section>}
          {data.library && <LibraryChanges library={data.library} />}
          {app && <section aria-label="App"><h3 className="text-sm font-medium">App preferences</h3>
            {app.rows.length === 0 ? <p className="text-sm text-muted-foreground">No change.</p> : <ul className="text-sm">{app.rows.map(row => <li key={row}>{row}</li>)}</ul>}</section>}
          {data.placed.length > 0 && <section aria-label="Already placed"><h3 className="text-sm font-medium">Already placed by sk1ll</h3>
            <p className="text-sm text-muted-foreground">These stay where they are, and sk1ll no longer updates them.</p><Placements rows={data.placed} placed /></section>}
          {data.sync.length > 0 && <section aria-label="What changes in the Harnesses"><h3 className="text-sm font-medium">What changes in the Harnesses</h3>
            <Placements rows={data.sync} /></section>}
          {!changes && problems === 0 && <p role="status" className="text-sm text-muted-foreground">Nothing to change: this Machine is configured like that already.</p>}
        </div>}
        {problems > 0 && <p role="status" className="text-sm text-destructive">{plural(problems, 'problem')} to solve before you can restore. Change a path, or leave that part out.</p>}
        <ErrorNotice error={restore.error} title="Configuration not restored" />
      </>}
      {stopped && <section aria-label="What failed" className="text-sm"><p className="font-medium">{stopped.complete ? 'The configuration is restored, but not everything went through:' : 'The restore stopped half-way:'}</p>
        <ul className="mt-1 list-disc pl-5 text-destructive">{stopped.errors.map(error => <li key={error} className="break-words">{error}</li>)}</ul>
        {!stopped.complete && <p className="mt-2">{stopped.paused.length > 0 && `Off until you finish: ${stopped.paused.join(', ')}. `}Restore the same file again to finish.{stopped.previous && <> A copy of machine.toml as it was is in <Path value={stopped.previous} />.</>}</p>}</section>}
      <DialogFooter>{stopped ? <Button onClick={finish}>Done</Button> : <>
        <Button variant="outline" disabled={restore.pending} onClick={close}>Cancel</Button>
        {(preview.error || restore.error) && !preview.loading && !restore.pending && <Button variant="outline" onClick={() => { restore.reset(); void preview.refresh(); }}>Preview again</Button>}
        <Button disabled={!ready} onClick={apply}><Pending pending={restore.pending}>Restore</Pending></Button></>}</DialogFooter>
    </DialogContent></Dialog>;
}

// The settings of a Harness in words, to compare them before and after.
function settings({ enabled, harness }: HarnessChoice): [string, string][] {
  return [['On', enabled ? 'Yes' : 'No'], ['Config folder', harness.home ?? 'none'], ['Skills', harness.skills ?? 'none'], ['Rules', harness.instructions ?? 'none'],
    ['Rules format', formatLabels[harness.instructions_format]], ['Place skills as', modeLabels[harness.mode]]];
}

function HarnessRow({ row }: { row: HarnessRestore }) {
  const before = row.before && new Map(settings(row.before));
  const rows = row.after && row.effect !== 'unchanged' ? settings(row.after).filter(([label, value]) => before ? before.get(label) !== value : value !== 'none') : [];
  return <li className="text-sm"><div className="flex flex-wrap items-center gap-2"><span className="font-medium break-all">{row.name}</span>
    <Badge variant={row.problem ? 'destructive' : row.effect === 'unchanged' ? 'outline' : 'secondary'}>{row.problem ? "Can't be restored" : effectLabel[row.effect]}</Badge></div>
    {row.problem && <p className="break-words text-destructive">{row.problem}</p>}
    {rows.length > 0 && <dl className="mt-0.5 grid grid-cols-[auto_1fr] gap-x-3 text-xs">{rows.map(([label, value]) => <div key={label} className="contents">
      <dt className="text-muted-foreground">{label}</dt><dd className="min-w-0 break-all">{before && <><span className="text-muted-foreground">{before.get(label)}</span><span aria-hidden> → </span><span className="sr-only"> becomes </span></>}{value}</dd></div>)}</dl>}
  </li>;
}

const marksAdded = (library: LibraryRestore | null) => !!library && Object.values(library).some(rows => rows.length > 0);
function LibraryChanges({ library }: { library: LibraryRestore }) {
  const marks = [...library.favorites, ...library.pins], absent = [...new Map(marks.filter(mark => !mark.item).map(mark => [mark.id, mark.name ?? mark.id])).values()];
  const nameOf = (mark: RestoredMark) => mark.item ? itemName(mark.item) : mark.name ?? mark.id;
  const rows = [['New favorites', library.favorites.map(nameOf)], ['New pins, after yours', library.pins.map(nameOf)], ['New saved searches', library.searches],
    ['Saved searches replaced', library.replaced]] as const;
  return <section aria-label="Favorites, pins and saved searches"><h3 className="text-sm font-medium">Favorites, pins and saved searches</h3>
    {!marksAdded(library) ? <p className="text-sm text-muted-foreground">No change.</p>
      : <ul className="text-sm">{rows.map(([label, names]) => names.length > 0 && <li key={label} className="break-words">{label}: {names.join(', ')}</li>)}</ul>}
    {absent.length > 0 && <p className="mt-1 text-sm text-muted-foreground">Not in this repo, so their marks are kept until they are: {absent.join(', ')}.</p>}
  </section>;
}

const itemName = (item: string) => item.slice(item.indexOf(':') + 1);

function AssignmentChanges({ assignment }: { assignment: AssignmentRestore }) {
  const changed = (label: string, value: Switched | null) => value ? [`${label} ${onOff(value.after)}`] : [];
  const nameOf = (kind: ToggleKind, id: string) => assignment.missing.find(item => item.kind === kind && item.id === id)?.name ?? id;
  return <section aria-label="Assignment"><h3 className="text-sm font-medium">Assignment</h3>
    {!assignment.changed && <p className="text-sm text-muted-foreground">No change.</p>}
    {assignment.new_harnesses_default && <p className="text-sm">A new Harness starts with everything {onOff(assignment.new_harnesses_default.after)}.</p>}
    {assignment.harnesses.length > 0 && <ul className="mt-1 flex flex-col gap-1 text-sm">{assignment.harnesses.map(h => <li key={h.harness} className="break-words">
      <span className="font-medium">{h.harness}</span>: {[...changed('new Skills', h.new_skills_default), ...changed('new Rules', h.new_rules_default),
        ...h.collections.map(c => `the collection ${c.name ?? nameOf('collection', c.id)} ${c.after === null ? 'not set any more' : onOff(c.after)}`),
        ...(h.on.length ? [`turned on ${h.on.map(itemName).join(', ')}`] : []), ...(h.off.length ? [`turned off ${h.off.map(itemName).join(', ')}`] : [])].join('; ')}
      {!h.synced && <span className="text-muted-foreground"> (not in use here; kept for when it is)</span>}</li>)}</ul>}
    {assignment.missing.length > 0 && <p className="mt-1 text-sm text-muted-foreground">Not in this repo, so their settings are kept until they are: {assignment.missing.map(({ kind, id }) => `${kind === 'collection' ? 'the collection ' : ''}${nameOf(kind, id)}`).join(', ')}.</p>}
  </section>;
}
