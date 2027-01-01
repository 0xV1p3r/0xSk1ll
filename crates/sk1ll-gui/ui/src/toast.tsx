import { useEffect, useRef, type ReactNode, type RefObject } from 'react';
import { LoaderCircle } from 'lucide-react';
import { Toast } from '@base-ui/react/toast';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { forApp } from './wording';

export type ToastOptions = {
  title: string; description?: string; tone?: 'default' | 'warning' | 'destructive'; action?: { label: string; run: () => void };
  /** A toast that still shows with this id is updated in place. */
  id?: string;
  /** Still working: a spinner, and no Dismiss or timeout. Call again with the same `id` for the result. */
  pending?: boolean;
  /** Called once it is gone, whoever closed it. */
  closed?: () => void;
};
type Data = Pick<ToastOptions, 'action' | 'pending'> & { /** How often this failure happened while its toast showed. */ times: number };
const manager = Toast.createToastManager<Data>();
// Failures that show, by id, so the same one again is told apart from one that was there all along.
const shown = new Map<string, { text: string; times: number }>();
// Call toast({ title, description?, tone? }) from any screen to announce a result. A failure stays until dismissed,
// and the same failure again updates the toast that already shows. Returns the toast's id.
export function toast({ id, title, description, tone = 'default', action, pending = false, closed }: ToastOptions): string {
  const text = `${title}\n${description ?? ''}`, failed = tone === 'destructive';
  if (failed) id ??= `failure:${text}`;
  const before = id === undefined ? undefined : shown.get(id), times = before?.text === text ? before.times + 1 : 1;
  if (failed) shown.set(id!, { text, times }); else if (id !== undefined && !pending) shown.delete(id);
  return manager.add({
    id, title, description: description && forApp(description), type: tone, data: { action, pending, times: failed ? times : 1 },
    timeout: pending || failed ? 0 : action || tone === 'warning' ? 10000 : 5000,
    onClose: () => { if (id !== undefined) shown.delete(id); closed?.(); },
  });
}
export const closeToast = (id: string) => manager.close(id);
export function useToast() { return { toast }; }

const tones: Record<string, string> = { warning: 'border-warning text-warning-foreground', destructive: 'border-destructive text-destructive' };
const gap = 16, atOnce = 3;
// Lifts the toasts above the buttons of an open dialog. They only ever move up, and only for a new toast or dialog:
// they stay put when the dialog closes, and start from the corner again once all are gone.
function liftToasts(viewport: HTMLElement) {
  const footer = [...document.querySelectorAll('[data-slot=dialog-content][data-open]')].at(-1)?.querySelector('[data-slot=dialog-footer]')?.getBoundingClientRect();
  const toasts = viewport.getBoundingClientRect();
  if (!footer?.height || !toasts.height || footer.right <= toasts.left || footer.left >= toasts.right || footer.bottom <= toasts.top || footer.top >= toasts.bottom) return;
  viewport.style.bottom = `${Math.max(gap, Math.min(window.innerHeight - footer.top + gap / 2, window.innerHeight - toasts.height - gap / 2))}px`;
}
function ToastList({ viewport }: { viewport: RefObject<HTMLDivElement | null> }) {
  const { toasts: newestFirst } = Toast.useToastManager<Data>();
  // The newest comes last, at the corner. Those with a button to press come after all others, so nothing that
  // shows or goes meanwhile moves the button, and no failure can push it out of view.
  const offering = newestFirst.filter(item => item.data?.action).reverse(), others = newestFirst.filter(item => !item.data?.action);
  const held = others.slice(Math.max(1, atOnce - offering.length)), waiting = held.filter(item => item.transitionStatus !== 'ending').length;
  const toasts = [...others.reverse(), ...offering];
  const count = toasts.length;
  useEffect(() => {
    if (!count) { viewport.current?.style.removeProperty('bottom'); return; }
    let frame = 0;
    // The action that raised a toast often closes its dialog in the next render, so look after that.
    const place = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => { if (viewport.current) liftToasts(viewport.current); }); }); };
    place();
    const observer = new MutationObserver(place);
    observer.observe(document.body, { childList: true });
    return () => { cancelAnimationFrame(frame); observer.disconnect(); };
  }, [count, viewport]);
  return <>{waiting > 0 && <p className="self-end rounded-md border bg-popover px-2 py-1 text-xs text-muted-foreground shadow-sm">{waiting} older {waiting === 1 ? 'message' : 'messages'} waiting</p>}{toasts.map(item => {
    const { action, pending, times = 1 } = item.data ?? {};
    return <Toast.Root key={item.id} toast={item} hidden={held.includes(item)} className={cn('rounded-lg border border-control-edge bg-popover p-3 text-popover-foreground shadow-lg transition-[opacity,translate] duration-150 ease-out data-starting-style:translate-y-2 data-starting-style:opacity-0 data-ending-style:opacity-0 data-ending-style:duration-100', tones[item.type ?? ''])}>
      <Toast.Content className={cn('flex gap-3', action ? 'flex-col' : item.description ? 'items-start' : 'items-center')}>
        <div className="flex min-w-0 flex-1 gap-2">{pending && <LoaderCircle aria-hidden className="mt-0.5 size-4 shrink-0 animate-spin" />}
          <div className="flex min-w-0 flex-1 flex-col gap-1 [overflow-wrap:anywhere]"><Toast.Title className="text-sm font-medium" /><Toast.Description className="text-xs" />{times > 1 && <span className="text-xs">Happened {times} times.</span>}</div></div>
        {(action || !pending) && <div className="flex shrink-0 items-center justify-end gap-2">
          {action && <><span className="mr-auto text-xs text-muted-foreground"><kbd className="rounded border px-1 font-mono text-[10px]">F6</kbd> to focus</span>
            <Toast.Close render={<Button variant="outline" size="sm" onClick={() => action.run()} />}>{action.label}</Toast.Close></>}
          {!pending && <Toast.Close render={<Button variant="ghost" size="sm" />}>Dismiss</Toast.Close>}</div>}
      </Toast.Content>
    </Toast.Root>;
  })}</>;
}
export function ToastProvider({ children }: { children: ReactNode }) {
  const viewport = useRef<HTMLDivElement>(null);
  return <Toast.Provider toastManager={manager} limit={Infinity}>{children}<Toast.Portal><Toast.Viewport ref={viewport} className="fixed right-4 bottom-4 z-[60] flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2"><ToastList viewport={viewport} /></Toast.Viewport></Toast.Portal></Toast.Provider>;
}
