# Using the CLI

## The skills repo

The repo lives in `~/.local/share/sk1ll/repo` (`$XDG_DATA_HOME/sk1ll/repo`) unless you pass `--repo` or set `SK1LL_REPO`. `sk1ll` commands run inside another skills repo use that one. A new repo starts with one commit holding its starter files, so Draft starts empty. If you then name a backup that has history of its own, the first Pull replaces that commit with the backup's history. It looks like this:

```
~/.local/share/sk1ll/repo/
  sk1ll.toml                 # import sources
  sk1ll.lock                 # pinned commit and content hash per import
  tags.toml                  # tags you gave items, by Item ID
  personal/<name>/SKILL.md   # your skills
  imported/<name>/...        # vendored imports; review updates with git diff
  instructions/<name>.md     # one rule per file, rendered in file-name order
```

`sk1ll add` accepts a GitHub repo, folder or `SKILL.md` link, `github:owner/repo`, a git URL or a local path. If the link holds several skills, `sk1ll add --list <link>` prints them and `--path` picks one. The [sk1ll skill](../skills/sk1ll/SKILL.md), added in the quick start, teaches an agent to run these commands. `sk1ll` carries a copy of it: if the link can't be fetched (no network, or no access to this repo), `sk1ll add` installs that copy as the personal skill `sk1ll` instead. The copy doesn't follow upstream. To import the real one later, delete `personal/sk1ll` and run the same `sk1ll add` again.

## Draft and baseline

The commit checked out on this Machine is its **Baseline**. Uncommitted changes are this Machine's **draft**. Sync applies the draft to the harnesses right away, so you can try an edit before other Machines get it. Once you commit it, [linked Machines](machines.md#connect-two-machines) get it, and `sk1ll push` or automatic backup sends it to the [Git backup](machines.md#back-up-to-a-git-remote), if you set one.

```sh
sk1ll draft                          # draft items: A(dded), M(odified), D(eleted)
sk1ll diff pdf                       # one item against the baseline
sk1ll commit pdf git-flow            # commit only these items
sk1ll commit --all -m "..."          # commit every draft item
sk1ll restore pdf                    # discard one item's draft (kept in recovery)
sk1ll push                           # send commits to the Git backup (`commit --push` does both)
sk1ll pull                           # apply newer commits from the Git backup, keep the draft on top
```

`sk1ll restore` moves each file it discards into recovery and prints the entry ids. `sk1ll recover adopt <id>` brings a file back and `sk1ll recover discard <id>` deletes it; `sk1ll recover discard --all` lists everything in recovery, asks, and deletes it all (`--yes` in scripts). Until you do either, the copy stays, but it doesn't make the Machine a Conflict. A file the Draft deleted has nothing to keep. If a file is saved while Restore runs, the new version stays where it is and Restore says so.

Commands take a bare skill or rule name, or `skill:<name>`, `rule:<name>`, `manifest` and `other:<path>`. `pull` never merges. If the new commit changes an item that is also in your draft, nothing changes and the Machine is Blocked. The same happens when a linked Machine's commit arrives, which needs no `pull`. To get past it, keep yours or take theirs:

```sh
sk1ll pull --keep pdf      # keep mine: take the new commit, put your pdf back on top as draft
sk1ll diff pdf             # review: your whole file replaced the other machine's change to it
sk1ll commit pdf           # or merge by hand first

sk1ll restore pdf          # take theirs: your version goes to recovery (prints its entry ids)
sk1ll pull
```

`sk1ll pull --keep-all` keeps your version of every clashing item. This works per file: the other machine's change to that item is overwritten in your draft, so review the diff before you commit. While the pull also clashes with an item you didn't name, nothing changes and it stays Blocked. It refuses an item you staged a change in: unstage it or commit it first. If a step fails, your version stays in recovery and the error names the `sk1ll recover adopt <id>` that finishes by hand. An interrupted keep (a crash, a stop) puts nothing more back on its own: the next `sk1ll pull` or daemon reconcile reports each version left in recovery with its `sk1ll recover adopt <id>`, in `sk1ll status` and the app until you adopt or discard each one.

The daemon and mutating commands write a new Item ID for hand-made Skills, Rules,
and Import entries that lack one. These writes are part of the Draft and get
committed with the item. Until then an item has no toggle and follows the
defaults; `sk1ll list --json` shows its `id` as null, and `sk1ll list` says so only
while a pending Pull holds the IDs up.
If copying an item duplicates its ID, run `sk1ll repair-ids` and commit the
repaired items.

If this Machine and the other side each have commits the other lacks, neither is changed and the Machine is Diverged. `sk1ll resolve` shows both sets of commits and merges them once you have settled every file both sides changed (see [Diverged histories](machines.md#diverged-histories)). sk1ll never rebases, rewrites or force-pushes a commit.

Pull requires Git 2.40 or later, and 2.42 when the new Baseline changes a `.gitattributes` file. It updates only the working-tree paths the new Baseline changes, one at a time, and leaves the Draft where it is. Pull refuses submodules and sparse checkouts. File changes need atomic filesystem operations on Linux. Pull checks for support before it starts changing files.

If Pull stops partway through, the next `sk1ll pull` or Daemon reconcile resumes it. Edits to paths it already updated stay as Draft on the new Baseline. While Pull is pending, `git status` shows the partially updated tree, and `sk1ll commit`, `sk1ll sync`, `sk1ll push` and `sk1ll repair-ids` refuse to run. A harness change is saved but syncs once the Pull finishes. Restoring an item a Pull is Blocked on, or that blocks a pending Pull, marks your version in recovery `changed`, so status reminds you of it. Your versions in recovery stay until you adopt or discard them. Pull's entries for the files it replaced, which hold only their committed versions, are routine copies: once the Pull is finished they are pruned after ten minutes, like sync's. One that something wrote to since (a save during the swap, a write through a file opened before the Pull), or that holds bytes or extended attributes the old commit can't give back (an edit inside an expanded `$Id$`, a mode other than checkout's, an attribute beyond its SELinux label), stays, `changed`. `sk1ll recover adopt` also keeps each file it replaces, a committed version: `sk1ll recover list` marks your version `changed` and those `unchanged`, safe to discard. `sk1ll status` counts the changed entries, apart from the edits you chose to overwrite (`sync --force`, or **Use Draft version** in the app) or restored, which `recover list` marks `kept when you overwrote it` or `kept when you restored it` and which don't make the Machine a Conflict.

## Check the repo

`sk1ll lint` checks the whole skills repo and changes nothing. If you name items, only their findings are shown and decide the exit code. It also works when `sk1ll.toml` is too broken for other commands.

```
personal/pdf/SKILL.md:5: error: Skill `pdf` links to `references/forms.md`, which doesn't exist [broken-link]
    Add the file, or fix or remove the link
personal/pdf/SKILL.md:6: possible warning: Skill `pdf` mentions `scripts/check.py`, which is not in the skill [missing-file]
    Add the file or fix the path; ignore this if it means a file elsewhere
```

| Kind | Examples |
|---|---|
| Error | `sk1ll.toml`, `sk1ll.lock` or `tags.toml` doesn't parse, two items share an Item ID, an Import's files are missing, a `SKILL.md` has no frontmatter or no `description`, a Rule's frontmatter is invalid, a link leads to a file the skill doesn't have |
| Warning | `name` differs from the folder, a link leaves the skill's folder, a Rule links to a relative path (a Rule is placed as one file), a file is over 1 MiB |
| Possible warning | A path in code or a shell command that isn't in the skill, frontmatter that isn't strict YAML |

A possible warning is a guess, so read it before you act on it. What is wrong inside an Import's files is a warning at most, since the fix belongs upstream.

`lint` exits 1 if there are errors. `--strict` also fails on warnings, but never on possible ones. Links in raw HTML and paths in code blocks that aren't marked as shell are not checked.

## Explain an assignment

`sk1ll explain pdf` answers for every harness sync writes into; `--harness` picks one, which may also be turned off.

```
skill:pdf (Item ID 01MAQY0FQ6C5QDYVK7EWSRVB6G)

claude
  on: set for this item
  placed, up to date: ~/.claude/skills/pdf (symlink)

codex
  on: the harness's default for new items
  conflict, sync leaves it alone: ~/.codex/skills/pdf (copy)
  ! It was edited by hand in the harness, so sync leaves ~/.codex/skills/pdf alone.
    Adopt the edit into the repo, or force a sync, which keeps it in recovery.
    $ sk1ll adopt codex skill:pdf
```

The first line under a harness says whether the item is on and whether that was set for this item or comes from a default. The next says where it is placed, or that it doesn't apply there, such as a rule whose `harnesses:` leaves the harness out. Each `!` is something in the way, with the command that settles it if there is one.

It reads the files as they are now and changes nothing. It only knows this Machine; the app shows what linked Machines last reported.

A `block` instructions file doesn't record which rules it holds, so for a rule that is off `explain` looks for its text, as it is now and as last committed. If it can't tell whose text the file holds, because two rules share it or a Draft edit was changed again before the next sync, it says `placement unknown` until you sync.

## Search and tag

`sk1ll search pull request` finds the items that have every word in their name, description, tags or text files, and prints up to three matching lines for each. It searches what [the Library's search](gui.md#search-and-filter) does, Unmanaged skills included, with the same limits. `--json` prints the matches for scripts.

`sk1ll tag pdf` lists an item's tags, `sk1ll tag pdf docs 'office files'` adds two, and `sk1ll tag pdf --remove docs,writing` removes two. The change is in the Draft as `other:tags.toml`. See [Tags](gui.md#tags) for the rules.

## Commands

| Command | What it does |
|---|---|
| `setup` | Set up this Machine step by step: a new repo, one from a Git remote or another Machine's, then harnesses and the daemon service. After `init` it skips to the harnesses |
| `init [path]` | Create a skills repo. If Git initialization fails, fix the reported error and run `init` again |
| `clone <url>` | Take the skills repo from a Git remote, which becomes this Machine's backup. See [Restore from a backup](machines.md#restore-from-a-backup) |
| `add <link>` | Import a skill (`--path`, `--name`). Use `--ref` to select a branch, tag or commit and `--list` to show candidates, sizes and warnings about scripts, executables, binaries and large files |
| `update [name] [--force]` | Re-fetch Imports. Local edits and existing files without a lock entry require `--force` |
| `update <name> --dry-run` | Preview upstream commits and changed files for one Import with a locked commit |
| `remove <name> [--force]` | Remove an Import. Use `fork` to keep local edits, or `--force` to discard them. Removing an `imported/<name>` folder without a manifest entry also requires `--force` |
| `fork <name>` | Turn an Import into a personal skill with the same Item ID and local files. The next Daemon reconcile finishes an interrupted fork |
| `new skill\|rule <name> [--description <text>]` | Create a personal skill or rule in the draft |
| `edit <name>` | Open a personal skill or rule in `$VISUAL` or `$EDITOR` |
| `rename <item> <new-name>` | Rename a personal skill or rule in the draft. It keeps its Item ID, so its Assignment goes with it |
| `delete <item>` | Delete a personal skill or rule in the draft, after confirming. Use `--yes` in scripts. Restore can bring back the committed version. Deleting a never-committed item permanently discards its files |
| `list` | List repo content. Use `--json` to include Item IDs or `--unmanaged` to list unmanaged skills |
| `repair-ids` | Give each item that shares an Item ID, or has none, a fresh one in the Draft; of items sharing one, the item that holds it in the Baseline keeps it (else the first by path) |
| `status` | Import drift, pending sync actions, linked Machines and where the backup stands |
| `sync [--dry-run] [--force]` | Write skills and instructions into harnesses |
| `lint [item...] [--strict]` | Check Skills, Imports and Rules for problems. See [Check the repo](#check-the-repo). `--json` prints the findings for scripts |
| `explain <item> [--harness <name>]` | Say why an item is or isn't in each harness, and what to do about it. See [Explain an assignment](#explain-an-assignment). `--json` prints it for scripts |
| `search <word...>` | Search names, descriptions, tags and file contents. See [Search and tag](#search-and-tag) |
| `tag <item> [tag...] [--remove <tag>]` | List, add or remove an item's tags, in the Draft |
| `render <harness>` | Print the instruction files a harness would receive |
| `harnesses [--all] [enable\|disable\|add\|remove]` | List the harnesses sync writes into and use `--all` to include disabled Harnesses and opt-in presets. The subcommands change `machine.toml` after previewing what stays in each Harness. `add <name> --preset <preset> --home <dir>` adds a [preset instance](configuration.md#several-config-directories-of-one-tool); `--copy-assignment-from <harness>` gives it that harness's Assignment before its first sync. `enable <name>` adds one found in the environment (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`), which `--all` lists |
| `assign <harness> skill\|rule <name> on\|off` | Toggle a local repo item for one harness |
| `assign <harness> --default-skills on\|off` | Set the default for skills added later (`--default-rules` for rules) |
| `assign <harness> --all on\|off` | Set every Skill and Rule and both defaults. This includes toggles for items the repo doesn't have (yet) |
| `assign <harness> --copy-from <other> [--from <machine>]` | Give the harness another harness's Assignment: both defaults and every toggle, replacing its own. `--from` names the linked Machine that harness is on |
| `assign ... --machine <machine>` | Change a linked Machine's Assignment instead, as the desktop app's matrix does. It must be connected and [allow it](machines.md#change-another-machines-assignment) |
| `conflicts` | List harness and recovery conflicts |
| `adopt <harness> <name>` | Copy a hand edit or an unmanaged skill into the draft. A hand edit goes into the item it was placed from, found by its Item ID even if it was renamed since |
| `recover list\|adopt\|discard` | Inspect content that sync or pull moved aside: each entry's id, item, harness (or `pull`), age and whether it changed. `--paths` adds where it was and where it is kept. `discard --all` deletes every entry after confirming. `dismiss-notes` clears the notes an [interrupted keep](known-limitations.md#an-interrupted-keep-mine) left |
| `draft`, `diff`, `commit`, `restore`, `push`, `pull` | Draft workflow, see above |
| `backup [set <url>\|remove\|auto on\|off\|check]` | Show, choose or check the Git backup, and turn automatic backup on or off |
| `peer [list]` | List linked Machines and those that ask to be |
| `peer add <ssh destination>`, `peer accept\|decline <machine>` | Link two Machines: ask on one, agree on the other. See [Connect two Machines](machines.md#connect-two-machines) |
| `peer check <machine or ssh destination>` | Connect and show which step fails. See [When it doesn't connect](machines.md#when-it-doesnt-connect) |
| `peer key <ssh destination>` | Set up a key there that can only be used by sk1ll. See [A dedicated key](machines.md#a-dedicated-key) |
| `peer reach <machine> <ssh destination>...` | Set where to reach a linked Machine, the preferred first; `--none` if only it connects here. See [Several ways to one Machine](machines.md#several-ways-to-one-machine) |
| `peer tailnet` | List the Machines on your tailnet that can be linked |
| `peer remove <machine>` | End a link |
| `peer allow\|disallow <machine>` | Let a linked Machine change this one's Assignment, or stop it |
| `peer serve` | What a linked Machine runs here over SSH |
| `resolve [backup\|<machine>] [--dry-run]` | Merge a history that diverged. `--ours`, `--theirs` and `--file <path>=<file>` settle files both sides changed; `--yes` in scripts |
| `daemon` | Run the daemon in the foreground |
| `harnesses confirm` | Let a repo that came from a clone or another Machine into the harnesses that are on |
| `harnesses rename <old> <new> [--replace]` | Rename a Harness and move its Assignment |
| `completions <shell>` | Generate shell completions |

`sk1ll <command> --help` lists every flag. `sync` exits non-zero while it leaves a conflict alone, and `sync --force` prints the recovery id it kept each overwritten edit under. `SK1LL_*` variables set to an empty value count as unset.

