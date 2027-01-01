# Desktop GUI

`sk1ll-gui` is a Tauri v2 desktop app. Release builds target x86_64 Linux. It talks only to the local daemon over its socket, so the daemon must be running. It supports light, dark and system appearance.

## First run

1. **Start the daemon.** If the daemon isn't running, the app offers to start it. With a systemd user manager, it installs `deploy/sk1ll-daemon.service` with `ExecStart` pointing at the `sk1ll` it found, then enables and starts it. An existing systemd unit is used as it is. Without a user service manager, it runs `sk1ll daemon` in the background until you log out. The background process logs to `~/.cache/sk1ll/daemon.log`. See [Run the daemon](machines.md#run-the-daemon) for service logs and commands. It looks for `sk1ll` next to the app, then on `PATH`, then in `~/.local/bin` and `~/.cargo/bin`. With a custom `SK1LL_DAEMON_SOCKET`, it only shows the commands.
2. **Choose how to use this machine.** While the machine has no repo, a setup wizard replaces the app:
   - *Start a new skills repo* creates a new repo.
   - *Connect to another Machine* links one over SSH and takes a copy of its repo. See [Connect two Machines](machines.md#connect-two-machines).
   - *Copy from a Git remote* clones a repo and keeps the remote as this Machine's backup.
3. **Choose harnesses.** The wizard lists the detected harnesses and saves the ones you turn off as `enabled = false` in `machine.toml`. It waits for each choice to save before moving on and shows any save error on this step. It offers the opt-in presets it finds as on, and enables the ones you keep when setup ends (see [Opt-in presets](configuration.md#opt-in-presets)). Config folders that `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `COPILOT_HOME` in the app's environment point at are listed too, on unless they overlap a harness; Continue adds the kept ones to `machine.toml` (see [Found in the environment](configuration.md#found-in-the-environment)). Later, change them in Settings, which previews what each change leaves in the harness (see [Changing harnesses](configuration.md#changing-harnesses)).
4. **Review what goes where.** A repo that came from another Machine or a clone places nothing until you confirm the harness selection. This page replaces the app until you do.

`sk1ll setup` asks the same questions on the command line. It goes through the daemon if one is running, otherwise through the engine it runs itself, and at the end it offers to install and start the service. Answers come from standard input, so it can be scripted.

After the wizard, the Library shows a getting-started checklist: add a skill or rule, commit the draft and, optionally, adopt unmanaged skills, connect another Machine and set up a Git backup. The commit step is done once this Machine commits a Draft. It stays until you dismiss it or every step is done, the optional ones too. Choose **Show getting started** in the command palette to bring it back, including on Machines set up before the checklist existed.

## Screens

The app opens on **Library**. The number beside **Machines** counts requests to be linked and linked Machines that need attention.

Open a skill or rule and expand **Where it’s used**. For each Harness on this Machine it shows whether the item is on and whether that was set for the item, follows a collection or follows a default, why the item doesn't apply if it doesn't, where it is placed, and each issue with what to do about it. `sk1ll explain` [prints the same](cli.md#explain-an-assignment).

**Other Machines** shows where each linked one last matched or wrote the item, and what to do if it is behind, Blocked or in Conflict. An offline Machine shows its last report, marked as such. **Unknown** means the machine could not confirm placement or runs an older version. **None** means the sync confirmed no placements. A tool may need a restart to pick up a file.

Draft and **Not backed up** badges show changes to this item. If another machine renamed it, you’ll see its name there.

To copy an Assignment, open the target Harness's header menu in the Assignment matrix and choose **Copy Assignment from…**. Pick the source Harness, on this Machine or a linked one. The dialog lists every default and toggle that changes before you confirm. The copy replaces the target's defaults and toggles, matches items by Item ID, and can be undone while the target's Assignment hasn't changed since.

### Collections

A collection is a named group of Skills, Imports and Rules that you turn on or off in a Harness as one. Create one on the **Collections** screen, search for its members and add them. An item can be in several collections. The screen lists each collection with its members and the Harnesses it is set in; search finds a collection by a member too.

What is in a collection is saved in `collections.toml` in the skills repo. A change shows in Draft as `other:collections.toml`, and linked Machines get it after you commit. Where a collection is on is part of each Machine's Assignment and stays on that Machine.

Open a collection to set it per Harness to **On**, **Off** or **Not set**. The text below says which members each choice turns on or off. Three rules decide whether an item is on, the strongest first:

1. What is set for the item itself in that Harness.
2. The collections it is in that are set there. One that is on is enough; if all of them are off, the item is off.
3. The Harness default.

A member that is set on its own doesn't follow the collection. The app names those members and offers to clear their settings in the same change. **Undo** brings back both. You can set a collection on a linked Machine if it is connected, lets this Machine change its Assignment and has the collection. If its sk1ll doesn't know collections, the app says so.

In the Assignment matrix, an item that follows a collection is drawn as the top of a stack. Point at it to read which collections decide. Toggling it sets it for that Harness, and the reset button makes it follow the collection again. Changing a default doesn't affect items that follow a collection.

A member that no item has any more stays listed by its ID, marked **Not in the Library**, until you remove it or the item comes back. Deleting a collection keeps its members and their own settings. If `collections.toml` can't be read, the screen says why.

### Assignment history

Choose **History** on the Assignment screen to see what changed this Machine's Assignment, when, and whether it was changed here, by a linked Machine or by an edit of the file. Open a change to compare the settings before and after it.

**Undo…** takes back that one change and leaves later ones alone. A setting that was changed again since is listed, and stays as it is unless you select it. **Restore…** goes back to the whole Assignment of that revision. Both show the result and what changes in your Harnesses before anything is saved. If the Assignment changes meanwhile, the preview is made again.

Under **Snapshots**, save the Assignment under a name to compare it with a later one or go back to it. Deleting a snapshot doesn't change the Assignment.

The **Undo** in the notification after a change is a shortcut for that change only, also on a linked Machine, and works while nothing else has changed that Assignment. The history covers this Machine, survives a restart and has every change. To undo older changes to a linked Machine's Assignment, open the history there.

`sk1ll assignments` [does the same](cli.md#go-back-to-an-earlier-assignment) in a terminal.

### Search and filter

Search matches names, descriptions and tags as you type. From two characters on, it also looks inside every text file of your Skills, Imports, Rules and Unmanaged skills, and shows the matching lines with their file. Case doesn't matter. With several words, one file has to contain each word that the item's name, description and tags don't. Binary files, files over 1 MiB and symlinks are skipped, and one search reads at most 32 MiB; the Library says so when it stopped there. An item you deleted in the Draft is searched as it was last committed. Items that only a file matches are listed below the others. Choose a match to open the file at that line, or press Enter in the search to open the first item. `sk1ll search` [does the same](cli.md#search-and-tag) in a terminal.

Narrow the list by type, tag, Harness and collection. **Filters** has the rest: favorites, pinned items, **Has errors** (an error in an item's findings), when they last changed, and where they are on this Machine:

| Filter | The item is |
|---|---|
| Not on in any Harness | off everywhere, or on only where it doesn't apply |
| On but not placed | on in a Harness that doesn't have it, as the last sync found |
| Placement unknown | on, but the last sync failed or the report doesn't say where it is |
| Placed | in every Harness it is on in |

These four don't look at linked Machines. An item whose placement is unknown is never listed as not placed. The Library says how many it left out for that reason. Filters combine with each other and with the search.

Choose a column to sort by it. **Changed** takes the time of the item's files while the Draft has changes to it, else the time of the last commit that changed it. Point at a time to see which. An item without either says **Unknown** and comes last.

**Saved searches** keeps the search text and filters under a name. Running one whose tag, Harness or collection is gone goes on without that filter and tells you.

### Favorites and pins

The star and the pin are at the end of an item's name cell, and in its details. Pinned items come first in the Library, in the order you pinned them. To change the order, use the arrows in the details, or Alt+Up and Alt+Down on the row. Favorites, pins and saved searches are this Machine's own: they aren't committed, and linked Machines don't get them. [Export the configuration](configuration.md#export-and-restore) to take them along.

### Change several items at once

Select items with their checkboxes. Shift+click selects everything in between. On a row, `x` selects it, Shift+Up and Shift+Down extend the selection, Ctrl/Cmd+A selects all items shown, and Escape clears the selection. Up and Down move between rows, and Up from the first row goes to the search. These keys also work after a click on a row's checkbox.

**Edit tags…** adds and removes tags on all selected items, or on none if one of them can't take the change. **Collection…** adds them to a collection or takes them out. The result says how many items changed and which didn't.

Items you selected and then filtered out stay selected, but changes don't reach them. The bar says how many there are, and **Show all** brings them back. A selection survives a refresh or a rename, and an item that leaves the Library leaves it. Unmanaged skills can't be selected.

### Findings

The Library runs the same checks as [`sk1ll lint`](cli.md#check-the-repo). An item with findings has a badge with its errors, warnings or possible problems. Open the item to read each one with what to do about it, and choose its file name to open that file at the line. **Has findings** narrows the list to those items. Problems with the repo itself, or with an item too broken to be listed, are shown above the list.

### Tags

Add and remove tags on a Skill, Import or Rule in its detail view, or with [`sk1ll tag`](cli.md#search-and-tag). Tags are lowercase, up to 40 characters, and an item can have 20. They are saved in `tags.toml` in the skills repo, never in the item's own files, so an Import stays as its source has it. The change shows in Draft as `other:tags.toml`; commit it to share the tags with linked Machines. Tags stay with an item when you rename or fork it. Unmanaged skills can't be tagged until you adopt them.

### Relations

Open a Skill, Import or Rule and choose **Relations** to see what it needs and what needs it. An item either **requires** another, which it doesn't work without, or **recommends** it.

**Add relation** searches the Library. You can also name an item the repo doesn't have and note where to get it; nothing is fetched. Change the kind or remove a relation in its row. Relations are saved in `relations.toml` in the skills repo, never in the item's own files, so an Import stays as its source has it. The change shows in Draft as `other:relations.toml`; commit it to share it with linked Machines.

**Mentioned in its text** lists items that its files name, with the line. These are suggestions. Nothing counts as needed until you choose **Require** or **Recommend**.

**Requirements in this Machine's Harnesses** says for each Harness whether everything the item requires is there, also through other items, and why something is missing. **Turn on** sets a missing item on in that Harness, and can be undone. Requirements never turn anything on by themselves. Below are the items that refer to this one, its collections, and what deleting it would affect. Requirements that go in a circle are marked.

### Warnings about requirements

The app asks first when a change would take away something that another item requires and has now. That covers turning an item, a collection or a default off, deleting a Skill or Rule, removing an Import, and deleting a collection or changing its members. The dialog names who needs what, in which Harness and on which Machine, linked ones included. You can go ahead or cancel. A change to the Assignment that takes nothing away is made at once, without a dialog. If the app can't work out the effects, it says so and leaves the choice to you. **Undo** and the Assignment history don't ask.

### History

Open a Skill, Import or Rule and choose **History** to see its commits, newest first, with their author, the Machine where the commit names it, and renames. Choose a commit to see what it changed. **Compare with** picks another commit or the Draft instead. The older version is always on the red `-` side.

**Restore into Draft…** shows the files and the diff first, then puts that version into the Draft. It makes no commit. The item keeps its name, Assignment and tags. If you have uncommitted changes to it, you have to agree to replace them, and a copy goes to Conflicts → Recovered content. Afterwards, **Review in Draft** opens the change.

**Deleted items**, next to **New**, lists what a commit still has and the Library doesn't, with who deleted it and when. Open one to read its commits and bring it back, under another name if its own is taken. [`sk1ll history`](cli.md#item-history) does the same in a terminal.

The header shows this Machine and its status. If the daemon stops, a reconnecting screen with start instructions covers the app. Open dialogs, unsaved text and selections are still there when it returns. A banner says when histories have diverged, with **Review and merge** to merge them. Others say when an update is blocked, with **Review in Draft**, and when the last Harness update failed, with the error and **Update Harnesses**. The merge review keeps text you wrote, also when new commits arrive meanwhile, and asks before it closes over it. Point at a status to read what it means.

| Screen | What you can do |
|---|---|
| Machines | See each linked Machine's status, connection, last contact and whether it has this Machine's commits. Connect a Machine over SSH, with those on your tailnet to choose from, choose which of its destinations to try first, see where this Machine [takes connections without SSH](machines.md#connect-without-ssh), answer a request to be linked after comparing its code, check why one doesn't connect, let a Machine choose what this one's Harnesses get, or end a link. Choose a Machine in the command palette to open its details. |
| Library | Browse Personal Skills, Imports, Rules and Unmanaged skills. Mark favorites, pin items to the top, save searches, and [change several items at once](#change-several-items-at-once). Search covers names, descriptions, tags and the text inside Skills and Rules (see [Search and filter](#search-and-filter)). Edit Personal Skill text files and Rules in place or open them in an external editor. Ctrl/Cmd+S saves and keeps the editor open, from anywhere in the item; **Save** closes it. The notice says which Harnesses have the change. Hidden characters, such as those that reverse the reading direction, are marked in the raw text and named with their lines in the editor. Unsaved edits stay open if the Daemon disconnects, or if the item is renamed or deleted elsewhere. Closing the window asks before it discards them, text typed in a dialog or an unsent commit message, and while work is still running. If a file changed on disk, discard your edits and reload it, or review the diff and save your version anyway. If it can't be read again, **Read the file again** retries. Create, rename and delete Skills and Rules, fork Imports, adopt Unmanaged skills, and compare variants. An adoption that stopped half-way offers Resume adoption. Renaming keeps the item's Assignment on every Machine. See and declare what an item needs under [Relations](#relations). |
| Collections | Create, rename, describe and delete [collections](#collections), add and remove their members, and set each one on or off per Harness, on this Machine or a linked one. |
| Assignment | Use **Copy Assignment from…** in a Harness's header menu to preview and copy another Harness's Assignment, on this Machine or a linked one. A preset instance's column carries a small badge naming its tool (Claude Code), as do the Harnesses in a Machine's details. Toggle items per harness, grouped by machine: arrow keys move between the cells, Down goes from the search into them, and Space toggles. Set the defaults for new skills and rules. An item is **Set here**, **Follows a collection** or **Uses default**, and the three look different. A linked Machine's column can be changed only while it is connected and lets this one change it. Otherwise it is read-only, with the reason and, if it is offline, when it was last seen. A bulk change is sent to each Machine on its own, and the result names the ones where it failed. A bulk change covers the rows and Harnesses shown, and its menu and its result name them. After a bulk change, a copy or a change of defaults, **Undo** stays available for ten seconds on any screen; a single toggle is undone by toggling it back. Writes and Undo check the displayed revision on the Machine they are for. |
| Draft | Pick items, read unified diffs, edit the prefilled commit message, commit (Ctrl/Cmd+Enter in the dialog), push to the backup, and settle what blocks a newer commit. **Discard changes** acts on the selected items, and the header checkbox selects all of them. Its dialog says what happens to each: a changed or deleted item goes back to the last commit, and one that was never committed leaves the Library and your Harnesses. A copy of your version is kept in Conflicts → Recovered content until you bring it back or delete it. When you come from one item with **Review in Draft**, **Commit only this** leaves the others for later. Your selection and edited message are kept while you visit other screens. The **Update blocked** notice lists each clashing item with **Keep my version** and **Use laptop's version** (it names where the update comes from), and **Keep my version of all** when there are several. Keep my version confirms first: it applies the update and puts your whole file back on top as Draft, replacing the other Machine's change to it. Afterwards it names what it kept and opens its diff, to review before you commit. If it was interrupted, a notice lists your versions, and you bring each one back from Conflicts → Recovered content. Using the other version discards your change, and keeps a copy there. Once no item clashes, the Daemon applies the update by itself. |
| Conflicts | For a harness edit, **Keep Harness version** takes it into the Draft and **Use Draft version** replaces it, keeping a copy. sk1ll never replaces what it didn't place, so there the card offers no Draft version. For a recovered copy, choose **Bring back into Draft** or **Delete copy**. In the diffs, green `+` lines are the harness's or recovered version and red `-` lines are the Draft's. The CLI prints this diff the other way round. A recovered copy is marked **Needs a decision** (it may be the only copy of an edit), **Your replaced edit** (you chose to replace or discard it; kept until you bring it back or delete it) or **Automatic copy** (as sk1ll set it aside; may be deleted after ten minutes), and can be brought back only where sk1ll can tell which item it belongs to. Copies are grouped by what set them aside. Select groups or single copies to bring back, export or delete them together, each after a preview; with more than three copies you can filter by time, item and reason. The sidebar badge counts harness conflicts and copies that need a decision, as the Machines screen does |
| Imports | Enter a link and choose **Find Skills** to preview Skills, file warnings, and total sizes. **Related Skills** lists what the Skills you chose mention, with the line, and whether you have it or the source does. None is selected for you. Select one to add it too, and choose whether to declare it as a requirement in the same step. Requirements that couldn't be declared are listed, and **Retry** tries them again. Use **Advanced** to choose a branch, tag or commit. Expand **Upstream changes** on an available update to see up to 50 commits and the changed files in that Skill. **Update** and **Replace my edits** check the upstream commit shown in the preview. If it moved, review the refreshed preview. If the running Daemon lacks support for reviewed updates, restart it before retrying. Fork a modified Import to keep local edits; it then gets no more updates. Updating or removing it requires a confirmation that explains which files or edits will be lost: edits you haven't committed can't be recovered. Additions and updates land in the Draft, so they are live in your Harnesses at once. A batch tries every selected skill on its own, even after one fails, and lists each as added, not added (with the error) or not attempted (after Stop). It then reads back what reached the draft: a failed response counts as added only if an import with the same name, source, path, ref and locked commit is there. Every retry checks the names with the daemon again first: a name taken meanwhile fails on its own while the rest are added, and a clash from the last check never disables Retry. |
| Settings | Use **Desktop notifications** to control the Daemon’s alerts. **Preview instructions** in an enabled Harness's **…** menu shows the full proposed file text and diffs against disk. In the Harnesses panel, turn Harnesses on or off, or add, edit or remove them after a preview of what stays in the harness and what sync places. When turning off or removing a Harness would leave what sk1ll placed behind, the preview offers **Remove files and turn off** (or **Remove files and remove Harness**): it sets the Harness's items off in the Assignment, lets sync take out what it placed (into Recovery; copies edited by hand stay), and changes `machine.toml` only if nothing managed is left. If something stays, Settings lists it with the errors and leaves the Harness as it is, its items off, so you can remove the files again. **Keep files and turn off** makes the change on its own, which never removes anything. If the preview is refused, **Back** returns to the form with what you entered. Applying asks for a fresh preview if `machine.toml` changed meanwhile. Restart or upgrade the Daemon if it cannot provide a Harness preview fingerprint. Failed placements are listed afterwards. Opt-in presets found on this machine but not enabled are listed with **Turn on**, and so are config folders found in the app's environment, which **Turn on** adds as preset instances. **Add another config folder** in a built-in preset's **…** menu adds a [preset instance](configuration.md#several-config-directories-of-one-tool): choose the folder with **Browse…** (the system folder chooser, which the app opens for the page; the page itself gets no file or dialog access) or type it, absolute or starting with `~/`, keep or change the name the Daemon suggests from it, as it names a folder [found in the environment](configuration.md#found-in-the-environment) (`~/.Claude Work` is `claude-work`; lowercase letters, digits, `-` and `_`), and keep **Copy Assignment from <preset>** on to start it with that Harness's Assignment rather than everything on (on by default when the preset is on; one that is off has nothing to copy). The Daemon derives its paths from the preset under the new folder: subfolders of the preset's folder move with their format, others fall back to the preset's own layout and format, and the mode is the preset's as this Machine has it. The preview's sync plan uses the copied Assignment. Instances show their tool and folder (Claude Code · ~/.claude_2) in place of Custom, and editing one keeps its preset and folder. **Add Skills** enables Gemini's skills directory. Open `machine.toml` in the preferred editor, including when Settings cannot parse it. Under **Backup**, name a Git remote, choose Manual, On commit or Automatic, push, check it, and see the last commit known to be backed up and when. **Copy diagnostics** copies version and connection details. **Export configuration** saves this Machine's configuration to a file. **Restore configuration…** opens one and shows the paths to check and every change before you choose **Restore** (see [Export and restore](configuration.md#export-and-restore)). |

Commits reach connected Machines on their own. **Push to backup** and **Pull from backup** are for the Git backup; without one the app hides them. The repo comes from `SK1LL_REPO`, the nearest `sk1ll.toml` above the daemon's working directory, or the default repo location, `~/.local/share/sk1ll/repo`.

Choose **Update Harnesses** in the header or the command palette to review what would be added, updated or removed in this Machine's Harnesses, and what conflicts. It contacts neither linked Machines nor the backup. **Apply** checks the reviewed plan. If the plan changed, the dialog shows the new plan and asks you to confirm again. Resolve conflicts in the Conflicts screen. Each choice applies to the Skill, Rule or instructions block shown on its card. The Harness version can be kept for Skills and Rules, not for an instructions block.

Items that are only in the Draft carry a `Draft only` badge, and you can only assign them on this Machine.

The command palette (Ctrl/Cmd+K) also finds Skills and Rules by name, tag and description, opens collections, deleted items and the Assignment history, and switches the theme. Its last entry searches the Library for what you typed. Press `?` outside a text field for the list of keyboard shortcuts.

Ctrl/Cmd with `+`, `-` or `0` changes the size of everything in the window. The size goes back to normal when the app restarts.

When something can't be read, its message has **Retry**. A notification of a failure stays until you dismiss it. One about the Assignment also goes once the same change succeeds. A notification with **Undo** is always in view, and newer ones don't move it.

A form you typed in stays open when you click beside it. Escape and **Cancel** close it at once.

Assignment toggles update the screen before the daemon replies and roll back if it reports an error. Toggles made while one is saving are queued and saved in order. Commit and Discard changes record the selected items and their content fingerprints. The Daemon checks them before it acts, and Commit again once git has read the files. An edit saved after the check of Discard changes goes to Recovered content with the rest. If a selected item has changed, the app reloads the Draft and asks you to review it again. The GUI never retries a mutation on its own.

In the Library, a deletion takes the item out of this Machine's Harnesses immediately. What you changed since the last commit goes to Conflicts → Recovered content first, one copy per file, and so does an item you never committed. Files that Git ignores aren't in the Draft and are deleted with the item. Other Machines pick up the deletion after you commit it.

**Check now** on the Imports screen looks upstream for newer commits, from this Machine and with your own Git credentials.

When an upgrade leaves the app and Daemon on different local API versions, the connection screen offers **Restart Daemon** for a running systemd user service on the default socket. It shows terminal instructions for other setups.

The header also says **The Daemon still runs …** when the Daemon is on an older release than the app, for example after an update it hasn't restarted into. **Restart Daemon** restarts the user service.

### Activity

**Activity** lists what happened on this Machine by day, in your time zone. Choose a Skill or Rule in an entry to open it in the Library, under its present name if it was renamed. One that no longer exists isn't a link. A failed backup push says **Failed** and why.

Filter by Machine, Skill or Rule, action and date. The Skill or Rule filter needs the full name. Choosing this Machine shows what it did alone, without what came from a linked one. The log stays on this Machine and holds names, not content. `sk1ll activity` [shows the same log](cli.md#see-what-happened).

## Updates

The release `.deb` updates itself from the GitHub releases. It checks once at startup. Turn that off, or check by hand, under Settings → App updates, or choose **Action: Check for app updates** in the command palette. A newer release shows in the header with its release notes. **Update and restart** downloads the package, checks its signature, installs it (the system asks for your password), restarts the Daemon's user service into the new `sk1ll`, and relaunches the app. With unsaved Library edits, it asks before discarding them. **Skip this version** hides that release until a newer one comes out. A Daemon that isn't the user service keeps running the old release, and the app offers **Restart Daemon** once it relaunches. Other builds, such as `pnpm tauri dev` or `--no-bundle`, never check.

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

To try it against two throwaway Machines, use `scripts/dev-machines.sh --gui` (see [Development](development.md#two-isolated-dev-machines)).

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
