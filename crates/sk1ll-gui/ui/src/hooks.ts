import { useCallback, useEffect, useRef, useState } from 'react';
import { errorMessage } from './api';
import { toast } from './toast';

// Reads of every mounted screen and of the App's status that are under way.
let reads = 0;
const waiting = new Set<() => void>();
export async function asRead<T>(read: Promise<T>) {
  reads++;
  try { return await read; } finally { if (!--reads) { waiting.forEach(done => done()); waiting.clear(); } }
}
/** Once nothing is being read any more. */
export const readsSettled = () => reads ? new Promise<void>(done => waiting.add(done)) : Promise.resolve();

const replace = <T,>(_previous: T | undefined, next: T) => next;
export function useResource<T>(load: () => Promise<T>, revision: number | string, merge = replace<T>, enabled = true) {
  const [data, setData] = useState<T>();
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const [updatedAt, setUpdatedAt] = useState<number>();
  // The read whose reply counts; replacing it discards the older one.
  const running = useRef<{ load: () => Promise<T>; merge: typeof merge; again: boolean }>(undefined);
  const refresh = useCallback(async () => {
    const read = { load, merge, again: false };
    running.current = read;
    setLoading(true);
    do {
      read.again = false;
      try {
        const value = await asRead(load());
        if (running.current !== read) return;
        setData(previous => merge(previous, value)); setError(''); setUpdatedAt(Date.now() / 1000);
      } catch (e) {
        if (running.current !== read) return;
        setError(errorMessage(e));
      }
    } while (read.again);
    running.current = undefined;
    setLoading(false);
  }, [load, merge]);
  useEffect(() => {
    if (!enabled) { running.current = undefined; return; }
    // A new revision queues one more read behind the running one, so a steady stream of them can't starve the screen.
    if (running.current?.load === load && running.current.merge === merge) running.current.again = true;
    else void refresh();
  }, [load, merge, refresh, revision, enabled]);
  useEffect(() => () => { running.current = undefined; }, []);
  return { data, setData, error, loading, refresh, updatedAt };
}
export type Resource<T> = ReturnType<typeof useResource<T>>;

// A success callback runs while its dialog still shows as busy, but may navigate away from it.
let settling = false;
/** Whether an open dialog is still working (`<DialogContent busy>`), so nothing may take the user away from it. */
export const dialogBusy = () => !settling && !!document.querySelector('[data-slot=dialog-content][data-busy]');

/** `failure` titles the toast raised when the component is gone by the time the action fails; null for one that matters no more then. */
export function useMutation(onSuccess?: () => void, failure: string | null = 'Action failed') {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const lock = useRef(false);
  const mounted = useRef(false);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const run = async <T,>(action: () => Promise<T>, done?: (value: T) => void) => {
    if (lock.current) return;
    lock.current = true;
    setPending(true); setError('');
    try {
      const value = await action();
      settling = true;
      try { done?.(value); onSuccess?.(); } finally { settling = false; }
    } catch (e) {
      if (mounted.current) setError(errorMessage(e));
      else if (failure !== null) toast({ title: failure, description: errorMessage(e), tone: 'destructive' });
    } finally { lock.current = false; setPending(false); }
  };
  const reset = useCallback(() => setError(''), []);
  return { pending, error, run, reset };
}
