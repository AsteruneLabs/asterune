use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};

use super::model::{Frame, Source};

/// Frames `from` to `to`, inclusive.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, AstraType)]
pub struct Range {
    pub from: u64,
    pub to: u64,
}

impl Range {
    pub(super) fn normalized(self) -> Self {
        Self {
            from: self.from.min(self.to),
            to: self.from.max(self.to),
        }
    }
}

pub(super) fn selected(source: &Source, range: Option<Range>) -> impl Iterator<Item = &Frame> {
    let range = range.map(Range::normalized).unwrap_or(Range {
        from: source.first_seq().unwrap_or(0),
        to: source.last_seq().unwrap_or(0),
    });
    frames(source, range)
}

pub(super) fn frames(source: &Source, range: Range) -> impl Iterator<Item = &Frame> {
    let (Some(first), Some(last)) = (source.first_seq(), source.last_seq()) else {
        return source.frames.range(0..0);
    };
    let from = range.from.max(first);
    let to = range.to.min(last);
    if from > to {
        return source.frames.range(0..0);
    }
    source
        .frames
        .range((from - first) as usize..=(to - first) as usize)
}
