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

First-run setup (the GUI wizard, `sk1ll setup`, joining a fleet without a repo, or `sk1ll init` on a machine without a `machine.toml`) offers the opt-in presets it finds, and the config directories [found in the environment](#found-in-the-environment), as on and writes these lines for the ones you keep. Setup skips any candidate whose destinations overlap an enabled harness or the skills repo and reports the overlap. `sk1ll init` on a machine that already has a `machine.toml` adds nothing. Anywhere else, an opt-in preset found on the machine is listed as available: `sk1ll harnesses` mentions it on stderr, and `sk1ll harnesses --all` and Settings list it with **Enable**. `sk1ll harnesses enable <name>` writes the lines above after the usual preview; for gemini, it adds the skills directory unless the entry sets `skills` already (`skills = ""` keeps gemini to its instructions).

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

- First-run setup (as for [opt-in presets](#opt-in-presets)) offers each candidate as on and writes `preset` and `home` for the ones you keep. A candidate is shown with what it overlaps and isn't offered when it overlaps what a change can't: a harness that is on, a built-in preset that comes on by itself once its directory exists, the skills repo, or a candidate offered before it. Only the ones you kept are added, as they were shown: one that wasn't offered stays out even if a later choice (turning off what it overlapped) makes it eligible. Only the kept ones are checked against each other, so one you declined never makes one you kept overlap it. One that setup can't add after all (it now overlaps a harness you turned on, it is found in another directory, or its name was taken meanwhile) is reported with why, and the others are still added. While a Harness rename is pending, nothing is added: finish the rename first. `sk1ll init` and `sk1ll join`, which ask nothing, add every candidate that overlaps nothing. `sk1ll setup` on an existing repo asks too, with the answer off by default.
- Anywhere else a candidate is only listed: `sk1ll harnesses` mentions it on stderr, and `sk1ll harnesses --all` and Settings → Harnesses list it, with **Enable** in Settings. `sk1ll harnesses enable <name>` (or **Enable**) adds it, as `sk1ll harnesses add <name> --preset <preset> --home <dir>` would, after the usual preview.

```sh
CLAUDE_CONFIG_DIR=~/.claude_2 sk1ll harnesses --all   # lists claude_2 as found
CLAUDE_CONFIG_DIR=~/.claude_2 sk1ll harnesses enable claude_2
```

The app sees the environment it was started with, which for a desktop launcher is the session's, not your shell's. sk1ll never globs for directories such as `~/.claude*`: add any other directory with `sk1ll harnesses add`.

A new instance starts as any new Harness does: everything off on a joined Machine. To start it with what the preset's Harness has, copy that Assignment as you add it:

```sh
sk1ll harnesses add claude_2 --preset claude --home ~/.claude_2 --copy-assignment-from claude
```

The preview says so, and its sync plan already uses the copy. `claude_2` gets `claude`'s Assignment, both defaults and every toggle, before `machine.toml` changes, so the first sync places what `claude` has on and nothing else. A Harness that `claude` copies from but that is off, and so was never reported to the Server, copies as everything off, in the preview too. Only a Harness that isn't synced into yet (a new one, or one that is off) takes a copy with its change: the copy would otherwise sync at its old paths first. To change a Harness that is on, make the change, then copy with `sk1ll assign`. On a joined Machine the copy is made at the Server, which needs a connection; offline the change is refused, so add the Harness without the flag and copy later. If the copy fails, `machine.toml` stays as it was. `machine.toml` also stays as it was if this Machine can't store the copy the Server confirmed, since the first sync would then plan without it: the error says the Server kept it. If `machine.toml` changed since the preview, the copy stands and the error says so: preview again. To copy again later, or onto a Harness that exists, run `sk1ll assign claude_2 --copy-from claude`. In Settings, **Add another config folder** on a preset's row does the same, copying by default when the preset is on.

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

The Daemon shows desktop notifications when a pull becomes Blocked, Conflicts
increase, the Machine is revoked, authentication is rejected for two minutes,
or Import checks report new failures. The Daemon runs independently of the desktop app.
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

In Settings, the preview of a disable or remove that would leave content behind offers **Take out and turn off** (or **Take out and remove**), which does the same, and **Leave in place**. A joined machine writes the Assignment to the Server first.

The change is then applied and the harnesses synced. It goes through the daemon when one manages the repo, else through the engine the command runs. The CLI asks for confirmation on a terminal. Pass `--yes` in scripts. Turning a Harness back on restores its toggles. Renaming a Harness moves both defaults and its toggles to the new name. Renaming a preset disables the original preset and makes the new Harness an instance of it with the same settings, so it keeps its kind. A joined machine reports its new set of harnesses to the server with its next status.

A Harness rename records an intent before changing `machine.toml`. If the command loses its connection, the Daemon retries the move before reporting its Harnesses. You can also repeat the same rename. In standalone mode, the next sync finishes a pending rename using the local Assignment. Use `--replace` if the destination already has an Assignment you want to replace. The command lists Rules that still name the old Harness in `harnesses:`, unless they name its kind too. Update those Rules separately to route them to the new Harness.

Apply checks that `machine.toml` still matches the file, bytes and permissions seen at preview. If the check fails, preview again before applying. **Open configuration** in Settings works even if the file contains invalid TOML. If the file is missing, it creates it with mode 0600. sk1ll writes the new text to a temporary file only it created, next to the file (a symlinked `machine.toml` stays a link, and its target gets the new text), with the file's permissions (0600 for a new file) and, where allowed, its owner and group, then renames it into place. ACLs and extended attributes are not kept. A save that lands in the instant between that last check and the rename is lost; see [Known limitations](known-limitations.md).

If the sync after the change can't place something, the change itself still stands. The CLI lists each failure and exits nonzero, and Settings lists them before closing.

An edit to `machine.toml` by hand has the same effect on sync, without the preview. Content in a dropped location just stays there.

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

`adopt` refuses a name that already exists in the repo. The exception is an identical personal copy, so you can retry an interrupted adopt. On a joined machine, adopt needs a running daemon connected to the server. The [Skills API](skills-api.md#adopt-and-fork) describes the exact sequence.

## Assignment

Assignment decides which skills and rules each harness gets. Standalone items start enabled. A joined Machine without a copied Assignment starts with both defaults off. A harness you enable later starts the same way: everything enabled on a standalone Machine, everything off on a joined one, where the server gives it an all-off column. A joined Machine places nothing in it until you turn its items on.

```sh
sk1ll assign claude skill pdf off           # one toggle
sk1ll assign codex --default-skills off     # default for new skills
sk1ll assign codex --default-rules on       # default for new rules
```

Changing a default first records every existing item's current value as an explicit toggle, so existing items keep their state.

`sk1ll assign <harness> --copy-from <other>` gives a Harness exactly what another Harness of the same Machine has: both defaults and every explicit toggle, replacing its own, without recording anything for items that follow a default. Add `--machine <id>` for another fleet Machine's Harnesses. `sk1ll harnesses add --copy-assignment-from` does it for a Harness as it is added (see [Several config directories of one tool](#several-config-directories-of-one-tool)). To copy between Machines, use `sk1ll fleet copy-assignment`.

Item toggles use Item IDs. `sk1ll assign` resolves the name in the local repo and fails if there is no such item. A rename preserves the Item ID and keeps the Assignment across the Fleet. Deleting an item and creating it again gives it a new ID, so it follows the defaults. That holds for an item re-created by hand too: Item IDs are never derived from names, so the Daemon or the next mutating command writes it a fresh one. Until an item has an Item ID it has no toggle and follows the defaults. Changing a default records every item's value by Item ID, so it is refused while a pending Pull leaves an item without one.

An `assignment.json` file has this shape. The keys under `skills` and `rules` are Item IDs. Imports use the `skills` map. `new_harnesses_default` is what a harness without an entry gets: everything enabled (`true`, the default when it's missing) or everything off (`false`, as on every joined Machine).

```json
{
  "harnesses": {
    "claude": {
      "new_skills_default": true,
      "new_rules_default": false,
      "skills": { "01KAC9SRJZ9Z5SSWRBQE76YS69": false },
      "rules": {}
    }
  },
  "new_harnesses_default": true
}
```

A standalone machine keeps assignment in `~/.local/state/sk1ll/assignment.json` (override with `--assignment` or `SK1LL_ASSIGNMENT`). The daemon watches this file and applies changes from either the GUI or CLI. Standalone Machines have no Assignment log. The desktop Assignment matrix offers revision-guarded Undo for bulk changes. [ADR 0004](adr/0004-standalone-assignment-is-machine-local.md) records this choice. A joined machine sends every change to the server, which keeps a log with per-entry undo. [ADR 0001](adr/0001-assignment-is-server-state.md) explains why assignment isn't stored in the repo.

Join codes expire after `SK1LL_SERVER_JOIN_CODE_TTL` (default `24h`), using the server duration syntax.
