---
name: sk1ll
description: Manage the user's agent skills with the sk1ll CLI. Use when the user asks to install, add or import a skill from a link or owner/repo (e.g. "add this skill https://github.com/...", "install the pdf skill from owner/repo"), to update a skill, to add the other skills a skill depends on, or asks what skills they have.
---

# sk1ll

The user's skills live in one sk1ll repo and are synced into every agent
harness. Use the `sk1ll` CLI for them; never copy skill files by hand.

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
- It prints `added NAME @ COMMIT`. The skill lands in this machine's Draft
  (not shared with other machines); the daemon syncs it into the harnesses
  (without a daemon, run `sk1ll sync`). Report the name, the source and the
  commit.

## Add the skills it depends on

Skills can tell the agent to use other skills, usually in prose: "run the
`/grilling` skill", "use the codebase-design skill". sk1ll doesn't resolve
these or warn about them, so check after every `add`:

1. Read the added skill's files, not only its `SKILL.md`. They are in
   `imported/<name>/` in the skills repo: `$SK1LL_REPO` if set, else
   `~/.local/share/sk1ll/repo`.
2. Note each skill it tells the agent to use. A passing mention, an example
   or a slash command built into the agent is not a dependency.
3. Leave out the ones `sk1ll list` already shows. Look up the rest with
   `sk1ll add --list <link>` on the whole source repo, not the one skill's
   folder. Add each match with `--path`, and with the same `--ref` if you
   used one.
4. Repeat for every skill you added, until nothing new turns up.

- Take dependencies only from the repo the skill came from. If one isn't
  there, name it and ask the user for a link.
- Keep a dependency's original name: the skills that refer to it use that
  name. If it is taken by an unrelated skill, don't add it under another
  name; tell the user about the clash.
- If the references would pull in most of a large repo, show the list and ask
  first.
- A skill only works in a harness where its dependencies are on too. New
  skills follow each harness's default, so ones added together match. If the
  skill was already installed, tell the user they may need
  `sk1ll assign <harness> skill <dependency> on`.
- Report which skills you added as dependencies, which skill needs each one,
  and any you couldn't find.

## Look and update

```sh
sk1ll list                # skills and instruction rules
sk1ll status              # import state and pending sync actions
sk1ll search <word>...    # find skills and rules by name, tag or content
sk1ll lint                # broken links, missing files and bad metadata
sk1ll explain <name>      # why an item is or isn't in each harness
sk1ll update <name>       # re-fetch an import from its source into the Draft
```

`update` refuses to overwrite local edits; tell the user instead of forcing it.
It doesn't add skills that the new version has started to refer to, so check
the updated skill's dependencies as above.

## Rules

- Only use a link or `owner/repo` the user gave you, or the source repo of a
  skill they already imported. Never search the web for skills to install.
- Never run `commit`, `push`, `restore`, `remove`, `delete`, `rename`, `fork`
  or `sync --force`. Those are the user's decisions; tell them the command if
  they want it.
