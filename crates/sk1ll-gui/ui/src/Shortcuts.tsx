import { isTauri } from '@tauri-apps/api/core';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { api } from './api';
import { useMutation } from './hooks';
import { ErrorNotice } from './shared';

const groups: { title: string; keys: [keys: string[], does: string][] }[] = [
  { title: 'Anywhere', keys: [
    [['Ctrl K'], 'Jump to a screen, item or action'], [['/'], 'Search this screen'], [['Ctrl B'], 'Show or hide the sidebar'],
    [['F6'], 'Move to the messages in the corner'], [['Ctrl +', 'Ctrl -', 'Ctrl 0'], 'Make everything larger, smaller or normal size'], [['?'], 'Show this list'],
  ] },
  { title: 'Library', keys: [
    [['↑', '↓'], 'Move between items'], [['Enter'], 'Open the item'], [['x'], 'Select the item'], [['Shift ↑', 'Shift ↓'], 'Extend the selection'],
    [['Ctrl A'], 'Select all items shown'], [['Alt ↑', 'Alt ↓'], 'Move a pinned item'], [['Ctrl S'], 'Save the file you are editing'],
  ] },
  { title: 'Assignment', keys: [[['↑', '↓', '←', '→'], 'Move between the toggles'], [['Space'], 'Turn on or off']] },
  { title: 'Commit dialog', keys: [[['Ctrl Enter'], 'Commit']] },
];
const docs = 'https://github.com/0xV1p3r/0xSk1ll/blob/main/docs/gui.md';

export function Shortcuts({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const opening = useMutation();
  return <Dialog open={open} onOpenChange={onOpenChange}><DialogContent className="sm:max-w-lg">
    <DialogHeader><DialogTitle>Keyboard shortcuts</DialogTitle><DialogDescription>
      More about each screen is in the <a className="underline underline-offset-4" href={docs} target="_blank" rel="noreferrer"
        onClick={event => { if (isTauri()) { event.preventDefault(); void opening.run(() => api.openUrl(docs)); } }}>app guide</a>.</DialogDescription></DialogHeader>
    <ErrorNotice title="Could not open the guide" error={opening.error} />
    <div className="flex flex-col gap-4">{groups.map(group => <section key={group.title} aria-label={group.title}><h3 className="text-sm font-medium">{group.title}</h3>
      <dl className="mt-1 grid grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 text-sm">{group.keys.map(([keys, does]) => <div key={does} className="contents">
        <dt className="text-muted-foreground">{does}</dt><dd className="flex justify-end gap-1">{keys.map(key => <kbd key={key} className="h-fit rounded border px-1.5 py-0.5 font-mono text-xs">{key}</kbd>)}</dd></div>)}</dl></section>)}</div>
  </DialogContent></Dialog>;
}
