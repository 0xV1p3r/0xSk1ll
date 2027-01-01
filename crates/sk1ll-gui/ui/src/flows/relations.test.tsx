// What items need of each other: declaring it, seeing where it isn't met, and being warned before a change takes it away.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { type UserEvent } from '@testing-library/user-event';
import { checked, dialog, harnessAction, heading, launch, nav, toastButton } from './harness';

const openRelations = async (user: UserEvent, row: RegExp, name: string) => {
  await user.click(await screen.findByRole('row', { name: row }));
  const item = await dialog(name);
  await user.click(item.getByRole('button', { name: 'Relations' }));
  await item.findByRole('region', { name: 'Needs' });
  return item;
};
const item = (view: Pick<typeof screen, 'getByRole'>, label: string, text: string) =>
  within(within(view.getByRole('list', { name: label })).getAllByText(text)[0].closest('li')!);
const cell = (name: string, column: string, state: 'set here' | 'uses default') => screen.getByRole('checkbox', { name: `${name} in ${column}, ${state}` });

it('shows what an item needs and who needs it, and declares a suggestion only when asked', async () => {
  const { daemon, user } = launch('relations');
  const deploy = await openRelations(user, /^View Personal deploy/, 'deploy');
  const needs = item(deploy, 'Required and recommended', 'rollback');
  expect(needs.getByText('Not in the repo')).toBeTruthy();
  expect(needs.getByText('github:example/skills')).toBeTruthy();
  expect(needs.queryByRole('button', { name: /^Open/ })).toBeNull();
  expect(deploy.getByText('Requirements go in a circle').closest('[role=status]')!.textContent).toContain('release-notes');
  expect(deploy.getByRole('region', { name: 'Collections' }).textContent).toContain('Release work');
  expect(deploy.getByRole('region', { name: 'If you delete it' }).textContent).toContain('These need it, directly or through othersrelease-notes');
  // Where the text names a requirement, the line opens in the files.
  await user.click(item(deploy, 'Required and recommended', 'code-review').getByRole('button', { name: /^Open SKILL\.md:\d+$/ }));
  expect(await deploy.findByRole('group', { name: 'Item files' })).toBeTruthy();
  await user.click(deploy.getByRole('button', { name: 'Relations' }));

  // An item links to its own entry.
  await user.click((await deploy.findAllByRole('button', { name: 'Open Skill code-review' }))[0]);
  const review = await dialog('code-review');
  await user.click(review.getByRole('button', { name: 'Relations' }));
  const suggestion = within(await review.findByRole('list', { name: 'Mentioned in its text' }));
  expect(suggestion.getByText('Hand the result to the `release-notes` Skill.')).toBeTruthy();
  expect(daemon.sent('edit_relations')).toEqual([]);
  await user.click(suggestion.getByRole('button', { name: 'Recommend release-notes' }));
  await waitFor(() => expect(review.queryByRole('list', { name: 'Mentioned in its text' })).toBeNull());
  expect(daemon.sent('edit_relations')).toEqual([{ request: { item: 'skill:code-review', set: [{ target: 'skill:release-notes', kind: 'recommends' }] } }]);

  expect(daemon.draft.some(entry => entry.item === 'other:relations.toml')).toBe(true);
  const kind = review.getByRole('combobox', { name: 'How it needs release-notes' });
  await user.selectOptions(kind, 'Required');
  await waitFor(() => expect((review.getByRole('combobox', { name: 'How it needs release-notes' }) as HTMLSelectElement).value).toBe('requires'));
  await user.click(review.getByRole('button', { name: 'Remove the relation to release-notes' }));
  expect(await review.findByRole('list', { name: 'Mentioned in its text' })).toBeTruthy();
  expect(daemon.sent('edit_relations').at(-1)).toEqual({ request: { item: 'skill:code-review', remove: ['skill:release-notes'] } });
  // Back to how it was committed, so the Draft has nothing left of it.
  expect(daemon.draft.some(entry => entry.item === 'other:relations.toml')).toBe(false);
});

it('adds a relation by search, also to an item the repo lacks, and keeps an Import\'s files as they are', async () => {
  const { daemon, user } = launch('relations');
  const pdf = await openRelations(user, /^View Import pdf/, 'pdf');
  expect(pdf.getByRole('region', { name: 'Needs' }).textContent).toContain("It is kept beside the Import, and the Import's own files aren't changed.");
  await user.click(pdf.getByRole('button', { name: 'Add relation' }));
  const search = pdf.getByRole('searchbox', { name: 'Skill or Rule' });
  expect(document.activeElement).toBe(search);
  await user.type(search, 'style');
  await user.click(within(pdf.getByRole('list', { name: 'Items to relate to' })).getByRole('button', { name: 'Require style (Rule)' }));
  await waitFor(() => expect((search as HTMLInputElement).value).toBe(''));
  expect(document.activeElement).toBe(search);
  await user.type(search, 'ocr');
  const unknown = within(pdf.getByRole('group', { name: "ocr isn't in the repo" }));
  await user.type(unknown.getByLabelText('Where to get it (optional)'), 'github:owner/ocr');
  await user.click(unknown.getByRole('button', { name: 'Recommend ocr' }));
  expect(await pdf.findByText('github:owner/ocr')).toBeTruthy();
  expect(daemon.sent('edit_relations')).toEqual([
    { request: { item: 'skill:pdf', set: [{ target: 'rule:style', kind: 'requires' }] } },
    { request: { item: 'skill:pdf', set: [{ target: 'skill:ocr', kind: 'recommends', source: 'github:owner/ocr' }] } }]);
  // Escape leaves the form, not the item.
  await user.click(search);
  await user.keyboard('{Escape}');
  await waitFor(() => expect(document.activeElement).toBe(pdf.getByRole('button', { name: 'Add relation' })));
});

it('says where a requirement is not met and why, and turns the needed item on there, with Undo', async () => {
  const { daemon, user } = launch('relations');
  const deploy = await openRelations(user, /^View Personal deploy/, 'deploy');
  const codex = within(await deploy.findByRole('listitem', { name: 'codex' }));
  expect(codex.getByText(/off here, needed through code-review/)).toBeTruthy();
  expect(codex.getByText(/the repo doesn't have it/)).toBeTruthy();
  expect(within(deploy.getByRole('listitem', { name: 'claude' })).getByText('deploy is off here')).toBeTruthy();
  await user.click(codex.getByRole('button', { name: 'Turn on style (Rule) in codex' }));
  await waitFor(() => expect(codex.queryByText(/needed through code-review/)).toBeNull());
  expect(daemon.sent('set_assignment')).toEqual([{ changes: { changes: [{ harness: 'codex', kind: 'rule', item_id: 'id-style', name: 'style', enabled: true }], expected: { revision: 42 } } }]);
  await user.click(toastButton('Undo'));
  expect(await codex.findByText(/needed through code-review/)).toBeTruthy();
  expect(daemon.assignments.here.harnesses.codex.rules).toEqual({ 'id-security': true });
});

it('asks before the matrix turns off what others need, here and on a linked Machine, and not when nothing is lost', async () => {
  const { daemon, user } = launch('relations', { hash: '#/assignment' });
  await heading('Assignment');
  await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / codex, uses default' });
  await waitFor(() => expect(daemon.sent('relations').length).toBeGreaterThan(0));

  await user.click(cell('skill:code-review', 'workstation / codex', 'uses default'));
  let ask = await dialog('Turn off code-review?');
  const lost = within(ask.getByText('workstation / codex').closest('dl')!);
  expect(lost.getAllByRole('definition').map(line => line.textContent)).toEqual(['deploy needs code-review', 'release-notes needs code-review, through deploy']);
  await user.click(ask.getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Turn off code-review?' })).toBeNull());
  expect(daemon.sent('set_assignment')).toEqual([]);
  expect(checked(cell('skill:code-review', 'workstation / codex', 'uses default'))).toBe(true);

  await user.click(cell('skill:code-review', 'laptop / claude', 'set here'));
  ask = await dialog('Turn off code-review?');
  expect(ask.getByText('laptop / claude')).toBeTruthy();
  expect(daemon.sent('impact').at(-1)).toEqual({ change: { do: 'assignment', machine: 'peer-laptop', changes: { changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }] } } });
  await user.click(ask.getByRole('button', { name: 'Turn off anyway' }));
  await waitFor(() => expect(daemon.assignments['peer-laptop'].harnesses.claude.skills['id-code-review']).toBe(false));

  // Nothing requires a Rule that is only recommended, and turning on takes nothing away: neither asks the Daemon.
  const asked = daemon.sent('impact').length;
  await user.click(cell('rule:security', 'workstation / codex', 'set here'));
  await user.click(cell('skill:deploy', 'workstation / claude', 'set here'));
  await waitFor(() => expect(daemon.assignments.here.harnesses.claude.skills['id-deploy']).toBe(true));
  expect(daemon.sent('impact')).toHaveLength(asked);

  // A bulk change is one question for all Machines; its Undo asks nothing.
  await user.click(screen.getByRole('button', { name: 'Actions for rule:style' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Turn off in all visible Harnesses' }));
  await user.click((await dialog('Turn off style?')).getByRole('button', { name: 'Turn off anyway' }));
  expect(await screen.findByText(/^Disabled style in/)).toBeTruthy();
  await user.click(toastButton('Undo'));
  expect(await screen.findByText(/^Undid \d+ change/)).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude.rules['id-style']).toBe(true);
});

it('lets the user decide when the impact can\'t be worked out', async () => {
  const { daemon, user } = launch('relations', { hash: '#/assignment', setup: daemon => daemon.override('impact', () => Promise.reject({ message: 'relations.toml does not parse' })) });
  await user.click(await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / codex, uses default' }));
  const ask = await dialog('Turn off code-review?');
  expect(ask.getByText('Could not work out what needs it')).toBeTruthy();
  expect(ask.getByText('relations.toml does not parse')).toBeTruthy();
  await user.click(ask.getByRole('button', { name: 'Turn off anyway' }));
  await waitFor(() => expect(daemon.assignments.here.harnesses.codex.skills['id-code-review']).toBe(false));
});

it('names who requires an item before it is deleted, an Import is removed or a Harness is turned off', async () => {
  const { daemon, user } = launch('relations', { setup: daemon => { daemon.relations.declared['id-deploy'].push({ id: 'id-pdf', item: 'skill:pdf', kind: 'requires' }); } });
  await user.click(await screen.findByRole('row', { name: /^View Personal code-review/ }));
  await user.click((await dialog('code-review')).getByRole('button', { name: 'Delete…' }));
  const remove = await dialog('Delete Skill code-review?');
  expect((await remove.findByText(/^Required by/)).textContent).toBe('Required by deploy, release-notes.');
  await user.click(remove.getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(daemon.sent('delete_item')).toHaveLength(1));

  await user.click(nav().getByRole('button', { name: /^Imports/ }));
  await user.click(await screen.findByRole('button', { name: 'Remove pdf' }));
  expect((await (await dialog('Remove pdf?')).findByText(/^Required by/)).textContent).toBe('Required by deploy, release-notes.');
  await user.keyboard('{Escape}');

  await user.click(nav().getByRole('button', { name: 'Settings' }));
  await harnessAction(user, 'codex', 'Reset to built-in settings');
  await (await dialog(/Reset codex/)).findByRole('button', { name: 'Cancel' });
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('checkbox', { name: 'Turn on codex' }));
  await user.click(await (await dialog('Turn off codex?')).findByRole('button', { name: 'Keep files and turn off' }));
  // Nothing is left on there to lack anything.
  await waitFor(() => expect(daemon.sent('apply_harness')).toHaveLength(1));
  expect(daemon.sent('impact').at(-1)).toEqual({ change: { do: 'harness', harness: 'codex', enabled: false } });
});

it('asks before a collection stops turning on what others need, and not when it is only renamed', async () => {
  // Only the collection keeps deploy on in claude; release-notes stays on by its own toggle.
  const { daemon, user } = launch('relations', { hash: '#/collections', setup: ({ assignments }) => {
    Object.assign(assignments.here.harnesses.claude, { new_skills_default: false, skills: { 'id-release-notes': true }, collections: { 'col-release': true } }); } });
  await user.click(await screen.findByRole('row', { name: /^View collection Release work/ }));
  const detail = await dialog('Release work');
  const lost = async (name: string) => {
    const ask = await dialog(name);
    expect((await ask.findByText('release-notes')).closest('dd')!.textContent).toBe('release-notes needs deploy');
    return ask;
  };
  await user.click(within(detail.getByRole('listitem', { name: 'workstation / claude' })).getByRole('button', { name: 'Not set' }));
  await user.click((await lost('Clear Release work?')).getByRole('button', { name: 'Cancel' }));
  await user.click(detail.getByRole('button', { name: 'Remove deploy' }));
  await user.click((await lost('Change the members of Release work?')).getByRole('button', { name: 'Cancel' }));
  await user.click(detail.getByRole('button', { name: 'Delete…' }));
  await user.click((await lost('Delete the collection Release work?')).getByRole('button', { name: 'Cancel' }));
  for (const cmd of ['set_assignment', 'edit_collection', 'delete_collection']) expect(daemon.sent(cmd)).toEqual([]);

  const asked = daemon.sent('impact').length;
  await user.click(detail.getByRole('button', { name: 'Edit…' }));
  await user.type(detail.getByLabelText('Name'), 's');
  await user.click(detail.getByRole('button', { name: 'Save' }));
  const renamed = await dialog('Release works');
  expect(daemon.sent('impact')).toHaveLength(asked);

  await user.click(renamed.getByRole('button', { name: 'Remove deploy' }));
  await user.click((await lost('Change the members of Release works?')).getByRole('button', { name: 'Change anyway' }));
  await waitFor(() => expect(renamed.getByText('Members (1)')).toBeTruthy());
});
