use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

use asterune_collaborate_protocol::wire::{ClientMsg, CollaborateTest};
use asterune_net_relay::{HostTunnel, PlayerTunnel};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offer {
    pub test: u64,
    pub host: u64,
    pub seq: u64,
    pub title: String,
}

pub(crate) struct Hosting {
    pub test: Option<u64>,
    pub title: String,
    pub replaces: Option<u64>,
    pub asked: bool,
    pub tunnel: Option<HostTunnel>,
    pub players: BTreeSet<u64>,
}

pub(crate) struct Playing {
    pub test: u64,
    pub seq: u64,
    pub tunnel: PlayerTunnel,
    pub joined: bool,
    pub started: bool,
}

#[derive(Default)]
pub(crate) struct CollaborateTests {
    pub offers: BTreeMap<u64, Offer>,
    pub hosting: Option<Hosting>,
    pub playing: Option<Playing>,
    last_played: Option<u64>,
    pub rejoin: Option<u64>,
    pub ended: Vec<(u64, String)>,
    endings: u64,
    pub stop_local: bool,
    pub revision: u64,
}

impl CollaborateTests {
    fn changed(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn host(&mut self, title: &str) {
        let replaces = self.hosting.as_ref().and_then(|hosting| hosting.test);
        self.hosting = Some(Hosting {
            test: None,
            title: title.to_owned(),
            replaces,
            asked: false,
            tunnel: None,
            players: BTreeSet::new(),
        });
        self.changed();
    }

    pub(crate) fn serving(&mut self, server: SocketAddr, seq: u64) -> Option<ClientMsg> {
        let hosting = self.hosting.as_mut()?;
        if hosting.asked {
            return None;
        }
        hosting.asked = true;
        hosting.tunnel = Some(HostTunnel::new(server));
        Some(ClientMsg::CollaborateTest(CollaborateTest::Started {
            test: 0,
            host: 0,
            seq,
            title: hosting.title.clone(),
            replaces: hosting.replaces,
        }))
    }

    pub(crate) fn end(&mut self) -> Option<ClientMsg> {
        let hosting = self.hosting.take()?;
        self.changed();
        hosting
            .test
            .map(|test| ClientMsg::CollaborateTest(CollaborateTest::End { test }))
    }

    pub(crate) fn join(&mut self, test: u64) -> Result<ClientMsg, String> {
        let offer = self
            .offers
            .get(&test)
            .ok_or_else(|| "This Collaborate Test has ended".to_owned())?;
        let tunnel = PlayerTunnel::open()
            .map_err(|error| format!("Cannot open a local port for the playtest: {error}"))?;
        self.playing = Some(Playing {
            test,
            seq: offer.seq,
            tunnel,
            joined: false,
            started: false,
        });
        self.last_played = Some(test);
        self.rejoin = None;
        self.changed();
        Ok(ClientMsg::CollaborateTest(CollaborateTest::Join { test }))
    }

    pub(crate) fn leave(&mut self) -> Option<ClientMsg> {
        let playing = self.playing.take()?;
        self.last_played = None;
        self.changed();
        Some(ClientMsg::CollaborateTest(CollaborateTest::Leave {
            test: playing.test,
        }))
    }

    pub(crate) fn ready(&self, seq: u64) -> Option<u16> {
        let playing = self.playing.as_ref()?;
        (playing.joined && seq >= playing.seq).then(|| playing.tunnel.endpoint().port())
    }

    pub(crate) fn take(&mut self, message: CollaborateTest, me: Option<u64>) {
        match message {
            CollaborateTest::Started {
                test,
                host,
                seq,
                title,
                replaces,
            } => {
                self.offers.insert(
                    test,
                    Offer {
                        test,
                        host,
                        seq,
                        title,
                    },
                );
                if Some(host) == me
                    && let Some(hosting) = self.hosting.as_mut()
                    && hosting.asked
                    && hosting.test.is_none()
                {
                    hosting.test = Some(test);
                }
                if replaces.is_some() && replaces == self.last_played && Some(host) != me {
                    self.rejoin = Some(test);
                }
            }
            CollaborateTest::Joined { test, peer } => {
                if let Some(hosting) = self
                    .hosting
                    .as_mut()
                    .filter(|hosting| hosting.test == Some(test))
                {
                    hosting.players.insert(peer);
                } else if let Some(playing) = self
                    .playing
                    .as_mut()
                    .filter(|playing| playing.test == test && Some(peer) == me)
                {
                    playing.joined = true;
                }
            }
            CollaborateTest::Left { test, peer } => {
                if let Some(hosting) = self
                    .hosting
                    .as_mut()
                    .filter(|hosting| hosting.test == Some(test))
                {
                    hosting.players.remove(&peer);
                    if let Some(tunnel) = hosting.tunnel.as_mut() {
                        tunnel.remove(peer);
                    }
                }
            }
            CollaborateTest::Ended { test, reason } => {
                self.offers.remove(&test);
                if self
                    .playing
                    .as_ref()
                    .is_some_and(|playing| playing.test == test)
                {
                    self.playing = None;
                    self.stop_local = true;
                    self.endings += 1;
                    self.ended.push((self.endings, reason));
                }
                if self.hosting.as_ref().is_some_and(|hosting| {
                    hosting.test == Some(test) && hosting.replaces != Some(test)
                }) {
                    self.hosting = None;
                }
            }
            CollaborateTest::Frame { test, peer, data } => {
                if let Some(hosting) = self
                    .hosting
                    .as_mut()
                    .filter(|hosting| hosting.test == Some(test))
                    && let Some(tunnel) = hosting.tunnel.as_mut()
                {
                    let _ = tunnel.deliver(peer, &data);
                } else if let Some(playing) =
                    self.playing.as_ref().filter(|playing| playing.test == test)
                {
                    let _ = playing.tunnel.deliver(&data);
                }
                return;
            }
            CollaborateTest::Join { .. }
            | CollaborateTest::Leave { .. }
            | CollaborateTest::End { .. } => return,
        }
        self.changed();
    }

    pub(crate) fn outgoing(&mut self) -> Vec<ClientMsg> {
        let mut out = Vec::new();
        if let Some(hosting) = &self.hosting
            && let (Some(test), Some(tunnel)) = (hosting.test, hosting.tunnel.as_ref())
        {
            for (peer, data) in tunnel.take() {
                out.push(ClientMsg::CollaborateTest(CollaborateTest::Frame {
                    test,
                    peer,
                    data,
                }));
            }
        }
        if let Some(playing) = &self.playing {
            for data in playing.tunnel.take() {
                out.push(ClientMsg::CollaborateTest(CollaborateTest::Frame {
                    test: playing.test,
                    peer: 0,
                    data,
                }));
            }
        }
        out
    }

    pub(crate) fn disconnected(&mut self) {
        if self.playing.take().is_some() {
            self.stop_local = true;
        }
        if let Some(hosting) = self.hosting.as_mut() {
            hosting.test = None;
            hosting.asked = false;
            hosting.replaces = None;
            hosting.tunnel = None;
            hosting.players.clear();
        }
        self.offers.clear();
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(test: u64, host: u64, replaces: Option<u64>) -> CollaborateTest {
        CollaborateTest::Started {
            test,
            host,
            seq: 5,
            title: "Castle".into(),
            replaces,
        }
    }

    #[test]
    fn host_tracks_playtest_and_players() {
        let mut tests = CollaborateTests::default();
        tests.host("Castle");
        let asked = tests.serving("127.0.0.1:4000".parse().unwrap(), 5);
        assert!(matches!(
            asked,
            Some(ClientMsg::CollaborateTest(CollaborateTest::Started {
                seq: 5,
                replaces: None,
                ..
            }))
        ));
        assert!(
            tests
                .serving("127.0.0.1:4000".parse().unwrap(), 6)
                .is_none(),
            "asked once"
        );
        tests.take(started(9, 1, None), Some(1));
        assert_eq!(tests.hosting.as_ref().unwrap().test, Some(9));
        tests.take(CollaborateTest::Joined { test: 9, peer: 2 }, Some(1));
        assert_eq!(tests.hosting.as_ref().unwrap().players, BTreeSet::from([2]));
        assert!(matches!(
            tests.end(),
            Some(ClientMsg::CollaborateTest(CollaborateTest::End { test: 9 }))
        ));
    }

    #[test]
    fn player_waits_for_admission_and_sync_then_follows_restart() {
        let mut tests = CollaborateTests::default();
        tests.take(started(9, 1, None), Some(2));
        assert!(matches!(
            tests.join(9),
            Ok(ClientMsg::CollaborateTest(CollaborateTest::Join {
                test: 9
            }))
        ));
        assert_eq!(tests.ready(5), None, "not let in yet");
        tests.take(CollaborateTest::Joined { test: 9, peer: 3 }, Some(2));
        assert_eq!(tests.ready(5), None, "someone else let in");
        tests.take(CollaborateTest::Joined { test: 9, peer: 2 }, Some(2));
        assert_eq!(tests.ready(4), None, "not at the test's edits yet");
        assert!(tests.ready(5).is_some());

        tests.take(
            CollaborateTest::Ended {
                test: 9,
                reason: "the host restarted the test with the latest edits".into(),
            },
            Some(2),
        );
        assert!(tests.playing.is_none() && tests.stop_local);
        tests.take(started(10, 1, Some(9)), Some(2));
        assert_eq!(tests.rejoin, Some(10));
        assert!(tests.join(10).is_ok());
        assert_eq!(tests.rejoin, None);
    }

    #[test]
    fn restart_preserves_host_session() {
        let mut tests = CollaborateTests::default();
        tests.host("Castle");
        tests.serving("127.0.0.1:4000".parse().unwrap(), 5);
        tests.take(started(9, 1, None), Some(1));
        tests.host("Castle");
        let asked = tests.serving("127.0.0.1:4001".parse().unwrap(), 7);
        assert!(matches!(
            asked,
            Some(ClientMsg::CollaborateTest(CollaborateTest::Started {
                seq: 7,
                replaces: Some(9),
                ..
            }))
        ));
        tests.take(
            CollaborateTest::Ended {
                test: 9,
                reason: "restarted".into(),
            },
            Some(1),
        );
        assert!(tests.hosting.is_some(), "still hosting the new one");
        tests.take(started(10, 1, Some(9)), Some(1));
        assert_eq!(tests.hosting.as_ref().unwrap().test, Some(10));
        assert_eq!(tests.rejoin, None, "the host does not join its own");
    }
}
