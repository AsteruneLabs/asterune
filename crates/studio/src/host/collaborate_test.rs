use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;
use crate::collaborate_contract::hex;

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct TestOffer {
    pub test: u64,
    /// The host's name and colour.
    pub host: String,
    pub colour: String,
    pub title: String,
    pub seq: u64,
    /// This Studio hosts it.
    pub mine: bool,
    /// This Studio plays it.
    pub playing: bool,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct HostingView {
    /// Once the server has said.
    pub test: Option<u64>,
    pub players: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct PlayingView {
    pub test: u64,
    /// The port to start this player's client on, once it may start.
    pub port: Option<u64>,
    /// True while the client is running.
    pub started: bool,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Ending {
    pub id: u64,
    pub reason: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct TestView {
    pub offers: Vec<TestOffer>,
    pub hosting: Option<HostingView>,
    pub playing: Option<PlayingView>,
    /// Why tests this Studio was in ended, numbered (newest last).
    pub ended: Vec<Ending>,
    #[serde(rename = "canHost")]
    pub can_host: bool,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct TestId {
    pub test: u64,
}

pub(crate) static COLLABORATE_TEST: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaborateTest",
    doc: "Runs a shared network playtest through the Collaborate server relay.",
    source: "crates/studio/src/host/collaborate_test.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaborateTest.state" => "state", "Active workspace tests and the session hosted or joined locally.", () => TestView,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.collaborate_test()), HostFailure::malformed),
        operation!("collaborateTest.host" => "host", "Offers the network playtest just started (its server) to the workspace; hosting already, the next one replaces it (restart with the latest edits).", () => Nothing,
            |host: &StudioHost, (): ()| host.collaborate_test_host().map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateTest.end" => "finish", "Ends the test hosted here, and its playtest.", () => Nothing,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>({ host.collaborate_test_end(); Nothing }), HostFailure::malformed),
        operation!("collaborateTest.join" => "join", "Joins a test: `playing.port` says when this player's client may start.", TestId => Nothing,
            |host: &StudioHost, request: TestId| host.collaborate_test_join(request.test).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateTest.leave" => "leave", "Stops playing, and the playtest.", () => Nothing,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>({ host.collaborate_test_leave(); Nothing }), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaborateTestChanged",
        client: "onChanged",
        doc: "A test started, ended or changed: ask again.",
        payload: shape_of::<Nothing>,
    }],
};

fn malformed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("malformed", problem.into())
}

const ENDINGS_KEPT: usize = 8;

impl StudioHost {
    pub(super) fn collaborate_test(&self) -> TestView {
        let collaborate = self.collaborate.borrow();
        let Some(live) = collaborate.live.as_ref() else {
            return TestView::default();
        };
        let tests = &live.tests;
        let me = live.me().map(|me| me.id);
        let offers = tests
            .offers
            .values()
            .map(|offer| {
                let host = live.participants().iter().find(|who| who.id == offer.host);
                TestOffer {
                    test: offer.test,
                    host: host.map(|who| who.name.clone()).unwrap_or_default(),
                    colour: host
                        .map(|who| hex(who.rgb()))
                        .unwrap_or_else(|| "#888888".into()),
                    title: offer.title.clone(),
                    seq: offer.seq,
                    mine: Some(offer.host) == me,
                    playing: tests
                        .playing
                        .as_ref()
                        .is_some_and(|playing| playing.test == offer.test),
                }
            })
            .collect();
        let hosting = tests.hosting.as_ref().map(|hosting| HostingView {
            test: hosting.test,
            players: hosting
                .players
                .iter()
                .filter_map(|peer| live.participants().iter().find(|who| who.id == *peer))
                .map(|who| who.name.clone())
                .collect(),
        });
        let seq = live.confirmed().1;
        let playing = tests.playing.as_ref().map(|playing| PlayingView {
            test: playing.test,
            port: tests.ready(seq).map(u64::from),
            started: playing.started,
        });
        TestView {
            offers,
            hosting,
            playing,
            ended: tests
                .ended
                .iter()
                .map(|(id, reason)| Ending {
                    id: *id,
                    reason: reason.clone(),
                })
                .collect(),
            can_host: live.joined && live.read_only().is_none(),
        }
    }

    fn collaborate_test_host(&self) -> Result<(), HostFailure> {
        let title = self.project.borrow().manifest().name.clone();
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .filter(|live| live.joined)
            .ok_or_else(|| malformed("Collaborate Test needs the project live with your team"))?;
        if let Some(reason) = live.read_only() {
            return Err(malformed(reason));
        }
        live.tests.host(&title);
        Ok(())
    }

    fn collaborate_test_end(&self) {
        let message = self
            .collaborate
            .borrow_mut()
            .live
            .as_mut()
            .and_then(|live| live.tests.end());
        self.say_collaborate_test(message);
        let _ = self.playtest.borrow_mut().stop();
        self.push(json!({ "kind": "collaborateTestChanged" }));
    }

    fn collaborate_test_join(&self, test: u64) -> Result<(), HostFailure> {
        if self.collaborate_test_playtest().0 {
            return Err(malformed("Stop the local playtest first"));
        }
        let message = {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            if let Some(leaving) = live.tests.leave() {
                live.say(leaving);
            }
            live.tests.join(test).map_err(malformed)?
        };
        self.say_collaborate_test(Some(message));
        self.push(json!({ "kind": "collaborateTestChanged" }));
        Ok(())
    }

    fn collaborate_test_leave(&self) {
        let message = self
            .collaborate
            .borrow_mut()
            .live
            .as_mut()
            .and_then(|live| live.tests.leave());
        self.say_collaborate_test(message);
        let _ = self.playtest.borrow_mut().stop();
        self.push(json!({ "kind": "collaborateTestChanged" }));
    }

    fn collaborate_test_playtest(&self) -> (bool, bool, Option<std::net::SocketAddr>) {
        #[cfg(test)]
        if let Some((running, server)) = self.collaborate.borrow().playtest_forced {
            return (running, false, server);
        }
        let mut playtest = self.playtest.borrow_mut();
        let running = playtest.is_running();
        (
            running,
            playtest.building().is_some(),
            playtest.server_address(),
        )
    }

    fn say_collaborate_test(
        &self,
        message: Option<asterune_collaborate_protocol::wire::ClientMsg>,
    ) {
        if let (Some(message), Some(live)) = (message, self.collaborate.borrow_mut().live.as_mut())
        {
            live.say(message);
        }
    }

    pub(super) fn pump_collaborate_test(&self) {
        let (running, building, server) = self.collaborate_test_playtest();
        let mut changed = false;
        let mut stop = false;
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = collaborate.live.as_mut() else {
                return;
            };
            if !live.joined {
                return;
            }
            let seq = live.confirmed().1;
            let tests = &mut live.tests;
            let mut say = Vec::new();
            if let Some(hosting) = &tests.hosting {
                if !hosting.asked {
                    if let Some(server) = server.filter(|_| running) {
                        say.extend(tests.serving(server, seq));
                        changed = true;
                    }
                } else if !running && !building {
                    say.extend(tests.end());
                    changed = true;
                }
            }
            if let Some(playing) = tests.playing.as_mut() {
                if !playing.started && running && tests_ready(playing, seq) {
                    playing.started = true;
                    changed = true;
                } else if playing.started && !running && !building {
                    say.extend(tests.leave());
                    changed = true;
                }
            }
            if std::mem::take(&mut tests.stop_local) {
                stop = true;
                changed = true;
            }
            if let Some(test) = tests.rejoin.filter(|test| tests.offers.contains_key(test))
                && !running
            {
                if let Ok(message) = tests.join(test) {
                    say.push(message);
                }
                changed = true;
            }
            let ended = tests.ended.len();
            if ended > ENDINGS_KEPT {
                tests.ended.drain(..ended - ENDINGS_KEPT);
            }
            for message in say {
                live.say(message);
            }
        }
        if stop {
            let _ = self.playtest.borrow_mut().stop();
        }
        if changed {
            self.push(json!({ "kind": "collaborateTestChanged" }));
        }
    }
}

fn tests_ready(playing: &crate::collaborate::test::Playing, seq: u64) -> bool {
    playing.joined && seq >= playing.seq
}
