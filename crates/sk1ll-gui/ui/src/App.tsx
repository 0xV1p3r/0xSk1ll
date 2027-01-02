import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { ArrowDownToLine, BookOpen, CircleAlert, FilePen, FolderSync, GitFork, History, Layers, LayoutGrid, LoaderCircle, Monitor, RefreshCw, Search, Settings as SettingsIcon, TriangleAlert } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Separator } from '@/components/ui/separator';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import {
  Sidebar, SidebarContent, SidebarGroup, SidebarGroupContent, SidebarHeader, SidebarInset,
  SidebarMenu, SidebarMenuBadge, SidebarMenuButton, SidebarMenuItem, SidebarProvider, SidebarRail, SidebarTrigger, useSidebar,
} from '@/components/ui/sidebar';
import { Shortcuts } from './Shortcuts';
import { setMode, ThemeSelector } from '@/components/theme-selector';
import symbol from '@branding/symbol.svg';
import { cn } from '@/lib/utils';
import { api, errorMessage } from './api';
import { toast, ToastProvider, type ToastOptions } from './toast';
import { CommandPalette } from './CommandPalette';
import { Machines } from './Machines';
import { peerName, peerNeedsAttention, sourceName } from './machines';
import { ResolveDialog } from './Resolve';
import { Collections } from './Collections';
import { Matrix, newMatrixSession } from './Matrix';
import { Draft, type DraftSession, type DraftTarget } from './Draft';
import { Conflicts } from './Conflicts';
import { Imports } from './Imports';
import { Skills, newLibrarySession, type SkillsHandoff } from './Skills';
import { RepoDiagnostics } from './Diagnostics';
import { canLeaveFile, type FileEditState } from './SkillFile';
import { asRead, dialogBusy, readsSettled, useResource } from './hooks';
import { allTopics, eventTopics, type Topic } from './invalidation';
import { plural, pullToast, pushToast } from './model';
import { SyncDialog } from './SyncDialogs';
import { Settings } from './Settings';
import { VersionNotices } from './VersionNotices';
import { Activity, newActivitySession } from './Activity';
import { AppUpdateNotice } from './AppUpdate';
import { checkAtStartup, checkForUpdate } from './updateStore';
import { forApp } from './wording';
import { version as appVersion } from '../package.json';
import { ConnectionLayer, ConnectionPage, GettingStarted, HarnessReview, SetupWizard, Wordmark, showGettingStarted } from './Setup';
import { ErrorNotice, Loading } from './shared';
import { savingAssignments } from './assignments';
import { guardWindowClose } from './windowClose';
import { canLeaveTyped, openDialogs, openWork, trackTyping } from './typed';
import { onSidebarRestored, storedSidebar, storeSidebar } from './appPreferences';
import type { CommandError, DaemonConnection, Divergence, PeersView, StatusView } from './types';

// In sidebar order. `keywords` are other words that find the screen in the palette.
const screens = {
  Library: { icon: BookOpen, description: '', keywords: 'skills rules' },
  Draft: { icon: FilePen, description: "Changes here are already live in this Machine's Harnesses. Commit to save them to history and send them to linked Machines.", keywords: 'commit push pull discard changes restore baseline' },
  Conflicts: { icon: TriangleAlert, description: 'Skills and Rules that were changed directly in a Harness, and copies sk1ll kept. Choose which version to keep.', keywords: 'resolve adopt overwrite recovered recovery copies' },
  Imports: { icon: ArrowDownToLine, description: 'Skills that come from other git repos. Updates go into the Draft, so they are live at once; review them before you commit.', keywords: 'update upstream' },
  Collections: { icon: Layers, description: 'Groups of Skills, Imports and Rules to turn on or off together. Linked Machines share what is in them; each Machine has its own settings for where they are on.', keywords: 'group bundle set members' },
  Assignment: { icon: LayoutGrid, description: 'Choose which Skills and Rules each Harness gets. Changes take effect immediately.', keywords: 'matrix toggle enable default' },
  Machines: { icon: Monitor, description: "Linked Machines exchange commits directly over SSH. Each applies the other's commits automatically.", keywords: 'peers connect link ssh' },
  Activity: { icon: History, description: 'What changed on this Machine and when. This log stays on this Machine. It holds names, not content.', keywords: 'log timeline history events commits backup' },
  Settings: { icon: SettingsIcon, description: 'Harnesses, Git backup and the app on this Machine.', keywords: 'harness backup remote notifications' },
} as const;
type Screen = keyof typeof screens;
const screenHash = (screen: Screen) => `#/${screen.toLowerCase().replaceAll(' ', '-')}`;
export const screenFromHash = (hash: string): Screen => (Object.keys(screens) as Screen[]).find(screen => screenHash(screen) === hash) ?? 'Library';
// Nothing may move the App underneath a working dialog or the connection layer.
const blocked = () => dialogBusy() || !!document.querySelector('dialog[open]');
/** An update waits for the user: an item changed on both sides, or it stopped half-way. */
const updateBlocked = ({ report }: StatusView) => report.blocked || report.clashes.length > 0 || !!report.pull_pending;
// Room for the open sidebar beside every column of the Library.
const wideWindow = () => window.innerWidth >= 1100;
export function AppSidebar({ screen, setScreen, status, peers, unmanagedCount, importUpdates = 0, importErrors = 0 }: { screen: Screen; setScreen: (screen: Screen) => void; status: StatusView; peers?: PeersView; unmanagedCount: number; importUpdates?: number; importErrors?: number }) {
  const { isMobile, setOpenMobile } = useSidebar();
  const drafts = status.report.drafts.length, conflicts = status.report.conflicts.length;
  const stuck = updateBlocked(status);
  const requests = peers?.requests.length ?? 0, attention = peers?.peers.filter(peerNeedsAttention).length ?? 0;
  const badges: Partial<Record<Screen, { count: number; label: string; warning?: boolean }>> = {
    Machines: { count: requests + attention, warning: attention > 0,
      label: [requests && `${plural(requests, 'Machine')} asking to be linked`, attention && `${plural(attention, 'linked Machine')} to look at`].filter(Boolean).join(', ') },
    Library: { count: unmanagedCount, label: `${plural(unmanagedCount, 'Unmanaged skill')} to adopt` },
    Draft: { count: drafts || Number(stuck), warning: stuck, label: [drafts > 0 && plural(drafts, 'Draft item'), stuck && 'update blocked'].filter(Boolean).join(', ') },
    Conflicts: { count: conflicts, label: `${plural(conflicts, 'Conflict')} to resolve`, warning: true },
    Imports: { count: importUpdates + importErrors, warning: importErrors > 0,
      label: [importUpdates && plural(importUpdates, 'Import update'), importErrors && plural(importErrors, 'failed check')].filter(Boolean).join(', ') },
  };
  const item = (name: Screen) => {
    const Icon = screens[name].icon;
    const badge = badges[name];
    return <SidebarMenuItem key={name}>
      <SidebarMenuButton isActive={screen === name} tooltip={badge?.count ? `${name}: ${badge.label}` : name} aria-description={badge?.count ? badge.label : undefined} aria-current={screen === name ? 'page' : undefined}
        onClick={() => { if (isMobile) setOpenMobile(false); setScreen(name); }}><Icon /><span>{name}</span></SidebarMenuButton>
      {!!badge?.count && <span aria-hidden className={cn('pointer-events-none absolute top-0.5 right-0 hidden size-2 rounded-full ring-2 ring-sidebar group-data-[collapsible=icon]:block', badge.warning ? 'bg-warning' : 'bg-brand-ink')} />}
      {!!badge?.count && <SidebarMenuBadge className={cn(badge.warning ? 'bg-warning/13 text-warning-foreground' : 'bg-brand-soft text-brand-ink')} aria-label={badge.label}>{badge.count}</SidebarMenuBadge>}
    </SidebarMenuItem>;
  };
  return <Sidebar collapsible="icon">
    <SidebarHeader><div className="flex h-12 items-center gap-2 overflow-hidden rounded-md p-2 group-data-[collapsible=icon]:size-8! group-data-[collapsible=icon]:p-0!">
      <img src={symbol} alt="0xSk1ll" className="size-8 shrink-0 object-contain" />
      <div className="grid min-w-0 flex-1 gap-1 text-left text-sm leading-tight group-data-[collapsible=icon]:hidden"><span aria-hidden className="truncate font-semibold">0xSk1ll</span>
        <span className="truncate font-mono text-[11px] text-muted-foreground">{status.machine_id}</span></div>
    </div></SidebarHeader>
    <SidebarContent><nav aria-label="Main navigation" className="contents">
      <SidebarGroup><SidebarGroupContent><SidebarMenu>{(Object.keys(screens) as Screen[]).filter(name => name !== 'Settings').map(item)}</SidebarMenu></SidebarGroupContent></SidebarGroup>
      <SidebarGroup className="mt-auto"><SidebarGroupContent><SidebarMenu>{item('Settings')}</SidebarMenu></SidebarGroupContent></SidebarGroup>
    </nav></SidebarContent>
    <SidebarRail />
  </Sidebar>;
}

export function App() {
  const [screen, setScreen] = useState<Screen>(() => screenFromHash(window.location.hash));
  const [syncOpen, setSyncOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const sidebarPreference = useRef(storedSidebar());
  const [sidebarOpen, setSidebarOpen] = useState(() => wideWindow() && (sidebarPreference.current ?? true));
  const changeSidebar = useCallback((open: boolean) => {
    setSidebarOpen(open);
    // A narrow window starts collapsed; opening the sidebar there is for the moment.
    if (!wideWindow()) return;
    sidebarPreference.current = open;
    storeSidebar(open);
  }, []);
  useEffect(() => onSidebarRestored(open => { sidebarPreference.current = open; if (wideWindow()) setSidebarOpen(open); }), []);
  const [skillsHandoff, setSkillsHandoff] = useState<SkillsHandoff>({});
  const librarySession = useRef(newLibrarySession), matrixSession = useRef(newMatrixSession), activitySession = useRef(newActivitySession);
  const [draftTarget, setDraftTarget] = useState<DraftTarget>();
  const draftSession = useRef<DraftSession>({ excluded: [], expanded: [] });
  // Each request increments, so the dialog opens again even when Imports is already shown.
  const [openAdd, setOpenAdd] = useState(0);
  const [matrixTarget, setMatrixTarget] = useState<{ item: string; harness?: string }>();
  const [openHistory, setOpenHistory] = useState<object>();
  const [collectionTarget, setCollectionTarget] = useState<{ id?: string }>();
  const [status, setStatus] = useState<StatusView>();
  // Counts failed polls: each one looks again whether an editor still holds unsaved text.
  const [, setFailures] = useState(0);
  const [checklist, setChecklist] = useState(0);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [checklistReopened, setChecklistReopened] = useState(false);
  const [checklistShown, setChecklistShown] = useState(false);
  const [machineTarget, setMachineTarget] = useState<{ id: string }>();
  const [connect, setConnect] = useState(0);
  // The history under review, by where it is from.
  const [resolving, setResolving] = useState<Divergence>();
  const review = (source: Divergence['source']) => setResolving(status?.divergences?.find(value => value.source === source));
  const [apiMismatch, setApiMismatch] = useState('');
  const closeChecklist = useCallback(() => setChecklistReopened(false), []);
  const [reachable, setReachable] = useState<boolean>();
  const [error, setError] = useState('');
  const [socket, setSocket] = useState('Default Daemon socket');
  const [revisions, setRevisions] = useState({ content: 0, library: 0, imports: 0, machines: 0 });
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
  const ready = !!status && status.repo_ready;
  const setupDone = () => { showGettingStarted(); changed(); };
  const skills = useResource(api.skills, revision, undefined, ready);
  const refreshSkills = skills.refresh;
  useEffect(() => {
    if (!ready || screen !== 'Library' || reachable === false || apiMismatch) return;
    // Unmanaged skills can change without changing any daemon status fields.
    const timer = setInterval(() => void refreshSkills(), 15000);
    return () => clearInterval(timer);
  }, [ready, screen, reachable, apiMismatch, refreshSkills]);
  const imports = useResource(api.imports, revisions.imports, undefined, ready);
  const peers = useResource(api.peers, revisions.machines, undefined, !!status);
  const refreshPeers = peers.refresh;
  const refreshImports = imports.refresh;
  // Only the palette lists them outside their screen.
  const palette = useResource(api.collections, revision, undefined, ready && paletteOpen);
  const [refreshPending, setRefreshPending] = useState(false);
  // Until what the screen shows is read again, and long enough to be seen.
  const refreshAll = async () => {
    setRefreshPending(true); invalidate(allTopics, true);
    await new Promise(resolve => setTimeout(resolve, 400));
    await readsSettled();
    setRefreshPending(false);
  };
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
  useEffect(() => guardWindowClose(() => {
    if (fileEditState.current !== 'clean') return fileEditState.current;
    const work = openWork();
    // A commit message is kept between visits to Draft, but not past the window.
    return work === 'saving' || savingAssignments() ? 'saving' : work === 'clean' && draftSession.current.message ? 'dirty' : work;
  }), []);
  const navigate = useCallback((next: Screen, machine?: string) => {
    // Staying on a screen keeps an open file, so there is nothing to ask.
    if (dialogBusy() || (next !== screen && !canLeaveFile(fileEditState.current))) return false;
    // Already there: no screen change will move the focus.
    if (next === screen) requestAnimationFrame(() => { if (document.activeElement === document.body) heading.current?.focus(); });
    // Staying in the Library keeps its search and filter.
    else { navigated.current = true; setSkillsHandoff({}); }
    setMatrixTarget(undefined); setOpenHistory(undefined);
    setCollectionTarget(undefined);
    setDraftTarget(undefined);
    setMachineTarget(machine ? { id: machine } : undefined);
    setOpenAdd(0); setConnect(0);
    setScreen(next);
    window.location.hash = screenHash(next);
    if (next === 'Machines' || next === 'Assignment' || next === 'Collections') void refreshPeers();
    if (next === 'Imports') void refreshImports();
    if (next === 'Library' && ready) void refreshSkills();
    return true;
  }, [ready, screen, refreshSkills, refreshPeers, refreshImports]);
  // Some screens pass this straight to onClick, so only a string names an item.
  const reviewDraft = (item?: unknown) => { if (navigate('Draft') && typeof item === 'string') setDraftTarget({ item }); };
  // The palette also opens over a dialog.
  const jump = (next: Screen, machine?: string) => canLeaveTyped() && navigate(next, machine);
  const then = (left: boolean, action: () => void) => { if (left) action(); return left; };
  const addImport = () => then(jump('Imports'), () => setOpenAdd(n => n + 1));
  // In the Library already, no screen is left, but an open item is.
  const inLibrary = (handoff: SkillsHandoff) => then(screen === 'Library' ? canLeaveTyped() && canLeaveFile(fileEditState.current) : jump('Library'), () => { fileEditState.current = 'clean'; setSkillsHandoff(handoff); });
  const connectMachine = () => then(jump('Machines'), () => setConnect(n => n + 1));
  const inSettings = (id: string) => then(jump('Settings'), () => { requestAnimationFrame(() => requestAnimationFrame(() => { const control = document.getElementById(id); control?.scrollIntoView?.({ block: 'center' }); control?.focus(); })); });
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
      // A held Enter would open a confirmation, then press the button it focuses, and so on.
      if (event.key === 'Enter' && event.repeat && event.target instanceof Element && event.target.closest('button')) event.preventDefault();
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') { event.preventDefault(); if (!event.repeat && !blocked()) setPaletteOpen(value => !value); }
      const plain = !event.metaKey && !event.ctrlKey && !event.altKey && !(event.target instanceof HTMLElement && event.target.closest('input, textarea, select, [contenteditable="true"]')) && !openDialogs().length;
      if (event.key === '?' && plain && !blocked()) { event.preventDefault(); setShortcutsOpen(true); }
      if (event.key === '/' && plain) {
        const input = document.querySelector<HTMLInputElement>('#main input[type="search"], #main input[aria-label*="Search"], #main input[placeholder*="Search"]');
        if (input) { event.preventDefault(); input.focus(); }
      }
    };
    const stopTracking = trackTyping();
    window.addEventListener('resize', resize); window.addEventListener('keydown', keydown);
    return () => { window.removeEventListener('resize', resize); window.removeEventListener('keydown', keydown); stopTracking(); };
  }, []);
  useEffect(() => {
    // Move keyboard and screen-reader focus to the new screen after navigation.
    if (navigated.current) { navigated.current = false; heading.current?.focus({ preventScroll: true }); }
  }, [screen]);
  // Each screen starts at its top; the Library and Activity then go back to where the user was.
  useLayoutEffect(() => { if (navigated.current) document.documentElement.scrollTop = 0; }, [screen]);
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
    // `last_contact` moves on without an event.
    const pollMachines = setInterval(() => invalidate(['machines']), 15000);
    const unlisteners: (() => void)[] = [];
    const subscriptions = [
      ...['status', 'draft', 'assignment', 'library', 'imports', 'peers'].map(name => listen(name, () => hint(eventTopics(name)))),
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
      alive = false; clearInterval(pollMachines);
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
        const next = await asRead(api.status());
        if (current !== generation) return;
        // An unchanged status keeps its object, so an idle poll re-renders nothing.
        setStatus(previous => JSON.stringify(previous) === JSON.stringify(next) ? previous : next);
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
          if (queued) void refresh();
          else timer = setTimeout(refresh, 5000);
        }
      }
    };
    requestStatus.current = refresh;
    void refresh();
    return () => { generation++; clearTimeout(timer); };
  }, [invalidate]);
  const preserveEditor = fileEditState.current !== 'clean';
  const canLeaveForUpdate = () => canLeaveFile(fileEditState.current)
    && (!savingAssignments() || window.confirm('Assignment changes are still being saved. Restart anyway?'));
  const cutOff = !!apiMismatch || reachable === false;
  const settingUp = !!status && (!status.repo_ready || !!status.review_harnesses);
  // Once the App shows, it stays mounted under the connection page. An unsaved edit keeps it usable instead.
  const loaded = !!status && !settingUp;
  if (apiMismatch && !loaded) return <TooltipProvider><ConnectionPage socket={socket} error={apiMismatch} apiMismatch /></TooltipProvider>;
  if (reachable === false && !loaded) return <TooltipProvider><ConnectionPage socket={socket} error={error} /></TooltipProvider>;
  if (!status) return <main className="grid min-h-svh place-items-center bg-muted/40 p-6"><div className="flex w-full max-w-sm flex-col items-start gap-3">
    <Wordmark /><p className="flex items-center gap-2 text-sm text-muted-foreground" role="status"><LoaderCircle aria-hidden className="size-4 animate-spin" />Connecting to the Daemon…</p><ErrorNotice error={error} /></div></main>;
  if (!status.repo_ready) return <ToastProvider><TooltipProvider><SetupWizard status={status} peers={peers} onDone={setupDone} /></TooltipProvider></ToastProvider>;
  if (status.review_harnesses) return <ToastProvider><TooltipProvider><HarnessReview entries={skills.data} onDone={setupDone} /></TooltipProvider></ToastProvider>;
  const disconnected = cutOff ? apiMismatch || 'Daemon disconnected. Your unsaved changes are still here. Reconnect before saving.' : undefined;
  const canSync = ready && !cutOff;
  const linked = peers.data?.peers.filter(peer => peer.link === 'connected' || peer.link === 'offline') ?? [];
  const connection = cutOff ? 'Daemon disconnected' : linked.length ? `${linked.filter(peer => peer.link === 'connected').length} of ${plural(linked.length, 'Machine')} connected` : 'Daemon connected';
  const conflict = status.report.conflicts[0];
  const diverged = status.divergences?.find(value => value.source === resolving?.source);
  return <ToastProvider><TooltipProvider><SidebarProvider open={sidebarOpen} onOpenChange={changeSidebar}>
    <a href="#main" onClick={event => { event.preventDefault(); document.getElementById('main')?.focus(); }} className="sr-only z-50 rounded-md bg-background px-3 py-2 text-sm shadow focus:not-sr-only focus:fixed focus:top-2 focus:left-2">Skip to content</a>
    <AppSidebar peers={peers.data} screen={screen} setScreen={navigate} status={status} importUpdates={imports.data?.updates.length ?? 0} importErrors={imports.data?.errors.length ?? 0} unmanagedCount={skills.data?.filter(entry => entry.type === 'unmanaged').length ?? 0} />
    <SidebarInset className="min-w-0">
      <header className="@container/header sticky top-0 z-10 flex h-12 shrink-0 items-center gap-2 border-b bg-background px-4 md:gap-3 md:px-[18px]">
        <SidebarTrigger className="-ml-1 size-8" />
        {!sidebarOpen && <Separator orientation="vertical" className="data-vertical:h-4 data-vertical:self-auto" />}
        <span className={cn('hidden min-w-0 truncate text-xs text-muted-foreground', !sidebarOpen && 'md:block')}>{status.machine_id}</span>
        <Button variant="search" className="ml-auto h-8 min-w-0 shrink gap-2 @min-[51.5rem]/header:w-full @min-[51.5rem]/header:max-w-72" aria-keyshortcuts="Control+K" onClick={() => setPaletteOpen(true)}>
          <Search data-icon="inline-start" /><span className="truncate @max-[51.5rem]/header:sr-only">Jump to machine, skill, action…</span><kbd aria-hidden className="ml-auto rounded border px-1 font-mono text-[10px]">Ctrl K</kbd>
        </Button>
        <span className="flex shrink-0 items-center gap-2 text-xs text-muted-foreground" role="status" aria-label={connection}>
          <span className={cn('size-2 shrink-0 rounded-full', cutOff ? 'bg-warning' : 'bg-success')} aria-hidden />
          <span className="hidden sm:inline">{connection}</span>
        </span>
        <Tooltip><TooltipTrigger render={<Button variant="outline" className="@max-[51.5rem]/header:w-8 @max-[51.5rem]/header:px-0" disabled={!canSync} onClick={() => setSyncOpen(true)} />}>
          <FolderSync /><span className="@max-[51.5rem]/header:sr-only">Update Harnesses</span></TooltipTrigger><TooltipContent>Review what differs in this Machine's Harnesses and update them. This normally happens by itself.</TooltipContent></Tooltip>
        <Tooltip><TooltipTrigger render={<Button variant="ghost" size="icon" aria-label="Refresh" aria-busy={refreshPending} aria-disabled={refreshPending} onClick={() => { if (!refreshPending) void refreshAll(); }} />}>
          <RefreshCw className={cn(refreshPending && 'animate-spin')} /></TooltipTrigger><TooltipContent>Refresh</TooltipContent></Tooltip>
        <ThemeSelector />
      </header>
      <main id="main" tabIndex={-1} className="flex w-full min-w-0 flex-col gap-5 px-[18px] py-4">
        {preserveEditor && disconnected && <Alert role="status">{disconnected}</Alert>}
        <div className="flex flex-col gap-1"><h1 ref={heading} tabIndex={-1} className="rounded-sm text-2xl font-semibold tracking-tight outline-none focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-ring">{screen}</h1>
          {screens[screen].description && <p className="text-sm text-muted-foreground">{screens[screen].description}</p>}</div>
        <AppUpdateNotice canLeave={canLeaveForUpdate} />
        {status.backup?.authorization_required && <Alert variant="warning" role="status" className="flex flex-wrap items-center gap-3">
          <TriangleAlert /><AlertTitle className="min-w-0 flex-1">Backup needs authorization. Unlock your SSH agent or check your Git credentials, then retry.</AlertTitle>
          <Button size="sm" variant="outline" onClick={() => {
            if (status.backup?.state === 'pending') void runAction('push', 'Pushing…', 'Push failed', async () => pushToast(await api.push()));
            else void runAction('check-backup', 'Checking backup…', 'Backup check failed', async () => { await api.checkBackup(); return { title: 'Backup checked' }; });
          }}>Retry</Button>
        </Alert>}
        <VersionNotices status={status} app={appVersion} />
        <ErrorNotice error={error} />
        {status.divergences?.map(value => { const name = sourceName(value.source, peers.data); return <Alert key={value.source} variant="warning" role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <GitFork /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">This Machine and {name} have diverged: each has commits the other doesn't</AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" aria-label={`Review and merge: ${name}`} onClick={() => setResolving(value)}>Review and merge</Button></Alert>; })}
        {status.last_error && <Alert variant="destructive" role="alert" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <CircleAlert /><div className="min-w-0 flex-1 basis-72"><AlertTitle>The last Harness update failed</AlertTitle><AlertDescription className="[overflow-wrap:anywhere]">{forApp(status.last_error)}</AlertDescription></div>
          <Button size="sm" variant="outline" className="ml-auto" disabled={!canSync} onClick={() => setSyncOpen(true)}>Update Harnesses…</Button></Alert>}
        {updateBlocked(status) && screen !== 'Draft' && <Alert variant="warning" role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <TriangleAlert /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">{status.report.clashes.length ? `Update blocked: ${plural(status.report.clashes.length, 'item')} changed on both sides` : 'Update blocked: it stopped half-way'}</AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" onClick={() => navigate('Draft')}>Review in Draft</Button></Alert>}
        {!!peers.data?.requests.length && screen !== 'Machines' && <Alert role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <Monitor /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">{peers.data.requests.map(request => request.machine.name).join(', ')} {peers.data.requests.length === 1 ? 'asks' : 'ask'} to be linked</AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" onClick={() => navigate('Machines')}>Review request</Button></Alert>}
        {conflict && (screen === 'Library' || screen === 'Draft') && <Alert variant="warning" role="status" className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2.5 *:[svg]:translate-y-0">
          <TriangleAlert /><AlertTitle className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {status.report.conflicts.length === 1
              ? <>Conflict in <code className="font-mono">{conflict.item.replace(/^(skill|rule):/, '')}</code></>
              : `${status.report.conflicts.length} Conflicts`}
          </AlertTitle>
          <Button size="sm" variant="outline" className="ml-auto" onClick={() => navigate('Conflicts')}>Resolve</Button>
        </Alert>}
        {screen === 'Library' && <GettingStarted key={checklist} reopened={checklistReopened} onDismiss={closeChecklist} onShown={setChecklistShown} status={status} entries={skills.data} linked={linked.length > 0} connect={connectMachine} setUpBackup={() => inSettings('backup-url')}
          addImport={addImport} newSkill={() => setSkillsHandoff({ create: 'skill' })}
          newRule={() => setSkillsHandoff({ create: 'rule' })} showUnmanaged={() => setSkillsHandoff({ filter: 'unmanaged' })} reviewDraft={reviewDraft} />}
        {screen === 'Library' && <><ErrorNotice title="Could not read the Library" error={skills.error} read={skills} />{!skills.data && skills.error && <RepoDiagnostics revision={revision} />}{!skills.data ? !skills.error && <Loading />
          : <Skills checklist={checklistShown} disconnected={disconnected} fileEditState={fileEditState} session={librarySession} handoff={skillsHandoff} status={status} peers={peers} entries={skills.data} revision={revision} marksRevision={revisions.library} changed={changed} reviewDraft={reviewDraft} assignment={(item, harness) => { if (navigate('Assignment')) setMatrixTarget({ item, harness }); }} addImport={addImport} openImports={() => navigate('Imports')} />}</>}
        {screen === 'Collections' && (skills.data ? <Collections target={collectionTarget} revision={revision + revisions.machines} status={status} entries={skills.data} changed={changed} reviewDraft={reviewDraft} />
          : <><ErrorNotice title="Could not read the Library" error={skills.error} read={skills} />{!skills.error && <Loading />}</>)}
        {screen === 'Assignment' && <Matrix session={matrixSession} entries={skills.data} revision={revision + revisions.machines} status={status} target={matrixTarget} openHistory={openHistory} />}
        {screen === 'Machines' && <Machines peers={peers} status={status} changed={changed} target={machineTarget} connect={connect} />}
        {screen === 'Draft' && <Draft resolve={review} peers={peers.data} revision={revision} status={status} changed={changed} target={draftTarget} session={draftSession} />}
        {screen === 'Conflicts' && <Conflicts revision={revision} changed={changed} reviewDraft={reviewDraft} />}
        {screen === 'Imports' && <Imports openAdd={openAdd} imports={imports} changed={changed} reviewDraft={reviewDraft} />}
        {screen === 'Activity' && <Activity session={activitySession} revision={revision + revisions.imports + revisions.machines} entries={skills.data} open={item => inLibrary({ open: item })} />}
        {screen === 'Settings' && <Settings resolveBackup={() => review('backup')} revision={revision} status={status} socket={socket} changed={changed} canLeave={canLeaveForUpdate} />}
      </main>
    </SidebarInset>
    {syncOpen && <SyncDialog onClose={() => setSyncOpen(false)} changed={changed} />}
    {resolving && <ResolveDialog key={resolving.source} divergence={diverged ?? resolving} gone={!diverged} name={sourceName(resolving.source, peers.data)} onClose={() => setResolving(undefined)} changed={changed} reviewDraft={reviewDraft} />}
    {cutOff && !preserveEditor && <ConnectionLayer socket={socket} error={apiMismatch || error} apiMismatch={!!apiMismatch} />}
    <Shortcuts open={shortcutsOpen} onOpenChange={setShortcutsOpen} />
    <CommandPalette open={paletteOpen} onOpenChange={setPaletteOpen} fallbackFocus={heading}
      otherwise={query => ({ id: 'cmd-search-library', label: `Search the Library for "${query}"`, select: () => inLibrary({ search: query }) })} commands={[
      ...(Object.keys(screens) as Screen[]).map(name => ({ id: `cmd-screen-${name}`, label: `Go to: ${name}`, keywords: screens[name].keywords, select: () => jump(name) })),
      ...(peers.data?.peers ?? []).map(peer => ({ id: `cmd-machine-${peer.id}`, label: `Machine: ${peerName(peer, peers.data!)}`, select: () => jump('Machines', peer.id) })),
      ...(palette.data?.collections ?? []).map(({ id, name, description }) => ({ id: `cmd-collection-${id}`, label: `Collection: ${name}`, keywords: description ?? '', select: () => then(jump('Collections'), () => setCollectionTarget({ id })) })),
      { id: 'cmd-action-connect', label: 'Action: Connect a Machine', keywords: 'link peer ssh', select: connectMachine },
      ...(status.backup ? [{ id: 'cmd-action-pull', background: true, label: 'Action: Pull from backup', select: () => void runAction('pull', 'Pulling…', 'Pull failed', async () => pullToast(await api.pull())) },
        { id: 'cmd-action-push', background: true, label: 'Action: Push to backup', select: () => void runAction('push', 'Pushing…', 'Push failed', async () => pushToast(await api.push())) }] : []),
      ...(canSync ? [{ id: 'cmd-action-sync', label: 'Action: Update Harnesses', keywords: 'sync now', select: () => setSyncOpen(true) }] : []),
      { id: 'cmd-action-check-imports', background: true, label: 'Action: Check Imports', select: () => void runAction('check-imports', 'Checking Imports…', 'Import check failed', async () => { const result = await api.checkImports(); return { title: 'Import check complete', description: `${plural(result.updates.length, 'update')}, ${plural(result.errors.length, 'failed check')}`, tone: result.errors.length ? 'destructive' : undefined }; }) },
      { id: 'cmd-action-getting-started', label: 'Action: Show getting started', select: () => then(jump('Library'), () => { showGettingStarted(); setChecklistReopened(true); setChecklist(value => value + 1); }) },
      { id: 'cmd-action-shortcuts', label: 'Action: Show keyboard shortcuts', keywords: 'keys hotkeys help guide docs', select: () => setShortcutsOpen(true) },
      { id: 'cmd-action-check-updates', label: 'Action: Check for app updates', select: () => then(jump('Settings'), () => void checkForUpdate()) },
      { id: 'cmd-action-add-import', label: 'Action: Add Import', select: addImport },
      ...(['Skill', 'Rule'] as const).map(type => ({ id: `cmd-action-new-${type.toLowerCase()}`, label: `Action: New ${type}`, select: () => inLibrary({ create: type === 'Skill' ? 'skill' : 'rule' }) })),
      { id: 'cmd-action-new-collection', label: 'Action: New collection', keywords: 'group', select: () => then(jump('Collections'), () => setCollectionTarget({})) },
      { id: 'cmd-action-deleted', label: 'Action: Show deleted items', keywords: 'restore undelete bring back', select: () => inLibrary({ deleted: true }) },
      { id: 'cmd-action-assignment-history', label: 'Action: Show Assignment history', keywords: 'undo restore snapshot', select: () => then(jump('Assignment'), () => setOpenHistory({})) },
      { id: 'cmd-action-export', label: 'Action: Export configuration', keywords: 'save file machine settings', select: () => inSettings('export-configuration') },
      { id: 'cmd-action-restore', label: 'Action: Restore configuration', keywords: 'import file machine settings', select: () => inSettings('restore-configuration') },
      ...(['light', 'dark', 'system'] as const).map(mode => ({ id: `cmd-theme-${mode}`, background: true, label: `Theme: ${mode.charAt(0).toUpperCase()}${mode.slice(1)}`, keywords: 'theme settings appearance mode', select: () => setMode(mode) })),
      ...(skills.data ?? []).map(entry => { const key = entry.item ?? `unmanaged:${entry.name}`; return { id: `cmd-${encodeURIComponent(key)}`, label: `${entry.type === 'rule' ? 'Rule' : 'Skill'}: ${entry.name}`, keywords: [...entry.tags, entry.description].join(' '), select: () => inLibrary({ open: key }) }; }),
    ]} />
  </SidebarProvider></TooltipProvider></ToastProvider>;
}
