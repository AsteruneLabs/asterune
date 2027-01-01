pub trait HttpProvider: Send {
    fn submit(&mut self, op: HttpOp);

    fn poll(&mut self) -> Vec<HttpEvent>;

    fn forget(&mut self) {}
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpRequestMessage {
    pub call_id: u64,
    pub method: String,
    pub url: String,
    pub body: Option<String>,
    pub headers: Vec<(String, String)>,
    pub timeout: Option<f64>,
    pub retries: u8,
    pub stream: bool,
    pub allowed_hosts_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSocketOpenMessage {
    pub call_id: u64,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub protocols: Vec<String>,
    pub allowed_hosts_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketMessage {
    Text(String),
    Binary(Vec<u8>),
}

impl SocketMessage {
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Text(text) => std::borrow::Cow::Borrowed(text),
            Self::Binary(bytes) => String::from_utf8_lossy(bytes),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HttpOp {
    Request(HttpRequestMessage),
    Connect(WebSocketOpenMessage),
    Send {
        call_id: u64,
        message: SocketMessage,
    },
    Close {
        call_id: u64,
        code: u16,
        reason: String,
    },
    Cancel {
        call_id: u64,
    },
}

impl HttpOp {
    pub fn call_id(&self) -> u64 {
        match self {
            Self::Request(request) => request.call_id,
            Self::Connect(open) => open.call_id,
            Self::Send { call_id, .. } | Self::Close { call_id, .. } | Self::Cancel { call_id } => {
                *call_id
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpEvent {
    pub call_id: u64,
    pub kind: HttpEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpEventKind {
    Answered(Result<HttpResponse, String>),
    Head(Result<HttpResponse, String>),
    Chunk(String),
    Ended(Result<(), String>),
    Opened { protocol: Option<String> },
    Message(SocketMessage),
    Closed { code: u16, reason: String },
}

impl HttpEvent {
    pub fn new(call_id: u64, kind: HttpEventKind) -> Self {
        Self { call_id, kind }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpResponse {
    pub status_code: u16,
    pub status_message: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}
