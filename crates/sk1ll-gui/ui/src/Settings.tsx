import { version as appVersion } from '../package.json';
import { AppUpdateSettings } from './AppUpdate';
import { useCallback, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldLabel } from '@/components/ui/field';
import { Checkbox } from '@/components/ui/checkbox';
import { NativeSelect } from '@/components/ui/native-select';
import { setMode, useMode, type Mode } from '@/components/theme-selector';
import { BackupPanel } from './Backup';
import { toast } from './toast';
import { InstructionsDialog } from './SyncDialogs';
import { HarnessPanel, Path } from './HarnessSettings';
import { ConfigurationPanel } from './Portable';
import { api } from './api';
import { useMutation, useResource } from './hooks';
import { Action, Details, ErrorNotice, Loading, Panel, PanelToolbar, SectionTitle } from './shared';
import type { StatusView } from './types';

export function Settings({ revision, status, socket, changed, resolveBackup, canLeave = () => true }: {
  status: StatusView; socket: string; revision: number; changed: () => void; resolveBackup: () => void;
  // False keeps unsaved Library edits (an app update relaunches).
  canLeave?: () => boolean;
}) {
  const mode = useMode();
  const [previewHarness, setPreviewHarness] = useState<string>();
  // The copied text has the Repository too; on screen it is listed once, under This Machine.
  const diagnostics: [string, string | number][] = [
    ['App version', appVersion], ...(status.version ? [['Daemon version', status.version] as [string, string]] : []),
    ['Repository', status.repo], ['Git backup', status.backup ? status.backup.state : 'None'],
    ['Socket', socket], ['Assignment revision', status.assignment_revision],
  ];
  const saveEditor = useMutation(undefined, 'Preferred editor not saved');
  const notifications = useResource(api.notificationsEnabled, revision);
  const saveNotifications = useMutation(undefined, 'Desktop notifications not changed');
  const [preferred, setPreferred] = useState<string>();
  const [refresh, setRefresh] = useState(0);
  const loadEditors = useCallback(() => api.editors(refresh > 0), [refresh]);
  const editorData = useResource(loadEditors, revision);
  return <div className="flex min-w-0 flex-col gap-3.5">
    <Panel label="This Machine"><PanelToolbar><SectionTitle>This Machine</SectionTitle></PanelToolbar>
      <div className="p-3.5"><Details rows={[
        ['Name', status.machine_id], ['Repository', <Path value={status.repo} />],
      ]} /></div>
      <div className="border-t p-3.5">
        <label className="flex items-center gap-2 text-sm">
          <Checkbox checked={notifications.data ?? false} aria-describedby="notifications-hint"
            disabled={notifications.data === undefined || notifications.loading || saveNotifications.pending}
            onCheckedChange={enabled => { void saveNotifications.run(() => api.setNotifications(enabled), notifications.setData); }} />
          Desktop notifications
        </label>
        <p id="notifications-hint" className="mt-1 pl-6 text-sm text-muted-foreground">Sent when an update is blocked by your Draft, commits here and elsewhere have diverged, a Harness has new Conflicts, or an Import check fails.</p>
        <ErrorNotice title="Could not read the notification setting" error={notifications.error} read={notifications} /><ErrorNotice title="Desktop notifications not changed" error={saveNotifications.error} />
      </div>
      <HarnessPanel revision={revision} editorId={preferred ?? editorData.data?.preferred_editor} changed={changed}
        previewInstructions={setPreviewHarness} />
      {previewHarness && <InstructionsDialog harness={previewHarness} onClose={() => setPreviewHarness(undefined)} />}
    </Panel>
    <BackupPanel status={status} changed={changed} resolve={resolveBackup} />
    <Panel label="Editor"><PanelToolbar><SectionTitle>Editor</SectionTitle></PanelToolbar>
      <div className="flex flex-col gap-3 p-3.5"><ErrorNotice title="Could not find the editors" error={editorData.error} read={editorData} /><ErrorNotice title="Preferred editor not saved" error={saveEditor.error} />
        {editorData.loading && !editorData.data && <Loading rows={1} />}
        {editorData.data?.editors.length === 0 && !editorData.loading && <div><p className="mb-3 text-sm text-muted-foreground">No editors found</p><Button variant="outline" onClick={() => { setPreferred(undefined); setRefresh(value => value + 1); }}><RefreshCw data-icon="inline-start" />Refresh editors</Button></div>}
        {!!editorData.data?.editors.length && <Field className="max-w-sm"><FieldLabel htmlFor="preferred-editor">Preferred editor</FieldLabel>
          <div className="flex items-center gap-2"><NativeSelect id="preferred-editor" className="w-full" value={preferred ?? editorData.data.preferred_editor} disabled={saveEditor.pending}
            onChange={e => { const value = e.target.value; void saveEditor.run(() => api.setPreferredEditor(value), () => { setPreferred(value); toast({ title: 'Preferred editor saved' }); }); }}>
            {(['gui', 'terminal', 'system'] as const).map(kind => <optgroup key={kind} label={{ gui: 'GUI', terminal: 'Terminal', system: 'System' }[kind]}>
              {editorData.data?.editors.filter(editor => editor.kind === kind).map(editor => <option key={editor.id} value={editor.id}>{editor.name}</option>)}</optgroup>)}
          </NativeSelect>
          <Button variant="outline" size="icon" aria-label="Refresh editors" title="Refresh editors" disabled={editorData.loading} onClick={() => { setPreferred(undefined); setRefresh(value => value + 1); }}><RefreshCw /></Button></div></Field>}
      </div>

    </Panel>
    <Panel label="Appearance"><PanelToolbar><SectionTitle>Appearance</SectionTitle></PanelToolbar>
      <Field className="max-w-sm p-3.5"><FieldLabel htmlFor="theme">Theme</FieldLabel>
        <NativeSelect id="theme" className="w-full" value={mode} onChange={event => setMode(event.target.value as Mode)}>
          <option value="system">System</option><option value="light">Light</option><option value="dark">Dark</option></NativeSelect></Field>
    </Panel>
    <Panel label="App updates"><PanelToolbar><SectionTitle>App updates</SectionTitle></PanelToolbar>
      <div className="p-3.5"><AppUpdateSettings canLeave={canLeave} /></div>
    </Panel>
    <ConfigurationPanel preferredEditor={preferred ?? editorData.data?.preferred_editor} editors={editorData.data?.editors}
      changed={() => { setPreferred(undefined); changed(); }} />
    <Panel label="Diagnostics"><PanelToolbar><SectionTitle>Diagnostics</SectionTitle>
      <div className="ml-auto"><Action label="Copy diagnostics" doneLabel="Copied" action={() => navigator.clipboard.writeText(
        [...diagnostics, ...(status.last_error ? [['Last error', status.last_error]] : [])].map(([label, value]) => `${label}: ${value}`).join('\n')
      )} /></div></PanelToolbar><div className="p-3.5"><Details rows={diagnostics.filter(([label]) => label !== 'Repository').map(([label, value]) => [label,
        label === 'Socket' ? <code className="font-mono text-xs break-all">{value}</code>
          : value,
      ])} /></div></Panel>
  </div>;
}
