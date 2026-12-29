# Item history is read from Git

Status: accepted and implemented.

The Library shows what happened to a Skill, Import or Rule, brings an old
version of it back, and finds the ones that were deleted. Every version is
already in Git, so sk1ll reads history from there and stores nothing about it.

An item's history is its [Item ID](0006-items-have-stable-ids.md)'s. That is
what carries it through renames, merges and a fork, which keeps the ID. An item
made again under an old name has another ID and another history. A commit
older than the item's ID is followed back by path, only while no other item
could claim it, and is marked `matched_by: path`.

sk1ll reads all of `HEAD`'s history at once, with one `git log` and a fixed
number of `git cat-file` processes, and keeps the result in memory for that
`HEAD`. A page of an item's history comes from that index.

The Machine a commit came from is shown only where the commit says it: its author is
the identity sk1ll uses on a Machine without a Git identity
(`sk1ll@<machine>`), or its message is exactly the one sk1ll writes by default.
The answer names which of the two it was.

Restoring a revision is a Draft change. It writes the item's files, with
the Item ID it has, into the working tree and never moves `HEAD`. An item that
exists keeps its current name. It is published as Pull
publishes files: every new file is staged first, each path changes in one
atomic step while it still holds what the preview showed, and the version it
replaces goes to Recovery. A journal of its own names all steps before the
first one, so the next reconcile finishes an interrupted restore. Until it is
finished, nothing is synced and no commit is made, because the item may be part
one version and part the other. The item's staged entries go back to `HEAD`'s,
except one that was staged during the restore or whose file was left alone.

## Considered Options

- `git log --follow` per item: it guesses renames by similarity, follows one
  file, and needs a process per item. It can't tell a new item from an old one
  with the same name.
- A Machine trailer in each commit: it would name the Machine every time, but
  it changes the commits all Machines share, and old ones would still lack it.
- Guessing the Machine from the author: people use one Git identity on all
  their Machines.
- An index file on disk: it saves one read of the history per daemon start
  and commit, and adds a file that can be stale or damaged.
- `git restore --source`: it can't keep an item's current name or ID, touches
  other Imports' entries in `sk1ll.toml` and `sk1ll.lock`, and overwrites
  without a copy.

## Consequences

- The first request after each commit reads the whole history again.
- A commit without either sign has no known Machine, which is most commits
  made by someone with a Git identity and a message of their own.
- A revision from before an item became an Import can't be restored onto the
  Import: its files are its source's. A revision from before a fork can be
  restored onto the personal skill, as files only.
