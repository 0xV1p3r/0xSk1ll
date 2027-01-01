// The mock Daemon's side of this Machine's favorites, pins and saved searches, and of when items last changed (`mock.ts`).
import type * as T from '../types';

export interface LibraryMock { marks: T.LibraryMarks; /** By item; one without an entry is unknown. */ changed: Record<string, Pick<T.ItemChanged, 'source' | 'at'>>; syncError: string | null }

/** `marked`: the user has made some already. */
export function newLibraryMock(now: number, marked: boolean): LibraryMock {
  const ago = (days: number) => now - days * 86400;
  return { syncError: null,
    changed: { 'skill:code-review': { source: 'commit', at: ago(12) }, 'skill:deploy': { source: 'commit', at: ago(3) }, 'skill:release-notes': { source: 'draft', at: now - 1500 },
      'rule:style': { source: 'draft', at: now - 7200 }, 'skill:pdf': { source: 'commit', at: ago(70) } },
    marks: marked ? { favorites: ['id-deploy', 'id-pdf'], pins: ['id-style', 'id-deploy', 'id-gone'], problem: null, searches: [
      { name: 'Broken Skills', search: '', filters: { type: 'personal', broken: true } },
      { name: 'Recent reviews', search: 'review', filters: { tag: 'quality', changed_days: 30 } }] }
      : { favorites: [], pins: [], searches: [], problem: null } };
}

type Answer = { value: unknown } | { refused: { status: number; message: string } };
export function libraryAnswer(cmd: string, args: Record<string, unknown>, { marks, changed, syncError }: LibraryMock, content: T.ContentEntry[]): Answer {
  const taken = (name: string) => marks.searches.findIndex(saved => saved.name.toLowerCase() === name.trim().toLowerCase());
  switch (cmd) {
    case 'library': return { value: { ...marks, changed_problem: null, sync_error: syncError, changed: content.flatMap(({ item, id, draft }) =>
      !item ? [] : [{ item, id, ...changed[item] ?? { source: draft ? 'draft' as const : 'unknown' as const, at: null } }]) } satisfies T.LibraryView };
    case 'edit_library': {
      const { favorite = [], unfavorite = [], pin = [], unpin = [], move_pin } = args.request as T.EditLibrary;
      marks.favorites = [...new Set([...marks.favorites.filter(id => !unfavorite.includes(id)), ...favorite])];
      marks.pins = [...new Set([...marks.pins.filter(id => !unpin.includes(id) || pin.includes(id)), ...pin])];
      if (move_pin) {
        if (!marks.pins.includes(move_pin.id)) return { refused: { status: 400, message: "that item isn't pinned any more" } };
        const rest = marks.pins.filter(id => id !== move_pin.id);
        rest.splice(move_pin.before === null ? rest.length : rest.indexOf(move_pin.before), 0, move_pin.id);
        marks.pins = rest;
      }
      break;
    }
    case 'save_search': {
      const { search, replace } = args.request as T.SaveSearch, at = taken(search.name);
      if (at >= 0 && !replace) return { refused: { status: 409, message: `there is a saved search \`${marks.searches[at].name}\` already` } };
      marks.searches = [...marks.searches.filter((_, i) => i !== at), { ...search, name: search.name.trim() }].sort((a, b) => a.name.localeCompare(b.name));
      break;
    }
    case 'delete_search': marks.searches = marks.searches.filter(saved => saved.name !== args.name);
  }
  return { value: marks };
}
