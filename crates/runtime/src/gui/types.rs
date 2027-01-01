#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuiObjectKind {
    Frame,
    ImageLabel,
    ImageButton,
    TextLabel,
    TextButton,
    TextBox,
    ScrollingFrame,
    SceneFrame,
    VideoFrame,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuiLayerKind {
    Screen,
    Billboard,
    Surface,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub enum GuiLayoutKind {
    Layout,
    Padding,
    Scale,
    SizeConstraint,
    TextSizeConstraint,
    AspectRatioConstraint,
    Corner,
    Stroke,
    Outline,
    Gradient,
    Shadow,
    InnerShadow,
    Backdrop,
    Line,
    Effect,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LayoutMode {
    #[default]
    Flow,
    Free,
}

impl LayoutMode {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Flow => 0,
            Self::Free => 1,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Flow),
            1 => Some(Self::Free),
            _ => None,
        }
    }

    pub const fn is_in_flow(self) -> bool {
        matches!(self, Self::Flow)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Flow {
    #[default]
    Row,
    Column,
    RowReverse,
    ColumnReverse,
    Grid,
    Pages,
}

impl Flow {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Row => 0,
            Self::Column => 1,
            Self::RowReverse => 2,
            Self::ColumnReverse => 3,
            Self::Grid => 4,
            Self::Pages => 5,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Row),
            1 => Some(Self::Column),
            2 => Some(Self::RowReverse),
            3 => Some(Self::ColumnReverse),
            4 => Some(Self::Grid),
            5 => Some(Self::Pages),
            _ => None,
        }
    }

    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::Row | Self::RowReverse)
    }

    pub const fn is_reversed(self) -> bool {
        matches!(self, Self::RowReverse | Self::ColumnReverse)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

impl Align {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Start => 0,
            Self::Center => 1,
            Self::End => 2,
            Self::Stretch => 3,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Start),
            1 => Some(Self::Center),
            2 => Some(Self::End),
            3 => Some(Self::Stretch),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl Justify {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Start => 0,
            Self::Center => 1,
            Self::End => 2,
            Self::SpaceBetween => 3,
            Self::SpaceAround => 4,
            Self::SpaceEvenly => 5,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Start),
            1 => Some(Self::Center),
            2 => Some(Self::End),
            3 => Some(Self::SpaceBetween),
            4 => Some(Self::SpaceAround),
            5 => Some(Self::SpaceEvenly),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GradientStyle {
    #[default]
    Linear,
    Radial,
    Angular,
}

impl GradientStyle {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Linear => 0,
            Self::Radial => 1,
            Self::Angular => 2,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Linear),
            1 => Some(Self::Radial),
            2 => Some(Self::Angular),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PaintTarget {
    #[default]
    Fill,
    Stroke,
    Both,
}

impl PaintTarget {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Fill => 0,
            Self::Stroke => 1,
            Self::Both => 2,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Fill),
            1 => Some(Self::Stroke),
            2 => Some(Self::Both),
            _ => None,
        }
    }

    pub const fn paints_fill(self) -> bool {
        matches!(self, Self::Fill | Self::Both)
    }

    pub const fn paints_stroke(self) -> bool {
        matches!(self, Self::Stroke | Self::Both)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StrokeAlign {
    #[default]
    Inside,
    Center,
    Outside,
}

impl StrokeAlign {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Inside => 0,
            Self::Center => 1,
            Self::Outside => 2,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Inside),
            1 => Some(Self::Center),
            2 => Some(Self::Outside),
            _ => None,
        }
    }

    pub fn centerline(self, thickness: f32) -> f32 {
        match self {
            Self::Inside => -thickness * 0.5,
            Self::Center => 0.0,
            Self::Outside => thickness * 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    pub at: f32,
    pub color: [f32; 3],
    pub opacity: f32,
}

impl ColorStop {
    pub fn new(at: f32, color: [f32; 3]) -> Self {
        Self {
            at,
            color,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GradientPaint {
    pub style: GradientStyle,
    pub angle_degrees: f32,
    pub center: [f32; 2],
    pub radius: f32,
    pub aspect: f32,
    pub stops: Vec<ColorStop>,
}

impl Default for GradientPaint {
    fn default() -> Self {
        Self {
            style: GradientStyle::Linear,
            angle_degrees: 90.0,
            center: [0.5, 0.5],
            radius: 0.5,
            aspect: 1.0,
            stops: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowCast {
    pub color: [f32; 3],
    pub opacity: f32,
    pub blur: f32,
    pub spread: f32,
    pub offset: [f32; 2],
    pub inset: bool,
}

impl ShadowCast {
    pub fn inner() -> Self {
        Self {
            color: [1.0; 3],
            opacity: 0.2,
            blur: 0.0,
            spread: 0.0,
            offset: [0.0, 1.0],
            inset: true,
        }
    }
}

impl Default for ShadowCast {
    fn default() -> Self {
        Self {
            color: [0.0; 3],
            opacity: 0.35,
            blur: 16.0,
            spread: 0.0,
            offset: [0.0, 4.0],
            inset: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropBlur {
    pub blur: f32,
    pub saturation: f32,
}

impl Default for BackdropBlur {
    fn default() -> Self {
        Self {
            blur: 16.0,
            saturation: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum EffectTarget {
    #[default]
    Fill,
    Text,
    Image,
    Layer,
}

impl EffectTarget {
    pub const fn wire_value(self) -> u8 {
        match self {
            Self::Fill => 0,
            Self::Text => 1,
            Self::Image => 2,
            Self::Layer => 3,
        }
    }

    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Fill),
            1 => Some(Self::Text),
            2 => Some(Self::Image),
            3 => Some(Self::Layer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuiEffect {
    pub shader: Option<crate::instance::InstanceId>,
    pub target: EffectTarget,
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

impl Default for GuiEffect {
    fn default() -> Self {
        Self {
            shader: None,
            target: EffectTarget::Fill,
            overflow: 0.0,
            duration: 1.0,
            replay: 0,
            behind_blur: 16.0,
            progress: 0.0,
            intensity: 1.0,
            speed: 1.0,
            scale: 1.0,
            seed: 0.0,
            origin: [0.5, 0.5],
            direction: [1.0, 0.0],
            color: [1.0, 1.0, 1.0],
            color2: [0.35, 0.55, 1.0],
            color3: [0.8, 0.35, 1.0],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuiDecor {
    pub fill_gradient: Option<GradientPaint>,
    pub stroke_gradient: Option<GradientPaint>,
    pub stroke_align: StrokeAlign,
    pub stroke_opacity: f32,
    pub stroke_dash: [f32; 2],
    pub shadows: Vec<ShadowCast>,
    pub backdrop: Option<BackdropBlur>,
    pub line: Option<std::sync::Arc<GuiLinePaint>>,
    pub effect: Option<GuiEffect>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuiLinePaint {
    pub points: Vec<[f32; 2]>,
    pub curved: bool,
    pub closed: bool,
    pub thickness: f32,
    pub color: [f32; 3],
    pub opacity: f32,
    pub stops: Vec<ColorStop>,
    pub dash: [f32; 2],
    pub glow: f32,
    pub glow_opacity: f32,
    pub fill: [f32; 3],
    pub fill_opacity: f32,
}
