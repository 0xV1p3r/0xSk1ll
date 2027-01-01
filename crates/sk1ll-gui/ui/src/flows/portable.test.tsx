// Settings: this Machine's configuration, exported to a file and restored from one after a review.
import { afterEach, expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { checked, dialog, heading, isDisabled, launch } from './harness';
import type { ConfigFile, RestoreConfigPreview, RestoreConfigRequest } from '../types';

afterEach(() => localStorage.clear());

async function openRestore(setup?: Parameters<typeof launch>[1]) {
  const launched = launch('linked', { hash: '#/settings', ...setup });
  await heading('Settings');
  await launched.user.click(await screen.findByRole('button', { name: 'Restore configuration…' }));
  const review = await dialog('Restore configuration');
  return { ...launched, review };
}
const restoreButton = () => screen.getByRole('button', { name: 'Restore' });

it('exports with the app\'s preferences, where the user says', async () => {
  localStorage.setItem('sk1ll-theme', 'dark');
  localStorage.setItem('sk1ll-sidebar-open', 'false');
  // Neither is a preference to take elsewhere; the second names a linked Machine.
  localStorage.setItem('sk1ll-skipped-updates', '["9.9.9"]');
  localStorage.setItem('assignment-machines', '["peer-laptop"]');
  const { daemon, user } = launch('linked', { hash: '#/settings', setup: daemon => {
    daemon.override('export_config', () => ({ text: 'the text', warnings: ['tool uses /opt/tool, which is outside the home directory'] }));
  } });
  const button = await screen.findByRole('button', { name: 'Export configuration' });
  await waitFor(() => expect(isDisabled(button)).toBe(false));
  await user.click(button);
  expect(await screen.findByText('Configuration exported')).toBeTruthy();
  expect(screen.getByText('~/sk1ll-configuration.toml')).toBeTruthy();
  expect(screen.getByText(/tool uses \/opt\/tool/)).toBeTruthy();
  expect(daemon.sent('export_config')).toEqual([{ request: { app: { theme: 'dark', sidebar: false, check_updates: true, editor: 'code' } } }]);
  expect(daemon.sent('save_config_file')).toEqual([{ text: 'the text' }]);

  // Closing the system's dialog exports nothing, and says nothing.
  daemon.override('save_config_file', () => null);
  await user.click(button);
  await waitFor(() => expect(daemon.sent('save_config_file')).toHaveLength(2));
  await waitFor(() => expect(screen.queryByText('Configuration exported')).toBeNull());
  daemon.override('save_config_file', () => Promise.reject({ message: 'the disk is full' }));
  await user.click(button);
  expect(await screen.findByText('the disk is full')).toBeTruthy();
});

it('shows what a file changes, maps its paths, and restores exactly that', async () => {
  const { daemon, user, review } = await openRestore();
  expect(await review.findByText('~/Downloads/desktop.toml')).toBeTruthy();
  const harnesses = within(await review.findByRole('region', { name: 'Harnesses' }));
  expect(harnesses.getByText('Added')).toBeTruthy();
  expect(harnesses.getByText('Turned off')).toBeTruthy();
  expect(harnesses.getByText(/left as they are: claude/)).toBeTruthy();
  expect(within(review.getByRole('region', { name: 'Assignment' })).getByText(/the collection Team work on; turned off code-review/)).toBeTruthy();
  expect(review.getByText(/kept until they are: team-handbook, the collection Team work\./)).toBeTruthy();
  const marks = within(review.getByRole('region', { name: 'Favorites, pins and saved searches' }));
  expect(marks.getAllByRole('listitem').map(row => row.textContent)).toEqual(['New favorites: deploy', 'New pins, after yours: team-handbook']);
  expect(marks.getByText(/marks are kept until they are: team-handbook/)).toBeTruthy();
  expect(within(review.getByRole('region', { name: 'App' })).getAllByRole('listitem').map(row => row.textContent))
    .toEqual(['Theme: Dark', 'Look for app updates at startup: off', 'Preferred editor: Neovim']);
  expect(within(review.getByRole('region', { name: 'Already placed' })).getByText('/home/dev/.codex/skills/code-review')).toBeTruthy();

  // A typed path has to be previewed before anything can be restored with it.
  const path = review.getByRole('textbox', { name: /\/home\/ada\/\.agents/ });
  await user.clear(path); await user.type(path, 'nowhere');
  expect(isDisabled(restoreButton())).toBe(true);
  await user.click(review.getByRole('button', { name: 'Update preview' }));
  expect(await review.findByText(/must be absolute/)).toBeTruthy();
  expect(review.getByText(/1 problem to solve/)).toBeTruthy();
  expect(isDisabled(restoreButton())).toBe(true);
  await user.click(review.getByRole('button', { name: 'Use ~/.agents' }));
  expect(await review.findByText('Exists on this Machine')).toBeTruthy();
  await waitFor(() => expect(isDisabled(restoreButton())).toBe(false));
  expect(daemon.sent('restore_config')).toEqual([]);

  await user.click(restoreButton());
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Restore configuration' })).toBeNull());
  const sent = daemon.sent('restore_config') as { request: RestoreConfigRequest }[];
  expect(sent).toHaveLength(1);
  expect(sent[0].request.mappings).toEqual([{ from: '/home/ada/.agents', to: '~/.agents' }]);
  expect(sent[0].request.fingerprint).toBeTruthy();
  // The app's own preferences are applied at once.
  expect(document.documentElement.classList.contains('dark')).toBe(true);
  expect(localStorage.getItem('sk1ll-check-updates')).toBe('off');
  expect(daemon.sent('set_preferred_editor')).toEqual([{ editorId: 'nvim' }]);
  await waitFor(() => expect((screen.getByLabelText('Preferred editor') as HTMLSelectElement).value).toBe('nvim'));
  expect(await screen.findByRole('cell', { name: 'agents' })).toBeTruthy();
  await waitFor(() => expect(checked(screen.getByRole('checkbox', { name: 'Desktop notifications' }))).toBe(false));
});

it('restores only the parts chosen', async () => {
  const { daemon, user, review } = await openRestore();
  for (const part of ['Harnesses', 'Assignment', 'Desktop notifications', 'Favorites, pins and saved searches']) await user.click(await review.findByRole('checkbox', { name: part }));
  await waitFor(() => expect(review.queryByRole('region', { name: 'Harnesses' })).toBeNull());
  await waitFor(() => expect(isDisabled(restoreButton())).toBe(false));
  await user.click(restoreButton());
  await waitFor(() => expect(localStorage.getItem('sk1ll-theme')).toBe('dark'));
  expect(daemon.sent('restore_config')).toEqual([]);
});

it('asks for a new preview when the configuration changed meanwhile, and leaves the app alone', async () => {
  const { daemon, user, review } = await openRestore();
  await user.click(await review.findByRole('button', { name: 'Use ~/.agents' }));
  await waitFor(() => expect(isDisabled(restoreButton())).toBe(false));
  daemon.setupHarnesses.push({ ...daemon.setupHarnesses[0], name: 'later' });
  await user.click(restoreButton());
  expect(await review.findByText(/changed since the preview/)).toBeTruthy();
  expect(isDisabled(restoreButton())).toBe(true);
  expect(localStorage.getItem('sk1ll-theme')).toBeNull();
  await user.click(review.getByRole('button', { name: 'Preview again' }));
  await waitFor(() => expect(isDisabled(restoreButton())).toBe(false));
});

it('says what a restore that stopped half-way did', async () => {
  const { user, review } = await openRestore({ setup: daemon => daemon.override('restore_config', () => ({
    complete: false, paused: ['codex'], previous: '/state/machine-before-restore.pending.toml', errors: ['the Assignment is restored, but machine.toml is not: edited meanwhile'],
  })) });
  await review.findByRole('region', { name: 'Harnesses' });
  await waitFor(() => expect(isDisabled(restoreButton())).toBe(false));
  await user.click(restoreButton());
  const failed = within(await review.findByRole('region', { name: 'What failed' }));
  expect(failed.getByText(/stopped half-way/)).toBeTruthy();
  expect(failed.getByText(/Off until you finish: codex/)).toBeTruthy();
  expect(failed.getByText('/state/machine-before-restore.pending.toml')).toBeTruthy();
  expect(localStorage.getItem('sk1ll-theme')).toBeNull();
  await user.click(review.getByRole('button', { name: 'Done' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Restore configuration' })).toBeNull());
});

it('refuses a file it can\'t read, and opens nothing when the chooser is closed', async () => {
  const { daemon, user, review } = await openRestore({ setup: daemon => {
    daemon.override('preview_restore_config', () => Promise.reject({ status: 400, message: 'this configuration file has format version 9, and this sk1ll reads up to 1' }));
  } });
  expect(await review.findByText(/format version 9/)).toBeTruthy();
  expect(isDisabled(restoreButton())).toBe(true);
  await user.click(review.getByRole('button', { name: 'Cancel' }));
  daemon.override('open_config_file', () => null satisfies ConfigFile | null);
  await user.click(await screen.findByRole('button', { name: 'Restore configuration…' }));
  await waitFor(() => expect(daemon.sent('open_config_file')).toHaveLength(2));
  expect(screen.queryByRole('dialog', { name: 'Restore configuration' })).toBeNull();
});

it('keeps an editor this Machine lacks out of the restore, and says when there is nothing to do', async () => {
  const same: Partial<RestoreConfigPreview> = { harnesses: [], assignment: null, notifications: null, library: null, placed: [], sync: [], paths: [], app: { theme: 'system', editor: 'zed' },
    contents: { harnesses: true, assignment: false, notifications: true, library: false } };
  const { review } = await openRestore({ setup: daemon => daemon.override('preview_restore_config', () => ({
    fingerprint: 'x', path: '/m', kept: [], not_detected: [], problems: [], warnings: [], unfinished: false, ...same })) });
  expect(await review.findByText(/zed isn't on this Machine/)).toBeTruthy();
  expect(review.getByText(/Nothing to change/)).toBeTruthy();
  expect(isDisabled(review.getByRole('checkbox', { name: /^Assignment/ }))).toBe(true);
  expect(isDisabled(restoreButton())).toBe(true);
});
