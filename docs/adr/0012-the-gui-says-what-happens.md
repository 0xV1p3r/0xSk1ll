# The GUI names what happens, the CLI keeps git's verbs

Status: accepted. Amends [ADR 0003](0003-git-and-industry-terminology.md) for the GUI.

ADR 0003 named the Draft actions after git, so that people who know git can
guess them. In the GUI that did not hold up. "Restore" sounds like getting
something back, and it throws your changes away. "Baseline" is a word nobody
uses for the last commit. "Adopt" covered three different situations.

The GUI now names what happens to the user's content:

| Concept | CLI, API, docs | GUI |
|---|---|---|
| Restore | `sk1ll restore` | Discard changes |
| Baseline | Baseline | last commit |
| Adopt a hand edit | `sk1ll adopt` | Keep Harness version |
| Adopt a recovered entry | `sk1ll recover adopt` | Bring back into Draft |
| Adopt an unmanaged skill | `sk1ll adopt` | Adopt |
| Overwrite | `sk1ll sync --force` | Use Draft version |
| Discard a recovered entry | `sk1ll recover discard` | Delete copy |
| Export recovered entries | `sk1ll recover export` | Export |
| Keep mine | `sk1ll pull --keep` | Keep my version |
| Sync | `sk1ll sync` | Update Harnesses |

A dialog that loses something says what is lost and whether a copy is kept.

## Consequences

- The commands and the local API keep their names. `git restore` is still the
  right guess in a terminal, and renaming them would gain nothing.
- The Daemon's messages are shared by both, so they name commands. The GUI
  rewrites those hints for display in `ui/src/wording.ts`. A new message that
  names a command needs a rule there if the app has the same step.
