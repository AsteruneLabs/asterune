use asterune_platform::time::Instant;

use asterune_collaborate_protocol::DocKey;
use asterune_collaborate_protocol::presence::{Anchor, CommentAction, InboxKind, Reaction};
use asterune_collaborate_protocol::wire::ClientMsg;
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::StudioHost;
use crate::collaborate::social::{self, REACTION_FOR};
use crate::collaborate_contract::CollaborateWindow;
use crate::i18n::tr;

/// Thread anchor resolved in this window.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug, Default)]
pub(crate) struct Pin {
    /// `instance`, `point`, `script`, `asset`, `setting` or `version`.
    pub kind: String,
    /// This window's instance (an instance's pin) or script (a script's).
    pub instance: Option<u64>,
    /// An instance's pin: where on it, in its own space.
    pub offset: Option<Vec<f32>>,
    /// The scene a point is in.
    pub scene: Option<String>,
    /// World position, if applicable.
    pub at: Option<Vec<f32>>,
    /// A script's pin: its range as UTF-8 bytes from 0, and the line it
    /// starts on (from 1).
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub line: Option<u64>,
    /// An asset's path, a setting's document, a code file.
    pub path: Option<String>,
    /// A setting's key path.
    pub keys: Vec<String>,
    pub version: Option<u64>,
    /// "Crate", "Rules line 4", "settings.json › physics.gravity".
    pub label: String,
    /// True if the referenced instance, script or scene position is available in this window.
    pub here: bool,
}

/// Anchor for a new thread in the current window.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug, Default)]
pub(crate) struct PinAt {
    pub kind: String,
    pub instance: Option<u64>,
    pub offset: Option<Vec<f32>>,
    pub at: Option<Vec<f32>>,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub path: Option<String>,
    pub keys: Option<Vec<String>>,
    pub version: Option<u64>,
}

/// Message reference and local display name, such as `instance:4` and `Door_03`.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub subject: String,
    pub label: String,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Tally {
    pub emoji: String,
    pub count: u64,
    /// This person is one of them.
    pub mine: bool,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct CommentRow {
    pub id: u64,
    pub account: u64,
    pub name: String,
    /// `#rrggbb`.
    pub colour: String,
    /// Milliseconds since 1970.
    pub time: f64,
    pub text: String,
    pub links: Vec<Link>,
    pub edited: bool,
    pub mine: bool,
    pub reactions: Vec<Tally>,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct ThreadRow {
    pub id: u64,
    pub pin: Pin,
    pub resolved: bool,
    /// The referenced item was deleted. Restoring it restores the reference.
    pub orphaned: bool,
    /// Started by this person.
    pub mine: bool,
    /// Someone named this person in it.
    #[serde(rename = "mentionsMe")]
    pub mentions_me: bool,
    pub comments: Vec<CommentRow>,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct ChatRow {
    pub id: u64,
    pub account: u64,
    pub name: String,
    pub colour: String,
    pub time: f64,
    /// Markdown; empty once deleted.
    pub text: String,
    pub links: Vec<Link>,
    pub mine: bool,
    #[serde(rename = "mentionsMe")]
    pub mentions_me: bool,
    /// The message it answers.
    #[serde(rename = "replyTo")]
    pub reply_to: Option<u64>,
    pub reactions: Vec<Tally>,
    pub edited: bool,
    pub deleted: bool,
    /// This person may delete it (theirs, or they are an admin).
    #[serde(rename = "canDelete")]
    pub can_delete: bool,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct InboxRow {
    pub id: u64,
    /// `mention`, `reply` or `collaborateTest`.
    pub kind: String,
    /// Target identifier such as `chat:12` or `comment:4`.
    pub subject: String,
    pub text: String,
    pub time: f64,
    pub read: bool,
}

/// A reaction showing now: whose, what, where (a world point).
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Burst {
    pub participant: u64,
    pub name: String,
    pub colour: String,
    pub emoji: String,
    pub at: Option<Vec<f32>>,
    /// Seconds since it was sent.
    pub age: f32,
}

/// Someone who can be @mentioned.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Member {
    pub account: u64,
    pub name: String,
    pub initials: String,
    pub colour: String,
    /// In this workspace now.
    pub here: bool,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct Social {
    /// This person's account (none outside a live project).
    pub me: Option<u64>,
    /// Oldest first.
    pub chat: Vec<ChatRow>,
    pub unread: u64,
    /// Older messages can be asked for.
    pub more: bool,
    pub threads: Vec<ThreadRow>,
    /// Newest first.
    pub inbox: Vec<InboxRow>,
    pub reactions: Vec<Burst>,
    pub members: Vec<Member>,
    /// Server messages in chronological order. Use the cumulative `notices` count to avoid
    /// duplicate notifications.
    pub notices: Vec<String>,
    #[serde(rename = "noticeCount")]
    pub notice_count: u64,
}

/// A change to comments.
#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct CommentRequest {
    pub action: String,
    pub thread: Option<u64>,
    pub comment: Option<u64>,
    pub text: Option<String>,
    pub emoji: Option<String>,
    pub resolved: Option<bool>,
    pub pin: Option<PinAt>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Said {
    pub text: String,
    /// The message it answers.
    #[serde(rename = "replyTo")]
    pub reply_to: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct ChatChange {
    pub id: u64,
    pub action: String,
    pub text: Option<String>,
    pub emoji: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct ReactAt {
    pub emoji: String,
    pub at: Option<Vec<f32>>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Through {
    pub through: u64,
}

fn failed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("failed", problem.into())
}

fn malformed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("malformed", problem.into())
}

pub(crate) static COLLABORATE_SOCIAL: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaborateSocial",
    doc: "Manages project chat, pinned comment threads, reactions and inbox notifications.",
    source: "crates/studio/src/host/collaborate_social.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaborateSocial.state" => "state", "The chat, threads, inbox and reactions, in this window's terms.", () => Social,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.collaborate_social()), HostFailure::malformed),
        operation!("collaborateSocial.say" => "say", "Sends a chat message in Markdown, maybe answering one (@names and subject links in it are found).", Said => Nothing,
            |host: &StudioHost, request: Said| host.collaborate_say(request.text, request.reply_to).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateSocial.chat" => "chat", "Edits or deletes a chat message, or reacts to one.", ChatChange => Nothing,
            |host: &StudioHost, request: ChatChange| host.collaborate_chat_change(request).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateSocial.older" => "older", "Requests earlier chat messages.", () => Nothing,
            |host: &StudioHost, (): ()| host.collaborate_older().map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateSocial.read" => "read", "Everything in the chat counts as read.", () => Nothing,
            |host: &StudioHost, (): ()| { host.collaborate_read(); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("collaborateSocial.comment" => "comment", "Starts a thread, replies, edits, deletes, resolves or reacts.", CommentRequest => Nothing,
            |host: &StudioHost, request: CommentRequest| host.collaborate_comment(request).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateSocial.react" => "react", "A reaction burst at a world point (or none).", ReactAt => Nothing,
            |host: &StudioHost, request: ReactAt| host.collaborate_react(request.emoji, request.at).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateSocial.inboxRead" => "inboxRead", "Inbox items up to this one count as read.", Through => Nothing,
            |host: &StudioHost, request: Through| { host.collaborate_inbox_read(request.through); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaborateSocialChanged",
        client: "onChanged",
        doc: "The chat, threads, inbox or reactions changed: ask with `state`.",
        payload: shape_of::<Nothing>,
    }],
};

fn tallies(reactions: &[asterune_collaborate_protocol::presence::Reacted], me: u64) -> Vec<Tally> {
    reactions
        .iter()
        .filter(|reaction| !reaction.accounts.is_empty())
        .map(|reaction| Tally {
            emoji: reaction.emoji.clone(),
            count: reaction.accounts.len() as u64,
            mine: reaction.accounts.contains(&me),
        })
        .collect()
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn vec3(values: &[f32]) -> Option<Vec3> {
    (values.len() == 3).then(|| Vec3::from_slice(values))
}

fn rewrite(text: &str, from: &str, to: &str, map: impl Fn(u64) -> Option<u64>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let starts_word = at == 0
            || !rest[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        out.push_str(&rest[..at]);
        let after = &rest[at + from.len()..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        match after[..digits]
            .parse::<u64>()
            .ok()
            .filter(|_| starts_word)
            .and_then(&map)
        {
            Some(mapped) => {
                out.push_str(to);
                out.push_str(&mapped.to_string());
            }
            None => {
                out.push_str(from);
                out.push_str(&after[..digits]);
            }
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

fn line_of(text: &str, byte: u32) -> u64 {
    let end = (byte as usize).min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|b| **b == b'\n')
        .count() as u64
        + 1
}

impl StudioHost {
    fn collaborate_colour_of(&self, account: u64) -> String {
        let collaborate = self.collaborate.borrow();
        let found = collaborate.live.as_ref().and_then(|live| {
            live.participants()
                .iter()
                .find(|who| who.author.account == account && who.with.is_none())
                .map(|who| who.rgb())
        });
        hex(found.unwrap_or_else(|| {
            asterune_collaborate_protocol::presence::colour((account % 12) as u8, 0.0)
        }))
    }

    fn collaborate_links(&self, text: &str, threads: &[ThreadRow]) -> Vec<Link> {
        social::links(text)
            .into_iter()
            .map(|subject| {
                let label = self.collaborate_link_label(&subject, threads);
                Link { subject, label }
            })
            .collect()
    }

    fn collaborate_link_label(&self, subject: &str, threads: &[ThreadRow]) -> String {
        let (scheme, rest) = subject.split_once(':').unwrap_or((subject, ""));
        let number = rest.parse::<u64>().ok();
        let named = |id: u64| -> Option<String> {
            let project = self.project.borrow();
            let record = project.document().collaborate_record_of(id)?;
            let collaborate = self.collaborate.borrow();
            let live = collaborate.live.as_ref()?;
            live.view().record(record).map(|record| record.name())
        };
        match (scheme, number) {
            ("instance" | "script", Some(id)) => {
                named(id).unwrap_or_else(|| tr!("collaborate.social.link_gone"))
            }
            ("comment", Some(id)) => threads.iter().find(|thread| thread.id == id).map_or_else(
                || tr!("collaborate.social.link_comment"),
                |thread| {
                    tr!(
                        "collaborate.social.link_comment_on",
                        name = thread.pin.label.as_str()
                    )
                },
            ),
            ("change", Some(seq)) => tr!("collaborate.social.link_change", seq = seq),
            ("version", Some(seq)) => tr!("collaborate.social.link_version", seq = seq),
            _ => subject.to_owned(),
        }
    }

    fn collaborate_pin(&self, anchor: &Anchor) -> Pin {
        let project = self.project.borrow();
        let document = project.document();
        let here_scene = project.scene_key().map(str::to_owned);
        let collaborate = self.collaborate.borrow();
        let Some(live) = collaborate.live.as_ref() else {
            return Pin::default();
        };
        let view = live.view();
        match anchor {
            Anchor::Instance { id, offset } => {
                let instance = document.collaborate_instance_of(*id);
                let at = instance.and_then(|instance| {
                    let pose = document.arena().world_pose(instance)?;
                    let local = offset.map(Vec3::from).unwrap_or(Vec3::ZERO);
                    Some((pose.position + pose.rotation * local).to_array().to_vec())
                });
                Pin {
                    kind: "instance".into(),
                    instance,
                    offset: offset.map(|offset| offset.to_vec()),
                    at,
                    label: view
                        .record(*id)
                        .map_or_else(|| "?".into(), |record| record.name()),
                    here: instance.is_some(),
                    ..Pin::default()
                }
            }
            Anchor::Point { scene, at } => Pin {
                kind: "point".into(),
                here: Some(scene) == here_scene.as_ref(),
                scene: Some(scene.clone()),
                at: Some(at.to_vec()),
                label: scene.clone(),
                ..Pin::default()
            },
            Anchor::Text { doc, start, end } => {
                let text = view.text(doc);
                let from = text.and_then(|text| text.resolve(start));
                let to = text.and_then(|text| text.resolve(end));
                let line = text
                    .zip(from)
                    .map(|(text, from)| line_of(&text.text(), from));
                let (instance, name, path) = match doc {
                    DocKey::Script(record) => (
                        document.collaborate_instance_of(*record),
                        view.record(*record)
                            .map_or_else(|| "?".into(), |record| record.name()),
                        None,
                    ),
                    DocKey::File(path) => {
                        let root = project.root().to_path_buf();
                        let id = self
                            .code
                            .borrow_mut()
                            .files
                            .as_mut()
                            .and_then(|files| files.locate(&root.join(path)));
                        (id, path.clone(), Some(path.clone()))
                    }
                };
                Pin {
                    kind: "script".into(),
                    here: instance.is_some(),
                    instance,
                    from: from.map(u64::from),
                    to: to.map(u64::from),
                    line,
                    label: match line {
                        Some(line) => format!("{name}:{line}"),
                        None => name,
                    },
                    path,
                    ..Pin::default()
                }
            }
            Anchor::Asset(path) => Pin {
                kind: "asset".into(),
                path: Some(path.clone()),
                label: path.clone(),
                here: true,
                ..Pin::default()
            },
            Anchor::Setting { doc, path } => Pin {
                kind: "setting".into(),
                path: Some(doc.clone()),
                keys: path.clone(),
                label: format!("{doc} › {}", path.join(".")),
                here: true,
                ..Pin::default()
            },
            Anchor::Version(version) => Pin {
                kind: "version".into(),
                version: Some(*version),
                label: format!("#{version}"),
                here: true,
                ..Pin::default()
            },
        }
    }

    fn collaborate_anchor(&self, pin: PinAt) -> Result<Anchor, HostFailure> {
        let missing = |what: &str| malformed(format!("A pinned comment requires {what}"));
        Ok(match pin.kind.as_str() {
            "instance" => {
                let instance = pin.instance.ok_or_else(|| missing("an instance"))?;
                let project = self.project.borrow();
                let document = project.document();
                let id = document
                    .collaborate_record_of(instance)
                    .ok_or_else(|| failed("This item is outside the shared project"))?;
                let offset = pin.offset.as_deref().and_then(vec3).map(|at| at.to_array());
                Anchor::Instance { id, offset }
            }
            "point" => {
                let at = pin
                    .at
                    .as_deref()
                    .and_then(vec3)
                    .ok_or_else(|| missing("a point"))?;
                let scene = self
                    .project
                    .borrow()
                    .scene_key()
                    .map(str::to_owned)
                    .unwrap_or_default();
                Anchor::Point {
                    scene,
                    at: at.to_array(),
                }
            }
            "script" => {
                let script = pin.instance.ok_or_else(|| missing("a script"))?;
                let doc = self
                    .collaborate_script_key(script)
                    .ok_or_else(|| failed("This script is outside the shared project"))?;
                let mut collaborate = self.collaborate.borrow_mut();
                let live = collaborate
                    .live
                    .as_mut()
                    .ok_or_else(|| failed("This project has no active collaboration session"))?;
                let text = live.text(&doc);
                let byte = |value: Option<u64>| {
                    u32::try_from(value.unwrap_or(0))
                        .unwrap_or(u32::MAX)
                        .min(text.len())
                };
                let (from, to) = (byte(pin.from), byte(pin.to.or(pin.from)));
                let start = text
                    .anchor(from, false)
                    .ok_or_else(|| missing("a position in the script"))?;
                let end = text
                    .anchor(to, true)
                    .ok_or_else(|| missing("a position in the script"))?;
                Anchor::Text { doc, start, end }
            }
            "asset" => Anchor::Asset(pin.path.ok_or_else(|| missing("a path"))?),
            "setting" => Anchor::Setting {
                doc: pin.path.ok_or_else(|| missing("a settings file"))?,
                path: pin.keys.unwrap_or_default(),
            },
            "version" => Anchor::Version(pin.version.ok_or_else(|| missing("a version"))?),
            other => return Err(malformed(format!("Unknown comment pin type: {other}"))),
        })
    }

    fn collaborate_outward(&self, text: &str) -> String {
        let project = self.project.borrow();
        let document = project.document();
        rewrite(text, "instance:", "record:", |id| {
            document.collaborate_record_of(id)
        })
    }

    fn collaborate_inward(&self, text: &str) -> String {
        let project = self.project.borrow();
        let document = project.document();
        rewrite(text, "record:", "instance:", |record| {
            document.collaborate_instance_of(record)
        })
    }

    pub(super) fn collaborate_social(&self) -> Social {
        let (server, admin) = {
            let collaborate = self.collaborate.borrow();
            let Some(live) = collaborate.live.as_ref() else {
                return Social::default();
            };
            let admin = live
                .me()
                .is_some_and(|me| me.role == asterune_collaborate_protocol::Role::Admin);
            (live.link.server.clone(), admin)
        };
        let accounts: Vec<(u64, String, u8)> = {
            let hub = self.collaborate_hub();
            let mut hub = hub.borrow_mut();
            match hub.members.get(&server) {
                Some(members) => members
                    .iter()
                    .map(|member| (member.account as u64, member.name.clone(), member.colour))
                    .collect(),
                None => {
                    let _ = hub.fetch_members(&server);
                    Vec::new()
                }
            }
        };
        let (me, snapshot, participants) = {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = collaborate.live.as_mut() else {
                return Social::default();
            };
            live.social.expire(Instant::now());
            let me = live.me().map(|me| me.author.account);
            let social = &live.social;
            let participants: Vec<(u64, u64, String, [u8; 3])> = live
                .participants()
                .iter()
                .map(|who| (who.id, who.author.account, who.name.clone(), who.rgb()))
                .collect();
            let snapshot = (
                social.chat.clone(),
                me.map_or(0, |me| social.unread(me) as u64),
                social.more,
                social.threads.values().cloned().collect::<Vec<_>>(),
                social.inbox.clone(),
                social.reactions.clone(),
                social.notices.clone(),
            );
            (me, snapshot, participants)
        };
        let (chat, unread, more, threads, inbox, reactions, notices) = snapshot;
        let me_account = me.unwrap_or(u64::MAX);
        let mut members: Vec<Member> = Vec::new();
        let here = |account: u64| participants.iter().any(|(_, who, ..)| *who == account);
        let mut know = |account: u64, name: &str, colour: String| {
            if account != me_account && !members.iter().any(|member| member.account == account) {
                members.push(Member {
                    account,
                    name: name.to_owned(),
                    initials: asterune_collaborate_protocol::presence::initials(name),
                    colour,
                    here: here(account),
                });
            }
        };
        for (_, account, name, rgb) in &participants {
            know(*account, name, hex(*rgb));
        }
        for (account, name, colour) in &accounts {
            know(
                *account,
                name,
                hex(asterune_collaborate_protocol::presence::colour(
                    *colour, 0.0,
                )),
            );
        }
        for message in &chat {
            know(
                message.author.account,
                &message.name,
                self.collaborate_colour_of(message.author.account),
            );
        }
        for thread in &threads {
            for comment in &thread.comments {
                know(
                    comment.author.account,
                    &comment.name,
                    self.collaborate_colour_of(comment.author.account),
                );
            }
        }
        let threads: Vec<ThreadRow> = threads
            .iter()
            .map(|thread| ThreadRow {
                id: thread.id,
                pin: self.collaborate_pin(&thread.anchor),
                resolved: thread.resolved,
                orphaned: thread.orphaned,
                mine: thread
                    .starter()
                    .is_some_and(|first| first.author.account == me_account),
                mentions_me: thread
                    .comments
                    .iter()
                    .any(|comment| comment.mentions.contains(&me_account)),
                comments: thread
                    .comments
                    .iter()
                    .map(|comment| CommentRow {
                        id: comment.id,
                        account: comment.author.account,
                        name: comment.name.clone(),
                        colour: self.collaborate_colour_of(comment.author.account),
                        time: comment.time_ms as f64,
                        text: self.collaborate_inward(&comment.text),
                        links: Vec::new(),
                        edited: comment.edited,
                        mine: comment.author.account == me_account,
                        reactions: tallies(&comment.reactions, me_account),
                    })
                    .collect(),
            })
            .collect();
        let labelled: Vec<Vec<Vec<Link>>> = threads
            .iter()
            .map(|thread| {
                thread
                    .comments
                    .iter()
                    .map(|comment| self.collaborate_links(&comment.text, &threads))
                    .collect()
            })
            .collect();
        let mut threads = threads;
        for (thread, links) in threads.iter_mut().zip(labelled) {
            for (comment, links) in thread.comments.iter_mut().zip(links) {
                comment.links = links;
            }
        }
        let chat = chat
            .iter()
            .map(|message| ChatRow {
                id: message.id,
                account: message.author.account,
                name: message.name.clone(),
                colour: self.collaborate_colour_of(message.author.account),
                time: message.time_ms as f64,
                text: self.collaborate_inward(&message.text),
                links: self.collaborate_links(&self.collaborate_inward(&message.text), &threads),
                mine: message.author.account == me_account,
                mentions_me: message.mentions.contains(&me_account),
                reply_to: message.reply_to,
                reactions: tallies(&message.reactions, me_account),
                edited: message.edited,
                deleted: message.deleted,
                can_delete: !message.deleted && (admin || message.author.account == me_account),
            })
            .collect();
        let inbox = inbox
            .iter()
            .map(|item| InboxRow {
                id: item.id,
                kind: match item.kind {
                    InboxKind::Mention => "mention",
                    InboxKind::Reply => "reply",
                    InboxKind::CollaborateTest => "collaborateTest",
                }
                .into(),
                subject: item.subject.clone(),
                text: item.text.clone(),
                time: item.time_ms as f64,
                read: item.read,
            })
            .collect();
        let now = Instant::now();
        let reactions = reactions
            .iter()
            .filter_map(|(participant, reaction, at)| {
                let (_, _, name, rgb) = participants.iter().find(|(id, ..)| id == participant)?;
                Some(Burst {
                    participant: *participant,
                    name: name.clone(),
                    colour: hex(*rgb),
                    emoji: reaction.emoji.clone(),
                    at: reaction.at.map(|at| at.to_vec()),
                    age: now.duration_since(*at).min(REACTION_FOR).as_secs_f32(),
                })
            })
            .collect();
        let notice_count = notices.len() as u64;
        let notices = notices.iter().rev().take(20).rev().cloned().collect();
        Social {
            me,
            chat,
            unread,
            more,
            threads,
            inbox,
            reactions,
            members,
            notices,
            notice_count,
        }
    }

    fn collaborate_send_social(&self, message: ClientMsg) -> Result<(), HostFailure> {
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .ok_or_else(|| failed("this project is not shared with a team"))?;
        if live.say(message) {
            Ok(())
        } else {
            Err(failed("Reconnect to the Collaborate server and try again"))
        }
    }

    fn collaborate_outgoing(&self, text: &str) -> (String, Vec<String>, Vec<u64>) {
        let members: Vec<(u64, String)> = self
            .collaborate_social()
            .members
            .into_iter()
            .map(|member| (member.account, member.name))
            .collect();
        let mentions = social::mentions(text, &members);
        let text = self.collaborate_outward(text);
        let links = social::links(&text);
        (text, links, mentions)
    }

    pub(super) fn collaborate_say(
        &self,
        text: String,
        reply_to: Option<u64>,
    ) -> Result<(), HostFailure> {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(malformed("message cannot be empty"));
        }
        let (text, links, mentions) = self.collaborate_outgoing(&text);
        self.collaborate_send_social(ClientMsg::Chat {
            text,
            links,
            mentions,
            reply_to,
        })
    }

    pub(super) fn collaborate_chat_change(&self, request: ChatChange) -> Result<(), HostFailure> {
        let id = request.id;
        let message = match request.action.as_str() {
            "edit" => {
                let text = request.text.unwrap_or_default().trim().to_owned();
                if text.is_empty() {
                    return Err(malformed(
                        "Delete the message instead of saving an empty edit",
                    ));
                }
                let (text, links, mentions) = self.collaborate_outgoing(&text);
                ClientMsg::ChatEdit {
                    id,
                    text,
                    links,
                    mentions,
                }
            }
            "delete" => ClientMsg::ChatDelete { id },
            "react" => ClientMsg::ChatReact {
                id,
                emoji: request.emoji.ok_or_else(|| malformed("Select an emoji"))?,
            },
            other => return Err(malformed(format!("no such chat change: {other}"))),
        };
        self.collaborate_send_social(message)
    }

    pub(super) fn collaborate_older(&self) -> Result<(), HostFailure> {
        let before = {
            let collaborate = self.collaborate.borrow();
            collaborate
                .live
                .as_ref()
                .and_then(|live| live.social.oldest())
        };
        self.collaborate_send_social(ClientMsg::ChatHistory { before, limit: 100 })
    }

    pub(super) fn collaborate_read(&self) {
        let mut collaborate = self.collaborate.borrow_mut();
        if let Some(live) = collaborate.live.as_mut()
            && let Some(through) = live.social.mark_read()
        {
            live.say(ClientMsg::ChatRead { through });
        }
    }

    pub(super) fn collaborate_inbox_read(&self, through: u64) {
        let mut collaborate = self.collaborate.borrow_mut();
        if let Some(live) = collaborate.live.as_mut() {
            for item in &mut live.social.inbox {
                if item.id <= through {
                    item.read = true;
                }
            }
            live.social.revision += 1;
            live.say(ClientMsg::InboxRead { through });
        }
    }

    pub(super) fn collaborate_comment(&self, request: CommentRequest) -> Result<(), HostFailure> {
        let need = |value: Option<u64>, what: &str| {
            value.ok_or_else(|| malformed(format!("Missing {what}")))
        };
        let text = request.text.clone().unwrap_or_default();
        let members: Vec<(u64, String)> = self
            .collaborate_social()
            .members
            .into_iter()
            .map(|member| (member.account, member.name))
            .collect();
        let mentions = social::mentions(&text, &members);
        let text = self.collaborate_outward(&text);
        let action = match request.action.as_str() {
            "start" => CommentAction::Start {
                anchor: self.collaborate_anchor(request.pin.ok_or_else(|| malformed("where?"))?)?,
                text,
                mentions,
            },
            "reply" => CommentAction::Reply {
                thread: need(request.thread, "thread")?,
                text,
                mentions,
            },
            "edit" => CommentAction::Edit {
                thread: need(request.thread, "thread")?,
                comment: need(request.comment, "comment")?,
                text,
            },
            "delete" => CommentAction::Delete {
                thread: need(request.thread, "thread")?,
                comment: need(request.comment, "comment")?,
            },
            "resolve" => CommentAction::Resolve {
                thread: need(request.thread, "thread")?,
                resolved: request.resolved.unwrap_or(true),
            },
            "react" => CommentAction::React {
                thread: need(request.thread, "thread")?,
                comment: need(request.comment, "comment")?,
                emoji: request.emoji.ok_or_else(|| malformed("Select an emoji"))?,
            },
            other => return Err(malformed(format!("no such comment action: {other}"))),
        };
        self.collaborate_send_social(ClientMsg::Comment(action))
    }

    pub(super) fn collaborate_react(
        &self,
        emoji: String,
        at: Option<Vec<f32>>,
    ) -> Result<(), HostFailure> {
        if emoji.is_empty() || emoji.chars().count() > 8 {
            return Err(malformed("one emoji"));
        }
        let reaction = Reaction {
            emoji,
            at: at.as_deref().and_then(vec3).map(|at| at.to_array()),
        };
        self.collaborate_send_social(ClientMsg::Reaction(reaction.clone()))?;
        let mut collaborate = self.collaborate.borrow_mut();
        if let Some(live) = collaborate.live.as_mut()
            && let Some(me) = live.me().map(|me| me.id)
        {
            live.social.react(me, reaction, Instant::now());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_maps_whole_link_words() {
        let map = |id: u64| (id == 7).then_some(70);
        assert_eq!(
            rewrite(
                "see instance:7, instance:8 and xinstance:7",
                "instance:",
                "record:",
                map
            ),
            "see record:70, instance:8 and xinstance:7"
        );
        assert_eq!(
            rewrite("instance:", "instance:", "record:", map),
            "instance:"
        );
    }

    #[test]
    fn lines_count_from_one() {
        assert_eq!(line_of("a\nb\nc", 0), 1);
        assert_eq!(line_of("a\nb\nc", 2), 2);
        assert_eq!(line_of("a\nb\nc", 4), 3);
        assert_eq!(line_of("a\nb\nc", 99), 3);
    }
}
