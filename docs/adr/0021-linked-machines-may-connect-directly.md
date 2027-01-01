# Linked Machines may connect directly

Status: accepted. Amends [ADR 0011](0011-machines-are-autonomous-peers.md), which made SSH the only transport.

A link over SSH stays open, and the Machine connected to registers it as a login of its user. Desktops then warn before every restart that somebody is logged in remotely, which hides the case where somebody is. The login is also more than a link needs: an account, for a stream of messages between two daemons.

So a daemon can listen on a TCP address the user chose, and a linked Machine can have a **direct destination**, `sk1ll://host:port`, beside its SSH destinations. What is said over either is the same protocol, and nobody is logged in for a direct one.

- **Off by default.** `sk1ll peer listen <address>` turns it on, on one IP address of this Machine, such as its Tailscale address. The choice is this Machine's own state, next to its links.
- **Linking stays on SSH.** SSH settles that the host is the right one before two Machines share anything. A direct connection is only for a link both users agreed to.
- **The link's key is what lets one in.** The connection is a Noise handshake, `Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`, with a key derived from the link's. Each side proves that it knows the key, what is sent is encrypted and can't be replayed, and a key that leaks later doesn't open what was recorded. The first message fits one link's key or none, so a Machine isn't named to whoever listens in. The handshake in the protocol itself runs inside, unchanged.
- **Strangers get no answer.** Without a link's key, the connection is closed without a word. Until the handshake is done, a connection has ten seconds, and only a few can be open.
- **A direct connection is for the one link it was opened with.** It can't ask for a new link, nor speak for another Machine.

Destinations keep their order and their rules: the first that works is used, and a preferred one takes over again. An SSH destination after a direct one is the way in when the port can't be reached. While that is in use, the login is there again.

## Considered Options

- Register the SSH session as a background one: its class is set by PAM before SSH knows which key logs in, so it would take a change to the system's configuration.
- A second `sshd` without PAM: a service and a host key more for each user to maintain.
- Connect now and then instead of staying connected: commits would wait, and a Machine that can't be dialed couldn't send its own at once.
- TLS with certificates: they would have to be made, pinned and renewed, to say what the link's key says already.
- Tell the linked Machine the address by itself: it would dial what another Machine names. The user sets where to connect, as for SSH.

## Consequences

- The daemon reads bytes from the network that `sshd` used to stand in front of. Before the handshake is done it reads 48 bytes and one frame, and parses none of it as a message.
- Whoever reads a Machine's `peers.json` can connect as that Machine, as before with its dedicated SSH key. Ending the link makes the key useless.
- A Machine that ended a link doesn't know its key any more and can't say so directly. The other one hears it over SSH, and with only a direct destination it shows that it isn't let in.
