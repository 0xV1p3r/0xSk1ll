import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { ArrowDownToLine, BookOpen, FilePen, History, LayoutGrid, LoaderCircle, RefreshCw, Search, Server, Settings as SettingsIcon, TriangleAlert } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Alert, AlertTitle } from '@/components/ui/alert';
import { Separator } from '@/components/ui/separator';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import {
  Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarInset,
  SidebarMenu, SidebarMenuBadge, SidebarMenuButton, SidebarMenuItem, SidebarProvider, SidebarRail, SidebarTrigger, useSidebar,
} from '@/components/ui/sidebar';
import { ThemeSelector } from '@/components/theme-selector';
import symbol from '@branding/symbol.svg';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { toast, ToastProvider } from './toast';
import { CommandPalette } from './CommandPalette';
import { Fleet } from './Fleet';
import { Matrix } from './Matrix';
import { Draft } from './Draft';
import { Conflicts } from './Conflicts';
import { Imports } from './Imports';
import { Log } from './Log';
import { Skills, type SkillsHandoff } from './Skills';
import { canLeaveFile, type FileEditState } from './SkillFile';
import { useResource } from './hooks';
import { allTopics, eventTopics, type Topic } from './invalidation';
import { needsAttention, plural, pullToast, pushToast } from './model';
import { SyncDialog } from './SyncDialogs';
import { Settings, ownScope } from './Settings';
import { VersionNotices } from './VersionNotices';
import { AppUpdateNotice, UpdateToServerRelease } from './AppUpdate';
import { checkAtStartup, checkForUpdate } from './updateStore';
import { version as appVersion } from '../package.json';
import { ConnectionPage, GettingStarted, RestartingPage, SetupWizard, StartingAssignment, Wordmark, showGettingStarted, type SetupResult } from './Setup';
import { ErrorNotice, Loading, Notice } from './shared';
import type { CommandError, DaemonConnection, StatusView } from './types';

const screens = {
  Fleet: { icon: Server, group: 'Fleet', description: 'Machines sharing this Baseline. Reports refresh live and every 15 seconds.' },
  'Assignment matrix': { icon: LayoutGrid, group: 'Fleet', description: 'Assignment takes effect immediately. Explicit toggles override a Harness default.' },
  'Assignment log': { icon: History, group: 'Fleet', description: 'Assignment log, newest first. Restore applies an entry\'s previous value and adds a new log entry.' },
  Library: { icon: BookOpen, group: 'This Machine', description: '' },
  Draft: { icon: FilePen, group: 'This Machine', description: 'Commit saves your changes here and pushes them to the fleet when connected.' },
  Conflicts: { icon: TriangleAlert, group: 'This Machine', description: 'Compare local edits and recovered files before deciding what to keep.' },
  Imports: { icon: ArrowDownToLine, group: 'This Machine', description: 'Available upstream updates. Review each update in the Draft before Commit.' },
  Settings: { icon: SettingsIcon, group: 'Settings', description: 'Harnesses, Fleet membership, and the Daemon connection for this Machine.' },
} as const;
type Screen = keyof typeof screens;
const screenHash = (screen: Screen) => `#/${screen.toLowerCase().replaceAll(' ', '-')}`;
export const screenFromHash = (hash: string): Screen => (Object.keys(screens) as Screen[]).find(screen => screenHash(screen) === hash) ?? 'Library';
const visibleScreens = (status: StatusView) => (Object.keys(screens) as Screen[]).filter(name => status.mode !== 'standalone' || (name !== 'Fleet' && name !== 'Assignment log'));
const screenLabel = (name: Screen, status: StatusView) => status.mode === 'standalone' && name === 'Assignment matrix' ? 'Assignment' : name;
const connectionLabel = (connection: StatusView['connection']) => { const text = connection.replaceAll('_', ' '); return text.charAt(0).toUpperCase() + text.slice(1); };
// Toasts have the dialog role too, so look for the dialog component.
const openDialogs = () => [...document.querySelectorAll<HTMLElement>('[data-slot="dialog-content"]')];
const sidebarKey = 'sk1ll-sidebar-open';
function storedSidebar() {
  try { const value = localStorage.getItem(sidebarKey); return value === 'true' ? true : value === 'false' ? false : null; } catch { return null; }
}
export function AppSidebar({ screen, setScreen, status, attention, unmanagedCount, importUpdates = 0, importErrors = 0 }: { screen: Screen; setScreen: (screen: Screen) => void; status: StatusView; attention: number; unmanagedCount: number; importUpdates?: number; importErrors?: number }) {
  const { isMobile, setOpenMobile } = useSidebar();
  const drafts = status.report.drafts.length, conflicts = status.report.conflicts.length;
  const badges: Partial<Record<Screen, { count: number; label: string; warning?: boolean }>> = {
    Fleet: { count: attention, label: attention === 1 ? '1 machine needs attention' : `${attention} machines need attention`, warning: true },
    Library: { count: unmanagedCount, label: `${plural(unmanagedCount, 'Unmanaged skill')} to adopt` },
    Draft: { count: drafts, label: plural(drafts, 'Draft item') },
    Conflicts: { count: conflicts, label: `${plural(conflicts, 'Conflict')} to resolve`, warning: true },
    Imports: { count: importUpdates + importErrors, warning: importErrors > 0,
      label: [importUpdates && plural(importUpdates, 'Import update'), importErrors && plural(importErrors, 'failed check')].filter(Boolean).join(', ') },
  };
  const item = (name: Screen) => {
    const Icon = screens[name].icon;
    const badge = badges[name];
    return <SidebarMenuItem key={name}>
      <SidebarMenuButton isActive={screen === name} tooltip={screenLabel(name, status)} aria-current={screen === name ? 'page' : undefined}
        onClick={() => { if (isMobile) setOpenMobile(false); setScreen(name); }}><Icon /><span>{screenLabel(name, status)}</span></SidebarMenuButton>
      {!!badge?.count && <span aria-hidden className={cn('pointer-events-none absolute top-1 right-1 hidden size-2 rounded-full group-data-[collapsible=icon]:block', badge.warning ? 'bg-warning' : 'bg-brand-ink')} />}
      {!!badge?.count && <SidebarMenuBadge className={cn(badge.warning ? 'bg-warning/13 text-warning-foreground' : 'bg-brand-soft text-brand-ink')} aria-label={badge.label}>{badge.count}</SidebarMenuBadge>}
    </SidebarMenuItem>;
  };
  const group = (label: string) => visibleScreens(status).filter(name => (status.mode === 'standalone' && name === 'Assignment matrix' ? 'This Machine' : screens[name].group) === label);
  return <Sidebar collapsible="icon">
    <SidebarHeader><div className="flex h-12 items-center gap-2 overflow-hidden rounded-md p-2 group-data-[collapsible=icon]:size-8! group-data-[collapsible=icon]:p-0!">
      <img src={symbol} alt="0xSk1ll" className="size-8 shrink-0 object-contain" />
      <div className="grid min-w-0 flex-1 gap-1 text-left text-sm leading-tight group-data-[collapsible=icon]:hidden"><span aria-hidden className="truncate font-semibold">0xSk1ll</span>
        <span className="truncate font-mono text-[11px] text-muted-foreground">{status.machine_id}</span></div>
    </div></SidebarHeader>
    <SidebarContent><nav aria-label="Main navigation" className="contents">
      {(status.mode === 'standalone' ? ['This Machine'] : ['This Machine', 'Fleet']).map(label => <SidebarGroup key={label}><SidebarGroupLabel className="group-data-[collapsible=icon]:pointer-events-none">{label}</SidebarGroupLabel>
        <SidebarGroupContent><SidebarMenu>{group(label).map(item)}</SidebarMenu></SidebarGroupContent></SidebarGroup>)}
      <SidebarGroup className="mt-auto"><SidebarGroupContent><SidebarMenu>{item('Settings')}</SidebarMenu></SidebarGroupContent></SidebarGroup>
    </nav></SidebarContent>
    <SidebarFooter />
    <SidebarRail />
  </Sidebar>;
}

export function App() {
  const [requestedScreen, setScreen] = useState<Screen>(() => screenFromHash(window.location.hash));
  const [syncOpen, setSyncOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const sidebarPreference = useRef(storedSidebar());
  const [sidebarOpen, setSidebarOpen] = useState(() => sidebarPreference.current ?? window.innerWidth >= 1000);
  const changeSidebar = useCallback((open: boolean) => {
    sidebarPreference.current = open; setSidebarOpen(open);
    try { localStorage.setItem(sidebarKey, String(open)); } catch { return; }
  }, []);
  const [skillsHandoff, setSkillsHandoff] = useState<SkillsHandoff>({});
  // Each request increments, so the dialog opens again even when Imports is already shown.
  const [openAdd, setOpenAdd] = useState(0);
  const [matrixTarget, setMatrixTarget] = useState<{ item: string; harness: string }>();
  const [status, setStatus] = useState<StatusView>();
  const [checklist, setChecklist] = useState(0);
  const [checklistReopened, setChecklistReopened] = useState(false);
  const [fleetTarget, setFleetTarget] = useState<{ id: string; visit: number }>();
  const [apiMismatch, setApiMismatch] = useState('');
  const closeChecklist = useCallback(() => setChecklistReopened(false), []);
  const [reachable, setReachable] = useState<boolean>();
  const [error, setError] = useState('');
  const [socket, setSocket] = useState('Default Daemon socket');
  const [revisions, setRevisions] = useState({ content: 0, imports: 0, fleet: 0, history: 0 });
  const requestStatus = useRef<(manual: boolean) => void>(() => {});
  const invalidate = useCallback((topics: Topic[], manual = false) => {
    if (topics.includes('status')) requestStatus.current(manual);
    setRevisions(value => {
      const next = { ...value };
      for (const topic of topics) if (topic !== 'status') next[topic]++;
      return next;
    });
  }, []);
  const changed = useCallback(() => invalidate(allTopics), [invalidate]);
  const revision = revisions.content;
  const standalone = status?.mode === 'standalone';
  const screen = standalone && (requestedScreen === 'Fleet' || requestedScreen === 'Assignment log') ? 'Library' : requestedScreen;
  const ready = !!status && status.repo_ready !== false;
  // Set when setup joins a Fleet: the Daemon restarts, then the Machine needs a starting Assignment.
  const [joinedAt, setJoinedAt] = useState<number>();
  const [startingAssignment, setStartingAssignment] = useState(false);
  const setupDone = (result: SetupResult) => {
    showGettingStarted();
    if (result.joined) { setJoinedAt(Date.now()); setStartingAssignment(!result.copied); }
    changed();
  };
  useEffect(() => {
    if (joinedAt === undefined) return;
    if (status?.mode === 'joined') { setJoinedAt(undefined); return; }
    // Give up waiting so a Daemon that fails to restart gets the start screen.
    const timer = setTimeout(() => setJoinedAt(undefined), 30000);
    return () => clearTimeout(timer);
  }, [joinedAt, status?.mode]);
  const skills = useResource(api.skills, revision, undefined, ready);
  const refreshSkills = skills.refresh;
  useEffect(() => {
    if (!ready || screen !== 'Library' || reachable === false || apiMismatch) return;
    // Unmanaged skills can change without changing any daemon status fields.
    const timer = setInterval(() => void refreshSkills(), 15000);
    return () => clearInterval(timer);
  }, [ready, screen, reachable, apiMismatch, refreshSkills]);
  const imports = useResource(api.imports, revisions.imports, undefined, ready);
  const fleet = useResource(api.fleet, revisions.fleet, undefined, !!status && !standalone);
  const refreshFleet = fleet.refresh;
  const refreshImports = imports.refresh;
  const [refreshPending, setRefreshPending] = useState(false);
  const runAction = async (action: () => Promise<{ title: string; description?: string; tone?: 'destructive' }>) => {
    try { toast(await action()); changed(); } catch (e) { toast({ title: 'Action failed', description: errorMessage(e), tone: 'destructive' }); }
  };
  const heading = useRef<HTMLHeadingElement>(null);
  const navigated = useRef(false);
  const fileEditState = useRef<FileEditState>('clean');
  // Once per run, unless turned off in Settings; builds that can't update themselves skip it.
  useEffect(() => { checkAtStartup(); }, []);
  const navigate = useCallback((next: Screen, machine?: string) => {
    if (!canLeaveFile(fileEditState.current)) return false;
    // Already there: no screen change will move the focus.
    if (next === screen) requestAnimationFrame(() => { if (document.activeElement === document.body) heading.current?.focus(); }); else navigated.current = true;
    setMatrixTarget(undefined);
    setFleetTarget(previous => machine ? { id: machine, visit: (previous?.visit ?? 0) + 1 } : undefined);
    setOpenAdd(0);
    setSkillsHandoff({});
    setScreen(next);
    window.location.hash = screenHash(next);
    if (!standalone && (next === 'Fleet' || next === 'Assignment log' || next === 'Settings')) void refreshFleet();
    if (next === 'Imports') void refreshImports();
    if (next === 'Library' && ready) void refreshSkills();
    return true;
  }, [ready, screen, standalone, refreshSkills, refreshFleet, refreshImports]);
  const rejoin = () => {
    if (!navigate('Settings')) return;
    // After Settings has rendered and taken the focus.
    requestAnimationFrame(() => requestAnimationFrame(() => { const field = document.getElementById('join-code'); field?.scrollIntoView?.({ block: 'center' }); field?.focus(); }));
  };
  const rejoinLabel = screen === 'Settings' ? 'Enter join code' : 'Rejoin in Settings';
  useEffect(() => {
    const hashchange = () => { const next = screenFromHash(window.location.hash); if (next !== screen && !navigate(next)) window.history.replaceState(null, '', screenHash(screen)); };
    window.addEventListener('hashchange', hashchange);
    return () => window.removeEventListener('hashchange', hashchange);
  }, [navigate, screen]);
  useEffect(() => {
    let wide = window.innerWidth >= 1000;
    const resize = () => {
      const next = window.innerWidth >= 1000;
      if (next !== wide) setSidebarOpen(next && (sidebarPreference.current ?? true));
      wide = next;
    };
    const keydown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') { event.preventDefault(); setPaletteOpen(value => !value); }
      if (event.key === '/' && !event.metaKey && !event.ctrlKey && !event.altKey && !(event.target instanceof HTMLElement && event.target.closest('input, textarea, select, [contenteditable="true"]')) && !openDialogs().length) {
        const input = document.querySelector<HTMLInputElement>('#main input[type="search"], #main input[aria-label*="Search"], #main input[placeholder*="Search"]');
        if (input) { event.preventDefault(); input.focus(); }
      }
    };
    window.addEventListener('resize', resize); window.addEventListener('keydown', keydown);
    return () => { window.removeEventListener('resize', resize); window.removeEventListener('keydown', keydown); };
  }, []);
  useEffect(() => {
    // Move keyboard and screen-reader focus to the new screen after navigation.
    if (navigated.current) { navigated.current = false; heading.current?.focus(); }
  }, [screen]);
  useEffect(() => {
    // An action often removes the control that ran it. Without this, focus falls to the body and the keyboard starts over.
    let last: Element | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const remember = (event: FocusEvent) => { last = event.target as Element; };
    const observer = new MutationObserver(() => {
      if (!last || last.isConnected || timer) return;
      // Give a closing dialog or the screen itself the chance to place the focus first.
      timer = setTimeout(() => {
        timer = undefined;
        if (last?.isConnected) return;
        last = null;
        if (document.activeElement === document.body) (openDialogs().at(-1) ?? heading.current)?.focus({ preventScroll: true });
      }, 150);
    });
    document.addEventListener('focusin', remember);
    observer.observe(document.body, { childList: true, subtree: true });
    return () => { document.removeEventListener('focusin', remember); observer.disconnect(); clearTimeout(timer); };
  }, []);
  useEffect(() => {
    let alive = true;
    let eventTimer: ReturnType<typeof setTimeout> | undefined;
    const pending = new Set<Topic>();
    const hint = (topics: Topic[]) => {
      topics.forEach(topic => pending.add(topic));
      if (eventTimer) return;
      eventTimer = setTimeout(() => { eventTimer = undefined; invalidate([...pending]); pending.clear(); }, 120);
    };
    void api.connectionInfo().then(value => { if (alive) setSocket(value); }).catch(e => { if (alive) setError(errorMessage(e)); });
    // History too: an open Assignment log has no other fallback for a missed fleet event.
    const pollFleet = setInterval(() => invalidate(['fleet', 'history']), 15000);
    const unlisteners: (() => void)[] = [];
    const subscriptions = [
      ...['status', 'draft', 'assignment', 'imports', 'fleet'].map(name => listen(name, () => hint(eventTopics(name)))),
      listen<DaemonConnection>('daemon-connection', event => {
        if (!alive) return;
        if (!event.payload.reachable) setError(event.payload.message ?? 'Daemon is unreachable');
        hint(allTopics);
      }),
    ];
    for (const subscription of subscriptions) {
      void subscription.then(unlisten => { if (alive) unlisteners.push(unlisten); else unlisten(); })
        .catch(e => { if (alive) setError(errorMessage(e)); });
    }
    return () => {
      alive = false; clearInterval(pollFleet);
      if (eventTimer) clearTimeout(eventTimer);
      unlisteners.forEach(unlisten => unlisten());
    };
  }, [invalidate]);
  useEffect(() => {
    // Events queue one follow-up. Only an explicit Refresh supersedes an in-flight read.
    let generation = 0;
    let busy = false;
    let queued = false;
    let timer: ReturnType<typeof setTimeout>;
    const refresh = async (manual = false) => {
      if (busy && !manual) { queued = true; return; }
      clearTimeout(timer);
      const current = ++generation;
      busy = true;
      queued = false;
      try {
        const next = await api.status();
        if (current !== generation) return;
        setStatus(next);
        setReachable(true);
        setApiMismatch('');
        setError('');
      } catch (e) {
        if (current !== generation) return;
        const failure = e as CommandError;
        if (failure?.status === 426) setApiMismatch(errorMessage(e));
        if (failure?.unreachable) { setReachable(false); setApiMismatch(''); }
        setError(errorMessage(e));
      } finally {
        if (current === generation) {
          busy = false;
          setRefreshPending(false);
          if (queued) void refresh();
          else timer = setTimeout(refresh, 5000);
        }
      }
    };
    requestStatus.current = refresh;
    void refresh();
    return () => { generation++; clearTimeout(timer); };
  }, []);
  const preserveEditor = fileEditState.current !== 'clean';
  const canLeaveForUpdate = () => canLeaveFile(fileEditState.current);
  if (apiMismatch && !preserveEditor) return <TooltipProvider><ConnectionPage socket={socket} error={apiMismatch} apiMismatch /></TooltipProvider>;
  // Give the restart after a join time before offering to start the Daemon.
  if (joinedAt !== undefined && status?.mode !== 'joined') return <TooltipProvider><RestartingPage /></TooltipProvider>;
  if (reachable === false && !preserveEditor) return <TooltipProvider><ConnectionPage socket={socket} error={error} /></TooltipProvider>;
  if (!status) return <main className="grid min-h-svh place-items-center bg-muted/40 p-6"><div className="flex w-full max-w-sm flex-col items-start gap-3">
    <Wordmark /><p className="flex items-center gap-2 text-sm text-muted-foreground" role="status"><LoaderCircle aria-hidden className="size-4 animate-spin" />Connecting to the Daemon…</p><ErrorNotice error={error} /></div></main>;
  if (standalone && !status.repo_ready) return <TooltipProvider><SetupWizard status={status} onDone={setupDone} /></TooltipProvider>;
  if (startingAssignment && status.mode === 'joined') return <TooltipProvider><StartingAssignment status={status} onDone={() => { setStartingAssignment(false); changed(); }}
    openMatrix={() => { setStartingAssignment(false); navigate('Assignment matrix'); }} /></TooltipProvider>;
  const canSync = ready && !status.revoked && !status.awaiting_assignment;
  const serverConnected = !standalone && status.connection === 'connected';
  const conflict = status.report.conflicts[0];
  const server = status.server_url?.replace(/^https?:\/\//, '').replace(/\/$/, '') || 'Server';
  return <ToastProvider><TooltipProvider><SidebarProvider open={sidebarOpen} onOpenChange={changeSidebar}>
    <a href="#main" onClick={event => { event.preventDefault(); document.getElementById('main')?.focus(); }} className="sr-only z-50 rounded-md bg-background px-3 py-2 text-sm shadow focus:not-sr-only focus:fixed focus:top-2 focus:left-2">Skip to content</a>
    <AppSidebar attention={fleet.data?.machines.filter(needsAttention).length ?? 0} screen={screen} setScreen={navigate} status={status} importUpdates={imports.data?.updates.length ?? 0} importErrors={imports.data?.errors.length ?? 0} unmanagedCount={skills.data?.filter(entry => entry.type === 'unmanaged').length ?? 0} />
    <SidebarInset className="min-w-0">
      <header className="sticky top-0 z-10 flex h-12 shrink-0 items-center gap-2 border-b bg-background px-4 md:gap-3 md:px-[18px]">
        <SidebarTrigger className="-ml-1 size-8" />
        <Separator orientation="vertical" className="data-vertical:h-4 data-vertical:self-auto" />
        <span className="hidden min-w-0 truncate text-xs text-muted-foreground md:block">{status.machine_id}{!standalone && ` → ${server}`}</span>
        <Button variant="search" className="ml-auto h-8 min-w-0 gap-2 lg:w-full lg:max-w-72" aria-label="Open command palette" onClick={() => setPaletteOpen(true)}>
          <Search data-icon="inline-start" /><span className="hidden truncate lg:inline">Jump to machine, skill, action…</span><kbd className="ml-auto rounded border px-1 font-mono text-[10px]">Ctrl K</kbd>
        </Button>
        <span className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground" role="status" aria-label={`${standalone ? '' : 'Server '}${connectionLabel(standalone ? 'standalone' : status.connection)}`}>
          <span className={cn('size-2 shrink-0 rounded-full', standalone || serverConnected ? 'bg-success' : 'bg-warning')} aria-hidden />
          <span className="hidden sm:inline">{serverConnected ? 'Connected' : connectionLabel(standalone ? 'standalone' : status.connection)}{serverConnected && status.assignment_revision != null && ` · rev ${status.assignment_revision}`}</span>
        </span>
        <Tooltip><TooltipTrigger render={<Button variant="ghost" size="icon" aria-label="Refresh" aria-busy={refreshPending} disabled={refreshPending} onClick={() => { setRefreshPending(true); invalidate(allTopics, true); }} />}>
          <RefreshCw className={cn(refreshPending && 'animate-spin')} /></TooltipTrigger><TooltipContent>Refresh</TooltipContent></Tooltip>
        <ThemeSelector />
      </header>
      <main data-library-search={skillsHandoff.search} id="main" tabIndex={-1} className="flex w-full min-w-0 flex-col gap-5 px-[18px] py-4">
        {preserveEditor && (reachable === false || apiMismatch) && <Alert role="status">
          {apiMismatch || 'Daemon disconnected. Your unsaved changes are still here. Reconnect before saving.'}
        </Alert>}
        <div className="flex flex-col gap-1"><div className="flex items-center gap-2"><h1 ref={heading} tabIndex={-1} className="rounded-sm text-2xl font-semibold tracking-tight outline-none focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-ring">{screenLabel(screen, status)}</h1>
          {screen === 'Settings' && <Button className="ml-auto" size="sm" disabled={!canSync} onClick={() => setSyncOpen(true)}>Sync now</Button>}</div>
          {screens[screen].description && <p className="text-sm text-muted-foreground">{screen === 'Draft' && status.revoked ? "This Machine's Draft is private. The Daemon has stopped managing its Harnesses until this Machine rejoins." : screen === 'Draft' && status.awaiting_assignment ? "This Machine's Draft is private. Harnesses stay unchanged until the Server sends an Assignment." : standalone && screen === 'Draft' ? 'Commit saves selected Draft items to the local repository.' : standalone && screen === 'Settings' ? 'Harnesses, local repository, and Fleet membership for this Machine.' : screens[screen].description}</p>}</div>
        {status.revoked && <Notice title="Machine revoked" tone="destructive">This Machine was removed from the Fleet. The Daemon has stopped managing its Harnesses.
          <div><Button variant="outline" size="sm" className="mt-2" onClick={rejoin}>{rejoinLabel}</Button></div></Notice>}
        {status.awaiting_assignment && <Notice title="Awaiting Assignment">This Machine hasn't received its Assignment from the Server yet. Its Harnesses stay unchanged until it arrives. You can keep editing and committing your Draft. If this lasts, check the Server connection in Settings.</Notice>}
        {status.connection === 'auth_rejected' && <Notice title="Server authentication rejected" tone="destructive">The Daemon is using its cached Assignment and keeps reconnecting.
          {status.last_error && <p className="font-mono text-xs">{status.last_error}</p>}
          <p>If this Machine was removed or its credential rotated, create a join code on another Machine and rejoin.</p>
          <div><Button variant="outline" size="sm" className="mt-2" onClick={rejoin}>{rejoinLabel}</Button></div></Notice>}
        <AppUpdateNotice canLeave={canLeaveForUpdate} />
        <VersionNotices status={status} app={appVersion} update={<UpdateToServerRelease canLeave={canLeaveForUpdate} />} />
        <ErrorNotice error={error} />
        {conflict && (screen === 'Library' || screen === 'Draft') && <Alert variant="warning" role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5">
          <TriangleAlert /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {status.report.conflicts.length === 1
              ? <>Conflict in <code className="font-mono">{conflict.item.replace(/^(skill|rule):/, '')}</code></>
              : `${status.report.conflicts.length} conflicts`}
          </AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" onClick={() => navigate('Conflicts')}>Resolve</Button>
        </Alert>}
        {screen === 'Library' && <GettingStarted key={checklist} reopened={checklistReopened} onDismiss={closeChecklist} status={status} entries={skills.data} machines={fleet.data?.machines.length} scope={ownScope(fleet.data, status.machine_id)}
          addImport={() => { navigate('Imports'); setOpenAdd(n => n + 1); }} newSkill={() => setSkillsHandoff({ create: 'skill' })}
          newRule={() => setSkillsHandoff({ create: 'rule' })} showUnmanaged={() => setSkillsHandoff({ filter: 'unmanaged' })} reviewDraft={() => navigate('Draft')} />}
        {screen === 'Library' && <><ErrorNotice error={skills.error} />{skills.loading && !skills.data ? <Loading /> : <Skills fileEditState={fileEditState} handoff={skillsHandoff} status={status} fleet={fleet} entries={skills.data ?? []} revision={revision} changed={changed} reviewDraft={() => navigate('Draft')} assignment={(item, harness) => { navigate('Assignment matrix'); setMatrixTarget({ item, harness }); }} addImport={() => { navigate('Imports'); setOpenAdd(n => n + 1); }} />}</>}
        {screen === 'Fleet' && <Fleet fleet={fleet} key={fleetTarget?.visit} initialMachine={fleetTarget?.id} serverUrl={status.server_url} revision={revision + revisions.fleet} machineId={status.machine_id} localReport={status.report} unmanaged={skills.data?.filter(entry => entry.type === 'unmanaged')} discovery={{ loading: !skills.data && skills.loading, error: skills.error }} navigate={next => { navigate(next); if (next === 'Library') setSkillsHandoff({ filter: 'unmanaged' }); }} changed={changed} live={status.connection === 'connected'} />}
        {screen === 'Assignment matrix' && <Matrix revision={revision + revisions.fleet} status={status} target={matrixTarget} openLog={() => navigate('Assignment log')} />}
        {screen === 'Draft' && <Draft revision={revision} status={status} changed={changed} />}
        {screen === 'Conflicts' && <Conflicts revision={revision} changed={changed} reviewDraft={() => navigate('Draft')} />}
        {screen === 'Imports' && <Imports openAdd={openAdd} imports={imports} changed={changed} reviewDraft={() => navigate('Draft')} />}
        {screen === 'Assignment log' && <Log fleet={fleet.data} revision={revision + revisions.history} changed={changed} />}
        {screen === 'Settings' && <Settings fleet={fleet} revision={revision} status={status} socket={socket} changed={changed} canLeave={canLeaveForUpdate} />}
      </main>
    </SidebarInset>
    {syncOpen && <SyncDialog onClose={() => setSyncOpen(false)} changed={changed} />}
    <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} commands={[
      ...visibleScreens(status).map(name => ({ id: `screen-${name.replaceAll(' ', '-')}`, label: `Go to: ${screenLabel(name, status)}`, select: () => navigate(name) })),
      ...(!standalone ? fleet.data?.machines ?? [] : []).map(machine => ({ id: `machine-${machine.id}`, label: `Machine: ${machine.id}`, select: () => navigate('Fleet', machine.id) })),
      ...(!standalone || status.has_origin ? [{ id: 'action-pull', background: true, label: 'Action: Pull Baseline', select: () => void runAction(async () => pullToast(await api.pull())) },
      { id: 'action-push', background: true, label: 'Action: Push', select: () => void runAction(async () => pushToast(await api.push())) },
      ] : []),
      ...(canSync ? [{ id: 'action-sync', label: 'Action: Sync now', select: () => setSyncOpen(true) }] : []),
      { id: 'action-check-imports', background: true, label: 'Action: Check Imports', select: () => void runAction(async () => { const result = await api.checkImports(); return { title: 'Import check complete', description: `${plural(result.updates.length, 'update')}, ${plural(result.errors.length, 'failed check')}`, tone: result.errors.length ? 'destructive' : undefined }; }) },
      { id: 'action-getting-started', label: 'Action: Show getting started', select: () => { if (!navigate('Library')) return; showGettingStarted(); setChecklistReopened(true); setChecklist(value => value + 1); } },
      { id: 'action-check-updates', label: 'Action: Check for app updates', select: () => { navigate('Settings'); void checkForUpdate(); } },
      { id: 'action-add-import', label: 'Action: Add Import', select: () => { navigate('Imports'); setOpenAdd(n => n + 1); } },
      ...(['Skill', 'Rule'] as const).map(type => ({ id: `action-new-${type.toLowerCase()}`, label: `Action: New ${type}`, select: () => { if (!navigate('Library')) return; setSkillsHandoff({ create: type === 'Skill' ? 'skill' : 'rule' }); } })),
      ...(skills.data ?? []).map((entry, index) => ({ id: `content-${index}`, label: `${entry.type === 'rule' ? 'Rule' : 'Skill'}: ${entry.name}`, select: () => { if (!navigate('Library')) return; setSkillsHandoff({ search: entry.name }); } })),
    ]} />
  </SidebarProvider></TooltipProvider></ToastProvider>;
}
