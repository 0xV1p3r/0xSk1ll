// What the Library knows about its items: file contents, tags, diagnostics and where each one is used.
import { expect, it, vi } from 'vitest';
import { act, screen, waitFor, within } from '@testing-library/react';
import type { UserEvent } from '@testing-library/user-event';
import type { MockDaemon } from '../dev/mock';
import type { SearchResults } from '../types';
import { dialog, heading, isDisabled, launch, nav, notify } from './harness';

const searchBox = () => screen.getByRole('searchbox', { name: 'Search names, descriptions, tags and file contents' }) as HTMLInputElement;
const names = () => screen.queryAllByRole('row', { name: /^View / }).map(row => /^View \w+ ([\w-]+)/.exec(row.getAttribute('aria-label')!)![1]);
const select = (name: string) => screen.getByRole('combobox', { name }) as HTMLSelectElement;
async function library(options: Parameters<typeof launch>[1] = {}, scenario = 'fleet') {
  const app = launch(scenario, { hash: '#/library', ...options });
  await screen.findByRole('table', { name: 'Skills' });
  return app;
}
async function openItem(user: UserEvent, name: string) {
  await user.click(await screen.findByRole('row', { name: new RegExp(`^View \\w+ ${name}`) }));
  return dialog(name);
}
const oneMatch = (item: string, text: string): SearchResults => ({ truncated: false, items: [{ item, matches: [{ path: 'SKILL.md', line: 3, text }], more: 0 }] });

it('finds text inside files, highlights it and opens the file it is in', async () => {
  const { daemon, user } = await library();
  await user.type(searchBox(), 'PULL request');
  // The descriptions match at once, the files a moment later.
  expect(names()).toEqual(['release-notes']);
  const found = await screen.findByRole('row', { name: 'Matches in release-notes' });
  expect(within(found).getByText(/^Group changes/).querySelectorAll('mark')).toHaveLength(2);
  expect([...found.querySelectorAll('mark')].map(mark => mark.textContent)).toEqual(['pull', 'request']);
  expect(names()).toEqual(['notes', 'release-notes']);
  expect(daemon.sent('search_skills')).toEqual([{ query: { q: 'PULL request' } }]);
  // An Unmanaged skill opens at the variant that matched.
  await user.click(within(screen.getByRole('row', { name: 'Matches in notes' })).getByRole('button', { name: /codex$/ }));
  const notes = await dialog('notes');
  expect((notes.getByLabelText('Harness location and variant') as HTMLSelectElement).value).toBe('sha256:two:codex');
  await user.keyboard('{Escape}');

  daemon.override('search_skills', () => ({ truncated: true, items: [{ item: 'skill:deploy', more: 4, matches: [
    { path: 'references/example.md', line: null, text: 'references/example.md' }, ...[4, 5, 6].map(line => ({ path: 'SKILL.md', line, text: `<b>example</b> ${line}` }))] }] }));
  await user.clear(searchBox());
  await user.type(searchBox(), 'example');
  const deploy = within(await screen.findByRole('row', { name: 'Matches in deploy' }));
  expect(deploy.getAllByRole('button')).toHaveLength(3);
  expect(deploy.getByText('5 more')).toBeTruthy();
  expect(deploy.getByRole('button', { name: 'SKILL.md:4 <b>example</b> 4' })).toBeTruthy();
  expect(screen.getByText(/^The search stopped at its limit/)).toBeTruthy();
  await user.click(deploy.getByRole('button', { name: 'references/example.md' }));
  const detail = await dialog('deploy');
  expect(await detail.findByRole('heading', { name: 'references/example.md' })).toBeTruthy();
});

it('goes to the line of a match or finding, rendered, raw and while editing', async () => {
  const text = ['---', 'name: deploy', 'description: Ship it', '---', '# Deploy', '', 'First', 'second needle', '', '- one', '- two needle', '', '```sh', 'a', 'b needle', '```', '', '    indented', '    needle'].join('\n');
  const scrolled: (string | null)[] = [];
  Element.prototype.scrollIntoView = function () { scrolled.push(this.textContent); };
  try {
    const { daemon, user } = await library();
    daemon.override('skill_file', args => ({ path: (args.query as { path: string }).path, text, fingerprint: 'f', binary: false, too_large: false, size: text.length }));
    daemon.override('search_skills', () => ({ truncated: false, items: [{ item: 'skill:deploy', more: 0, matches: [{ path: 'SKILL.md', line: 15, text: 'b needle' }] }] }));
    const finding = (line: number) => ({ code: 'x', severity: 'error', uncertain: false, item: 'skill:deploy', path: 'personal/deploy/SKILL.md', line, message: `At ${line}.`, action: 'Fix.' });
    daemon.override('lint', () => ({ checked: 1, findings: [3, 5, 8, 9, 11, 13, 19].map(finding) }));
    await notify('draft');
    await user.type(searchBox(), 'needle');
    await user.click(await screen.findByRole('button', { name: 'SKILL.md:15 b needle' }));
    const detail = await dialog('deploy');
    const marked = () => [...document.querySelectorAll('[data-target-line]')].map(element => element.textContent);
    await waitFor(() => expect(marked()).toEqual(['b needle']));
    expect(scrolled).toEqual(['b needle']);
    const findings = within(await detail.findByRole('list', { name: 'Diagnostics' }));
    const go = (line: number) => user.click(findings.getByRole('button', { name: `Open SKILL.md:${line}` }));
    // Line 9 is blank, and 13 is a fence.
    for (const [line, shown] of [[3, /Ship it/], [5, /^Deploy$/], [8, /^First\s+second needle$/], [9, /^First/], [11, /^two needle$/], [13, /^a\s+b needle\s*$/], [19, /^needle$/]] as const) {
      scrolled.length = 0;
      await go(line);
      expect(marked()).toEqual([expect.stringMatching(shown)]);
      expect(scrolled).toEqual(marked());
    }
    // The same one again scrolls back to it, and the raw text has the exact line.
    await go(19);
    expect(scrolled).toHaveLength(2);
    await go(8);
    await user.click(detail.getByRole('button', { name: 'Raw' }));
    expect(marked()).toEqual(['second needle']);
    expect(scrolled.at(-1)).toBe('second needle');
    await user.click(detail.getByRole('button', { name: 'Edit' }));
    const input = detail.getByRole('textbox', { name: 'SKILL.md' }) as HTMLTextAreaElement;
    expect(input.selectionStart).toBe(text.indexOf('second'));
    await go(11);
    await waitFor(() => expect(document.activeElement).toBe(input));
    expect([input.selectionStart, input.selectionEnd]).toEqual([text.indexOf('- two'), text.indexOf('- two')]);
    await user.click(detail.getByRole('button', { name: 'Cancel' }));
    // A comment isn't rendered, so the raw text shows it.
    await user.click(detail.getByRole('button', { name: 'Rendered' }));
    daemon.override('skill_file', args => ({ path: (args.query as { path: string }).path, text: text.replace('second needle', '\n<!-- hidden -->\n'), fingerprint: 'g', binary: false, too_large: false, size: 1 }));
    await notify('draft');
    await waitFor(() => expect(detail.queryByText(/second needle/)).toBeNull());
    await go(9);
    await waitFor(() => expect(marked()).toEqual(['<!-- hidden -->']));
    // Another file has no such line.
    await user.click(detail.getByRole('button', { name: 'example.md' }));
    await detail.findByRole('heading', { name: 'references/example.md' });
    expect(marked()).toEqual([]);
  } finally { Reflect.deleteProperty(Element.prototype, 'scrollIntoView'); }
});

it('never shows matches of another query, however late they arrive, and keeps name matches when the search fails', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user } = await library();
  const answers = new Map<string, (results: SearchResults) => void>();
  daemon.override('search_skills', args => new Promise(resolve => { answers.set((args.query as { q: string }).q, resolve); }));
  const settle = () => act(() => vi.advanceTimersByTimeAsync(300));
  await user.type(searchBox(), 'p'); await settle();
  expect(daemon.sent('search_skills')).toEqual([]);
  await user.type(searchBox(), 'df'); await settle();
  await user.type(searchBox(), 'z'); await settle();
  expect([...answers.keys()]).toEqual(['pdf', 'pdfz']);
  expect(screen.getByText('No names match. Searching file contents…')).toBeTruthy();
  await act(async () => answers.get('pdfz')!(oneMatch('skill:deploy', 'pdfz')));
  await screen.findByRole('row', { name: 'Matches in deploy' });
  await act(async () => answers.get('pdf')!(oneMatch('rule:style', 'one pdf')));
  await settle();
  expect(names()).toEqual(['deploy']);
  // Going on typing drops them at once.
  await user.type(searchBox(), '{Backspace}');
  expect(names()).toEqual(['pdf']);
  expect(screen.queryByRole('row', { name: /^Matches in/ })).toBeNull();
  daemon.override('search_skills', () => Promise.reject({ message: 'Index is locked.' }));
  await user.clear(searchBox()); await user.type(searchBox(), 'deploy'); await settle();
  expect(await screen.findByText(/Could not search file contents: Index is locked\./)).toBeTruthy();
  expect(names()).toEqual(['deploy']);
  daemon.restore('search_skills');
  await user.click(screen.getByRole('button', { name: 'Retry' })); await settle();
  await waitFor(() => expect(screen.queryByText(/Could not search file contents/)).toBeNull());
});

it('combines the filters, keeps them for the next visit and clears them together', async () => {
  const { daemon, user } = await library();
  await user.selectOptions(select('Tag'), 'git');
  expect(names()).toEqual(['code-review', 'release-notes']);
  await user.click(await screen.findByRole('button', { name: 'Has diagnostics' }));
  await user.selectOptions(select('Type'), 'personal');
  await user.type(searchBox(), 'merged');
  expect(names()).toEqual(['release-notes']);
  await user.selectOptions(select('Type'), 'rule');
  expect(await screen.findByText('No matching Skills or Rules')).toBeTruthy();
  await user.click(nav().getByRole('button', { name: 'Imports' }));
  await heading('Imports');
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await user.click(await screen.findByRole('button', { name: 'Clear search and filters' }));
  expect(names()).toHaveLength(7);
  expect([searchBox().value, select('Type').value, select('Tag').value]).toEqual(['', 'all', '']);
  expect(document.activeElement).toBe(searchBox());

  // Enabled in it, or found in it for an Unmanaged skill.
  await user.selectOptions(select('Harness'), 'claude');
  expect(names()).toEqual(['code-review', 'notes', 'pdf', 'release-notes', 'style']);
  await user.selectOptions(select('Tag'), 'documents');
  expect(names()).toEqual(['pdf']);
  // Nobody is left behind a tag that is gone.
  daemon.content.find(entry => entry.name === 'pdf')!.tags = [];
  await notify('draft');
  await waitFor(() => expect(names()).toHaveLength(5));
  expect([select('Tag').value, select('Harness').value]).toEqual(['', 'claude']);
  // Another screen's request starts from no filters but its own.
  await user.click(nav().getByRole('button', { name: 'Fleet' }));
  await user.click(await screen.findByRole('button', { name: /unmanaged/i }));
  await screen.findByRole('table', { name: 'Skills' });
  expect(names()).toEqual(['notes']);
  expect([select('Type').value, select('Harness').value]).toEqual(['unmanaged', '']);
});

it('adds, refuses, suggests and removes tags as a Draft change, and filters by one', async () => {
  const { daemon, user } = await library();
  expect(screen.getByText('+1').parentElement!.textContent).toContain('more tags: security');
  const detail = await openItem(user, 'pdf');
  await user.click(detail.getByRole('button', { name: 'Add tag' }));
  const input = detail.getByRole('textbox', { name: 'New tag' });
  expect(document.activeElement).toBe(input);
  expect(detail.getByText(/Other Machines get them after you Commit/).textContent).toContain('tags.toml');
  for (const [text, problem] of [['a,b', /can't contain a comma/], ['x'.repeat(41), /at most 40 characters/], [' Documents ', /already has this tag/]] as const) {
    await user.clear(input); await user.type(input, text);
    expect(detail.getByRole('alert').textContent).toMatch(problem);
    await user.keyboard('{Enter}');
  }
  expect(daemon.sent('edit_tags')).toEqual([]);
  await user.clear(input); await user.type(input, ' Office Files {Enter}');
  expect(await detail.findByRole('button', { name: 'Filter by tag office files' })).toBeTruthy();
  expect(detail.getByText('Tag office files added')).toBeTruthy();
  expect(document.activeElement).toBe(input);
  await user.type(input, 'wri');
  await user.click(detail.getByRole('button', { name: 'Add tag writing' }));
  await user.click(await detail.findByRole('button', { name: 'Remove tag documents' }));
  await waitFor(() => expect(detail.queryByRole('button', { name: 'Filter by tag documents' })).toBeNull());
  expect(daemon.sent('edit_tags').map(args => args.request)).toEqual([
    { item: 'skill:pdf', add: ['office files'], remove: [] }, { item: 'skill:pdf', add: ['writing'], remove: [] }, { item: 'skill:pdf', add: [], remove: ['documents'] }]);
  expect(daemon.draft.filter(entry => entry.item === 'other:tags.toml')).toHaveLength(1);
  daemon.override('edit_tags', () => Promise.reject({ message: 'Disk is full' }));
  await user.type(input, 'late{Enter}');
  expect(await detail.findByText('Disk is full')).toBeTruthy();
  // Escape closes the form first, then the dialog.
  await user.keyboard('{Escape}');
  await waitFor(() => expect(document.activeElement).toBe(detail.getByRole('button', { name: 'Add tag' })));
  await user.click(detail.getByRole('button', { name: 'Filter by tag writing' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'pdf' })).toBeNull());
  expect(select('Tag').value).toBe('writing');
  expect(names()).toEqual(['pdf', 'release-notes']);
  await user.click(within(screen.getByRole('row', { name: /^View Personal release-notes/ })).getByRole('button', { name: 'Filter by tag git' }));
  expect(names()).toEqual(['code-review', 'release-notes']);
});

it('offers no tag edits on Unmanaged skills, items deleted in Draft, or a full item', async () => {
  const { user } = await library({ setup: daemon => {
    daemon.content.find(entry => entry.name === 'deploy')!.draft = 'deleted';
    daemon.content.find(entry => entry.name === 'pdf')!.tags = Array.from({ length: 20 }, (_, i) => `t${i}`);
  } });
  let detail = await openItem(user, 'notes');
  expect(detail.queryByRole('group', { name: 'Tags' })).toBeNull();
  await user.keyboard('{Escape}');
  detail = await openItem(user, 'deploy');
  expect(detail.getByRole('button', { name: 'Filter by tag ops' })).toBeTruthy();
  expect(detail.queryByRole('button', { name: /^(Add|Remove) tag/ })).toBeNull();
  await user.keyboard('{Escape}');
  detail = await openItem(user, 'pdf');
  await user.click(detail.getByRole('button', { name: 'Add tag' }));
  expect(detail.getByRole('alert').textContent).toMatch(/at most 20 tags/);
  await user.type(detail.getByRole('textbox', { name: 'New tag' }), 'more');
  expect(isDisabled(detail.getByRole('button', { name: 'Add' }))).toBe(true);
});

it('marks items with diagnostics, opens the file each is about and drops it once fixed', async () => {
  let release = () => {};
  const { daemon, user } = await library({ setup: daemon => { daemon.override('lint', () => new Promise(resolve => { release = () => { daemon.restore('lint'); resolve(undefined); }; })); } }, 'repo-findings');
  // The list doesn't wait for them.
  expect(names()).toHaveLength(7);
  await act(async () => { release(); });
  await notify('draft');
  expect(await screen.findByRole('row', { name: 'View Personal code-review, 1 error, 1 possible issue' })).toBeTruthy();
  expect(screen.getByRole('row', { name: 'View Personal release-notes, Added, 1 warning' })).toBeTruthy();
  expect(within(screen.getByRole('row', { name: 'View Rule security, 1 possible issue' })).getByText('Possible issue')).toBeTruthy();
  expect(screen.getByText('1 issue in the skills repo')).toBeTruthy();
  expect(screen.getByText('sk1ll.toml:4')).toBeTruthy();
  // An item too broken to be listed has no row to show its findings.
  daemon.override('lint', () => Promise.resolve({ checked: 1, findings: [{ code: 'invalid-frontmatter', severity: 'error', uncertain: false, item: 'skill:broken', path: 'personal/broken/SKILL.md', line: null, message: 'Broken.', action: null }] }));
  await notify('draft');
  expect(await screen.findByText('personal/broken/SKILL.md')).toBeTruthy();
  daemon.restore('lint');
  await notify('draft');
  await screen.findByText('sk1ll.toml:4');

  const detail = await openItem(user, 'code-review');
  await user.click(await detail.findByRole('button', { name: 'example.md' }));
  await detail.findByRole('heading', { name: 'references/example.md' });
  const findings = within(detail.getByRole('list', { name: 'Diagnostics' }));
  expect(findings.getByText('Add the file or fix the link.')).toBeTruthy();
  await user.click(findings.getByRole('button', { name: 'Open SKILL.md:12' }));
  expect(await detail.findByRole('heading', { name: 'SKILL.md' })).toBeTruthy();
  await user.click(detail.getByRole('button', { name: 'Edit' }));
  const text = detail.getByRole('textbox', { name: 'SKILL.md' });
  await user.clear(text); await user.type(text, 'Fixed');
  // It is the file being edited, so there is nothing to leave.
  await user.click(findings.getByRole('button', { name: 'Open SKILL.md:12' }));
  await user.click(detail.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(detail.queryByRole('list', { name: 'Diagnostics' })).toBeNull());
  await user.keyboard('{Escape}');

  daemon.override('lint', () => Promise.reject({ message: 'Lint crashed' }));
  await notify('draft');
  expect(await screen.findByText('Diagnostics are out of date: Lint crashed')).toBeTruthy();
  expect(names()).toHaveLength(7);
});

const places = async (user: UserEvent, name: string) => {
  const detail = await openItem(user, name);
  await user.click(detail.getByText('Where it’s used'));
  return { detail, row: async (row: string) => (await detail.findByRole('listitem', { name: row })).textContent };
};

it('explains each Harness of this Machine, and follows its Assignment', async () => {
  const { daemon, user } = await library();
  const first = await openItem(user, 'code-review');
  expect(daemon.sent('explain')).toEqual([]);
  await user.click(first.getByText('Where it’s used'));
  const row = async (name: string) => (await first.findByRole('listitem', { name })).textContent;
  expect(await row('claude')).toMatch(/On · follows this Harness's default for new Skills.*Placed.*\/home\/dev\/\.claude\/skills\/code-review.*symlink/);
  expect(await row('codex')).toMatch(/Conflict.*Edited by hand.*Adopt the edit/);
  const copy = vi.spyOn(navigator.clipboard, 'writeText');
  await user.click(first.getByRole('button', { name: 'Copy command sk1ll adopt codex code-review' }));
  expect(copy).toHaveBeenCalledWith('sk1ll adopt codex code-review');
  daemon.assignments.workstation.harnesses.claude.skills['id-code-review'] = false;
  await notify('assignment');
  await waitFor(async () => expect(await row('claude')).toMatch(/Off · set for this item.*Not placed/));
  await user.keyboard('{Escape}');

  const security = await places(user, 'security');
  expect(await security.row('claude')).toMatch(/Doesn't apply here: its `harnesses:` names only codex/);
  await user.keyboard('{Escape}');
  const count = daemon.sent('explain').length;
  expect((await openItem(user, 'notes')).queryByText('Where it’s used')).toBeNull();
  expect(daemon.sent('explain')).toHaveLength(count);
});

it('says when this Machine goes by an old Assignment, has none yet, or cannot be explained', async () => {
  for (const [change, notice, state] of [
    [(d: MockDaemon) => { d.status.connection = 'offline'; }, /last Assignment the Server sent/, /On.*Placed/],
    [(d: MockDaemon) => { d.status.awaiting_assignment = true; }, /hasn't received its Assignment from the Server yet\. Its Harnesses/, /Unknown · no Assignment to read.*Unknown/],
  ] as const) {
    const { user, view } = await library({ setup: change });
    const { detail, row } = await places(user, 'code-review');
    expect(await detail.findByText(notice)).toBeTruthy();
    expect(await row('claude')).toMatch(state);
    view.unmount();
  }
  const { user } = await library({ setup: d => d.override('explain', () => Promise.reject({ message: 'Repo is busy' })) });
  const { detail, row } = await places(user, 'code-review');
  expect(await detail.findByText('Repo is busy')).toBeTruthy();
  expect(await row('workstation')).toContain('claude');
});

it('tells old and missing reports of other Machines from what is known now', async () => {
  const setup = (d: MockDaemon) => {
    const [, laptop, runner, build] = d.machines;
    runner.report!.items = [];
    build.report = { ...build.report!, inventory_complete: false };
    laptop.report!.items.find(value => value.id === 'id-code-review')!.placed_in = [];
  };
  const online = await library({ setup });
  let { row } = await places(online.user, 'code-review');
  expect(await row('laptop')).toMatch(/Behind.*None.*Pull on that Machine/);
  expect(await row('ci-runner')).toMatch(/Offline · last report, last seen 2 hours ago.*Not in its last report.*Bring this Machine online/);
  expect(await row('build-box')).toMatch(/Unknown · Report incomplete.*Check the Daemon/);
  online.view.unmount();

  const away = await library({ setup: d => { setup(d); d.status.connection = 'offline'; } });
  const saved = await places(away.user, 'code-review');
  row = saved.row;
  expect(saved.detail.getByText(/These are saved reports and may be out of date/)).toBeTruthy();
  expect(await row('laptop')).toMatch(/Saved report · last report, last seen .*None in its last report/);
  away.view.unmount();

  const none = await library({ setup: d => d.override('fleet', () => Promise.reject({ message: 'Server is down' })) });
  const { detail } = await places(none.user, 'code-review');
  expect(detail.getByText(/so other Machines are unknown/)).toBeTruthy();
});

it('searches again once an Unmanaged skill changed in its Harness', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const { daemon, user } = await library();
  await user.type(searchBox(), 'needle');
  daemon.override('search_skills', () => oneMatch('unmanaged:notes', 'needle'));
  await act(() => vi.advanceTimersByTimeAsync(300));
  await screen.findByRole('row', { name: 'Matches in notes' });
  const searches = daemon.sent('search_skills').length;
  await act(() => vi.advanceTimersByTimeAsync(15500));
  expect(daemon.sent('search_skills')).toHaveLength(searches);
  daemon.override('search_skills', () => ({ truncated: false, items: [] }));
  daemon.content.find(entry => entry.name === 'notes')!.variants[0].hash = 'sha256:changed';
  await act(() => vi.advanceTimersByTimeAsync(15500));
  await waitFor(() => expect(screen.queryByRole('row', { name: 'Matches in notes' })).toBeNull());
});

it('shows what is wrong with a repo whose Library cannot be listed', async () => {
  launch('repo-findings', { hash: '#/library', setup: daemon => daemon.override('skills', () => Promise.reject({ message: 'Bad manifest' })) });
  expect(await screen.findByText('Bad manifest')).toBeTruthy();
  expect(await screen.findByText('sk1ll.toml:4')).toBeTruthy();
  expect(screen.getByText('Unknown key `harness`.', { exact: false })).toBeTruthy();
});

it('drops settings of an Assignment that is gone, and marks an answer it could not renew', async () => {
  const { daemon, user } = await library();
  const { detail, row } = await places(user, 'code-review');
  expect(await row('claude')).toMatch(/On.*Placed/);
  daemon.override('explain', () => Promise.reject({ message: 'Repo is busy' }));
  await notify('draft');
  expect(await detail.findByText('This is the last answer and may be out of date.')).toBeTruthy();
  expect(await row('claude')).toMatch(/On.*Placed/);
  daemon.status.awaiting_assignment = true;
  await notify('status');
  await waitFor(() => expect(detail.queryByRole('listitem', { name: 'claude' })).toBeNull());
  expect(detail.getByText('Enabled on this Machine: Unknown')).toBeTruthy();
});
