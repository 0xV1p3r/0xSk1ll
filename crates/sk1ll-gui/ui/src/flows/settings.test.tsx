// Settings: this Machine's details and diagnostics, its editor, rejoining a Fleet, and its Harnesses in machine.toml.
import { expect, it } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { checked, dialog, harnessAction, heading, isDisabled, launch, nav } from './harness';
import type { HarnessChoice, HarnessPreview, PlacementView } from '../types';

// A Harness added to machine.toml by hand.
const custom = (): HarnessChoice => ({ name: 'agents', installed: true, enabled: true, preset: false, configured: true,
  harness: { kind: null, home: null, skills: '~/.agents/skills', instructions: null, instructions_format: 'block', mode: 'copy' } });
const row = (name: string) => within(screen.getByRole('cell', { name }).closest('tr')!);

it('shows this Machine\'s details in order, copies diagnostics as text, and saves the preferred editor', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings' });
  await heading('Settings');
  await screen.findByLabelText('Preferred editor');
  expect(screen.getAllByRole('heading', { level: 2 }).map(node => node.textContent)).toEqual(['This Machine', 'Fleet membership', 'Editor', 'App updates', 'Diagnostics']);
  // Inactive diagnostics stay hidden.
  expect(screen.queryByText('Auth rejected since')).toBeNull();
  expect(screen.getByText('/run/user/1000/sk1ll/daemon.sock')).toBeTruthy();
  expect(screen.getAllByText('Repository')).toHaveLength(1);
  expect(screen.getByRole('checkbox', { name: 'Desktop notifications' }).getAttribute('aria-describedby')).toBe(screen.getByText(/^Sent when a Baseline pull is Blocked/).id);
  await user.click(screen.getByRole('button', { name: 'Copy diagnostics' }));
  await waitFor(async () => expect(await navigator.clipboard.readText()).toContain('Socket: /run/user/1000/sk1ll/daemon.sock\nAssignment revision: 42'));

  await user.selectOptions(screen.getByLabelText('Preferred editor'), 'nvim');
  await waitFor(() => expect(daemon.sent('set_preferred_editor')).toEqual([{ editorId: 'nvim' }]));

  // Paths stay readable as code, modes and origins in words.
  const codex = row('codex');
  expect(codex.getByText('~/.codex/skills').tagName).toBe('CODE');
  expect(codex.getByText('Copy')).toBeTruthy();
  expect(codex.getByText('Preset, adjusted')).toBeTruthy();
  expect(row('claude').getByText('Symbolic link')).toBeTruthy();
  expect(screen.getByText('/home/dev/.config/sk1ll/machine.toml').tagName).toBe('CODE');
  await user.click(screen.getByRole('button', { name: 'Open configuration' }));
  await waitFor(() => expect(daemon.sent('open_machine_config')).toEqual([{ editorId: 'nvim' }]));
});

it('says when no editor was found and looks again on request', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => daemon.override('editors', () => ({ preferred_editor: '', editors: [] })) });
  expect(await screen.findByText('No editors found')).toBeTruthy();
  expect(screen.queryByLabelText('Preferred editor')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Refresh editors' }));
  await waitFor(() => expect(daemon.sent('editors').at(-1)).toEqual({ refresh: true }));
});

it('keeps an active auth rejection in the diagnostics, with a timestamp reachable by keyboard', async () => {
  launch('auth', { hash: '#/settings' });
  await heading('Settings');
  expect(await screen.findByText('Auth rejected since')).toBeTruthy();
  expect(screen.getAllByText('Server returned 401 Unauthorized').length).toBeGreaterThan(0);
  expect(document.querySelector('time')?.getAttribute('tabindex')).toBe('0');
});

it.each(['connected', 'connecting', 'offline', 'incompatible'] as const)('omits Rejoin for a %s Machine', async connection => {
  launch('fleet', { hash: '#/settings', setup: daemon => { daemon.status.connection = connection; } });
  await heading('Settings');
  await screen.findByRole('heading', { name: 'Fleet membership' });
  expect(screen.queryByRole('button', { name: /rejoin/i })).toBeNull();
  expect(screen.queryByLabelText('Server URL')).toBeNull();
});

it('confirms the effective Machine id and copied Assignment before rejoining after an auth rejection', async () => {
  const { daemon, user } = launch('auth', { hash: '#/settings' });
  await heading('Settings');
  expect(await screen.findByLabelText('Server URL')).toBeTruthy();

  const id = screen.getByLabelText('Machine id') as HTMLInputElement;
  expect(id.value).toBe('');
  expect(id.placeholder).toBe('workstation');
  const code = screen.getByLabelText('Join code') as HTMLInputElement;
  expect(code.type).toBe('password');
  await user.click(screen.getByRole('button', { name: 'Show join code' }));
  expect(code.type).toBe('text');
  await user.click(screen.getByRole('button', { name: 'Hide join code' }));
  expect(code.type).toBe('password');
  await user.type(code, 'secret');
  await screen.findByRole('option', { name: 'laptop' });
  await user.selectOptions(screen.getByLabelText('Copy Assignment from Machine'), 'laptop');
  await user.click(screen.getByRole('button', { name: 'Join / rejoin' }));
  const confirm = await dialog('Join this Machine to the Server?');
  const summary = screen.getByRole('dialog', { name: 'Join this Machine to the Server?' }).textContent;
  expect(summary).toContain('workstation');
  expect(summary).toContain('Copied from laptop');
  await user.click(confirm.getByRole('button', { name: 'Join / rejoin' }));
  await waitFor(() => expect(daemon.sent('join')).toEqual([{ request: { server_url: 'https://skills.example.com', code: 'secret', admin_token: undefined, machine_id: undefined, copy_from: 'laptop' } }]));
});

it('opens Rejoin for a revoked Machine, joining with the admin token and typing the copied Machine when the Fleet can\'t load', async () => {
  const { daemon, user } = launch('revoked', { hash: '#/settings', setup: daemon => daemon.override('fleet', () => Promise.reject({ message: 'Unavailable' })) });
  await heading('Settings');
  await user.selectOptions(await screen.findByLabelText('Join with'), 'admin');
  await waitFor(() => expect(screen.getByLabelText('Copy Assignment from Machine').tagName).toBe('INPUT'));
  const url = screen.getByLabelText('Server URL');
  await user.clear(url); await user.type(url, 'https://new.example.com');
  expect(screen.getByRole('button', { name: 'Show admin token' })).toBeTruthy();
  await user.type(screen.getByLabelText('Admin token'), 'adm{Enter}');
  const confirm = await dialog('Join this Machine to the Server?');
  expect(confirm.getByText(/Admin token/)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Join / rejoin' }));
  await waitFor(() => expect(daemon.sent('join')).toEqual([{ request: { server_url: 'https://new.example.com', code: '', admin_token: 'adm', machine_id: undefined, copy_from: undefined } }]));
});

it('labels each Harness\'s origin, tucks away presets not on this Machine, and validates a new Harness before previewing it', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => { daemon.setupHarnesses.push(custom()); } });
  await heading('Settings');
  await screen.findByRole('table', { name: 'Harnesses on this Machine' });
  expect(['claude', 'codex', 'kiro', 'agents'].map(name => row(name).getAllByText(/Detected|Preset|preset|Custom/)[0].textContent))
    .toEqual(['Detected', 'Preset, adjusted', 'Opt-in preset', 'Custom']);
  expect(row('kiro').getByText('Available: off until you enable it.')).toBeTruthy();
  expect(screen.queryByRole('cell', { name: 'gemini' })).toBeNull();
  const more = screen.getByRole('button', { name: 'Show 1 more preset' });
  expect(more.getAttribute('aria-expanded')).toBe('false');
  await user.click(more);
  expect(more.getAttribute('aria-expanded')).toBe('true');
  expect(row('gemini').getByText('Not detected')).toBeTruthy();
  // Presets reset to their built-in paths; only a custom Harness can be removed.
  const actions = async (name: string) => {
    await user.click(screen.getByRole('button', { name: `Actions for ${name}` }));
    const labels = (await screen.findAllByRole('menuitem')).map(entry => entry.textContent);
    await user.keyboard('{Escape}');
    return labels;
  };
  expect(await actions('codex')).toEqual(['Preview instructions', 'Add another config folder', 'Reset to preset']);
  expect(await actions('agents')).toContain('Remove');
  await harnessAction(user, 'codex', 'Reset to preset');
  await dialog('Reset codex to its preset?');
  await user.keyboard('{Escape}');

  await user.click(screen.getByRole('button', { name: 'Enable kiro' }));
  expect(await screen.findByRole('dialog', { name: 'Turn on kiro?' })).toBeTruthy();
  expect(daemon.sent('preview_harness').at(-1)).toEqual({ request: { change: { op: 'enable', name: 'kiro' } } });
  await user.keyboard('{Escape}');

  await user.click(screen.getByRole('button', { name: 'Add Harness' }));
  const form = await dialog('Add a Harness');
  await user.type(form.getByLabelText('Name'), 'Tool');
  await user.type(form.getByLabelText('Skills directory'), 'relative');
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  expect(form.getByText(/lowercase letters/)).toBeTruthy();
  await user.clear(form.getByLabelText('Name')); await user.type(form.getByLabelText('Name'), 'tool');
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  expect(form.getByText(/must be absolute/)).toBeTruthy();
  await user.clear(form.getByLabelText('Skills directory')); await user.type(form.getByLabelText('Skills directory'), '/opt/tool/skills');
  await user.selectOptions(form.getByLabelText('Place skills as'), 'copy');
  // A refused preview leads back to the form as it was.
  daemon.override('preview_harness', () => Promise.reject({ message: 'overlaps another Harness' }));
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  const refused = await dialog('Save tool?');
  expect(await refused.findByRole('button', { name: 'Preview again' })).toBeTruthy();
  await user.click(refused.getByRole('button', { name: 'Back' }));
  const again = await dialog('Add a Harness');
  expect(['Name', 'Skills directory', 'Place skills as'].map(label => (again.getByLabelText(label) as HTMLInputElement).value)).toEqual(['tool', '/opt/tool/skills', 'copy']);
  daemon.restore('preview_harness');
  await user.click(again.getByRole('button', { name: 'Preview change' }));
  const save = await dialog('Save tool?');
  expect(await save.findByText('/opt/tool/skills/code-review')).toBeTruthy();
  expect(daemon.sent('preview_harness').at(-1)).toEqual({ request: { change: { op: 'set', name: 'tool',
    harness: { kind: null, home: null, skills: '/opt/tool/skills', instructions: null, instructions_format: 'block', mode: 'copy' } } } });
  await user.click(save.getByRole('button', { name: 'Apply' }));
  expect(await screen.findByRole('cell', { name: 'tool' })).toBeTruthy();
});

it('lists config folders found in the environment and enables one as a preset instance after a preview', async () => {
  const instance = (home: string) => ({ kind: 'claude', home, skills: `${home}/skills`, instructions: `${home}/rules`, instructions_format: 'rules' as const, mode: 'symlink' as const });
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => daemon.harnessCandidates.push(
    { name: 'claude_2', var: 'CLAUDE_CONFIG_DIR', harness: instance('~/.claude_2') },
    { name: 'repo', var: 'CODEX_HOME', harness: { ...instance('~/repo'), kind: 'codex' }, warning: 'overlaps the skills repo' }) });
  const found = within(await screen.findByRole('region', { name: 'Found in the environment' }));
  expect(found.getByText('~/.claude_2').tagName).toBe('CODE');
  expect(found.getByText(/from CLAUDE_CONFIG_DIR/)).toBeTruthy();
  expect(found.getByText("Can't be enabled: it overlaps the skills repo.")).toBeTruthy();
  expect(isDisabled(found.getByRole('button', { name: 'Enable repo' }))).toBe(true);
  expect(daemon.sent('harness_candidates')).toEqual([{}]);

  await user.click(found.getByRole('button', { name: 'Enable claude_2' }));
  const confirm = await dialog('Save claude_2?');
  expect(daemon.sent('preview_harness').at(-1)).toEqual({ request: { change: { op: 'set', name: 'claude_2', harness: instance('~/.claude_2') } } });
  await user.click(await confirm.findByRole('button', { name: 'Apply' }));
  // A Harness of its own now, no longer offered.
  expect(await screen.findByRole('cell', { name: 'claude_2' })).toBeTruthy();
  await waitFor(() => expect(within(screen.getByRole('region', { name: 'Found in the environment' })).queryByText('claude_2')).toBeNull());
  expect(daemon.setupHarnesses.find(h => h.name === 'claude_2')?.harness.home).toBe('~/.claude_2');
});

it('adds another config folder of a preset as an instance with its Assignment, shown with its kind in Settings, the matrix and Fleet', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings' });
  await heading('Settings');
  await harnessAction(user, 'claude', 'Add another config folder');
  const form = await dialog('Add another Claude Code config folder');
  // The Daemon names it after the folder, as it names one found in the environment; copying claude's Assignment is the default.
  await user.type(form.getByLabelText('Config folder'), '~/.Claude Work/');
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude-work'));
  expect(daemon.sent('suggest_instance').at(-1)).toEqual({ request: { preset: 'claude', home: '~/.Claude Work/' } });
  // A preset's name is taken: the Daemon falls back to the preset's.
  await user.clear(form.getByLabelText('Config folder')); await user.type(form.getByLabelText('Config folder'), '~/work/codex');
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude-2'));
  await user.clear(form.getByLabelText('Config folder')); await user.type(form.getByLabelText('Config folder'), '~/.claude');
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  expect(form.getByText(/claude's own config folder/)).toBeTruthy();
  // Browse… opens the system folder chooser where the field points; closing it changes nothing.
  daemon.pickedFolder = null;
  await user.click(form.getByRole('button', { name: 'Browse…' }));
  await waitFor(() => expect(daemon.sent('pick_folder')).toEqual([{ start: '~/.claude' }]));
  expect((form.getByLabelText('Config folder') as HTMLInputElement).value).toBe('~/.claude');
  daemon.pickedFolder = '~/.claude_2';
  await user.click(form.getByRole('button', { name: 'Browse…' }));
  await waitFor(() => expect((form.getByLabelText('Config folder') as HTMLInputElement).value).toBe('~/.claude_2'));
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude_2'));
  expect(checked(form.getByRole('checkbox', { name: 'Copy assignment from claude' }))).toBe(true);
  await user.click(form.getByRole('button', { name: 'Preview change' }));

  const save = await dialog('Save claude_2?');
  expect(save.getByText(/First claude_2 gets claude's Assignment/)).toBeTruthy();
  expect(await save.findByText('~/.claude_2/skills/code-review')).toBeTruthy();
  // The Daemon derives the instance from the preset as this Machine has it.
  const request = { change: { op: 'add', name: 'claude_2', preset: 'claude', home: '~/.claude_2' }, copy_assignment_from: 'claude' };
  expect(daemon.sent('preview_harness').at(-1)).toEqual({ request });
  await user.click(save.getByRole('button', { name: 'Apply' }));
  await waitFor(() => expect(daemon.sent('apply_harness')).toEqual([{ request: { ...request, fingerprint: expect.any(String) } }]));
  // An instance shows its tool and folder rather than Custom.
  expect(await row('claude_2').findByText('Claude Code · ~/.claude_2')).toBeTruthy();
  expect(daemon.assignments.workstation.harnesses.claude_2).toEqual(daemon.assignments.workstation.harnesses.claude);

  // Its column names its kind, and has claude's values.
  await user.click(nav().getByRole('button', { name: 'Assignment matrix' }));
  await heading('Assignment matrix');
  const column = await screen.findByRole('columnheader', { name: /^claude_2/ });
  expect(within(column).getByText('Claude Code')).toBeTruthy();
  const state = (column: string) => checked(screen.getByRole('checkbox', { name: new RegExp(`^skill:deploy in workstation / ${column},`) }));
  expect(state('claude_2')).toBe(state('claude'));

  await user.click(nav().getByRole('button', { name: 'Fleet' }));
  await heading('Fleet');
  const panel = within(await screen.findByRole('region', { name: "This Machine's Assignments" }));
  expect(within(await panel.findByRole('columnheader', { name: /^claude_2/ })).getByText('Claude Code')).toBeTruthy();
});

it('starts another config folder from the preset as this Machine has it: its own subfolders move with the folder', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => {
    // claude syncs Skills into a subfolder of its own (spelled absolute, its home `~/`), and Rules outside its folder.
    const claude = daemon.setupHarnesses.find(h => h.name === 'claude')!;
    claude.harness = { ...claude.harness, skills: '/home/dev/.claude/team-skills', instructions: '~/.config/claude/CLAUDE.md', mode: 'copy' };
  } });
  await heading('Settings');
  await harnessAction(user, 'claude', 'Add another config folder');
  const form = await dialog('Add another Claude Code config folder');
  await user.type(form.getByLabelText('Config folder'), '~/.claude-work');
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude-work'));
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  const save = await dialog('Save claude-work?');
  expect(await save.findByText('~/.claude-work/team-skills/code-review')).toBeTruthy();
  expect(daemon.sent('preview_harness').at(-1)).toEqual({ request: { change: { op: 'add', name: 'claude-work', preset: 'claude', home: '~/.claude-work' }, copy_assignment_from: 'claude' } });
  await user.click(save.getByRole('button', { name: 'Apply' }));
  // Rules outside claude's folder would be shared: the instance has the preset's own Rules folder instead, in the
  // preset's own format, not the block format of claude's file; the mode carries over.
  await waitFor(() => expect(daemon.setupHarnesses.find(h => h.name === 'claude-work')?.harness).toEqual({ kind: 'claude', home: '~/.claude-work',
    skills: '~/.claude-work/team-skills', instructions: '~/.claude-work/rules', instructions_format: 'rules', mode: 'copy' }));
});

it('waits for the name of the folder last chosen before it previews', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings' });
  await heading('Settings');
  await harnessAction(user, 'claude', 'Add another config folder');
  const form = await dialog('Add another Claude Code config folder');
  await user.type(form.getByLabelText('Config folder'), '~/.claude_a');
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude_a'));
  // The suggestion for the folder chosen next is slow: until it is back, the name shown is the last folder's.
  let answer: (suggestion: unknown) => void = () => {};
  daemon.override('suggest_instance', () => new Promise(resolve => { answer = resolve; }));
  daemon.pickedFolder = '~/.claude_b';
  await user.click(form.getByRole('button', { name: 'Browse…' }));
  await waitFor(() => expect((form.getByLabelText('Config folder') as HTMLInputElement).value).toBe('~/.claude_b'));
  const preview = form.getByRole('button', { name: 'Preview change' });
  expect(isDisabled(preview)).toBe(true);
  await user.click(preview);
  expect(daemon.sent('preview_harness')).toEqual([]);
  answer({ name: 'claude_b', harness: daemon.setupHarnesses[0].harness });
  await waitFor(() => expect(isDisabled(preview)).toBe(false));
  expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('claude_b');
  await user.click(preview);
  await dialog('Save claude_b?');
  expect(daemon.sent('preview_harness').at(-1)).toHaveProperty('request.change.name', 'claude_b');
});

it('starts another config folder of a preset that is off without copying its Assignment', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings' });
  await heading('Settings');
  await harnessAction(user, 'kiro', 'Add another config folder');
  const form = await dialog('Add another Kiro config folder');
  // kiro is off, so it has no Assignment of its own to start from.
  expect(checked(form.getByRole('checkbox', { name: 'Copy assignment from kiro' }))).toBe(false);
  expect(form.getByText(/It starts as any new Harness does/)).toBeTruthy();
  await user.type(form.getByLabelText('Config folder'), '~/.kiro_2');
  await waitFor(() => expect((form.getByLabelText('Name') as HTMLInputElement).value).toBe('kiro_2'));
  await user.click(form.getByRole('button', { name: 'Preview change' }));
  await dialog('Save kiro_2?');
  expect(daemon.sent('preview_harness').at(-1)).not.toHaveProperty('request.copy_assignment_from');
  await user.keyboard('{Escape}');

  daemon.override('preview_harness', () => Promise.reject({ message: 'overlaps another Harness' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await harnessAction(user, 'kiro', 'Add another config folder');
  const second = await dialog('Add another Kiro config folder');
  await user.type(second.getByLabelText('Config folder'), '~/.kiro_3');
  await user.clear(second.getByLabelText('Name')); await user.type(second.getByLabelText('Name'), 'work');
  await user.click(second.getByRole('button', { name: 'Preview change' }));
  await user.click(await (await dialog('Save work?')).findByRole('button', { name: 'Back' }));
  const back = await dialog('Add another Kiro config folder');
  expect(['Config folder', 'Name'].map(label => (back.getByLabelText(label) as HTMLInputElement).value)).toEqual(['~/.kiro_3', 'work']);
});

it('turns a Harness off after a preview, taking out what sk1ll placed or leaving it, and retries when Take out fails', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings' });
  await heading('Settings');
  await user.click(await screen.findByRole('checkbox', { name: 'Sync into claude' }));
  let change = await dialog('Turn off claude?');
  expect(await change.findByText('~/.claude/skills/code-review')).toBeTruthy();
  expect(change.getByText(/Take out turns claude's items off in the Assignment, so sync removes what it placed/)).toBeTruthy();
  expect(daemon.sent('preview_harness')).toEqual([{ request: { change: { op: 'disable', name: 'claude' } } }]);

  // Take out fails partway: machine.toml stays as it was, the Harness stays on, and Take out can run again.
  const left: PlacementView = { harness: 'claude', kind: 'remove', item: 'skill', name: 'code-review', dest: '~/.claude/skills/code-review', reason: null };
  daemon.override('take_out_harness', () => ({ applied: false, taken_out: [], left: [left], harnesses: daemon.setupHarnesses, errors: ['remove ~/.claude/skills/code-review: permission denied'] }));
  await user.click(change.getByRole('button', { name: 'Take out and turn off' }));
  expect(await change.findByText(/machine.toml was not changed: 1 placed item is still there/)).toBeTruthy();
  expect(change.getByText(/claude's items stay off in the Assignment/)).toBeTruthy();
  expect(change.getByText('remove ~/.claude/skills/code-review: permission denied')).toBeTruthy();
  daemon.restore('take_out_harness');
  await waitFor(() => expect(isDisabled(change.getByRole('button', { name: 'Take out and turn off' }))).toBe(false));
  await user.click(change.getByRole('button', { name: 'Take out and turn off' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Turn off claude?' })).toBeNull());
  expect(await screen.findByText('Took out 1 placed item.')).toBeTruthy();
  expect(daemon.sent('apply_harness')).toEqual([]);
  await waitFor(() => expect(checked(screen.getByRole('checkbox', { name: 'Sync into claude' }))).toBe(false));

  // Turning codex off can leave its placements where they are, unmanaged; a hand-edited one is called out.
  daemon.override('preview_harness', () => ({ ...preview(daemon.setupHarnesses), placed: [
    { harness: 'codex', kind: 'remove', item: 'skill', name: 'pdf', dest: '~/.codex/skills/pdf', reason: null },
    { harness: 'codex', kind: 'conflict', item: 'skill', name: 'notes', dest: '~/.codex/skills/notes', reason: 'edited' },
  ] }));
  await user.click(screen.getByRole('checkbox', { name: 'Sync into codex' }));
  change = await dialog('Turn off codex?');
  expect(await change.findByText('Edited by hand')).toBeTruthy();
  expect(change.getByText(/1 edited by hand stays either way/)).toBeTruthy();
  expect(change.queryByRole('checkbox')).toBeNull();
  await user.click(change.getByRole('button', { name: 'Leave in place and turn off' }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Turn off codex?' })).toBeNull());
  expect(daemon.sent('apply_harness').map(args => (args.request as { change: unknown }).change)).toEqual([{ op: 'disable', name: 'codex' }]);
});

// A preview of turning codex off, fingerprinted as the mock Daemon does.
const preview = (harnesses: HarnessChoice[]): HarnessPreview => ({ fingerprint: JSON.stringify(harnesses), path: '/home/dev/.config/sk1ll/machine.toml', name: 'codex',
  before: harnesses.find(h => h.name === 'codex')!.harness, after: null, placed: [], sync: [], awaiting_assignment: false });

it('asks for a fresh preview when machine.toml changed meanwhile, lists what failed after applying, and refuses an invalid change', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => { daemon.setupHarnesses.push(custom()); } });
  await heading('Settings');
  await harnessAction(user, 'agents', 'Remove');
  const change = await dialog('Remove agents from machine.toml?');
  expect(await change.findByRole('button', { name: 'Take out and remove' })).toBeTruthy();
  expect(change.getByRole('button', { name: 'Leave in place and remove' })).toBeTruthy();
  // Someone edits machine.toml while the preview is open.
  daemon.setupHarnesses.find(h => h.name === 'kiro')!.configured = true;
  await user.click(change.getByRole('button', { name: 'Take out and remove' }));
  expect(await change.findByText(/preview again/)).toBeTruthy();
  // The stale preview is gone: nothing can be applied until it is taken again.
  expect(isDisabled(change.getByRole('button', { name: 'Apply' }))).toBe(true);
  await user.click(change.getByRole('button', { name: 'Preview again' }));
  await waitFor(() => expect(daemon.sent('preview_harness')).toHaveLength(2));

  daemon.override('apply_harness', () => ({ harnesses: daemon.setupHarnesses, errors: ['sync ~/.agents/skills: permission denied'] }));
  const leave = await change.findByRole('button', { name: 'Leave in place and remove' });
  await waitFor(() => expect(isDisabled(leave)).toBe(false));
  await user.click(leave);
  expect(await change.findByText('sync ~/.agents/skills: permission denied')).toBeTruthy();
  await user.click(change.getByRole('button', { name: 'Done' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  // A change the Daemon refuses says why and can't be applied; with nothing placed there is only Apply.
  daemon.override('preview_harness', () => Promise.reject({ message: '`kiro` would sync into ~/.codex/skills, which `codex` already uses' }));
  await user.click(screen.getByRole('checkbox', { name: 'Sync into kiro' }));
  const refused = await dialog('Turn on kiro?');
  expect(await refused.findByText(/already uses/)).toBeTruthy();
  expect(isDisabled(refused.getByRole('button', { name: 'Apply' }))).toBe(true);
  await user.click(refused.getByRole('button', { name: 'Cancel' }));
  daemon.override('preview_harness', () => preview(daemon.setupHarnesses));
  await user.click(screen.getByRole('checkbox', { name: 'Sync into codex' }));
  const nothing = await dialog('Turn off codex?');
  expect(await nothing.findByText('Nothing that sk1ll placed is left behind by this change.')).toBeTruthy();
  expect(nothing.queryByRole('button', { name: 'Take out and turn off' })).toBeNull();
  expect(nothing.getByRole('button', { name: 'Apply' })).toBeTruthy();
});

it('still opens machine.toml when it can\'t be parsed', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/settings', setup: daemon => daemon.override('harness_settings', () => Promise.reject({ message: 'Invalid TOML' })) });
  expect(await screen.findByText(/Invalid TOML/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Open configuration' }));
  await waitFor(() => expect(daemon.sent('open_machine_config')).toEqual([{ editorId: 'code' }]));
});
