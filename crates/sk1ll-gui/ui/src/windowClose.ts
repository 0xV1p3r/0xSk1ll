import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

// WebKitGTK closes a window without `beforeunload`. The app holds each close request instead and asks this page for the
// editor's state; it closes on 'clean' and otherwise asks the user itself, so a page that hangs can still be closed.
export function guardWindowClose(state: () => 'clean' | 'dirty' | 'saving') {
  if (!isTauri()) return () => {};
  const answer = () => { void invoke('close_state', { state: state() }).catch(e => console.error('close_state failed', e)); };
  const subscription = listen('window-close-requested', answer);
  // The first answer tells the app that this page listens. Until then the window closes at once.
  subscription.then(answer, e => console.error('Close requests are not guarded', e));
  return () => { void subscription.then(stop => stop(), () => {}); };
}
