# Requirements are declared, references are only suggested

Status: accepted and implemented.

Skills tell the agent to use other skills, in prose: "run the `/grilling` skill". If that skill is missing, or off in the Harness, the first one quietly works worse. sk1ll knew nothing of this, and an agent had to read every new Import to find out.

There is no field for it in `SKILL.md` that authors use, and prose can't be read reliably. So sk1ll keeps two things apart:

- A **requirement** or **recommendation** is what the user declared. It counts.
- A **reference** is what an item's text seems to say. It is shown with the line it comes from, and counts for nothing until the user accepts it.

## The file

All declared relations are in `relations.toml` at the root of the skills repo, by [Item ID](0006-items-have-stable-ids.md), as [tags](0010-tags-live-in-one-file-by-item-id.md) are:

```toml
[relations.01JX4M0V6Q8Z2N5T7R9W3Y1K4P]
requires = [
  { item = "skill:grilling", id = "01JX4M0V6Q8Z2N5T7R9W3Y1K4Q" },
  { item = "skill:handoff", source = "github:owner/repo" },
]
```

A target has its Item ID and the name it had when it was declared. The ID decides, so a rename, a fork and a Restore keep the relation. If no item has that ID, an item of that name stands in: a skill that was deleted and imported again is what the others mean. A target the repo never had has only its name, and a link to get it from if the user gave one. sk1ll shows that link and never fetches it. Before an item is renamed, targets that only name it get its ID.

An item has one link to each target, and none to itself. Requirements may go in a circle, since two skills can need each other. `sk1ll lint` warns about it, and nothing else minds.

## What a requirement does

It informs and stops nothing by itself. Sync places what the Assignment says, whether or not requirements are met, and never turns on an item because another requires it. An unreadable `relations.toml` doesn't stop sync either.

- `sk1ll relations` and the app show for each Harness what an item lacks, also through what it requires. Whether an item is on is decided where sync decides it. A Rule's `harnesses:` and what the Harness can take count too.
- Before a change, `POST /impact` applies it in memory with the code of the real write, and compares what was met with what would be. Only requirements that are met now count, so a user who has accepted a gap isn't asked again.
- The commands ask on a terminal. Without one they refuse and name `--yes`.

`sk1ll lint` checks the repo, which is the same on every Machine. It reports requirements the repo doesn't have, and circles. Whether one is off in a Harness differs by Machine, so lint leaves that to `sk1ll relations`.

## Finding references

Precision comes before completeness: a missed reference costs one command, and a wrong one makes the rest look unreliable. sk1ll looks for `/name` commands, a name next to the word "skill" or "rule", and links to another skill's `SKILL.md`. A name that is an ordinary word needs more around it, as in "use the writing skill". Left out are code blocks that aren't a prompt, built-in commands, paths, examples, and what the text says not to use. The files are read as `lint` and the search read them, with the same limits.

An Import's source is read the same way from the commit that was fetched, before anything is imported, and followed through the skills of that source. Nothing is imported unless the user names it or says yes.

## Considered options

- Treating references as requirements: a guess would then block a change.
- A `requires` field in the frontmatter: it would edit vendored files, which counts as a local edit and blocks updates. An author's own field could be read as another kind of reference later.
- Importing what is required along with an Import: content for an agent is code in effect, and the user chooses what gets in.
- Turning required items on with the item: the Assignment would change in places the user didn't touch, and turning the item off again would leave them on.
- Keeping relations in `sk1ll.toml`: only Imports have an entry there, and a mistake in it stops sync.

## Consequences

- Two Machines that both edit relations before either has the other's clash on the file, as for tags.
- Committing an item doesn't commit its relations. They are a Draft item of their own.
- An entry for an Item ID that no item has is inert and stays, so restoring a deleted item brings its relations back.
- What a linked Machine's Harness would lack is judged by its last report and this Machine's `relations.toml`.
