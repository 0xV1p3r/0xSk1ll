// The Library: browsing this Machine's Skills and Rules, making them editable, creating, renaming and deleting them.
// Editing a file in place is its own flow (editing.test.tsx).
import { createRef } from 'react';
import { expect, it, vi } from 'vitest';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { installMock } from '../dev/mock';
import { ToastProvider } from '../toast';
import { Skills, newLibrarySession, type LibrarySession, type SkillsHandoff } from '../Skills';
import type { FileEditState } from '../SkillFile';
import type { ContentEntry, PeersView } from '../types';
import type { Resource } from '../hooks';
import { dialog, heading, isDisabled, launch, nav, notify, toastButton } from './harness';

const searchLabel = 'Search names, descriptions, tags and file contents';
// The items, without the rows that hold their matches.
const rows = () => within(screen.getByRole('table', { name: 'Skills and Rules' })).getAllByRole('row', { name: /^View / });

it('filters, searches and sorts the Library, and reads an item\'s files rendered or raw', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await screen.findByRole('table', { name: 'Skills and Rules' });
  expect(rows()).toHaveLength(7);
  for (const [type, name] of [['import', 'pdf'], ['unmanaged', 'notes'], ['rule', 'style']]) {
    await user.selectOptions(screen.getByLabelText('Type'), type);
    expect(rows().some(row => row.textContent?.includes(name))).toBe(true);
  }
  expect(rows()).toHaveLength(2);
  await user.selectOptions(screen.getByLabelText('Type'), 'all');
  await user.type(screen.getByLabelText(searchLabel), 'PDF');
  expect(rows()).toHaveLength(1);
  await user.type(screen.getByLabelText(searchLabel), 'x');
  expect(await screen.findByText('No matching Skills or Rules')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Add Import' })).toBeNull();
  // Descriptions count too, and the arrow key goes on to the rows.
  await user.clear(screen.getByLabelText(searchLabel));
  await user.type(screen.getByLabelText(searchLabel), 'server container{ArrowDown}');
  expect(rows()).toHaveLength(1);
  expect(document.activeElement).toBe(screen.getByRole('row', { name: 'View Personal deploy' }));
  await user.clear(screen.getByLabelText(searchLabel));
  const first = rows()[0].textContent;
  await user.click(screen.getByRole('button', { name: 'Name' }));
  expect(rows()[0].textContent).not.toBe(first);

  // Opening a row with the keyboard: an Import is read-only until forked.
  screen.getByRole('row', { name: 'View Import pdf' }).focus();
  await user.keyboard('{Enter}');
  const pdf = await dialog('pdf');
  expect(pdf.getByRole('button', { name: 'Fork to edit' })).toBeTruthy();
  expect(pdf.queryByRole('button', { name: 'Rename…' })).toBeNull();
  expect(await pdf.findByRole('heading', { name: 'Instructions' })).toBeTruthy();
  expect(within(pdf.getByRole('region', { name: 'Frontmatter' })).getByText('Work with this Skill.')).toBeTruthy();
  expect(pdf.getByRole('navigation', { name: 'Files' })).toBeTruthy();
  expect(document.querySelector('script')).toBeNull();
  await user.click(pdf.getByRole('button', { name: 'Raw' }));
  expect(pdf.getByText(/Use \*\*careful review\*\* before/).tagName).toBe('PRE');
  await user.click(pdf.getByRole('button', { name: 'Rendered' }));
  await user.click(pdf.getByRole('button', { name: 'example.md' }));
  await waitFor(() => expect(daemon.sent('skill_file').at(-1)).toEqual({ query: { item: 'skill:pdf', path: 'references/example.md' } }));
  await user.keyboard('{Escape}');

  // A Rule is one file, without a file list.
  await user.click(screen.getByRole('row', { name: 'View Rule style, Modified' }));
  const style = await dialog('style');
  await waitFor(() => expect(daemon.sent('skill_file').at(-1)).toEqual({ query: { item: 'rule:style', path: 'style.md' } }));
  expect(style.queryByRole('navigation', { name: 'Files' })).toBeNull();
  await user.keyboard('{Escape}');

  // A Harness chip opens the Assignment matrix at that cell.
  await user.click(screen.getByRole('button', { name: 'Assignment for code-review in codex' }));
  await heading('Assignment');
  const target = await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / codex, uses default' });
  await waitFor(() => expect(target.closest('td')?.hasAttribute('data-highlighted')).toBe(true));
});

it('forks an Import and adopts an Unmanaged skill\'s chosen variant before opening either in an editor', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await user.click(await screen.findByRole('row', { name: 'View Import pdf' }));
  let detail = await dialog('pdf');
  await user.click(detail.getByRole('button', { name: 'Fork to edit' }));
  expect(screen.getByText(/no longer gets updates from its source/)).toBeTruthy();
  expect(daemon.sent('fork')).toEqual([]);
  await user.click(screen.getByRole('button', { name: 'Fork and open' }));
  await waitFor(() => expect(daemon.sent('open_in_editor')).toEqual([{ editorId: 'code', item: 'skill:pdf' }]));
  const order = daemon.calls.map(call => call.cmd);
  expect(order.indexOf('fork')).toBeLessThan(order.indexOf('open_in_editor'));
  expect(await detail.findByRole('button', { name: 'Open in VS Code' })).toBeTruthy();
  // A Terminal editor from the split button becomes the preferred one.
  await user.click(detail.getByRole('button', { name: 'Choose editor' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Neovim' }));
  expect(await detail.findByRole('button', { name: 'Open in Neovim' })).toBeTruthy();
  expect(daemon.sent('open_in_editor').at(-1)).toEqual({ editorId: 'nvim', item: 'skill:pdf' });
  await user.keyboard('{Escape}');

  // An Unmanaged chip opens that Harness's variant, never the Assignment.
  await user.click(screen.getByRole('button', { name: 'View notes in codex' }));
  detail = await dialog('notes');
  expect((detail.getByLabelText('Harness location and version') as HTMLSelectElement).value).toBe('sha256:two:codex');
  await waitFor(() => expect(daemon.sent('skill_file').at(-1)).toEqual({ query: { item: 'unmanaged:notes', hash: 'sha256:two', harness: 'codex', path: 'SKILL.md' } }));
  expect(daemon.sent('skill_tree').at(-1)).toEqual({ query: { item: 'unmanaged:notes', hash: 'sha256:two', harness: 'codex' } });
  // Adopt goes ahead without a confirmation. A failure keeps the skill Unmanaged and the focus on the button.
  daemon.override('adopt_unmanaged', () => Promise.reject({ message: 'Disk is full' }));
  const adopt = detail.getByRole('button', { name: 'Adopt into Draft' });
  await user.click(adopt);
  expect(await detail.findByText(/Disk is full/)).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(adopt));
  daemon.restore('adopt_unmanaged');
  await user.click(detail.getByRole('button', { name: 'Choose editor' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Adopt and open in Neovim' }));
  await waitFor(() => expect(daemon.sent('open_in_editor').at(-1)).toEqual({ editorId: 'nvim', item: 'skill:notes' }));
  expect(daemon.sent('adopt_unmanaged').at(-1)).toEqual({ target: { name: 'notes', harness: 'codex', kind: 'skill' } });
  expect(await screen.findByText(/version from codex\. The others stay unmanaged\. The original in the Harness is replaced, and a copy is kept/)).toBeTruthy();
  const review = await detail.findByRole('button', { name: 'Review in Draft' });
  await waitFor(() => expect(document.activeElement).toBe(review));
});

it('adds the bundled sk1ll skill once and opens the personal copy', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await user.click(await screen.findByRole('button', { name: 'New' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Add sk1ll skill…' }));
  const form = await dialog('Add sk1ll skill');
  expect(daemon.sent('create_item')).toHaveLength(0);
  await user.click(form.getByRole('button', { name: 'Add to Draft' }));
  await dialog('sk1ll');
  expect(daemon.sent('create_item')).toEqual([{ request: { kind: 'skill', name: 'sk1ll', bundled: 'sk1ll' } }]);
  await user.keyboard('{Escape}');
  await screen.findByRole('row', { name: /^View Personal sk1ll, Added/ });
  await user.click(screen.getByRole('button', { name: 'New' }));
  await screen.findByRole('menuitem', { name: 'New Skill' });
  expect(screen.queryByRole('menuitem', { name: 'Add sk1ll skill…' })).toBeNull();
});

it('creates, renames and deletes personal items in the Draft, refusing names already taken', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await user.click(await screen.findByRole('button', { name: 'New' }));
  await user.click(await screen.findByRole('menuitem', { name: 'New Skill' }));
  let form = await dialog('New Skill');
  const name = form.getByLabelText('Name');
  expect(form.getByText('Available right away in Harnesses where new Skills are on. Linked Machines get it after you commit.')).toBeTruthy();
  expect(form.getByText(/^Use letters, numbers, dots/)).toBeTruthy();
  await user.click(name); await user.tab();
  expect(form.getByRole('alert').textContent).toBe('Enter a name');
  expect(form.getByText(/turn it on or off for each Harness under Assignment/)).toBeTruthy();
  // Skills and Rules have separate namespaces; Imports and Unmanaged skills take Skill names.
  for (const taken of ['bad name', 'deploy', 'pdf', 'notes']) {
    await user.clear(name); await user.type(name, taken);
    expect(isDisabled(form.getByRole('button', { name: 'Create' }))).toBe(true);
  }
  // Without a description its Harness can't tell when to load it, and its findings have an error.
  await user.clear(name); await user.type(name, 'style');
  expect(isDisabled(form.getByRole('button', { name: 'Create' }))).toBe(true);
  expect(form.getByText(/^Say what it does and when to use it/)).toBeTruthy();
  await user.type(form.getByLabelText('Description'), 'Use when writing{Enter}');
  await dialog('style');
  expect(daemon.sent('create_item')).toEqual([{ request: { kind: 'skill', name: 'style', description: 'Use when writing' } }]);
  await user.keyboard('{Escape}');

  await user.click(screen.getByRole('row', { name: 'View Personal deploy' }));
  let detail = await dialog('deploy');
  await user.click(detail.getByRole('button', { name: 'Rename…' }));
  form = await dialog('Rename deploy');
  const to = form.getByLabelText('Name');
  // Nothing is wrong before the name was changed.
  expect(form.queryByRole('alert')).toBeNull();
  expect(isDisabled(form.getByRole('button', { name: 'Rename' }))).toBe(true);
  for (const bad of ['', 'deploy', 'DEPLOY', 'CODE-REVIEW', 'bad name', 'a..b', '_bad']) {
    await user.clear(to); if (bad) await user.type(to, bad);
    expect(isDisabled(form.getByRole('button', { name: 'Rename' }))).toBe(true);
  }
  daemon.override('rename_item', () => Promise.reject({ message: 'Rename failed' }));
  await user.clear(to); await user.type(to, 'ship{Enter}');
  expect(await form.findByText('Rename failed')).toBeTruthy();
  daemon.restore('rename_item');
  await user.click(form.getByRole('button', { name: 'Rename' }));
  detail = await dialog('ship');
  expect(daemon.sent('rename_item').at(-1)).toEqual({ request: { kind: 'skill', name: 'deploy', to: 'ship' } });

  // As the Daemon lists it: the committed version stays in Draft, deleted, under the old name.
  daemon.content.push({ ...daemon.content.find(entry => entry.item === 'skill:ship')!, name: 'deploy', item: 'skill:deploy', draft: 'deleted', in_baseline: true });
  await notify('draft');
  await screen.findByText('Deleted');
  await user.click(detail.getByRole('button', { name: 'Delete…' }));
  const confirm = await dialog('Delete Skill ship?');
  expect(confirm.getByText(/is kept under Conflicts → Recovered content\. To get the last committed version back, discard the changes to deploy in Draft\./)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'ship' })).toBeNull());
  expect(daemon.sent('delete_item')).toEqual([{ request: { kind: 'skill', name: 'ship' } }]);
  expect(await screen.findByText('ship deleted')).toBeTruthy();
});

it('says what deleting an item loses, by its Draft state', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  for (const [row, title, text] of [
    [/^View Personal release-notes, Added/, 'Delete Skill release-notes?', "This removes it from this Machine's Harnesses now. It was never committed, so its files are kept under Conflicts → Recovered content."],
    [/^View Rule style, Modified/, 'Delete Rule style?', /Harnesses now\. What you changed since the last commit is kept under Conflicts → Recovered content\. To get the last committed version back, discard the deletion/],
    [/^View Rule security/, 'Delete Rule security?', /Harnesses now\. Linked Machines keep it until you commit\. Until you commit, you can get it back/],
  ] as const) {
    await user.click(await screen.findByRole('row', { name: row }));
    await user.click(await screen.findByRole('button', { name: 'Delete…' }));
    const confirm = await dialog(title);
    expect(confirm.getByText(text)).toBeTruthy();
    await user.click(confirm.getByRole('button', { name: title.includes('security') ? 'Delete' : 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: title })).toBeNull());
    if (!title.includes('security')) await user.keyboard('{Escape}');
  }
  expect(await screen.findByText('Commit to keep the deletion, or discard it in Draft to get the last committed version back.')).toBeTruthy();
  expect(toastButton('Review in Draft')).toBeTruthy();
});

it('keeps a new, renamed or forked item open while the list still shows the state before the write', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  await screen.findByRole('table', { name: 'Skills and Rules' });
  const stale = () => { const before = structuredClone(daemon.content); daemon.override('skills', () => before); };

  // The New dialog stays busy until the item is known, then opens it.
  stale();
  await user.click(screen.getByRole('button', { name: 'New' }));
  await user.click(await screen.findByRole('menuitem', { name: 'New Rule' }));
  const form = await dialog('New Rule');
  await user.type(form.getByLabelText('Name'), 'tests{Enter}');
  await waitFor(() => expect(daemon.sent('create_item')).toHaveLength(1));
  await notify('draft');
  await act(() => vi.advanceTimersByTimeAsync(500));
  expect(isDisabled(form.getByRole('button', { name: 'Create' }))).toBe(true);
  expect(form.queryByRole('alert')).toBeNull();
  daemon.restore('skills');
  await notify('draft');
  let detail = await dialog('tests');
  expect(screen.queryByRole('dialog', { name: 'New Rule' })).toBeNull();

  stale();
  await user.click(detail.getByRole('button', { name: 'Rename…' }));
  const to = (await dialog('Rename tests')).getByLabelText('Name');
  await user.clear(to); await user.type(to, 'testing{Enter}');
  await dialog('testing');
  await notify('draft');
  await act(() => vi.advanceTimersByTimeAsync(500));
  expect(screen.getByRole('dialog', { name: 'testing' })).toBeTruthy();
  daemon.restore('skills');
  await notify('draft');
  await screen.findByText('testing', { selector: 'td span' });
  await user.keyboard('{Escape}');

  // A fork keeps its name, so the old Import must not pass for it. It never shows up: the App stops waiting.
  stale();
  await user.click(screen.getByRole('row', { name: 'View Import pdf' }));
  detail = await dialog('pdf');
  await user.click(await detail.findByRole('button', { name: 'Fork to edit' }));
  daemon.override('open_in_editor', () => Promise.reject({ message: 'No terminal' }));
  await user.click(screen.getByRole('button', { name: 'Fork and open' }));
  expect(await screen.findByText("pdf forked into Draft, but VS Code didn't open")).toBeTruthy();
  await notify('draft');
  expect(detail.getByRole('button', { name: 'Rename…' })).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(10000));
  expect(await detail.findByRole('button', { name: 'Fork to edit' })).toBeTruthy();
});

it('does not open a row when its text is being selected', async () => {
  const { user } = launch('linked', { hash: '#/library' });
  const row = await screen.findByRole('row', { name: 'View Personal deploy' });
  const selection = vi.spyOn(window, 'getSelection').mockReturnValue({ isCollapsed: false, containsNode: (node: Node) => node === row } as unknown as Selection);
  await user.pointer([{ keys: '[MouseLeft>]', target: row, coords: { x: 10, y: 10 } }, { target: row, coords: { x: 90, y: 12 } }, { keys: '[/MouseLeft]', target: row, coords: { x: 90, y: 12 } }]);
  expect(screen.queryByRole('dialog')).toBeNull();
  // A plain click opens it, even on text that is still selected.
  await user.click(row);
  selection.mockRestore();
  await dialog('deploy');
});

it('opens web links in the browser and links to the item\'s own files in place', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  daemon.override('skill_file', args => {
    const { path } = args.query as { path: string };
    return { fingerprint: 'f', path, binary: false, too_large: false, size: 9, text: path === 'SKILL.md'
      ? '[Docs](https://example.com/a?b=1) [Example](./references/example.md#top) [Gone](references/gone.md) [Up](../../etc/passwd) [Mail](mailto:a@example.com) [Here](#part)' : '[Back](../SKILL.md)' };
  });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('link', { name: 'Docs' }));
  expect(daemon.sent('open_url')).toEqual([{ url: 'https://example.com/a?b=1' }]);
  daemon.override('open_url', () => Promise.reject({ message: 'No browser' }));
  await user.click(detail.getByRole('link', { name: 'Docs' }));
  expect(await screen.findByText('Could not open the link')).toBeTruthy();
  expect(detail.getAllByRole('link').map(link => link.textContent)).toEqual(['Docs', 'Example']);
  await user.click(detail.getByRole('link', { name: 'Example' }));
  await user.click(await detail.findByRole('link', { name: 'Back' }));
  expect(await detail.findByRole('link', { name: 'Docs' })).toBeTruthy();
});

// Skills on its own, with the props the App hands it.
function libraryProps(entries: ContentEntry[]) {
  const daemon = installMock('linked', { latency: 0 });
  const peers = { data: undefined, error: '', loading: false } as unknown as Resource<PeersView>;
  const session = createRef() as { current: LibrarySession };
  session.current = { ...newLibrarySession };
  const fileEditState = createRef() as { current: FileEditState };
  fileEditState.current = 'clean';
  const props = { entries: entries.length ? entries : [], session, fileEditState, peers, status: daemon.status, revision: 0, changed: () => {}, reviewDraft: vi.fn(), assignment: () => {}, addImport: vi.fn() };
  return { daemon, props, show: (more: Partial<Parameters<typeof Skills>[0]> = {}) => <ToastProvider><Skills {...props} {...more} /></ToastProvider> };
}
const content = () => installMock('linked', { latency: 0 }).content;

it('keeps search, Type, sort and scroll for the next visit, unless a handoff asks for others', async () => {
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo').mockImplementation(() => {});
  const { props, show } = libraryProps(content());
  const first = render(show());
  await user.type(screen.getByLabelText(searchLabel), 'review');
  await user.selectOptions(screen.getByLabelText('Type'), 'personal');
  await user.click(screen.getByRole('button', { name: 'Type' }));
  first.unmount();
  props.session.current.scroll = 240;
  const second = render(show());
  expect((screen.getByLabelText(searchLabel) as HTMLInputElement).value).toBe('review');
  expect((screen.getByLabelText('Type') as HTMLSelectElement).value).toBe('personal');
  expect(screen.getByRole('columnheader', { name: 'Type' }).getAttribute('aria-sort')).toBe('ascending');
  await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 240));
  second.unmount();
  render(show({ handoff: { filter: 'unmanaged' } }));
  expect((screen.getByLabelText(searchLabel) as HTMLInputElement).value).toBe('');
  expect((screen.getByLabelText('Type') as HTMLSelectElement).value).toBe('unmanaged');
});

it('opens the item a handoff names, or the New dialog, in place of the one being edited', async () => {
  const user = userEvent.setup();
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  const { props, show } = libraryProps(content());
  const { rerender } = render(show({ handoff: { open: 'skill:deploy' } }));
  const edit = async (name: string) => {
    const detail = await dialog(name);
    await user.click(await detail.findByRole('button', { name: 'Edit' }));
    await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), ' mine');
    expect(props.fileEditState.current).toBe('dirty');
    return detail;
  };
  const kept = await edit('deploy');
  rerender(show({ handoff: { open: 'skill:code-review' } }));
  expect(confirm).toHaveBeenCalledTimes(1);
  expect((kept.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement).value).toMatch(/ mine$/);
  confirm.mockReturnValue(true);
  await user.click(kept.getByRole('button', { name: 'Cancel' }));
  // Accepted, the edits are gone, also when the same item opens again.
  for (const [from, open, to] of [['deploy', 'skill:deploy', 'deploy'], ['deploy', 'skill:code-review', 'code-review']] as const) {
    await edit(from);
    const handoff: SkillsHandoff = { open };
    rerender(show({ handoff }));
    const detail = await dialog(to);
    await waitFor(() => expect(detail.queryByRole('textbox')).toBeNull());
    expect(props.fileEditState.current).toBe('clean');
  }
  await edit('code-review');
  rerender(show({ handoff: { create: 'rule' } }));
  await dialog('New Rule');
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'code-review' })).toBeNull());
  expect(props.fileEditState.current).toBe('clean');
});

it('says beside Save why nothing can be saved while the Daemon is away', async () => {
  const user = userEvent.setup();
  const { daemon, show } = libraryProps(content());
  const handoff = { open: 'skill:deploy' };
  const { rerender } = render(show({ handoff }));
  const detail = await dialog('deploy');
  await user.click(await detail.findByRole('button', { name: 'Edit' }));
  await user.type(detail.getByRole('textbox', { name: 'SKILL.md' }), ' mine');
  rerender(show({ handoff, disconnected: 'Reconnect before saving.' }));
  expect(detail.getByText('Reconnect before saving.')).toBeTruthy();
  expect(isDisabled(detail.getByRole('button', { name: 'Save' }))).toBe(true);
  await user.keyboard('{Control>}s{/Control}');
  expect(daemon.sent('write_skill_file')).toEqual([]);
  rerender(show({ handoff }));
  await user.click(detail.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(daemon.sent('write_skill_file')).toHaveLength(1));
});

it('leaves adding the first item to the getting-started checklist while that shows', async () => {
  const user = userEvent.setup();
  const { props, show } = libraryProps([]);
  const { rerender } = render(show());
  expect(screen.getByRole('button', { name: 'New Skill' })).toBeTruthy();
  rerender(show({ checklist: true }));
  expect(screen.queryByRole('button', { name: 'New Skill' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'New' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Add Import…' }));
  expect(props.addImport).toHaveBeenCalled();
});

it('discovers unmanaged skills on entry and while Library is open, without daemon events', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user } = launch('linked', { hash: '#/machines' });
  await heading('Machines');
  const skill = daemon.content.find(entry => entry.type === 'unmanaged')!;
  daemon.content.push({ ...skill, name: 'added-before-entry' });
  await user.click(nav().getByRole('button', { name: 'Library' }));
  expect(await screen.findByRole('row', { name: 'View Unmanaged added-before-entry, Differs' })).toBeTruthy();

  daemon.content.push({ ...skill, name: 'added-while-open' });
  await act(() => vi.advanceTimersByTimeAsync(15100));
  expect(await screen.findByRole('row', { name: 'View Unmanaged added-while-open, Differs' })).toBeTruthy();
});

it('opens on Library and matches placements by ID across renames, offline reports and reused names', async () => {
  const { user, daemon } = launch('linked', { setup: d => {
    const [laptop, build, runner] = d.peers.peers;
    d.status.report.items.find(i => i.id === 'id-deploy')!.placed_in = ['claude'];
    laptop.report!.items = [{ id: 'id-deploy', item: 'skill:ship', placed_in: ['claude_2'] }];
    laptop.report!.drafts = ['skill:ship'];
    runner.report!.items = [{ id: 'id-deploy', item: 'skill:deploy' }];
    build.report!.items = [{ id: 'another-id', item: 'skill:deploy', placed_in: ['wrong-tool'] }];
  } });
  await heading('Library');
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  expect(detail.getByText(/^Placed on \d of \d Machines · 1 unknown$/)).toBeTruthy();
  await user.click(detail.getByText('Where it’s used'));
  const row = (name: string) => detail.getByRole('listitem', { name }).textContent;
  expect(row('laptop')).toMatch(/as ship.*Draft.*claude_2/);
  expect(row('ci-runner')).toMatch(/Offline.*Unknown/);
  expect(detail.queryByRole('listitem', { name: 'workstation' })).toBeNull();
  expect(row('build-box')).toContain('Not in repo');
  expect(detail.queryByText('wrong-tool')).toBeNull();
  expect(daemon.sent('assignment')).toHaveLength(0);
  await user.click(detail.getByRole('button', { name: 'Open Assignment' }));
  await heading('Assignment');
});

it('says when a Machine has no report or an incomplete one instead of guessing placements', async () => {
  const { user } = launch('linked', { setup: d => {
    const [laptop, , runner] = d.peers.peers;
    laptop.report = { ...laptop.report!, inventory_complete: false, inventory_error: 'scan failed', items: [{ id: 'id-deploy', item: 'skill:deploy', placed_in: ['claude'] }] };
    runner.report = undefined;
  } });
  await user.click(await screen.findByRole('row', { name: 'View Personal deploy' }));
  const detail = await dialog('deploy');
  await user.click(detail.getByText('Where it’s used'));
  const row = (name: string) => detail.getByRole('listitem', { name }).textContent;
  expect(detail.getByText(/2 unknown$/)).toBeTruthy();
  expect(row('laptop')).toContain('Report incomplete');
  expect(row('laptop')).not.toContain('claude');
  expect(row('ci-runner')).toMatch(/Offline.*No report yet/);
});
