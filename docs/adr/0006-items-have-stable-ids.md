# Items have stable IDs

Status: accepted. Item IDs and Assignment by Item ID are implemented.

Each personal skill, Rule and Import has an Item ID. Personal skills keep it in
`.sk1ll-id`, Rules in frontmatter, and Imports in their manifest entry. Assignment
uses the Item ID, so a rename is local to the repo and the ID moves with the item.

## Consequences

- Toggles for unknown Item IDs are inert. A toggle is written without checking
  that the item exists, and nothing infers deletions from git diffs or clears
  toggles of absent items: the item may come back.
- Item IDs are always explicit; none is derived from a kind and name. The
  daemon and mutating commands assign a fresh ULID to items with a missing
  ID. The write appears in the Draft. Until then, read-only callers see a
  null ID and sync uses the Harness defaults for that item, so an item
  re-created by hand starts from the defaults, like one re-created through
  sk1ll.
- A daemon refresh first finishes a pending Pull, then writes missing IDs,
  then syncs and reports. It never writes IDs into a pending Pull's partial
  tree, and it does not sync while IDs cannot be written.
- A Machine's reported inventory is incomplete while Item ID metadata is
  unreadable, an item has no ID yet, two items share one, or a Pull is
  pending. Default changes, which record existing items' values, are refused
  meanwhile.
- Item ID claims must be unique across the repo. Of the items sharing an ID,
  `sk1ll repair-ids` keeps it with the one that has it at its path in the
  Baseline, so a copy gets the fresh ID and the original keeps its
  Assignment toggles and placements. Only when no claimant (a copy of a
  renamed or uncommitted item) or several (a Baseline that already shares
  it) has it there does the first of them by path keep it. The others get
  fresh IDs, then every item without an ID gets one. A renamed item is its
  ID's only claimant, so it keeps it.
- Nothing writes Item IDs, syncs Harnesses, renames items or pushes while a
  Pull is pending: core refuses it, so no caller can forget. A Harness change
  is still saved then; its placements wait until the Pull is finished.
- The Baseline always gives every item an Item ID of its own. A commit is
  refused if its tree has an item without one, two items sharing one, or
  unreadable Item ID metadata, naming each item. A clone, a repo received from
  another Machine and an incoming commit are checked by the same code before
  they are used ([ADR 0011](0011-machines-are-autonomous-peers.md)). The ID of
  every Import in the manifest counts, with files or not.
- A rename carries the explicit ID with the item. Recovery
  records the placed Item ID so Adopt can find a renamed item or bring back a
  deleted one.
