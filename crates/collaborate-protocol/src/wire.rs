use serde::{Deserialize, Serialize};

use crate::Author;
use crate::clash::{Clash, Key, Stamp};
use crate::model::RecordId;
use crate::op::Batch;
use crate::perm::Rules;
use crate::presence::{
    ChatMessage, CommentAction, InboxItem, Participant, PresenceField, Reaction, Thread,
};
use crate::sequencer::{LogEntry, Reject};

pub const PROTOCOL: u8 = 1;
pub const OLDEST_PROTOCOL: u8 = 1;

pub const CLOSE_PROTOCOL: u16 = 4001;

pub fn version_refusal(version: u8) -> Option<String> {
    if version > PROTOCOL {
        Some(format!(
            "the server speaks a newer Collaborate protocol ({version}, this Studio {PROTOCOL}): update Asterune Studio"
        ))
    } else if version < OLDEST_PROTOCOL {
        Some(format!(
            "the server speaks an older Collaborate protocol ({version}, this Studio {OLDEST_PROTOCOL} to {PROTOCOL}): update the server"
        ))
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formats {
    pub scene: u32,
    pub region: u32,
    pub cell: u32,
    pub sdk: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u8,
    pub studio_version: String,
    pub formats: Formats,
    pub token: String,
    pub project: String,
    pub workspace: String,
    pub have_seq: u64,
    pub replica: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub seq: u64,
    pub you: Participant,
    pub participants: Vec<Participant>,
    pub presence: Vec<(u64, Vec<PresenceField>)>,
    pub rules: Rules,
    pub acked: u64,
    pub snapshot: bool,
    pub chat_unread: u32,
    pub server_name: String,
    pub clashes: Vec<Clash>,
    pub agents: Vec<AgentName>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentName {
    pub account: u64,
    pub number: u32,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Unauthorized,
    Forbidden,
    Mismatch,
    UnknownWorkspace,
    Protocol,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HistoryQuery {
    Timeline {
        before: Option<u64>,
        limit: u32,
        account: Option<u64>,
        record: Option<RecordId>,
    },
    Blame {
        id: RecordId,
    },
    Entry {
        seq: u64,
    },
    Versions,
    SaveVersion {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Burst {
    pub author: Author,
    pub first_seq: u64,
    pub last_seq: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub labels: Vec<(String, u32)>,
    pub records: Vec<RecordId>,
    pub files: Vec<String>,
    pub ops: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub id: u64,
    pub name: String,
    pub seq: u64,
    pub author: Author,
    pub time_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HistoryResult {
    Timeline {
        bursts: Vec<Burst>,
        versions: Vec<Version>,
        older: Option<u64>,
    },
    Blame {
        id: RecordId,
        fields: Vec<(Key, Stamp)>,
    },
    Entry(LogEntry),
    Versions(Vec<Version>),
    Saved(Version),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollaborateTest {
    Started {
        test: u64,
        host: u64,
        seq: u64,
        title: String,
        replaces: Option<u64>,
    },
    Join {
        test: u64,
    },
    Joined {
        test: u64,
        peer: u64,
    },
    Leave {
        test: u64,
    },
    Left {
        test: u64,
        peer: u64,
    },
    End {
        test: u64,
    },
    Ended {
        test: u64,
        reason: String,
    },
    Frame {
        test: u64,
        peer: u64,
        data: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AdminAction {
    Lock { reason: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello(Hello),
    Submit(Batch),
    Presence(Vec<PresenceField>),
    Fetch {
        since: u64,
    },
    Hash {
        seq: u64,
        hash: crate::hash::StateHash,
    },
    Chat {
        text: String,
        links: Vec<String>,
        mentions: Vec<u64>,
        reply_to: Option<u64>,
    },
    ChatEdit {
        id: u64,
        text: String,
        links: Vec<String>,
        mentions: Vec<u64>,
    },
    ChatDelete {
        id: u64,
    },
    ChatReact {
        id: u64,
        emoji: String,
    },
    ChatHistory {
        before: Option<u64>,
        limit: u32,
    },
    ChatRead {
        through: u64,
    },
    Comment(CommentAction),
    Comments,
    Reaction(Reaction),
    History(HistoryQuery),
    Inbox,
    InboxRead {
        through: u64,
    },
    ClashesResolved(Vec<(u64, u32)>),
    CollaborateTest(CollaborateTest),
    Admin(AdminAction),
    Agent {
        number: u32,
        name: String,
        presence: Vec<PresenceField>,
    },
    AgentLeft {
        number: u32,
    },
    Ping(u64),
    Branch {
        name: String,
    },
    Branches,
    Merged {
        branch: String,
        seq: u64,
    },
    DeleteBranch {
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome(Box<Welcome>),
    Refused {
        code: Refusal,
        message: String,
    },
    Entries(Vec<LogEntry>),
    Ack {
        number: u64,
        seq: Option<u64>,
        skipped: Vec<u32>,
        clashes: Vec<Clash>,
    },
    Reject {
        number: u64,
        reason: Reject,
    },
    Joined(Participant),
    Left(u64),
    Presence(Vec<(u64, Vec<PresenceField>)>),
    Diverged {
        seq: u64,
    },
    Chat(Vec<ChatMessage>),
    Thread(Box<Thread>),
    Threads(Vec<Thread>),
    Reaction {
        participant: u64,
        reaction: Reaction,
    },
    History(HistoryResult),
    Inbox(Vec<InboxItem>),
    CollaborateTest(CollaborateTest),
    Rules(Rules),
    Notice(String),
    Error(String),
    Pong(u64),
    Branches(Vec<BranchInfo>),
    Branched(BranchInfo),
    MembersChanged,
    ChatPage {
        messages: Vec<ChatMessage>,
        more: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    pub name: String,
    pub parent: Option<String>,
    pub fork_seq: u64,
    pub seq: u64,
    pub merged_seq: u64,
    pub created_ms: u64,
    pub locked: Option<String>,
    pub people: Vec<BranchPerson>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPerson {
    pub account: u64,
    pub name: String,
    pub colour: u8,
}

pub fn valid_branch_name(name: &str) -> bool {
    let allowed = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.');
    !name.is_empty()
        && name.len() <= 60
        && name.chars().all(allowed)
        && !name.starts_with(['-', '.'])
        && !name.contains("..")
        && name != "main"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad Collaborate frame: {}", self.0)
    }
}

pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    let mut out = vec![PROTOCOL];
    bincode::serialize_into(&mut out, message).expect("messages encode");
    out
}

pub fn decode<T: for<'de> Deserialize<'de>>(frame: &[u8]) -> Result<T, DecodeError> {
    let Some((&version, body)) = frame.split_first() else {
        return Err(DecodeError("empty".into()));
    };
    if !(OLDEST_PROTOCOL..=PROTOCOL).contains(&version) {
        return Err(DecodeError(format!("protocol {version}")));
    }
    use bincode::Options;
    bincode::options()
        .with_fixint_encoding()
        .allow_trailing_bytes()
        .with_limit(64 << 20)
        .deserialize(body)
        .map_err(|error| DecodeError(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKey, Field, Record};
    use crate::op::Op;
    use crate::presence::{Anchor, Pose};
    use crate::value::Value;

    const ANA: Author = Author {
        account: 1,
        device: 2,
        agent: None,
    };

    fn hex(bytes: &[u8]) -> String {
        crate::hash::hex(bytes)
    }

    fn golden<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(
        message: T,
        expected: &str,
    ) {
        let bytes = encode(&message);
        assert_eq!(hex(&bytes), expected, "encoding of {message:?} changed");
        assert_eq!(decode::<T>(&bytes).unwrap(), message);
    }

    #[test]
    fn golden_hello() {
        golden(
            ClientMsg::Hello(Hello {
                protocol: 1,
                studio_version: "26.1".into(),
                formats: Formats {
                    scene: 1,
                    region: 2,
                    cell: 3,
                    sdk: "26.1".into(),
                },
                token: "t".into(),
                project: "p".into(),
                workspace: "main".into(),
                have_seq: 5,
                replica: 9,
                name: "Ana".into(),
            }),
            "010000000001040000000000000032362e310100000002000000030000000400000000000000\
32362e3101000000000000007401000000000000007004000000000000006d61696e0500000000000000\
09000000000000000300000000000000416e61",
        );
    }

    #[test]
    fn golden_submit() {
        golden(
            ClientMsg::Submit(Batch {
                number: 3,
                base_seq: 7,
                offline: false,
                agent: None,
                label: "Move".into(),
                ops: vec![
                    Op::set(
                        5,
                        Field::Property("Size".into()),
                        Value::parse("[1,2,3]").unwrap(),
                    ),
                    Op::Create {
                        records: vec![Record::new(6, "Part", Some(5))],
                    },
                    Op::Text {
                        doc: DocKey::Script(6),
                        update: Some(vec![1, 2]),
                    },
                ],
            }),
            "010100000003000000000000000700000000000000000004000000000000004d6f7665030000000000000003\
000000050000000000000004000000040000000000000053697a650107000000000000005b312c322c335d00\
0000000100000000000000060000000000000004000000000000005061727401050000000000000000000000\
00000000040000000000000006000000000000000102000000000000000102",
        );
    }

    #[test]
    fn golden_ack() {
        golden(
            ServerMsg::Ack {
                number: 3,
                seq: Some(9),
                skipped: vec![1],
                clashes: vec![],
            },
            "010300000003000000000000000109000000000000000100000000000000010000000000000000000000",
        );
    }

    #[test]
    fn golden_presence() {
        golden(
            ClientMsg::Presence(vec![
                crate::presence::PresenceField::Camera(Some(Pose {
                    position: [1.0, 2.0, 3.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    fov: 70.0,
                })),
                crate::presence::PresenceField::Away(false),
            ]),
            "0102000000020000000000000001000000010000803f00000040000040400000000000000000000000000000\
803f00008c420a00000000",
        );
    }

    #[test]
    fn golden_comment() {
        golden(
            ClientMsg::Comment(CommentAction::Start {
                anchor: Anchor::Instance {
                    id: 4,
                    offset: None,
                },
                text: "fix".into(),
                mentions: vec![2],
            }),
            "010b000000000000000000000004000000000000000003000000000000006669780100000000000000020000\
0000000000",
        );
    }

    #[test]
    fn golden_entries() {
        golden(
            ServerMsg::Entries(vec![LogEntry {
                seq: 1,
                author: ANA,
                time_ms: 2,
                label: "x".into(),
                batch: 3,
                ops: vec![Op::Delete { id: 4 }],
            }]),
            "0102000000010000000000000001000000000000000100000000000000020000000000000000020000000000\
000001000000000000007803000000000000000100000000000000010000000400000000000000",
        );
    }

    #[test]
    fn golden_branches() {
        golden(
            ServerMsg::Branches(vec![BranchInfo {
                name: "lighting".into(),
                parent: Some("main".into()),
                fork_seq: 4,
                seq: 6,
                merged_seq: 0,
                created_ms: 7,
                locked: Some("freeze".into()),
                people: vec![BranchPerson {
                    account: 1,
                    name: "Ana".into(),
                    colour: 2,
                }],
            }]),
            "0114000000010000000000000008000000000000006c69676874696e67010400000000000000\
6d61696e04000000000000000600000000000000000000000000000007000000000000000106000000000000006672\
65657a65010000000000000001000000000000000300000000000000416e6102",
        );
    }

    #[test]
    fn golden_delete_branch() {
        golden(
            ClientMsg::DeleteBranch {
                name: "lighting".into(),
            },
            "011a00000008000000000000006c69676874696e67",
        );
    }

    #[test]
    fn golden_members_changed() {
        golden(ServerMsg::MembersChanged, "0116000000");
    }

    #[test]
    fn branch_names_are_safe_path_segments() {
        for good in ["lighting", "barn-v2", "fix_1.2"] {
            assert!(valid_branch_name(good), "{good}");
        }
        for bad in [
            "",
            "main",
            "-x",
            ".x",
            "a/b",
            "a..b",
            "a b",
            "a~1",
            "a:b",
            &"x".repeat(61),
        ] {
            assert!(!valid_branch_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn version_error_identifies_outdated_peer() {
        assert_eq!(version_refusal(PROTOCOL), None);
        assert!(
            version_refusal(PROTOCOL + 1)
                .unwrap()
                .ends_with("update Asterune Studio")
        );
        assert!(version_refusal(0).unwrap().ends_with("update the server"));
    }

    #[test]
    fn decode_rejects_future_protocol() {
        let mut bytes = encode(&ClientMsg::Ping(1));
        bytes[0] = PROTOCOL + 1;
        assert!(decode::<ClientMsg>(&bytes).is_err());
    }

    #[test]
    fn decode_rejects_garbage_without_panicking() {
        assert!(decode::<ServerMsg>(&[PROTOCOL, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(decode::<ServerMsg>(&[]).is_err());
    }
}
