import { ChevronDown, CircleAlert, CircleHelp, TriangleAlert } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { api } from './api';
import { useResource } from './hooks';
import { Notice } from './shared';
import { plural } from './model';
import type { ContentEntry, Finding } from './types';
import { forApp } from './wording';

type Level = 'error' | 'warning' | 'possible';
const levels = {
  error: { icon: CircleAlert, badge: 'destructive', label: 'Error', tone: 'text-destructive-foreground', count: (n: number) => plural(n, 'error') },
  warning: { icon: TriangleAlert, badge: 'warning', label: 'Warning', tone: 'text-warning-foreground', count: (n: number) => plural(n, 'warning') },
  possible: { icon: CircleHelp, badge: 'outline', label: 'Possible problem', tone: 'text-muted-foreground', count: (n: number) => plural(n, 'possible problem') },
} as const;
const levelOf = (finding: Finding): Level => finding.uncertain ? 'possible' : finding.severity;
// The levels that occur, worst first.
const counted = (findings: Finding[]) => (['error', 'warning', 'possible'] as const)
  .map(level => ({ level, count: findings.filter(finding => levelOf(finding) === level).length })).filter(({ count }) => count > 0);
export const findingsLabel = (findings: Finding[]) => counted(findings).map(({ level, count }) => levels[level].count(count)).join(', ');

/** The worst of an item's findings; the others are in its title. */
export function FindingsBadge({ findings }: { findings: Finding[] }) {
  const [worst] = counted(findings);
  if (!worst) return null;
  const { icon: Icon, badge, count } = levels[worst.level];
  return <Badge variant={badge} title={findingsLabel(findings)} className={worst.level === 'possible' ? 'border-dashed border-control-border text-muted-foreground' : undefined}><Icon aria-hidden />{worst.level === 'possible' && worst.count === 1 ? 'Possible problem' : count(worst.count)}</Badge>;
}

const placeOf = (path: string, finding: Finding) => finding.line === null ? path : `${path}:${finding.line}`;
// A finding's repo-relative path as the item's own files are named, or undefined when it is outside the item.
function fileIn(entry: ContentEntry, path: string): string | undefined {
  if (entry.type === 'rule') return path === `instructions/${entry.name}.md` ? `${entry.name}.md` : undefined;
  const root = `${entry.type === 'import' ? 'imported' : 'personal'}/${entry.name}/`;
  return path.startsWith(root) && path.length > root.length ? path.slice(root.length) : undefined;
}

function FindingText({ finding }: { finding: Finding }) {
  const { icon: Icon, label, tone } = levels[levelOf(finding)];
  return <><Icon aria-hidden className={`mt-0.5 size-3.5 shrink-0 ${tone}`} />
    <div className="min-w-0 flex-1 [overflow-wrap:anywhere]"><p><span className={`font-medium ${tone}`}>{label}</span> · {forApp(finding.message)}</p>
      {finding.action && <p className="mt-0.5 text-muted-foreground">{forApp(finding.action)}</p>}</div></>;
}

export function ItemFindings({ entry, findings, open, editing = false }: { /** Starts closed, to leave the editor its room. */ editing?: boolean; entry: ContentEntry; findings: Finding[]; open: (path: string, line: number | null) => void }) {
  if (!findings.length) return null;
  return <details open={!editing} className="group/findings shrink-0 rounded-lg border text-xs">
    <summary className="flex cursor-pointer list-none items-center gap-2 rounded-lg px-3 py-2.5 hover:bg-muted/50 focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
      <ChevronDown className="size-4 shrink-0 -rotate-90 text-muted-foreground transition-transform group-open/findings:rotate-0" />
      <span className="font-medium">Findings</span><span className="ml-auto text-muted-foreground">{findingsLabel(findings)}</span>
    </summary>
    <ul aria-label="Findings" className="max-h-64 divide-y overflow-y-auto border-t">{findings.map((finding, i) => {
      const file = fileIn(entry, finding.path);
      return <li key={i} className="flex flex-wrap items-start gap-x-2 gap-y-1 px-3 py-2"><FindingText finding={finding} />
        {file ? <Button variant="link" className="h-auto max-w-full p-0 font-mono text-xs whitespace-normal [overflow-wrap:anywhere]" aria-label={`Open ${placeOf(file, finding)}`} onClick={() => open(file, finding.line)}>{placeOf(file, finding)}</Button>
          : <code className="font-mono text-muted-foreground [overflow-wrap:anywhere]">{placeOf(finding.path, finding)}</code>}</li>;
    })}</ul>
  </details>;
}

/** Findings about the skills repo itself, which no row can show. */
export function RepoFindings({ findings }: { findings: Finding[] }) {
  if (!findings.length) return null;
  const { level } = counted(findings)[0];
  return <Notice title={level === 'possible' ? 'Possible problem in the skills repo' : `${plural(findings.length, 'problem')} in the skills repo`} tone={level === 'error' ? 'destructive' : level === 'warning' ? 'warning' : 'default'}>
    <ul className="flex flex-col gap-2 text-xs">{findings.map((finding, i) => <li key={i} className="flex items-start gap-2"><FindingText finding={finding} />
      <code className="shrink-0 font-mono text-muted-foreground">{placeOf(finding.path, finding)}</code></li>)}</ul></Notice>;
}

/** All findings, for when the Library itself can't be listed: they say what to fix. */
export function RepoDiagnostics({ revision }: { revision: number }) {
  const lint = useResource(api.lint, revision);
  return <RepoFindings findings={lint.data?.findings ?? []} />;
}
