# Recovery entries record the operation that made them

Status: accepted and implemented.

One Restore of a large skill leaves an entry in Recovery for each changed file,
and one Pull can move aside several items. Shown one by one, they hide what
happened, and settling them means the same decision ten times.

Each entry's `entry.json` now has an optional `operation`: an id and a reason
(`sync`, `forced_sync`, `adopt`, `pull`, `restore`, `item_restore` or
`unknown`). The id is a ULID, so groups sort by when their operation began.
Code that sets content aside calls `recovery::Operation::begin(reason)` first,
and every entry made on that thread until the guard is dropped belongs to it.
An operation begun within another is part of the outer one. A Pull's journal
stores its operation, so a Pull that a later process finishes stays one group.

The CLI, the local API and the GUI list these groups, and restore, discard or
export a group or a selection. A change to several entries has two steps:

- Restore sends back the fingerprint of its preview. If an entry or its
  destination changed since, nothing is restored. Each entry then follows
  Adopt's rules, and a refused one doesn't stop the rest. Draft changes are
  never replaced. If two entries go to the same place, the user picks one.
- Discard sends back each entry's id and the fingerprint of its content. An
  entry that was written to since stays and is reported. Entries that may hold
  the only copy of a change need a confirmation of their own.

## Considered Options

- Group by time: two operations in the same second would merge, and a slow
  Pull would split.
- Pass the operation as a parameter to everything that sets content aside:
  most of those functions only pass it on, and a forgotten one would compile
  only by making up a value. The guard costs thread-local state, and an
  operation can't span threads.
- An index file of groups: it could disagree with the entries, and a lost
  index would lose the groups. The entries stay the only record.
- One fingerprint for a whole discard: a single file written to in the
  meantime would block deleting all the others.

## Consequences

- The entry format's version is unchanged. An older sk1ll ignores the field,
  and this one reads entries without it. Those are groups of one, with a
  reason only where the entry shows it. An `operation` that can't be read
  counts as none, so it never hides content.
- An operation inside another keeps the outer reason. What a forced sync
  within a larger operation replaced is listed under that operation.
- Nothing about pruning changes. A group shrinks as its unchanged entries are
  pruned, and it is gone with its last entry.
- `sk1ll recover adopt <id>`, `discard <id>` and `discard --all`, and their
  local API endpoints, work as before.
