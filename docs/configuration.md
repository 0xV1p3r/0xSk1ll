# Configuration

## Harnesses

A harness is an agent tool on this machine with a skills directory, a global instructions location, or both. Harnesses are machine-local and never stored in the repo. `sk1ll harnesses` lists the ones sync writes into. `sk1ll harnesses --all` also lists the ones turned off and the presets that are available but off.

sk1ll includes a built-in preset when its directory exists (an opt-in preset only once enabled, see below). A preset's paths are relative to that directory, its home: an entry's `home` moves them all (see [Several config directories of one tool](#several-config-directories-of-one-tool)).

| Preset | Detected by (home) | Skills | Instructions |
|---|---|---|---|
| `claude` | `~/.claude` | `~/.claude/skills` | `~/.claude/rules` (`rules` format) |
| `codex` | `~/.codex` | `~/.codex/skills` (copy mode) | `~/.codex/AGENTS.md` |
| `opencode` | `~/.config/opencode` | `~/.config/opencode/skill` | `~/.config/opencode/AGENTS.md` |
| `gemini` | `~/.gemini` | `~/.gemini/skills` (opt-in) | `~/.gemini/GEMINI.md` |
| `copilot` | `~/.copilot` | `~/.copilot/skills` (copy mode) | `~/.copilot/copilot-instructions.md` |
| `cursor` | `~/.cursor` | `~/.cursor/skills` (copy mode) | none (Cursor keeps user rules in its settings) |
| `amp` | `~/.config/amp` | `~/.config/amp/skills` (copy mode) | `~/.config/amp/AGENTS.md` |
| `kiro` | `~/.kiro` | `~/.kiro/skills` (copy mode) | `~/.kiro/steering` (`rules` format) |
| `cline` | `~/.cline` | `~/.cline/skills` (copy mode) | none |
| `roo` | `~/.roo` | `~/.roo/skills` | none |

### Opt-in presets

The presets added after 0.1.0 (`copilot`, `cursor`, `amp`, `kiro`, `cline` and `roo`) and gemini's skills directory are opt-in, so an upgrade never starts syncing somewhere new. An opt-in preset is synced into only while `machine.toml` enables it explicitly:

```toml
[harnesses.kiro]
enabled = true

[harnesses.gemini]
skills = "~/.gemini/skills"   # gemini's skills directory; without it gemini gets its instructions only
```

First-run setup (the GUI wizard, `sk1ll setup`, or `sk1ll init` or `sk1ll clone` on a Machine without a `machine.toml`) offers the opt-in presets it finds, and the config directories [found in the environment](#found-in-the-environment), as on and writes these lines for the ones you keep. Setup skips any candidate whose destinations overlap an enabled harness or the skills repo and reports the overlap. `sk1ll init` on a machine that already has a `machine.toml` adds nothing. Anywhere else, an opt-in preset found on the machine is listed as available: `sk1ll harnesses` mentions it on stderr, and `sk1ll harnesses --all` and Settings list it with **Turn on** (**Add Skills** for gemini's skills directory). `sk1ll harnesses enable <name>` writes the lines above after the usual preview; for gemini, it adds the skills directory unless the entry sets `skills` already (`skills = ""` keeps gemini to its instructions).

The presets of 0.1.0 (`claude`, `codex`, `opencode`, and `gemini`'s instructions) are still included whenever their directory exists.

For an opt-in preset name, an entry with either path key (`skills` or `instructions`) and neither `preset` nor `home` defines a custom harness, even with `enabled = true`. Missing keys use the custom harness defaults. An entry with no path keys and `enabled = true` activates the preset. To switch a custom harness back to the preset, remove the entry and enable the preset. Changing the paths of an enabled opt-in preset writes `preset = "<name>"` next to them, so the entry stays the preset and its other settings keep following the preset's defaults.

Presets use copy mode where the tool's documentation doesn't say it follows skill symlinks. If you set `COPILOT_HOME`, sk1ll offers that directory as a Copilot instance ([found in the environment](#found-in-the-environment)); to move the `copilot` preset there instead, set its entry's `home`. A Kiro steering file without front matter is always included. The Kiro CLI may load only files marked `inclusion: always`.

Several tools also read other tools' directories. Cursor reads `~/.claude/skills` and `~/.codex/skills`, Amp and Copilot read `~/.claude/skills`, and most of them read the shared `~/.agents/skills`. With both harnesses on, such a tool sees a skill twice. Turn one harness off, or narrow its assignment.

### Several config directories of one tool

Some tools can run with another config directory, for a second account say: Claude Code with `CLAUDE_CONFIG_DIR=~/.claude_2`, Codex with `CODEX_HOME`, Copilot with `COPILOT_HOME`. Each directory is a harness of its own, a **preset instance**: an entry with `preset` names the preset and `home` the directory.

```toml
[harnesses.claude_2]   # the account started with CLAUDE_CONFIG_DIR=~/.claude_2
preset = "claude"
home = "~/.claude_2"
```

```sh
sk1ll harnesses add claude_2 --preset claude --home ~/.claude_2
```

`claude_2` then gets what the `claude` preset gets, under `~/.claude_2`: skills in `~/.claude_2/skills`, rules in `~/.claude_2/rules` (`rules` format), symlinked. The paths aren't written into `machine.toml`, so a change to the preset's defaults reaches the instance too. A new instance starts from the preset as this machine has it. Its `mode` is inherited, and so is each path inside the preset's home: if `[harnesses.claude]` sets `skills = "~/.claude/team-skills"`, the instance gets `~/.claude_2/team-skills` (written as its `skills`). Inside is decided where the paths lead, so `~/.claude` and `/home/alice/.claude/team-skills` spell one home. Instructions inside the preset's home keep their `instructions_format`. A path outside the preset's home, or none, falls back to the preset's own layout under the instance's home, with the preset's defaults for it, including the format: with `instructions = "/opt/team/CLAUDE.md"` and `instructions_format = "block"` on `claude`, the instance still gets `~/.claude_2/rules` in the `rules` format. Keys the entry sets override the preset's as for a preset itself (`mode = "copy"`, `instructions = ""`). An instance is synced into because its entry exists, also for an opt-in preset; `enabled = false` turns it off. An instance of `gemini` includes gemini's skills directory, since its entry is explicit; `skills = ""` keeps it to its instructions. `home` without `preset` on an entry named after a preset moves that preset itself, e.g. `[harnesses.claude] home = "~/.config/claude"`.

The harness's **kind** is the preset it is, or is an instance of. A Rule with `harnesses: [claude]` reaches every harness named or of kind `claude`, so both `claude` and `claude_2`; `harnesses: [claude_2]` reaches only the instance. Renaming a preset or an instance keeps its kind: the renamed entry is written as an instance (`preset = "claude"`, and `home` if it isn't the preset's).

`home` follows the path rules below. `preset` must name a built-in preset, and on an entry named after a preset it can only be that preset; a custom harness can't have `home`. Unlike the other paths, `home` is checked when `machine.toml` is read: an empty, relative or `..` home is an error, because every path of the harness comes from it. Two instances can't share a directory, nor share one with the preset: their locations overlap. That includes a preset that isn't installed yet but would be detected once its directory exists, since the instance's first sync creates it. If an entry written by hand roots an instance in a preset's home anyway, the preset (found only by its directory) yields to the instance and isn't synced into.

#### Found in the environment

The `sk1ll` command and the app read `CLAUDE_CONFIG_DIR` (for `claude`), `CODEX_HOME` (`codex`) and `COPILOT_HOME` (`copilot`) from their own environment and pass them to the daemon (or the engine a command runs), which works out the candidates. A `~` in a value is the command's or the app's home, which they expand before sending; the daemon ignores a value that isn't then an absolute path without `..`, and writes the directory as that absolute path, also inside its own home: a `~/` would follow the home of whichever daemon reads `machine.toml` later. Only a `~/` you type yourself (`sk1ll harnesses add --home`, the app's **Config folder** field) is kept as `~/`, meaning the daemon's home. The daemon doesn't read them from its own environment: as a user service it rarely has your shell's variables. A variable naming a directory that is not the preset's own home, nor the `home` of a harness that is on or in `machine.toml`, is a candidate instance. Its name is the directory's, without leading dots, lowercased, with other characters than letters, digits, `-` and `_` as `-`, at most 64 (`~/.claude_2` is `claude_2`, `~/.Claude Work` is `claude-work`). If that is empty, a preset's name or taken, it is `<preset>-2`, `<preset>-3` and so on. The same rule suggests the name of a folder you add in Settings with **Add another config folder**.

- First-run setup (as for [opt-in presets](#opt-in-presets)) offers each candidate as on and writes `preset` and `home` for the ones you keep. A candidate is shown with what it overlaps and isn't offered when it overlaps what a change can't: a harness that is on, a built-in preset that comes on by itself once its directory exists, the skills repo, or a candidate offered before it. Only the ones you kept are added, as they were shown: one that wasn't offered stays out even if a later choice (turning off what it overlapped) makes it eligible. Only the kept ones are checked against each other, so one you declined never makes one you kept overlap it. One that setup can't add after all (it now overlaps a harness you turned on, it is found in another directory, or its name was taken meanwhile) is reported with why, and the others are still added. While a Harness rename is pending, nothing is added: finish the rename first. `sk1ll init` and `sk1ll clone`, which ask nothing, add every candidate that overlaps nothing. `sk1ll setup` on an existing repo asks too, with the answer off by default.
- Anywhere else a candidate is only listed: `sk1ll harnesses` mentions it on stderr, and `sk1ll harnesses --all` and Settings → Harnesses list it, with **Turn on** in Settings. `sk1ll harnesses enable <name>` (or **Turn on**) adds it, as `sk1ll harnesses add <name> --preset <preset> --home <dir>` would, after the usual preview.

```sh
CLAUDE_CONFIG_DIR=~/.claude_2 sk1ll harnesses --all   # lists claude_2 as found
CLAUDE_CONFIG_DIR=~/.claude_2 sk1ll harnesses enable claude_2
```

The app sees the environment it was started with, which for a desktop launcher is the session's, not your shell's. sk1ll never globs for directories such as `~/.claude*`: add any other directory with `sk1ll harnesses add`.

A new instance starts as any new Harness does, with everything on. To start it with what the preset's Harness has instead, copy that Assignment as you add it:

```sh
sk1ll harnesses add claude_2 --preset claude --home ~/.claude_2 --copy-assignment-from claude
```

The preview says so, and its sync plan already uses the copy. `claude_2` gets `claude`'s Assignment, both defaults and every toggle, before `machine.toml` changes, so the first sync places what `claude` has on and nothing else. Only a Harness that isn't synced into yet (a new one, or one that is off) takes a copy with its change: the copy would otherwise sync at its old paths first. To change a Harness that is on, make the change, then copy with `sk1ll assign`. If the copy fails, `machine.toml` stays as it was. If `machine.toml` changed since the preview, the copy stands and the error says so: preview again. To copy again later, or onto a Harness that exists, run `sk1ll assign claude_2 --copy-from claude`. In Settings, **Add another config folder** on a preset's row does the same, copying by default when the preset is on.

## machine.toml

`~/.config/sk1ll/machine.toml` adjusts the presets and adds harnesses. Override its location with `--machine-config` or `SK1LL_MACHINE_CONFIG`.

An entry named after a preset from 0.1.0 changes only the keys it sets, and includes the preset even when its directory wasn't detected. Any other name adds a new harness.

```toml
id = "workstation"   # machine identity; default: the hostname

[harnesses.claude]
mode = "copy"        # place skills as marked copies instead of symlinks

[harnesses.gemini]
enabled = false      # don't sync into a detected preset

[harnesses.codex]
instructions = ""    # an empty string clears a preset's path

[harnesses.agents]   # a custom harness: the directory several tools share
skills = "~/.agents/skills"
mode = "copy"
```

A custom harness name uses lowercase letters, digits, `-` and `_`. Paths are absolute or start with `~/`, contain no `..`, and aren't the home directory or `/`, however a symlink spells them. Each location is compared where it resolves: no location may be inside another or equal to it, in the same harness or across harnesses, and none overlaps the skills repo. sk1ll checks this whenever a change turns a harness on (enable, add, edit, or resetting a preset). Turning a harness off or removing it is always allowed, so a bad entry can still be fixed.

### Desktop notifications

The Daemon shows desktop notifications when a newer commit leaves the Machine
Blocked, histories diverge, Conflicts increase, or Import checks report new
failures. The Daemon runs independently of the desktop app.
Repeated alerts of the same kind wait ten minutes unless the affected list
grows. The Daemon keeps notification history next to its state file.

Desktop notifications are enabled by default. To turn them off in
`machine.toml`, set:

```toml
[notifications]
enabled = false
```

Set `SK1LL_NOTIFICATIONS=0` in the Daemon's environment to disable alerts on
headless Machines or in CI. Install `notify-send` and run the Daemon
in a user session with a desktop notification service.

### Paths with `..`

sk1ll refuses a path with `..` when a change turns a harness on, because after a symlink `..` means the target's parent, not the parent as written. An entry written before keeps working until you change it. To change it, use the destination the path resolves to in the filesystem: `realpath -m <path>` prints it. For example, if `~/tools` is a symlink to `/opt/tools`, `~/tools/../agents/skills` resolves to `/opt/agents/skills`, not `~/agents/skills`. Write that resolved path in `machine.toml`, or pass it to `sk1ll harnesses add <name> --skills /opt/agents/skills`.

## Changing harnesses

Change harnesses at any time in Settings, or with `sk1ll harnesses`:

```sh
sk1ll harnesses --all                             # also turned-off harnesses and available presets
sk1ll harnesses disable gemini                    # stop syncing into it
sk1ll harnesses disable gemini --take-out         # take out what sk1ll placed there first, then stop
sk1ll harnesses enable gemini                     # sync into it again
sk1ll harnesses add agents --skills ~/.agents/skills --mode copy
sk1ll harnesses add codex --instructions ''       # adjust a preset; options left out keep their value
sk1ll harnesses add claude_2 --preset claude --home ~/.claude_2   # a second Claude Code config directory
sk1ll harnesses remove agents                     # drop the entry; a preset goes back to its defaults
sk1ll harnesses rename agents team-agents         # rename a custom harness and move its Assignment
```

Each change edits `machine.toml` in place, so comments and layout survive. Setting a value back to the preset's removes the override; a harness that was synced into stays on (with `enabled = true` if nothing else would keep it). Before writing, sk1ll shows two lists:

- **Already placed.** What sync put where the change stops syncing: a turned-off or removed harness, or a path the harness no longer uses. A change on its own never removes anything: these items stay where they are, and sk1ll stops managing them. Copies edited by hand are marked.
- **Then sync.** What the changed harness receives next.

To take placed content out, add `--take-out` to `disable` or `remove`. The preview lists what is taken out, and the confirmation and `--yes` work as for any change. sk1ll then turns the harness's items off (every skill and rule, and both defaults, as `sk1ll assign <harness> --all off` does), and the sync that follows removes what it placed with all its checks: each removal goes through the recovery area, and a hand-edited copy stays. Only if nothing managed is left in the harness does it change `machine.toml`, after checking that it hasn't changed since the preview. Otherwise it reports what failed and what is still placed and leaves `machine.toml` as it is. The items stay off, so running the same command again finishes the job.

```sh
sk1ll harnesses disable kiro --take-out   # nothing is left behind
```

Harness-wide changes set both defaults and every stored toggle. Items without a toggle inherit the resulting default.

In Settings, the preview of a disable or remove that would leave content behind offers **Remove files and turn off** (or **Remove files and remove Harness**), which does the same, and **Keep files and turn off**.

The change is then applied and the harnesses synced. It goes through the daemon when one manages the repo, else through the engine the command runs. The CLI asks for confirmation on a terminal. Pass `--yes` in scripts. Turning a Harness back on restores its toggles. Renaming a Harness moves both defaults and its toggles to the new name. Renaming a preset disables the original preset and makes the new Harness an instance of it with the same settings, so it keeps its kind.

A Harness rename records an intent before changing `machine.toml`. If the command stops part-way, the next sync finishes the rename. You can also repeat the same rename. Use `--replace` if the destination already has an Assignment you want to replace. The command lists Rules that still name the old Harness in `harnesses:`, unless they name its kind too. Update those Rules separately to route them to the new Harness.

Apply checks that `machine.toml` still matches the file, bytes and permissions seen at preview. If the check fails, preview again before applying. **Open configuration** in Settings works even if the file contains invalid TOML. If the file is missing, it creates it with mode 0600. sk1ll writes the new text to a temporary file only it created, next to the file (a symlinked `machine.toml` stays a link, and its target gets the new text), with the file's permissions (0600 for a new file) and, where allowed, its owner and group, then renames it into place. ACLs and extended attributes are not kept. A save that lands in the instant between that last check and the rename is lost; see [Known limitations](known-limitations.md).

If the sync after the change can't place something, the change itself still stands. The CLI lists each failure and exits nonzero, and Settings lists them before closing.

An edit to `machine.toml` by hand has the same effect on sync, without the preview. Content in a dropped location just stays there.

## Export and restore

You can save how this Machine is configured to a file, and restore it here later or on another Machine:

```sh
sk1ll config export laptop.toml             # readable only by you; --force replaces an existing file
sk1ll config restore laptop.toml --dry-run  # what it would change here
sk1ll config restore laptop.toml            # the same, then asks
sk1ll config restore laptop.toml --only harnesses,assignment,library --map /mnt/data=~/data
```

In the app, use **Export configuration** and **Restore configuration…** in Settings.

### The file

```toml
kind = "sk1ll-machine-configuration"
version = 1

# On because their directory was found. Restoring doesn't turn them on.
detected = ["codex"]

[harnesses.claude_2]
preset = "claude"
home = "~/.claude_2"

[notifications]
enabled = true

[assignment]
new_harnesses_default = true

[assignment.harnesses.claude_2]
new_skills_default = true
new_rules_default = true
skills = [
  { name = "pdf", id = "01JX4M0V6Q8Z2N5T7R9W3Y1K4P", enabled = false },
]

[library]
favorites = [
  { name = "pdf", id = "01JX4M0V6Q8Z2N5T7R9W3Y1K4P" },
]
pins = []

[[library.searches]]
name = "Recent imports"
search = ""
filters = { type = "import", changed_days = 7 }

[app]
theme = "dark"
sidebar = true
editor = "zed"
check_updates = true
```

- `[harnesses]` has the entries of `machine.toml` as you set them, with the same keys.
- `[assignment]` has both defaults and every toggle of each Harness, by Item ID, and the [collections](#collections) that are on or off there, by their IDs. What a collection holds is in the skills repo, not here. A `name` is there for you to read, and restoring ignores it.
- `[library]` has this Machine's favorites, pins and saved searches, by Item ID. A `name` is only for you to read here too.
- `[app]` has the app's theme, sidebar, preferred editor and whether it looks for updates at startup. Only the app writes and restores this part. `sk1ll config export` leaves it out, and `sk1ll config restore` says that it skipped it.

A part that is missing is left alone. The file can be 4 MiB at most. A file with a newer `version` is refused, and so is one with a key sk1ll doesn't know.

Paths inside your home folder are written as `~/…`. Any other path is written as it is, with a warning, since it may not exist on another Machine.

### What is left out

| Left out | Why |
|---|---|
| Credentials, SSH keys | sk1ll never puts a secret in a file meant to be copied |
| The Machine's name and identity | Two Machines with one identity would be taken for the same one |
| Linked Machines, and what they may manage | Trust is between two Machines. Link the new one itself |
| The backup's URL and its automatic setting | A URL can hold a token, and a second Machine shouldn't start pushing because of a file |
| The repo's path, and its content | `sk1ll clone` or a link brings the skills repo |
| History, activity, recovered content | They are records of what happened on one Machine |
| Window size, dismissed notices | Not worth keeping |

### What restoring does

The Machine needs a skills repo first. The preview lists what changes for each Harness, the Assignment, notifications, the Library's marks and the app, what sync would then place, and what stays behind in a Harness that is no longer synced. If anything it was based on changes before you confirm, restoring is refused and you preview again.

- An entry in the file replaces the whole entry of that name in `machine.toml`. Comments and other keys there stay.
- A Harness that is here but not in the file is left alone, with its Assignment.
- The preview names the collections that come on or go off in each Harness, and the items that change with them by what those collections hold here.
- Toggles for items and collections this repo doesn't have are kept, listed, and apply once the item or collection arrives.
- Favorites and pins are added to yours, new pins after the ones you have, and nothing is removed. A saved search in the file replaces yours of the same name. Marks of items this repo doesn't have are kept until it does.
- A path that is outside your home folder or doesn't exist here is listed. Map it with `--map FROM=TO` or in the dialog. The longest matching `FROM` applies. A missing folder isn't an error: sync creates it when it first needs it.
- A Harness that can't be restored, because its folder overlaps another's for example, stops the whole restore until you map its path or leave Harnesses out.
- Nothing a Harness holds is removed or replaced other than by the usual sync, which keeps [recovered copies](#conflicts-and-adopt).

On a Machine whose Harnesses you haven't confirmed yet, restoring changes the configuration, but nothing is placed until you confirm them. While a Harness rename is unfinished, both export and restore are refused.

Before it writes `machine.toml`, sk1ll copies it to `machine-before-restore.toml` beside the state file. It keeps one such copy, of the last restore. If a restore stops half-way, some Harnesses may be off and the copy is called `machine-before-restore.pending.toml`. Restore the same file again to finish. [ADR 0015](adr/0015-machine-configuration-is-a-portable-file.md) has the order of the writes.

## Rules

A Rule's `id:` frontmatter is its Item ID. The daemon or a mutating command
writes one if the Rule was created by hand. The write appears in the Draft.
A read-only sync preview uses the Harness default for a Rule with an
unassigned ID. Rendering strips `id:` and `harnesses:` from Harness files.

Each `instructions/<name>.md` file is one rule. Frontmatter is optional:

```markdown
---
description: Git conventions
harnesses: [claude]   # render only into these harnesses; default: all
---
For commits, use Conventional Commits.
```

`harnesses:` narrows a rule further on top of assignment. Each entry names a harness or a kind: `claude` reaches the `claude` preset and every instance of it. The older `targets:` key still works as a deprecated alias.

## Instruction formats

Harnesses don't share one global `AGENTS.md`, so each harness sets an `instructions_format`:

| Format | What sync writes | Used by |
|---|---|---|
| `block` (default) | One marked block inside a single file. Sync leaves the rest of the file alone and follows symlinks, so dotfile-managed files keep working. | `~/.codex/AGENTS.md`, `~/.config/opencode/AGENTS.md`, `~/.gemini/GEMINI.md` |
| `rules` | One copied file per rule, listed in a hidden `.sk1ll-state/index.json` index | `~/.claude/rules/`, which Claude Code loads for every project |

The `rules` format keeps each Rule's frontmatter except for `id:` and `harnesses:`, so Claude's `paths:` key still scopes a rule to matching files. It copies instead of symlinking because Claude Code skips symlinked rule files in some sessions (Cowork). Sync never touches rule files you wrote yourself and reports a name clash as a conflict.

With every rule turned off for a `block` harness, sync takes its block out. If sync created the file and it still holds exactly what sync last wrote, so nothing but whitespace is left, sync removes the file too, into the recovery area like every other removal. A file that was there before sync first wrote to it, or that anyone else has written to since, is never removed: sync only takes its block out.

`sk1ll render <harness>` prints what a harness would receive.

## Conflicts and adopt

Sync records the hashes of copied skills and rule files in `.sk1ll-state/index.json` in their respective directories. A block's hash is in its opening marker. When harness content differs from its recorded hash, sync reports a conflict and leaves the edit in place. You can resolve it in either of these ways.

- `sk1ll adopt <harness> <name>` copies the edited skill or rule file back into the repo as a draft change and restores the rule's `harnesses:` key. Use `skill:<name>` or `rule:<name>` to specify which conflict to adopt when a skill and rule share the name in that harness. The repo version it replaces goes to recovery under the harness name `repo`, like content sync replaces; unless it was exactly the committed version, it holds a Draft edit and stays there, changed, until you adopt or discard it.
- `sk1ll sync --force` overwrites the edit. The edited copy, or the edited skill link, goes to recovery, marked overwritten in `sk1ll recover list`. It stays there until you adopt or discard it, but the Machine is no longer a Conflict because of it.

Adopt copies a skill without its `.git` directories. sk1ll then owns only what it copied, so a harness copy that has a `.git` stays a conflict. A forced sync keeps that copy in recovery until you discard it. The same applies to a repo version with a `.git`, and `sk1ll recover adopt` keeps an entry whose `.git` it did not copy.

A `block` mixes several rules, so it can't be adopted. Move that edit into `instructions/` by hand.

`adopt` also takes an unmanaged skill, one that sits in a harness's skills directory without sk1ll tracking it. sk1ll copies it to `personal/<name>/` as a draft. Identical copies in other harnesses are adopted at the same time and explicitly enabled there. Copies with different content stay unmanaged. Sync moves the original copies into recovery (see [known limitations](known-limitations.md)), and other harnesses follow their default for new skills.

`adopt` refuses a name that already exists in the repo. The exception is an identical personal copy, so you can retry an interrupted adopt. The [Skills API](skills-api.md#adopt-and-fork) describes the exact sequence.

## Assignment

Assignment decides which skills and rules each harness gets. Everything starts enabled, also in a harness you enable later. A repo that came from a clone or another Machine places nothing until you have reviewed which harnesses are on (`sk1ll harnesses confirm`, `sk1ll setup` or the app).

```sh
sk1ll assign claude skill pdf off           # one toggle
sk1ll assign codex --default-skills off     # default for new skills
sk1ll assign codex --default-rules on       # default for new rules
```

Changing a default first records the current value of every existing item that follows it as an explicit toggle, so existing items keep their state. An item that follows a collection gets no toggle and goes on following it.

Turning off something that an item still on there [requires](cli.md#requirements-and-recommendations) asks first. Scripts need `--yes`.

`sk1ll assign <harness> --copy-from <other>` gives a Harness exactly what another Harness of the same Machine has: both defaults, every explicit toggle and every collection setting, replacing its own, without recording anything for items that follow a default. Add `--from <machine>` to copy a linked Machine's Harness, and `--machine <machine>` to change one there. `sk1ll harnesses add --copy-assignment-from` does it for a Harness as it is added (see [Several config directories of one tool](#several-config-directories-of-one-tool)).

Item toggles use Item IDs. `sk1ll assign` resolves the name in the local repo and fails if there is no such item. A rename preserves the Item ID and keeps the Assignment on every Machine. Deleting an item and creating it again gives it a new ID, so it follows the defaults. That holds for an item re-created by hand too: Item IDs are never derived from names, so the Daemon or the next mutating command writes it a fresh one. Until an item has an Item ID it has no toggle and follows the defaults. Changing a default records every item's value by Item ID, so it is refused while a pending Pull leaves an item without one.

An `assignment.json` file has this shape. The keys under `skills` and `rules` are Item IDs, and those under `collections`, which may be missing, are collection IDs. Imports use the `skills` map. `new_harnesses_default` is what a harness without an entry gets: everything enabled (`true`, the default when it's missing) or everything off (`false`).

```json
{
  "harnesses": {
    "claude": {
      "new_skills_default": true,
      "new_rules_default": false,
      "skills": { "01KAC9SRJZ9Z5SSWRBQE76YS69": false },
      "rules": {},
      "collections": { "01KACB2D8YV0M6T3QJ5N7RXW4E": true }
    }
  },
  "new_harnesses_default": true
}
```

The file is `~/.local/state/sk1ll/assignment.json` (override with `--assignment` or `SK1LL_ASSIGNMENT`). It never enters the repo, and this Machine is the only one that decides it ([ADR 0004](adr/0004-assignment-is-machine-local.md)). The daemon watches it and applies hand edits as well as changes from the app and the CLI. A toggle whose Item ID no item has is inert and stays, so an item that comes back finds its toggle again. The app's Assignment matrix offers Undo for the latest change while the Assignment is still what that change left. Linked Machines can see the Assignment, and change it only [if you let them](machines.md#change-another-machines-assignment).

### Collections

A collection is a named group of Skills, Imports and Rules that you turn on or off in a Harness as one.

```sh
sk1ll collection create 'Rust development' clippy cargo-audit rule:rust-style
sk1ll collection on 'Rust development' --harness claude
sk1ll collection add 'Rust development' miri      # on in claude too, from now on
```

What it holds is in `collections.toml` in the skills repo, by Item ID. An edit is a Draft change, `other:collections.toml`; commit it to share it with linked Machines. Where it is on is in this Machine's Assignment and is never shared.

In each Harness, the first of these that applies decides whether an item is on:

1. The item's own toggle.
2. The collections it is in that are on or off there. If they disagree, on wins.
3. The Harness's default.

So an item with a toggle of its own doesn't follow its collections. `sk1ll collection on` and `off` say how many such items there are, and `--clear-items` removes those toggles in the same change. `sk1ll collection unset` lets a collection decide nothing in a Harness any more, which is how a new one starts.

A commit from another Machine that adds an item to a collection turns that item on wherever the collection is on here. Renaming or forking an item keeps it in its collections. A deleted item is a member again once you restore it, and a deleted collection is on where it was once you restore `other:collections.toml`.

If `collections.toml` can't be read, a Machine that has a collection on or off doesn't sync until it can be. `sk1ll lint` says what is wrong with it. [ADR 0018](adr/0018-collections-are-shared-their-activation-is-not.md) has the reasons.

## Backup

Use `sk1ll backup mode manual`, `on-commit` or `automatic` to set both flags together. Both default to false (Manual). If both are true in a hand-edited file, On commit takes precedence.

```toml
[backup]
automatic = false  # background pushes with retries
on_commit = true   # one attempt after committing a Draft
```

The backup itself is the skills repo's `origin` remote. See [Back up to a Git remote](machines.md#back-up-to-a-git-remote).

## Favorites, pins and saved searches

This Machine's favorites, pins and saved searches are in `library.json`, in the same directory as `assignment.json`. They never enter the repo ([ADR 0020](adr/0020-library-marks-are-machine-local.md)). Change them in the app's Library or with `sk1ll favorite`, `sk1ll pin` and `sk1ll searches`, not in the file. If sk1ll can't read the file, the Library goes on without them, and the next change moves it to `library.json.unreadable` first.
