# Library marks are machine-local

Status: accepted and implemented.

Favorites, pins and saved searches say how one person looks at the Library.
They don't change what a Harness gets, and two people with the same skills repo
want different ones.

So a Machine keeps its own, in `library.json` in the state directory, beside the
Assignment. They never enter git and aren't sent to linked Machines. The
[configuration file](0015-machine-configuration-is-a-portable-file.md) takes
them to another Machine when the user asks for it.

- Favorites and pins go by [Item ID](0006-items-have-stable-ids.md). A rename
  keeps them. An ID no item has does nothing and stays, so restoring a deleted
  item brings its marks back.
- The engine owns the file. The app and the CLI send changes ("pin this one",
  "save this search"), never the whole list, so two windows don't undo each
  other. Replacing a saved search has to be asked for.
- A file that can't be read stops nothing. The Library shows no marks and says
  why. The next change first moves the file aside, as `library.json.unreadable`.

## What the filters go by

Three of the filters need more than the repo, and each can be unknown.

**Placement** is about this Machine. An item is unassigned if it is on in no
Harness that can take it. It is placed if the last sync found it in every
Harness it is on in, and unplaced if one of them lacks it. In every other case
it is unknown: the last sync failed, the inventory is incomplete, or the report
doesn't name the item. Unknown is a state of its own and never counts as
unplaced. One function in `sk1ll-core` and one in the app decide this, and the
same table tests both.

**Last changed** is the newest time of the item's changed files while the Draft
has changes to it, else the time of the last commit that changed it. Reading it
takes a fixed number of git calls for the whole repo, and the part from the
history is kept for as long as `HEAD` stays. An item with neither has no time.
It sorts last in both directions and passes no filter by time.

**Broken** means that the checks found an error, whichever check it was. A new
check counts without a change here.

## Considered Options

- Marks in `tags.toml` or another file of the repo: each star would be a Draft
  change to commit, and everyone would share one person's favorites.
- Marks in the app's own storage: the CLI couldn't use them, and a second
  window or a reinstalled app wouldn't have them.
- Keeping them in the Assignment: each star would be a revision in its history.
- Dropping marks whose item is gone: restoring the item, or a pull that brings
  it back, would find them lost.
- Treating an item without a report as unplaced: after a failed sync the whole
  Library would look broken.

## Consequences

- A reinstall loses the marks unless they were exported.
- Marks of items that are gone for good stay in the file. They take a few bytes
  each.
- A saved search can name a tag, Harness or collection that is gone. The app
  leaves that filter out and says so. The CLI, which scripts read, never lists
  more than was asked for: it fails for a collection that is gone, and lists
  nothing for a tag or Harness that is.
