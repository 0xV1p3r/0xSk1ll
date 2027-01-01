//! Connections between linked Machines without SSH, and so without a login:
//! a daemon listens on the address its user chose, and the other one dials
//! `sk1ll://host:port` (ADR 0021).
//!
//! A Noise handshake with a key derived from the link's shows each side that
//! the other knows it, and encrypts what follows. Which link it is comes out
//! of the handshake too: its first message fits one link's key or none, and
//! whoever has none hears nothing. Inside runs the same protocol as over SSH.
//!
//! On the wire: a handshake message of [`HELLO`] bytes each way, then frames,
//! each a length of two bytes and that many of ciphertext, numbered from 0.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, ensure};
use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::sync::Semaphore;

use super::{Link, Listening, link};
use crate::daemon::Daemon;
use crate::error::Error;
use crate::local_api::{CheckStep, DIRECT, Event, PeerProblem};

/// Where a daemon listens if its user names no port.
pub(crate) const PORT: u16 = 47600;

/// The initiator's first message shows that it knows the key (`psk0`).
const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";

/// Both sides must mean the same thing by the bytes that follow.
const PROLOGUE: &[u8] = b"sk1ll direct 1";

/// A handshake message: an ephemeral key and the tag of an empty payload.
const HELLO: usize = 32 + TAG;
const TAG: usize = 16;

/// The most a frame holds: a Noise message has 65535 bytes at most.
const FRAME: usize = u16::MAX as usize - TAG;

/// How long a host has to take a connection, and then to shake hands.
const PATIENCE: Duration = Duration::from_secs(10);

/// How many connections may be open that haven't shown a link's key yet.
const STRANGERS: usize = 32;

/// A frame that isn't taken for this long never will be.
const STALLED: Duration = Duration::from_secs(75);

/// How long the one direction has to end after the other did.
const PARTING: Duration = Duration::from_secs(5);

fn key_of(link_key: &str) -> [u8; 32] {
    Sha256::new().chain_update(b"sk1ll direct\0").chain_update(link_key).finalize().into()
}

fn handshake(link_key: &str, dials: bool) -> Result<HandshakeState, snow::Error> {
    let key = key_of(link_key);
    let builder = Builder::new(PATTERN.parse()?).prologue(PROLOGUE)?.psk(0, &key)?;
    if dials { builder.build_initiator() } else { builder.build_responder() }
}

/// The host and port of a direct destination.
pub(crate) fn address(destination: &str) -> Result<(String, u16), Error> {
    let bad =
        || Error::BadRequest(format!("`{destination}` is no direct destination, such as {DIRECT}100.64.0.2:{PORT}"));
    let rest = destination.strip_prefix(DIRECT).ok_or_else(bad)?;
    let (host, port) = match rest.strip_prefix('[') {
        Some(rest) => {
            let (ip, port) = rest.split_once(']').ok_or_else(bad)?;
            ip.parse::<std::net::Ipv6Addr>().map_err(|_| bad())?;
            (ip, if port.is_empty() { None } else { Some(port.strip_prefix(':').ok_or_else(bad)?) })
        }
        None => rest.split_once(':').map_or((rest, None), |(host, port)| (host, Some(port))),
    };
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c.is_control() || "/@?#[]".contains(c)) {
        return Err(bad());
    }
    if host.contains(':') && !rest.starts_with('[') {
        return Err(bad());
    }
    let port = port.map_or(Ok(PORT), str::parse).ok().filter(|port| *port != 0).ok_or_else(bad)?;
    Ok((host.to_string(), port))
}

/// The address to listen on that a user wrote, an IP address with or without a port.
pub(crate) fn listen_address(text: &str) -> Result<SocketAddr, Error> {
    let text = text.trim();
    let bare = text.strip_prefix('[').and_then(|text| text.strip_suffix(']')).unwrap_or(text);
    let at = bare.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, PORT)).or_else(|_| text.parse::<SocketAddr>());
    at.ok().filter(|at| at.port() != 0).ok_or_else(|| {
        Error::BadRequest(format!("`{text}` is no IP address of this Machine, such as 100.64.0.2 or 100.64.0.2:{PORT}"))
    })
}

/// Connects to `destination` as the link with `link_key`. The stream ends
/// when the connection does, and dropping it ends the connection.
pub(crate) async fn connect(destination: &str, link_key: &str) -> Result<UnixStream, PeerProblem> {
    let reach = |message: String| PeerProblem::at(CheckStep::Reach, message);
    let (host, port) = address(destination).map_err(|e| reach(e.to_string()))?;
    let hint = "sk1ll has to listen there (`sk1ll peer listen`), and a firewall to let the port through";
    let mut tcp = match tokio::time::timeout(PATIENCE, TcpStream::connect((host.as_str(), port))).await {
        Ok(Ok(tcp)) => tcp,
        Ok(Err(e)) => return Err(reach(format!("can't connect to {host} port {port}: {e}. {hint}"))),
        Err(_) => return Err(reach(format!("{host} port {port} doesn't answer. {hint}"))),
    };
    let noise = match tokio::time::timeout(PATIENCE, greet(&mut tcp, link_key)).await {
        Ok(Ok(noise)) => noise,
        Ok(Err(e)) => {
            tracing::debug!("{destination}: {e:#}");
            let message = format!(
                "what answers at {host} port {port} doesn't know this link: it is another Machine, or the link was \
                 ended there"
            );
            return Err(PeerProblem::at(CheckStep::Login, message));
        }
        Err(_) => return Err(reach(format!("{host} port {port} takes the connection, but doesn't answer"))),
    };
    let (ours, theirs) = UnixStream::pair().map_err(|e| reach(format!("making a socket: {e}")))?;
    tokio::spawn(carry(tcp, noise, Vec::new(), ours));
    Ok(theirs)
}

async fn greet(tcp: &mut TcpStream, link_key: &str) -> anyhow::Result<StatelessTransportState> {
    tcp.set_nodelay(true)?;
    let mut noise = handshake(link_key, true)?;
    let mut message = [0; HELLO];
    let size = noise.write_message(&[], &mut message)?;
    tcp.write_all(&message[..size]).await?;
    tcp.read_exact(&mut message).await?;
    noise.read_message(&message, &mut [0; HELLO])?;
    Ok(noise.into_stateless_transport_mode()?)
}

/// Takes connections on the address the user chose, if any, until it changes.
/// Those that came in on the old one end with it.
pub(crate) async fn listen(d: Arc<Daemon>) {
    let mut wanted = d.peers.listen_changes();
    loop {
        let at = *wanted.borrow_and_update();
        tokio::select! {
            () = serve(&d, at) => {}
            changed = wanted.changed() => if changed.is_err() { return },
        }
    }
}

async fn serve(d: &Arc<Daemon>, at: Option<SocketAddr>) {
    let outcome = |problem| {
        d.peers.set_listening(Listening { at, problem });
        d.event(Event::Peers);
    };
    let Some(at) = at else {
        outcome(None);
        return std::future::pending().await;
    };
    let listener = loop {
        match TcpListener::bind(at).await {
            Ok(listener) => break listener,
            // Such as a Tailscale address before Tailscale is up.
            Err(e) => {
                tracing::warn!("can't listen for linked Machines on {at}: {e}");
                outcome(Some(format!("can't listen on {at}: {e}")));
                tokio::time::sleep(d.cfg.peer_retry * 10).await;
            }
        }
    };
    tracing::info!("listening for linked Machines on {at}");
    outcome(None);
    let strangers = Arc::new(Semaphore::new(STRANGERS));
    // Dropped with this future, which closes them.
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let Ok(permit) = strangers.clone().acquire_owned().await else { return };
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((tcp, _)) => {
                    let d = d.clone();
                    connections.spawn(async move {
                        let mut tcp = tcp;
                        let shaken = tokio::time::timeout(PATIENCE, admit(&d, &mut tcp)).await;
                        drop(permit);
                        match shaken {
                            Ok(Ok((link, noise, first))) => take(d, link, tcp, noise, first).await,
                            Ok(Err(e)) => tracing::debug!("a direct connection was refused: {e:#}"),
                            Err(_) => tracing::debug!("a direct connection said nothing in time"),
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("taking a direct connection: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

/// Finds the link whose key the other side knows. Ends with its first frame:
/// the handshake's first message could be one recorded earlier, a frame can't.
async fn admit(d: &Daemon, tcp: &mut TcpStream) -> anyhow::Result<(Link, StatelessTransportState, Vec<u8>)> {
    tcp.set_nodelay(true)?;
    let mut message = [0; HELLO];
    tcp.read_exact(&mut message).await?;
    let mut links = d.peers.links().into_iter().filter(|link| link.stage.dials());
    let found = links.find_map(|link| {
        let mut noise = handshake(&link.key, false).ok()?;
        noise.read_message(&message, &mut [0; HELLO]).ok()?;
        Some((link, noise))
    });
    let (link, mut noise) = found.context("it knows no link's key")?;
    let size = noise.write_message(&[], &mut message)?;
    tcp.write_all(&message[..size]).await?;
    let noise = noise.into_stateless_transport_mode()?;
    let first = read_frame(tcp, &noise, 0).await?.context("it said nothing")?;
    Ok((link, noise, first))
}

async fn take(d: Arc<Daemon>, link: Link, tcp: TcpStream, noise: StatelessTransportState, first: Vec<u8>) {
    let (ours, theirs) = match UnixStream::pair() {
        Ok(pair) => pair,
        Err(e) => return tracing::warn!("making a socket: {e}"),
    };
    // Not ended with the listener, as it may be writing: it hears the end.
    tokio::spawn(async move {
        if let Err(e) = link::take_call(&d, theirs, Some(&link)).await {
            tracing::info!("a direct connection from {} ended: {e:#}", link.name);
        }
    });
    carry(tcp, noise, first, ours).await;
}

/// Carries what is said between `inner`, in the clear, and `tcp` until
/// either ends. `first`: what the first frame held, if it was read already.
async fn carry(tcp: TcpStream, noise: StatelessTransportState, first: Vec<u8>, inner: UnixStream) {
    let (mut from_there, mut to_there) = tcp.into_split();
    let (mut from_here, mut to_here) = inner.into_split();
    let noise = &noise;
    let inward = async move {
        let mut number = u64::from(!first.is_empty());
        to_here.write_all(&first).await?;
        while let Some(text) = read_frame(&mut from_there, noise, number).await? {
            to_here.write_all(&text).await?;
            number += 1;
        }
        to_here.shutdown().await?;
        anyhow::Ok(())
    };
    let outward = async move {
        let mut text = vec![0; FRAME];
        let mut number = 0;
        loop {
            let size = from_here.read(&mut text).await?;
            if size == 0 {
                break;
            }
            let sent = write_frame(&mut to_there, noise, number, &text[..size]);
            tokio::time::timeout(STALLED, sent).await.context("the other side takes nothing")??;
            number += 1;
        }
        to_there.shutdown().await?;
        anyhow::Ok(())
    };
    tokio::pin!(inward, outward);
    let ended = tokio::select! {
        ended = &mut inward => {
            let _ = tokio::time::timeout(PARTING, outward).await;
            ended
        }
        ended = &mut outward => {
            let _ = tokio::time::timeout(PARTING, inward).await;
            ended
        }
    };
    if let Err(e) = ended {
        tracing::debug!("a direct connection broke: {e:#}");
    }
}

/// The text of frame `number`; `None` at the end of the stream.
async fn read_frame<R: AsyncRead + Unpin>(
    from: &mut R,
    noise: &StatelessTransportState,
    number: u64,
) -> anyhow::Result<Option<Vec<u8>>> {
    let mut size = [0; 2];
    if from.read(&mut size[..1]).await? == 0 {
        return Ok(None);
    }
    from.read_exact(&mut size[1..]).await?;
    let size = usize::from(u16::from_be_bytes(size));
    // An empty one is never sent.
    ensure!(size > TAG, "a frame is too short");
    let mut sealed = vec![0; size];
    from.read_exact(&mut sealed).await?;
    let mut text = vec![0; size];
    let size = noise.read_message(number, &sealed, &mut text)?;
    text.truncate(size);
    Ok(Some(text))
}

async fn write_frame<W: AsyncWrite + Unpin>(
    to: &mut W,
    noise: &StatelessTransportState,
    number: u64,
    text: &[u8],
) -> anyhow::Result<()> {
    let mut frame = vec![0; 2 + text.len() + TAG];
    let size = noise.write_message(number, text, &mut frame[2..])?;
    frame[..2].copy_from_slice(&u16::try_from(size)?.to_be_bytes());
    to.write_all(&frame[..2 + size]).await?;
    Ok(())
}
