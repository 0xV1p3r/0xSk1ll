// Choosing what each Machine's Harnesses get in the Assignment matrix.
import { expect, it } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { api } from '../api';
import { savingAssignments } from '../assignments';
import { checked, dialog, heading, isDisabled, launch, nav, notify, toastButton } from './harness';

const cell = (item: string, column: string, state: 'set here' | 'uses default') => screen.getByRole('checkbox', { name: `${item} in ${column}, ${state}` });

it('writes single toggles against the revision shown, and reloads instead when someone changed it first', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  await heading('Assignment');
  const review = await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, uses default' });
  expect(checked(review)).toBe(true);
  await user.click(review);
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'set here'))).toBe(false));
  expect(daemon.sent('set_assignment').at(-1)).toEqual({ changes: {
    changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: { revision: 42 } } });

  // An explicit value that differs from the default says so; resetting it inherits the default again.
  const deploy = cell('skill:deploy', 'workstation / claude', 'set here');
  expect(deploy.getAttribute('aria-description')).toBe('Differs from the Harness default.');
  await user.click(screen.getByRole('button', { name: 'Use default for skill:deploy in workstation / claude' }));
  expect(document.activeElement).toBe(cell('skill:deploy', 'workstation / claude', 'uses default'));
  await waitFor(() => expect(checked(cell('skill:deploy', 'workstation / claude', 'uses default'))).toBe(true));
  expect(cell('skill:deploy', 'workstation / claude', 'uses default').hasAttribute('aria-description')).toBe(false);
  expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ changes: { changes: [{ item_id: 'id-deploy', enabled: null }], expected: { revision: 43 } } });
  await user.click(screen.getByRole('switch', { name: 'Default for new rules in workstation / codex' }));
  await waitFor(() => expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ changes: { changes: [{ harness: 'codex', kind: 'new_rules_default', enabled: true }] } }));

  // A Machine that is away, or doesn't allow it, only shows its Assignment; another Machine's Draft-only item can't be assigned there yet.
  expect(within(screen.getByRole('columnheader', { name: 'ci-runner, Offline' })).getByText('Offline · 2 hours ago')).toBeTruthy();
  expect(screen.getByRole('group', { name: 'skill:code-review in ci-runner / codex, read-only' }).getAttribute('aria-description')).toMatch(/ci-runner isn't connected/);
  expect(screen.getByRole('columnheader', { name: 'build-box, Read-only' })).toBeTruthy();
  expect(isDisabled(cell('skill:code-review', 'build-box / claude', 'uses default'))).toBe(true);
  expect(screen.getByRole('group', { name: 'skill:release-notes in laptop / claude, unavailable' })).toBeTruthy();
  expect(isDisabled(cell('skill:release-notes', 'workstation / claude', 'uses default'))).toBe(false);
  const label = (item: string) => within(cell(item, 'workstation / claude', 'uses default').closest('tr')!).queryByText(/^(Not backed up|Draft only)$/)?.textContent;
  expect(label('skill:release-notes')).toBe('Not backed up');
  expect(label('rule:security')).toBeUndefined();

  // Someone turns off laptop's default for new Skills: the stale toggle is refused and the matrix shows theirs.
  daemon.assignments['peer-laptop'].harnesses.claude.new_skills_default = false;
  daemon.assignments['peer-laptop'].revision++;
  await user.click(cell('skill:code-review', 'laptop / claude', 'set here'));
  expect(await screen.findByText('Assignment changed')).toBeTruthy();
  expect(screen.getAllByText(/Couldn't turn off code-review in laptop \/ claude\. Review the refreshed Assignment/)).toHaveLength(1);
  await waitFor(() => expect(checked(screen.getByRole('switch', { name: 'Default for new skills in laptop / claude' }))).toBe(false));
  expect(checked(cell('skill:code-review', 'laptop / claude', 'set here'))).toBe(true);
  expect(daemon.assignments['peer-laptop'].harnesses.claude.skills['id-code-review']).toBe(true);
});

it('bulk-changes rows and filtered columns once per Machine, and Undo restores what was accepted', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment', setup: daemon => {
    daemon.peers.peers.find(peer => peer.name === 'build-box')!.manageable = true;
    daemon.override('set_peer_assignment', args => args.id === 'peer-build-box' ? Promise.reject({ message: 'build-box isn\'t connected', status: 503 }) : undefined);
  } });
  await heading('Assignment');
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, set here' });
  await user.click(screen.getByRole('button', { name: 'Actions for rule:security' }));
  // Several of its columns can be scrolled out of view, so the menu and the toast name them.
  expect(await screen.findByText(/^In workstation \/ .*laptop \/ /)).toBeTruthy();
  await user.click(await screen.findByRole('menuitem', { name: 'Turn on' }));
  expect(await screen.findByText('Enabled security in workstation / claude; laptop / claude')).toBeTruthy();
  expect(screen.getByText("Skipped ci-runner, which can't be changed from here now.")).toBeTruthy();
  expect(await screen.findByText('No confirmation from build-box')).toBeTruthy();
  expect(screen.getByText("build-box isn't connected.")).toBeTruthy();
  // The focus is back on the menu.
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Actions for rule:security' }));
  expect(daemon.sent('set_peer_assignment').map(args => args.id).sort()).toEqual(['peer-build-box', 'peer-laptop']);
  expect(daemon.sent('set_assignment')[0]).toEqual({ changes: { changes: [
    { harness: 'claude', kind: 'rule', item_id: 'id-security', name: 'security', enabled: true },
  ], expected: { revision: 42 } } });
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / claude', 'set here'))).toBe(true));

  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undid 2 changes')).toBeTruthy();
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / claude', 'uses default'))).toBe(false));
  expect(checked(cell('rule:security', 'workstation / codex', 'set here'))).toBe(true);
  expect(daemon.assignments.here.harnesses.claude.rules).not.toHaveProperty('id-security');
  daemon.restore('set_peer_assignment');

  // Hidden Machines and collapsed columns are remembered; a column action covers only the items the filter shows.
  await user.click(screen.getByRole('button', { name: 'Machines (4)' }));
  await user.click(await screen.findByRole('menuitemcheckbox', { name: 'laptop' }));
  expect(localStorage.getItem('assignment-machines')).toBe('["here","peer-build-box","peer-ci-runner"]');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('checkbox', { name: /in laptop \// })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'build-box Harnesses' }));
  expect(screen.getAllByText('On in 0 of 2 Harnesses').length).toBeGreaterThan(0);
  expect(localStorage.getItem('assignment-collapsed')).toBe('["peer-build-box"]');
  await user.type(screen.getByRole('searchbox', { name: 'Search items' }), 'ships the server');
  await waitFor(() => expect(screen.queryByText('code-review')).toBeNull());
  const before = daemon.sent('set_assignment').length;
  await user.click(screen.getByRole('button', { name: 'Actions for workstation / claude' }));
  await user.click(await screen.findByRole('menuitem', { name: /^Turn on the \d+ items? shown$/ }));
  expect(await screen.findByText('Enabled 1 item in workstation / claude')).toBeTruthy();
  expect(daemon.sent('set_assignment').slice(before)).toEqual([{ changes: {
    changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-deploy', name: 'deploy', enabled: true }], expected: { revision: 44 } } }]);
  await user.clear(screen.getByRole('searchbox', { name: 'Search items' }));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Item kind' }), 'rule');
  expect(screen.queryByText('deploy')).toBeNull();
  expect(screen.getByText('House code style rules shared by every Harness.')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Machines (3)' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Only this Machine' }));
  await waitFor(() => expect(screen.queryByRole('checkbox', { name: /in ci-runner \// })).toBeNull());
  expect(localStorage.getItem('assignment-machines')).toBe('["here"]');
});

it('drops inactive Harnesses from editable columns and copy options while keeping their saved Assignments', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment', setup: daemon => {
    daemon.status.report.harnesses.push({ name: 'myagent', kind: null });
    daemon.assignments.here.harnesses.myagent = structuredClone(daemon.assignments.here.harnesses.codex);
  } });
  await screen.findByRole('button', { name: 'Actions for workstation / myagent' });
  await screen.findByRole('button', { name: 'Actions for build-box / codex' });

  daemon.status.report.harnesses = [{ name: 'claude', kind: 'claude' }, { name: 'codex', kind: 'codex' }];
  daemon.peers.peers.find(peer => peer.name === 'build-box')!.report!.harnesses = [{ name: 'claude', kind: 'claude' }];
  await notify('status');
  await waitFor(() => {
    expect(screen.queryByRole('button', { name: 'Actions for workstation / myagent' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Actions for build-box / codex' })).toBeNull();
  });
  expect(daemon.assignments.here.harnesses).toHaveProperty('myagent');
  expect(daemon.assignments['peer-build-box'].harnesses).toHaveProperty('codex');

  await user.click(screen.getByRole('button', { name: 'Actions for workstation / claude' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Copy Assignment from…' }));
  const copy = await dialog('Copy Assignment from…');
  expect(within(copy.getByLabelText('Copy from')).getAllByRole('option').map(option => option.textContent)).toEqual(
    ['Select a Harness', 'workstation / codex', 'build-box / claude', 'ci-runner / codex', 'laptop / claude']);
});

it('copies a Harness\'s Assignment to a linked Machine after showing what changes, refuses a stale one, and Undo puts the old one back', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  await heading('Assignment');
  const laptop = daemon.assignments['peer-laptop'], before = structuredClone(laptop.harnesses.claude), codex = structuredClone(daemon.assignments.here.harnesses.codex);
  const copy = async () => {
    await user.click(await screen.findByRole('button', { name: 'Actions for laptop / claude' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Copy Assignment from…' }));
    const picker = await dialog('Copy Assignment from…');
    await user.selectOptions(picker.getByLabelText('Copy from'), 'workstation / codex');
    expect(picker.getByText('2 changes')).toBeTruthy();
    expect(within(picker.getByRole('table', { name: 'Changes' })).getAllByRole('row').slice(1).map(row => row.textContent)).toEqual(
      ['code-review SkillOn →to Default', 'security RuleDefault →to On']);
    await user.click(picker.getByRole('button', { name: 'Copy Assignment' }));
  };
  // Someone changed it on laptop, which this Machine hasn't heard of yet.
  daemon.override('set_peer_assignment', () => Promise.reject({ message: 'changed', status: 409 }));
  await copy();
  expect(await screen.findByText('Assignment changed')).toBeTruthy();
  daemon.restore('set_peer_assignment');
  await copy();
  expect(await screen.findByText('Copied the Assignment of workstation / codex to laptop / claude')).toBeTruthy();
  expect(laptop.harnesses.claude).toEqual(codex);
  expect(daemon.sent('set_peer_assignment').at(-1)).toEqual({ id: 'peer-laptop', changes: { replace: { claude: codex }, changes: [], expected: { revision: 17 } } });
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undid the copy to laptop / claude')).toBeTruthy();
  expect(laptop.harnesses.claude).toEqual(before);
});

it('rolls back what a linked Machine refuses, and shows its Assignment read-only once it is gone', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  await screen.findByRole('checkbox', { name: 'skill:code-review in laptop / claude, set here' });
  // The connection broke while the change was on its way: nothing here may claim it was made.
  daemon.override('set_peer_assignment', () => Promise.reject({ message: 'the change may or may not have been made', status: 503 }));
  await user.click(cell('skill:code-review', 'laptop / claude', 'set here'));
  expect(await screen.findByText('No confirmation from laptop')).toBeTruthy();
  await waitFor(() => expect(checked(cell('skill:code-review', 'laptop / claude', 'set here'))).toBe(true));
  // laptop takes the permission back, then goes away.
  const peer = daemon.peers.peers[0];
  peer.manageable = false;
  await notify('peers');
  expect(await screen.findByRole('columnheader', { name: 'laptop, Read-only' })).toBeTruthy();
  peer.link = 'offline';
  await notify('peers');
  expect(await screen.findByRole('columnheader', { name: 'laptop, Offline' })).toBeTruthy();
  expect(screen.getByRole('group', { name: 'skill:code-review in laptop / claude, read-only' })).toBeTruthy();
  expect(isDisabled(cell('skill:code-review', 'workstation / claude', 'uses default'))).toBe(false);
});

it('assigns this Machine\'s Draft-only items on a Machine without others', async () => {
  const { daemon, user } = launch('alone', { hash: '#/assignment' });
  await heading('Assignment');
  const notes = await screen.findByRole('checkbox', { name: 'skill:release-notes in workstation / claude, uses default' });
  expect(isDisabled(notes)).toBe(false);
  await user.click(notes);
  await waitFor(() => expect(checked(cell('skill:release-notes', 'workstation / claude', 'set here'))).toBe(false));
  expect(daemon.sent('set_assignment').at(-1)).toMatchObject({ changes: { expected: { revision: 42 } } });
  expect(screen.queryByRole('button', { name: /^Machines \(/ })).toBeNull();
});

it('marks each reported Harness with its tool, and shows a kind it doesn\'t know as written', async () => {
  // Kinds come from other Machines' reports: one named like an object's own property is still just a name.
  launch('linked', { hash: '#/assignment', setup: daemon => daemon.peers.peers[0].report!.harnesses.push(
    { name: 'claude_2', kind: 'claude' }, { name: 'odd', kind: 'constructor' }, { name: 'proto', kind: '__proto__' }) });
  await heading('Assignment');
  expect(within(await screen.findByRole('columnheader', { name: /^claude_2/ })).getByText('Claude Code')).toBeTruthy();
  expect(within(screen.getByRole('columnheader', { name: /^odd/ })).getByText('constructor')).toBeTruthy();
  expect(within(screen.getByRole('columnheader', { name: /^proto/ })).getByText('__proto__')).toBeTruthy();
});

it('shows the changed local placement after disabling a skill in the matrix', async () => {
  const { user } = launch('linked', { hash: '#/assignment' });
  await user.click(await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, uses default' }));
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'set here'))).toBe(false));
  await user.click(screen.getByRole('button', { name: 'Refresh' }));
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await user.click(await screen.findByRole('row', { name: /^View Personal code-review/ }));
  const detail = await dialog('code-review');
  await user.click(detail.getByText('Where it’s used'));
  expect((await detail.findByRole('listitem', { name: 'claude' })).textContent).toMatch(/Off · set for this item.*Not placed/);
});

it('queues fast toggles on one Machine, and rolls back a refused one with those behind it', async () => {
  const { daemon } = launch('linked', { hash: '#/assignment', latency: 1 });
  await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, uses default' });
  const toggle = (item: string, column: string, state: 'set here' | 'uses default') => fireEvent.click(cell(item, column, state));
  toggle('skill:code-review', 'workstation / claude', 'uses default');
  toggle('skill:release-notes', 'workstation / claude', 'uses default');
  toggle('skill:code-review', 'workstation / codex', 'uses default');
  // All show at once, and what needs a settled Machine waits, without losing its place in the Tab order.
  for (const [item, column] of [['skill:code-review', 'workstation / claude'], ['skill:release-notes', 'workstation / claude'], ['skill:code-review', 'workstation / codex']]) expect(checked(cell(item, column, 'set here'))).toBe(false);
  expect(screen.getByText('Saving Assignment for workstation…')).toBeTruthy();
  const actions = screen.getByRole('button', { name: 'Actions for workstation / claude' });
  expect(actions.getAttribute('aria-disabled')).toBe('true');
  fireEvent.click(actions);
  expect(screen.queryByRole('menu')).toBeNull();
  fireEvent.click(screen.getByRole('switch', { name: 'Default for new skills in workstation / claude' }));
  await waitFor(() => expect(screen.queryByText('Saving Assignment for workstation…')).toBeNull());
  expect(daemon.sent('set_assignment').map(args => args.changes)).toEqual([
    { changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: { revision: 42 } },
    { changes: [{ harness: 'claude', kind: 'skill', item_id: 'id-release-notes', name: 'release-notes', enabled: false },
      { harness: 'codex', kind: 'skill', item_id: 'id-code-review', name: 'code-review', enabled: false }], expected: { revision: 43 } },
  ]);

  daemon.override('set_assignment', () => new Promise((_, reject) => setTimeout(() => reject({ message: 'Disk full', status: 503 }), 50)));
  toggle('skill:code-review', 'workstation / claude', 'set here');
  toggle('rule:security', 'workstation / claude', 'uses default');
  expect(await screen.findByText("Couldn't turn on code-review in workstation / claude")).toBeTruthy();
  expect(screen.getByText('Disk full. 1 later change on workstation was rolled back too.')).toBeTruthy();
  expect(checked(cell('skill:code-review', 'workstation / claude', 'set here'))).toBe(false);
  expect(checked(cell('rule:security', 'workstation / claude', 'uses default'))).toBe(false);
  expect(daemon.sent('set_assignment')).toHaveLength(3);

  // One toast per Machine tells of every failure, and goes once what failed went through after all.
  toggle('rule:security', 'workstation / claude', 'uses default');
  expect(await screen.findByText('Disk full. 1 earlier change there failed too.')).toBeTruthy();
  expect(screen.queryByText("Couldn't turn on code-review in workstation / claude")).toBeNull();
  daemon.restore('set_assignment');
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / claude', 'uses default'))).toBe(false));
  toggle('rule:security', 'workstation / claude', 'uses default');
  await waitFor(() => expect(daemon.sent('set_assignment')).toHaveLength(5));
  expect(screen.getByText("Couldn't turn on security in workstation / claude")).toBeTruthy();
  toggle('skill:code-review', 'workstation / claude', 'set here');
  await waitFor(() => expect(screen.queryByText("Couldn't turn on security in workstation / claude")).toBeNull());
});

it('undoes a bulk change from another screen, unless the Assignment really changed', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  const disable = async () => {
    await user.click(await screen.findByRole('button', { name: 'Actions for workstation / codex' }));
    await user.click(await screen.findByRole('menuitem', { name: /^Turn off the \d+ items? shown$/ }));
  };
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, set here' });
  const before = structuredClone(daemon.assignments.here.harnesses.codex);
  await disable();
  await screen.findByText('Disabled 5 items in workstation / codex');
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  await heading('Draft');
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undid 5 changes')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.codex).toEqual(before);

  await user.click(nav().getByRole('button', { name: 'Assignment' }));
  await screen.findByRole('checkbox', { name: 'rule:security in workstation / codex, set here' });
  await disable();
  await screen.findByText('Disabled 5 items in workstation / codex');
  await waitFor(() => expect(checked(cell('rule:security', 'workstation / codex', 'set here'))).toBe(false));
  await disable();
  expect(await screen.findByText('Already off')).toBeTruthy();
  daemon.assignments.here.revision++;
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undo is no longer available')).toBeTruthy();
});

it('keeps queued toggles when the screen is left and opened again, and holds the window open until they are saved', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, uses default' });
  let release: (() => void) | undefined;
  const held = new Promise<void>(resolve => { release = resolve; });
  const real = daemon.sent('set_assignment').length;
  daemon.override('set_assignment', async () => { await held; daemon.restore('set_assignment'); throw { message: 'Disk full', status: 503 }; });
  fireEvent.click(cell('skill:code-review', 'workstation / claude', 'uses default'));
  fireEvent.click(cell('skill:release-notes', 'workstation / claude', 'uses default'));
  expect(savingAssignments()).toBe(true);
  await user.click(nav().getByRole('button', { name: 'Draft' }));
  await heading('Draft');
  await user.click(nav().getByRole('button', { name: 'Assignment' }));
  // Still shown as set and saving, and a new toggle waits its turn.
  expect(checked(await screen.findByRole('checkbox', { name: 'skill:release-notes in workstation / claude, set here' }))).toBe(false);
  expect(screen.getByText('Saving Assignment for workstation…')).toBeTruthy();
  fireEvent.click(cell('skill:code-review', 'workstation / codex', 'uses default'));
  expect(daemon.sent('set_assignment')).toHaveLength(real + 1);
  release!();
  expect(await screen.findByText('Disk full. 2 later changes on workstation were rolled back too.')).toBeTruthy();
  await waitFor(() => expect(cell('skill:release-notes', 'workstation / claude', 'uses default')).toBeTruthy());
  expect(savingAssignments()).toBe(false);
});

it('says so when a refused Undo rolls back a toggle made meanwhile', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  await user.click(await screen.findByRole('button', { name: 'Actions for workstation / codex' }));
  await user.click(await screen.findByRole('menuitem', { name: /^Turn off the \d+ items? shown$/ }));
  await screen.findByText('Disabled 5 items in workstation / codex');
  await waitFor(() => expect(savingAssignments()).toBe(false));
  let refuse: (() => void) | undefined;
  daemon.override('set_assignment', () => new Promise((_, reject) => { refuse = () => reject({ message: 'changed', status: 409 }); }));
  await user.click(toastButton('Undo'));
  await waitFor(() => expect(refuse).toBeTruthy());
  fireEvent.click(cell('skill:code-review', 'workstation / claude', 'uses default'));
  refuse!();
  expect(await screen.findByText('Undo is no longer available')).toBeTruthy();
  expect(await screen.findByText('1 later change on workstation was rolled back too.')).toBeTruthy();
});

it('says which items a changed default pinned, and Undo restores the default and unpins them', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  const before = structuredClone(daemon.assignments.here.harnesses.claude);
  let save!: () => void;
  const held = new Promise<void>(resolve => { save = resolve; });
  daemon.override('set_assignment', async args => { await held; daemon.restore('set_assignment'); return api.setAssignment(args.changes as Parameters<typeof api.setAssignment>[0]); });
  const control = await screen.findByRole('switch', { name: 'Default for new skills in workstation / claude' });
  await user.click(control);
  // It moves at once; the items that follow it wait for the Daemon.
  await waitFor(() => expect(checked(control)).toBe(false));
  expect(checked(cell('skill:code-review', 'workstation / claude', 'uses default'))).toBe(true);
  save();
  expect(await screen.findByText('Default for new Skills turned off in workstation / claude')).toBeTruthy();
  expect(screen.getByText('2 existing Skills kept their value, now set here.')).toBeTruthy();
  expect(checked(cell('skill:code-review', 'workstation / claude', 'set here'))).toBe(true);
  await user.click(toastButton('Undo'));
  expect(await screen.findByText('Undid the change to the default for new Skills in workstation / claude')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude).toEqual(before);
  await waitFor(() => expect(checked(cell('skill:code-review', 'workstation / claude', 'uses default'))).toBe(true));
});

it('warns when a saved Assignment was not placed', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  const review = await screen.findByRole('checkbox', { name: 'skill:code-review in workstation / claude, uses default' });
  const { revision, ...assignment } = daemon.assignments.here;
  daemon.override('set_assignment', () => ({ revision: revision + 1, assignment, errors: ['claude: permission denied'] }));
  await user.click(review);
  expect(await screen.findByText('Saved, but not placed')).toBeTruthy();
  expect(screen.getByText('workstation: claude: permission denied')).toBeTruthy();
});

// In workstation / claude, Release work is on and Writing off; in codex, Review is on and Writing off.
it.each([
  ['skill:release-notes', 'claude', 'follows a collection', true, 'On because the collection Release work is on here. Writing is off, but one that is on is enough.'],
  ['rule:style', 'codex', 'follows a collection', true, 'On because the collection Review is on here. Writing is off, but one that is on is enough.'],
  ['skill:deploy', 'claude', 'set here', false, 'This overrules the collection Release work, which is on here.'],
  ['rule:style', 'claude', 'set here', true, 'This overrules the collection Writing, which is off here.'],
  ['skill:code-review', 'claude', 'uses default', true, null],
])('shows %s in %s as what decides it: %s', async (item, harness, state, on, description) => {
  launch('collections', { hash: '#/assignment' });
  const box = await screen.findByRole('checkbox', { name: `${item} in workstation / ${harness}, ${state}` });
  expect(checked(box)).toBe(on);
  expect(box.getAttribute('aria-description')).toBe(description);
});

it('lets a toggle overrule a collection and go back to it, and a changed default leaves its members alone', async () => {
  const { daemon, user } = launch('collections', { hash: '#/assignment' });
  const column = 'workstation / claude', box = (state: string) => screen.findByRole('checkbox', { name: `skill:release-notes in ${column}, ${state}` });
  await user.click(await box('follows a collection'));
  expect(checked(await box('set here'))).toBe(false);
  await user.click(screen.getByRole('button', { name: `Follow the collection again for skill:release-notes in ${column}` }));
  expect(checked(await box('follows a collection'))).toBe(true);
  await waitFor(() => expect(savingAssignments()).toBe(false));

  await user.click(screen.getByRole('switch', { name: `Default for new skills in ${column}` }));
  expect(await screen.findByText('1 existing Skill kept its value, now set here. 2 follow a collection and stay as they are.')).toBeTruthy();
  expect(daemon.assignments.here.harnesses.claude.skills).toEqual({ 'id-deploy': false, 'id-old-skill': true, 'id-code-review': true });
  await waitFor(() => expect(savingAssignments()).toBe(false));

  // A bulk change sets the members too, and its Undo lets them follow again.
  await user.click(screen.getByRole('button', { name: `Actions for ${column}` }));
  await user.click(await screen.findByRole('menuitem', { name: /^Turn off the \d+ items? shown$/ }));
  await screen.findByText(`Disabled 5 items in ${column}`);
  await user.click(toastButton('Undo'));
  await screen.findByText('Undid 5 changes');
  expect(checked(await box('follows a collection'))).toBe(true);
  await user.click(screen.getByRole('button', { name: 'Actions for skill:deploy' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Use its collections or the default' }));
  expect(await screen.findByText(`Reset deploy to its collections or the default in ${column}`)).toBeTruthy();
  expect(checked(await screen.findByRole('checkbox', { name: `skill:deploy in ${column}, follows a collection` }))).toBe(true);
});

it('copies collections with an Assignment, but not to a Machine that knows none', async () => {
  const { daemon, user } = launch('collections', { hash: '#/assignment' });
  const copyTo = async (column: string) => {
    await user.click(await screen.findByRole('button', { name: `Actions for ${column}` }));
    await user.click(await screen.findByRole('menuitem', { name: 'Copy Assignment from…' }));
    const copy = await dialog('Copy Assignment from…');
    await user.selectOptions(copy.getByLabelText('Copy from'), 'workstation / codex');
    return copy;
  };
  const refused = await copyTo('build-box / claude');
  expect(refused.getByText(/^build-box can't take collection changes/)).toBeTruthy();
  expect(isDisabled(refused.getByRole('button', { name: 'Copy Assignment' }))).toBe(true);
  await user.click(refused.getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  const copy = await copyTo('laptop / claude');
  expect(within(copy.getByRole('table', { name: 'Changes' })).getAllByRole('row').slice(1).map(row => row.textContent)).toEqual([
    'Release work CollectionOn →to Not set', 'Review CollectionNot set →to On', 'Writing CollectionNot set →to Off',
    'code-review SkillOn →to Follows a collection', 'security RuleDefault →to On']);
  await user.click(copy.getByRole('button', { name: 'Copy Assignment' }));
  await screen.findByText('Copied the Assignment of workstation / codex to laptop / claude');
  expect(daemon.assignments['peer-laptop'].harnesses.claude).toEqual(daemon.assignments.here.harnesses.codex);
});

it('moves between cells with the arrow keys, and goes to an item that is on nowhere', async () => {
  const { daemon, user } = launch('linked', { hash: '#/assignment' });
  const search = await screen.findByRole('searchbox', { name: 'Search items' });
  const at = () => document.activeElement?.getAttribute('aria-label') ?? '';
  // Tags count, as in the Library.
  await user.type(search, 'git');
  await screen.findByRole('rowheader', { name: 'code-review, Skill' });
  expect(screen.queryByRole('rowheader', { name: 'deploy, Skill' })).toBeNull();
  await user.clear(search);
  await user.keyboard('{ArrowDown}');
  expect(at()).toMatch(/^skill:code-review in workstation \/ claude,/);
  const before = daemon.sent('set_assignment').length, on = document.activeElement!.getAttribute('aria-checked');
  await user.keyboard('{ArrowRight}');
  expect(at()).toMatch(/^skill:code-review in workstation \/ codex,/);
  await user.keyboard('{ArrowLeft}{ArrowDown}');
  expect(at()).toMatch(/^skill:\S+ in workstation \/ claude,/);
  expect(at()).not.toMatch(/code-review/);
  await user.keyboard('{ArrowUp} ');
  expect(at()).toMatch(/^skill:code-review in workstation \/ claude,/);
  expect(document.activeElement!.getAttribute('aria-checked')).not.toBe(on);
  await waitFor(() => expect(daemon.sent('set_assignment')).toHaveLength(before + 1));
  // The defaults are rows too, and the search is above them.
  await user.keyboard('{ArrowUp}{ArrowUp}{ArrowUp}');
  expect(document.activeElement).toBe(search);

  await user.click(screen.getByRole('checkbox', { name: /^rule:security in workstation \/ codex,/, checked: true }));
  await user.type(search, 'deploy');
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await user.click(await screen.findByRole('row', { name: /^View Rule security/ }));
  const security = await dialog('security');
  await security.findByText('On in: None');
  await user.click(security.getByRole('button', { name: 'Open Assignment' }));
  await waitFor(() => expect(at()).toMatch(/^rule:security in workstation \/ claude,/));
  await user.type(screen.getByRole('searchbox', { name: 'Search items' }), 'deploy');
  await user.click(nav().getByRole('button', { name: 'Library' }));
  await user.click(nav().getByRole('button', { name: 'Assignment' }));
  expect((await screen.findByRole('searchbox', { name: 'Search items' }) as HTMLInputElement).value).toBe('deploy');
});
