import type { ReactNode } from 'react';
import { Toast } from '@base-ui/react/toast';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

export type ToastOptions = { title: string; description?: string; tone?: 'default' | 'destructive'; action?: { label: string; run: () => void } };
const manager = Toast.createToastManager<{ action?: ToastOptions['action'] }>();
// Call toast({ title, description?, tone? }) from any screen to announce a result. A failure stays until dismissed.
export const toast = ({ tone = 'default', action, ...options }: ToastOptions) => manager.add({ ...options, type: tone, timeout: tone === 'destructive' ? 0 : action ? 10000 : 5000, data: { action } });
export function useToast() { return { toast }; }
function ToastList() {
  const { toasts } = Toast.useToastManager<{ action?: ToastOptions['action'] }>();
  return toasts.map(item => <Toast.Root key={item.id} toast={item} className={cn('rounded-lg border border-control-edge bg-popover p-3 text-popover-foreground shadow-lg transition-[opacity,translate] duration-150 ease-out data-starting-style:translate-y-2 data-starting-style:opacity-0 data-ending-style:opacity-0 data-ending-style:duration-100', item.type === 'destructive' && 'border-destructive text-destructive')}>
    <Toast.Content className={cn('flex gap-3', item.data?.action ? 'flex-col' : 'items-start')}><div className="flex min-w-0 flex-1 flex-col gap-1 [overflow-wrap:anywhere]"><Toast.Title className="text-sm font-medium" /><Toast.Description className="text-xs" /></div>
      <div className="flex shrink-0 justify-end gap-2">{item.data?.action && <Toast.Close render={<Button variant="outline" size="sm" onClick={() => item.data?.action?.run()} />}>{item.data.action.label}</Toast.Close>}
      <Toast.Close render={<Button variant="ghost" size="sm" />}>Dismiss</Toast.Close></div></Toast.Content>
  </Toast.Root>);
}
export function ToastProvider({ children }: { children: ReactNode }) {
  return <Toast.Provider toastManager={manager}>{children}<Toast.Portal><Toast.Viewport className="fixed right-4 bottom-4 z-[60] [body:has([data-slot=dialog-footer])_&]:bottom-24 flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2"><ToastList /></Toast.Viewport></Toast.Portal></Toast.Provider>;
}
