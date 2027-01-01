use std::collections::HashSet;

use crate::api::Containment;
use crate::instance::{
    AnimationGraphComponent, ClassId, ComponentClass, ConstraintComponent, ExecutionGroupComponent,
    InstanceArena, InstanceComponent, InstanceId, InstanceNode, KeyframeMarkerComponent,
    LightingScenarioComponent, MaterialVariantComponent, PartLinkComponent, PathfindingComponent,
    RemoteComponent, RetargetProfileComponent, RigControlComponent, RigControlKind,
    ShaderEffectComponent, ShaderSourceComponent, StatsItemComponent, TranslationTableComponent,
};
use crate::world::model::World;
use crate::world::{ParentRefusal, WorldQueryFilter};

const CLICK_RAY_LENGTH: f32 = 2_000.0;

impl World {
    pub fn set_always_relevant(&mut self, id: InstanceId, relevant: bool) -> bool {
        if relevant {
            self.always_relevant.insert(id)
        } else {
            self.always_relevant.remove(&id)
        }
    }

    pub fn current_camera(&self) -> Option<InstanceId> {
        self.current_camera
            .filter(|id| {
                self.node(*id)
                    .is_some_and(|node| node.class == ClassId::Camera && node.parent.is_some())
            })
            .or_else(|| self.first_camera())
    }

    pub(crate) fn current_camera_node(
        &self,
    ) -> Option<(InstanceId, &crate::instance::InstanceNode)> {
        if let Some(id) = self.current_camera
            && let Some(node) = self.node(id)
            && node.class == ClassId::Camera
            && node.parent.is_some()
        {
            return Some((id, node));
        }
        let id = self.first_camera()?;
        Some((id, self.node(id)?))
    }

    fn first_camera(&self) -> Option<InstanceId> {
        use std::sync::atomic::Ordering;
        let revision = self.instances().topology_revision();
        let [seen, id] = &self.first_camera;
        if seen.load(Ordering::Acquire) == revision {
            return id.load(Ordering::Relaxed).checked_sub(1);
        }
        let found = self.instances().find_first_child_of_class(
            self.world_root_id(),
            ClassId::Camera,
            false,
        );
        id.store(found.map_or(0, |found| found + 1), Ordering::Relaxed);
        seen.store(revision, Ordering::Release);
        found
    }

    pub fn set_current_camera(&mut self, camera: Option<InstanceId>) -> Result<(), &'static str> {
        if let Some(id) = camera {
            let node = self
                .node(id)
                .ok_or("CurrentCamera: the camera was destroyed")?;
            if node.class != ClassId::Camera {
                return Err("CurrentCamera must be a Camera or nil");
            }
            if node.parent.is_none() {
                let world_root = self.world_root_id();
                self.instances_mut()
                    .set_parent(id, Some(world_root))
                    .map_err(|_| "CurrentCamera: the camera cannot be put in the world")?;
            }
        }
        if self.current_camera != camera {
            self.current_camera = camera;
            let world_root = self.world_root_id();
            self.instances_mut()
                .notify_changed(world_root, "CurrentCamera");
        }
        Ok(())
    }

    pub fn is_always_relevant(&self, id: InstanceId) -> bool {
        self.always_relevant.contains(&id)
    }

    pub fn always_relevant(&self) -> &HashSet<InstanceId> {
        &self.always_relevant
    }

    pub fn world_root_id(&self) -> InstanceId {
        self.world_root_id
    }

    pub fn instances(&self) -> &InstanceArena {
        &self.data_model.instances
    }

    pub fn instances_mut(&mut self) -> &mut InstanceArena {
        &mut self.data_model.instances
    }

    pub fn node(&self, id: InstanceId) -> Option<&InstanceNode> {
        self.data_model.instances.get(id)
    }

    pub fn node_mut(&mut self, id: InstanceId) -> Option<&mut InstanceNode> {
        self.data_model.instances.get_mut(id)
    }

    pub fn try_set_instance_parent(
        &mut self,
        id: InstanceId,
        parent: Option<InstanceId>,
    ) -> Result<(), ParentRefusal> {
        let verdict = self.enforced_containment(id, parent);
        if !verdict.is_allowed() {
            return Err(ParentRefusal::Containment(verdict));
        }
        if let Err(error) = self.instances_mut().set_parent(id, parent) {
            return Err(ParentRefusal::Arena(error));
        }
        Ok(())
    }

    pub fn containment(&self, id: InstanceId, parent: Option<InstanceId>) -> Containment {
        self.decide_containment(id, parent, crate::api::can_parent)
    }

    pub fn enforced_containment(&self, id: InstanceId, parent: Option<InstanceId>) -> Containment {
        self.decide_containment(id, parent, crate::api::must_parent)
    }

    fn decide_containment(
        &self,
        id: InstanceId,
        parent: Option<InstanceId>,
        rule: fn(&str, &str) -> Containment,
    ) -> Containment {
        let (Some(child), Some(parent)) =
            (self.node(id), parent.and_then(|parent| self.node(parent)))
        else {
            return Containment::Allowed;
        };
        rule(child.class.name(), parent.class.name())
    }

    pub fn set_instance_parent(&mut self, id: InstanceId, parent: Option<InstanceId>) -> bool {
        self.try_set_instance_parent(id, parent).is_ok()
    }

    pub fn create_instance(&mut self, class: ClassId) -> Option<InstanceId> {
        let component = default_component(class)?;
        Some(
            self.instances_mut()
                .allocate(class, class.name(), component),
        )
    }
    pub fn visual_effects(&self) -> impl Iterator<Item = &InstanceNode> {
        let ids = self.instances().component_ids(ComponentClass::VisualEffect);
        (0..ids.len()).filter_map(move |index| self.node(ids[index]))
    }

    pub fn click_along(
        &self,
        player: i64,
        origin: glam::Vec3,
        direction: glam::Vec3,
    ) -> Option<(InstanceId, Option<InstanceId>)> {
        let body = self.player_body(player);
        let ray = direction * CLICK_RAY_LENGTH;
        let hit = self.raycast_past(origin, ray, &WorldQueryFilter::default(), |id| {
            self.click_passes(id, body)
        })?;
        let reach_from = self.player_body_position(player).unwrap_or(origin);
        let distance = reach_from.distance(hit.position);
        Some((
            hit.instance,
            self.clickable_for_part(hit.instance, distance),
        ))
    }

    fn click_passes(&self, id: InstanceId, body: Option<InstanceId>) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        let clickable = object.clickable().is_some();
        let seen = || {
            object
                .renderable
                .as_ref()
                .is_some_and(|look| look.visible && look.transparency < 1.0)
                || self.drives_visible_skin(id)
        };
        let open = self
            .physics_scene()
            .collider(id)
            .is_none_or(|collider| collider.water || (collider.sensor && !seen()));
        if open && !clickable {
            return true;
        }
        let Some(body) = body else {
            return false;
        };
        let mut heard = false;
        let mut cursor = Some(id);
        while let Some(at) = cursor {
            if at == body {
                return !heard;
            }
            heard |= self
                .object(at)
                .is_some_and(|object| object.clickable().is_some());
            cursor = self.node(at).and_then(|node| node.parent);
        }
        false
    }

    pub fn clickable_for_part(
        &self,
        part_id: InstanceId,
        distance_to_character: f32,
    ) -> Option<InstanceId> {
        let mut cursor = Some(part_id);
        while let Some(id) = cursor {
            if let Some(clickable) = self.object(id).and_then(|object| object.clickable()) {
                return (distance_to_character < clickable.max_activation_distance).then_some(id);
            }
            let parent = self.node(id).and_then(|node| node.parent);
            if parent.is_some_and(|parent| parent == self.world_root_id) {
                break;
            }
            cursor = parent;
        }
        None
    }
}

impl World {
    pub fn set_audio_time(&mut self, seconds: f64) {
        let Some(id) = self.data_model.get_service(ClassId::Audio) else {
            return;
        };
        if let Some(InstanceComponent::Audio(sound)) =
            self.node_mut(id).map(|node| &mut node.component)
        {
            sound.audio_time = seconds;
        }
    }
}

pub(crate) fn default_component(class: ClassId) -> Option<InstanceComponent> {
    use crate::gui::GuiLayerKind;
    use crate::instance::{
        AnimationComponent, BeamComponent, CameraComponent, ExplosionComponent,
        FaceAppearanceComponent, GuiLayerComponent, GuiObjectComponent, GuiObjectKind,
        JointComponent, JointKind, KeyframeComponent, KeyframeSequenceComponent, LightComponent,
        ParticleComponent, PoseComponent, ScriptComponent, SoundComponent, SoundEffectComponent,
        SoundGroupComponent, TrailComponent,
    };

    let component = if class == ClassId::Object {
        InstanceComponent::Object(Default::default())
    } else if matches!(class, ClassId::RemoteEvent | ClassId::RemoteFunction) {
        InstanceComponent::Remote(RemoteComponent::default())
    } else if matches!(
        class,
        ClassId::Folder | ClassId::BindableEvent | ClassId::BindableFunction
    ) {
        InstanceComponent::None
    } else if class == ClassId::Camera {
        InstanceComponent::Camera(CameraComponent::default())
    } else if class == ClassId::Sound {
        InstanceComponent::Sound(SoundComponent::default())
    } else if class == ClassId::SoundGroup {
        InstanceComponent::SoundGroup(SoundGroupComponent::default())
    } else if let Some(effect) = SoundEffectComponent::for_class(class) {
        InstanceComponent::SoundEffect(effect)
    } else if matches!(
        class,
        ClassId::Script | ClassId::ModuleScript | ClassId::ComponentDefinition | ClassId::System
    ) {
        InstanceComponent::Script(ScriptComponent::default())
    } else if class == ClassId::ExecutionGroup {
        InstanceComponent::ExecutionGroup(ExecutionGroupComponent::default())
    } else if class == ClassId::Foliage {
        InstanceComponent::Foliage(Box::default())
    } else if class == ClassId::ShaderEffect {
        InstanceComponent::ShaderEffect(ShaderEffectComponent::default())
    } else if matches!(
        class,
        ClassId::SurfaceShader | ClassId::ParticleOperator | ClassId::GuiShader
    ) {
        InstanceComponent::ShaderSource(ShaderSourceComponent::for_class(class))
    } else if class == ClassId::PathfindingLink {
        InstanceComponent::Pathfinding(PathfindingComponent::default())
    } else if class == ClassId::Animation {
        InstanceComponent::Animation(AnimationComponent::default())
    } else if class == ClassId::KeyframeSequence {
        InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default())
    } else if class == ClassId::Keyframe {
        InstanceComponent::Keyframe(KeyframeComponent::default())
    } else if class == ClassId::Pose {
        InstanceComponent::Pose(PoseComponent::default())
    } else if class == ClassId::KeyframeMarker {
        InstanceComponent::KeyframeMarker(KeyframeMarkerComponent::default())
    } else if class == ClassId::AnimationGraph {
        InstanceComponent::AnimationGraph(AnimationGraphComponent::default())
    } else if class == ClassId::RetargetProfile {
        InstanceComponent::RetargetProfile(RetargetProfileComponent::default())
    } else if let Some(kind) = RigControlKind::of_class(class) {
        InstanceComponent::RigControl(RigControlComponent::new(kind))
    } else if class == ClassId::Explosion {
        InstanceComponent::Explosion(ExplosionComponent::default())
    } else if class == ClassId::Decal {
        InstanceComponent::FaceAppearance(FaceAppearanceComponent::new(false))
    } else if matches!(
        class,
        ClassId::PointLight | ClassId::SpotLight | ClassId::SurfaceLight | ClassId::AreaLight
    ) {
        InstanceComponent::Light(LightComponent::default())
    } else if let Some(constraint) = ConstraintComponent::for_class(class) {
        InstanceComponent::Constraint(constraint)
    } else if let Some(link) = PartLinkComponent::for_class(class) {
        InstanceComponent::PartLink(link)
    } else if class == ClassId::Beam {
        InstanceComponent::Beam(BeamComponent::default())
    } else if class == ClassId::Trail {
        InstanceComponent::Trail(TrailComponent::default())
    } else if class == ClassId::TranslationTable {
        InstanceComponent::TranslationTable(TranslationTableComponent::default())
    } else if class == ClassId::StatsItem {
        InstanceComponent::StatsItem(StatsItemComponent::default())
    } else if let Some(effect) = ParticleComponent::for_class(class) {
        InstanceComponent::Particle(effect)
    } else if class == ClassId::LightingScenario {
        InstanceComponent::LightingScenario(LightingScenarioComponent::default())
    } else if class == ClassId::Environment {
        InstanceComponent::Environment(crate::instance::SceneEnvironment::default())
    } else if class == ClassId::MaterialVariant {
        InstanceComponent::MaterialVariant(MaterialVariantComponent::default())
    } else if matches!(
        class,
        ClassId::ScreenGui | ClassId::BillboardGui | ClassId::SurfaceGui
    ) {
        let kind = match class {
            ClassId::BillboardGui => GuiLayerKind::Billboard,
            ClassId::SurfaceGui => GuiLayerKind::Surface,
            _ => GuiLayerKind::Screen,
        };
        InstanceComponent::GuiLayer(GuiLayerComponent::new(kind))
    } else if let Some(kind) = match class {
        ClassId::Frame => Some(GuiObjectKind::Frame),
        ClassId::ImageLabel => Some(GuiObjectKind::ImageLabel),
        ClassId::ImageButton => Some(GuiObjectKind::ImageButton),
        ClassId::TextLabel => Some(GuiObjectKind::TextLabel),
        ClassId::TextButton => Some(GuiObjectKind::TextButton),
        ClassId::TextBox => Some(GuiObjectKind::TextBox),
        ClassId::ScrollingFrame => Some(GuiObjectKind::ScrollingFrame),
        ClassId::SceneFrame => Some(GuiObjectKind::SceneFrame),
        ClassId::VideoFrame => Some(GuiObjectKind::VideoFrame),
        _ => None,
    } {
        InstanceComponent::GuiObject(GuiObjectComponent::new(kind))
    } else if matches!(class, ClassId::PlayerUI) {
        InstanceComponent::None
    } else {
        let kind = match class {
            ClassId::Motor6D => JointKind::Motor6D,
            _ => return None,
        };
        InstanceComponent::Joint(JointComponent::new(kind))
    };
    Some(component)
}
