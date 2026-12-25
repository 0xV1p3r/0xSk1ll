import { afterEach, expect, it, vi } from 'vitest';
import { waitFor } from '@testing-library/react';
import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { guardWindowClose } from '../windowClose';

const inApp = globalThis as { isTauri?: boolean };
afterEach(() => { delete inApp.isTauri; });

it('answers each close request with the editor\'s current state', async () => {
  const calls: unknown[] = [];
  mockIPC((cmd, args) => { calls.push([cmd, args]); }, { shouldMockEvents: true });
  guardWindowClose(() => 'dirty')();
  await emit('window-close-requested');
  expect(calls, 'a page in a browser has no app to answer').toEqual([]);

  inApp.isTauri = true;
  const state = vi.fn<() => 'clean' | 'dirty' | 'saving'>(() => 'clean');
  const stop = guardWindowClose(state);
  await waitFor(() => expect(calls).toEqual([['close_state', { state: 'clean' }]]));
  for (const next of ['dirty', 'saving'] as const) {
    state.mockReturnValue(next);
    await emit('window-close-requested');
    await waitFor(() => expect(calls.at(-1)).toEqual(['close_state', { state: next }]));
  }
  stop();
  await Promise.resolve();
  await emit('window-close-requested');
  expect(calls).toHaveLength(3);
});
