use std::collections::HashMap;

use serde_json::{Value, json};

const CALLS_KEPT: usize = 1000;
const MESSAGES_KEPT: usize = 1000;
const STREAM_BODY_KEPT: usize = 256 * 1024;

#[derive(Debug)]
struct Message {
    sent: bool,
    binary: bool,
    data: String,
    size: u64,
    at: f64,
}

#[derive(Debug)]
struct Call {
    key: u64,
    process: String,
    id: u64,
    kind: &'static str,
    method: String,
    url: String,
    request_headers: Value,
    request_body: Value,
    request_size: u64,
    timeout: Value,
    retries: u64,
    protocols: Value,
    started: f64,
    first_byte: Option<f64>,
    ended: Option<f64>,
    status: Option<u64>,
    status_message: String,
    response_headers: Value,
    response_body: String,
    size: u64,
    state: &'static str,
    error: Option<String>,
    protocol: Option<String>,
    close: Option<(u64, String)>,
    messages: Vec<Message>,
    dropped_messages: u64,
}

impl Call {
    fn summary(&self) -> Value {
        json!({
            "key": self.key,
            "process": self.process,
            "kind": self.kind,
            "method": self.method,
            "url": self.url,
            "status": self.status,
            "state": self.state,
            "error": self.error,
            "size": self.size,
            "messages": self.messages.len() as u64 + self.dropped_messages,
            "started": self.started,
            "duration": self.ended.or(self.first_byte).map(|end| end - self.started),
        })
    }

    fn detail(&self) -> Value {
        let mut detail = self.summary();
        let object = detail.as_object_mut().expect("an object");
        object.insert("requestHeaders".into(), self.request_headers.clone());
        object.insert("requestBody".into(), self.request_body.clone());
        object.insert("requestSize".into(), json!(self.request_size));
        object.insert("timeout".into(), self.timeout.clone());
        object.insert("retries".into(), json!(self.retries));
        object.insert("protocols".into(), self.protocols.clone());
        object.insert("statusMessage".into(), json!(self.status_message));
        object.insert("responseHeaders".into(), self.response_headers.clone());
        object.insert("responseBody".into(), json!(self.response_body));
        object.insert("protocol".into(), json!(self.protocol));
        object.insert(
            "waited".into(),
            json!(self.first_byte.map(|at| at - self.started)),
        );
        object.insert(
            "close".into(),
            json!(
                self.close
                    .as_ref()
                    .map(|(code, reason)| json!({ "code": code, "reason": reason }))
            ),
        );
        object.insert("droppedMessages".into(), json!(self.dropped_messages));
        object.insert(
            "log".into(),
            self.messages
                .iter()
                .map(|message| {
                    json!({
                        "sent": message.sent,
                        "binary": message.binary,
                        "data": message.data,
                        "size": message.size,
                        "at": message.at - self.started,
                    })
                })
                .collect(),
        );
        detail
    }

    fn message(&mut self, sent: bool, record: &Value, at: f64) {
        if self.messages.len() >= MESSAGES_KEPT {
            self.dropped_messages += 1;
            return;
        }
        self.messages.push(Message {
            sent,
            binary: record["binary"].as_bool().unwrap_or(false),
            data: record["data"].as_str().unwrap_or_default().to_owned(),
            size: record["size"].as_u64().unwrap_or(0),
            at,
        });
    }
}

#[derive(Debug, Default)]
pub(crate) struct NetworkLog {
    calls: Vec<Call>,
    by_id: HashMap<(String, u64), u64>,
    next: u64,
    revision: u64,
}

impl NetworkLog {
    pub(crate) fn clear(&mut self) {
        self.calls.clear();
        self.by_id.clear();
        self.revision += 1;
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn find(&mut self, process: &str, id: u64) -> Option<&mut Call> {
        let key = *self.by_id.get(&(process.to_owned(), id))?;
        let first = self.calls.first()?.key;
        self.calls.get_mut(key.checked_sub(first)? as usize)
    }

    pub(crate) fn ingest(&mut self, process: &str, record: &Value) {
        let Some(id) = record["id"].as_u64() else {
            return;
        };
        let at = record["t"].as_f64().unwrap_or(0.0);
        self.revision += 1;
        if let Some(op) = record["op"].as_str() {
            match op {
                "request" | "stream" | "connect" => self.open(process, id, op, record, at),
                "send" => {
                    if let Some(call) = self.find(process, id) {
                        call.message(true, record, at);
                    }
                }
                "close" => {
                    if let Some(call) = self.find(process, id) {
                        call.state = "closing";
                    }
                }
                "cancel" => {
                    if let Some(call) = self.find(process, id) {
                        call.state = "cancelled";
                        call.ended = Some(at);
                    }
                }
                _ => {}
            }
            return;
        }
        let Some(call) = self.find(process, id) else {
            return;
        };
        if call.state == "cancelled" {
            return;
        }
        match record["event"].as_str().unwrap_or_default() {
            "answered" => {
                call.status = record["status"].as_u64();
                call.status_message = record["statusMessage"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                call.response_headers = record["headers"].clone();
                call.response_body = record["body"].as_str().unwrap_or_default().to_owned();
                call.size = record["size"].as_u64().unwrap_or(0);
                call.first_byte.get_or_insert(at);
                call.ended = Some(at);
                call.state = "done";
            }
            "head" => {
                call.status = record["status"].as_u64();
                call.status_message = record["statusMessage"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                call.response_headers = record["headers"].clone();
                call.first_byte = Some(at);
                call.state = "open";
            }
            "failed" => {
                call.error = record["error"].as_str().map(str::to_owned);
                call.ended = Some(at);
                call.state = "failed";
            }
            "chunk" => {
                let data = record["data"].as_str().unwrap_or_default();
                call.size += record["size"].as_u64().unwrap_or(data.len() as u64);
                if call.response_body.len() < STREAM_BODY_KEPT {
                    call.response_body.push_str(data);
                }
                call.message(false, record, at);
            }
            "ended" => {
                call.ended = Some(at);
                match record["error"].as_str() {
                    Some(why) => {
                        call.error = Some(why.to_owned());
                        call.state = "failed";
                    }
                    None => call.state = "done",
                }
            }
            "opened" => {
                call.protocol = record["protocol"].as_str().map(str::to_owned);
                call.first_byte = Some(at);
                call.status = Some(101);
                call.state = "open";
            }
            "message" => {
                call.size += record["size"].as_u64().unwrap_or(0);
                call.message(false, record, at);
            }
            "closed" => {
                let code = record["code"].as_u64().unwrap_or(1006);
                let reason = record["reason"].as_str().unwrap_or_default().to_owned();
                if code == 1006 {
                    call.error = Some(reason.clone());
                    call.state = "failed";
                } else {
                    call.state = "closed";
                }
                call.close = Some((code, reason));
                call.ended = Some(at);
            }
            _ => {}
        }
    }

    fn open(&mut self, process: &str, id: u64, op: &str, record: &Value, at: f64) {
        if self.calls.len() >= CALLS_KEPT {
            let old = self.calls.remove(0);
            self.by_id.remove(&(old.process, old.id));
        }
        let key = self.next;
        self.next += 1;
        self.by_id.insert((process.to_owned(), id), key);
        self.calls.push(Call {
            key,
            process: process.to_owned(),
            id,
            kind: match op {
                "stream" => "stream",
                "connect" => "socket",
                _ => "request",
            },
            method: record["method"].as_str().unwrap_or("GET").to_owned(),
            url: record["url"].as_str().unwrap_or_default().to_owned(),
            request_headers: record["headers"].clone(),
            request_body: record["body"].clone(),
            request_size: record["size"].as_u64().unwrap_or(0),
            timeout: record["timeout"].clone(),
            retries: record["retries"].as_u64().unwrap_or(0),
            protocols: record["protocols"].clone(),
            started: at,
            first_byte: None,
            ended: None,
            status: None,
            status_message: String::new(),
            response_headers: json!([]),
            response_body: String::new(),
            size: 0,
            state: "pending",
            error: None,
            protocol: None,
            close: None,
            messages: Vec::new(),
            dropped_messages: 0,
        });
    }

    pub(crate) fn rows(&self) -> Vec<Value> {
        self.calls.iter().map(Call::summary).collect()
    }

    pub(crate) fn detail(&self, key: u64) -> Option<Value> {
        let first = self.calls.first()?.key;
        self.calls
            .get(key.checked_sub(first)? as usize)
            .map(Call::detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::providers::http_inspector::{event_record, op_record};
    use asterune_game_core::session::{
        HttpEvent, HttpEventKind, HttpOp, HttpRequestMessage, HttpResponse, SocketMessage,
        WebSocketOpenMessage,
    };

    #[test]
    fn records_become_calls() {
        let mut log = NetworkLog::default();
        let request = HttpOp::Request(HttpRequestMessage {
            call_id: 1,
            method: "POST".into(),
            url: "https://api.example/score".into(),
            body: Some("{\"score\":4}".into()),
            ..Default::default()
        });
        log.ingest("Server", &op_record(&request));
        log.ingest(
            "Server",
            &event_record(&HttpEvent::new(
                1,
                HttpEventKind::Answered(Ok(HttpResponse {
                    status_code: 201,
                    status_message: "Created".into(),
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: "{\"ok\":true}".into(),
                })),
            )),
        );
        let socket = HttpOp::Connect(WebSocketOpenMessage {
            call_id: 1,
            url: "wss://chat.example/".into(),
            ..Default::default()
        });
        log.ingest("Client", &op_record(&socket));
        log.ingest(
            "Client",
            &event_record(&HttpEvent::new(1, HttpEventKind::Opened { protocol: None })),
        );
        log.ingest(
            "Client",
            &op_record(&HttpOp::Send {
                call_id: 1,
                message: SocketMessage::Text("hi".into()),
            }),
        );
        log.ingest(
            "Client",
            &event_record(&HttpEvent::new(
                1,
                HttpEventKind::Message(SocketMessage::Text("hello".into())),
            )),
        );
        log.ingest(
            "Client",
            &event_record(&HttpEvent::new(
                1,
                HttpEventKind::Closed {
                    code: 1000,
                    reason: "bye".into(),
                },
            )),
        );
        let rows = log.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["status"], 201);
        assert_eq!(rows[0]["state"], "done");
        assert_eq!(rows[1]["kind"], "socket");
        assert_eq!(rows[1]["state"], "closed");
        let detail = log.detail(0).unwrap();
        assert_eq!(detail["requestBody"], "{\"score\":4}");
        assert_eq!(detail["responseBody"], "{\"ok\":true}");
        let socket = log.detail(1).unwrap();
        assert_eq!(socket["log"][0]["sent"], true);
        assert_eq!(socket["log"][1]["data"], "hello");
        assert_eq!(socket["close"]["reason"], "bye");
    }
}
