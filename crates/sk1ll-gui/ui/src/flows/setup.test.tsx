// Getting a Machine going: the first-run wizard, a repo from another Machine or a Git remote, and reaching a Daemon that isn't running.
import { expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import type { UserEvent } from '@testing-library/user-event';
import { checked, dialog, heading, isDisabled, launch, nav, notify } from './harness';
import type { MockDaemon } from '../dev/mock';
import type { ServiceInfo } from '../types';

const toHarnesses = async (user: UserEvent, path?: RegExp) => {
  if (path) await user.click(await screen.findByRole('radio', { name: path }));
  await user.click(await screen.findByRole('button', { name: 'Continue' }));
  return within(await screen.findByRole('list', { name: 'Harnesses' }));
};
it('sets up a new repo: chooses Harnesses before anything syncs, creates the repo, and follows the checklist', async () => {
  const { daemon, user } = launch('first-run');
  const harnesses = await toHarnesses(user);
  expect(checked(harnesses.getByRole('checkbox', { name: 'Use claude' }))).toBe(true);
  expect(harnesses.queryByRole('checkbox', { name: 'Sync gemini' })).toBeNull();
  expect(screen.getByText('Not found on this Machine: gemini')).toBeTruthy();

  // While a choice saves the wizard stays put; a failed save doesn't trap it.
  let fail!: (error: unknown) => void;
  daemon.override('set_setup_harness', () => new Promise((_, reject) => { fail = reject; }));
  await user.click(harnesses.getByRole('checkbox', { name: 'Use codex' }));
  expect(isDisabled(screen.getByRole('button', { name: 'Continue' }))).toBe(true);
  expect(isDisabled(screen.getByRole('button', { name: 'Back' }))).toBe(true);
  fail({ message: 'machine.toml is read-only' });
  expect(await screen.findByText('machine.toml is read-only')).toBeTruthy();
  expect(isDisabled(screen.getByRole('button', { name: 'Continue' }))).toBe(false);
  daemon.restore('set_setup_harness');
  await user.click(harnesses.getByRole('checkbox', { name: 'Use codex' }));
  await waitFor(() => expect(checked(harnesses.getByRole('checkbox', { name: 'Use codex' }))).toBe(false));
  expect(daemon.sent('set_setup_harness').at(-1)).toEqual({ name: 'codex', enabled: false });
  await user.click(screen.getByRole('button', { name: 'Back' }));
  expect(await screen.findByRole('radio', { name: /Start a new skills repo/ })).toBeTruthy();

  await toHarnesses(user);
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  await user.click(await screen.findByRole('button', { name: 'Create skills repo' }));
  await heading('Library');
  expect(daemon.sent('init')).toHaveLength(1);
  const checklist = within(await screen.findByRole('region', { name: 'Getting started' }));
  expect(checklist.getByText('0 of 2 done')).toBeTruthy();
  expect(within(checklist.getByText(/^Commit your Draft/).closest('li')!).getByText(', to do')).toBeTruthy();
  await user.click(checklist.getByRole('button', { name: 'New Rule' }));
  expect(await screen.findByRole('dialog', { name: 'New Rule' })).toBeTruthy();
  await user.keyboard('{Escape}');
  await user.click(checklist.getByRole('button', { name: 'Dismiss' }));
  expect(screen.queryByRole('region', { name: 'Getting started' })).toBeNull();
  expect(localStorage.getItem('sk1ll-getting-started')).toBeNull();
});

it('offers config folders found in the environment as on, and adds the kept ones as Harnesses on Continue', async () => {
  const instance = (kind: string, home: string) => ({ kind, home, skills: `${home}/skills`, instructions: `${home}/rules`, instructions_format: 'rules' as const, mode: 'symlink' as const });
  const { daemon, user } = launch('first-run', { setup: daemon => daemon.harnessCandidates.push(
    { name: 'claude_2', var: 'CLAUDE_CONFIG_DIR', harness: instance('claude', '/home/dev/.claude_2') },
    { name: 'codex-2', var: 'CODEX_HOME', harness: instance('codex', '/home/dev/.codex-work') },
    { name: 'copilot-2', var: 'COPILOT_HOME', harness: instance('copilot', '/home/dev/.claude/skills'), warning: 'overlaps claude' }) });
  await toHarnesses(user);
  const found = within(screen.getByRole('list', { name: 'Config folders found in the environment' }));
  expect(daemon.sent('harness_candidates')).toEqual([{}]);
  expect(checked(found.getByRole('checkbox', { name: 'Use claude_2' }))).toBe(true);
  expect(found.getByText(/from CLAUDE_CONFIG_DIR/)).toBeTruthy();
  const overlapping = found.getByRole('checkbox', { name: 'Use copilot-2' });
  expect(checked(overlapping)).toBe(false);
  expect(isDisabled(overlapping)).toBe(true);
  expect(found.getByText('Not offered: it overlaps claude.')).toBeTruthy();
  await user.click(found.getByRole('checkbox', { name: 'Use codex-2' }));
  expect(daemon.sent('adopt_harness_candidates')).toEqual([]);
  // What it overlapped goes away meanwhile: copilot-2 is eligible now, but was never offered, so it isn't added.
  delete daemon.harnessCandidates[2].warning;

  // One request: the Daemon adds what was kept, by variable and the folder shown, and nothing else.
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  expect(await screen.findByRole('button', { name: 'Create skills repo' })).toBeTruthy();
  expect(daemon.sent('adopt_harness_candidates')).toEqual([{ kept: [{ var: 'CLAUDE_CONFIG_DIR', home: '/home/dev/.claude_2', name: 'claude_2' }] }]);
  expect(daemon.setupHarnesses.find(h => h.name === 'claude_2')?.harness).toEqual(instance('claude', '/home/dev/.claude_2'));
  expect(daemon.setupHarnesses.some(h => h.name === 'codex-2' || h.name === 'copilot-2')).toBe(false);
  // Back again: claude_2 is a Harness now, the declined one is still off.
  await user.click(screen.getByRole('button', { name: 'Back' }));
  const harnesses = within(await screen.findByRole('list', { name: 'Harnesses' }));
  expect(checked(await harnesses.findByRole('checkbox', { name: 'Use claude_2' }))).toBe(true);
  expect(checked(within(screen.getByRole('list', { name: 'Config folders found in the environment' })).getByRole('checkbox', { name: 'Use codex-2' }))).toBe(false);
});

it('lists the found config folders again after the Daemon refused one, so Continue adds only what is left', async () => {
  const instance = (kind: string, home: string) => ({ kind, home, skills: `${home}/skills`, instructions: `${home}/rules`, instructions_format: 'rules' as const, mode: 'symlink' as const });
  const { daemon, user } = launch('first-run', { setup: daemon => daemon.harnessCandidates.push(
    { name: 'claude_2', var: 'CLAUDE_CONFIG_DIR', harness: instance('claude', '/home/dev/.claude_2') },
    { name: 'codex-2', var: 'CODEX_HOME', harness: instance('codex', '/home/dev/.codex-work') }) });
  // The Daemon adds claude_2 and refuses codex-2, once.
  daemon.override('adopt_harness_candidates', () => {
    daemon.restore('adopt_harness_candidates');
    const [claude, codex] = daemon.harnessCandidates;
    daemon.setupHarnesses.push({ name: claude.name, installed: true, enabled: true, preset: false, configured: true, harness: claude.harness });
    return Promise.resolve([{ candidate: claude, outcome: 'added' }, { candidate: codex, outcome: 'refused', reason: 'it overlaps something' }]);
  });
  await toHarnesses(user);
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  expect(await screen.findByText('codex-2: not added: it overlaps something')).toBeTruthy();
  // claude_2 was added: a Harness now, no longer found; codex-2 is still offered.
  const harnesses = within(screen.getByRole('list', { name: 'Harnesses' }));
  expect(checked(await harnesses.findByRole('checkbox', { name: 'Use claude_2' }))).toBe(true);
  const found = within(screen.getByRole('list', { name: 'Config folders found in the environment' }));
  await waitFor(() => expect(found.queryByRole('checkbox', { name: 'Use claude_2' })).toBeNull());
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  expect(await screen.findByRole('button', { name: 'Create skills repo' })).toBeTruthy();
  const kept = (...homes: [string, string, string][]) => ({ kept: homes.map(([v, home, name]) => ({ var: v, home, name })) });
  expect(daemon.sent('adopt_harness_candidates')).toEqual([
    kept(['CLAUDE_CONFIG_DIR', '/home/dev/.claude_2', 'claude_2'], ['CODEX_HOME', '/home/dev/.codex-work', 'codex-2']), kept(['CODEX_HOME', '/home/dev/.codex-work', 'codex-2'])]);
  expect(daemon.setupHarnesses.find(h => h.name === 'codex-2')?.harness.home).toBe('/home/dev/.codex-work');
});

it('says why the Daemon skipped a kept config folder, as it says why it refused one', async () => {
  const instance = (kind: string, home: string) => ({ kind, home, skills: `${home}/skills`, instructions: `${home}/rules`, instructions_format: 'rules' as const, mode: 'symlink' as const });
  const { daemon, user } = launch('first-run', { setup: daemon => daemon.harnessCandidates.push(
    { name: 'claude_2', var: 'CLAUDE_CONFIG_DIR', harness: instance('claude', '/home/dev/.claude_2') },
    { name: 'codex-2', var: 'CODEX_HOME', harness: instance('codex', '/home/dev/.codex-work') }) });
  await toHarnesses(user);
  // codex-2 was offered and kept, but overlaps a Harness by the time the Daemon adds it.
  daemon.harnessCandidates[1].warning = 'overlaps claude';
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  expect(await screen.findByText('codex-2: not added: overlaps claude')).toBeTruthy();
  expect(daemon.sent('adopt_harness_candidates')).toEqual([{ kept: [
    { var: 'CLAUDE_CONFIG_DIR', home: '/home/dev/.claude_2', name: 'claude_2' }, { var: 'CODEX_HOME', home: '/home/dev/.codex-work', name: 'codex-2' }] }]);
  // Listed again: claude_2 is a Harness, codex-2 is shown with what it overlaps and no longer offered.
  const harnesses = within(screen.getByRole('list', { name: 'Harnesses' }));
  expect(checked(await harnesses.findByRole('checkbox', { name: 'Use claude_2' }))).toBe(true);
  const found = within(screen.getByRole('list', { name: 'Config folders found in the environment' }));
  expect(await found.findByText('Not offered: it overlaps claude.')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  expect(await screen.findByRole('button', { name: 'Create skills repo' })).toBeTruthy();
  expect(daemon.sent('adopt_harness_candidates')).toHaveLength(1);
});

it('marks the checklist commit step done after committing part of the Draft', async () => {
  localStorage.setItem('sk1ll-getting-started', 'show');
  const { daemon, user } = launch('alone', { hash: '#/library' });
  const step = () => within(screen.getByText(/^Commit your Draft/).closest('li')!);
  await screen.findByRole('region', { name: 'Getting started' });
  expect(step().getByText(', to do')).toBeTruthy();
  // The app never asks for more than one Machine.
  expect(within(screen.getByText('Connect another Machine').closest('li')!).getByText('Optional')).toBeTruthy();

  await user.click(step().getByRole('button', { name: 'Review Draft' }));
  await user.click(await screen.findByRole('checkbox', { name: 'Select rule:style' }));
  await user.click(screen.getByRole('button', { name: 'Commit (1)' }));
  await user.click((await dialog('Commit changes')).getByRole('button', { name: 'Commit' }));
  await screen.findByText('Commit complete');
  expect(daemon.status.report.drafts).toEqual(['rule:style']);

  await user.click(nav().getByRole('button', { name: 'Library' }));
  // The optional steps stay on offer until the user hides them, and the way back is named.
  const checklist = within(await screen.findByRole('region', { name: 'Getting started' }));
  expect(await checklist.findByText('2 of 2 done. The rest is optional.')).toBeTruthy();
  await user.click(checklist.getByRole('button', { name: 'Dismiss' }));
  expect(screen.queryByRole('region', { name: 'Getting started' })).toBeNull();
  expect(await screen.findByText('Show it again from Ctrl K → Show getting started.')).toBeTruthy();
});

it('restores a repo from a Git remote, and places nothing before the Harnesses were reviewed', async () => {
  const { daemon, user } = launch('first-run');
  await user.click(await screen.findByRole('radio', { name: /Copy from a Git remote/ }));
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  await user.type(await screen.findByLabelText('Git remote'), ' /srv/skills.git ');
  daemon.override('clone_repo', () => Promise.reject({ message: 'repository not found' }));
  await user.click(screen.getByRole('button', { name: 'Clone' }));
  expect(await screen.findByText('repository not found')).toBeTruthy();
  daemon.restore('clone_repo');
  await user.click(screen.getByRole('button', { name: 'Clone' }));
  await screen.findByRole('button', { name: 'Place Skills and Rules' });
  expect(daemon.sent('clone_repo').at(-1)).toEqual({ url: '/srv/skills.git' });
  expect(daemon.sent('confirm_harnesses')).toEqual([]);
  const harnesses = within(await screen.findByRole('list', { name: 'Harnesses' }));
  await user.click(harnesses.getByRole('checkbox', { name: 'Use codex' }));
  await waitFor(() => expect(checked(harnesses.getByRole('checkbox', { name: 'Use codex' }))).toBe(false));
  await user.click(screen.getByRole('button', { name: 'Place Skills and Rules' }));
  await heading('Library');
  expect(daemon.sent('confirm_harnesses')).toHaveLength(1);
});

it('gets its repo from another Machine, once both agreed', async () => {
  const { daemon, user } = launch('first-run');
  await user.click(await screen.findByRole('radio', { name: /Connect to another Machine/ }));
  await user.click(screen.getByRole('button', { name: 'Continue' }));
  // A Machine without a repo has nothing to give.
  daemon.found.brings_repo = false;
  await user.type(await screen.findByLabelText('SSH destination'), 'desktop');
  await user.click(screen.getByRole('button', { name: 'Find Machine' }));
  expect(await screen.findByText('desktop has no skills repo either')).toBeTruthy();
  expect(isDisabled(screen.getByRole('button', { name: 'Ask desktop to link' }))).toBe(true);
  daemon.found.brings_repo = true;
  await user.type(screen.getByLabelText('SSH destination'), '.lan');
  await user.click(screen.getByRole('button', { name: 'Find Machine' }));
  await user.click(await screen.findByRole('button', { name: 'Ask desktop to link' }));
  expect(await screen.findByText('482 913')).toBeTruthy();
  Object.assign(daemon.peers.peers[0], { link: 'connected' });
  Object.assign(daemon.status, { repo_ready: true, review_harnesses: true });
  await notify('peers'); await notify('status');
  await user.click(await screen.findByRole('button', { name: 'Place Skills and Rules' }));
  await heading('Library');
});

const service = (overrides: Partial<ServiceInfo>): ServiceInfo => ({ default_socket: true, binary: '/home/dev/.cargo/bin/sk1ll', manager: 'systemd', available: true, active: false, restartable: false, unit: null, ...overrides });
const mismatch = { message: 'local API mismatch', status: 426, unreachable: false };
it.each<{ name: string; mismatch?: boolean; info: ServiceInfo | 'fails'; check: (user: UserEvent, daemon: MockDaemon) => Promise<void> }>([
  { name: 'starts a stopped Daemon as its systemd user service', info: service({}), check: async (_, daemon) => {
    expect(screen.getByText(/Installs the sk1ll-daemon user service/)).toBeTruthy();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    fireEvent.click(screen.getByRole('button', { name: 'Start the Daemon' }));
    expect(await screen.findByRole('button', { name: 'Daemon started' })).toBeTruthy();
    expect(daemon.sent('start_daemon')).toHaveLength(1);
    // One that never answers can be started again.
    await act(() => vi.advanceTimersByTimeAsync(15000));
    expect(screen.getByText('The Daemon has not answered yet')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Start again' }));
    await act(() => vi.advanceTimersByTimeAsync(50));
    expect(daemon.sent('start_daemon')).toHaveLength(2);
  } },
  { name: 'explains a missing sk1ll command instead of offering to start it', info: service({ binary: null }), check: async () => {
    expect(screen.getByText('The sk1ll command is not installed')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Start the Daemon' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Copy sk1ll daemon' })).toBeTruthy();
  } },
  { name: 'restarts an incompatible Daemon run by an active service', mismatch: true, info: service({ active: true, restartable: true, unit: '/user/sk1ll-daemon.service' }), check: async (user, daemon) => {
    await user.click(screen.getByRole('button', { name: 'Restart Daemon' }));
    await waitFor(() => expect(daemon.sent('restart_daemon')).toHaveLength(1));
  } },
  { name: 'gives the systemd restart command for an incompatible Daemon it cannot restart', mismatch: true, info: service({ binary: null, unit: '/user/sk1ll-daemon.service' }), check: async () => {
    expect(screen.getByRole('button', { name: 'Copy systemctl --user restart sk1ll-daemon' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Restart Daemon' })).toBeNull();
  } },
  { name: 'falls back to the terminal command when the service manager cannot be asked', mismatch: true, info: 'fails', check: async () => {
    expect(screen.getByRole('button', { name: 'Copy sk1ll daemon' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /Copy systemctl/ })).toBeNull();
  } },
])('connection screen $name', async ({ mismatch: incompatible, info, check }) => {
  const { daemon, user } = launch(incompatible ? 'linked' : 'unreachable', { setup: daemon => {
    daemon.override('daemon_service', () => info === 'fails' ? Promise.reject({ message: 'service info unavailable' }) : info);
    if (incompatible) daemon.override('status', () => Promise.reject(mismatch));
  } });
  await screen.findByText(incompatible ? 'Restart the Daemon' : 'Daemon is not running');
  await waitFor(() => expect(daemon.sent('daemon_service').length).toBeGreaterThan(0));
  await new Promise(resolve => setTimeout(resolve));
  await check(user, daemon);
});

it('leaves the restart screen once the incompatible Daemon stops answering', async () => {
  let calls = 0;
  launch('linked', { setup: daemon => daemon.override('status', () => Promise.reject(calls++ ? { message: 'connection refused', unreachable: true } : mismatch)) });
  await screen.findByText('Restart the Daemon');
  await notify('daemon-connection', { reachable: false });
  expect(await screen.findByText('Daemon is not running')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Restart Daemon' })).toBeNull();
});
