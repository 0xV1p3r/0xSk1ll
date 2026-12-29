// The app's own preferences that a configuration file carries. The rest of what the app keeps stays out: the window's
// place and size, dismissed notices, and which Machines and groups Assignment shows, which name linked Machines.
import { currentMode, setMode } from './components/theme-selector';
import { checkAutomatically, setCheckAutomatically } from './updateStore';
import type { AppPreferences } from './types';

const sidebarKey = 'sk1ll-sidebar-open';
export function storedSidebar(): boolean | null {
  try { const value = localStorage.getItem(sidebarKey); return value === 'true' ? true : value === 'false' ? false : null; } catch { return null; }
}
export function storeSidebar(open: boolean) {
  try { localStorage.setItem(sidebarKey, String(open)); } catch { /* not persisted */ }
}
const sidebarListeners = new Set<(open: boolean) => void>();
export function onSidebarRestored(listener: (open: boolean) => void) {
  sidebarListeners.add(listener);
  return () => { sidebarListeners.delete(listener); };
}

// `editor`: the preferred one, which the app's Rust side keeps.
export function readPreferences(editor: string | undefined): AppPreferences {
  const sidebar = storedSidebar();
  return { theme: currentMode(), check_updates: checkAutomatically(), ...(sidebar === null ? {} : { sidebar }), ...(editor ? { editor } : {}) };
}

// All but the editor, which is saved by a command.
export function applyPreferences({ theme, sidebar, check_updates }: AppPreferences) {
  if (theme) setMode(theme);
  if (check_updates !== undefined) setCheckAutomatically(check_updates);
  if (sidebar !== undefined) {
    storeSidebar(sidebar);
    sidebarListeners.forEach(listener => listener(sidebar));
  }
}
