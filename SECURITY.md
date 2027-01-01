# Security

## Reporting a vulnerability

Please don't open a public issue. Report it privately through
[GitHub's private vulnerability reporting](https://github.com/0xV1p3r/0xSk1ll/security/advisories/new),
with the affected version (`sk1ll --version`), what an attacker needs and
what they can do.

## Supported versions

Only the latest release gets fixes.

## The trust model in brief

- Skills and Rules are instructions for your agents, and a Skill can hold
  scripts they run. Whoever can commit to your skills repo can change what
  your agents do: every linked Machine, and anyone who can push to a Git
  backup you pull from. Link only Machines you trust that far.
- A link needs SSH access and the user's approval on both Machines. The
  daemon refuses hosts missing from `known_hosts`. If you trust a new host in
  the app or `sk1ll peer add`, SSH adds the key with the fingerprint you were
  shown, and no other. A changed key is never offered. The protocol exchanges
  commits, status and, where the target Machine allows it, Assignment
  changes. It can't run a command, read a file or show a Draft's contents or
  Recovery.
- An SSH key of yours can do whatever your account allows, unless you
  [restrict it to `sk1ll peer serve`](docs/machines.md#restrict-the-ssh-key).
  [A dedicated key](docs/machines.md#a-dedicated-key) is restricted to that.
  It has no passphrase and is readable only by your user. To install it, sk1ll
  passes a password or passphrase you type to SSH once, through a
  pipe only your user can open, and neither stores nor logs it. Tailscale
  SSH ignores the restriction: see
  [On a tailnet](docs/machines.md#on-a-tailnet).
- With `sk1ll peer listen`, which is off by default, the daemon takes
  connections from the network itself. Only a Machine that knows a link's key
  gets an answer, and the connection is encrypted with it: see
  [ADR 0021](docs/adr/0021-linked-machines-may-connect-directly.md).
- Ending a link stops the exchange, not SSH access. Remove the key from
  `authorized_keys` yourself.
- The Git backup is reached with your own Git credentials, which sk1ll
  doesn't store. The remote's host can read everything you push.
- The daemon's local API is a Unix socket only its user can open.
- Imported skills are content written by their authors and run by your
  agents. Review an import (`sk1ll diff`) before you commit it.

[Known limitations](docs/known-limitations.md) lists the edge cases sync's
safety guarantees don't cover.
