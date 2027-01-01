use asterune_platform::time::Duration;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};

pub const MAX_PACKET: usize = 64 * 1024;
pub const MAX_UNSENT: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Received {
    Datagram(Vec<u8>, String, u16),
    Data(Vec<u8>),
    Closed(Option<String>),
}

pub trait Datagram: Send + Sync {
    fn local_port(&self) -> u16;
    fn send_to(&mut self, host: &str, port: u16, data: &[u8]) -> Result<(), String>;
    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), String>;
    fn poll(&mut self) -> Vec<Received>;
}

pub trait Stream: Send + Sync {
    fn peer(&self) -> String;
    fn send(&mut self, data: &[u8]) -> Result<(), String>;
    fn poll(&mut self) -> Vec<Received>;
    fn close(&mut self);
}

pub trait SocketProvider: Send + Sync {
    fn bind_udp(&self, port: u16, broadcast: bool) -> Result<Box<dyn Datagram>, String>;
    fn connect_tcp(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Box<dyn Stream>, String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoSockets;

impl SocketProvider for NoSockets {
    fn bind_udp(&self, _: u16, _: bool) -> Result<Box<dyn Datagram>, String> {
        Err(super::ServiceError::Unavailable("Sockets").to_string())
    }

    fn connect_tcp(&self, _: &str, _: u16, _: Duration) -> Result<Box<dyn Stream>, String> {
        Err(super::ServiceError::Unavailable("Sockets").to_string())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalSockets;

fn resolve(host: &str, port: u16) -> Result<SocketAddr, String> {
    (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("{host}: {error}"))?
        .next()
        .ok_or_else(|| format!("{host} has no address"))
}

impl SocketProvider for LocalSockets {
    fn bind_udp(&self, port: u16, broadcast: bool) -> Result<Box<dyn Datagram>, String> {
        let socket = UdpSocket::bind(("0.0.0.0", port))
            .map_err(|error| format!("UDP port {port}: {error}"))?;
        socket
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        if broadcast {
            socket
                .set_broadcast(true)
                .map_err(|error| error.to_string())?;
        }
        let local = socket.local_addr().map_or(port, |address| address.port());
        Ok(Box::new(LocalDatagram {
            socket,
            port: local,
            broadcast,
        }))
    }

    fn connect_tcp(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Box<dyn Stream>, String> {
        let address = resolve(host, port)?;
        let stream = TcpStream::connect_timeout(&address, timeout)
            .map_err(|error| format!("{host}:{port}: {error}"))?;
        stream
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let _ = stream.set_nodelay(true);
        Ok(Box::new(LocalStream {
            stream: Some(stream),
            peer: format!("{host}:{port}"),
            unsent: Vec::new(),
        }))
    }
}

struct LocalDatagram {
    socket: UdpSocket,
    port: u16,
    broadcast: bool,
}

impl Datagram for LocalDatagram {
    fn local_port(&self) -> u16 {
        self.port
    }

    fn send_to(&mut self, host: &str, port: u16, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_PACKET {
            return Err(format!("a datagram holds at most {MAX_PACKET} bytes"));
        }
        let address = resolve(host, port)?;
        self.socket
            .send_to(data, address)
            .map(drop)
            .map_err(|error| format!("{host}:{port}: {error}"))
    }

    fn broadcast(&mut self, port: u16, data: &[u8]) -> Result<(), String> {
        if !self.broadcast {
            return Err("the socket was not bound with Broadcast = true".into());
        }
        if data.len() > MAX_PACKET {
            return Err(format!("a datagram holds at most {MAX_PACKET} bytes"));
        }
        self.socket
            .send_to(data, ("255.255.255.255", port))
            .map(drop)
            .map_err(|error| format!("broadcast to port {port}: {error}"))
    }

    fn poll(&mut self) -> Vec<Received> {
        let mut received = Vec::new();
        let mut buffer = vec![0; MAX_PACKET];
        for _ in 0..256 {
            match self.socket.recv_from(&mut buffer) {
                Ok((length, from)) => {
                    received.push(Received::Datagram(
                        buffer[..length].to_vec(),
                        from.ip().to_string(),
                        from.port(),
                    ));
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            }
        }
        received
    }
}

struct LocalStream {
    stream: Option<TcpStream>,
    peer: String,
    unsent: Vec<u8>,
}

impl LocalStream {
    fn flush(&mut self) -> Result<(), String> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        while !self.unsent.is_empty() {
            match stream.write(&self.unsent) {
                Ok(0) => return Err("the connection closed".into()),
                Ok(written) => {
                    self.unsent.drain(..written);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(())
    }
}

impl Stream for LocalStream {
    fn peer(&self) -> String {
        self.peer.clone()
    }

    fn send(&mut self, data: &[u8]) -> Result<(), String> {
        if self.stream.is_none() {
            return Err("the connection is closed".into());
        }
        if self.unsent.len() + data.len() > MAX_UNSENT {
            return Err(format!(
                "more than {} MiB is waiting to be sent",
                MAX_UNSENT >> 20
            ));
        }
        self.unsent.extend_from_slice(data);
        self.flush()
    }

    fn poll(&mut self) -> Vec<Received> {
        let mut received = Vec::new();
        if let Err(error) = self.flush() {
            self.stream = None;
            received.push(Received::Closed(Some(error)));
            return received;
        }
        let Some(stream) = self.stream.as_mut() else {
            return received;
        };
        let mut buffer = vec![0; MAX_PACKET];
        for _ in 0..64 {
            match stream.read(&mut buffer) {
                Ok(0) => {
                    self.stream = None;
                    received.push(Received::Closed(None));
                    break;
                }
                Ok(length) => received.push(Received::Data(buffer[..length].to_vec())),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.stream = None;
                    received.push(Received::Closed(Some(error.to_string())));
                    break;
                }
            }
        }
        received
    }

    fn close(&mut self) {
        let _ = self.flush();
        if let Some(stream) = self.stream.take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll_until(
        mut poll: impl FnMut() -> Vec<Received>,
        done: impl Fn(&[Received]) -> bool,
    ) -> Vec<Received> {
        let mut all = Vec::new();
        let deadline = asterune_platform::time::Instant::now() + Duration::from_secs(5);
        while !done(&all) && asterune_platform::time::Instant::now() < deadline {
            all.extend(poll());
            asterune_platform::thread::sleep(Duration::from_millis(2));
        }
        all
    }

    #[test]
    fn udp_datagram_reaches_bound_port() {
        let mut a = LocalSockets.bind_udp(0, false).unwrap();
        let mut b = LocalSockets.bind_udp(0, false).unwrap();
        a.send_to("127.0.0.1", b.local_port(), b"ping").unwrap();
        let got = poll_until(|| b.poll(), |got| !got.is_empty());
        assert_eq!(
            got,
            [Received::Datagram(
                b"ping".to_vec(),
                "127.0.0.1".into(),
                a.local_port()
            )]
        );
    }

    #[test]
    fn broadcast_requires_explicit_binding() {
        let mut socket = LocalSockets.bind_udp(0, false).unwrap();
        assert!(socket.broadcast(9, b"x").unwrap_err().contains("Broadcast"));
    }

    #[test]
    fn tcp_echoes_and_reports_close() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = asterune_platform::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut buffer = [0; 5];
            peer.read_exact(&mut buffer).unwrap();
            peer.write_all(&buffer).unwrap();
        });
        let mut stream = LocalSockets
            .connect_tcp("127.0.0.1", port, Duration::from_secs(2))
            .unwrap();
        stream.send(b"hello").unwrap();
        let got = poll_until(
            || stream.poll(),
            |got| matches!(got.last(), Some(Received::Closed(_))),
        );
        server.join().unwrap();
        let data: Vec<u8> = got
            .iter()
            .filter_map(|item| match item {
                Received::Data(bytes) => Some(bytes.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(data, b"hello");
        assert_eq!(got.last(), Some(&Received::Closed(None)));
    }

    #[test]
    fn tcp_connect_refused_names_address() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let error = LocalSockets
            .connect_tcp("127.0.0.1", port, Duration::from_secs(1))
            .err()
            .unwrap();
        assert!(error.contains(&format!("127.0.0.1:{port}")), "{error}");
    }
}
