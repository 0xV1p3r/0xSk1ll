import { Children, isValidElement, useEffect, useState, type CSSProperties, type ReactNode } from 'react';
import { Check, CircleAlert, CircleCheck, Info, Inbox, LoaderCircle, TriangleAlert, type LucideIcon } from 'lucide-react';
import { Toggle } from '@base-ui/react/toggle';
import { ToggleGroup } from '@base-ui/react/toggle-group';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle, EmptyDescription } from '@/components/ui/empty';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter, DialogTrigger } from '@/components/ui/dialog';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Skeleton } from '@/components/ui/skeleton';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { toast } from './toast';
import { errorMessage } from './api';
import { useMutation } from './hooks';
import { matrixCheckbox } from './assignments';
import { ago, statusHints, statusLabels, statusTone, time, type DecidedBy } from './model';
import { scanDiff } from './textDiff';
import type { MachineStatus } from './types';
import { forApp } from './wording';

const changeTone = { added: 'success', modified: 'info', deleted: 'destructive' } as const;
const changeLabels = { added: 'Added', modified: 'Modified', deleted: 'Deleted' };
export function ChangeBadge({ change }: { change: keyof typeof changeTone }) {
  return <Badge variant={changeTone[change]}>{changeLabels[change]}</Badge>;
}
const kindLabels: Record<string, string> = { rule: 'Rule', collection: 'Collection', manifest: 'sk1ll.toml', other: 'File' };
// Plain text: a grey pill is a tag the user gave.
export function KindBadge({ kind }: { kind: string }) {
  return <span className="shrink-0 font-sans text-xs font-normal text-muted-foreground">{kindLabels[kind] ?? 'Skill'}</span>;
}
// Inert copy of an Assignment checkbox, for legends.
export function CheckboxSwatch({ by, enabled }: { by: DecidedBy; enabled: boolean }) {
  return <span inert aria-hidden className="inline-flex"><Checkbox tabIndex={-1} className={matrixCheckbox(by, enabled)} checked={enabled} /></span>;
}
type DiffRow = { kind: 'file' | 'hunk' | 'add' | 'delete' | 'context' | 'note'; text: string; old?: number; new?: number };
type DiffFile = { name: string; git: boolean; from?: string; mode?: string; state?: 'new' | 'deleted'; binary?: boolean; rows: DiffRow[] };
// A path as git prints it: maybe quoted with octal escapes, and with a tab after a name that has spaces.
function diffPath(text: string, prefix: RegExp) {
  const quoted = /^"(.*)"\t?$/.exec(text);
  if (!quoted) return text.replace(/\t$/, '').replace(prefix, '');
  const bytes = quoted[1].replaceAll('%', '%25').replace(/\\([0-7]{3})/g, (_, octal: string) => `%${parseInt(octal, 8).toString(16).padStart(2, '0')}`).replace(/\\(["\\])/g, '$1');
  try { return decodeURIComponent(bytes).replace(prefix, ''); } catch { return quoted[1].replace(prefix, ''); }
}
// Parses a unified diff into rows with line numbers, each file under one row that names it.
function diffRows(diff: string): DiffRow[] {
  const files: DiffFile[] = [];
  const start = (name: string, git: boolean) => { const file: DiffFile = { name, git, rows: [] }; files.push(file); return file; };
  const current = () => files.at(-1) ?? start('', false);
  const note = (text: string) => { current().rows.push({ kind: 'note', text }); };
  const lines = scanDiff(diff);
  for (let i = 0; i < lines.length; i++) {
    const { kind, text, ...numbers } = lines[i];
    if (kind !== 'head') { current().rows.push({ kind: kind === 'marker' ? 'note' : kind, text, ...numbers }); continue; }
    const file = files.at(-1);
    if (text.startsWith('diff --git ')) {
      // Both halves are the same path, unless a rename below names them.
      const paths = text.slice(11);
      start(diffPath(paths.slice(0, (paths.length - 1) / 2), /^a\//), true);
    } else if (text.startsWith('--- ') && lines[i + 1]?.text.startsWith('+++ ')) {
      const from = diffPath(text.slice(4), /^a\//), to = diffPath(lines[++i].text.slice(4), /^b\//);
      // `git diff` already started this file.
      const target = file?.git && !file.rows.some(row => row.kind !== 'note') ? file : start('', false);
      target.name = from === to || from === '/dev/null' ? to : to === '/dev/null' ? from : `${from} → ${to}`;
    } else if (!text || /^(index|similarity index|dissimilarity index) /.test(text) || file?.binary) continue;
    else {
      const [, field, value] = /^(old mode|new mode|new file mode|deleted file mode|rename from|rename to|copy from|copy to) (.*)$/.exec(text) ?? [];
      if (!field) {
        if (/^(Binary files .* differ|GIT binary patch)$/.test(text)) { current().binary = true; note('Binary files differ'); } else note(text);
      } else if (field === 'old mode') current().mode = value;
      else if (field === 'new mode') note(`File mode changed: ${current().mode ?? 'unknown'} → ${value}`);
      else if (field.endsWith('file mode')) current().state = field === 'new file mode' ? 'new' : 'deleted';
      else if (field.endsWith(' from')) current().from = diffPath(value, /^$/);
      else {
        const target = current();
        target.name = `${target.from ?? 'unknown'} → ${diffPath(value, /^$/)}`;
        note(`${field === 'rename to' ? 'Renamed' : 'Copied'}: ${target.name}`);
      }
    }
  }
  for (const file of files) if (file.state && !file.rows.length) file.rows.push({ kind: 'note', text: file.state === 'new' ? 'New empty file' : 'Deleted empty file' });
  // One file needs no label: its path is already shown beside the diff.
  return files.flatMap(file => files.length > 1 && file.name ? [{ kind: 'file' as const, text: file.name }, ...file.rows] : file.rows);
}
/** The changed lines of a unified diff; file headers don't count. */
export function diffCounts(diff: string): { additions: number; deletions: number } {
  const changed = scanDiff(diff);
  return { additions: changed.filter(line => line.kind === 'add').length, deletions: changed.filter(line => line.kind === 'delete').length };
}
// Bidi controls, zero-width characters and invisible tags can make text read differently from what a file holds.
const hiddenCharacter = /[\u{ad}\u{61c}\u{180e}\u{200b}-\u{200f}\u{202a}-\u{202e}\u{2060}-\u{206f}\u{feff}\u{e0000}-\u{e007f}]/gu;
// The joiner inside an emoji is ordinary.
const joinsEmoji = (text: string, at: number) => text[at] === '\u200d'
  && /[\p{Extended_Pictographic}\p{Emoji_Modifier}\ufe0f]$/u.test(text.slice(0, at)) && /^\p{Extended_Pictographic}/u.test(text.slice(at + 1));
const codeOf = (character: string) => `U+${character.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}`;
const hiddenIn = (text: string) => [...text.matchAll(hiddenCharacter)].filter(match => !joinsEmoji(text, match.index));
export function visible(text: string): ReactNode {
  const parts: ReactNode[] = [];
  let end = 0;
  for (const { 0: character, index } of hiddenIn(text)) {
    parts.push(text.slice(end, index), <mark key={index}>{codeOf(character)}</mark>);
    end = index + character.length;
  }
  return parts.length ? [...parts, text.slice(end)] : text;
}
const lineOf = (text: string, at: number) => text.slice(0, at).split('\n').length;
/** Says which hidden characters `text` has and where, for a view that can't mark them (an editor) or hides them. */
export function HiddenCharacters({ text }: { text: string }) {
  const found = hiddenIn(text), lines = new Map<string, number[]>();
  if (!found.length) return null;
  for (const match of found) { const code = codeOf(match[0]), line = lineOf(text, match.index), at = lines.get(code) ?? []; if (!at.includes(line)) lines.set(code, [...at, line]); }
  return <p role="status" className="text-xs text-warning-foreground">{found.length === 1 ? 'A hidden character' : `${found.length} hidden characters`} can make this read differently than it looks: {[...lines].map(([code, at]) =>
    `${code} on ${at.length === 1 ? 'line' : 'lines'} ${at.slice(0, 5).join(', ')}${at.length > 5 ? ' and more' : ''}`).join('; ')}.</p>;
}
// Unified diff lines with an old/new line-number gutter. Numbers are CSS-drawn so copying keeps the `+`/`-` text intact.
export function DiffLines({ diff }: { diff: string }) {
  const rows = diffRows(diff);
  const digits = Math.max(2, ...rows.map(row => String(Math.max(row.old ?? 0, row.new ?? 0)).length));
  return <div className="w-max min-w-full" style={{ '--diff-gutter': `${digits}ch` } as CSSProperties}>{rows.map((row, i) => row.kind === 'file' || row.kind === 'hunk'
    ? <div key={i} data-kind={row.kind}>{visible(row.text)}</div>
    : <div key={i} data-kind={row.kind}><span aria-hidden data-n={row.old ?? ''} /><span aria-hidden data-n={row.new ?? ''} />{visible(row.text) || ' '}</div>)}</div>;
}
// The one frame every diff uses: bordered, scrollable, monospace.
export function DiffView({ diff, label, empty = 'No differences.', className }: { diff: string; label: string; empty?: string; className?: string }) {
  return <pre tabIndex={0} aria-label={label} className={cn('diff min-w-0 max-w-full max-h-[32rem] overflow-auto rounded-md border bg-card font-mono text-xs leading-5 outline-none [tab-size:4] focus-visible:ring-3 focus-visible:ring-ring', className)}>
    {hiddenIn(diff).length > 0 && <span className="sticky left-0 block w-fit px-3 py-1.5 font-sans whitespace-normal text-warning-foreground">Hidden characters are shown as U+ codes.</span>}
    {diff.trim() ? <DiffLines diff={diff} /> : <span className="block px-3 py-2 font-sans text-muted-foreground">{empty}</span>}</pre>;
}
export function StatusBadge({ status }: { status: MachineStatus }) {
  return <Badge variant={statusTone[status]} title={statusHints[status]}><span aria-hidden className="size-1.5 shrink-0 rounded-full bg-current" />{statusLabels[status]}</Badge>;
}
/** `read`: what failed to load, which the notice offers to read again. */
export function ErrorNotice({ error, title = 'Could not complete the request', read }: { error?: string; title?: string; read?: { refresh: () => Promise<void>; loading: boolean } }) {
  return error ? <Alert variant="destructive" role="alert" className={read && 'has-[>svg]:grid-cols-[auto_1fr_auto]'}><CircleAlert /><AlertTitle>{title}</AlertTitle>
    <AlertDescription className="col-start-2 break-words">{forApp(error)}</AlertDescription>
    {read && <div className="col-start-3 row-span-2 row-start-1 self-center pl-2"><Button variant="outline" size="sm" aria-disabled={read.loading} onClick={() => { if (!read.loading) void read.refresh(); }}><Pending pending={read.loading}>Retry</Pending></Button></div>}</Alert> : null;
}
const noticeIcons = { default: Info, success: CircleCheck, warning: TriangleAlert, destructive: CircleAlert };
export function Notice({ title, children, tone = 'default', action }: { title: string; children: ReactNode; tone?: keyof typeof noticeIcons; action?: ReactNode }) {
  const Icon = noticeIcons[tone];
  return <Alert variant={tone} role={tone === 'destructive' ? 'alert' : 'status'} className={action ? 'has-[>svg]:grid-cols-[auto_1fr_auto]' : undefined}><Icon />
    <AlertTitle>{title}</AlertTitle><AlertDescription className={cn('col-start-2', tone === 'destructive' && 'text-foreground/85!')}>{children}</AlertDescription>
    {action && <div className="col-start-3 row-span-2 row-start-1 self-center pl-2">{action}</div>}</Alert>;
}
// Pass `icon={Check}` when an empty list is the good outcome.
export function Nothing({ title = 'Nothing here', children, className, action, icon: Icon = Inbox }: { title?: string; children: ReactNode; className?: string; action?: ReactNode; icon?: LucideIcon }) {
  return <Empty className={cn('border border-dashed', className)}><EmptyHeader><EmptyMedia variant="icon"><Icon /></EmptyMedia>
    <EmptyTitle>{title}</EmptyTitle><EmptyDescription>{children}</EmptyDescription></EmptyHeader>{action && <EmptyContent>{action}</EmptyContent>}</Empty>;
}
// Holds its place at once but shows only when a read takes a while, so a quick one doesn't flash. In JavaScript, because
// reduced motion zeroes `animation-delay`.
export function Loading({ rows = 3 }: { rows?: number }) {
  const [late, setLate] = useState(false);
  useEffect(() => { const timer = setTimeout(() => setLate(true), 150); return () => clearTimeout(timer); }, []);
  return <div className="flex flex-col gap-2" role="status" aria-label="Loading">
    {Array.from({ length: rows }, (_, i) => <Skeleton key={i} className={cn('h-10 w-full', !late && 'invisible')} />)}</div>;
}
const leadingIcon = (node: ReactNode) => isValidElement<{ 'data-icon'?: string }>(node) && node.props['data-icon'] === 'inline-start';
// The spinner takes the place of the button's leading icon or, without one, covers the label, so the button keeps its width.
export function Pending({ pending, children }: { pending: boolean; children: ReactNode }) {
  if (!pending) return <>{children}</>;
  const parts = Children.toArray(children);
  if (parts.some(leadingIcon)) return <><LoaderCircle data-icon="inline-start" className="animate-spin" />{parts.filter(child => !leadingIcon(child))}</>;
  return <span className="relative inline-flex items-center gap-[inherit]"><span className="inline-flex items-center gap-[inherit] opacity-0">{children}</span>
    <LoaderCircle aria-hidden className="absolute inset-0 m-auto animate-spin" /></span>;
}
// One choice out of a few, as joined buttons with optional counts. `value` null presses none of them.
export function Segmented<V extends string>({ label, value, onChange, options, className }: {
  label: string; value: V | null; onChange: (value: V) => void; options: readonly { value: V; label: string; count?: number; ariaLabel?: string }[]; className?: string;
}) {
  return <ToggleGroup aria-label={label} value={value === null ? [] : [value]} onValueChange={next => { if (next.length) onChange(next[0] as V); }} className={cn('flex rounded-lg border bg-background p-0.5', className)}>
    {options.map(option => <Toggle key={option.value} value={option.value} aria-label={option.ariaLabel} className="flex items-center gap-1.5 rounded-md px-2 py-1 text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring aria-pressed:bg-control aria-pressed:font-medium aria-pressed:text-foreground aria-pressed:ring-1 aria-pressed:ring-control-edge aria-pressed:focus-visible:ring-2 aria-pressed:focus-visible:ring-ring">{/* Room for the heavier label, so choosing one moves nothing. */}<span data-label={option.label} className="after:invisible after:block after:h-0 after:overflow-hidden after:font-medium after:content-[attr(data-label)]">{option.label}</span>{option.count !== undefined && <span className="text-[11px] text-muted-foreground tabular-nums">{option.count}</span>}</Toggle>)}
  </ToggleGroup>;
}
// A small titled block of key/value rows.
export function Details({ rows, className }: { rows: [string, ReactNode][]; className?: string }) {
  return <dl className={cn('grid grid-cols-[minmax(9rem,max-content)_minmax(0,1fr)] gap-x-6 gap-y-2 text-sm', className)}>
    {rows.map(([term, value]) => <div key={term} className="contents"><dt className="text-muted-foreground">{term}</dt>
      <dd className="break-words">{value}</dd></div>)}</dl>;
}
// Relative time with the full timestamp available to every user. Dense lists that show the
// exact time visibly pass `focusable={false}` so each row doesn't add a tab stop.
export function When({ seconds, focusable = true }: { seconds: number | null; focusable?: boolean }) {
  if (seconds === null) return <>Never</>;
  const label = <>{ago(seconds)}<span className="sr-only"> ({time(seconds)})</span></>;
  const props = { dateTime: new Date(seconds * 1000).toISOString(), className: 'rounded-sm underline decoration-dotted underline-offset-4 outline-none focus-visible:ring-2 focus-visible:ring-ring' };
  if (!focusable) return <time {...props} title={time(seconds)}>{label}</time>;
  return <Tooltip><TooltipTrigger render={<time {...props} tabIndex={0} />}>{label}</TooltipTrigger><TooltipContent>{time(seconds)}</TooltipContent></Tooltip>;
}
// Screen sections share one heading style: sentence case, semibold, no eyebrow caps.
export function SectionTitle({ id, children, className }: { id?: string; children: ReactNode; className?: string }) {
  return <h2 id={id} className={cn('text-sm font-semibold text-foreground', className)}>{children}</h2>;
}
// A bordered surface whose toolbar sits inside it, above the content. Use for every table or list screen.
export function Panel({ children, className, label }: { children: ReactNode; className?: string; label?: string }) {
  return <section aria-label={label} className={cn('min-w-0 overflow-hidden rounded-xl border bg-card', className)}>{children}</section>;
}
export function PanelToolbar({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn('flex flex-wrap items-center gap-2 border-b px-3.5 py-2.5', className)}>{children}</div>;
}
export function Action({ label, action, onDone, disabled = false, variant = 'outline', ariaLabel, doneLabel, className, announceDone = true, toastOnDone, size = 'sm', failure }: {
  label: string; action: () => Promise<unknown>; onDone?: () => void; disabled?: boolean;
  variant?: 'outline' | 'default' | 'ghost' | 'secondary'; ariaLabel?: string; doneLabel?: string; className?: string; announceDone?: boolean; toastOnDone?: string; size?: 'xs' | 'sm' | 'default'; failure?: string;
}) {
  const mutation = useMutation(onDone, failure);
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const timer = setTimeout(() => setDone(false), 2500);
    return () => clearTimeout(timer);
  }, [done]);
  return <div className="flex min-w-0 flex-col items-start gap-2">
    <Button variant={variant} size={size} className={className} aria-label={ariaLabel} disabled={disabled} aria-disabled={disabled || mutation.pending}
      onClick={() => { if (!disabled && !mutation.pending) void mutation.run(action, () => { setDone(!!doneLabel); if (toastOnDone) toast({ title: toastOnDone }); }); }}>
      {done ? <><Check data-icon="inline-start" />{doneLabel}</> : <Pending pending={mutation.pending}>{label}</Pending>}</Button>
    {announceDone && <span role="status" className="sr-only">{done ? doneLabel : ''}</span>}
    <ErrorNotice error={mutation.error} /></div>;
}
export function Confirm({ label, title, description, body, action, onDone, disabled = false, typed, ariaLabel, confirmLabel = label, cancelLabel = 'Cancel', variant = 'destructive', triggerVariant = variant === 'destructive' ? 'destructive-outline' : variant, size = 'sm', failure }: {
  label: string; title: string; description: ReactNode; body?: ReactNode; action: () => Promise<unknown>;
  onDone: () => void; disabled?: boolean; typed?: string; ariaLabel?: string; confirmLabel?: string; cancelLabel?: string;
  variant?: 'destructive' | 'default'; triggerVariant?: 'destructive-outline' | 'default' | 'outline'; size?: 'sm' | 'default'; failure?: string;
}) {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState('');
  const mutation = useMutation(undefined, failure);
  return <Dialog open={open} onOpenChange={value => { if (!mutation.pending) { if (value) { setText(''); mutation.reset(); } setOpen(value); } }}>
    <DialogTrigger render={<Button variant={triggerVariant} size={size} aria-label={ariaLabel} disabled={disabled} />}>{label}</DialogTrigger>
    <DialogContent busy={mutation.pending}><DialogHeader><DialogTitle>{title}</DialogTitle>
      <DialogDescription>{description}</DialogDescription></DialogHeader>
      {body}
      {typed && <Field><FieldLabel htmlFor="confirm-machine">Type <code className="font-mono">{typed}</code> to confirm</FieldLabel>
        <Input id="confirm-machine" value={text} onChange={e => setText(e.target.value)} autoComplete="off" /></Field>}
      <ErrorNotice error={mutation.error} /><DialogFooter>
        <Button variant="outline" disabled={mutation.pending} onClick={() => setOpen(false)}>{cancelLabel}</Button>
        <Button variant={variant} disabled={disabled || mutation.pending || (!!typed && typed !== text)}
          onClick={() => void mutation.run(action, () => { setOpen(false); onDone(); })}>
          <Pending pending={mutation.pending}>{confirmLabel}</Pending></Button>
      </DialogFooter></DialogContent></Dialog>;
}
export function CopyCommand({ command }: { command: string }) {
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => { if (!copied) return; const timer = setTimeout(() => setCopied(false), 2000); return () => clearTimeout(timer); }, [copied]);
  return <div><div className="flex items-center gap-2"><pre className="min-w-0 flex-1 overflow-auto rounded-md border bg-muted px-3 py-2 font-mono text-xs">{command}</pre><Button variant="outline" size="sm" aria-label={`Copy ${command}`} onClick={() => { void (async () => { try { await navigator.clipboard.writeText(command); setCopied(true); setError(''); } catch (e) { setError(errorMessage(e)); } })(); }}>{copied ? 'Copied' : 'Copy'}</Button></div><span role="status" className="sr-only">{copied ? 'Command copied' : ''}</span><ErrorNotice error={error} /></div>;
}
