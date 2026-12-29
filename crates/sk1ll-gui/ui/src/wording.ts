// The Daemon words its messages for the CLI too, so they name `sk1ll` commands. The app shows where the same step is
// here instead. A command with no equivalent in the app (`sk1ll repair-ids`) stays.
const recovered = 'Recovered content under Conflicts';
const rules: [RegExp, string][] = [
  // Imports
  [/ \(use `sk1ll fork <name>` to keep edits, or `--force` to overwrite\)/g, '; fork to keep the edits, or replace them'],
  [/use `sk1ll fork [^`]+` to keep its files, or `--force` to discard them/g, 'fork it to keep its files, or delete the edits'],
  [/run `sk1ll fork [^`]+` before editing/g, 'fork it before editing'],
  [/ \(`sk1ll (?:fork|update) [^`]+`\)/g, ''],
  [/use `sk1ll remove [^`]+ --force` to delete its files/g, 'delete it to remove its files'],
  [/Delete it with `sk1ll remove [^`]+`/g, 'Delete it'],
  [/Fetch them with `sk1ll update [^`]+`, or drop it with `sk1ll remove [^`]+`/g, 'Update the Import to fetch them, or remove it'],
  // Draft and updates
  [/restore what blocks it \(([^)]*)\), then run `sk1ll pull`/g, 'discard the changes that block it on the Draft screen ($1), then finish the update there'],
  [/: `sk1ll pull` finishes the pull and lists each entry, for `sk1ll recover adopt [^`]+`/g, `. Finish the update on the Draft screen, then bring it back from ${recovered}`],
  [/Keep your version \(([^)]*)\) with `sk1ll pull --keep [^`]*`, or take theirs with `sk1ll restore [^`]*` and then `sk1ll pull`/g, 'On the Draft screen, keep your version ($1) or use theirs'],
  [/go back to the last commit's with `sk1ll restore [^`]+`/g, 'discard its changes on the Draft screen'],
  [/restore again to finish/g, 'discard the changes again to finish'],
  [/ \(`sk1ll restore`\)/g, ''],
  [/, or restore the item and pull again/g, ', or use the other version, on the Draft screen'],
  [/, or restore them and pull again/g, ', or use the other versions, on the Draft screen'],
  [/\(keep or restore them\)/g, 'on the Draft screen'],
  [/^Copy your edits to (.+) aside, restore them, then pull again\./g, 'Copy your edits to $1 aside, discard them on the Draft screen, then finish the update there.'],
  [/^Pull again to finish it\./g, 'Finish it on the Draft screen.'],
  [/Restore it to undo that\./g, 'Discard that change on the Draft screen to undo it.'],
  [/ \(see `sk1ll draft`\)/g, ''],
  [/; `sk1ll diff [^`]+`/g, ''],
  [/pull pending\. Finish `sk1ll pull` before syncing Harnesses/g, 'An update stopped half-way. Finish it on the Draft screen before you update Harnesses'],
  // Recovered content
  [/^(\S+) has Draft changes, which this would replace\. Commit or restore them before adopting `[^`]+`/g, 'it has changes in the Draft, which this would replace. Commit or discard them first.'],
  [/ has local content or a staged change\. Move it aside or restore `[^`]+` before adopting `[^`]+`/g, ' has changes in the Draft, which this would replace. Commit or discard them first.'],
  [/recovered copy `[^`]+` is a skill link, which holds no content of its own; discard it/g, 'it is only a link and holds no content of its own. Delete the copy.'],
  [/it goes to the same place as .*; restore only one of them/g, 'another copy goes to the same place. Bring back only one of them.'],
  [/Finish the pull before discarding Draft recovery content/g, 'Finish the update on the Draft screen first'],
  [/see `sk1ll recover list`/g, `see ${recovered}`],
  [/, `sk1ll recover adopt [^`]+`/g, ''],
  [/finish with `sk1ll recover adopt [^`]+`/g, `bring it back from ${recovered}`],
  [/adopt recovered copy/g, 'bring back recovered copy'],
  [/Adopt that version if you want it, else discard it\./g, `Bring it back from ${recovered}, or delete the copy.`],
  [/Look at it, copy what you want to keep, then discard it\./g, `Look at it in ${recovered}, copy what you want to keep, then delete the copy.`],
  // Harnesses
  [/^Sync to (place it|take)/g, 'Choose Update Harnesses to $1'],
  [/, then sync again\./g, ', then choose Update Harnesses.'],
  [/^Restore the item to adopt the edit, or force a sync, which keeps it in recovery\./g, 'Discard your changes to the item on the Draft screen to keep this edit, or choose Use Draft version under Conflicts, which keeps a copy.'],
  [/^Adopt the edit into the repo, or force a sync, which keeps it in recovery\./g, 'Choose which version to keep under Conflicts.'],
  [/Force a sync to take it out, which keeps the edit in recovery\./g, 'Choose Use Draft version under Conflicts to take it out, which keeps a copy.'],
  [/then force a sync, which keeps the old file in recovery\./g, 'then choose Use Draft version under Conflicts, which keeps a copy.'],
  [/overwrite them with `sk1ll sync --force`/g, 'replace them with the Draft version under Conflicts'],
  [/Run `sk1ll sync`/g, 'Choose Update Harnesses'],
  [/ first with `sk1ll harnesses remove [^`]+`/g, ' first'],
  [/see `sk1ll harnesses --all`/g, 'see Settings'],
  [/use Settings or `sk1ll harnesses[^`]*`/g, 'use Settings'],
  [/look at `sk1ll harnesses`, then run `sk1ll harnesses confirm`/g, 'check them on the setup screen'],
  [/copy with `sk1ll assign [^`]+`/g, 'copy it'],
  // Skills
  [/adopt it there with `sk1ll adopt [^`]+`/g, 'adopt it in the Library'],
  [/run `sk1ll adopt [^`]+` before editing/g, 'adopt it before editing'],
  [/; `sk1ll list` lists them/g, ''],
  // History
  [/ \(see `sk1ll list`, or `sk1ll history --deleted`\)/g, ''],
  // Backup and Machines
  [/name one with `sk1ll backup set <url>`/g, 'add one in Settings'],
  [/name an empty one with `sk1ll backup set <url>`/g, 'choose an empty one in Settings'],
  [/take them with `sk1ll pull`/g, 'choose Pull from backup first'],
  [/merge them with `sk1ll resolve backup`/g, 'merge them first'],
  [/set this machine up with `sk1ll setup`/g, 'set it up first'],
  [/ with `sk1ll peer allow [^`]+`/g, ', under Machines'],
  [/ \(`sk1ll peer key`\)/g, ''],
];

/** A message from the Daemon as the app shows it. Only for display: what the app decides goes by the original. */
export const forApp = (text: string) => rules.reduce((worded, [from, to]) => worded.replace(from, to), text);
