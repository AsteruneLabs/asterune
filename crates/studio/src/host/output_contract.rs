use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, shape_of};
use serde::{Deserialize, Serialize};

use super::StudioHost;

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Message {
    pub text: String,
    pub severity: Option<String>,
    pub source: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SourceLocation {
    pub chunk: String,
    pub line: u32,
}

pub(crate) static OUTPUT: Domain<StudioHost, HostFailure> = Domain {
    name: "Output",
    doc: "Reads Output messages and opens source locations from playtests.",
    source: "crates/studio/src/host/output_contract.rs",
    codes: &[],
    operations: &[],
    events: &[
        Event {
            wire: "output",
            client: "onMessage",
            doc: "A new message for the log.",
            payload: shape_of::<Message>,
        },
        Event {
            wire: "openSource",
            client: "onOpenSource",
            doc: "A location followed in the playtest's console.",
            payload: shape_of::<SourceLocation>,
        },
    ],
};
