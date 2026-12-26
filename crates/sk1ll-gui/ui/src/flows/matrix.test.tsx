// Choosing what each Machine's Harnesses get in the Assignment matrix.
import { expect, it } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { savingAssignments } from '../assignments';
import { checked, dialog, heading, isDisabled, launch, nav, notify, toastButton } from './harness';

const cell = (item: string, column: string, state: 'explicit' | 'inherited') => screen.getByRole('checkbox', { name: `${item} in ${column}, ${state}` });
const expected = (machine: string, revision: number) => ({ revision, registration: `reg-${machine}` });

it('writes single toggles against the revision shown, and reloads instead when someone changed it first', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  await heading('Assignment matrix');
  const review = await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' });
  expect(checked(review)).toBe(true);
  await user.click(review);
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'explicit'))).toBe(false));
  expect(daemon.sent('set_assignment').at(-1)).toEqual({ machine: 'workstation', changes: {
    changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: expected('workstation', 42) } });

  // An explicit value that differs from the default says so; resetting it inherits the default again.
  const deploy = cell('skill:deploy', 'workstation / claude', 'explicit');
  expect(deploy.getAttribute('aria-description')).toBe('Overrides the Harness default.');
  await user.click(screen.getByRole('button', { name: 'Use default for skill:deploy in workstation / claude' }));
  expect(document.activeElement).toBe(cell('skill:deploy', 'workstation / claude', 'inherited'));
  await waitFor(() => expect(checked(cell('skill:deploy', 'workstation / claude', 'inherited'))).toBe(true));
  expect(cell('skill:deploy', 'workstation / claude', 'inherited').hasAttribute('aria-description')).toBe(false);
  expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ changes: { changes: [{ item_id: 'id-deploy', enabled: null }], expected: expected('workstation', 43) } });
  await user.click(screen.getByRole('switch', { name: 'Default for new rules in workstation / codex' }));
  await waitFor(() => expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ changes: { changes: [{ harness: 'codex', kind: 'new_rules_default', enabled: true }] } }));

  // Offline Machines stay editable; another Machine's Draft-only item can't be assigned there yet.
  expect(within(screen.getByRole('columnheader', { name: 'ci-runner, Offline' })).getByText('Offline')).toBeTruthy();
  expect(cell('skill:code-review', 'ci-runner / codex', 'inherited').getAttribute('aria-description')).toBe('Applies when ci-runner reconnects.');
  expect(screen.getByRole('group', { name: 'skill:release-notes in laptop / claude, unavailable' })).toBeTruthy();
  expect(isDisabled(cell('skill:release-notes', 'workstation / claude', 'inherited'))).toBe(false);
  // Content not yet in the Fleet's Baseline says so, even when the Baseline has an older version.
  const label = (item: string) => within(cell(item, 'workstation / claude', 'inherited').closest('tr')!).queryByText(/^(Unpushed|Draft only)$/)?.textContent;
  expect(label('skill:release-notes')).toBe('Unpushed');
  expect(label('rule:security')).toBeUndefined();

  // Someone turns off laptop's default for new Skills: the stale toggle is refused and the matrix shows theirs.
  daemon.assignments.laptop.harnesses.claude.new_skills_default = false;
  daemon.assignments.laptop.revision++;
  await user.click(cell('skill:code-review', 'laptop / claude', 'explicit'));
  expect(await screen.findByText('Assignment changed')).toBeTruthy();
  expect(screen.getAllByText(/Couldn't turn off code-review in laptop \/ claude\. Review the refreshed Assignment/)).toHaveLength(1);
  await waitFor(() => expect(checked(screen.getByRole('switch', { name: 'Default for new skills in laptop / claude' }))).toBe(false));
  expect(checked(cell('skill:code-review', 'laptop / claude', 'explicit'))).toBe(true);
  expect(daemon.assignments.laptop.harnesses.claude.skills['id-code-review']).toBe(true);
});

it('shows a reported Harness the Server has no entry for yet as all off, as the Server will assign it', async () => {
  const { user } = launch('fleet', { hash: '#/assignment-matrix', setup: daemon => { delete daemon.assignments['build-box'].harnesses.codex; } });
  await heading('Assignment matrix');
  const review = await screen.findByRole('checkbox', { name: 'skill:code-review in build-box / codex, inherited' });
  expect(checked(review)).toBe(false);
  expect(checked(cell('rule:security', 'build-box / codex', 'inherited'))).toBe(false);
  expect(checked(screen.getByRole('switch', { name: 'Default for new skills in build-box / codex' }))).toBe(false);
  expect(checked(screen.getByRole('switch', { name: 'Default for new rules in build-box / codex' }))).toBe(false);
  // Turning one item on there leaves the others off.
  await user.click(review);
  await waitFor(() => expect(checked(cell('skill:code-review', 'build-box / codex', 'explicit'))).toBe(true));
  expect(checked(cell('rule:security', 'build-box / codex', 'inherited'))).toBe(false);
});

it('bulk-changes rows and filtered columns once per Machine, and Undo restores what was accepted', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix', setup: daemon => {
    daemon.override('set_assignment', args => args.machine === 'build-box' ? Promise.reject({ message: 'build-box rejected', status: 500 }) : undefined);
  } });
  await heading('Assignment matrix');
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, explicit' });
  await user.click(screen.getByRole('button', { name: 'Actions for rule:security' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Enable in all visible Harnesses' }));
  expect(await screen.findByText('Enabled security in 3 Harnesses on 3 Machines')).toBeTruthy();
  expect(screen.getByText('Applies when ci-runner reconnects.')).toBeTruthy();
  expect(await screen.findByText("Couldn't change 2 Assignments on build-box")).toBeTruthy();
  expect(screen.getByText('build-box rejected')).toBeTruthy();
  // The focus is back on the menu.
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Actions for rule:security' }));
  expect(daemon.sent('set_assignment').map(args => args.machine).sort()).toEqual(['build-box', 'ci-runner', 'laptop', 'workstation']);
  expect(daemon.sent('set_assignment').find(args => args.machine === 'workstation')).toEqual({ machine: 'workstation', changes: { changes: [
    { harness: 'claude', kind: 'rule', item_id: 'id-security', name: 'security', enabled: true },
  ], expected: expected('workstation', 42) } });
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / claude', 'explicit'))).toBe(true));

  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Restored 3 Assignments')).toBeTruthy();
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / claude', 'inherited'))).toBe(false));
  expect(checked(cell('rule:security', 'workstation / codex', 'explicit'))).toBe(true);
  expect(daemon.assignments.workstation.harnesses.claude.rules).not.toHaveProperty('id-security');
  daemon.restore('set_assignment');

  // Hidden Machines and collapsed columns are remembered; a column action covers only the items the filter shows.
  await user.click(screen.getByRole('button', { name: 'Machines (4)' }));
  await user.click(await screen.findByRole('menuitemcheckbox', { name: 'laptop' }));
  expect(localStorage.getItem('assignment-matrix-machines')).toBe('["workstation","ci-runner","build-box"]');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('checkbox', { name: /in laptop \// })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'build-box Harnesses' }));
  expect(screen.getAllByText('Enabled in 0 of 2 Harnesses').length).toBeGreaterThan(0);
  expect(localStorage.getItem('assignment-matrix-collapsed')).toBe('["build-box"]');
  await user.type(screen.getByRole('textbox', { name: 'Search items' }), 'ships the server');
  await waitFor(() => expect(screen.queryByText('code-review')).toBeNull());
  const before = daemon.sent('set_assignment').length;
  await user.click(screen.getByRole('button', { name: 'Actions for workstation / claude' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Enable all visible items' }));
  expect(await screen.findByText('Enabled 1 item in workstation / claude')).toBeTruthy();
  expect(daemon.sent('set_assignment').slice(before)).toEqual([{ machine: 'workstation', changes: {
    changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-deploy', name: 'deploy', enabled: true }], expected: expected('workstation', 44) } }]);
  await user.clear(screen.getByRole('textbox', { name: 'Search items' }));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Item kind' }), 'rule');
  expect(screen.queryByText('deploy')).toBeNull();
  expect(screen.getByText('House code style rules shared by every Harness.')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Machines (3)' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Only this Machine' }));
  await waitFor(() => expect(screen.queryByRole('checkbox', { name: /in ci-runner \// })).toBeNull());
  expect(localStorage.getItem('assignment-matrix-machines')).toBe('["workstation"]');
});

it('drops inactive Harnesses from editable columns and copy options while keeping their saved Assignments', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix', setup: daemon => {
    daemon.status.report.harnesses.push({ name: 'myagent', kind: null });
    daemon.assignments.workstation.harnesses.myagent = structuredClone(daemon.assignments.workstation.harnesses.codex);
  } });
  await screen.findByRole('button', { name: 'Actions for workstation / myagent' });
  await screen.findByRole('button', { name: 'Actions for build-box / codex' });

  daemon.machines[0].report = { ...daemon.status.report }; // The server still has the old local report.
  daemon.status.report.harnesses = [{ name: 'claude', kind: 'claude' }, { name: 'codex', kind: 'codex' }];
  daemon.machines.find(machine => machine.id === 'build-box')!.report!.harnesses = [{ name: 'claude', kind: 'claude' }];
  await notify('assignment');
  await waitFor(() => {
    expect(screen.queryByRole('button', { name: 'Actions for workstation / myagent' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Actions for build-box / codex' })).toBeNull();
  });
  expect(daemon.assignments.workstation.harnesses).toHaveProperty('myagent');
  expect(daemon.assignments['build-box'].harnesses).toHaveProperty('codex');

  await user.click(screen.getByRole('button', { name: 'Actions for workstation' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Copy Assignment from…' }));
  const copy = await dialog('Copy Assignment from…');
  await user.selectOptions(copy.getByLabelText('Source Machine'), 'build-box');
  expect(copy.queryByLabelText('Source Harness for myagent')).toBeNull();
  expect(within(copy.getByLabelText('Source Harness for codex')).queryByRole('option', { name: 'codex' })).toBeNull();
});

it('copies another Machine\'s Assignment after previewing it, and previews again when the target changed', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  await heading('Assignment matrix');
  await user.click(await screen.findByRole('button', { name: 'Actions for build-box' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Copy Assignment from…' }));
  const copy = await dialog('Copy Assignment from…');
  await user.selectOptions(copy.getByLabelText('Source Machine'), 'laptop');
  await user.selectOptions(copy.getByLabelText('Mode'), 'merge');
  // laptop has no codex: only claude maps by name.
  expect((copy.getByLabelText('Source Harness for codex') as HTMLSelectElement).value).toBe('');
  await user.click(copy.getByRole('button', { name: 'Preview changes' }));
  expect(await copy.findByText('1 change to item toggles and defaults')).toBeTruthy();
  expect(within(copy.getByRole('table', { name: 'Changes' })).getAllByRole('row').at(-1)!.textContent).toBe('claudecode-review SkillDefault →to On');
  expect(daemon.sent('copy_machine_assignment')).toEqual([]);
  // Someone else changes build-box before the copy is confirmed.
  daemon.assignments['build-box'].revision++;
  await user.click(copy.getByRole('button', { name: 'Copy Assignment' }));
  expect(await copy.findByText('Assignment changed since the preview')).toBeTruthy();
  await user.click(copy.getByRole('button', { name: 'Preview changes' }));
  await copy.findByText('1 change to item toggles and defaults');
  await user.click(copy.getByRole('button', { name: 'Copy Assignment' }));
  expect(await screen.findByText('Copied Assignment to build-box')).toBeTruthy();
  const body = { source: 'laptop', mode: 'merge', harnesses: [{ from: 'claude', to: 'claude' }] };
  expect(daemon.sent('preview_assignment_copy')).toEqual([
    { machine: 'build-box', copy: { ...body, expected: expected('build-box', 5) } },
    { machine: 'build-box', copy: { ...body, expected: expected('build-box', 6) } },
  ]);
  expect(daemon.sent('copy_machine_assignment').at(-1)).toEqual({ machine: 'build-box', copy: { ...body,
    expected: expected('build-box', 6), source_expected: expected('laptop', 17) } });
  await waitFor(() => expect(checked(cell('skill:code-review', 'build-box / claude', 'explicit'))).toBe(true));
  await user.click(toastButton('View log'));
  await heading('Assignment log');
});

it('clears orphan toggles across the Fleet, or only its own on a Self-only Machine', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  await heading('Assignment matrix');
  expect(await screen.findByText('1 toggle for items that no longer exist')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Clear' }));
  const confirm = await dialog('Clear orphan toggles?');
  const orphans = within(confirm.getByRole('table', { name: 'Orphan toggles' }));
  expect(orphans.getByText('id-old-skill')).toBeTruthy();
  expect(orphans.getByText('workstation')).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'Clear' }));
  await waitFor(() => expect(screen.queryByText('1 toggle for items that no longer exist')).toBeNull());
  expect(daemon.assignments.workstation.harnesses.claude.skills).not.toHaveProperty('id-old-skill');
});

it('lets a Self-only Machine clear only its own orphan toggles', async () => {
  const { daemon, user } = launch('self', { hash: '#/assignment-matrix' });
  await heading('Assignment matrix');
  expect(await screen.findByText('2 toggles for items that no longer exist')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Clear' }));
  const confirm = await dialog('Clear orphan toggles?');
  expect(confirm.getByText('Clear these orphan toggles for this Machine.')).toBeTruthy();
  expect(confirm.queryByText('laptop')).toBeNull();
  await user.click(confirm.getByRole('button', { name: 'Clear' }));
  expect(await screen.findByText('1 toggle for items that no longer exist')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Clear' })).toBeNull();
  expect(daemon.assignments.laptop.harnesses.claude.skills).toHaveProperty('id-laptop-orphan');
});

it('keeps the other Machines usable while one Assignment fails to load, retrying only that column, and rolls back a refused toggle', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix', setup: daemon => {
    daemon.override('assignment', args => args.machine === 'laptop' ? Promise.reject({ message: 'Machine not found' }) : undefined);
  } });
  await heading('Assignment matrix');
  expect(await screen.findByText('Assignment not loaded: Machine not found')).toBeTruthy();
  expect(screen.queryByRole('checkbox', { name: /in laptop \// })).toBeNull();
  // Bulk changes skip it.
  await user.click(screen.getByRole('button', { name: 'Actions for rule:security' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Enable in all visible Harnesses' }));
  await screen.findByText(/^Enabled security in/);
  expect(screen.getByText(/Skipped laptop, not loaded yet\./)).toBeTruthy();
  expect(daemon.sent('set_assignment').map(args => args.machine)).not.toContain('laptop');
  // A retry that fails again keeps the error; one that works shows the column.
  daemon.override('assignment', args => args.machine === 'laptop' ? Promise.reject({ message: 'Server unreachable' }) : undefined);
  await user.click(screen.getByRole('button', { name: 'Retry loading the Assignment of laptop' }));
  expect(await screen.findByText('Assignment not loaded: Server unreachable')).toBeTruthy();
  daemon.restore('assignment');
  await user.click(screen.getByRole('button', { name: 'Retry loading the Assignment of laptop' }));
  expect(await screen.findByRole('checkbox', { name: 'skill:code-review in laptop / claude, explicit' })).toBeTruthy();
  expect(screen.queryByText(/Assignment not loaded/)).toBeNull();

  daemon.override('set_assignment', () => Promise.reject({ message: 'Server refused' }));
  await user.click(cell('skill:code-review', 'laptop / claude', 'explicit'));
  expect(await screen.findByText("Couldn't turn off code-review in laptop / claude")).toBeTruthy();
  await waitFor(() => expect(checked(cell('skill:code-review', 'laptop / claude', 'explicit'))).toBe(true));
  daemon.restore('set_assignment');
  await user.click(cell('skill:code-review', 'laptop / claude', 'explicit'));
  await waitFor(() => expect(checked(cell('skill:code-review', 'laptop / claude', 'explicit'))).toBe(false));
});

it('assigns this Machine\'s Draft-only items in standalone, without asking for the Fleet', async () => {
  const { daemon, user } = launch('standalone', { hash: '#/assignment-matrix' });
  await heading('Assignment');
  const notes = await screen.findByRole('checkbox', { name: 'skill:release-notes in workstation / claude, inherited' });
  expect(isDisabled(notes)).toBe(false);
  await user.click(notes);
  await waitFor(() => expect(checked(cell('skill:release-notes', 'workstation / claude', 'explicit'))).toBe(false));
  expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ machine: 'workstation' });
  expect(daemon.sent('fleet')).toEqual([]);
});

it('marks each reported Harness with its tool, and shows a kind it doesn\'t know as written', async () => {
  // Kinds come from other Machines' reports: one named like an object's own property is still just a name.
  launch('fleet', { hash: '#/assignment-matrix', setup: daemon => daemon.machines.find(m => m.id === 'laptop')!.report!.harnesses.push(
    { name: 'claude_2', kind: 'claude' }, { name: 'odd', kind: 'constructor' }, { name: 'proto', kind: '__proto__' }) });
  await heading('Assignment matrix');
  expect(within(await screen.findByRole('columnheader', { name: /^claude_2/ })).getByText('Claude Code')).toBeTruthy();
  expect(within(screen.getByRole('columnheader', { name: /^odd/ })).getByText('constructor')).toBeTruthy();
  expect(within(screen.getByRole('columnheader', { name: /^proto/ })).getByText('__proto__')).toBeTruthy();
});

it('shows the changed local placement after disabling a skill in the matrix', async () => {
  const { user } = launch('fleet', { hash: '#/assignment-matrix' });
  await user.click(await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' }));
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'explicit'))).toBe(false));
  await user.click(screen.getByRole('button', { name: 'Refresh' }));
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await user.click(await screen.findByRole('row', { name: /^View Personal code-review/ }));
  const detail = await dialog('code-review');
  await user.click(detail.getByText('Where it’s used'));
  expect((await detail.findByRole('listitem', { name: 'claude' })).textContent).toMatch(/Off · set for this item.*Not placed/);
});

it('queues fast toggles on one Machine, and rolls back a refused one with those behind it', async () => {
  const { daemon } = launch('fleet', { hash: '#/assignment-matrix', latency: 1 });
  await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' });
  const toggle = (item: string, column: string, state: 'explicit' | 'inherited') => fireEvent.click(cell(item, column, state));
  toggle('skill:code-review', 'workstation / claude', 'inherited');
  toggle('skill:release-notes', 'workstation / claude', 'inherited');
  toggle('skill:code-review', 'workstation / codex', 'inherited');
  // All show at once, and what needs a settled Machine waits, without losing its place in the Tab order.
  for (const [item, column] of [['skill:code-review', 'workstation / claude'], ['skill:release-notes', 'workstation / claude'], ['skill:code-review', 'workstation / codex']]) expect(checked(cell(item, column, 'explicit'))).toBe(false);
  expect(screen.getByText('Saving Assignment for workstation…')).toBeTruthy();
  const actions = screen.getByRole('button', { name: 'Actions for workstation / claude' });
  expect(actions.getAttribute('aria-disabled')).toBe('true');
  fireEvent.click(actions);
  expect(screen.queryByRole('menu')).toBeNull();
  fireEvent.click(screen.getByRole('switch', { name: 'Default for new skills in workstation / claude' }));
  await waitFor(() => expect(screen.queryByText('Saving Assignment for workstation…')).toBeNull());
  expect(daemon.sent('set_assignment').map(args => args.changes)).toEqual([
    { changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: expected('workstation', 42) },
    { changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-release-notes', name: 'release-notes', enabled: false },
      { harness: 'codex', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: expected('workstation', 43) },
  ]);

  daemon.override('set_assignment', () => new Promise((_, reject) => setTimeout(() => reject({ message: 'Server refused', status: 503 }), 50)));
  toggle('skill:code-review', 'workstation / claude', 'explicit');
  toggle('rule:security', 'workstation / claude', 'inherited');
  expect(await screen.findByText("Couldn't turn on code-review in workstation / claude")).toBeTruthy();
  expect(screen.getByText('Server refused. 1 later change on workstation was rolled back too.')).toBeTruthy();
  expect(checked(cell('skill:code-review', 'workstation / claude', 'explicit'))).toBe(false);
  expect(checked(cell('rule:security', 'workstation / claude', 'inherited'))).toBe(false);
  expect(daemon.sent('set_assignment')).toHaveLength(3);
});

it('undoes a bulk change from another screen, unless the Assignment really changed', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  const disable = async () => {
    await user.click(await screen.findByRole('button', { name: 'Actions for workstation / codex' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Disable all visible items' }));
  };
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, explicit' });
  const before = structuredClone(daemon.assignments.workstation.harnesses.codex);
  await disable();
  await screen.findByText('Disabled 5 items in workstation / codex');
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  await heading('Draft');
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Restored 5 Assignments')).toBeTruthy();
  expect(daemon.assignments.workstation.harnesses.codex).toEqual(before);

  await user.click(nav().getByRole('button', { name: 'Assignment matrix' }));
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, explicit' });
  await disable();
  await screen.findByText('Disabled 5 items in workstation / codex');
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / codex', 'explicit'))).toBe(false));
  await disable();
  expect(await screen.findByText('Already disabled')).toBeTruthy();
  daemon.assignments.workstation.revision++;
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undo is no longer available')).toBeTruthy();
});

it('keeps queued toggles when the screen is left and opened again, and holds the window open until they are saved', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' });
  let release: (() => void) | undefined;
  const held = new Promise<void>(resolve => { release = resolve; });
  const real = daemon.sent('set_assignment').length;
  daemon.override('set_assignment', async () => { await held; daemon.restore('set_assignment'); throw { message: 'Server refused', status: 503 }; });
  fireEvent.click(cell('skill:code-review', 'workstation / claude', 'inherited'));
  fireEvent.click(cell('skill:release-notes', 'workstation / claude', 'inherited'));
  expect(savingAssignments()).toBe(true);
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  await heading('Draft');
  await user.click(nav().getByRole('button', { name: 'Assignment matrix' }));
  // Still shown as set and saving, and a new toggle waits its turn.
  expect(checked(await screen.findByRole('checkbox', { name: 'skill:release-notes in workstation / claude, explicit' }))).toBe(false);
  expect(screen.getByText('Saving Assignment for workstation…')).toBeTruthy();
  fireEvent.click(cell('skill:code-review', 'workstation / codex', 'inherited'));
  expect(daemon.sent('set_assignment')).toHaveLength(real + 1);
  release!();
  expect(await screen.findByText('Server refused. 2 later changes on workstation were rolled back too.')).toBeTruthy();
  await waitFor(() => expect(cell('skill:release-notes', 'workstation / claude', 'inherited')).toBeTruthy());
  expect(savingAssignments()).toBe(false);
});

it('says so when a refused Undo rolls back a toggle made meanwhile', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  await user.click(await screen.findByRole('button', { name: 'Actions for workstation / codex' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Disable all visible items' }));
  await screen.findByText('Disabled 5 items in workstation / codex');
  await waitFor(() => expect(savingAssignments()).toBe(false));
  let refuse: (() => void) | undefined;
  daemon.override('set_assignment', () => new Promise((_, reject) => { refuse = () => reject({ message: 'changed', status: 409 }); }));
  await user.click(toastButton('Undo'));
  await waitFor(() => expect(refuse).toBeTruthy());
  fireEvent.click(cell('skill:code-review', 'workstation / claude', 'inherited'));
  refuse!();
  expect(await screen.findByText('Undo is no longer available')).toBeTruthy();
  expect(await screen.findByText('1 later change on workstation was rolled back too.')).toBeTruthy();
});

it('says which items a changed default pinned, and Undo restores the default and unpins them', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  const before = structuredClone(daemon.assignments.workstation.harnesses.claude);
  await user.click(await screen.findByRole('switch', { name: 'Default for new skills in workstation / claude' }));
  expect(await screen.findByText('Default for new Skills turned off in workstation / claude')).toBeTruthy();
  expect(screen.getByText('2 existing Skills kept their value as explicit.')).toBeTruthy();
  expect(checked(cell('skill:code-review', 'workstation / claude', 'explicit'))).toBe(true);
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Restored the default for new Skills in workstation / claude')).toBeTruthy();
  expect(daemon.assignments.workstation.harnesses.claude).toEqual(before);
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'inherited'))).toBe(true));
});

it('warns when a saved Assignment was not placed', async () => {
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix' });
  const review = await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' });
  const { revision, ...assignment } = daemon.assignments.workstation;
  daemon.override('set_assignment', () => ({ revision: revision + 1, assignment, entries: [], errors: ['claude: permission denied'] }));
  await user.click(review);
  expect(await screen.findByText('Saved, but not placed')).toBeTruthy();
  expect(screen.getByText('workstation: claude: permission denied')).toBeTruthy();
});

it('fills in a slow Machine later, without holding up the others', async () => {
  let release = () => {};
  const { daemon, user } = launch('fleet', { hash: '#/assignment-matrix', setup: daemon => daemon.override('assignment', args => args.machine === 'laptop'
    ? new Promise(resolve => { release = () => resolve({ ...daemon.assignments.laptop, registration: 'reg-laptop' }); }) : undefined) });
  await user.click(await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, inherited' }));
  await waitFor(() => expect(daemon.assignments.workstation.revision).toBe(43));
  expect(screen.getByRole('columnheader', { name: 'laptop, Loading' })).toBeTruthy();
  expect(screen.queryByRole('checkbox', { name: /in laptop \// })).toBeNull();
  daemon.restore('assignment');
  release();
  expect(await screen.findByRole('checkbox', { name: 'skill:code-review in laptop / claude, explicit' })).toBeTruthy();
  expect(screen.getByRole('columnheader', { name: 'laptop' })).toBeTruthy();
});
