use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeMap, VecDeque};

use asterune_collaborate_protocol::presence::{ChatMessage, InboxItem, Reaction, Thread};
use asterune_collaborate_protocol::wire::ServerMsg;

const CHAT_KEPT: usize = 500;
pub(crate) const REACTION_FOR: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct Social {
    pub chat: Vec<ChatMessage>,
    pub read_through: u64,
    pub more: bool,
    kept: usize,
    pub threads: BTreeMap<u64, Thread>,
    /// Newest first.
    pub inbox: Vec<InboxItem>,
    pub reactions: VecDeque<(u64, Reaction, Instant)>,
    pub notices: Vec<String>,
    pub revision: u64,
}

impl Social {
    pub(crate) fn take(&mut self, message: &ServerMsg, now: Instant) -> bool {
        match message {
            ServerMsg::Chat(messages) => self.keep_chat(messages, false),
            ServerMsg::ChatPage { messages, more } => {
                let oldest = messages.first().map(|message| message.id);
                if self
                    .chat
                    .first()
                    .is_none_or(|first| oldest.is_none_or(|oldest| oldest <= first.id))
                {
                    self.more = *more;
                }
                let back = self
                    .chat
                    .first()
                    .zip(oldest)
                    .is_some_and(|(first, oldest)| oldest < first.id);
                self.keep_chat(messages, back);
            }
            ServerMsg::Thread(thread) => {
                if thread.comments.is_empty() {
                    self.threads.remove(&thread.id);
                } else {
                    self.threads.insert(thread.id, (**thread).clone());
                }
            }
            ServerMsg::Threads(threads) => {
                self.threads = threads
                    .iter()
                    .filter(|thread| !thread.comments.is_empty())
                    .map(|thread| (thread.id, thread.clone()))
                    .collect();
            }
            ServerMsg::Inbox(items) => {
                for item in items {
                    match self.inbox.iter_mut().find(|kept| kept.id == item.id) {
                        Some(kept) => *kept = item.clone(),
                        None => self.inbox.push(item.clone()),
                    }
                }
                self.inbox.sort_by_key(|item| std::cmp::Reverse(item.id));
            }
            ServerMsg::Reaction {
                participant,
                reaction,
            } => self.react(*participant, reaction.clone(), now),
            ServerMsg::Notice(text) | ServerMsg::Error(text) => self.notices.push(text.clone()),
            _ => return false,
        }
        self.revision += 1;
        true
    }

    fn keep_chat(&mut self, messages: &[ChatMessage], back: bool) {
        for message in messages {
            match self.chat.binary_search_by_key(&message.id, |kept| kept.id) {
                Ok(at) => self.chat[at] = message.clone(),
                Err(at) => self.chat.insert(at, message.clone()),
            }
        }
        let kept = self.kept.max(CHAT_KEPT);
        if back {
            self.kept = kept.max(self.chat.len());
        } else if self.chat.len() > kept {
            let over = self.chat.len() - kept;
            self.chat.drain(..over);
            self.more = true;
        }
    }

    pub(crate) fn react(&mut self, participant: u64, reaction: Reaction, now: Instant) {
        self.reactions.push_back((participant, reaction, now));
        self.revision += 1;
    }

    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        let before = self.reactions.len();
        while self
            .reactions
            .front()
            .is_some_and(|(_, _, at)| now.duration_since(*at) >= REACTION_FOR)
        {
            self.reactions.pop_front();
        }
        let expired = self.reactions.len() != before;
        if expired {
            self.revision += 1;
        }
        expired
    }

    pub(crate) fn unread(&self, me: u64) -> usize {
        self.chat
            .iter()
            .filter(|message| {
                message.id > self.read_through && message.author.account != me && !message.deleted
            })
            .count()
    }

    pub(crate) fn mark_read(&mut self) -> Option<u64> {
        let newest = self.chat.last()?.id;
        if newest <= self.read_through {
            return None;
        }
        self.read_through = newest;
        self.revision += 1;
        Some(newest)
    }

    pub(crate) fn oldest(&self) -> Option<u64> {
        self.chat.first().map(|message| message.id)
    }
}

pub(crate) fn mentions(text: &str, names: &[(u64, String)]) -> Vec<u64> {
    let mut sorted: Vec<&(u64, String)> = names.iter().collect();
    sorted.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));
    let mut out = Vec::new();
    let lower = text.to_lowercase();
    for (at, _) in lower.match_indices('@') {
        let after = &lower[at + 1..];
        for (account, name) in &sorted {
            let name = name.to_lowercase();
            if after.starts_with(&name)
                && after[name.len()..]
                    .chars()
                    .next()
                    .is_none_or(|next| !next.is_alphanumeric())
            {
                if !out.contains(account) {
                    out.push(*account);
                }
                break;
            }
        }
    }
    out
}

pub(crate) const LINK_KINDS: [&str; 7] = [
    "instance:",
    "record:",
    "script:",
    "comment:",
    "change:",
    "version:",
    "asset:",
];

pub(crate) fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, _) in text.char_indices() {
        let rest = &text[at..];
        let Some(kind) = LINK_KINDS.iter().find(|kind| rest.starts_with(**kind)) else {
            continue;
        };
        if text[..at]
            .chars()
            .next_back()
            .is_some_and(|before| before.is_alphanumeric() || before == '_')
        {
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | ',' | ';' | '`' | '"'))
            .unwrap_or(rest.len());
        let word = rest[..end].trim_end_matches(['.', ':', '!', '?']);
        if word.len() > kind.len() && !out.iter().any(|kept| kept == word) {
            out.push(word.to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_collaborate_protocol::Author;
    use asterune_collaborate_protocol::presence::{Anchor, Comment, InboxKind};

    fn message(id: u64, account: u64, text: &str) -> ChatMessage {
        ChatMessage {
            id,
            author: Author {
                account,
                device: 1,
                agent: None,
            },
            name: format!("person {account}"),
            time_ms: id * 1000,
            text: text.into(),
            links: Vec::new(),
            mentions: Vec::new(),
            reply_to: None,
            reactions: Vec::new(),
            edited: false,
            deleted: false,
        }
    }

    fn thread(id: u64, comments: usize) -> Thread {
        Thread {
            id,
            anchor: Anchor::Asset("assets/a.png".into()),
            resolved: false,
            orphaned: false,
            comments: (0..comments)
                .map(|index| Comment {
                    id: index as u64,
                    author: Author {
                        account: 1,
                        device: 1,
                        agent: None,
                    },
                    name: "Ana".into(),
                    time_ms: 0,
                    text: "hi".into(),
                    mentions: Vec::new(),
                    reactions: Vec::new(),
                    edited: false,
                })
                .collect(),
        }
    }

    #[test]
    fn chat_messages_are_ordered_and_deduplicated() {
        let now = Instant::now();
        let mut social = Social::default();
        social.take(
            &ServerMsg::Chat(vec![message(5, 1, "e"), message(6, 2, "f")]),
            now,
        );
        social.take(&ServerMsg::Chat(vec![message(7, 2, "g")]), now);
        social.take(
            &ServerMsg::ChatPage {
                messages: vec![message(2, 1, "b"), message(3, 2, "c")],
                more: true,
            },
            now,
        );
        social.take(&ServerMsg::Chat(vec![message(6, 2, "f")]), now);
        let ids: Vec<u64> = social.chat.iter().map(|m| m.id).collect();
        assert_eq!(ids, [2, 3, 5, 6, 7]);
        assert!(social.more);
        social.take(
            &ServerMsg::ChatPage {
                messages: vec![message(1, 1, "a")],
                more: false,
            },
            now,
        );
        assert!(!social.more);
    }

    #[test]
    fn older_chat_pages_survive_limit() {
        let now = Instant::now();
        let mut social = Social::default();
        let newest: Vec<ChatMessage> = (1501..=2000).map(|id| message(id, 1, "x")).collect();
        social.take(&ServerMsg::Chat(newest), now);
        let older: Vec<ChatMessage> = (1401..=1500).map(|id| message(id, 1, "x")).collect();
        social.take(
            &ServerMsg::ChatPage {
                messages: older,
                more: true,
            },
            now,
        );
        assert_eq!(social.chat.first().map(|m| m.id), Some(1401));
        assert_eq!(social.chat.len(), 600);
        social.take(&ServerMsg::Chat(vec![message(2001, 2, "y")]), now);
        assert_eq!(social.chat.first().map(|m| m.id), Some(1402));
        assert_eq!(social.chat.last().map(|m| m.id), Some(2001));
    }

    #[test]
    fn first_page_reports_older_messages() {
        let now = Instant::now();
        let mut social = Social::default();
        let page: Vec<ChatMessage> = (101..=200).map(|id| message(id, 1, "x")).collect();
        social.take(
            &ServerMsg::ChatPage {
                messages: page,
                more: true,
            },
            now,
        );
        assert!(social.more);
        social.take(&ServerMsg::Chat(vec![message(201, 2, "y")]), now);
        assert!(social.more);
        social.take(
            &ServerMsg::ChatPage {
                messages: vec![message(150, 1, "x")],
                more: false,
            },
            now,
        );
        assert!(social.more);
    }

    #[test]
    fn unread_counts_others_since_last_read() {
        let now = Instant::now();
        let mut social = Social::default();
        social.take(
            &ServerMsg::Chat(vec![message(1, 1, "mine"), message(2, 2, "theirs")]),
            now,
        );
        assert_eq!(social.unread(1), 1);
        assert_eq!(social.mark_read(), Some(2));
        assert_eq!(social.unread(1), 0);
        assert_eq!(social.mark_read(), None, "nothing new");
        social.take(
            &ServerMsg::Chat(vec![message(3, 2, "more"), message(4, 3, "and")]),
            now,
        );
        assert_eq!(social.unread(1), 2);
    }

    #[test]
    fn empty_threads_are_removed() {
        let now = Instant::now();
        let mut social = Social::default();
        social.take(&ServerMsg::Threads(vec![thread(1, 2), thread(2, 1)]), now);
        assert_eq!(social.threads.len(), 2);
        social.take(&ServerMsg::Thread(Box::new(thread(2, 0))), now);
        assert_eq!(social.threads.keys().copied().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn inbox_newest_first_and_updated_in_place() {
        let now = Instant::now();
        let mut social = Social::default();
        let item = |id: u64, read: bool| InboxItem {
            id,
            time_ms: id,
            kind: InboxKind::Mention,
            subject: format!("chat:{id}"),
            text: "x".into(),
            read,
        };
        social.take(&ServerMsg::Inbox(vec![item(1, false), item(3, false)]), now);
        social.take(&ServerMsg::Inbox(vec![item(2, false), item(1, true)]), now);
        let ids: Vec<(u64, bool)> = social.inbox.iter().map(|i| (i.id, i.read)).collect();
        assert_eq!(ids, [(3, false), (2, false), (1, true)]);
    }

    #[test]
    fn reactions_pass() {
        let now = Instant::now();
        let mut social = Social::default();
        let burst = Reaction {
            emoji: "🎉".into(),
            at: None,
        };
        social.react(7, burst.clone(), now);
        social.react(8, burst, now + Duration::from_secs(2));
        assert!(!social.expire(now + Duration::from_secs(1)));
        assert!(social.expire(now + REACTION_FOR));
        assert_eq!(social.reactions.len(), 1);
    }

    #[test]
    fn mentions_match_whole_names() {
        let names = vec![
            (1, "Ana".to_owned()),
            (2, "Ana Lopez".to_owned()),
            (3, "Mia".to_owned()),
        ];
        assert_eq!(mentions("hi @ana lopez and @Mia!", &names), [2, 3]);
        assert_eq!(mentions("@Ana, look", &names), [1]);
        assert_eq!(
            mentions("@Anastasia", &names),
            Vec::<u64>::new(),
            "a longer word is not Ana"
        );
        assert_eq!(mentions("mail@mia and @mia", &names), [3]);
    }

    #[test]
    fn links_are_subject_words() {
        assert_eq!(
            links("look at instance:12, and change:40. not script: alone, nor xinstance:3"),
            ["instance:12", "change:40"]
        );
    }

    #[test]
    fn links_found_in_markdown_targets() {
        assert_eq!(
            links("[the door](instance:7) and [rules](script:9), again (instance:7)"),
            ["instance:7", "script:9"]
        );
    }

    #[test]
    fn deleted_messages_are_not_unread() {
        let now = Instant::now();
        let mut social = Social::default();
        let mut gone = message(2, 2, "");
        gone.deleted = true;
        social.take(&ServerMsg::Chat(vec![message(1, 2, "hi"), gone]), now);
        assert_eq!(social.unread(1), 1);
    }

    #[test]
    fn edited_message_replaces_copy() {
        let now = Instant::now();
        let mut social = Social::default();
        social.take(
            &ServerMsg::Chat(vec![message(1, 2, "teh"), message(2, 2, "b")]),
            now,
        );
        let mut fixed = message(1, 2, "the");
        fixed.edited = true;
        social.take(&ServerMsg::Chat(vec![fixed]), now);
        let texts: Vec<(&str, bool)> = social
            .chat
            .iter()
            .map(|m| (m.text.as_str(), m.edited))
            .collect();
        assert_eq!(texts, [("the", true), ("b", false)]);
    }
}
