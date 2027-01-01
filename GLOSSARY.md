# 0xSk1ll

Manages agent skills and instructions in one git repo and keeps every harness in step with it, on one machine or on several linked ones.

## Content

**Skill**:
A `SKILL.md` folder, either personal or imported.

**Import**:
A skill vendored from an external git source and pinned to a commit; updated from its source rather than edited (fork it to edit).
_Avoid_: Dependency, package, remote skill

**Unmanaged skill**:
A skill in a harness's skills directory that sk1ll did not put there and does not track; it is not in the repo.
_Avoid_: Installed skill, stray, foreign skill

**Rule**:
One instruction file ("for X do Y"), kept in `instructions/`. A harness's **instructions** are all its enabled rules rendered together (into a block or as rule files).
_Avoid_: Fragment, instruction (when meaning a single file)

**Item ID**:
The stable identifier of a personal skill, Rule or Import, always explicit: it is never derived from the item's name. Assignment toggles follow it through renames. sk1ll writes a fresh one, as a Draft change, to an item that lacks one; until then the item has no toggle and follows the defaults.
_Avoid_: UUID, key

**Tag**:
A label the user gives a Skill, Import or Rule to find it in the Library. Tags are kept by Item ID in `tags.toml`, not in the item, and are part of the Draft like any other file.
_Avoid_: Label, category

**Collection**:
A named group of Skills, Imports and Rules that can be turned on or off in a harness as one. What it holds is in `collections.toml`, by Item ID, and is part of the Draft like any other file. Where it is on is in each Machine's Assignment.
_Avoid_: Group, bundle, set, preset

**Favorite**:
An item the user starred to find it again. Favorites are this Machine's own, kept by Item ID outside the repo ([ADR 0020](docs/adr/0020-library-marks-are-machine-local.md)).
_Avoid_: Bookmark, like

**Pin**:
An item that comes first in this Machine's Library, in the order the user chose. Kept like a favorite, and apart from it. Not the commit an Import is pinned to.
_Avoid_: Sticky

**Saved search**:
A search text and filters of the Library under a name, on this Machine. It has no result of its own: running it searches again.
_Avoid_: View, smart folder

**Requirement**:
An item that another Skill, Import or Rule doesn't work without, as the user declared it. It is kept by Item ID in `relations.toml`, not in the item. It is **met** in a Harness where the required item is on, and so is everything that one requires.
_Avoid_: Dependency, prerequisite

**Recommendation**:
An item that another works better with, as the user declared it. It is never a problem if it is missing or off.
_Avoid_: Optional dependency, suggestion (a reference nobody has confirmed)

**Reference**:
Another item that an item's text names. sk1ll finds it from the wording and only suggests it. It counts for nothing until the user makes it a requirement or a recommendation. The commands say the item **mentions** it.
_Avoid_: Dependency, link (between Machines)

**Item history**:
The commits that changed one item, found by its Item ID through renames, merges and a fork, and by path in commits older than the ID. It is read from Git, and sk1ll adds nothing to commits for it.
_Avoid_: Version history, log

**Revision**:
An item as one commit of its history has it. **Restoring a revision** puts it into the Draft with the same Item ID and makes no commit (`sk1ll history restore`, **Restore into Draft** in the GUI). Plain **Restore** discards the Draft instead.
_Avoid_: Version (a release of sk1ll, or any copy of an item)

**Finding**:
One problem `sk1ll lint` or the Library reports in a Skill or Rule: an error, or a warning. It is **uncertain** when the text may mean something else, such as a path that is only an example.
_Avoid_: Diagnostic, issue

## Where content goes

**Machine**:
One computer that runs sk1ll, with an identity of its own, its own repo clone, Assignment and harnesses. It is complete by itself.
_Avoid_: Profile, host, node

**Linked Machine**:
Another Machine that exchanges commits with this one directly, over SSH, after the user of each agreed to the **link**. In code and commands it is a `peer`.
_Avoid_: Fleet, remote machine, client

**Harness**:
An agent tool on a machine (Claude Code, Codex, ...) that receives skills and/or instructions.
_Avoid_: Target

**Assignment**:
Which skills and rules are enabled in which harness on a machine. In each harness an item follows its own toggle, else the collections it is in that are on or off there, else the harness's default. Each Machine holds its own; it is not part of the repo, so it has no draft. Another Machine shows a copy of it, and may change it only where this one allows that.
_Avoid_: Profile, selection, enablement

**Library placement**:
Where an item is on this Machine, as the Library filters by it. **Unassigned**: on in no Harness that can take it. **Unplaced**: on in a Harness that doesn't have it, which a successful sync found. **Placed**: in every Harness it is on in. **Placement unknown**: on, and nothing says whether it is there, for example after a failed sync. Unknown never counts as unplaced.
_Avoid_: Missing (for unknown), installed

**Configuration file**:
A Machine's Harness settings, Assignment, notification setting, favorites, pins, saved searches and app preferences in one file, made by an **export** and read back by a **restore**, on the same Machine or another. It has no credentials and nothing of the Machine's identity, links or Backup.
_Avoid_: Backup, profile, snapshot; `machine.toml` (the file sk1ll reads its settings from)

**Assignment history**:
The recorded changes of this Machine's Assignment, each with its revision, time, origin and the Assignment before and after it. **Undo** takes back one of them; going back to a whole earlier Assignment is to **restore** it. Local to the Machine and bounded.
_Avoid_: Log, audit trail

**Assignment snapshot**:
An Assignment the user kept under a name. It stays until they delete it, also when the history has dropped the revision it came from.
_Avoid_: Snapshot alone (the daemon's published view), profile, preset

**Backup**:
The Git remote the user chose for the repo's history, reached with their own Git credentials. Optional, and independent of linked Machines.
_Avoid_: Server, origin (in user-facing text), mirror

**Preset instance**:
A Harness built from a preset in another config directory of the same tool (its `home`), e.g. `claude_2` in `~/.claude_2`. Its **kind** is that preset; a preset's own kind is itself, and a custom Harness has none. A Rule's `harnesses:` matches a Harness's name or kind.
_Avoid_: Profile, account (for the Harness)

**Opt-in preset**:
A built-in Harness configuration that needs explicit enablement in `machine.toml` before sync uses it. Gemini’s skills directory is also opt-in.

## State

**Baseline**:
The commit checked out on this Machine. Linked Machines have the same one once they are in step. A term for the docs and the code: the GUI and the messages say the **last commit**.
_Avoid_: Git state, main

**Diverged**:
Two histories each have commits the other lacks. Both stay as they are until the user **resolves** them: reviews a merge on one Machine and commits it.
_Avoid_: Conflict, fork, went apart

**Draft**:
Uncommitted changes to the repo on one machine; private to that machine and live in its harnesses.
_Avoid_: System state, local state, working copy

**Snapshot**:
The daemon's published view of reconciled state, used to answer reads.

**Full reconcile**:
A reconcile that plans and reads every tree again, whatever the fingerprint of its inputs and the hash cache say: at startup, then at most every ten minutes. It bounds how long a change file metadata cannot show goes unnoticed.
_Avoid_: Resync, rescan

**Commit**:
To record selected draft items as a new commit, which becomes this Machine's Baseline. Linked Machines that are connected get it right away.
_Avoid_: Promote, publish

**Push**:
To send commits to the Backup. It only ever adds to the Backup's history.

**Pull**:
To apply newer commits from the Backup and carry the draft on top; it never merges, it stops as **Blocked** instead. Commits from a linked Machine are applied the same way, without asking.

**Restore**:
To discard (part of) a draft and return it to baseline. The discarded version stays in **Recovery**; an item that was never committed is gone from the repo. The command is `sk1ll restore`; the GUI calls it **Discard changes** ([ADR 0012](docs/adr/0012-the-gui-says-what-happens.md)).
_Avoid_: Reset, revert

**Conflict**:
Content in a harness that differs from what the machine's draft says it should be, and that sk1ll won't overwrite on its own.
_Avoid_: Drift

**Adopt**:
To copy content from a harness into the machine's draft: either a hand edit made to managed content in the harness, which goes into the item it was placed from (found by the Item ID the placement recorded, whatever the item is called now), or an unmanaged skill, which becomes a personal skill. The GUI says Adopt only for an unmanaged skill. For a hand edit it says **Keep Harness version**, and for an entry in Recovery **Bring back into Draft**.
_Avoid_: Import (reserved for external git sources), take in

**Recovery**:
Where sk1ll sets aside content it moves out of a harness, out of the way of a Pull or out of the draft on Restore, so nobody's edit is lost. Each entry comes from a Harness or from the skills repo (a Pull or a Restore), and is unchanged, changed (it holds something only the user can decide on) or overwritten (an edit the user chose to replace, by a forced sync or a Restore). An unchanged entry is pruned after a grace period; the others stay until Adopted or discarded. The GUI calls it **Recovered content**, and discarding an entry **Delete copy**.
_Avoid_: Displaced, backup (reserved for the Git remote), trash

**Activity**:
What happened on this Machine: commits made and received, and changes to the Assignment, Imports, harnesses, links, backup and recovery. The engine keeps it in a log that never leaves the Machine and holds names, not content.
_Avoid_: History (the repo's commits), audit log (it is bounded and can miss entries)

**Recovery group**:
The entries in Recovery that one operation set aside, such as one Restore or one Pull, with the operation's reason ([ADR 0016](docs/adr/0016-recovery-operations.md)). An entry from before sk1ll recorded operations is a group of its own.
_Avoid_: Batch, operation (for the entries)

**Daemon**:
The background process on each machine that keeps its harnesses matching its draft and assignment, connects to linked Machines and makes automatic backups. Its endpoint for the CLI and the GUI is the **local API**.
_Avoid_: Agent (reserved for the AI tools that harnesses run)

**Engine**:
What carries out every change to the repo, the harnesses and the assignment, and reconciles them: inside the daemon, or inside a single `sk1ll` command when no daemon runs. One engine at a time manages a Machine, whatever repo it is for: it holds the **machine lock** for its life.
_Avoid_: Direct mode

**Preview**:
A command that shows what a sync would do or what the repo holds (`status`, `render`, `sync --dry-run`, `list`, `draft`, `conflicts`, `recover list`) and changes nothing, not even what a reconcile would bring in line. It runs beside another engine.
_Avoid_: Dry run (only for `sync --dry-run` itself)

## Machine status

A machine has one headline status: the most severe that applies, in the order Offline, Blocked, Diverged, Conflict, Behind, Drafting, In sync. **Diverged** and **Conflict** are defined above.

**Offline**:
This Machine isn't connected to the linked one; it shows a last-seen time and the last report.

**Blocked**:
A newer commit clashes with the machine's draft, so the machine stays on its old baseline. Keeping your version (`sk1ll pull --keep`, **Keep my version** in the GUI) takes the new baseline and puts the machine's version of the clashing items back on top as Draft, each whole file; restoring them instead takes the new baseline's version and keeps the machine's in recovery. A pull also stops as Blocked when the new baseline writes a file through a git filter driver (Git LFS), which the skills repo doesn't support.

**Behind**:
The machine knows of a newer commit, from the Backup or a linked Machine, that it hasn't applied yet.

**Drafting**:
The machine has a draft.

**In sync**:
None of the others: no newer commit it knows of, no draft and no conflicts.
