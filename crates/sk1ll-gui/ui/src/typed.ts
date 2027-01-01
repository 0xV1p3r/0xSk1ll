import { dialogBusy } from './hooks';

// Toasts have the dialog role too, so look for the dialog component.
export const openDialogs = () => [...document.querySelectorAll<HTMLElement>('[data-slot="dialog-content"]')];
// Dialogs whose text the user edited. Closing one, or leaving its screen, would lose it.
const typed = new WeakSet<Element>();
// The palette's query and a tag half typed are nothing to lose, and the file editor has its own guard.
const input = ({ target }: Event) => { const dialog = target instanceof Element && !target.matches('[role="combobox"], [type="search"], #skill-file-content, #new-tag') && target.closest('[data-slot="dialog-content"]'); if (dialog) typed.add(dialog); };
export function trackTyping() {
  window.addEventListener('input', input);
  return () => window.removeEventListener('input', input);
}
export const isTyped = (dialog: Element | null | undefined) => !!dialog && typed.has(dialog);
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
