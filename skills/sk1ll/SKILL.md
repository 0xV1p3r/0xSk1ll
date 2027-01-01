---
name: sk1ll
description: Manage the user's agent skills with the sk1ll CLI. Use when the user asks to install, add or import a skill from a link or owner/repo (e.g. "add this skill https://github.com/...", "install the pdf skill from owner/repo"), to update a skill, to add the other skills a skill needs, or asks what skills they have.
---

# sk1ll

Use the `sk1ll` CLI for managed skills and rules. Never copy files by hand.
Each Machine has its own Assignment. A skill reaches only the Harnesses
where it is enabled. Check `sk1ll explain <name>` before changing placement.

## Add a skill

```sh
sk1ll add <link>                  # GitHub repo, folder or SKILL.md link, or github:owner/repo
sk1ll add --list <link>           # list the skills a multi-skill repo offers; adds nothing
sk1ll add <link> --path <path>    # pick one of those skills
sk1ll add <link> --name <name>    # add it under another name
```

- Write a bare `owner/repo` as `github:owner/repo`.
- If `add` says the link has several skills, run `sk1ll add --list <link>`,
  choose the one that matches what the user asked for and add it with
  `--path`. If none clearly matches, show the list and ask.
- If the name is taken (`already exists`, or `taken` in `--list`), add it
  with `--name <other-name>` and tell the user the name you chose.
- Add right away; don't ask for confirmation first.
- An Import prints `added NAME @ COMMIT`. Report the name, source and commit.
  It lands in this Machine's Draft. The daemon syncs it to enabled Harnesses
  (without a daemon, run `sk1ll sync`). Sharing and backup require a commit.
- If the documented sk1ll link fails to fetch and the CLI adds its bundled
  copy, report that it is an editable Personal Skill with no upstream updates.

## Add the skills it needs

Skills can tell the agent to use other skills. `add` lists the ones it finds
in the new skill's text, and whether the same source has them. It never
imports them by itself. After every `add` that lists some:

1. Decide for each whether the skill needs it. Read the line that is shown,
   and the skill's file if that isn't enough. A passing mention or an example
   is not a need. The list comes from the text and can miss one or be wrong.
2. Import each needed one that is in the source with the `sk1ll add` command
   printed for it. Each of those lists what it mentions in turn.
3. Declare what is needed, so that sk1ll warns before it goes missing:

```sh
sk1ll requires <skill> <needed>...   # it doesn't work without them
sk1ll recommends <skill> <other>...  # it only works better with them
sk1ll relations <skill>              # what it needs, and where that is off or missing
```

If you know beforehand what is needed, do it in one step. With `--list`, a
single skill's mentions are shown and nothing is added:

```sh
sk1ll add --list <link> --path <path>
sk1ll add <link> --path <path> --with <name>,<name> --require
```

- Take needed skills only from the repo the skill came from. If one isn't
  there, name it and ask the user for a link.
- Keep a needed skill's original name: the skills that refer to it use that
  name. If it is taken by an unrelated skill, don't add it under another
  name; tell the user about the clash.
- If the mentions would pull in most of a large repo, show the list and ask
  first.
- A skill only works in a harness where what it requires is on too.
  `sk1ll relations <skill>` shows where it isn't. Tell the user they may need
  `sk1ll assign <harness> skill <needed> on`.
- Report which skills you added because another needs them, which skill needs
  each one, and any you couldn't find.

## Look and update

```sh
sk1ll list                # skills and instruction rules
sk1ll list --unmanaged    # skills found outside the repo in Harnesses
sk1ll status              # import state, pending sync, links and backup
sk1ll search <word>...    # find skills and rules by name, tag or content
sk1ll lint                # broken links, missing files and bad metadata
sk1ll explain <name>      # why an item is or isn't in each harness
sk1ll draft               # this Machine's uncommitted changes
sk1ll diff <name>         # review the item's Draft changes
sk1ll history <name>      # committed changes to this item
sk1ll update <name> --dry-run  # preview upstream changes to a pinned Import
sk1ll update <name>       # re-fetch an import from its source into the Draft
```

Use `update` only for Imports. A Personal Skill, including the bundled sk1ll
copy added from Library, has no tracked source. If an update would overwrite
local edits, tell the user and leave the edits intact.
It lists skills that the new version has started to mention and doesn't add
them, so go through those as above.

## Rules

- Only use a link or `owner/repo` the user gave you, or the source repo of a
  skill they already imported. Never search the web for skills to install.
- Never run `commit`, `push`, `restore`, `remove`, `delete`, `rename`, `fork`
  or `sync --force`. Those are the user's decisions; tell them the command if
  they want it.
- Never pass `--yes` to get past a warning that another skill requires what you
  turn off. Show the user the warning and ask.
