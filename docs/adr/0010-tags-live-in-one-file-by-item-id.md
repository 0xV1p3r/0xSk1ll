# Tags live in one file, by Item ID

Status: accepted and implemented.

A **tag** is a label the user gives a Skill, Import or Rule to find it in the
Library. Tags are shared by the Fleet, so they belong in the repo. They have
to survive a rename and a fork, and an Import's files must stay exactly what
its source has.

All tags are in `tags.toml` at the root of the skills repo:

```toml
[tags]
01JX4M0V6Q8Z2N5T7R9W3Y1K4P = ["docs", "writing"]
```

The key is the [Item ID](0006-items-have-stable-ids.md), so nothing has to
move when an item is renamed, forked or updated. Editing tags is a Draft
change to this one file, `other:tags.toml`, which is committed, pushed and
pulled like any other.

## Considered Options

- A `tags` field in each item's frontmatter: it would rewrite vendored
  `SKILL.md` files, which counts as a local edit and blocks updates. An
  author's own `tags` field would mix with the user's.
- A sidecar file per item, as `.sk1ll-id`: an Import's folder is replaced by an
  update, and a sidecar there would need the same special handling as the
  Item ID has.
- Tags in `sk1ll.toml`: only Imports have an entry there. A mistake in it
  stops sync, which a label should never do.
- One file per Item ID: two Machines could tag different items without a
  clash, but the Draft would list files named after opaque IDs.

## Consequences

- Two Machines that both edit tags before either pulls clash on the file, even
  for different items. The Pull is Blocked and is resolved as for `sk1ll.toml`.
- Committing an item doesn't commit its tags. They are a Draft item of their
  own.
- An entry for an Item ID that no item has is inert and stays, so restoring a
  deleted item brings its tags back. Nothing prunes such entries.
- An item needs an Item ID before it can be tagged. The engine writes missing
  ones first.
- A `tags.toml` that doesn't parse never stops the Library or sync. Items show
  without tags, `sk1ll lint` reports the file, and an edit refuses to
  overwrite it.
- Tags are trimmed and lowercase, 1 to 40 characters without commas or control
  characters, and at most 20 per item. The engine applies these rules, so
  every client does.
