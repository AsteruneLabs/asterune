mod calls;
mod samples;
mod scopes;
mod scripts;

use std::cell::OnceCell;

use super::model::{Frame, Source};
pub(super) use calls::{CallTree, Direction};
use samples::Samples;
use scopes::ScopeTotal;
use scripts::ScriptAnalysis;

pub(super) struct Analysis<'a> {
    source: &'a Source,
    frames: Vec<&'a Frame>,
    samples: OnceCell<Samples>,
    top_down: OnceCell<CallTree>,
    bottom_up: OnceCell<CallTree>,
    scripts: OnceCell<ScriptAnalysis<'a>>,
    scopes: OnceCell<Vec<ScopeTotal<'a>>>,
}

impl<'a> Analysis<'a> {
    pub(super) fn source(&self) -> &'a Source {
        self.source
    }

    pub(super) fn frames(&self) -> &[&'a Frame] {
        &self.frames
    }

    pub(super) fn new(source: &'a Source, frames: impl Iterator<Item = &'a Frame>) -> Self {
        Self {
            source,
            frames: frames.collect(),
            samples: OnceCell::new(),
            top_down: OnceCell::new(),
            bottom_up: OnceCell::new(),
            scripts: OnceCell::new(),
            scopes: OnceCell::new(),
        }
    }

    fn samples(&self) -> &Samples {
        self.samples
            .get_or_init(|| Samples::collect(self.frames.iter().copied()))
    }

    pub(super) fn tree(&self, direction: Direction) -> &CallTree {
        let cache = match direction {
            Direction::TopDown => &self.top_down,
            Direction::BottomUp => &self.bottom_up,
        };
        cache.get_or_init(|| CallTree::from_samples(self.source, self.samples(), direction))
    }

    pub(super) fn scripts(&self) -> &ScriptAnalysis<'a> {
        self.scripts
            .get_or_init(|| scripts::analyze(self.source, &self.frames, self.samples()))
    }

    pub(super) fn scopes(&self) -> &[ScopeTotal<'a>] {
        self.scopes
            .get_or_init(|| scopes::analyze(self.source, &self.frames))
    }
}
