import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ComponentProps } from 'react';
import { listen } from '@tauri-apps/api/event';
import { ArrowDownToLine, BookOpen, FilePen, FolderSync, History, LayoutGrid, LoaderCircle, RefreshCw, Search, Server, Settings as SettingsIcon, TriangleAlert } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Alert, AlertTitle } from '@/components/ui/alert';
import { Separator } from '@/components/ui/separator';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import {
  Sidebar, SidebarContent, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarInset,
  SidebarMenu, SidebarMenuBadge, SidebarMenuButton, SidebarMenuItem, SidebarProvider, SidebarRail, SidebarTrigger, useSidebar,
} from '@/components/ui/sidebar';
import { setMode, ThemeSelector } from '@/components/theme-selector';
import symbol from '@branding/symbol.svg';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { toast, ToastProvider, type ToastOptions } from './toast';
import { CommandPalette } from './CommandPalette';
import { Fleet } from './Fleet';
import { Matrix } from './Matrix';
import { Draft, type DraftSession, type DraftTarget } from './Draft';
import { Conflicts } from './Conflicts';
import { Imports } from './Imports';
import { Log } from './Log';
import { Skills, newLibrarySession, type SkillsHandoff } from './Skills';
import { RepoDiagnostics } from './Diagnostics';
import { canLeaveFile, type FileEditState } from './SkillFile';
import { dialogBusy, useResource } from './hooks';
import { allTopics, eventTopics, type Topic } from './invalidation';
import { needsAttention, plural, pullToast, pushToast } from './model';
import { SyncDialog } from './SyncDialogs';
import { Settings, ownScope } from './Settings';
import { VersionNotices } from './VersionNotices';
import { AppUpdateNotice, UpdateToServerRelease } from './AppUpdate';
import { checkAtStartup, checkForUpdate } from './updateStore';
import { version as appVersion } from '../package.json';
import { ConnectionLayer, ConnectionPage, GettingStarted, RestartingPage, SetupWizard, StartingAssignment, Wordmark, showGettingStarted, type SetupResult } from './Setup';
import { ErrorNotice, Loading, Notice, Pending } from './shared';
import { savingAssignments } from './assignments';
import { guardWindowClose } from './windowClose';
import type { CommandError, DaemonConnection, StatusView } from './types';

// In sidebar order. `keywords` are other words that find the screen in the palette.
const screens = {
  Library: { icon: BookOpen, group: 'This Machine', description: '', keywords: 'skills rules' },
  Draft: { icon: FilePen, group: 'This Machine', description: "Draft changes are already live in this Machine's Harnesses. Commit shares them with the Fleet.", keywords: 'commit push restore' },
  Conflicts: { icon: TriangleAlert, group: 'This Machine', description: 'Compare local edits and recovered files before deciding what to keep.', keywords: 'resolve adopt recovered' },
  Imports: { icon: ArrowDownToLine, group: 'This Machine', description: 'Available upstream updates. Review each update in the Draft before Commit.', keywords: 'update upstream' },
  Fleet: { icon: Server, group: 'Fleet', description: 'Machines sharing this Baseline, and what needs attention.', keywords: 'machines' },
  'Assignment matrix': { icon: LayoutGrid, group: 'Fleet', description: 'Assignment takes effect immediately. Explicit toggles override a Harness default.', keywords: 'toggle enable default' },
  'Assignment log': { icon: History, group: 'Fleet', description: 'Newest first. Undo sets the previous value and adds a new entry.', keywords: 'history undo' },
  Settings: { icon: SettingsIcon, group: 'Settings', description: 'Harnesses, Fleet membership, and the Daemon connection for this Machine.', keywords: 'harness join notifications' },
} as const;
type Screen = keyof typeof screens;
const screenHash = (screen: Screen) => `#/${screen.toLowerCase().replaceAll(' ', '-')}`;
export const screenFromHash = (hash: string): Screen => (Object.keys(screens) as Screen[]).find(screen => screenHash(screen) === hash) ?? 'Library';
const visibleScreens = (status: StatusView) => (Object.keys(screens) as Screen[]).filter(name => status.mode !== 'standalone' || (name !== 'Fleet' && name !== 'Assignment log'));
const screenLabel = (name: Screen, status: StatusView) => status.mode === 'standalone' && name === 'Assignment matrix' ? 'Assignment' : name;
const connectionLabel = (connection: StatusView['connection'] | 'disconnected') => { const text = connection.replaceAll('_', ' '); return text.charAt(0).toUpperCase() + text.slice(1); };
// Toasts have the dialog role too, so look for the dialog component.
const openDialogs = () => [...document.querySelectorAll<HTMLElement>('[data-slot="dialog-content"]')];
// Nothing may move the App underneath a working dialog or the connection layer.
const blocked = () => dialogBusy() || !!document.querySelector('dialog[open]');
// Dialogs whose text the user edited. Leaving their screen would close them.
const typed = new WeakSet<Element>();
const canLeaveTyped = () => !openDialogs().some(dialog => typed.has(dialog)) || window.confirm('Discard what you typed?');
const wideWindow = () => window.innerWidth >= 1000;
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
      {!!badge?.count && <span aria-hidden className={cn('pointer-events-none absolute top-0.5 right-0 hidden size-2 rounded-full ring-2 ring-sidebar group-data-[collapsible=icon]:block', badge.warning ? 'bg-warning' : 'bg-brand-ink')} />}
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
    <SidebarRail />
  </Sidebar>;
}

// When the last good status arrived. Outside the App's state, so a poll that finds nothing new re-renders only Draft.
function statusClock() {
  let at: number | undefined;
  const listeners = new Set<() => void>();
  return {
    get: () => at,
    set: (value: number) => { at = value; listeners.forEach(listener => listener()); },
    subscribe: (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; },
  };
}
function TimedDraft({ clock, ...props }: Omit<ComponentProps<typeof Draft>, 'statusAt'> & { clock: ReturnType<typeof statusClock> }) {
  return <Draft {...props} statusAt={useSyncExternalStore(clock.subscribe, clock.get)} />;
}

export function App() {
  const [requestedScreen, setScreen] = useState<Screen>(() => screenFromHash(window.location.hash));
  const [syncOpen, setSyncOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const sidebarPreference = useRef(storedSidebar());
  const [sidebarOpen, setSidebarOpen] = useState(() => wideWindow() && (sidebarPreference.current ?? true));
  const changeSidebar = useCallback((open: boolean) => {
    setSidebarOpen(open);
    // A narrow window starts collapsed; opening the sidebar there is for the moment.
    if (!wideWindow()) return;
    sidebarPreference.current = open;
    try { localStorage.setItem(sidebarKey, String(open)); } catch { return; }
  }, []);
  const [skillsHandoff, setSkillsHandoff] = useState<SkillsHandoff>({});
  const librarySession = useRef(newLibrarySession);
  const [draftTarget, setDraftTarget] = useState<DraftTarget>();
  const draftSession = useRef<DraftSession>({ excluded: [], expanded: [] });
  // Each request increments, so the dialog opens again even when Imports is already shown.
  const [openAdd, setOpenAdd] = useState(0);
  const [matrixTarget, setMatrixTarget] = useState<{ item: string; harness: string }>();
  const [status, setStatus] = useState<StatusView>();
  const [clock] = useState(statusClock);
  // Counts failed polls: each one looks again whether an editor still holds unsaved text.
  const [, setFailures] = useState(0);
  const [checklist, setChecklist] = useState(0);
  const [checklistReopened, setChecklistReopened] = useState(false);
  const [checklistShown, setChecklistShown] = useState(false);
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
  const runningActions = useRef(new Set<string>());
  // One toast per action: pending, then its result.
  const runAction = async (id: string, pending: string, failure: string, action: () => Promise<Pick<ToastOptions, 'title' | 'description' | 'tone'>>) => {
    if (runningActions.current.has(id)) return;
    runningActions.current.add(id);
    toast({ id, title: pending, pending: true });
    try { toast({ id, ...await action() }); changed(); } catch (e) { toast({ id, title: failure, description: errorMessage(e), tone: 'destructive' }); }
    finally { runningActions.current.delete(id); }
  };
  const heading = useRef<HTMLHeadingElement>(null);
  const navigated = useRef(false);
  const fileEditState = useRef<FileEditState>('clean');
  // Once per run, unless turned off in Settings; builds that can't update themselves skip it.
  useEffect(() => { checkAtStartup(); }, []);
  useEffect(() => guardWindowClose(() => fileEditState.current === 'clean' && savingAssignments() ? 'saving' : fileEditState.current), []);
  const navigate = useCallback((next: Screen, machine?: string) => {
    // Staying on a screen keeps an open file, so there is nothing to ask.
    if (dialogBusy() || (next !== screen && !canLeaveFile(fileEditState.current))) return false;
    // Already there: no screen change will move the focus.
    if (next === screen) requestAnimationFrame(() => { if (document.activeElement === document.body) heading.current?.focus(); });
    // Staying in the Library keeps its search and filter.
    else { navigated.current = true; setSkillsHandoff({}); }
    setMatrixTarget(undefined);
    setDraftTarget(undefined);
    setFleetTarget(previous => machine ? { id: machine, visit: (previous?.visit ?? 0) + 1 } : undefined);
    setOpenAdd(0);
    setScreen(next);
    window.location.hash = screenHash(next);
    if (!standalone && (next === 'Fleet' || next === 'Assignment log' || next === 'Settings')) void refreshFleet();
    if (next === 'Imports') void refreshImports();
    if (next === 'Library' && ready) void refreshSkills();
    return true;
  }, [ready, screen, standalone, refreshSkills, refreshFleet, refreshImports]);
  // Some screens pass this straight to onClick, so only a string names an item.
  const reviewDraft = (item?: unknown) => { if (navigate('Draft') && typeof item === 'string') setDraftTarget({ item }); };
  // The palette also opens over a dialog.
  const jump = (next: Screen, machine?: string) => canLeaveTyped() && navigate(next, machine);
  const addImport = () => { if (jump('Imports')) setOpenAdd(n => n + 1); };
  // In the Library already, opening an item is up to the Library: it asks about unsaved edits itself.
  const inLibrary = (handoff: SkillsHandoff) => { if (screen === 'Library' || jump('Library')) setSkillsHandoff(handoff); };
  const rejoin = () => {
    if (!navigate('Settings')) return;
    // After Settings has rendered and taken the focus.
    requestAnimationFrame(() => requestAnimationFrame(() => { const field = document.getElementById('join-code'); field?.scrollIntoView?.({ block: 'center' }); field?.focus(); }));
  };
  const rejoinLabel = screen === 'Settings' ? 'Enter join code' : 'Rejoin in Settings';
  useEffect(() => {
    // Draft keeps its commit message, so leaving it loses nothing.
    const hashchange = () => { const next = screenFromHash(window.location.hash); if (next !== screen && !(!blocked() && (screen === 'Draft' || canLeaveTyped()) && navigate(next))) window.history.replaceState(null, '', screenHash(screen)); };
    window.addEventListener('hashchange', hashchange);
    return () => window.removeEventListener('hashchange', hashchange);
  }, [navigate, screen]);
  useEffect(() => {
    let wide = wideWindow();
    const resize = () => {
      const next = wideWindow();
      if (next !== wide) setSidebarOpen(next && (sidebarPreference.current ?? true));
      wide = next;
    };
    const keydown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') { event.preventDefault(); if (!event.repeat && !blocked()) setPaletteOpen(value => !value); }
      if (event.key === '/' && !event.metaKey && !event.ctrlKey && !event.altKey && !(event.target instanceof HTMLElement && event.target.closest('input, textarea, select, [contenteditable="true"]')) && !openDialogs().length) {
        const input = document.querySelector<HTMLInputElement>('#main input[type="search"], #main input[aria-label*="Search"], #main input[placeholder*="Search"]');
        if (input) { event.preventDefault(); input.focus(); }
      }
    };
    // The palette's query and a tag half typed are nothing to lose, and the file editor has its own guard.
    const input = ({ target }: Event) => { const dialog = target instanceof Element && !target.matches('[role="combobox"], [type="search"], #skill-file-content, #new-tag') && target.closest('[data-slot="dialog-content"]'); if (dialog) typed.add(dialog); };
    window.addEventListener('resize', resize); window.addEventListener('keydown', keydown); window.addEventListener('input', input);
    return () => { window.removeEventListener('resize', resize); window.removeEventListener('keydown', keydown); window.removeEventListener('input', input); };
  }, []);
  useEffect(() => {
    // Move keyboard and screen-reader focus to the new screen after navigation.
    if (navigated.current) { navigated.current = false; heading.current?.focus(); }
  }, [screen]);
  useEffect(() => {
    // An action often removes or disables the control that ran it. Without this, focus falls to the body and the keyboard starts over.
    let last: Element | null = null;
    // A control that was only disabled gets the focus back when it is enabled again, unless the user moved on.
    let parked: { control: HTMLElement; at: Element | null } | undefined;
    const disabled = (element: Element) => element.matches(':disabled, [data-disabled]');
    const lost = () => !!last && (!last.isConnected || disabled(last));
    let timer: ReturnType<typeof setTimeout> | undefined;
    const remember = (event: FocusEvent) => { last = event.target as Element; };
    const observer = new MutationObserver(() => {
      if (parked && !(parked.control.isConnected && disabled(parked.control))) {
        const { control, at } = parked;
        parked = undefined;
        if (control.isConnected && [at, document.body].includes(document.activeElement)) { control.focus({ preventScroll: true }); return; }
      }
      if (!lost() || timer) return;
      // Give a closing dialog or the screen itself the chance to place the focus first.
      timer = setTimeout(() => {
        timer = undefined;
        const control = last as HTMLElement;
        // Enabled again already, but the browser took its focus.
        if (!lost()) { if (document.activeElement === document.body) control?.focus({ preventScroll: true }); return; }
        last = null;
        if (document.activeElement !== document.body && document.activeElement !== control) return;
        (document.querySelector<HTMLElement>('dialog[open] h1') ?? openDialogs().at(-1) ?? heading.current ?? document.querySelector('h1'))?.focus({ preventScroll: true });
        parked = control.isConnected ? { control, at: document.activeElement } : undefined;
      }, 150);
    });
    document.addEventListener('focusin', remember);
    observer.observe(document.body, { childList: true, subtree: true, attributeFilter: ['disabled', 'data-disabled'] });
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
    let missed = false;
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
        // An unchanged status keeps its object, so an idle poll re-renders nothing.
        setStatus(previous => JSON.stringify(previous) === JSON.stringify(next) ? previous : next);
        clock.set(Date.now());
        // The App stayed mounted meanwhile; what it shows may be old.
        if (missed) { missed = false; invalidate(allTopics.filter(topic => topic !== 'status')); }
        setReachable(true);
        setApiMismatch('');
        setError('');
      } catch (e) {
        if (current !== generation) return;
        const failure = e as CommandError;
        if (failure?.status === 426) setApiMismatch(errorMessage(e));
        if (failure?.unreachable) { setReachable(false); setApiMismatch(''); }
        if (failure?.unreachable || failure?.status === 426) { missed = true; setFailures(count => count + 1); }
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
  }, [clock, invalidate]);
  const preserveEditor = fileEditState.current !== 'clean';
  const canLeaveForUpdate = () => canLeaveFile(fileEditState.current)
    && (!savingAssignments() || window.confirm('Assignment changes are still being saved. Restart anyway?'));
  const cutOff = !!apiMismatch || reachable === false;
  const settingUp = (standalone && !status.repo_ready) || (startingAssignment && status?.mode === 'joined');
  // Once the App shows, it stays mounted under the connection page. An unsaved edit keeps it usable instead.
  const loaded = !!status && !settingUp;
  if (apiMismatch && !loaded) return <TooltipProvider><ConnectionPage socket={socket} error={apiMismatch} apiMismatch /></TooltipProvider>;
  // Give the restart after a join time before offering to start the Daemon.
  if (joinedAt !== undefined && status?.mode !== 'joined') return <TooltipProvider><RestartingPage /></TooltipProvider>;
  if (reachable === false && !loaded) return <TooltipProvider><ConnectionPage socket={socket} error={error} /></TooltipProvider>;
  if (!status) return <main className="grid min-h-svh place-items-center bg-muted/40 p-6"><div className="flex w-full max-w-sm flex-col items-start gap-3">
    <Wordmark /><p className="flex items-center gap-2 text-sm text-muted-foreground" role="status"><LoaderCircle aria-hidden className="size-4 animate-spin" />Connecting to the Daemon…</p><ErrorNotice error={error} /></div></main>;
  if (standalone && !status.repo_ready) return <TooltipProvider><SetupWizard status={status} onDone={setupDone} /></TooltipProvider>;
  if (startingAssignment && status.mode === 'joined') return <TooltipProvider><StartingAssignment status={status} onDone={() => { setStartingAssignment(false); changed(); }}
    openMatrix={() => { setStartingAssignment(false); navigate('Assignment matrix'); }} /></TooltipProvider>;
  const disconnected = cutOff ? apiMismatch || 'Daemon disconnected. Your unsaved changes are still here. Reconnect before saving.' : undefined;
  const canSync = ready && !cutOff && !status.revoked && !status.awaiting_assignment;
  const serverConnected = !standalone && !cutOff && status.connection === 'connected';
  const connection = connectionLabel(cutOff ? 'disconnected' : standalone ? 'standalone' : status.connection);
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
        <Button variant="search" className="ml-auto h-8 min-w-0 gap-2 lg:w-full lg:max-w-72" aria-keyshortcuts="Control+K" onClick={() => setPaletteOpen(true)}>
          <Search data-icon="inline-start" /><span className="truncate max-lg:sr-only">Jump to machine, skill, action…</span><kbd aria-hidden className="ml-auto rounded border px-1 font-mono text-[10px]">Ctrl K</kbd>
        </Button>
        <span className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground" role="status" aria-label={`${cutOff ? 'Daemon ' : standalone ? '' : 'Server '}${connection}`}>
          <span className={cn('size-2 shrink-0 rounded-full', (standalone && !cutOff) || serverConnected ? 'bg-success' : 'bg-warning')} aria-hidden />
          <span className="hidden sm:inline">{connection}{serverConnected && status.assignment_revision != null && ` · rev ${status.assignment_revision}`}</span>
        </span>
        <Tooltip><TooltipTrigger render={<Button variant="outline" className="max-lg:w-8 max-lg:px-0" disabled={!canSync} onClick={() => setSyncOpen(true)} />}>
          <FolderSync /><span className="max-lg:sr-only">Sync now</span></TooltipTrigger><TooltipContent className="lg:hidden">Sync now</TooltipContent></Tooltip>
        <Tooltip><TooltipTrigger render={<Button variant="ghost" size="icon" aria-label="Refresh" aria-busy={refreshPending} aria-disabled={refreshPending} onClick={() => { if (refreshPending) return; setRefreshPending(true); invalidate(allTopics, true); }} />}>
          <RefreshCw className={cn(refreshPending && 'animate-spin')} /></TooltipTrigger><TooltipContent>Refresh</TooltipContent></Tooltip>
        <ThemeSelector />
      </header>
      <main id="main" tabIndex={-1} className="flex w-full min-w-0 flex-col gap-5 px-[18px] py-4">
        {preserveEditor && disconnected && <Alert role="status">{disconnected}</Alert>}
        <div className="flex flex-col gap-1"><h1 ref={heading} tabIndex={-1} className="rounded-sm text-2xl font-semibold tracking-tight outline-none focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-ring">{screenLabel(screen, status)}</h1>
          {screens[screen].description && <p className="text-sm text-muted-foreground">{screen === 'Draft' && status.revoked ? "This Machine's Draft is private. The Daemon has stopped managing its Harnesses until this Machine rejoins." : screen === 'Draft' && status.awaiting_assignment ? "This Machine's Draft is private. Harnesses stay unchanged until the Server sends an Assignment." : standalone && screen === 'Draft' ? "Draft changes are already live in this Machine's Harnesses. Commit saves them to the local repository." : standalone && screen === 'Settings' ? 'Harnesses, local repository, and Fleet membership for this Machine.' : screens[screen].description}</p>}</div>
        {status.revoked && <Notice title="Machine revoked" tone="destructive">This Machine was removed from the Fleet. The Daemon has stopped managing its Harnesses.
          <div><Button variant="outline" size="sm" onClick={rejoin}>{rejoinLabel}</Button></div></Notice>}
        {status.awaiting_assignment && <Notice title="Awaiting Assignment">This Machine hasn't received its Assignment from the Server yet. Its Harnesses stay unchanged until it arrives. You can keep editing and committing your Draft. If this lasts, check the Server connection in Settings.</Notice>}
        {status.connection === 'auth_rejected' && <Notice title="Server authentication rejected" tone="destructive">The Daemon is using its cached Assignment and keeps reconnecting.
          {status.last_error && <p className="font-mono text-xs">{status.last_error}</p>}
          <p>If this Machine was removed or its credential rotated, create a join code on another Machine and rejoin.</p>
          <div><Button variant="outline" size="sm" onClick={rejoin}>{rejoinLabel}</Button></div></Notice>}
        <AppUpdateNotice canLeave={canLeaveForUpdate} />
        <VersionNotices status={status} app={appVersion} update={<UpdateToServerRelease canLeave={canLeaveForUpdate} />} />
        <ErrorNotice error={error} />
        {conflict && (screen === 'Library' || screen === 'Draft') && <Alert variant="warning" role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <TriangleAlert /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {status.report.conflicts.length === 1
              ? <>Conflict in <code className="font-mono">{conflict.item.replace(/^(skill|rule):/, '')}</code></>
              : `${status.report.conflicts.length} conflicts`}
          </AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" onClick={() => navigate('Conflicts')}>Resolve</Button>
        </Alert>}
        {screen === 'Library' && <GettingStarted key={checklist} reopened={checklistReopened} onDismiss={closeChecklist} onShown={setChecklistShown} status={status} entries={skills.data} machines={fleet.data?.machines.length} scope={ownScope(fleet.data, status.machine_id)}
          addImport={addImport} newSkill={() => setSkillsHandoff({ create: 'skill' })}
          newRule={() => setSkillsHandoff({ create: 'rule' })} showUnmanaged={() => setSkillsHandoff({ filter: 'unmanaged' })} reviewDraft={reviewDraft} />}
        {screen === 'Library' && <><ErrorNotice error={skills.error} />{!skills.data && skills.error && <RepoDiagnostics revision={revision} />}{!skills.data ? skills.loading && !skills.error ? <Loading />
          : <Button variant="outline" size="sm" className="self-start" aria-disabled={skills.loading} onClick={() => { if (!skills.loading) void refreshSkills(); }}><Pending pending={skills.loading}>Retry</Pending></Button>
          : <Skills checklist={checklistShown} disconnected={disconnected} fileEditState={fileEditState} session={librarySession} handoff={skillsHandoff} status={status} fleet={fleet} entries={skills.data} revision={revision} changed={changed} reviewDraft={reviewDraft} assignment={(item, harness) => { if (navigate('Assignment matrix')) setMatrixTarget({ item, harness }); }} addImport={addImport} />}</>}
        {screen === 'Fleet' && <Fleet fleet={fleet} key={fleetTarget?.visit} initialMachine={fleetTarget?.id} serverUrl={status.server_url} revision={revision + revisions.fleet} machineId={status.machine_id} localReport={status.report} unmanaged={skills.data?.filter(entry => entry.type === 'unmanaged')} discovery={{ loading: !skills.data && skills.loading, error: skills.error }} navigate={next => { if (navigate(next) && next === 'Library') setSkillsHandoff({ filter: 'unmanaged' }); }} changed={changed} live={serverConnected} />}
        {screen === 'Assignment matrix' && <Matrix revision={revision + revisions.fleet} status={status} target={matrixTarget} openLog={() => navigate('Assignment log')} />}
        {screen === 'Draft' && <TimedDraft clock={clock} revision={revision} status={status} changed={changed} target={draftTarget} session={draftSession} />}
        {screen === 'Conflicts' && <Conflicts revision={revision} changed={changed} reviewDraft={reviewDraft} />}
        {screen === 'Imports' && <Imports openAdd={openAdd} imports={imports} changed={changed} reviewDraft={reviewDraft} />}
        {screen === 'Assignment log' && <Log fleet={fleet.data} revision={revision + revisions.history} changed={changed} />}
        {screen === 'Settings' && <Settings fleet={fleet} revision={revision} status={status} socket={socket} changed={changed} canLeave={canLeaveForUpdate} />}
      </main>
    </SidebarInset>
    {syncOpen && <SyncDialog onClose={() => setSyncOpen(false)} changed={changed} />}
    {cutOff && !preserveEditor && <ConnectionLayer socket={socket} error={apiMismatch || error} apiMismatch={!!apiMismatch} />}
    <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} fallbackFocus={heading} commands={[
      ...visibleScreens(status).map(name => ({ id: `cmd-screen-${name.replaceAll(' ', '-')}`, label: `Go to: ${screenLabel(name, status)}`, keywords: screens[name].keywords, select: () => void jump(name) })),
      ...(!standalone ? fleet.data?.machines ?? [] : []).map(machine => ({ id: `cmd-machine-${machine.id}`, label: `Machine: ${machine.id}`, select: () => void jump('Fleet', machine.id) })),
      ...(!standalone || status.has_origin ? [{ id: 'cmd-action-pull', background: true, label: 'Action: Pull Baseline', select: () => void runAction('pull', 'Pulling…', 'Pull failed', async () => pullToast(await api.pull())) },
      { id: 'cmd-action-push', background: true, label: 'Action: Push', select: () => void runAction('push', 'Pushing…', 'Push failed', async () => pushToast(await api.push())) },
      ] : []),
      ...(canSync ? [{ id: 'cmd-action-sync', label: 'Action: Sync now', select: () => setSyncOpen(true) }] : []),
      { id: 'cmd-action-check-imports', background: true, label: 'Action: Check Imports', select: () => void runAction('check-imports', 'Checking Imports…', 'Import check failed', async () => { const result = await api.checkImports(); return { title: 'Import check complete', description: `${plural(result.updates.length, 'update')}, ${plural(result.errors.length, 'failed check')}`, tone: result.errors.length ? 'destructive' : undefined }; }) },
      { id: 'cmd-action-getting-started', label: 'Action: Show getting started', select: () => { if (!jump('Library')) return; showGettingStarted(); setChecklistReopened(true); setChecklist(value => value + 1); } },
      { id: 'cmd-action-check-updates', label: 'Action: Check for app updates', select: () => { if (jump('Settings')) void checkForUpdate(); } },
      { id: 'cmd-action-add-import', label: 'Action: Add Import', select: addImport },
      ...(['Skill', 'Rule'] as const).map(type => ({ id: `cmd-action-new-${type.toLowerCase()}`, label: `Action: New ${type}`, select: () => inLibrary({ create: type === 'Skill' ? 'skill' : 'rule' }) })),
      ...(['light', 'dark', 'system'] as const).map(mode => ({ id: `cmd-theme-${mode}`, background: true, label: `Theme: ${mode.charAt(0).toUpperCase()}${mode.slice(1)}`, keywords: 'appearance mode', select: () => setMode(mode) })),
      ...(skills.data ?? []).map(entry => { const key = entry.item ?? `unmanaged:${entry.name}`; return { id: `cmd-${encodeURIComponent(key)}`, label: `${entry.type === 'rule' ? 'Rule' : 'Skill'}: ${entry.name}`, select: () => inLibrary({ open: key }) }; }),
    ]} />
  </SidebarProvider></TooltipProvider></ToastProvider>;
}
