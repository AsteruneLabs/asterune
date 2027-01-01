pub(crate) mod read;
pub(crate) mod write;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use self::read::load_place;
pub(crate) use self::read::{arena_from_records, class_error, component_from_record};
pub(crate) use self::write::{build_records, build_records_where, record_for};
pub use self::write::{save_place, save_place_filtered, saved_alike};
use crate::instance::{
    AnimationComponent, AnimationGraphComponent, BeamComponent, CameraComponent, ChatComponent,
    ConstraintComponent, ExecutionGroupComponent, InstanceId, InstanceNode, JointKind,
    KeyframeComponent, KeyframeMarkerComponent, KeyframeSequenceComponent, LightComponent,
    LightingScenarioComponent, MaterialVariantComponent, NetworkSettingsComponent,
    PartLinkComponent, ParticleComponent, PathfindingComponent, PhysicsSettingsComponent,
    PlayersServiceComponent, PoseComponent, PromptsComponent, RemoteComponent,
    RetargetProfileComponent, RigControlComponent, SceneEnvironment, ScriptComponent,
    ShaderEffectComponent, ShaderSourceComponent, SoundComponent, SoundEffectComponent,
    SoundGroupComponent, StatsItemComponent, TerrainRecord, TrailComponent,
    TranslationTableComponent, WorldRecord,
};
use crate::reflection::AttributeMap;
use crate::serialize;

pub fn saved_properties(node: &InstanceNode) -> Vec<(String, String)> {
    use crate::instance::InstanceComponent;
    let mut stand_ins: Vec<(String, String)> = Vec::new();
    let mut record = match &node.component {
        InstanceComponent::Object(object)
            if object
                .geometry
                .as_ref()
                .is_some_and(|geometry| geometry.source.mesh().is_some()) =>
        {
            let mut record = record_for(node);
            if let Component::Object(saved) = &mut record.component
                && let Some(mesh) = saved.mesh.take()
            {
                let fingerprint = object
                    .geometry
                    .as_ref()
                    .and_then(|geometry| geometry.source.mesh())
                    .map_or(0, |mesh| mesh.fingerprint());
                stand_ins.push(("Geometry.Mesh".to_owned(), fingerprint.to_string()));
                let _ = mesh;
            }
            record
        }
        InstanceComponent::Terrain(terrain) => {
            stand_ins.push((
                "Palette".to_owned(),
                format!("{:?}", terrain.field.palette()),
            ));
            return stand_ins;
        }
        _ => record_for(node),
    };
    record.attributes.clear();
    record.tags.clear();
    record.unique_id = None;
    record.components.clear();
    let props = serialize::saved_props(&record);
    let mut out: Vec<(String, String)> = props
        .into_iter()
        .map(|(name, value)| (name.to_owned(), format!("{value:?}")))
        .collect();
    out.extend(stand_ins);
    out
}

pub const PLACE_FORMAT_VERSION: u16 = 2;

fn unit_scale() -> f32 {
    1.0
}

#[derive(Debug)]
pub enum PlaceError {
    Json(serde_json::Error),
    UnknownClass(String),
    InvalidParent {
        child: InstanceId,
        parent: InstanceId,
    },
    Containment {
        child: InstanceId,
        child_class: String,
        parent: InstanceId,
        parent_class: String,
        reason: String,
    },
    DuplicateId(InstanceId),
    InvalidId(InstanceId),
    UnsupportedVersion(u16),
}

impl std::fmt::Display for PlaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "malformed place document: {error}"),
            Self::UnknownClass(class) => write!(f, "no such class: {class}"),
            Self::InvalidParent { child, parent } => write!(
                f,
                "instance record {child} names a parent {parent} that is not in the file, or \
                 is its own ancestor"
            ),
            Self::Containment {
                child,
                child_class,
                parent,
                parent_class,
                reason,
            } => write!(
                f,
                "{child_class} {child} cannot be under {parent_class} {parent}: {reason}"
            ),
            Self::DuplicateId(id) => write!(f, "two instance records share the id {id}"),
            Self::InvalidId(id) => write!(f, "{id} is not an id an instance can have"),
            Self::UnsupportedVersion(version) => write!(
                f,
                "place document version {version} is not supported by this build (it reads \
                 version {PLACE_FORMAT_VERSION})"
            ),
        }
    }
}

impl std::error::Error for PlaceError {}
impl From<serde_json::Error> for PlaceError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u16,
    instances: Vec<Record>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) id: InstanceId,
    pub(crate) class: String,
    pub(crate) name: String,
    pub(crate) archivable: bool,
    pub(crate) parent: Option<InstanceId>,
    pub(crate) component: Component,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) attributes: AttributeMap,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unique_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scene: Option<crate::scene::SceneLink>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) components: BTreeMap<String, Box<serde_json::value::RawValue>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) locked: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub(crate) enum Component {
    None,
    Object(Box<crate::serialize::props::ObjectRecord>),
    Terrain(TerrainRecord),
    Environment(SceneEnvironment),
    LightingScenario(LightingScenarioComponent),
    MaterialVariant(MaterialVariantComponent),
    WorldSettings(WorldRecord),
    NetworkSettings(NetworkSettingsComponent),
    PhysicsSettings(PhysicsSettingsComponent),
    Camera(CameraComponent),
    Joint {
        kind: JointKind,
        object0: Option<InstanceId>,
        object1: Option<InstanceId>,
        c0_position: [f32; 3],
        c0_rotation: [f32; 4],
        c1_position: [f32; 3],
        c1_rotation: [f32; 4],
        desired_angle: f32,
        max_velocity: f32,
        transform_position: [f32; 3],
        transform_rotation: [f32; 4],
        enabled: bool,
    },
    Prompts(PromptsComponent),
    Chat(ChatComponent),
    Constraint(ConstraintComponent),
    PartLink(PartLinkComponent),
    FaceAppearance {
        texture: String,
        face: u8,
        transparency: f32,
        metres_per_tile_u: f32,
        metres_per_tile_v: f32,
        tiled: bool,
    },
    Light(LightComponent),
    Particle(ParticleComponent),
    Beam(BeamComponent),
    Trail(TrailComponent),
    StatsItem(StatsItemComponent),
    TranslationTable(TranslationTableComponent),
    Remote(RemoteComponent),
    Audio {
        doppler_scale: f32,
        distance_factor: f32,
        rolloff_scale: f32,
        ambient_reverb: u8,
        respect_filtering_enabled: bool,
        master_volume: f32,
        listener: Option<InstanceId>,
    },
    Sound(SoundComponent),
    SoundGroup(SoundGroupComponent),
    SoundEffect(SoundEffectComponent),
    PlayersService(PlayersServiceComponent),
    Script(ScriptComponent),
    ExecutionGroup(ExecutionGroupComponent),
    Foliage(Box<crate::instance::FoliageComponent>),
    Pathfinding(PathfindingComponent),
    ShaderEffect(ShaderEffectComponent),
    ShaderSource(ShaderSourceComponent),
    Animation(AnimationComponent),
    KeyframeSequence(KeyframeSequenceComponent),
    Keyframe(KeyframeComponent),
    Pose(PoseComponent),
    KeyframeMarker(KeyframeMarkerComponent),
    AnimationGraph(AnimationGraphComponent),
    RetargetProfile(RetargetProfileComponent),
    RigControl(RigControlComponent),
    GuiLayer {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        components: Vec<GuiComponentRecord>,
        #[serde(default)]
        kind: u8,
        enabled: bool,
        #[serde(default)]
        active: bool,
        #[serde(default)]
        always_on_top: bool,
        #[serde(default)]
        adornee: Option<InstanceId>,
        #[serde(default)]
        size: [GuiUDim; 2],
        #[serde(default)]
        view_offset: [f32; 3],
        #[serde(default)]
        extents_offset: [f32; 3],
        #[serde(default)]
        size_offset: [f32; 2],
        #[serde(default = "default_canvas_size")]
        canvas_size: [f32; 2],
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        sizing_mode: u8,
        #[serde(
            default = "default_pixels_per_metre",
            skip_serializing_if = "is_default_pixels_per_metre"
        )]
        pixels_per_metre: f32,
        #[serde(default = "default_front_face")]
        face: u8,
        #[serde(default, skip_serializing_if = "is_zero")]
        light_influence: f32,
        #[serde(default = "default_brightness", skip_serializing_if = "is_one")]
        brightness: f32,
        #[serde(default)]
        display_order: i32,
        #[serde(default)]
        ignore_gui_inset: bool,
        #[serde(default = "default_z_index_behavior")]
        z_index_behavior: u8,
        #[serde(default)]
        distance_lower_limit: f32,
        #[serde(default)]
        distance_upper_limit: f32,
        #[serde(default)]
        extents_offset_world_space: [f32; 3],
        #[serde(default)]
        world_offset: [f32; 3],
        #[serde(default)]
        player_to_hide_from: Option<InstanceId>,
    },
    GuiObject {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        components: Vec<GuiComponentRecord>,
        kind: u8,
        position: [GuiUDim; 2],
        size: [GuiUDim; 2],
        anchor_point: [f32; 2],
        #[serde(default)]
        automatic_size: u8,
        rotation_degrees: f32,
        #[serde(default, skip_serializing_if = "is_unskewed")]
        skew: [f32; 2],
        background_color: [f32; 3],
        background_transparency: f32,
        border_color: [f32; 3],
        #[serde(default)]
        border_mode: u8,
        border_size_pixel: i32,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        corner_radii: Option<[f32; 4]>,
        visible: bool,
        active: bool,
        #[serde(default = "default_true")]
        interactable: bool,
        #[serde(default = "default_true")]
        catches_pointer: bool,
        #[serde(default)]
        input_sink: u8,
        #[serde(default, skip_serializing_if = "GuiFocusRecord::is_default")]
        focus: GuiFocusRecord,
        clips_descendants: bool,
        #[serde(default)]
        draggable: bool,
        #[serde(default)]
        layout_order: i32,
        #[serde(default, skip_serializing_if = "is_zero")]
        grow: f32,
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        layout: u8,
        #[serde(default)]
        size_constraint: u8,
        z_index: i32,
        text: Option<GuiText>,
        #[serde(default)]
        image: Option<GuiImage>,
        button: Option<[bool; 2]>,
        #[serde(default)]
        text_box: Option<[bool; 3]>,
        #[serde(default)]
        scrolling: Option<GuiScrolling>,
        #[serde(default)]
        scene: Option<GuiScene>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<GuiVideo>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuiFocusRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focusable: Option<bool>,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub order: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ring: Option<InstanceId>,
    #[serde(skip_serializing_if = "is_true")]
    pub show_ring: bool,
    #[serde(skip_serializing_if = "no_neighbours")]
    pub next: [Option<InstanceId>; 4],
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub scope: u8,
    #[serde(skip_serializing_if = "is_zero_u8")]
    pub arrow_keys: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_descendant: Option<InstanceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<crate::gui::access::GuiAccess>,
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

fn is_true(value: &bool) -> bool {
    *value
}

fn no_neighbours(next: &[Option<InstanceId>; 4]) -> bool {
    next.iter().all(Option::is_none)
}

impl Default for GuiFocusRecord {
    fn default() -> Self {
        Self::kept(&crate::gui::focus::GuiFocus::default(), false)
    }
}

impl GuiFocusRecord {
    pub fn is_default(&self) -> bool {
        *self == Self::kept(&crate::gui::focus::GuiFocus::default(), false)
    }

    pub fn kept(focus: &crate::gui::focus::GuiFocus, takes_focus: bool) -> Self {
        Self {
            focusable: (focus.focusable != takes_focus).then_some(focus.focusable),
            order: focus.order,
            ring: focus.ring,
            show_ring: focus.show_ring,
            next: focus.neighbours(),
            scope: focus.scope.wire_value(),
            arrow_keys: focus.arrow_keys.wire_value(),
            active_descendant: focus.active_descendant,
            access: focus.access.as_deref().cloned(),
        }
    }

    pub fn settings(&self, takes_focus: bool) -> crate::gui::focus::GuiFocus {
        crate::gui::focus::GuiFocus {
            focusable: self.focusable.unwrap_or(takes_focus),
            order: self.order,
            next: crate::gui::focus::GuiFocus::boxed_neighbours(self.next),
            ring: self.ring,
            show_ring: self.show_ring,
            scope: crate::gui::focus::FocusScope::from_wire(self.scope),
            arrow_keys: crate::gui::focus::ArrowKeys::from_wire(self.arrow_keys),
            active_descendant: self.active_descendant,
            access: self
                .access
                .clone()
                .filter(|access| !access.is_default())
                .map(Box::new),
            keys: Box::default(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiComponentRecord {
    pub kind: u8,
    pub fill_direction: u8,
    pub padding: [GuiUDim; 2],
    pub cell_size: [GuiUDim; 2],
    pub cell_padding: [GuiUDim; 2],
    pub page: i32,
    pub padding_left: GuiUDim,
    pub padding_right: GuiUDim,
    pub padding_top: GuiUDim,
    pub padding_bottom: GuiUDim,
    pub scale: f32,
    pub min_size: [f32; 2],
    pub max_size: [f32; 2],
    pub min_text_size: i32,
    pub max_text_size: i32,
    #[serde(default)]
    pub corner_radius: GuiUDim,
    #[serde(default)]
    pub stroke: Option<GuiStrokeRecord>,
    #[serde(default)]
    pub gradient: Option<GuiGradientRecord>,
    #[serde(default)]
    pub shadow: Option<GuiShadowRecord>,
    #[serde(default)]
    pub stack: Option<GuiStackRecord>,
    #[serde(default)]
    pub aspect: Option<GuiAspectRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<GuiBackdropRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<GuiLineRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<GuiEffectRecord>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiEffectRecord {
    pub shader: Option<crate::instance::InstanceId>,
    pub target: u8,
    pub overflow: f32,
    pub duration: f32,
    pub replay: i32,
    pub behind_blur: f32,
    pub progress: f32,
    pub intensity: f32,
    pub speed: f32,
    pub scale: f32,
    pub seed: f32,
    pub origin: [f32; 2],
    pub direction: [f32; 2],
    pub color: [f32; 3],
    pub color2: [f32; 3],
    pub color3: [f32; 3],
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiAspectRecord {
    pub ratio: f32,
    pub aspect_type: u8,
    pub dominant_axis: u8,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiStackRecord {
    pub flow: u8,
    pub gap: GuiUDim,
    pub line_gap: GuiUDim,
    pub align: u8,
    pub justify: u8,
    pub wrap: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiStrokeRecord {
    pub thickness: f32,
    pub color: [f32; 3],
    pub transparency: f32,
    pub apply_mode: u8,
    #[serde(default)]
    pub align: u8,
    #[serde(default, skip_serializing_if = "is_solid")]
    pub dash: [f32; 2],
}

fn is_solid(dash: &[f32; 2]) -> bool {
    dash[0] <= 0.0
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiBackdropRecord {
    pub blur: f32,
    pub saturation: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiLineRecord {
    pub points: Vec<[f32; 2]>,
    pub curved: bool,
    pub closed: bool,
    pub glow: f32,
    pub glow_transparency: f32,
    pub fill_color: [f32; 3],
    pub fill_transparency: f32,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiGradientRecord {
    pub style: u8,
    pub angle: f32,
    pub center: [f32; 2],
    pub radius: f32,
    pub circular: bool,
    pub target: u8,
    pub stops: Vec<[f32; 5]>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiShadowRecord {
    pub color: [f32; 3],
    pub opacity: f32,
    pub blur: f32,
    pub spread: f32,
    pub offset: [f32; 2],
    pub inset: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiScene {
    pub(crate) camera_position: [f32; 3],
    pub(crate) camera_rotation: [f32; 4],
    pub(crate) field_of_view: f32,
    #[serde(default)]
    pub(crate) current_camera: Option<InstanceId>,
    pub(crate) framing: u8,
    pub(crate) framing_padding: f32,
    pub(crate) orbit_speed: f32,
    pub(crate) ambient: [f32; 3],
    pub(crate) light_color: [f32; 3],
    pub(crate) light_direction: [f32; 3],
    pub(crate) brightness: f32,
    #[serde(default = "default_true")]
    pub(crate) environment: bool,
    pub(crate) tint: [f32; 3],
    pub(crate) tint_transparency: f32,
    #[serde(default = "one")]
    pub(crate) resolution: f32,
    #[serde(default)]
    pub(crate) render_mode: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) shows_world: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct GuiVideo {
    #[serde(default)]
    pub(crate) asset: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) autoplay: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) playing: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) looped: bool,
    #[serde(default = "one")]
    pub(crate) volume: f32,
    #[serde(default = "one")]
    pub(crate) speed: f32,
    #[serde(default)]
    pub(crate) position: f64,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub(crate) cue_serial: u32,
    #[serde(default = "white")]
    pub(crate) color: [f32; 3],
    #[serde(default)]
    pub(crate) transparency: f32,
    #[serde(default)]
    pub(crate) scale_type: u32,
    #[serde(default)]
    pub(crate) resample_mode: u8,
    #[serde(default)]
    pub(crate) sound_group: Option<InstanceId>,
    #[serde(default = "default_rolloff_min")]
    pub(crate) rolloff_min_distance: f32,
    #[serde(default = "default_rolloff_max")]
    pub(crate) rolloff_max_distance: f32,
    #[serde(default)]
    pub(crate) rolloff_mode: u8,
}

impl From<&crate::gui::VideoProperties> for GuiVideo {
    fn from(video: &crate::gui::VideoProperties) -> Self {
        Self {
            asset: video.asset.clone(),
            autoplay: video.autoplay,
            playing: video.playing,
            looped: video.looped,
            volume: video.volume,
            speed: video.speed,
            position: video.cue,
            cue_serial: video.cue_serial,
            color: video.color,
            transparency: video.transparency,
            scale_type: video.scale_type,
            resample_mode: video.resample_mode,
            sound_group: video.sound_group,
            rolloff_min_distance: video.rolloff_min_distance,
            rolloff_max_distance: video.rolloff_max_distance,
            rolloff_mode: video.rolloff_mode,
        }
    }
}

impl GuiVideo {
    pub(crate) fn to_properties(&self) -> crate::gui::VideoProperties {
        let mut video = crate::gui::VideoProperties {
            asset: self.asset.clone(),
            autoplay: self.autoplay,
            playing: self.playing,
            looped: self.looped,
            volume: finite_or(self.volume, 1.0).clamp(0.0, 10.0),
            speed: finite_or(self.speed, 1.0).clamp(0.0, 8.0),
            color: self.color,
            transparency: finite_or(self.transparency, 0.0).clamp(0.0, 1.0),
            scale_type: self.scale_type.min(4),
            resample_mode: self.resample_mode.min(1),
            sound_group: self.sound_group,
            rolloff_min_distance: finite_or(self.rolloff_min_distance, 10.0).max(0.0),
            rolloff_max_distance: finite_or(self.rolloff_max_distance, 100.0).max(0.0),
            rolloff_mode: self.rolloff_mode.min(2),
            ..Default::default()
        };
        video.rolloff_max_distance = video.rolloff_max_distance.max(video.rolloff_min_distance);
        video.set_cue(self.position);
        video.cue_serial = self.cue_serial;
        video
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn white() -> [f32; 3] {
    [1.0; 3]
}

fn default_rolloff_min() -> f32 {
    2.8
}

fn default_rolloff_max() -> f32 {
    28.0
}

#[derive(Serialize, Deserialize)]
pub(crate) struct GuiScrolling {
    #[serde(default = "default_true")]
    pub(crate) scrolling_enabled: bool,
    pub(crate) canvas_position: [f32; 2],
    pub(crate) canvas_size: [GuiUDim; 2],
    pub(crate) scroll_bar_thickness: i32,
    #[serde(default = "default_scroll_bar_color")]
    pub(crate) scroll_bar_color: [f32; 3],
    #[serde(default = "default_scroll_bar_opacity")]
    pub(crate) scroll_bar_opacity: f32,
}

fn default_true() -> bool {
    true
}

fn default_canvas_size() -> [f32; 2] {
    [800.0, 600.0]
}

fn default_z_index_behavior() -> u8 {
    1
}

fn default_front_face() -> u8 {
    5
}

fn normalized_quat(value: [f32; 4]) -> glam::Quat {
    let value = glam::Quat::from_array(value);
    if value.is_finite() && value.length_squared() > 1.0e-12 {
        value.normalize()
    } else {
        glam::Quat::IDENTITY
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct GuiText {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) font_weight: u32,
    pub(crate) font_italic: bool,
    #[serde(default)]
    pub(crate) font_mono: bool,
    pub(crate) font_size: u16,
    pub(crate) text_color: [f32; 3],
    pub(crate) text_transparency: f32,
    #[serde(default)]
    pub(crate) text_stroke_color: [f32; 3],
    #[serde(default = "default_full_transparency")]
    pub(crate) text_stroke_transparency: f32,
    pub(crate) text_x_alignment: u32,
    pub(crate) text_y_alignment: u32,
    pub(crate) text_wrapped: bool,
    #[serde(default = "default_text_size")]
    pub(crate) text_size: f32,
    #[serde(default)]
    pub(crate) text_scaled: bool,
    #[serde(default)]
    pub(crate) text_truncate: u8,
    #[serde(default)]
    pub(crate) placeholder: String,
    #[serde(default = "default_placeholder_color")]
    pub(crate) placeholder_color: [f32; 3],
    #[serde(default)]
    pub(crate) rich_text: bool,
    #[serde(default = "unit_scale")]
    pub(crate) line_height: f32,
    #[serde(default)]
    pub(crate) letter_spacing: f32,
    #[serde(default = "default_all_graphemes")]
    pub(crate) max_visible_graphemes: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) font_face: String,
}

fn default_text_size() -> f32 {
    8.0
}

fn default_placeholder_color() -> [f32; 3] {
    [178.0 / 255.0; 3]
}

fn default_scroll_bar_color() -> [f32; 3] {
    [0.55, 0.55, 0.58]
}

fn default_scroll_bar_opacity() -> f32 {
    0.9
}

fn default_all_graphemes() -> i32 {
    -1
}

fn default_full_transparency() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize)]
pub(crate) struct GuiImage {
    pub(crate) image: String,
    pub(crate) image_color: [f32; 3],
    pub(crate) image_transparency: f32,
    pub(crate) image_rect_offset: [f32; 2],
    pub(crate) image_rect_size: [f32; 2],
    pub(crate) scale_type: u32,
    pub(crate) slice_center: [f32; 4],
    #[serde(default = "unit_scale")]
    pub(crate) slice_scale: f32,
    #[serde(default)]
    pub(crate) tile_size: [GuiUDim; 2],
    #[serde(default)]
    pub(crate) resample_mode: u8,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct GuiUDim {
    pub(crate) scale: f32,
    pub(crate) offset: i32,
}

fn default_pixels_per_metre() -> f32 {
    crate::gui::DEFAULT_PIXELS_PER_METRE
}

fn is_default_pixels_per_metre(value: &f32) -> bool {
    *value == crate::gui::DEFAULT_PIXELS_PER_METRE
}

fn default_brightness() -> f32 {
    1.0
}

fn is_one(value: &f32) -> bool {
    *value == 1.0
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

fn is_unskewed(skew: &[f32; 2]) -> bool {
    *skew == [0.0; 2]
}
