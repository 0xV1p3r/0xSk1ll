// The Library's favorites, pins, filters and saved searches, which are this Machine's own, and changing several items at once.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { checked, dialog, heading, isDisabled, launch, notify } from './harness';
import { inOrder, passes, noFilters, placementOf, type Reported } from '../library';
import type { ContentEntry, LibraryPlacement } from '../types';

const both = ['claude', 'codex'];
it.each<[string, string[], Reported, LibraryPlacement]>([
  ['on nowhere', [], { stale: false, complete: true, placedIn: [] }, 'unassigned'],
  ['on nowhere, and nothing else is known', [], { stale: true, complete: false }, 'unassigned'],
  ['in every Harness it is on in', both, { stale: false, complete: true, placedIn: [...both, 'gemini'] }, 'placed'],
  ['missing from one of them', both, { stale: false, complete: true, placedIn: ['claude'] }, 'unplaced'],
  ['missing from all of them', both, { stale: false, complete: true, placedIn: [] }, 'unplaced'],
  ['not in the report', both, { stale: false, complete: true }, 'unknown'],
  ['missing, by an incomplete inventory', both, { stale: false, complete: false, placedIn: [] }, 'unknown'],
  ['missing, by the report from before a sync failed', both, { stale: true, complete: true, placedIn: [] }, 'unknown'],
  ['placed, by the report from before a sync failed', both, { stale: true, complete: true, placedIn: both }, 'unknown'],
])('tells where an item is: %s', (_, on, reported, expected) => { expect(placementOf(on, reported)).toBe(expected); });

it('keeps an unknown last change apart from an old one, in the order and in the filter', () => {
  const entry = (name: string): ContentEntry => ({ name, item: `skill:${name}`, id: name, type: 'personal', description: null, draft: null, in_baseline: true, path: null, enabled_harnesses: [], clashes_with_repo: false, tags: [], variants: [] });
  const entries = ['old', 'unknown', 'new', 'pinned'].map(entry);
  const changed = new Map(([['old', 100], ['unknown', null], ['new', 900000], ['pinned', 5]] as const).map(([name, at]) => [`skill:${name}`, { item: `skill:${name}`, id: name, at, source: at === null ? 'unknown' as const : 'commit' as const }]));
  const order = (descending: boolean) => inOrder(entries, { column: 'changed', descending }, ['gone', 'pinned'], changed).map(value => value.name);
  expect(order(true)).toEqual(['pinned', 'new', 'old', 'unknown']);
  expect(order(false)).toEqual(['pinned', 'old', 'new', 'unknown']);
  const facts = { marks: { favorites: [], pins: [] }, placements: new Map(), changed, now: 900100 };
  expect(entries.filter(value => passes(value, { ...noFilters, days: 1 }, facts)).map(value => value.name)).toEqual(['new']);
});

const search = 'Search names, descriptions, tags and file contents';
const names = () => within(screen.getByRole('table', { name: 'Skills and Rules' })).getAllByRole('row', { name: /^View / }).map(row => row.getAttribute('aria-label')!.split(',')[0].split(' ').at(-1));
const row = (name: string) => screen.getByRole('row', { name: new RegExp(`^View \\w+ ${name}(,|$)`) });
const bar = () => within(screen.getByRole('group', { name: 'Selected items' }));
async function library(scenario = 'linked', setup?: Parameters<typeof launch>[1]) {
  const launched = launch(scenario, { hash: '#/library', ...setup });
  await heading('Library');
  await screen.findByRole('table', { name: 'Skills and Rules' });
  const { user } = launched;
  const filter = async (...choices: string[]) => {
    await user.click(screen.getByRole('button', { name: 'Filters' }));
    const menu = within(await screen.findByRole('menu'));
    for (const choice of choices) await user.click(menu.getByText(choice));
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());
  };
  return { ...launched, filter };
}

it('stars and pins from the row and the details, orders the pins, and follows other windows', async () => {
  const { daemon, user } = await library();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pin style' }).hasAttribute('aria-disabled')).toBe(false));
  await user.click(screen.getByRole('button', { name: 'Pin style' }));
  await waitFor(() => expect(names()[0]).toBe('style'));
  await user.click(screen.getByRole('button', { name: 'Favorite pdf' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Favorite pdf', pressed: true })).toBeTruthy());
  expect(daemon.sent('edit_library')).toEqual([{ request: { pin: ['id-style'] } }, { request: { favorite: ['id-pdf'] } }]);
  // Nothing was opened by it.
  expect(screen.queryByRole('dialog')).toBeNull();

  // Pins keep their order whatever the sort is, and an ID without an item takes no step.
  daemon.library.marks.pins = ['id-style', 'id-gone', 'id-deploy'];
  await notify('library');
  await waitFor(() => expect(names().slice(0, 2)).toEqual(['style', 'deploy']));
  await user.click(screen.getByRole('button', { name: 'Name' }));
  expect(names().slice(0, 3)).toEqual(['style', 'deploy', 'security']);
  row('deploy').focus();
  await user.keyboard('{Alt>}{ArrowUp}{/Alt}');
  await waitFor(() => expect(names().slice(0, 2)).toEqual(['deploy', 'style']));
  await user.click(row('deploy'));
  const detail = await dialog('deploy');
  expect(detail.queryByRole('button', { name: 'Move pin up' })).toBeNull();
  await user.click(detail.getByRole('button', { name: 'Move pin down' }));
  await waitFor(() => expect(daemon.library.marks.pins).toEqual(['id-style', 'id-deploy', 'id-gone']));
  expect(detail.getByText(/^Changed/).textContent).toMatch(/3 days ago.*committed/);
  await user.click(await detail.findByRole('button', { name: 'Pinned' }));
  await waitFor(() => expect(daemon.library.marks.pins).toEqual(['id-style', 'id-gone']));

  daemon.override('edit_library', () => Promise.reject({ status: 500, message: 'the disk is full' }));
  await user.click(detail.getByRole('button', { name: 'Favorite' }));
  expect(await screen.findByText('Favorites and pins not changed')).toBeTruthy();
  expect(detail.getByRole('button', { name: 'Favorite', pressed: false })).toBeTruthy();
});

it('sorts by the last change, and filters by marks, state and time', async () => {
  const { daemon, user, filter } = await library('marks', { setup: d => {
    d.status.report.items.find(item => item.id === 'id-deploy')!.placed_in = ['claude'];
    d.status.report.items.find(item => item.id === 'id-style')!.placed_in = undefined;
  } });
  await user.click(screen.getByRole('button', { name: 'Changed' }));
  // Pinned first; those without a time last.
  await waitFor(() => expect(names()).toEqual(['style', 'deploy', 'release-notes', 'code-review', 'pdf', 'notes', 'security']));
  expect(within(row('security')).getByText('Unknown')).toBeTruthy();
  await filter('Favorites');
  expect(names()).toEqual(['deploy', 'pdf']);
  await user.click(screen.getByRole('button', { name: 'Remove filter Favorites' }));
  await filter('Has errors');
  await waitFor(() => expect(names()).toEqual(['code-review']));
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  await filter('In the last 7 days');
  expect(names()).toEqual(['style', 'deploy', 'release-notes']);
  expect(screen.getByText(/^2 more items aren't listed here, because it isn't known when/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  await user.selectOptions(screen.getByLabelText('Collection'), 'Review');
  expect(names()).toEqual(['code-review']);
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));

  // What isn't known is never listed as absent.
  await filter('On but not placed');
  expect(names()).toContain('deploy');
  expect(names()).not.toContain('style');
  await user.click(screen.getByRole('button', { name: /^Show (it|them)$/ }));
  expect(names()).toContain('style');
  expect(names()).not.toContain('deploy');
  daemon.library.syncError = 'codex is locked';
  await notify('status');
  await waitFor(() => expect(names()).toContain('deploy'));
  expect(screen.getByText(/^The last sync failed, so it is unknown where items are now: codex is locked/)).toBeTruthy();
});

it('saves a search, replaces one only when told to, runs it, and deletes it', async () => {
  const { daemon, user, filter } = await library('marks');
  const choose = async (item: string | RegExp) => {
    await user.click(screen.getByRole('button', { name: 'Saved searches' }));
    await user.click(await screen.findByRole('menuitem', { name: item }));
  };
  await user.type(screen.getByLabelText(search), 'container');
  await user.selectOptions(screen.getByLabelText('Type'), 'personal');
  await filter('Favorites');
  await choose('Save this search…');
  const form = await dialog('Save this search');
  await user.type(form.getByLabelText('Name'), 'BROKEN skills');
  expect(form.getByText(/^It finds: Personal, Has errors\./)).toBeTruthy();
  await user.clear(form.getByLabelText('Name'));
  await user.type(form.getByLabelText('Name'), 'Shipping{Enter}');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(daemon.sent('save_search')).toEqual([{ request: { replace: false, search: { name: 'Shipping', search: 'container', filters: { type: 'personal', favorite: true } } } }]);

  await choose(/^Broken Skills/);
  expect((screen.getByLabelText(search) as HTMLInputElement).value).toBe('');
  await waitFor(() => expect(names()).toEqual(['code-review']));
  await choose(/^Shipping/);
  await waitFor(() => expect(names()).toEqual(['deploy']));

  // A tag that is gone is said, not left out silently.
  for (const entry of daemon.content) entry.tags = entry.tags.filter(tag => tag !== 'quality');
  await notify('draft');
  await waitFor(() => expect(within(screen.getByLabelText('Tag')).queryByText('quality')).toBeNull());
  await choose(/^Recent reviews/);
  expect(await screen.findByText('Recent reviews finds more than it did')).toBeTruthy();

  await choose('Delete saved searches…');
  const manage = await dialog('Delete saved searches');
  await user.click(manage.getByRole('button', { name: 'Delete Shipping' }));
  await waitFor(() => expect(manage.queryByText('Shipping')).toBeNull());
  expect(daemon.sent('delete_search')).toEqual([{ name: 'Shipping' }]);
});

it('selects with the mouse and the keyboard, and keeps the selection across refreshes until an item leaves', async () => {
  const { daemon, user } = await library();
  const box = (name: string) => screen.getByRole('checkbox', { name: `Select ${name}` });
  expect(isDisabled(box('notes'))).toBe(true);
  await user.click(box('code-review'));
  expect(screen.queryByRole('dialog')).toBeNull();
  // In order: code-review, deploy, notes, pdf, release-notes, security, style.
  await user.keyboard('{Shift>}');
  await user.click(box('pdf'));
  await user.keyboard('{/Shift}');
  expect(bar().getByText('3 selected')).toBeTruthy();
  row('security').focus();
  await user.keyboard('x');
  await user.keyboard('{Shift>}{ArrowDown}{/Shift}');
  expect(document.activeElement).toBe(row('style'));
  expect(bar().getByText('5 selected')).toBeTruthy();
  await user.keyboard('{ArrowUp}x');
  expect(bar().getByText('4 selected')).toBeTruthy();

  daemon.content.splice(daemon.content.findIndex(entry => entry.name === 'pdf'), 1);
  const renamed = daemon.content.find(entry => entry.name === 'deploy')!;
  Object.assign(renamed, { name: 'ship', item: 'skill:ship' });
  await notify('draft');
  await waitFor(() => expect(bar().getByText('3 selected')).toBeTruthy());
  expect(checked(box('ship'))).toBe(true);
  row('style').focus();
  await user.keyboard('{Control>}a{/Control}');
  expect(checked(screen.getByRole('checkbox', { name: 'Select all items shown' }))).toBe(true);
  expect(bar().getByText('5 selected')).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('group', { name: 'Selected items' })).toBeNull();
});

it('edits the tags of the selected items that are shown, and says what became of each', async () => {
  const { daemon, user } = await library();
  for (const name of ['code-review', 'deploy', 'style']) await user.click(screen.getByRole('checkbox', { name: `Select ${name}` }));
  await user.selectOptions(screen.getByLabelText('Type'), 'personal');
  expect(bar().getByText(/^1 of them is hidden by the search or filters and won't be changed/)).toBeTruthy();
  await user.click(bar().getByRole('button', { name: 'Edit tags…' }));
  const form = await dialog('Edit tags of 2 items');
  await user.type(form.getByLabelText('Add to all of them'), 'Shared,tag');
  expect(form.getByText(/can't contain a comma/)).toBeTruthy();
  expect(isDisabled(form.getByRole('button', { name: 'Save tags' }))).toBe(true);
  await user.clear(form.getByLabelText('Add to all of them'));
  await user.type(form.getByLabelText('Add to all of them'), 'docker');
  await user.click(form.getByRole('button', { name: 'Remove tag ops, on 1 of 2' }));
  daemon.override('edit_tags_of_many', () => Promise.reject({ status: 409, message: 'an update is unfinished' }));
  await user.click(form.getByRole('button', { name: 'Save tags' }));
  expect(await form.findByText('No tags changed')).toBeTruthy();
  daemon.restore('edit_tags_of_many');
  await user.click(form.getByRole('button', { name: 'Save tags' }));
  expect(await screen.findByText('Tags changed on 2 items')).toBeTruthy();
  expect(daemon.sent('edit_tags_of_many').at(-1)).toEqual({ request: { items: ['skill:code-review', 'skill:deploy'], add: ['docker'], remove: ['ops'] } });
  expect(daemon.content.find(entry => entry.name === 'deploy')!.tags).toEqual(['docker']);
  expect(daemon.content.find(entry => entry.name === 'style')!.tags).toEqual(['quality']);
  await user.click(bar().getByRole('button', { name: 'Show all' }));
  await waitFor(() => expect(bar().queryByText(/hidden by/)).toBeNull());
  expect(bar().getByText('3 selected')).toBeTruthy();
});

it('adds the selected items to a collection and takes them out, by what the Daemon answers', async () => {
  const { daemon, user } = await library('marks');
  for (const name of ['code-review', 'deploy', 'pdf']) await user.click(screen.getByRole('checkbox', { name: `Select ${name}` }));
  const open = async () => { await user.click(bar().getByRole('button', { name: 'Collection…' })); return dialog('Add to or remove from a collection'); };
  let form = await open();
  expect(form.getByText('In Release: deploy. Not in it: code-review, pdf.')).toBeTruthy();
  await user.click(form.getByRole('button', { name: 'Add 2' }));
  expect(await screen.findByText('2 items added to Release')).toBeTruthy();
  expect(screen.getByText('1 item was in it already.')).toBeTruthy();
  expect(daemon.sent('edit_collection')).toEqual([{ request: { id: 'col-release', add: ['skill:code-review', 'skill:pdf'] } }]);

  form = await open();
  expect(form.getByText('All of them are in Release.')).toBeTruthy();
  // What needs the items that leave is asked first.
  daemon.override('impact', () => ({ harnesses: [{ harness: 'claude', on: [], off: ['skill:pdf'], unmet: [{ item: 'skill:deploy', needs: 'skill:pdf', via: [], why: 'off' }] }], required_by: ['skill:deploy'], problem: null }));
  await user.click(form.getByRole('button', { name: 'Remove 3' }));
  await user.click((await dialog('Change the members of Release?')).getByRole('button', { name: 'Cancel' }));
  expect(daemon.sent('edit_collection')).toHaveLength(1);
  daemon.restore('impact');
  // An answer that still holds one of them is not reported as done.
  daemon.override('edit_collection', () => ({ id: 'col-release', name: 'Release', description: null, items: [{ id: 'id-pdf', item: 'skill:pdf' }] }));
  await user.click(form.getByRole('button', { name: 'Remove 3' }));
  expect(await screen.findByText('2 items removed from Release')).toBeTruthy();
  expect(screen.getByText('Not removed from it: pdf.')).toBeTruthy();
});

it('shows a mark at once, takes the second click of a double-click for nothing, and puts a refused one back', async () => {
  const { daemon, user } = await library();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pin style' }).hasAttribute('aria-disabled')).toBe(false));
  const answers: (() => void)[] = [];
  daemon.override('edit_library', () => new Promise((_, reject) => { answers.push(() => reject({ message: 'the disk is full' })); }));
  await user.dblClick(screen.getByRole('button', { name: 'Favorite pdf' }));
  expect(screen.getByRole('button', { name: 'Favorite pdf', pressed: true })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Pin style' }));
  expect(names()[0]).toBe('style');
  await waitFor(() => expect(answers).toHaveLength(1));
  answers[0]();
  // One after the other, so an answer never holds less than what shows.
  await waitFor(() => expect(answers).toHaveLength(2));
  expect(screen.getByRole('button', { name: 'Favorite pdf', pressed: false })).toBeTruthy();
  expect(names()[0]).toBe('style');
  answers[1]();
  await waitFor(() => expect(names()[0]).not.toBe('style'));
  expect(daemon.sent('edit_library')).toEqual([{ request: { favorite: ['id-pdf'] } }, { request: { pin: ['id-style'] } }]);
  expect(screen.queryByRole('dialog', { name: /style|pdf|deploy/ })).toBeNull();
});

it('waits for the pins before it shows the rows, and has them at once on the next visit', async () => {
  let answer = () => {};
  const { daemon, user } = launch('linked', { hash: '#/library', setup: daemon => {
    daemon.library.marks.pins = ['id-style'];
    daemon.override('library', () => new Promise(resolve => { answer = () => { daemon.restore('library'); resolve(import('@tauri-apps/api/core').then(({ invoke }) => invoke('library'))); }; }));
  } });
  await screen.findByRole('searchbox', { name: search });
  await waitFor(() => expect(daemon.sent('lint').length).toBeGreaterThan(0));
  expect(screen.queryByRole('table', { name: 'Skills and Rules' })).toBeNull();
  answer();
  await screen.findByRole('table', { name: 'Skills and Rules' });
  expect(names()[0]).toBe('style');
  daemon.override('library', () => new Promise(() => {}));
  await user.click(screen.getByRole('button', { name: 'Draft' }));
  await heading('Draft');
  await user.click(screen.getByRole('button', { name: 'Library' }));
  await heading('Library');
  expect(names()[0]).toBe('style');
});

it('keeps the row keys after a click on a checkbox, and goes between the search and the rows', async () => {
  const { user } = await library();
  await user.click(within(row('deploy')).getByRole('checkbox'));
  await user.keyboard('{Shift>}{ArrowUp}{/Shift}');
  expect(bar().getByText('2 selected')).toBeTruthy();
  within(row('deploy')).getByRole('checkbox').focus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('group', { name: 'Selected items' })).toBeNull();
  screen.getAllByRole('row', { name: /^View / })[0].focus();
  await user.keyboard('{ArrowUp}');
  expect(document.activeElement).toBe(screen.getByRole('searchbox', { name: search }));
  await user.keyboard('deploy{Enter}');
  await dialog('deploy');
});
