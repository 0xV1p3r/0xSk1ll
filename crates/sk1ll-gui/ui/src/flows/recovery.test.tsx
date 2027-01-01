// Recovered content by operation: finding copies, and bringing back, deleting or exporting several at once.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch } from './harness';

const open = async (setup?: Parameters<typeof launch>[1]) => {
  const app = launch('recovery', { hash: '#/conflicts', ...setup });
  await heading('Conflicts');
  await screen.findByText('Recovered content');
  return app;
};
const group = (name: string | RegExp) => within(screen.getByRole('region', { name }));

it('lists what each operation set aside, with what it takes on disk, and filters it', async () => {
  const { daemon, user } = await open();
  expect(await screen.findByText('6 copies on disk: 1.3 MiB')).toBeTruthy();
  const forced = group('Replaced with the Draft version (2 copies)');
  expect(forced.getByText('code-review, deploy')).toBeTruthy();
  expect(forced.queryByRole('button', { name: /^Bring back/ })).toBeNull();
  await user.click(forced.getByRole('button', { name: 'Replaced with the Draft version' }));
  // Each copy keeps its own actions.
  expect(forced.getByRole('button', { name: 'Bring back deploy from codex' })).toBeTruthy();
  expect(group('Changes you discarded (2 copies)').getByText('1 needs a decision')).toBeTruthy();

  await user.selectOptions(screen.getByRole('combobox', { name: 'Item' }), 'skill:code-review');
  expect(await screen.findByText(/1 more copy of this group doesn't match the filters/)).toBeTruthy();
  expect(screen.queryByRole('region', { name: /^Changes you discarded/ })).toBeNull();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Date' }), 'older');
  await waitFor(() => expect(screen.queryByRole('region', { name: /^Replaced with/ })).toBeNull());
  expect(screen.getByRole('region', { name: 'code-review from claude' })).toBeTruthy();
  const query = daemon.sent('recovery').at(-1)!.query as { item: string; until: number };
  expect(query.item).toBe('skill:code-review');
  expect(Math.abs(query.until - (Date.now() / 1000 - 30 * 86400))).toBeLessThan(60);
  await user.selectOptions(screen.getByRole('combobox', { name: 'Reason' }), 'pull');
  expect(await screen.findByText('No copies match these filters.')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  expect(await screen.findByRole('region', { name: 'Changes you discarded (2 copies)' })).toBeTruthy();
  await user.click(screen.getByRole('checkbox', { name: 'Only undecided' }));
  await waitFor(() => expect(screen.queryByRole('region', { name: /^Replaced with/ })).toBeNull());
});

it('brings back a selection after a preview, one copy for each item', async () => {
  const { daemon, user } = await open({ setup: daemon => { daemon.recovered.find(entry => entry.id === 'r-2')!.adoptable = false; } });
  await user.click(await screen.findByRole('checkbox', { name: 'Select Replaced with the Draft version (2 copies)' }));
  await user.click(screen.getByRole('checkbox', { name: 'Select code-review from claude' }));
  expect(screen.getByText('3 of 6 selected')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Bring back…' }));
  const review = await dialog('Bring back 3 copies?');
  expect(await review.findByText(/^Can't be brought back:/)).toBeTruthy();
  expect(review.getAllByText(/^Goes to the same place as another copy/)).toHaveLength(2);
  expect(isDisabled(review.getByRole('button', { name: /^Bring back/ }))).toBe(true);
  await user.click(review.getByRole('button', { name: 'Use the copy of code-review from claude, r-5' }));
  await user.click(await review.findByRole('button', { name: 'Bring back 1 copy' }));
  expect(await screen.findByText('1 copy brought back')).toBeTruthy();
  expect(screen.getByText('1 copy not brought back')).toBeTruthy();
  expect((daemon.sent('restore_recovered')[0].request as { ids: string[] }).ids).toEqual(['r-2', 'r-5']);
  expect(daemon.recovered.map(entry => entry.id)).toEqual(['d-1', 'r-1', 'r-2', 'r-3', 'r-4']);
});

it('asks for another look when something changed since the preview', async () => {
  const { daemon, user } = await open();
  await user.click(await screen.findByRole('checkbox', { name: 'Select notes from claude' }));
  await user.click(screen.getByRole('button', { name: 'Bring back…' }));
  const review = await dialog('Bring back 1 copy?');
  await review.findByText("Replaces the last commit's version, which is newer than this copy.");
  daemon.recovered[0].state = 'changed';
  await user.click(review.getByRole('button', { name: 'Bring back 1 copy' }));
  expect(await review.findByText(/changed since the preview/)).toBeTruthy();
  await user.click(review.getByRole('button', { name: 'Review again' }));
  await user.click(await review.findByRole('button', { name: 'Bring back 1 copy' }));
  expect(await screen.findByText('1 copy brought back')).toBeTruthy();
});

it('deletes a selection only once its only copies are confirmed, and keeps one written to since', async () => {
  const { daemon, user } = await open();
  await user.click(await screen.findByRole('checkbox', { name: 'Select Changes you discarded (2 copies)' }));
  await user.click(screen.getByRole('checkbox', { name: 'Select notes from claude' }));
  await user.click(screen.getByRole('button', { name: 'Delete…' }));
  const confirm = await dialog('Delete 3 copies?');
  expect(await confirm.findByText(/It deletes copies that take 20\.0 KiB/)).toBeTruthy();
  const button = confirm.getByRole('button', { name: 'Delete 3 copies' });
  expect(isDisabled(button)).toBe(true);
  await user.click(confirm.getByRole('checkbox', { name: 'Delete the 2 copies that may be the only ones of a change' }));
  // Consent was for what this review listed, not for the next one.
  daemon.override('discard_reviewed', () => Promise.reject({ message: 'the copies changed' }));
  await user.click(button);
  await user.click(await confirm.findByRole('button', { name: 'Review again' }));
  daemon.restore('discard_reviewed');
  const agree = await confirm.findByRole('checkbox', { name: 'Delete the 2 copies that may be the only ones of a change' });
  expect(agree.getAttribute('aria-checked')).toBe('false');
  await user.click(agree);
  daemon.recovered[0].state = 'changed';
  await user.click(confirm.getByRole('button', { name: 'Delete 3 copies' }));
  expect(await screen.findByText('2 copies deleted')).toBeTruthy();
  expect(screen.getByText('1 copy not deleted')).toBeTruthy();
  expect(daemon.recovered.map(entry => entry.id)).toEqual(['d-1', 'r-1', 'r-2', 'r-5']);
});

it('exports a selection into a new folder', async () => {
  const { daemon, user } = await open({ setup: daemon => { daemon.pickedFolder = '~/Documents'; } });
  await user.click(await screen.findByRole('checkbox', { name: 'Select all' }));
  await user.click(screen.getByRole('button', { name: 'Export…' }));
  const form = await dialog('Export 6 copies');
  const submit = form.getByRole('button', { name: 'Export' });
  expect(isDisabled(submit)).toBe(true);
  await user.click(form.getByRole('button', { name: 'Choose folder' }));
  await waitFor(() => expect((form.getByLabelText('Create it in') as HTMLInputElement).value).toBe('~/Documents'));
  const name = form.getByLabelText('Name of the new folder');
  await user.clear(name);
  await user.type(name, 'a/b');
  expect(form.getByText('Enter a name without slashes.')).toBeTruthy();
  await user.clear(name);
  await user.type(name, 'copies');
  daemon.override('export_recovered', () => Promise.reject({ message: "can't export to /home/dev/Documents/copies: that directory isn't empty" }));
  await user.click(submit);
  expect(await form.findByText(/that directory isn't empty/)).toBeTruthy();
  daemon.restore('export_recovered');
  await user.click(submit);
  expect(await screen.findByText('6 copies exported')).toBeTruthy();
  expect((daemon.sent('export_recovered').at(-1)!.request as { dest: string }).dest).toBe('~/Documents/copies');
  expect(daemon.recovered).toHaveLength(6);
});

it('says when recovered content cannot be read or filtered', async () => {
  const { daemon, user } = await open();
  daemon.override('recovery', ({ query }) => (query as { reason?: string }).reason ? Promise.reject({ message: 'Permission denied' }) : undefined);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Reason' }), 'sync');
  expect(await screen.findByText('Could not filter recovered content')).toBeTruthy();
});
