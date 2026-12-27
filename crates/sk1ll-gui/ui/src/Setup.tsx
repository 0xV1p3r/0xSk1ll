import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { ArrowLeft, Check, ChevronRight, LoaderCircle } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { ThemeSelector } from '@/components/theme-selector';
import wordmarkDark from '@branding/wordmark-dark.svg';
import wordmarkLight from '@branding/wordmark-light.svg';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { useMutation, useResource, type Resource } from './hooks';
import { ConnectMachine, MachinesDocs, PeerRequests } from './Machines';
import { plural } from './model';
import { Details, ErrorNotice, Loading, Notice, Panel, PanelToolbar, Pending, SectionTitle } from './shared';
import type { AdoptedCandidate, ContentEntry, DaemonStarted, HarnessCandidate, HarnessChoice, PeersView, ServiceManager, StatusView } from './types';

export function Wordmark() {
  return <div className="mb-3 w-44"><img src={wordmarkLight} alt="0xSk1ll" className="block h-auto w-full dark:hidden" /><img src={wordmarkDark} alt="0xSk1ll" className="hidden h-auto w-full dark:block" /></div>;
}
export function CopyCommand({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => { if (!copied) return; const timer = setTimeout(() => setCopied(false), 2000); return () => clearTimeout(timer); }, [copied]);
  return <div><div className="flex items-center gap-2"><pre className="min-w-0 flex-1 overflow-auto rounded-md border bg-muted px-3 py-2 font-mono text-xs">{command}</pre><Button variant="outline" size="sm" aria-label={`Copy ${command}`} onClick={() => { void (async () => { try { await navigator.clipboard.writeText(command); setCopied(true); setError(''); } catch (e) { setError(errorMessage(e)); } })(); }}>{copied ? 'Copied' : 'Copy'}</Button></div><span role="status" className="sr-only">{copied ? 'Command copied' : ''}</span><ErrorNotice error={error} /></div>;
}
// Every pre-app screen: one centred card with the wordmark.
function Frame({ title, description, step, children, wide = false, focusTitle = !!step, theme = true }: { title: string; description: ReactNode; step?: string; children: ReactNode; wide?: boolean; focusTitle?: boolean; theme?: boolean }) {
  // Each step, and each page after joining, replaces the button that led to it, so its title takes the focus.
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => { if (focusTitle) heading.current?.focus(); }, [focusTitle, title]);
  return <main className="relative grid min-h-svh place-items-center bg-muted/40 p-6">
    {theme && <div className="absolute top-4 right-4"><ThemeSelector /></div>}
    <Card className={cn('w-full', wide ? 'max-w-xl' : 'max-w-lg')}>
      <CardHeader><Wordmark />{step && <p className="text-xs text-muted-foreground">{step}</p>}<h1 ref={heading} tabIndex={-1} className="text-xl leading-snug font-medium outline-none">{title}</h1>
        <CardDescription>{description}</CardDescription></CardHeader>
      <CardContent className="flex flex-col gap-4 text-sm">{children}</CardContent>
    </Card>
  </main>;
}

// What to run by hand for each platform's user service; the background process logs to the cache dir.
const serviceCommands: Record<ServiceManager, { name: string; start: string; restart: string; log: string; processLog: string }> = {
  systemd: { name: 'systemd user service', start: 'systemctl --user start sk1ll-daemon', restart: 'systemctl --user restart sk1ll-daemon',
    log: 'journalctl --user -u sk1ll-daemon -n 50', processLog: 'tail -n 50 ~/.cache/sk1ll/daemon.log' },
};

type Connection = { socket: string; error: string; apiMismatch?: boolean };
/** The connection page over the App, which stays mounted with its open dialogs and typed text until the Daemon is back. */
export function ConnectionLayer(props: Connection) {
  const layer = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = layer.current!, previous = document.activeElement;
    // A modal <dialog> covers every z-index, also of what opens later, and makes the rest inert. jsdom can't show one.
    if (dialog.showModal) dialog.showModal(); else dialog.setAttribute('open', '');
    // Escape would close the App's dialog below.
    const escape = (event: KeyboardEvent) => { if (event.key === 'Escape') { event.preventDefault(); event.stopImmediatePropagation(); } };
    window.addEventListener('keydown', escape, true);
    return () => {
      window.removeEventListener('keydown', escape, true);
      if (dialog.close) dialog.close(); else dialog.removeAttribute('open');
      if (previous instanceof HTMLElement && previous !== document.body && previous.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);
  return createPortal(<dialog ref={layer} aria-label="Daemon connection" onCancel={event => event.preventDefault()} className="fixed inset-0 z-[100] m-0 size-full max-h-none max-w-none overflow-auto border-0 bg-background p-0 text-foreground">
    <ConnectionPage {...props} covers /></dialog>, document.body);
}

// `covers`: shown over the App, where the theme menu would open below it.
export function ConnectionPage({ socket, error, apiMismatch = false, covers = false }: Connection & { covers?: boolean }) {
  // Re-read after a failed restart: the unit may have stopped.
  const [serviceRevision, setServiceRevision] = useState(0);
  const service = useResource(api.daemonService, serviceRevision);
  const start = useMutation();
  const [started, setStarted] = useState<DaemonStarted>();
  const [slow, setSlow] = useState(false);
  useEffect(() => { if (!started) return; const timer = setTimeout(() => setSlow(true), 15000); return () => clearTimeout(timer); }, [started]);
  const info = service.data;
  const commands = info && serviceCommands[info.manager];
  const serviceName = 'sk1ll-daemon user service';
  const how = !info?.binary ? '' : info.available ? info.unit ? `Enables and starts the ${serviceName}.`
    : `Installs the ${serviceName} and starts it. It starts again whenever you log in.`
    : 'Runs the Daemon in the background until you log out.';
  const log = started === 'process' ? commands?.processLog : commands?.log;
  if (apiMismatch) return <Frame focusTitle={covers} theme={!covers} title="Restart the Daemon" description="The app and the running Daemon use different local API versions. The connection retries automatically.">
    {info?.restartable
      ? <Button className="self-start" disabled={start.pending} onClick={() => void start.run(() => api.restartDaemon().finally(() => setServiceRevision(n => n + 1)))}><Pending pending={start.pending}>Restart daemon</Pending></Button>
      : !service.loading && <><p>If you started the Daemon in a terminal, stop it there and run:</p><CopyCommand command="sk1ll daemon" />
        {commands && <><p>For a {commands.name}, run:</p><CopyCommand command={commands.restart} /></>}</>}
    <ErrorNotice error={start.error || service.error || error} />
  </Frame>;
  return <Frame focusTitle={covers} theme={!covers} title="Daemon is not running" description="The Daemon keeps this Machine's Harnesses in step and serves this window. The connection retries automatically.">
    {info?.default_socket && info.binary && <div className="flex flex-col items-start gap-2">
      <Button disabled={start.pending || !!started} onClick={() => void start.run(api.startDaemon, setStarted)}>
        <Pending pending={start.pending}>{started ? <><Check data-icon="inline-start" />Daemon started</> : 'Start the Daemon'}</Pending></Button>
      <p className="text-xs text-muted-foreground">{how} <span className="font-mono break-all">{info.binary}</span></p>
      <div className="whitespace-pre-line"><ErrorNotice error={start.error} title="Could not start the Daemon" /></div></div>}
    {info?.default_socket && !info.binary && <Notice title="The sk1ll command is not installed">Install it, for example with <code className="font-mono">cargo install --path crates/sk1ll-cli</code> in the 0xSk1ll source, then start the Daemon here.</Notice>}
    {slow && log && <Notice title="The Daemon has not answered yet">Check its log for the reason:<div><CopyCommand command={log} /></div></Notice>}
    <Collapsible defaultOpen={!info || !info.default_socket || !info.binary} key={String(!!info)}>
      <CollapsibleTrigger render={<Button variant="ghost" size="sm" className="group/start -ml-2" />}><ChevronRight data-icon="inline-start" className="transition-transform group-data-panel-open/start:rotate-90" />Start it yourself</CollapsibleTrigger>
      <CollapsibleContent className="flex flex-col gap-3 pt-2">
        {info && commands && <div className="flex flex-col gap-2"><span className="text-muted-foreground">Start the service</span>
          <CopyCommand command={commands.start} /></div>}
        <div className="flex flex-col gap-2"><span className="text-muted-foreground">Or run it in a terminal</span>
          <CopyCommand command="sk1ll daemon" /></div>
      </CollapsibleContent>
    </Collapsible>
    <p className="text-xs text-muted-foreground">Socket <code className="font-mono break-all">{socket}</code></p>
    <ErrorNotice error={error} />
    <Badge variant="secondary" role="status"><LoaderCircle className="animate-spin" />{started ? 'Waiting for the Daemon…' : 'Reconnecting…'}</Badge>
  </Frame>;
}

type SetupPath = 'local' | 'clone' | 'machine';
const setupPaths: { value: SetupPath; title: string; description: string }[] = [
  { value: 'local', title: 'Start a new skills repo', description: 'Begin on this Machine. You can connect other Machines or add a Git backup later.' },
  { value: 'machine', title: 'Connect to another Machine', description: 'Get the Skills and Rules of a Machine that already runs 0xSk1ll, directly over SSH.' },
  { value: 'clone', title: 'Restore from a Git remote', description: 'Clone a skills repo you keep on GitHub, another Git host or a drive.' },
];

// The Harness choice, saved as it is made. `next` also adds the found config folders that were kept.
function useHarnessChoice() {
  // Owned here so Back and Continue wait for a Harness choice to save. A failed save stays visible but never traps the wizard.
  const save = useMutation();
  // Config folders this app's environment points at: kept ones are added as Harnesses on Continue.
  const [found, setFound] = useState<HarnessCandidate[]>([]);
  // Unchecked ones, by variable and home: a name may go to another folder when the list is read again.
  const [declined, setDeclined] = useState<string[]>([]);
  const kept = found.filter(c => !c.warning && !declined.includes(reviewedKey(c)));
  // Bumped after a save that stopped part way: the step lists again what is a Harness now and what is still found.
  const [revision, setRevision] = useState(0);
  // Until that list is back, Continue would add again what was just saved.
  const [stale, setStale] = useState(false);
  const onFound = useCallback((list: HarnessCandidate[]) => { setFound(list); setStale(false); }, []);
  // The Daemon adds the kept ones in one step, and says why it didn't add any: refused (one overlapping a folder added
  // before it, say), or skipped for what it overlaps now (a Harness turned on meanwhile).
  const next = (then: () => Promise<void>, done: () => void) => void save.run(async () => {
    const relist = () => { setStale(true); setRevision(n => n + 1); };
    let adopted: AdoptedCandidate[] = [];
    try {
      // Only what was shown and kept, as it was shown: the Daemon leaves out anything else it finds now.
      if (kept.length) adopted = await api.adoptHarnessCandidates(kept.map(c => ({ var: c.var, home: c.harness.home ?? '', name: c.name })));
    } catch (error) {
      relist();
      throw error;
    }
    const notAdded = adopted.flatMap(a => a.outcome === 'refused' ? [`${a.candidate.name}: not added: ${a.reason}`]
      : a.outcome === 'skipped' ? [`${a.candidate.name}: not added: ${a.warning}`] : []);
    if (notAdded.length) {
      relist();
      throw new Error(notAdded.join(' '));
    }
    await then();
  }, done);
  return { next, busy: save.pending || stale, pending: save.pending, step: <HarnessStep revision={revision} toggle={save} onFound={onFound} declined={declined} setDeclined={setDeclined} /> };
}

// First run: there is no skills repo yet. One that comes from elsewhere is followed by the Harness review.
export function SetupWizard({ status, peers, onDone }: { status: StatusView; peers: Resource<PeersView>; onDone: () => void }) {
  const [step, setStep] = useState<'path' | 'harnesses' | 'details'>('path');
  const [path, setPath] = useState<SetupPath>('local');
  const [url, setUrl] = useState('');
  const harnesses = useHarnessChoice(), run = useMutation();
  const requests = peers.data?.requests ?? [];
  const asking = requests.length > 0 && <PeerRequests requests={requests} answered={view => { peers.setData(view); showGettingStarted(); }} />;
  const last = 'Step 3 of 3';
  if (step === 'path') return <Frame wide step="Step 1 of 3" title="Set up this Machine" description="0xSk1ll keeps your agent Skills and Rules in one git repo and syncs them into every Harness.">
    {asking}
    <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); run.reset(); setStep(path === 'local' ? 'harnesses' : 'details'); }}>
    <fieldset className="flex flex-col gap-2"><legend className="sr-only">How this Machine starts</legend>
      {setupPaths.map(option => <label key={option.value} className="flex cursor-pointer gap-3 rounded-lg border p-3 has-checked:border-primary has-checked:bg-accent/50 has-[input:focus-visible]:ring-3 has-[input:focus-visible]:ring-ring">
        <input type="radio" name="setup-path" value={option.value} checked={path === option.value} onChange={() => setPath(option.value)} className="mt-0.5 size-4 shrink-0 appearance-none rounded-full border border-control-border bg-card outline-none checked:border-[5px] checked:border-primary" />
        <span className="flex flex-col gap-0.5"><span className="font-medium">{option.title}</span><span className="text-muted-foreground">{option.description}</span></span>
      </label>)}
    </fieldset>
    <div><Button type="submit">Continue</Button></div>
    </form>
  </Frame>;
  if (step === 'harnesses') return <Frame wide step="Step 2 of 3" title="Choose Harnesses" description="Sync places Skills and Rules into each Harness you keep on. Harnesses are saved in this Machine's machine.toml.">
    {harnesses.step}
    <div className="flex gap-2"><Button variant="outline" disabled={harnesses.pending} onClick={() => setStep('path')}><ArrowLeft data-icon="inline-start" />Back</Button><Button disabled={harnesses.busy} onClick={() => harnesses.next(async () => {}, () => setStep('details'))}>Continue</Button></div>
  </Frame>;
  const back = <Button type="button" variant="outline" disabled={run.pending} onClick={() => setStep(path === 'local' ? 'harnesses' : 'path')}><ArrowLeft data-icon="inline-start" />Back</Button>;
  if (path === 'local') return <Frame wide step={last} title="Create the skills repo" description="An empty git repo for this Machine's Skills and Rules. Commits stay on this Machine until you connect another one or add a Git backup.">
    <Details rows={[['Repository', <code className="font-mono text-xs break-all">{status.repo}</code>]]} />
    <ErrorNotice error={run.error} />
    <div className="flex gap-2">{back}<Button disabled={run.pending} onClick={() => void run.run(api.init, onDone)}><Pending pending={run.pending}>Create skills repo</Pending></Button></div>
  </Frame>;
  if (path === 'machine') return <Frame wide step="Step 2 of 3" title="Connect to another Machine" description="Both Machines agree once. Then this one gets a copy of the other's skills repo, and you choose its Harnesses.">
    {asking}
    <ConnectMachine peers={peers} forRepo footer={<Button type="button" variant="outline" onClick={() => setStep('path')}><ArrowLeft data-icon="inline-start" />Back</Button>} />
    <p className="text-xs text-muted-foreground">If only the other Machine can reach this one, connect from there instead; its request shows here. <MachinesDocs>How to connect two Machines</MachinesDocs></p>
  </Frame>;
  return <Frame wide step="Step 2 of 3" title="Restore from a Git remote" description="Clones the repo and keeps the remote as this Machine's Git backup. You choose the Harnesses next.">
    <form className="flex flex-col gap-4" onSubmit={event => { event.preventDefault(); void run.run(() => api.cloneRepo(url.trim()), onDone); }}>
      <Field><FieldLabel htmlFor="clone-url">Git remote</FieldLabel><Input id="clone-url" required autoComplete="off" spellCheck={false} placeholder="git@github.com:me/skills.git" value={url} disabled={run.pending} aria-describedby="clone-url-hint" onChange={event => setUrl(event.target.value)} />
        <FieldDescription id="clone-url-hint">Any URL or path that <code className="font-mono">git clone</code> takes. It brings the committed Skills and Rules, not another Machine's Draft, Assignment or Harness settings.</FieldDescription></Field>
      <ErrorNotice error={run.error} title="Could not clone the repo" />
      <div className="flex gap-2">{back}<Button type="submit" disabled={run.pending}><Pending pending={run.pending}>Clone</Pending></Button></div>
    </form>
  </Frame>;
}

/** After a repo came from elsewhere: nothing goes into a Harness until the user agrees which ones get it. */
export function HarnessReview({ entries, onDone }: { entries: ContentEntry[] | undefined; onDone: () => void }) {
  const harnesses = useHarnessChoice();
  const count = entries?.filter(entry => entry.type !== 'unmanaged').length;
  return <Frame wide step="Last step" title="Choose Harnesses" description={`The skills repo is here${count ? `, with ${plural(count, 'Skill or Rule', 'Skills and Rules')}` : ''}. Nothing was placed yet. Its Skills and Rules go into each Harness you keep on.`}>
    {harnesses.step}
    <p className="text-muted-foreground">Everything is on in those Harnesses at first. Turn single items off under Assignment.</p>
    <div><Button disabled={harnesses.busy} onClick={() => harnesses.next(api.confirmHarnesses, onDone)}><Pending pending={harnesses.pending}>Place Skills and Rules</Pending></Button></div>
  </Frame>;
}

const loadSetupCandidates = () => api.harnessCandidates();
const reviewedKey = (c: HarnessCandidate) => `${c.var}\0${c.harness.home ?? ''}`;

function HarnessStep({ revision, toggle, onFound, declined, setDeclined }: {
  revision: number; toggle: ReturnType<typeof useMutation>; onFound: (found: HarnessCandidate[]) => void; declined: string[]; setDeclined: (update: (declined: string[]) => string[]) => void;
}) {
  const choices = useResource(api.setupHarnesses, revision);
  const candidates = useResource(loadSetupCandidates, revision);
  const [changing, setChanging] = useState<string>();
  useEffect(() => { if (!candidates.loading) onFound(candidates.data ?? []); }, [candidates.data, candidates.loading, onFound]);
  if (choices.loading && !choices.data) return <Loading rows={2} />;
  const found = candidates.data ?? [];
  const shown = choices.data?.filter(choice => choice.installed || choice.enabled) ?? [];
  const missing = choices.data?.filter(choice => !choice.installed && !choice.enabled) ?? [];
  const set = (choice: HarnessChoice, enabled: boolean) => { setChanging(choice.name); void toggle.run(() => api.setSetupHarness(choice.name, enabled), next => choices.setData(next)).finally(() => setChanging(undefined)); };
  return <div className="flex flex-col gap-3">
    <ErrorNotice error={choices.error || candidates.error || toggle.error} />
    {choices.data && !shown.length && !found.length && <Notice title="No Harnesses found">Install an agent tool such as Claude Code or Codex, or add a Harness to machine.toml. You can continue now and sync later.</Notice>}
    {shown.length > 0 && <ul className="flex flex-col divide-y rounded-lg border" aria-label="Harnesses">{shown.map(choice => <li key={choice.name}>
      <label className="flex cursor-pointer items-start gap-3 p-3">
        <Checkbox className="mt-0.5" checked={choice.enabled} disabled={toggle.pending || (!!choice.setup_warning && !choice.enabled)} aria-label={`Sync ${choice.name}`} onCheckedChange={enabled => set(choice, enabled)} />
        <span className="flex min-w-0 flex-col gap-0.5"><span className="flex items-center gap-2 font-medium">{choice.name}{changing === choice.name && <LoaderCircle aria-hidden className="size-3.5 animate-spin" />}</span>
          <span className="font-mono text-xs break-all text-muted-foreground">{[choice.harness.skills, choice.harness.instructions].filter(Boolean).join(' · ') || 'Nothing to sync'}</span>{choice.setup_warning && <span className="text-sm text-muted-foreground">{choice.setup_warning}</span>}</span>
      </label></li>)}</ul>}
    {found.length > 0 && <div className="flex flex-col gap-1.5"><p className="text-sm font-medium">Other config folders, set in this app's environment</p>
      <ul className="flex flex-col divide-y rounded-lg border" aria-label="Config folders found in the environment">{found.map(c => <li key={c.name}>
        <label className="flex cursor-pointer items-start gap-3 p-3">
          <Checkbox className="mt-0.5" checked={!c.warning && !declined.includes(reviewedKey(c))} disabled={!!c.warning || toggle.pending} aria-label={`Sync ${c.name}`}
            onCheckedChange={on => setDeclined(keys => on ? keys.filter(key => key !== reviewedKey(c)) : [...keys, reviewedKey(c)])} />
          <span className="flex min-w-0 flex-col gap-0.5"><span className="font-medium">{c.name}</span>
            <span className="text-xs text-muted-foreground">{c.harness.kind} in <code className="font-mono break-all">{c.harness.home}</code>, from {c.var}</span>
            <span className="font-mono text-xs break-all text-muted-foreground">{[c.harness.skills, c.harness.instructions].filter(Boolean).join(' · ')}</span>
            {c.warning && <span className="text-sm text-muted-foreground">Not offered: it {c.warning}.</span>}</span>
        </label></li>)}</ul></div>}
    {shown.length > 0 && shown.every(choice => !choice.enabled) && <p className="text-muted-foreground" role="status">Nothing is synced until you keep at least one Harness on.</p>}
    {missing.length > 0 && <p className="text-xs text-muted-foreground">Not found on this Machine: {missing.map(choice => choice.name).join(', ')}</p>}
  </div>;
}

const gettingStartedKey = 'sk1ll-getting-started';
export const showGettingStarted = () => { try { localStorage.setItem(gettingStartedKey, 'show'); } catch { /* Storage may be unavailable. */ } };
export const gettingStartedShown = () => { try { return localStorage.getItem(gettingStartedKey) === 'show'; } catch { return false; } };
const hideGettingStarted = () => { try { localStorage.removeItem(gettingStartedKey); } catch { /* Storage may be unavailable. */ } };

// Shown in the Library after the setup wizard until every step is done or it is dismissed.
export function GettingStarted({ status, entries, linked, connect, setUpBackup, addImport, newSkill, newRule, showUnmanaged, reviewDraft, reopened, onDismiss, onShown }: {
  status: StatusView; entries: ContentEntry[] | undefined; linked: boolean; connect: () => void; setUpBackup: () => void;
  reopened: boolean; onDismiss: () => void; onShown: (shown: boolean) => void; addImport: () => void; newSkill: () => void; newRule: () => void; showUnmanaged: () => void; reviewDraft: () => void;
}) {
  const [visible, setVisible] = useState(() => reopened || gettingStartedShown());
  const unmanaged = entries?.filter(entry => entry.type === 'unmanaged').length ?? 0;
  const added = !!entries?.some(entry => entry.type !== 'unmanaged');
  const { blocked, clashes } = status.report;
  const committed = status.draft_commit_complete;
  const waiting = !committed && (blocked || clashes.length) ? 'Blocked by the new Baseline' : '';
  // Optional steps never keep the checklist open: some Unmanaged skills are meant to stay that way.
  const steps: { title: string; done: boolean; optional?: boolean; note?: string; action?: ReactNode }[] = [
    { title: 'Add a Skill or Rule', done: added,
      action: <><Button size="sm" onClick={addImport}>Add Import</Button><Button size="sm" variant="outline" onClick={newSkill}>New Skill</Button><Button size="sm" variant="outline" onClick={newRule}>New Rule</Button></> },
    ...(unmanaged ? [{ title: `Adopt ${plural(unmanaged, 'Unmanaged skill')} already in your Harnesses`, done: false, optional: true,
      action: <Button size="sm" variant="outline" onClick={showUnmanaged}>Show</Button> }] : []),
    { title: 'Commit your Draft', done: committed, note: waiting || undefined,
      action: <Button size="sm" variant="outline" onClick={reviewDraft}>Review Draft</Button> },
    { title: 'Connect another Machine', done: linked, optional: true, action: <Button size="sm" variant="outline" onClick={connect}>Connect</Button> },
    { title: 'Set up a Git backup', done: !!status.backup, optional: true, action: <Button size="sm" variant="outline" onClick={setUpBackup}>Set up</Button> },
  ];
  const known = !!entries;
  const required = steps.filter(step => !step.optional);
  const finished = known && required.every(step => step.done);
  // Reopening a finished checklist keeps it open; one with steps left still closes when they're done.
  const [sawUnfinished, setSawUnfinished] = useState(false);
  useEffect(() => { if (known && !finished) setSawUnfinished(true); }, [known, finished]);
  const keepOpen = reopened && !sawUnfinished;
  useEffect(() => { if (visible && finished && !keepOpen) { hideGettingStarted(); setVisible(false); onDismiss(); } }, [visible, finished, keepOpen, onDismiss]);
  const shown = visible && (!finished || keepOpen);
  // Before paint: the empty Library drops its own buttons while these show.
  useLayoutEffect(() => { onShown(shown); return () => onShown(false); }, [shown, onShown]);
  if (!shown) return null;
  return <Panel label="Getting started"><PanelToolbar><SectionTitle>Getting started</SectionTitle>
    <span className="text-xs text-muted-foreground tabular-nums">{required.filter(step => step.done).length} of {required.length} done</span>
    <Button variant="ghost" size="sm" className="ml-auto" onClick={() => { hideGettingStarted(); setVisible(false); onDismiss(); }}>Dismiss</Button></PanelToolbar>
    <ol className="divide-y">{steps.map(step => <li key={step.title} className="flex flex-wrap items-center gap-3 px-3.5 py-2.5">
      <span aria-hidden className={cn('grid size-5 shrink-0 place-items-center rounded-full border', step.done && 'border-success bg-success text-background')}>{step.done && <Check className="size-3" />}</span>
      <span className={cn('min-w-0 flex-1 text-sm', step.done && 'text-muted-foreground line-through')}>{step.title}{step.optional && <Badge variant="secondary" className="ml-2">Optional</Badge>}{step.note && <span className="block text-xs text-muted-foreground">{step.note}</span>}<span className="sr-only">{step.done ? ', done' : step.optional ? ', optional' : ', to do'}</span></span>
      {!step.done && <div className="flex gap-2">{step.action}</div>}
    </li>)}</ol>
  </Panel>;
}
