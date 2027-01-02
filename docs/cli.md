# Using the CLI

## The skills repo

The repo lives in `~/.local/share/sk1ll/repo` (`$XDG_DATA_HOME/sk1ll/repo`) unless you pass `--repo` or set `SK1LL_REPO`. `sk1ll` commands run inside another skills repo use that one. A new repo starts with one commit holding its starter files, so Draft starts empty. If you then name a backup that has history of its own, the first Pull replaces that commit with the backup's history. It looks like this:

```
~/.local/share/sk1ll/repo/
  sk1ll.toml                 # import sources
  sk1ll.lock                 # pinned commit and content hash per import
  tags.toml                  # tags you gave items, by Item ID
  collections.toml           # collections of items, by Item ID
  relations.toml             # what items require and recommend, by Item ID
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
| Error | `sk1ll.toml`, `sk1ll.lock`, `tags.toml`, `collections.toml` or `relations.toml` doesn't parse, an item requires one the repo doesn't have, two items share an Item ID, an Import's files are missing, a `SKILL.md` has no frontmatter or no `description`, a Rule's frontmatter is invalid, a link leads to a file the skill doesn't have |
| Warning | Requirements go in a circle, `name` differs from the folder, a link leaves the skill's folder, a Rule links to a relative path (a Rule is placed as one file), a file is over 1 MiB, two collections have the same name |
| Possible warning | A path in code or a shell command that isn't in the skill, frontmatter that isn't strict YAML, a collection holds an Item ID no item has |

A possible warning is a guess, so read it before you act on it. What is wrong inside an Import's files is a warning at most, since the fix belongs upstream.

`lint` exits 1 if there are errors. `--strict` also fails on warnings, but never on possible ones. Links in raw HTML and paths in code blocks that aren't marked as shell are not checked. `lint` looks at the repo only, so a requirement that is off in a harness is not a finding. [`sk1ll relations`](#requirements-and-recommendations) shows those.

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

The first line under a harness says whether the item is on and whether that was set for this item, comes from its [collections](configuration.md#collections) or from a default. It names the collections, and says which setting wins if several apply. The next says where it is placed, or that it doesn't apply there, such as a rule whose `harnesses:` leaves the harness out. Each `!` is something in the way, with the command that settles it if there is one.

It reads the files as they are now and changes nothing. It only knows this Machine; the app shows what linked Machines last reported.

A `block` instructions file doesn't record which rules it holds, so for a rule that is off `explain` looks for its text, as it is now and as last committed. If it can't tell whose text the file holds, because two rules share it or a Draft edit was changed again before the next sync, it says `placement unknown` until you sync.

## Go back to an earlier assignment

sk1ll records every change of this Machine's Assignment: made here, by an edit of the file, or by a linked Machine.

```sh
sk1ll assignments history                     # newest first; filter with --origin, --harness, --item
sk1ll assignments show 41                     # what revision 41 changed
sk1ll assignments diff 38                     # from revision 38 to now
sk1ll assignments undo --dry-run              # what undoing the latest change would do
sk1ll assignments undo 41                     # take back what revision 41 changed
sk1ll assignments snapshot save work          # keep the Assignment under a name
sk1ll assignments restore work                # go back to all of it
```

`undo` leaves later changes alone. Collections' settings are in the history as toggles are; filter by one with `--item collection:<name>`. If a toggle was changed again since, `undo` says so and leaves it, unless you add `--include-changed`. `restore` replaces the whole Assignment. Both show what changes, and what the next sync places and removes, then ask. `--yes` skips the question. If the Assignment changes before you answer, nothing is written; run the command again.

An undo is a change too, so `undo` twice in a row brings the change back. After a [Harness rename](#commands), older revisions are compared and restored under the new name. The rename itself can't be undone here; rename the Harness back.

A linked Machine has a history of its own. Run the command there. The history keeps [the last 500 changes](known-limitations.md#the-assignment-history).

## Recover several entries

What one operation set aside is a group: every file of one `sk1ll restore`, or everything one pull replaced.

```bash
sk1ll recover list --groups                    # newest first
sk1ll recover list --item pdf --since 7d       # filters; these list groups too
sk1ll recover adopt --group <id> --dry-run     # where each entry would go
sk1ll recover adopt --group <id>               # the same, then asks
sk1ll recover discard --group <id>
sk1ll recover export ~/recovered --group <id>  # copy into a new directory
```

`list` filters by `--group`, `--reason`, `--item`, `--since`, `--until` and `--changed` (only entries that need your decision). `--item` also finds entries from before the item was renamed. `--sizes` adds what each entry takes on disk, and `--json` prints everything for scripts.

`adopt` and `discard` take several ids, or `--group`, which you can repeat. They show what would happen and ask; `--yes` skips the question. One id without `--dry-run` or `--yes` runs right away, as it always has.

- `adopt` never replaces Draft changes. If two of the entries go to the same place, it adopts neither, so choose one by its id. A refused entry doesn't stop the others. If something changed since the preview, nothing is adopted.
- `discard` deletes only what it listed. An entry written to in the meantime stays. If some entries may hold the only copy of a change, you have to type `delete`, or pass `--yes --include-changed`.
- `export` needs a directory that doesn't exist yet or is empty, outside the skills repo, the harnesses' directories and sk1ll's own. Only you can read it. `manifest.json` in it says what each copy is and where it was. The entries stay in recovery.

## Search and tag

`sk1ll search pull request` finds the items that have every word in their name, description, tags or text files, and prints up to three matching lines for each. It searches what [the Library's search](gui.md#search-and-filter) does, Unmanaged skills included, with the same limits. `--json` prints the matches for scripts.

`sk1ll tag pdf` lists an item's tags, `sk1ll tag pdf docs 'office files'` adds two, and `sk1ll tag pdf --remove docs,writing` removes two. `--also web,rule:style` does the same to more items in one change, or to none of them if one can't be changed. The change is in the Draft as `other:tags.toml`. See [Tags](gui.md#tags) for the rules.

## Group items into collections

A [collection](configuration.md#collections) is turned on or off in a harness as one.

```sh
sk1ll collection create Docs pdf rule:style --description 'For writing'
sk1ll collection on docs --harness claude                 # says how many items keep a toggle of their own
sk1ll collection on docs --harness claude --clear-items   # and this removes those toggles
sk1ll collection add docs web                             # on in claude too
sk1ll collection show docs
```

Give a collection's name in any case, or its ID. If two have the same name, as can happen after a merge, the command refuses and lists their IDs. Creating, editing and deleting are changes in the Draft, as `other:collections.toml`. Turning one on or off is a change of this Machine's Assignment, or with `--machine` of a linked Machine's.

## Filter and mark the Library

`sk1ll list` takes the filters of the app's Library. An item has to pass all of them.

```sh
sk1ll list --sort changed                     # last changed first
sk1ll list --type import --changed-within 7   # Imports changed in the last seven days
sk1ll list --placement unplaced               # on in a harness that doesn't have it
sk1ll list --tag docs --broken --json
```

`--placement`, `--harness`, `--favorites` and `--pinned` are about this Machine, not linked ones. `--placement` takes `unassigned`, `unplaced`, `unknown` or `placed`, as [the app's filters](gui.md#search-and-filter) explain. An item whose state isn't known is listed only by `unknown`.

The time of a change comes from the item's files while the Draft has changes to it, else from the last commit that changed it. An item without either has none: `--json` says `null`, sorting puts it last, and `--changed-within` leaves it out.

`sk1ll favorite pdf` and `sk1ll pin pdf` mark an item, `--remove` takes the mark away, and without an item they list the marked ones. `sk1ll pin pdf --before docs` changes the order of the pins. Both go by Item ID, so a renamed item keeps its marks, and so does one you delete and restore.

```sh
sk1ll searches save stale-imports --type import --placement unplaced
sk1ll searches run stale-imports
sk1ll searches                                # list them
sk1ll searches delete stale-imports
```

Saving under a name that is taken needs `--replace`. The app lists the same searches.

## Requirements and recommendations

An item can **require** another, without which it doesn't work, or **recommend** one. You declare both. sk1ll never does it for you.

```sh
sk1ll relations deploy                        # what it needs and mentions, and what needs it
sk1ll requires deploy grilling                # declare a requirement
sk1ll recommends deploy rule:style            # declare a recommendation
sk1ll requires deploy --remove grilling
sk1ll requires deploy handoff --source github:owner/repo   # one the repo doesn't have yet
sk1ll relations                               # all requirements, what is missing, and circles
```

`requires` and `recommends` list what is declared if you name no target. An item has one link to another, so recommending what it requires turns the requirement into a recommendation. Both are saved in `relations.toml` in the skills repo, never in the item's own files, so an Import stays as its source has it. The change shows in the Draft as `other:relations.toml`. Requirements stay with an item when you rename or fork it. One that names an item the repo doesn't have is met once an item of that name is there. `--source` only notes where to get it.

`sk1ll relations <item>` also lists what the item's text **mentions**, with the line: a command such as `/grilling`, "use the grilling skill", or a link to another skill's `SKILL.md`. That is a suggestion and counts for nothing until you accept it with `requires` or `recommends`. Examples in code blocks, built-in commands such as `/clear` and ordinary words that happen to be an item's name are left out. For each harness that can take the item, it says whether the item is on and what it requires but lacks there, also through other items. Use `--json` in scripts.

### Before something goes missing

`assign ... off`, `delete`, `remove` and the `collection` commands that can turn something off say which items would stay on without something they require. On a terminal they ask, otherwise they change nothing and exit 1. `--yes` goes ahead. A linked Machine's Assignment is checked against what that Machine last reported.

### Skills an Import mentions

After `sk1ll add`, the skills that the new one mentions are listed, with whether the same source has them. So are those that the mentioned skills mention in turn. On a terminal you are asked whether to import them, and then whether to declare them as required. Otherwise the commands for it are printed. To do it in one step:

```sh
sk1ll add --list <link> --path skills/deploy                          # see them first
sk1ll add <link> --path skills/deploy --with grilling,tdd --require   # import them too, and declare it
```

`--with` takes only skills that are mentioned. If a name is wrong, nothing is added. `sk1ll update` lists the skills a new version starts to mention and imports none.

## See what happened

`sk1ll activity` lists what happened on this Machine, newest first, with times in UTC. It covers commits made and received, changes to the Assignment, Imports and Harnesses, backups, links and Recovery. It works without a daemon and without a repo.

```sh
sk1ll activity --item pdf --since 7d
sk1ll activity --machine laptop --action commits_received
sk1ll activity --since 2026-12-01 --until 2026-12-24 --json
```

`--item` takes a name, `skill:<name>`, `rule:<name>`, `manifest` or an Item ID, and also finds what happened before a rename. `--machine` takes a linked Machine, or this Machine's own name for what it did alone. Give `--action` several times to allow several; `sk1ll activity --help` lists them. A date is `YYYY-MM-DD` in UTC or a span such as `90m`, `12h`, `7d` or `2w`, and `--until` includes the day it names. It shows 50 entries unless you set `--limit`.

The log stays on this Machine and holds names, not content. [ADR 0013](adr/0013-activity-is-a-machine-local-log.md) says what is in it, and [Gaps in Activity](known-limitations.md#gaps-in-activity) what it misses.
## Item history

`sk1ll history pdf` lists the commits that changed an item, newest first, through renames, merges and a fork. It names the Machine a commit came from only where the commit says so. A commit from before the item had an Item ID is matched by its path and marked. `-n` sets how many to list (50 by default, 0 for all), and `--json` prints them for scripts.

```sh
sk1ll history pdf                              # also skill:pdf, rule:style or an Item ID
sk1ll history --deleted                        # items a commit still has and the repo doesn't
sk1ll history diff pdf 1a2b3c4                 # that commit against the draft
sk1ll history diff pdf 1a2b3c4 5d6e7f8         # two commits, also across a rename
sk1ll history restore pdf 1a2b3c4 --dry-run    # what it would change
sk1ll history restore pdf 1a2b3c4              # bring that version back into the draft
sk1ll history restore old-skill 1a2b3c4 --as other-name
```

`sk1ll history restore` is not [`sk1ll restore`](#draft-and-baseline), which discards the draft. It puts an old version into the draft, asks first (`--yes` in scripts), and makes no commit. An item that still exists keeps its name. A deleted one gets its last name back, or the one you give with `--as`. The Item ID stays the same, so its Assignment and tags apply again. For an Import, its entries in `sk1ll.toml` and `sk1ll.lock` go back too, and other Imports' entries stay as they are.

If the item has draft changes, restoring refuses unless you add `--replace-draft`. What it replaces then goes to recovery, and the command prints the entry ids. It also refuses while a Pull is pending. If a file changes while it runs, the newer version stays and the command says so. The next daemon reconcile finishes an interrupted restore.

For an item that is called `diff` or `restore`, write `skill:diff`.

## Commands

| Command | What it does |
|---|---|
| `setup` | Set up this Machine step by step: a new repo, one from a Git remote or another Machine's, then harnesses and the daemon service. After `init` it skips to the harnesses |
| `init [path]` | Create a skills repo. If Git initialization fails, fix the reported error and run `init` again |
| `clone <url>` | Take the skills repo from a Git remote, which becomes this Machine's backup. See [Restore from a backup](machines.md#restore-from-a-backup) |
| `add <link>` | Import a skill (`--path`, `--name`). Use `--ref` to select a branch, tag or commit and `--list` to show candidates, sizes and warnings about scripts, executables, binaries and large files. `--with <name,...>` also imports skills it mentions, and `--require` declares them. See [Skills an Import mentions](#skills-an-import-mentions) |
| `update [name] [--force]` | Re-fetch Imports. Local edits and existing files without a lock entry require `--force`. Lists the skills a new version starts to mention |
| `update <name> --dry-run` | Preview upstream commits and changed files for one Import with a locked commit |
| `remove <name> [--force] [--yes]` | Remove an Import. `--yes` removes it even if another item requires it. Use `fork` to keep local edits, or `--force` to discard them. Removing an `imported/<name>` folder without a manifest entry also requires `--force` |
| `fork <name>` | Turn an Import into a personal skill with the same Item ID and local files. The next Daemon reconcile finishes an interrupted fork |
| `new skill\|rule <name> [--description <text>]` | Create a personal skill or rule in the draft |
| `edit <name>` | Open a personal skill or rule in `$VISUAL` or `$EDITOR` |
| `rename <item> <new-name>` | Rename a personal skill or rule in the draft. It keeps its Item ID, so its Assignment goes with it |
| `delete <item>` | Delete a personal skill or rule in the draft, after confirming. Use `--yes` in scripts. Restore can bring back the committed version. Deleting a never-committed item permanently discards its files |
| `list` | List repo content. Use `--json` to include Item IDs or `--unmanaged` to list unmanaged skills. It can filter and sort. See [Filter and mark the Library](#filter-and-mark-the-library) |
| `favorite [item...] [--remove]` | List this Machine's favorites, or change them |
| `pin [item...] [--remove\|--before <item>]` | List this Machine's pinned items in order, or change them |
| `searches [save\|run\|delete <name>]` | List, save, run or delete this Machine's saved searches |
| `repair-ids` | Give each item that shares an Item ID, or has none, a fresh one in the Draft; of items sharing one, the item that holds it in the Baseline keeps it (else the first by path) |
| `status` | Import drift, pending sync actions, linked Machines and where the backup stands |
| `sync [--dry-run] [--force]` | Write skills and instructions into harnesses |
| `lint [item...] [--strict]` | Check Skills, Imports and Rules for problems. See [Check the repo](#check-the-repo). `--json` prints the findings for scripts |
| `explain <item> [--harness <name>]` | Say why an item is or isn't in each harness, and what to do about it. See [Explain an assignment](#explain-an-assignment). `--json` prints it for scripts |
| `search <word...>` | Search names, descriptions, tags and file contents. See [Search and tag](#search-and-tag) |
| `tag <item> [tag...] [--remove <tag>] [--also <item>]` | List, add or remove the tags of one or several items, in the Draft |
| `collection list\|show` | List the collections and where they are on, or show one. `--json` prints them for scripts |
| `collection create <name> [item...] [--description <text>]` | Create a collection in the Draft |
| `collection rename\|describe\|add\|remove\|delete <collection> ...` | Change or delete a collection in the Draft. Its items stay. `add`, `remove` and `delete` ask first if that takes away what an item requires, or need `--yes`. See [Group items into collections](#group-items-into-collections) |
| `collection on\|off\|unset <collection> --harness <name>` | Turn a collection on or off in a harness, or let it decide nothing there. `--clear-items` removes its items' own toggles there, and `--machine <machine>` does it on a linked Machine. It asks, or needs `--yes`, like `assign` |
| `relations [item]` | Show what an item requires, recommends and mentions, what needs it, and where that isn't met. See [Requirements and recommendations](#requirements-and-recommendations). `--json` prints it for scripts |
| `requires\|recommends <item> [target...] [--remove <target>]` | List, add or remove what an item requires or recommends, in the Draft. `--source <link>` notes where to get a target the repo doesn't have |
| `history <item>\|--deleted\|diff\|restore` | List an item's commits or the deleted items, compare revisions, and bring one back into the draft. See [Item history](#item-history) |
| `render <harness>` | Print the instruction files a harness would receive |
| `harnesses [--all] [enable\|disable\|add\|remove]` | List the harnesses sync writes into and use `--all` to include disabled Harnesses and opt-in presets. The subcommands change `machine.toml` after previewing what stays in each Harness. `add <name> --preset <preset> --home <dir>` adds a [preset instance](configuration.md#several-config-directories-of-one-tool); `--copy-assignment-from <harness>` gives it that harness's Assignment before its first sync. `enable <name>` adds one found in the environment (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`), which `--all` lists |
| `assign <harness> skill\|rule <name> on\|off` | Toggle a local repo item for one harness. Turning off what an item that stays on requires asks first, or needs `--yes` |
| `assign <harness> --default-skills on\|off` | Set the default for skills added later (`--default-rules` for rules) |
| `assign <harness> --all on\|off` | Set every Skill, Rule and set collection, and both defaults. This includes toggles for items the repo doesn't have (yet). `off` asks or needs `--yes` as above |
| `assign <harness> --copy-from <other> [--from <machine>]` | Give the harness another harness's Assignment: both defaults, every toggle and every collection setting, replacing its own. `--from` names the linked Machine that harness is on |
| `assignments history\|show\|diff` | List the recorded changes of this Machine's Assignment, show one, or compare two points: a revision, a snapshot or `now`. `--json` prints them for scripts. See [Go back to an earlier assignment](#go-back-to-an-earlier-assignment) |
| `assignments undo [revision] [--include-changed]` | Take back one change, the latest by default. `--dry-run` only shows what it would do |
| `assignments restore <revision\|snapshot>` | Go back to a whole earlier Assignment |
| `assignments snapshot save\|list\|rename\|delete` | Keep Assignments under names. `save <name> --revision <n>` keeps an earlier one |
| `assign ... --machine <machine>` | Change a linked Machine's Assignment instead, as the desktop app's matrix does. It must be connected and [allow it](machines.md#change-another-machines-assignment) |
| `conflicts` | List harness and recovery conflicts |
| `adopt <harness> <name>` | Copy a hand edit or an unmanaged skill into the draft. A hand edit goes into the item it was placed from, found by its Item ID even if it was renamed since |
| `recover list\|adopt\|discard\|export` | Inspect content that sync or pull moved aside: each entry's id, item, harness (or `pull`), age and whether it changed. `--paths` adds where it was and where it is kept. `discard --all` deletes every entry after confirming. [Groups](#recover-several-entries) can be listed, adopted, discarded and exported. `dismiss-notes` clears the notes an [interrupted keep](known-limitations.md#an-interrupted-keep-mine) left |
| `draft`, `diff`, `commit`, `restore`, `push`, `pull` | Draft workflow, see above |
| `backup [set <url>\|remove\|mode <mode>\|auto on\|off\|check]` | Show, choose or check the Git backup. [Modes](machines.md#back-up-to-a-git-remote) are `manual`, `on-commit` and `automatic` |
| `peer [list]` | List linked Machines and those that ask to be |
| `peer add <ssh destination>`, `peer accept\|decline <machine>` | Link two Machines: ask on one, agree on the other. See [Connect two Machines](machines.md#connect-two-machines) |
| `peer check <machine or ssh destination>` | Connect and show which step fails. See [When it doesn't connect](machines.md#when-it-doesnt-connect) |
| `peer key <ssh destination>` | Set up a key there that can only be used by sk1ll. See [A dedicated key](machines.md#a-dedicated-key) |
| `peer listen [<ip address>\|--off]` | Let linked Machines connect here without SSH, stop that, or show where. See [Connect without SSH](machines.md#connect-without-ssh) |
| `peer reach <machine> <destination>...` | Set where to reach a linked Machine, the preferred first; `--none` if only it connects here. See [Several ways to one Machine](machines.md#several-ways-to-one-machine) |
| `peer tailnet` | List the Machines on your tailnet that can be linked |
| `peer remove <machine>` | End a link |
| `peer allow\|disallow <machine>` | Let a linked Machine change this one's Assignment, or stop it |
| `peer serve` | What a linked Machine runs here over SSH |
| `resolve [backup\|<machine>] [--dry-run]` | Merge a history that diverged. `--ours`, `--theirs` and `--file <path>=<file>` settle files both sides changed; `--yes` in scripts |
| `daemon` | Run the daemon in the foreground |
| `harnesses confirm` | Let a repo that came from a clone or another Machine into the harnesses that are on |
| `harnesses rename <old> <new> [--replace]` | Rename a Harness and move its Assignment |
| `config export [file] [--force]` | Write this Machine's configuration to a file, or to stdout. An existing file is replaced only with `--force`. See [Export and restore](configuration.md#export-and-restore) |
| `config restore <file> [--map FROM=TO] [--only <part>] [--dry-run] [--yes]` | Show what restoring the file (`-` for stdin) changes here, then restore it. `--only` takes `harnesses`, `assignment`, `notifications` or `library`; `--map` says where a path is on this Machine |
| `completions <shell>` | Generate shell completions |

`sk1ll <command> --help` lists every flag. `sync` exits non-zero while it leaves a conflict alone, and `sync --force` prints the recovery id it kept each overwritten edit under. `SK1LL_*` variables set to an empty value count as unset.

