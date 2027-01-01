import { dialogBusy } from './hooks';

// Toasts have the dialog role too, so look for the dialog component.
export const openDialogs = () => [...document.querySelectorAll<HTMLElement>('[data-slot="dialog-content"]')];
// Dialogs whose text the user edited, with the field edited last. Closing one, or leaving its screen, would lose it.
const typed = new WeakMap<Element, Element>();
// The palette's query and a tag half typed are nothing to lose, and the file editor has its own guard.
// Nor is a choice of what to show, which isn't part of a form.
const input = ({ target }: Event) => {
  if (!(target instanceof Element) || target.matches('[role="combobox"], [type="search"], #skill-file-content, #new-tag') || (target.matches('select') && !target.closest('form'))) return;
  const dialog = target.closest('[data-slot="dialog-content"]');
  if (dialog) typed.set(dialog, target);
};
export function trackTyping() {
  window.addEventListener('input', input);
  return () => window.removeEventListener('input', input);
}
export const isTyped = (dialog: Element | null | undefined) => !!dialog && typed.has(dialog);
/** After a click beside a dialog, which took the focus from its field. */
export const backToTyped = (dialog: Element | undefined) => requestAnimationFrame(() => { const field = dialog && typed.get(dialog); if (document.activeElement === document.body && field instanceof HTMLElement) field.focus({ preventScroll: true }); });
/** What was typed in the dialog around `element` is saved or given up, and the dialog stays open. */
export const forgetTyped = (element: Element | null) => { const dialog = element?.closest('[data-slot="dialog-content"]'); if (dialog) typed.delete(dialog); };
export const discardTyped = () => window.confirm('Discard what you typed?');
export const canLeaveTyped = () => !openDialogs().some(isTyped) || discardTyped();

// Work of several steps that only this page drives, such as updating one Import after another.
let batches = 0;
export async function asBatch<T>(work: () => Promise<T>) {
  batches++;
  try { return await work(); } finally { batches--; }
}
/** What closing the window now would lose, apart from the file editor's text. */
export const openWork = () => batches > 0 || dialogBusy() ? 'saving' as const : openDialogs().some(isTyped) ? 'dirty' as const : 'clean' as const;
