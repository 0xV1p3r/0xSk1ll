// Editing a Library file in place: unsaved edits are guarded, and a save never silently overwrites a disk edit.
import { expect, it, vi } from 'vitest';
import { act, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { dialog, heading, isDisabled, launch, main, notify } from './harness';

it('edits a file in place: guards unsaved edits, saves against what it read, and never silently overwrites a disk edit', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  // Only the five-second status poll notices that the Daemon went away.
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await user.click(await screen.findByRole('row', { name: /^View Personal code-review/ }));
  const detail = await dialog('code-review');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  const text = detail.getByRole('textbox', { name: 'SKILL.md' });
  await user.clear(text); await user.type(text, '# First edit');
  await user.click(detail.getByRole('button', { name: 'example.md' }));
  expect(confirm).toHaveBeenCalled();
  expect(detail.getByRole('textbox', { name: 'SKILL.md' })).toBe(text);

  // The Daemon goes away and comes back: the unsaved edit stays.
  daemon.running = false;
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(await main().findByText(/Daemon disconnected. Your unsaved changes are still here/)).toBeTruthy();
  expect((detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement).value).toBe('# First edit');
  daemon.running = true;
  await notify('daemon-connection', { reachable: true, message: null, retry_in_ms: 0 });
  await waitFor(() => expect(main().queryByText(/Daemon disconnected/)).toBeNull());

  await user.click(text);
  await user.keyboard('{Control>}s{/Control}');
  const review = await detail.findByRole('button', { name: 'Review in Draft' });
  expect(daemon.sent('write_skill_file')).toEqual([{ request: { item: 'skill:code-review', path: 'SKILL.md', content: '# First edit', expected: 'mock-file' } }]);
  // Saved in place: the cursor stays, and the next save goes through from anywhere in the dialog.
  expect(document.activeElement).toBe(text);
  expect(await screen.findByText(/^Saved\. It is live in claude\. codex keeps its own version until you resolve the Conflict\. Commit it in Draft\.$/)).toBeTruthy();
  await user.type(text, ' again');
  review.focus();
  await user.keyboard('{Control>}s{/Control}');
  await waitFor(() => expect(daemon.sent('write_skill_file').at(-1)).toEqual({ request: { item: 'skill:code-review', path: 'SKILL.md', content: '# First edit again', expected: 'file-1' } }));
  await user.click(await detail.findByRole('button', { name: 'Close editor' }));
  expect(document.activeElement).toBe(detail.getByRole('heading', { name: 'SKILL.md' }));

  // Someone else saves the file while this edit is open, twice.
  const write = (content: string, expected: string) => invoke('write_skill_file', { request: { item: 'skill:code-review', path: 'SKILL.md', content, expected } });
  await user.click(detail.getByRole('button', { name: 'Edit' }));
  await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), '\nMine');
  await write('# Disk edit', 'file-2');
  await user.click(detail.getByRole('button', { name: 'Save' }));
  expect(await detail.findByText('File changed on disk')).toBeTruthy();
  expect(await detail.findByText(/# Disk edit/)).toBeTruthy();
  await write('# Later edit', 'file-3');
  await user.click(detail.getByRole('button', { name: 'Save my version anyway' }));
  expect(await detail.findByText(/# Later edit/)).toBeTruthy();
  // The App's own saves (the other writes are the outside edits above).
  const saves = daemon.sent('write_skill_file').map(args => args.request as { content: string; expected: string }).filter(request => request.content.endsWith('Mine'));
  expect(saves.map(request => request.expected)).toEqual(['file-2', 'file-3']);
  // Reloading gives up the edit, so it asks first.
  await user.click(detail.getByRole('button', { name: 'Discard my edits and reload' }));
  expect((detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement).value).toMatch(/Mine$/);
  confirm.mockReturnValue(true);
  await user.click(detail.getByRole('button', { name: 'Discard my edits and reload' }));
  expect((detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement).value).toBe('# Later edit');
  expect(detail.queryByText('File changed on disk')).toBeNull();
  await user.click(detail.getByRole('button', { name: 'Close editor' }));
  await user.click(review);
  await heading('Draft');
});

it('keeps an unsaved edit open when its item is renamed or deleted elsewhere', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  const text = detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement;
  await user.type(text, ' mine');
  daemon.content.splice(daemon.content.findIndex(entry => entry.name === 'deploy'), 1);
  await notify('draft');
  expect(await detail.findByText('This item was renamed or deleted')).toBeTruthy();
  expect(text.value).toMatch(/ mine$/);
  expect(isDisabled(text)).toBe(false);
  expect(isDisabled(detail.getByRole('button', { name: 'Save' }))).toBe(true);
  expect(detail.queryByRole('button', { name: 'Rename…' })).toBeNull();
  await user.keyboard('{Control>}s{/Control}');
  expect(daemon.sent('write_skill_file')).toEqual([]);
  await user.click(detail.getByRole('button', { name: 'Close' }));
  expect(confirm).toHaveBeenCalledWith('Discard unsaved changes?');
  expect(screen.getByRole('dialog', { name: 'deploy' })).toBeTruthy();
  confirm.mockReturnValue(true);
  await user.click(detail.getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'deploy' })).toBeNull());
});

it('asks about unsaved edits when a rename is submitted, not when it opens, and keeps the caret while saving', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  const text = detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement;
  await user.type(text, ' mine');
  await user.click(detail.getByRole('button', { name: 'Rename…' }));
  const rename = await dialog('Rename deploy');
  expect(confirm).not.toHaveBeenCalled();
  const to = rename.getByLabelText('Name');
  await user.clear(to); await user.type(to, 'ship{Enter}');
  expect(confirm).toHaveBeenCalledTimes(1);
  expect(daemon.sent('rename_item')).toEqual([]);
  await user.click(rename.getByRole('button', { name: 'Cancel' }));

  let refuse: (error: unknown) => void = () => {};
  daemon.override('write_skill_file', () => new Promise((_, reject) => { refuse = reject; }));
  await user.click(text);
  await user.keyboard('{Control>}s{/Control}');
  // What is typed while it saves is kept, and still to be saved.
  await user.type(text, '!');
  expect(document.activeElement).toBe(text);
  expect(detail.queryByRole('button', { name: 'Close' })).toBeNull();
  refuse({ message: 'Disk full' });
  expect(await detail.findByText('Disk full')).toBeTruthy();
  expect(text.value).toMatch(/ mine!$/);
  expect(document.activeElement).toBe(text);
});

it('leaves a way on when the file changed on disk and can\'t be read again', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), ' mine');
  await invoke('write_skill_file', { request: { item: 'skill:deploy', path: 'SKILL.md', content: '# Disk edit', expected: 'mock-file' } });
  daemon.override('skill_file', () => Promise.reject({ message: 'Permission denied' }));
  await user.click(detail.getByRole('button', { name: 'Save' }));
  expect(await detail.findByText('Could not read the file again')).toBeTruthy();
  expect(detail.getByText(/Your text is still here, and nothing was saved/)).toBeTruthy();
  daemon.restore('skill_file');
  await user.click(detail.getByRole('button', { name: 'Read the file again' }));
  await user.click(await detail.findByRole('button', { name: 'Save my version anyway' }));
  await waitFor(() => expect((daemon.sent('write_skill_file').at(-1)!.request as { content: string }).content).toMatch(/ mine$/));
});

it('says where a save reached: nowhere while the item is off, and not yet when the Harnesses could not be updated', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library', setup: daemon => { daemon.content.find(entry => entry.name === 'deploy')!.enabled_harnesses = []; } });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), ' a');
  await user.keyboard('{Control>}s{/Control}');
  expect(await screen.findByText('Saved. It is off in every Harness on this Machine. Commit it in Draft.')).toBeTruthy();
  daemon.status.last_error = 'claude: permission denied';
  await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), ' b');
  await user.keyboard('{Control>}s{/Control}');
  expect(await screen.findByText(/^Saved\. Your Harnesses may not have it yet: claude: permission denied/)).toBeTruthy();
});

it('names hidden characters in the editor, and marks them in the raw text', async () => {
  const { user } = launch('linked', { hash: '#/library', setup: daemon => {
    daemon.override('skill_file', args => ({ path: (args.query as { path: string }).path, text: '# Deploy\n\nRun \u202eti\u202c now.\n', fingerprint: 'f', binary: false, too_large: false, size: 30 }));
  } });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  expect(await detail.findByText(/2 hidden characters can make this read differently/)).toBeTruthy();
  await user.click(detail.getByRole('button', { name: 'Raw' }));
  expect(detail.getByText('U+202E').tagName).toBe('MARK');
  await user.click(detail.getByRole('button', { name: 'Edit' }));
  expect(detail.getByText(/U\+202E on line 3; U\+202C on line 3/)).toBeTruthy();
});

it('gives the editor its focus back when leaving is declined', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await user.click(await screen.findByRole('row', { name: /^View Personal deploy/ }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  const text = detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement;
  await user.type(text, ' mine');
  await user.keyboard('{Control>}k{/Control}');
  await user.type(await screen.findByRole('combobox', { name: 'Search commands' }), 'style{Enter}');
  expect(confirm).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(document.activeElement).toBe(text));
  await user.click(document.querySelector('[data-slot=dialog-overlay]')!);
  expect(confirm).toHaveBeenCalledTimes(2);
  await waitFor(() => expect(document.activeElement).toBe(text));
  await user.keyboard('{Control>}s{/Control}');
  await waitFor(() => expect(daemon.sent('write_skill_file')).toHaveLength(1));
});
