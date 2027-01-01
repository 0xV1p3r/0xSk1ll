// Port of shadcn-svelte-extras' theme-selector: icon button with a Light / Dark / System menu.
import { useEffect, useSyncExternalStore } from 'react';
import { Moon, Sun } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';

export type Mode = 'light' | 'dark' | 'system';
const key = 'sk1ll-theme';

// Holds the choice when storage is unavailable.
let unsaved: Mode = 'system';
function stored(): Mode {
  try {
    const value = localStorage.getItem(key);
    return value === 'light' || value === 'dark' ? value : 'system';
  } catch { return unsaved; }
}
function apply() {
  const mode = stored(), root = document.documentElement;
  const dark = mode === 'dark' || (mode === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
  if (root.classList.contains('dark') !== dark) {
    // Without this, every control fades over from the old theme on its own.
    root.classList.add('theme-switching');
    requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove('theme-switching')));
  }
  root.classList.toggle('dark', dark);
  root.style.colorScheme = dark ? 'dark' : 'light';
}
const listeners = new Set<() => void>();
export function setMode(mode: Mode) {
  unsaved = mode;
  try { if (mode === 'system') localStorage.removeItem(key); else localStorage.setItem(key, mode); } catch { /* not persisted */ }
  apply();
  listeners.forEach(listener => listener());
}
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

export const currentMode = stored;

export const useMode = () => useSyncExternalStore(subscribe, stored);

export function ThemeSelector() {
  const mode = useMode();
  useEffect(() => {
    const preference = window.matchMedia('(prefers-color-scheme: dark)');
    apply();
    preference.addEventListener('change', apply);
    return () => preference.removeEventListener('change', apply);
  }, []);
  return <DropdownMenu>
    <DropdownMenuTrigger render={<Button variant="ghost" size="icon" className="relative" />}>
      <Sun className="scale-100 rotate-0 motion-safe:transition-[scale,rotate]! dark:scale-0 dark:-rotate-90" />
      <Moon className="absolute scale-0 rotate-90 motion-safe:transition-[scale,rotate]! dark:scale-100 dark:rotate-0" />
      <span className="sr-only">Theme</span>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end">
      <DropdownMenuRadioGroup value={mode} onValueChange={value => setMode(value as Mode)}>
        <DropdownMenuRadioItem value="light" closeOnClick>Light</DropdownMenuRadioItem>
        <DropdownMenuRadioItem value="dark" closeOnClick>Dark</DropdownMenuRadioItem>
        <DropdownMenuRadioItem value="system" closeOnClick>System</DropdownMenuRadioItem>
      </DropdownMenuRadioGroup>
    </DropdownMenuContent>
  </DropdownMenu>;
}
