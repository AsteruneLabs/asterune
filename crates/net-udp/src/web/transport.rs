use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use quinn::{Connection, Endpoint, Incoming, RecvStream, SendStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use web_transport_proto::{ConnectRequest, ConnectResponse, Settings, StreamUni, VarInt};

use super::certificate::Served;
use super::{Arrivals, Joining, LARGEST, PATIENCE, WAITING, WebAddress, WebEvent};

const PROTOCOL: &[u8] = b"h3";

const FAREWELL: Duration = Duration::from_secs(1);

pub(super) fn bind(at: SocketAddr, served: &Arc<Served>) -> Result<Endpoint> {
    let tls = served.tls(&[&rustls::version::TLS13], Some(PROTOCOL))?;
    let tls = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut limits = quinn::TransportConfig::default();
    limits
        .max_concurrent_bidi_streams(4u8.into())
        .max_concurrent_uni_streams(32u8.into())
        .stream_receive_window((2 * LARGEST as u32).into())
        .receive_window((16 * LARGEST as u32).into());
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(tls));
    config.transport_config(Arc::new(limits));
    Ok(Endpoint::server(config, at)?)
}

pub(super) async fn accept(endpoint: Endpoint, arrivals: Arrivals) {
    loop {
        let incoming = tokio::select! {
            incoming = endpoint.accept() => incoming,
            () = arrivals.events.closed() => None,
        };
        let Some(incoming) = incoming else {
            endpoint.close(0u8.into(), b"");
            return;
        };
        if !incoming.remote_address_validated() {
            let _ = incoming.retry();
            continue;
        }
        let from = incoming.remote_address();
        let (Some(place), Some(joining)) = (arrivals.place(from), arrivals.joining(from)) else {
            incoming.refuse();
            continue;
        };
        let events = arrivals.events.clone();
        tokio::spawn(async move {
            let _place = place;
            let ended = match timeout(PATIENCE, Session::open(incoming)).await {
                Ok(Ok(session)) => {
                    let address = WebAddress::new(from);
                    session.converse(address, joining, &events).await
                }
                Ok(Err(error)) => Err(error),
                Err(_) => Err(anyhow::anyhow!("no WebTransport handshake in time")),
            };
            if let Err(error) = ended {
                tracing::debug!(%from, %error, "WebTransport session closed");
            }
        });
    }
}

struct Session {
    connection: Connection,
    asked: RecvStream,
    answered: SendStream,
    _control: SendStream,
    datagram: Vec<u8>,
    stream: Vec<u8>,
}

impl Session {
    async fn open(incoming: Incoming) -> Result<Self> {
        let connection = incoming.await?;
        let mut control = connection.open_uni().await?;
        let mut ours = Settings::default();
        ours.enable_webtransport(1);
        ours.write(&mut control).await?;
        let mut settings = connection.accept_uni().await?;
        let theirs = Settings::read(&mut settings).await?;
        anyhow::ensure!(
            theirs.supports_webtransport() > 0,
            "the browser has no WebTransport"
        );
        tokio::spawn(drain(settings));
        let (mut answered, mut asked) = connection.accept_bi().await?;
        ConnectRequest::read(&mut asked).await?;
        ConnectResponse::default().write(&mut answered).await?;

        let id = u64::from(quinn::VarInt::from(answered.id()));
        let (mut datagram, mut stream) = (Vec::new(), Vec::new());
        VarInt::from_u64(id / 4)?.encode(&mut datagram);
        StreamUni::WEBTRANSPORT.encode(&mut stream);
        VarInt::from_u64(id)?.encode(&mut stream);
        Ok(Self {
            connection,
            asked,
            answered,
            _control: control,
            datagram,
            stream,
        })
    }

    async fn converse(
        mut self,
        address: WebAddress,
        joining: Joining,
        events: &mpsc::Sender<WebEvent>,
    ) -> Result<()> {
        let (outgoing, waiting) = mpsc::channel(WAITING);
        events
            .send(WebEvent::Opened(address, outgoing, joining))
            .await?;
        let ended = self.exchange(address, events, waiting).await;
        let _ = events.send(WebEvent::Closed(address)).await;
        let _ = self.answered.finish();
        let _ = timeout(FAREWELL, self.connection.closed()).await;
        self.connection.close(0u8.into(), b"");
        ended
    }

    async fn exchange(
        &mut self,
        address: WebAddress,
        events: &mpsc::Sender<WebEvent>,
        mut waiting: mpsc::Receiver<Vec<u8>>,
    ) -> Result<()> {
        let mut rest = [0; 256];
        loop {
            tokio::select! {
                datagram = self.connection.read_datagram() => {
                    if let Some(datagram) = datagram?.strip_prefix(self.datagram.as_slice()) {
                        let datagram = datagram.to_vec();
                        events.send(WebEvent::Datagram(address, datagram)).await?;
                    }
                }
                stream = self.connection.accept_uni() => {
                    let events = events.clone();
                    let start = self.stream.clone();
                    let mut stream = stream?;
                    tokio::spawn(async move {
                        let mut opening = vec![0; start.len()];
                        if stream.read_exact(&mut opening).await.is_err() || opening != start {
                            return drain(stream).await;
                        }
                        if let Ok(datagram) = stream.read_to_end(LARGEST).await {
                            let _ = events.send(WebEvent::Datagram(address, datagram)).await;
                        }
                    });
                }
                datagram = waiting.recv() => {
                    let Some(datagram) = datagram else { return Ok(()) };
                    self.send(datagram)?;
                }
                read = self.asked.read(&mut rest) => {
                    if read.context("the page went away")?.is_none() {
                        return Ok(());
                    }
                }
            }
        }
    }

    fn send(&self, datagram: Vec<u8>) -> Result<()> {
        let framed = [self.datagram.as_slice(), &datagram].concat();
        let room = self.connection.max_datagram_size();
        if room.is_some_and(|most| framed.len() <= most) {
            self.connection.send_datagram(framed.into())?;
            return Ok(());
        }
        let framed = [self.stream.as_slice(), &datagram].concat();
        let connection = self.connection.clone();
        tokio::spawn(timeout(PATIENCE, async move {
            let mut stream = connection.open_uni().await?;
            stream.write_all(&framed).await?;
            stream.finish()?;
            anyhow::Ok(())
        }));
        Ok(())
    }
}

async fn drain(mut stream: RecvStream) {
    let mut rest = [0; 256];
    while let Ok(Some(_)) = stream.read(&mut rest).await {}
}
