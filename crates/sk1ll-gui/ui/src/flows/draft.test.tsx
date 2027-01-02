// Reviewing this Machine's Draft: Commit, Discard changes, Push, and getting past a Blocked pull by keeping one version.
import { expect, it } from 'vitest';
import { act, screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, nav, notify } from './harness';

it('commits the reviewed selection and refuses to commit once the Draft changed under the dialog', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft' });
  await heading('Draft');
  // Friendly names, kinds and line counts without diff headers.
  expect(await screen.findByLabelText('+6 / −0')).toBeTruthy();
  expect(screen.getByLabelText('+2 / −1')).toBeTruthy();
  const row = within(screen.getByRole('checkbox', { name: 'Select skill:release-notes' }).closest('div')!);
  expect(row.getByText('release-notes')).toBeTruthy();
  expect(row.getByText('Skill')).toBeTruthy();
  expect(row.getByText('Added')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Expand all diffs' }));
  expect(screen.getByRole('button', { name: 'Diff for rule:style' }).getAttribute('aria-expanded')).toBe('true');
  expect(screen.getByLabelText('Unified diff for rule:style').textContent).toContain('Use two spaces for indentation.');

  const trigger = screen.getByRole('button', { name: 'Commit (2)' });
  await user.click(trigger);
  let commit = await dialog('Commit changes');
  expect((commit.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('commit release-notes, style from workstation');
  // The rows say what a commit takes; the first look is at the diffs.
  expect(commit.getByRole('button', { name: /^release-notes\s*Skill\s*Added\s*\+6/ })).toBeTruthy();
  expect(document.activeElement).toBe(commit.getByRole('button', { name: 'Expand all diffs' }));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(document.activeElement).toBe(trigger));

  await user.click(trigger);
  commit = await dialog('Commit changes');
  await user.clear(commit.getByRole('textbox', { name: 'Message' }));
  await user.type(commit.getByRole('textbox', { name: 'Message' }), 'Tighten the style rule');
  // A Draft that can't be read again can't be confirmed.
  daemon.override('draft', () => Promise.reject({ message: 'Draft refresh failed' }));
  await notify('draft');
  expect(await commit.findByText(/Draft refresh failed/)).toBeTruthy();
  expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(true);
  daemon.restore('draft');
  // Someone edits the rule and drops release-notes while the dialog is open.
  daemon.diffs['rule:style'] += '\n+Prefer early returns.';
  daemon.draft.splice(daemon.draft.findIndex(entry => entry.item === 'skill:release-notes'), 1);
  await notify('draft');
  await commit.findByText('style: Draft content changed');
  expect(commit.getByText('release-notes: no longer in Draft')).toBeTruthy();
  expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(true);
  await user.click(commit.getByRole('button', { name: 'Review updated Draft' }));
  expect((commit.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('Tighten the style rule');
  await user.click(commit.getByRole('button', { name: 'Commit' }));

  const sha = await screen.findByText('7d1e9a0b3c5f8e2d');
  expect(screen.getByText(/Linked Machines apply it as soon as they are connected\./)).toBeTruthy();
  // Committed items leave with the dialog, and the result is announced once.
  expect(screen.queryByRole('checkbox', { name: 'Select rule:style' })).toBeNull();
  expect(screen.getAllByText('Commit complete')).toHaveLength(1);
  expect(daemon.sent('commit')).toEqual([{ request: { items: ['rule:style'], message: 'Tighten the style rule', reviewed: [{ item: 'rule:style', fingerprint: 'b2' }] } }]);
  await waitFor(() => expect(document.activeElement).toBe(sha.closest('[tabindex="-1"]')));
  expect(await screen.findByText('No changes')).toBeTruthy();
});

it('discards only the reviewed changes, even when an edit or a new item arrives while the dialog is open', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => {
    daemon.draft.push({ item: 'skill:style', change: 'added', paths: ['personal/style/SKILL.md'], fingerprint: 's1' });
  } });
  await heading('Draft');
  const trigger = await screen.findByRole('button', { name: 'Discard changes (3)' });
  expect(screen.queryByRole('button', { name: 'Discard all changes' })).toBeNull();
  await user.click(trigger);
  const restore = await dialog('Discard changes to 3 items?');
  // A Skill and a Rule with the same name are told apart.
  expect(restore.getByText(/style goes? back to the last commit\..*never committed, so this removes (it|them) from the Library and your Harnesses\. A copy of your versions is kept/)).toBeTruthy();
  // A binary edit changes only the fingerprint; a new item appears.
  daemon.draft.find(entry => entry.item === 'rule:style')!.fingerprint = 'binary-edit';
  daemon.draft.push({ item: 'skill:new', change: 'added', paths: ['personal/new/SKILL.md'], fingerprint: 'n1' });
  await notify('draft');
  await restore.findByText('style (Rule): Draft content changed');
  const confirm = restore.getByRole('button', { name: 'Discard changes' });
  expect(isDisabled(confirm)).toBe(true);
  // Going back to the reviewed bytes doesn't undo the need to review.
  const reads = daemon.sent('draft').length;
  daemon.draft.find(entry => entry.item === 'rule:style')!.fingerprint = 'b2';
  await notify('draft');
  await waitFor(() => expect(daemon.sent('draft').length).toBeGreaterThan(reads));
  await waitFor(() => expect(isDisabled(restore.getByRole('button', { name: 'Review updated Draft' }))).toBe(false));
  expect(isDisabled(confirm)).toBe(true);
  await user.click(restore.getByRole('button', { name: 'Review updated Draft' }));
  await user.click(confirm);

  await waitFor(() => expect(daemon.sent('restore')).toEqual([{ request: { items: ['skill:release-notes', 'rule:style', 'skill:style'], all: false, reviewed: [{ item: 'skill:release-notes', fingerprint: 'a1' }, { item: 'rule:style', fingerprint: 'b2' }, { item: 'skill:style', fingerprint: 's1' }] } }]));
  await waitFor(() => expect(screen.queryByRole('checkbox', { name: 'Select rule:style' })).toBeNull());
  expect(screen.getByRole('checkbox', { name: 'Select skill:new' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Commit (1)' })).toBeTruthy();
});

it('keeps the selection, open diffs and an edited commit message, and selects every item that arrives', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft' });
  await heading('Draft');
  await user.click(await screen.findByRole('checkbox', { name: 'Select skill:release-notes' }));
  // The name toggles the diff too.
  await user.click(within(screen.getByRole('region', { name: 'Draft' })).getByText('style'));
  expect(screen.getByLabelText('Unified diff for rule:style')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  await user.type((await dialog('Commit changes')).getByRole('textbox', { name: 'Message' }), ', by hand');
  await user.keyboard('{Escape}');
  await user.click(nav().getByRole('button', { name: 'Imports' }));
  await heading('Imports');
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  expect(await screen.findByRole('button', { name: 'Commit (1)' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Diff for rule:style' }).getAttribute('aria-expanded')).toBe('true');
  daemon.draft.push({ item: 'rule:later', change: 'added', paths: ['instructions/later.md'], fingerprint: 'l1' });
  await notify('draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const message = (await dialog('Commit changes')).getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;
  expect(message.value).toBe('commit style from workstation, by hand');
  await user.type(message, '{Control>}{Enter}{/Control}');
  await waitFor(() => expect(daemon.sent('commit')).toEqual([{ request: { items: ['rule:style', 'rule:later'], message: 'commit style from workstation, by hand', reviewed: [{ item: 'rule:style', fingerprint: 'b2' }, { item: 'rule:later', fingerprint: 'l1' }] } }]));

  // The item left out stays out, new ones don't, and the next message starts fresh.
  await waitFor(() => expect(screen.getByText('Draft item', { exact: false, selector: 'span' }).textContent).toBe('1 Draft item'));
  daemon.draft.push({ item: 'skill:next', change: 'added', paths: ['personal/next/SKILL.md'], fingerprint: 'n1' });
  await notify('draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (1)' }));
  expect(((await dialog('Commit changes')).getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('commit next from workstation');
});

it('stays usable while the Draft is read again, and looks at that read before it commits or discards', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft' });
  await heading('Draft');
  let read: (() => void) | undefined;
  for (const [open, title, confirm, cmd] of [['Commit (2)', 'Commit changes', 'Commit', 'commit'], ['Discard changes (2)', 'Discard changes to 2 items?', 'Discard changes', 'restore']] as const) {
    await user.click(await screen.findByRole('button', { name: open }));
    const review = await dialog(title);
    // This read stalls, and by the time it is done the rule has another content.
    daemon.override('draft', () => new Promise(resolve => { const before = read; read = () => { before?.(); resolve(structuredClone(daemon.draft)); }; }));
    await notify('draft');
    await waitFor(() => expect(read).toBeTruthy());
    daemon.draft.find(entry => entry.item === 'rule:style')!.fingerprint += '-edited';
    const button = review.getByRole('button', { name: confirm });
    expect(isDisabled(button)).toBe(false);
    await user.click(button);
    expect(daemon.sent(cmd)).toEqual([]);
    daemon.restore('draft');
    read!(); read = undefined;
    expect(await review.findByText('style: Draft content changed')).toBeTruthy();
    await waitFor(() => expect(isDisabled(review.getByRole('button', { name: 'Review updated Draft' }))).toBe(false));
    expect(daemon.sent(cmd)).toEqual([]);
    await user.click(review.getByRole('button', { name: 'Cancel' }));
  }
});

it('commits whatever becomes of the backup, and says what it doesn\'t have yet', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => { daemon.status.report.unpushed = []; daemon.status.backup!.error = 'Could not resolve host github.com'; } });
  await heading('Draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  await user.click((await dialog('Commit changes')).getByRole('button', { name: 'Commit' }));
  expect(await screen.findByText('Commit complete')).toBeTruthy();
  const waiting = await screen.findByRole('list', { name: 'Items not backed up' });
  expect(within(waiting).getByText('style')).toBeTruthy();
  expect(screen.getByText(/out of reach: Could not resolve host/)).toBeTruthy();
  // A push the backup refuses for good isn't offered again.
  daemon.status.report.push_refused = 'no Item ID';
  await notify('status');
  expect(await screen.findByText(/The backup refused the last push: no Item ID/)).toBeTruthy();
  expect(within(waiting.closest<HTMLElement>('[role=status]')!).queryByRole('button', { name: 'Push to backup' })).toBeNull();
  // Pushed since, by the Daemon or from the command palette.
  daemon.status.report.unpushed = []; delete daemon.status.report.push_refused;
  await notify('status');
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Items not backed up' })).toBeNull());
});

it('gets past a Blocked pull by keeping this Machine\'s version, one item or all at once', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => {
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style', 'skill:release-notes', 'skill:deploy'] });
    daemon.status.stopped = { source: 'backup', commit: 'b4se11ne0000' };
  } });
  await heading('Draft');
  const clashes = within(await screen.findByRole('list', { name: 'Clashing items' }));
  await user.click(screen.getByRole('button', { name: 'Pull from backup' }));
  expect(await screen.findByText('Pull blocked')).toBeTruthy();
  expect(screen.getByText(/^An update from .+ changes items you also changed here\./)).toBeTruthy();
  // Their version means discarding this one, for items that are in this Draft.
  expect(isDisabled(clashes.getByRole('button', { name: /^Use .+ version of skill:deploy$/ }))).toBe(true);
  const restore = clashes.getByRole('button', { name: /^Use .+ version of rule:style$/ });
  await waitFor(() => expect(isDisabled(restore)).toBe(false));
  await user.click(restore);
  const blocked = await dialog('Discard changes to 1 item?');
  expect(blocked.getByText(/A copy of your version is kept under Conflicts/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));

  await user.click(clashes.getByRole('button', { name: 'Keep my version of rule:style' }));
  let keep = await dialog('Keep your version of style?');
  expect(keep.getByText(/puts your whole version of style back into the Draft\. It replaces the change from .+ to this item/)).toBeTruthy();
  expect(daemon.sent('pull_keep')).toEqual([]);
  await user.click(keep.getByRole('button', { name: 'Keep my version' }));
  // The pull is still blocked by the others: nothing is reported as kept on top.
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Keep my version of rule:style' })).toBeNull());
  expect(screen.queryByText(/on top of the update/)).toBeNull();

  await user.click(screen.getByRole('button', { name: 'Keep my version of all' }));
  keep = await dialog('Keep your version of every clashing item?');
  expect(keep.getByText(/It replaces the change from .+ to these items/)).toBeTruthy();
  await user.click(keep.getByRole('button', { name: 'Keep my version' }));
  const notice = await screen.findByText(/Your version of release-notes, deploy is in the Draft, on top of the update\./);
  expect(notice.textContent).toMatch(/It replaces the other change to these items/);
  expect(screen.getByRole('button', { name: 'Diff for skill:release-notes' }).getAttribute('aria-expanded')).toBe('true');
  expect(daemon.sent('pull_keep')).toEqual([{ request: { items: ['rule:style'], all: false } }, { request: { items: [], all: true } }]);
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Clashing items' })).toBeNull());
});

it('finishes an update from a linked Machine without any backup', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => {
    daemon.status.backup = null;
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style'], unpushed: [] });
    daemon.status.stopped = { source: 'peer-laptop', commit: 'fee1' };
  } });
  expect(await screen.findByText(/An update from laptop changes items you also changed here\./)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Finish update' }));
  expect(await screen.findByText('Pull blocked')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Keep my version of rule:style' }));
  await user.click((await dialog('Keep your version of style?')).getByRole('button', { name: 'Keep my version' }));
  expect(await screen.findByText(/Your version of style is in the Draft, on top of the update/)).toBeTruthy();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Finish update' })).toBeNull());
  expect(daemon.sent('pull_keep')).toHaveLength(1);
});

it('stops saying Blocked once the Machine no longer is, after a Pull that was', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => {
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style'] });
    daemon.status.stopped = { source: 'backup', commit: 'b4se11ne0000' };
  } });
  await heading('Draft');
  await user.click(await screen.findByRole('button', { name: 'Pull from backup' }));
  await screen.findByText('Pull blocked');
  expect(screen.getByRole('list', { name: 'Clashing items' })).toBeTruthy();
  // Restored here or with the CLI: the Daemon finished the pull by itself.
  Object.assign(daemon.status.report, { blocked: false, clashes: [] });
  await notify('status');
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Clashing items' })).toBeNull());
});

it('says when there was nothing to push, and why a push after a commit failed', async () => {
  const { daemon, user } = launch('backup', { hash: '#/draft' });
  await heading('Draft');
  daemon.override('push', () => Promise.resolve({ pushed: false }));
  await user.click(await screen.findByRole('button', { name: 'Push to backup' }));
  expect(await screen.findByText('Nothing to push')).toBeTruthy();

  daemon.override('push', () => Promise.reject({ message: 'origin is unreachable' }));
  await user.click(screen.getByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit changes');
  await user.click(commit.getByRole('checkbox', { name: 'Push to backup after the commit' }));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  // In the panel and in a toast, beside the commit that stands; the push can be tried again.
  await waitFor(() => expect(screen.getAllByText('origin is unreachable')).toHaveLength(2));
  expect(screen.getByText('Committed, not pushed')).toBeTruthy();
  expect(screen.getByText('Commit complete')).toBeTruthy();
  daemon.override('push', () => Promise.reject({ message: 'still unreachable' }));
  await user.click(screen.getByRole('button', { name: 'Push to backup' }));
  expect(await screen.findByText('Push failed')).toBeTruthy();
  // It is over once the backup has everything, whoever pushed it.
  daemon.restore('push');
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox'), 'push{Enter}');
  expect(await screen.findByText('Push complete')).toBeTruthy();
  await waitFor(() => expect(screen.queryByText('Push failed')).toBeNull());
});

it('reads the Draft again on request after a failed read', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft' });
  await screen.findByRole('button', { name: 'Commit (2)' });
  daemon.override('draft', () => Promise.reject({ message: 'Draft refresh failed' }));
  await notify('draft');
  await screen.findByText('Could not read the Draft');
  expect(isDisabled(screen.getByRole('button', { name: 'Commit (2)' }))).toBe(true);
  daemon.restore('draft');
  await user.click(screen.getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(screen.queryByText('Could not read the Draft')).toBeNull());
  expect(isDisabled(screen.getByRole('button', { name: 'Commit (2)' }))).toBe(false);
});

it('pushes unpushed work and clears the notes an interrupted keep left', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft', setup: daemon => {
    daemon.status.keep_report = [
      { item: 'skill:pdf', entry: '1700-pull-SKILL_md', error: 'the keep stopped after its pull; your version is in recovery' },
      { item: 'skill:pdf', entry: null, error: 'personal/pdf/SKILL.md has staged content the keep didn\'t record as its own, so it is left as it is' },
    ];
  } });
  await heading('Draft');
  const kept = within(await screen.findByRole('list', { name: 'Versions not back in the Draft' }));
  expect(kept.getByText(/left as it is/)).toBeTruthy();
  expect(screen.getByText(/Conflicts → Recovered content/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Dismiss items without a copy' }));
  await waitFor(() => expect(kept.queryByText(/left as it is/)).toBeNull());
  // A report without notes has nothing to dismiss.
  expect(screen.queryByRole('button', { name: 'Dismiss items without a copy' })).toBeNull();

  expect(await screen.findByText('1 item not backed up yet')).toBeTruthy();
  expect(within(screen.getByRole('checkbox', { name: 'Select skill:release-notes' }).closest('div')!).getByText('Not backed up')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Push to backup' }));
  await waitFor(() => expect(screen.queryByText('1 item not backed up yet')).toBeNull());
  expect(daemon.sent('push')).toHaveLength(1);
});

it('pushes with a commit only when asked while the backup is not automatic', async () => {
  const { daemon, user } = launch('backup', { hash: '#/draft' });
  await heading('Draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit changes');
  await user.click(commit.getByRole('checkbox', { name: 'Push to backup after the commit' }));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  await screen.findByText(/Pushed to the backup\./);
  expect(daemon.calls.map(call => call.cmd).filter(cmd => cmd === 'commit' || cmd === 'push')).toEqual(['commit', 'push']);
});

it.each([false, true])('tries once on commit unless authorization is paused (%s)', async paused => {
  const { daemon, user } = launch('backup', { hash: '#/draft' });
  await heading('Draft');
  Object.assign(daemon.status.backup!, { on_commit: true, authorization_required: paused });
  await notify('status');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit changes');
  await commit.findByText(paused ? /Backup is paused/ : /will try once/);
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Commit changes' })).toBeNull());
  expect(daemon.sent('push')).toHaveLength(paused ? 0 : 1);
});

it('offers an edited message only for items it was written for', async () => {
  const { user } = launch('linked', { hash: '#/draft' });
  await user.click(await screen.findByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  let message = (await dialog('Commit changes')).getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  await user.clear(message); await user.type(message, 'Add release notes');
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('checkbox', { name: 'Select skill:release-notes' }));
  await user.click(screen.getByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  message = (await dialog('Commit changes')).getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  expect(message.value).toBe('commit style from workstation');
});

it('leaves Push and Pull out without a backup, and never commits once every reviewed item left the Draft', async () => {
  const { daemon, user } = launch('alone', { hash: '#/draft' });
  await heading('Draft');
  expect(screen.queryByRole('button', { name: /^(Push|Pull)/ })).toBeNull();
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  let commit = await dialog('Commit changes');
  expect(commit.queryByRole('checkbox', { name: 'Push to backup after the commit' })).toBeNull();
  const removed = daemon.draft.splice(0);
  await notify('draft');
  await waitFor(() => expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(true));
  await user.click(commit.getByRole('button', { name: 'Review updated Draft' }));
  expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(true);
  expect(daemon.sent('commit')).toEqual([]);
  await user.keyboard('{Escape}');

  daemon.draft.push(...removed);
  await notify('draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  commit = await dialog('Commit changes');
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  expect(await screen.findByText('Commit complete')).toBeTruthy();
  expect(await screen.findByText('No changes')).toBeTruthy();
  expect(screen.queryByRole('list', { name: 'Items not backed up' })).toBeNull();
});

it.each([
  ['Commit (2)', 'Commit changes', 'Commit', 'commit'],
  ['Discard changes (2)', 'Discard changes to 2 items?', 'Discard changes', 'restore'],
] as const)('requires another review when the Daemon rejects %s after the form was confirmed', async (open, title, confirm, command) => {
  const { daemon, user } = launch('draft-changed', { hash: '#/draft' });
  await user.click(await screen.findByRole('button', { name: open }));
  const review = await dialog(title);
  const submit = review.getByRole('button', { name: confirm });
  await user.click(submit);
  expect(await review.findByText('style: Draft content changed')).toBeTruthy();
  expect(isDisabled(submit)).toBe(true);
  expect(daemon.draft).toHaveLength(2);
  expect(daemon.sent(command)[0]).toMatchObject({ request: { reviewed: expect.arrayContaining([{ item: 'rule:style', fingerprint: 'b2' }]) } });
  await user.click(review.getByRole('button', { name: 'Review updated Draft' }));
  await user.click(submit);
  await screen.findByText('No changes');
  expect(daemon.sent(command)[1]).toMatchObject({ request: { reviewed: expect.arrayContaining([{ item: 'rule:style', fingerprint: 'b3' }]) } });
});

it('lists a quoted path and keeps the Draft usable when a nested repository has no displayable diff', async () => {
  const { user } = launch('unusual-draft-paths', { hash: '#/draft' });
  const item = String.raw`other:"bad\377.txt"`;
  expect(await screen.findByRole('checkbox', { name: `Select ${item}` })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Expand all diffs' }));
  expect(screen.getByLabelText(`Unified diff for ${item}`).textContent).toContain('+Draft file');
  expect(screen.getByText('Could not read the diff')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Commit (4)' })).toBeTruthy();
});

it('opens Commit at once with what is selected, and fills in the message unless one is written first', async () => {
  const { daemon, user } = launch('linked', { hash: '#/draft' });
  let answer: (value: unknown) => void = () => {};
  daemon.override('commit_message', () => new Promise(resolve => { answer = resolve; }));
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  let commit = await dialog('Commit changes');
  const message = () => commit.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;
  expect(message().placeholder).toBe('Suggesting a message…');
  // A selection changed in time is the one that is committed, and a late answer for the old one is dropped.
  await user.click(commit.getByRole('button', { name: 'Cancel' }));
  const late = answer;
  await user.click(screen.getByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  commit = await dialog('Commit changes');
  await act(async () => { late({ items: [], message: 'for both' }); });
  expect(message().value).toBe('');
  await user.type(message(), 'Mine');
  await act(async () => { answer({ items: [], message: 'suggested' }); });
  expect(message().value).toBe('Mine');
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  await waitFor(() => expect(daemon.sent('commit').at(-1)).toMatchObject({ request: { items: ['skill:release-notes'], message: 'Mine' } }));
});

it('doesn\'t promise a commit to a Machine that diverged', async () => {
  const { user } = launch('diverged', { hash: '#/draft' });
  await user.click(await screen.findByRole('button', { name: /^Commit \(/ }));
  const commit = await dialog('Commit changes');
  expect(commit.getByText(/laptop gets it after you merge\./)).toBeTruthy();
  await waitFor(() => expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(false));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  expect(await screen.findByText(/Saved on this Machine\. laptop gets it after you merge\./)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Review and merge' }));
  await dialog('Merge changes from laptop');
});

it('offers to commit only the item the user came to review', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await user.click(await screen.findByRole('row', { name: /^View Rule style/ }));
  await user.click((await dialog('style')).getByRole('button', { name: 'Review in Draft' }));
  await user.click(await screen.findByRole('button', { name: 'Commit only this' }));
  const commit = await dialog('Commit changes');
  expect(commit.getByText(/^Saves 1 Draft item/)).toBeTruthy();
  await waitFor(() => expect(isDisabled(commit.getByRole('button', { name: 'Commit' }))).toBe(false));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  await screen.findByText('Commit complete');
  expect((daemon.sent('commit')[0].request as { items: string[] }).items).toEqual(['rule:style']);
  expect(screen.getByRole('checkbox', { name: 'Select skill:release-notes' })).toBeTruthy();
});
