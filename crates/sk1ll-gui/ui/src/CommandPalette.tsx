import { useEffect, useRef, useState, type RefObject } from 'react';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';
import { searchScore } from './model';
// `background` commands run in place, so focus returns to where it was instead of to a new screen.
// `id` must not change while the command exists: the highlight follows it. `keywords` are other words that find it.
// `select` answers false when the user declined to leave, so the focus goes back too.
export type Command = { id: string; label: string; select: () => unknown; background?: boolean; keywords?: string };
// The part after "Skill: " or "Action: " is the name and weighs most.
const score = (query: string, { label, keywords }: Command) => searchScore(query, label.replace(/^[^:]+: /, ''), label, keywords);
export function CommandPalette({ open, onOpenChange, commands, otherwise, fallbackFocus }: { /** The last choice for any query, after all that match. */ otherwise?: (query: string) => Command; open: boolean; onOpenChange: (open: boolean) => void; commands: Command[]; fallbackFocus: RefObject<HTMLElement | null> }) {
  const navigating = useRef(false);
  const previousFocus = useRef<Element | null>(null);
  const [query, setQuery] = useState('');
  const [activeId, setActiveId] = useState<string>();
  // Sorting is stable, so equal matches keep the order given.
  const matches = open ? commands.map(command => ({ command, rank: score(query, command) })).filter(match => match.rank > 0).sort((a, b) => b.rank - a.rank).map(match => match.command).concat(otherwise && query.trim() ? otherwise(query.trim()) : []) : [];
  const active = Math.max(0, matches.findIndex(command => command.id === activeId));
  const highlighted = matches[active]?.id;
  useEffect(() => { if (open) navigating.current = false; else { setQuery(''); setActiveId(undefined); } }, [open]);
  // Pinned, so a refresh that adds a better match doesn't move it under the user's Enter.
  useEffect(() => { if (open) setActiveId(highlighted); }, [open, highlighted]);
  useEffect(() => { if (open && highlighted) document.getElementById(highlighted)?.scrollIntoView?.({ block: 'nearest' }); }, [open, highlighted]);
  const select = (command: Command) => { navigating.current = !command.background; onOpenChange(false); if (command.select() === false) navigating.current = false; };
  return <Dialog open={open} onOpenChange={onOpenChange}><DialogContent className="top-[12dvh] max-h-[76dvh] translate-y-0" initialFocus={() => { previousFocus.current = document.activeElement; return true; }}
    finalFocus={() => { const previous = previousFocus.current; return navigating.current ? false : previous instanceof HTMLElement && previous !== document.body && previous.isConnected ? previous : fallbackFocus.current; }}>
    <DialogHeader><DialogTitle>Jump to</DialogTitle><DialogDescription>Search screens, Machines, Skills, Rules, collections and actions.</DialogDescription></DialogHeader>
    <Input placeholder="Search machine, skill, action…" aria-label="Search commands" role="combobox" aria-autocomplete="list" aria-expanded="true" aria-controls="command-results"
      aria-activedescendant={highlighted} value={query} onChange={event => { setQuery(event.target.value); setActiveId(undefined); }}
      onKeyDown={event => { if (event.key === 'ArrowDown' || event.key === 'ArrowUp') { event.preventDefault(); setActiveId(matches[(active + (event.key === 'ArrowDown' ? 1 : -1) + matches.length) % matches.length]?.id); }
        if (event.key === 'Enter' && matches[active]) { event.preventDefault(); select(matches[active]); } }} />
    <div id="command-results" role="listbox" aria-label="Commands" className="flex max-h-[min(20rem,calc(76dvh-8.75rem))] flex-col overflow-auto">
      {matches.map(command => <div key={command.id} id={command.id} role="option" aria-selected={command.id === highlighted}
        className={cn('cursor-pointer rounded-md px-3 py-2 text-sm', command.id === highlighted && 'bg-accent text-accent-foreground')}
        onMouseMove={event => { if (event.movementX || event.movementY) setActiveId(command.id); }} onClick={() => select(command)}>{command.label}</div>)}
      {!matches.length && <p role="status" className="p-3 text-sm text-muted-foreground">No matching commands</p>}
    </div>
  </DialogContent></Dialog>;
}
