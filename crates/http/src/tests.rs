use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

struct Seen {
    head: String,
    body: String,
}

fn read_request(stream: &TcpStream) -> Seen {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    Seen {
        head,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

fn serve(answer: impl Fn(usize, Seen, TcpStream) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(stream) = stream else { continue };
            let answer = Arc::clone(&answer);
            std::thread::spawn(move || {
                let seen = read_request(&stream);
                answer(index, seen, stream);
            });
        }
    });
    format!("http://{address}")
}

fn reply(mut stream: TcpStream, status: &str, headers: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn request(call: u64, method: &str, url: &str) -> HttpRequestMessage {
    HttpRequestMessage {
        call_id: call,
        method: method.into(),
        url: url.into(),
        ..HttpRequestMessage::default()
    }
}

fn until(
    transport: &mut Transport,
    heard: &mut Vec<HttpEvent>,
    done: impl Fn(&[HttpEvent]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(heard) {
        assert!(Instant::now() < deadline, "not heard in time: {heard:?}");
        heard.extend(transport.poll());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn answered(heard: &[HttpEvent], call: u64) -> Option<&Result<HttpResponse, String>> {
    heard.iter().find_map(|event| match &event.kind {
        HttpEventKind::Answered(result) if event.call_id == call => Some(result),
        _ => None,
    })
}

#[test]
fn request_round_trips() {
    let url = serve(|_, seen, stream| {
        assert!(
            seen.head.starts_with("POST /api/probe HTTP/1.1"),
            "{}",
            seen.head
        );
        assert!(seen.head.to_ascii_lowercase().contains("x-probe: yes"));
        assert_eq!(seen.body, "{\"asked\":true}");
        reply(
            stream,
            "201 Created",
            "Content-Type: application/json\r\n",
            "{\"ok\":true}",
        );
    });
    let mut transport = Transport::local();
    let mut asked = request(1, "POST", &format!("{url}/api/probe"));
    asked.headers.push(("X-Probe".into(), "yes".into()));
    asked.body = Some("{\"asked\":true}".into());
    transport.submit(HttpOp::Request(asked));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some()
    });
    let answer = answered(&heard, 1).unwrap().as_ref().unwrap();
    assert_eq!(answer.status_code, 201);
    assert_eq!(answer.status_message, "Created");
    assert_eq!(answer.body, "{\"ok\":true}");
    assert!(
        answer
            .headers
            .iter()
            .any(|(name, value)| name == "content-type" && value == "application/json")
    );
}

#[test]
fn stream_preserves_utf8_across_chunks() {
    let url = serve(|_, _, mut stream| {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n"
        );
        for piece in [&b"data: caf\xc3"[..], &b"\xa9\n\n"[..]] {
            let _ = write!(stream, "{:x}\r\n", piece.len());
            let _ = stream.write_all(piece);
            let _ = write!(stream, "\r\n");
            let _ = stream.flush();
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = write!(stream, "0\r\n\r\n");
    });
    let mut transport = Transport::local();
    let mut asked = request(7, "GET", &format!("{url}/feed"));
    asked.stream = true;
    transport.submit(HttpOp::Request(asked));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        heard
            .iter()
            .any(|event| matches!(event.kind, HttpEventKind::Ended(_)))
    });
    assert!(matches!(&heard[0].kind, HttpEventKind::Head(Ok(head)) if head.status_code == 200));
    let body: String = heard
        .iter()
        .filter_map(|event| match &event.kind {
            HttpEventKind::Chunk(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(body, "data: café\n\n");
    let pieces = heard
        .iter()
        .filter(|event| matches!(event.kind, HttpEventKind::Chunk(_)))
        .count();
    assert!(pieces >= 2, "it came as it arrived: {heard:?}");
    assert!(matches!(
        heard.last().unwrap().kind,
        HttpEventKind::Ended(Ok(()))
    ));
}

#[test]
fn requests_serialize_per_host() {
    let now = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let url = {
        let (now, most) = (Arc::clone(&now), Arc::clone(&most));
        serve(move |_, _, stream| {
            let inside = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(inside, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(60));
            now.fetch_sub(1, Ordering::SeqCst);
            reply(stream, "200 OK", "", "ok");
        })
    };
    let mut transport = Transport::with_limits(
        EgressPolicy::open(),
        Limits {
            per_host: 2,
            ..Limits::default()
        },
    );
    for call in 1..=6 {
        transport.submit(HttpOp::Request(request(
            call,
            "GET",
            &format!("{url}/{call}"),
        )));
    }
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        (1..=6).all(|call| answered(heard, call).is_some())
    });
    assert!(
        heard
            .iter()
            .all(|event| matches!(&event.kind, HttpEventKind::Answered(Ok(_))))
    );
    assert_eq!(
        most.load(Ordering::SeqCst),
        2,
        "two at once to one host, the rest waited"
    );
}

#[test]
fn queued_requests_do_not_block_other_hosts() {
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    let busy = serve(move |_, _, stream| {
        let _ = released
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10));
        reply(stream, "200 OK", "", "late");
    });
    let other = serve(|_, _, stream| reply(stream, "200 OK", "", "ok"));
    let other = other.replace("127.0.0.1", "localhost");
    let mut transport = Transport::with_limits(
        EgressPolicy::open(),
        Limits {
            in_flight: 2,
            per_host: 1,
            ..Limits::default()
        },
    );
    transport.submit(HttpOp::Request(request(1, "GET", &format!("{busy}/a"))));
    std::thread::sleep(Duration::from_millis(100));
    transport.submit(HttpOp::Request(request(2, "GET", &format!("{busy}/b"))));
    std::thread::sleep(Duration::from_millis(100));
    transport.submit(HttpOp::Request(request(3, "GET", &format!("{other}/c"))));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 3).is_some()
    });
    assert!(answered(&heard, 1).is_none(), "the busy host is still busy");
    let _ = release.send(());
    let _ = release.send(());
}

#[test]
fn timeout_reports_error_and_cancellation_suppresses_reply() {
    let url = serve(|_, _, stream| {
        std::thread::sleep(Duration::from_secs(5));
        drop(stream);
    });
    let mut transport = Transport::local();
    let mut slow = request(1, "GET", &format!("{url}/slow"));
    slow.timeout = Some(0.2);
    transport.submit(HttpOp::Request(slow));
    transport.submit(HttpOp::Request(request(2, "GET", &format!("{url}/never"))));
    transport.submit(HttpOp::Cancel { call_id: 2 });
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some()
    });
    let why = answered(&heard, 1).unwrap().as_ref().unwrap_err();
    assert!(why.contains("timed out after 0.2 seconds"), "{why}");
    std::thread::sleep(Duration::from_millis(100));
    heard.extend(transport.poll());
    assert!(answered(&heard, 2).is_none(), "cancelled: {heard:?}");
    assert!(transport.calls.is_empty(), "nothing left running");
}

#[test]
fn busy_server_retries_only_safe_requests() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let url = {
        let seen = Arc::clone(&seen);
        serve(move |_, request, stream| {
            let line = request.head.lines().next().unwrap_or_default().to_owned();
            let tries = {
                let mut seen = seen.lock().unwrap();
                seen.push(line.clone());
                seen.iter().filter(|seen| **seen == line).count()
            };
            if tries == 1 {
                reply(
                    stream,
                    "503 Service Unavailable",
                    "Retry-After: 0\r\n",
                    "busy",
                );
            } else {
                reply(stream, "200 OK", "", "fine");
            }
        })
    };
    let mut transport = Transport::local();
    let mut get = request(1, "GET", &format!("{url}/get"));
    get.retries = 2;
    let mut post = request(2, "POST", &format!("{url}/post"));
    post.retries = 2;
    transport.submit(HttpOp::Request(get));
    transport.submit(HttpOp::Request(post));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some() && answered(heard, 2).is_some()
    });
    assert_eq!(
        answered(&heard, 1).unwrap().as_ref().unwrap().body,
        "fine",
        "GET tried again"
    );
    assert_eq!(
        answered(&heard, 2).unwrap().as_ref().unwrap().status_code,
        503,
        "a POST is not sent twice"
    );
}

#[test]
fn body_too_large_is_rejected() {
    let url = serve(|_, _, stream| reply(stream, "200 OK", "", &"x".repeat(4096)));
    let mut transport = Transport::with_limits(
        EgressPolicy::open(),
        Limits {
            max_body: 1024,
            ..Limits::default()
        },
    );
    transport.submit(HttpOp::Request(request(1, "GET", &format!("{url}/big"))));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some()
    });
    assert!(
        answered(&heard, 1)
            .unwrap()
            .as_ref()
            .unwrap_err()
            .contains("larger than 1 kilobytes")
    );
}

#[test]
fn server_policy_blocks_private_networks() {
    let url = serve(|_, _, stream| reply(stream, "200 OK", "", "secret"));
    let mut transport = Transport::new(EgressPolicy::default());
    transport.submit(HttpOp::Request(request(1, "GET", &format!("{url}/"))));
    let localhost = url.replace("127.0.0.1", "localhost");
    transport.submit(HttpOp::Request(request(2, "GET", &format!("{localhost}/"))));
    transport.submit(HttpOp::Connect(WebSocketOpenMessage {
        call_id: 3,
        url: localhost.replace("http", "ws"),
        ..WebSocketOpenMessage::default()
    }));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| heard.len() >= 3);
    for call in [1, 2] {
        let why = answered(&heard, call).unwrap().as_ref().unwrap_err();
        assert!(why.contains("private network"), "{call}: {why}");
    }
    assert!(heard.iter().any(|event| matches!(
        &event.kind,
        HttpEventKind::Closed { code: 1006, reason } if reason.contains("private network")
    )));
    let mut off = Transport::new(EgressPolicy::off());
    off.submit(HttpOp::Request(request(1, "GET", "https://example.com/")));
    let mut heard = Vec::new();
    until(&mut off, &mut heard, |heard| !heard.is_empty());
    assert!(
        answered(&heard, 1)
            .unwrap()
            .as_ref()
            .unwrap_err()
            .contains("turned off")
    );
}

fn echo_socket() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
                    #[allow(clippy::result_large_err)]
                    let choose = |request: &Request, mut response: Response| {
                        if let Some(offered) = request.headers().get("sec-websocket-protocol") {
                            let first = offered
                                .to_str()
                                .unwrap_or("")
                                .split(',')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .to_owned();
                            response
                                .headers_mut()
                                .insert("sec-websocket-protocol", first.parse().unwrap());
                        }
                        Ok(response)
                    };
                    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, choose).await
                    else {
                        return;
                    };
                    while let Some(Ok(message)) = socket.next().await {
                        if message.is_close() {
                            continue;
                        }
                        if socket.send(message).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
    });
    format!("ws://{address}/chat")
}

#[test]
fn websocket_opens_echoes_and_closes() {
    let url = echo_socket();
    let mut transport = Transport::local();
    transport.submit(HttpOp::Connect(WebSocketOpenMessage {
        call_id: 9,
        url,
        headers: vec![("X-Room".into(), "lobby".into())],
        protocols: vec!["chat.v2".into(), "chat.v1".into()],
        allowed_hosts_only: false,
    }));
    transport.submit(HttpOp::Send {
        call_id: 9,
        message: SocketMessage::Text("hello".into()),
    });
    transport.submit(HttpOp::Send {
        call_id: 9,
        message: SocketMessage::Binary(vec![1, 2, 3]),
    });
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        heard
            .iter()
            .filter(|event| matches!(event.kind, HttpEventKind::Message(_)))
            .count()
            == 2
    });
    assert_eq!(
        heard[0].kind,
        HttpEventKind::Opened {
            protocol: Some("chat.v2".into())
        }
    );
    assert_eq!(
        heard[1].kind,
        HttpEventKind::Message(SocketMessage::Text("hello".into()))
    );
    assert_eq!(
        heard[2].kind,
        HttpEventKind::Message(SocketMessage::Binary(vec![1, 2, 3]))
    );
    transport.submit(HttpOp::Close {
        call_id: 9,
        code: 1000,
        reason: "bye".into(),
    });
    until(&mut transport, &mut heard, |heard| {
        heard
            .iter()
            .any(|event| matches!(event.kind, HttpEventKind::Closed { .. }))
    });
    assert_eq!(
        heard.last().unwrap().kind,
        HttpEventKind::Closed {
            code: 1000,
            reason: "bye".into()
        }
    );
    assert!(transport.calls.is_empty());
}

#[test]
fn reset_discards_previous_world_requests() {
    let url = serve(|_, _, stream| {
        std::thread::sleep(Duration::from_millis(150));
        reply(stream, "200 OK", "", "late");
    });
    let mut transport = Transport::local();
    transport.submit(HttpOp::Request(request(1, "GET", &format!("{url}/old"))));
    std::thread::sleep(Duration::from_millis(20));
    transport.forget();
    transport.submit(HttpOp::Request(request(1, "GET", &format!("{url}/new"))));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some()
    });
    std::thread::sleep(Duration::from_millis(250));
    heard.extend(transport.poll());
    assert_eq!(heard.len(), 1, "only the new World's answer: {heard:?}");
}

#[test]
fn utf8_decoder_buffers_incomplete_character() {
    let mut text = Utf8Stream::default();
    assert_eq!(text.push(b"a\xe2\x82"), "a");
    assert_eq!(text.push(b"\xac b"), "€ b");
    assert_eq!(text.push(b"\xff!"), "\u{FFFD}!");
    assert_eq!(text.push(b"\xc3"), "");
    assert_eq!(text.finish(), "\u{FFFD}");
}

#[test]
fn client_redirect_outside_allowed_hosts_refused() {
    let target = serve(|_, _, stream| reply(stream, "200 OK", "", "arrived"));
    let port = target.rsplit(':').next().unwrap().to_owned();
    let start = serve(move |_, _, stream| {
        let location = format!("Location: http://localhost:{port}/next\r\n");
        reply(stream, "302 Found", &location, "");
    });
    let mut transport = Transport::local().with_allowed_hosts(&["127.0.0.1"]);
    let mut listed = request(1, "GET", &start);
    listed.allowed_hosts_only = true;
    transport.submit(HttpOp::Request(listed));
    transport.submit(HttpOp::Request(request(2, "GET", &start)));
    let mut heard = Vec::new();
    until(&mut transport, &mut heard, |heard| {
        answered(heard, 1).is_some() && answered(heard, 2).is_some()
    });
    let refused = answered(&heard, 1).unwrap().as_ref().unwrap_err();
    assert!(refused.contains("localhost"), "{refused}");
    assert_eq!(
        answered(&heard, 2).unwrap().as_ref().unwrap().body,
        "arrived"
    );
}

#[test]
fn allowed_hosts_only_rejects_unlisted_host() {
    let url = serve(|_, _, stream| reply(stream, "200 OK", "", "reached"));
    let mut listing = Transport::local().with_allowed_hosts(&["*.example.com"]);
    let mut none = Transport::local();
    for transport in [&mut listing, &mut none] {
        let mut listed = request(1, "GET", &url);
        listed.allowed_hosts_only = true;
        transport.submit(HttpOp::Request(listed));
        let mut heard = Vec::new();
        until(transport, &mut heard, |heard| answered(heard, 1).is_some());
        assert!(answered(&heard, 1).unwrap().is_err(), "{heard:?}");
    }
}
