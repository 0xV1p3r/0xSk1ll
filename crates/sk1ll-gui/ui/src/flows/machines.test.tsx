// Linked Machines: linking one, what each last reported, its permission, the Git backup, and histories that went apart.
import { expect, it, vi } from 'vitest';
import { act, screen, waitFor, within } from '@testing-library/react';
import { checked, dialog, heading, isDisabled, launch, main, nav, notify } from './harness';

const machine = (name: string) => within(within(screen.getByRole('list', { name: 'Linked Machines' })).getByRole('listitem', { name }));

it('shows each linked Machine as it is, or as it last was, and lets one change this Assignment', async () => {
  const { daemon, user } = launch('linked', { hash: '#/machines' });
  await heading('Machines');
  await screen.findByRole('list', { name: 'Linked Machines' });
  expect(screen.getByRole('status', { name: '2 of 3 Machines connected' })).toBeTruthy();
  expect(nav().getByLabelText('1 linked Machine to look at')).toBeTruthy();
  expect(machine('laptop').getByText('Connected')).toBeTruthy();
  expect(machine('laptop').getByText(/Missing commits from this Machine/)).toBeTruthy();
  expect(machine('build-box').getByText(/Update blocked by deploy/)).toBeTruthy();
  expect(machine('ci-runner').getByText('Offline')).toBeTruthy();
  expect(machine('ci-runner').getByText(/Last seen/).textContent).toMatch(/shown as it was then/);
  expect(machine('ci-runner').getByText(/No route to host/)).toBeTruthy();

  const permission = machine('build-box').getByRole('checkbox', { name: "Let build-box choose which Skills and Rules this Machine's Harnesses get" });
  expect(checked(permission)).toBe(false);
  await user.click(permission);
  await waitFor(() => expect(checked(permission)).toBe(true));
  expect(daemon.sent('let_peer_manage')).toEqual([{ id: 'peer-build-box', allow: true }]);

  await user.click(machine('ci-runner').getByRole('button', { name: 'End link to ci-runner' }));
  const confirm = await dialog('End the link to ci-runner?');
  expect(confirm.getByText(/SSH access isn't touched/)).toBeTruthy();
  await user.click(confirm.getByRole('button', { name: 'End link' }));
  await waitFor(() => expect(screen.queryByRole('listitem', { name: 'ci-runner' })).toBeNull());
  expect(daemon.sent('remove_peer')).toEqual([{ id: 'peer-ci-runner' }]);
});

it('links a Machine over SSH: who answers, the code to compare, then connected', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  daemon.override('probe_peer', () => Promise.resolve({ problem: { step: 'login', message: 'Permission denied (publickey).', lasting: true }, offers_key: false }));
  await user.type(connect.getByLabelText('SSH destination'), ' dev@desktop ');
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  expect(await connect.findByText('Permission denied (publickey).')).toBeTruthy();
  expect(within(connect.getByRole('list', { name: 'Connection steps' })).getAllByRole('listitem').map(step => step.textContent!.split(': ')[1]))
    .toEqual(['passed', 'passed', 'failed', ...Array<string>(5).fill('not checked')]);
  daemon.restore('probe_peer');
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  expect(await connect.findByText('desktop answers there')).toBeTruthy();
  expect(connect.getByText(/link only Machines you trust/)).toBeTruthy();
  expect(daemon.sent('add_peer')).toEqual([]);
  await user.click(connect.getByRole('button', { name: 'Ask desktop to link' }));
  expect(await connect.findByText('482 913')).toBeTruthy();
  expect(daemon.sent('add_peer')).toEqual([{ request: { destination: 'dev@desktop', machine: 'peer-desktop' } }]);
  Object.assign(daemon.peers.peers[0], { link: 'connected', code: undefined, sync: 'same' });
  await notify('peers');
  expect(await connect.findByText('Linked to desktop')).toBeTruthy();
});

it('says which request failed after its dialog was closed, and nothing of a search nobody waits for', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  const fail: (() => void)[] = [];
  const held = (message: string) => () => new Promise((_, reject) => { fail.push(() => reject({ message })); });
  const find = async () => {
    await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
    const connect = await dialog('Connect a Machine');
    await user.type(connect.getByLabelText('SSH destination'), 'dev@desktop');
    await user.click(connect.getByRole('button', { name: 'Find Machine' }));
    return connect;
  };
  daemon.override('probe_peer', held('nobody there'));
  await find();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Connect a Machine' })).toBeNull());
  daemon.restore('probe_peer');
  daemon.override('add_peer', held('connection reset'));
  const connect = await find();
  await user.click(await connect.findByRole('button', { name: 'Ask desktop to link' }));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Connect a Machine' })).toBeNull());
  await act(async () => fail.forEach(run => run()));
  expect(await screen.findByText('Not linked to desktop')).toBeTruthy();
  expect(screen.queryByText('nobody there')).toBeNull();
});

it('offers the Machines on the tailnet, and gives a linked one another destination', async () => {
  const { daemon, user } = launch('linked', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  const tailnet = within(await connect.findByRole('region', { name: 'On your tailnet' }));
  expect(tailnet.getAllByRole('listitem').map(row => row.textContent)).toEqual([
    'desktopdesktop.tail1234.ts.netUse', 'laptopLinkedlaptop.tail1234.ts.netUse', 'nasTailscale SSHnas.tail1234.ts.netUse', 'atticOfflineattic.tail1234.ts.netUse']);
  Object.assign(daemon.found, { machine: { id: 'peer-ci-runner', name: 'ci-runner' }, linked: true });
  await user.click(tailnet.getByRole('button', { name: 'Use nas' }));
  expect((connect.getByLabelText('SSH destination') as HTMLInputElement).value).toBe('nas.tail1234.ts.net');
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  await user.click(await connect.findByRole('button', { name: 'Trust and continue' }));
  await user.click(await connect.findByRole('button', { name: 'Add destination' }));
  expect(await connect.findByText('ci-runner has another destination')).toBeTruthy();
  expect(daemon.peers.peers.find(peer => peer.name === 'ci-runner')!.destinations.map(to => to.destination)).toEqual(['dev@ci-runner', 'nas.tail1234.ts.net']);
});

it('asks about a host SSH has never seen, trusts just the key that was shown, and goes on', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  await user.click(await connect.findByRole('button', { name: 'Use nas' }));
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  expect(await connect.findByText('Do you trust nas.tail1234.ts.net (100.64.0.9)?')).toBeTruthy();
  expect(connect.getByText('ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub')).toBeTruthy();
  const fingerprint = connect.getByText(/^SHA256:/).textContent;
  expect(daemon.sent('trust_host')).toEqual([]);
  // Another key answers by now: that one is asked about, not trusted.
  daemon.override('trust_host', () => Promise.resolve({ problem: { step: 'host', message: '', lasting: true }, offers_key: false,
    host_key: { host: 'nas', kind: 'ED25519', fingerprint: 'SHA256:other', known_as: ['laptop.lan'] } }));
  await user.click(connect.getByRole('button', { name: 'Trust and continue' }));
  expect(await connect.findByText('SHA256:other')).toBeTruthy();
  expect(connect.getByText(/already trust the same key for laptop.lan/)).toBeTruthy();
  daemon.restore('trust_host');
  await user.click(connect.getByRole('button', { name: 'Trust and continue' }));
  expect(await connect.findByRole('button', { name: 'Ask desktop to link' })).toBeTruthy();
  expect(connect.queryByText(/Do you trust/)).toBeNull();
  expect(daemon.sent('probe_peer')).toHaveLength(1);
  expect(daemon.sent('trust_host').map(sent => (sent.request as { fingerprint: string }).fingerprint)).toEqual([fingerprint, 'SHA256:other']);
});

it('sets up a dedicated key with what SSH asks, once, and then finds the Machine', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  await user.click(await connect.findByRole('button', { name: 'Use attic' }));
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  expect(await connect.findByText(/Permission denied/)).toBeTruthy();
  await user.click(connect.getByRole('button', { name: 'Set up a dedicated key' }));
  const password = await connect.findByLabelText("attic.tail1234.ts.net's password");
  expect(password.getAttribute('type')).toBe('password');
  expect(connect.getByLabelText("Enter passphrase for key '/home/dev/.ssh/id_ed25519'")).toBeTruthy();
  expect(isDisabled(connect.getByRole('button', { name: 'Add the key' }))).toBe(true);
  await user.type(password, 'typo{Enter}');
  expect(await connect.findByText("SSH didn't accept that. Try again.")).toBeTruthy();
  const again = connect.getByLabelText("attic.tail1234.ts.net's password") as HTMLInputElement;
  expect(again.value).toBe('');
  await user.type(again, 'secret');
  await user.click(connect.getByRole('button', { name: 'Add the key' }));
  expect(await connect.findByRole('button', { name: 'Ask desktop to link' })).toBeTruthy();
  expect(connect.queryByText(/dedicated key/)).toBeNull();
  expect(daemon.sent('set_up_key').map(sent => (sent.request as { answers: unknown }).answers)).toEqual([[],
    [{ question: "attic.tail1234.ts.net's password: ", answer: 'typo' }], [{ question: "attic.tail1234.ts.net's password: ", answer: 'secret' }]]);
  // Enter in the password field isn't the form's.
  expect(daemon.sent('probe_peer')).toHaveLength(1);
});

it('shows nothing of a destination that was replaced while something was under way for it', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  await user.click(await connect.findByRole('button', { name: 'Use attic' }));
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  let end: (setup: unknown) => void = () => {};
  daemon.override('set_up_key', () => new Promise(resolve => { end = resolve; }));
  await user.click(await connect.findByRole('button', { name: 'Set up a dedicated key' }));
  const field = connect.getByLabelText('SSH destination') as HTMLInputElement;
  await user.clear(field); await user.type(field, 'dev@other');
  await act(async () => { end({ asked: [], checked: { found: daemon.found, offers_key: false } }); });
  expect(connect.queryByText(/answers there/)).toBeNull();
  expect(connect.getByRole('button', { name: 'Find Machine' })).toBeTruthy();
});

it('offers a linked Machine a dedicated key, and says why one is of no use', async () => {
  const { daemon, user } = launch('linked', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Details of ci-runner' }));
  await user.click(machine('ci-runner').getByRole('button', { name: 'Use a dedicated key for dev@ci-runner' }));
  daemon.override('set_up_key', () => Promise.reject({ message: 'SSH there lets this Machine in without any key', status: 409 }));
  await user.click(machine('ci-runner').getByRole('button', { name: 'Set up a dedicated key' }));
  expect(await machine('ci-runner').findByText(/without any key/)).toBeTruthy();
  // The key is in use now, but at another Machine.
  daemon.override('set_up_key', () => Promise.resolve({ asked: [], checked: { problem: { step: 'machine', message: 'another Machine answers at dev@ci-runner', lasting: true }, offers_key: false } }));
  await user.click(machine('ci-runner').getByRole('button', { name: 'Set up a dedicated key' }));
  expect(await machine('ci-runner').findByText('another Machine answers at dev@ci-runner')).toBeTruthy();
  expect(daemon.sent('set_up_key').at(-1)).toEqual({ request: { destination: 'dev@ci-runner', answers: [], machine: 'peer-ci-runner' } });
});

it('says nothing of a tailnet where there is none', async () => {
  const { daemon, user } = launch('alone', { hash: '#/machines' });
  Object.assign(daemon.tailnet, { state: 'missing', machines: [] });
  await user.click(await screen.findByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  await waitFor(() => expect(daemon.sent('tailnet')).toHaveLength(1));
  expect(connect.queryByText(/tailnet|Tailscale/)).toBeNull();
});

it('shows which destination is in use, and changes their order or takes one away', async () => {
  const { daemon, user } = launch('linked', { hash: '#/machines' });
  await user.click(await screen.findByRole('button', { name: 'Details of laptop' }));
  const list = () => within(machine('laptop').getByRole('list', { name: 'Destinations of laptop' })).getAllByRole('listitem');
  expect(list().map(row => !!within(row).queryByText('In use'))).toEqual([false, true]);
  expect(within(list()[0]).getByText(/No route to host/)).toBeTruthy();
  await user.click(machine('laptop').getByRole('button', { name: 'Try dev@laptop.tail1234.ts.net first' }));
  await waitFor(() => expect(within(list()[0]).getByText('In use')).toBeTruthy());
  await user.click(machine('laptop').getByRole('button', { name: 'Remove dev@laptop.lan' }));
  await waitFor(() => expect(list()).toHaveLength(1));
  expect(daemon.sent('set_peer_destinations')).toEqual([
    { id: 'peer-laptop', destinations: ['dev@laptop.tail1234.ts.net', 'dev@laptop.lan'] }, { id: 'peer-laptop', destinations: ['dev@laptop.tail1234.ts.net'] }]);
});

it('reaches a linked Machine without SSH where it listens, and says where this one does', async () => {
  const { daemon, user } = launch('unlinked', { hash: '#/machines' });
  expect(await screen.findByText('sk1ll://100.64.0.4:47600')).toBeTruthy();
  await user.click(await screen.findByRole('button', { name: 'Details of laptop' }));
  const [direct, ssh] = within(machine('laptop').getByRole('list', { name: 'Destinations of laptop' })).getAllByRole('listitem');
  expect(within(direct).getByText('Without SSH')).toBeTruthy();
  // A key is for SSH.
  expect(within(direct).queryByRole('button', { name: /dedicated key/ })).toBeNull();
  expect(within(ssh).getByRole('button', { name: /dedicated key/ })).toBeTruthy();

  await user.click(screen.getByRole('button', { name: 'Connect a Machine' }));
  const connect = await dialog('Connect a Machine');
  daemon.override('probe_peer', () => Promise.resolve({ problem: { step: 'login', message: "no Machine linked with this one answers there", lasting: true }, offers_key: false }));
  await user.type(connect.getByLabelText('SSH destination'), 'sk1ll://100.64.0.9');
  await user.click(connect.getByRole('button', { name: 'Find Machine' }));
  expect(within(await connect.findByRole('list', { name: 'Connection steps' })).getAllByRole('listitem').map(step => step.textContent!.split(': ')[1]))
    .toEqual(['passed', 'failed', 'not checked', 'not checked', 'not checked']);
  daemon.peers.listener!.problem = "can't listen on 100.64.0.4:47600";
  await notify('peers');
  expect(await screen.findByText(/over SSH only: can't listen on/)).toBeTruthy();
});

it('refuses an answer to a request that was replaced meanwhile, and shows the new code', async () => {
  const { daemon, user } = launch('request', { hash: '#/machines' });
  expect(await screen.findByText('482 913')).toBeTruthy();
  Object.assign(daemon.peers.requests[0], { id: 'another', code: '105 220' });
  await user.click(screen.getByRole('button', { name: 'Link tablet' }));
  expect(await screen.findByText(/asks anew, with another code/)).toBeTruthy();
  await notify('peers');
  expect(await screen.findByText('105 220')).toBeTruthy();
  expect(screen.queryByText('482 913')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Link tablet' }));
  expect(await screen.findByRole('listitem', { name: 'tablet' })).toBeTruthy();
});

it('says what keeps a Machine away and checks it on request, and asks again only when told to', async () => {
  const { daemon, user } = launch('unlinked', { hash: '#/machines' });
  await screen.findByRole('list', { name: 'Linked Machines' });
  // Links that are over are not among the Machines that could be connected.
  expect(screen.getByRole('status', { name: '2 of 4 Machines connected' })).toBeTruthy();
  await user.click(machine('homelab').getByRole('button', { name: 'Check the connection to homelab at dev@homelab' }));
  expect(await machine('homelab').findByRole('list', { name: 'Connection steps' })).toBeTruthy();
  expect(machine('homelab').getByText(/connect to host homelab.lan/)).toBeTruthy();
  await user.click(machine('ci-runner').getByRole('button', { name: 'Check the connection to ci-runner' }));
  expect(await machine('ci-runner').findByText('ci-runner answers. Connecting…')).toBeTruthy();
  // Another Machine answers at the first destination: that is no connection to homelab.
  await user.click(machine('homelab').getByRole('button', { name: 'Check the connection to homelab at dev@homelab.lan' }));
  expect(await machine('homelab').findByText(/another Machine answers at dev@homelab.lan: printer/)).toBeTruthy();
  expect(machine('homelab').getAllByText('It is the right Machine').map(step => step.textContent)).toEqual(['It is the right Machine: failed', 'It is the right Machine: not checked']);
  expect(machine('homelab').queryByText(/homelab answers/)).toBeNull();
  expect(daemon.sent('probe_peer')).toEqual([{ destination: 'dev@homelab', machine: 'peer-homelab' },
    { destination: 'dev@ci-runner', machine: 'peer-ci-runner' }, { destination: 'dev@homelab.lan', machine: 'peer-homelab' }]);

  expect(machine('old-laptop').getByText(/ended the link/)).toBeTruthy();
  expect(machine('tablet').getByText(/turned the link down/)).toBeTruthy();
  expect(machine('tablet').queryByRole('checkbox')).toBeNull();
  await user.click(machine('tablet').getByRole('button', { name: 'Ask tablet again' }));
  const connect = await dialog('Connect a Machine');
  expect((connect.getByLabelText('SSH destination') as HTMLInputElement).value).toBe('dev@tablet');
  expect(daemon.sent('add_peer')).toEqual([]);
});

it('tells of a Machine that asks to be linked on every screen, and links it once the codes match', async () => {
  const { daemon, user } = launch('request');
  await user.click(await screen.findByRole('button', { name: 'Review request' }));
  await heading('Machines');
  expect(await screen.findByText('482 913')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Link tablet' }));
  expect(await screen.findByRole('listitem', { name: 'tablet' })).toBeTruthy();
  expect(daemon.sent('answer_peer')).toEqual([{ id: 'peer-tablet', request: 'request-tablet', accept: true }]);
  expect(screen.queryByText('482 913')).toBeNull();
});

it('merges a history that diverged: every file both sides changed is decided first, and again if a side moves on', async () => {
  const { daemon, user } = launch('diverged');
  daemon.merge.draft_clashes = ['rule:style'];
  await user.click(await screen.findByRole('button', { name: 'Review and merge: laptop' }));
  let review = await dialog('Merge changes from laptop');
  expect(await review.findByText('Add a rollback step')).toBeTruthy();
  const commit = () => review.getByRole('button', { name: 'Merge and commit' });
  // The Draft comes first: the merge would change what it changes.
  expect(review.getByText(/Commit or discard your changes to style first/)).toBeTruthy();
  await user.click(review.getByRole('button', { name: 'This Machine' }));
  expect(isDisabled(commit())).toBe(true);
  await user.click(review.getByRole('button', { name: 'Review Draft' }));
  await heading('Draft');
  daemon.merge.draft_clashes = [];

  await user.click(await screen.findByRole('button', { name: 'Review and merge: laptop' }));
  review = await dialog('Merge changes from laptop');
  expect(await review.findByText('1 file left to decide')).toBeTruthy();
  await user.click(review.getByRole('button', { name: 'Edit' }));
  const text = review.getByLabelText('Merged text');
  expect(review.getByText(/mark where the versions differ/)).toBeTruthy();
  expect(isDisabled(commit())).toBe(true);
  await user.clear(text); await user.type(text, 'Both.');
  // The other side moved on meanwhile, in the same file.
  Object.assign(daemon.merge, { theirs: 'ffee' }); daemon.merge.overlaps[0].theirs = 'Newer.\n';
  await user.click(commit());
  expect(await review.findByText('New commits arrived')).toBeTruthy();
  expect(isDisabled(commit())).toBe(true);
  // What was written for the older version is still there to use.
  expect((review.getByLabelText('Your earlier merge') as HTMLTextAreaElement).value).toBe('Both.');
  await user.click(review.getByRole('button', { name: 'Use my earlier merge' }));
  expect((review.getByLabelText('Merged text') as HTMLTextAreaElement).value).toBe('Both.');
  await user.click(review.getByRole('button', { name: 'Laptop' }));
  await user.click(commit());
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Merge changes from laptop' })).toBeNull());
  expect(daemon.sent('resolve_divergence').map(sent => (sent.request as { settled: unknown }).settled)).toEqual([
    { 'personal/code-review/SKILL.md': { take: 'content', text: 'Both.' } }, { 'personal/code-review/SKILL.md': { take: 'theirs' } }]);
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Review and merge: laptop' })).toBeNull());
});

it('keeps merge text until the user gives it up, and says at once when commits arrive or nothing is left to merge', async () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
  const { daemon, user } = launch('diverged');
  await user.click(await screen.findByRole('button', { name: 'Review and merge: laptop' }));
  const review = await dialog('Merge changes from laptop');
  await user.click(await review.findByRole('button', { name: 'Edit' }));
  await user.clear(review.getByLabelText('Merged text')); await user.type(review.getByLabelText('Merged text'), 'Both.');
  await user.keyboard('{Escape}');
  await user.click(review.getByRole('button', { name: 'Cancel' }));
  expect(confirm).toHaveBeenCalledTimes(2);
  expect((review.getByLabelText('Merged text') as HTMLTextAreaElement).value).toBe('Both.');
  // Before anyone clicks Merge.
  Object.assign(daemon.merge, { theirs: 'ffee' }); daemon.merge.overlaps[0].theirs = 'Newer.\n';
  daemon.status.divergences![0].commit = 'ffee';
  await notify('status');
  expect(await review.findByText('New commits arrived')).toBeTruthy();
  expect((review.getByLabelText('Your earlier merge') as HTMLTextAreaElement).value).toBe('Both.');
  // Another Machine merged the two.
  daemon.status.divergences = [];
  await notify('status');
  expect(await review.findByText('Nothing left to merge')).toBeTruthy();
  expect((review.getByLabelText('Your earlier merge') as HTMLTextAreaElement).value).toBe('Both.');
  confirm.mockReturnValue(true);
  await user.click(review.getAllByRole('button', { name: 'Close' }).at(-1)!);
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Merge changes from laptop' })).toBeNull());
});

it('sets up a Git backup, says what it is known to have, and stops it', async () => {
  const { daemon, user } = launch('alone', { hash: '#/settings' });
  const backup = async () => within(await screen.findByRole('region', { name: 'Git backup' }));
  daemon.override('change_backup', () => Promise.reject({ message: 'it holds another repo' }));
  await user.type((await backup()).getByLabelText('Git remote'), '/media/drive/skills.git');
  await user.click((await backup()).getByRole('button', { name: 'Set up backup' }));
  expect(await (await backup()).findByText('it holds another repo')).toBeTruthy();
  daemon.restore('change_backup');
  await user.click((await backup()).getByRole('button', { name: 'Set up backup' }));
  expect(await (await backup()).findByText('Missing commits from this Machine')).toBeTruthy();
  await user.click((await backup()).getByRole('radio', { name: 'On commit' }));
  await waitFor(() => expect(daemon.status.backup?.on_commit).toBe(true));
  await user.click((await backup()).getByRole('radio', { name: 'Automatic' }));
  await waitFor(() => expect(daemon.status.backup?.automatic).toBe(true));
  daemon.status.backup!.authorization_required = true;
  await notify('status');
  await screen.findByText(/Backup needs authorization/);
  await user.click(screen.getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(screen.queryByText(/Backup needs authorization/)).toBeNull());
  expect(daemon.sent('push')).toHaveLength(1);
  expect(await (await backup()).findByText('Has every commit from this Machine')).toBeTruthy();
  expect((await backup()).getByText('9f3c2a17')).toBeTruthy();
  daemon.status.backup!.error = 'Could not resolve host';
  await notify('status');
  expect(await (await backup()).findByText('Could not reach the backup')).toBeTruthy();
  await user.click((await backup()).getByRole('button', { name: 'Remove backup' }));
  await user.click((await dialog('Stop backing up?')).getByRole('button', { name: 'Remove backup' }));
  expect(await (await backup()).findByRole('button', { name: 'Set up backup' })).toBeTruthy();
  expect(daemon.sent('change_backup').slice(1).map(sent => sent.change)).toEqual([
    { do: 'set', url: '/media/drive/skills.git' }, { do: 'on_commit' }, { do: 'automatic', enabled: true }, { do: 'remove' }]);
  expect(main().queryByText('Could not reach the backup')).toBeNull();
});
