import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api } from './api';
import { useMutation } from './hooks';
import { pullToast, pushToast, shortSha } from './model';
import { Action, Confirm, Details, ErrorNotice, Panel, PanelToolbar, Pending, SectionTitle, When } from './shared';
import { toast } from './toast';
import type { BackupState, StatusView } from './types';

const states: Record<BackupState, string> = {
  current: 'Has every commit from this Machine', pending: 'Missing commits from this Machine', ahead: 'Has newer commits you can pull',
  diverged: "Diverged: it and this Machine each have commits the other doesn't", unrelated: 'This remote contains a different repo. Nothing is pushed.', refused: 'Refused the commits from this Machine',
};
// The optional Git remote the repo's history is copied to.
export function BackupPanel({ status, changed, resolve }: { status: StatusView; changed: () => void; resolve: () => void }) {
  const { backup } = status;
  const [url, setUrl] = useState('');
  const [editing, setEditing] = useState(false);
  const save = useMutation(changed, 'Backup not set'), mode = useMutation(changed, 'Backup not changed');
  const form = !backup || editing;
  return <Panel label="Git backup"><PanelToolbar><SectionTitle>Git backup</SectionTitle>
    {backup && <div className="ml-auto flex flex-wrap items-start gap-2">
      <Action label="Check now" ariaLabel="Check the backup" failure="Backup not checked" action={api.checkBackup} onDone={changed} doneLabel="Checked" />
      {backup.state === 'pending' && !backup.authorization_required && <Action label="Push to backup" failure="Push failed" action={async () => { toast({ id: 'push', ...pushToast(await api.push()) }); }} onDone={changed} />}
      {backup.state === 'ahead' && <Action variant="default" label="Pull from backup" failure="Pull failed" action={async () => { toast({ id: 'pull', ...pullToast(await api.pull()) }); }} onDone={changed} />}
      {backup.state === 'diverged' && <Button size="sm" onClick={resolve}>Review and merge</Button>}</div>}</PanelToolbar>
    <div className="flex flex-col gap-3 p-3.5">
      <p className="text-sm text-muted-foreground">An optional copy of this Machine's commits in a Git remote. This Machine and the ones linked to it work without it. It holds committed Skills, Rules and Imports, not the Draft, the Assignment or the Harness settings.</p>
      {backup && <><Details rows={[
        ['Remote', <code className="font-mono text-xs break-all">{backup.url}</code>], ['State', states[backup.state]],
        ['Last commit known to be backed up', backup.confirmed ? <><code className="font-mono text-xs">{shortSha(backup.confirmed.commit)}</code>, <When seconds={backup.confirmed.at} /></> : 'None yet'],
      ]} />
      {backup.error && !backup.authorization_required && <ErrorNotice title="Could not reach the backup" error={backup.error} />}
      {status.report.push_refused && <ErrorNotice title="The backup refused the last push" error={status.report.push_refused} />}
      <fieldset disabled={mode.pending} className="grid gap-2">
        <legend className="mb-2 text-sm font-medium">When to back up</legend>
        {([
          ['manual', 'Manual', 'Push only when you ask.'],
          ['on_commit', 'On commit', 'Try once when you commit a Draft here or in the CLI. You can approve the request as you work.'],
          ['automatic', 'Automatic', 'Push new commits in the background, including those from linked Machines. Retry network failures automatically.'],
        ] as const).map(([value, label, hint]) => <label key={value} className="flex items-start gap-2 text-sm">
          <input type="radio" name="backup-mode" className="mt-1 accent-primary" aria-label={label} aria-describedby={`backup-${value}`}
            checked={value === (backup.on_commit ? 'on_commit' : backup.automatic ? 'automatic' : 'manual')}
            onChange={() => void mode.run(() => api.changeBackup(value === 'on_commit' ? { do: 'on_commit' } : { do: 'automatic', enabled: value === 'automatic' }))} />
          <span>{label}<span id={`backup-${value}`} className="block text-muted-foreground">{hint}</span></span>
        </label>)}
      </fieldset>
      <ErrorNotice error={mode.error} /></>}
      {form && <form className="flex max-w-xl flex-col gap-3" onSubmit={event => { event.preventDefault(); void save.run(() => api.changeBackup({ do: 'set', url: url.trim() }), () => { setEditing(false); setUrl(''); toast({ title: 'Backup set' }); }); }}>
        <Field><FieldLabel htmlFor="backup-url">Git remote</FieldLabel><Input id="backup-url" required autoComplete="off" spellCheck={false} value={url} disabled={save.pending} aria-describedby="backup-url-hint" placeholder="git@github.com:me/skills.git" onChange={event => setUrl(event.target.value)} />
          <FieldDescription id="backup-url-hint">Any URL or path that <code className="font-mono">git push</code> takes, empty or already holding this repo.</FieldDescription></Field>
        <ErrorNotice error={save.error} title="Backup not set" />
        <div className="flex gap-2"><Button type="submit" variant={backup ? 'default' : 'outline'} disabled={save.pending}><Pending pending={save.pending}>{backup ? 'Use this remote' : 'Set up backup'}</Pending></Button>
          {backup && <Button type="button" variant="outline" disabled={save.pending} onClick={() => { setEditing(false); save.reset(); }}>Cancel</Button>}</div></form>}
      {backup && !editing && <div className="flex gap-2"><Button size="sm" variant="outline" onClick={() => { setUrl(backup.url); setEditing(true); }}>Change remote</Button>
        <Confirm label="Remove backup" title="Stop backing up?" description="This Machine no longer pushes to or pulls from the remote. The remote keeps what it has, and the history here stays." action={() => api.changeBackup({ do: 'remove' })} onDone={changed} failure="Backup not removed" /></div>}
    </div></Panel>;
}
