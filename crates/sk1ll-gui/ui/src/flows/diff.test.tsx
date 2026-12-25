// Unified diffs: how DiffView reads what git and the browser's own diff write, and turning a diff around.
import { expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { DiffView, diffCounts } from '../shared';
import { reverseUnified, unifiedDiff } from '../textDiff';

const rows = (diff: string) => {
  const { container, unmount } = render(<DiffView diff={diff} label="Diff" />);
  const result = [...container.querySelectorAll('[data-kind]')].map(row => `${row.getAttribute('data-kind')} ${row.textContent}`);
  unmount();
  return result;
};
const edit = '@@ -1 +1 @@\n-old\n+new';

it.each<[string, string, string[]]>([
  ['one file has no file row', `diff --git a/x.md b/x.md\nindex 1111111..2222222 100644\n--- a/x.md\n+++ b/x.md\n${edit}\n`, ['hunk @@ -1 +1 @@', 'delete -old', 'add +new']],
  ['files joined by a single newline', `--- a/x\n+++ b/x\n${edit}\n--- a/y\n+++ b/y\n${edit}`,
    ['file x', 'hunk @@ -1 +1 @@', 'delete -old', 'add +new', 'file y', 'hunk @@ -1 +1 @@', 'delete -old', 'add +new']],
  ['files joined by a blank line', `--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+new\n\n--- a/y\n+++ /dev/null\n@@ -1 +0,0 @@\n-old`,
    ['file x', 'hunk @@ -0,0 +1 @@', 'add +new', 'file y', 'hunk @@ -1 +0,0 @@', 'delete -old']],
  ['deleted frontmatter that looks like a header', '--- a/x\n+++ b/x\n@@ -1,3 +1,2 @@\n----\n--- x\n+++ y\n+---\n', ['hunk @@ -1,3 +1,2 @@', 'delete ----', 'delete --- x', 'add +++ y', 'add +---']],
  ['new, deleted, binary, mode and renamed files', [
    'diff --git a/a b/a', 'new file mode 100644', 'index 0000000..e69de29',
    'diff --git a/b b/b', 'deleted file mode 100644', 'index 1111111..0000000', '--- a/b', '+++ /dev/null', '@@ -1 +0,0 @@', '-old', '\\ No newline at end of file',
    'diff --git a/c.png b/c.png', 'index 1111111..2222222 100644', 'Binary files a/c.png and b/c.png differ',
    'diff --git a/run.sh b/run.sh', 'old mode 100644', 'new mode 100755',
    'diff --git a/from b/to it', 'similarity index 100%', 'rename from from', 'rename to to it',
    'diff --git "a/\\303\\251" "b/\\303\\251"', '--- "a/\\303\\251"', '+++ "b/\\303\\251"', edit, ''].join('\n'),
  ['file a', 'note New empty file', 'file b', 'hunk @@ -1 +0,0 @@', 'delete -old', 'note \\ No newline at end of file', 'file c.png', 'note Binary files differ',
    'file run.sh', 'note File mode changed: 100644 → 100755', 'file from → to it', 'note Renamed: from → to it', 'file é', 'hunk @@ -1 +1 @@', 'delete -old', 'add +new']],
])('reads %s', (_, diff, expected) => expect(rows(diff)).toEqual(expected));

it('counts changed lines without the file headers', () => {
  expect(diffCounts('')).toEqual({ additions: 0, deletions: 0 });
  expect(diffCounts('--- a/x\n+++ b/x\n@@ -1,2 +1 @@\n----\n--- x\n+++ y\n--- a/y\n+++ b/y\n@@ -1 +1,2 @@\n one\n+two')).toEqual({ additions: 2, deletions: 2 });
});

it('shows hidden characters as codes, but not the joiner inside an emoji', () => {
  const { unmount } = render(<DiffView diff={'@@ -1 +1 @@\n-ok\n+a\u202eb\u200bc\u{e0041}'} label="Diff" />);
  expect(screen.getByLabelText('Diff').textContent).toContain('+aU+202EbU+200BcU+E0041');
  expect(screen.getByText(/Hidden characters/)).toBeTruthy();
  unmount();
  render(<DiffView diff={'@@ -0,0 +1 @@\n+\u{1f468}\u200d\u{1f469}\u200d\u{1f467}'} label="Diff" />);
  expect(screen.queryByText(/Hidden characters/)).toBeNull();
});

it('reverses a diff', () => {
  const before = 'a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\n---\n', after = 'a\nB\nB2\nc\nd\ne\nf\ng\nh\ni\nj\nK\n';
  expect(reverseUnified(unifiedDiff('x', before, after))).toBe(unifiedDiff('x', after, before));
  for (const [from, to] of [[null, 'new\n'], ['old\n', null]] as const) expect(reverseUnified(unifiedDiff('x', from, to))).toBe(unifiedDiff('x', to, from));
  // The marker stays with its own line, and deletions still come first.
  expect(reverseUnified('@@ -1,2 +1,3 @@ title\n same\n-old\n\\ No newline at end of file\n+new\n+more\n'))
    .toBe('@@ -1,3 +1,2 @@ title\n same\n-new\n-more\n+old\n\\ No newline at end of file\n');
  const renamed = ['diff --git a/x b/y', 'old mode 100644', 'new mode 100755', 'similarity index 90%', 'rename from x', 'rename to y', 'index 1111111..2222222', '--- a/x', '+++ b/y', '@@ -1 +1 @@', '-old', '+new',
    'diff --git a/n b/n', 'new file mode 100644', 'index 0000000..3333333', '--- /dev/null', '+++ b/n', '@@ -0,0 +1 @@', '+new'].join('\n');
  expect(reverseUnified(renamed).split('\n')).toEqual(['diff --git a/y b/x', 'old mode 100755', 'new mode 100644', 'similarity index 90%', 'rename from y', 'rename to x', 'index 2222222..1111111', '--- a/y', '+++ b/x', '@@ -1 +1 @@', '-new', '+old',
    'diff --git a/n b/n', 'deleted file mode 100644', 'index 3333333..0000000', '--- a/n', '+++ /dev/null', '@@ -1 +0,0 @@', '-new']);
  expect(reverseUnified(reverseUnified(renamed))).toBe(renamed);
});
