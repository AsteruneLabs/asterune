use glam::{Quat, Vec3};

use super::{
    Align, BackdropBlur, ColorStop, Flow, GradientStyle, GuiDecor, GuiEffect, GuiLayerKind,
    GuiLayoutKind, GuiObjectKind, Justify, LayoutMode, PaintTarget, ShadowCast, StrokeAlign,
    TextBoxProperties, TextProperties,
};
use crate::enums::{SCENE_FRAMING_FIT, SCENE_RENDER_ON_CHANGE};
use crate::instance::InstanceId;
use crate::reflection::UDimValue;

#[derive(Clone, Debug, PartialEq)]
pub struct ImageProperties {
    pub image: String,
    pub image_color: [f32; 3],
    pub image_transparency: f32,
    pub image_rect_offset: [f32; 2],
    pub image_rect_size: [f32; 2],
    pub scale_type: u32,
    pub slice_center: [f32; 4],
    pub slice_scale: f32,
    pub tile_size: [UDimValue; 2],
    pub resample_mode: u8,
}

impl Default for ImageProperties {
    fn default() -> Self {
        Self {
            image: String::new(),
            slice_scale: 1.0,
            tile_size: [
                UDimValue {
                    scale: 1.0,
                    offset: 0,
                },
                UDimValue {
                    scale: 1.0,
                    offset: 0,
                },
            ],
            resample_mode: 0,
            image_color: [1.0; 3],
            image_transparency: 0.0,
            image_rect_offset: [0.0; 2],
            image_rect_size: [0.0; 2],
            scale_type: 0,
            slice_center: [0.0; 4],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ButtonProperties {
    pub auto_button_color: bool,
    pub modal: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScrollingProperties {
    pub scrolling_enabled: bool,
    pub canvas_position: [f32; 2],
    pub canvas_size: [UDimValue; 2],
    pub scroll_bar_thickness: i32,
    pub scroll_bar_color: [f32; 3],
    pub scroll_bar_opacity: f32,
}

impl Default for ScrollingProperties {
    fn default() -> Self {
        Self {
            scrolling_enabled: true,
            canvas_position: [0.0, 0.0],
            canvas_size: [UDimValue {
                scale: 0.0,
                offset: 0,
            }; 2],
            scroll_bar_thickness: 12,
            scroll_bar_color: [0.55, 0.55, 0.58],
            scroll_bar_opacity: 0.9,
        }
    }
}

impl ScrollingProperties {
    pub fn canvas_extent(&self, view: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|axis| {
            (view[axis] * self.canvas_size[axis].scale + self.canvas_size[axis].offset as f32)
                .max(view[axis])
        })
    }

    pub fn scroll_by(&mut self, delta: [f32; 2], view: [f32; 2]) {
        let canvas = self.canvas_extent(view);
        for axis in 0..2 {
            self.canvas_position[axis] = (self.canvas_position[axis] + delta[axis])
                .clamp(0.0, (canvas[axis] - view[axis]).max(0.0));
        }
    }
}

impl Default for ButtonProperties {
    fn default() -> Self {
        Self {
            auto_button_color: true,
            modal: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneProperties {
    pub camera_position: Vec3,
    pub camera_rotation: Quat,
    pub field_of_view: f32,
    pub current_camera: Option<InstanceId>,
    pub framing: u8,
    pub framing_padding: f32,
    pub orbit_speed: f32,
    pub orbit_angle: f32,
    pub ambient: [f32; 3],
    pub light_color: [f32; 3],
    pub light_direction: Vec3,
    pub brightness: f32,
    pub environment: bool,
    pub tint: [f32; 3],
    pub tint_transparency: f32,
    pub resolution: f32,
    pub render_mode: u8,
    pub redraw_request: u32,
    pub shows_world: bool,
}

impl Default for SceneProperties {
    fn default() -> Self {
        Self {
            camera_position: Vec3::new(0.0, 0.0, 0.0),
            camera_rotation: Quat::from_euler(
                glam::EulerRot::YXZ,
                (-27.0_f32).to_radians(),
                (-20.0_f32).to_radians(),
                0.0,
            ),
            field_of_view: 30.0,
            current_camera: None,
            framing: SCENE_FRAMING_FIT,
            framing_padding: 1.18,
            orbit_speed: 24.0,
            orbit_angle: 0.0,
            ambient: [0.34, 0.35, 0.38],
            light_color: [1.0, 0.97, 0.92],
            light_direction: Vec3::new(0.45, -0.72, -0.53),
            brightness: 2.0,
            environment: true,
            tint: [1.0; 3],
            tint_transparency: 0.0,
            resolution: 1.0,
            render_mode: SCENE_RENDER_ON_CHANGE,
            shows_world: false,
            redraw_request: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoProperties {
    pub asset: String,
    pub autoplay: bool,
    pub autoplayed: bool,
    pub playing: bool,
    pub looped: bool,
    pub volume: f32,
    pub speed: f32,
    pub position: f64,
    pub cue: f64,
    pub cue_serial: u32,
    pub laps: u64,
    pub duration: f64,
    pub resolution: [u32; 2],
    pub frame_rate: f32,
    pub status: u8,
    pub failure: String,
    pub announced: u8,
    pub probed: String,
    pub color: [f32; 3],
    pub transparency: f32,
    pub scale_type: u32,
    pub resample_mode: u8,
    pub sound_group: Option<InstanceId>,
    pub rolloff_min_distance: f32,
    pub rolloff_max_distance: f32,
    pub rolloff_mode: u8,
}

impl Default for VideoProperties {
    fn default() -> Self {
        Self {
            asset: String::new(),
            autoplay: false,
            autoplayed: false,
            playing: false,
            looped: false,
            volume: 1.0,
            speed: 1.0,
            position: 0.0,
            cue: 0.0,
            cue_serial: 0,
            laps: 0,
            duration: 0.0,
            resolution: [0, 0],
            frame_rate: 0.0,
            status: 0,
            failure: String::new(),
            announced: 0,
            probed: String::new(),
            color: [1.0; 3],
            transparency: 0.0,
            scale_type: 0,
            resample_mode: 0,
            sound_group: None,
            rolloff_min_distance: 2.8,
            rolloff_max_distance: 28.0,
            rolloff_mode: 0,
        }
    }
}

impl VideoProperties {
    pub fn timeline(&self) -> f64 {
        self.laps as f64 * self.duration.max(0.0) + self.position
    }

    pub fn cue_to(&mut self, position: f64) {
        self.set_cue(position);
        self.cue_serial = self.cue_serial.wrapping_add(1);
    }

    pub fn set_cue(&mut self, position: f64) {
        let limit = if self.duration > 0.0 {
            self.duration
        } else {
            f64::MAX
        };
        let position = if position.is_finite() { position } else { 0.0 };
        self.position = position.clamp(0.0, limit);
        self.cue = self.position;
        self.laps = 0;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiObjectComponent {
    pub kind: GuiObjectKind,
    pub position: [UDimValue; 2],
    pub size: [UDimValue; 2],
    pub anchor_point: [f32; 2],
    pub automatic_size: u8,
    pub rotation_degrees: f32,
    pub skew: [f32; 2],
    pub background_color: [f32; 3],
    pub background_transparency: f32,
    pub opacity: f32,
    pub border_color: [f32; 3],
    pub border_mode: u8,
    pub border_size_pixel: i32,
    pub corner_radius: f32,
    pub corner_radii: Option<[f32; 4]>,
    pub visible: bool,
    pub active: bool,
    pub interactable: bool,
    pub catches_pointer: bool,
    pub input_sink: u8,
    pub gui_state: u8,
    pub focus: crate::gui::focus::GuiFocus,
    pub clips_descendants: bool,
    pub draggable: bool,
    pub layout_order: i32,
    pub grow: f32,
    pub layout: LayoutMode,
    pub size_constraint: u8,
    pub z_index: i32,
    pub text: Option<Box<TextProperties>>,
    pub image: Option<Box<ImageProperties>>,
    pub button: Option<ButtonProperties>,
    pub text_box: Option<TextBoxProperties>,
    pub scrolling: Option<ScrollingProperties>,
    pub scene: Option<Box<SceneProperties>>,
    pub video: Option<Box<VideoProperties>>,
    pub decor: Option<Box<GuiDecor>>,
    pub components: GuiComponents,
}

impl GuiObjectComponent {
    pub fn radii(&self) -> [f32; 4] {
        self.corner_radii
            .unwrap_or([self.corner_radius; 4])
            .map(|radius| radius.max(0.0))
    }

    pub fn new(kind: GuiObjectKind) -> Self {
        let text = match kind {
            GuiObjectKind::Frame | GuiObjectKind::ImageLabel | GuiObjectKind::ImageButton => None,
            GuiObjectKind::TextLabel => Some(Box::new(TextProperties::new("Label"))),
            GuiObjectKind::TextButton => Some(Box::new(TextProperties::new("Button"))),
            GuiObjectKind::TextBox => Some(Box::new(TextProperties::new(""))),
            GuiObjectKind::ScrollingFrame => None,
            GuiObjectKind::SceneFrame | GuiObjectKind::VideoFrame => None,
        };
        Self {
            kind,
            position: [UDimValue {
                scale: 0.0,
                offset: 0,
            }; 2],
            size: [UDimValue {
                scale: 0.0,
                offset: 0,
            }; 2],
            anchor_point: [0.0, 0.0],
            automatic_size: 0,
            rotation_degrees: 0.0,
            skew: [0.0; 2],
            background_color: Vec3::new(163.0 / 255.0, 162.0 / 255.0, 165.0 / 255.0).to_array(),
            background_transparency: 0.0,
            opacity: 1.0,
            border_color: Vec3::new(27.0 / 255.0, 42.0 / 255.0, 53.0 / 255.0).to_array(),
            border_mode: 0,
            border_size_pixel: 1,
            corner_radius: 0.0,
            corner_radii: None,
            visible: true,
            active: matches!(
                kind,
                GuiObjectKind::ImageButton
                    | GuiObjectKind::TextButton
                    | GuiObjectKind::TextBox
                    | GuiObjectKind::ScrollingFrame
            ),
            interactable: true,
            catches_pointer: true,
            input_sink: 0,
            gui_state: 0,
            focus: crate::gui::focus::GuiFocus::for_class(matches!(
                kind,
                GuiObjectKind::ImageButton | GuiObjectKind::TextButton | GuiObjectKind::TextBox
            )),
            clips_descendants: false,
            draggable: false,
            layout_order: 0,
            grow: 0.0,
            layout: LayoutMode::Flow,
            size_constraint: 0,
            z_index: 1,
            text,
            image: matches!(kind, GuiObjectKind::ImageLabel | GuiObjectKind::ImageButton)
                .then(Box::default),
            button: matches!(kind, GuiObjectKind::ImageButton | GuiObjectKind::TextButton)
                .then(ButtonProperties::default),
            text_box: (kind == GuiObjectKind::TextBox).then(TextBoxProperties::default),
            scrolling: (kind == GuiObjectKind::ScrollingFrame).then(ScrollingProperties::default),
            scene: (kind == GuiObjectKind::SceneFrame).then(Box::default),
            video: (kind == GuiObjectKind::VideoFrame).then(Box::default),
            decor: None,
            components: GuiComponents::default(),
        }
    }
}

impl Default for GuiObjectComponent {
    fn default() -> Self {
        Self::new(GuiObjectKind::Frame)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiLayerComponent {
    pub kind: GuiLayerKind,
    pub enabled: bool,
    pub active: bool,
    pub always_on_top: bool,
    pub adornee: Option<InstanceId>,
    pub size: [UDimValue; 2],
    pub view_offset: [f32; 3],
    pub extents_offset: [f32; 3],
    pub size_offset: [f32; 2],
    pub canvas_size: [f32; 2],
    pub sizing_mode: u8,
    pub pixels_per_metre: f32,
    pub face: u8,
    pub light_influence: f32,
    pub brightness: f32,
    pub display_order: i32,
    pub ignore_gui_inset: bool,
    pub z_index_behavior: u8,
    pub distance_lower_limit: f32,
    pub distance_upper_limit: f32,
    pub extents_offset_world_space: [f32; 3],
    pub world_offset: [f32; 3],
    pub player_to_hide_from: Option<InstanceId>,
    pub components: GuiComponents,
}

pub const BUILT_IN_UI_COUNT: usize = 5;

impl Default for GuiLayerComponent {
    fn default() -> Self {
        Self {
            kind: GuiLayerKind::Screen,
            display_order: 0,
            ignore_gui_inset: false,
            z_index_behavior: 1,
            distance_lower_limit: 0.0,
            distance_upper_limit: 0.0,
            extents_offset_world_space: [0.0; 3],
            world_offset: [0.0; 3],
            player_to_hide_from: None,
            enabled: true,
            active: false,
            always_on_top: false,
            adornee: None,
            size: [
                UDimValue {
                    scale: 0.0,
                    offset: 200,
                },
                UDimValue {
                    scale: 0.0,
                    offset: 50,
                },
            ],
            view_offset: [0.0; 3],
            extents_offset: [0.0; 3],
            size_offset: [0.0; 2],
            canvas_size: [800.0, 600.0],
            sizing_mode: SURFACE_SIZING_FIXED,
            pixels_per_metre: DEFAULT_PIXELS_PER_METRE,
            face: 5,
            light_influence: 0.0,
            brightness: 1.0,
            components: GuiComponents::default(),
        }
    }
}

pub const SURFACE_SIZING_FIXED: u8 = 0;
pub const SURFACE_SIZING_PIXELS_PER_METER: u8 = 1;
pub const DEFAULT_PIXELS_PER_METRE: f32 = 178.57;

impl GuiLayerComponent {
    pub fn surface_canvas(&self, face: [f32; 2]) -> [f32; 2] {
        if self.sizing_mode == SURFACE_SIZING_PIXELS_PER_METER {
            let density = self.pixels_per_metre.max(1.0e-3);
            return face.map(|metres| (metres.max(0.0) * density).clamp(1.0, 8192.0));
        }
        [
            if self.canvas_size[0] > 0.0 {
                self.canvas_size[0]
            } else {
                800.0
            },
            if self.canvas_size[1] > 0.0 {
                self.canvas_size[1]
            } else {
                600.0
            },
        ]
    }

    pub fn new(kind: GuiLayerKind) -> Self {
        Self {
            kind,
            active: matches!(kind, GuiLayerKind::Surface),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiLayoutComponent {
    pub stamp: u64,
    pub kind: GuiLayoutKind,
    pub fill_direction: u8,
    pub padding: [UDimValue; 2],
    pub cell_size: [UDimValue; 2],
    pub cell_padding: [UDimValue; 2],
    pub page: i32,
    pub padding_left: UDimValue,
    pub padding_right: UDimValue,
    pub padding_top: UDimValue,
    pub padding_bottom: UDimValue,
    pub scale: f32,
    pub min_size: [f32; 2],
    pub max_size: [f32; 2],
    pub min_text_size: i32,
    pub max_text_size: i32,
    pub aspect_ratio: f32,
    pub aspect_type: u8,
    pub dominant_axis: u8,
    pub corner_radius: UDimValue,
    pub stroke_thickness: f32,
    pub stroke_color: [f32; 3],
    pub stroke_transparency: f32,
    pub apply_stroke_mode: u8,
    pub stroke_align: StrokeAlign,
    pub gradient_style: GradientStyle,
    pub gradient_angle: f32,
    pub gradient_center: [f32; 2],
    pub gradient_radius: f32,
    pub gradient_circular: bool,
    pub gradient_target: PaintTarget,
    pub gradient_stops: Vec<ColorStop>,
    pub shadow: ShadowCast,
    pub stroke_dash: [f32; 2],
    pub line_points: Vec<[f32; 2]>,
    pub line_curved: bool,
    pub line_closed: bool,
    pub fill_color: [f32; 3],
    pub fill_transparency: f32,
    pub glow: f32,
    pub glow_transparency: f32,
    pub backdrop: BackdropBlur,
    pub effect: GuiEffect,
    pub flow: Flow,
    pub gap: UDimValue,
    pub align: Align,
    pub justify: Justify,
    pub wrap: bool,
    pub line_gap: UDimValue,
    pub enabled: bool,
}

impl GuiLayoutComponent {
    pub fn new(kind: GuiLayoutKind) -> Self {
        let zero = UDimValue {
            scale: 0.0,
            offset: 0,
        };
        Self {
            stamp: 0,
            kind,
            fill_direction: 1,
            padding: [zero; 2],
            cell_size: [
                UDimValue {
                    scale: 0.0,
                    offset: 100,
                },
                UDimValue {
                    scale: 0.0,
                    offset: 100,
                },
            ],
            cell_padding: [zero; 2],
            page: 0,
            padding_left: zero,
            padding_right: zero,
            padding_top: zero,
            padding_bottom: zero,
            scale: 1.0,
            aspect_ratio: 1.0,
            aspect_type: 0,
            dominant_axis: 1,
            corner_radius: UDimValue {
                scale: 0.0,
                offset: 8,
            },
            stroke_thickness: match kind {
                GuiLayoutKind::Outline | GuiLayoutKind::Line => 2.0,
                _ => 1.0,
            },
            stroke_color: match kind {
                GuiLayoutKind::Outline => [0.25, 0.55, 1.0],
                GuiLayoutKind::Line => [1.0; 3],
                _ => [0.0; 3],
            },
            stroke_transparency: 0.0,
            apply_stroke_mode: 0,
            stroke_align: StrokeAlign::Inside,
            gradient_style: GradientStyle::Linear,
            gradient_angle: 90.0,
            gradient_center: [0.5, 0.5],
            gradient_radius: 0.5,
            gradient_circular: false,
            gradient_target: PaintTarget::Fill,
            gradient_stops: Vec::new(),
            shadow: if kind == GuiLayoutKind::InnerShadow {
                ShadowCast::inner()
            } else {
                ShadowCast::default()
            },
            stroke_dash: [0.0; 2],
            line_points: Vec::new(),
            line_curved: false,
            line_closed: false,
            fill_color: [1.0; 3],
            fill_transparency: 1.0,
            glow: 0.0,
            glow_transparency: 0.6,
            backdrop: BackdropBlur::default(),
            effect: GuiEffect::default(),
            flow: Flow::Row,
            gap: zero,
            align: Align::Start,
            justify: Justify::Start,
            wrap: false,
            line_gap: zero,
            enabled: true,
            min_size: [0.0; 2],
            max_size: [f32::MAX; 2],
            min_text_size: 1,
            max_text_size: 100,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiComponents(Vec<GuiLayoutComponent>);

impl GuiComponents {
    pub fn get(&self, kind: GuiLayoutKind) -> Option<&GuiLayoutComponent> {
        self.0.iter().find(|component| component.kind == kind)
    }

    pub fn get_mut(&mut self, kind: GuiLayoutKind) -> Option<&mut GuiLayoutComponent> {
        self.0.iter_mut().find(|component| component.kind == kind)
    }

    pub fn has(&self, kind: GuiLayoutKind) -> bool {
        self.get(kind).is_some()
    }

    pub fn insert(&mut self, component: GuiLayoutComponent) -> Option<GuiLayoutComponent> {
        match self
            .0
            .binary_search_by_key(&component.kind, |held| held.kind)
        {
            Ok(at) => Some(std::mem::replace(&mut self.0[at], component)),
            Err(at) => {
                self.0.insert(at, component);
                None
            }
        }
    }

    pub fn remove(&mut self, kind: GuiLayoutKind) -> Option<GuiLayoutComponent> {
        let at = self.0.iter().position(|component| component.kind == kind)?;
        Some(self.0.remove(at))
    }

    pub fn iter(&self) -> impl Iterator<Item = &GuiLayoutComponent> {
        self.0.iter()
    }

    pub fn kinds(&self) -> impl Iterator<Item = GuiLayoutKind> + '_ {
        self.0.iter().map(|component| component.kind)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}
