// The pieces every screen is built from: reading and changing data, toasts, busy dialogs, search, and small controls.
import { StrictMode, useState } from 'react';
import { expect, it, vi } from 'vitest';
import { act, fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Check } from 'lucide-react';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { Confirm, Nothing, Notice, Pending, Segmented } from '../shared';
import { ToastProvider, closeToast, toast } from '../toast';
import { useMutation, useResource } from '../hooks';
import { searchScore } from '../model';
import { heading, launch } from './harness';

// Reads that finish only when told to.
function reads() {
  const calls: { resolve: (value: string) => void; reject: (error: unknown) => void }[] = [];
  return { calls, load: () => new Promise<string>((resolve, reject) => { calls.push({ resolve, reject }); }) };
}
const settle = (action: () => void) => act(async () => { action(); });

it('shows a read that a stream of revisions overtakes, then reads once more', async () => {
  const { calls, load } = reads();
  const { result, rerender } = renderHook(({ revision }) => useResource(load, revision), { initialProps: { revision: 0 } });
  for (const revision of [1, 2, 3]) rerender({ revision });
  expect(calls).toHaveLength(1);
  await settle(() => calls[0].resolve('first'));
  expect(result.current).toMatchObject({ data: 'first', loading: true });
  expect(calls).toHaveLength(2);
  await settle(() => calls[1].resolve('second'));
  expect(result.current).toMatchObject({ data: 'second', loading: false, error: '' });
  expect(calls).toHaveLength(2);
  rerender({ revision: 4 });
  rerender({ revision: 5 });
  await settle(() => calls[2].reject('gone'));
  expect(result.current).toMatchObject({ data: 'second', loading: true });
  await settle(() => calls[3].resolve('third'));
  expect(result.current).toMatchObject({ data: 'third', loading: false, error: '' });
});

it('discards the older reply for a new query, an explicit refresh, and after being disabled', async () => {
  const one = reads(), two = reads();
  const { result, rerender } = renderHook(({ load, revision, enabled }) => useResource(load, revision, undefined, enabled), { initialProps: { load: one.load, revision: 0, enabled: true } });
  // The query and the revision change together: still one read.
  rerender({ load: two.load, revision: 1, enabled: true });
  expect(two.calls).toHaveLength(1);
  await settle(() => two.calls[0].resolve('new query'));
  await settle(() => one.calls[0].resolve('old query'));
  expect(result.current).toMatchObject({ data: 'new query', loading: false });
  await settle(() => { void result.current.refresh(); void result.current.refresh(); });
  await settle(() => two.calls[1].resolve('superseded'));
  expect(result.current).toMatchObject({ data: 'new query', loading: true });
  await settle(() => two.calls[2].resolve('refreshed'));
  expect(result.current).toMatchObject({ data: 'refreshed', loading: false });
  await settle(() => { void result.current.refresh(); });
  rerender({ load: two.load, revision: 1, enabled: false });
  await settle(() => two.calls[3].resolve('disabled'));
  expect(result.current.data).toBe('refreshed');
});

it('reads under StrictMode, whose first mount is thrown away', async () => {
  const { calls, load } = reads();
  const { result, rerender } = renderHook(({ revision }) => useResource(load, revision), { initialProps: { revision: 0 }, wrapper: StrictMode });
  expect(calls).toHaveLength(2);
  await settle(() => calls[0].resolve('thrown away'));
  expect(result.current.data).toBeUndefined();
  rerender({ revision: 1 });
  await settle(() => calls[1].resolve('kept'));
  expect(result.current).toMatchObject({ data: 'kept', loading: true });
  await settle(() => calls[2].resolve('latest'));
  expect(result.current).toMatchObject({ data: 'latest', loading: false });
});

const notifications = () => within(screen.getByRole('region', { name: 'Notifications' }));

it('reports a failure in place, or as a toast once the component is gone', async () => {
  render(<ToastProvider><span /></ToastProvider>);
  for (const wrapper of [undefined, StrictMode]) {
    const { result, unmount } = renderHook(() => useMutation(undefined, 'Rename failed'), { wrapper });
    await act(() => result.current.run(() => Promise.reject('in place')));
    expect(result.current).toMatchObject({ error: 'in place', pending: false });
    expect(screen.queryByText('Rename failed')).toBeNull();
    act(() => result.current.reset());
    expect(result.current.error).toBe('');
    const { calls, load } = reads();
    let running: Promise<void> | undefined;
    act(() => { running = result.current.run(load); });
    unmount();
    await act(async () => { calls[0].reject('too late'); await running; });
    expect(notifications().getByText('Rename failed')).toBeTruthy();
    expect(notifications().getByText('too late')).toBeTruthy();
    act(() => closeToast('failure:Rename failed\ntoo late'));
    await waitFor(() => expect(screen.queryByText('Rename failed')).toBeNull());
  }
});

it('updates a toast in place, counts repeated failures, and never hides or moves a button for another', async () => {
  render(<ToastProvider><span /></ToastProvider>);
  let id = '';
  act(() => { id = toast({ title: 'Pulling', description: 'From the backup', pending: true }); });
  expect(notifications().queryByText('Dismiss')).toBeNull();
  act(() => { expect(toast({ id, title: 'Pull complete' })).toBe(id); });
  expect(notifications().queryByText('Pulling')).toBeNull();
  expect(notifications().queryByText('From the backup')).toBeNull();
  expect(notifications().getByText('Pull complete')).toBeTruthy();
  expect(notifications().getByText('Dismiss')).toBeTruthy();
  act(() => { for (let i = 0; i < 3; i++) toast({ title: 'Push failed', description: 'offline', tone: 'destructive' }); });
  expect(notifications().getAllByText('Push failed')).toHaveLength(1);
  expect(notifications().getByText('Happened 3 times.')).toBeTruthy();
  const run = vi.fn();
  act(() => { toast({ title: 'Removed', tone: 'warning', action: { label: 'Undo', run } }); toast({ title: 'Newest' }); });
  expect(notifications().getByText('F6')).toBeTruthy();
  const order = () => within(screen.getByRole('region', { name: 'Notifications' })).getAllByText(/^(Pull complete|Push failed|Rename failed|Removed|Newest)$/)
    .filter(title => !title.closest('[hidden]')).map(title => title.textContent);
  // The newest is last, and the one with a button after all others.
  expect(order()).toEqual(['Push failed', 'Newest', 'Removed']);
  expect(notifications().getByText('1 older message waiting')).toBeTruthy();
  act(() => { for (const description of ['one', 'two', 'three']) toast({ title: 'Rename failed', description, tone: 'destructive' }); });
  expect(order()).toEqual(['Rename failed', 'Rename failed', 'Removed']);
  expect(notifications().getByText('4 older messages waiting')).toBeTruthy();
  fireEvent.click(notifications().getByText('Undo'));
  expect(run).toHaveBeenCalledOnce();
  await waitFor(() => expect(notifications().queryByText('Removed')).toBeNull());
  expect(order()).toEqual(['Rename failed', 'Rename failed', 'Rename failed']);
});

it('keeps a busy dialog open, without a close button, and the App behind it in place', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  const view = render(<Dialog open><DialogContent busy><DialogTitle>Working</DialogTitle></DialogContent></Dialog>);
  const working = await screen.findByRole('dialog', { name: 'Working' });
  expect(working.getAttribute('aria-busy')).toBe('true');
  expect(within(working).queryByRole('button', { name: 'Close' })).toBeNull();
  await user.keyboard('{Control>}k{/Control}');
  expect(screen.queryByRole('dialog', { name: 'Jump to' })).toBeNull();
  act(() => { window.location.hash = '#/draft'; });
  await waitFor(() => expect(window.location.hash).toBe('#/library'));
  view.rerender(<Dialog open><DialogContent><DialogTitle>Working</DialogTitle></DialogContent></Dialog>);
  expect(within(working).getByRole('button', { name: 'Close' })).toBeTruthy();
  view.unmount();
  await user.keyboard('{Control>}k{/Control}');
  expect(await screen.findByRole('dialog', { name: 'Jump to' })).toBeTruthy();
});

it('forgets a confirmation\'s old error when it opens again', async () => {
  const user = userEvent.setup();
  render(<Confirm label="Remove" title="Remove it?" description="Gone for good." action={() => Promise.reject('refused')} onDone={() => {}} />);
  await user.click(screen.getByRole('button', { name: 'Remove' }));
  await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Remove' }));
  expect(await screen.findByText('refused')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(await screen.findByRole('button', { name: 'Remove' }));
  expect(await screen.findByRole('dialog', { name: 'Remove it?' })).toBeTruthy();
  expect(screen.queryByText('refused')).toBeNull();
});

it('picks one option, and draws tones, empty states and pending buttons', async () => {
  const user = userEvent.setup();
  function Filter() {
    const [value, setValue] = useState<'all' | 'some' | null>('all');
    return <Segmented label="Filter" value={value} onChange={setValue} options={[{ value: 'all', label: 'All', count: 2 }, { value: 'some', label: 'Some', ariaLabel: 'Only some' }]} />;
  }
  render(<Filter />);
  const group = within(screen.getByRole('group', { name: 'Filter' }));
  const pressed = () => group.getAllByRole('button').map(button => button.getAttribute('aria-pressed'));
  await user.click(group.getByRole('button', { name: 'Only some' }));
  expect(pressed()).toEqual(['false', 'true']);
  // Pressing it again keeps it.
  await user.click(group.getByRole('button', { name: 'Only some' }));
  expect(pressed()).toEqual(['false', 'true']);

  const { container, rerender } = render(<Notice title="Done" tone="success">Saved.</Notice>);
  expect(container.querySelector('svg.lucide-circle-check')).toBeTruthy();
  expect(screen.getByRole('status').textContent).toBe('DoneSaved.');
  rerender(<Notice title="Failed" tone="destructive">Not saved.</Notice>);
  expect(screen.getByRole('alert').textContent).toBe('FailedNot saved.');
  rerender(<Nothing icon={Check}>All clear</Nothing>);
  expect(container.querySelector('svg.lucide-check')).toBeTruthy();
  for (const pending of [false, true]) {
    rerender(<button><Pending pending={pending}><Check data-icon="inline-start" />Commit</Pending></button>);
    expect(container.querySelectorAll('svg')).toHaveLength(1);
    expect(!!container.querySelector('svg.animate-spin')).toBe(pending);
  }
});

it('ranks search matches, the name first', () => {
  expect(searchScore('')).toBeGreaterThan(0);
  expect(searchScore('  ', 'pdf')).toBeGreaterThan(0);
  for (const [query, ...fields] of [['pdx', 'pdf'], ['code pdf', 'code-review', 'Reviews code'], ['pdf', null, undefined]] as const) expect(searchScore(query, ...fields)).toBe(0);
  for (const query of ['code-review', 'CODE_REVIEW ', 'review code', 'rev', 'review pull']) expect(searchScore(query, 'code-review', 'For pull requests')).toBeGreaterThan(0);
  const ranked: [string, string?][] = [['review'], ['review-notes'], ['code-review'], ['preview'], ['notes', 'review'], ['notes', 'Can preview']];
  const scores = ranked.map(fields => searchScore('review', ...fields));
  expect(scores).toEqual([...scores].sort((a, b) => b - a));
  expect(new Set(scores).size).toBe(scores.length);
  expect(searchScore('a.b', 'axb')).toBe(0);
});
