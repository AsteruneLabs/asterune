pub const POSE_EASING_STYLES: &[(&str, u32)] = &[
    ("Linear", 0),
    ("Constant", 1),
    ("Elastic", 2),
    ("Cubic", 3),
    ("Bounce", 4),
];

pub const POSE_EASING_DIRECTIONS: &[(&str, u32)] = &[("Out", 0), ("InOut", 1), ("In", 2)];

pub const GRAVITY_FIELD_SHAPES: &[(&str, u32)] = &[("Ball", 0), ("Box", 1)];
pub const HIGHLIGHT_SHAPES: &[(&str, u32)] = &[("Box", 0), ("Ball", 1)];
pub const GRAVITY_FALLOFFS: &[(&str, u32)] = &[("None", 0), ("Linear", 1), ("InverseSquare", 2)];

pub const COLLIDER_SHAPES: &[(&str, u32)] = &[
    ("Box", 0),
    ("Ball", 1),
    ("Capsule", 2),
    ("Cylinder", 3),
    ("Wedge", 4),
];
pub const COLLISION_FIDELITIES: &[(&str, u32)] = &[("Exact", 0), ("Box", 1), ("Hull", 2)];

pub const CAMERA_PROJECTIONS: &[(&str, u32)] = &[("Perspective", 0), ("Orthographic", 1)];

pub const CAMERA_BLEND_STYLES: &[(&str, u32)] =
    &[("Default", 0), ("Cut", 1), ("EaseInOut", 2), ("Linear", 3)];

pub const IMPULSE_SHAPES: &[(&str, u32)] = &[("Bump", 0), ("Explosion", 1), ("Rumble", 2)];

macro_rules! materials {
    ($($name:ident: $category:ident, $physics:expr,)*) => {
        pub const MATERIALS: &[(&str, u32)] = &{
            const NAMES: &[&str] = &[$(stringify!($name)),*];
            let mut out = [("", 0u32); NAMES.len()];
            let mut index = 0;
            while index < NAMES.len() {
                out[index] = (NAMES[index], index as u32);
                index += 1;
            }
            out
        };
        const MATERIAL_CATEGORY_OF: &[MaterialCategory] = &[$(MaterialCategory::$category),*];
        const MATERIAL_PHYSICS: &[PhysicalProperties] = &[$($physics),*];
    };
}

materials! {
    Plastic: Basic, physical(700.0, 0.300, 0.500, 1.0, 1.0),
    GlossyPlastic: Basic, physical(700.0, 0.200, 0.500, 1.0, 1.0),
    Glow: Basic, physical(700.0, 0.300, 0.200, 1.0, 1.0),
    Rubber: Basic, physical(1100.0, 1.000, 0.700, 2.0, 2.0),
    Glass: Basic, physical(2500.0, 0.250, 0.200, 1.0, 1.0),
    Ceramic: Basic, physical(2300.0, 0.300, 0.200, 1.0, 1.0),
    Paper: Basic, physical(800.0, 0.400, 0.080, 1.0, 1.0),
    Cardboard: Basic, physical(180.0, 0.500, 0.100, 1.0, 1.0),
    Wood: Wood, physical(350.0, 0.480, 0.200, 1.0, 1.0),
    WoodPlanks: Wood, physical(350.0, 0.480, 0.200, 1.0, 1.0),
    Parquet: Wood, physical(700.0, 0.350, 0.220, 1.0, 1.0),
    Plywood: Wood, physical(550.0, 0.450, 0.200, 1.0, 1.0),
    Bark: Wood, physical(600.0, 0.600, 0.150, 2.0, 1.0),
    Cork: Wood, physical(240.0, 0.550, 0.350, 2.0, 1.0),
    Wicker: Wood, physical(350.0, 0.500, 0.200, 1.0, 1.0),
    Concrete: Building, physical(2403.0, 0.700, 0.200, 0.3, 1.0),
    Brick: Building, physical(1922.0, 0.800, 0.150, 0.3, 1.0),
    Plaster: Building, physical(1100.0, 0.500, 0.100, 1.0, 1.0),
    Stucco: Building, physical(1500.0, 0.650, 0.100, 1.0, 1.0),
    Tiles: Building, physical(2400.0, 0.400, 0.150, 1.0, 1.0),
    Terracotta: Building, physical(2000.0, 0.550, 0.120, 1.0, 1.0),
    RoofShingles: Building, physical(1900.0, 0.600, 0.120, 1.0, 1.0),
    Asphalt: Building, physical(2360.0, 0.800, 0.200, 0.3, 1.0),
    Pavers: Building, physical(2500.0, 0.550, 0.150, 1.0, 1.0),
    Cobblestone: Building, physical(2691.0, 0.500, 0.170, 1.0, 1.0),
    Marble: Stone, physical(2563.0, 0.200, 0.170, 1.0, 1.0),
    Granite: Stone, physical(2691.0, 0.400, 0.200, 1.0, 1.0),
    Slate: Stone, physical(2691.0, 0.400, 0.200, 1.0, 1.0),
    Limestone: Stone, physical(2691.0, 0.500, 0.150, 1.0, 1.0),
    Sandstone: Stone, physical(2691.0, 0.500, 0.150, 5.0, 1.0),
    Basalt: Stone, physical(2691.0, 0.700, 0.150, 0.3, 1.0),
    Rock: Stone, physical(2691.0, 0.500, 0.170, 1.0, 1.0),
    Obsidian: Stone, physical(2550.0, 0.300, 0.180, 1.0, 1.0),
    Crystal: Stone, physical(2650.0, 0.200, 0.250, 1.0, 1.0),
    Metal: Metal, physical(7850.0, 0.400, 0.250, 1.0, 1.0),
    BrushedMetal: Metal, physical(7850.0, 0.400, 0.250, 1.0, 1.0),
    Chrome: Metal, physical(7850.0, 0.250, 0.300, 1.0, 1.0),
    PaintedMetal: Metal, physical(7850.0, 0.400, 0.250, 1.0, 1.0),
    CorrugatedMetal: Metal, physical(7850.0, 0.400, 0.250, 1.0, 1.0),
    TreadPlate: Metal, physical(7850.0, 0.350, 0.250, 1.0, 1.0),
    Rust: Metal, physical(5240.0, 0.750, 0.150, 1.0, 1.0),
    Copper: Metal, physical(8960.0, 0.400, 0.250, 1.0, 1.0),
    Gold: Metal, physical(19300.0, 0.400, 0.200, 1.0, 1.0),
    Chainlink: Metal, physical(7850.0, 0.350, 0.400, 1.0, 1.0),
    Grass: Nature, physical(900.0, 0.400, 0.100, 1.0, 1.0),
    Ground: Nature, physical(900.0, 0.450, 0.100, 1.0, 1.0),
    Mud: Nature, physical(900.0, 0.300, 0.070, 3.0, 1.0),
    Sand: Nature, physical(1602.0, 0.500, 0.050, 5.0, 1.0),
    Gravel: Nature, physical(1680.0, 0.700, 0.100, 3.0, 1.0),
    Moss: Nature, physical(400.0, 0.500, 0.100, 2.0, 1.0),
    Foliage: Nature, physical(300.0, 0.450, 0.150, 2.0, 1.0),
    Snow: Nature, physical(900.0, 0.300, 0.100, 3.0, 1.0),
    Ice: Nature, physical(919.0, 0.020, 0.150, 3.0, 1.0),
    Lava: Nature, physical(2691.0, 0.650, 0.150, 1.0, 1.0),
    Hay: Nature, physical(150.0, 0.600, 0.100, 2.0, 1.0),
    Thatch: Nature, physical(200.0, 0.600, 0.100, 2.0, 1.0),
    Fabric: Fabric, physical(700.0, 0.350, 0.050, 1.0, 1.0),
    Denim: Fabric, physical(600.0, 0.500, 0.100, 1.0, 1.0),
    Wool: Fabric, physical(400.0, 0.600, 0.100, 2.0, 1.0),
    Carpet: Fabric, physical(300.0, 0.650, 0.100, 2.0, 1.0),
    Leather: Fabric, physical(900.0, 0.550, 0.200, 1.0, 1.0),
    Water: Special, physical(1000.0, 0.005, 0.010, 1.0, 1.0),
    Air: Special, physical(1.0, 0.010, 0.010, 1.0, 1.0),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialCategory {
    Basic,
    Wood,
    Building,
    Stone,
    Metal,
    Nature,
    Fabric,
    Special,
}

impl MaterialCategory {
    pub const ALL: [Self; 8] = [
        Self::Basic,
        Self::Wood,
        Self::Building,
        Self::Stone,
        Self::Metal,
        Self::Nature,
        Self::Fabric,
        Self::Special,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Wood => "Wood",
            Self::Building => "Building",
            Self::Stone => "Stone",
            Self::Metal => "Metal",
            Self::Nature => "Nature",
            Self::Fabric => "Fabric",
            Self::Special => "Special",
        }
    }
}

pub fn material_category(wire_id: u8) -> MaterialCategory {
    MATERIAL_CATEGORY_OF
        .get(usize::from(wire_id))
        .copied()
        .unwrap_or(MaterialCategory::Special)
}

pub fn material_id(name: &str) -> Option<u8> {
    MATERIALS
        .iter()
        .position(|(known, _)| *known == name)
        .map(|index| index as u8)
}

pub const MATERIAL_ID_LIMIT: usize = 256;

pub const CHARACTER_COLLISION_TYPES: &[(&str, u32)] = &[("OuterBox", 0), ("InnerBox", 1)];

pub const MATERIAL_PLASTIC: u8 = 0;
pub const MATERIAL_GLOW: u8 = 2;
pub const MATERIAL_WATER: u8 = 61;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalProperties {
    pub density: f32,
    pub friction: f32,
    pub elasticity: f32,
    pub friction_weight: f32,
    pub elasticity_weight: f32,
}

pub const PLASTIC_DENSITY: f32 = 700.0;

const fn physical(
    density: f32,
    friction: f32,
    elasticity: f32,
    friction_weight: f32,
    elasticity_weight: f32,
) -> PhysicalProperties {
    PhysicalProperties {
        density,
        friction,
        elasticity,
        friction_weight,
        elasticity_weight,
    }
}

impl PhysicalProperties {
    pub fn custom(
        density: f32,
        friction: f32,
        elasticity: f32,
        friction_weight: f32,
        elasticity_weight: f32,
    ) -> Self {
        Self {
            density: finite_or(density, 10.0).clamp(10.0, 100_000.0),
            friction: finite_or(friction, 0.0).clamp(0.0, 2.0),
            elasticity: finite_or(elasticity, 0.0).clamp(0.0, 1.0),
            friction_weight: finite_or(friction_weight, 0.0).clamp(0.0, 100.0),
            elasticity_weight: finite_or(elasticity_weight, 0.0).clamp(0.0, 100.0),
        }
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

pub fn material_physical_properties(wire_id: u8) -> PhysicalProperties {
    MATERIAL_PHYSICS
        .get(wire_id as usize)
        .copied()
        .unwrap_or(MATERIAL_PHYSICS[MATERIAL_PLASTIC as usize])
}

pub const SHAPES: &[(&str, u32)] = &[
    ("Ball", 0),
    ("Block", 1),
    ("Cylinder", 2),
    ("Wedge", 3),
    ("CornerWedge", 4),
    ("Truss", 5),
    ("Prism", 6),
    ("Pyramid", 7),
    ("Ramp", 8),
    ("InvertedRamp", 9),
];

pub const BODY_MODES: &[(&str, u32)] = &[("Dynamic", 0), ("Kinematic", 1)];

pub const KINEMATIC_TARGETS: &[(&str, u32)] = &[("World", 0), ("Parent", 1), ("Rig", 2)];

pub const LEVEL_OF_DETAIL_SETTINGS: &[(&str, u32)] = &[("Low", 0), ("Medium", 1), ("High", 2)];

pub const LIGHTING_STYLES: &[(&str, u32)] = &[
    ("Classic", LIGHTING_STYLE_CLASSIC as u32),
    ("Realistic", LIGHTING_STYLE_REALISTIC as u32),
];
pub const LIGHTING_STYLE_CLASSIC: u8 = 0;

pub const LOG_LEVELS: &[(&str, u32)] = &[("Output", 0), ("Warning", 1), ("Error", 2)];
pub const LIGHTING_STYLE_REALISTIC: u8 = 1;

pub const NORMAL_IDS: &[(&str, u32)] = &[
    ("Top", 1),
    ("Bottom", 4),
    ("Back", 2),
    ("Front", 5),
    ("Right", 0),
    ("Left", 3),
];

pub const AXES: &[(&str, u32)] = &[("X", 0), ("Y", 1), ("Z", 2)];

pub const EASING_DIRECTIONS: &[(&str, u32)] = &[("In", 0), ("Out", 1), ("InOut", 2)];

pub const EASING_STYLES: &[(&str, u32)] = &[
    ("Linear", 0),
    ("Sine", 1),
    ("Back", 2),
    ("Quad", 3),
    ("Quart", 4),
    ("Quint", 5),
    ("Bounce", 6),
    ("Elastic", 7),
    ("Spring", 8),
    ("SpringBouncy", 9),
];

pub const PATH_WAYPOINT_ACTIONS: &[(&str, u32)] = &[
    ("Walk", 0),
    ("Jump", 1),
    ("Custom", 2),
    ("Fall", 3),
    ("Climb", 4),
];
pub const TERRAIN_JOB_STATUSES: &[(&str, u32)] = &[("Running", 0), ("Done", 1), ("Cancelled", 2)];
pub const PATH_REQUEST_STATUSES: &[(&str, u32)] = &[("Pending", 0), ("Done", 1), ("Cancelled", 2)];
pub const PATH_STATUSES: &[(&str, u32)] = &[
    ("Success", 0),
    ("ClosestNoPath", 1),
    ("ClosestOutOfRange", 2),
    ("FailStartNotEmpty", 3),
    ("FailFinishNotEmpty", 4),
    ("NoPath", 5),
];
pub const FONT_WEIGHTS: &[(&str, u32)] = &[
    ("Thin", 100),
    ("ExtraLight", 200),
    ("Light", 300),
    ("Regular", 400),
    ("Medium", 500),
    ("SemiBold", 600),
    ("Bold", 700),
    ("ExtraBold", 800),
    ("Heavy", 900),
];
pub const FONT_STYLES: &[(&str, u32)] = &[("Normal", 0), ("Italic", 1)];

pub const TEXT_X_ALIGNMENTS: &[(&str, u32)] = &[("Left", 0), ("Right", 1), ("Center", 2)];
pub const TEXT_Y_ALIGNMENTS: &[(&str, u32)] = &[("Top", 0), ("Center", 1), ("Bottom", 2)];
pub const SCALE_TYPES: &[(&str, u32)] = &[
    ("Stretch", 0),
    ("Slice", 1),
    ("Tile", 2),
    ("Fit", 3),
    ("Crop", 4),
];
pub const FILL_DIRECTIONS: &[(&str, u32)] = &[("Horizontal", 0), ("Vertical", 1)];
pub const AUTOMATIC_SIZES: &[(&str, u32)] = &[("None", 0), ("X", 1), ("Y", 2), ("XY", 3)];
pub const BORDER_MODES: &[(&str, u32)] = &[("Outline", 0), ("Middle", 1), ("Inset", 2)];
pub const GUI_STATES: &[(&str, u32)] = &[
    ("Idle", 0),
    ("Hover", 1),
    ("Press", 2),
    ("NonInteractable", 3),
];
pub const FOCUS_SCOPES: &[(&str, u32)] = &[("None", 0), ("Group", 1), ("Trap", 2), ("Region", 3)];
pub const ARROW_KEYS: &[(&str, u32)] =
    &[("None", 0), ("Horizontal", 1), ("Vertical", 2), ("Both", 3)];
pub const ACCESSIBLE_ROLES: &[(&str, u32)] = &[
    ("Auto", 0),
    ("None", 1),
    ("Button", 2),
    ("CheckBox", 3),
    ("Switch", 4),
    ("RadioButton", 5),
    ("Tab", 6),
    ("TabList", 7),
    ("TabPanel", 8),
    ("List", 9),
    ("ListItem", 10),
    ("Tree", 11),
    ("TreeItem", 12),
    ("Grid", 13),
    ("GridCell", 14),
    ("Menu", 15),
    ("MenuBar", 16),
    ("MenuItem", 17),
    ("Toolbar", 18),
    ("Slider", 19),
    ("ComboBox", 20),
    ("TextInput", 21),
    ("Label", 22),
    ("Heading", 23),
    ("Image", 24),
    ("Link", 25),
    ("ProgressBar", 26),
    ("Group", 27),
    ("Region", 28),
    ("Dialog", 29),
    ("Status", 30),
    ("Splitter", 31),
];
pub const ACCESSIBLE_CHECKED: &[(&str, u32)] = &[("None", 0), ("Off", 1), ("On", 2), ("Mixed", 3)];
pub const ACCESSIBLE_EXPANDED: &[(&str, u32)] = &[("None", 0), ("Collapsed", 1), ("Expanded", 2)];
pub const INPUT_SINKS: &[(&str, u32)] = &[("None", 0), ("Activate", 1), ("All", 100)];
pub const LAYOUT_MODES: &[(&str, u32)] = &[("Flow", 0), ("Free", 1)];
pub const SIZE_CONSTRAINTS: &[(&str, u32)] =
    &[("RelativeXY", 0), ("RelativeXX", 1), ("RelativeYY", 2)];
pub const SWIPE_DIRECTIONS: &[(&str, u32)] = &[("Right", 0), ("Left", 1), ("Up", 2), ("Down", 3)];
pub const VIDEO_QUALITIES: &[(&str, u32)] = &[("Low", 0), ("Medium", 1), ("High", 2)];
pub const BUBBLE_COLORS: &[(&str, u32)] = &[("Blue", 0), ("Green", 1), ("Red", 2), ("White", 3)];
pub const TELEPORT_STATES: &[(&str, u32)] = &[("Started", 0), ("InProgress", 1), ("Failed", 2)];
pub const VIBRATION_MOTORS: &[(&str, u32)] = &[
    ("Large", 0),
    ("Small", 1),
    ("LeftTrigger", 2),
    ("RightTrigger", 3),
    ("None", 4),
];

pub const HTTP_CONTENT_TYPES: &[(&str, u32)] = &[
    ("ApplicationJson", 0),
    ("ApplicationUrlEncoded", 1),
    ("ApplicationXml", 2),
    ("TextPlain", 3),
];

/// Cancel precedes None; the order is part of the wire value and must not change.
pub const USER_INPUT_STATES: &[(&str, u32)] = &[
    ("Begin", 0),
    ("Change", 1),
    ("End", 2),
    ("Cancel", 3),
    ("None", 4),
];

pub const USER_INPUT_TYPES: &[(&str, u32)] = &[
    ("MouseButton1", 0),
    ("MouseButton2", 1),
    ("MouseButton3", 2),
    ("MouseWheel", 3),
    ("MouseMovement", 4),
    ("Touch", 7),
    ("Keyboard", 8),
    ("Focus", 9),
    ("Accelerometer", 10),
    ("Gyro", 11),
    ("Gamepad1", 12),
    ("Gamepad2", 13),
    ("Gamepad3", 14),
    ("Gamepad4", 15),
    ("Gamepad5", 16),
    ("Gamepad6", 17),
    ("Gamepad7", 18),
    ("Gamepad8", 19),
    ("TextInput", 20),
    ("None", 21),
];

pub const USER_INPUT_TYPE_TOUCH: u32 = 7;
pub const USER_INPUT_TYPE_KEYBOARD: u32 = 8;
pub const KEY_CODE_ESCAPE: u32 = 27;
pub const USER_INPUT_TYPE_GAMEPAD1: u32 = 12;

pub const PREFERRED_INPUTS: &[(&str, u32)] = &[
    ("KeyboardAndMouse", 0),
    ("Gamepad", 1),
    ("Touch", 2),
    ("VR", 3),
];
pub const PREFERRED_INPUT_KEYBOARD_AND_MOUSE: u32 = 0;
pub const PREFERRED_INPUT_GAMEPAD: u32 = 1;
pub const PREFERRED_INPUT_TOUCH: u32 = 2;
pub const PREFERRED_INPUT_VR: u32 = 3;

pub const USER_INPUT_TYPE_MOUSE_BUTTONS: std::ops::RangeInclusive<u32> = 0..=2;

pub const USER_INPUT_TYPE_MOUSE_MOVEMENT: u32 = 4;
pub const USER_INPUT_STATE_CHANGE: u32 = 1;

pub const KEY_CODES: &[(&str, u32)] = &[
    ("Unknown", 0),
    ("Backspace", 8),
    ("Tab", 9),
    ("Clear", 12),
    ("Return", 13),
    ("Pause", 19),
    ("Escape", 27),
    ("Space", 32),
    ("QuotedDouble", 34),
    ("Hash", 35),
    ("Dollar", 36),
    ("Percent", 37),
    ("Ampersand", 38),
    ("Quote", 39),
    ("LeftParenthesis", 40),
    ("RightParenthesis", 41),
    ("Asterisk", 42),
    ("Plus", 43),
    ("Comma", 44),
    ("Minus", 45),
    ("Period", 46),
    ("Slash", 47),
    ("Zero", 48),
    ("One", 49),
    ("Two", 50),
    ("Three", 51),
    ("Four", 52),
    ("Five", 53),
    ("Six", 54),
    ("Seven", 55),
    ("Eight", 56),
    ("Nine", 57),
    ("Colon", 58),
    ("Semicolon", 59),
    ("LessThan", 60),
    ("Equals", 61),
    ("GreaterThan", 62),
    ("Question", 63),
    ("At", 64),
    ("LeftBracket", 91),
    ("BackSlash", 92),
    ("RightBracket", 93),
    ("Caret", 94),
    ("Underscore", 95),
    ("Backquote", 96),
    ("A", 97),
    ("B", 98),
    ("C", 99),
    ("D", 100),
    ("E", 101),
    ("F", 102),
    ("G", 103),
    ("H", 104),
    ("I", 105),
    ("J", 106),
    ("K", 107),
    ("L", 108),
    ("M", 109),
    ("N", 110),
    ("O", 111),
    ("P", 112),
    ("Q", 113),
    ("R", 114),
    ("S", 115),
    ("T", 116),
    ("U", 117),
    ("V", 118),
    ("W", 119),
    ("X", 120),
    ("Y", 121),
    ("Z", 122),
    ("Delete", 127),
    ("KeypadZero", 256),
    ("KeypadOne", 257),
    ("KeypadTwo", 258),
    ("KeypadThree", 259),
    ("KeypadFour", 260),
    ("KeypadFive", 261),
    ("KeypadSix", 262),
    ("KeypadSeven", 263),
    ("KeypadEight", 264),
    ("KeypadNine", 265),
    ("KeypadPeriod", 266),
    ("KeypadDivide", 267),
    ("KeypadMultiply", 268),
    ("KeypadMinus", 269),
    ("KeypadPlus", 270),
    ("KeypadEnter", 271),
    ("KeypadEquals", 272),
    ("Up", 273),
    ("Down", 274),
    ("Right", 275),
    ("Left", 276),
    ("Insert", 277),
    ("Home", 278),
    ("End", 279),
    ("PageUp", 280),
    ("PageDown", 281),
    ("F1", 282),
    ("F2", 283),
    ("F3", 284),
    ("F4", 285),
    ("F5", 286),
    ("F6", 287),
    ("F7", 288),
    ("F8", 289),
    ("F9", 290),
    ("F10", 291),
    ("F11", 292),
    ("F12", 293),
    ("F13", 294),
    ("F14", 295),
    ("F15", 296),
    ("NumLock", 300),
    ("CapsLock", 301),
    ("ScrollLock", 302),
    ("RightShift", 303),
    ("LeftShift", 304),
    ("RightControl", 305),
    ("LeftControl", 306),
    ("RightAlt", 307),
    ("LeftAlt", 308),
    ("RightMeta", 309),
    ("LeftMeta", 310),
    ("LeftSuper", 311),
    ("RightSuper", 312),
    ("Mode", 313),
    ("Compose", 314),
    ("Help", 315),
    ("Print", 316),
    ("SysReq", 317),
    ("Break", 318),
    ("Menu", 319),
    ("Power", 320),
    ("Euro", 321),
    ("Undo", 322),
    ("ButtonX", 1000),
    ("ButtonY", 1001),
    ("ButtonA", 1002),
    ("ButtonB", 1003),
    ("ButtonR1", 1004),
    ("ButtonL1", 1005),
    ("ButtonR2", 1006),
    ("ButtonL2", 1007),
    ("ButtonR3", 1008),
    ("ButtonL3", 1009),
    ("ButtonStart", 1010),
    ("ButtonSelect", 1011),
    ("DPadLeft", 1012),
    ("DPadRight", 1013),
    ("DPadUp", 1014),
    ("DPadDown", 1015),
    ("Thumbstick1", 1016),
    ("Thumbstick2", 1017),
];

pub const CHARACTER_STATE_TYPES: &[(&str, u32)] = &[
    ("FallingDown", 0),
    ("Ragdoll", 1),
    ("GettingUp", 2),
    ("Jumping", 3),
    ("Swimming", 4),
    ("Freefall", 5),
    ("Flying", 6),
    ("Landed", 7),
    ("Running", 8),
    ("RunningNoPhysics", 10),
    ("StrafingNoPhysics", 11),
    ("Climbing", 12),
    ("Seated", 13),
    ("PlatformStanding", 14),
    ("Dead", 15),
    ("Physics", 16),
    ("None", 18),
];

pub const ANIMATION_PRIORITIES: &[(&str, u32)] = &[
    ("Core", 1000),
    ("Idle", 0),
    ("Movement", 1),
    ("Action", 2),
    ("Action2", 3),
    ("Action3", 4),
    ("Action4", 5),
];

pub fn animation_priority_name(value: u32) -> Option<&'static str> {
    ANIMATION_PRIORITIES
        .iter()
        .find(|(_, item)| *item == value)
        .map(|(name, _)| *name)
}

pub fn animation_priority_or_action(value: u32) -> u32 {
    if animation_priority_name(value).is_some() {
        value
    } else {
        2
    }
}

pub const REVERB_TYPES: &[(&str, u32)] = &[
    ("NoReverb", 0),
    ("GenericReverb", 1),
    ("PaddedCell", 2),
    ("Room", 3),
    ("Bathroom", 4),
    ("LivingRoom", 5),
    ("StoneRoom", 6),
    ("Auditorium", 7),
    ("ConcertHall", 8),
    ("Cave", 9),
    ("Arena", 10),
    ("Hangar", 11),
    ("CarpettedHallway", 12),
    ("Hallway", 13),
    ("StoneCorridor", 14),
    ("Alley", 15),
    ("Forest", 16),
    ("City", 17),
    ("Mountains", 18),
    ("Quarry", 19),
    ("Plain", 20),
    ("ParkingLot", 21),
    ("SewerPipe", 22),
    ("UnderWater", 23),
];

pub const PROXIMITY_PROMPT_STYLES: &[(&str, u32)] = &[("Default", 0), ("Custom", 1)];
pub const PROXIMITY_PROMPT_EXCLUSIVITY: &[(&str, u32)] =
    &[("OnePerButton", 0), ("OneGlobally", 1), ("AlwaysShow", 2)];

pub const PROXIMITY_PROMPT_STYLE_DEFAULT: u8 = 0;
pub const PROXIMITY_PROMPT_STYLE_CUSTOM: u8 = 1;

pub const BUILT_IN_UI: &[(&str, u32)] = &[
    ("Chat", 0),
    ("Topbar", 1),
    ("GameMenu", 2),
    ("VersionTag", 3),
    ("Notifications", 4),
];

pub const MOUSE_BEHAVIORS: &[(&str, u32)] = &[
    ("Default", 0),
    ("LockCenter", 1),
    ("LockCurrentPosition", 2),
];

pub const MOUSE_BEHAVIOR_DEFAULT: u32 = 0;
pub const MOUSE_BEHAVIOR_LOCK_CENTER: u32 = 1;
pub const MOUSE_BEHAVIOR_LOCK_CURRENT_POSITION: u32 = 2;

pub const RENDER_LAYERS: &[(&str, u32)] = &[("Default", 0), ("Viewmodel", 1)];

pub const LIGHT_RENDER_LAYERS: &[(&str, u32)] = &[("Both", 0), ("World", 1), ("Viewmodel", 2)];

pub const EXPOSURE_MODES: &[(&str, u32)] = &[("Manual", 0), ("Automatic", 1)];
pub const EXPOSURE_MODE_AUTOMATIC: u8 = 1;

pub const FOG_VOLUME_SHAPES: &[(&str, u32)] = &[("Box", 0), ("Ellipsoid", 1), ("Cylinder", 2)];

pub const VOLUME_SHAPES: &[(&str, u32)] = &[("Box", 0), ("Ellipsoid", 1)];

pub const PARTICLE_ORIENTATIONS: &[(&str, u32)] = &[
    ("FacingCamera", 0),
    ("FacingCameraWorldUp", 1),
    ("VelocityParallel", 2),
    ("VelocityPerpendicular", 3),
];

pub const PARTICLE_EMITTER_PRESETS: &[(&str, u32)] = &[
    ("Custom", 0),
    ("Fire", 1),
    ("Smoke", 2),
    ("Sparkles", 3),
    ("Explosion", 4),
];

pub const PARTICLE_FLIPBOOK_LAYOUTS: &[(&str, u32)] =
    &[("None", 0), ("Grid2x2", 1), ("Grid4x4", 2), ("Grid8x8", 3)];

pub const PARTICLE_FLIPBOOK_MODES: &[(&str, u32)] =
    &[("Loop", 0), ("OneShot", 1), ("PingPong", 2), ("Random", 3)];

pub const PARTICLE_COLLISION_MODES: &[(&str, u32)] =
    &[("Disabled", 0), ("Bounce", 1), ("Die", 2), ("Stick", 3)];

pub const PARTICLE_SUB_EMITTER_TRIGGERS: &[(&str, u32)] = &[("OnDeath", 0), ("OnCollision", 1)];

pub const PARTICLE_ATTRACTOR_SHAPES: &[(&str, u32)] = &[("Sphere", 0), ("Box", 1)];

pub const IK_SOLVERS: &[(&str, u32)] = &[("Auto", 0), ("TwoBone", 1), ("FABRIK", 2), ("CCD", 3)];

pub const ANIMATION_BLEND_MODES: &[(&str, u32)] = &[("Override", 0), ("Additive", 1)];

pub const TEXTURE_MODES: &[(&str, u32)] = &[("Stretch", 0), ("Wrap", 1), ("Static", 2)];

pub const MODEL_LEVELS_OF_DETAIL: &[(&str, u32)] =
    &[("Automatic", 0), ("Disabled", 1), ("Impostor", 2)];

pub const REFLECTION_PROBE_UPDATE_MODES: &[(&str, u32)] =
    &[("Baked", 0), ("Once", 1), ("OnChange", 2), ("Always", 3)];

pub const BAKE_STATES: &[(&str, u32)] =
    &[("NotBaked", 0), ("Baking", 1), ("Baked", 2), ("Stale", 3)];

pub const WINDOW_MODES: &[(&str, u32)] = &[
    ("Windowed", 0),
    ("Borderless", 1),
    ("Fullscreen", 2),
    ("ExclusiveFullscreen", 3),
];

pub const PLATFORMS: &[(&str, u32)] = &[
    ("Windows", 0),
    ("MacOS", 1),
    ("Linux", 2),
    ("Android", 3),
    ("IOS", 4),
    ("Web", 5),
];

pub const GRAPHICS_QUALITIES: &[(&str, u32)] =
    &[("Low", 0), ("Medium", 1), ("High", 2), ("Ultra", 3)];

pub const ANTI_ALIASING_METHODS: &[(&str, u32)] = &[
    ("Off", 0),
    ("FXAA", 1),
    ("Multisample", 2),
    ("Temporal", 3),
    ("SMAA", 4),
    ("SMAAT2x", 5),
    ("MultisampleTemporal", 6),
];

pub const TONEMAPPERS: &[(&str, u32)] = &[
    ("Neutral", 0),
    ("AgX", 1),
    ("ACES", 2),
    ("TonyMcMapface", 3),
    ("None", 4),
];
pub const TONEMAPPER_ACES: u8 = 2;

pub const EXECUTION_MODES: &[(&str, u32)] = &[("Serial", 0), ("Parallel", 1)];

pub const RUNS_ON: &[(&str, u32)] = &[("Auto", 0), ("Server", 1), ("Client", 2)];

pub const THREAD_SAFETIES: &[(&str, u32)] = &[
    ("Unsafe", 0),
    ("ReadParallel", 1),
    ("WriteParallel", 2),
    ("SerialOnly", 3),
];

pub const EXECUTION_MODE_SERIAL: u8 = 0;
pub const EXECUTION_MODE_PARALLEL: u8 = 1;

pub const RENDER_LAYER_DEFAULT: u8 = 0;
pub const RENDER_LAYER_VIEWMODEL: u8 = 1;

pub const SCENE_RENDER_MODES: &[(&str, u32)] = &[("OnChange", 0), ("Always", 1), ("Manual", 2)];

pub const SCENE_RENDER_ON_CHANGE: u8 = 0;
pub const SCENE_RENDER_ALWAYS: u8 = 1;
pub const SCENE_RENDER_MANUAL: u8 = 2;

pub const SCENE_FRAMINGS: &[(&str, u32)] = &[("Manual", 0), ("Fit", 1), ("Orbit", 2)];

pub const SCENE_FRAMING_MANUAL: u8 = 0;
pub const SCENE_FRAMING_FIT: u8 = 1;
pub const SCENE_FRAMING_ORBIT: u8 = 2;

pub const Z_INDEX_BEHAVIORS: &[(&str, u32)] = &[("Global", 0), ("Sibling", 1)];
pub const SURFACE_GUI_SIZING_MODES: &[(&str, u32)] = &[("FixedSize", 0), ("PixelsPerMeter", 1)];
pub const RESAMPLER_MODES: &[(&str, u32)] = &[("Default", 0), ("Pixelated", 1)];
pub const TEXT_TRUNCATES: &[(&str, u32)] = &[("None", 0), ("AtEnd", 1), ("SplitWord", 2)];

pub const TEXT_DIRECTIONS: &[(&str, u32)] = &[("Auto", 0), ("LeftToRight", 1), ("RightToLeft", 2)];

pub const USER_TRANSFORMS: &[(&str, u32)] = &[("Head", 0), ("LeftHand", 1), ("RightHand", 2)];
pub const CURVE_TYPES: &[(&str, u32)] = &[("CatmullRom", 0), ("Bezier", 1)];
pub const CURVE_ENDS: &[(&str, u32)] = &[("Stop", 0), ("Loop", 1), ("PingPong", 2)];
pub const FRACTURE_PATTERNS: &[(&str, u32)] = &[
    ("Voronoi", 0),
    ("Clustered", 1),
    ("Slices", 2),
    ("Points", 3),
];
pub const CURVE_MESH_PROFILES: &[(&str, u32)] = &[
    ("Road", 0),
    ("Pipe", 1),
    ("Rail", 2),
    ("Wall", 3),
    ("Fence", 4),
];
pub const CURVE_TERRAIN_MODES: &[(&str, u32)] = &[
    ("Flatten", 0),
    ("Carve", 1),
    ("Raise", 2),
    ("Paint", 3),
    ("Tunnel", 4),
];

pub const TERRAIN_STAMP_SHAPES: &[(&str, u32)] = &[
    ("Hill", 0),
    ("Mountain", 1),
    ("Ridge", 2),
    ("Mesa", 3),
    ("Crater", 4),
    ("Image", 5),
];

pub const TERRAIN_STAMP_MODES: &[(&str, u32)] =
    &[("Add", 0), ("Raise", 1), ("Lower", 2), ("Replace", 3)];

pub const WATER_FORMS: &[(&str, u32)] = &[("Lake", 0), ("River", 1), ("Sea", 2), ("Pool", 3)];

pub const VR_TOUCHPADS: &[(&str, u32)] = &[("Left", 0), ("Right", 1)];

pub const VR_TOUCHPAD_MODES: &[(&str, u32)] =
    &[("Touch", 0), ("VirtualThumbstick", 1), ("ABXY", 2)];

pub const VR_BUTTONS: &[(&str, u32)] = &[
    ("Trigger", 0),
    ("Grip", 1),
    ("Primary", 2),
    ("Secondary", 3),
    ("Thumbstick", 4),
    ("Trackpad", 5),
    ("Menu", 6),
    ("ThumbRest", 7),
];

pub const VR_FINGERS: &[(&str, u32)] = &[
    ("Thumb", 0),
    ("Index", 1),
    ("Middle", 2),
    ("Ring", 3),
    ("Pinky", 4),
];

pub const VR_HAND_JOINTS: &[(&str, u32)] = &[
    ("Palm", 0),
    ("Wrist", 1),
    ("ThumbMetacarpal", 2),
    ("ThumbProximal", 3),
    ("ThumbDistal", 4),
    ("ThumbTip", 5),
    ("IndexMetacarpal", 6),
    ("IndexProximal", 7),
    ("IndexIntermediate", 8),
    ("IndexDistal", 9),
    ("IndexTip", 10),
    ("MiddleMetacarpal", 11),
    ("MiddleProximal", 12),
    ("MiddleIntermediate", 13),
    ("MiddleDistal", 14),
    ("MiddleTip", 15),
    ("RingMetacarpal", 16),
    ("RingProximal", 17),
    ("RingIntermediate", 18),
    ("RingDistal", 19),
    ("RingTip", 20),
    ("PinkyMetacarpal", 21),
    ("PinkyProximal", 22),
    ("PinkyIntermediate", 23),
    ("PinkyDistal", 24),
    ("PinkyTip", 25),
];

pub const VR_SESSION_STATES: &[(&str, u32)] = &[
    ("Idle", 0),
    ("Ready", 1),
    ("Visible", 2),
    ("Focused", 3),
    ("Stopping", 4),
    ("Lost", 5),
];

pub const VR_SCALINGS: &[(&str, u32)] = &[("World", 0), ("Off", 1)];

pub const VR_LOCOMOTIONS: &[(&str, u32)] = &[("Smooth", 0), ("Teleport", 1)];

pub const VR_TURN_MODES: &[(&str, u32)] = &[("Snap", 0), ("Smooth", 1), ("Off", 2)];

pub const VR_LASER_POINTER_MODES: &[(&str, u32)] =
    &[("Disabled", 0), ("Pointer", 1), ("DualPointer", 2)];

pub const VR_MOVEMENT_DIRECTIONS: &[(&str, u32)] = &[("Head", 0), ("Hand", 1)];

pub const RAYCAST_FILTER_TYPES: &[(&str, u32)] = &[
    ("Exclude", 0),
    ("Include", 1),
    ("Blacklist", 0),
    ("Whitelist", 1),
];

pub const ROLL_OFF_MODES: &[(&str, u32)] = &[("Inverse", 0), ("Linear", 1), ("LinearSquare", 2)];

pub const MATERIAL_AIR: u8 = 62;

pub fn material_name(wire_id: u8) -> &'static str {
    MATERIALS
        .get(wire_id as usize)
        .map_or("Plastic", |(name, _)| name)
}

pub const ASSET_STATUSES: &[(&str, u32)] =
    &[("None", 0), ("Loading", 1), ("Loaded", 2), ("Failed", 3)];

pub const CORE_ENUMS: &[(&str, &[(&str, u32)])] = &[
    ("Material", MATERIALS),
    ("Shape", SHAPES),
    ("BodyMode", BODY_MODES),
    ("KinematicTarget", KINEMATIC_TARGETS),
    ("LevelOfDetailSetting", LEVEL_OF_DETAIL_SETTINGS),
    ("LightingStyle", LIGHTING_STYLES),
    ("LogLevel", LOG_LEVELS),
    ("NormalId", NORMAL_IDS),
    ("Axis", AXES),
    ("EasingDirection", EASING_DIRECTIONS),
    ("EasingStyle", EASING_STYLES),
    ("PoseEasingDirection", POSE_EASING_DIRECTIONS),
    ("PoseEasingStyle", POSE_EASING_STYLES),
    ("PathWaypointAction", PATH_WAYPOINT_ACTIONS),
    ("PathStatus", PATH_STATUSES),
    ("PathRequestStatus", PATH_REQUEST_STATUSES),
    ("TerrainJobStatus", TERRAIN_JOB_STATUSES),
    ("CameraProjection", CAMERA_PROJECTIONS),
    ("CameraBlendStyle", CAMERA_BLEND_STYLES),
    ("ImpulseShape", IMPULSE_SHAPES),
    ("FontWeight", FONT_WEIGHTS),
    ("FontStyle", FONT_STYLES),
    ("AssetStatus", ASSET_STATUSES),
    ("CharacterStateType", CHARACTER_STATE_TYPES),
    ("AnimationPriority", ANIMATION_PRIORITIES),
    ("ReverbType", REVERB_TYPES),
    ("BuiltInUI", BUILT_IN_UI),
    ("RollOffMode", ROLL_OFF_MODES),
    ("RaycastFilterType", RAYCAST_FILTER_TYPES),
    ("RenderLayer", RENDER_LAYERS),
    ("ExecutionMode", EXECUTION_MODES),
    ("RunsOn", RUNS_ON),
    ("ThreadSafety", THREAD_SAFETIES),
    ("ExposureMode", EXPOSURE_MODES),
    ("FogVolumeShape", FOG_VOLUME_SHAPES),
    ("VolumeShape", VOLUME_SHAPES),
    ("ReflectionProbeUpdateMode", REFLECTION_PROBE_UPDATE_MODES),
    ("BakeState", BAKE_STATES),
    ("ParticleOrientation", PARTICLE_ORIENTATIONS),
    ("ParticleEmitterPreset", PARTICLE_EMITTER_PRESETS),
    ("ParticleFlipbookLayout", PARTICLE_FLIPBOOK_LAYOUTS),
    ("ParticleFlipbookMode", PARTICLE_FLIPBOOK_MODES),
    ("ParticleCollisionMode", PARTICLE_COLLISION_MODES),
    ("ParticleSubEmitterTrigger", PARTICLE_SUB_EMITTER_TRIGGERS),
    ("ParticleAttractorShape", PARTICLE_ATTRACTOR_SHAPES),
    ("IKSolver", IK_SOLVERS),
    ("AnimationBlendMode", ANIMATION_BLEND_MODES),
    ("TextureMode", TEXTURE_MODES),
    ("ModelLevelOfDetail", MODEL_LEVELS_OF_DETAIL),
    ("Tonemapper", TONEMAPPERS),
    ("GraphicsQuality", GRAPHICS_QUALITIES),
    ("WindowMode", WINDOW_MODES),
    ("Platform", PLATFORMS),
    ("AntiAliasing", ANTI_ALIASING_METHODS),
    ("LightRenderLayer", LIGHT_RENDER_LAYERS),
    ("ProximityPromptStyle", PROXIMITY_PROMPT_STYLES),
    ("SceneRenderMode", SCENE_RENDER_MODES),
    ("SceneFraming", SCENE_FRAMINGS),
    ("MouseBehavior", MOUSE_BEHAVIORS),
    ("GravityFieldShape", GRAVITY_FIELD_SHAPES),
    ("HighlightShape", HIGHLIGHT_SHAPES),
    ("GravityFalloff", GRAVITY_FALLOFFS),
    ("ColliderShape", COLLIDER_SHAPES),
    ("CollisionFidelity", COLLISION_FIDELITIES),
    ("PreferredInput", PREFERRED_INPUTS),
    ("CharacterCollisionType", CHARACTER_COLLISION_TYPES),
    ("TextTruncate", TEXT_TRUNCATES),
    ("TextDirection", TEXT_DIRECTIONS),
    ("UserTransform", USER_TRANSFORMS),
    ("CurveType", CURVE_TYPES),
    ("CurveEnd", CURVE_ENDS),
    ("FracturePattern", FRACTURE_PATTERNS),
    ("CurveMeshProfile", CURVE_MESH_PROFILES),
    ("CurveTerrainMode", CURVE_TERRAIN_MODES),
    ("TerrainStampShape", TERRAIN_STAMP_SHAPES),
    ("TerrainStampMode", TERRAIN_STAMP_MODES),
    ("WaterForm", WATER_FORMS),
    ("VRTouchpad", VR_TOUCHPADS),
    ("VRTouchpadMode", VR_TOUCHPAD_MODES),
    ("VRButton", VR_BUTTONS),
    ("VRFinger", VR_FINGERS),
    ("VRHandJoint", VR_HAND_JOINTS),
    ("VRSessionState", VR_SESSION_STATES),
    ("VRScaling", VR_SCALINGS),
    ("VRLocomotion", VR_LOCOMOTIONS),
    ("VRTurnMode", VR_TURN_MODES),
    ("VRLaserPointerMode", VR_LASER_POINTER_MODES),
    ("VRMovementDirection", VR_MOVEMENT_DIRECTIONS),
    ("TextXAlignment", TEXT_X_ALIGNMENTS),
    ("TextYAlignment", TEXT_Y_ALIGNMENTS),
    ("ScaleType", SCALE_TYPES),
    ("FillDirection", FILL_DIRECTIONS),
    ("AutomaticSize", AUTOMATIC_SIZES),
    ("BorderMode", BORDER_MODES),
    ("GuiState", GUI_STATES),
    ("FocusScope", FOCUS_SCOPES),
    ("ArrowKeys", ARROW_KEYS),
    ("AccessibleRole", ACCESSIBLE_ROLES),
    ("AccessibleChecked", ACCESSIBLE_CHECKED),
    ("AccessibleExpanded", ACCESSIBLE_EXPANDED),
    ("InputSink", INPUT_SINKS),
    ("SizeConstraint", SIZE_CONSTRAINTS),
    ("Layout", LAYOUT_MODES),
    ("SwipeDirection", SWIPE_DIRECTIONS),
    ("VideoQuality", VIDEO_QUALITIES),
    ("BubbleColor", BUBBLE_COLORS),
    ("TeleportState", TELEPORT_STATES),
    ("VibrationMotor", VIBRATION_MOTORS),
    ("UserInputState", USER_INPUT_STATES),
    ("UserInputType", USER_INPUT_TYPES),
    ("KeyCode", KEY_CODES),
    ("HttpContentType", HTTP_CONTENT_TYPES),
    ("ZIndexBehavior", Z_INDEX_BEHAVIORS),
    ("SurfaceGuiSizingMode", SURFACE_GUI_SIZING_MODES),
    ("ResamplerMode", RESAMPLER_MODES),
];

pub const ACTUATOR_TYPES: &[(&str, u32)] = &[("None", 0), ("Motor", 1), ("Servo", 2)];
pub const ACTUATOR_RELATIVE_TO: &[(&str, u32)] =
    &[("World", 0), ("Attachment0", 1), ("Attachment1", 2)];
pub const POSITION_ALIGNMENT_MODES: &[(&str, u32)] = &[("OneAttachment", 0), ("TwoAttachment", 1)];
pub const ORIENTATION_ALIGNMENT_MODES: &[(&str, u32)] =
    &[("OneAttachment", 0), ("TwoAttachment", 1)];
pub const ALIGN_TYPES: &[(&str, u32)] = &[
    ("AllAxes", 0),
    ("PrimaryAxis", 1),
    ("PrimaryAxisLookAt", 2),
    ("PrimaryAxisParallel", 3),
    ("PrimaryAxisPerpendicular", 4),
    ("Parallel", 3),
    ("Perpendicular", 4),
];
pub const VELOCITY_CONSTRAINT_MODES: &[(&str, u32)] = &[("Vector", 0), ("Line", 1), ("Plane", 2)];

pub const CONSTRAINT_ENUMS: &[(&str, &[(&str, u32)])] = &[
    ("ActuatorType", ACTUATOR_TYPES),
    ("ActuatorRelativeTo", ACTUATOR_RELATIVE_TO),
    ("PositionAlignmentMode", POSITION_ALIGNMENT_MODES),
    ("OrientationAlignmentMode", ORIENTATION_ALIGNMENT_MODES),
    ("AlignType", ALIGN_TYPES),
    ("VelocityConstraintMode", VELOCITY_CONSTRAINT_MODES),
    ("ProximityPromptExclusivity", PROXIMITY_PROMPT_EXCLUSIVITY),
];

pub const GRADIENT_SWEEPS: &[(&str, u32)] = &[("Linear", 0), ("Radial", 1), ("Angular", 2)];
pub const PAINT_TARGETS: &[(&str, u32)] = &[("Fill", 0), ("Stroke", 1), ("Both", 2)];

pub const APPLY_STROKE_MODES: &[(&str, u32)] = &[("Contextual", 0), ("Border", 1)];
pub const STROKE_ALIGNS: &[(&str, u32)] = &[("Inside", 0), ("Center", 1), ("Outside", 2)];
pub const FLOWS: &[(&str, u32)] = &[
    ("Row", 0),
    ("Column", 1),
    ("RowReverse", 2),
    ("ColumnReverse", 3),
    ("Grid", 4),
    ("Pages", 5),
];
pub const ALIGNS: &[(&str, u32)] = &[("Start", 0), ("Center", 1), ("End", 2), ("Stretch", 3)];
pub const JUSTIFIES: &[(&str, u32)] = &[
    ("Start", 0),
    ("Center", 1),
    ("End", 2),
    ("SpaceBetween", 3),
    ("SpaceAround", 4),
    ("SpaceEvenly", 5),
];

pub const ASPECT_TYPES: &[(&str, u32)] = &[("FitWithinMaxSize", 0), ("ScaleWithParentSize", 1)];

pub const DOMINANT_AXES: &[(&str, u32)] = &[("Width", 0), ("Height", 1)];

pub const EFFECT_TARGETS: &[(&str, u32)] = &[("Fill", 0), ("Text", 1), ("Image", 2), ("Layer", 3)];

pub const UI_COMPONENT_ENUMS: &[(&str, &[(&str, u32)])] = &[
    ("AspectType", ASPECT_TYPES),
    ("DominantAxis", DOMINANT_AXES),
    ("ApplyStrokeMode", APPLY_STROKE_MODES),
    ("StrokeAlign", STROKE_ALIGNS),
    ("GradientSweep", GRADIENT_SWEEPS),
    ("PaintTarget", PAINT_TARGETS),
    ("Flow", FLOWS),
    ("Align", ALIGNS),
    ("Justify", JUSTIFIES),
    ("EffectTarget", EFFECT_TARGETS),
];

pub fn enum_types() -> impl Iterator<Item = (&'static str, &'static [(&'static str, u32)])> {
    CORE_ENUMS
        .iter()
        .chain(CONSTRAINT_ENUMS)
        .chain(UI_COMPONENT_ENUMS)
        .copied()
}

pub fn enum_items(name: &str) -> Option<&'static [(&'static str, u32)]> {
    enum_types()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, items)| items)
}

pub fn enum_item_name(enum_name: &str, value: u32) -> Option<&'static str> {
    enum_items(enum_name)?
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .map(|(name, _)| *name)
}

pub fn enum_item_value(enum_name: &str, item: &str) -> Option<u32> {
    enum_items(enum_name)?
        .iter()
        .find(|(candidate, _)| *candidate == item)
        .map(|(_, value)| *value)
}

#[cfg(test)]
mod material_tests {
    use super::*;

    #[test]
    fn named_material_ids_match_names() {
        assert_eq!(material_name(MATERIAL_PLASTIC), "Plastic");
        assert_eq!(material_name(MATERIAL_GLOW), "Glow");
        assert_eq!(material_name(MATERIAL_WATER), "Water");
        assert_eq!(material_name(MATERIAL_AIR), "Air");
    }

    #[test]
    fn material_values_are_wire_ids() {
        for (index, (_, value)) in MATERIALS.iter().enumerate() {
            assert_eq!(*value as usize, index);
        }
        assert_eq!(MATERIAL_PHYSICS.len(), MATERIALS.len());
        assert_eq!(MATERIAL_CATEGORY_OF.len(), MATERIALS.len());
        assert!(MATERIALS.len() <= MATERIAL_ID_LIMIT);
    }

    #[test]
    fn material_id_finds_by_name() {
        assert_eq!(material_id("Brick").map(material_name), Some("Brick"));
        assert_eq!(material_id("SmoothPlastic"), None);
    }
}
