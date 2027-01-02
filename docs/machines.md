# Machines, backup and the daemon

One Machine is enough. It has the skills repo, its Assignment and its Harnesses, and it works alone for as long as you like. You can add two things, separately:

| Setup | What you get |
|---|---|
| Local only | Commits are history on this Machine. Nothing leaves it. |
| Backup only | Commits also go to a Git remote you choose. A fresh clone brings them back. |
| Linked Machines only | Machines send each other commits directly, over SSH or [a port you open](#connect-without-ssh). No service runs anywhere else, and none has to be up. |
| Both | Linked Machines keep in step with each other, and one or more of them back up. An unreachable backup doesn't hold up the links. |

There is no server to run. [ADR 0011](adr/0011-machines-are-autonomous-peers.md) says why.

**A linked Machine, and anyone who can push to a backup you pull from, can change what your agents are told.** Skills and Rules are instructions for agents, and a Skill can hold scripts they run. Link only Machines you trust that far.

## Connect two Machines

You need SSH access from one Machine to the other. One direction is enough: a single connection carries updates both ways. If you use Tailscale, read [On a tailnet](#on-a-tailnet) too.

1. Install the same release of `sk1ll` on both, and run the daemon on both (see [Run the daemon](#run-the-daemon)).
2. Make sure you can log in with `ssh me@laptop`. If that asks for a password or passphrase, sk1ll offers to set up [a key of its own](#a-dedicated-key) in the next step.
3. Ask to be linked. On desktop:

   ```sh
   sk1ll peer add me@laptop
   ```

   If SSH has never connected to laptop, this first shows the fingerprint of its host key and asks whether you trust it. Compare it with what `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` prints on laptop. SSH then remembers the key in `known_hosts`, and a host it knows already isn't asked about. `--yes` doesn't answer this question.

   Then it shows which Machine answers there and asks you to confirm it, then prints a six-digit code. The destination is anything `ssh` takes, such as a `Host` from `~/.ssh/config`.
4. Agree on laptop, after checking that it shows the same code:

   ```sh
   sk1ll peer accept desktop
   ```

The app does the same: **Machines → Connect a Machine** on one, and the request appears on the other.

If the code on laptop is another one, turn the request down with `sk1ll peer decline desktop`. An answer counts only for the request you were shown: if desktop asks again while you compare, `accept` is refused and you compare the new code. A request that was turned down isn't made again until someone runs `sk1ll peer add` again.

### When it doesn't connect

```sh
sk1ll peer check me@laptop   # or the name of a linked Machine
```

The daemon connects the way it always does and shows how far it got, one step after the other:

| Step | If it fails |
|---|---|
| The host is reachable over SSH | It is off, or the network or name doesn't lead there. |
| Its host key is verified | If the host is new, you are asked to trust it. If its key changed, sk1ll never offers that: find out why, then remove the old key with `ssh-keygen -R laptop`. |
| It lets this Machine log in without asking | Set up [a dedicated key](#a-dedicated-key). Otherwise use a key without a passphrase, or an agent the daemon can reach. A key that works in your terminal may be in an agent that a systemd service doesn't see. |
| sk1ll starts there | It is looked for in the `PATH` SSH sets, then in `~/.local/bin` and `~/.cargo/bin`. An old `sk1ll` that is found first counts as too old. |
| Both speak the same protocol | Install the same release on both. |
| The daemon runs there | Start it there, and turn on lingering (see [Run the daemon](#run-the-daemon)). |
| It is the right Machine | The destination leads to this Machine, or to another one than you linked. |
| The skills repos fit together | They don't share their first commit. |

For a linked Machine, the check fails if another Machine answers, and names it. With [several destinations](#several-ways-to-one-machine), it checks each. For an SSH destination, it says which Machine is there.

In the app, **Check connection** does the same for a linked Machine, and **Find Machine** shows the steps when it fails.

A Machine that is off, unreachable or restarting is tried again after 3 seconds, then after longer waits, up to a minute. What only you can fix, such as a login that is refused, is tried again every 10 minutes. After fixing it, run the check: if all is well, the link connects at once. If the other user ended or declined the link, nothing is tried any more.

If one of the two has no skills repo, it gets the other's. It places nothing in its Harnesses until you have looked at the selection there, in the app or with `sk1ll setup` or `sk1ll harnesses confirm`. If both have a repo and the two don't share their first commit, sk1ll refuses the link. To join them, start one Machine without a repo and carry its items over by hand. sk1ll never replaces a repo that exists.

Each Machine has a random identity, made once and kept outside Git. It doesn't depend on the hostname. If another Machine answers at a destination later, the link stays down and says which one answered.

### Several ways to one Machine

A linked Machine can have up to eight destinations, such as its address at home and its name on your tailnet:

```sh
sk1ll peer add me@laptop.lan                    # laptop is linked already: adds a destination
sk1ll peer reach laptop me@laptop.lan me@laptop # sets all of them, the preferred first
```

`peer add` connects to the new destination first and checks that the same Machine answers. It needs no new agreement. `peer reach` checks only that each one could be an SSH destination, so it also takes one that is out of reach right now. In the app, use **Connect a Machine** to add one, and the Machine's **Details** to choose the preferred one or remove one.

The daemon tries them in order and uses the first that works. A destination that doesn't answer costs up to 15 seconds before the next one is tried. One that needs you, such as a refused login, is left out for 10 minutes and doesn't hold up the others. While a later destination is in use, the daemon looks for a preferred one every 10 minutes, and right after `sk1ll peer check`. If the Machine answers there, the connection finishes what it is doing and moves.

Every destination has an entry of its own in `known_hosts`, so you are asked to trust each one once when you add it. If it has the same key as a host you already trust, the question says so. `peer reach` doesn't connect, so run `sk1ll peer check` for a new destination you set with it. An address such as `192.168.1.20` can belong to another computer on another network. The host key check stops the daemon there, before it sends anything.

### On a tailnet

Use the other Machine's MagicDNS name or Tailscale address as the destination. If Tailscale runs on this Machine, sk1ll lists the others for you, with their destinations, whether they are online, and which run Tailscale SSH:

```sh
sk1ll peer tailnet
```

**Connect a Machine** in the app and `sk1ll setup` show the same Machines. The list has your own and tagged ones that run Linux, macOS or BSD. It comes from `tailscale status` on this Machine. sk1ll connects to none of them until you choose one, and linking works without Tailscale too. When a host can't be reached, `sk1ll peer check` also says whether Tailscale is connected here and whether it sees the other Machine online.

There are two ways to run SSH on a tailnet, and they decide differently who gets in:

| | OpenSSH over Tailscale | Tailscale SSH (`tailscale set --ssh` on the Machine connected to) |
|---|---|---|
| Who may log in | Keys in `~/.ssh/authorized_keys` | The `ssh` rules in the tailnet's policy file |
| Can be held to `sk1ll peer serve` | Yes, see [Restrict the SSH key](#restrict-the-ssh-key) | No. Whoever the policy lets in has a shell. |
| Works unattended | Yes | Only with the action `accept` |

Prefer OpenSSH over Tailscale, because its key can be restricted. Tailscale SSH takes over port 22 on the Machine's Tailscale address, so a connection to that address never looks at `authorized_keys`, and a restriction there has no effect on it. Keep it off on that Machine, or have `sshd` listen on another port as well and set that port for the host in `~/.ssh/config`.

If you use Tailscale SSH, allow the login with an `accept` rule:

```json
"ssh": [
  { "action": "accept", "src": ["autogroup:member"], "dst": ["autogroup:self"], "users": ["autogroup:nonroot"] }
]
```

With the action `check`, Tailscale asks you to sign in again in a browser, every 12 hours by default. A daemon can't do that, so the link goes down each time. `sk1ll peer check` says when this is the reason.

In both cases the policy must let the connecting Machine reach port 22 of the other. The reverse direction isn't needed. Turning Tailscale SSH on or off can change the host key SSH sees at that address.

### Connect without SSH

A link over SSH is a login that stays open. The Machine connected to lists it as a remote session, and desktops such as GNOME warn about it before a restart. Once two Machines are linked, the daemon can take the connection itself, so nobody is logged in. On laptop, give it an IP address of laptop's own, such as its Tailscale address:

```sh
sk1ll peer listen 100.64.0.2
```

Then on desktop, use the destination that it prints:

```sh
sk1ll peer add sk1ll://100.64.0.2:47600
```

That destination is tried first. Keep an SSH destination after it, and the link still works when the port can't be reached. While it uses SSH, the session and the warning are back. About every 10 minutes, or after `sk1ll peer check laptop`, desktop tries the preferred one again.

- **Linking still takes SSH.** Only a Machine that is linked gets an answer on the port. Everything is encrypted with a key made for the link ([ADR 0021](adr/0021-linked-machines-may-connect-directly.md)).
- **The port is 47600** unless you add another one: `sk1ll peer listen 100.64.0.2:5000`. A firewall on laptop, and your tailnet's access rules, have to let desktop reach it. With ufw: `sudo ufw allow in on tailscale0 to any port 47600 proto tcp`.
- **Choose the narrowest address.** On a Tailscale address, only your tailnet can reach the port. `0.0.0.0` listens on every network laptop joins.
- If the address isn't there yet, as before Tailscale is up, the daemon keeps trying. `sk1ll peer listen` shows where it listens, or why it can't.
- `sk1ll peer listen --off` stops it, and ends the connections that came in there.
- If you end the link on laptop and desktop has no SSH destination, desktop can't be told so. It says that laptop doesn't know the link.

### A dedicated key

The daemon connects whenever a link needs it, so your own key would need an agent that never asks, or no passphrase. A key dedicated to sk1ll avoids both:

```sh
sk1ll peer key me@laptop
```

In the app, choose **Set up a dedicated key** while you connect a Machine, or **Dedicated key…** next to a destination in a Machine's Details. `sk1ll peer add` offers it when SSH can't log in without asking.

sk1ll logs in once, the way you do. If SSH asks for a password, a passphrase or a code, you type it in the app or the terminal. It is passed to SSH for that login and isn't stored or logged. sk1ll then adds one line to `~/.ssh/authorized_keys` on laptop, which holds the key to `sk1ll peer serve`: it opens no shell, forwards nothing and copies no files. Before it uses the key, it checks that laptop keeps it to that. If you would rather add the line yourself, sk1ll shows it.

- There is one key per Machine, `~/.config/sk1ll/ssh/sk1ll_ed25519`. It has no passphrase, as the daemon has to use it on its own. Whoever copies it can talk to the daemon on laptop as desktop's SSH login does, but can't link without your approval there.
- Destinations that take the key are dialed with it first and without an agent, so no password manager is asked. If the key is refused, SSH still tries key files named in your `~/.ssh/config`. Another address of the same Machine is recognized when you check or add it.
- It doesn't work with [Tailscale SSH](#on-a-tailnet), which ignores `authorized_keys`. sk1ll says so and changes nothing.
- To take it back, delete the line that ends in `sk1ll@desktop` on laptop.

### Restrict the SSH key

[A dedicated key](#a-dedicated-key) is restricted already. This is for a key you made yourself. The daemon runs one command on the other Machine, `sk1ll peer serve`, which hands the connection to the daemon there. Force that command, and the key can do nothing else. In `~/.ssh/authorized_keys` on laptop:

```
command="/home/me/.local/bin/sk1ll peer serve",restrict ssh-ed25519 AAAA... desktop
```

This works with OpenSSH, not with [Tailscale SSH](#on-a-tailnet). `sk1ll peer serve` finds the running daemon by itself. Only if that daemon has its own `SK1LL_DAEMON_STATE` or `XDG_CONFIG_HOME`, set the same in the command with `env`.

The protocol has messages for commits of the shared branch, for how a Machine is doing, and for Assignment changes where you allowed them. It has none that runs a command, reads a file, or shows a Draft's contents or Recovery. A linked Machine does see the names of your Draft items, your Harnesses and your Assignment. The local API's socket is never exposed to it.

### What happens to commits

A commit is complete once it is in this Machine's history. Linked Machines that are connected get it right away, and the others when they are back. They compare their latest commits when they connect, so nothing depends on a notification that was missed. A Machine also passes on commits it got from another, so desktop and workstation can keep in step through laptop without being linked. Two Machines that are never up at the same time need such a third one, or a backup to pull from.

| The other's latest commit | What this Machine does |
|---|---|
| Is the same | Nothing. |
| Is older | Nothing here. The other one asks for the newer commits. |
| Is newer | Moves onto it and carries the Draft along. If the Draft changes the same items, it becomes [Blocked](#blocked). |
| Went another way | Keeps both and waits for you to [resolve it](#diverged-histories). |

`sk1ll peer` lists the linked Machines, whether each is connected, when it was last seen, what keeps it from connecting, and where its commit stands against yours. What it shows for an offline Machine is that Machine's last report.

### Diverged histories

Two Machines that both commit while apart have histories that differ. Neither one is changed. Both report **Diverged** and keep working, and commits stop flowing between them until you merge the two on one of them:

```sh
sk1ll resolve laptop --dry-run   # both sets of commits, and the files both changed
sk1ll resolve laptop             # asks about each such file, then makes the merge commit
```

Edits to different files merge by themselves, but you still confirm the result. For a file both sides changed, take one side (`--ours`, `--theirs`) or give your own version (`--file PATH=FILE`). In the app, **Review and merge** opens the same preview, and lets you edit Git's attempt. If your Draft changes a file the merge touches, commit or restore that item first. Cancelling leaves everything as it was. The merge has both histories as parents, so the other Machine just moves forward onto it.

If you resolve the same split on both Machines at once, the histories differ again, by two merge commits. Resolve that on one of them.

### Change another Machine's Assignment

Each Machine decides what its own Harnesses get. To let desktop change laptop's Assignment, allow it on laptop:

```sh
sk1ll peer allow desktop      # `disallow` takes it back
```

Then on desktop, use the app's Assignment matrix, or:

```sh
sk1ll assign claude skill pdf on --machine laptop
sk1ll assign claude --copy-from claude --from laptop   # copy laptop's to this Machine
sk1ll collection on rust --harness claude --machine laptop
```

Laptop's engine makes the change, and only if its Assignment is still the one desktop saw. Otherwise it refuses, and desktop shows the current one. Nothing is queued for a Machine that is offline: its column is read-only, with a last-seen time. If the connection drops after a change was sent, sk1ll says that it may or may not have been made and doesn't send it again. Look at the Assignment once the Machine is back. An Assignment change never makes a commit.

What a [collection](configuration.md#collections) holds travels with the repo's commits, and where it is on is each Machine's own. A sk1ll that is too old to know collections reports none. This Machine then refuses to turn one on or off there, and to copy an Assignment there that has one set, until sk1ll is updated on it.

What another Machine changed here is in this Machine's [Assignment history](cli.md#go-back-to-an-earlier-assignment) under its name, and you can undo it here. The history isn't sent to linked Machines.

### End a link

```sh
sk1ll peer remove laptop
```

This closes the connection, and laptop is refused until the two are linked again. Laptop then shows the link as ended and stops trying. Commits it sent stay. SSH access is separate: remove the key from `~/.ssh/authorized_keys` on the Machine that was connected to, or it can still log in there. A [dedicated key](#a-dedicated-key) is in the line that ends in `sk1ll@` and the other Machine's name.

## Back up to a Git remote

Any Git remote will do: a private GitHub repo, a bare repo on a NAS, a path on another disk. sk1ll uses your own Git credentials (SSH keys, credential helpers) and refuses a URL with a password in it.

```sh
sk1ll backup set git@github.com:me/skills.git
sk1ll push                    # send this Machine's commits
sk1ll backup mode on-commit   # try once each time you commit a Draft
sk1ll backup                  # where it stands: last confirmed commit and when
```

With an SSH URL, Git uses your usual SSH configuration. The running daemon handles backup requests even from the CLI. If [Bitwarden](https://bitwarden.com/help/ssh-agent/) works in your terminal but the daemon cannot reach it, check whether you set `SSH_AUTH_SOCK` only in your shell. Set [`IdentityAgent`](https://man.openbsd.org/ssh_config#IdentityAgent) for the backup host in `~/.ssh/config` to the Bitwarden socket for your installation, or pass `SSH_AUTH_SOCK` to the daemon when it starts. The key used for linked Machines is separate.

Run `sk1ll backup check` to test read access without applying changes. Bitwarden may ask you to unlock or approve a request, including during automatic backup. If a push fails, you can retry with `sk1ll push` when you are ready to approve it.

Choose a mode in **Settings → Git backup** or with `sk1ll backup mode` on each Machine.

| Mode | When it pushes |
| --- | --- |
| `manual` (default) | Only when you ask, including `sk1ll commit --push`. |
| `on-commit` | Once after you commit a Draft in the app or CLI. Useful when you approve each SSH request. Commits from linked Machines wait for your next push. |
| `automatic` | The daemon pushes pending commits in the background, including those received from linked Machines. |

All modes send accumulated commits together. If Git reports an authentication failure, **Backup needs authorization** stays visible across restarts. On commit and Automatic pause even as new commits arrive. Unlock the agent or fix the credentials, then choose **Retry**. With pending commits this pushes them (`sk1ll push`), otherwise it checks the remote (`sk1ll backup check`). A successful contact clears the pause. The older `backup auto on` and `backup auto off` commands select Automatic and Manual.

In Automatic mode a network failure is tried again after 10 seconds, then after longer and longer waits, eight tries over about three hours. After that it waits for the next commit or for `sk1ll push`. A backup that fails never undoes a commit and never touches the Draft.

sk1ll only ever adds to the backup's history. It doesn't force-push or rebase. If the backup has commits this Machine lacks, `sk1ll backup check` finds out, and nothing is applied until you run `sk1ll pull`. If each side has commits the other lacks, run `sk1ll resolve backup`. If the remote refuses a push (a protected branch, say), automatic backup stops and shows the reason until there is something new to push or you run `sk1ll push`.

### Restore from a backup

```sh
sk1ll clone git@github.com:me/skills.git   # or choose it in `sk1ll setup` or the app
sk1ll harnesses confirm                    # after a look at what goes where
```

| A clone brings back | It doesn't bring back |
|---|---|
| Every commit that was pushed: Skills, Imports, Rules, tags and their history | Drafts, and commits that weren't pushed |
| Item IDs, so an old `assignment.json` you kept still fits | Assignments, `machine.toml` |
| | Links to other Machines and this Machine's identity |
| | Recovery |

The remote can be a repo on this Machine, such as one on a drive. In the app, give its path from `/` or `~/`. `sk1ll clone` also takes one relative to the current directory.

`sk1ll clone` needs a Machine without a skills repo. It never replaces one.

## Run the daemon

The daemon watches the repo, the Assignment and the Harnesses, keeps them in line, connects to linked Machines and makes automatic backups. Without a running daemon, a `sk1ll` command runs the same engine in its own process ([ADR 0008](adr/0008-cli-is-a-client-of-the-engine.md)), so everything local works, and so do Push and Pull. Links between Machines need the daemon. The daemon and the CLI need Unix.

It uses the repo in `SK1LL_REPO`, else the nearest skills repo above its working directory, else `~/.local/share/sk1ll/repo`. If there is none yet, it starts anyway and waits for you to create, clone or receive one.

Install the systemd user unit:

```sh
cp deploy/sk1ll-daemon.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now sk1ll-daemon
loginctl enable-linger "$USER"     # optional: keep it running while logged out
journalctl --user -u sk1ll-daemon  # logs; set RUST_LOG=debug for more
```

The unit runs `~/.local/bin/sk1ll daemon`, where the release archive installs it. Edit `ExecStart` for `~/.cargo/bin/sk1ll` after `cargo install`, or `/usr/bin/sk1ll` from the `.deb`. `sk1ll setup` and the app write the unit with the path of the `sk1ll` they found, so they need no edit. On a Machine that others connect to, turn on lingering, or it can be reached only while you are logged in there.

While it runs, the daemon holds the repo's engine lock. CLI commands that change the repo go through the daemon, and the daemon refuses to start while another sk1ll process holds the lock. Fetches, pushes and connections run beside its other work, so a slow remote holds up only the request waiting for it. A request runs to its end even if its client (a `sk1ll` command stopped with Ctrl-C, the app closing) goes away.

The local API socket is `$XDG_RUNTIME_DIR/sk1ll/daemon.sock`, with a fallback to `~/.config/sk1ll/run/daemon.sock` when there is no runtime directory. The socket has mode 0600 and its directory must belong to the user and have mode 0700. Connections from linked Machines come in on `peer.sock` beside it. The daemon notes the path in `daemon-socket` beside its state file, so `sk1ll` also finds it from an SSH login or a cron job, where `XDG_RUNTIME_DIR` is often missing. The daemon replaces a stale socket, and refuses to start if anything else is at the path. The socket path can be at most 107 bytes. If it is too long, set `SK1LL_DAEMON_SOCKET` to a shorter path in a private directory for the daemon and its clients.

| Variable | Default | Meaning |
|---|---|---|
| `SK1LL_REPO` | nearest skills repo, else `~/.local/share/sk1ll/repo` | The skills repo |
| `SK1LL_DAEMON_SOCKET` | `$XDG_RUNTIME_DIR/sk1ll/daemon.sock`; for commands, where the running daemon noted it listens | Local API socket |
| `SK1LL_MACHINE_CONFIG` | `~/.config/sk1ll/machine.toml` | Harness configuration |
| `SK1LL_ASSIGNMENT` | `~/.local/state/sk1ll/assignment.json` | This Machine's Assignment |
| `SK1LL_DAEMON_STATE` | `~/.config/sk1ll/daemon-state.json` | Where the daemon stopped a pull and what the backup last confirmed. This Machine's identity, its links (`peers.json`), the Assignment's revision, its history (`assignment-history.json`) and the [activity log](adr/0013-activity-is-a-machine-local-log.md) are kept beside it |
| `SK1LL_STATE_DIR` | `~/.local/state/sk1ll` (`$XDG_STATE_HOME/sk1ll`) | The machine lock's files (`locks/`), a pending Harness rename (`harness-rename/`), each named by a hash of the real path of the file it is about, and the recovery area's index (`displaced/`) |
| `SK1LL_CACHE_DIR` | `~/.cache/sk1ll` (`$XDG_CACHE_HOME/sk1ll`) | Import sources fetched into `git/` |
| `SK1LL_SSH` | `ssh` | The SSH client for linked Machines |
| `SK1LL_TAILSCALE` | `tailscale` | The Tailscale client asked for [Machines on your tailnet](#on-a-tailnet) |
| `SK1LL_PEER_RETRY` | `3s` | How soon to try a linked Machine again; the wait doubles up to 20 times this. For what only a user can fix it is 200 times this |
| `SK1LL_BACKUP_RETRY` | `10s` | How soon to try a failed automatic backup again |
| `SK1LL_DEBOUNCE` | `300ms` | Quiet time before reacting to file changes |
| `SK1LL_DEBOUNCE_MAX` | `2s` | Longest a stream of file changes can postpone a sync |
| `SK1LL_RECONCILE_INTERVAL` | `60s` | Periodic reconcile of the Harnesses; it costs only a metadata check when nothing changed |
| `SK1LL_FULL_RECONCILE_INTERVAL` | `10m` | Longest time between two full reconciles, which plan and rehash everything whatever the metadata says; one also runs at startup |
| `SK1LL_NOTIFICATIONS` | unset | Set to `0` to disable [desktop notifications](configuration.md#desktop-notifications) |

Durations take `s`, `m`, `h` or `d`. A bare number is seconds.

## Machine status

A Machine has one headline status, the most severe that applies:

| Status | Meaning |
|---|---|
| Offline | Another Machine can't reach it. Shows a last-seen time. |
| Blocked | A newer commit clashes with the Machine's Draft, so it stays on the commit it has. |
| Diverged | Its history and another one each have commits the other lacks. |
| Conflict | A Harness holds content that sk1ll won't overwrite on its own. |
| Behind | It knows of a newer commit it hasn't applied yet. |
| Drafting | It has a Draft. |
| In sync | None of these. |

### Blocked

A Blocked Machine keeps working with the content it had, and remembers which commit stopped it, across restarts too. Its Harnesses stay as they are. Choose per item whose version wins.

To keep yours, run `sk1ll pull --keep <items>` (or `--keep-all` for every clashing item). It keeps each clashing item's Draft version in Recovery, takes the new commit, and puts your version back on top as Draft changes. It works per file: your whole file wins, and the other side's change to that item is overwritten in your Draft, so review it with `sk1ll diff <item>` before you commit it. A deletion in your Draft wins the same way. While the pull also clashes with an item you didn't name, nothing changes and the Machine stays Blocked. It refuses an item with a staged change: `git -C <repo> restore --staged -- <path>`, or commit it, first. If putting a file back fails, for example because you edited that path while the keep ran, the rest still goes back, and the error names the `sk1ll recover adopt <id>` that finishes by hand.

To take the other version, restore the clashing items (`sk1ll restore <items>` keeps yours in Recovery and prints each entry's id) and run `sk1ll pull`. `sk1ll recover adopt <id>` still brings your version back as Draft later.

These work without a network when a linked Machine's commit is what blocked you, since the commit is here already.

Committing a clashing item instead gives this Machine a commit the other side lacks, so the two histories have [gone apart](#diverged-histories), and you merge them.

An interrupted keep (a crash, a stop, or an error once a file moved) puts nothing back, because what you did since can't be told. Your versions stay in Recovery. The next pull, or the daemon's next reconcile, finishes the pull and saves a report of each kept version still in Recovery, with its `sk1ll recover adopt <id>`. `sk1ll status`, every `sk1ll pull` and the app's Draft screen show the report until you have adopted or discarded each version in it. Notes in the report, with nothing to adopt, stay until you dismiss them with `sk1ll recover dismiss-notes` (see [known limitations](known-limitations.md#an-interrupted-keep-mine)).

A pull that stopped half-way is finished by the next pull or by the daemon's next reconcile, without fetching again.

## Upgrade

Run the same release on linked Machines. They compare protocol versions when they connect, and a Machine that speaks another one is refused with a message that says so. Both keep working on their own until you upgrade the other.

The same check runs between the daemon and the CLI or app: after installing a new `sk1ll`, restart the daemon with `systemctl --user restart sk1ll-daemon`. Until then, commands that go through it say so.

`sk1ll --version` and the app's Settings → Diagnostics show the release and the commit it was built from.
