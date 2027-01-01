# Known limitations

Sync never deletes or overwrites content it displaces from a harness. The old
copy goes to a recovery area next to it (`.sk1ll-tmp/displaced/`). If anything
was written to that copy during the swap, it is reported as a conflict that
you can adopt or discard (`sk1ll recover`). The cases below are what that
guarantee does not cover. Each one needs exceptional timing or an unusual
filesystem. None of them was reproduced through normal editing.

## A save that lands mid-swap on a block instructions file

Some editors save by writing a temporary file and renaming it over the
original. If that rename lands after sync's last check of a block
instructions file and before sync's own rename, sync can replace the
editor's file. Recovery holds the version from before the editor's rename.

Rewriting a block that is still what sk1ll wrote (a rule toggled or
changed) keeps every byte outside the block and leaves no recovery entry:
the old file is held in recovery only during the swap and dropped once it
checks unchanged. A write through a descriptor still open on the old file
after that is lost. A forced rewrite of a block edited by hand keeps the
old file in recovery until you adopt or discard it; since you chose to
overwrite it, it doesn't make the Machine a Conflict.

## Placement anchors and directory locks

A skill symlink's ownership follows its target. Recreating the identical
link counts as the same placement because it points to the same skill.
Copied skills and rules use hard-link anchors. If an anchor is missing
or no longer points to the file at the destination, the object is unmanaged.

The directory lock assumes a filesystem with working locks between all
writers. An NFS configuration without cross-host locking can admit two
writers. Keep the lock file in place while a process holds it.

Linux resolves staging paths through the pinned directory descriptor.
On other platforms the private staging directory must stay at the same
path while sync runs.

## A concurrent save in the Library editor

The Daemon stages the editor's new text before checking the file's fingerprint
again. If another process writes to the file between that final check and the
rename, the editor's save replaces that write. This is the same timing gap as
for block instructions files.

## A save to machine.toml at the moment sk1ll writes it

Apply first checks the file seen at preview. A harness change stages the new `machine.toml` in a file only it created,
resolves the configured path again, and checks that it still points to the
same file with the same bytes and permissions. It then renames the new file
over that target. A symlink retargeted after the check can leave the write
at the old target. A save that lands in the gap
between that last check and the rename is replaced and lost, as described
above for block instructions files. A save any earlier makes the change fail without
writing. A missing `machine.toml` is created only while nothing is there
(with a hard link, which never replaces); on a filesystem without hard links
the change fails and says so. ACLs and extended attributes of `machine.toml`
are not kept, and its owner and group only where the filesystem lets sk1ll
set them.

## A hand edit of assignment.json at the moment a toggle is saved

A machine-local toggle is saved by comparing `assignment.json` and its
revision with the exact bytes the toggle was made from, then replacing the
file atomically. A hand edit that lands before that comparison becomes a
revision of its own and the toggle is made again on top of it. One that lands
in the gap between the comparison and the rename is replaced and lost, as
described above for block instructions files. A save into that gap needs
exceptional timing; the next toggle or reconcile does not bring it back.
Taking up a hand edit (at startup, before a toggle, in a reconcile) writes
only its revision, never the file, and a machine-local Harness rename writes
the file only if it still holds what the rename read; a later edit fails the
rename, which stays pending, rather than being replaced.

## The Assignment history

The history of this Machine's Assignment keeps the last 500 changes, and
fewer if its file would pass 4 MiB. Assignment snapshots don't count towards
the 500 and are never dropped. There can be 50, taking 2 MiB together.

A change is recorded after it is saved. If sk1ll stops in between, the next
start records it with an unknown origin, or as a hand edit if the stop came
before its revision was saved. Several changes that could not be recorded
show up as one. The settings before and after are right in each case. The
time shown is when sk1ll recorded the change, so a hand edit made while no
daemon ran has the time it was noticed.

What a collection held at the time is not recorded. A comparison shows which
items a collection's setting turned on or off by what it holds now. A change of
what it holds is in the repo's history and not in this one.

If the history can't be read, sk1ll keeps the file as
`assignment-history.json.unreadable`, replacing an earlier one, and goes on
with what it could read. Snapshots that could not be read are only in that
file. The Assignment is not affected.

## One engine per Machine, and what keys it

The machine lock is a set of OS file locks, one for each file an engine
writes outside the repo, the harness directories and sk1ll's state
directory: the state file, `machine.toml`, `assignment.json` and the files
kept beside the state file (`assignment-revision.json`, `assignment-history.json`,
`library.json`, `machine-identity.json`, `peers.json`, the notifications shown). Each lock is keyed on the file's real path (with every symlink
resolved, the file's own included). The lock files are all kept in `locks/`
in sk1ll's state directory (`SK1LL_STATE_DIR`, default
`$XDG_STATE_HOME/sk1ll`), each named by a hash of the real path it stands
for, never beside the file. A pending Harness rename is kept there too, in
`harness-rename/`, under the hash of `machine.toml`'s real path, so an
engine finds it whatever name it knows `machine.toml` by.

Two engines that share any of those files, by whatever names, are one
Machine and exclude each other, as long as they use the same state
directory: two engines run with different `SK1LL_STATE_DIR` or
`XDG_STATE_HOME` (or `HOME`) take different locks and don't see each
other's pending rename. Two state files in one directory share
`assignment-revision.json` and `peers.json`, so they are one Machine. A symlink retargeted while an engine runs is not followed by its
lock, nor by its pending rename. Two config dirs that share none of them
are two Machines, even if their `machine.toml` files name the same harness
directories: only each harness directory's own lock keeps their syncs apart
then, and their Assignments are separate. Lock files are never removed (one
per file an engine has written, a few dozen bytes of directory entry each).
Like the directory lock, the machine lock needs a filesystem with working
locks between all writers.

A daemon that starts while a command's engine runs waits up to 30 seconds for
it, then fails to start; start it again once the command ends. A command that
changes something while the daemon manages another repo is refused rather
than sent to it, since the daemon manages one repo at a time. Previews run
beside any engine and take no lock, so one that reads while another engine
writes can see a file it is about to write and one it has written already.

## Directory placement without a no-replace rename

On Linux, directories are placed with `renameat2(RENAME_NOREPLACE)`. On other
platforms, or filesystems that reject that call, sync checks the destination and then renames. In that case
an *empty* directory created in the gap can be replaced. A directory with
content in it is never replaced. Files and symlinks fall back to a hard link
or a new symlink at the destination, which never replaces anything. The old
name is then unlinked, so a concurrent rename onto that old name in the gap
can be lost. The same fallback applies when sync detaches an incumbent into
its backup slot.

## First baseline

An unborn repo's first baseline publishes each missing file without replacing
anything, using pinned, no-follow directory traversal. If a later file is
obstructed, HEAD and the index stay unchanged. Files already published are kept
as draft, because deleting them could lose edits made after publication. Move
those files aside with the obstruction before retrying the first pull.

On non-Unix platforms init and first-baseline file publication fail rather than
use a path traversal that could follow a concurrent symlink replacement.

## A save while Pull updates a file

Pull leaves disjoint Draft files in place. Before replacing a file, it checks
that the file still holds what the old Baseline has. It then exchanges the
names with the new file, so a save renamed in at the last moment goes into
recovery. A writer with the displaced file still open keeps writing to that
same file. Adopt moves the recovered file into the Draft, including any
subsequent writes through that open file. A replaced file that still holds
just its committed version is pruned like sync's routine copies, ten
minutes after it was replaced and once the Pull is finished; a write
through a descriptor still open after that is lost. These operations need atomic
exchange and no-replace rename on the filesystems where they are used.

Pull checks for clashes item by item before it changes anything. After that,
a Draft edit to a path it has yet to update can block it. Restore the item
(`sk1ll restore` keeps your version in recovery) or clear the obstruction,
then pull again. A
save to a path Pull already updated stays as Draft. While Pull is pending,
the Daemon keeps the last complete Draft report and inventory, reports the
inventory as incomplete, writes no Item IDs and pauses sync. A Harness
that reads Skills through symlinks can already see the paths Pull updated.

Pull needs the repo's Git directory on the same filesystem as its working
tree. An interrupted Pull leaves `sk1ll-pull.json` there, along with the
evidence it uses to resume after a process exits. Pull recovery after power
loss is unsupported. Keep external Git commands that switch branches or
write the index out of the repo during Pull. Pull checks the branch again
before writing the index, and another Git command can still race that check.

## An interrupted keep mine

`sk1ll pull --keep` moves each kept file into recovery, one path at a time,
before its pull, and only the run itself puts them back: after its pull went
through, or, when the pull stays Blocked on an item it wasn't told to keep,
where they were. It puts them back one by one too. A run that stops part-way,
because the process exits or an error comes once a file has moved, puts
nothing more back, and nothing resumes it. An automatic resume would have to
tell what the run left at each path from what you did since, which it can't
always do: a vacant path is either a file the run hadn't put back yet or one
you deleted.

So what is where after a stop depends on how far the run got. A file it had
not moved yet is where it was, in your Draft. A file it moved is in recovery,
and its path holds the Baseline's version, or nothing. A file it had already
put back, when it stopped while settling, is back in your Draft. The next
pull or daemon reconcile finishes the pull side as any pull does, clears the
run's staging, and saves a report of each version still in recovery, with
its `sk1ll recover adopt <id>`. `sk1ll status`, every `sk1ll pull` and the
app's Draft screen show that report until you have adopted or discarded each
version in it. Its notes (a deletion of yours, say) have nothing to adopt: they stay
until you dismiss them with `sk1ll recover dismiss-notes` or **Dismiss**
on the app's Draft screen. Staging at a kept path is left as it is.

## A deletion during keep mine's settlement

When the run puts a kept file back, it first checks that the path is not
vacant while the new Baseline has a file there (that would be a deletion of
yours, made while the keep ran). A deletion that lands between that check
and the publish, a few milliseconds, can be undone: the kept copy is put
back where you just deleted the Baseline's file. Nothing of yours is lost,
since the file put back is your kept version. Delete it again if you meant
to, or restore the item with `sk1ll restore <item>`.

## Filter drivers in the skills repo

The skills repo doesn't support git filter drivers (Git LFS and the like):
linked Machines exchange Git objects only, not what a driver keeps elsewhere.
A pull onto a
Baseline that writes a file through one stops before it changes anything
and the Machine stays Blocked until `filter=` is gone from `.gitattributes`
(the repo's or the Machine's own `.git/info/attributes`). `sk1ll commit`
refuses to commit a tree that gives a file one, by its `.gitattributes` alone. A driver needn't be configured on the
Machine for its attribute to count, since the Baseline is the same
everywhere. `git check-attr` prints `set` both for `filter` set without a
value and for a driver called `set` (likewise `unset` and `unspecified`), so
those names count as a driver only where one of that name is configured.

Every git command on the skills repo (a pull's, the clone's, the first
Baseline's, and status, diff, restore and commit outside a pull) has each
filter driver git's configuration for that repo names turned off,
conditional includes included, so no driver process runs even for a pull
that started before an attribute named one; that pull finishes with the
content unconverted. The clone is made without a checkout, its drivers read
in the clone, and a Baseline that writes a file through one is refused
there too. The drivers are read from git's configuration as each command,
or a pull, starts: one added to the configuration in between, and named by
an attribute that also appears meanwhile, can still run. Your own git
commands in the repo use your configuration as it is, drivers included.
Imports keep their own handling of LFS sources.

## Git repositories inside the skills repo

Git lists a directory with a `.git` of its own (say, a repo cloned into
`personal/`) as one path and never looks at its files. A commit could only
record it as a submodule, which no Machine can pull, and a restore would
delete work that is nowhere else. So `sk1ll commit` and `sk1ll restore`
refuse an item that holds one, at any depth, and name it; `sk1ll diff` says
so in one line. `sk1ll restore --all` restores the rest of the Draft and
leaves such items as they are; it is an error if they are all there is. Move
the `.git` directory out of the skills repo to make the files ordinary ones.
A `.git` inside a skill the Baseline already has is not noticed: git goes on
tracking that skill's files one by one, and nothing removes the `.git`.

## Extended attributes and alternate data streams

The fingerprint that decides whether placed content is unchanged includes
extended attributes (and with them, ACLs) on Linux. A change to
an attribute therefore counts as an edit, including one the system adds
by itself, such as a relabel. On Windows
alternate data streams are not covered, and on other Unix systems neither are
extended attributes. A change to either alone can be lost when sync replaces
or prunes the file.

## Filesystems without hard links

Skill copies and rule files need hard links for their placement anchors.
On filesystems without hard links, such as FAT, an existing object without
an anchor is unmanaged and a new placement fails before changing the
destination. Block instructions also use hard links for recovery.

## Recovery pruning

Recovery prunes backups 10 minutes after the displacement completed, if they
still match their placement fingerprints, whatever all backups take: there
is no size cap that prunes earlier. A backup with changes or without a
placement fingerprint stays until explicit discard. So does a Draft recovery
entry from Pull, except one for a file that held exactly what checking out
the old commit writes, with the mode checkout gives (Git records only the
executable bit) and no extended attributes beyond its SELinux label: that
one is pruned like a backup, once the Pull is finished. The repo version an
Adopt replaces is kept the same way unless it is exactly its committed
version, every committed file there, so a Draft edit or deletion there is
never pruned; it records its item, so `sk1ll recover adopt` puts it back.
An entry is never pruned while an Adopt of it runs; a hold a crashed Adopt
left lapses with its process. Pruning rechecks the payload and then every entry's
metadata. A write through a still-open file descriptor after that last
check can be lost.

Adopt refuses a recovered rule or block instructions file that isn't UTF-8
text, since writing it back as text would change its bytes. It stays in
recovery.

Superseded ownership indexes are saved under `.sk1ll-state/index-history/`.
Directory recovery checks them after the same grace period and keeps any
that changed.

Pruning never deletes a directory recursively. It unlinks only the files and
symlinks the fingerprint covered, each after checking that its metadata is
unchanged, and then removes each directory only while it is empty. A file
added, or changed, after the check stops the removal. The rest of the backup
stays in recovery, marked changed. Files already unlinked by then are gone,
and they matched the fingerprint. `sk1ll recover discard` is the one
recursive deletion, and it runs only on request.

Restore keeps each file it discards as an entry of its own, and those are never
pruned. Restoring a large skill leaves one entry per changed file;
`sk1ll recover discard --all` clears them, and everything else in recovery.
Recovery keeps the file, not what was staged: a staged version that
differs from its file is dropped, unless a Pull is Blocked on the item, where
Restore refuses it instead.

## Recovery groups

Entries made before sk1ll recorded operations stand alone, with a reason only
where the entry itself shows it.

A file that a Pull or Restore moved out of the Draft has no Item ID on record.
Filtering by item finds it by the names sk1ll knows for that item, so one from
before a rename can be missing if nothing records the old name.

Sizes count a hard-linked file once. An entry with more than 100,000 files, or
with a directory sk1ll can't read, shows its size as unknown.

The restore preview can't always tell whether commits changed an item since its
copy was placed, for example once the commit it was placed from is gone. It
then says nothing about it.

An export copies symlinks as links and leaves out sockets, pipes and devices,
which its manifest lists. It drops setuid and setgid bits, and doesn't keep
extended attributes, ownership or modification times. A path that isn't UTF-8
is approximate in the manifest; the copied file keeps its real name. If sk1ll
is killed during an export, a private `.sk1ll-export-*` directory stays beside
the destination, and you can delete it.
## Item history

The first look at an item's history after a commit reads the repo's whole
history. A repo with 10,000 commits took about 2.5 seconds in a debug build.

A commit shows its Machine only if sk1ll made it without a Git identity or with
its default message. Commits from before Item IDs are followed by path, and
left out where more than one item could continue them. A shallow clone has
only the commits it fetched.

Restoring an old version brings back the item's files, not its tags or
Assignment as they were then: both stay as they are now.

## Content browsing outside Unix

On Unix, Skills file reads and tree listings pin directories and open each path
component relative to its directory descriptor, refusing symlinks. On non-Unix
platforms containment uses best-effort canonical-path checks. A concurrent
ancestor-directory symlink replacement can redirect a read or listing after
that check. Avoid browsing content being changed by an untrusted process there.

Content search is off on those systems and says its results are incomplete.

## Tags edited on two Machines

All tags are in one file, `tags.toml`. If two Machines change tags before
either has the other's, they clash there even when they tagged different
items. A Draft change to tags is Blocked on `other:tags.toml`, and keeping
your version keeps the whole file, so the other Machine's tag changes have to be added
again. Committed changes go through `sk1ll resolve`, which merges lines that
don't touch each other. A deleted item's tags stay in the file.

## Collections edited on two Machines

All collections are in `collections.toml`, so the same holds for them: edits
made on two Machines clash there even when they were of different collections,
and keeping your version keeps the whole file. A file that a merge left
unreadable stops sync on every Machine that has a collection on or off.
Machines without one go on.

A merge can leave two collections with the same name. `sk1ll lint` lists them
with their IDs, and commands want the ID then.

## When an item last changed

The Library and `sk1ll list` read the time of a Draft change from the files. A
tool that sets or keeps modification times, such as `cp -p`, makes the change
look older or newer. A change that only deletes files has no time. For a
committed item it is the commit's time, by the clock of the Machine that made
it.

In a shallow clone, the oldest commit it has counts as the one that changed
every item it holds. The first read after a commit goes through the whole
history, like [Item history](#item-history).

## Favorites, pins and saved searches

They are this Machine's own and aren't backed up. Export the configuration to
keep them. Marks of items that no longer exist stay in `library.json`, since the
item may come back.

A bulk change of tags or of a collection is one change to one file, so the
limits of [tags edited on two Machines](#tags-edited-on-two-machines) hold for
it too.

## Relations

Requirements and recommendations are all in `relations.toml`, so two Machines
that both edit it clash there as they do for [tags](#tags-edited-on-two-machines).

What an item mentions is read from the wording of its Markdown and text files.
Only clear wording in English counts, so a mention can be missed, and now and
then one is wrong. Files over 1 MiB, and what is beyond 32 MiB for the whole
repo, are not read. Outside Unix, no mentions are found.

Nothing stops a requirement from being unmet. The app and the commands warn
before a change of theirs, but not before a Harness takes over another's
Assignment (`--copy-from`), before an earlier Assignment is restored, or when a
Pull, a hand edit or a linked Machine changes something. `sk1ll relations`
shows what is unmet afterwards.

A linked Machine's Assignment is checked against its last report. That doesn't
say which Harnesses take no Rules, or which Harnesses a Rule is for there, so
this Machine's copy of the Rule is used and every Harness is taken to accept
both kinds. The requirements are those of this Machine's `relations.toml`.

## Import checks run from this Machine

A check fetches each Import's source with your Git and SSH configuration. The source comes from `sk1ll.toml`, which a linked Machine
or a backup you pull from can change, so whoever can commit there decides
where the check connects. Only the `https`, `http`, `ssh` and `git`
transports are allowed.

## Toggles for absent items

Assignment keeps toggles for Item IDs no item has. They are inert, and nothing
clears them, since the item may come back with a later commit or a Restore.
Turning a whole Harness on or off (`sk1ll assign <harness> --all`) sets
them too. The same goes for the setting of a deleted collection, which
`sk1ll collection list` shows and `sk1ll collection unset <id>` removes.

## Linked Machines

Two Machines can exchange commits only while both are up and one can reach
the other, over SSH or [directly](machines.md#connect-without-ssh). There is no relay and no discovery. A third linked
Machine can carry commits between two that are never up together.

A link needs the two repos to share their first commit. Two repos that were
created separately can't be linked. Start one of the Machines without a repo
instead, and carry its items over.

Splits are never merged by themselves, not even when no file was changed on
both sides. Two Machines that did so at the same time would make two merge
commits and split again.

Ending a link doesn't take back anything. Commits already sent stay in the
other Machine's history, and its SSH access is yours to remove.

One transfer is at most 1 GiB.

An Assignment change sent to another Machine right before the connection
drops may have been made. sk1ll says so and doesn't send it again.

## Automatic backup gives up

After eight failed tries over about three hours, automatic backup waits for
the next commit, a restart of the daemon or `sk1ll push`. `sk1ll status` and
the app show that the backup lacks commits.

## Gaps in Activity

Activity starts with the first version that records it. It doesn't show:

- commits made with plain `git`, and the first commit `sk1ll init` makes
- edits of `machine.toml` made while neither the daemon nor a command runs
- how many commits a pull brought, or which items, if it stopped after the repo
  had already moved to the new commit
- the last few entries before a power cut, since they aren't synced to disk
- entries older than a year or beyond the last 5000, and items beyond the first
  500 of one entry

The log isn't backed up. Copy it yourself if you want to keep it.

## Changes metadata cannot see

The Daemon decides whether anything changed from file metadata (inode, size,
timestamps, mode), and remembers the hashes of trees whose metadata stayed the
same. A few changes leave all of it as it was: a write through a shared
writable memory mapping after the file's timestamps settled, a change to a
directory's extended attributes or ACL alone, a write that restores every
timestamp. The Daemon notices those within ten minutes, plus one periodic
reconcile (`SK1LL_FULL_RECONCILE_INTERVAL`, `SK1LL_RECONCILE_INTERVAL`), when
a full reconcile plans everything and reads every tree again. One also runs at
startup. Sync never relies on the remembered hashes when it replaces or
removes content.

A linked worktree's or a separate git directory's changes are seen by the
periodic reconcile, not by the file watcher, which watches `.git` in the
working tree only: they can take up to one `SK1LL_RECONCILE_INTERVAL` to show.

## Reviewed sync and concurrent changes

A reviewed Sync can apply several placements. When a staged copy's digest
differs from the reviewed digest, the Daemon leaves that copy unpublished and
returns a new preview. Placements completed before the mismatch remain applied.
