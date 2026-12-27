import { headline } from './model';
import type { AssignmentSnapshot, MachineReport, MachineStatus, PeersView, PeerView, Source, StatusView } from './types';

// This Machine's key wherever Machines are told apart; a linked one's is its identity.
export const here = 'here';
// This Machine or a linked one, as the Assignment and usage screens show them.
export interface Member {
  key: string; name: string; local: boolean; connected: boolean;
  // When a linked Machine was last heard of. Unless it is connected, everything about it is as of then.
  lastContact: number | null;
  report: MachineReport | null; assignment?: AssignmentSnapshot;
  // Why its Assignment can't be changed from here.
  readOnly?: string;
}
/** A linked Machine's name, with the start of its identity where another Machine has the same one. */
export function peerName(peer: Pick<PeerView, 'id' | 'name'>, view: PeersView): string {
  const taken = [view.machine, ...view.peers].some(other => other.id !== peer.id && other.name === peer.name);
  return taken ? `${peer.name} (${peer.id.slice(0, 8)})` : peer.name;
}
function readOnly(peer: PeerView, name: string): string | undefined {
  if (peer.link !== 'connected') return `${name} isn't connected. Its Assignment can be changed once it is.`;
  if (!peer.manageable) return `${name} doesn't let this Machine change its Assignment. Allow it on ${name}, under Machines.`;
}
/** Whether the other user ever agreed, or still does. */
export const agreed = (peer: PeerView) => peer.link !== 'waiting' && peer.link !== 'declined';
/** This Machine first, then the linked ones by name. One that has yet to agree says nothing about itself. */
export function membersOf(status: Pick<StatusView, 'machine_id' | 'report'>, view: PeersView | undefined): Member[] {
  const linked = (view?.peers ?? []).filter(peer => agreed(peer) || peer.report).map((peer): Member => {
    const name = peerName(peer, view!);
    return { key: peer.id, name, local: false, connected: peer.link === 'connected', lastContact: peer.last_contact ?? null,
      report: peer.report ?? null, assignment: peer.assignment, readOnly: readOnly(peer, name) };
  });
  return [{ key: here, name: status.machine_id, local: true, connected: true, lastContact: null, report: status.report },
    ...linked.sort((a, b) => a.name.localeCompare(b.name))];
}
const attention: MachineStatus[] = ['blocked', 'diverged', 'conflict'];
/** Whether a linked Machine reports something its user has to settle. */
export const peerNeedsAttention = (peer: PeerView) => !!peer.report && attention.includes(headline(peer.report));
/** Where commits came from, for a sentence. */
export function sourceName(source: Source | null | undefined, view: PeersView | undefined): string {
  if (source === 'backup') return 'the backup';
  const peer = view?.peers.find(peer => peer.id === source);
  return view && peer ? peerName(peer, view) : source === null ? 'the merge made here' : 'a linked Machine';
}
