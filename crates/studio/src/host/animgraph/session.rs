use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use asterune_game_core::animation::Clip;
use asterune_game_core::animation::graph_eval::ClipLibrary;
use asterune_game_core::animation::rig_runtime::graph_clip_sequence;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use super::preview::Preview;

use crate::document::StudioDocument;

#[derive(Default)]
pub(in crate::host) struct GraphSession {
    pub(super) open: Option<InstanceId>,
    document_stamp: Option<(u64, u64)>,
    pub(super) preview: Option<Preview>,
    pub(super) clips: RefCell<HashMap<InstanceId, (u64, Arc<Clip>)>>,
}

pub(super) struct DocumentClips<'a> {
    pub(super) arena: &'a InstanceArena,
    pub(super) graph: InstanceId,
    pub(super) revision: u64,
    pub(super) cache: &'a RefCell<HashMap<InstanceId, (u64, Arc<Clip>)>>,
}

impl ClipLibrary for DocumentClips<'_> {
    fn clip(&self, name: &str) -> Option<Arc<Clip>> {
        let sequence = graph_clip_sequence(self.arena, self.graph, name)?;
        clip_of(self.arena, self.cache, sequence)
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

pub(super) fn clip_of(
    arena: &InstanceArena,
    cache: &RefCell<HashMap<InstanceId, (u64, Arc<Clip>)>>,
    sequence: InstanceId,
) -> Option<Arc<Clip>> {
    let revision = arena.animation_revision();
    if let Some((stamp, clip)) = cache.borrow().get(&sequence)
        && *stamp == revision
    {
        return Some(Arc::clone(clip));
    }
    let clip = Arc::new(Clip::from_arena(arena, sequence)?);
    let mut cache = cache.borrow_mut();
    if cache.len() > 128 {
        cache.clear();
    }
    cache.insert(sequence, (revision, Arc::clone(&clip)));
    Some(clip)
}

impl GraphSession {
    pub(in crate::host) fn sync_document(&mut self, document: &StudioDocument) {
        let stamp = (document.load_token(), document.revision());
        if self.document_stamp.is_some_and(|old| old.0 != stamp.0) {
            self.open = None;
            self.preview = None;
        }
        if self.document_stamp != Some(stamp) {
            self.clips.borrow_mut().clear();
            self.document_stamp = Some(stamp);
            if self
                .open
                .is_some_and(|id| !super::is_class(document.arena(), id, ClassId::AnimationGraph))
            {
                self.open = None;
            }
            if self.preview.as_ref().is_some_and(|preview| {
                document.arena().get(preview.rig).is_none()
                    || document.graph(preview.graph).is_none()
            }) {
                self.preview = None;
            }
        }
    }

    pub(in crate::host) fn previewing(&self) -> Option<InstanceId> {
        self.preview.as_ref().map(|preview| preview.rig)
    }
}
