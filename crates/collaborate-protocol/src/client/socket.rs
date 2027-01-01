use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::TryRecvError;

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use super::*;

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn set_read_timeout(socket: &Socket, timeout: Duration) -> io::Result<()> {
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(Some(timeout)),
        MaybeTlsStream::Rustls(stream) => stream.get_ref().set_read_timeout(Some(timeout)),
        _ => Ok(()),
    }
}

fn connect(url: &str) -> Result<Socket, String> {
    let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    let host = parsed
        .host_str()
        .ok_or("the server address has no host")?
        .to_owned();
    let port = parsed
        .port_or_known_default()
        .ok_or("the server address has no port")?;
    let address = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|error| format!("{host}: {error}"))?
        .next()
        .ok_or_else(|| format!("{host} has no address"))?;
    let stream = TcpStream::connect_timeout(&address, Duration::from_secs(10))
        .map_err(|error| error.to_string())?;
    stream
        .set_nodelay(true)
        .map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(15)))
        .map_err(|error| error.to_string())?;
    let mut config = tungstenite::protocol::WebSocketConfig::default();
    config.max_message_size = Some(64 << 20);
    config.max_frame_size = Some(64 << 20);
    let tls = tungstenite::Connector::Rustls(std::sync::Arc::new(asterune_tls::client_config()));
    let (socket, _) = tungstenite::client_tls_with_config(url, stream, Some(config), Some(tls))
        .map_err(|error| error.to_string())?;
    Ok(socket)
}

pub(super) fn run_socket(
    url: &str,
    hello: Hello,
    inbox: &Receiver<LinkCommand>,
    emit: &dyn Fn(LinkEvent),
    connected: &AtomicBool,
) -> Ended {
    let mut socket = match connect(url) {
        Ok(socket) => socket,
        Err(error) => return Ended::Dropped(error, false),
    };
    if let Err(error) = socket.send(Message::binary(wire::encode(&ClientMsg::Hello(hello)))) {
        return Ended::Dropped(error.to_string(), false);
    }
    let (idle_read, busy_read) = (Duration::from_millis(4), Duration::from_millis(1));
    let mut read_for = idle_read;
    if let Err(error) = set_read_timeout(&socket, read_for) {
        return Ended::Dropped(error.to_string(), false);
    }
    let mut welcomed = false;
    let mut last_heard = Instant::now();
    let mut last_ping = Instant::now();
    let mut last_sent = Instant::now() - Duration::from_secs(1);
    loop {
        loop {
            match inbox.try_recv() {
                Ok(LinkCommand::Send(message)) => {
                    if !welcomed {
                        continue;
                    }
                    if let Err(error) = socket.send(Message::binary(wire::encode(&message))) {
                        return Ended::Dropped(error.to_string(), welcomed);
                    }
                    last_sent = Instant::now();
                }
                Ok(LinkCommand::Retry) => {}
                Ok(LinkCommand::Reconnect) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return Ended::Dropped("resyncing".into(), true);
                }
                Ok(LinkCommand::Close) | Err(TryRecvError::Disconnected) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return Ended::Closed;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if last_ping.elapsed() > Duration::from_secs(20) {
            last_ping = Instant::now();
            if let Err(error) = socket.send(Message::Ping(Default::default())) {
                return Ended::Dropped(error.to_string(), welcomed);
            }
        }
        if last_heard.elapsed() > Duration::from_secs(60) {
            return Ended::Dropped("the server stopped answering".into(), welcomed);
        }
        let wanted = if last_sent.elapsed() < Duration::from_secs(1) {
            busy_read
        } else {
            idle_read
        };
        if wanted != read_for {
            read_for = wanted;
            if let Err(error) = set_read_timeout(&socket, read_for) {
                return Ended::Dropped(error.to_string(), welcomed);
            }
        }
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                last_heard = Instant::now();
                if let Some(refusal) = bytes
                    .first()
                    .and_then(|version| wire::version_refusal(*version))
                {
                    return Ended::Refused(Refusal::Protocol, refusal);
                }
                match wire::decode::<ServerMsg>(&bytes) {
                    Ok(ServerMsg::Refused { code, message }) => {
                        return Ended::Refused(code, message);
                    }
                    Ok(message) => {
                        if matches!(message, ServerMsg::Welcome(_)) {
                            welcomed = true;
                            connected.store(true, Ordering::Relaxed);
                        }
                        emit(LinkEvent::Message(message));
                    }
                    Err(error) => {
                        return Ended::Dropped(
                            format!("an unreadable message: {}", error.0),
                            welcomed,
                        );
                    }
                }
            }
            Ok(Message::Close(Some(frame))) if u16::from(frame.code) == wire::CLOSE_PROTOCOL => {
                return Ended::Refused(Refusal::Protocol, frame.reason.to_string());
            }
            Ok(Message::Close(frame)) => {
                let reason = frame.map_or_else(
                    || "the server closed the connection".to_owned(),
                    |frame| frame.reason.to_string(),
                );
                return Ended::Dropped(reason, welcomed);
            }
            Ok(_) => last_heard = Instant::now(),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Ended::Dropped(error.to_string(), welcomed),
        }
    }
}
