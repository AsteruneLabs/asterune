use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use asterune_game_protocol::http::{
    HttpEvent, HttpEventKind, HttpOp, HttpProvider, HttpRequestMessage, HttpResponse,
    SocketMessage, WebSocketOpenMessage,
};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{Semaphore, mpsc as tokio_mpsc};

use crate::policy::{self, EgressPolicy};
use crate::{Limits, NO_HOSTS, Utf8Stream, backoff, idempotent};

enum SocketCommand {
    Send(SocketMessage),
    Close(u16, String),
}

struct Call {
    task: tokio::task::AbortHandle,
    socket: Option<tokio_mpsc::UnboundedSender<SocketCommand>>,
}

struct Shared {
    client: reqwest::Client,
    policy: Arc<EgressPolicy>,
    listed: Option<(Arc<EgressPolicy>, reqwest::Client)>,
    limits: Limits,
    global: Arc<Semaphore>,
    hosts: Mutex<HashMap<String, Arc<Semaphore>>>,
}

impl Shared {
    fn route(&self, allowed_hosts_only: bool) -> Result<(&EgressPolicy, &reqwest::Client), String> {
        if !allowed_hosts_only {
            return Ok((&self.policy, &self.client));
        }
        match &self.listed {
            Some((policy, client)) => Ok((policy, client)),
            None => Err(NO_HOSTS.into()),
        }
    }

    fn host_slots(&self, host: &str) -> Arc<Semaphore> {
        let mut hosts = self
            .hosts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            hosts
                .entry(host.to_ascii_lowercase())
                .or_insert_with(|| Arc::new(Semaphore::new(self.limits.per_host.max(1)))),
        )
    }
}

#[derive(Clone)]
struct Events {
    epoch: u64,
    tx: mpsc::Sender<(u64, HttpEvent)>,
}

impl Events {
    fn send(&self, call: u64, kind: HttpEventKind) {
        let _ = self.tx.send((self.epoch, HttpEvent::new(call, kind)));
    }
}

fn client_for(policy: &Arc<EgressPolicy>, limits: &Limits) -> reqwest::Client {
    let redirect_policy = {
        let policy = Arc::clone(policy);
        let most = limits.redirects;
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= most {
                let why = format!("more than {most} redirects");
                return attempt.error(why);
            }
            match policy.admits_url(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(why) => attempt.error(why),
            }
        })
    };
    reqwest::Client::builder()
        .tls_backend_preconfigured(asterune_tls::client_config())
        .connect_timeout(limits.connect_timeout)
        .redirect(redirect_policy)
        .dns_resolver(Arc::new(policy::Resolver(Arc::clone(policy))))
        .build()
        .expect("the HTTP client is built from constants")
}

pub struct Transport {
    runtime: Option<tokio::runtime::Runtime>,
    shared: Arc<Shared>,
    calls: HashMap<u64, Call>,
    epoch: u64,
    tx: mpsc::Sender<(u64, HttpEvent)>,
    rx: mpsc::Receiver<(u64, HttpEvent)>,
}

impl Transport {
    pub fn new(policy: EgressPolicy) -> Self {
        Self::with_limits(policy, Limits::default())
    }

    pub fn local() -> Self {
        Self::new(EgressPolicy::open())
    }

    pub fn with_limits(policy: EgressPolicy, limits: Limits) -> Self {
        let policy = Arc::new(policy);
        let client = client_for(&policy, &limits);
        let (tx, rx) = mpsc::channel();
        Self {
            runtime: None,
            shared: Arc::new(Shared {
                client,
                policy,
                listed: None,
                global: Arc::new(Semaphore::new(limits.in_flight.max(1))),
                limits,
                hosts: Mutex::new(HashMap::new()),
            }),
            calls: HashMap::new(),
            epoch: 0,
            tx,
            rx,
        }
    }

    pub fn with_allowed_hosts<S: AsRef<str>>(mut self, hosts: &[S]) -> Self {
        let shared = Arc::get_mut(&mut self.shared).expect("set before the first call");
        shared.listed = shared.policy.kept_to(hosts).map(|policy| {
            let policy = Arc::new(policy);
            let client = client_for(&policy, &shared.limits);
            (policy, client)
        });
        self
    }

    fn events(&self) -> Events {
        Events {
            epoch: self.epoch,
            tx: self.tx.clone(),
        }
    }

    fn spawn<F>(
        &mut self,
        call: u64,
        socket: Option<tokio_mpsc::UnboundedSender<SocketCommand>>,
        task: F,
    ) where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let runtime = self.runtime.get_or_insert_with(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("asterune-http")
                .enable_all()
                .build()
                .expect("the HTTP runtime starts")
        });
        let task = runtime.spawn(task).abort_handle();
        self.calls.insert(call, Call { task, socket });
    }

    fn stop_all(&mut self) {
        for (_, call) in self.calls.drain() {
            call.task.abort();
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.stop_all();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl HttpProvider for Transport {
    fn submit(&mut self, op: HttpOp) {
        match op {
            HttpOp::Request(request) => {
                let call = request.call_id;
                let shared = Arc::clone(&self.shared);
                let events = self.events();
                self.spawn(call, None, run_request(shared, request, events));
            }
            HttpOp::Connect(open) => {
                let call = open.call_id;
                let (commands, receive) = tokio_mpsc::unbounded_channel();
                let shared = Arc::clone(&self.shared);
                let events = self.events();
                self.spawn(
                    call,
                    Some(commands),
                    run_socket(shared, open, receive, events),
                );
            }
            HttpOp::Send { call_id, message } => {
                if let Some(socket) = self
                    .calls
                    .get(&call_id)
                    .and_then(|call| call.socket.as_ref())
                {
                    let _ = socket.send(SocketCommand::Send(message));
                }
            }
            HttpOp::Close {
                call_id,
                code,
                reason,
            } => {
                if let Some(socket) = self
                    .calls
                    .get(&call_id)
                    .and_then(|call| call.socket.as_ref())
                {
                    let _ = socket.send(SocketCommand::Close(code, reason));
                }
            }
            HttpOp::Cancel { call_id } => {
                if let Some(call) = self.calls.remove(&call_id) {
                    call.task.abort();
                }
            }
        }
    }

    fn poll(&mut self) -> Vec<HttpEvent> {
        let mut out = Vec::new();
        while let Ok((epoch, event)) = self.rx.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            let over = matches!(
                event.kind,
                HttpEventKind::Answered(_)
                    | HttpEventKind::Head(Err(_))
                    | HttpEventKind::Ended(_)
                    | HttpEventKind::Closed { .. }
            );
            if over {
                self.calls.remove(&event.call_id);
            }
            out.push(event);
        }
        out
    }

    fn forget(&mut self) {
        self.stop_all();
        self.epoch += 1;
        while self.rx.try_recv().is_ok() {}
    }
}

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?;
    value
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

fn head_of(response: &reqwest::Response) -> HttpResponse {
    HttpResponse {
        status_code: response.status().as_u16(),
        status_message: response
            .status()
            .canonical_reason()
            .unwrap_or_default()
            .to_owned(),
        headers: response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_owned(), value.to_owned()))
            })
            .collect(),
        body: String::new(),
    }
}

fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let line = cause.to_string();
        if !text.contains(&line) {
            text.push_str(": ");
            text.push_str(&line);
        }
        source = cause.source();
    }
    text
}

enum Attempt {
    Answered(reqwest::Response),
    Failed { why: String, transient: bool },
}

async fn send_once(shared: &Shared, request: &HttpRequestMessage, url: &reqwest::Url) -> Attempt {
    let method = match reqwest::Method::from_bytes(request.method.as_bytes()) {
        Ok(method) => method,
        Err(_) => {
            return Attempt::Failed {
                why: format!("unsupported HTTP method '{}'", request.method),
                transient: false,
            };
        }
    };
    let client = match shared.route(request.allowed_hosts_only) {
        Ok((_, client)) => client,
        Err(why) => {
            return Attempt::Failed {
                why,
                transient: false,
            };
        }
    };
    let mut call = client.request(method, url.clone());
    for (name, value) in &request.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    if let Some(body) = &request.body {
        call = call.body(body.clone());
    }
    match call.send().await {
        Ok(response) => Attempt::Answered(response),
        Err(error) => Attempt::Failed {
            transient: error.is_connect() || error.is_timeout(),
            why: describe(&error),
        },
    }
}

async fn read_whole(
    response: reqwest::Response,
    max_body: usize,
    url: &str,
) -> Result<HttpResponse, String> {
    let head = head_of(&response);
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|error| describe(&error))?;
        if body.len() + chunk.len() > max_body {
            return Err(format!(
                "the answer from {url} is larger than {} kilobytes",
                max_body / 1024
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpResponse {
        body: String::from_utf8_lossy(&body).into_owned(),
        ..head
    })
}

async fn run_request(shared: Arc<Shared>, request: HttpRequestMessage, events: Events) {
    let call = request.call_id;
    let stream = request.stream;
    let fail = |why: String| {
        events.send(
            call,
            if stream {
                HttpEventKind::Head(Err(why))
            } else {
                HttpEventKind::Answered(Err(why))
            },
        )
    };
    let url = match shared
        .route(request.allowed_hosts_only)
        .and_then(|(policy, _)| policy.check_url(&request.url, &["http", "https"]))
    {
        Ok(url) => url,
        Err(why) => return fail(why),
    };
    let host = url.host_str().unwrap_or_default().to_owned();
    let Ok(_host) = shared.host_slots(&host).acquire_owned().await else {
        return fail("the HTTP transport is closing".into());
    };
    let Ok(_everyone) = Arc::clone(&shared.global).acquire_owned().await else {
        return fail("the HTTP transport is closing".into());
    };
    let timeout = request
        .timeout
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(Duration::from_secs_f64)
        .unwrap_or(shared.limits.timeout);
    let retryable = idempotent(&request.method);
    let mut attempt = 0u32;
    loop {
        let tried = tokio::time::timeout(timeout, async {
            match send_once(&shared, &request, &url).await {
                Attempt::Answered(response) if !stream => {
                    let status = response.status().as_u16();
                    let after = retry_after(&response);
                    match read_whole(response, shared.limits.max_body, &request.url).await {
                        Ok(answer) => Ok((Some(answer), None, status, after)),
                        Err(why) => Err((why, true)),
                    }
                }
                Attempt::Answered(response) => {
                    let status = response.status().as_u16();
                    let after = retry_after(&response);
                    Ok((None, Some(response), status, after))
                }
                Attempt::Failed { why, transient } => Err((why, transient)),
            }
        })
        .await;
        let try_again = retryable && attempt < u32::from(request.retries);
        let outcome = match tried {
            Err(_) => Err((
                format!(
                    "{} timed out after {} seconds",
                    request.url,
                    timeout.as_secs_f64()
                ),
                true,
            )),
            Ok(outcome) => outcome,
        };
        match outcome {
            Ok((_, _, status, after)) if try_again && matches!(status, 429 | 502 | 503 | 504) => {
                tokio::time::sleep(backoff(attempt, after)).await;
                attempt += 1;
            }
            Err((_, true)) if try_again => {
                tokio::time::sleep(backoff(attempt, None)).await;
                attempt += 1;
            }
            Err((why, _)) => return fail(why),
            Ok((Some(answer), _, _, _)) => {
                return events.send(call, HttpEventKind::Answered(Ok(answer)));
            }
            Ok((None, Some(response), _, _)) => {
                events.send(call, HttpEventKind::Head(Ok(head_of(&response))));
                let mut text = Utf8Stream::default();
                let mut chunks = response.bytes_stream();
                while let Some(chunk) = chunks.next().await {
                    match chunk {
                        Ok(bytes) => {
                            let decoded = text.push(&bytes);
                            if !decoded.is_empty() {
                                events.send(call, HttpEventKind::Chunk(decoded));
                            }
                        }
                        Err(error) => {
                            return events.send(call, HttpEventKind::Ended(Err(describe(&error))));
                        }
                    }
                }
                let rest = text.finish();
                if !rest.is_empty() {
                    events.send(call, HttpEventKind::Chunk(rest));
                }
                return events.send(call, HttpEventKind::Ended(Ok(())));
            }
            Ok((None, None, _, _)) => return fail("the request came back with nothing".into()),
        }
    }
}

async fn run_socket(
    shared: Arc<Shared>,
    open: WebSocketOpenMessage,
    mut commands: tokio_mpsc::UnboundedReceiver<SocketCommand>,
    events: Events,
) {
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    let call = open.call_id;
    let failed = |why: String| {
        events.send(
            call,
            HttpEventKind::Closed {
                code: 1006,
                reason: why,
            },
        )
    };
    let policy = match shared.route(open.allowed_hosts_only) {
        Ok((policy, _)) => policy.clone(),
        Err(why) => return failed(why),
    };
    let url = match policy.check_url(&open.url, &["ws", "wss"]) {
        Ok(url) => url,
        Err(why) => return failed(why),
    };
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_owned();
    let port = url.port_or_known_default().unwrap_or(80);
    let connect = async {
        let addresses = policy::resolve_checked(&policy, &host, port).await?;
        let tcp = tokio::net::TcpStream::connect(&addresses[..])
            .await
            .map_err(|error| format!("could not connect to {host}: {error}"))?;
        let mut request = open
            .url
            .as_str()
            .into_client_request()
            .map_err(|error| error.to_string())?;
        for (name, value) in &open.headers {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| format!("{name} is not a header name"))?;
            let value = reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| format!("the {name} header's value is not text"))?;
            request.headers_mut().append(name, value);
        }
        if !open.protocols.is_empty() {
            let offered = reqwest::header::HeaderValue::from_str(&open.protocols.join(", "))
                .map_err(|_| "a subprotocol is not text".to_owned())?;
            request
                .headers_mut()
                .insert("sec-websocket-protocol", offered);
        }
        let tls = tokio_tungstenite::Connector::Rustls(Arc::new(asterune_tls::client_config()));
        tokio_tungstenite::client_async_tls_with_config(request, tcp, None, Some(tls))
            .await
            .map_err(|error| error.to_string())
    };
    let (socket, response) =
        match tokio::time::timeout(shared.limits.connect_timeout, connect).await {
            Err(_) => {
                return failed(format!(
                    "{} did not open within {} seconds",
                    open.url,
                    shared.limits.connect_timeout.as_secs_f64()
                ));
            }
            Ok(Err(why)) => return failed(why),
            Ok(Ok(opened)) => opened,
        };
    let protocol = response
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    events.send(call, HttpEventKind::Opened { protocol });
    let (mut sink, mut incoming) = socket.split();
    let mut closing: Option<(u16, String)> = None;
    let deadline = tokio::time::sleep(Duration::from_secs(3600 * 24 * 365));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            received = incoming.next() => match received {
                Some(Ok(Message::Text(text))) => {
                    events.send(call, HttpEventKind::Message(SocketMessage::Text(text.to_string())));
                }
                Some(Ok(Message::Binary(bytes))) => {
                    events.send(call, HttpEventKind::Message(SocketMessage::Binary(bytes.to_vec())));
                }
                Some(Ok(Message::Close(frame))) => {
                    let (code, reason) = match frame {
                        Some(frame) => (u16::from(frame.code), frame.reason.to_string()),
                        None => closing.clone().unwrap_or((1005, String::new())),
                    };
                    let _ = sink.flush().await;
                    return events.send(call, HttpEventKind::Closed { code, reason });
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
                    let _ = sink.flush().await;
                }
                Some(Err(error)) => {
                    return match closing {
                        Some((code, reason)) => events.send(call, HttpEventKind::Closed { code, reason }),
                        None => failed(error.to_string()),
                    };
                }
                None => {
                    return match closing {
                        Some((code, reason)) => events.send(call, HttpEventKind::Closed { code, reason }),
                        None => failed("the connection ended without a close".into()),
                    };
                }
            },
            command = commands.recv(), if closing.is_none() => match command {
                Some(SocketCommand::Send(message)) => {
                    let message = match message {
                        SocketMessage::Text(text) => Message::text(text),
                        SocketMessage::Binary(bytes) => Message::binary(bytes),
                    };
                    if let Err(error) = sink.send(message).await {
                        return failed(error.to_string());
                    }
                }
                Some(SocketCommand::Close(code, reason)) => {
                    let frame = CloseFrame {
                        code: code.into(),
                        reason: reason.clone().into(),
                    };
                    if let Err(error) = sink.send(Message::Close(Some(frame))).await {
                        return failed(error.to_string());
                    }
                    closing = Some((code, reason));
                    deadline
                        .as_mut()
                        .reset(tokio::time::Instant::now() + Duration::from_secs(5));
                }
                None => return,
            },
            () = &mut deadline, if closing.is_some() => {
                let (code, reason) = closing.take().unwrap_or((1000, String::new()));
                return events.send(call, HttpEventKind::Closed { code, reason });
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
