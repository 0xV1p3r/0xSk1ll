// Bringing Skills in from git sources: adding Imports, and taking their upstream updates into the Draft.
import { expect, it } from 'vitest';
import { act, screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, main, nav } from './harness';
import type { AddImportRequest } from '../types';

const row = (name: string) => within(screen.getAllByRole('row').find(row => row.querySelector('.font-medium')?.textContent === name)!);

it('checks Imports, previews upstream commits, and updates one into the Draft against the upstream it showed', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports' });
  await heading('Imports');
  expect(await nav().findByLabelText('1 Import update, 1 failed check')).toBeTruthy();
  await screen.findByRole('table', { name: 'Imports' });
  expect(row('internal-skills').getByText('Check failed')).toBeTruthy();
  expect(row('internal-skills').getByText('git fetch failed: repository not found')).toBeTruthy();
  expect(row('anthropic-skills').getByText('4e5f6a7b → c0ffee12')).toBeTruthy();

  expect(daemon.sent('import_changes')).toEqual([]);
  await user.click(row('anthropic-skills').getByRole('button', { name: 'Upstream changes' }));
  expect(await screen.findByText(/Update skill instructions/)).toBeTruthy();
  expect(daemon.sent('import_changes')).toEqual([{ name: 'anthropic-skills', upstream: 'c0ffee123456' }]);

  // Upstream moved after the check: the update is refused, the check runs again, and the next update takes the new commit.
  daemon.imports.updates[0].upstream = 'deadbeef0000';
  await user.click(screen.getByRole('button', { name: 'Update anthropic-skills' }));
  expect(await row('anthropic-skills').findByText('4e5f6a7b → deadbeef')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Update anthropic-skills' }));
  expect(await screen.findByText('anthropic-skills is in the Draft')).toBeTruthy();
  expect(daemon.sent('update_import')).toEqual([{ name: 'anthropic-skills', expected: 'c0ffee123456' }, { name: 'anthropic-skills', expected: 'deadbeef0000' }]);
  expect(daemon.sent('check_imports')).toHaveLength(1);

  // A check that fails after the user left names itself.
  let fail!: () => void;
  daemon.override('check_imports', () => new Promise((_, reject) => { fail = () => reject({ message: 'Network unavailable' }); }));
  await user.click(screen.getByRole('button', { name: 'Check now' }));
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await heading('Library');
  await act(async () => fail());
  expect(await screen.findByText('Import check failed')).toBeTruthy();
  daemon.restore('check_imports');
  await user.click(nav().getByRole('button', { name: /^Imports/ }));
  await user.click(await screen.findByRole('button', { name: 'Remove internal-skills' }));
  const remove = await dialog('Remove internal-skills?');
  await user.click(remove.getByRole('button', { name: 'Remove' }));
  expect(await main().findByText('internal-skills removal is in the Draft')).toBeTruthy();
  expect(daemon.sent('remove_import')).toEqual([{ request: { name: 'internal-skills', force: false } }]);
  expect(screen.queryByRole('button', { name: 'Remove internal-skills' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Review Draft' }));
  await heading('Draft');
  expect(await screen.findByRole('checkbox', { name: 'Select skill:internal-skills' })).toBeTruthy();
});

it('refuses removal after a local edit and requires a new confirmation to discard it', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports' });
  const open = async () => {
    await user.click(await screen.findByRole('button', { name: 'Remove pdf' }));
    return dialog('Remove pdf?');
  };
  await heading('Imports');
  const clean = await open();
  daemon.imports.imports.find(entry => entry.name === 'pdf')!.state = 'modified';
  await user.click(clean.getByRole('button', { name: 'Remove' }));
  expect(await clean.findByText(/locally modified import/)).toBeTruthy();
  expect(daemon.sent('remove_import')).toEqual([{ request: { name: 'pdf', force: false } }]);
  expect(daemon.imports.imports.some(entry => entry.name === 'pdf')).toBe(true);
  await user.click(clean.getByRole('button', { name: 'Cancel' }));

  await user.click(screen.getByRole('button', { name: 'Check now' }));
  expect(await row('pdf').findByText('Modified locally')).toBeTruthy();
  const modified = await open();
  expect(modified.getByText(/Edits you haven't committed can't be recovered/)).toBeTruthy();
  await user.click(modified.getByRole('button', { name: 'Cancel' }));
  expect(daemon.sent('remove_import')).toHaveLength(1);
  const confirmed = await open();
  await user.click(confirmed.getByRole('button', { name: 'Delete edits and remove' }));
  expect(await main().findByText('pdf removal is in the Draft')).toBeTruthy();
  expect(daemon.sent('remove_import')).toEqual([
    { request: { name: 'pdf', force: false } },
    { request: { name: 'pdf', force: true } },
  ]);
});

it('keeps local edits to an Import by forking it, or replaces them only after confirming', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports', setup: daemon => {
    daemon.imports.updates.push({ name: 'pdf', source: 'github:example/skills', ref: 'main', locked: '4e5f6a7b8c9d', upstream: 'abcabcabcabc' });
    daemon.imports.errors = [];
    daemon.override('update_import', args => args.name === 'pdf' ? Promise.reject({ message: 'locally modified imports: pdf' }) : undefined);
  } });
  await heading('Imports');
  // Updating everything goes on past the failure and reports each result.
  await user.click(await screen.findByRole('button', { name: 'Update all' }));
  const results = within(await screen.findByRole('list', { name: 'Update results' }));
  expect(await results.findByText('pdf: Failed: locally modified imports: pdf')).toBeTruthy();
  expect(results.getByText('anthropic-skills: Updated.')).toBeTruthy();
  expect(row('pdf').getByRole('alert').textContent).toContain('This Import has local edits.');
  await user.click(main().getByRole('button', { name: 'Dismiss' }));
  expect(screen.queryByRole('list', { name: 'Update results' })).toBeNull();

  await user.click(row('pdf').getByRole('button', { name: 'Replace my edits' }));
  const overwrite = await dialog('Replace your edits to pdf?');
  expect(overwrite.getByText(/upstream commit abcabcab/)).toBeTruthy();
  await user.click(overwrite.getByRole('button', { name: 'Cancel' }));
  expect(daemon.sent('force_update_import')).toEqual([]);
  await user.click(row('pdf').getByRole('button', { name: 'Fork to keep my edits' }));
  await user.click((await dialog('Fork pdf?')).getByRole('button', { name: 'Fork' }));
  expect(await screen.findByText('pdf is in the Draft')).toBeTruthy();
  expect(daemon.sent('fork')).toEqual([{ name: 'pdf' }]);
  expect(daemon.content.find(entry => entry.name === 'pdf')?.type).toBe('personal');
});

it('adds several Skills from one repository, retrying only the one that failed, then reviews them in the Draft', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports', setup: daemon => {
    let refused = false;
    daemon.override('add_import', args => {
      if ((args.request as AddImportRequest).name !== 'pdf-tools' || refused) return undefined;
      refused = true;
      return Promise.reject({ message: 'Access denied' });
    });
  } });
  await heading('Imports');
  await user.click(await screen.findByRole('button', { name: 'Add Import' }));
  const add = await dialog('Add Import');
  await user.type(add.getByLabelText('Link'), 'github:example/skills');
  await user.click(add.getByRole('button', { name: 'Advanced' }));
  await user.type(await add.findByLabelText('Branch, tag or commit (optional)'), ' v2 ');
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  const pdf = await add.findByRole('checkbox', { name: 'Select skills/pdf' });
  await waitFor(() => expect(document.activeElement).toBe(pdf));
  expect(add.getAllByRole('status').some(status => status.textContent === '2 Skills found')).toBe(true);
  expect(daemon.sent('resolve_import')).toEqual([{ request: { link: 'github:example/skills', path: '', ref: 'v2' } }]);
  // A repository leaves every candidate unchecked; warnings don't block adding.
  expect(checked(pdf)).toBe(false);
  expect(isDisabled(add.getByRole('button', { name: /^Add (\d+ )?Skills?$/ }))).toBe(true);
  expect(add.getByRole('list', { name: 'File warnings for skills/pdf' }).textContent).toContain('scripts/check.py · script, executable');
  expect(add.getAllByText('2,048 bytes total')).toHaveLength(2);

  await user.click(pdf);
  const name = add.getByLabelText('Name for skills/pdf');
  await user.clear(name);
  expect(document.getElementById(name.getAttribute('aria-describedby')!)?.textContent).toBe('Enter a name.');
  expect(name.getAttribute('aria-invalid')).toBe('true');
  for (const taken of ['deploy', '/invalid', 'writing']) {
    await user.clear(name); await user.type(name, taken);
    if (taken === 'writing') await user.click(add.getByRole('checkbox', { name: 'Select skills/writing' }));
    expect(isDisabled(add.getByRole('button', { name: /^Add (\d+ )?Skills?$/ }))).toBe(true);
    if (taken === 'writing') await user.click(add.getByRole('checkbox', { name: 'Select skills/writing' }));
  }
  await user.clear(name); await user.type(name, 'pdf-tools');
  expect(name.hasAttribute('aria-describedby')).toBe(false);
  await user.click(add.getByRole('checkbox', { name: 'Select skills/writing' }));
  await user.click(add.getByRole('button', { name: /^Add (\d+ )?Skills?$/ }));

  const results = within(await add.findByRole('list', { name: 'Import results' }));
  expect(await results.findByText(/^pdf-tools not added: Access denied/)).toBeTruthy();
  expect(results.getByText('writing added.')).toBeTruthy();
  expect(add.getByRole('alert').textContent).toContain('1 Skill not added.');
  expect((add.getByLabelText('Name for skills/writing') as HTMLInputElement).disabled).toBe(true);
  expect(add.queryByRole('button', { name: 'Change source' })).toBeNull();
  await user.click(add.getByRole('button', { name: 'Retry 1 Skill' }));
  expect(await results.findByText('pdf-tools added.')).toBeTruthy();
  expect(add.queryByRole('alert')).toBeNull();
  expect(daemon.sent('add_import').map(args => (args.request as AddImportRequest).name)).toEqual(['pdf-tools', 'writing', 'pdf-tools']);
  expect(daemon.sent('add_import')[0]).toEqual({ request: { name: 'pdf-tools', source: 'github:example/skills', path: 'skills/pdf', ref: 'v2', commit: 'c0ffee1234567890' } });

  const review = add.getByRole('button', { name: 'Review in Draft' });
  await waitFor(() => expect(document.activeElement).toBe(review));
  await user.click(review);
  await heading('Draft');
  expect(await screen.findByRole('checkbox', { name: 'Select skill:pdf-tools' })).toBeTruthy();
  expect(screen.getByRole('checkbox', { name: 'Select skill:writing' })).toBeTruthy();
});

it('stops a batch on request, and counts a Skill that landed despite an error response instead of adding it twice', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports' });
  await heading('Imports');
  await user.click(await screen.findByRole('button', { name: 'Add Import' }));
  const add = await dialog('Add Import');
  await user.type(add.getByLabelText('Link'), 'github:example/skills');
  // A slow lookup can be given up; its late reply is ignored.
  let reply!: () => void;
  daemon.override('resolve_import', () => new Promise(resolve => { reply = () => resolve({ source: 'github:late/reply', git_ref: 'main', commit: 'c0ffee', candidates: [] }); }));
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  expect(add.getByRole('button', { name: 'Close' })).toBeTruthy();
  await user.click(add.getByRole('button', { name: 'Cancel' }));
  expect(document.activeElement).toBe(add.getByLabelText('Link'));
  await act(async () => reply());
  expect(add.queryByText('github:late/reply')).toBeNull();
  daemon.override('resolve_import', () => Promise.reject({ message: 'Fetch failed' }));
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  expect((await add.findByRole('alert')).textContent).toContain('credentials');
  daemon.restore('resolve_import');
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  await user.click(await add.findByRole('checkbox', { name: 'Select skills/pdf' }));
  await user.click(add.getByRole('checkbox', { name: 'Select skills/writing' }));

  let finish!: () => void;
  daemon.override('add_import', args => {
    const request = args.request as AddImportRequest;
    if (request.name === 'pdf') return new Promise(resolve => { finish = () => resolve({ name: 'pdf', old_commit: null, new_commit: 'c0ffee1234567890', changed: true }); });
    // The write lands, but the answer is lost.
    daemon.imports.imports.push({ name: request.name, source: request.source, ref: request.ref, path: request.path, locked: request.commit ?? null, state: 'clean' });
    daemon.items.push({ item: `skill:${request.name}`, id: 'new-writing', in_baseline: false, draft: 'added', unpushed: false, description: null });
    return Promise.reject({ message: 'connection reset' });
  });
  await user.click(add.getByRole('button', { name: /^Add (\d+ )?Skills?$/ }));
  await user.click(await add.findByRole('button', { name: 'Stop after this Skill' }));
  finish();
  const results = within(await add.findByRole('list', { name: 'Import results' }));
  expect(await results.findByText('writing not attempted.')).toBeTruthy();
  expect(results.getByText('pdf added.')).toBeTruthy();
  await user.click(add.getByRole('button', { name: 'Retry 1 Skill' }));
  expect(await results.findByText('writing added (confirmed after an error response).')).toBeTruthy();
  expect(add.queryByRole('alert')).toBeNull();
  expect(add.queryByRole('button', { name: /^Retry/ })).toBeNull();
  expect(daemon.sent('add_import')).toHaveLength(2);
});

const checked = (element: HTMLElement) => element.getAttribute('aria-checked') === 'true';

it('adds the one Skill a folder link names, reusing a deleted item\'s name, and never counts another Import as the one that landed', async () => {
  const { daemon, user } = launch('linked', { hash: '#/imports', setup: daemon => {
    // pdf was deleted in the Draft, so its name is free again.
    daemon.imports.imports = daemon.imports.imports.filter(entry => entry.name !== 'pdf');
    daemon.content.splice(daemon.content.findIndex(entry => entry.name === 'pdf'), 1);
    daemon.items.push({ item: 'skill:pdf', id: 'id-pdf', in_baseline: true, draft: 'deleted', unpushed: false, description: null });
  } });
  await heading('Imports');
  await user.click(await screen.findByRole('button', { name: 'Add Import' }));
  const add = await dialog('Add Import');
  await user.type(add.getByLabelText('Link'), 'https://github.com/example/skills/tree/main/skills/pdf');
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  expect(((await add.findByLabelText('Name')) as HTMLInputElement).value).toBe('pdf');
  const confirm = add.getByRole('button', { name: /^Add (\d+ )?Skills?$/ });
  expect(isDisabled(confirm)).toBe(false);

  // The answer is lost, and the pdf Import that is there now comes from another commit: it isn't this one.
  daemon.override('add_import', () => {
    daemon.imports.imports.push({ name: 'pdf', source: 'github:example/skills', ref: 'main', path: 'skills/pdf', locked: 'another-commit', state: 'clean' });
    return Promise.reject({ message: 'connection reset' });
  });
  await user.click(confirm);
  expect(await add.findByText(/^pdf not added: connection reset/)).toBeTruthy();
  expect(add.queryByText(/confirmed after an error response/)).toBeNull();
  daemon.imports.imports.pop();

  // Nothing can be read back: the user is asked to look at the Draft before retrying.
  daemon.override('add_import', () => Promise.reject({ message: 'connection reset' }));
  daemon.override('items', () => Promise.reject({ message: 'cannot reach the Daemon' }));
  await user.click(add.getByRole('button', { name: 'Retry 1 Skill' }));
  expect(await add.findByText(/Could not check what reached the Draft; review it before retrying./)).toBeTruthy();
  daemon.restore('add_import'); daemon.restore('items');
  await user.click(add.getByRole('button', { name: 'Retry 1 Skill' }));
  expect(await add.findByText('pdf added.')).toBeTruthy();
  expect(daemon.sent('add_import').at(-1)).toEqual({ request: { name: 'pdf', source: 'github:example/skills', path: 'skills/pdf', ref: 'main', commit: 'c0ffee1234567890' } });
});

it('offers the Skills a source mentions, adds only the chosen ones, and says which requirement was not declared', async () => {
  const { daemon, user } = launch('relations', { hash: '#/imports' });
  await heading('Imports');
  await user.click(await screen.findByRole('button', { name: 'Add Import' }));
  const add = await dialog('Add Import');
  await user.type(add.getByLabelText('Link'), 'https://github.com/example/skills/tree/main/skills/pdf');
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  const related = within(await add.findByRole('list', { name: 'Related Skills' }));
  expect(daemon.sent('related_imports')).toEqual([{ request: { source: 'github:example/skills', git_ref: 'main', commit: 'c0ffee1234567890', paths: ['skills/pdf'] } }]);
  const forms = within(related.getByRole('listitem', { name: 'forms' }));
  expect(forms.getByText('Use the `forms` Skill to fill one in.')).toBeTruthy();
  expect(checked(forms.getByRole('checkbox', { name: 'Also add forms' }))).toBe(false);
  expect(within(related.getByRole('listitem', { name: 'deploy' })).getByText('In your Library')).toBeTruthy();
  expect(within(related.getByRole('listitem', { name: 'ocr' })).getByText('Not in this source')).toBeTruthy();
  expect(within(related.getByRole('listitem', { name: 'ocr' })).queryByRole('checkbox')).toBeNull();
  // What a related Skill mentions in turn is offered too.
  expect(within(related.getByRole('listitem', { name: 'layout' })).getByText('Mentioned by forms')).toBeTruthy();

  await user.click(forms.getByRole('checkbox', { name: 'Also add forms' }));
  await user.click(forms.getByRole('checkbox', { name: 'Require forms in pdf' }));
  await user.click(related.getByRole('checkbox', { name: 'Require deploy in pdf' }));
  const name = forms.getByLabelText('Name for skills/forms');
  await user.clear(name); await user.type(name, 'deploy');
  expect(isDisabled(add.getByRole('button', { name: 'Add 1 Skill and 1 related' }))).toBe(true);
  await user.clear(name); await user.type(name, 'pdf-forms');

  // The related one fails: pdf is added with the requirement that can be declared, and the rest is named.
  daemon.override('add_import', args => (args.request as AddImportRequest).name === 'pdf-forms' ? Promise.reject({ message: 'Access denied' }) : undefined);
  await user.click(add.getByRole('button', { name: 'Add 1 Skill and 1 related' }));
  const results = within(await add.findByRole('list', { name: 'Import results' }));
  expect(await results.findByText("pdf requires pdf-forms: not declared, because pdf-forms wasn't added.")).toBeTruthy();
  expect(results.getByText('pdf added.')).toBeTruthy();
  expect(results.getByText(/^pdf-forms not added: Access denied/)).toBeTruthy();
  expect(results.getByText('pdf requires deploy: declared.')).toBeTruthy();
  expect(add.getByRole('alert').textContent).toContain('1 requirement not declared.');

  daemon.restore('add_import');
  daemon.override('edit_relations', () => Promise.reject({ message: 'relations.toml does not parse' }));
  await user.click(add.getByRole('button', { name: 'Retry 1 Skill' }));
  expect(await results.findByText('pdf requires pdf-forms: not declared: relations.toml does not parse')).toBeTruthy();
  expect(results.getByText('pdf-forms added.')).toBeTruthy();
  daemon.restore('edit_relations');
  await user.click(add.getByRole('button', { name: 'Retry the requirements' }));
  expect(await results.findByText('pdf requires pdf-forms: declared.')).toBeTruthy();
  expect(add.queryByRole('alert')).toBeNull();
  expect(daemon.sent('add_import').map(args => (args.request as AddImportRequest).name)).toEqual(['pdf', 'pdf-forms', 'pdf-forms']);
  expect(daemon.sent('edit_relations').at(-1)).toEqual({ request: { item: 'skill:pdf', set: [{ target: 'skill:pdf-forms', kind: 'requires' }] } });
});

it('drops a related Skill when nothing chosen mentions it, and adds what was chosen when the lookup fails', async () => {
  const { daemon, user } = launch('relations', { hash: '#/imports' });
  await heading('Imports');
  await user.click(await screen.findByRole('button', { name: 'Add Import' }));
  const add = await dialog('Add Import');
  await user.type(add.getByLabelText('Link'), 'github:example/skills');
  await user.click(add.getByRole('button', { name: 'Find Skills' }));
  const pdf = await add.findByRole('checkbox', { name: 'Select skills/pdf' }), writing = add.getByRole('checkbox', { name: 'Select skills/writing' });
  expect(daemon.sent('related_imports')).toEqual([]);
  // A related Skill that the list above has too is one and the same choice.
  await user.click(pdf);
  await user.click(await add.findByRole('checkbox', { name: 'Also add writing' }));
  expect(checked(writing)).toBe(true);
  await user.click(await add.findByRole('checkbox', { name: 'Also add forms' }));
  expect(isDisabled(add.getByRole('button', { name: 'Add 1 Skill and 2 related' }))).toBe(false);
  await user.click(writing);
  await user.click(pdf);
  expect(isDisabled(await add.findByRole('button', { name: 'Add Skills' }))).toBe(true);

  daemon.override('related_imports', () => Promise.reject({ message: 'the source is gone' }));
  await user.click(writing);
  expect(await add.findByText('Could not look for related Skills')).toBeTruthy();
  await user.click(add.getByRole('button', { name: 'Add 1 Skill' }));
  expect(await add.findByText('writing added.')).toBeTruthy();
  expect(daemon.sent('add_import')).toHaveLength(1);
});
