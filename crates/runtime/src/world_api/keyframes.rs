use super::component_view::component_view;
use super::finite;
use super::math::Transform;
use super::{EngineEnum, Handle, WorldError};
use crate::instance::{
    ClassId, InstanceId, KeyframeComponent, KeyframeSequenceComponent, PoseComponent,
};
use crate::world::World;

super::engine_enum::engine_enum! {
    PoseEasingStyle = "PoseEasingStyle", crate::animation::easing::POSE_EASING_STYLES {
        Linear = 0,
        Constant = 1,
        Elastic = 2,
        Cubic = 3,
        Bounce = 4,
    }
}

super::engine_enum::engine_enum! {
    PoseEasingDirection = "PoseEasingDirection", crate::animation::easing::POSE_EASING_DIRECTIONS {
        Out = 0,
        InOut = 1,
        In = 2,
    }
}

fn poses(world: &World, id: InstanceId) -> Vec<Handle<super::Pose>> {
    world
        .instances()
        .children(id)
        .into_iter()
        .filter(|child| {
            world
                .node(*child)
                .is_some_and(|node| node.class == ClassId::Pose)
        })
        .map(|child| Handle::new(world.scene_id(), child))
        .collect()
}

fn adopt(
    world: &mut World,
    member: &'static str,
    parent: InstanceId,
    pose: Handle<super::Pose>,
) -> Result<(), WorldError> {
    let pose = super::handle::resolve(world, pose)?;
    if world.node(pose).map(|node| node.class) != Some(ClassId::Pose) {
        return Err(WorldError::Invalid {
            property: member,
            reason: "takes a Pose".into(),
        });
    }
    world.set_instance_parent(pose, Some(parent));
    Ok(())
}

fn release(
    world: &mut World,
    member: &'static str,
    parent: InstanceId,
    pose: Handle<super::Pose>,
) -> Result<(), WorldError> {
    let pose = super::handle::resolve(world, pose)?;
    if world.node(pose).and_then(|node| node.parent) != Some(parent) {
        return Err(WorldError::Invalid {
            property: member,
            reason: "takes a child Pose".into(),
        });
    }
    world.set_instance_parent(pose, None);
    Ok(())
}

component_view!(
    KeyframeRef,
    KeyframeMut,
    KeyframeComponent,
    "Keyframe",
    keyframe,
    keyframe_mut
);

impl KeyframeRef<'_> {
    pub fn time(&self) -> f32 {
        self.component.time
    }
}

#[asterune_macros::api(class = "Keyframe", family = "keyframe.poses", read = KeyframeRef)]
impl KeyframeMut<'_> {
    /// When it is in its sequence, in seconds (at least 0).
    #[api(
        property = "Time", get = time, replicate, changed,
        reflect = property("Time", Variant::Float(0.0))
    )]
    pub fn set_time(&mut self, time: f32) -> Result<(), WorldError> {
        if !time.is_finite() {
            return Err(WorldError::Invalid {
                property: "Time",
                reason: "must be finite".into(),
            });
        }
        self.set("Time", time.max(0.0), |keyframe| &mut keyframe.time)
    }

    /// Puts `pose` in it.
    #[api(
        method = "AddPose", args = "pose", returns = "", parallel = "SerialOnly",
        reflect = method("AddPose")
    )]
    pub fn add_pose(
        &mut self,
        pose: crate::world_api::Handle<crate::world_api::Pose>,
    ) -> Result<(), WorldError> {
        KeyframeRef::of(self.world, self.id)?;
        adopt(self.world, "AddPose", self.id, pose)
    }

    /// Takes `pose` out of it.
    #[api(
        method = "RemovePose", args = "pose", returns = "", parallel = "SerialOnly",
        reflect = method("RemovePose")
    )]
    pub fn remove_pose(
        &mut self,
        pose: crate::world_api::Handle<crate::world_api::Pose>,
    ) -> Result<(), WorldError> {
        KeyframeRef::of(self.world, self.id)?;
        release(self.world, "RemovePose", self.id, pose)
    }
}

#[asterune_macros::api(class = "Keyframe", family = "keyframe.queries", read = KeyframeRef)]
impl KeyframeRef<'_> {
    /// The Poses in it.
    #[api(
        method = "GetPoses", returns = "table", parallel = "ReadParallel",
        reflect = method("GetPoses")
    )]
    pub fn get_poses(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Pose>>, WorldError> {
        Ok(poses(self.world, self.id))
    }
}

component_view!(PoseRef, PoseMut, PoseComponent, "Pose", pose, pose_mut);

impl PoseRef<'_> {
    pub fn transform(&self) -> Transform {
        Transform::new(self.component.position, self.component.rotation)
    }
    pub fn scale(&self) -> glam::Vec3 {
        self.component.scale
    }
    pub fn weight(&self) -> f32 {
        self.component.weight
    }
    pub fn mask_weight(&self) -> f32 {
        self.component.mask_weight
    }
    pub fn easing_style(&self) -> PoseEasingStyle {
        PoseEasingStyle::from_value(u32::from(self.component.easing_style))
            .unwrap_or(PoseEasingStyle::Linear)
    }
    pub fn easing_direction(&self) -> PoseEasingDirection {
        PoseEasingDirection::from_value(u32::from(self.component.easing_direction))
            .unwrap_or(PoseEasingDirection::Out)
    }
}

#[asterune_macros::api(class = "Pose", family = "pose.key", read = PoseRef)]
impl PoseMut<'_> {
    /// Its part's frame at this key, relative to its rest.
    #[api(
        property = "Transform", get = transform, replicate, changed,
        reflect = property("Transform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_transform(&mut self, frame: crate::world_api::Transform) -> Result<(), WorldError> {
        if !frame.position.is_finite() || !frame.rotation.is_finite() {
            return Err(WorldError::Invalid {
                property: "Transform",
                reason: "must be finite".into(),
            });
        }
        self.set("Transform", frame.position, |pose| &mut pose.position)?;
        self.set("Transform", frame.rotation, |pose| &mut pose.rotation)
    }

    /// Its part's scale at this key: the part's own size (and the skin
    /// bound to it), not where the parts below it go.
    #[api(
        property = "Scale", get = scale, replicate, changed,
        reflect = property("Scale", Variant::Vector3([1.0, 1.0, 1.0]))
    )]
    pub fn set_scale(&mut self, scale: glam::Vec3) -> Result<(), WorldError> {
        if !scale.is_finite() {
            return Err(WorldError::Invalid {
                property: "Scale",
                reason: "must be finite".into(),
            });
        }
        self.set("Scale", scale, |pose| &mut pose.scale)
    }

    /// How much of it is blended in.
    #[api(
        property = "Weight", get = weight, replicate, changed,
        reflect = property("Weight", Variant::Float(1.0))
    )]
    pub fn set_weight(&mut self, weight: f32) -> Result<(), WorldError> {
        let weight = finite("Weight", weight)?;
        self.set("Weight", weight, |pose| &mut pose.weight)
    }

    /// How much a blend mask weighs it.
    #[api(
        property = "MaskWeight", get = mask_weight, replicate, changed,
        reflect = property("MaskWeight", Variant::Float(0.0))
    )]
    pub fn set_mask_weight(&mut self, weight: f32) -> Result<(), WorldError> {
        let weight = finite("MaskWeight", weight)?;
        self.set("MaskWeight", weight, |pose| &mut pose.mask_weight)
    }

    /// How it eases into the next key.
    #[api(
        property = "EasingStyle", get = easing_style, ty = "Enum.PoseEasingStyle", replicate, changed,
        reflect = property("EasingStyle", Variant::Enum(EnumValue { enum_name: "PoseEasingStyle", value: 0 }))
    )]
    pub fn set_easing_style(
        &mut self,
        style: crate::world_api::PoseEasingStyle,
    ) -> Result<(), WorldError> {
        self.set("EasingStyle", style.value() as u8, |pose| {
            &mut pose.easing_style
        })
    }

    /// Which end of the move its easing shapes.
    #[api(
        property = "EasingDirection", get = easing_direction, ty = "Enum.PoseEasingDirection", replicate, changed,
        reflect = property("EasingDirection", Variant::Enum(EnumValue { enum_name: "PoseEasingDirection", value: 0 }))
    )]
    pub fn set_easing_direction(
        &mut self,
        direction: crate::world_api::PoseEasingDirection,
    ) -> Result<(), WorldError> {
        self.set("EasingDirection", direction.value() as u8, |pose| {
            &mut pose.easing_direction
        })
    }

    /// Puts `pose` under it, for the part below its own.
    #[api(
        method = "AddSubPose", args = "pose", returns = "", parallel = "SerialOnly",
        reflect = method("AddSubPose")
    )]
    pub fn add_sub_pose(
        &mut self,
        pose: crate::world_api::Handle<crate::world_api::Pose>,
    ) -> Result<(), WorldError> {
        PoseRef::of(self.world, self.id)?;
        adopt(self.world, "AddSubPose", self.id, pose)
    }

    /// Takes `pose` out from under it.
    #[api(
        method = "RemoveSubPose", args = "pose", returns = "", parallel = "SerialOnly",
        reflect = method("RemoveSubPose")
    )]
    pub fn remove_sub_pose(
        &mut self,
        pose: crate::world_api::Handle<crate::world_api::Pose>,
    ) -> Result<(), WorldError> {
        PoseRef::of(self.world, self.id)?;
        release(self.world, "RemoveSubPose", self.id, pose)
    }
}

#[asterune_macros::api(class = "Pose", family = "pose.queries", read = PoseRef)]
impl PoseRef<'_> {
    /// The Poses under it.
    #[api(
        method = "GetSubPoses", returns = "table", parallel = "ReadParallel",
        reflect = method("GetSubPoses")
    )]
    pub fn get_sub_poses(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Pose>>, WorldError> {
        Ok(poses(self.world, self.id))
    }
}

component_view!(
    KeyframeSequenceRef,
    KeyframeSequenceMut,
    KeyframeSequenceComponent,
    "KeyframeSequence",
    keyframe_sequence,
    keyframe_sequence_mut
);

impl KeyframeSequenceRef<'_> {
    pub fn looped(&self) -> bool {
        self.component.looped
    }
    pub fn priority(&self) -> crate::world_api::AnimationPriority {
        crate::world_api::AnimationPriority::from_value(self.component.priority)
            .unwrap_or(crate::world_api::AnimationPriority::Action)
    }
}

#[asterune_macros::api(class = "KeyframeSequence", family = "keyframe_sequence.clip", read = KeyframeSequenceRef)]
impl KeyframeSequenceMut<'_> {
    /// Whether it plays again from the start when it ends.
    #[api(
        property = "Loop", get = looped, replicate, changed,
        reflect = property("Loop", Variant::Bool(true))
    )]
    pub fn set_looped(&mut self, looped: bool) -> Result<(), WorldError> {
        self.set("Loop", looped, |sequence| &mut sequence.looped)
    }

    /// How much its pose counts against others on the same joints.
    #[api(
        property = "Priority", get = priority, ty = "Enum.AnimationPriority", replicate, changed,
        reflect = property("Priority", Variant::Enum(EnumValue { enum_name: "AnimationPriority", value: 2 }))
    )]
    pub fn set_priority(
        &mut self,
        priority: crate::world_api::AnimationPriority,
    ) -> Result<(), WorldError> {
        self.set("Priority", priority.value(), |sequence| {
            &mut sequence.priority
        })
    }

    /// Puts `keyframe` in it.
    #[api(
        method = "AddKeyframe", args = "keyframe", returns = "", parallel = "SerialOnly",
        reflect = method("AddKeyframe")
    )]
    pub fn add_keyframe(
        &mut self,
        keyframe: crate::world_api::Handle<crate::world_api::Keyframe>,
    ) -> Result<(), WorldError> {
        KeyframeSequenceRef::of(self.world, self.id)?;
        let keyframe = super::handle::resolve(self.world, keyframe)?;
        if self.world.node(keyframe).map(|node| node.class) != Some(ClassId::Keyframe) {
            return Err(WorldError::Invalid {
                property: "AddKeyframe",
                reason: "takes a Keyframe".into(),
            });
        }
        self.world.set_instance_parent(keyframe, Some(self.id));
        Ok(())
    }

    /// Takes `keyframe` out of it.
    #[api(
        method = "RemoveKeyframe", args = "keyframe", returns = "", parallel = "SerialOnly",
        reflect = method("RemoveKeyframe")
    )]
    pub fn remove_keyframe(
        &mut self,
        keyframe: crate::world_api::Handle<crate::world_api::Keyframe>,
    ) -> Result<(), WorldError> {
        KeyframeSequenceRef::of(self.world, self.id)?;
        let keyframe = super::handle::resolve(self.world, keyframe)?;
        if self.world.node(keyframe).and_then(|node| node.parent) != Some(self.id) {
            return Err(WorldError::Invalid {
                property: "RemoveKeyframe",
                reason: "takes a child Keyframe".into(),
            });
        }
        self.world.set_instance_parent(keyframe, None);
        Ok(())
    }
}

#[asterune_macros::api(class = "KeyframeSequence", family = "keyframe_sequence.queries", read = KeyframeSequenceRef)]
impl KeyframeSequenceRef<'_> {
    /// The Keyframes in it.
    #[api(
        method = "GetKeyframes", returns = "table", parallel = "ReadParallel",
        reflect = method("GetKeyframes")
    )]
    pub fn get_keyframes(
        &self,
    ) -> Result<Vec<crate::world_api::Handle<crate::world_api::Keyframe>>, WorldError> {
        Ok(self
            .world
            .instances()
            .children(self.id)
            .into_iter()
            .filter(|child| {
                self.world
                    .node(*child)
                    .is_some_and(|node| node.class == ClassId::Keyframe)
            })
            .map(|child| Handle::new(self.world.scene_id(), child))
            .collect())
    }
}

component_view!(
    KeyframeMarkerRef,
    KeyframeMarkerMut,
    crate::instance::KeyframeMarkerComponent,
    "KeyframeMarker",
    keyframe_marker,
    keyframe_marker_mut
);

impl KeyframeMarkerRef<'_> {
    pub fn value(&self) -> String {
        self.component.value.clone()
    }
}

#[asterune_macros::api(class = "KeyframeMarker", family = "keyframe_marker.value", read = KeyframeMarkerRef)]
impl KeyframeMarkerMut<'_> {
    /// What it says when its keyframe is reached.
    #[api(
        property = "Value", get = value, replicate, changed,
        reflect = property("Value", Variant::String(String::new()))
    )]
    pub fn set_value(&mut self, value: String) -> Result<(), WorldError> {
        self.set("Value", value, |marker| &mut marker.value)
    }
}

component_view!(
    AnimationGraphRef,
    AnimationGraphMut,
    crate::instance::AnimationGraphComponent,
    "AnimationGraph",
    animation_graph,
    animation_graph_mut
);

impl AnimationGraphRef<'_> {
    pub fn graph_data(&self) -> String {
        self.component.graph.to_json()
    }
}

#[asterune_macros::api(class = "AnimationGraph", family = "animation_graph.data", read = AnimationGraphRef)]
impl AnimationGraphMut<'_> {
    /// The graph, as its JSON (refused unless it reads as a graph).
    #[api(
        property = "GraphData", get = graph_data, replicate, changed,
        reflect = property("GraphData", Variant::String(String::new()))
    )]
    pub fn set_graph_data(&mut self, json: String) -> Result<(), WorldError> {
        let graph =
            crate::animation::GraphDef::from_json(&json).map_err(|error| WorldError::Invalid {
                property: "GraphData",
                reason: format!("is not a graph: {error}"),
            })?;
        AnimationGraphRef::of(self.world, self.id)?;
        let id = self.id;
        if let Some(component) = self
            .world
            .instances_mut()
            .component_mut::<crate::instance::AnimationGraphComponent>(id)
        {
            component.graph = std::sync::Arc::new(graph);
        }
        self.world.instances_mut().notify_changed(id, "GraphData");
        Ok(())
    }
}

component_view!(
    RetargetProfileRef,
    RetargetProfileMut,
    crate::instance::RetargetProfileComponent,
    "RetargetProfile",
    retarget_profile,
    retarget_profile_mut
);

impl RetargetProfileRef<'_> {
    pub fn profile_data(&self) -> String {
        self.component.profile.to_json()
    }
}

#[asterune_macros::api(class = "RetargetProfile", family = "retarget_profile.data", read = RetargetProfileRef)]
impl RetargetProfileMut<'_> {
    /// The profile, as its JSON (refused unless it reads as a profile).
    #[api(
        property = "ProfileData", get = profile_data, replicate, changed,
        reflect = property("ProfileData", Variant::String(String::new()))
    )]
    pub fn set_profile_data(&mut self, json: String) -> Result<(), WorldError> {
        let profile = crate::animation::RetargetProfileDef::from_json(&json).map_err(|error| {
            WorldError::Invalid {
                property: "ProfileData",
                reason: format!("is not a profile: {error}"),
            }
        })?;
        RetargetProfileRef::of(self.world, self.id)?;
        let id = self.id;
        if let Some(component) = self
            .world
            .instances_mut()
            .component_mut::<crate::instance::RetargetProfileComponent>(id)
        {
            component.profile = std::sync::Arc::new(profile);
        }
        self.world.instances_mut().notify_changed(id, "ProfileData");
        Ok(())
    }
}
