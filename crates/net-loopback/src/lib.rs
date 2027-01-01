#![forbid(unsafe_code)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use asterune_net::{
    ClientEvent, ClientTransport, Delivery, Lane, LinkStats, PeerId, SendError, ServerEvent,
    ServerTransport, TransportKind, Wake,
};

type WakeSlot = Arc<Mutex<Option<Wake>>>;

fn notify(slot: &WakeSlot) {
    if let Ok(wake) = slot.lock()
        && let Some(wake) = wake.as_ref()
    {
        wake.notify();
    }
}

#[derive(Default)]
struct Lanes {
    queues: BTreeMap<u8, VecDeque<Vec<u8>>>,
    next: u8,
    bytes: u64,
}

impl Lanes {
    fn push(&mut self, delivery: Delivery, payload: Vec<u8>) {
        self.bytes = self.bytes.saturating_add(payload.len() as u64);
        let lane = self.queues.entry(delivery.lane().index()).or_default();
        if let Delivery::UnreliableSequenced(_) = delivery {
            lane.clear();
        }
        lane.push_back(payload);
    }

    fn pop(&mut self) -> Option<Vec<u8>> {
        for step in 0..Lane::COUNT {
            let index = (self.next + step) % Lane::COUNT;
            if let Some(queue) = self.queues.get_mut(&index)
                && let Some(payload) = queue.pop_front()
            {
                self.next = (index + 1) % Lane::COUNT;
                return Some(payload);
            }
        }
        None
    }
}

#[derive(Default)]
struct Link {
    to_server: Mutex<Lanes>,
    to_client: Mutex<Lanes>,
    closed: AtomicBool,
    reason: Mutex<Option<String>>,
    accept: Mutex<Option<Vec<u8>>>,
    hello: Mutex<Option<Vec<u8>>>,
    server_wake: WakeSlot,
}

impl Link {
    fn close(&self, reason: &str) {
        if !self.closed.swap(true, Ordering::SeqCst)
            && let Ok(mut held) = self.reason.lock()
        {
            *held = Some(reason.to_owned());
        }
    }

    fn reason(&self) -> String {
        self.reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
            .unwrap_or_else(|| "the session ended".to_owned())
    }
}

pub struct LoopbackClient {
    link: Arc<Link>,
    greeted: AtomicBool,
    farewelled: AtomicBool,
    latest: Mutex<BTreeMap<u32, (Delivery, Vec<u8>)>>,
}

impl ClientTransport for LoopbackClient {
    fn send(&self, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        if self.link.closed.load(Ordering::SeqCst) {
            return Err(SendError::Closed);
        }
        self.link
            .to_server
            .lock()
            .map_err(|_| SendError::Closed)?
            .push(delivery, payload.to_vec());
        notify(&self.link.server_wake);
        Ok(())
    }

    fn send_latest(&self, tag: u32, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        if self.link.closed.load(Ordering::SeqCst) {
            return Err(SendError::Closed);
        }
        self.latest
            .lock()
            .map_err(|_| SendError::Closed)?
            .insert(tag, (delivery, payload.to_vec()));
        Ok(())
    }

    fn poll(&self) -> Option<ClientEvent> {
        if !self.greeted.swap(true, Ordering::SeqCst) {
            let accept = self
                .link
                .accept
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .unwrap_or_default();
            return Some(ClientEvent::Connected { accept });
        }
        if let Ok(mut latest) = self.latest.lock()
            && !latest.is_empty()
            && let Ok(mut queue) = self.link.to_server.lock()
        {
            while let Some((_, (delivery, payload))) = latest.pop_first() {
                queue.push(delivery, payload);
            }
            notify(&self.link.server_wake);
        }
        if let Ok(mut queue) = self.link.to_client.lock()
            && let Some(payload) = queue.pop()
        {
            return Some(ClientEvent::Payload(payload));
        }
        if self.link.closed.load(Ordering::SeqCst) && !self.farewelled.swap(true, Ordering::SeqCst)
        {
            return Some(ClientEvent::Disconnected {
                reason: self.link.reason(),
            });
        }
        None
    }

    fn stats(&self) -> LinkStats {
        LinkStats {
            bytes_sent: self
                .link
                .to_server
                .lock()
                .map(|lanes| lanes.bytes)
                .unwrap_or_default(),
            bytes_received: self
                .link
                .to_client
                .lock()
                .map(|lanes| lanes.bytes)
                .unwrap_or_default(),
            rtt: Some(asterune_platform::time::Duration::ZERO),
            ..LinkStats::default()
        }
    }

    fn kind(&self) -> TransportKind {
        TransportKind::Loopback
    }

    fn is_backlogged(&self) -> bool {
        false
    }

    fn close(&self) {
        self.link.close("the game closed the session");
        notify(&self.link.server_wake);
    }
}

type Arrivals = Arc<Mutex<VecDeque<(PeerId, Arc<Link>)>>>;

#[derive(Clone)]
pub struct LoopbackListener {
    inbox: Arrivals,
    next_peer: Arc<std::sync::atomic::AtomicU64>,
    wake: WakeSlot,
}

impl LoopbackListener {
    pub fn connect(&self, hello: Vec<u8>, accept: Vec<u8>) -> LoopbackClient {
        let link = Arc::new(Link {
            server_wake: Arc::clone(&self.wake),
            ..Link::default()
        });
        if let Ok(mut slot) = link.accept.lock() {
            *slot = Some(accept);
        }
        if let Ok(mut slot) = link.hello.lock() {
            *slot = Some(hello);
        }
        let peer = PeerId(self.next_peer.fetch_add(1, Ordering::Relaxed));
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push_back((peer, Arc::clone(&link)));
        }
        notify(&self.wake);
        LoopbackClient {
            link,
            greeted: AtomicBool::new(false),
            farewelled: AtomicBool::new(false),
            latest: Mutex::new(BTreeMap::new()),
        }
    }
}

pub struct LoopbackServer {
    peers: Vec<(PeerId, Arc<Link>)>,
    inbox: Arrivals,
    ending: VecDeque<(PeerId, String)>,
    next_peer: Arc<std::sync::atomic::AtomicU64>,
    wake: WakeSlot,
}

impl Default for LoopbackServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopbackServer {
    pub fn new() -> Self {
        Self {
            peers: Vec::new(),
            inbox: Arc::default(),
            ending: VecDeque::new(),
            next_peer: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            wake: WakeSlot::default(),
        }
    }

    pub fn listener(&self) -> LoopbackListener {
        LoopbackListener {
            inbox: Arc::clone(&self.inbox),
            next_peer: Arc::clone(&self.next_peer),
            wake: Arc::clone(&self.wake),
        }
    }

    pub fn accept(&mut self, hello: Vec<u8>, accept: Vec<u8>) -> LoopbackClient {
        self.listener().connect(hello, accept)
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    fn link(&self, peer: PeerId) -> Option<&Arc<Link>> {
        self.peers
            .iter()
            .find(|(id, _)| *id == peer)
            .map(|(_, link)| link)
    }
}

impl ServerTransport for LoopbackServer {
    fn set_wake(&mut self, wake: Wake) {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(wake);
        }
    }

    fn poll(&mut self) -> Option<ServerEvent> {
        let waiting = self
            .inbox
            .lock()
            .ok()
            .and_then(|mut inbox| inbox.pop_front());
        if let Some((peer, link)) = waiting {
            let hello = link
                .hello
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .unwrap_or_default();
            self.peers.push((peer, link));
            return Some(ServerEvent::Connected { peer, hello });
        }
        let start = self.peers.len();
        for _ in 0..start {
            self.peers.rotate_left(1);
            let Some((peer, link)) = self.peers.last() else {
                break;
            };
            let (peer, link) = (*peer, Arc::clone(link));
            if let Ok(mut queue) = link.to_server.lock()
                && let Some(bytes) = queue.pop()
            {
                return Some(ServerEvent::Payload { peer, bytes });
            }
        }
        if let Some(index) = self.peers.iter().position(|(_, link)| {
            link.closed.load(Ordering::SeqCst)
                && link
                    .to_server
                    .lock()
                    .map(|queue| queue.queues.values().all(VecDeque::is_empty))
                    .unwrap_or(true)
        }) {
            let (peer, link) = self.peers.remove(index);
            self.ending.push_back((peer, link.reason()));
        }
        self.ending
            .pop_front()
            .map(|(peer, reason)| ServerEvent::Disconnected { peer, reason })
    }

    fn send(&mut self, peer: PeerId, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        let Some(link) = self.link(peer) else {
            return Ok(());
        };
        if link.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        link.to_client
            .lock()
            .map_err(|_| SendError::Closed)?
            .push(delivery, payload.to_vec());
        Ok(())
    }

    fn flush(&mut self) {}

    fn stats(&self, peer: PeerId) -> Option<LinkStats> {
        let link = self.link(peer)?;
        Some(LinkStats {
            bytes_sent: link
                .to_client
                .lock()
                .map(|lanes| lanes.bytes)
                .unwrap_or_default(),
            bytes_received: link
                .to_server
                .lock()
                .map(|lanes| lanes.bytes)
                .unwrap_or_default(),
            rtt: Some(asterune_platform::time::Duration::ZERO),
            ..LinkStats::default()
        })
    }

    fn kind(&self) -> TransportKind {
        TransportKind::Loopback
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        if let Some(link) = self.link(peer) {
            link.close(reason);
        }
    }

    fn peer_address(&self, peer: PeerId) -> Option<String> {
        self.link(peer).map(|_| "loopback".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain_client(client: &LoopbackClient) -> Vec<ClientEvent> {
        std::iter::from_fn(|| client.poll()).collect()
    }

    fn drain_server(server: &mut LoopbackServer) -> Vec<ServerEvent> {
        std::iter::from_fn(|| server.poll()).collect()
    }

    #[test]
    fn session_bidirectional_payloads() {
        let mut server = LoopbackServer::new();
        let client = server.accept(b"player-one".to_vec(), b"accepted".to_vec());

        assert_eq!(
            drain_server(&mut server),
            vec![ServerEvent::Connected {
                peer: PeerId(1),
                hello: b"player-one".to_vec()
            }]
        );
        assert_eq!(
            drain_client(&client),
            vec![ClientEvent::Connected {
                accept: b"accepted".to_vec()
            }]
        );

        client
            .send(b"shot", Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();
        assert_eq!(
            drain_server(&mut server),
            vec![ServerEvent::Payload {
                peer: PeerId(1),
                bytes: b"shot".to_vec()
            }]
        );

        server
            .send(PeerId(1), b"hit", Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();
        assert_eq!(
            drain_client(&client),
            vec![ClientEvent::Payload(b"hit".to_vec())]
        );
        assert_eq!(client.kind(), TransportKind::Loopback);
        assert_eq!(server.peer_address(PeerId(1)).as_deref(), Some("loopback"));
    }

    #[test]
    fn lanes_ordered_independently() {
        let mut server = LoopbackServer::new();
        let client = server.accept(Vec::new(), Vec::new());
        drain_server(&mut server);

        client
            .send(b"bulk-1", Delivery::ReliableOrdered(Lane::BULK))
            .unwrap();
        client
            .send(b"bulk-2", Delivery::ReliableOrdered(Lane::BULK))
            .unwrap();
        client
            .send(b"shot-1", Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();

        let payloads: Vec<Vec<u8>> = drain_server(&mut server)
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::Payload { bytes, .. } => Some(bytes),
                _ => None,
            })
            .collect();
        let bulk: Vec<&Vec<u8>> = payloads.iter().filter(|p| p.starts_with(b"bulk")).collect();
        assert_eq!(bulk, vec![&b"bulk-1".to_vec(), &b"bulk-2".to_vec()]);
        let shot = payloads
            .iter()
            .position(|p| p.starts_with(b"shot"))
            .unwrap();
        assert!(shot < 2, "gameplay waited behind bulk: {payloads:?}");
    }

    #[test]
    fn sequenced_payload_supersedes_unread() {
        let mut server = LoopbackServer::new();
        let client = server.accept(Vec::new(), Vec::new());
        drain_server(&mut server);

        for pose in [b"pose-1", b"pose-2", b"pose-3"] {
            client
                .send(pose, Delivery::UnreliableSequenced(Lane::GAMEPLAY))
                .unwrap();
        }
        client
            .send(b"a", Delivery::ReliableOrdered(Lane::STATE))
            .unwrap();
        client
            .send(b"b", Delivery::ReliableOrdered(Lane::STATE))
            .unwrap();

        let payloads: Vec<Vec<u8>> = drain_server(&mut server)
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::Payload { bytes, .. } => Some(bytes),
                _ => None,
            })
            .collect();
        assert!(payloads.contains(&b"pose-3".to_vec()));
        assert!(!payloads.contains(&b"pose-1".to_vec()));
        assert_eq!(
            payloads.iter().filter(|p| p.starts_with(b"pose")).count(),
            1
        );
        assert_eq!(
            payloads.iter().filter(|p| p.len() == 1).count(),
            2,
            "reliable payloads all arrive"
        );
    }

    #[test]
    fn close_delivered_after_pending_payloads() {
        let mut server = LoopbackServer::new();
        let client = server.accept(Vec::new(), Vec::new());
        drain_server(&mut server);
        drain_client(&client);

        server
            .send(
                PeerId(1),
                b"goodbye",
                Delivery::ReliableOrdered(Lane::CONTROL),
            )
            .unwrap();
        server.disconnect(PeerId(1), "the match ended");
        assert_eq!(
            drain_client(&client),
            vec![
                ClientEvent::Payload(b"goodbye".to_vec()),
                ClientEvent::Disconnected {
                    reason: "the match ended".into()
                },
            ]
        );
        assert!(client.poll().is_none(), "a session ends once");
        assert_eq!(
            client.send(b"late", Delivery::default()),
            Err(SendError::Closed)
        );

        let mut server = LoopbackServer::new();
        let client = server.accept(Vec::new(), Vec::new());
        drain_server(&mut server);
        client
            .send(b"leaving", Delivery::ReliableOrdered(Lane::CONTROL))
            .unwrap();
        client.close();
        let events = drain_server(&mut server);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(matches!(&events[0], ServerEvent::Payload { bytes, .. } if bytes == b"leaving"));
        assert!(matches!(&events[1], ServerEvent::Disconnected { peer, .. } if *peer == PeerId(1)));
        assert!(server.is_empty());
    }

    #[test]
    fn server_multiple_clients() {
        let mut server = LoopbackServer::new();
        let clients: Vec<LoopbackClient> = (0..4)
            .map(|index| server.accept(format!("player-{index}").into_bytes(), Vec::new()))
            .collect();
        assert!(server.is_empty());

        let hellos: Vec<Vec<u8>> = drain_server(&mut server)
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::Connected { hello, .. } => Some(hello),
                _ => None,
            })
            .collect();
        assert_eq!(hellos.len(), 4);
        assert_eq!(server.len(), 4);
        assert!(hellos.contains(&b"player-3".to_vec()));

        for (index, client) in clients.iter().enumerate() {
            client
                .send(format!("from-{index}").as_bytes(), Delivery::default())
                .unwrap();
        }
        let from: std::collections::BTreeSet<Vec<u8>> = drain_server(&mut server)
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::Payload { bytes, .. } => Some(bytes),
                _ => None,
            })
            .collect();
        assert_eq!(from.len(), 4, "every client was read from");
    }

    #[test]
    fn tagged_sample_supersedes() {
        let mut server = LoopbackServer::new();
        let client = server.accept(Vec::new(), Vec::new());
        drain_server(&mut server);
        drain_client(&client);

        client
            .send_latest(1, b"frame-1", Delivery::UnreliableSequenced(Lane::GAMEPLAY))
            .unwrap();
        client
            .send_latest(1, b"frame-2", Delivery::UnreliableSequenced(Lane::GAMEPLAY))
            .unwrap();
        assert!(
            server.poll().is_none(),
            "nothing goes until the caller polls"
        );
        client.poll();
        let events = drain_server(&mut server);
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(matches!(&events[0], ServerEvent::Payload { bytes, .. } if bytes == b"frame-2"));
    }

    #[test]
    fn client_activity_wakes_server() {
        let mut server = LoopbackServer::new();
        let wake = Wake::new();
        server.set_wake(wake.clone());
        let short = asterune_platform::time::Duration::from_millis(1);
        assert!(!wake.wait(short));
        let client = server.accept(Vec::new(), Vec::new());
        assert!(wake.wait(short), "a join wakes it");
        client.send(b"hi", Delivery::default()).unwrap();
        assert!(wake.wait(short), "a payload wakes it");
        client.close();
        assert!(wake.wait(short), "a close wakes it");
    }
}
