// The mock Daemon's side of exporting and restoring a configuration (`mock.ts`): one file from another Machine, which
// adds a Harness, turns one off, and has a path from elsewhere.
import type * as T from '../types';

export const configText = 'kind = "sk1ll-machine-configuration"\nversion = 1\n';
const elsewhere = '/home/ada/.agents';

interface State {
  harnesses: T.HarnessChoice[]; here: T.AssignmentSnapshot; path: string;
  marks: () => T.LibraryMarks; notifications: () => boolean; setNotifications: (on: boolean) => void;
}
type Answer = { value: unknown } | { refused: { status?: number; message: string } };

export function portableMock(state: State) {
  const codexOff = () => state.harnesses.find(h => h.name === 'codex')?.enabled ?? false;
  const agents = (to: string): T.HarnessChoice => ({ name: 'agents', installed: true, enabled: true, preset: false, configured: true,
    harness: { kind: null, home: null, skills: `${to}/skills`, instructions: null, instructions_format: 'block', mode: 'copy' } });
  const preview = ({ parts, mappings }: T.RestoreConfigRequest): T.RestoreConfigPreview => {
    const to = mappings.find(m => m.from === elsewhere)?.to ?? elsewhere;
    const present = state.harnesses.find(h => h.name === 'agents') ?? null, codex = state.harnesses.find(h => h.name === 'codex')!;
    const problem = to.startsWith('/') || to.startsWith('~/') ? null : `skills directory \`${to}/skills\` for \`agents\` must be absolute or start with \`~/\``;
    const off = state.here.harnesses.claude?.skills['id-code-review'] !== false;
    const marks = state.marks(), favorites = marks.favorites.includes('id-deploy') ? [] : [{ id: 'id-deploy', item: 'skill:deploy', name: 'deploy' }];
    const pins = marks.pins.includes('id-far') ? [] : [{ id: 'id-far', item: null, name: 'team-handbook' }];
    const unchanged = present?.harness.skills === `${to}/skills`;
    return {
      fingerprint: JSON.stringify([state.harnesses, state.here, state.notifications(), state.marks(), parts, mappings]), path: state.path,
      contents: { harnesses: true, assignment: true, notifications: true, library: true },
      harnesses: parts.harnesses ? [
        { name: 'agents', effect: unchanged ? 'unchanged' : present ? 'changed' : 'added', before: present, after: problem ? null : agents(to), problem },
        { name: 'codex', effect: codexOff() ? 'disabled' : 'unchanged', before: codex, after: { ...codex, enabled: false }, problem: null },
      ] : [],
      kept: ['claude'], not_detected: ['opencode'],
      paths: parts.harnesses ? [{ from: elsewhere, to, harnesses: ['agents'], exists: to === '~/.agents', portable: false, suggested: to === '~/.agents' ? null : '~/.agents' }] : [],
      assignment: parts.assignment ? { changed: off, new_harnesses_default: null, missing: [{ kind: 'skill', id: 'id-far', name: 'team-handbook' }, { kind: 'collection', id: 'id-col-far', name: 'Team work' }],
        harnesses: off ? [{ harness: 'claude', synced: true, new_skills_default: null, new_rules_default: null, collections: [{ id: 'id-col-far', name: null, before: null, after: true }], on: [], off: ['skill:code-review'] }] : [] } : null,
      notifications: parts.notifications && state.notifications() ? { before: true, after: false } : null,
      library: parts.library ? { favorites, pins, searches: [], replaced: [] } : null,
      app: { theme: 'dark', check_updates: false, editor: 'nvim' },
      placed: parts.harnesses && codexOff() ? [{ harness: 'codex', kind: 'remove', item: 'skill', name: 'code-review', dest: '/home/dev/.codex/skills/code-review', reason: null }] : [],
      sync: !problem && parts.harnesses && !unchanged ? [{ harness: 'agents', kind: 'create', item: 'skill', name: 'code-review', dest: `${to.replace('~', '/home/dev')}/skills/code-review`, reason: null }] : [],
      problems: [], warnings: [], unfinished: false,
    };
  };
  return (cmd: string, args: Record<string, unknown>): Answer => {
    switch (cmd) {
      case 'export_config': return { value: { text: configText, warnings: [] } satisfies T.ExportedConfig };
      case 'save_config_file': return { value: '~/sk1ll-configuration.toml' };
      case 'open_config_file': return { value: { path: '~/Downloads/desktop.toml', text: configText } satisfies T.ConfigFile };
    }
    const request = args.request as T.RestoreConfigRequest, planned = preview(request);
    if (cmd === 'preview_restore_config') return { value: planned };
    if (request.fingerprint !== planned.fingerprint) return { refused: { status: 409, message: "this Machine's configuration changed since the preview; preview again" } };
    for (const row of planned.harnesses) {
      const at = state.harnesses.findIndex(h => h.name === row.name);
      if (row.after) { if (at < 0) state.harnesses.push(row.after); else state.harnesses[at] = row.after; }
    }
    if (planned.assignment?.changed) { state.here.harnesses.claude.skills['id-code-review'] = false; state.here.revision += 1; }
    if (planned.library) { state.marks().favorites.push(...planned.library.favorites.map(mark => mark.id)); state.marks().pins.push(...planned.library.pins.map(mark => mark.id)); }
    if (planned.notifications) state.setNotifications(planned.notifications.after);
    return { value: { complete: true, paused: [], previous: null, errors: [] } satisfies T.RestoredConfig };
  };
}
