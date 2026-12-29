# Activity is a log each Machine keeps for itself

Status: accepted and implemented.

People ask what changed on a Machine, when, and whether it came from another
one. Git history answers that for commits only. It says nothing about when a
commit arrived here, and Assignment changes, Harness settings, links and failed
backups are in no commit.

The engine records what it did in an activity log. The log is a private file
(mode 0600) beside the state file, by default
`~/.config/sk1ll/daemon-state.activity.jsonl`, with one JSON object per line.
It stays on this Machine: it isn't in the repo or the backup, and linked
Machines don't see it. `GET /activity`, `sk1ll activity` and the Activity screen
read it.

An entry holds the time, an action from a fixed list, and the names of the
items, Harnesses and Machines involved. It can also hold Item IDs, a commit
hash, an Assignment revision and a count. It never holds content, commit
messages, paths, URLs or error text. A changed file that is no Skill, Rule or
manifest is recorded as `other:file`. A failure is one of five categories.

## Considered Options

- Commits as the log: every Machine would get every other one's activity, and
  a Harness toggle would become a commit.
- Deriving the list from git's reflog, the Assignment and the state file: none
  of them knows when a link ended or a backup failed.
- The daemon's own log: its messages hold paths, URLs and what remotes printed,
  and a `sk1ll` command run without a daemon doesn't write there.
- SQLite: a new dependency for a file that is read a few times a day and holds
  at most a few megabytes.

## Consequences

- The log is a convenience, and nothing reads it to decide anything. A write
  that fails is a warning, and a damaged line is passed over. With an unreadable
  file, reading Activity gives an error. None of these stops the daemon.
- Lines aren't synced to disk one by one, so a power cut can cost the last few.
- It keeps the last 5000 entries, for up to a year. The file is rewritten once
  it is 500 entries over. An entry names at most 500 items.
- An entry a newer version wrote stays in the file when an older one reads it,
  and isn't shown.
- Entries have Item IDs, so filtering by an item also finds what happened
  before it was renamed.
- Harness entries come from comparing `machine.toml` with what the engine last
  saw, and Assignment entries from the one place that saves a revision. A new
  feature that changes either gets its entry without recording anything itself.
- The same backup failure repeated by automatic backup is one entry, until the
  reason changes or a push works again.
