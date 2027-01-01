# Collections are shared, their activation is not

Status: accepted and implemented. Amends [ADR 0004](0004-assignment-is-machine-local.md), [ADR 0014](0014-the-assignment-has-a-history.md) and [ADR 0015](0015-machine-configuration-is-a-portable-file.md).

Skills, Imports and Rules often belong together: what a Rust project needs, or
what a release needs. Turning them on in another Harness meant toggling each
one, and an item added to the group later had to be toggled everywhere again.

A **collection** is a named group of items. What is in it is the same on every
Machine, so it belongs in the repo. Where it is on depends on the Harnesses of
one Machine, so that belongs in the Assignment.

Collections are in `collections.toml` at the root of the skills repo:

```toml
[collections.01JX4M0V6Q8Z2N5T7R9W3Y1K4P]
name = "Rust development"
description = "What every Rust project needs"
items = [
  "01JX4M0V6Q8Z2N5T7R9W3Y1K4Q",
]
```

A collection has a stable ID of its own and holds its items by
[Item ID](0006-items-have-stable-ids.md). Renaming either one changes nothing
about where the collection is on or what it holds. An edit is a Draft change to
this one file, `other:collections.toml`.

The Assignment keeps `collections` for each Harness, beside `skills` and
`rules`: the collection's ID, and on or off. A collection that isn't listed
decides nothing there.

## What decides

Whether an item is on in a Harness is decided by the first of these that
applies:

1. The item's own toggle.
2. The collections it is in that are set in that Harness: on if any of them is
   on, off if all of them are off.
3. The Harness's default for its kind.

One function decides this, `Collections::resolve`. The sync plan, `explain`,
history, previews and reports all ask it.

Turning a collection on or off writes only the collection's setting, never
toggles for its items. So an item added later follows it, and one taken out
follows the rest of the Assignment again. An item with a toggle of its own
doesn't follow. The clients say how many there are and offer to clear those
toggles in the same write, so one undo takes both back.

Changing a default gives a toggle with the earlier value to the items that
followed the default, as before. An item that follows a collection gets none,
since that would detach it from the collection.

## Considered Options

- Writing a toggle for each member when a collection is turned on: nothing new
  to resolve, but an item added later isn't on, and nobody can tell which
  toggles came from the collection.
- Activation in the repo: every Machine would get the same one, though their
  Harnesses differ. ADR 0004 keeps it out for the same reasons as toggles.
- Collections that are local to a Machine: the same group would have to be made
  on each one.
- Off wins over on when two collections disagree: turning on a collection could
  then have no effect because of another one nobody thought of. To keep one item
  off, give it a toggle.
- Collections by name: a rename would turn them off everywhere, and two Machines
  could mean different ones.
- A membership list in each item, or tags as groups: an Import's files must stay
  as vendored, and a tag is a label to search by, which should never move an item
  into a Harness.

## Consequences

- A commit, a pull or an edit of `collections.toml` can change what a Harness
  gets without a change of the Assignment. Its revision stays the same and the
  Assignment history has no entry for it. The change is in the repo's history.
- An unreadable `collections.toml` stops sync on a Machine that has a collection
  set. Taking the file for empty would take the members out of the Harnesses. A
  Machine with none set syncs as usual. `sk1ll lint` reports the file.
- An Item ID no item has is inert and stays in the collection, so a deleted item
  is a member again once it is restored. A deleted collection leaves its setting
  in the Assignment, also inert, and restoring the file brings it back.
- Two Machines that both change collections before either has the other's clash
  on the file, as with [tags](0010-tags-live-in-one-file-by-item-id.md). A merge
  can leave two with one name. They are told apart by ID, and a command that gets
  such a name refuses it and lists the IDs.
- A Machine's report lists the collections it has. An older sk1ll reports none
  and can't read or would drop a collection's setting, so no such change is sent
  to it, nor a copy of a Harness that has one.
