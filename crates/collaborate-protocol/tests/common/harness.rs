#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, VecDeque};

use asterune_collaborate_protocol::clash::Clash;
use asterune_collaborate_protocol::model::{
    DocKey, Field, FileEntry, Record, RecordId, RegionKey, Snapshot, State,
};
use asterune_collaborate_protocol::op::{self, Op};
use asterune_collaborate_protocol::pending::{self, Record as LogRecord};
use asterune_collaborate_protocol::perm::AllowAll;
use asterune_collaborate_protocol::sequencer::{LogEntry, Outcome, Sequencer};
use asterune_collaborate_protocol::session::Session;
use asterune_collaborate_protocol::text::Splice;
use asterune_collaborate_protocol::wire::{self, ClientMsg, Formats, Hello, ServerMsg, Welcome};
use asterune_collaborate_protocol::{Author, Value};

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        (!items.is_empty()).then(|| &items[self.below(items.len() as u64) as usize])
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Faults {
    pub delay: u64,
    pub drop: u64,
    pub duplicate: u64,
    pub reorder: u64,
    pub partition: u64,
    pub restart: u64,
}

impl Faults {
    pub const NONE: Faults = Faults {
        delay: 0,
        drop: 0,
        duplicate: 0,
        reorder: 0,
        partition: 0,
        restart: 0,
    };
    pub const ROUGH: Faults = Faults {
        delay: 30,
        drop: 2,
        duplicate: 3,
        reorder: 2,
        partition: 2,
        restart: 1,
    };
}

const ROOT: RecordId = 1;
const WORKSPACE: RecordId = 2;
const PROJECT: &str = "p";

struct Server {
    sequencer: Sequencer,
    log: Vec<LogEntry>,
    initial: State,
    clashes: HashMap<(u64, u64), Vec<Clash>>,
    connected: HashMap<usize, u64>,
}

impl Server {
    fn handle(
        &mut self,
        from: usize,
        author: Author,
        message: ClientMsg,
        now: u64,
    ) -> Vec<(usize, ServerMsg)> {
        let mut out = Vec::new();
        match message {
            ClientMsg::Hello(hello) => {
                self.connected.insert(from, 0);
                let behind = self.sequencer.seq() - hello.have_seq.min(self.sequencer.seq());
                let snapshot = hello.have_seq == 0 || behind > 40;
                let welcome = Welcome {
                    seq: self.sequencer.seq(),
                    you: asterune_collaborate_protocol::presence::Participant {
                        id: from as u64,
                        author,
                        name: format!("c{from}"),
                        colour: from as u8,
                        role: asterune_collaborate_protocol::Role::Member,
                        with: None,
                    },
                    participants: Vec::new(),
                    presence: Vec::new(),
                    rules: asterune_collaborate_protocol::perm::Rules::new(
                        author.account,
                        asterune_collaborate_protocol::Role::Member,
                    ),
                    acked: self.sequencer.last_batch(author),
                    snapshot,
                    chat_unread: 0,
                    server_name: "test".into(),
                    clashes: self
                        .clashes
                        .get(&author.writer())
                        .cloned()
                        .unwrap_or_default(),
                    agents: Vec::new(),
                };
                out.push((from, ServerMsg::Welcome(Box::new(welcome))));
                if !snapshot {
                    let since = hello.have_seq as usize;
                    for chunk in self.log[since..].chunks(7) {
                        out.push((from, ServerMsg::Entries(chunk.to_vec())));
                    }
                }
            }
            ClientMsg::Submit(batch) => match self.sequencer.submit(author, &batch, &AllowAll, now)
            {
                Outcome::Accepted {
                    entry,
                    skipped,
                    clashes,
                } => {
                    if !clashes.is_empty() {
                        self.clashes
                            .entry(author.writer())
                            .or_default()
                            .extend(clashes.clone());
                    }
                    out.push((
                        from,
                        ServerMsg::Ack {
                            number: batch.number,
                            seq: entry.as_ref().map(|entry| entry.seq),
                            skipped,
                            clashes,
                        },
                    ));
                    if let Some(entry) = entry {
                        for other in self
                            .connected
                            .keys()
                            .copied()
                            .filter(|other| *other != from)
                        {
                            out.push((other, ServerMsg::Entries(vec![entry.clone()])));
                        }
                        self.log.push(entry);
                    }
                }
                Outcome::Duplicate => {}
                Outcome::Rejected(reason) => out.push((
                    from,
                    ServerMsg::Reject {
                        number: batch.number,
                        reason,
                    },
                )),
            },
            ClientMsg::Fetch { since } => {
                out.push((
                    from,
                    ServerMsg::Entries(self.log[since as usize..].to_vec()),
                ));
            }
            ClientMsg::ClashesResolved(resolved) => {
                if let Some(list) = self.clashes.get_mut(&author.writer()) {
                    list.retain(|clash| !resolved.contains(&(clash.batch, clash.op)));
                }
            }
            _ => {}
        }
        out
    }
}

struct Wire {
    up: VecDeque<(u64, Vec<u8>)>,
    down: VecDeque<(u64, Vec<u8>)>,
}

pub struct Client {
    index: usize,
    author: Author,
    session: Session,
    /// The pending log's bytes (its on-disk format).
    log: Vec<u8>,
    cache: Option<(Vec<u8>, u64)>,
    online: bool,
    offline_until: u64,
    wire: Wire,
    logged_done: u64,
    clashes: Vec<Clash>,
    seen_clashes: std::collections::HashSet<(u64, u32)>,
    sessions: u64,
}

pub struct Sim {
    pub rng: Rng,
    server: Server,
    clients: Vec<Client>,
    pub step: u64,
    faults: Faults,
    pub stats: Stats,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub edits: u64,
    pub restarts: u64,
    pub drops: u64,
    pub clashes: u64,
    pub rejects: u64,
    pub snapshots: u64,
}

fn text_client(rng: &mut Rng) -> u64 {
    rng.next() & asterune_collaborate_protocol::text::CLIENT_MASK
}

fn initial() -> State {
    let mut state = State::new(0);
    op::apply(
        &mut state,
        &Op::Create {
            records: vec![
                Record::new(ROOT, "DataModel", None),
                Record::new(WORKSPACE, "Workspace", Some(ROOT)),
            ],
        },
    )
    .expect("the initial tree applies");
    state
}

impl Sim {
    pub fn new(seed: u64, clients: usize, faults: Faults) -> Self {
        let mut rng = Rng::new(seed);
        let state = initial();
        let server = Server {
            sequencer: Sequencer::new(state.clone(), 0),
            log: Vec::new(),
            initial: state.clone(),
            clashes: HashMap::new(),
            connected: HashMap::new(),
        };
        let clients = (0..clients)
            .map(|index| {
                let author = Author {
                    account: index as u64 + 1,
                    device: 100 + index as u64,
                    agent: None,
                };
                let mut log = Vec::new();
                log.extend_from_slice(b"");
                Client {
                    index,
                    author,
                    session: Session::new(
                        author,
                        state.clone().with_text_client(text_client(&mut rng)),
                        0,
                    ),
                    log,
                    cache: Some((state.to_snapshot().encode(), 0)),
                    online: false,
                    offline_until: 0,
                    wire: Wire {
                        up: VecDeque::new(),
                        down: VecDeque::new(),
                    },
                    logged_done: 0,
                    clashes: Vec::new(),
                    seen_clashes: Default::default(),
                    sessions: 1,
                }
            })
            .collect();
        Self {
            rng,
            server,
            clients,
            step: 0,
            faults,
            stats: Stats::default(),
        }
    }

    fn connect(&mut self, index: usize) {
        let client = &mut self.clients[index];
        client.online = true;
        client.wire.up.clear();
        client.wire.down.clear();
        let hello = ClientMsg::Hello(Hello {
            protocol: wire::PROTOCOL,
            studio_version: "test".into(),
            formats: Formats {
                scene: 1,
                region: 1,
                cell: 1,
                sdk: "26.1".into(),
            },
            token: String::new(),
            project: PROJECT.into(),
            workspace: "main".into(),
            have_seq: client.session.seq(),
            replica: client.author.device,
            name: format!("c{index}"),
        });
        client.wire.up.push_back((self.step, wire::encode(&hello)));
    }

    fn break_connection(&mut self, index: usize) {
        let client = &mut self.clients[index];
        client.online = false;
        client.wire.up.clear();
        client.wire.down.clear();
        client.session.disconnected();
        self.server.connected.remove(&index);
    }

    fn restart(&mut self, index: usize) {
        self.stats.restarts += 1;
        self.break_connection(index);
        let text = text_client(&mut self.rng);
        let client = &mut self.clients[index];
        let (records, _) = pending::decode(&client.log);
        let (batches, last) = pending::waiting(&records);
        let (state, seq) = match &client.cache {
            Some((bytes, seq)) => (
                State::from_snapshot(&Snapshot::decode(bytes).expect("cache decodes"), text)
                    .expect("cache loads"),
                *seq,
            ),
            None => (State::new(text), 0),
        };
        client.session = Session::restore(client.author, state, seq, batches, last);
        client.sessions += 1;
        client.logged_done = last;
        client.clashes.clear();
        client.seen_clashes.clear();
    }

    fn delay(&mut self) -> u64 {
        if self.rng.chance(self.faults.delay) {
            self.step + 1 + self.rng.below(6)
        } else {
            self.step
        }
    }

    fn send_up(&mut self, index: usize, message: &ClientMsg) {
        let at = self.delay();
        let bytes = wire::encode(message);
        let duplicate = self.rng.chance(self.faults.duplicate);
        let client = &mut self.clients[index];
        client.wire.up.push_back((at, bytes.clone()));
        if duplicate {
            client.wire.up.push_back((at, bytes));
        }
    }

    fn append_log(&mut self, index: usize, record: LogRecord) {
        self.clients[index]
            .log
            .extend_from_slice(&pending::encode(&record));
    }

    fn edit(&mut self, index: usize) {
        let ops = self.random_ops(index);
        if ops.is_empty() {
            return;
        }
        let now = self.step * 100;
        let client = &mut self.clients[index];
        if let Some(batch) = client.session.edit(ops, "Edit", None, now) {
            let record = LogRecord::Batch(batch.clone());
            self.stats.edits += 1;
            self.append_log(index, record);
        }
    }

    fn random_ops(&mut self, index: usize) -> Vec<Op> {
        let view = self.clients[index].session.view().clone();
        let ids: Vec<RecordId> = view.records().map(|record| record.id).collect();
        let editable: Vec<RecordId> = ids
            .iter()
            .copied()
            .filter(|id| *id != ROOT && *id != WORKSPACE)
            .collect();
        let fields = [
            Field::Name,
            Field::Property("Size".into()),
            Field::Property("Color".into()),
            Field::Attribute("Hp".into()),
            Field::Tag("Enemy".into()),
            Field::Component("@R".into()),
            Field::ComponentProperty("@R".into(), "Color".into()),
        ];
        let rng = &mut self.rng;
        let mut ops = Vec::new();
        let count = 1 + rng.below(3);
        for _ in 0..count {
            let roll = rng.below(100);
            let op = match roll {
                0..=17 => {
                    let parent = *rng.pick(&ids).unwrap_or(&WORKSPACE);
                    let id = rng.next() | 1 << 63;
                    let class = if rng.chance(25) { "Script" } else { "Part" };
                    let mut records = vec![
                        Record::new(id, class, Some(parent))
                            .with(Field::Name, Value::string(&format!("n{}", rng.below(9)))),
                    ];
                    if rng.chance(30) {
                        records.push(Record::new(id ^ 0x55, "Part", Some(id)));
                    }
                    ops.push(Op::Create { records });
                    if class == "Script" {
                        let text = self.clients[index].session.new_text(&DocKey::Script(id));
                        let update = text.splice(
                            &Splice {
                                at: 0,
                                removed: 0,
                                inserted: "print(1)\n".into(),
                            },
                            "me",
                        );
                        ops.push(Op::Text {
                            doc: DocKey::Script(id),
                            update: Some(update),
                        });
                    }
                    continue;
                }
                18..=24 => match rng.pick(&editable) {
                    Some(id) => Op::Delete { id: *id },
                    None => continue,
                },
                25..=34 => match (rng.pick(&editable), rng.pick(&ids)) {
                    (Some(id), Some(parent)) => Op::Move {
                        id: *id,
                        parent: Some(*parent),
                    },
                    _ => continue,
                },
                35..=64 => match rng.pick(&editable) {
                    Some(id) => {
                        let field = rng.pick(&fields).cloned().expect("fields");
                        let value = if rng.chance(15) {
                            None
                        } else {
                            Some(Value::parse(&rng.below(20).to_string()).expect("number"))
                        };
                        let value = match (&field, value) {
                            (Field::Tag(_), Some(_)) => Some(Value::bool(true)),
                            (Field::Component(_), Some(_)) => Some(Value::from_trusted("{}")),
                            (Field::Name, None) => Some(Value::string("x")),
                            (_, value) => value,
                        };
                        Op::Set {
                            id: *id,
                            field,
                            value,
                        }
                    }
                    None => continue,
                },
                65..=79 => {
                    let scripts: Vec<DocKey> = view.texts().map(|(key, _)| key.clone()).collect();
                    let key = match rng.pick(&scripts) {
                        Some(key) if rng.chance(80) => key.clone(),
                        _ => DocKey::File("notes.md".into()),
                    };
                    let session = &mut self.clients[index].session;
                    let text = session.text(&key).unwrap_or_else(|| session.new_text(&key));
                    let len = text.len();
                    let current = text.text();
                    let mut at = rng.below(u64::from(len) + 1) as u32;
                    while !current.is_char_boundary(at as usize) {
                        at -= 1;
                    }
                    let mut removed = rng.below(4).min(u64::from(len - at)) as u32;
                    while !current.is_char_boundary((at + removed) as usize) {
                        removed += 1;
                    }
                    let inserted = ["a", "bc", "é", "\n", ""][rng.below(5) as usize].to_string();
                    let update = text.splice(
                        &Splice {
                            at,
                            removed,
                            inserted,
                        },
                        "me",
                    );
                    Op::Text {
                        doc: key,
                        update: Some(update),
                    }
                }
                80..=87 => {
                    let paths = [
                        vec!["a".to_string()],
                        vec!["b".into(), "c".into()],
                        vec!["b".into(), "d".into()],
                    ];
                    let path = rng.pick(&paths).cloned().expect("paths");
                    let value = if rng.chance(20) {
                        None
                    } else {
                        Some(Value::parse(&rng.below(9).to_string()).expect("n"))
                    };
                    let path = if rng.chance(3) { Vec::new() } else { path };
                    let value = if path.is_empty() { None } else { value };
                    Op::Json {
                        doc: "settings.json".into(),
                        path,
                        value,
                    }
                }
                88..=93 => {
                    let path = ["a.png", "b.wav", "c.bin"][rng.below(3) as usize].to_string();
                    let entry = (!rng.chance(20)).then(|| FileEntry {
                        blob: format!("{:016x}", rng.next()),
                        size: rng.below(1000),
                    });
                    Op::File { path, entry }
                }
                _ => match rng.pick(&editable) {
                    Some(owner) => Op::Region {
                        region: RegionKey {
                            owner: *owner,
                            kind: "terrain".into(),
                            key: format!("{},0,0", rng.below(2)),
                        },
                        delta: vec![rng.below(255) as u8; 4],
                    },
                    None => continue,
                },
            };
            ops.push(op);
        }
        ops
    }

    fn client_receive(&mut self, index: usize, message: ServerMsg) {
        if std::env::var("HARNESS_TRACE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            == Some(index)
        {
            let text = format!("{message:?}");
            eprintln!(
                "step {} c{index} seq {} <- {}",
                self.step,
                self.clients[index].session.seq(),
                &text[..text.len().min(160)]
            );
        }
        let client = &mut self.clients[index];
        let mut resync = false;
        match message {
            ServerMsg::Welcome(welcome) => {
                if welcome.snapshot {
                    self.stats.snapshots += 1;
                    let state = self.server.sequencer.state().to_snapshot();
                    let seq = self.server.sequencer.seq();
                    let state = State::from_snapshot(&state, client.session.view().text_client())
                        .expect("snapshot loads");
                    client.session.reset(state, seq, welcome.acked);
                } else {
                    client.session.welcome(welcome.seq, welcome.acked);
                }
                let fresh: Vec<Clash> = welcome
                    .clashes
                    .iter()
                    .filter(|clash| client.seen_clashes.insert((clash.batch, clash.op)))
                    .cloned()
                    .collect();
                client.clashes.extend(fresh);
            }
            ServerMsg::Entries(entries) => {
                for entry in entries {
                    match client.session.receive(&entry) {
                        Ok(_) => {}
                        Err(_) => {
                            resync = true;
                            break;
                        }
                    }
                }
            }
            ServerMsg::Ack {
                number,
                seq,
                skipped,
                clashes,
            } => {
                for clash in &clashes {
                    client.seen_clashes.insert((clash.batch, clash.op));
                }
                match client.session.ack(number, seq, &skipped, clashes.clone()) {
                    Ok(_) => client.clashes.extend(clashes),
                    Err(_) => resync = true,
                }
            }
            ServerMsg::Reject { number, reason } => {
                self.stats.rejects += 1;
                client.session.reject(number, reason);
            }
            _ => {}
        }
        let done = client
            .session
            .pending()
            .next()
            .map_or(client.session.last_number(), |pending| {
                pending.batch.number - 1
            });
        if done > client.logged_done {
            client.logged_done = done;
            if client.session.pending().next().is_none() && client.log.len() > 4096 {
                client.log.clear();
            }
            client
                .log
                .extend_from_slice(&pending::encode(&LogRecord::Acked(done)));
        }
        if resync {
            self.break_connection(index);
        }
    }

    fn flush_client(&mut self, index: usize) {
        if !self.clients[index].online {
            return;
        }
        let now = self.step * 100;
        let batches = self.clients[index].session.outgoing(now);
        for batch in batches {
            self.send_up(index, &ClientMsg::Submit(batch));
        }
        let clashes = std::mem::take(&mut self.clients[index].clashes);
        if !clashes.is_empty() {
            self.stats.clashes += clashes.len() as u64;
            let keep: Vec<Clash> = clashes
                .iter()
                .filter(|_| self.rng.chance(50))
                .cloned()
                .collect();
            let resolved: Vec<(u64, u32)> = clashes
                .iter()
                .map(|clash| (clash.batch, clash.op))
                .collect();
            if !keep.is_empty()
                && let (_, Some(batch)) = self.clients[index].session.keep_mine(&keep, now)
            {
                self.append_log(index, LogRecord::Batch(batch));
            }
            self.send_up(index, &ClientMsg::ClashesResolved(resolved));
            let batches = self.clients[index].session.outgoing(now);
            for batch in batches {
                self.send_up(index, &ClientMsg::Submit(batch));
            }
        }
        if self.rng.chance(10) && !self.clients[index].session.is_catching_up() {
            let session = &self.clients[index].session;
            self.clients[index].cache =
                Some((session.confirmed().to_snapshot().encode(), session.seq()));
        }
    }

    fn deliver(&mut self) -> bool {
        let mut moved = false;
        for index in 0..self.clients.len() {
            loop {
                let client = &mut self.clients[index];
                let Some((at, _)) = client.wire.up.front() else {
                    break;
                };
                if *at > self.step {
                    break;
                }
                let (_, bytes) = client.wire.up.pop_front().expect("front");
                if !client.online {
                    continue;
                }
                if self.rng.chance(self.faults.drop) {
                    self.stats.drops += 1;
                    self.break_connection(index);
                    break;
                }
                moved = true;
                let message: ClientMsg = wire::decode(&bytes).expect("client frames decode");
                let author = self.clients[index].author;
                let replies = self.server.handle(index, author, message, self.step * 100);
                for (to, reply) in replies {
                    if !self.clients[to].online {
                        continue;
                    }
                    let at = self.delay();
                    let bytes = wire::encode(&reply);
                    let target = &mut self.clients[to].wire.down;
                    if self.rng.chance(self.faults.reorder) && !target.is_empty() {
                        let position = self.rng.below(target.len() as u64) as usize;
                        target.insert(position, (at, bytes));
                    } else {
                        target.push_back((at, bytes));
                    }
                }
            }
            loop {
                let client = &mut self.clients[index];
                let Some((at, _)) = client.wire.down.front() else {
                    break;
                };
                if *at > self.step {
                    break;
                }
                let (_, bytes) = client.wire.down.pop_front().expect("front");
                if !client.online {
                    continue;
                }
                if self.rng.chance(self.faults.drop) {
                    self.stats.drops += 1;
                    self.break_connection(index);
                    break;
                }
                moved = true;
                let message: ServerMsg = wire::decode(&bytes).expect("server frames decode");
                self.client_receive(index, message);
            }
        }
        moved
    }

    pub fn run(&mut self, steps: u64) {
        for index in 0..self.clients.len() {
            self.connect(index);
        }
        for _ in 0..steps {
            self.step += 1;
            for index in 0..self.clients.len() {
                if self.rng.chance(self.faults.restart) {
                    self.restart(index);
                }
                if self.clients[index].online && self.rng.chance(self.faults.partition) {
                    self.break_connection(index);
                    self.clients[index].offline_until = self.step + 5 + self.rng.below(60);
                }
                if !self.clients[index].online && self.step >= self.clients[index].offline_until {
                    self.connect(index);
                }
                if self.rng.chance(40) {
                    self.edit(index);
                }
                self.flush_client(index);
            }
            self.deliver();
        }
    }

    pub fn settle(&mut self) {
        self.faults = Faults::NONE;
        for index in 0..self.clients.len() {
            if !self.clients[index].online {
                self.connect(index);
            }
        }
        for _ in 0..10_000 {
            self.step += 1;
            for index in 0..self.clients.len() {
                if !self.clients[index].online {
                    self.connect(index);
                }
                self.flush_client(index);
            }
            let moved = self.deliver();
            let in_flight = self
                .clients
                .iter()
                .any(|client| !client.wire.up.is_empty() || !client.wire.down.is_empty());
            let waiting = self.clients.iter().any(|client| {
                client.session.pending().next().is_some()
                    || client.session.is_catching_up()
                    || !client.clashes.is_empty()
                    || !client.online
            });
            if !moved && !in_flight && !waiting {
                return;
            }
        }
        for client in &self.clients {
            eprintln!(
                "client {}: online {} connected {} catching_up {} seq {} server last batch {} pending {:?}",
                client.index,
                client.online,
                client.session.is_connected(),
                client.session.is_catching_up(),
                client.session.seq(),
                self.server.sequencer.last_batch(client.author),
                client
                    .session
                    .pending()
                    .map(|p| (p.batch.number, p.sent, p.batch.ops.len()))
                    .collect::<Vec<_>>()
            );
        }
        panic!(
            "did not settle: {:?}",
            self.clients
                .iter()
                .map(|c| (
                    c.online,
                    c.session.pending().count(),
                    c.session.is_catching_up()
                ))
                .collect::<Vec<_>>()
        );
    }

    pub fn check(&self) {
        let server = self.server.sequencer.state();
        assert_eq!(self.server.sequencer.seq(), self.server.log.len() as u64);

        let mut replay = self.server.initial.clone();
        for entry in &self.server.log {
            for op in &entry.ops {
                op::apply(&mut replay, op).unwrap_or_else(|skip| {
                    panic!("logged op {} skips on replay: {skip}", op.describe())
                });
            }
        }
        assert_eq!(
            replay.hash(),
            server.hash(),
            "server differs from a replay of its log"
        );

        let naive = Naive::replay(&self.server.initial, &self.server.log);
        let mut records: BTreeMap<RecordId, Record> = BTreeMap::new();
        for record in server.records() {
            records.insert(record.id, (**record).clone());
        }
        if records != naive.records {
            for (id, record) in &records {
                if naive.records.get(id) != Some(record) {
                    eprintln!(
                        "differs: {id}\n server {record:?}\n naive  {:?}",
                        naive.records.get(id)
                    );
                    for entry in &self.server.log {
                        for op in &entry.ops {
                            if op.record() == Some(*id)
                                || matches!(op, Op::Create { records } if records.iter().any(|r| r.id == *id))
                            {
                                eprintln!("  seq {} {:?}", entry.seq, op);
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(
            records, naive.records,
            "server records differ from the naive model"
        );
        let json: BTreeMap<String, serde_json::Value> = server
            .json_docs()
            .map(|(key, doc)| (key.clone(), doc.root().clone()))
            .collect();
        assert_eq!(json, naive.json, "server JSON differs from the naive model");
        let files: BTreeMap<String, FileEntry> = server
            .files()
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect();
        assert_eq!(
            files, naive.files,
            "server files differ from the naive model"
        );

        for client in &self.clients {
            let session = &client.session;
            assert_eq!(
                session.pending().count(),
                0,
                "client {} has pending edits",
                client.index
            );
            assert_eq!(
                session.seq(),
                self.server.sequencer.seq(),
                "client {} seq",
                client.index
            );
            if session.confirmed().hash() != server.hash() {
                let diff = server.diff(session.confirmed());
                eprintln!("client {} differs: {:?}", client.index, diff);
                for (key, text) in server.texts() {
                    let mine = session.confirmed().text(key).map(|text| text.text());
                    if mine.as_deref() != Some(text.text().as_str()) {
                        eprintln!("text {key}: server {:?} client {:?}", text.text(), mine);
                    }
                }
                for (key, chain) in server.regions() {
                    if session.confirmed().region(key) != Some(chain) {
                        eprintln!("region {key:?} differs");
                    }
                }
                eprintln!(
                    "server regions {} client regions {}",
                    server.regions().count(),
                    session.confirmed().regions().count()
                );
            }
            assert_eq!(
                session.confirmed().hash(),
                server.hash(),
                "client {} confirmed state",
                client.index
            );
            assert_eq!(
                session.view().hash(),
                server.hash(),
                "client {} view",
                client.index
            );
            for (key, text) in server.texts() {
                assert_eq!(
                    session.view().text(key).map(|text| text.text()),
                    Some(text.text()),
                    "client {} text {key}",
                    client.index
                );
            }
        }
    }
}

struct Naive {
    records: BTreeMap<RecordId, Record>,
    json: BTreeMap<String, serde_json::Value>,
    files: BTreeMap<String, FileEntry>,
}

impl Naive {
    fn replay(initial: &State, log: &[LogEntry]) -> Self {
        let mut model = Naive {
            records: initial
                .records()
                .map(|record| (record.id, (**record).clone()))
                .collect(),
            json: BTreeMap::new(),
            files: BTreeMap::new(),
        };
        for entry in log {
            for op in &entry.ops {
                model.apply(op);
            }
        }
        model
    }

    fn under(&self, id: RecordId, root: RecordId) -> bool {
        let mut at = Some(id);
        while let Some(current) = at {
            if current == root {
                return true;
            }
            at = self.records.get(&current).and_then(|record| record.parent);
        }
        false
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::Create { records } => {
                for record in records {
                    self.records.insert(record.id, record.clone());
                }
            }
            Op::Delete { id } => {
                let gone: Vec<RecordId> = self
                    .records
                    .keys()
                    .copied()
                    .filter(|at| self.under(*at, *id))
                    .collect();
                for at in gone {
                    self.records.remove(&at);
                }
            }
            Op::Move { id, parent } => {
                self.records
                    .get_mut(id)
                    .expect("logged move target exists")
                    .parent = *parent;
            }
            Op::Set { id, field, value } => {
                let record = self.records.get_mut(id).expect("logged set target exists");
                match value {
                    Some(value) => {
                        record.fields.insert(field.clone(), value.clone());
                    }
                    None => {
                        record.fields.remove(field);
                        if let Field::Component(name) = field {
                            record.fields.retain(|key, _| !matches!(key, Field::ComponentProperty(of, _) if of == name));
                        }
                    }
                }
            }
            Op::Json { doc, path, value } => {
                if path.is_empty() && value.is_none() {
                    self.json.remove(doc);
                    return;
                }
                let root = self
                    .json
                    .entry(doc.clone())
                    .or_insert_with(|| serde_json::json!({}));
                let (last, parents) = path.split_last().expect("not empty");
                let mut at = root;
                for key in parents {
                    if value.is_none() {
                        match at.as_object_mut().and_then(|object| object.get_mut(key)) {
                            Some(next) => at = next,
                            None => return,
                        }
                        continue;
                    }
                    if !at.is_object() {
                        *at = serde_json::json!({});
                    }
                    at = at
                        .as_object_mut()
                        .unwrap()
                        .entry(key.clone())
                        .or_insert_with(|| serde_json::json!({}));
                }
                match value {
                    Some(value) => {
                        if !at.is_object() {
                            *at = serde_json::json!({});
                        }
                        at.as_object_mut()
                            .unwrap()
                            .insert(last.clone(), value.to_json());
                    }
                    None => {
                        if let Some(object) = at.as_object_mut() {
                            object.remove(last);
                        }
                    }
                }
            }
            Op::File { path, entry } => match entry {
                Some(entry) => {
                    self.files.insert(path.clone(), entry.clone());
                }
                None => {
                    self.files.remove(path);
                }
            },
            Op::Text { .. } | Op::Region { .. } => {}
        }
    }
}
