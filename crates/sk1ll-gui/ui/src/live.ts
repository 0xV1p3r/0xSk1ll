import { api } from './api';
import { keyOf } from './library';
import type { ToastOptions } from './toast';
import { forApp } from './wording';

const listed = (names: string[]) => names.length > 3 ? `${names.length} Harnesses` : names.join(names.length > 2 ? ', ' : ' and ');
/** Where a change just made to `item` has reached on this Machine, read after the change. `next` is what to do with it. */
export async function reached(item: string, next: string): Promise<Pick<ToastOptions, 'description' | 'tone'>> {
  const [status, entries] = await Promise.all([api.status(), api.skills()]).catch(() => []);
  const entry = entries?.find(value => keyOf(value) === item);
  // Without an answer there is nothing to claim.
  if (!status || !entry) return { description: next };
  if (status.last_error) return { description: `Your Harnesses may not have it yet: ${forApp(status.last_error)}\n${next}`, tone: 'warning' };
  const held = status.report.conflicts.filter(conflict => conflict.item === item).map(conflict => conflict.harness);
  const live = entry.enabled_harnesses.filter(name => !held.includes(name));
  const where = [live.length && `It is live in ${listed(live)}.`, held.length && `${listed(held)} ${held.length === 1 ? 'keeps its' : 'keep their'} own version until you resolve the Conflict.`].filter(Boolean).join(' ');
  return { description: `${where || 'It is off in every Harness on this Machine.'} ${next}`, tone: held.length ? 'warning' : undefined };
}
