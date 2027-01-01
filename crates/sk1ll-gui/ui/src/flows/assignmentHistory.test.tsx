// Looking back through this Machine's Assignment, and going back.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { checked, dialog, heading, isDisabled, launch, notify } from './harness';

const cell = (item: string, column: string) => screen.findByRole('checkbox', { name: new RegExp(`^${item} in ${column},`), hidden: true });
async function open(...args: Parameters<typeof launch>) {
  const app = launch(args[0], { hash: '#/assignment', ...args[1] });
  await heading('Assignment');
  await app.user.click(await screen.findByRole('button', { name: 'History' }));
  return { ...app, history: await dialog('Assignment history') };
}

it('lists who changed what, shows a change on demand and filters by origin', async () => {
  const { user, history, daemon } = await open();
  const rows = within(await history.findByRole('list', { name: 'Changes' })).getAllByRole('listitem');
  expect(rows.map(row => within(row).getAllByText(/./, { selector: 'p' }).map(p => p.textContent!.replace(/ \(.*?\)/, '')))).toEqual([
    ['deploy in claude', expect.stringMatching(/^Changed on this Machine · .* · Revision 42$/)],
    ['code-review, security in codex', expect.stringMatching(/^Changed by laptop · .* · Revision 41 · 2 settings$/)],
    ['id-old-skill in claude', expect.stringMatching(/^Edited by hand · .* · Revision 40 · 2 settings$/)],
    ['The Assignment as it was then', expect.stringMatching(/^The history starts here · /)],
  ]);
  expect(history.getByText(/undo changes to its Assignment there/)).toBeTruthy();
  // The first one has nothing before it, the last one is what there is now.
  expect(history.queryByRole('button', { name: 'Undo revision 39' })).toBeNull();
  expect(history.queryByRole('button', { name: 'Restore revision 42' })).toBeNull();

  await user.click(history.getByRole('button', { name: 'Details of revision 40' }));
  const table = within(await history.findByRole('table', { name: 'Changes in claude' }));
  expect(table.getByRole('row', { name: /^id-old-skill Skill Not in the Library Default \(on\) to On Stays on$/ })).toBeTruthy();
  expect(table.getByRole('row', { name: /^Default for new Rules On to Off/ })).toBeTruthy();
  // Follows the changed default, without a toggle of its own.
  expect(table.getByRole('row', { name: /^security Rule Default \(on\) to Default \(off\) Turns off$/ })).toBeTruthy();

  await user.selectOptions(history.getByRole('combobox', { name: 'Show changes' }), 'Changed by a linked Machine');
  await waitFor(() => expect(within(history.getByRole('list', { name: 'Changes' })).getAllByRole('listitem')).toHaveLength(1));
  expect(daemon.sent('assignment_history').at(-1)).toEqual({ query: { origin: 'peer', limit: 50 } });
  await user.selectOptions(history.getByRole('combobox', { name: 'Show changes' }), 'Restore');
  expect(await history.findByText('No recorded change was made this way.')).toBeTruthy();
});

it('previews an undo, applies exactly that, and undoes the undo', async () => {
  const { user, history, daemon } = await open();
  await user.click(await history.findByRole('button', { name: 'Undo revision 42' }));
  let step = await dialog('Undo revision 42?');
  expect(await step.findByRole('row', { name: /^deploy Skill Off to Default \(on\) Turns on$/ })).toBeTruthy();
  expect(step.getByText('Adds or updates 1 item in your Harnesses.')).toBeTruthy();
  expect(document.activeElement).toBe(step.getByRole('heading', { name: 'Undo revision 42?' }));
  expect(daemon.sent('restore_assignment')).toHaveLength(0);
  await user.click(step.getByRole('button', { name: 'Undo change' }));
  expect(await screen.findByText('Change undone')).toBeTruthy();
  expect(daemon.sent('restore_assignment')).toEqual([{ request: { target: { what: 'undo', revision: 42 }, include: [], fingerprint: expect.any(String) } }]);
  expect(await screen.findByText(/^Undo of revision 42/)).toBeTruthy();
  await waitFor(async () => expect(checked(await cell('skill:deploy', 'workstation / claude'))).toBe(true));

  await user.click(screen.getByRole('button', { name: 'Undo revision 43' }));
  step = await dialog('Undo revision 43?');
  await user.click(await waitFor(() => { const button = step.getByRole('button', { name: 'Undo change' }); expect(isDisabled(button)).toBe(false); return button; }));
  await waitFor(() => expect(daemon.assignments.here.harnesses.claude.skills['id-deploy']).toBe(false));
  expect(daemon.assignments.here.revision).toBe(44);
});

it('leaves what changed since alone unless it is selected, and says when the Assignment moved on', async () => {
  const { user, history, daemon } = await open('linked', { setup: daemon => {
    // Changed again after revision 41 turned it back to the default.
    daemon.assignments.here.harnesses.codex.skills['id-code-review'] = true;
    daemon.assignments.here.revision++;
  } });
  await user.click(await history.findByRole('button', { name: 'Undo revision 41' }));
  const step = await dialog('Undo revision 41?');
  const since = within(await step.findByRole('group', { name: 'Changed since' }));
  const box = since.getByRole('checkbox', { name: /code-review in codex: on now, off before/ });
  expect(step.queryByRole('row', { name: /^code-review/ })).toBeNull();
  expect(step.getByRole('row', { name: /^security Rule On to Default \(off\) Turns off$/ })).toBeTruthy();
  await user.click(box);
  expect(await step.findByRole('row', { name: /^code-review Skill On to Off Turns off$/ })).toBeTruthy();

  // Someone else is faster: nothing is made, and the preview is of the Assignment as it is by then.
  daemon.assignments.here.harnesses.claude.new_rules_default = true;
  daemon.assignments.here.revision++;
  await user.click(step.getByRole('button', { name: 'Undo change' }));
  expect(await step.findByText('Could not undo the change')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.codex.rules['id-security']).toBe(true);
  await waitFor(() => expect(isDisabled(step.getByRole('button', { name: 'Undo change' }))).toBe(false));
  await user.click(step.getByRole('button', { name: 'Undo change' }));
  await waitFor(() => expect(daemon.assignments.here.harnesses.codex).toMatchObject({ rules: {}, skills: { 'id-code-review': false } }));
  expect(daemon.assignments.here.harnesses.claude.new_rules_default).toBe(true);
});

it('saves, compares, renames, restores and deletes snapshots', async () => {
  const { user, history, daemon } = await open();
  await user.click(await history.findByRole('button', { name: /^Snapshots/ }));
  const list = () => within(history.getByRole('list', { name: 'Snapshots' }));
  expect(await history.findByText('Before the review rules')).toBeTruthy();
  await user.type(history.getByRole('textbox', { name: 'Save the Assignment as it is now' }), 'Before the review rules');
  await user.click(history.getByRole('button', { name: 'Save snapshot' }));
  expect(await history.findByText(/is called `Before the review rules` already/)).toBeTruthy();
  await user.clear(history.getByRole('textbox', { name: 'Save the Assignment as it is now' }));
  await user.type(history.getByRole('textbox', { name: 'Save the Assignment as it is now' }), 'Work{Enter}');
  await waitFor(() => expect(list().getAllByRole('listitem')).toHaveLength(2));
  await user.click(history.getByRole('button', { name: 'Compare Work with now' }));
  expect(await history.findByText('The Assignment is the same now.')).toBeTruthy();
  await user.click(history.getByRole('button', { name: 'Rename Work' }));
  const name = history.getByRole('textbox', { name: 'New name of Work' });
  await user.clear(name);
  await user.type(name, 'Office{Enter}');
  expect(await history.findByText('Office')).toBeTruthy();

  await user.click(history.getByRole('button', { name: 'Restore Before the review rules' }));
  const step = await dialog('Restore Before the review rules?');
  expect(step.getByText(/replaces the whole Assignment of this Machine/)).toBeTruthy();
  await step.findByRole('table', { name: 'Changes in claude' });
  await user.click(step.getByRole('button', { name: 'Restore Assignment' }));
  expect(await screen.findByText('Assignment restored')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude.skills).toEqual({});
  expect(await screen.findByText(/^Restore ·/)).toBeTruthy();

  const before = structuredClone(daemon.assignments.here);
  await user.click(screen.getByRole('button', { name: /^Snapshots/ }));
  await user.click(await screen.findByRole('button', { name: 'Delete Office' }));
  const confirm = await dialog('Delete the snapshot Office?');
  expect(confirm.getByText(/gone for good\. The Assignment stays as it is now/)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Delete snapshot' }));
  await waitFor(() => expect(screen.queryByText('Office')).toBeNull());
  expect(daemon.assignments.here).toEqual(before);
});

it('follows changes made elsewhere, pages, and shows what it cannot read', async () => {
  const { user, history, daemon } = await open('empty');
  expect(await history.findByText('The Assignment as it was then')).toBeTruthy();
  const change = (revision: number) => ({ revision, previous: revision - 1, at: 1_700_000_000, origin: null, renamed: null, harnesses: ['claude'], items: [], collections: [], values: 1, complete: revision !== 200 });
  daemon.override('assignment_history', ({ query }) => {
    const { before = 201, limit } = query as { before?: number; limit: number };
    return { changes: Array.from({ length: limit }, (_, i) => change(before - 1 - i)), more: true, revision: 200, problem: 'some of the Assignment history could not be read (1 in all)' };
  });
  await notify('assignment');
  expect(await history.findByText('Part of the history is missing')).toBeTruthy();
  const rows = () => within(history.getByRole('list', { name: 'Changes' })).getAllByRole('listitem');
  expect(rows()).toHaveLength(50);
  expect(within(rows()[0]).getByText('What changed could not be read')).toBeTruthy();
  expect(within(rows()[0]).queryByRole('button', { name: /^Undo/ })).toBeNull();
  expect(within(rows()[1]).getByText(/^Unknown origin/)).toBeTruthy();
  await user.click(history.getByRole('button', { name: 'Show older changes' }));
  await waitFor(() => expect(rows()).toHaveLength(100));
  daemon.override('assignment_history', () => Promise.reject({ message: 'daemon is not running' }));
  await notify('assignment');
  expect(await history.findByText('Could not load the history')).toBeTruthy();
  expect(rows()).toHaveLength(100);
});
