#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAX_DATAGRAM: usize = 2048;

const READ_PATIENCE: Duration = Duration::from_millis(200);

fn read_until_stopped(
    socket: Arc<UdpSocket>,
    stop: Arc<AtomicBool>,
    mut deliver: impl FnMut(Vec<u8>, SocketAddr) -> bool + Send + 'static,
    name: String,
) -> io::Result<()> {
    socket.set_read_timeout(Some(READ_PATIENCE))?;
    std::thread::Builder::new().name(name).spawn(move || {
        let mut buffer = [0u8; MAX_DATAGRAM];
        while !stop.load(Ordering::Relaxed) {
            match socket.recv_from(&mut buffer) {
                Ok((size, from)) => {
                    if !deliver(buffer[..size].to_vec(), from) {
                        return;
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(_) => return,
            }
        }
    })?;
    Ok(())
}

struct Peer {
    socket: Arc<UdpSocket>,
    stop: Arc<AtomicBool>,
}

pub struct HostTunnel {
    server: SocketAddr,
    peers: HashMap<u64, Peer>,
    sent: Sender<(u64, Vec<u8>)>,
    received: Receiver<(u64, Vec<u8>)>,
}

impl HostTunnel {
    pub fn new(server: SocketAddr) -> Self {
        let (sent, received) = channel();
        Self {
            server,
            peers: HashMap::new(),
            sent,
            received,
        }
    }

    pub fn server(&self) -> SocketAddr {
        self.server
    }

    pub fn deliver(&mut self, peer: u64, datagram: &[u8]) -> io::Result<()> {
        if !self.peers.contains_key(&peer) {
            let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?);
            socket.connect(self.server)?;
            let stop = Arc::new(AtomicBool::new(false));
            let sent = self.sent.clone();
            read_until_stopped(
                Arc::clone(&socket),
                Arc::clone(&stop),
                move |datagram, _| sent.send((peer, datagram)).is_ok(),
                format!("collaborate-test-peer-{peer}"),
            )?;
            self.peers.insert(peer, Peer { socket, stop });
        }
        self.peers[&peer].socket.send(datagram).map(|_| ())
    }

    pub fn take(&self) -> Vec<(u64, Vec<u8>)> {
        self.received.try_iter().collect()
    }

    pub fn remove(&mut self, peer: u64) {
        if let Some(gone) = self.peers.remove(&peer) {
            gone.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn peers(&self) -> impl Iterator<Item = u64> + '_ {
        self.peers.keys().copied()
    }
}

impl Drop for HostTunnel {
    fn drop(&mut self) {
        for peer in self.peers.values() {
            peer.stop.store(true, Ordering::Relaxed);
        }
    }
}

pub struct PlayerTunnel {
    socket: Arc<UdpSocket>,
    client: Arc<Mutex<Option<SocketAddr>>>,
    stop: Arc<AtomicBool>,
    received: Receiver<Vec<u8>>,
}

impl PlayerTunnel {
    pub fn open() -> io::Result<Self> {
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?);
        let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (sent, received) = channel();
        let heard = Arc::clone(&client);
        read_until_stopped(
            Arc::clone(&socket),
            Arc::clone(&stop),
            move |datagram, from| {
                *heard.lock().expect("client address") = Some(from);
                sent.send(datagram).is_ok()
            },
            "collaborate-test-player".into(),
        )?;
        Ok(Self {
            socket,
            client,
            stop,
            received,
        })
    }

    pub fn endpoint(&self) -> SocketAddr {
        self.socket.local_addr().expect("a bound socket")
    }

    pub fn deliver(&self, datagram: &[u8]) -> io::Result<()> {
        let client = *self.client.lock().expect("client address");
        match client {
            Some(client) => self.socket.send_to(datagram, client).map(|_| ()),
            None => Ok(()),
        }
    }

    pub fn take(&self) -> Vec<Vec<u8>> {
        self.received.try_iter().collect()
    }
}

impl Drop for PlayerTunnel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
