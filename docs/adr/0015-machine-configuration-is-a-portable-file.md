# A Machine's configuration is a portable file

Status: accepted and implemented.

Harness settings and the Assignment belong to one Machine and never enter the
skills repo ([ADR 0004](0004-assignment-is-machine-local.md)). So a reinstall
lost them, and a second Machine had to be set up by hand. A **configuration
file** holds them: `sk1ll config export` or the app writes one, and either
restores it, here or on another Machine.

The file is TOML, with `kind = "sk1ll-machine-configuration"` and `version = 1`.
The code builds it field by field from a list of what may be in it: the
Harnesses' entries, the Assignment, the notification setting and the app's
preferences. It never starts from a copy of `machine.toml`, so a setting added
there later stays out until someone decides it belongs in the file. Credentials,
the Machine's identity, links, trust, the backup and the repo's path stay out.

The daemon makes and reads the text. The client reads and writes the file, with
the user's own rights, and the app adds and applies its own preferences.

A restore applies only what its preview showed. The fingerprint covers
`machine.toml`, the Assignment's revision, the repo, the request and what would
be placed.

`machine.toml` and the Assignment are two files, and either write can fail.
Written in the wrong order, a Harness would be synced with its new settings and
its old Assignment, or the other way round, and get items nobody chose. The
order is therefore:

1. Copy `machine.toml` beside the state file, under a pending name.
2. Turn off each Harness that is on and would change in both files, and any that
   would appear between the two writes.
3. Write the Assignment.
4. Write the restored `machine.toml`, sync, and rename the copy.

If step 3 fails, step 2 is taken back, unless the new Assignment is in its file
already and only its revision wasn't recorded. If it stops after step 2 or 3, those
Harnesses are off and nothing unwanted is placed. The next preview says so, and
restoring the same file again finishes it.

## Considered Options

- Copying `machine.toml` and removing what is private: anything new is exported
  until someone remembers to remove it.
- JSON, as `assignment.json` has: harder to read and edit, and it can't hold the
  comment that says what the file is.
- Sending the configuration to a linked Machine: that would need a permission of
  its own and a change to the peer protocol, and it doesn't help after a
  reinstall.
- Removing Harnesses that aren't in the file: a file from another Machine would
  turn off tools only this one has.
- Pinning presets that were on only by detection: a restore would then create
  folders for tools that aren't installed.
- A journal that finishes a restore at the next start: the file may be gone by
  then, and the user isn't there to see it. Harnesses that are off are safe to
  leave until they are.
- Ignoring unknown keys: a misspelled or newer setting would be lost without a
  word.

## Consequences

- A new key needs a new format version, because older releases refuse keys they
  don't know.
- The file has paths, and the names of items and Harnesses. A path outside the
  home folder can still name a user or a project, so export warns about it.
- Toggles only mean something for the same skills repo. For another one they are
  kept and do nothing, as [Item IDs](0006-items-have-stable-ids.md) are unique.
- One Harness with a problem stops the restore of all of them.
- App preferences are applied after the daemon's part. If the app closes in
  between, they stay as they were, and restoring again applies them.
