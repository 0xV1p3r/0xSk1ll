# Machines are autonomous, and sync directly with each other

Status: accepted. Supersedes [ADR 0001](0001-assignment-is-server-state.md), [ADR 0002](0002-server-is-the-git-remote.md) and [ADR 0005](0005-join-code-scopes.md). Amended by [ADR 0021](0021-linked-machines-may-connect-directly.md): a linked Machine can also be connected to without SSH.

There is no Server. One Machine is the whole product: it has the repo, its Assignment and its Harnesses, and works alone indefinitely. Two things may be added, independently of each other:

- a **backup**, an ordinary Git remote the user chose, reached with their own Git credentials;
- **peers**, other Machines that exchange committed history directly, over SSH.

The dedicated server cost a deployment, a second set of credentials and a second place where state lived, and nothing could reach another Machine while it was down. For one owner's Machines, Git history plus a direct connection does the same job.

## Baseline

The **Baseline** is the commit checked out on this Machine, not a remote's branch. Two Machines have the same Baseline once they have converged. The tip a backup or a peer offers is an **incoming tip** until this Machine applies it. The last commit the backup confirmed is recorded separately and never decides what is current here.

A Commit is complete when it is in local history. Backing it up and offering it to peers happen afterwards, and neither failing makes the Commit fail.

## Shared history is never rewritten

Once a commit may have reached a backup or a peer, replaying it under a new ID would make every Machine see a divergence. So incoming history is only ever fast-forwarded, or joined by a merge commit that the user reviewed on one Machine. sk1ll never force-pushes, and never rebases or un-commits to make a push or a pull fit.

What to do with an incoming tip is decided by ancestry alone, in core, for a backup and for a peer alike:

| Local and incoming tips | Action |
|---|---|
| Equal | Nothing. |
| Local contains incoming | Nothing here; offer the local tip. |
| Incoming contains local | Fast-forward, carrying the Draft; Blocked if it can't be carried. |
| Diverged with a common ancestor | Keep both tips and wait for an explicit resolution. |
| Unrelated | Refuse. |

## Trust

Trust is local, per Machine and per link, and given explicitly on both ends. A peer connects through a restricted SSH command that speaks a versioned protocol over stdio. The protocol has requests for committed history, status and (where the target allows it) Assignment changes. It has none that runs a command, reads a file by path, or reads the Draft or Recovery. The local API's socket is never exposed to a peer.

A link is asked for once, by one user, with a key made for it. The other user agrees or declines, once, to the request they were shown. Either answer is final for that key: a declined or ended link is never dialed again, and asking anew makes a new key and so a new code. `Stage` in `crates/sk1ll-daemon/src/peers.rs` has the states and the only steps between them. On every later connection each side proves that it knows the key without sending it, because an address may lead to another Machine by then. Failures that aren't an answer are told apart by whether a user has to act. Those that pass are retried within a minute, the others every ten.

A link belongs to a Machine's identity, not to an address. It can have several SSH destinations in the order the user prefers. They are tried one after the other, never at once, because a link has one connection and two racing for it would only refuse each other. A connection moves back to a preferred destination by finishing what is under way and closing, not by running two sessions.

A host SSH doesn't know is trusted by its fingerprint, inside the flow that needs it, and not by sending the user to a terminal. sk1ll neither reads nor writes `known_hosts`: it runs the user's `ssh` with an askpass program that notes the question, and once the user agreed, answers with the very fingerprint they saw. SSH compares it and saves the key. That keeps the user's SSH configuration (jump hosts, ports, aliases) in force.

A daemon can't unlock a key, and asking an agent such as a password manager's at every reconnect would teach users to approve without reading. So sk1ll can make one key per Machine for links alone. It is installed over the user's own login, held in `authorized_keys` to `sk1ll peer serve`, and used only after a login with it was seen to run nothing else. Its line prints a mark first, which tells that login from one with a key named in the user's SSH configuration, as SSH tries those too. For that one login the askpass program also passes on a password or passphrase, as an answer to the exact question SSH asked and the user saw. It goes through a named pipe only the user can open, once. It is never on disk, nor in the environment, which SSH can be configured to send to the other side. The key has no passphrase, because whoever can read it can read the daemon's state too, and its restriction bounds what a copy is good for.

SSH is the only transport, and Tailscale is one network it can run over. sk1ll reads `tailscale status` on this Machine to suggest destinations and to explain why a host can't be reached. That is a convenience: nothing is dialed because it is on the tailnet, and no link depends on Tailscale or on the format of its output. sk1ll has to work where nothing but `HOME` and a short `PATH` is set, because native Tailscale SSH gives a command no more than that and ignores `authorized_keys`.

A trusted peer can change the content every connected Machine gives its agents. That is what syncing means, and the documentation says so.

## Considered Options

- Keep the Server and make it optional: two sync paths to maintain and test, and the simpler one would still need everything here.
- Let peers push into each other's repo with plain Git: a push into a checked-out branch bypasses the Engine, and with it the Draft, the pull journal and Recovery.
- Hosted discovery or a relay: another service to run and trust. An existing network such as Tailscale covers reachability, and a third Machine can carry commits between two that are never up together.
- Merge clean divergences automatically: two Machines doing so at the same time create two merge commits and diverge again. Deferred until a rule for that is tested.

## Consequences

- No migration from the Server exists. A deployment, its volumes and its credentials are left as they are.
- There is no fleet-wide Assignment log and no scope. Remote Assignment changes are a permission the target Machine grants a peer.
- Checks the Server's pre-receive hook made run where history enters a Machine: a commit is checked before it is made, and an incoming tip before it is applied ([ADR 0006](0006-items-have-stable-ids.md)).
