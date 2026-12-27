import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api } from './api';
import { useMutation } from './hooks';
import { pullToast, pushToast, shortSha } from './model';
import { Action, Confirm, Details, ErrorNotice, Panel, PanelToolbar, Pending, SectionTitle, When } from './shared';
import { toast } from './toast';
import type { BackupState, StatusView } from './types';

const states: Record<BackupState, string> = {
  current: 'It has every commit of this Machine', pending: "This Machine has commits it doesn't have yet", ahead: 'It has newer commits to pull',
  diverged: 'It and this Machine each have commits the other lacks', unrelated: 'It holds another repo, so nothing goes there', refused: "It refused this Machine's commits",
};
// The optional Git remote the repo's history is copied to.
export function BackupPanel({ status, changed, resolve }: { status: StatusView; changed: () => void; resolve: () => void }) {
  const { backup } = status;
  const [url, setUrl] = useState('');
  const [editing, setEditing] = useState(false);
  const save = useMutation(changed, 'Backup not set'), automatic = useMutation(changed, 'Backup not changed');
  const form = !backup || editing;
  return <Panel label="Git backup"><PanelToolbar><SectionTitle>Git backup</SectionTitle>
    {backup && <div className="ml-auto flex flex-wrap items-start gap-2">
      <Action label="Check" ariaLabel="Check the backup" failure="Backup not checked" action={api.checkBackup} onDone={changed} doneLabel="Checked" />
      {backup.state === 'pending' && <Action label="Push now" failure="Push failed" action={async () => { toast(pushToast(await api.push())); }} onDone={changed} />}
      {backup.state === 'ahead' && <Action variant="default" label="Pull" failure="Pull failed" action={async () => { toast(pullToast(await api.pull())); }} onDone={changed} />}
      {backup.state === 'diverged' && <Button size="sm" onClick={resolve}>Review both sides</Button>}</div>}</PanelToolbar>
    <div className="flex flex-col gap-3 p-3.5">
      <p className="text-sm text-muted-foreground">An optional copy of this Machine's commits in a Git remote. This Machine and the ones linked to it work without it. It holds committed Skills, Rules and Imports, not the Draft, the Assignment or the Harness settings.</p>
      {backup && <><Details rows={[
        ['Remote', <code className="font-mono text-xs break-all">{backup.url}</code>], ['State', states[backup.state]],
        ['Last confirmed commit', backup.confirmed ? <><code className="font-mono text-xs">{shortSha(backup.confirmed.commit)}</code>, <When seconds={backup.confirmed.at} /></> : 'None yet'],
      ]} />
      {backup.error && <ErrorNotice title="Could not reach the backup" error={backup.error} />}
      {status.report.push_refused && <ErrorNotice title="The backup refused the last push" error={status.report.push_refused} />}
      <div><label className="flex items-center gap-2 text-sm"><Checkbox checked={backup.automatic} disabled={automatic.pending} aria-describedby="automatic-hint"
        onCheckedChange={enabled => void automatic.run(() => api.changeBackup({ do: 'automatic', enabled }))} />Back up every commit automatically</label>
        <p id="automatic-hint" className="mt-1 pl-6 text-sm text-muted-foreground">Pushes in the background, and tries again while the remote is out of reach.</p></div>
      <ErrorNotice error={automatic.error} /></>}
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
