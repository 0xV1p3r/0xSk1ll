import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { parseDocument } from 'yaml';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { Field, FieldLabel } from '@/components/ui/field';
import { cn } from '@/lib/utils';
import { api, errorMessage, errorStatus } from './api';
import { useMutation } from './hooks';
import { reached } from './live';
import { openDialogs } from './typed';
import { toast } from './toast';
import { Details, DiffView, ErrorNotice, HiddenCharacters, Notice, Pending, Segmented, visible } from './shared';
import { unifiedDiff } from './textDiff';
import type { ContentQuery, FileContent } from './types';

function frontmatter(text: string) {
  const match = /^(?:\uFEFF)?---\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)(?:\r?\n|$)/.exec(text);
  if (!match) return { body: text, rows: [] as [string, string][] };
  try {
    const doc = parseDocument(match[1], { uniqueKeys: true });
    const data: unknown = doc.toJS({ maxAliasCount: 50 });
    if (doc.errors.length || !data || typeof data !== 'object' || Array.isArray(data)) return { body: text, rows: [] as [string, string][] };
    return { body: text.slice(match[0].length), rows: Object.entries(data).map(([key, value]): [string, string] =>
      [key, typeof value === 'string' ? value : JSON.stringify(value)]) };
  } catch { return { body: text, rows: [] as [string, string][] }; }
}

/** A line of the file (1-based) to show. Each new object scrolls to it again. */
export type FileTarget = { line: number };
const linesIn = (text: string) => text.split('\n').length - 1;

type HastNode = { type: string; tagName?: string; value?: string; properties?: Record<string, unknown>; children?: HastNode[]; position?: { start: { line: number }; end: { line: number } } };
const lineBlocks = new Set(['p', 'li', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'pre', 'tr', 'blockquote', 'hr']);
/** Marks what `line` of the Markdown was rendered to: its line of a code block, else the innermost block it is in. A
 * blank line marks the block above. Marks nothing for a line that isn't shown, such as an HTML comment. */
function markLine(line: number, blank: boolean) {
  return (tree: HastNode) => {
    let block: HastNode | undefined;
    const visit = (node: HastNode) => {
      // In document order, so the last one is the innermost.
      if (node.position && lineBlocks.has(node.tagName ?? '') && node.position.start.line <= line && (blank || node.position.end.line >= line)) block = node;
      node.children?.forEach(visit);
    };
    visit(tree);
    if (!block) return;
    const code = block.tagName === 'pre' ? block.children?.[0] : undefined, text = code?.children?.[0]?.value;
    if (code && text !== undefined) {
      const { start, end } = block.position!, lines = text.replace(/\n$/, '').split('\n');
      // An indented code block has no fence above its first line.
      const at = line - start.line - (end.line - start.line + 1 > lines.length ? 1 : 0);
      if (at >= 0 && at < lines.length) {
        const mark: HastNode = { type: 'element', tagName: 'span', properties: { dataTargetLine: '' }, children: [{ type: 'text', value: lines[at] }] };
        code.children = [{ type: 'text', value: lines.slice(0, at).map(value => `${value}\n`).join('') }, mark, { type: 'text', value: lines.slice(at + 1).map(value => `\n${value}`).join('') }];
        return;
      }
    }
    block.properties = { ...block.properties, dataTargetLine: '' };
  };
}
function RawText({ text, line }: { text: string; line?: number }) {
  const lines = text.split('\n');
  if (!line || line > lines.length) return visible(text);
  return <>{visible(lines.slice(0, line - 1).map(value => `${value}\n`).join(''))}<span data-target-line="">{visible(lines[line - 1])}</span>{visible(lines.slice(line).map(value => `\n${value}`).join(''))}</>;
}

export type FileEditState = 'clean' | 'dirty' | 'saving';

export function canLeaveFile(state: FileEditState) {
  if (state === 'clean' || (state === 'dirty' && window.confirm('Discard unsaved changes?'))) return true;
  // What was clicked or closed to leave has taken the focus.
  requestAnimationFrame(() => { if (!document.activeElement?.closest('#skill-file-form')) document.getElementById('skill-file-content')?.focus({ preventScroll: true }); });
  return false;
}

// The other files of the item a file belongs to, for the links between them.
export type FileLinks = { has: (path: string) => boolean; open: (path: string) => void };

type FileEditorProps = {
  query: ContentQuery;
  writable: boolean;
  /** The item was renamed or deleted, so there is nowhere to save to. */
  missing: boolean;
  /** Why nothing can be saved right now. */
  disconnected?: string;
  setEditing: (editing: boolean) => void;
  /** Where the Save bar goes: below what scrolls. */
  footer?: HTMLElement | null;
  changed: () => void;
  guard: (state: FileEditState) => void;
  reload: (file: FileContent) => void;
};

function FileEditor({ file, target, query, missing, disconnected, changed, guard, reload, footer, exit, setEditing: setBrowserEditing }: FileEditorProps & { file: FileContent; target?: FileTarget; exit: () => void }) {
  const input = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const element = input.current;
    if (!target || !element) return;
    const at = element.value.split('\n').slice(0, target.line - 1).reduce((sum, line) => sum + line.length + 1, 0);
    // Taking the focus is what scrolls to the cursor.
    element.blur();
    element.setSelectionRange(at, at);
    element.focus();
  }, [target]);
  const [base, setBase] = useState(file);
  const [text, setText] = useState(file.text ?? '');
  const [disk, setDisk] = useState<FileContent>();
  const [conflict, setConflict] = useState(false);
  const [note, setNote] = useState<Awaited<ReturnType<typeof reached>>>();
  const mutation = useMutation(undefined, `Could not save ${file.path}`);
  const dirty = text !== base.text;
  const blocked = missing || !!disconnected || mutation.pending;
  const request = { ...query, path: file.path };

  useEffect(() => {
    setBrowserEditing(true);
    return () => setBrowserEditing(false);
  }, [setBrowserEditing]);

  useEffect(() => {
    guard(mutation.pending ? 'saving' : dirty ? 'dirty' : 'clean');
    return () => guard('clean');
  }, [dirty, guard, mutation.pending]);

  useEffect(() => {
    if (!dirty && !mutation.pending) return;
    const warn = (event: BeforeUnloadEvent) => { event.preventDefault(); event.returnValue = ''; };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [dirty, mutation.pending]);

  // A lost connection explains itself; a failure from before it says nothing any more.
  const resetFailure = mutation.reset;
  useEffect(() => { if (!disconnected) return resetFailure; }, [disconnected, resetFailure]);

  const readDisk = async () => {
    setDisk(undefined);
    setDisk(await api.skillFile(request));
  };
  // `stay` keeps the editor open. What is typed while a save runs stays unsaved, and keeps it open too.
  const save = (expected: string, stay: boolean) => void mutation.run(async () => {
    try {
      await api.writeSkillFile({ ...request, expected, content: text });
    } catch (error) {
      if (errorStatus(error) !== 409) throw error;
      setConflict(true);
      await readDisk();
      return;
    }
    const written: FileContent = { ...base, text, fingerprint: null, size: new TextEncoder().encode(text).length };
    // The next save is checked against what this one wrote.
    const latest = await api.skillFile(request).catch(() => undefined);
    return latest?.text === text ? latest : written;
  }, saved => {
    if (!saved) return;
    setConflict(false); setDisk(undefined); setBase(saved);
    reload(saved);
    const leaves = !stay && input.current?.value === text;
    if (leaves) { guard('clean'); exit(); }
    setNote({ description: 'Commit it in Draft.' });
    // A toast would cover the text that is still being edited.
    void reached(query.item, 'Commit it in Draft.').then(note => leaves ? toast({ title: `${file.path} saved`, ...note }) : setNote(note));
    changed();
  });
  const discard = () => !dirty || window.confirm('Discard unsaved changes?');
  const reset = () => {
    if (!discard()) return;
    if (disk) reload(disk);
    guard('clean');
    exit();
  };
  const applyDisk = (latest: FileContent) => {
    reload(latest);
    if (latest.text === null || !latest.fingerprint) { guard('clean'); exit(); return; }
    setBase(latest);
    setText(latest.text);
    setDisk(undefined);
    setConflict(false);
  };
  const saveCurrent = (stay: boolean) => {
    if (!dirty || conflict || blocked) return;
    if (base.fingerprint) save(base.fingerprint, stay);
    // The last save went through, but reading the file again failed.
    else void mutation.run(() => api.skillFile(request), latest => {
      setBase(previous => ({ ...previous, fingerprint: latest.fingerprint }));
      if (latest.text !== base.text || !latest.fingerprint) { setDisk(latest); setConflict(true); } else setResume({ expected: latest.fingerprint, stay });
    });
  };
  const [resume, setResume] = useState<{ expected: string; stay: boolean }>();
  const saveLatest = useRef({ save, saveCurrent });
  useEffect(() => { saveLatest.current = { save, saveCurrent }; });
  useEffect(() => { if (resume && !mutation.pending) { setResume(undefined); saveLatest.current.save(resume.expected, resume.stay); } }, [resume, mutation.pending]);
  // Wherever the focus is in the item's dialog, unless another one is open over it.
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 's') return;
      event.preventDefault();
      const top = openDialogs().at(-1);
      if (!event.repeat && (!top || top.contains(form.current))) saveLatest.current.saveCurrent(true);
    };
    window.addEventListener('keydown', keydown);
    return () => window.removeEventListener('keydown', keydown);
  }, []);
  const bar = <div className="flex flex-col gap-3">
    {missing ? <Notice tone="warning" title="This item was renamed or deleted">Your text can't be saved here. Copy it before you close.</Notice>
      : disconnected && <Notice tone="warning" title="Save is unavailable">{disconnected}</Notice>}
    <ErrorNotice error={mutation.error} title={conflict ? 'Could not read the file again' : 'Not saved'} />
    <div className="flex items-center gap-2">
      <Button type="submit" form="skill-file-form" disabled={!dirty || conflict || blocked}><Pending pending={mutation.pending}>Save</Pending></Button>
      <Button type="button" variant="outline" disabled={mutation.pending} onClick={reset}>{dirty ? 'Cancel' : 'Close editor'}</Button>
      <span role="status" className={cn('ml-auto min-w-0 text-xs', note?.tone === 'warning' && !dirty ? 'text-warning-foreground' : 'text-muted-foreground')}>{note && !dirty ? `Saved. ${note.description}`
        : <><kbd className="rounded border px-1 font-mono text-[10px]">Ctrl S</kbd> saves and keeps editing</>}</span>
    </div>
  </div>;
  return <form ref={form} id="skill-file-form" className="flex min-w-0 flex-1 flex-col gap-3" onSubmit={event => { event.preventDefault(); saveCurrent(false); }}>
    <Field className="flex-1"><FieldLabel htmlFor="skill-file-content">{file.path}</FieldLabel>
      <Textarea ref={input} id="skill-file-content" autoFocus aria-keyshortcuts="Control+S" className="field-sizing-fixed min-h-32 flex-1 resize-none font-mono [unicode-bidi:plaintext]" value={text}
        onChange={event => setText(event.target.value)} />
      <HiddenCharacters text={text} />
    </Field>
    {conflict && !missing && <Notice tone="warning" title="File changed on disk">
      {disk ? disk.text != null && <><p>What saving your version would change in the file on disk</p>
        <DiffView diff={unifiedDiff(file.path, disk.text, text)} label="Changes on disk" empty={disk.text === text ? 'No differences.' : 'The final newline differs.'} className="max-h-64" /></>
        : !mutation.pending && <p>Your text is still here, and nothing was saved. Read the file again to compare the two.</p>}
      <div className="flex flex-wrap gap-2">
        {!disk && <Button type="button" variant="outline" disabled={blocked} onClick={() => void mutation.run(readDisk)}><Pending pending={mutation.pending}>Read the file again</Pending></Button>}
        {disk && <Button type="button" variant="outline" disabled={blocked} onClick={() => { if (discard()) applyDisk(disk); }}>Discard my edits and reload</Button>}
        {disk?.fingerprint && <Button type="button" variant="destructive" disabled={blocked}
          onClick={() => { if (disk.fingerprint) save(disk.fingerprint, false); }}>Save my version anyway</Button>}
      </div>
    </Notice>}
    {footer ? createPortal(bar, footer) : bar}
  </form>;
}

// The file a relative link in `from` names, or undefined when it leaves the item.
function linkedPath(from: string, href: string) {
  let path = href.split(/[?#]/)[0];
  try { path = decodeURIComponent(path); } catch { return undefined; }
  if (!path || path.startsWith('/')) return undefined;
  const parts = from.split('/').slice(0, -1);
  for (const part of path.split('/')) {
    if (part === '..') { if (!parts.pop()) return undefined; } else if (part && part !== '.') parts.push(part);
  }
  return parts.join('/');
}
// Web links open in the system browser and links to the item's own files here. The window itself never follows a link.
function MarkdownLink({ href = '', title, from, links, children }: { href?: string; title?: string; from: string; links?: FileLinks; children?: ReactNode }) {
  const web = /^https?:\/\//i.test(href);
  const path = web ? undefined : linkedPath(from, href);
  if (!web && !(path && links?.has(path))) return <>{children}</>;
  return <a href={href} title={title} onAuxClick={event => event.preventDefault()} onClick={event => {
    event.preventDefault();
    if (!web) links?.open(path!);
    else void api.openUrl(href).catch((error: unknown) => toast({ title: 'Could not open the link', description: errorMessage(error), tone: 'destructive' }));
  }}>{children}</a>;
}

export function SkillFile({ file, target, editor, links }: { file: FileContent; target?: FileTarget; editor?: FileEditorProps; links?: FileLinks }) {
  const [editing, setEditing] = useState(false);
  const [saved, setSaved] = useState(false);
  const [raw, setRaw] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const restoreFocus = useRef(false);
  useEffect(() => {
    if (!editing && restoreFocus.current) {
      restoreFocus.current = false;
      (heading.current ?? document.getElementById('main'))?.focus();
    }
  }, [editing]);
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!target || !content.current) return;
    const marked = content.current.querySelector('[data-target-line]');
    if (marked) marked.scrollIntoView?.({ block: 'center' });
    // Only the raw text has the line.
    else setRaw(true);
  }, [target, raw]);
  if (editing && editor) return <FileEditor file={file} target={target} {...editor} exit={() => { restoreFocus.current = true; setSaved(true); setEditing(false); }} />;
  if (file.too_large) return <Notice title="File too large">This file exceeds the 1 MiB preview limit.</Notice>;
  if (file.binary || file.text === null) return <Notice title="Binary file">This file has no text preview.</Notice>;
  const markdown = /\.md$/i.test(file.path);
  const { body, rows } = markdown ? frontmatter(file.text) : { body: file.text, rows: [] };
  // The frontmatter is shown apart, so the body's lines are counted from its own start.
  const above = linesIn(file.text.slice(0, file.text.length - body.length));
  const line = target && target.line > above ? target.line - above : undefined;
  return <div ref={content} className="flex min-w-0 flex-col gap-4 rounded-xl border border-border bg-card p-4">
    <div className="-mx-4 -mt-4 flex flex-wrap items-center justify-between gap-2 border-b border-border bg-muted/40 px-4 py-3"><h3 ref={heading} tabIndex={-1} className="break-all font-mono text-xs">{file.path}</h3>
      <div className="flex flex-wrap items-center gap-4">
        {markdown && <Segmented label="Markdown view" value={raw ? 'raw' : 'rendered'} onChange={value => setRaw(value === 'raw')} options={[{ value: 'rendered', label: 'Rendered' }, { value: 'raw', label: 'Raw' }]} />}
        {/* Right after a save the file is read once more before it can be edited again. */}{editor?.writable && (file.fingerprint || saved) && <Button variant="outline" disabled={!file.fingerprint} onClick={() => setEditing(true)}>Edit</Button>}
      </div>
    </div>
    <HiddenCharacters text={file.text} />
    {!!rows.length && <section aria-label="Frontmatter" data-target-line={target && !line ? '' : undefined} className="rounded-md border bg-muted/30 p-3"><Details rows={rows} /></section>}
    {markdown && !raw ? <article className="skill-markdown"><Markdown remarkPlugins={[remarkGfm]} rehypePlugins={line ? [[() => markLine(line, !body.split('\n')[line - 1]?.trim())]] : []} skipHtml
      components={{ a: ({ children, href, title }) => <MarkdownLink href={href} title={title} from={file.path} links={links}>{children}</MarkdownLink>,
        img: ({ alt }) => <span>[Image: {alt || 'No description'}]</span> }}>{body}</Markdown></article>
      : <pre className="overflow-x-auto rounded-md border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap break-words [unicode-bidi:plaintext]"><RawText text={body} line={line} /></pre>}
  </div>;
}
