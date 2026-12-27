// Resolving what a Harness edit or a replaced file left: Harness conflicts and recovered content.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { dialog, heading, isDisabled, launch, nav, notify } from './harness';

it('resolves a Harness conflict from the Library banner and discards recovered content only after confirming', async () => {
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
  expect(screen.getByText('+ Harness edit (Adopt keeps this)')).toBeTruthy();
  expect(screen.getByText('− Draft (Overwrite keeps this)')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Show diff for notes in claude' }));
  expect(await screen.findByText('+ Recovered content (Adopt keeps this)')).toBeTruthy();
  expect(screen.getAllByText(/^Edited/)).toHaveLength(1);
  expect(screen.getByText('/home/dev/.local/share/sk1ll/recovered/d-1')).toBeTruthy();
  expect(document.querySelector('time')?.getAttribute('tabindex')).toBe('0');
  await waitFor(() => expect(daemon.sent('conflict_diff')).toEqual(expect.arrayContaining([{ request: { harness: 'codex', name: 'code-review', kind: 'skill' } }, { request: { id: 'd-1' } }])));

  await user.click(screen.getByRole('button', { name: 'Overwrite code-review in codex' }));
  let confirm = await dialog('Overwrite code-review in codex?');
  expect(confirm.getByText('/home/dev/.codex/skills/code-review')).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Cancel' }));
  expect(daemon.sent('overwrite')).toEqual([]);

  await user.click(screen.getByRole('button', { name: 'Adopt code-review from codex' }));
  confirm = await dialog('Adopt code-review into the Draft?');
  await user.click(confirm.getByRole('button', { name: 'Adopt into Draft' }));
  expect(await screen.findByText('code-review is in the Draft')).toBeTruthy();
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Harness conflicts' })).toBeNull());
  expect(daemon.sent('adopt')).toEqual([{ target: { harness: 'codex', name: 'code-review', kind: 'skill' } }]);

  await user.click(screen.getByRole('button', { name: 'Discard notes in claude' }));
  confirm = await dialog('Discard notes in claude?');
  expect(confirm.getByText(/Permanently remove recovered content for notes/)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Discard' }));
  expect(await screen.findByText('No Conflicts')).toBeTruthy();
  // The confirmed button is gone with its entry, so the focus moves to the screen's heading.
  await waitFor(() => expect(document.activeElement).toBe(title));
  expect(screen.getByText("Every Harness matches this Machine's Draft.")).toBeTruthy();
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
  await user.click(screen.getByRole('button', { name: 'Overwrite code-review in codex' }));
  const confirm = await dialog('Overwrite code-review in codex?');
  daemon.conflicts.shift();
  daemon.override('conflict_diff', () => Promise.resolve({ item: 'skill:code-review', diff: '@@ -1 +1 @@\n-Newer edit\n+Draft content\n' }));
  await notify('status');
  expect(await confirm.findByText('Content changed. Review required')).toBeTruthy();
  expect(isDisabled(confirm.getByRole('button', { name: 'Overwrite' }))).toBe(true);
  await user.click(confirm.getByRole('button', { name: 'Review updated diff' }));
  expect(confirm.getByLabelText('Conflict diff').textContent).toContain('+Newer edit');
  daemon.override('overwrite', () => Promise.reject({ message: 'Permission denied' }));
  await user.click(confirm.getByRole('button', { name: 'Overwrite' }));
  expect(await confirm.findByText('Overwrite failed')).toBeTruthy();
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

it('marks recovered content changed or unchanged and offers Adopt only where it can go', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-2', name: 'linked', reason: null, changed: true, adoptable: false, state: 'changed' });
  } });
  await heading('Conflicts');
  const [unchanged, kept] = await screen.findAllByRole('button', { name: /^Discard .+ in / });
  expect(unchanged.getAttribute('aria-label')).toBe('Discard notes in claude');
  expect(kept.getAttribute('aria-label')).toBe('Discard linked in claude');
  expect(screen.getByText('Unchanged')).toBeTruthy();
  expect(screen.getByText('Unchanged since sk1ll set it aside. A routine copy is removed on its own after a while.')).toBeTruthy();
  expect(screen.getByText('Changed')).toBeTruthy();
  expect(screen.getByText(/can't tell which item this came from/)).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Adopt notes from claude' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Adopt linked from claude' })).toBeNull();
  // Its diff still loads: what it holds, with no Draft destination.
  expect((await screen.findAllByLabelText('Conflict diff')).length).toBeGreaterThan(0);
  expect(daemon.sent('conflict_diff')).toEqual(expect.arrayContaining([{ request: { id: 'd-2' } }]));
  await user.click(kept);
  await user.click((await dialog('Discard linked in claude?')).getByRole('button', { name: 'Discard' }));
  await waitFor(() => expect(daemon.sent('discard_displaced')).toEqual([{ id: 'd-2' }]));
});

it('discards all the recovered content that was listed, and nothing that arrived since', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-2', name: 'mine', reason: null, changed: true, state: 'changed' });
  } });
  await heading('Conflicts');
  await user.click(await screen.findByRole('button', { name: 'Discard all recovered content' }));
  const confirm = await dialog('Discard 2 recovered entries?');
  expect(confirm.getByText('1 entry holds a change no other copy may have.')).toBeTruthy();
  daemon.recovered.push({ ...daemon.recovered[0], id: 'd-3', name: 'later' });
  await notify('status');
  await screen.findByText('later');
  await user.click(confirm.getByRole('button', { name: 'Discard all' }));
  await waitFor(() => expect(screen.queryByText('mine')).toBeNull());
  expect(daemon.sent('discard_recovered')).toEqual([{ request: { ids: ['d-1', 'd-2'] } }]);
  expect(screen.getByText('later')).toBeTruthy();
  // With one entry left, its own Discard is enough.
  expect(screen.queryByRole('button', { name: 'Discard all recovered content' })).toBeNull();
});

it('labels an edit the user overwrote apart from content that needs them, and keeps it adoptable', async () => {
  const { daemon, user } = launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-3', name: 'AGENTS.md', reason: null, changed: true, overwritten: true, state: 'overwritten' });
  } });
  await heading('Conflicts');
  expect(await screen.findByText('Overwritten')).toBeTruthy();
  expect(screen.queryByText('Changed')).toBeNull();
  expect(screen.getByText(/^Overwritten: your edit is kept here\./)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Adopt AGENTS.md from claude' }));
  await user.click((await dialog('Adopt AGENTS.md into the Draft?')).getByRole('button', { name: 'Adopt into Draft' }));
  await waitFor(() => expect(daemon.sent('adopt_displaced')).toEqual([{ id: 'd-3' }]));
});

it('reads changed recovered content from a Daemon older than its state', async () => {
  launch('linked', { hash: '#/conflicts', setup: daemon => {
    daemon.recovered.push({ ...daemon.recovered[0], id: 'd-4', name: 'legacy', reason: null, changed: true, overwritten: undefined, state: undefined });
  } });
  await heading('Conflicts');
  expect(await screen.findByText('Changed')).toBeTruthy();
  expect(screen.getByText('It holds a change no other copy may have. Adopt it, or Discard it once you no longer need it.')).toBeTruthy();
});

it('reviews and overwrites just the Rule when a Skill in the same Harness shares its name', async () => {
  const { daemon, user } = launch('same-name-conflicts', { hash: '#/conflicts' });
  await heading('Conflicts');
  const rule = within((await screen.findByText('/home/dev/.codex/rules/code-review.md')).closest('[data-slot=card]')! as HTMLElement);
  expect((await rule.findByLabelText('Conflict diff')).textContent).toContain('+Harness rule');
  await user.click(rule.getByRole('button', { name: 'Overwrite code-review in codex' }));
  const confirm = await dialog('Overwrite code-review in codex?');
  await user.click(confirm.getByRole('button', { name: 'Overwrite' }));
  await waitFor(() => expect(screen.queryByText('/home/dev/.codex/rules/code-review.md')).toBeNull());
  expect(screen.getByText('/home/dev/.codex/skills/code-review')).toBeTruthy();
  expect(daemon.sent('overwrite')).toEqual([{ target: { harness: 'codex', name: 'code-review', kind: 'rule' } }]);
});
