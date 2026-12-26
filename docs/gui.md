# Desktop GUI

`sk1ll-gui` is a Tauri v2 desktop app. Release builds target x86_64 Linux. It talks only to the local daemon over its socket, so the daemon must be running. Without a fleet, it manages a standalone repo. It supports light, dark and system appearance.

## First run

1. **Start the daemon.** If the daemon isn't running, the app offers to start it. With a systemd user manager, it installs `deploy/sk1ll-daemon.service` with `ExecStart` pointing at the `sk1ll` it found, then enables and starts it. An existing systemd unit is used as it is. Without a user service manager, it runs `sk1ll daemon` in the background until you log out. The background process logs to `~/.cache/sk1ll/daemon.log`. See [Run the daemon](fleet.md#run-the-daemon) for service logs and commands. It looks for `sk1ll` next to the app, then on `PATH`, then in `~/.local/bin` and `~/.cargo/bin`. With a custom `SK1LL_DAEMON_SOCKET`, it only shows the commands.
2. **Choose how to use this machine.** While the machine has no repo, a setup wizard replaces the app:
   - *Only this machine* creates a standalone repo.
   - *Join a fleet* takes the server URL and a join code from another machine.
   - *Start a new Fleet* takes the URL and admin token of a [deployed Server](fleet.md#deploy-the-server). The daemon uses the token once to create a join code, joins with it, and doesn't store the token.
3. **Choose harnesses.** The wizard lists the detected harnesses and saves the ones you turn off as `enabled = false` in `machine.toml`. It waits for each choice to save before moving on and shows any save error on this step. It offers the opt-in presets it finds as on, and enables the ones you keep when setup ends (see [Opt-in presets](configuration.md#opt-in-presets)). Config folders that `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `COPILOT_HOME` in the app's environment point at are listed too, on unless they overlap a harness; Continue adds the kept ones to `machine.toml` (see [Found in the environment](configuration.md#found-in-the-environment)). Later, change them in Settings, which previews what each change leaves in the harness (see [Changing harnesses](configuration.md#changing-harnesses)).
4. **Pick a starting assignment.** A machine that joins without copying another machine's assignment starts with everything off. The app then offers to turn on everything, including Baseline items the machine hasn't pulled yet and the defaults for items added later, or to open the assignment matrix. If a harness fails to save or sync, it lists the failures before you continue.

`sk1ll setup` asks the same questions on the command line. It goes through the daemon if one is running, otherwise through the engine it runs itself, and at the end it offers to install and start the service. Answers come from standard input, so it can be scripted.

After the wizard, the Library shows a getting-started checklist: add a skill or rule, adopt unmanaged skills (optional), commit the draft and, on a fleet, add another machine. The commit step is done once this Machine commits a Draft in standalone mode or pushes a commit to the fleet. It goes away when every required step is done or you dismiss it. Choose **Show getting started** in the command palette to bring it back, including on Machines set up before the checklist existed.

## Screens

The app opens on **Library**. The number beside **Fleet** counts machines that are offline, blocked or in conflict.

Open a skill or rule and expand **Where it’s used**. For each Harness on this Machine it shows whether the item is on and whether that was set for the item or follows a default, why the item doesn't apply if it doesn't, where it is placed, and each issue with what to do about it. `sk1ll explain` [prints the same](cli.md#explain-an-assignment). If the Assignment is stale because the Server can't be reached, or hasn't arrived yet, it says so.

**Other Machines** shows where each one last matched or wrote the item, and what to do if it is behind, Blocked or in Conflict. An offline machine shows its last report, marked as such. **Unknown** means the machine could not confirm placement or runs an older version. **None** means the sync confirmed no placements. A tool may need a restart to pick up a file.

The baseline identifies the repository commit. Draft and unpushed badges show changes to this item. If another machine renamed it, you’ll see its name there.

To copy an Assignment within a Fleet, open the target Machine's header menu in the Assignment matrix and choose **Copy Assignment from…**. Select a source Machine and confirm the Harness pairs. Matching names are selected by default. Replace copies defaults and explicit toggles, while Merge fills unset toggles and keeps the target defaults. The preview lists every change (harness, item, before and after) before you confirm. If either Assignment changes, the dialog reloads the Harness mapping and asks you to preview again. You can undo individual changes in the Assignment log.

### Search and filter

Search matches names, descriptions and tags as you type. From two characters on, it also looks inside every text file of your Skills, Imports, Rules and Unmanaged skills, and shows the matching lines with their file. Case doesn't matter. With several words, one file has to contain each word that the item's name, description and tags don't. Binary files, files over 1 MiB and symlinks are skipped, and one search reads at most 32 MiB; the Library says so when it stopped there. An item you deleted in the Draft is searched as it was last committed. Choose a match to open the file at that line. `sk1ll search` [does the same](cli.md#search-and-tag) in a terminal.

Narrow the list by type, tag and Harness. Filters combine with the search.

### Diagnostics

The Library runs the same checks as [`sk1ll lint`](cli.md#check-the-repo). An item with findings has a badge with its errors, warnings or possible issues. Open the item to read each one with what to do about it, and choose its file name to open that file at the line. **Has diagnostics** narrows the list to those items. Problems with the repo itself, or with an item too broken to be listed, are shown above the list.

### Tags

Add and remove tags on a Skill, Import or Rule in its detail view, or with [`sk1ll tag`](cli.md#search-and-tag). Tags are lowercase, up to 40 characters, and an item can have 20. They are saved in `tags.toml` in the skills repo, never in the item's own files, so an Import stays as its source has it. The change shows in Draft as `other:tags.toml`; commit and push it to share the tags with the Fleet. Tags stay with an item when you rename or fork it. Unmanaged skills can't be tagged until you adopt them.

The header shows the machine and its server connection. If the daemon stops, a reconnecting screen with start instructions covers the app. Open dialogs, unsaved text and selections are still there when it returns. Revoked machines and machines waiting for assignment get a banner. Fleet data refreshes on daemon events and every 15 seconds. Standalone machines hide Fleet and the assignment log. Their Assignment belongs to this Machine and is saved in `assignment.json`.

| Screen | What you can do |
|---|---|
| Fleet | See each Machine’s status and Scope, create join codes and remove Machines with typed confirmation. Choose a Machine in the command palette to open its details. |
| Library | Browse Personal Skills, Imports, Rules and Unmanaged skills. Search covers names, descriptions, tags and the text inside Skills and Rules (see [Search and filter](#search-and-filter)). Edit Personal Skill text files and Rules in place or open them in an external editor. Use Ctrl/Cmd+S to save, then Review in Draft. Unsaved edits stay open if the Daemon disconnects, or if the item is renamed or deleted elsewhere, and closing the window asks before it discards them, or changes that are still being saved. If a file changed on disk, discard your edits and reload it, or review the diff before overwriting. Create, rename and delete Skills and Rules, fork Imports, adopt Unmanaged skills, and compare variants. An adoption that stopped half-way offers Resume adoption. Renaming keeps the item's Assignment across the Fleet and works offline. |
| Assignment | Use **Copy Assignment from…** in a Machine’s header to preview and copy another Machine’s Assignment. A preset instance's column carries a small badge naming its tool (Claude Code), as do the Harnesses in Fleet's Machine details and in This Machine's Assignments. Toggle items per harness, grouped by machine, and set the defaults for new skills and rules. Explicit and inherited values look different. Each machine's assignment loads on its own: one still loading shows placeholders, one that fails shows its error and a Retry in its column, and bulk changes and undo skip both. After a toggle, bulk change or change of defaults, **Undo** stays available for ten seconds on any screen. Writes check the displayed revision. Bulk Undo also checks that each Machine is still under the same registration. The orphan count is below the matrix. **Clear** lists the items, Machines, and Harnesses you can clear before you confirm. |
| Draft | Pick items, read unified diffs, edit the prefilled commit message, commit (Ctrl/Cmd+Enter in the dialog), push, and pull when Blocked. **Restore** acts on the selected items, and the header checkbox selects all of them. What it discards is kept in Conflicts → Recovered content until you **Adopt** or **Discard** it; **Discard all** there deletes everything listed after confirming. Your selection and edited message are kept while you visit other screens. The Blocked notice lists each clashing item with **Keep mine** and **Restore**, and **Keep mine for all** when there are several. Keep mine confirms first: it pulls the new Baseline and puts your whole file back on top as Draft, overwriting the other Machine's change to it. Afterwards it names what it kept and opens its diff, to review before you commit. If it was interrupted, your versions stay in Recovery: an **Interrupted Keep mine** notice lists each one with its `sk1ll recover adopt` command until you adopt or discard it (and its notes until you choose **Dismiss notes**), and Conflicts → Recovered content lists them with **Adopt**. Restore takes the Baseline's version (yours is kept in Recovery). |
| Conflicts | Adopt or overwrite harness edits, and adopt or discard recovered copies. In the diffs, green `+` lines are the harness's or recovered version and red `-` lines are the Draft's, so green is what Adopt would add. The CLI prints this diff the other way round. A recovered copy is marked **Changed** (it holds an edit, so it needs you), **Overwritten** (your edit that you chose to overwrite, kept until you adopt or discard it) or **Unchanged** (as sk1ll set it aside; routine copies are pruned after ten minutes), and offers Adopt only where sk1ll can tell which item it belongs to. The sidebar badge counts harness conflicts and changed copies, but not overwritten ones, as the Fleet table's Conflicts column does |
| Imports | Resolve a link to preview Skills, file warnings, and total sizes. Use **Advanced** to choose a branch, tag or commit. Expand **Upstream changes** on an available update to see up to 50 commits and the changed files in that Skill. Update and Overwrite check the upstream commit shown in the preview. If it moved, review the refreshed preview. If the running Daemon lacks support for reviewed updates, restart it before retrying. Fork a modified Import to keep local edits. Updating or removing it requires a confirmation that explains which files or edits will be discarded. Additions and updates land in the Draft. A batch tries every selected skill on its own, even after one fails, and lists each as added, not added (with the error) or not attempted (after Stop). It then reads back what reached the draft: a failed response counts as added only if an import with the same name, source, path, ref and locked commit is there. Every retry checks the names with the daemon again first: a name taken meanwhile fails on its own while the rest are added, and a clash from the last check never disables Retry. |
| Log | Browse assignment changes, newest first. **Undo** sets an entry's previous value again and adds a new entry |
| Settings | Use **Desktop notifications** to control the Daemon’s alerts. **Preview instructions** in an enabled Harness's **…** menu shows the full proposed file text and diffs against disk. In the Harnesses panel, turn Harnesses on or off, or add, edit or remove them after a preview of what stays in the harness and what sync places. When turning off or removing a Harness would leave what sk1ll placed behind, the preview offers **Take out and turn off** (or **Take out and remove**): it sets the Harness's items off in the Assignment, lets sync take out what it placed (into Recovery; copies edited by hand stay), and changes `machine.toml` only if nothing managed is left. If something stays, Settings lists it with the errors and leaves the Harness as it is, its items off, so Take out can be retried. **Leave in place** makes the change on its own, which never removes anything. If the preview is refused, **Back** returns to the form with what you entered. Applying asks for a fresh preview if `machine.toml` changed meanwhile. Restart or upgrade the Daemon if it cannot provide a Harness preview fingerprint. Failed placements are listed afterwards. Opt-in presets found on this machine but not enabled are listed as available, with **Enable**, and so are config folders found in the app's environment, which **Enable** adds as preset instances. **Add another config folder** in a built-in preset's **…** menu adds a [preset instance](configuration.md#several-config-directories-of-one-tool): choose the folder with **Browse…** (the system folder chooser, which the app opens for the page; the page itself gets no file or dialog access) or type it, absolute or starting with `~/`, keep or change the name the Daemon suggests from it, as it names a folder [found in the environment](configuration.md#found-in-the-environment) (`~/.Claude Work` is `claude-work`; lowercase letters, digits, `-` and `_`), and keep **Copy assignment from <preset>** on to start it with that Harness's Assignment rather than everything off (on by default when the preset is on; one that is off has nothing to copy). The Daemon derives its paths from the preset under the new folder: subfolders of the preset's folder move with their format, others fall back to the preset's own layout and format, and the mode is the preset's as this Machine has it. The preview's sync plan uses the copied Assignment. Instances show their tool and folder (Claude Code · ~/.claude_2) in place of Custom, and editing one keeps its preset and folder. **Add skills** enables Gemini's skills directory. Open `machine.toml` in the preferred editor, including when Settings cannot parse it. Join a Fleet from a standalone Machine, or rejoin after the Server revokes or rejects the Machine’s credential. Create single-use join codes and copy connection and version details with **Copy diagnostics**. |

In standalone mode, commits stay local. Push and Pull use the repo's own `origin`; without an origin the app hides them. If there is no repo yet, the setup wizard creates it. The repo comes from `SK1LL_REPO`, the nearest `sk1ll.toml` above the daemon's working directory, or the default repo location, `~/.local/share/sk1ll/repo`.

Choose **Sync now** in the header or the command palette to review planned creates, updates, removals, and conflicts. **Apply** checks the reviewed plan. If the plan changed, the dialog shows the new plan and asks you to confirm again. Resolve conflicts in the Conflicts screen. Each Adopt or Overwrite applies to the Skill, Rule or instructions block shown on its card. Adopt is available for Skills and Rules.

Items that aren't in the applied baseline carry an `Unpushed` or `Draft only` badge, and you can only assign them on this machine.

The command palette also opens Skills and Rules by name and switches the theme.

Assignment toggles update the screen before the daemon replies and roll back if it reports an error. Toggles made while one is saving are queued and saved in order. Commit and Restore record the selected items and their content fingerprints. The Daemon checks them before it acts, and Commit again once git has read the files. An edit saved after Restore's check goes to Recovered content with the rest. If a selected item has changed, the app reloads the Draft and asks you to review it again. The GUI never retries a mutation on its own.

In the Library, a deletion affects this Machine's Draft immediately. Other Machines pick up the deletion after you commit and push it and they sync.

In a Fleet, create a join code from Fleet, Settings or the getting-started checklist. Copy the code or the ready-to-paste `sk1ll join <server-url> <code>` command. Before creating it, choose what the new Machine may manage: **Whole Fleet** (create join codes, change any Machine's Assignment, undo any log entry, remove any Machine) or **Only itself** (its own Assignment, log entries for itself, and removing itself). See [Scopes](fleet.md#scopes). The code works once, and the dialog shows exactly when it expires (24 hours by default, set by the Server's [`SK1LL_SERVER_JOIN_CODE_TTL`](fleet.md#machine-status)). The Fleet screen marks Self-only Machines and shows each Machine's scope in its details. A Self-only Machine can't create join codes and only offers Remove for itself.

The Imports screen marks Imports the Server didn't check under its [import check settings](fleet.md#import-checks) as *Not checked by Server*, with the reason. **Check now** checks them from this Machine.

When an upgrade leaves the app and Daemon on different local API versions, the connection screen offers **Restart daemon** for a running systemd user service on the default socket. It shows terminal instructions for other setups.

The header warns about versions too:

- **Server is out of date** or **This app is out of date**: the Server speaks another protocol, so the Daemon can't connect. The banner names the Server's release and which side to upgrade. For an old Server it gives the `docker compose` command that runs this Machine's release.
- **The Server runs an older release**: the two still work together. Dismiss it to hide it until the Server changes release.
- **The Daemon still runs …**: the Daemon is on an older release than the app, for example after an update it hasn't restarted into. **Restart daemon** restarts the user service.

## Updates

The release `.deb` updates itself from the GitHub releases. It checks once at startup. Turn that off, or check by hand, under Settings → App updates, or choose **Action: Check for app updates** in the command palette. A newer release shows in the header with its release notes. **Update and restart** downloads the package, checks its signature, installs it (the system asks for your password), restarts the Daemon's user service into the new `sk1ll`, and relaunches the app. With unsaved Library edits, it asks before discarding them. **Skip this version** hides that release until a newer one comes out. A Daemon that isn't the user service keeps running the old release, and the app offers **Restart daemon** once it relaunches. Other builds, such as `pnpm tauri dev` or `--no-bundle`, never check.

`sk1ll status` in a terminal says when a newer release is out. It asks GitHub at most once a day and caches the answer; after a failure it tries again an hour later at the earliest. Set `SK1LL_NO_UPDATE_CHECK=1` to turn that off.

## Run it

Install Rust, pnpm and the Tauri v2 prerequisites. That includes GTK3 and WebKitGTK 4.1. Then start the daemon (or let the app start it) and the app:

```sh
systemctl --user start sk1ll-daemon    # or: sk1ll daemon
cd crates/sk1ll-gui/ui
pnpm install
pnpm tauri dev
```

Set `SK1LL_DAEMON_SOCKET=/absolute/path/to/daemon.sock` to use a different daemon. The app runs once per socket: starting it again from the desktop's launcher focuses the open window. On Wayland, one started from a terminal may only mark the window as wanting attention, because the desktop lets a window come forward only for a launch it started. It keeps the window's size in `~/.config/app.v1p3r.sk1ll.desktop/window.json`. Set `SK1LL_GUI_TRACE=1` to log command names and outcomes, without payloads.

To try it against a throwaway fleet, use `scripts/dev-fleet.sh --gui` (see [Development](development.md#isolated-dev-fleet)).

## Build

```sh
cd crates/sk1ll-gui/ui
pnpm build                      # the app embeds ui/dist, so build this first
pnpm tauri build --no-bundle    # produces target/release/sk1ll-gui
```

The release `.deb` adds `src-tauri/tauri.release.conf.json`, which bundles the `sk1ll` CLI next to the app. Copy a release `sk1ll` to `src-tauri/binaries/sk1ll-<target triple>` first:

```sh
cargo build --release -p sk1ll-cli
mkdir -p ../src-tauri/binaries
cp ../../../target/release/sk1ll ../src-tauri/binaries/sk1ll-$(rustc --print host-tuple)
pnpm tauri build --config src-tauri/tauri.release.conf.json   # target/release/bundle/deb/
```

## Layout

- `crates/sk1ll-gui/src-tauri` is the `sk1ll-gui` workspace member. It holds thin commands that forward to the daemon client and one task that forwards the daemon's server-sent events and reconnects. The Unix gating lives here.
- `crates/sk1ll-gui/ui` is React, TypeScript, Vite, Tailwind and shadcn/ui, built with pnpm. `ui/src/types.ts` is the hand-written copy of the daemon's serde types.
