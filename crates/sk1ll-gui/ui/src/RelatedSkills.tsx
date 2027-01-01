// What the Skills about to be imported mention: suggestions in Add Import, none of them chosen for the user.
import type { ReactNode } from 'react';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { FieldLabel } from '@/components/ui/field';
import { Notice } from './shared';
import { EvidenceLines } from './Relations';
import type { RelatedImport } from './types';
import { forApp } from './wording';

export type RelatedRow = {
  related: RelatedImport;
  chosen: boolean;
  /** Names of the Skills being added that mention it, as they will be called. */
  owners: string[];
  /** It becomes a requirement of `owners`. */
  required: boolean;
  /** It is added already, so its choice is made. */
  settled: boolean;
  /** Its name, to change, once it is chosen. */
  name?: ReactNode;
};
export function RelatedSkills({ rows, looking, error, disabled, choose, require }: {
  rows: RelatedRow[]; looking: boolean; error?: string; disabled: boolean; choose: (related: RelatedImport, chosen: boolean) => void; require: (related: RelatedImport, required: boolean) => void;
}) {
  if (error) return <Notice tone="warning" title="Could not look for related Skills">{forApp(error)} You can still add the Skills you chose.</Notice>;
  if (!rows.length) return looking ? <p role="status" className="text-xs text-muted-foreground">Looking for related Skills…</p> : null;
  return <section aria-label="Related Skills" className="flex flex-col gap-3 rounded-xl border border-border bg-card p-4">
    <div><h2 className="font-medium">Related Skills</h2><p className="mt-0.5 text-xs text-muted-foreground">The Skills you chose mention these. Only the ones you select are added.</p></div>
    <ul aria-label="Related Skills" className="flex flex-col divide-y">{rows.map(({ related, chosen, owners, required, settled, name }) => {
      const offered = related.path !== null && !related.installed;
      return <li key={related.name} aria-label={related.name} className="flex flex-col gap-1.5 py-3 first:pt-0 last:pb-0">
        <div className="flex flex-wrap items-center gap-2">
          {offered ? <FieldLabel><Checkbox aria-label={`Also add ${related.name}`} checked={chosen} disabled={disabled || settled} onCheckedChange={checked => choose(related, !!checked)} />{related.name}</FieldLabel> : <span className="font-medium">{related.name}</span>}
          {related.installed ? <Badge variant="success">In your Library</Badge> : related.path === null && <Badge variant="outline">Not in this source</Badge>}</div>
        {related.description && <p>{related.description}</p>}
        <p className="text-xs text-muted-foreground">Mentioned by {related.mentioned_by.join(', ')}</p>
        <EvidenceLines evidence={related.evidence} />
        {name}
        {(related.installed || chosen) && owners.length > 0 && <FieldLabel className="font-normal"><Checkbox aria-label={`Require ${related.name} in ${owners.join(', ')}`} checked={required} disabled={disabled} onCheckedChange={checked => require(related, !!checked)} />
          <span>Also declare that {owners.join(' and ')} {owners.length === 1 ? 'requires' : 'require'} it</span></FieldLabel>}
      </li>;
    })}</ul></section>;
}
