import { useLayoutEffect, useRef, useState } from 'react';
import { Plus, X } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { api } from './api';
import { useMutation } from './hooks';
import { ErrorNotice, Pending } from './shared';
import type { ContentEntry } from './types';

export const maxTags = 20, maxTagLength = 40, suggestedTags = 8;
export const normalized = (text: string) => text.trim().toLowerCase();
// The Daemon's rules (sk1ll-core's tags); it lowercases and trims as well.
export function tagProblem(text: string, tags: string[]): string {
  const tag = normalized(text);
  if (tags.length >= maxTags) return `An item can have at most ${maxTags} tags. Remove one to add another.`;
  if (tag.includes(',')) return "A tag can't contain a comma. Add tags one at a time.";
  if (/\p{Cc}/u.test(tag)) return "A tag can't contain control characters.";
  if ([...tag].length > maxTagLength) return `Use at most ${maxTagLength} characters.`;
  return tags.includes(tag) ? 'This item already has this tag.' : '';
}

// Its `after` covers the whole pill, which is `relative`: a near miss must not open the row's item.
function FilterTag({ tag, filter }: { tag: string; filter: (tag: string) => void }) {
  return <button type="button" className="min-w-0 cursor-pointer truncate rounded-sm outline-none after:absolute after:inset-0 hover:underline focus-visible:ring-2 focus-visible:ring-ring" title={`Show items tagged ${tag}`}
    aria-label={`Filter by tag ${tag}`} onClick={event => { event.stopPropagation(); filter(tag); }}>{tag}</button>;
}

const shownTags = 3;
export function RowTags({ tags, filter }: { tags: string[]; filter: (tag: string) => void }) {
  const hidden = tags.slice(shownTags);
  return <>{tags.slice(0, shownTags).map(tag => <Badge key={tag} variant="secondary" className="relative max-w-32"><FilterTag tag={tag} filter={filter} /></Badge>)}
    {hidden.length > 0 && <span className="text-xs text-muted-foreground" title={hidden.join(', ')}>+{hidden.length}<span className="sr-only"> more tags: {hidden.join(', ')}</span></span>}</>;
}

/** An item's tags in its dialog. `editable`: it is still there to edit. */
export function TagEditor({ entry, item, known, editable, linked, disconnected, changed, filter }: {
  entry: ContentEntry; item: string; known: string[]; editable: boolean; linked: boolean; disconnected?: string; changed: () => void; filter: (tag: string) => void;
}) {
  // The Daemon's answer to an edit counts until the list is read again.
  const [edited, setEdited] = useState<{ from: string[]; tags: string[] }>();
  const tags = edited?.from === entry.tags ? edited.tags : entry.tags;
  const [adding, setAdding] = useState(false);
  const [text, setText] = useState('');
  const [done, setDone] = useState('');
  const input = useRef<HTMLInputElement>(null), trigger = useRef<HTMLButtonElement>(null), returning = useRef(false);
  const mutation = useMutation(changed, `Could not change the tags of ${entry.name}`);
  const blocked = !!disconnected || mutation.pending;
  const problem = tagProblem(text, tags);
  const edit = (add: string[], remove: string[]) => {
    if (!blocked) void mutation.run(() => api.editTags({ item, add, remove }), result => {
      setEdited({ from: entry.tags, tags: result.tags });
      setDone(add.length ? `Tag ${add[0]} added` : `Tag ${remove[0]} removed`);
      if (add.length) setText('');
      // The button that was pressed is gone.
      (input.current ?? trigger.current)?.focus();
    });
  };
  const close = () => { setAdding(false); setText(''); mutation.reset(); returning.current = true; };
  useLayoutEffect(() => { if (!adding && returning.current) { returning.current = false; trigger.current?.focus(); } }, [adding]);
  const suggestions = tags.length >= maxTags ? [] : known.filter(tag => !tags.includes(tag) && tag.includes(normalized(text))).slice(0, suggestedTags);
  if (!editable && !tags.length) return null;
  return <div role="group" aria-label="Tags" className="flex min-w-0 flex-col gap-2 text-xs">
    <div className="flex flex-wrap items-center gap-1.5">
      {tags.map(tag => <Badge key={tag} variant="secondary" className="relative max-w-64"><FilterTag tag={tag} filter={filter} />
        {editable && <button type="button" aria-label={`Remove tag ${tag}`} title={disconnected ?? `Remove tag ${tag}`} disabled={!!disconnected} aria-disabled={blocked} onClick={() => edit([], [tag])}
          className="relative z-10 -mr-1 grid size-4 shrink-0 after:absolute after:-inset-1 cursor-pointer place-items-center rounded-full outline-none hover:bg-foreground/10 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:opacity-50"><X aria-hidden className="size-3" /></button>}</Badge>)}
      {editable && !adding && <Button ref={trigger} variant="ghost" size="xs" disabled={!!disconnected} title={disconnected} onClick={() => { setDone(''); setAdding(true); }}><Plus data-icon="inline-start" />Add tag</Button>}
    </div>
    {editable && adding && <form className="flex max-w-lg flex-col gap-2" onSubmit={event => { event.preventDefault(); if (normalized(text) && !problem) edit([normalized(text)], []); }}
      onKeyDown={event => { if (event.key === 'Escape') { event.stopPropagation(); close(); } }}>
      <Field data-invalid={!!problem}><FieldLabel className="sr-only" htmlFor="new-tag">New tag</FieldLabel>
        <div className="flex gap-2"><Input id="new-tag" ref={input} autoFocus autoComplete="off" className="min-w-0 flex-1" placeholder="New tag" value={text} readOnly={mutation.pending}
          aria-invalid={!!problem} aria-describedby="new-tag-help" onChange={event => setText(event.target.value)} />
          <Button type="submit" disabled={!!disconnected || !normalized(text) || !!problem} aria-disabled={blocked}><Pending pending={mutation.pending}>Add</Pending></Button>
          <Button type="button" variant="outline" onClick={close}>Done</Button></div>
        {problem && <FieldError className="text-xs">{problem}</FieldError>}</Field>
      {suggestions.length > 0 && <div role="group" aria-label="Suggested tags" className="flex flex-wrap items-center gap-1.5">
        {suggestions.map(tag => <Button key={tag} type="button" variant="outline" size="xs" className="max-w-48" aria-label={`Add tag ${tag}`} disabled={!!disconnected} aria-disabled={blocked} onClick={() => edit([tag], [])}><span className="truncate">{tag}</span></Button>)}</div>}
      {disconnected && <p className="text-warning-foreground">{disconnected}</p>}
      <p id="new-tag-help" className="text-muted-foreground">Tags are saved to <code className="font-mono">tags.toml</code> in this Machine's Draft.{linked ? ' Linked Machines get them after you commit.' : ' Commit to save them to history.'}</p>
    </form>}
    <span role="status" className="sr-only">{done}</span>
    <ErrorNotice error={mutation.error} title="Could not change the tags" />
  </div>;
}
