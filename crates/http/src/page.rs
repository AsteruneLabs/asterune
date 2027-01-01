use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use asterune_game_protocol::http::{
    HttpEvent, HttpEventKind, HttpOp, HttpProvider, HttpRequestMessage, HttpResponse,
    SocketMessage, WebSocketOpenMessage,
};
use futures_util::future::{AbortHandle, Either, abortable, select};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::policy::EgressPolicy;
use crate::{Limits, NO_HOSTS, Utf8Stream, backoff, idempotent};

fn window() -> web_sys::Window {
    web_sys::window().expect("the game runs in a window")
}

fn say(thrown: &JsValue) -> String {
    thrown.dyn_ref::<js_sys::Error>().map_or_else(
        || format!("{thrown:?}"),
        |error| String::from(error.message()),
    )
}

pub async fn sleep(time: Duration) {
    let millis = time.as_millis().min(i32::MAX as u128) as i32;
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, millis);
    });
    let _ = JsFuture::from(promise).await;
}

async fn within<T>(time: Duration, work: impl Future<Output = T>) -> Option<T> {
    match select(std::pin::pin!(work), std::pin::pin!(sleep(time))).await {
        Either::Left((done, _)) => Some(done),
        Either::Right(_) => None,
    }
}

struct Answer {
    response: web_sys::Response,
    _stop: Stop,
}

struct Stop(web_sys::AbortController);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Answer {
    fn header(&self, name: &str) -> Option<String> {
        self.response.headers().get(name).ok().flatten()
    }

    fn head(&self) -> HttpResponse {
        let mut headers = Vec::new();
        for pair in self.response.headers().entries().into_iter().flatten() {
            let pair = js_sys::Array::from(&pair);
            if let (Some(name), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
                headers.push((name, value));
            }
        }
        HttpResponse {
            status_code: self.response.status(),
            status_message: self.response.status_text(),
            headers,
            body: String::new(),
        }
    }

    fn body(&self) -> Option<web_sys::ReadableStreamDefaultReader> {
        self.response.body()?.get_reader().dyn_into().ok()
    }
}

async fn next_chunk(
    body: &web_sys::ReadableStreamDefaultReader,
) -> Result<Option<Vec<u8>>, String> {
    let read = JsFuture::from(body.read())
        .await
        .map_err(|error| say(&error))?;
    let field = |name: &str| js_sys::Reflect::get(&read, &name.into()).unwrap_or_default();
    if field("done").is_truthy() {
        return Ok(None);
    }
    Ok(Some(js_sys::Uint8Array::new(&field("value")).to_vec()))
}

async fn fetch(url: &str, options: &web_sys::RequestInit) -> Result<Answer, String> {
    let stop = Stop(web_sys::AbortController::new().map_err(|error| say(&error))?);
    options.set_signal(Some(&stop.0.signal()));
    let response = JsFuture::from(window().fetch_with_str_and_init(url, options))
        .await
        .map_err(|error| {
            format!(
                "the browser could not fetch {url}: {} (is the server up, and does it allow this page?)",
                say(&error)
            )
        })?;
    Ok(Answer {
        response: response.unchecked_into(),
        _stop: stop,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadError {
    pub why: String,
    pub transient: bool,
}

pub async fn download(
    url: &str,
    most: u64,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, DownloadError> {
    let failed = |why: String, transient: bool| DownloadError { why, transient };
    let options = web_sys::RequestInit::new();
    options.set_method("GET");
    let answer = fetch(url, &options)
        .await
        .map_err(|why| failed(why, true))?;
    let status = answer.response.status();
    if !answer.response.ok() {
        return Err(failed(
            format!("fetching {url} returned {status}"),
            status >= 500 || matches!(status, 408 | 429),
        ));
    }
    let total = answer
        .header("content-length")
        .filter(|_| answer.header("content-encoding").is_none())
        .and_then(|length| length.parse::<u64>().ok());
    let mut bytes = Vec::with_capacity(total.unwrap_or(0).min(most) as usize);
    let Some(body) = answer.body() else {
        return Ok(bytes);
    };
    progress(0, total);
    while let Some(chunk) = next_chunk(&body)
        .await
        .map_err(|why| failed(format!("failed to read body of {url}: {why}"), true))?
    {
        if (bytes.len() + chunk.len()) as u64 > most {
            return Err(failed(format!("{url} exceeds {most} bytes"), false));
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    Ok(bytes)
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

enum Call {
    Request(AbortHandle),
    Socket(Socket),
}

enum SocketCommand {
    Send(SocketMessage),
    Close(u16, String),
}

type Waiting = Rc<RefCell<Option<Vec<SocketCommand>>>>;

struct Socket {
    socket: web_sys::WebSocket,
    waiting: Waiting,
    _opened: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _closed: Closure<dyn FnMut(web_sys::CloseEvent)>,
}

impl Socket {
    fn command(&self, command: SocketCommand) {
        match &mut *self.waiting.borrow_mut() {
            Some(waiting) if matches!(command, SocketCommand::Send(_)) || !waiting.is_empty() => {
                waiting.push(command);
            }
            _ => carry_out(&self.socket, command),
        }
    }
}

fn carry_out(socket: &web_sys::WebSocket, command: SocketCommand) {
    match command {
        SocketCommand::Send(message) => {
            let sent = match &message {
                SocketMessage::Text(text) => socket.send_with_str(text),
                SocketMessage::Binary(bytes) => socket.send_with_u8_array(bytes),
            };
            if let Err(error) = sent {
                tracing::warn!("WebSocket: a message was not sent: {}", say(&error));
            }
        }
        SocketCommand::Close(code, reason) => {
            let code = if code == 1000 || (3000..5000).contains(&code) {
                code
            } else {
                1000
            };
            if socket.close_with_code_and_reason(code, &reason).is_err() {
                let _ = socket.close();
            }
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

struct Shared {
    policy: EgressPolicy,
    listed: Option<EgressPolicy>,
    limits: Limits,
}

impl Shared {
    fn route(&self, allowed_hosts_only: bool) -> Result<&EgressPolicy, String> {
        if allowed_hosts_only {
            self.listed.as_ref().ok_or_else(|| NO_HOSTS.to_owned())
        } else {
            Ok(&self.policy)
        }
    }
}

pub struct Transport {
    shared: Rc<Shared>,
    calls: HashMap<u64, Call>,
    epoch: u64,
    tx: mpsc::Sender<(u64, HttpEvent)>,
    rx: mpsc::Receiver<(u64, HttpEvent)>,
}

// SAFETY: a page built without shared memory has one thread to be on.
#[cfg(not(target_feature = "atomics"))]
unsafe impl Send for Transport {}

impl Transport {
    pub fn new(policy: EgressPolicy) -> Self {
        Self::with_limits(policy, Limits::default())
    }

    pub fn local() -> Self {
        Self::new(EgressPolicy::open())
    }

    pub fn with_limits(policy: EgressPolicy, limits: Limits) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            shared: Rc::new(Shared {
                policy,
                listed: None,
                limits,
            }),
            calls: HashMap::new(),
            epoch: 0,
            tx,
            rx,
        }
    }

    pub fn with_allowed_hosts<S: AsRef<str>>(mut self, hosts: &[S]) -> Self {
        let shared = Rc::get_mut(&mut self.shared).expect("set before the first call");
        shared.listed = shared.policy.kept_to(hosts);
        self
    }

    fn events(&self) -> Events {
        Events {
            epoch: self.epoch,
            tx: self.tx.clone(),
        }
    }

    fn command(&self, call: u64, command: SocketCommand) {
        if let Some(Call::Socket(socket)) = self.calls.get(&call) {
            socket.command(command);
        }
    }
}

impl HttpProvider for Transport {
    fn submit(&mut self, op: HttpOp) {
        match op {
            HttpOp::Request(request) => {
                let call = request.call_id;
                let (work, stop) =
                    abortable(run_request(Rc::clone(&self.shared), request, self.events()));
                self.calls.insert(call, Call::Request(stop));
                spawn_local(async move {
                    let _ = work.await;
                });
            }
            HttpOp::Connect(open) => {
                let call = open.call_id;
                match open_socket(&self.shared, &open, &self.events()) {
                    Ok(socket) => {
                        self.calls.insert(call, Call::Socket(socket));
                    }
                    Err(reason) => self
                        .events()
                        .send(call, HttpEventKind::Closed { code: 1006, reason }),
                }
            }
            HttpOp::Send { call_id, message } => {
                self.command(call_id, SocketCommand::Send(message));
            }
            HttpOp::Close {
                call_id,
                code,
                reason,
            } => self.command(call_id, SocketCommand::Close(code, reason)),
            HttpOp::Cancel { call_id } => self.stop(call_id),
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
        for call in self.calls.keys().copied().collect::<Vec<_>>() {
            self.stop(call);
        }
        self.epoch += 1;
        while self.rx.try_recv().is_ok() {}
    }
}

impl Transport {
    fn stop(&mut self, call: u64) {
        if let Some(Call::Request(work)) = self.calls.remove(&call) {
            work.abort();
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.forget();
    }
}

fn options_for(request: &HttpRequestMessage) -> Result<web_sys::RequestInit, String> {
    let options = web_sys::RequestInit::new();
    options.set_method(&request.method);
    options.set_cache(web_sys::RequestCache::NoStore);
    options.set_credentials(web_sys::RequestCredentials::Omit);
    if request.allowed_hosts_only {
        options.set_redirect(web_sys::RequestRedirect::Error);
    }
    let headers = web_sys::Headers::new().map_err(|error| say(&error))?;
    for (name, value) in &request.headers {
        headers
            .append(name, value)
            .map_err(|error| format!("the {name} header: {}", say(&error)))?;
    }
    options.set_headers(&headers);
    if let Some(body) = &request.body {
        options.set_body(&body.into());
    }
    Ok(options)
}

async fn try_once(
    shared: &Shared,
    request: &HttpRequestMessage,
) -> Result<(Answer, Option<HttpResponse>), String> {
    let answer = fetch(&request.url, &options_for(request)?).await?;
    if request.stream {
        return Ok((answer, None));
    }
    let mut bytes = Vec::new();
    if let Some(body) = answer.body() {
        while let Some(chunk) = next_chunk(&body).await? {
            if bytes.len() + chunk.len() > shared.limits.max_body {
                return Err(format!(
                    "the answer from {} is larger than {} kilobytes",
                    request.url,
                    shared.limits.max_body / 1024
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
    }
    let whole = HttpResponse {
        body: String::from_utf8_lossy(&bytes).into_owned(),
        ..answer.head()
    };
    Ok((answer, Some(whole)))
}

async fn run_request(shared: Rc<Shared>, request: HttpRequestMessage, events: Events) {
    let call = request.call_id;
    let fail = |why: String| {
        events.send(
            call,
            if request.stream {
                HttpEventKind::Head(Err(why))
            } else {
                HttpEventKind::Answered(Err(why))
            },
        );
    };
    if let Err(why) = shared
        .route(request.allowed_hosts_only)
        .and_then(|policy| policy.check_url(&request.url, &["http", "https"]))
    {
        return fail(why);
    }
    let timeout = request
        .timeout
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map_or(shared.limits.timeout, Duration::from_secs_f64);
    let retries = if idempotent(&request.method) {
        u32::from(request.retries)
    } else {
        0
    };
    let mut attempt = 0;
    let (answer, whole) = loop {
        let tried = within(timeout, try_once(&shared, &request))
            .await
            .unwrap_or_else(|| {
                Err(format!(
                    "{} timed out after {} seconds",
                    request.url,
                    timeout.as_secs_f64()
                ))
            });
        let again = attempt < retries;
        let after = match tried {
            Ok((answer, _))
                if again && matches!(answer.response.status(), 429 | 502 | 503 | 504) =>
            {
                answer
                    .header("retry-after")
                    .and_then(|value| value.trim().parse().ok())
                    .map(Duration::from_secs)
            }
            Ok(done) => break done,
            Err(_) if again => None,
            Err(why) => return fail(why),
        };
        sleep(backoff(attempt, after)).await;
        attempt += 1;
    };
    if let Some(whole) = whole {
        return events.send(call, HttpEventKind::Answered(Ok(whole)));
    }
    events.send(call, HttpEventKind::Head(Ok(answer.head())));
    let mut text = Utf8Stream::default();
    if let Some(body) = answer.body() {
        loop {
            match next_chunk(&body).await {
                Ok(Some(bytes)) => {
                    let decoded = text.push(&bytes);
                    if !decoded.is_empty() {
                        events.send(call, HttpEventKind::Chunk(decoded));
                    }
                }
                Ok(None) => break,
                Err(why) => return events.send(call, HttpEventKind::Ended(Err(why))),
            }
        }
    }
    let rest = text.finish();
    if !rest.is_empty() {
        events.send(call, HttpEventKind::Chunk(rest));
    }
    events.send(call, HttpEventKind::Ended(Ok(())));
}

fn open_socket(
    shared: &Shared,
    open: &WebSocketOpenMessage,
    events: &Events,
) -> Result<Socket, String> {
    shared
        .route(open.allowed_hosts_only)?
        .check_url(&open.url, &["ws", "wss"])?;
    if !open.headers.is_empty() {
        return Err("a web page cannot give a WebSocket headers".into());
    }
    let protocols: js_sys::Array = open.protocols.iter().map(JsValue::from).collect();
    let socket = web_sys::WebSocket::new_with_str_sequence(&open.url, &protocols)
        .map_err(|error| say(&error))?;
    socket.set_binary_type(web_sys::BinaryType::Arraybuffer);
    let call = open.call_id;
    let waiting: Waiting = Rc::new(RefCell::new(Some(Vec::new())));
    let opened = Closure::<dyn FnMut()>::new({
        let (events, socket, waiting) = (events.clone(), socket.clone(), Rc::clone(&waiting));
        move || {
            let protocol = Some(socket.protocol()).filter(|name| !name.is_empty());
            events.send(call, HttpEventKind::Opened { protocol });
            for command in waiting.take().into_iter().flatten() {
                carry_out(&socket, command);
            }
        }
    });
    let message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new({
        let events = events.clone();
        move |event: web_sys::MessageEvent| {
            let data = event.data();
            let message = match data.as_string() {
                Some(text) => SocketMessage::Text(text),
                None => SocketMessage::Binary(js_sys::Uint8Array::new(&data).to_vec()),
            };
            events.send(call, HttpEventKind::Message(message));
        }
    });
    let closed = Closure::<dyn FnMut(web_sys::CloseEvent)>::new({
        let (events, url) = (events.clone(), open.url.clone());
        move |event: web_sys::CloseEvent| {
            let (code, mut reason) = (event.code(), event.reason());
            if code == 1006 && reason.is_empty() {
                reason = format!("the connection to {url} failed or was dropped");
            }
            events.send(call, HttpEventKind::Closed { code, reason });
        }
    });
    socket.set_onopen(Some(opened.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(closed.as_ref().unchecked_ref()));
    spawn_local({
        let (socket, patience) = (socket.clone(), shared.limits.connect_timeout);
        async move {
            sleep(patience).await;
            if socket.ready_state() == web_sys::WebSocket::CONNECTING {
                let _ = socket.close();
            }
        }
    });
    Ok(Socket {
        socket,
        waiting,
        _opened: opened,
        _message: message,
        _closed: closed,
    })
}
