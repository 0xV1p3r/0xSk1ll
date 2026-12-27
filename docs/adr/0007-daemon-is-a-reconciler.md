# The daemon is a reconciler

Status: accepted and implemented: one reconcile over fingerprinted Inputs,
readers answer from a published Snapshot, and network I/O runs outside the
engine mutex. The CLI runs the same engine when no daemon does
([ADR 0008](0008-cli-is-a-client-of-the-engine.md)).

The daemon is level-triggered. Desired state is a pure function of its Inputs:
the repo (working tree, HEAD and refs, a Pull's journal), `machine.toml` and a
pending Harness rename, the applied Assignment revision, where the Machine
stands on Pull, each Harness's placements and the recovery area. The daemon
skips the reconcile when their fingerprint is unchanged.

## Consequences

- Readers use a published Snapshot.
- The daemon prepares over the network, commits locally under the engine mutex,
  then publishes the Snapshot. Network I/O runs outside the mutex.

## Network outside the engine mutex

An Assignment write has no network step, so it is not split: under the engine
mutex it is made from the applied revision, saved to the machine-local file
and its revision by a compare-and-swap against what is on disk, and applied, in
one step (see [ADR 0008](0008-cli-is-a-client-of-the-engine.md)). A Harness
rename is one such step too, and so is a change a linked Machine asked for.

An operation that talks to the backup, a linked Machine or an Import's source
checks and takes what it needs under the engine mutex, releases it for the
network, then takes it again to apply the result against the state as it is
now:

- What the result is applied in is checked again as one token, the World taken
  under the mutex before releasing it: the same repo, and, for what changes the
  harnesses, no Pull pending. A result from another World is not applied and
  saves nothing.
- git's clone, fetch and push run unlocked, one at a time. A pull fetches,
  then moves onto the fetched commit under the mutex (finishing a stopped
  pull, recovery, missing Item IDs and the sync keep their order there). A
  push sends the exact commit it checked, by fast-forward only. A clone moves
  into place only once complete. A linked Machine's commits are received into
  the object store unlocked too, and applied under the mutex. No filter driver
  (git-lfs's smudge, which downloads) runs, under the mutex or not: the skills
  repo supports none, since Machines exchange Git objects only. A pull onto a
  Baseline that writes a file through one (its `filter` attribute, read where
  the pull reads `.gitattributes`, names a driver) stops before changing
  anything and stays Blocked, saying why; a commit
  with such a file is refused, and so is a clone of one. Every git command on the
  skills repo (a pull's, the clone's, the first Baseline's, and the Draft's
  `status`, a diff, a restore's checkout, a commit's `add`) is built one
  way, with each driver git's configuration for that repo names turned off,
  conditional includes (`includeIf.gitdir`) included, so finishing a pull
  that started before an attribute named one runs none either, and neither
  does a reconcile under the engine mutex. The clone is made without a
  checkout, so its drivers are read in the clone itself, then checked out.
  Other conversions (line endings, `ident`, encodings) still apply.

## One lifecycle

Where the Machine stands against other histories (Blocked, a pull pending, a
refused push, the last commit the backup confirmed) is one value with explicit
transitions. The status the daemon publishes derives from it and from the refs:
whether another history is ahead or diverged is read from ancestry and never
stored. The state file keeps the rest, with the commit that stopped the Machine
and where it came from, so a restarted daemon starts Blocked on the same commit.
A pending pull is remembered with the Baseline its journal moves onto. One
whose journal is gone finished before the process could record it: it is
Clear once `HEAD` contains that Baseline, whatever was fetched since, which
the next pull takes up. The
record names its repo and is dropped for any other. The
record is a hint: a part of it the daemon can't read (another version wrote
it) is dropped with a warning instead of keeping the daemon from starting,
and the startup reconcile derives the pull's state from its journal and
`HEAD`; the next pull finds a block again.

## One reconcile over fingerprinted Inputs

Every trigger runs the same reconcile: file events and the periodic tick wake
it in the background; commits from linked Machines and
local API mutations run it under the engine mutex they hold, so their reply
shows its result. It fingerprints the Inputs from file metadata alone (`lstat`:
inode, size, mtime, ctime and mode of every entry), with no file read and no git
process, and plans and applies only when they differ from the Inputs of the last
reconcile that succeeded. It keeps the order a Pull and Item IDs need: finish a
stopped Pull, recover, write missing Item IDs, then sync and report. A
reconcile that failed or reported errors records nothing, so the next wake tries
again.

Metadata can miss a change made within one tick of the filesystem's clock (a
second on some filesystems): a file written twice in that tick may keep its
size, inode and timestamps. So Inputs changed less than two seconds before they
were read are never recorded, a Harness's included, and the next wake
reconciles again. A Harness's fingerprint covers its settings (paths, mode and
instructions format), the entries of its skills directory, the whole tree of
each placement its ownership index records, the index and sk1ll's scratch
area, its instructions, and the scratch and recovery area beside a block
instructions file; it does not look inside unmanaged skills, which the plan
does not read either. The recovery area's fingerprint covers the payload of
every entry its index records, wherever it is.

What is read through a symlink is stamped through it: the link and what it
resolves to, so a skills directory, an instructions file or `machine.toml`
linked into a dotfiles repo changes the fingerprint when its target does. When
`.git` is a pointer file (a linked worktree, `--separate-git-dir`), the git
directory it names and that one's common directory are stamped instead of the
pointer alone. The working tree leaves out only the staging directories sk1ll
creates for imports and renames, directly in `personal/`, `imported/` and
`instructions/`; a skill's own file of that name is content.

Metadata still misses a few changes: a write through a shared writable mapping
after its stamps settled, a change to a directory's extended attributes or ACL
alone, a write that leaves every timestamp as it was. So a full reconcile runs
at startup and then at most every ten minutes (`SK1LL_FULL_RECONCILE_INTERVAL`)
on the next wake: it plans and applies whatever the fingerprint says and
empties the hash cache first, so every tree is read again. A change only that
pass sees is reconciled within the interval plus one periodic tick.

A daemon whose repo disappears (moved or removed, or a `.git`
pointer file whose git directory is gone) publishes a Snapshot without it:
every reader of the Draft, the inventory, the conflicts and the recovery area
gets the same "no skills repo" error as any other request about the repo, and
the report is emptied. Any reconcile that fails because the repo can't be
opened does the same, with the error that stopped it, rather than leave the
last Snapshot standing.

Planning takes the hashes of skill trees (repo sources, Harness placements) from
a cache keyed by that same metadata, with the same two-second rule. The cache
serves planning only. Applying a plan, the ownership checks and every removal
hash the filesystem as it is, so a stale entry can at worst make a plan stale,
which applying it then refuses; it never makes sync overwrite or delete content
the uncached check would have kept. Directory timestamps are left out of both
fingerprints (lock files coming and going change them constantly), so a change
to a directory's extended attributes alone is not seen until something else in
the tree changes, or the next full reconcile.

## Readers use the Snapshot

Each reconcile publishes a Snapshot (the Draft, the inventory, the conflicts and
the recovery area) as one immutable value, before the events that send clients
to it; the applied Assignment is published the same way. Readers never wait for
the engine mutex. When it is free, a read of the Draft, the inventory, the
conflicts or the recovery area first reconciles (which returns at once when no
Input changed), so a read right after an edit sees it. What a CLI preview asks
for (`/repo` for `status` and `list`, the sync preview, a render, a diff, the
harnesses) never reconciles, through the daemon as in a read-only engine
([ADR 0008](0008-cli-is-a-client-of-the-engine.md)); `?fresh=true` does. While an
engine operation runs, a read answers from the last Snapshot, so an edit made
outside sk1ll moments before may not show until the reconcile it wakes publishes
the next one; the `draft` and `status` events follow. Reads about something in
particular (a diff, a file, the skills browser, a preview) still read the repo
as it is. A conflict's diff names a conflict the last Snapshot may not have
yet (the harness edit that made it came moments ago): one it doesn't list is
looked up again in a fresh Snapshot before it counts as gone. A caller about to act on a list (`sk1ll restore --all`) asks for it
with `?fresh=true`, which waits for the engine and reconciles first.
