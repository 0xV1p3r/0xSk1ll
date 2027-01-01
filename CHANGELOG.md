# Changelog

All notable changes to 0xSk1ll are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/). Before 1.0, a minor version could
break compatibility.

## [Unreleased]

### Added

- **Connect linked Machines without SSH.** `sk1ll peer listen <address>` lets linked
  Machines connect to the daemon itself, encrypted with the link's key, so the link
  is no longer a remote login that your desktop warns about before a restart. It is
  off until you turn it on. Linking still takes SSH, which also stays as the way in
  when the port can't be reached. See
  [Connect without SSH](docs/machines.md#connect-without-ssh).
- **Collections.** Group Skills, Imports and Rules under a name, and turn the
  group on or off in a Harness as one, here or on a linked Machine. An item added
  later follows it, and an item's own toggle still wins. The groups are shared with
  linked Machines in `collections.toml`; where one is on stays on each Machine. Use
  the new **Collections** screen, which says what each choice turns on or off before
  you make it, or `sk1ll collection`. The Assignment matrix, its history and
  **Where it's used** show when a collection decides. See
  [Collections](docs/configuration.md#collections).
- **Library.** Mark favorites, pin items to the top and save searches, in the app or
  with `sk1ll favorite`, `sk1ll pin` and `sk1ll searches`. They stay on this
  Machine, and an item keeps its marks through a rename.
- The Library and `sk1ll list` sort by when an item last changed, and filter by
  favorites, pins, collection, recent changes, errors, and where an item is on
  this Machine: on nowhere, on but not placed, or unknown.
- Select several items in the Library to edit their tags or collection in one
  change. `sk1ll tag --also` does it for tags.
- **Requirements and recommendations.** Declare what a Skill, Import or Rule needs,
  under **Relations** in a Library item or with `sk1ll requires` and
  `sk1ll recommends`. **Relations** and `sk1ll relations` show what an item needs,
  what needs it, where that isn't met, and which other items its text mentions.
  The app and the commands ask before a change takes away something another item
  requires; scripts need `--yes`. `sk1ll lint` reports requirements that are
  missing or go in a circle. See [Relations](docs/gui.md#relations).
- **Add Import**, `sk1ll add` and `sk1ll update` list the skills an Import
  mentions. Nothing is imported unless you choose it: in the app, or with
  `sk1ll add --with <name,...>`. `--require` also declares them as required.
- Item history. **History** in a Library item and `sk1ll history` list the
  commits that changed a Skill, Import or Rule, across renames, and compare any
  two of them or one with the Draft. **Restore into Draft** brings an old version
  back, and **Deleted items** finds the ones that are gone. A restored item keeps
  its Assignment and tags.
- **Activity**, a new screen and `sk1ll activity`, lists what happened on this
  Machine: commits made and received, Assignment, Import and Harness changes,
  backups, links and Recovery. Filter it by Machine, item, action and date. The
  log stays on this Machine and holds names, not content.
- **Assignment history.** sk1ll records every change of this Machine's Assignment,
  with when it was made and by whom. Compare any two points, undo one change or
  restore an earlier Assignment, and keep Assignments under names. It is in
  **History** on the Assignment screen and in `sk1ll assignments`. The history
  starts with the first run after the upgrade.
- Export this Machine's Harnesses, Assignment, notification setting, favorites,
  pins, saved searches and app preferences to a file, and restore it here or on another Machine, in Settings or
  with `sk1ll config export` and `sk1ll config restore`. You see every change, and
  can map paths, before anything is applied. See
  [Export and restore](docs/configuration.md#export-and-restore).
- Recovered content is grouped by what set it aside. Under **Conflicts** in the
  app, or with `sk1ll recover list --groups`, filter it by date, item or reason,
  see what it takes on disk, and bring back, delete or export a group or a
  selection. Each change is previewed first. `sk1ll recover export` copies
  entries into a new directory and leaves them in recovery.

### Changed

- Deleting a Skill or Rule moves what you hadn't committed of it to recovery, in
  the app and with `sk1ll delete`. Until now those edits were gone.
- Ctrl/Cmd+S in the app's editor saves and keeps it open. **Save** still closes it.
- **Delete all copies** under Conflicts is gone. It ignored the filters. Use
  **Select all**, then **Delete…**.
- In the app, a click beside a form you typed in no longer closes it.
- The command palette finds Skills and Rules by tag and description, and opens
  collections, deleted items, the Assignment history and the configuration export.
- Arrow keys move between the cells of the Assignment matrix. Assignment and
  Activity keep their search, filters and position while you visit other screens.
- **Review in Draft** for one item offers **Commit only this**.
- Ctrl/Cmd with `+`, `-` or `0` zooms the app.
- In a narrow window the Library leaves out **Changed** and keeps **On in** in view,
  and long descriptions in the Assignment matrix take two lines at most.
- Every failed read in the app has **Retry**. "Daemon started" turns into **Start
  again** when the daemon doesn't answer.
- **New Skill** in the app asks for a description, so a Skill no longer starts with
  an error.
- The getting-started checklist stays until you dismiss it or every step is done.
- `?` lists the keyboard shortcuts, and Settings has the theme too.
- The Library filter **Broken** is now called **Has errors**.
- An Import's details have **Manage in Imports**.
- What waits for an automatic backup is one quiet line on **Draft**, and an item's
  type no longer looks like a tag.
- Selected text, such as a path, an error or a diff, can be copied from the
  right-click menu.

### Fixed

- The app keeps text you wrote for a merge when new commits arrive, and asks
  before it closes the review.
- Every screen shows a failed Harness update and a blocked update. Notices after a
  save, an Import update and a commit say what was reached, also when an item is off,
  in Conflict, or a linked Machine has diverged.
- Closing the window asks about merge text, an unsent commit message and running work.
- The Commit dialog takes the items selected when you open it.
- Library rows stay where they are while you search and while the pins load. A
  double-click on a star or pin counts once.
- **Open Assignment** goes to the item's row when it is off everywhere.
- A failed Harness update shows in its dialog, and the notification of a failed
  toggle goes away once it succeeds. Notifications no longer push **Undo** out of
  view or move it.
- A toggle no longer dims the rest of the Assignment matrix, and its default
  switches move at once. Activity no longer fades every 15 seconds.
- No window width scrolls the whole page sideways any more.
- Toggles in the Assignment matrix stay fast with hundreds of items.
- A collection deleted elsewhere while you edit it keeps what you typed on screen.
- **Review again** asks again before it deletes the only copies of a change.
- **Connect a Machine** and **Add Import** no longer move while you read, buttons
  keep their width while they work, and loading placeholders show only when a read
  takes a while.
- Screen readers get the counts in the sidebar and the explanations of **Differs**,
  **Mixed** and **Read-only**. Right-to-left text runs in its own direction.
- File choosers belong to the app's window, which also fits small, highly scaled
  screens. Desktop notifications name the app's icon.

## [1.0.0] - 2026-12-28

### Upgrading

- The Server is gone, and nothing is migrated from it. Machines that had joined
  one start over: keep a clone of the skills repo, install this release, and use
  `sk1ll clone` or a link to another Machine. Existing deployments and their
  volumes are left alone.
- The local API's version is now 5, so restart a running daemon after upgrading:
  `systemctl --user restart sk1ll-daemon`.

### Added

- Link Machines directly over SSH with `sk1ll peer`, or under **Machines** in the
  app. Commits reach connected Machines right away, and the others when they are
  back. No server, relay or Git remote is needed.
- A linked Machine can have several SSH destinations, in the order you prefer
  (`sk1ll peer reach`, or its Details in the app). The first that works is used,
  and a preferred one takes over again when it is back.
- `sk1ll peer tailnet`, `sk1ll setup` and **Connect a Machine** in the app list the
  Machines on your tailnet, if Tailscale runs here.
- Trust a host SSH has never seen from within the app or `sk1ll peer add`, by its
  fingerprint. Hosts in `known_hosts` aren't asked about.
- Set up a dedicated SSH key for a link, in the app or with `sk1ll peer key`. It is
  installed with your own login, for which you can type a password or passphrase
  once, and it can't be used for anything but sk1ll.
- `sk1ll peer check` and **Check connection** in the app show which step of a
  connection fails, from the network to the skills repo, and name Tailscale SSH's
  refusals.
- `sk1ll` finds the running daemon from logins without `XDG_RUNTIME_DIR`, such as
  most non-interactive SSH sessions.
- `sk1ll resolve` and **Review both sides** in the app merge two histories that went apart,
  after a preview, once you have settled the files both sides changed.
- A Git remote of your choice as backup: `sk1ll backup`, with automatic backup if
  you turn it on, and the last confirmed commit and its time. `sk1ll clone`
  restores from one.
- See a linked Machine's Assignment in the matrix, and change it if that Machine
  allows it (`sk1ll peer allow`, `sk1ll assign --machine`).
- A repo that came from a clone or another Machine places nothing until you have
  confirmed the harness selection.

### Changed

- The Baseline is the commit checked out on this Machine. A commit is complete
  without a push.
- Pull and Push never rebase or un-commit. A backup or Machine with other commits
  is Diverged, not Blocked, and waits for `sk1ll resolve`.
- The app says what each action does to your content. **Sync now** is now **Update
  Harnesses**, Restore is **Discard changes**, and a conflict offers **Keep Harness
  version** or **Use Draft version**. The `sk1ll` commands keep their names.
- The app asks before it forks an Import, since a fork gets no more updates.

### Removed

- The `sk1ll-server` binary, its container image and deployment files.
- `sk1ll join`, `sk1ll fleet`, join codes, scopes, the Assignment log and orphan
  pruning.

## [0.5.0] - 2026-12-26

### Upgrading

- Upgrade `sk1ll` and the app together, then restart a running daemon:
  `systemctl --user restart sk1ll-daemon`. The local API's version is now 4, so
  the new `sk1ll` and app don't work with a 0.4.0 daemon.
- Upgrade the Server and every Machine. They still connect across 0.4.0 and
  0.5.0.

### Added

- Library search looks inside the text files of Skills, Imports, Rules and
  Unmanaged skills, and shows the matching lines. Filter by type, tag and
  harness. Choosing a match opens the file at that line. `sk1ll search` does the
  same in a terminal.
- Tag Skills, Imports and Rules in the Library or with `sk1ll tag`. Tags are kept in `tags.toml` in
  the skills repo, follow an item through renames and forks, and reach other
  machines once you commit and push them. Imported files stay as they are.
- `sk1ll lint` checks skills and rules for malformed metadata, broken links and
  missing files, and says what to do about each. The Library shows the same
  findings.
- `sk1ll explain <item> --harness <name>` says why an item is or isn't in a
  harness: whether it was set or follows a default, whether it applies, where
  it is placed and what is in the way. **Where it's used** in the Library shows
  this for every harness on the machine.
- The Server image is also built for arm64.
- `sk1ll remove --force` discards an import's local edits, and clears an
  `imported/` folder that `sk1ll.toml` doesn't list.
- `sk1ll recover discard --all`, and **Discard all** under Recovered content in
  the app, delete everything in Recovery after confirming.
- `sk1ll adopt` takes `skill:<name>` and `rule:<name>`, and asks for one when a
  skill and a rule in the harness share the name.

### Changed

- **Adopt into Draft** in the Library adopts right away instead of asking
  first. The original is still kept in Recovery when sync replaces it.
- The bundled `sk1ll` skill tells agents to find the other skills an imported
  skill refers to and add them from the same repo.
- Removing an import with local edits needs `--force`, or a confirmation in the
  app that says the edits will be lost.
- A joined Machine pushes only to the server. Joining and starting the daemon
  remove a separate push URL from the repo's git configuration, and a push that
  git would send elsewhere is refused.
- `sk1ll join` without a running daemon refuses a Draft or local commits before
  it spends the join code.
- Settings offers Rejoin only when the server removed or rejected the Machine.
- Restore keeps every file it discards in Recovery, until you adopt or discard
  it, so an edit saved while it runs isn't lost. The copies don't make the
  Machine a Conflict. `sk1ll restore` prints their ids.

### Fixed

- Commit and Restore refuse a skill that holds a Git repository of its own.
  Commit used to publish only its Item ID, and Restore deleted the repository.
  `sk1ll restore --all` leaves it in place and says so. A Pull is Blocked by
  such a repository where the new Baseline has a skill, instead of writing
  into it.
- `sk1ll commit` and the server refuse a Baseline that no Machine could open:
  without a readable `sk1ll.toml`, with an unreadable `sk1ll.lock`, or with a
  submodule, even one that a later commit in the push removes.
- The server counts the Item IDs of imports without files as taken.
- `sk1ll update` no longer overwrites an import's files without `--force` when
  `sk1ll.lock` has no entry for it.
- Overwrite and Adopt act on the skill or the rule you chose, not on both when
  they share a name.
- Commit and Restore in the app, and `sk1ll restore --all`, check that the Draft
  still is what you reviewed before they change anything. Commit checks again
  once git has read the files, so an edit saved meanwhile isn't committed
  unseen.
- A file whose name isn't UTF-8, or that can't be read, no longer hides the
  whole Draft.
- Stopping a command or closing the app no longer interrupts a daemon operation
  halfway, such as a rejoin or a push.
- A daemon started during a join uses the new credentials, and a command
  started during one stops and asks to be run again.
- A rejoin that can't store its new credentials, such as on a full disk, no
  longer leaves the daemon halted. Join again with a new code.
- The daemon refuses to start, instead of deleting the file, when something
  other than a socket is at its socket path.
- A push the server refused for good is no longer sent again after each pull.
- A Pull while another Git process holds the index lock always stops before it
  changes anything. It could update the files first and stop half-way.
- Repeating an unfinished join with a different code no longer reuses the
  earlier registration.
- An interrupted `sk1ll fork` is finished with its Item ID and edits, instead of
  leaving two items with one ID.
- `sk1ll init` reports a failed `git init`, and can be run again after it.
- `sk1ll delete` says when an item was never committed and can't be restored.
- `sk1ll` escapes control characters in skill descriptions and other text from
  imports, and no longer panics when its output is closed (`sk1ll list | true`).
- Menus are as wide as their entries instead of their button, which wrapped
  "Adopt and open in VS Code" onto three lines.
- Dialogs are wider, most of all Add Import.
- A failed Adopt shows its error even when the skill's text is scrolled down.
- Pushes through a reverse proxy (Caddy, nginx) no longer stall and fail at
  random. The Server answered before it had read the whole push, and the proxy
  then stopped forwarding it.
- The Server no longer deletes every Machine and Assignment when `server.db` has
  a schema it doesn't know, such as after going back to an older release. It
  refuses to start and leaves the database as it is.
- In the Server image, a push that was cut off could leave dead git processes
  behind, and the Server then refused every push until it was restarted.

## [0.4.0] - 2026-12-25

### Upgrading

- Restart a running daemon after installing: `systemctl --user restart
  sk1ll-daemon`. The local API's version is now 3, so the new `sk1ll` and app
  don't work with a 0.3.0 daemon.
- Upgrade the Server and every Machine. They still connect across 0.3.0 and
  0.4.0, but **Where it's used** needs both sides on 0.4.0.
- A standalone Machine's Assignment is now in
  `~/.local/state/sk1ll/assignment.json`, so clearing caches can't turn skills
  back on. The first start after upgrading moves an existing
  `~/.cache/sk1ll/assignment.json` there, so disabled skills and rules stay off,
  and keeps the old file as `assignment.json.migrated`. If the old file can't be
  read, sk1ll stops with an error instead of enabling everything.
- An import with an executable file shows as modified until
  `sk1ll update <name> --force`, because a file's executable bit now counts as
  content. Changing it updates copied skills.

### Added

- Open a skill or rule in the app and expand **Where it's used** to see each
  Machine's last sync, baseline, local changes and conflicts. The Fleet badge
  counts Machines that need attention.
- The app's command palette opens Skills and Rules by name and switches the
  theme. **Sync now** is in the header.
- Ctrl/Cmd+Enter commits from the app's commit dialog.
- **Copy Assignment** lists every change before you confirm it, and default
  changes in the Assignment matrix can be undone. Undo works from any screen.
- The app asks before closing a window with unsaved edits, remembers its window
  size, and focuses the open window when you start it again.

### Changed

- The app opens on Library in both modes.
- A design pass over the app: clearer layers and buttons in dark mode, a focus
  ring that is visible in light mode, one look for destructive actions, wider
  dialogs for reviewing diffs with their buttons always in view, and Assignment
  log and Harness tables that fit the default window. A Harness's less common
  actions are in its **…** menu.
- Conflict diffs in the app show the harness's version as added (green) and the
  Draft's as removed (red). The CLI's diff is unchanged.
- In the app's Draft screen, one **Restore** button acts on the selected items.
- Without an origin, a standalone Machine's app hides Push and Pull.
- `sk1ll assign` fails for an item that isn't in the repo.
- On a standalone Machine, an Assignment change that sets what is already there
  does nothing, as at the Server. Setting a new-items default to its current
  value no longer gives every item an explicit toggle.
- The app names another config folder (Settings → Harnesses → **Add another
  config folder**) as folders found in the environment are named:
  `~/.Claude Work` is `claude-work`, not `claude_work`, and a taken name falls
  back to `<preset>-2`.
- Config folders found in the environment are resolved against the home of the
  `sk1ll` command or app that saw them, and written as absolute paths, so a
  daemon with another home reads the same ones. First-run setup adds the ones
  you kept in one request and reports each; one you declined never blocks one
  you kept. Nothing is added while a Harness rename is pending.
- A new instance of a preset starts from the preset as the Machine has it,
  including its subfolders, modes and formats.
- The local API's `POST /imports/update` returns `updated` and `failed`.

### Fixed

- The app reports an action that fails after you left its screen, and says when
  a commit was turned back, refused or not pushed.
- The app keeps unsaved text, dialogs and selections when the daemon
  disconnects, and unsaved edits to an item that is renamed or deleted elsewhere.
- The app's diffs name each file and reveal hidden characters. Conflict diffs
  refresh when the content changes.
- The app's Draft screen keeps your selection and commit message when you visit
  another screen.
- The app's Assignment matrix no longer moves while you toggle, saves quick
  toggles in order, and works while one Machine is slow to load.
- Setup and the harness form keep what you entered when you go back, and the
  Library offers **Retry** when it can't load.
- Import updates follow the source's default branch when it changes. Before,
  an import without `--ref`, or with the old branch's name, could go back to an
  older commit.
- `sk1ll update` goes on past an import it can't fetch, then names it and fails.
- Updating the managed block of an instructions file keeps the file's mode: a
  private `AGENTS.md` (`0600`) stays private. A rule that contains a line
  that looks like the block's end marker no longer causes a Conflict on every
  sync.
- A push that loses a race for the branch is pulled and retried, not
  reported as refused for good.
- The daemon notices a server connection that died silently, and reconnects
  (`SK1LL_PING_INTERVAL`).
- `sk1ll status` and the app keep showing a sync error until a sync is clean,
  and no longer. During a pending pull `sk1ll status` also says what blocks it.
- Removing a Machine stops its own pushes instead of waiting for them, and
  revokes the join codes it created.
- The app's Draft screen no longer stays Blocked after Restore, shows why a push
  after a commit failed, and doesn't report a push with nothing to send as an
  error.
- Skill descriptions with YAML escapes, quotes or comments are shown correctly.
- `sk1ll.lock` is replaced atomically. Starting the daemon updates its
  systemd unit if the binary it names is gone and you haven't edited the unit.
- The server's import check accepts a pin to an abbreviated commit, and an
  overlong duration setting is an error instead of wrapping around.
- The app keeps the keyboard focus after an action removes the control that ran
  it, the command palette scrolls to the selected entry, results show above open
  dialogs, and failures stay until dismissed. **Rejoin in Settings** goes to the
  join code.
- Refresh in the app ignores stale replies. Searching the Assignment log from a
  later page waits for the new query before resetting the page.

## [0.3.0] - 2026-11-27

### Added

- `deploy/docker-compose.public.yml` and `deploy/Caddyfile` run the server
  behind Caddy with TLS for exposing it on the internet. Import checks there
  default to `github.com` only, and the admin token is optional.
- The server refuses a push whose pack is over `SK1LL_SERVER_PUSH_MAX_SIZE`
  (default `100m`), and limits failed join attempts to 10 in a burst, then one
  every 30 seconds, answering 429 past that.
- The server warns at startup while the admin token is set after a machine
  with fleet scope has joined, and while import checks may contact any host.
- Several config directories of one tool, such as a second Claude Code account
  started with `CLAUDE_CONFIG_DIR=~/.claude_2`: a `machine.toml` entry with
  `preset = "claude"` and `home = "~/.claude_2"` is a preset instance, which
  gets the preset's skills, rules, format and mode under that directory, its
  paths derived rather than written. `sk1ll harnesses add <name> --preset
  <preset> --home <dir>` adds one, and `sk1ll harnesses` shows what each is an
  instance of. `home` on a preset's own entry moves that preset.
- A Harness has a kind: the preset it is or is an instance of. A Rule's
  `harnesses: [claude]` reaches every Harness named or of kind `claude`.
- Config directories found in the environment: `CLAUDE_CONFIG_DIR`,
  `CODEX_HOME` or `COPILOT_HOME`, read by the `sk1ll` command and the app
  (the daemon rarely has your shell's variables), name a candidate preset
  instance. First-run setup offers it as on and writes its `preset` and
  `home`; anywhere else it is only listed (`sk1ll harnesses`, `--all`,
  Settings → Harnesses) until `sk1ll harnesses enable <name>` or **Enable**
  adds it after the usual preview. No directory is ever globbed. A candidate
  overlapping what the change would be refused for (a harness that is on, a
  preset that comes on once its directory exists, the skills repo, or a
  candidate offered before it) is listed with why, and not offered.
- A new Harness can start from another Harness's Assignment on the same
  Machine, both defaults and every toggle: `sk1ll harnesses add claude_2
  --preset claude --home ~/.claude_2 --copy-assignment-from claude` copies it
  before the first sync, so that sync places what `claude` has on, also on a
  joined Machine. Only a Harness that isn't synced into yet is seeded with a
  change, and `machine.toml` changes only once this Machine holds the copy.
  `sk1ll assign <harness> --copy-from <harness>` copies again later, also onto
  a Harness that is on (`--machine` for another fleet Machine's, refused if
  that Machine joined again since its report was read).
- Settings → Harnesses offers **Add another config folder** on each built-in
  preset: a folder, a name suggested from it and **Copy assignment from
  <preset>**, on by default when the preset is on. **Browse…** picks the
  folder with the system folder chooser, which the app opens; the page gets
  no file or dialog access. Instances show their tool and folder (Claude
  Code · ~/.claude_2) instead of Custom, and the Assignment matrix and Fleet
  mark each instance's tool.

### Changed

- Renaming a preset or a preset instance keeps its kind: the new entry is an
  instance (`preset = "<kind>"`) instead of a custom Harness with copied
  paths, and Rules naming the kind aren't reported as still routed to the old
  name.
- Changing the paths of an opt-in preset writes `preset = "<name>"` beside
  them instead of pinning all four settings.
- Machines report each Harness to the Server with its kind
  (`{"name", "kind"}`), and join requests carry the same. A Server and its
  Machines must be upgraded together.
- The Server's `copy-from` accepts a source or target Harness the Machine
  hasn't reported yet when the Machine copies within its own Assignment; it
  reads as the all-off column a reported Harness gets.

## [0.2.0] - 2026-11-26

### Added

- The app updates itself from the GitHub releases. It checks at startup
  (off in Settings) and shows the new release with its notes. **Update and
  restart** installs the signed `.deb`, restarts the Daemon into it and
  relaunches the app. Releases carry `latest.json` and the `.deb`'s updater
  signature.
  0.1.0 has no updater: install the 0.2.0 `.deb` by hand once, and later
  releases arrive through the app.
- `sk1ll status` in a terminal says when a newer release is out, checking at
  most once a day (`SK1LL_NO_UPDATE_CHECK=1` turns it off).
- The Server names its release on every response (`sk1ll-version`). A
  protocol mismatch is its own connection state, `incompatible`, which says
  the Server's release and which side to upgrade. The app warns when the
  Server is out of date or newer than this Machine, when a compatible Server
  runs an older release, and when the Daemon is older than the app.
  `sk1ll status` shows the Server's release.
- Keep mine for a Blocked pull in one step: `sk1ll pull --keep <items>` or
  `--keep-all`, and **Keep mine** in the app's Blocked notice, take the new
  Baseline and put this Machine's version of the clashing items back on top
  as Draft. A keep that is interrupted leaves your versions in recovery, and
  the next pull or reconcile reports each one for `sk1ll recover adopt`.
- `sk1ll harnesses disable <h> --take-out` (and `remove`), and **Take out and
  turn off** in Settings, take out what sk1ll placed in a Harness before
  changing `machine.toml`, and change nothing there if that fails.
- Sync removes a block instructions file it created once turning every rule
  off leaves it empty and untouched.
- List and clear orphan Assignment toggles in the desktop matrix or with
  `sk1ll fleet orphans` and `sk1ll fleet prune-orphans`.
- `sk1ll repair-ids` gives items that share an Item ID fresh ones in the
  Draft. Commit and Pull refuse duplicate Item IDs.
- `sk1ll harnesses rename <old> <new>` moves a Harness's Assignment
  and renames its table in `machine.toml`.

- Edit Personal Skill text files and Rules in the desktop Library, with a diff
  before overwriting a concurrent disk edit and a link to review the Draft.
- Choose a branch, tag or commit in Add Import. Preview upstream commits and
  changed files in Imports or with `sk1ll update <name> --dry-run`.
- Copy a joined Machine's Assignment from the CLI or Assignment matrix.
  Preview the changes, map Harnesses and undo individual changes in the log.
- Preview a Harness's rendered instructions and on-disk diff in Settings.
  **Sync now** shows a dry-run plan before applying from Settings or the
  command palette.
- Desktop notifications for Machine states that need attention, with an opt-out
  in Settings and `machine.toml`.
- Create a Rule from the desktop getting-started checklist and reopen the
  checklist from the command palette.
- Copy diagnostics and ready-to-paste join commands from the desktop app.
- Restart a systemd user Daemon from the desktop app after a local API mismatch.
- CLI commands to create join codes, remove Machines, and view or undo
  Assignment log entries.
- Shell completion generation with `sk1ll completions <shell>`.
- Join-code scopes. A `self` code limits the new Machine to its own
  Assignment, log entries and membership. `fleet` is the default and keeps
  existing Machines' access (ADR 0005). The CLI and app show when the code
  expires, and the Fleet screen shows each Machine's scope.
- Server settings for import checks: `SK1LL_SERVER_IMPORT_CHECKS=off` and the
  host allowlist `SK1LL_SERVER_IMPORT_HOSTS`. Skipped Imports are reported with
  a reason and shown on the desktop Imports screen.
- Change Harnesses after setup in Settings or with
  `sk1ll harnesses enable|disable|add|remove`. Preview which placements
  stay behind and what the next sync will place. Changes preserve
  `machine.toml` comments and report failed placements.
- `sk1ll assign <harness> --all on|off` sets every Skill and Rule and both
  defaults, including Baseline items the joined Machine has yet to pull.
  Settings offers to turn off the items before disabling a Harness so sync
  can remove managed placements.
- Opt-in presets for GitHub Copilot CLI (`copilot`), Cursor (`cursor`), Amp
  (`amp`), Kiro (`kiro`), Cline (`cline`) and Roo Code (`roo`), and Gemini's
  skills directory (`~/.gemini/skills`). They sync only while
  `machine.toml` enables them (`enabled = true`; for gemini,
  `skills = "~/.gemini/skills"`), so an upgraded machine syncs only where it
  did before. First-run setup enables the ones it finds and you keep;
  elsewhere they are listed as available. An existing custom harness with
  such a name keeps its own paths.
- `sk1ll harnesses --all` also lists disabled Harnesses, available presets
  and presets that were not detected.
- Settings shows the resolved `machine.toml` path and opens it in the
  preferred editor.

### Changed

- Every `sk1ll` command goes through the daemon's engine: the running
  daemon's, else one the command runs in its own process (ADR 0008). Without
  a daemon, commands now sync the harnesses as the daemon would, `fleet`
  commands work, and a joined Machine connects to the server only for
  Assignment writes, renames and unmanaged Adopt. The CLI needs Unix.
- Assignment toggles use Item IDs. Renaming a Skill or Rule preserves its
  Assignment on every Machine. Item IDs are always explicit: the daemon and
  mutating commands write a fresh ID to any item that lacks one, so an item
  deleted and re-created, by hand or through sk1ll, starts from the
  defaults.
- Pull rolls forward: it replays unpushed commits without touching the
  working tree, then updates only the paths the new Baseline changes. An
  interrupted Pull is finished by the next `sk1ll pull` or Daemon refresh,
  and content it replaced goes to the recovery area. sk1ll needs Git 2.40
  or later.
- A Daemon sends its Machine's Assignment writes over the same WebSocket
  as status, so Adopt reports its Draft before enabling it.
- The skills repo no longer supports git filter drivers (Git LFS): the
  server has no LFS endpoint. A pull onto a Baseline that writes a file
  through one stays Blocked and says to remove `filter=` from
  `.gitattributes`, and the server refuses such a push. Pull, the clone and
  the first Baseline run no filter driver. Imports keep their LFS handling.

- Add Import and `sk1ll add --list` show file sizes and warn about scripts,
  executable files, binaries and files over 1 MiB.
- Machines that joined with a `self` join code get `403` for creating join
  codes or managing other Machines.
- The server accepts pushes only to the baseline branch, the one HEAD names
  when it starts; pushes to tags, other branches, refs under the branch's name
  or `refs/replace/` are refused, also by a `pre-receive` hook the server
  writes over on every start. Replacement refs already in the repo are ignored
  and logged at startup.
- The server refuses to start when the repo's HEAD is detached or names
  something outside `refs/heads/`, and says how to fix it. Changing HEAD needs
  a restart.
- CLI setup explains how to join as the first machine and shows manual sync commands when the daemon is skipped.
- `sk1ll sync --force` help lists managed instruction blocks, skill copies, and rule files.
- `machine.toml` is written through a temporary file only sk1ll created,
  and only if the file is still exactly as read (bytes, identity and
  permissions); it keeps its permissions and symlink. See known limitations
  for the instant between that check and the rename.
- Sync's own bookkeeping (rules and links indexes, the assignment cache) is
  staged the same way, never through whatever holds the temporary name.
- Harness paths may not contain `..`, and locations may not be nested in one
  another. The home directory, `/` and the repo are compared where paths
  resolve. See the configuration docs for rewriting an existing entry.
- Sync treats a rule file replaced by a symlink, or anything that isn't a
  plain file, as someone else's, even when its text is identical, and never
  blocks on a FIFO there.
- A dangling symlink at the assignment snapshot is an error, not a missing
  snapshot.

### Removed

- The pull's filter-driver conversion cache (`.git/sk1ll-pull-filtered/`)
  and its retries.
- The `inventory` WebSocket frame, which nothing sent since every command
  runs through an engine that reports full status.
- Push-time toggle sweeping and the Restore notification outbox.
- Assignment copying during item rename and its offline override.
- Compatibility fallbacks for older Assignment and join-code formats.

### Fixed

- Recovered content: the original of an adopted unmanaged skill can be
  adopted (back into that skill) and its diff shows, where both failed for
  want of a target. Content Adopt can't place is reported as not adoptable,
  and the app offers only Discard and a diff against nothing. An original
  holding what the copy left out (a `.git`, extended attributes) stays as
  changed content, and Recover Adopt keeps it.
- After **Overwrite** (or `sync --force`) of a hand edit, the kept copy is
  listed only as recovered content: `GET /conflicts` lists Harness
  conflicts alone, and `POST /sync` returns changed recovery entries as
  `kept`. It is marked `overwritten` and **Overwritten** in the app: it
  stays until adopted or discarded, but no longer makes the Machine a
  Conflict, in its status, the Fleet's count or the badge.
- A clean pull no longer leaves a permanent recovery entry for each file it
  replaced: an entry for a file that held exactly what checking out the old
  commit writes is a routine copy, pruned after the grace period once the
  pull is finished. A write since, other bytes (an edit inside an expanded
  `$Id$`), a mode or an extended attribute Git can't restore keeps it,
  changed.
  The app marks recovered content **Changed** or **Unchanged**.
- Adopt keeps the repo version it replaces as changed recovery content
  unless that was exactly the committed version (of a skills repo in a Git
  subdirectory too), so a Draft edit or deletion it replaces is never
  pruned, and Recover Adopt puts it back into its item. It no longer prunes its own input on the way,
  and refuses a recovered rule or instructions file that isn't UTF-8
  instead of rewriting it with replacement characters.
- The recovery grace period runs from when a displacement completed, and no
  recovery entry is pruned before it is over: `SK1LL_DISPLACED_MAX` and the
  size cap that pruned young entries are gone.
- The app's Conflicts badge counts what the Fleet table's Conflicts column
  counts: Harness conflicts and recovered content holding a change, not
  routine copies.
- A harness enabled on a joined Machine starts all off, as the Server
  assigns it. Before, the first sync placed every item in it and took them
  all out into recovery once the Server's column arrived, and the Settings
  preview listed everything as placed.
- Taking out a harness whose instructions file sk1ll created no longer
  leaves an empty file behind after an Overwrite of a hand edit to its
  block.
- CLI messages: `sk1ll status` says when the Machine is Blocked (and how
  to clear it), behind, or had a push refused; `sync` exits non-zero while
  it leaves conflicts alone and `sync --force` says which recovery entry
  kept each edit; status and sync print rules the same way
  (`rule git -> <path>`); every duplicate Item ID error suggests
  `sk1ll repair-ids`; renaming a harness onto one that exists no longer
  suggests `--replace`, which can't help there, and `harnesses rename`
  accepts `--yes`; empty `SK1LL_*` variables count as unset; a `--repo`
  that isn't there is named as missing; `sk1ll init` beside a daemon for
  another repo says so; `fleet log` prints dates and readable causes; the
  `recover` subcommands and their `<ID>` have help; a standalone commit
  without `origin` no longer tells you to push to a fleet; adopting a rule
  no longer adds a blank line after its frontmatter.
- The recovery area's index and the import cache follow `SK1LL_STATE_DIR`
  and the new `SK1LL_CACHE_DIR` (and the daemon's configuration) instead of
  always the platform's directories. The test suite no longer writes under
  the real home directory, and `scripts/check-test-home.sh`, which CI runs,
  fails if any test does.
- Restoring both sides of a case-only Skill or Rule rename on a
  case-insensitive filesystem puts the Baseline's spelling back, even when
  the directory holds an ignored file, with no-replace renames that move
  everything in it along.
- A commit can repair Item ID metadata the Baseline can't read (a manifest
  committed as invalid TOML, a rule with broken frontmatter): it is checked
  against the rest of `HEAD`, and the tree it makes is checked strictly.
- `sk1ll adopt` of a hand edit finds its target by the Item ID the
  placement recorded, as recovery's Adopt does: an edit to the harness copy
  of a skill or rule renamed since goes into the renamed item instead of
  recreating the old name. An ID that leads to no item, or to several, is
  refused with what was found.
- `sk1ll commit` refuses a tree the server would refuse for good (items
  without an Item ID of their own, files through a filter driver), with the
  server's own check and message. A push the server refuses anyway is no
  longer reported as queued or retried after a pull: the command fails, and
  status, `sk1ll fleet` and the app show *push refused* with the reason
  until a fix is committed on top.
- Rewriting a block instructions file (a rule toggled or changed) no
  longer leaves a recovery entry that is never pruned each time; only a
  forced rewrite of a block edited by hand keeps the old file, marked
  changed, until it is adopted or discarded.
- `sk1ll draft`, `sk1ll conflicts` and `sk1ll recover list` only read:
  without a daemon they no longer write missing Item IDs or sync the
  harnesses, they answer beside another engine (a daemon for another repo
  included), and their Draft, conflicts and recovery entries are planned in
  memory. On a joined Machine they read another selected repo as a
  standalone one.
- `sk1ll commit` of an item the pull is Blocked on no longer says the daemon
  pushes it when it can: the pull before the push turns such a commit back
  into Draft, and the command fails saying so and how to go on.
- A Blocked Machine that committed the clashing item could only get out
  with `git reset`: pull refused it with a hint to commit or restore, and
  restore found nothing in the Draft. Pull now turns an unpushed commit
  that conflicts with the new Baseline (and the commits after it) back into
  Draft changes, moving only the branch, and is Blocked on them as on any
  Draft clash. Restoring an item a pull is Blocked on keeps your version in
  recovery, to bring back with `sk1ll recover adopt` after the pull. Every
  Blocked message in the CLI, the push error and the app now gives that
  route.
- The daemon starts when its state file holds a pull record it can't read
  (a pending pull another version recorded without its Baseline): it drops
  that record with a warning and derives the pull's state from its journal
  and `HEAD`.
- A conflict's diff requested while the daemon was busy no longer answers
  that the conflict is gone.
- Daemon state writes use exclusive private staging files. Failed desktop
  notifications keep their retry schedule across Daemon restarts.
- The Library keeps unsaved text through a Daemon disconnect and restores
  keyboard focus when editing ends.
- Reviewed Import updates require a dedicated Daemon route. Harness Apply
  reports when either client or Daemon is too old for a fingerprint. Reviewed
  Sync verifies staged copies before publishing and requests a new preview if
  the staged bytes changed. The new preview shows completed placements and
  earlier errors. Settings can open `machine.toml` even when it fails
  to parse.
- The development GUI shows historical file contents after a working-copy save.
- Assignment edits check revisions. Copy Assignment can recover from a
  conflict within the same dialog.

- When local edits prevent an Import update, the desktop app offers to fork
  the Import or overwrite the edits after confirmation.
- Machine entries in the desktop command palette open the selected Machine.
- Desktop messages identify origin for standalone pushes, explain when Fleet
  deletions reach other Machines, and clarify how to join as the first Machine.
- A push queued behind its Machine's removal is refused with `401`, and a
  removal waits for a push in progress. A delayed WebSocket upgrade or
  revocation for a removed token can't end a rejoined Machine's session.
- An empty repo whose unborn HEAD named another branch takes pushes to the
  `main` branch the server creates in it.
- Server reads of the repo ignore replacement objects, so a replacement ref
  can't change what the server sees in the baseline.
- A Machine removal whose request goes away keeps pushes out until the
  removal is stored.
- Server writes check the caller's token and scope again inside their
  transaction, so a request racing its Machine's removal or a rejoin with a
  `self` code can't use the old scope.
- Import checks with `SK1LL_SERVER_IMPORT_HOSTS` refuse sources with percent
  escapes before the path or unusual ssh user names, and run `git ls-remote`
  without the server's git and ssh configuration, so neither can lead them
  to an unlisted host.
- Daemons are told when skipped or failed import checks change, so the
  desktop Imports screen shows newly skipped Imports.
- A set but empty, blank or non-UTF-8 `SK1LL_SERVER_IMPORT_HOSTS` stops the
  server from starting instead of allowing any host.
- The `curl` join-code example in the fleet guide prints a `self` code only
  when the server confirms the scope.
- Join codes are invalid from their `expires_at` second on, matching the
  reported expiry.
- The Assignment matrix loads and retries each Machine independently.
  Bulk changes apply only at the displayed revision. Undo checks the
  revision and registration again, and skips Machines that left, rejoined
  or changed. The Server assigns a new registration ID at each join so
  the matrix can discard late replies from a prior membership.
- A batch Import tries every selected skill instead of stopping at the first
  failure, even when the Daemon was unreachable for one, shows each as added,
  not added or not attempted (after Stop), reads back what reached the Draft
  and lets you retry only the rest. A failed response counts as added only
  when the Import's source, path, ref and locked commit match, and a retry
  checks the names with the Daemon first. A name taken since fails on its own
  while the others are still added, and a clash remembered from the last
  check never disables Retry.
- An interrupted Adopt can be resumed from the Library. `GET /skills` marks
  the unmanaged variant that matches the existing personal copy as
  `resumable`; other variants stay blocked.
## [0.1.0] - 2026-11-17

The first release, for private testing. Linux only for the desktop app, the
daemon and fleets; the CLI also builds elsewhere in standalone mode.

### Added

- One git repo for skills and rules: personal skills, imports vendored from a
  git source and pinned in `sk1ll.lock`, and project-agnostic rules rendered
  in file-name order. It lives in `~/.local/share/sk1ll/repo` unless another
  is picked.
- `sk1ll add` imports a skill from a GitHub repo, folder or `SKILL.md` link,
  `github:owner/repo`, a git URL or a local path; `--list` shows what a
  multi-skill repo holds. `update`, `remove` and `fork` manage imports.
- Sync into Claude Code, Codex, OpenCode, Gemini and custom harnesses. Sync
  edits only what it placed, reports hand edits as conflicts, and moves
  displaced content to a recovery area instead of deleting it.
- Draft and baseline: uncommitted changes apply on this machine right away;
  `draft`, `diff`, `commit`, `push`, `restore` and `pull` work per item, and
  `pull` never merges.
- Standalone operation without a fleet, with machine-local assignment.
- Fleets: a self-hosted server (Docker) as the only git remote, holding each
  machine's assignment and its log, with single-use join codes, per-machine
  tokens and revocation. A daemon on each machine pulls as soon as another
  machine pushes and keeps working offline.
- The desktop app (Tauri): Fleet, Assignment matrix, Draft, Conflicts,
  Imports, Skills, Log and Settings screens, light and dark themes, and
  editor launching with installed editor icons.
- Guided first-run setup: `sk1ll setup` and the app's setup wizard create a
  standalone repo, join a fleet or start one, choose harnesses and install
  the daemon as a systemd user service.
- The sk1ll skill, which teaches agents to add skills with the CLI. A copy
  ships inside `sk1ll`: if its link can't be fetched, `sk1ll add` installs
  that copy as a personal skill.
- Protocol versions between the server and daemons, and between the daemon
  and the CLI or app: a mismatched peer is refused with an explanation
  instead of being misread.
- `--version` on every binary, `/healthz` and the app's Diagnostics name the
  release and the commit it was built from.

[1.0.0]: https://github.com/0xV1p3r/0xSk1ll/compare/v0.5.0...v1.0.0
[0.5.0]: https://github.com/0xV1p3r/0xSk1ll/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/0xV1p3r/0xSk1ll/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/0xV1p3r/0xSk1ll/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/0xV1p3r/0xSk1ll/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/0xV1p3r/0xSk1ll/releases/tag/v0.1.0
