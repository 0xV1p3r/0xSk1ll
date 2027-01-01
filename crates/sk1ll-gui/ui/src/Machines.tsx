import { isTauri } from '@tauri-apps/api/core';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Check, ChevronRight, LoaderCircle, Minus, Monitor, X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { api } from './api';
import { useMutation, useResource, type Resource } from './hooks';
import { cn } from '@/lib/utils';
import { agreed, peerName } from './machines';
import { headline, itemNames, plural, shortSha } from './model';
import { Action, Confirm, CopyCommand, Details, ErrorNotice, Loading, Nothing, Notice, Panel, PanelToolbar, Pending, SectionTitle, StatusBadge, When } from './shared';
import type { CheckStep, FoundMachine, KeySetup, LinkState, PeerCheck, PeerDestination, PeerProblem, PeerRequest, PeerSync, PeerView, PeersView, StatusView } from './types';
import { forApp } from './wording';

const trust = 'Every commit made on either Machine is applied on the other automatically, without asking. Skills and Rules are instructions for your agents, so link only Machines you trust.';
function Code({ children }: { children: ReactNode }) {
  return <code className="font-mono text-2xl font-semibold text-foreground tracking-[0.2em] tabular-nums">{children}</code>;
}
export function MachinesDocs({ children }: { children: ReactNode }) {
  const docs = useMutation();
  return <><a className="underline underline-offset-4" href="https://github.com/0xV1p3r/0xSk1ll/blob/main/docs/machines.md#connect-two-machines" target="_blank" rel="noreferrer"
    onClick={event => { if (isTauri()) { event.preventDefault(); void docs.run(api.openMachinesDocs); } }}>{children}</a><ErrorNotice error={docs.error} /></>;
}

/** Machines that ask to be linked to this one. */
export function PeerRequests({ requests, answered }: { requests: PeerRequest[]; answered: (view: PeersView) => void }) {
  const answer = ({ machine, id }: PeerRequest, accept: boolean) => async () => answered(await api.answerPeer(machine.id, id, accept));
  return <>{requests.map(request => <Notice key={request.id} title={`${request.machine.name} wants to link with this Machine`}>
    <div className="flex flex-col items-start gap-2"><p>Check that {request.machine.name} shows the same code:</p><Code>{request.code}</Code>
      {request.brings_repo && <p>This Machine has no skills repo and gets {request.machine.name}'s.</p>}
      <p>{trust}</p>
      <div className="flex flex-wrap gap-2"><Action variant="default" label="Codes match, link" ariaLabel={`Link ${request.machine.name}`} failure="Not linked" action={answer(request, true)} />
        <Action label="Decline" ariaLabel={`Decline ${request.machine.name}`} failure="Not declined" action={answer(request, false)} /></div>
      <p className="font-mono text-xs break-all text-muted-foreground">{request.machine.id}</p></div>
  </Notice>)}</>;
}

const checkSteps: [CheckStep, string][] = [
  ['reach', 'The host is reachable over SSH'], ['host', 'Its host key is verified'], ['login', 'It lets this Machine log in without asking'],
  ['program', 'sk1ll starts there'], ['protocol', 'Both run compatible versions of sk1ll'], ['daemon', 'The Daemon runs there'],
  ['machine', 'It is the right Machine'], ['repo', 'The skills repos fit together'],
];
// A Daemon that listens is connected to without SSH.
const directSteps: [CheckStep, string][] = [
  ['reach', 'A Daemon listens there'], ['login', 'It knows the link with this Machine'], ['protocol', 'Both run compatible versions of sk1ll'],
  ['machine', 'It is the right Machine'], ['repo', 'The skills repos fit together'],
];
const isDirect = (destination: string) => destination.startsWith('sk1ll://');
/** How far a connection got, and what stopped it. */
function FailedCheck({ problem, destination }: { problem: PeerProblem; destination: string }) {
  const steps = isDirect(destination) ? directSteps : checkSteps, failed = steps.findIndex(([step]) => step === problem.step);
  return <Notice title="Can't connect" tone="destructive"><div className="flex flex-col gap-2">
    <p className="[overflow-wrap:anywhere] whitespace-pre-line">{forApp(problem.message)}</p>
    <ol aria-label="Connection steps" className="flex flex-col gap-1">{steps.map(([step, text], i) => {
      const [Icon, state] = i < failed ? [Check, 'passed'] as const : i === failed ? [X, 'failed'] as const : [Minus, 'not checked'] as const;
      return <li key={step} className={cn('flex items-center gap-2', i === failed ? 'font-medium' : 'text-muted-foreground')}>
        <Icon aria-hidden className="size-4 shrink-0" /><span>{text}<span className="sr-only">: {state}</span></span></li>;
    })}</ol></div></Notice>;
}

/**
 * Installs the key dedicated to 0xSk1ll at a destination, with the login the user has. What SSH asks for that is
 * typed here once: a password, a passphrase or a code. `machine`: the linked one that has to answer there.
 */
function SetUpKey({ destination, machine, done }: { destination: string; machine?: string; done: (checked: PeerCheck) => void }) {
  const [setup, setSetup] = useState<KeySetup>(), [answers, setAnswers] = useState<Record<string, string>>({}), [wrong, setWrong] = useState(false);
  const run = useMutation(undefined, 'Key not set up'), id = useId();
  const given = Object.entries(answers).filter(([, answer]) => answer).map(([question, answer]) => ({ question, answer }));
  const start = () => void run.run(() => api.setUpKey({ destination, answers: given, machine }), next => {
    if (next.checked) { setAnswers({}); done(next.checked); return; }
    // A code is asked for after the password: that one was right. Otherwise all is asked anew.
    const news = next.asked.some(question => !setup?.asked.includes(question));
    setWrong(given.length > 0 && !news);
    if (!news) setAnswers({});
    setSetup(next);
  });
  return <div className="flex flex-col items-start gap-2">
    <p>0xSk1ll can use a key of its own to log in there. The key can only sync skills: it opens no shell and does nothing else, and no other key or password manager is asked.</p>
    {setup && setup.asked.length > 0 && <><p>{setup.asked.length > 1 ? 'SSH asks for one of these to add it. Fill in what you use to log in.' : 'SSH asks for this to add it.'} It is used once and not kept.</p>
      {setup.asked.map((question, i) => <Field key={question}><FieldLabel htmlFor={`${id}-${i}`} className="[overflow-wrap:anywhere]">{question.trim().replace(/:$/, '')}</FieldLabel>
        <Input id={`${id}-${i}`} type="password" autoComplete="off" value={answers[question] ?? ''} disabled={run.pending} onChange={event => setAnswers({ ...answers, [question]: event.target.value })}
          // Often within a form, which this is no part of.
          onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); if (given.length) start(); } }} /></Field>)}</>}
    {wrong && !run.pending && <p role="alert" className="text-destructive">SSH didn't accept that. Try again.</p>}
    {setup?.problem && !setup.asked.length && <ErrorNotice title="Key not added" error={setup.problem} />}
    <ErrorNotice title="Key not in use" error={run.error} />
    <Button type="button" size="sm" variant="outline" disabled={run.pending || (!!setup?.asked.length && !given.length)} onClick={start}>
      <Pending pending={run.pending}>{!setup ? 'Set up a dedicated key' : setup.asked.length ? 'Add the key' : 'Try again'}</Pending></Button>
    {setup?.line && <Collapsible className="w-full"><CollapsibleTrigger render={<Button type="button" variant="ghost" size="sm" className="group/line -ml-2" />}>
      <ChevronRight data-icon="inline-start" className="transition-transform group-data-panel-open/line:rotate-90" />Add it by hand</CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col items-start gap-2 pt-1"><p>Put this line into ~/.ssh/authorized_keys on the other Machine, then check again.</p><div className="w-full min-w-0"><CopyCommand command={setup.line} /></div>
        <Button type="button" size="sm" variant="outline" disabled={run.pending} onClick={() => void run.run(async () => { const checked = await api.probePeer(destination, machine); if (checked.offers_key) throw new Error("The other Machine doesn't take the key yet."); return checked; }, done)}>Check again</Button></CollapsibleContent></Collapsible>}
  </div>;
}

/** Why a check failed. If SSH has never seen the host, the user can trust its key here, and the check goes on. */
function CheckResult({ checked, destination, machine, recheck }: { checked: PeerCheck; destination: string; machine?: string; recheck: (checked: PeerCheck) => void }) {
  const { problem, host_key: key } = checked;
  if (!key) return problem && <><FailedCheck problem={problem} destination={destination} />{checked.offers_key && <Notice title="Log in with a dedicated key"><SetUpKey destination={destination} machine={machine} done={recheck} /></Notice>}</>;
  return <Notice title={`Do you trust ${key.host}?`} tone="warning"><div className="flex flex-col items-start gap-2">
    <p>SSH has never connected to this host. Its {key.kind} key has the fingerprint</p>
    <code className="font-mono text-xs font-medium break-all text-foreground">{key.fingerprint}</code>
    {key.known_as.length > 0 ? <p>You already trust the same key for {key.known_as.join(', ')}, so it is the same host.</p>
      : <><p>Compare it with what this prints on the other Machine:</p><CopyCommand command={`ssh-keygen -lf /etc/ssh/ssh_host_${key.kind.toLowerCase()}_key.pub`} /></>}
    <Action variant="default" label="Trust and continue" failure="Host not trusted" action={async () => recheck(await api.trustHost({ destination, fingerprint: key.fingerprint, machine }))} />
  </div></Notice>;
}

/** Machines on the tailnet, each to fill in as the destination. Says nothing without Tailscale: any SSH destination will do. */
function Tailnet({ peers, disabled, choose }: { peers?: PeersView; disabled: boolean; choose: (destination: string) => void }) {
  const { data } = useResource(api.tailnet, 0);
  if (!data || data.state === 'missing') return null;
  if (data.state === 'down') return <p className="text-sm text-muted-foreground">Tailscale isn't connected on this Machine.</p>;
  if (!data.machines.length) return null;
  return <section aria-label="On your tailnet" className="flex flex-col gap-1.5"><h3 className="text-sm font-medium">On your tailnet</h3>
    <ul className="max-h-44 divide-y overflow-y-auto rounded-md border">{data.machines.map(machine => {
      const linked = peers?.peers.find(peer => peer.id === machine.peer);
      return <li key={machine.destination} className="flex items-center gap-2 px-2.5 py-1.5">
        <div className="min-w-0 flex-1"><p className="flex flex-wrap items-center gap-1.5 text-sm">{machine.name}
          {!machine.online && <Badge variant="secondary">Offline</Badge>}{machine.tailscale_ssh && <Badge variant="info">Tailscale SSH</Badge>}
          {linked && <Badge variant="success">Linked{linked.name === machine.name ? '' : ` as ${linked.name}`}</Badge>}</p>
          <p className="truncate font-mono text-xs text-muted-foreground">{machine.destination}</p></div>
        <Button type="button" variant="outline" size="sm" disabled={disabled} aria-label={`Use ${machine.name}`} onClick={() => choose(machine.destination)}>Use</Button></li>;
    })}</ul></section>;
}

/** Links the Machine at an SSH destination: who answers there, then the code to compare. `forRepo`: only one that brings a repo. */
export function ConnectMachine({ peers, forRepo = false, footer, initial = '' }: { peers: Resource<PeersView>; forRepo?: boolean; footer?: ReactNode; initial?: string }) {
  const [destination, setDestination] = useState(initial);
  const [checked, setChecked] = useState<PeerCheck>();
  const [found, setFound] = useState<FoundMachine>();
  const [asked, setAsked] = useState<FoundMachine>();
  const current = useRef(initial);
  // Nobody waits for a search any more once its dialog is closed; a request may still have gone out.
  const probe = useMutation(undefined, null), add = useMutation(undefined, `Not linked to ${found?.machine.name ?? 'the other Machine'}`);
  if (asked) {
    const { name, id } = asked.machine, peer = peers.data?.peers.find(peer => peer.id === id);
    if (!peer || peer.link === 'declined' || peer.link === 'removed') return <><Notice title={`${name} turned the link down`} tone="warning">Nothing was exchanged.</Notice><div><Button variant="outline" onClick={() => { setAsked(undefined); setFound(undefined); }}>Start again</Button></div></>;
    if (asked.linked && peer.link !== 'waiting') return <Notice title={`${name} has another destination`} tone="success">{isDirect(destination.trim()) ? 'It is tried before the others.' : 'It is tried after the others.'} Change the order in the Details of {name}.</Notice>;
    if (peer.link !== 'waiting') return <Notice title={`Linked to ${name}`} tone="success">{asked.brings_repo && forRepo ? 'Its skills repo is on the way.' : 'Commits made on either Machine now reach the other directly.'}</Notice>;
    return <div className="flex flex-col items-start gap-3" role="status"><p>On {name}, open Machines and confirm this code:</p>{peer.code && <Code>{peer.code}</Code>}
      <p className="text-muted-foreground">Or run <code className="font-mono text-xs">sk1ll peer accept</code> there with this Machine's name.</p>
      {peer.problem && <ErrorNotice title={`Can't reach ${name}`} error={peer.problem.message} />}
      <Badge variant="secondary"><LoaderCircle className="animate-spin" />Waiting for {name}…</Badge></div>;
  }
  // What is under way for a destination may end after another was entered.
  const takeFor = (at: string) => (checked: PeerCheck) => { if (at === current.current.trim()) { setChecked(checked); setFound(checked.found); } };
  const take = takeFor(destination.trim());
  const choose = (destination: string) => { current.current = destination; setDestination(destination); setFound(undefined); setChecked(undefined); probe.reset(); add.reset(); };
  const useless = !!found && forRepo && !found.brings_repo;
  return <form className="flex flex-col gap-4" onSubmit={event => {
    event.preventDefault();
    if (!found) void probe.run(() => api.probePeer(destination.trim()), take);
    else if (!useless) void add.run(() => api.addPeer({ destination: destination.trim(), machine: found.machine.id }), view => { peers.setData(view); setAsked(found); });
  }}>
    <Tailnet peers={peers.data} disabled={probe.pending || add.pending} choose={choose} />
    <Field><FieldLabel htmlFor="peer-destination">SSH destination</FieldLabel>
      <Input id="peer-destination" required autoComplete="off" spellCheck={false} placeholder="me@laptop" value={destination} disabled={probe.pending || add.pending} aria-describedby="peer-destination-hint"
        onChange={event => choose(event.target.value)} />
      <FieldDescription id="peer-destination-hint">What you would give <code className="font-mono">ssh</code>: a host from ~/.ssh/config, or user@host. 0xSk1ll must be installed there. If logging in needs a password or passphrase, you can set up a key for it in the next step.</FieldDescription></Field>
    {found && (useless ? <Notice title={`${found.machine.name} has no skills repo either`} tone="warning">Set one up there first, or start a new one here.</Notice>
      : <Notice title={`${found.machine.name} answers there`}><p>sk1ll {found.version} · <span className="font-mono text-xs break-all">{found.machine.id}</span></p>
        {found.brings_repo && <p>This Machine has no skills repo and gets {found.machine.name}'s.</p>}
        {found.takes_repo && <p>{found.machine.name} has no skills repo and gets this Machine's.</p>}
        <p>{found.linked ? `It is linked or asked already. This adds another way to reach it, tried ${isDirect(destination.trim()) ? 'before' : 'after'} the others.` : trust}</p></Notice>)}
    {found && !useless && checked?.offers_key && <Notice title="Use a dedicated key?"><SetUpKey destination={destination.trim()} done={take} /></Notice>}
    {checked && !probe.pending && <CheckResult key={checked.host_key?.fingerprint} checked={checked} destination={destination.trim()} recheck={take} />}<ErrorNotice title="Connection not checked" error={probe.error} /><ErrorNotice title="Not linked" error={add.error} />
    <div className="flex flex-wrap gap-2">{footer}{found ? <Button type="submit" disabled={add.pending || useless}><Pending pending={add.pending}>{found.linked ? 'Add destination' : <>Ask {found.machine.name} to link</>}</Pending></Button>
      : (!checked?.host_key || probe.pending) && <Button type="submit" disabled={probe.pending}><Pending pending={probe.pending}>Find Machine</Pending></Button>}</div>
  </form>;
}

const syncText: Record<PeerSync, string> = {
  same: 'On the same commit', behind: 'Missing commits from this Machine', ahead: 'Has newer commits', diverged: 'Diverged from this Machine', unknown: "Has a commit this Machine hasn't received",
};
const linkText: Record<LinkState, string> = { connected: 'Connected', offline: 'Offline', waiting: 'Waiting for the other Machine', declined: 'Declined', removed: 'Link ended' };
const Problem = ({ problem }: { problem: PeerProblem }) => <p className="text-sm [overflow-wrap:anywhere] text-warning-foreground">{forApp(problem.message)}</p>;
/** Has the Daemon connect now, which also ends its wait before the next try. */
function CheckConnection({ machine, name, destination, known, only }: { machine: string; name: string; destination: string; known?: PeerProblem; only: boolean }) {
  const [checked, setChecked] = useState<PeerCheck>(), problem = checked?.problem, passed = !!checked && !problem;
  const check = async () => { setChecked(undefined); setChecked(await api.probePeer(destination, machine)); };
  return <div className="flex flex-col items-start gap-2">{!only && <code className="font-mono text-xs break-all">{destination}</code>}{known && !problem && !passed && <Problem problem={known} />}
    <Action label="Check connection" ariaLabel={only ? `Check the connection to ${name}` : `Check the connection to ${name} at ${destination}`} failure="Connection not checked" action={check} />
    {checked && <CheckResult key={checked.host_key?.fingerprint} checked={checked} destination={destination} machine={machine} recheck={setChecked} />}{passed && <p role="status" className="text-sm text-muted-foreground">{name} answers. Connecting…</p>}</div>;
}
/** The ways to reach a Machine, in the order they are tried. */
function Destinations({ peer, name, changed }: { peer: PeerView; name: string; changed: (view: PeersView) => void }) {
  const all = peer.destinations.map(to => to.destination);
  const set = (destinations: string[]) => async () => changed(await api.setPeerDestinations(peer.id, destinations));
  const [keyFor, setKeyFor] = useState(''), [stopped, setStopped] = useState<{ at: string; checked: PeerCheck }>();
  const keySet = (at: string) => (checked: PeerCheck) => { setKeyFor(''); setStopped(checked.problem && { at, checked }); };
  const row = ({ destination, in_use, own_key, problem }: PeerDestination, i: number) => <li key={destination} className="flex flex-col gap-1">
    <div className="flex flex-wrap items-center gap-2"><code className="font-mono text-xs break-all">{destination}</code>
      {in_use && <Badge variant="success">In use</Badge>}{own_key && <Badge variant="info">Dedicated key</Badge>}
      {isDirect(destination) && <Badge variant="secondary">Without SSH</Badge>}
      {!own_key && !isDirect(destination) && keyFor !== destination && <Button variant="outline" size="xs" aria-label={`Use a dedicated key for ${destination}`} onClick={() => setKeyFor(destination)}>Use a dedicated key…</Button>}
      {i > 0 && <Action label="Try first" size="xs" ariaLabel={`Try ${destination} first`} failure="Order not changed" action={set([destination, ...all.filter(to => to !== destination)])} />}
      {(all.length > 1 || peer.link === 'connected' || peer.link === 'offline') && <Action label="Remove" size="xs" variant="ghost" ariaLabel={`Remove ${destination}`} failure="Destination not removed" action={set(all.filter(to => to !== destination))} />}</div>
    {keyFor === destination && !own_key && <Notice title="Use a dedicated key?"><SetUpKey destination={destination} machine={peer.id} done={keySet(destination)} /></Notice>}
    {stopped?.at === destination && keyFor !== destination && <CheckResult checked={stopped.checked} destination={destination} machine={peer.id} recheck={keySet(destination)} />}
    {problem && peer.link === 'connected' && <Problem problem={problem} />}</li>;
  return <div className="flex flex-col gap-1.5"><p>{all.length > 1 ? 'This Machine connects to the first of these that works:' : 'This Machine connects to:'}</p>
    <ol aria-label={`Destinations of ${name}`} className="flex flex-col gap-1.5">{peer.destinations.map(row)}</ol></div>;
}
function Peer({ peer, view, changed, removed, askAgain }: { peer: PeerView; view: PeersView; changed: (view: PeersView) => void; removed: () => void; askAgain: (destination: string) => void }) {
  const name = peerName(peer, view), { report } = peer, connected = peer.link === 'connected', over = peer.link === 'declined' || peer.link === 'removed';
  const ssh = peer.destinations.find(to => !isDirect(to.destination));
  const manage = useMutation(undefined, 'Permission not changed');
  const issues = report ? [
    report.clashes.length && `Update blocked by ${itemNames(report.clashes)}`,
    report.conflicts.length && plural(report.conflicts.length, 'Conflict'),
    report.drafts.length && plural(report.drafts.length, 'Draft item'),
  ].filter(Boolean).join(' · ') : '';
  return <li aria-label={name} className="flex flex-col gap-2 px-3.5 py-3">
    <div className="flex flex-wrap items-center gap-2">
      <h3 id={`machine-${peer.id}`} tabIndex={-1} className="rounded-sm text-sm font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring">{name}</h3>
      <Badge variant={connected ? 'success' : peer.link === 'waiting' ? 'info' : 'secondary'}>{linkText[peer.link]}</Badge>
      {report && headline(report) !== 'in_sync' && <StatusBadge status={headline(report)} />}
      <span className="ml-auto flex gap-2">
        {over && ssh && <Button variant="outline" size="sm" aria-label={`Ask ${name} again`} onClick={() => askAgain(ssh.destination)}>Ask again</Button>}
        <Confirm label={peer.link === 'waiting' ? 'Cancel request' : over ? 'Remove' : 'End link'} ariaLabel={peer.link === 'waiting' ? `Cancel request to ${name}` : over ? `Remove ${name}` : `End link to ${name}`} title={peer.link === 'waiting' ? `Cancel the request to ${name}?` : over ? `Remove ${name} from this list?` : `End the link to ${name}?`} confirmLabel={peer.link === 'waiting' ? 'Cancel request' : over ? 'Remove' : 'End link'} cancelLabel={peer.link === 'waiting' ? 'Keep waiting' : undefined} failure={peer.link === 'waiting' ? 'Request not cancelled' : over ? `${name} not removed` : 'Link not ended'}
          description={<>{peer.link === 'waiting' ? 'Nothing was exchanged yet.' : over ? <>The link has already ended. Everything {name} sent stays here.</> : <>The two Machines stop exchanging commits. Everything {name} already sent stays here.</>} SSH access isn't touched: to end that too, remove {peer.destinations.length ? <>this Machine's key from ~/.ssh/authorized_keys on {name}</> : <>{name}'s key from ~/.ssh/authorized_keys on this Machine</>}.</>}
          action={async () => changed(await api.removePeer(peer.id))} onDone={removed} /></span>
    </div>
    <p className="text-sm text-muted-foreground">
      {peer.link === 'waiting' ? <>On {name}, open Machines and confirm the code <code className="font-mono text-foreground">{peer.code}</code></> : over ? <>
        {name}'s user {peer.link === 'declined' ? 'turned the link down' : 'ended the link'}. Nothing is sent there until you ask again.</> : <>
        {report && syncText[peer.sync]}{issues && ` · ${issues}`}{!connected && <>{report && ' · '}Last seen <When seconds={peer.last_contact ?? null} />{report && ', and shown as it was then'}</>}</>}</p>
    {!connected && !over && (peer.destinations.length ? peer.destinations.map(to => <CheckConnection key={to.destination} machine={peer.id} name={name} destination={to.destination} known={to.problem} only={peer.destinations.length === 1} />) : peer.problem && <Problem problem={peer.problem} />)}
    {agreed(peer) && !over && <label className="flex items-center gap-2 text-sm">
      <Checkbox checked={peer.may_manage} disabled={manage.pending} onCheckedChange={allow => void manage.run(() => api.letPeerManage(peer.id, allow), changed)} />
      Let {name} choose which Skills and Rules this Machine's Harnesses get</label>}
    <ErrorNotice error={manage.error} />
    <Collapsible><CollapsibleTrigger render={<Button variant="ghost" size="sm" className="group/details -ml-2" aria-label={`Details of ${name}`} />}>
      <ChevronRight data-icon="inline-start" className="transition-transform group-data-panel-open/details:rotate-90" />Details</CollapsibleTrigger>
      <CollapsibleContent className="pt-2"><Details rows={[
        ['Identity', <code className="font-mono text-xs break-all">{peer.id}</code>],
        ['Connection', peer.destinations.length ? <Destinations peer={peer} name={name} changed={changed} /> : 'It connects to this Machine'],
        ['Assignment', peer.manageable ? `This Machine may change what ${name}'s Harnesses get` : `Only ${name} may change it`],
        ...(report ? [['Last commit', <code className="font-mono text-xs">{shortSha(report.baseline)}</code>], ['Harnesses', report.harnesses.map(harness => harness.name).join(', ') || 'None'],
          ['Draft', itemNames(report.drafts) || 'No changes']] as [string, ReactNode][] : []),
      ]} /></CollapsibleContent></Collapsible>
  </li>;
}

// `target`: a Machine another screen asked for; every new object is applied.
export function Machines({ peers, status, changed, target, connect = 0 }: { peers: Resource<PeersView>; status: StatusView; changed: () => void; target?: { id: string }; connect?: number }) {
  const [connecting, setConnecting] = useState(connect > 0), [again, setAgain] = useState('');
  const open = (destination: string) => { setAgain(destination); setConnecting(true); };
  useEffect(() => { if (connect) setConnecting(true); }, [connect]);
  const title = useRef<HTMLButtonElement>(null), shown = useRef<{ id: string }>(undefined);
  const view = peers.data;
  useEffect(() => {
    if (!target || !view || shown.current === target) return;
    shown.current = target;
    const row = document.getElementById(`machine-${target.id}`);
    // After the App moved the focus to this screen's title.
    requestAnimationFrame(() => { row?.scrollIntoView?.({ block: 'center' }); row?.focus({ preventScroll: true }); });
  }, [target, view]);
  const update = (next: PeersView) => { peers.setData(next); changed(); };
  return <><ErrorNotice title="Could not read the linked Machines" error={peers.error} read={peers} />
    {view && <PeerRequests requests={view.requests} answered={update} />}
    <Panel label="Linked Machines"><PanelToolbar><SectionTitle>Linked Machines</SectionTitle>
      <Button ref={title} className="ml-auto" onClick={() => open('')}>Connect a Machine</Button></PanelToolbar>
      {!view ? !peers.error && <div className="p-3.5"><Loading rows={2} /></div> : view.peers.length
        ? <ul aria-label="Linked Machines" className="divide-y">{[...view.peers].sort((a, b) => a.name.localeCompare(b.name)).map(peer => <Peer key={peer.id} peer={peer} view={view} changed={update} removed={() => title.current?.focus()} askAgain={open} />)}</ul>
        : <Nothing className="rounded-none border-0" icon={Monitor} title="No linked Machines">{status.machine_id} works on its own. Connect another Machine over SSH and commits reach it directly, with no server between. <MachinesDocs>How to connect two Machines</MachinesDocs></Nothing>}
    </Panel>
    {view && <p className="text-xs text-muted-foreground">This Machine is {view.machine.name}, <code className="font-mono break-all">{view.machine.id}</code>{view.listener && !view.listener.problem && <>. Linked Machines can connect to <code className="font-mono break-all">sk1ll://{view.listener.address}</code> without SSH</>}</p>}
    {view?.listener?.problem && <p role="status" className="text-xs text-warning-foreground">Linked Machines can connect over SSH only: {view.listener.problem}</p>}
    <Dialog open={connecting} onOpenChange={setConnecting}>{/* Its top stays put, so an answer that makes it taller moves nothing the user is reading. */}<DialogContent className="top-[8dvh] max-h-[calc(92dvh-1rem)] translate-y-0 sm:max-w-xl" finalFocus={title}><DialogHeader><DialogTitle>Connect a Machine</DialogTitle>
      <DialogDescription>0xSk1ll connects over SSH with the access you already have. The other Machine has to agree once.</DialogDescription></DialogHeader>
      <ConnectMachine peers={peers} initial={again} /></DialogContent></Dialog>
  </>;
}
