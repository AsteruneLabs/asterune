//! ```text
//! u32 LE header length | u32 LE body length | header (JSON) | body
//! ```
//!
//! JSON keeps the protocol readable from any language an iOS or Android shell
//! is written in; bodies keep big files out of it. Only the handshake crosses
//! the network like this: from `accepted` on, frames travel in the encrypted
//! records of [`crate::sealed`].

use std::collections::BTreeMap;
use std::io::{Read, Write};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const MAGIC: &[u8; 8] = b"ASTBRDG\x02";

pub const PROTOCOL: u32 = 2;

pub const DEFAULT_PORT: u16 = 47460;

pub const BEACON_PORT: u16 = 47461;

pub const MAX_HEADER: usize = 1 << 20;
pub const MAX_BODY: usize = 1 << 30;

pub const HANDSHAKE_HEADER: usize = 16 << 10;
pub const HANDSHAKE_BODY: usize = 0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Bridge,
    Run { run: String },
}

/// Device metadata. Only the ID and name are required outside the Devices pane.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "astra", derive(asterune_luau_contract::AstraType))]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceInfo {
    /// Stable per install; what a pairing is filed under.
    pub id: String,
    /// "Pixel 9", or what the owner named the phone.
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    /// "android" or "ios".
    pub platform: String,
    /// "Android 17".
    pub os: String,
    pub api_level: u32,
    pub abi: String,
    pub app_version: String,
    pub engine_version: String,
    pub screen_width: u32,
    pub screen_height: u32,
    /// Pixels per density-independent pixel.
    pub density: f32,
    pub memory_mb: u64,
    /// True for emulators and simulators.
    pub emulator: bool,
}

/// A device's health, sent every couple of seconds by the Bridge (battery,
/// heat) and by a running game (frame rate, memory).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "astra", derive(asterune_luau_contract::AstraType))]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_ms: Option<f32>,
    /// The game process's resident memory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<f32>,
    /// 0–100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charging: Option<bool>,
    /// "none", "light", "moderate", "severe", "critical", "emergency", "shutdown".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thermal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Width and height.
    pub resolution: Option<[u32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunPlan {
    pub run: String,
    pub token: String,
    pub name: String,
    pub game: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
    pub env: BTreeMap<String, String>,
    pub files: Vec<RunFile>,
    pub orientation: String,
    pub keep_data: bool,
    pub untrusted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stream {
    Out,
    Err,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub stream: Stream,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Message {
    Hello {
        protocol: u32,
        role: Role,
        device: DeviceInfo,
    },
    Welcome {
        protocol: u32,
        studio_id: String,
        studio_name: String,
        project: String,
        nonce: String,
        key: String,
        paired: bool,
    },
    PairStart {
        spake: String,
    },
    PairReply {
        spake: String,
        confirm: String,
    },
    PairConfirm {
        confirm: String,
    },
    Auth {
        device_nonce: String,
        key: String,
        proof: String,
    },
    Accepted {
        proof: String,
    },
    Refused {
        reason: String,
    },

    RunOffer {
        plan: RunPlan,
    },
    RunNeed {
        run: String,
        missing: Vec<String>,
    },
    Blob {
        sha256: String,
    },
    RunStart {
        run: String,
    },
    RunState {
        run: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<f32>,
    },
    Stop {
        run: String,
    },
    Unpair,

    Lines {
        lines: Vec<Line>,
    },
    Control {
        line: String,
    },
    Screenshot {
        id: u64,
    },
    ScreenshotTaken {
        id: u64,
        width: u32,
        height: u32,
    },
    Ended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    Stats {
        stats: Stats,
    },
    Ping {
        at: u64,
    },
    Pong {
        at: u64,
    },
}

impl Message {
    pub fn name(&self) -> &'static str {
        match self {
            Message::Hello { .. } => "hello",
            Message::Welcome { .. } => "welcome",
            Message::PairStart { .. } => "pairStart",
            Message::PairReply { .. } => "pairReply",
            Message::PairConfirm { .. } => "pairConfirm",
            Message::Auth { .. } => "auth",
            Message::Accepted { .. } => "accepted",
            Message::Refused { .. } => "refused",
            Message::RunOffer { .. } => "runOffer",
            Message::RunNeed { .. } => "runNeed",
            Message::Blob { .. } => "blob",
            Message::RunStart { .. } => "runStart",
            Message::RunState { .. } => "runState",
            Message::Stop { .. } => "stop",
            Message::Unpair => "unpair",
            Message::Lines { .. } => "lines",
            Message::Control { .. } => "control",
            Message::Screenshot { .. } => "screenshot",
            Message::ScreenshotTaken { .. } => "screenshotTaken",
            Message::Ended { .. } => "ended",
            Message::Stats { .. } => "stats",
            Message::Ping { .. } => "ping",
            Message::Pong { .. } => "pong",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub message: Message,
    pub body: Vec<u8>,
}

impl Frame {
    pub fn new(message: Message) -> Self {
        Self {
            message,
            body: Vec::new(),
        }
    }
}

pub fn write_magic(stream: &mut impl Write) -> Result<()> {
    stream.write_all(MAGIC)?;
    stream.flush()?;
    Ok(())
}

pub fn read_magic(stream: &mut impl Read) -> Result<()> {
    let mut magic = [0u8; 8];
    stream
        .read_exact(&mut magic)
        .context("the peer closed before saying who it is")?;
    if magic[..7] != MAGIC[..7] {
        bail!("the peer is not an Asterune Bridge endpoint");
    }
    if magic[7] != MAGIC[7] {
        bail!(
            "the peer speaks Bridge wire {} and this speaks {}: update the older one",
            magic[7],
            MAGIC[7]
        );
    }
    Ok(())
}

pub fn write_frame(stream: &mut impl Write, message: &Message, body: &[u8]) -> Result<()> {
    let header = serde_json::to_vec(message).expect("messages are plain JSON");
    if header.len() > MAX_HEADER || body.len() > MAX_BODY {
        bail!("a {} frame is too large to send", message.name());
    }
    let mut head = [0u8; 8];
    head[..4].copy_from_slice(&(header.len() as u32).to_le_bytes());
    head[4..].copy_from_slice(&(body.len() as u32).to_le_bytes());
    stream.write_all(&head)?;
    stream.write_all(&header)?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

pub fn read_frame(stream: &mut impl Read) -> Result<Option<Frame>> {
    read_frame_within(stream, MAX_HEADER, MAX_BODY)
}

pub fn read_frame_within(
    stream: &mut impl Read,
    max_header: usize,
    max_body: usize,
) -> Result<Option<Frame>> {
    let mut head = [0u8; 8];
    let mut filled = 0;
    while filled < head.len() {
        match stream.read(&mut head[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => bail!("the peer closed in the middle of a frame"),
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    let header_len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    let body_len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    if header_len > max_header || body_len > max_body {
        bail!("the peer sent a frame too large to read ({header_len} + {body_len} bytes)");
    }
    let mut header = vec![0u8; header_len];
    stream.read_exact(&mut header)?;
    let mut body = vec![0u8; body_len];
    stream.read_exact(&mut body)?;
    let message = serde_json::from_slice(&header).with_context(|| {
        format!(
            "the peer sent a header this end does not understand: {}",
            String::from_utf8_lossy(&header[..header.len().min(200)])
        )
    })?;
    Ok(Some(Frame { message, body }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_with_and_without_bodies() {
        let mut wire = Vec::new();
        write_magic(&mut wire).unwrap();
        let hello = Message::Hello {
            protocol: PROTOCOL,
            role: Role::Run { run: "r7".into() },
            device: DeviceInfo {
                id: "d1".into(),
                name: "Pixel".into(),
                ..DeviceInfo::default()
            },
        };
        write_frame(&mut wire, &hello, &[]).unwrap();
        write_frame(
            &mut wire,
            &Message::Blob {
                sha256: "ab".into(),
            },
            b"\x00\x01payload",
        )
        .unwrap();
        let mut reader = std::io::Cursor::new(wire);
        read_magic(&mut reader).unwrap();
        assert_eq!(read_frame(&mut reader).unwrap(), Some(Frame::new(hello)));
        let blob = read_frame(&mut reader).unwrap().unwrap();
        assert_eq!(blob.body, b"\x00\x01payload");
        assert_eq!(
            read_frame(&mut reader).unwrap(),
            None,
            "a clean close between frames"
        );
    }

    #[test]
    fn headers_are_tagged_camel_case_json() {
        let json = serde_json::to_value(Message::RunState {
            run: "r1".into(),
            state: "receiving".into(),
            detail: None,
            progress: Some(0.5),
        })
        .unwrap();
        assert_eq!(json["type"], "runState");
        assert_eq!(json["progress"], 0.5);
        assert!(json.get("detail").is_none());
        let welcome: Message = serde_json::from_str(
            r#"{"type":"welcome","protocol":2,"studioId":"s","studioName":"Studio","project":"P","nonce":"00","key":"k","paired":false}"#,
        )
        .unwrap();
        assert!(matches!(welcome, Message::Welcome { paired: false, .. }));
    }

    #[test]
    fn wire_rejects_unknown_or_newer_protocol() {
        let mut stranger = std::io::Cursor::new(b"GET / HTTP/1.1\r\n".to_vec());
        assert!(
            read_magic(&mut stranger)
                .unwrap_err()
                .to_string()
                .contains("not an Asterune")
        );
        let mut newer = std::io::Cursor::new(b"ASTBRDG\x03".to_vec());
        assert!(
            read_magic(&mut newer)
                .unwrap_err()
                .to_string()
                .contains("update the older one")
        );
    }

    #[test]
    fn handshake_frame_cannot_carry_body() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Message::Ping { at: 1 }, &[]).unwrap();
        write_frame(&mut wire, &Message::Ping { at: 2 }, b"payload").unwrap();
        let mut reader = std::io::Cursor::new(wire);
        assert!(
            read_frame_within(&mut reader, HANDSHAKE_HEADER, HANDSHAKE_BODY)
                .unwrap()
                .is_some()
        );
        assert!(
            read_frame_within(&mut reader, HANDSHAKE_HEADER, HANDSHAKE_BODY)
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
    }

    #[test]
    fn truncated_frame_returns_error() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &Message::Ping { at: 1 }, &[]).unwrap();
        wire.truncate(5);
        assert!(read_frame(&mut std::io::Cursor::new(wire)).is_err());
    }
}
