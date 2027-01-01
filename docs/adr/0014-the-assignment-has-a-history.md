# The Assignment has a history

Status: accepted and implemented. Amends [ADR 0004](0004-assignment-is-machine-local.md), which said there is no Assignment log. Amended by [ADR 0018](0018-collections-are-shared-their-activation-is-not.md): an Assignment also says which collections are on, and "toggle" below includes those settings.

Any app, command, hand edit or allowed linked Machine can change an Assignment, and one bulk change can move hundreds of toggles. The app could undo only its own latest change, for ten seconds. Afterwards nobody could tell what had been on, or who turned it off.

Each Machine now records every revision of its own Assignment in `assignment-history.json`, beside the state file, readable by the user only. An entry holds the revision, when it was recorded, what made it, and the Assignment before and after it. The history never leaves the Machine. What a linked Machine changes here is in this Machine's history under that Machine's name, and is undone here.

## Recording

The Assignment file decides, and the history follows it. The Engine saves the Assignment by the compare-and-swap of ADR 0004, then its revision, then the history. Nothing about the history can fail or delay an Assignment write or the start of the daemon.

A stop between those saves leaves a gap. The next Engine sees that the history ends at an earlier revision than the present one, and records one change of **unknown origin** from the last recorded Assignment to the present one. It never guesses who made it. If the stop came before the revision was saved, the change looks like a hand edit, as it always did.

Each entry holds both of its sides, so no entry is worked out from a neighbour that may be missing. An Assignment is stored as one part per Harness, addressed by its hash. A toggle adds only the Harness it changed, and a damaged part counts as unreadable instead of showing something wrong. A history with anything unreadable is moved to `assignment-history.json.unreadable` before the next save.

The first Engine after an upgrade records the present Assignment as the start.

## Bounds

The history keeps the last 500 changes, and fewer if the file would pass 4 MiB. The user can keep an Assignment for longer as an **Assignment snapshot**: up to 50, with unique names, taking at most 2 MiB. Pruning never touches a snapshot.

## Undo and restore

- **Undo** takes back one change on top of the present Assignment. Each value the change set goes back if it still has the value the change gave it. A toggle that was changed again since is listed and left alone unless the user includes it. A default has two values, so one that no longer has the change's value is back already.
- **Restore** replaces the whole Assignment with that of a revision or a snapshot.

Both write whole Harness entries. They keep defaults, the toggles a changed default gave existing items, toggles of absent items and `new_harnesses_default` exactly, and give no item a toggle it didn't have. Replaying the opposite toggles through the ordinary write would add some.

Both are previewed first. The apply names the preview's fingerprint, which covers the present revision and Assignment, the target and the result. It is refused with 409 if any of them moved on. The result is one revision with the origin undo or restore, so it can be undone too.

## Collections

A collection's setting is recorded, compared, undone and restored like a toggle. What the collection holds is in the repo, and the history doesn't record it. So a comparison works out which items a setting turned on or off from what the collection holds now, on both sides, and says so. An item that joined or left since then can be shown differently from how it was. Undo and restore are exact, because they write the setting and not its effect.

## Harness renames

A rename changes the key of an entry in every later Assignment. Compared as plain data, an older revision would seem to remove one Harness and add another, and restoring it would leave the settings under a name nothing uses.

So the history records each rename:

- A comparison across a rename uses the later name on both sides and lists the rename.
- Undo and restore put older settings under the name the Harness has now.
- Snapshots are renamed along with the Assignment, since they outlive the record of the rename.
- The list and the details of one change use the names of that time.
- Undoing the rename itself is refused, because it changed `machine.toml` too. Rename the Harness back instead.

## Considered options

- Storing only what changed, as toggles: smaller, but one missing entry makes every older one wrong.
- Keeping the Assignment in the skills repo to get git's history: ADR 0004 keeps it out of there, and its reasons stand.
- Undoing a linked Machine's Assignment from here: its history would have to travel, and its Engine is the only one that knows what changed since. The app says to undo it there.
