use std::collections::{HashMap, VecDeque};

use crate::session::{
    HttpEvent, HttpEventKind, HttpOp, HttpRequestMessage, HttpResponse, SocketMessage,
    WebSocketOpenMessage,
};
use crate::world::model::{EventLog, World};

pub const HTTP_REQUESTS_PER_MINUTE: usize = 500;

pub const OPEN_SOCKETS: usize = 64;

const FINISHED_KEPT: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct HttpResult {
    pub call: u64,
    pub result: Result<HttpResponse, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HttpStreamEvent {
    pub call: u64,
    pub kind: HttpStreamEventKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HttpStreamEventKind {
    Opened(HttpResponse),
    Received(String),
    ServerEvent(ServerSentEvent),
    Finished(Result<(), String>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerSentEvent {
    pub event: String,
    pub data: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebSocketEvent {
    pub call: u64,
    pub kind: WebSocketEventKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebSocketEventKind {
    Opened { protocol: Option<String> },
    Message(SocketMessage),
    Closed { code: u16, reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpCallKind {
    Request,
    Stream,
    Socket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpCallStatus {
    Connecting,
    Open,
    Closing,
    Finished,
    Failed,
    Cancelled,
}

impl HttpCallStatus {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Finished | Self::Failed | Self::Cancelled)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Open => "Open",
            Self::Closing => "Closing",
            Self::Finished => "Finished",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HttpCall {
    pub kind: HttpCallKind,
    pub status: HttpCallStatus,
    pub url: String,
    pub response: Option<HttpResponse>,
    pub protocol: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Http {
    next: u64,
    outbox: Vec<HttpOp>,
    calls: HashMap<u64, HttpCall>,
    sse: HashMap<u64, SseParser>,
    finished: VecDeque<u64>,
    results: EventLog<HttpResult>,
    streams: EventLog<HttpStreamEvent>,
    sockets: EventLog<WebSocketEvent>,
    stamps: VecDeque<f64>,
}

impl Http {
    fn open(&mut self, kind: HttpCallKind, url: &str) -> u64 {
        self.next += 1;
        self.calls.insert(
            self.next,
            HttpCall {
                kind,
                status: HttpCallStatus::Connecting,
                url: url.to_owned(),
                response: None,
                protocol: None,
                error: None,
            },
        );
        self.next
    }

    fn live(&mut self, call: u64) -> Option<&mut HttpCall> {
        self.calls
            .get_mut(&call)
            .filter(|state| !state.status.is_over())
    }

    fn end(&mut self, call: u64, status: HttpCallStatus, error: Option<String>) {
        if let Some(state) = self.calls.get_mut(&call) {
            state.status = status;
            state.error = error;
        }
        self.sse.remove(&call);
        self.finished.push_back(call);
        while self.finished.len() > FINISHED_KEPT {
            if let Some(old) = self.finished.pop_front() {
                self.calls.remove(&old);
            }
        }
    }

    fn open_sockets(&self) -> usize {
        self.calls
            .values()
            .filter(|state| state.kind == HttpCallKind::Socket && !state.status.is_over())
            .count()
    }
}

impl World {
    pub(crate) fn admit_http_request(&mut self) -> bool {
        let now = self.clock();
        let stamps = &mut self.http.stamps;
        while stamps.front().is_some_and(|stamp| now - *stamp > 60.0) {
            stamps.pop_front();
        }
        if stamps.len() >= HTTP_REQUESTS_PER_MINUTE {
            return false;
        }
        stamps.push_back(now);
        true
    }

    pub fn request_http(&mut self, mut request: HttpRequestMessage) -> u64 {
        let kind = if request.stream {
            HttpCallKind::Stream
        } else {
            HttpCallKind::Request
        };
        let call = self.http.open(kind, &request.url);
        request.call_id = call;
        self.http.outbox.push(HttpOp::Request(request));
        call
    }

    pub fn connect_web_socket(&mut self, mut open: WebSocketOpenMessage) -> Result<u64, String> {
        if self.http.open_sockets() >= OPEN_SOCKETS {
            return Err(format!(
                "a game holds at most {OPEN_SOCKETS} WebSockets open at once"
            ));
        }
        let call = self.http.open(HttpCallKind::Socket, &open.url);
        open.call_id = call;
        self.http.outbox.push(HttpOp::Connect(open));
        Ok(call)
    }

    pub fn send_web_socket(&mut self, call: u64, message: SocketMessage) -> Result<(), String> {
        match self.http.live(call) {
            Some(state) if state.kind == HttpCallKind::Socket => match state.status {
                HttpCallStatus::Connecting | HttpCallStatus::Open => {
                    self.http.outbox.push(HttpOp::Send {
                        call_id: call,
                        message,
                    });
                    Ok(())
                }
                _ => Err("the WebSocket is closing".into()),
            },
            Some(_) => Err("that call is not a WebSocket".into()),
            None => Err("the WebSocket is closed".into()),
        }
    }

    pub fn close_web_socket(&mut self, call: u64, code: u16, reason: &str) {
        if let Some(state) = self.http.live(call)
            && state.kind == HttpCallKind::Socket
            && state.status != HttpCallStatus::Closing
        {
            state.status = HttpCallStatus::Closing;
            self.http.outbox.push(HttpOp::Close {
                call_id: call,
                code,
                reason: reason.to_owned(),
            });
        }
    }

    pub fn cancel_http(&mut self, call: u64) -> bool {
        let Some(state) = self.http.live(call) else {
            return false;
        };
        let kind = state.kind;
        self.http.outbox.push(HttpOp::Cancel { call_id: call });
        self.http.end(call, HttpCallStatus::Cancelled, None);
        let why = "the request was cancelled".to_owned();
        match kind {
            HttpCallKind::Request => self.http.results.push(HttpResult {
                call,
                result: Err(why),
            }),
            HttpCallKind::Stream => self.http.streams.push(HttpStreamEvent {
                call,
                kind: HttpStreamEventKind::Finished(Err(why)),
            }),
            HttpCallKind::Socket => self.http.sockets.push(WebSocketEvent {
                call,
                kind: WebSocketEventKind::Closed {
                    code: 1000,
                    reason: "cancelled".into(),
                },
            }),
        }
        true
    }

    pub fn drain_http_ops(&mut self) -> Vec<HttpOp> {
        std::mem::take(&mut self.http.outbox)
    }

    pub fn deliver_http(&mut self, event: HttpEvent) {
        let call = event.call_id;
        let Some(state) = self.http.live(call) else {
            return;
        };
        let kind = state.kind;
        match (kind, event.kind) {
            (HttpCallKind::Request, HttpEventKind::Answered(result)) => {
                let failed = result.as_ref().err().cloned();
                self.http.end(
                    call,
                    if failed.is_some() {
                        HttpCallStatus::Failed
                    } else {
                        HttpCallStatus::Finished
                    },
                    failed,
                );
                self.http.results.push(HttpResult { call, result });
            }
            (HttpCallKind::Stream, HttpEventKind::Head(Ok(head))) => {
                state.status = HttpCallStatus::Open;
                state.response = Some(head.clone());
                let event_stream = head.headers.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("content-type")
                        && value.to_ascii_lowercase().starts_with("text/event-stream")
                });
                if event_stream {
                    self.http.sse.insert(call, SseParser::default());
                }
                self.http.streams.push(HttpStreamEvent {
                    call,
                    kind: HttpStreamEventKind::Opened(head),
                });
            }
            (HttpCallKind::Stream, HttpEventKind::Head(Err(why))) => {
                self.http
                    .end(call, HttpCallStatus::Failed, Some(why.clone()));
                self.http.streams.push(HttpStreamEvent {
                    call,
                    kind: HttpStreamEventKind::Finished(Err(why)),
                });
            }
            (HttpCallKind::Stream, HttpEventKind::Chunk(text)) => {
                let parsed = self
                    .http
                    .sse
                    .get_mut(&call)
                    .map(|parser| parser.feed(&text))
                    .unwrap_or_default();
                self.http.streams.push(HttpStreamEvent {
                    call,
                    kind: HttpStreamEventKind::Received(text),
                });
                for event in parsed {
                    self.http.streams.push(HttpStreamEvent {
                        call,
                        kind: HttpStreamEventKind::ServerEvent(event),
                    });
                }
            }
            (HttpCallKind::Stream, HttpEventKind::Ended(result)) => {
                if let Some(event) = self.http.sse.get_mut(&call).and_then(SseParser::finish) {
                    self.http.streams.push(HttpStreamEvent {
                        call,
                        kind: HttpStreamEventKind::ServerEvent(event),
                    });
                }
                let failed = result.as_ref().err().cloned();
                self.http.end(
                    call,
                    if failed.is_some() {
                        HttpCallStatus::Failed
                    } else {
                        HttpCallStatus::Finished
                    },
                    failed,
                );
                self.http.streams.push(HttpStreamEvent {
                    call,
                    kind: HttpStreamEventKind::Finished(result),
                });
            }
            (HttpCallKind::Socket, HttpEventKind::Opened { protocol }) => {
                if state.status == HttpCallStatus::Connecting {
                    state.status = HttpCallStatus::Open;
                }
                state.protocol = protocol.clone();
                self.http.sockets.push(WebSocketEvent {
                    call,
                    kind: WebSocketEventKind::Opened { protocol },
                });
            }
            (HttpCallKind::Socket, HttpEventKind::Message(message)) => {
                self.http.sockets.push(WebSocketEvent {
                    call,
                    kind: WebSocketEventKind::Message(message),
                });
            }
            (HttpCallKind::Socket, HttpEventKind::Closed { code, reason }) => {
                let failed = code == 1006;
                self.http.end(
                    call,
                    if failed {
                        HttpCallStatus::Failed
                    } else {
                        HttpCallStatus::Finished
                    },
                    failed.then(|| reason.clone()),
                );
                self.http.sockets.push(WebSocketEvent {
                    call,
                    kind: WebSocketEventKind::Closed { code, reason },
                });
            }
            (kind, other) => {
                let why = format!("the HTTP provider answered a {kind:?} call with {other:?}");
                self.http
                    .end(call, HttpCallStatus::Failed, Some(why.clone()));
                match kind {
                    HttpCallKind::Request => self.http.results.push(HttpResult {
                        call,
                        result: Err(why),
                    }),
                    HttpCallKind::Stream => self.http.streams.push(HttpStreamEvent {
                        call,
                        kind: HttpStreamEventKind::Finished(Err(why)),
                    }),
                    HttpCallKind::Socket => self.http.sockets.push(WebSocketEvent {
                        call,
                        kind: WebSocketEventKind::Closed {
                            code: 1006,
                            reason: why,
                        },
                    }),
                }
            }
        }
    }

    pub fn complete_http_request(&mut self, call: u64, result: Result<HttpResponse, String>) {
        self.deliver_http(HttpEvent::new(call, HttpEventKind::Answered(result)));
    }

    pub fn http_call(&self, call: u64) -> Option<&HttpCall> {
        self.http.calls.get(&call)
    }

    pub fn http_results(&self) -> &EventLog<HttpResult> {
        &self.http.results
    }

    pub fn http_stream_events(&self) -> &EventLog<HttpStreamEvent> {
        &self.http.streams
    }

    pub fn web_socket_events(&self) -> &EventLog<WebSocketEvent> {
        &self.http.sockets
    }

    pub(crate) fn begin_frame_http(&mut self) {
        self.http.results.begin_frame();
        self.http.streams.begin_frame();
        self.http.sockets.begin_frame();
    }
}

#[derive(Debug, Default)]
struct SseParser {
    line: String,
    event: String,
    data: Vec<String>,
    id: String,
    after_cr: bool,
}

impl SseParser {
    fn feed(&mut self, text: &str) -> Vec<ServerSentEvent> {
        let mut out = Vec::new();
        for ch in text.chars() {
            match ch {
                '\n' if self.after_cr => self.after_cr = false,
                '\r' | '\n' => {
                    self.after_cr = ch == '\r';
                    let line = std::mem::take(&mut self.line);
                    if let Some(event) = self.line_done(&line) {
                        out.push(event);
                    }
                }
                _ => {
                    self.after_cr = false;
                    self.line.push(ch);
                }
            }
        }
        out
    }

    fn line_done(&mut self, line: &str) -> Option<ServerSentEvent> {
        if line.is_empty() {
            if self.data.is_empty() {
                self.event.clear();
                return None;
            }
            let event = ServerSentEvent {
                event: if self.event.is_empty() {
                    "message".into()
                } else {
                    std::mem::take(&mut self.event)
                },
                data: std::mem::take(&mut self.data).join("\n"),
                id: self.id.clone(),
            };
            return Some(event);
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = value.to_owned(),
            "data" => self.data.push(value.to_owned()),
            "id" if !value.contains('\0') => self.id = value.to_owned(),
            _ => {}
        }
        None
    }

    fn finish(&mut self) -> Option<ServerSentEvent> {
        let line = std::mem::take(&mut self.line);
        let pending = if line.is_empty() {
            None
        } else {
            self.line_done(&line)
        };
        pending.or_else(|| self.line_done(""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_sent_events_parse_across_chunks() {
        let mut parser = SseParser::default();
        assert!(parser.feed(": hello\r\nevent: score\r\ndata: 4").is_empty());
        let events = parser.feed("2\r\ndata: more\r\n\r\nid: 7\ndata: x\n\n");
        assert_eq!(
            events,
            vec![
                ServerSentEvent {
                    event: "score".into(),
                    data: "42\nmore".into(),
                    id: String::new()
                },
                ServerSentEvent {
                    event: "message".into(),
                    data: "x".into(),
                    id: "7".into()
                },
            ]
        );
        assert!(parser.feed("data: tail").is_empty());
        assert_eq!(parser.finish().map(|event| event.data), Some("tail".into()));
    }
}
