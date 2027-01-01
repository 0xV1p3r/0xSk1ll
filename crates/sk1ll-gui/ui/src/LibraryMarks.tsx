// The star and the pin of an item, in its row of the Library and in its details.
import { ArrowDown, ArrowUp, Pin, Star } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import type { EditLibrary, ItemId, LibraryMarks } from './types';
import { pinStep } from './library';

export type Marking = {
  marks: Pick<LibraryMarks, 'favorites' | 'pins'>; edit: (request: EditLibrary) => void;
  /** Why they can't be changed. */
  disabled?: string; /** An ID that some item has, so one a move goes past. */ present: (id: ItemId) => boolean;
};
/** Moves a pinned item one place, if there is one. */
export function movePin({ marks, edit, disabled, present }: Marking, id: ItemId, up: boolean) {
  const step = !disabled && pinStep(marks.pins, present, id, up);
  if (step) edit({ move_pin: { id, ...step } });
}

/** In a row, a mark that isn't set shows while the row is pointed at or has the focus. */
export function MarkButtons({ id, name, marking, inRow = false }: { id: ItemId; name: string; marking: Marking; inRow?: boolean }) {
  const { marks, edit, disabled, present } = marking;
  const favorite = marks.favorites.includes(id), pinned = marks.pins.includes(id);
  const buttons = [
    { on: favorite, Icon: Star, label: 'Favorite', hint: favorite ? 'Remove from favorites' : 'Add to favorites', set: { [favorite ? 'unfavorite' : 'favorite']: [id] } },
    { on: pinned, Icon: Pin, label: 'Pin', hint: pinned ? 'Unpin' : 'Pin to the top of the Library', set: { [pinned ? 'unpin' : 'pin']: [id] } },
  ];
  // The second click of a double-click does nothing: a pin has moved its row by then, so another one is under the pointer.
  return <span className="inline-flex shrink-0 items-center gap-0.5">{buttons.map(({ on, Icon, label, hint, set }) =>
    <Button key={label} variant="ghost" size={inRow ? 'icon-xs' : 'xs'} aria-pressed={on} aria-label={inRow ? `${label} ${name}` : undefined} title={disabled ?? hint} aria-disabled={!!disabled || undefined}
      className={cn(on ? 'text-brand-ink' : 'text-muted-foreground', inRow && !on && 'opacity-0 group-focus-within/item:opacity-100 group-hover/item:opacity-100 focus-visible:opacity-100 [@media(hover:none)]:opacity-100')}
      onClick={event => { event.stopPropagation(); if (!disabled && event.detail < 2) edit(set); }}><Icon data-icon={inRow ? undefined : 'inline-start'} className={on ? 'fill-current' : undefined} />{!inRow && (label === 'Favorite' ? 'Favorite' : pinned ? 'Pinned' : 'Pin')}</Button>)}
    {!inRow && pinned && ([['Move pin up', ArrowUp, true], ['Move pin down', ArrowDown, false]] as const).map(([label, Icon, up]) => pinStep(marks.pins, present, id, up)
      && <Button key={label} variant="ghost" size="icon-xs" className="text-muted-foreground" aria-label={label} title={disabled ?? label} aria-disabled={!!disabled || undefined} onClick={() => movePin(marking, id, up)}><Icon /></Button>)}
  </span>;
}
