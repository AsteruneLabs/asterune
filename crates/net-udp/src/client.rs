use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use asterune_game_protocol::encode;
use asterune_net::{ClientEvent, ClientTransport, Delivery, LinkStats, SendError, TransportKind};

use crate::handshake::{ClientHandshake, Established, HandshakeStep};
use crate::session::{CONNECT_RESEND, CONNECT_TIMEOUT, Connect, Link, Refused};

const MAX_CONNECT_ADDRESSES: usize = 4;
const POLL: Duration = Duration::from_millis(5);

const INBOUND_CAPACITY: usize = 4096;

struct Outgoing {
    delivery: Delivery,
    payload: Vec<u8>,
}

pub struct UdpClient {
    outbound: Mutex<Option<SyncSender<Outgoing>>>,
    latest: Mutex<std::collections::BTreeMap<u32, Outgoing>>,
    inbound: Mutex<Receiver<ClientEvent>>,
    stats: Arc<Mutex<LinkStats>>,
    backlogged: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl UdpClient {
    pub fn connect(connect: Connect) -> Result<Self> {
        let addrs: Vec<SocketAddr> = connect
            .endpoint
            .to_socket_addrs()
            .with_context(|| format!("failed to resolve {}", connect.endpoint))?
            .take(MAX_CONNECT_ADDRESSES)
            .collect();
        if addrs.is_empty() {
            anyhow::bail!("no addresses for {}", connect.endpoint);
        }
        let (out_tx, out_rx) = mpsc::sync_channel(INBOUND_CAPACITY);
        let (in_tx, in_rx) = mpsc::sync_channel(INBOUND_CAPACITY);
        let stats = Arc::new(Mutex::new(LinkStats::default()));
        let backlogged = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let thread_state = ThreadState {
            stats: Arc::clone(&stats),
            backlogged: Arc::clone(&backlogged),
            closed: Arc::clone(&closed),
        };
        thread::Builder::new()
            .name("asterune-net-udp".into())
            .spawn(move || {
                let reason = match run_socket(&addrs, connect, &out_rx, &in_tx, &thread_state) {
                    Ok(reason) => reason,
                    Err(error) => format!("{error:#}"),
                };
                thread_state.closed.store(true, Ordering::Relaxed);
                let _ = in_tx.send(ClientEvent::Disconnected { reason });
            })
            .context("failed to start the network thread")?;
        Ok(Self {
            outbound: Mutex::new(Some(out_tx)),
            latest: Mutex::new(std::collections::BTreeMap::new()),
            inbound: Mutex::new(in_rx),
            stats,
            backlogged,
            closed,
        })
    }
}

struct ThreadState {
    stats: Arc<Mutex<LinkStats>>,
    backlogged: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl ClientTransport for UdpClient {
    fn send(&self, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(SendError::Closed);
        }
        if !delivery.is_reliable() && payload.len() > asterune_net::MAX_PAYLOAD {
            return Err(SendError::TooLarge {
                bytes: payload.len(),
                limit: asterune_net::MAX_PAYLOAD,
            });
        }
        let outgoing = Outgoing {
            delivery,
            payload: payload.to_vec(),
        };
        let queue = self.outbound.lock().map_err(|_| SendError::Closed)?;
        let Some(queue) = queue.as_ref() else {
            return Err(SendError::Closed);
        };
        match queue.try_send(outgoing) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(SendError::Backlogged),
            Err(TrySendError::Disconnected(_)) => Err(SendError::Closed),
        }
    }

    fn send_latest(&self, tag: u32, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(SendError::Closed);
        }
        self.latest.lock().map_err(|_| SendError::Closed)?.insert(
            tag,
            Outgoing {
                delivery,
                payload: payload.to_vec(),
            },
        );
        Ok(())
    }

    fn poll(&self) -> Option<ClientEvent> {
        if let (Ok(mut latest), Ok(queue)) = (self.latest.lock(), self.outbound.lock())
            && let Some(queue) = queue.as_ref()
        {
            while let Some((_, outgoing)) = latest.pop_first() {
                if queue.try_send(outgoing).is_err() {
                    break;
                }
            }
        }
        self.inbound.lock().ok()?.try_recv().ok()
    }

    fn stats(&self) -> LinkStats {
        self.stats.lock().map(|stats| *stats).unwrap_or_default()
    }

    fn kind(&self) -> TransportKind {
        TransportKind::DirectUdp
    }

    fn is_backlogged(&self) -> bool {
        self.backlogged.load(Ordering::Relaxed)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        if let Ok(mut queue) = self.outbound.lock() {
            queue.take();
        }
    }
}

fn run_socket(
    addrs: &[SocketAddr],
    connect: Connect,
    outbound: &Receiver<Outgoing>,
    inbound: &SyncSender<ClientEvent>,
    state: &ThreadState,
) -> Result<String> {
    let timing = connect.timing;
    let mut last_error = None;
    let mut connected = None;
    for addr in addrs {
        let socket = UdpSocket::bind(match addr {
            SocketAddr::V4(_) => "0.0.0.0:0",
            SocketAddr::V6(_) => "[::]:0",
        })
        .context("failed to bind udp socket")?;
        if let Err(error) = socket.connect(addr) {
            last_error =
                Some(anyhow::Error::from(error).context(format!("failed to set udp peer {addr}")));
            continue;
        }
        socket.set_read_timeout(Some(POLL))?;
        match handshake(&socket, connect.handshake()?) {
            Ok(established) => {
                connected = Some((socket, established));
                break;
            }
            Err(error) => {
                if error.downcast_ref::<Refused>().is_some() || addrs.len() == 1 {
                    return Err(error);
                }
                last_error = Some(error.context(format!("connecting to {addr}")));
            }
        }
    }
    let Some((socket, established)) = connected else {
        return Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no addresses to connect to")));
    };
    let accept = encode(&established.accept).unwrap_or_default();
    if inbound.send(ClientEvent::Connected { accept }).is_err() {
        return Ok("the game closed the session".into());
    }

    let mut link = Link::new(&established, timing, Instant::now());
    let mut buffer = [0u8; 64 * 1024];
    let mut wire: Vec<Vec<u8>> = Vec::new();
    loop {
        match socket.recv(&mut buffer) {
            Ok(length) => {
                for payload in link.receive(&buffer[..length], Instant::now()) {
                    if inbound.send(ClientEvent::Payload(payload)).is_err() {
                        let _ = socket.send(&link.farewell());
                        return Ok("the game closed the session".into());
                    }
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error).context("udp receive failed"),
        }

        loop {
            match outbound.try_recv() {
                Ok(Outgoing { delivery, payload }) => link.send(&payload, delivery),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = socket.send(&link.farewell());
                    return Ok("the game closed the session".into());
                }
            }
        }

        let now = Instant::now();
        link.transmit(now, &mut wire);
        for datagram in &wire {
            if let Err(error) = socket.send(datagram) {
                static REFUSALS: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                let failures = REFUSALS.fetch_add(1, Ordering::Relaxed) + 1;
                if failures.is_power_of_two() {
                    tracing::warn!(bytes = datagram.len(), failures, %error, "UDP send failed");
                }
            }
        }
        if let Ok(mut stats) = state.stats.lock() {
            *stats = link.stats();
        }
        if let Some(reason) = link.ended(now) {
            state
                .backlogged
                .store(link.is_backlogged(), Ordering::Relaxed);
            return Ok(reason.into());
        }
    }
}

fn handshake(socket: &UdpSocket, mut handshake: ClientHandshake) -> Result<Established> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut last_sent: Option<Instant> = None;
    let mut buffer = [0u8; 4096];
    loop {
        let now = Instant::now();
        if now >= deadline {
            anyhow::bail!("the game server did not answer the connect request");
        }
        if last_sent.is_none_or(|at| now.duration_since(at) >= CONNECT_RESEND) {
            socket
                .send(&handshake.request_datagram())
                .context("failed to send the connect request")?;
            last_sent = Some(now);
        }
        match socket.recv(&mut buffer) {
            Ok(length) => match handshake.handle(&buffer[..length]) {
                HandshakeStep::Accepted(established) => return Ok(established),
                HandshakeStep::Challenged => last_sent = None,
                HandshakeStep::Denied(deny) => {
                    return Err(Refused {
                        code: deny.code,
                        message: deny.message,
                    }
                    .into());
                }
                HandshakeStep::Ignored(reason) => {
                    tracing::debug!(reason, "Ignored connect accept")
                }
                HandshakeStep::Waiting => {}
            },
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error).context("udp receive failed during the handshake"),
        }
    }
}
