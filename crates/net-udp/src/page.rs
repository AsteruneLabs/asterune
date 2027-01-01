use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Result, anyhow};
use asterune_game_protocol::encode;
use asterune_net::{ClientEvent, ClientTransport, Delivery, LinkStats, SendError, TransportKind};
use asterune_platform::time::Instant;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};

use crate::datagram::Timing;
use crate::handshake::{ClientHandshake, HandshakeStep};
use crate::session::{CONNECT_RESEND, CONNECT_TIMEOUT, Connect, Link, Refused, page_addresses};

const MOST_UNSENT: u32 = 256 << 10;

const MOST_UNREAD: usize = 64 << 20;

#[wasm_bindgen(module = "/src/page/wire.js")]
extern "C" {
    type Wire;
    #[wasm_bindgen(constructor, catch)]
    fn new(
        socket: &str,
        transport: Option<&str>,
        opened: &Closure<dyn FnMut()>,
        heard: &Closure<dyn FnMut(js_sys::Uint8Array)>,
        closed: &Closure<dyn FnMut()>,
    ) -> Result<Wire, JsValue>;
    #[wasm_bindgen(method)]
    fn open(this: &Wire) -> bool;
    #[wasm_bindgen(method)]
    fn quick(this: &Wire) -> bool;
    #[wasm_bindgen(method)]
    fn unsent(this: &Wire) -> u32;
    #[wasm_bindgen(method)]
    fn send(this: &Wire, datagram: &[u8]);
    #[wasm_bindgen(method)]
    fn close(this: &Wire);
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, Open>> = RefCell::default();
}

struct Open {
    wire: Wire,
    state: Arc<Mutex<State>>,
    _opened: Closure<dyn FnMut()>,
    _heard: Closure<dyn FnMut(js_sys::Uint8Array)>,
    _closed: Closure<dyn FnMut()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.wire.close();
    }
}

enum Stage {
    Joining {
        handshake: Box<ClientHandshake>,
        until: Instant,
        asked: Option<Instant>,
    },
    Joined(Box<Link>),
    Over,
}

struct State {
    address: String,
    stage: Stage,
    timing: Timing,
    waiting: Vec<(Vec<u8>, Delivery)>,
    latest: BTreeMap<u32, (Vec<u8>, Delivery)>,
    events: VecDeque<ClientEvent>,
    unread: usize,
    backlogged: bool,
    flushing: bool,
    quick: bool,
}

impl State {
    fn end(&mut self, reason: impl Into<String>) {
        if !matches!(self.stage, Stage::Over) {
            self.stage = Stage::Over;
            let reason = reason.into();
            self.events.push_back(ClientEvent::Disconnected { reason });
        }
    }

    fn receive(&mut self, datagram: &[u8], now: Instant) {
        match &mut self.stage {
            Stage::Joining {
                handshake, asked, ..
            } => match handshake.handle(datagram) {
                HandshakeStep::Accepted(established) => {
                    let accept = encode(&established.accept).unwrap_or_default();
                    let link = Link::new(&established, self.timing, now);
                    self.stage = Stage::Joined(Box::new(link));
                    self.events.push_back(ClientEvent::Connected { accept });
                }
                HandshakeStep::Challenged => *asked = None,
                HandshakeStep::Denied(deny) => self.end(
                    Refused {
                        code: deny.code,
                        message: deny.message,
                    }
                    .to_string(),
                ),
                HandshakeStep::Ignored(reason) => {
                    tracing::debug!(reason, "Ignored connect accept")
                }
                HandshakeStep::Waiting => {}
            },
            Stage::Joined(link) => {
                for payload in link.receive(datagram, now) {
                    self.unread += payload.len();
                    self.events.push_back(ClientEvent::Payload(payload));
                }
                if self.unread > MOST_UNREAD {
                    self.end("the game fell too far behind its server");
                }
            }
            Stage::Over => {}
        }
    }

    fn advance(&mut self, wire: &Wire, now: Instant) {
        match &mut self.stage {
            Stage::Joining {
                handshake,
                until,
                asked,
            } => {
                if now >= *until {
                    let reason = format!("the game server at {} did not answer", self.address);
                    self.end(reason);
                } else if wire.open()
                    && asked.is_none_or(|at| now.duration_since(at) >= CONNECT_RESEND)
                {
                    *asked = Some(now);
                    self.quick = wire.quick();
                    wire.send(&handshake.request_datagram());
                }
            }
            Stage::Joined(link) => {
                for (payload, delivery) in self.waiting.drain(..) {
                    link.send(&payload, delivery);
                }
                while let Some((_, (payload, delivery))) = self.latest.pop_first() {
                    link.send(&payload, delivery);
                }
                if wire.unsent() < MOST_UNSENT {
                    let mut due = Vec::new();
                    link.transmit(now, &mut due);
                    for datagram in &due {
                        wire.send(datagram);
                    }
                }
                if let Some(reason) = link.ended(now) {
                    self.backlogged = link.is_backlogged();
                    self.end(reason);
                }
            }
            Stage::Over => {}
        }
    }
}

fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn drive(id: u64, datagram: Option<&[u8]>) {
    let over = OPEN.with_borrow(|open| {
        let Some(open) = open.get(&id) else {
            return false;
        };
        let mut state = held(&open.state);
        state.flushing = false;
        let now = Instant::now();
        if let Some(datagram) = datagram {
            state.receive(datagram, now);
        }
        state.advance(&open.wire, now);
        matches!(state.stage, Stage::Over)
    });
    if over {
        let gone = OPEN.with_borrow_mut(|open| open.remove(&id));
        drop(gone);
    }
}

pub struct PageClient {
    id: u64,
    state: Arc<Mutex<State>>,
}

impl PageClient {
    pub fn connect(connect: Connect) -> Result<Self> {
        let secure = web_sys::window()
            .and_then(|window| window.location().protocol().ok())
            .is_some_and(|protocol| protocol == "https:");
        let (address, transport) = page_addresses(&connect.endpoint, secure);
        let state = Arc::new(Mutex::new(State {
            stage: Stage::Joining {
                handshake: Box::new(connect.handshake()?),
                until: Instant::now() + CONNECT_TIMEOUT,
                asked: None,
            },
            address: address.clone(),
            timing: connect.timing,
            waiting: Vec::new(),
            latest: BTreeMap::new(),
            events: VecDeque::new(),
            unread: 0,
            backlogged: false,
            flushing: false,
            quick: false,
        }));
        let id = OPEN.with_borrow(|open| open.keys().max().map_or(0, |last| last + 1));
        let opened = Closure::<dyn FnMut()>::new(move || drive(id, None));
        let heard =
            Closure::<dyn FnMut(js_sys::Uint8Array)>::new(move |datagram: js_sys::Uint8Array| {
                drive(id, Some(&datagram.to_vec()));
            });
        let ending = Arc::clone(&state);
        let closed = Closure::<dyn FnMut()>::new(move || {
            let mut state = held(&ending);
            let reason = match state.stage {
                Stage::Joining { .. } => {
                    format!("the game server at {} cannot be reached", state.address)
                }
                _ => "the connection to the game server was lost".to_owned(),
            };
            state.end(reason);
            drop(state);
            drive(id, None);
        });
        let wire = Wire::new(&address, transport.as_deref(), &opened, &heard, &closed);
        let wire = wire.map_err(|error| {
            let why = error
                .dyn_ref::<js_sys::Error>()
                .map_or_else(String::new, |error| String::from(error.message()));
            anyhow!("this page cannot connect to {address}: {why}")
        })?;
        OPEN.with_borrow_mut(|open| {
            open.insert(
                id,
                Open {
                    wire,
                    state: Arc::clone(&state),
                    _opened: opened,
                    _heard: heard,
                    _closed: closed,
                },
            )
        });
        Ok(Self { id, state })
    }

    fn flush_soon(&self, state: &mut State) {
        if !state.flushing {
            state.flushing = true;
            let id = self.id;
            wasm_bindgen_futures::spawn_local(async move { drive(id, None) });
        }
    }
}

impl ClientTransport for PageClient {
    fn send(&self, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        let mut state = held(&self.state);
        if matches!(state.stage, Stage::Over) {
            return Err(SendError::Closed);
        }
        if !delivery.is_reliable() && payload.len() > asterune_net::MAX_PAYLOAD {
            return Err(SendError::TooLarge {
                bytes: payload.len(),
                limit: asterune_net::MAX_PAYLOAD,
            });
        }
        state.waiting.push((payload.to_vec(), delivery));
        self.flush_soon(&mut state);
        Ok(())
    }

    fn send_latest(&self, tag: u32, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        let mut state = held(&self.state);
        if matches!(state.stage, Stage::Over) {
            return Err(SendError::Closed);
        }
        state.latest.insert(tag, (payload.to_vec(), delivery));
        self.flush_soon(&mut state);
        Ok(())
    }

    fn poll(&self) -> Option<ClientEvent> {
        if let Some(event) = self.take() {
            return Some(event);
        }
        drive(self.id, None);
        self.take()
    }

    fn stats(&self) -> LinkStats {
        match &held(&self.state).stage {
            Stage::Joined(link) => link.stats(),
            _ => LinkStats::default(),
        }
    }

    fn kind(&self) -> TransportKind {
        if held(&self.state).quick {
            TransportKind::WebTransport
        } else {
            TransportKind::WebSocket
        }
    }

    fn is_backlogged(&self) -> bool {
        held(&self.state).backlogged
    }

    fn close(&self) {
        let open = OPEN.with_borrow_mut(|open| open.remove(&self.id));
        let mut state = held(&self.state);
        if let (Some(open), Stage::Joined(link)) = (&open, &mut state.stage) {
            open.wire.send(&link.farewell());
        }
        state.end("the game closed the session");
    }
}

impl PageClient {
    fn take(&self) -> Option<ClientEvent> {
        let mut state = held(&self.state);
        let event = state.events.pop_front()?;
        if let ClientEvent::Payload(payload) = &event {
            state.unread -= payload.len();
        }
        Some(event)
    }
}

impl Drop for PageClient {
    fn drop(&mut self) {
        self.close();
    }
}
