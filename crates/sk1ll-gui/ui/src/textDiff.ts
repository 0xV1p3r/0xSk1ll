// Line diff for comparing Unmanaged variants in the browser. Output matches the
// `git diff` shape that DiffLines renders. `scanDiff` reads that shape for everything that needs it.

type Op = { kind: ' ' | '-' | '+'; line: string; a: number; b: number };

// Skill files are small; past this the LCS table costs too much, so the whole file shows as replaced.
const maxCells = 4_000_000;

function lines(text: string) {
  if (!text) return [];
  const split = text.split('\n');
  if (split[split.length - 1] === '') split.pop();
  return split;
}

function ops(a: string[], b: string[]): Op[] {
  let start = 0, endA = a.length, endB = b.length;
  while (start < endA && start < endB && a[start] === b[start]) start++;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB--; }
  const midA = a.slice(start, endA), midB = b.slice(start, endB);
  const middle: Op[] = [];
  if (midA.length * midB.length > maxCells) {
    midA.forEach((line, i) => middle.push({ kind: '-', line, a: start + i, b: start }));
    midB.forEach((line, i) => middle.push({ kind: '+', line, a: endA, b: start + i }));
  } else {
    const width = midB.length + 1;
    const table = new Uint32Array((midA.length + 1) * width);
    for (let i = midA.length - 1; i >= 0; i--)
      for (let j = midB.length - 1; j >= 0; j--)
        table[i * width + j] = midA[i] === midB[j] ? table[(i + 1) * width + j + 1] + 1 : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
    let i = 0, j = 0;
    while (i < midA.length || j < midB.length) {
      if (i < midA.length && j < midB.length && midA[i] === midB[j]) { middle.push({ kind: ' ', line: midA[i], a: start + i, b: start + j }); i++; j++; }
      else if (i < midA.length && (j === midB.length || table[(i + 1) * width + j] >= table[i * width + j + 1])) { middle.push({ kind: '-', line: midA[i], a: start + i, b: start + j }); i++; }
      else { middle.push({ kind: '+', line: midB[j], a: start + i, b: start + j }); j++; }
    }
  }
  return [
    ...a.slice(0, start).map((line, i) => ({ kind: ' ' as const, line, a: i, b: i })),
    ...middle,
    ...a.slice(endA).map((line, i) => ({ kind: ' ' as const, line, a: endA + i, b: endB + i })),
  ];
}

/** A unified diff with three lines of context, or '' when the texts match. */
export function unifiedDiff(path: string, before: string | null, after: string | null, context = 3): string {
  if (before === after) return '';
  const all = ops(lines(before ?? ''), lines(after ?? ''));
  const changed = all.flatMap((op, i) => op.kind === ' ' ? [] : [i]);
  if (!changed.length) return '';
  const out = [`--- ${before === null ? '/dev/null' : `a/${path}`}`, `+++ ${after === null ? '/dev/null' : `b/${path}`}`];
  let index = 0;
  while (index < changed.length) {
    const from = Math.max(0, changed[index] - context);
    let to = changed[index];
    while (index < changed.length && changed[index] <= to + 2 * context) to = changed[index++];
    to = Math.min(all.length - 1, to + context);
    const hunk = all.slice(from, to + 1);
    const countA = hunk.filter(op => op.kind !== '+').length, countB = hunk.filter(op => op.kind !== '-').length;
    out.push(`@@ -${countA ? hunk[0].a + 1 : hunk[0].a},${countA} +${countB ? hunk[0].b + 1 : hunk[0].b},${countB} @@`);
    out.push(...hunk.map(op => op.kind + op.line));
  }
  return out.join('\n');
}

export type DiffLine = { kind: 'head' | 'hunk' | 'add' | 'delete' | 'context' | 'marker'; text: string; old?: number; new?: number };
/** Classifies each line of a unified diff. The `@@` counts end a hunk, so a deleted `-- x` line isn't taken for the next
 *  file's header. Lines past a wrong count, or without any hunk header, still count as changes. */
export function scanDiff(diff: string): DiffLine[] {
  const source = lines(diff);
  let old = 0, now = 0, oldLeft = 0, newLeft = 0, body = false;
  const header = (i: number) => source[i]?.startsWith('--- ') && source[i + 1]?.startsWith('+++ ');
  return source.map((text, i): DiffLine => {
    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(text);
    if (hunk) {
      old = +hunk[1]; oldLeft = +(hunk[2] ?? 1); now = +hunk[3]; newLeft = +(hunk[4] ?? 1); body = true;
      return { kind: 'hunk', text };
    }
    if (text.startsWith('\\')) return { kind: 'marker', text };
    const open = oldLeft > 0 || newLeft > 0;
    if (text.startsWith('diff --git ') || (!open && (!text || header(i)))) { body = false; oldLeft = newLeft = 0; return { kind: 'head', text }; }
    if (!body && (!/^[+-]/.test(text) || header(i - 1))) return { kind: 'head', text };
    if (text.startsWith('+')) { newLeft--; return { kind: 'add', text, new: body ? now++ : undefined }; }
    if (text.startsWith('-')) { oldLeft--; return { kind: 'delete', text, old: body ? old++ : undefined }; }
    oldLeft--; newLeft--;
    return { kind: 'context', text, old: old++, new: now++ };
  });
}

/** The diff that undoes `diff`: its sides swapped, with deletions still before additions. */
export function reverseUnified(diff: string): string {
  const out: string[] = [];
  // The change block being read. A `\` marker stays with the line it follows.
  let added: string[] = [], deleted: string[] = [], last = out;
  const flush = () => { out.push(...added, ...deleted); added = []; deleted = []; last = out; };
  const side = (path: string, prefix: 'a' | 'b') => path.replace(/^("?)[ab]\//, `$1${prefix}/`);
  const scanned = scanDiff(diff);
  for (let i = 0; i < scanned.length; i++) {
    const { kind, text } = scanned[i];
    if (kind === 'add') { added.push(`-${text.slice(1)}`); last = added; continue; }
    if (kind === 'delete') { deleted.push(`+${text.slice(1)}`); last = deleted; continue; }
    if (kind === 'marker') { last.push(text); continue; }
    flush();
    // Header lines that come as an old/new pair trade places, so the old side stays first.
    const pair = /^(---|old mode|rename from|copy from) (.*)$/.exec(text), next = /^(?:\+\+\+|new mode|rename to|copy to) (.*)$/.exec(scanned[i + 1]?.text ?? '');
    const other = { '---': '+++', 'old mode': 'new mode', 'rename from': 'rename to', 'copy from': 'copy to' }[pair?.[1] ?? ''];
    if (kind === 'head' && pair && next && scanned[i + 1].text.startsWith(`${other} `)) {
      const paths = pair[1] === '---';
      out.push(`${pair[1]} ${paths ? side(next[1], 'a') : next[1]}`, `${other} ${paths ? side(pair[2], 'b') : pair[2]}`);
      i++;
    } else if (kind === 'hunk') out.push(text.replace(/^@@ -(\S+) \+(\S+) @@/, '@@ -$2 +$1 @@'));
    else if (kind === 'head') out.push(text
      .replace(/^diff --git ("?a\/.+) ("?b\/.+)$/, (_, a: string, b: string) => `diff --git ${side(b, 'a')} ${side(a, 'b')}`)
      .replace(/^(new|deleted) file mode /, (_, state: string) => `${state === 'new' ? 'deleted' : 'new'} file mode `)
      .replace(/^index (\w+)\.\.(\w+)/, 'index $2..$1')
      .replace(/^Binary files (.+) and (.+) differ$/, (_, a: string, b: string) => `Binary files ${side(b, 'a')} and ${side(a, 'b')} differ`));
    else out.push(text);
  }
  flush();
  return out.join('\n') + (diff.endsWith('\n') ? '\n' : '');
}
