use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use asterune_game_core::animation::{Clip, IK_DEFAULT_CHAIN, RigLayout, RigSkeleton};
use asterune_game_core::instance::{ClassId, InstanceId};

use super::is_class;

use crate::document::StudioDocument;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::host) struct Binding {
    pub sequence: Option<InstanceId>,
    pub rig: Option<InstanceId>,
}

#[derive(Default)]
pub(in crate::host) struct Session {
    document: Cell<Option<u64>>,
    binding: RefCell<Binding>,
    posed: Cell<bool>,
    stage: RefCell<BTreeMap<InstanceId, (glam::Vec3, glam::Quat)>>,
    adjusted: Cell<bool>,
    ik: Cell<bool>,
    ik_length: Cell<usize>,
    onion: Cell<usize>,
    onion_step: Cell<f32>,
    muted: RefCell<BTreeSet<String>>,
    locked: RefCell<BTreeSet<String>>,
    ghosts: RefCell<Vec<asterune_game_core::DocumentGhost>>,
    ghosts_changed: Cell<bool>,
    paths_shown: Cell<bool>,
    paths: RefCell<Vec<asterune_game_core::DocumentPath>>,
    paths_changed: Cell<bool>,
    paths_for: RefCell<(Vec<InstanceId>, f32)>,
    clip: RefCell<Option<((u64, u64, InstanceId), Arc<Clip>)>>,
    rig: RefCell<Option<((u64, u64, InstanceId), Arc<RigSkeleton>)>>,
    layout: RefCell<Option<((u64, u64, InstanceId), Arc<RigLayout>)>>,
}

pub(super) const MAX_ONION: usize = 3;
pub(super) const MAX_CHAIN: usize = 4;

impl Session {
    fn sync_document(&self, document: &StudioDocument) {
        let token = document.load_token();
        if self
            .document
            .replace(Some(token))
            .is_some_and(|old| old != token)
        {
            *self.binding.borrow_mut() = Binding::default();
            self.clear_stage();
            self.clear_ghosts();
            self.release_holds();
            self.posed.set(false);
            *self.clip.borrow_mut() = None;
            *self.rig.borrow_mut() = None;
            *self.layout.borrow_mut() = None;
        }
    }

    pub(super) fn clip(
        &self,
        document: &StudioDocument,
        sequence: InstanceId,
    ) -> Option<Arc<Clip>> {
        self.sync_document(document);
        let key = (document.load_token(), document.revision(), sequence);
        if let Some((stamp, clip)) = self.clip.borrow().as_ref()
            && *stamp == key
        {
            return Some(Arc::clone(clip));
        }
        let clip = Arc::new(Clip::from_arena(document.arena(), sequence)?);
        *self.clip.borrow_mut() = Some((key, Arc::clone(&clip)));
        Some(clip)
    }

    pub(super) fn skeleton(
        &self,
        document: &StudioDocument,
        model: InstanceId,
    ) -> Arc<RigSkeleton> {
        self.sync_document(document);
        let key = (document.load_token(), document.revision(), model);
        if let Some((stamp, rig)) = self.rig.borrow().as_ref()
            && *stamp == key
        {
            return Arc::clone(rig);
        }
        let rig = Arc::new(RigSkeleton::from_arena(document.arena(), model));
        *self.rig.borrow_mut() = Some((key, Arc::clone(&rig)));
        rig
    }

    pub(in crate::host) fn layout(
        &self,
        document: &StudioDocument,
        model: InstanceId,
    ) -> Arc<RigLayout> {
        self.sync_document(document);
        let key = (document.load_token(), document.revision(), model);
        if let Some((stamp, layout)) = self.layout.borrow().as_ref()
            && *stamp == key
        {
            return Arc::clone(layout);
        }
        let layout = Arc::new(RigLayout::from_skeleton(&self.skeleton(document, model)));
        *self.layout.borrow_mut() = Some((key, Arc::clone(&layout)));
        layout
    }

    pub(in crate::host) fn binding(&self) -> Binding {
        *self.binding.borrow()
    }

    pub(in crate::host) fn set_binding(&self, binding: Binding) {
        *self.binding.borrow_mut() = binding;
    }

    pub(in crate::host) fn posed(&self) -> bool {
        self.posed.get()
    }

    pub(in crate::host) fn set_posed(&self, posed: bool) {
        self.posed.set(posed);
    }

    pub(in crate::host) fn adjusted(&self) -> bool {
        self.adjusted.get()
    }

    pub(in crate::host) fn ik(&self) -> bool {
        self.ik.get()
    }

    pub(in crate::host) fn ik_length(&self) -> usize {
        match self.ik_length.get() {
            0 => IK_DEFAULT_CHAIN,
            length => length.min(MAX_CHAIN),
        }
    }

    pub(in crate::host) fn set_ik(&self, enabled: bool, length: Option<usize>) {
        self.ik.set(enabled);
        if let Some(length) = length {
            self.ik_length.set(length.clamp(1, MAX_CHAIN));
        }
    }

    pub(in crate::host) fn onion(&self) -> (usize, f32) {
        let step = self.onion_step.get();
        (
            self.onion.get().min(MAX_ONION),
            if step > 0.0 { step } else { 1.0 / 30.0 },
        )
    }

    pub(in crate::host) fn set_onion(&self, frames: usize, step: Option<f32>) {
        self.onion.set(frames.min(MAX_ONION));
        if let Some(step) = step.filter(|step| step.is_finite() && *step > 0.0) {
            self.onion_step.set(step);
        }
        if frames == 0 {
            self.clear_ghosts();
        }
    }

    pub(super) fn set_ghosts(&self, ghosts: Vec<asterune_game_core::DocumentGhost>) {
        *self.ghosts.borrow_mut() = ghosts;
        self.ghosts_changed.set(true);
    }

    pub(super) fn clear_ghosts(&self) {
        let mut ghosts = self.ghosts.borrow_mut();
        if !ghosts.is_empty() {
            ghosts.clear();
            self.ghosts_changed.set(true);
        }
    }

    pub(in crate::host) fn is_muted(&self, track: &str) -> bool {
        self.muted.borrow().contains(track)
    }

    pub(super) fn has_locked_tracks(&self) -> bool {
        !self.locked.borrow().is_empty()
    }

    pub(in crate::host) fn is_locked(&self, track: &str) -> bool {
        self.locked.borrow().contains(track)
    }

    pub(in crate::host) fn set_muted(&self, track: &str, on: bool) {
        hold(&self.muted, track, on);
    }

    pub(in crate::host) fn set_locked(&self, track: &str, on: bool) {
        hold(&self.locked, track, on);
    }

    pub(in crate::host) fn solo(&self, track: &str, every: &[&str]) {
        let mut muted = self.muted.borrow_mut();
        let already = !muted.contains(track)
            && every
                .iter()
                .all(|name| *name == track || muted.contains(*name));
        muted.clear();
        if !already {
            muted.extend(
                every
                    .iter()
                    .filter(|name| **name != track)
                    .map(|name| (*name).to_owned()),
            );
        }
    }

    pub(in crate::host) fn release_holds(&self) {
        self.muted.borrow_mut().clear();
        self.locked.borrow_mut().clear();
    }

    pub(super) fn unmuted(
        &self,
        mut transforms: BTreeMap<String, (glam::Vec3, glam::Quat)>,
    ) -> BTreeMap<String, (glam::Vec3, glam::Quat)> {
        if self.muted.borrow().is_empty() {
            return transforms;
        }
        let muted = self.muted.borrow();
        transforms.retain(|track, _| !muted.contains(track));
        transforms
    }

    pub(in crate::host) fn paths_shown(&self) -> bool {
        self.paths_shown.get()
    }

    pub(in crate::host) fn show_paths(&self, shown: bool) {
        self.paths_shown.set(shown);
        if !shown {
            self.set_paths(Vec::new());
        }
    }

    pub(super) fn set_paths(&self, paths: Vec<asterune_game_core::DocumentPath>) {
        let mut held = self.paths.borrow_mut();
        if *held != paths {
            *held = paths;
            self.paths_changed.set(true);
        }
    }

    pub(super) fn trace_paths_for(&self, selection: Vec<InstanceId>, time: f32) {
        *self.paths_for.borrow_mut() = (selection, time);
    }

    pub(in crate::host) fn paths_stale(&self, selection: &[InstanceId]) -> Option<f32> {
        let held = self.paths_for.borrow();
        (self.paths_shown.get() && self.posed.get() && held.0 != selection).then_some(held.1)
    }

    pub(in crate::host) fn paths(&self) -> Vec<asterune_game_core::DocumentPath> {
        self.paths.borrow().clone()
    }

    pub(in crate::host) fn paths_if_changed(
        &self,
    ) -> Option<Vec<asterune_game_core::DocumentPath>> {
        self.paths_changed
            .replace(false)
            .then(|| self.paths.borrow().clone())
    }

    pub(in crate::host) fn ghosts_if_changed(
        &self,
    ) -> Option<Vec<asterune_game_core::DocumentGhost>> {
        self.ghosts_changed
            .replace(false)
            .then(|| self.ghosts.borrow().clone())
    }

    pub(in crate::host) fn staged(&self, id: InstanceId) -> Option<(glam::Vec3, glam::Quat)> {
        self.stage.borrow().get(&id).copied()
    }

    pub(in crate::host) fn holds(&self, id: InstanceId) -> bool {
        self.stage.borrow().contains_key(&id)
    }

    pub(super) fn set_stage(&self, placed: &[(InstanceId, glam::Vec3, glam::Quat)]) {
        self.write_stage(placed);
        self.adjusted.set(false);
    }

    pub(super) fn restage(&self, placed: &[(InstanceId, glam::Vec3, glam::Quat)]) {
        self.write_stage(placed);
        self.adjusted.set(true);
    }

    fn write_stage(&self, placed: &[(InstanceId, glam::Vec3, glam::Quat)]) {
        let mut stage = self.stage.borrow_mut();
        stage.clear();
        for (id, position, rotation) in placed {
            stage.insert(*id, (*position, *rotation));
        }
    }

    pub(super) fn clear_stage(&self) {
        self.stage.borrow_mut().clear();
        self.adjusted.set(false);
    }

    pub(in crate::host) fn settle(&self, document: &StudioDocument) {
        self.sync_document(document);
        let mut binding = self.binding.borrow_mut();
        if binding
            .sequence
            .is_some_and(|id| !is_class(document, id, ClassId::KeyframeSequence))
        {
            binding.sequence = None;
        }
        if binding
            .rig
            .is_some_and(|id| document.arena().get(id).is_none())
        {
            binding.rig = None;
        }
        if binding.sequence.is_none() || binding.rig.is_none() {
            drop(binding);
            self.clear_stage();
            self.posed.set(false);
            self.clear_ghosts();
            self.release_holds();
        }
    }
}

fn hold(set: &RefCell<BTreeSet<String>>, track: &str, on: bool) {
    let mut set = set.borrow_mut();
    if on {
        set.insert(track.to_owned());
    } else {
        set.remove(track);
    }
}

#[cfg(test)]
mod cache_tests {
    use super::super::preview::pose;
    use super::*;
    use crate::document::animation::{AnimationEdit, RigTemplate};
    use asterune_game_core::instance::InstanceComponent;

    #[test]
    fn preview_caches_follow_edits_undo_redo_and_document_replacement() {
        let mut document = StudioDocument::blank();
        let built = document
            .build_rig(RigTemplate::Body, glam::Vec3::ZERO, None)
            .unwrap();
        let sequence = document
            .edit("clip", |arena| {
                let id = arena.allocate(
                    ClassId::KeyframeSequence,
                    "Clip",
                    InstanceComponent::KeyframeSequence(Default::default()),
                );
                arena.set_parent(id, Some(built.model)).unwrap();
                Ok(id)
            })
            .unwrap();
        let session = Session::default();
        session.set_binding(Binding {
            sequence: Some(sequence),
            rig: Some(built.model),
        });
        let first = session.clip(&document, sequence).unwrap();
        let rig = session.skeleton(&document, built.model);
        let layout = session.layout(&document, built.model);
        for frame in 0..10 {
            pose(&document, &session, frame as f32 / 30.0);
            assert!(Arc::ptr_eq(
                &first,
                &session.clip(&document, sequence).unwrap()
            ));
            assert!(Arc::ptr_eq(&rig, &session.skeleton(&document, built.model)));
            assert!(Arc::ptr_eq(
                &layout,
                &session.layout(&document, built.model)
            ));
        }
        document
            .edit_animation(
                sequence,
                AnimationEdit::AddKeyframe {
                    time: 2.0,
                    name: None,
                },
            )
            .unwrap();
        let edited = session.clip(&document, sequence).unwrap();
        assert_eq!(edited.length(), 2.0);
        assert!(!Arc::ptr_eq(&first, &edited));
        assert!(document.undo().unwrap());
        assert_eq!(session.clip(&document, sequence).unwrap().length(), 0.0);
        assert!(document.redo().unwrap());
        assert_eq!(session.clip(&document, sequence).unwrap().length(), 2.0);
        let bytes = document.to_astx().unwrap();
        let replacement = StudioDocument::from_astx(&bytes).unwrap();
        let replaced = session.clip(&replacement, sequence).unwrap();
        assert!(!Arc::ptr_eq(&edited, &replaced));
        assert_eq!(
            *replaced,
            Clip::from_arena(replacement.arena(), sequence).unwrap()
        );
    }
}
