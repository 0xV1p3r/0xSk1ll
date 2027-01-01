// Grouping items into collections, and turning those on and off in Harnesses here and on linked Machines.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { api } from '../api';
import { dialog, heading, isDisabled, launch, main, nav, notify, toastButton } from './harness';

async function open(name: string, ...args: Parameters<typeof launch>) {
  const app = launch(args[0] ?? 'collections', { hash: '#/collections', ...args[1] });
  await heading('Collections');
  await app.user.click(await screen.findByRole('row', { name: new RegExp(`^View collection ${name},`) }));
  return { ...app, detail: await dialog(name) };
}
const setting = (detail: Awaited<ReturnType<typeof dialog>>, where: string) => within(detail.getByRole('listitem', { name: where }));

it('creates a collection from Skills, Imports and Rules, and turns it on in one Harness', async () => {
  const { daemon, user } = launch('linked', { hash: '#/collections' });
  await heading('Collections');
  expect(await screen.findByText('No collections yet')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'New collection' }));
  const form = await dialog('New collection');
  await user.type(form.getByLabelText('Name'), ' Security work ');
  await user.type(form.getByRole('searchbox', { name: 'Search Skills, Imports and Rules' }), 'secur');
  // code-review is tagged security; an Unmanaged skill is never offered.
  await user.click(form.getByRole('button', { name: 'Select all 2' }));
  await user.clear(form.getByRole('searchbox'));
  await user.click(form.getByRole('checkbox', { name: 'pdf, Import' }));
  expect(form.queryByRole('checkbox', { name: /^notes/ })).toBeNull();
  await user.click(form.getByRole('button', { name: 'Create' }));
  expect(daemon.sent('create_collection')).toEqual([{ request: { name: 'Security work', description: null, items: ['skill:code-review', 'rule:security', 'skill:pdf'] } }]);

  // It opens, set nowhere, and says what each choice would do.
  const detail = await dialog('Security work');
  expect(detail.getByText('Members (3)')).toBeTruthy();
  const claude = setting(detail, 'workstation / claude');
  expect(claude.getByText('Turning it on turns on security. Turning it off turns off code-review and pdf.')).toBeTruthy();
  await user.click(claude.getByRole('button', { name: 'On' }));
  expect(await screen.findByText('Turned on Security work in workstation / claude')).toBeTruthy();
  expect(daemon.sent('set_assignment')).toEqual([{ changes: { changes: [{ harness: 'claude', kind: 'collection', item_id: 'new-1', name: 'Security work', enabled: true }], expected: { revision: 42 } } }]);
  expect(claude.getByText('3 of 3 members on')).toBeTruthy();
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undid the change to Security work in workstation / claude')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude).not.toHaveProperty('collections');

  // The file is a Draft change.
  await user.click(detail.getByRole('button', { name: 'Review in Draft' }));
  await heading('Draft');
  expect(daemon.status.report.drafts).toContain('other:collections.toml');
  expect((await main().findAllByText('collections.toml')).length).toBeGreaterThan(0);
});

it('offers to clear the toggles of members in the same write, and one Undo brings all of it back', async () => {
  const { daemon, user, detail } = await open('Release work');
  const before = structuredClone(daemon.assignments.here.harnesses.claude);
  const claude = setting(detail, 'workstation / claude');
  expect(claude.getByText(/^deploy \(off\) is set here on its own, so it doesn't follow the collection\./)).toBeTruthy();
  await user.click(claude.getByRole('button', { name: 'Off' }));
  const question = within(claude.getByRole('group', { name: 'Turn off in workstation / claude' }));
  expect(question.getByText('Either way, turning the collection off turns off pdf and release-notes.')).toBeTruthy();
  expect(daemon.sent('set_assignment')).toHaveLength(0);
  // Escape leaves the question, not the dialog.
  await user.keyboard('{Escape}');
  expect(claude.queryByRole('group', { name: 'Turn off in workstation / claude' })).toBeNull();
  await user.click(claude.getByRole('button', { name: 'Off' }));
  await user.click(claude.getByRole('button', { name: 'Turn off and clear 1 own setting' }));
  expect(await screen.findByText('Turned off Release work in workstation / claude')).toBeTruthy();
  expect(daemon.sent('set_assignment')).toEqual([{ changes: { expected: { revision: 42 }, changes: [
    { harness: 'claude', kind: 'collection', item_id: 'id-col-release', name: 'Release work', enabled: false },
    { harness: 'claude', kind: 'skill', item_id: 'id-deploy', name: 'deploy', enabled: null }] } }]);
  await user.click(toastButton('Undo'));
  await screen.findByText('Undid the change to Release work in workstation / claude');
  expect(daemon.assignments.here.harnesses.claude).toEqual(before);

  // Without a change of the collection: the members are only told to follow it.
  await user.click(await claude.findByRole('button', { name: 'Clear 1 own setting in workstation / claude' }));
  expect(await screen.findByText('Cleared 1 own setting in workstation / claude')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude.skills).not.toHaveProperty('id-deploy');
  expect(claude.getByText('3 of 3 members on')).toBeTruthy();
});

it('sets a collection on a linked Machine that allows it, and says why another one can\'t', async () => {
  const { daemon, user, detail } = await open('Release work');
  await user.click(setting(detail, 'laptop / claude').getByRole('button', { name: 'Not set' }));
  expect(await screen.findByText('Release work is not set in laptop / claude any more')).toBeTruthy();
  expect(daemon.sent('set_peer_assignment')).toEqual([{ id: 'peer-laptop', changes: { expected: { revision: 17 },
    changes: [{ harness: 'claude', kind: 'collection', item_id: 'id-col-release', name: 'Release work', enabled: null }] } }]);
  expect(detail.getByText("build-box can't take collection changes: it runs a sk1ll that doesn't know collections, or it can't read them.")).toBeTruthy();
  expect(detail.getByText(/^ci-runner isn't connected\./)).toBeTruthy();
  for (const where of ['build-box / claude', 'ci-runner / codex']) expect(detail.queryByRole('listitem', { name: where })).toBeNull();
});

it('shows and removes a member no item has, adds members, renames, and deletes after saying what happens to them', async () => {
  const { daemon, user, detail } = await open('Release work');
  const members = within(detail.getByRole('list', { name: 'Members' }));
  expect(members.getAllByRole('listitem').at(-1)!.textContent).toMatch(/^id-gone.*Not in the Library/);
  await user.click(members.getByRole('button', { name: 'Remove id-gone' }));
  await waitFor(() => expect(detail.getByText('Members (3)')).toBeTruthy());
  await user.click(members.getByRole('button', { name: 'Remove pdf' }));
  await waitFor(() => expect(detail.getByText('Members (2)')).toBeTruthy());
  await user.click(detail.getByRole('button', { name: 'Add members' }));
  expect(detail.getByText(/The collection is set in claude, so what you add follows it there at once\./)).toBeTruthy();
  await user.click(detail.getByRole('checkbox', { name: 'security, Rule' }));
  await user.click(detail.getByRole('button', { name: 'Add 1 member' }));
  await waitFor(() => expect(members.getByText('security')).toBeTruthy());
  await user.click(detail.getByRole('button', { name: 'Edit…' }));
  const name = detail.getByLabelText('Name');
  await user.clear(name); await user.type(name, 'review');
  expect(detail.getByText('Another collection has this name.')).toBeTruthy();
  await user.clear(name); await user.type(name, 'Releases');
  await user.click(detail.getByRole('button', { name: 'Save' }));
  const renamed = await dialog('Releases');
  expect(daemon.sent('edit_collection').map(args => args.request)).toEqual([{ id: 'id-col-release', remove_ids: ['id-gone'] }, { id: 'id-col-release', remove: ['skill:pdf'] },
    { id: 'id-col-release', add: ['rule:security'] }, { id: 'id-col-release', name: 'Releases', description: 'What a release needs, from the notes to the rollout.' }]);

  await user.click(renamed.getByRole('button', { name: 'Delete…' }));
  const confirm = await dialog('Delete the collection Releases?');
  expect(confirm.getByText(/^Its 3 members stay in the Library, and keep their own settings\. They stop following the collection\. In claude, that turns off release-notes and security\./)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Delete collection' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(daemon.sent('delete_collection')).toEqual([{ id: 'id-col-release' }]);
  await waitFor(() => expect(screen.queryByRole('row', { name: /^View collection Releases/ })).toBeNull());
});

it('finds a collection by a member, and opens it with the keyboard', async () => {
  const { user } = launch('collections', { hash: '#/collections' });
  await user.type(await screen.findByRole('searchbox', { name: 'Search collections' }), 'pdf');
  expect(screen.getAllByRole('row', { name: /^View collection/ })).toHaveLength(1);
  await user.keyboard('{ArrowDown}{Enter}');
  expect(await dialog('Release work')).toBeTruthy();
});

it('says that the file can\'t be read, here and in the matrix', async () => {
  const { user } = launch('collections-unreadable', { hash: '#/collections' });
  expect(await screen.findByText(/expected `\]` at line 9/)).toBeTruthy();
  expect(screen.getByText(/Until then this Machine's Harnesses aren't updated/)).toBeTruthy();
  expect(screen.queryByText('No collections yet')).toBeNull();
  await user.click(nav().getByRole('button', { name: 'Assignment' }));
  expect(await screen.findByText(/Items that follow one are shown as if it weren't set/)).toBeTruthy();
});

it('names collections in the Assignment history, and undoes their settings', async () => {
  const { daemon, user } = launch('collections', { hash: '#/assignment' });
  await user.click(await screen.findByRole('button', { name: 'History' }));
  const history = await dialog('Assignment history');
  expect(await history.findByText('Release work, deploy in claude')).toBeTruthy();
  await user.click(history.getByRole('button', { name: 'Details of revision 42' }));
  const table = within(await history.findByRole('table', { name: 'Changes in claude' }));
  expect(table.getByRole('row', { name: /^Release work Collection Not set to On Members follow it$/ })).toBeTruthy();
  expect(table.getByRole('row', { name: /^deploy Skill Not set \(on\) to Off Turns off$/ })).toBeTruthy();
  // Changed again since: the undo leaves it unless it is selected.
  daemon.assignments.here.harnesses.claude.collections!['id-col-release'] = false;
  daemon.assignments.here.revision++;
  await user.click(history.getByRole('button', { name: 'Undo revision 42' }));
  const undo = await dialog('Undo revision 42?');
  await user.click(await undo.findByRole('checkbox', { name: 'the collection Release work in claude: off now, not set before' }));
  expect(await undo.findByRole('row', { name: /^Release work Collection Off to Not set Members don't follow it any more$/ })).toBeTruthy();
  await waitFor(() => expect(isDisabled(undo.getByRole('button', { name: 'Undo change' }))).toBe(false));
  await user.click(undo.getByRole('button', { name: 'Undo change' }));
  await waitFor(() => expect(daemon.assignments.here.harnesses.claude.collections).toEqual({ 'id-col-writing': false }));
});

it('says in an item\'s usage which collection decides, or is overruled', async () => {
  const { user } = launch('collections', { hash: '#/library' });
  const usage = async (row: RegExp) => {
    await user.click(await screen.findByRole('row', { name: row }));
    const detail = await dialog();
    await user.click(detail.getByText('Where it’s used'));
    const text = (await detail.findByRole('listitem', { name: 'claude' })).textContent;
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    return text;
  };
  expect(await usage(/^View Personal release-notes/)).toMatch(/On · follows the collection Release work \(Writing is off, but one that is on is enough\)/);
  expect(await usage(/^View Personal deploy/)).toMatch(/Off · set for this item, which overrules the collection Release work/);
});

it('takes back a whole bulk tag edit that one item refuses', async () => {
  launch('linked');
  const { api } = await import('../api');
  await expect(api.editTagsOfMany({ items: ['skill:deploy', 'skill:gone'], add: ['release'] })).rejects.toMatchObject({ status: 400 });
  expect((await api.skills()).find(entry => entry.item === 'skill:deploy')!.tags).not.toContain('release');
  expect(await api.editTagsOfMany({ items: ['skill:deploy', 'rule:style'], add: ['release'], remove: ['ops'] })).toEqual([
    { item: 'skill:deploy', tags: ['docker', 'release'] }, { item: 'rule:style', tags: ['quality', 'release'] }]);
});

it('keeps a form that was typed in open after a click beside it', async () => {
  const { user } = launch('linked', { hash: '#/collections' });
  const button = await screen.findByRole('button', { name: 'New collection' });
  const beside = () => user.click(document.querySelector('[data-slot=dialog-overlay]')!);
  await user.click(button);
  const form = await dialog('New collection'), name = form.getByLabelText('Name') as HTMLInputElement;
  await waitFor(() => expect(document.activeElement).toBe(name));
  await user.keyboard('Writing');
  await beside();
  expect(name.value).toBe('Writing');
  await waitFor(() => expect(document.activeElement).toBe(name));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(button));
  await user.click(button);
  await dialog('New collection');
  await beside();
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

it('keeps what was typed while another form shows, and after the collection was deleted elsewhere', async () => {
  const { user, detail } = await open('Release work');
  await user.click(detail.getByRole('button', { name: 'Edit…' }));
  await user.type(detail.getByLabelText('Description (optional)'), ' and more');
  const typed = (detail.getByLabelText('Description (optional)') as HTMLInputElement).value;
  await user.click(detail.getByRole('button', { name: 'Add members' }));
  expect(detail.queryByLabelText('Description (optional)')).toBeNull();
  await user.click(detail.getByRole('button', { name: 'Edit…' }));
  expect((detail.getByLabelText('Description (optional)') as HTMLInputElement).value).toBe(typed);

  await api.deleteCollection('id-col-release');
  await notify('draft');
  expect(await detail.findByText('This collection was deleted')).toBeTruthy();
  expect((detail.getByLabelText('Description (optional)') as HTMLInputElement).value).toBe(typed);
  expect(detail.queryByRole('button', { name: 'Save' })).toBeNull();
  await user.click(detail.getAllByRole('button', { name: 'Close' })[0]);
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Release work' })).toBeNull());
});
