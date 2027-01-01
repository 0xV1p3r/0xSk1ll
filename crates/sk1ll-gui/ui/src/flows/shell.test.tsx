// The app shell: which screens a Machine gets, moving between them, the command palette, and what each Daemon
// notification refreshes.
import { expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { emit } from '@tauri-apps/api/event';
import { dialog, heading, launch, main, nav, notify } from './harness';

it('closes the theme menu on selection and keeps the selected theme', async () => {
  const { user } = launch('linked');
  await heading('Library');
  const trigger = screen.getByRole('button', { name: 'Theme' });
  await user.click(trigger);
  await user.click(await screen.findByRole('menuitemradio', { name: 'Dark' }));
  await waitFor(() => expect(trigger.getAttribute('aria-expanded')).toBe('false'));
  expect(document.documentElement.classList.contains('dark')).toBe(true);
  await user.click(trigger);
  expect((await screen.findByRole('menuitemradio', { name: 'Dark' })).getAttribute('aria-checked')).toBe('true');
  await user.click(screen.getByRole('menuitemradio', { name: 'System' }));
  await waitFor(() => expect(trigger.getAttribute('aria-expanded')).toBe('false'));
  expect(document.documentElement.classList.contains('dark')).toBe(false);
  // The palette changes the same setting.
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'dark{Enter}');
  expect(document.documentElement.classList.contains('dark')).toBe(true);
  await user.click(trigger);
  expect((await screen.findByRole('menuitemradio', { name: 'Dark' })).getAttribute('aria-checked')).toBe('true');
  await user.click(screen.getByRole('menuitemradio', { name: 'System' }));
});

it('goes on asking for the status, and drops an address of a screen that is gone', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon } = launch('alone', { hash: '#/gone' });
  await heading('Library');
  expect(screen.getByRole('status', { name: 'Daemon connected' })).toBeTruthy();
  const polls = daemon.sent('status').length;
  await act(() => vi.advanceTimersByTimeAsync(16000));
  expect(daemon.sent('status').length).toBeGreaterThan(polls);
});

it('opens the screen named in the address, the Library otherwise, and moves focus to each screen it goes to', async () => {
  const draft = launch('linked', { hash: '#/draft' });
  await heading('Draft');
  draft.view.unmount();
  const { user } = launch('linked', { hash: '#/unknown' });
  await heading('Library');
  expect(nav().getAllByRole('button').map(button => button.textContent)).toEqual(['Library', 'Draft', 'Conflicts', 'Imports', 'Collections', 'Assignment', 'Machines', 'Activity', 'Settings']);
  expect(await nav().findByLabelText('1 linked Machine to look at')).toBeTruthy();
  await user.click(nav().getByRole('button', { name: 'Machines' }));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Machines', level: 1 })));
  expect(window.location.hash).toBe('#/machines');
  expect(nav().getByRole('button', { name: 'Machines' }).getAttribute('aria-current')).toBe('page');
});

it('jumps anywhere from the command palette, matching every word in any order, and gives focus back when dismissed', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  const trigger = screen.getByRole('button', { name: /^Jump to/ });
  for (const dismiss of [() => user.keyboard('{Escape}'), async () => user.click((await dialog('Jump to')).getByRole('button', { name: 'Close' }))]) {
    await user.click(trigger);
    const input = await screen.findByRole('combobox', { name: 'Search commands' });
    await waitFor(() => expect(document.activeElement).toBe(input));
    await dismiss();
    await waitFor(() => expect(document.activeElement).toBe(trigger));
  }

  await user.keyboard('{Control>}k{/Control}');
  let input = await screen.findByRole('combobox', { name: 'Search commands' });
  await user.type(input, '  laptop   machine ');
  expect(screen.getAllByRole('option').map(option => option.textContent)).toEqual(['Machine: laptop', 'Search the Library for "laptop   machine"']);
  expect(input.getAttribute('aria-activedescendant')).toBe('cmd-machine-peer-laptop');
  await user.keyboard('{Enter}');
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'laptop', level: 3 })));

  // A query nothing matches still goes on in the Library.
  await user.click(trigger);
  input = await screen.findByRole('combobox', { name: 'Search commands' });
  await user.type(input, 'pull missing');
  expect(screen.getAllByRole('option').map(option => option.textContent)).toEqual(['Search the Library for "pull missing"']);
  // An action runs in place, so focus goes back to where it was.
  await user.clear(input);
  await user.type(input, 'pull action');
  await user.click(screen.getByRole('option', { name: 'Action: Pull from backup' }));
  expect(await screen.findByText('Already up to date')).toBeTruthy();
  expect(daemon.sent('pull')).toEqual([{}]);
  await waitFor(() => expect(document.activeElement).toBe(trigger));

  // An action that opens a form opens it on its screen.
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'add import{Enter}');
  expect(await screen.findByRole('dialog', { name: 'Add Import' })).toBeTruthy();
  await user.keyboard('{Escape}');

  // A Skill opens in the Library, which keeps its own search.
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'skill: pdf{Enter}');
  expect(await screen.findByRole('dialog', { name: /pdf/ })).toBeTruthy();
  expect(window.location.hash).toBe('#/library');
  expect((screen.getByLabelText(/^Search names/) as HTMLInputElement).value).toBe('');

  // From an open item, the search closes it.
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'server container');
  expect(screen.getAllByRole('option').map(option => option.textContent)).toEqual(['Skill: deploy', 'Search the Library for "server container"']);
  await user.keyboard('{ArrowUp}{Enter}');
  await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText(/^Search names/)));
  expect((screen.getByLabelText(/^Search names/) as HTMLInputElement).value).toBe('server container');
  expect(screen.queryByRole('dialog', { name: 'pdf' })).toBeNull();
});

it('opens collections, deleted items and the Assignment history from the palette', async () => {
  const { user } = launch('collections', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  const run = async (query: string, label: RegExp) => {
    await user.keyboard('{Control>}k{/Control}');
    await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), query);
    await user.click(await screen.findByRole('option', { name: label }));
  };
  await run('collection', /^Collection: Writing/);
  await dialog(/^Writing/);
  await user.keyboard('{Escape}');
  await run('new collection', /^Action: New collection/);
  await dialog('New collection');
  await user.keyboard('{Escape}');
  await run('undelete', /deleted items/);
  await dialog('Deleted items');
  await user.keyboard('{Escape}');
  await run('undo', /Assignment history/);
  await dialog('Assignment history');
});

it.each([['commit', 'Go to: Draft'], ['resolve', 'Go to: Conflicts'], ['notifications', 'Go to: Settings'], ['pdf', 'Skill: pdf'], ['docker', 'Skill: deploy'], ['', 'Go to: Library']])('puts the best match for "%s" first in the palette', async (query, label) => {
  const { user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  await user.keyboard('{Control>}k{/Control}');
  const input = await screen.findByRole('combobox', { name: 'Search commands' });
  if (query) await user.type(input, query);
  expect(screen.getAllByRole('option')[0].textContent).toBe(label);
  // A held Ctrl+K doesn't flicker it shut.
  fireEvent.keyDown(input, { key: 'k', ctrlKey: true, repeat: true });
  await user.keyboard('{Escape}');
  // Nothing had the focus before, so the heading gets it rather than "Skip to content".
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Library', level: 1 })));
});

it('keeps the palette highlight on its command while the list changes, and runs an action once at a time in one toast', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  await user.keyboard('{Control>}k{/Control}');
  let input = await screen.findByRole('combobox', { name: 'Search commands' });
  await user.type(input, 'skill:');
  await user.keyboard('{ArrowDown}');
  const highlighted = () => screen.getByRole('option', { selected: true }).textContent;
  const before = highlighted();
  daemon.content.unshift({ ...daemon.content[0], name: 'aaa', item: 'skill:aaa', id: 'id-aaa' });
  await notify('draft');
  expect(await screen.findByRole('option', { name: 'Skill: aaa' })).toBeTruthy();
  expect(highlighted()).toBe(before);
  await user.keyboard('{Escape}');

  let finish!: () => void;
  daemon.override('pull', () => new Promise((_, reject) => { finish = () => reject({ message: 'no route to the backup' }); }));
  for (let i = 0; i < 2; i++) {
    await user.keyboard('{Control>}k{/Control}');
    input = await screen.findByRole('combobox', { name: 'Search commands' });
    await user.type(input, 'pull{Enter}');
    await waitFor(() => expect(screen.queryByRole('combobox', { name: 'Search commands' })).toBeNull());
  }
  expect(daemon.sent('pull')).toHaveLength(1);
  const toasts = within(screen.getByRole('region', { name: 'Notifications' }));
  expect(toasts.getAllByText('Pulling…')).toHaveLength(1);
  await act(async () => finish());
  expect(await toasts.findByText('Pull failed')).toBeTruthy();
  expect(toasts.queryByText('Pulling…')).toBeNull();
});

it('asks before Back closes a dialog with typed text', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'new skill{Enter}');
  const name = (await dialog('New Skill')).getByLabelText('Name');
  await user.type(name, 'triage');
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  act(() => { window.location.hash = '#/draft'; });
  await waitFor(() => expect(confirm).toHaveBeenCalledOnce());
  expect(window.location.hash).toBe('#/library');
  expect((name as HTMLInputElement).value).toBe('triage');
  confirm.mockReturnValue(true);
  act(() => { window.location.hash = '#/draft'; });
  await heading('Draft');
});

it('says with each screen what waits there, and ignores a held Enter on a button', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  expect((await nav().findByRole('button', { name: 'Draft' })).getAttribute('aria-description')).toBe('2 Draft items');
  expect(nav().getByRole('button', { name: 'Settings' }).hasAttribute('aria-description')).toBe(false);
  const button = screen.getByRole('button', { name: 'Update Harnesses' });
  button.focus();
  // False: the browser won't press the button.
  expect(fireEvent.keyDown(button, { key: 'Enter', repeat: true })).toBe(false);
  await user.keyboard('{Enter}');
  await dialog('Update Harnesses');
});

it('lists the keyboard shortcuts on ?, but not while typing, and from the palette', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  await user.type(screen.getByRole('searchbox'), '?');
  expect(screen.queryByRole('dialog', { name: 'Keyboard shortcuts' })).toBeNull();
  act(() => screen.getByRole('heading', { level: 1 }).focus());
  await user.keyboard('?');
  expect((await dialog('Keyboard shortcuts')).getByText('Jump to a screen, item or action')).toBeTruthy();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Keyboard shortcuts' })).toBeNull());
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'shortcuts{Enter}');
  await dialog('Keyboard shortcuts');
});

it('covers the App while the Daemon is gone, and gives back the open dialog with its text', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'new skill{Enter}');
  const name = (await dialog('New Skill')).getByLabelText('Name') as HTMLInputElement;
  await user.type(name, 'triage');
  for (const [failure, title] of [[{ unreachable: true, message: 'connection refused' }, 'Daemon is not running'], [{ status: 426, message: 'local API mismatch' }, 'Restart the Daemon']] as const) {
    daemon.override('status', () => Promise.reject(failure));
    await notify('daemon-connection', { reachable: false });
    const layer = await screen.findByRole('dialog', { name: 'Daemon connection' });
    await waitFor(() => expect(document.activeElement).toBe(within(layer).getByRole('heading', { name: title, level: 1 })));
    await user.keyboard('{Escape}{Control>}k{/Control}');
    expect(screen.queryByRole('combobox', { name: 'Search commands' })).toBeNull();
    act(() => { window.location.hash = '#/draft'; });
    await waitFor(() => expect(window.location.hash).toBe('#/library'));
    const reads = daemon.sent('imports').length;
    daemon.restore('status');
    await notify('status');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Daemon connection' })).toBeNull());
    expect(document.activeElement).toBe(name);
    expect(name.value).toBe('triage');
    // It reads again what it may have missed.
    await waitFor(() => expect(daemon.sent('imports').length).toBeGreaterThan(reads));
  }
});

it('offers Retry when the Library can\'t be read at first, not an empty Library', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library', setup: d => d.override('skills', () => Promise.reject({ message: 'skills repo is locked' })) });
  await heading('Library');
  expect(await main().findByText('skills repo is locked')).toBeTruthy();
  expect(main().queryByText('Nothing in the Library yet')).toBeNull();
  daemon.restore('skills');
  await user.click(main().getByRole('button', { name: 'Retry' }));
  expect(await screen.findByRole('table', { name: 'Skills and Rules' })).toBeTruthy();
});

it('toggles the sidebar with Ctrl+B outside text fields and dialogs, and remembers it only in a wide window', async () => {
  const width = window.innerWidth;
  const { user } = launch('linked', { hash: '#/library' });
  await screen.findByRole('table', { name: 'Skills and Rules' });
  const state = () => document.querySelector('[data-slot="sidebar"]')!.getAttribute('data-state');
  try {
    await user.click(screen.getByRole('searchbox'));
    await user.keyboard('{Control>}b{/Control}');
    expect(state()).toBe('expanded');
    await user.click(screen.getByRole('button', { name: /^Jump to/ }));
    await dialog('Jump to');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Jump to' })).toBeNull());
    await user.keyboard('{Control>}b{/Control}');
    expect([state(), localStorage.getItem('sk1ll-sidebar-open')]).toEqual(['collapsed', 'false']);
    window.innerWidth = 900;
    await user.keyboard('{Control>}b{/Control}');
    expect([state(), localStorage.getItem('sk1ll-sidebar-open')]).toEqual(['expanded', 'false']);
  } finally { window.innerWidth = width; }
});

it('finds a new place for the focus when the focused control is disabled, and returns it afterwards', async () => {
  launch('linked', { hash: '#/settings' });
  await heading('Settings');
  const control = document.body.appendChild(document.createElement('button'));
  control.focus();
  control.disabled = true;
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Settings', level: 1 })));
  control.disabled = false;
  await waitFor(() => expect(document.activeElement).toBe(control));
  control.remove();
});

it('refreshes what each Daemon notification touches and leaves the rest alone', async () => {
  const { daemon } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await screen.findByRole('table', { name: 'Skills and Rules' });
  const watched = ['skills', 'imports', 'peers'];
  await waitFor(() => expect(watched.every(cmd => daemon.sent(cmd).length)).toBe(true));
  const refreshed = async (event: Parameters<typeof notify>[0], expected: string[], payload?: unknown) => {
    const before = watched.map(cmd => daemon.sent(cmd).length);
    await notify(event, payload);
    await waitFor(() => expect(watched.filter((cmd, i) => daemon.sent(cmd).length > before[i])).toEqual(expected));
  };
  // A Draft change can add an Import, so the Library and Imports reload; the linked Machines don't.
  daemon.content.push({ name: 'triage', item: 'skill:triage', id: 'id-triage', type: 'personal', description: null, draft: 'added', in_baseline: false,
    path: `${daemon.status.repo}/personal/triage`, enabled_harnesses: [], clashes_with_repo: false, tags: [], variants: [] });
  await refreshed('draft', ['skills', 'imports']);
  expect(await screen.findByRole('row', { name: /^View Personal triage/ })).toBeTruthy();
  // Other Machines never reload what is open in the Library.
  await refreshed('peers', ['peers']);
  await refreshed('imports', ['imports']);
  await refreshed('assignment', ['skills', 'peers']);
  await refreshed('status', ['skills']);
  await refreshed('daemon-connection', ['skills', 'imports', 'peers'], { reachable: true, message: null, retry_in_ms: 0 });
});

it('reads status once on startup and once per Refresh, even if clicked again while waiting', async () => {
  const { daemon, user } = launch('alone');
  await heading('Library');
  const startup = daemon.sent('status').length;
  let respond!: () => void;
  daemon.override('status', () => new Promise(resolve => { respond = () => resolve(daemon.status); }));
  let list!: () => void;
  daemon.override('skills', () => new Promise(resolve => { list = () => resolve(daemon.content); }));
  const refresh = screen.getByRole('button', { name: 'Refresh' });
  await user.click(refresh);
  await user.click(refresh);
  expect(refresh.getAttribute('aria-busy')).toBe('true');
  expect(document.activeElement).toBe(refresh);
  await act(async () => respond());
  // Not before the screen shows what was read.
  await new Promise(resolve => setTimeout(resolve, 450));
  expect(refresh.getAttribute('aria-busy')).toBe('true');
  await act(async () => list());
  await waitFor(() => expect(refresh.getAttribute('aria-busy')).toBe('false'));
  expect([startup, daemon.sent('status').length - startup]).toEqual([1, 1]);
});

it('ignores a late poll after Refresh has reported a disconnect', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user, view } = launch('alone');
  await heading('Library');
  let respond!: () => void;
  daemon.override('status', () => new Promise(resolve => { respond = () => resolve(daemon.status); }));
  await act(() => vi.advanceTimersByTimeAsync(5000));
  daemon.override('status', () => Promise.reject({ unreachable: true, message: 'connection refused' }));
  await user.click(screen.getByRole('button', { name: 'Refresh' }));
  await act(async () => respond());
  expect(screen.getByText('Daemon is not running')).toBeTruthy();
  expect(screen.getByLabelText('Daemon disconnected')).toBeTruthy();
  // A frame still waiting on the fake clock would stop jsdom's animation frames for the tests after this one.
  view.unmount();
  await act(() => vi.advanceTimersByTimeAsync(50));
});

it.each(['Machines', 'Settings', 'Imports'])('shares one peers and imports read with the sidebar on %s', async name => {
  const { daemon } = launch('linked', { hash: '#/' + name.toLowerCase().replaceAll(' ', '-') });
  await heading(name);
  for (const command of ['peers', 'imports']) expect(daemon.sent(command)).toHaveLength(1);
});

it('finishes a slow status read and queues one more during a stream of events', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon } = launch('alone', { setup: d => {
    d.override('status', () => new Promise(resolve => setTimeout(() => resolve(d.status), 1000)));
  } });
  for (let i = 0; i < 6; i++) {
    await notify('status');
    await act(() => vi.advanceTimersByTimeAsync(250));
  }
  expect(daemon.sent('status')).toHaveLength(2);
  expect(screen.getByRole('heading', { name: 'Library', level: 1 })).toBeTruthy();
});

it('shows a failed Harness update and a blocked update on every screen, each with its way out', async () => {
  const { daemon, user } = launch('linked', { hash: '#/activity' });
  await heading('Activity');
  Object.assign(daemon.status, { last_error: 'claude: permission denied' });
  Object.assign(daemon.status.report, { blocked: true, clashes: ['rule:style'] });
  await notify('status');
  expect(await main().findByText('claude: permission denied')).toBeTruthy();
  await user.click(main().getByRole('button', { name: 'Update Harnesses…' }));
  await user.click((await dialog('Update Harnesses')).getByRole('button', { name: 'Close' }));
  expect(main().getByText('Update blocked: 1 item changed on both sides')).toBeTruthy();
  expect(nav().getByLabelText(/update blocked$/)).toBeTruthy();
  await user.click(main().getByRole('button', { name: 'Review in Draft' }));
  await heading('Draft');
  // Draft has the choices itself.
  expect(main().queryByRole('button', { name: 'Review in Draft' })).toBeNull();
});

it('holds a closing window for typed text, a commit message and running work', async () => {
  const inApp = globalThis as { isTauri?: boolean };
  inApp.isTauri = true;
  try {
    const { daemon, user, view } = launch('linked', { hash: '#/draft' });
    const state = async () => {
      const before = daemon.sent('close_state').length;
      await act(() => emit('window-close-requested'));
      await waitFor(() => expect(daemon.sent('close_state').length).toBeGreaterThan(before));
      return daemon.sent('close_state').at(-1)!.state;
    };
    await heading('Draft');
    expect(await state()).toBe('clean');
    await user.click(await screen.findByRole('button', { name: 'Commit (2)' }));
    const commit = await dialog('Commit changes');
    await user.type(commit.getByRole('textbox', { name: 'Message' }), 'Mine');
    expect(await state()).toBe('dirty');
    await user.click(commit.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Commit changes' })).toBeNull());
    expect(await state()).toBe('dirty');
    await user.click(screen.getByRole('button', { name: 'Commit (2)' }));
    daemon.override('commit', () => new Promise(() => {}));
    await user.click((await dialog('Commit changes')).getByRole('button', { name: 'Commit' }));
    expect(await state()).toBe('saving');
    view.unmount();
    await act(async () => {});
  } finally { delete inApp.isTauri; }
});
