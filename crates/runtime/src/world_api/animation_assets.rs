use super::WorldError;
use super::component_view::component_view;
use crate::instance::{AnimationComponent, AnimationsComponent, ClassId};

component_view!(
    AnimationAssetRef,
    AnimationAssetMut,
    AnimationComponent,
    "Animation"
);
component_view!(
    AnimationsRef,
    AnimationsMut,
    AnimationsComponent,
    "Animations",
    animations,
    animations_mut
);

impl AnimationAssetRef<'_> {
    pub fn animation_id(&self) -> String {
        self.component.animation_id.clone()
    }
    pub fn clip(&self) -> Option<crate::world_api::Handle<crate::world_api::KeyframeSequence>> {
        self.component
            .clip
            .filter(|clip| self.world.node(*clip).is_some())
            .map(|clip| crate::world_api::Handle::new(self.world.scene_id(), clip))
    }
}

#[asterune_macros::api(class = "Animation", family = "animation.asset", read = AnimationAssetRef)]
impl AnimationAssetMut<'_> {
    /// The clip it plays by key.
    #[api(
        property = "AnimationId", get = animation_id, ty = "Content", replicate, changed,
        reflect = property("AnimationId", Variant::ContentId(String::new()))
    )]
    pub fn set_animation_id(&mut self, id: String) -> Result<(), WorldError> {
        self.set("AnimationId", id, |animation| &mut animation.animation_id)
    }

    /// The KeyframeSequence it plays (none: the key's clip).
    #[api(
        property = "Clip", get = clip, ty = "KeyframeSequence?", replicate, changed,
        reflect = property("Clip", Variant::Instance(None))
    )]
    pub fn set_clip(
        &mut self,
        clip: Option<crate::world_api::Handle<crate::world_api::KeyframeSequence>>,
    ) -> Result<(), WorldError> {
        let clip = clip.map(|clip| clip.id());
        self.set("Clip", clip, |animation| &mut animation.clip)
    }
}

#[asterune_macros::api(class = "Animations", family = "animation_service.clips", read = AnimationsRef)]
impl AnimationsMut<'_> {
    /// Registers `sequence` under `clip://key` (a new number when none);
    /// returns its key.
    #[api(
        method = "Register",
        args = "sequence, key",
        arg_types = "KeyframeSequence, string?",
        parallel = "SerialOnly"
    )]
    pub fn register(
        &mut self,
        sequence: crate::world_api::Handle<crate::world_api::KeyframeSequence>,
        key: Option<String>,
    ) -> Result<String, WorldError> {
        if self.world.node(sequence.id()).map(|node| node.class) != Some(ClassId::KeyframeSequence)
        {
            return Err(WorldError::Invalid {
                property: "Register",
                reason: "takes a KeyframeSequence".into(),
            });
        }
        if let Some(key) = &key
            && (key.is_empty() || key.contains(char::is_whitespace))
        {
            return Err(WorldError::Invalid {
                property: "Register",
                reason: "takes a clip key that is a nonempty string without spaces".into(),
            });
        }
        let id = self.id;
        let Some(registry) = self
            .world
            .instances_mut()
            .component_mut::<AnimationsComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "Animations"));
        };
        let clip_id = match key {
            Some(key) => format!("clip://{key}"),
            None => {
                registry.next_clip_id += 1;
                format!("clip://{}", registry.next_clip_id)
            }
        };
        registry.clips.insert(clip_id.clone(), sequence.id());
        Ok(clip_id)
    }

    /// Forgets the clip `clip_id`; whether it was registered.
    #[api(method = "Unregister", args = "clip_id", parallel = "SerialOnly")]
    pub fn unregister(&mut self, clip_id: String) -> Result<bool, WorldError> {
        let id = self.id;
        let Some(registry) = self
            .world
            .instances_mut()
            .component_mut::<AnimationsComponent>(id)
        else {
            return Err(super::component_view::wrong(self.world, id, "Animations"));
        };
        Ok(registry.clips.remove(&clip_id).is_some())
    }
}

#[asterune_macros::api(class = "Animations", family = "animation_service.queries", read = AnimationsRef)]
impl AnimationsRef<'_> {
    /// The KeyframeSequence registered under `clipId`.
    #[api(
        method = "Clip",
        args = "clipId",
        returns = "AnimationClip?",
        parallel = "ReadParallel"
    )]
    pub fn clip(
        &self,
        clip_id: String,
    ) -> Result<Option<crate::world_api::Handle<crate::world_api::KeyframeSequence>>, WorldError>
    {
        Ok(self
            .component
            .clips
            .get(&clip_id)
            .map(|id| crate::world_api::Handle::new(self.world.scene_id(), *id)))
    }

    /// Every registered key, in order.
    #[api(method = "Clips", returns = "table", parallel = "ReadParallel")]
    pub fn clips(&self) -> Result<Vec<String>, WorldError> {
        Ok(self.component.clips.keys().cloned().collect())
    }
}
