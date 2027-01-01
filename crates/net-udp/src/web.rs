use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

mod certificate;
mod proxy;
mod transport;

pub use certificate::Certificate;
use certificate::Served;
pub use proxy::Proxy;

const LARGEST: usize = 64 << 10;

const PATIENCE: Duration = Duration::from_secs(10);

const WAITING: usize = 512;

const ARRIVING: usize = 1024;

pub(crate) const JOINING_PER_ADDRESS: usize = 32;

#[derive(Clone, Debug)]
pub struct WebConfig {
    pub bind: String,
    pub certificate: Option<Certificate>,
    pub proxies: Vec<Proxy>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct WebAddress {
    pub(crate) from: SocketAddr,
    connection: u64,
}

impl WebAddress {
    fn new(from: SocketAddr) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            from,
            connection: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

pub(crate) enum WebEvent {
    Opened(WebAddress, mpsc::Sender<Vec<u8>>, Joining),
    Datagram(WebAddress, Vec<u8>),
    Closed(WebAddress),
}

pub(crate) struct Joining {
    address: IpAddr,
    counts: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for Joining {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.address);
            }
        }
    }
}

#[derive(Clone)]
struct Arrivals {
    room: Arc<Semaphore>,
    joining: Arc<Mutex<HashMap<IpAddr, usize>>>,
    events: mpsc::Sender<WebEvent>,
}

impl Arrivals {
    fn place(&self, from: SocketAddr) -> Option<OwnedSemaphorePermit> {
        let place = Arc::clone(&self.room).try_acquire_owned().ok();
        if place.is_none() {
            tracing::debug!(%from, "Page turned away: too many");
        }
        place
    }

    fn joining(&self, from: SocketAddr) -> Option<Joining> {
        let address = match from.ip().to_canonical() {
            IpAddr::V6(address) => {
                Ipv6Addr::from_bits(address.to_bits() & (u128::MAX << 64)).into()
            }
            address => address,
        };
        let mut counts = self.joining.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(address).or_default();
        if *count >= JOINING_PER_ADDRESS {
            tracing::debug!(%from, "Page turned away: too many from its address");
            return None;
        }
        *count += 1;
        Some(Joining {
            address,
            counts: Arc::clone(&self.joining),
        })
    }
}

pub(crate) async fn listen(
    config: &WebConfig,
    pages: usize,
) -> Result<(SocketAddr, mpsc::Receiver<WebEvent>)> {
    let served = config.certificate.as_ref().map(Served::new).transpose()?;
    let listener = TcpListener::bind(&config.bind)
        .await
        .with_context(|| format!("failed to bind the web listener to {}", config.bind))?;
    let local = listener.local_addr()?;
    let (events, arriving) = mpsc::channel(ARRIVING);
    let arrivals = Arrivals {
        room: Arc::new(Semaphore::new(pages)),
        joining: Arc::default(),
        events,
    };
    let mut acceptor = None;
    if let Some(served) = &served {
        let tls = served.tls(rustls::DEFAULT_VERSIONS, None)?;
        acceptor = Some(TlsAcceptor::from(Arc::new(tls)));
        match transport::bind(local, served) {
            Ok(endpoint) => {
                tokio::spawn(transport::accept(endpoint, arrivals.clone()));
            }
            Err(error) => tracing::warn!(
                %error,
                "Pages can join only over WebSockets: WebTransport needs UDP {local}"
            ),
        }
    }
    let proxies = config.proxies.as_slice().into();
    tokio::spawn(accept(listener, acceptor, proxies, arrivals));
    Ok((local, arriving))
}

async fn accept(
    listener: TcpListener,
    acceptor: Option<TlsAcceptor>,
    proxies: Arc<[Proxy]>,
    arrivals: Arrivals,
) {
    loop {
        let arrived = tokio::select! {
            arrived = listener.accept() => arrived,
            () = arrivals.events.closed() => return,
        };
        let (stream, from) = match arrived {
            Ok(arrived) => arrived,
            Err(error) => {
                tracing::warn!(%error, "Web listener could not accept");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Some(place) = arrivals.place(from) else {
            continue;
        };
        let joining = if proxy::is_trusted(&proxies, from.ip()) {
            None
        } else {
            let Some(joining) = arrivals.joining(from) else {
                continue;
            };
            Some(joining)
        };
        let _ = stream.set_nodelay(true);
        let arrivals = arrivals.clone();
        let acceptor = acceptor.clone();
        let proxies = Arc::clone(&proxies);
        tokio::spawn(async move {
            let _place = place;
            let ended = match acceptor {
                Some(acceptor) => match timeout(PATIENCE, acceptor.accept(stream)).await {
                    Ok(Ok(stream)) => converse(stream, from, joining, &proxies, &arrivals).await,
                    Ok(Err(error)) => Err(error.into()),
                    Err(_) => Err(anyhow::anyhow!("no TLS handshake in time")),
                },
                None => converse(stream, from, joining, &proxies, &arrivals).await,
            };
            if let Err(error) = ended {
                tracing::debug!(%from, %error, "Web socket closed");
            }
        });
    }
}

async fn converse(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    mut from: SocketAddr,
    joining: Option<Joining>,
    proxies: &[Proxy],
    arrivals: &Arrivals,
) -> Result<()> {
    let events = &arrivals.events;
    let config = WebSocketConfig::default()
        .max_message_size(Some(LARGEST))
        .max_frame_size(Some(LARGEST));
    #[allow(clippy::result_large_err)]
    let read = |request: &Request, answer: Response| {
        from = proxy::visitor(proxies, from, request.headers());
        Ok(answer)
    };
    let accepting = tokio_tungstenite::accept_hdr_async_with_config(stream, read, Some(config));
    let mut socket = timeout(PATIENCE, accepting)
        .await
        .context("no WebSocket handshake in time")??;
    let joining = joining
        .or_else(|| arrivals.joining(from))
        .context("too many from its address")?;
    let address = WebAddress::new(from);
    let (outgoing, mut waiting) = mpsc::channel(WAITING);
    events
        .send(WebEvent::Opened(address, outgoing, joining))
        .await?;
    let ended: Result<()> = async {
        loop {
            tokio::select! {
                arrived = socket.next() => match arrived {
                    Some(Ok(Message::Binary(datagram))) => {
                        events.send(WebEvent::Datagram(address, datagram.into())).await?;
                    }
                    Some(Ok(Message::Close(_))) | None => return Ok(()),
                    Some(Ok(_)) => {}
                    Some(Err(error)) => return Err(error.into()),
                },
                datagram = waiting.recv() => {
                    let Some(datagram) = datagram else {
                        timeout(PATIENCE, socket.close(None)).await??;
                        return Ok(());
                    };
                    timeout(PATIENCE, socket.send(Message::Binary(datagram.into())))
                        .await
                        .context("the page stopped reading")??;
                }
            }
        }
    }
    .await;
    let _ = events.send(WebEvent::Closed(address)).await;
    ended
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joining_connections_are_limited_per_address() {
        let arrivals = Arrivals {
            room: Arc::new(Semaphore::new(0)),
            joining: Arc::default(),
            events: mpsc::channel(1).0,
        };
        let from = |address: &str| arrivals.joining(SocketAddr::new(address.parse().unwrap(), 9));
        for (address, same, other) in [
            ("203.0.113.7", "::ffff:203.0.113.7", "203.0.113.8"),
            ("2001:db8:0:1::7", "2001:db8:0:1:ffff::8", "2001:db8:0:2::7"),
        ] {
            let mut held: Vec<_> = (0..32).map(|_| from(address).unwrap()).collect();
            assert!(from(same).is_none(), "{same}");
            assert!(from(other).is_some(), "{other}");
            held.pop();
            assert!(from(same).is_some(), "{same}");
        }
        assert!(arrivals.joining.lock().unwrap().is_empty());
    }
}
