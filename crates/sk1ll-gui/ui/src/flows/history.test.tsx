// An item's history: its commits, comparing them, restoring one into the Draft, and finding deleted items.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, main, toastButton } from './harness';

const openHistory = async (user: ReturnType<typeof launch>['user'], row: string | RegExp, name: string) => {
  await user.click(await screen.findByRole('row', { name: row }));
  const item = await dialog(name);
  await user.click(item.getByRole('button', { name: 'History' }));
  return { item, commits: within(await item.findByRole('list', { name: 'Commits, newest first' })) };
};
const changes = 'Changes between the two versions';

it('lists an item\'s commits across a rename and compares any two of them, or one with the Draft', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  const { item, commits } = await openHistory(user, /^View Personal code-review/, 'code-review');
  expect(daemon.sent('item_history')[0]).toEqual({ query: { item: 'id-code-review' } });
  const rows = commits.getAllByRole('button');
  expect(rows).toHaveLength(5);
  expect(rows[0].getAttribute('aria-current')).toBe('true');
  expect(rows[0].textContent).toContain('Dev on laptop');
  expect(rows[1].textContent).toContain('Merge');
  // Nothing in this commit says which Machine it is from.
  expect(rows[1].textContent).not.toContain(' on ');
  expect(rows[2].textContent).toContain('review → code-review');
  expect(rows[3].textContent).toContain('sk1ll on workstation');
  expect(rows[3].textContent).toContain('as review');

  // A commit is compared with the one before it, across the rename.
  await user.click(rows[2]);
  expect((await item.findByLabelText(changes)).textContent).toContain('+Read the whole diff.');
  expect(item.getByText(/It was renamed from review to code-review\./)).toBeTruthy();
  // Always from the older to the newer one, whichever was picked first.
  const sent = () => daemon.sent('compare_revisions').at(-1)!.query as { from: string; to?: string };
  const { from, to } = sent();
  await user.selectOptions(item.getByLabelText('Compare with'), item.getByRole('option', { name: /Merge the review checklists/ }));
  await waitFor(() => expect(sent().from).toBe(to));
  await user.selectOptions(item.getByLabelText('Compare with'), 'The version you have now');
  await waitFor(() => expect(sent()).toEqual({ item: 'id-code-review', from: to }));
  await user.click(rows[4]);
  expect(item.getByText(/matched by its path/)).toBeTruthy();
  // The first commit has none before it.
  await waitFor(() => expect(sent().from).not.toBe(from));
  expect(sent().to).toBeUndefined();
});

it('loads older commits page by page', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  const { item, commits } = await openHistory(user, 'View Personal deploy', 'deploy');
  expect(commits.getAllByRole('button')).toHaveLength(50);
  expect(item.getByText('50 of 61 commits')).toBeTruthy();
  await user.click(item.getByRole('button', { name: 'Show older' }));
  await waitFor(() => expect(commits.getAllByRole('button')).toHaveLength(61));
  expect(daemon.sent('item_history').at(-1)).toMatchObject({ query: { item: 'id-deploy', after: expect.any(String) as string } });
  expect(item.getByText('61 commits')).toBeTruthy();
  expect(item.queryByRole('button', { name: 'Show older' })).toBeNull();
});

it('previews a restore, then puts the version into the Draft and offers to review it', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  const { item, commits } = await openHistory(user, /^View Personal code-review/, 'code-review');
  await user.click(commits.getAllByRole('button')[3]);
  await user.click(item.getByRole('button', { name: 'Restore into Draft…' }));
  const restore = await dialog('Restore code-review into Draft?');
  expect(await restore.findByText(/It was called review in this commit. It keeps the name code-review\./)).toBeTruthy();
  expect(restore.getByText('SKILL.md')).toBeTruthy();
  expect(restore.getByLabelText('What this changes').textContent).toContain('+Read the diff.');
  expect(restore.queryByRole('checkbox')).toBeNull();
  expect(restore.queryByLabelText('Name')).toBeNull();
  expect(daemon.sent('restore_revision')).toHaveLength(0);
  await user.click(restore.getByRole('button', { name: 'Restore into Draft' }));
  await screen.findByText('code-review restored into Draft');
  expect(daemon.sent('restore_revision')).toHaveLength(1);
  expect(daemon.sent('restore_revision')[0]).toMatchObject({ request: { item: 'id-code-review', replace_draft: false, fingerprint: expect.any(String) as string } });
  await user.click(toastButton('Review in Draft'));
  await heading('Draft');
  expect((await main().findAllByText('code-review')).length).toBeGreaterThan(0);
});

it('replaces Draft changes only once told to, and shows them again if they changed meanwhile', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  const { item } = await openHistory(user, 'View Rule style, Modified', 'style');
  await user.click(item.getByRole('button', { name: 'Restore into Draft…' }));
  const restore = await dialog('Restore style into Draft?');
  const button = restore.getByRole('button', { name: 'Restore into Draft' });
  const agree = await restore.findByRole('checkbox', { name: /Replace my uncommitted changes to style\. A copy is kept/ });
  expect(isDisabled(button)).toBe(true);
  daemon.override('restore_revision', () => Promise.reject({ status: 409, message: '`rule:style` changed since you looked. Nothing was restored. Look again' }));
  await user.click(agree);
  await waitFor(() => expect(isDisabled(button)).toBe(false));
  const previews = daemon.sent('preview_restore_revision').length;
  await user.click(button);
  expect(await restore.findByText(/Nothing was restored/)).toBeTruthy();
  await waitFor(() => expect(daemon.sent('preview_restore_revision').length).toBeGreaterThan(previews));
  daemon.restore('restore_revision');
  await waitFor(() => expect(isDisabled(button)).toBe(false));
  await user.click(button);
  await screen.findByText('style restored into Draft');
  expect(screen.getByText(/A copy of what it replaced is under Conflicts/)).toBeTruthy();
  expect(daemon.sent('restore_revision').at(-1)).toMatchObject({ request: { replace_draft: true } });
});

it('finds a deleted item in the Library and brings it back, under another name if its own is taken', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library', setup: daemon => {
    daemon.content.push({ ...daemon.content.find(entry => entry.name === 'deploy')!, name: 'changelog', item: 'skill:changelog', id: 'id-other' });
  } });
  await user.click(await screen.findByRole('button', { name: 'Deleted items' }));
  const deleted = await dialog('Deleted items');
  const list = within(await deleted.findByRole('list', { name: 'Deleted items' }));
  expect(list.getAllByRole('button')).toHaveLength(2);
  expect(list.getByRole('button', { name: /changelog/ }).textContent).toContain('by Dev on laptop');
  await user.type(deleted.getByLabelText('Search deleted items by name'), 'change');
  await user.click(list.getByRole('button'));
  const past = await dialog('changelog');
  // It opens on the last commit that had it.
  const commits = within(await past.findByRole('list', { name: 'Commits, newest first' }));
  expect(commits.getAllByRole('button').map(row => row.getAttribute('aria-current'))).toEqual([null, 'true', null]);
  await user.click(commits.getAllByRole('button')[0]);
  expect(past.queryByRole('button', { name: 'Restore into Draft…' })).toBeNull();
  await user.click(commits.getAllByRole('button')[1]);
  await user.click(past.getByRole('button', { name: 'Restore into Draft…' }));
  const restore = await dialog('Restore changelog into Draft?');
  expect(await restore.findByText(/The name `changelog` is taken/)).toBeTruthy();
  const button = restore.getByRole('button', { name: 'Restore into Draft' });
  expect(isDisabled(button)).toBe(true);
  await user.clear(restore.getByLabelText('Name'));
  await user.type(restore.getByLabelText('Name'), 'old-changelog');
  await waitFor(() => expect(isDisabled(button)).toBe(false));
  await user.click(button);
  await screen.findByText('old-changelog restored into Draft');
  expect(daemon.sent('restore_revision')[0]).toMatchObject({ request: { item: 'id-changelog', as: 'old-changelog' } });
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Commits, newest first' })).toBeNull());
  expect(await screen.findByRole('row', { name: 'View Personal old-changelog, Added' })).toBeTruthy();
});

it('says when there is no history yet, nothing was deleted, or it can\'t be read', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library', setup: daemon => {
    daemon.override('deleted_items', () => []);
    daemon.override('item_history', () => Promise.reject({ message: 'git could not read the history' }));
  } });
  const { item } = await (async () => {
    await user.click(await screen.findByRole('row', { name: /^View Personal release-notes, Added/ }));
    const item = await dialog('release-notes');
    await user.click(item.getByRole('button', { name: 'History' }));
    return { item };
  })();
  expect(await item.findByText('git could not read the history')).toBeTruthy();
  daemon.restore('item_history');
  await user.click(item.getByRole('button', { name: 'Files' }));
  await user.click(item.getByRole('button', { name: 'History' }));
  expect(await item.findByText('No commits yet')).toBeTruthy();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await user.click(screen.getByRole('button', { name: 'Deleted items' }));
  expect(await screen.findByText('Nothing was deleted')).toBeTruthy();
});
