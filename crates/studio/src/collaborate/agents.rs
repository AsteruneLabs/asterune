use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeMap, HashMap};

use asterune_collaborate_protocol::perm::Rules;
use asterune_collaborate_protocol::presence::{Participant, PresenceField};
use asterune_collaborate_protocol::wire::{AgentName, ClientMsg, ServerMsg, Welcome};

pub(crate) const AGENT_IDLE: Duration = Duration::from_secs(600);

pub(crate) const ACTIVITY_SHOWN: Duration = Duration::from_secs(30);

pub(crate) fn agent_number(client: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in client.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash & 0x7fff_ffff).max(1)
}

#[derive(Debug)]
pub(crate) struct Here {
    pub name: String,
    pub last: Instant,
    pub busy: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Agents {
    pub names: HashMap<(u64, u32), String>,
    pub here: BTreeMap<u32, Here>,
    pub acting: Option<u32>,
    pub rules: Option<Rules>,
}

impl Agents {
    pub(crate) fn welcome(&mut self, welcome: &Welcome) {
        for AgentName {
            account,
            number,
            name,
        } in &welcome.agents
        {
            self.names.insert((*account, *number), name.clone());
        }
        self.learn(&welcome.participants);
        self.rules = Some(welcome.rules.clone());
        self.here.clear();
    }

    pub(crate) fn learn(&mut self, participants: &[Participant]) {
        for participant in participants {
            if let Some(number) = participant.author.agent {
                self.names.insert(
                    (participant.author.account, number),
                    participant.name.clone(),
                );
            }
        }
    }

    pub(crate) fn take(&mut self, message: &ServerMsg) {
        match message {
            ServerMsg::Joined(participant) => self.learn(std::slice::from_ref(participant)),
            ServerMsg::Rules(rules) => self.rules = Some(rules.clone()),
            _ => {}
        }
    }

    pub(crate) fn name(&self, account: u64, number: u32) -> Option<&str> {
        self.names.get(&(account, number)).map(String::as_str)
    }

    pub(crate) fn seen(
        &mut self,
        number: u32,
        name: &str,
        presence: Vec<PresenceField>,
        now: Instant,
    ) -> ClientMsg {
        self.here.insert(
            number,
            Here {
                name: name.to_owned(),
                last: now,
                busy: true,
            },
        );
        ClientMsg::Agent {
            number,
            name: name.to_owned(),
            presence,
        }
    }

    pub(crate) fn idle(&mut self, now: Instant) -> Vec<ClientMsg> {
        let mut out = Vec::new();
        self.here.retain(|number, here| {
            let quiet = now.saturating_duration_since(here.last);
            if quiet >= AGENT_IDLE {
                out.push(ClientMsg::AgentLeft { number: *number });
                return false;
            }
            if here.busy && quiet >= ACTIVITY_SHOWN {
                here.busy = false;
                out.push(ClientMsg::Agent {
                    number: *number,
                    name: here.name.clone(),
                    presence: vec![PresenceField::Activity(None)],
                });
            }
            true
        });
        out
    }

    pub(crate) fn leave_all(&mut self) -> Vec<ClientMsg> {
        std::mem::take(&mut self.here)
            .into_keys()
            .map(|number| ClientMsg::AgentLeft { number })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_numbers_are_stable_and_nonzero() {
        assert_eq!(agent_number("Claude Code"), agent_number("Claude Code"));
        assert_ne!(agent_number("Claude Code"), agent_number("Cursor"));
        assert_ne!(agent_number(""), 0);
        assert!(agent_number("Claude Code") < 0x8000_0000);
    }

    #[test]
    fn idle_agents_expire_after_activity_timeout() {
        let mut agents = Agents::default();
        let start = Instant::now();
        agents.seen(7, "Claude Code", Vec::new(), start);
        assert!(agents.idle(start + Duration::from_secs(5)).is_empty());
        let cleared = agents.idle(start + ACTIVITY_SHOWN);
        assert!(matches!(
            &cleared[..],
            [ClientMsg::Agent { number: 7, presence, .. }] if presence == &vec![PresenceField::Activity(None)]
        ));
        assert!(
            agents.idle(start + ACTIVITY_SHOWN * 2).is_empty(),
            "said once"
        );
        let left = agents.idle(start + AGENT_IDLE);
        assert!(matches!(&left[..], [ClientMsg::AgentLeft { number: 7 }]));
        assert!(agents.here.is_empty());
    }
}
