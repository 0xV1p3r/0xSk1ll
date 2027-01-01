// Resolving what a Harness edit or a replaced file left: Harness conflicts and recovered content.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, nav, notify } from './harness';

it('resolves a Harness conflict from the Library banner and deletes recovered content only after confirming', async () => {
  const { daemon, user } = launch('linked', { hash: '#/library' });
  await heading('Library');
  expect((await screen.findByText('code-review', { selector: 'code' })).parentElement?.textContent).toBe('Conflict in code-review');
  // The unchanged recovered copy needs no one, so the badge counts only the Harness conflict.
  expect(await nav().findByLabelText('1 Conflict to resolve')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Resolve' }));
  const title = await heading('Conflicts');
  await waitFor(() => expect(document.activeElement).toBe(title));
  expect(screen.queryByRole('button', { name: 'Resolve' })).toBeNull();

  // Up to three entries open their diffs, unless nothing changed in them; only the Harness conflict says when it was edited.
  expect(screen.getByRole('heading', { name: 'Harness conflicts', level: 2 })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Recovered content', level: 2 })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'code-review', level: 3 })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Hide diff for code-review in codex' })).toBeTruthy();
  // The Harness edit is what's new, against the Draft.
  const diff = await screen.findByLabelText('Conflict diff');
  expect([...diff.querySelectorAll('[data-kind=add], [data-kind=delete]')].map(row => row.textContent)).toEqual(['-Draft content', '+Harness content']);
  expect(screen.getByText('+ Harness version')).toBeTruthy();
  expect(screen.getByText('− Draft version')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Show diff for notes in claude' }));
  expect(await screen.findByText('+ Recovered copy')).toBeTruthy();
  expect(screen.getAllByText(/^Edited/)).toHaveLength(1);
  expect(screen.getByText('/home/dev/.local/share/sk1ll/recovered/d-1')).toBeTruthy();
  expect(document.querySelector('time')?.getAttribute('tabindex')).toBe('0');
  await waitFor(() => expect(daemon.sent('conflict_diff')).toEqual(expect.arrayContaining([{ request: { harness: 'codex', name: 'code-review', kind: 'skill' } }, { request: { id: 'd-1' } }])));

  await user.click(screen.getByRole('button', { name: 'Use Draft version of code-review in codex' }));
  let confirm = await dialog('Use the Draft version of code-review in codex?');
  expect(confirm.getByText('/home/dev/.codex/skills/code-review')).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Cancel' }));
  expect(daemon.sent('overwrite')).toEqual([]);

  await user.click(screen.getByRole('button', { name: 'Keep Harness version of code-review in codex' }));
  confirm = await dialog('Keep the version of code-review from codex?');
  await user.click(confirm.getByRole('button', { name: 'Keep Harness version' }));
  expect(await screen.findByText('Harness version of code-review is in the Draft')).toBeTruthy();
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Harness conflicts' })).toBeNull());
  expect(daemon.sent('adopt')).toEqual([{ target: { harness: 'codex', name: 'code-review', kind: 'skill' } }]);

  await user.click(screen.getByRole('button', { name: 'Delete copy of notes from claude' }));
  confirm = await dialog('Delete the copy of notes?');
  expect(confirm.getByText(/This can't be undone\. It deletes the copy kept at/)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Delete copy' }));
  expect(await screen.findByText('No Conflicts')).toBeTruthy();
  // The confirmed button is gone with its entry, so the focus moves to the screen's heading.
  await waitFor(() => expect(document.activeElement).toBe(title));
  expect(screen.getByText("Every Harness has what this Machine's Draft says.")).toBeTruthy();
  expect(daemon.sent('discard_displaced')).toEqual([{ id: 'd-1' }]);

  await user.click(screen.getByRole('button', { name: 'Review Draft' }));
  await heading('Draft');
  // Straight to the adopted item, with its diff open.
  const adopted = await screen.findByRole('button', { name: 'Diff for skill:code-review' });
  await waitFor(() => expect(document.activeElement).toBe(adopted));
  expect(adopted.getAttribute('aria-expanded')).toBe('true');
});

it('asks for another look when the diff changes under an open dialog, which another resolved conflict leaves open', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.conflicts.unshift({ ...daemon.conflicts[0], name: 'deploy', items: ['skill:deploy'] });
  } });
  await heading('Conflicts');
  await waitFor(() => expect(screen.getAllByLabelText('Conflict diff')).toHaveLength(2));
  await user.click(screen.getByRole('button', { name: 'Use Draft version of code-review in codex' }));
  const confirm = await dialog('Use the Draft version of code-review in codex?');
  daemon.conflicts.shift();
  daemon.override('conflict_diff', () => Promise.resolve({ item: 'skill:code-review', diff: '@@ -1 +1 @@\n-Newer edit\n+Draft content\n' }));
  await notify('status');
  expect(await confirm.findByText('Content changed. Review required')).toBeTruthy();
  expect(isDisabled(confirm.getByRole('button', { name: 'Use Draft version' }))).toBe(true);
  await user.click(confirm.getByRole('button', { name: 'Review updated diff' }));
  expect(confirm.getByLabelText('Conflict diff').textContent).toContain('+Newer edit');
  daemon.override('overwrite', () => Promise.reject({ message: 'Permission denied' }));
  await user.click(confirm.getByRole('button', { name: 'Use Draft version' }));
  expect(await confirm.findByText('Harness version not replaced')).toBeTruthy();
});

it('keeps diffs closed when four or more entries need review, loading each on demand', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.conflicts.push(...['pdf', 'deploy'].map(name => ({ ...daemon.conflicts[0], name, items: [`skill:${name}`], detected_at: null })));
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-2', name: 'scratch' });
  } });
  await heading('Conflicts');
  const toggles = await screen.findAllByRole('button', { name: /^Show diff for / });
  expect(toggles).toHaveLength(5);
  expect(toggles[0].getAttribute('aria-expanded')).toBe('false');
  expect(daemon.sent('conflict_diff')).toEqual([]);
  await user.click(toggles[4]);
  expect(await screen.findByLabelText('Conflict diff')).toBeTruthy();
  expect(daemon.sent('conflict_diff')).toEqual([{ request: { id: 'd-2' } }]);
  expect(screen.getAllByText(/^Edited/)).toHaveLength(1);
});

it('marks recovered content by what it needs and offers to bring it back only where it can go', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-2', name: 'linked', reason: null, changed: true, adoptable: false, state: 'changed' });
  } });
  await heading('Conflicts');
  const [unchanged, kept] = await screen.findAllByRole('button', { name: /^Delete copy of / });
  expect(unchanged.getAttribute('aria-label')).toBe('Delete copy of notes from claude');
  expect(kept.getAttribute('aria-label')).toBe('Delete copy of linked from claude');
  expect(screen.getByText('Automatic copy')).toBeTruthy();
  expect(screen.getByText('sk1ll kept this when it replaced the file. It may be deleted automatically after 10 minutes.')).toBeTruthy();
  expect(screen.getByText('Needs a decision')).toBeTruthy();
  expect(screen.getByText(/can't tell which item this came from/)).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Bring back notes from claude' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Bring back linked from claude' })).toBeNull();
  // Its diff still loads: what it holds, with no Draft destination.
  expect((await screen.findAllByLabelText('Conflict diff')).length).toBeGreaterThan(0);
  expect(daemon.sent('conflict_diff')).toEqual(expect.arrayContaining([{ request: { id: 'd-2' } }]));
  await user.click(kept);
  await user.click((await dialog('Delete the copy of linked?')).getByRole('button', { name: 'Delete copy' }));
  await waitFor(() => expect(daemon.sent('discard_displaced')).toEqual([{ id: 'd-2' }]));
});

it('deletes only what the filters show, and only once the last copies are agreed to', async () => {
  const { daemon, user } = launch('recovery', { hash: '#/conflicts' });
  await heading('Conflicts');
  const only = await screen.findByRole('checkbox', { name: 'Only undecided' });
  // There is no way around the selection, which has the filters and the consent.
  expect(screen.queryByRole('button', { name: /^Delete all/ })).toBeNull();
  await user.click(only);
  await waitFor(() => expect(daemon.sent('recovery').at(-1)).toMatchObject({ query: { needs_user: true } }));
  await user.click(await screen.findByRole('checkbox', { name: 'Select all' }));
  await user.click(screen.getByRole('button', { name: 'Delete…' }));
  const confirm = await dialog(/^Delete \d+ cop/);
  const agree = await confirm.findByRole('checkbox', { name: /may be the only/ });
  expect(isDisabled(confirm.getByRole('button', { name: /^Delete \d/ }))).toBe(true);
  await user.click(agree);
  const shown = confirm.getAllByRole('listitem').length, before = daemon.recovered.length;
  await user.click(confirm.getByRole('button', { name: /^Delete \d/ }));
  await waitFor(() => expect(daemon.recovered).toHaveLength(before - shown));
  expect(daemon.recovered.length).toBeGreaterThan(0);
});

it('labels an edit the user replaced apart from content that needs them, and can still bring it back', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-3', name: 'AGENTS.md', reason: null, changed: true, overwritten: true, state: 'overwritten' });
  } });
  await heading('Conflicts');
  expect(await screen.findByText('Your replaced edit')).toBeTruthy();
  expect(screen.queryByText('Needs a decision')).toBeNull();
  expect(screen.getByText(/^You chose to replace or discard this edit\./)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Bring back AGENTS.md from claude' }));
  await user.click((await dialog('Bring AGENTS.md back into the Draft?')).getByRole('button', { name: 'Bring back into Draft' }));
  await waitFor(() => expect(daemon.sent('adopt_displaced')).toEqual([{ id: 'd-3' }]));
});

it('reads changed recovered content from a Daemon older than its state', async () => {
  launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-4', name: 'legacy', reason: null, changed: true, overwritten: undefined, state: undefined });
  } });
  await heading('Conflicts');
  expect(await screen.findByText('Needs a decision')).toBeTruthy();
  expect(screen.getByText('This may be the only copy of a change. Bring it back into the Draft, or delete it if you no longer need it.')).toBeTruthy();
});

it('reviews and overwrites just the Rule when a Skill in the same Harness shares its name', async () => {
  const { daemon, user } = launch('same-name-conflicts', { hash: '#/conflicts' });
  await heading('Conflicts');
  const rule = within((await screen.findByText('/home/dev/.codex/rules/code-review.md')).closest('[data-slot=card]')! as HTMLElement);
  expect((await rule.findByLabelText('Conflict diff')).textContent).toContain('+Harness rule');
  await user.click(rule.getByRole('button', { name: 'Use Draft version of code-review in codex' }));
  const confirm = await dialog('Use the Draft version of code-review in codex?');
  await user.click(confirm.getByRole('button', { name: 'Use Draft version' }));
  await waitFor(() => expect(screen.queryByText('/home/dev/.codex/rules/code-review.md')).toBeNull());
  expect(screen.getByText('/home/dev/.codex/skills/code-review')).toBeTruthy();
  expect(daemon.sent('overwrite')).toEqual([{ target: { harness: 'codex', name: 'code-review', kind: 'rule' } }]);
});

it('offers no Draft version where sk1ll would refuse to replace what it did not place', async () => {
  launch('linked', { hash: '#/conflicts', setup: daemon => { daemon.conflicts[0].overwritable = false; } });
  await heading('Conflicts');
  expect(await screen.findByText(/sk1ll didn't put this here, so it won't replace it\./)).toBeTruthy();
  expect(screen.queryByRole('button', { name: /^(Use Draft version|Keep Harness version)/ })).toBeNull();
});

it('names the step in the app where the Daemon names a command', async () => {
  launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.override('conflicts', () => Promise.reject({ message: 'a pull stopped half-way and has to finish first: restore what blocks it (copy edits you want to keep aside first), then run `sk1ll pull`' }));
  } });
  expect(await screen.findByText('a pull stopped half-way and has to finish first: discard the changes that block it on the Draft screen (copy edits you want to keep aside first), then finish the update there')).toBeTruthy();
});
