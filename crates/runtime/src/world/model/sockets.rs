use asterune_platform::time::Duration;
use std::collections::HashMap;
use std::sync::Arc;

use crate::providers::sockets::{Datagram, NoSockets, Received, SocketProvider, Stream};
use crate::world::SystemValue;
use crate::world::model::{EventLog, World};

pub const MAX_SOCKETS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketEvent {
    pub socket: u64,
    pub received: Received,
}

pub(crate) struct SocketsState {
    provider: Arc<dyn SocketProvider>,
    udp: HashMap<u64, Box<dyn Datagram>>,
    tcp: HashMap<u64, Box<dyn Stream>>,
    events: EventLog<SocketEvent>,
}

impl Default for SocketsState {
    fn default() -> Self {
        Self {
            provider: Arc::new(NoSockets),
            udp: HashMap::new(),
            tcp: HashMap::new(),
            events: EventLog::default(),
        }
    }
}

fn refused(operation: &'static str, reason: impl Into<String>) -> crate::world_api::WorldError {
    crate::world_api::WorldError::Refused {
        operation,
        reason: reason.into(),
    }
}

type Answer<T> = Result<T, crate::world_api::WorldError>;

impl World {
    pub fn use_sockets(&mut self, provider: Arc<dyn SocketProvider>) {
        self.sockets.provider = provider;
    }

    fn sockets_open(&self) -> usize {
        self.sockets.udp.len() + self.sockets.tcp.len()
    }

    pub fn bind_udp(&mut self, port: u16, broadcast: bool) -> Answer<u64> {
        if self.sockets_open() >= MAX_SOCKETS {
            return Err(refused(
                "Sockets:BindUdp",
                format!("the game holds {MAX_SOCKETS} sockets already"),
            ));
        }
        let socket = self
            .sockets
            .provider
            .bind_udp(port, broadcast)
            .map_err(|why| refused("Sockets:BindUdp", why))?;
        let id = self.next_system_id();
        self.sockets.udp.insert(id, socket);
        Ok(id)
    }

    pub fn udp_port(&self, socket: u64) -> Option<u16> {
        self.sockets
            .udp
            .get(&socket)
            .map(|socket| socket.local_port())
    }

    pub fn udp_send(&mut self, socket: u64, host: &str, port: u16, data: &[u8]) -> Answer<()> {
        let socket = self
            .sockets
            .udp
            .get_mut(&socket)
            .ok_or_else(|| refused("UdpSocket:Send", "the socket is closed"))?;
        socket
            .send_to(host, port, data)
            .map_err(|why| refused("UdpSocket:Send", why))
    }

    pub fn udp_broadcast(&mut self, socket: u64, port: u16, data: &[u8]) -> Answer<()> {
        let socket = self
            .sockets
            .udp
            .get_mut(&socket)
            .ok_or_else(|| refused("UdpSocket:Broadcast", "the socket is closed"))?;
        socket
            .broadcast(port, data)
            .map_err(|why| refused("UdpSocket:Broadcast", why))
    }

    pub fn connect_tcp(&mut self, host: &str, port: u16, timeout: Duration) -> Answer<u64> {
        if self.sockets_open() >= MAX_SOCKETS {
            return Err(refused(
                "Sockets:ConnectTcpAsync",
                format!("the game holds {MAX_SOCKETS} sockets already"),
            ));
        }
        if host.trim().is_empty() {
            return Err(refused("Sockets:ConnectTcpAsync", "names no host"));
        }
        let provider = Arc::clone(&self.sockets.provider);
        let host = host.to_owned();
        Ok(self.start_stream_job(move || provider.connect_tcp(&host, port, timeout)))
    }

    pub(super) fn adopt_stream(&mut self, stream: Box<dyn Stream>) -> SystemValue {
        let id = self.next_system_id();
        self.sockets.tcp.insert(id, stream);
        SystemValue::Socket(id)
    }

    pub fn tcp_peer(&self, socket: u64) -> Option<String> {
        self.sockets.tcp.get(&socket).map(|stream| stream.peer())
    }

    pub fn tcp_send(&mut self, socket: u64, data: &[u8]) -> Answer<()> {
        let stream = self
            .sockets
            .tcp
            .get_mut(&socket)
            .ok_or_else(|| refused("TcpSocket:Send", "the socket is closed"))?;
        stream
            .send(data)
            .map_err(|why| refused("TcpSocket:Send", why))
    }

    pub fn close_socket(&mut self, socket: u64) -> bool {
        if let Some(mut stream) = self.sockets.tcp.remove(&socket) {
            stream.close();
            return true;
        }
        self.sockets.udp.remove(&socket).is_some()
    }

    pub fn socket_open(&self, socket: u64) -> bool {
        self.sockets.udp.contains_key(&socket) || self.sockets.tcp.contains_key(&socket)
    }

    pub fn poll_sockets(&mut self) {
        let state = &mut self.sockets;
        for (&id, socket) in &mut state.udp {
            for received in socket.poll() {
                state.events.push(SocketEvent {
                    socket: id,
                    received,
                });
            }
        }
        let mut ended = Vec::new();
        for (&id, stream) in &mut state.tcp {
            for received in stream.poll() {
                if matches!(received, Received::Closed(_)) {
                    ended.push(id);
                }
                state.events.push(SocketEvent {
                    socket: id,
                    received,
                });
            }
        }
        for id in ended {
            state.tcp.remove(&id);
        }
    }

    pub fn socket_events(&self) -> &EventLog<SocketEvent> {
        &self.sockets.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::sockets::LocalSockets;

    fn world() -> World {
        let mut world = World::new();
        world.use_sockets(Arc::new(LocalSockets));
        world
    }

    fn pump(world: &mut World, until: impl Fn(&World) -> bool) {
        let deadline = asterune_platform::time::Instant::now() + Duration::from_secs(5);
        while !until(world) && asterune_platform::time::Instant::now() < deadline {
            world.collect_system_jobs();
            world.poll_sockets();
            asterune_platform::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn udp_between_two_sockets_lands_in_events() {
        let mut world = world();
        let a = world.bind_udp(0, false).unwrap();
        let b = world.bind_udp(0, false).unwrap();
        let port = world.udp_port(b).unwrap();
        world.udp_send(a, "127.0.0.1", port, b"hi").unwrap();
        pump(&mut world, |world| {
            world.socket_events().since(0).count() > 0
        });
        let events: Vec<_> = world.socket_events().since(0).cloned().collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].socket, b);
        assert!(
            matches!(&events[0].received, Received::Datagram(data, _, from) if data == b"hi" && Some(*from) == world.udp_port(a))
        );
    }

    #[test]
    fn tcp_connect_returns_closeable_socket() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (hang_up, told) = std::sync::mpsc::channel::<()>();
        let server = asterune_platform::thread::spawn(move || {
            let (peer, _) = listener.accept().unwrap();
            told.recv().unwrap();
            drop(peer);
        });
        let mut world = world();
        let call = world
            .connect_tcp("127.0.0.1", port, Duration::from_secs(2))
            .unwrap();
        pump(&mut world, |world| {
            world.system_results().since(0).count() > 0
        });
        let answer = world.system_results().since(0).next().cloned().unwrap();
        assert_eq!(answer.call, call);
        let Ok(SystemValue::Socket(socket)) = answer.result else {
            panic!("connected: {answer:?}");
        };
        assert!(world.socket_open(socket));
        hang_up.send(()).unwrap();
        server.join().unwrap();
        pump(&mut world, |world| !world.socket_open(socket));
        assert!(!world.socket_open(socket), "the peer's close ends it");
        assert!(
            world
                .socket_events()
                .since(0)
                .any(|event| event.received == Received::Closed(None))
        );
    }

    #[test]
    fn sockets_unavailable_without_provider() {
        let mut world = World::new();
        let error = world.bind_udp(0, false).unwrap_err().to_string();
        assert!(error.contains("not available"), "{error}");
    }
}
