// The Activity screen: this Machine's log, its filters and its links into the Library.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, launch, main, nav, notify } from './harness';

const open = async (options: Parameters<typeof launch>[1] = {}, scenario = 'linked') => {
  const app = launch(scenario, { hash: '#/activity', ...options });
  await heading('Activity');
  return app;
};
const rows = () => main().queryAllByRole('listitem').map(row => row.textContent!);
const last = <T,>(values: T[]) => values.at(-1);

it('lists what happened by day, marks failures in words and says whose log it is', async () => {
  await open();
  expect(await main().findAllByRole('region', { name: /^Today|^Yesterday/ })).not.toHaveLength(0);
  expect(main().getByText(/This log stays on this Machine\. It holds names, not content\./)).toBeTruthy();
  const all = rows().join('\n');
  expect(all).toMatch(/Received 3 commits from laptop: deploy, code-review, .* and 1 more/);
  expect(all).toMatch(/Failed Could not push to the backup: it could not be reached/);
  expect(all).toMatch(/Committed: code-review, style, the manifest/);
  expect(all).toMatch(/Harness claude-work renamed to claude/);
});

it('opens a present item in the Library, under its new name after a rename', async () => {
  const { user } = await open({ setup: daemon => {
    daemon.content.find(entry => entry.id === 'id-code-review')!.item = 'skill:reviewer';
    daemon.content.find(entry => entry.id === 'id-code-review')!.name = 'reviewer';
  } });
  await user.click(await main().findByRole('button', { name: 'and 1 more' }));
  expect(main().getAllByText('old-notes').every(name => name.tagName === 'SPAN')).toBe(true);
  await user.click(main().getAllByRole('button', { name: 'code-review' })[0]);
  await dialog('reviewer');
  expect(await screen.findByRole('heading', { name: 'Library', level: 1, hidden: true })).toBeTruthy();
});

it('filters by Machine, item, action and local days, and clears the filters', async () => {
  const { daemon, user } = await open();
  await user.selectOptions(await main().findByLabelText('Machine'), 'laptop');
  await waitFor(() => expect(rows()).toHaveLength(3));
  await user.type(main().getByLabelText('Skill or Rule'), 'security');
  await waitFor(() => expect(rows()).toHaveLength(2));
  await user.selectOptions(main().getByLabelText('Action'), 'Assignment changed');
  await waitFor(() => expect(rows()).toHaveLength(1));
  await user.type(main().getByLabelText('From'), '2001-02-03');
  await user.type(main().getByLabelText('To'), '2001-02-03');
  expect(await main().findByText('Nothing matches')).toBeTruthy();
  expect(last(daemon.sent('activity'))).toEqual({ query: { machine: 'peer-laptop', item: 'security', action: 'assignment_changed', limit: 50,
    from: new Date(2001, 1, 3).getTime() / 1000, to: new Date(2001, 1, 4).getTime() / 1000 } });
  await user.click(main().getAllByRole('button', { name: 'Clear filters' })[0]);
  await waitFor(() => expect(rows()).toHaveLength(50));
  expect((main().getByLabelText('Skill or Rule') as HTMLInputElement).value).toBe('');
});

it('shows older entries on demand and keeps them when something new happens', async () => {
  const { daemon, user } = await open();
  await waitFor(() => expect(rows()).toHaveLength(50));
  await user.click(main().getByRole('button', { name: 'Show more' }));
  await waitFor(() => expect(rows()).toHaveLength(72));
  expect(main().queryByRole('button', { name: 'Show more' })).toBeNull();
  const before = daemon.sent('activity').length;
  await notify('assignment');
  await waitFor(() => expect(daemon.sent('activity').length).toBeGreaterThan(before));
  expect(rows()).toHaveLength(72);
  // A read in the background is no reason to dim or announce anything.
  daemon.override('activity', () => new Promise(() => {}));
  const reads = daemon.sent('activity').length;
  await notify('peers');
  await waitFor(() => expect(daemon.sent('activity').length).toBeGreaterThan(reads));
  expect(main().getByText('72 entries shown')).toBeTruthy();
  await user.selectOptions(main().getByLabelText('Machine'), 'laptop');
  expect(await main().findByText('Loading activity')).toBeTruthy();
});

it('reads on with the cursor beyond what one request brings', async () => {
  const entry = (id: number) => ({ id, at: 1_700_000_000, action: 'config_exported' });
  const { daemon } = await open({ setup: daemon => daemon.override('activity', ({ query }) => {
    const { before = 61, limit } = query as { before?: number; limit: number };
    // A Daemon may bring fewer than asked for.
    const entries = Array.from({ length: Math.min(limit, 20) }, (_, i) => entry(before - 1 - i));
    return { entries, next: last(entries)!.id, machine: { id: 'm', name: 'here' }, machines: [], actions: ['config_exported'] };
  }) });
  await waitFor(() => expect(rows()).toHaveLength(50));
  expect(daemon.sent('activity').slice(0, 3).map(args => args.query)).toEqual([{ limit: 50 }, { before: 41, limit: 30 }, { before: 21, limit: 10 }]);
});

it('explains an empty log and a failed read, and is found from the sidebar', async () => {
  const { user, daemon } = launch('empty', { setup: daemon => daemon.override('activity', () => Promise.reject({ message: 'log trouble' })) });
  await heading('Library');
  await user.click(nav().getByRole('button', { name: 'Activity' }));
  expect(within(await main().findByRole('alert')).getByText(/log trouble/)).toBeTruthy();
  daemon.restore('activity');
  await notify('assignment');
  expect(await main().findByText('No activity yet')).toBeTruthy();
  expect(main().queryByLabelText('Machine')).toBeNull();
});

it('keeps its filters while another screen shows', async () => {
  const { user } = launch('linked', { hash: '#/activity' });
  await user.selectOptions(await screen.findByLabelText('Action'), 'commit_created');
  await user.click(screen.getByRole('button', { name: 'Machines' }));
  await heading('Machines');
  await user.click(screen.getByRole('button', { name: 'Activity' }));
  expect((await screen.findByLabelText('Action') as HTMLSelectElement).value).toBe('commit_created');
});
