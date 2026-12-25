// Reviewing this Machine's Draft: Commit, Restore, Push, and getting past a Blocked pull with Keep mine.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, nav, notify } from './harness';

it('commits the reviewed selection and refuses to commit once the Draft changed under the dialog', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft' });
  await heading('Draft');
  // Friendly names, kinds and line counts without diff headers; no Pull while neither behind nor blocked.
  expect(await screen.findByLabelText('+6 / −0')).toBeTruthy();
  expect(screen.getByLabelText('+2 / −1')).toBeTruthy();
  const row = within(screen.getByRole('checkbox', { name: 'Select skill:release-notes' }).closest('div')!);
  expect(row.getByText('release-notes')).toBeTruthy();
  expect(row.getByText('Skill')).toBeTruthy();
  expect(row.getByText('Added')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Pull Baseline' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Expand all diffs' }));
  expect(screen.getByRole('button', { name: 'Diff for rule:style' }).getAttribute('aria-expanded')).toBe('true');
  expect(screen.getByLabelText('Unified diff for rule:style').textContent).toContain('Use two spaces for indentation.');

  const trigger = screen.getByRole('button', { name: 'Commit (2)' });
  await user.click(trigger);
  let commit = await dialog('Commit to Baseline');
  expect((commit.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('commit release-notes, style from workstation');
  // The rows say what a commit takes; the first look is at the diffs.
  expect(commit.getByRole('button', { name: /^release-notes\s*Skill\s*Added\s*\+6/ })).toBeTruthy();
  expect(document.activeElement).toBe(commit.getByRole('button', { name: 'Expand all diffs' }));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(document.activeElement).toBe(trigger));

  await user.click(trigger);
  commit = await dialog('Commit to Baseline');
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
  expect(screen.getByText(/Pushed to the Server\./)).toBeTruthy();
  // Committed items leave with the dialog, and the result is announced once.
  expect(screen.queryByRole('checkbox', { name: 'Select rule:style' })).toBeNull();
  expect(screen.getAllByText('Commit complete')).toHaveLength(1);
  expect(daemon.sent('commit')).toEqual([{ request: { items: ['rule:style'], message: 'Tighten the style rule', reviewed: [{ item: 'rule:style', fingerprint: 'b2' }] } }]);
  await waitFor(() => expect(document.activeElement).toBe(sha.closest('[tabindex="-1"]')));
  expect(await screen.findByText('Draft is clean')).toBeTruthy();
});

it('restores only the reviewed items, even when an edit or a new item arrives while Restore is open', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft', setup: daemon => {
    daemon.draft.push({ item: 'skill:style', change: 'added', paths: ['personal/style/SKILL.md'], fingerprint: 's1' });
  } });
  await heading('Draft');
  const trigger = await screen.findByRole('button', { name: 'Restore (3)' });
  expect(screen.queryByRole('button', { name: 'Restore all' })).toBeNull();
  await user.click(trigger);
  const restore = await dialog('Restore 3 Draft items?');
  // A Skill and a Rule with the same name are told apart.
  expect(restore.getByText('Return release-notes, style (Rule), style (Skill) to Baseline. Your versions are kept in Recovery, where you can still Adopt them.')).toBeTruthy();
  // A binary edit changes only the fingerprint; a new item appears.
  daemon.draft.find(entry => entry.item === 'rule:style')!.fingerprint = 'binary-edit';
  daemon.draft.push({ item: 'skill:new', change: 'added', paths: ['personal/new/SKILL.md'], fingerprint: 'n1' });
  await notify('draft');
  await restore.findByText('style (Rule): Draft content changed');
  const confirm = restore.getByRole('button', { name: 'Restore 3 items' });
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
  const { daemon, user } = launch('fleet', { hash: '#/draft' });
  await heading('Draft');
  await user.click(await screen.findByRole('checkbox', { name: 'Select skill:release-notes' }));
  // The name toggles the diff too.
  await user.click(within(screen.getByRole('region', { name: 'Draft' })).getByText('style'));
  expect(screen.getByLabelText('Unified diff for rule:style')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  await user.type((await dialog('Commit to Baseline')).getByRole('textbox', { name: 'Message' }), ', by hand');
  await user.keyboard('{Escape}');
  await user.click(nav().getByRole('button', { name: 'Imports' }));
  await heading('Imports');
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  expect(await screen.findByRole('button', { name: 'Commit (1)' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Diff for rule:style' }).getAttribute('aria-expanded')).toBe('true');
  daemon.draft.push({ item: 'rule:later', change: 'added', paths: ['instructions/later.md'], fingerprint: 'l1' });
  await notify('draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const message = (await dialog('Commit to Baseline')).getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;
  expect(message.value).toBe('commit style from workstation, by hand');
  await user.type(message, '{Control>}{Enter}{/Control}');
  await waitFor(() => expect(daemon.sent('commit')).toEqual([{ request: { items: ['rule:style', 'rule:later'], message: 'commit style from workstation, by hand', reviewed: [{ item: 'rule:style', fingerprint: 'b2' }, { item: 'rule:later', fingerprint: 'l1' }] } }]));

  // The item left out stays out, new ones don't, and the next message starts fresh.
  await waitFor(() => expect(screen.getByText('Draft item', { exact: false, selector: 'span' }).textContent).toBe('1 Draft item'));
  daemon.draft.push({ item: 'skill:next', change: 'added', paths: ['personal/next/SKILL.md'], fingerprint: 'n1' });
  await notify('draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (1)' }));
  expect(((await dialog('Commit to Baseline')).getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement).value).toBe('commit next from workstation');
});

it('stays usable while the Draft is read again, and looks at that read before it commits or restores', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft' });
  await heading('Draft');
  let read: (() => void) | undefined;
  for (const [open, title, confirm, cmd] of [['Commit (2)', 'Commit to Baseline', 'Commit', 'commit'], ['Restore (2)', 'Restore 2 Draft items?', 'Restore 2 items', 'restore']] as const) {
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

it.each([
  { name: 'turned back into Draft', response: { uncommitted: true, push_error: 'the Baseline conflicts' }, title: 'Not committed', text: /Your changes are back in Draft\./, push: false },
  { name: 'refused by the Server', response: { push_refused: true, push_error: 'the server refused the push for good: no Item ID' }, title: 'Committed, not pushed', text: /no Item ID/, push: false },
  { name: 'not pushed', response: { push_error: 'connection reset' }, title: 'Committed, not pushed', text: /connection reset/, push: true },
  { name: 'committed offline', connection: 'offline' as const, response: { push_error: 'offline: queued until the server is reachable' }, title: 'Committed, not pushed yet', text: /when this Machine reconnects/, push: true },
])('says what became of a commit that was $name', async ({ response, connection, title, text, push }) => {
  const { daemon, user } = launch('fleet', { hash: '#/draft', setup: daemon => { daemon.status.report.unpushed = []; if (connection) daemon.status.connection = connection; } });
  await heading('Draft');
  daemon.override('commit', args => {
    const { items } = args.request as { items: string[] };
    if (response.uncommitted) Object.assign(daemon.status.report, { blocked: true, clashes: items });
    else { daemon.draft.splice(0); Object.assign(daemon.status.report, { drafts: [], unpushed: items, ...response.push_refused && { push_refused: 'no Item ID' } }); }
    return Promise.resolve({ sha: '5ha', items, message: '', pushed: false, ...response });
  });
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit to Baseline');
  expect(!!commit.queryByText(/Server disconnected: this commit stays on this Machine until it reconnects\./)).toBe(!!connection);
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  const panel = await waitFor(() => { const found = document.activeElement as HTMLElement; expect(found.textContent).toContain(title); return found; });
  expect(panel.getAttribute('tabindex')).toBe('-1');
  expect(within(panel).getByText(text)).toBeTruthy();
  expect(screen.queryByText('Commit complete')).toBeNull();
  if (response.uncommitted) {
    expect(await screen.findByRole('list', { name: 'Clashing items' })).toBeTruthy();
    expect(screen.queryByRole('list', { name: 'Unpushed items' })).toBeNull();
    expect(screen.getByRole('checkbox', { name: 'Select rule:style' })).toBeTruthy();
    return;
  }
  expect(await screen.findByText('Draft is clean')).toBeTruthy();
  expect(!!within(panel).queryByRole('button', { name: 'Push now' })).toBe(push);
  // Pushed since, by the Daemon or from the command palette.
  daemon.status.report.unpushed = []; delete daemon.status.report.push_refused;
  await notify('status');
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Unpushed items' })).toBeNull());
});

it('gets past a Blocked pull by keeping this Machine\'s version, one item or all at once', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft', setup: daemon => {
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style', 'skill:release-notes', 'skill:deploy'] });
    daemon.status.server_baseline = 'b4se11ne0000';
  } });
  await heading('Draft');
  const clashes = within(await screen.findByRole('list', { name: 'Clashing items' }));
  await user.click(screen.getByRole('button', { name: 'Pull Baseline' }));
  expect(await screen.findByText('Pull blocked')).toBeTruthy();
  expect(screen.getByText("The new Baseline also changes style, release-notes, deploy in this Machine's Draft.")).toBeTruthy();
  // Restore takes the Baseline instead, for items that are in this Draft.
  expect(isDisabled(clashes.getByRole('button', { name: 'Restore skill:deploy' }))).toBe(true);
  const restore = clashes.getByRole('button', { name: 'Restore rule:style' });
  await waitFor(() => expect(isDisabled(restore)).toBe(false));
  await user.click(restore);
  const blocked = await dialog('Restore 1 Draft item?');
  expect(blocked.getByText(/Your version is kept in Recovery/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));

  await user.click(clashes.getByRole('button', { name: 'Keep mine: rule:style' }));
  let keep = await dialog('Keep your version of style?');
  expect(keep.getByText(/The whole file wins: the other Machine's change to this item is overwritten/)).toBeTruthy();
  expect(keep.getByText('sk1ll diff')).toBeTruthy();
  expect(daemon.sent('pull_keep')).toEqual([]);
  await user.click(keep.getByRole('button', { name: 'Keep mine' }));
  // The pull is still blocked by the others: nothing is reported as kept on top.
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Keep mine: rule:style' })).toBeNull());
  expect(screen.queryByText(/is back on top/)).toBeNull();

  await user.click(screen.getByRole('button', { name: 'Keep mine for all' }));
  keep = await dialog('Keep your version of every clashing item?');
  expect(keep.getByText(/change to these items is overwritten/)).toBeTruthy();
  await user.click(keep.getByRole('button', { name: 'Keep mine' }));
  const notice = await screen.findByText(/Your version of release-notes, deploy is back on top of Baseline b4se11ne0000/);
  expect(notice.textContent).toMatch(/replacing the other Machine's change/);
  expect(screen.getByText('sk1ll diff skill:release-notes skill:deploy')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Diff for skill:release-notes' }).getAttribute('aria-expanded')).toBe('true');
  expect(daemon.sent('pull_keep')).toEqual([{ request: { items: ['rule:style'], all: false } }, { request: { items: [], all: true } }]);
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Clashing items' })).toBeNull());
});

it('stops saying Blocked once the Machine no longer is, after a Pull that was', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft', setup: daemon => {
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style'] });
    daemon.status.server_baseline = 'b4se11ne0000';
  } });
  await heading('Draft');
  await user.click(await screen.findByRole('button', { name: 'Pull Baseline' }));
  await screen.findByText('Pull blocked');
  expect(screen.getByRole('list', { name: 'Clashing items' })).toBeTruthy();
  // Restored here or with the CLI: the Daemon finished the pull by itself.
  Object.assign(daemon.status.report, { blocked: false, clashes: [] });
  await notify('status');
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Clashing items' })).toBeNull());
});

it('says when there was nothing to push, and why a push after a commit failed', async () => {
  const { daemon, user } = launch('standalone-origin', { hash: '#/draft' });
  await heading('Draft');
  daemon.override('push', () => Promise.resolve({ pushed: false }));
  await user.click(await screen.findByRole('button', { name: 'Push' }));
  expect(await screen.findByText('Nothing to push')).toBeTruthy();

  daemon.override('push', () => Promise.reject({ message: 'origin is unreachable' }));
  await user.click(screen.getByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit to local repository');
  await user.click(commit.getByRole('checkbox', { name: 'Push after commit' }));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  // In the panel and in a toast, both under the same title; the push can be tried again.
  await waitFor(() => expect(screen.getAllByText('origin is unreachable')).toHaveLength(2));
  expect(screen.getAllByText('Committed, not pushed')).toHaveLength(2);
  daemon.override('push', () => Promise.reject({ message: 'still unreachable' }));
  await user.click(screen.getByRole('button', { name: 'Push now' }));
  expect(await screen.findByText('Push failed')).toBeTruthy();
});

it('pushes unpushed work and clears the notes an interrupted Keep mine left', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/draft', setup: daemon => {
    daemon.status.keep_report = [
      { item: 'skill:pdf', entry: '1700-pull-SKILL_md', error: 'the keep stopped after its pull; your version is in recovery' },
      { item: 'skill:pdf', entry: null, error: 'personal/pdf/SKILL.md has staged content the keep didn\'t record as its own, so it is left as it is' },
    ];
  } });
  await heading('Draft');
  const kept = within(await screen.findByRole('list', { name: 'Kept versions in recovery' }));
  expect(kept.getByText('sk1ll recover adopt 1700-pull-SKILL_md')).toBeTruthy();
  expect(kept.getByText(/left as it is/)).toBeTruthy();
  expect(screen.getByText(/Conflicts → Recovered content/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Dismiss notes' }));
  await waitFor(() => expect(kept.queryByText(/left as it is/)).toBeNull());
  // A report without notes has nothing to dismiss.
  expect(screen.queryByRole('button', { name: 'Dismiss notes' })).toBeNull();

  expect(await screen.findByText('1 unpushed item')).toBeTruthy();
  expect(within(screen.getByRole('checkbox', { name: 'Select skill:release-notes' }).closest('div')!).getByText('Unpushed')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Push now' }));
  await waitFor(() => expect(screen.queryByText('1 unpushed item')).toBeNull());
  expect(daemon.sent('push')).toHaveLength(1);
});

it('commits to the local repository in standalone, pushing to origin only when asked', async () => {
  const { daemon, user } = launch('standalone-origin', { hash: '#/draft' });
  await heading('Draft');
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit to local repository');
  await user.click(commit.getByRole('checkbox', { name: 'Push after commit' }));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  await screen.findByText(/Pushed to origin\./);
  expect(daemon.calls.map(call => call.cmd).filter(cmd => cmd === 'commit' || cmd === 'push')).toEqual(['commit', 'push']);
});

it.each([true, false])('says a standalone commit was turned back when the push conflicts (pushed with the commit: %s)', async together => {
  const { daemon, user } = launch('standalone', { hash: '#/draft', setup: daemon => { daemon.status.has_origin = true; daemon.status.report.unpushed = []; } });
  await heading('Draft');
  const before = structuredClone(daemon.draft);
  daemon.override('push', () => {
    daemon.draft.splice(0, daemon.draft.length, ...before);
    Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style'], drafts: before.map(entry => entry.item), unpushed: [] });
    return Promise.reject({ message: "can't push: the Baseline conflicts", status: 409 });
  });
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  const commit = await dialog('Commit to local repository');
  if (together) await user.click(commit.getByRole('checkbox', { name: /Push/ }));
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  if (!together) {
    expect(await screen.findByText('Commit complete')).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'Push now' }));
  }
  expect(await screen.findByText('Not committed')).toBeTruthy();
  expect(screen.queryByText('Commit complete')).toBeNull();
  expect(screen.queryByText('Committed, not pushed')).toBeNull();
});

it('offers an edited message only for items it was written for', async () => {
  const { user } = launch('fleet', { hash: '#/draft' });
  await user.click(await screen.findByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  let message = (await dialog('Commit to Baseline')).getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  await user.clear(message); await user.type(message, 'Add release notes');
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('checkbox', { name: 'Select skill:release-notes' }));
  await user.click(screen.getByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  message = (await dialog('Commit to Baseline')).getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  expect(message.value).toBe('commit style from workstation');
});

it('leaves Push and Pull out without an origin, and never commits once every reviewed item left the Draft', async () => {
  const { daemon, user } = launch('standalone', { hash: '#/draft' });
  await heading('Draft');
  expect(await screen.findByText('Add an origin remote to push and pull.')).toBeTruthy();
  expect(screen.queryByRole('button', { name: /^(Push|Pull)/ })).toBeNull();
  await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
  let commit = await dialog('Commit to local repository');
  expect(commit.queryByRole('checkbox', { name: 'Push after commit' })).toBeNull();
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
  commit = await dialog('Commit to local repository');
  await user.click(commit.getByRole('button', { name: 'Commit' }));
  expect(await screen.findByText('Commit complete')).toBeTruthy();
  expect(await screen.findByText('Draft is clean')).toBeTruthy();
  expect(screen.queryByRole('list', { name: 'Unpushed items' })).toBeNull();
});

it.each([
  ['Commit (2)', 'Commit to Baseline', 'Commit', 'commit'],
  ['Restore (2)', 'Restore 2 Draft items?', 'Restore 2 items', 'restore'],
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
  await screen.findByText('Draft is clean');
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
