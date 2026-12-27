// Versions: the app updating itself, and the header's warning when the Daemon is older than the app.
// The app's own release comes from package.json; the samples below are pinned relative to 0.1.0.
import { expect, it } from 'vitest';
import { version as appVersion } from '../../package.json';
import { screen, waitFor, within } from '@testing-library/react';
import { heading, launch } from './harness';
import { resetAppUpdate } from '../updateStore';
import type { AvailableUpdate, StatusView } from '../types';

const update: AvailableUpdate = { version: '0.2.0', current_version: '0.1.0', notes: '### Added\n\n- Updates', date: null };
const notice = () => screen.queryByText('0xSk1ll 0.2.0 is available');
// Quits the app and starts it again, keeping what it stored.
const relaunch = (view: { unmount(): void }) => { view.unmount(); resetAppUpdate(); };

it('offers a newer release at startup with its notes, installs it, and says why an install failed', async () => {
  const { daemon, user } = launch('linked', { update });
  const banner = within((await screen.findByText('0xSk1ll 0.2.0 is available')).closest('[role="status"]') as HTMLElement);
  expect(banner.getByText(/This app is 0.1.0/)).toBeTruthy();
  await user.click(banner.getByRole('button', { name: /Release notes/ }));
  expect(await banner.findByText(/- Updates/)).toBeTruthy();
  daemon.override('install_update', () => Promise.reject('Installing the update failed: dpkg refused'));
  await user.click(banner.getByRole('button', { name: 'Update and restart' }));
  expect(await banner.findByText(/dpkg refused/)).toBeTruthy();
  daemon.restore('install_update');
  await user.click(banner.getByRole('button', { name: 'Update and restart' }));
  await waitFor(() => expect(daemon.sent('install_update')).toEqual([{ version: '0.2.0' }, { version: '0.2.0' }]));
});

it('hides a skipped version for good', async () => {
  const { user, view } = launch('linked', { update });
  await screen.findByText('0xSk1ll 0.2.0 is available');
  await user.click(screen.getByRole('button', { name: 'Skip this version' }));
  expect(notice()).toBeNull();

  relaunch(view);
  const { daemon } = launch('linked', { hash: '#/settings', update });
  // Settings still offers it; the header doesn't.
  expect(await screen.findByText('0.2.0 is available')).toBeTruthy();
  expect(daemon.sent('check_update')).toEqual([{}]);
  expect(notice()).toBeNull();
});

it('checks only on demand once the startup check is off, and says when this build can\'t update itself', async () => {
  const first = launch('linked', { hash: '#/settings', update });
  await first.user.click(await screen.findByRole('checkbox', { name: 'Check for updates when the app starts' }));
  relaunch(first.view);
  const second = launch('linked', { hash: '#/settings', update });
  await screen.findByRole('button', { name: 'Check now' });
  expect(second.daemon.sent('updater_available')).toHaveLength(1);
  expect(second.daemon.sent('check_update')).toEqual([]);
  second.daemon.override('check_update', () => null);
  await second.user.click(screen.getByRole('button', { name: 'Check now' }));
  expect(await screen.findByText('Up to date')).toBeTruthy();

  relaunch(second.view);
  const { daemon } = launch('linked', { hash: '#/settings' });
  expect(await screen.findByText(/can't update itself/)).toBeTruthy();
  expect(daemon.sent('check_update')).toEqual([]);
});

const versions = (over: Partial<StatusView>) => ({ setup: (daemon: { status: StatusView }) => { Object.assign(daemon.status, over); } });

it('offers to restart a Daemon older than the app, and compares nothing with a development build', async () => {
  // Pre-releases order before their release.
  const { daemon, user, ...first } = launch('linked', versions({ version: '0.1.0-rc.2 (abc1234567)' }));
  expect(await screen.findByText('The Daemon still runs 0.1.0-rc.2')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Restart Daemon' }));
  await waitFor(() => expect(daemon.sent('restart_daemon')).toEqual([{}]));

  let { view } = first;
  for (const version of [`${appVersion} (abc1234567)`, 'dev']) {
    relaunch(view);
    ({ view } = launch('linked', versions({ version })));
    await heading('Library');
    expect(screen.queryByText(/The Daemon still runs/)).toBeNull();
  }
});
