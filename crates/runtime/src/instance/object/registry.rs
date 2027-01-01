use super::ComponentKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    Object,
    Gui,
    Environment,
    Camera,
    LightingScenario,
    Volume,
}

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Self::Object => "Object",
            Self::Gui => "GuiObject",
            Self::Environment => "Environment",
            Self::Camera => "Camera",
            Self::LightingScenario => "LightingScenario",
            Self::Volume => "Volume",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Shape,
    Physics,
    Gameplay,
    Rendering,
    Layout,
    Style,
    Environment,
    PostEffect,
    Camera,
}

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shape => "Shape",
            Self::Physics => "Physics",
            Self::Gameplay => "Gameplay",
            Self::Rendering => "Rendering",
            Self::Layout => "Layout",
            Self::Style => "Style",
            Self::Environment => "Environment",
            Self::PostEffect => "PostEffect",
            Self::Camera => "Camera",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    None,
    Metres,
    MetresPerSecond,
    MetresPerSecondSquared,
    RadiansPerSecond,
    Kilograms,
    Seconds,
    Times,
    Fraction,
    NewtonMetres,
    Kilometres,
    Pixels,
    Degrees,
}

impl Unit {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::None | Self::Fraction => "",
            Self::Metres => "m",
            Self::MetresPerSecond => "m/s",
            Self::MetresPerSecondSquared => "m/s²",
            Self::RadiansPerSecond => "rad/s",
            Self::Kilograms => "kg",
            Self::Seconds => "s",
            Self::Times => "×",
            Self::NewtonMetres => "N·m",
            Self::Kilometres => "km",
            Self::Pixels => "px",
            Self::Degrees => "°",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FieldInfo {
    pub name: &'static str,
    pub label: &'static str,
    pub doc: &'static str,
    pub unit: Unit,
    pub range: Option<(f64, f64)>,
    pub step: Option<f64>,
    pub basic: bool,
    pub hidden: bool,
}

const fn field(name: &'static str, label: &'static str, doc: &'static str) -> FieldInfo {
    FieldInfo {
        name,
        label,
        doc,
        unit: Unit::None,
        range: None,
        step: None,
        basic: false,
        hidden: false,
    }
}

impl FieldInfo {
    const fn basic(mut self) -> Self {
        self.basic = true;
        self
    }

    const fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }

    const fn unit(mut self, unit: Unit) -> Self {
        self.unit = unit;
        self
    }

    const fn range(mut self, min: f64, max: f64) -> Self {
        self.range = Some((min, max));
        self
    }

    const fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    pub fn label_id(&self, kind: ComponentKind) -> String {
        format!("components.{}.{}", kind.name(), self.name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnabledField {
    pub name: &'static str,
    pub inverted: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct KindInfo {
    pub kind: ComponentKind,
    pub label: &'static str,
    pub icon: &'static str,
    pub tint: &'static str,
    pub summary: &'static str,
    pub docs: &'static str,
    pub category: Category,
    pub on: &'static [Host],
    pub needs: &'static [ComponentKind],
    pub implies: &'static [ComponentKind],
    pub conflicts: &'static [ComponentKind],
    pub enabled: Option<EnabledField>,
    pub fields: &'static [FieldInfo],
    pub events: &'static [EventInfo],
}

#[derive(Clone, Copy, Debug)]
pub struct EventInfo {
    pub name: &'static str,
    pub hub: &'static str,
    pub args: &'static [(&'static str, &'static str)],
    pub doc: &'static str,
}

impl KindInfo {
    pub fn event(&self, name: &str) -> Option<&'static EventInfo> {
        self.events.iter().find(|event| event.name == name)
    }
}

impl KindInfo {
    pub fn field(&self, name: &str) -> Option<&'static FieldInfo> {
        self.fields.iter().find(|field| field.name == name)
    }

    pub fn summary_id(&self) -> String {
        format!("components.{}.summary", self.kind.name())
    }

    pub fn lives_on(&self, host: Host) -> bool {
        self.on.contains(&host)
    }
}

use ComponentKind as K;
use Unit as U;

const OBJECT: &[Host] = &[Host::Object];
const GUI: &[Host] = &[Host::Gui];
const LIGHTING: &[Host] = &[Host::Environment, Host::LightingScenario];
const AIR: &[Host] = &[Host::Environment, Host::LightingScenario, Host::Volume];
const VIEW: &[Host] = &[Host::Environment, Host::Camera, Host::Volume];

const LAYOUT: &[FieldInfo] = &[
    field(
        "Flow",
        "Flow",
        "Layout mode. Rows and columns support reverse order",
    )
    .basic(),
    field("Gap", "Gap", "Spacing between adjacent children")
        .basic()
        .unit(U::Pixels),
    field("Align", "Align", "Child alignment across the layout axis").basic(),
    field(
        "Justify",
        "Justify",
        "Distribution of children along the layout axis",
    )
    .basic(),
    field(
        "Wrap",
        "Wrap",
        "Wraps children that exceed the available space onto the next line",
    ),
    field("LineGap", "Line gap", "Spacing between wrapped lines").unit(U::Pixels),
    field("CellSize", "Cell size", "Grid cell dimensions"),
    field("CellPadding", "Cell padding", "Spacing between grid cells"),
    field("Page", "Page", "Child to display in Pages mode"),
    field("Enabled", "Enabled", "Applies the layout to child elements"),
];
const PADDING: &[FieldInfo] = &[
    field("Left", "Left", "Space inside the left edge")
        .basic()
        .unit(U::Pixels),
    field("Right", "Right", "Space inside the right edge")
        .basic()
        .unit(U::Pixels),
    field("Top", "Top", "Space inside the top edge")
        .basic()
        .unit(U::Pixels),
    field("Bottom", "Bottom", "Space inside the bottom edge")
        .basic()
        .unit(U::Pixels),
];
const SCALE: &[FieldInfo] = &[field(
    "Value",
    "Scale",
    "Scale factor for the element and its descendants",
)
.basic()
.unit(U::Times)
.range(0.0, 10.0)
.step(0.05)];
const SIZE_LIMIT: &[FieldInfo] = &[
    field("MinSize", "Smallest", "Minimum element size")
        .basic()
        .unit(U::Pixels),
    field("MaxSize", "Largest", "Maximum element size")
        .basic()
        .unit(U::Pixels),
];
const TEXT_SIZE_LIMIT: &[FieldInfo] = &[
    field(
        "Min",
        "Smallest",
        "Minimum text size during automatic scaling",
    )
    .basic()
    .unit(U::Pixels),
    field(
        "Max",
        "Largest",
        "Maximum text size during automatic scaling",
    )
    .basic()
    .unit(U::Pixels),
];
const ASPECT_RATIO: &[FieldInfo] = &[
    field("Ratio", "Ratio", "Width divided by height")
        .basic()
        .range(0.01, 100.0),
    field(
        "Type",
        "Fit",
        "Fits the element within its bounds or scales it with its parent",
    )
    .basic(),
    field(
        "DominantAxis",
        "Keeps",
        "Dimension to preserve when scaling with the parent",
    ),
];
const CORNER: &[FieldInfo] = &[field("Radius", "Radius", "Corner radius")
    .basic()
    .unit(U::Pixels)];
const STROKE: &[FieldInfo] = &[
    field("Thickness", "Thickness", "Stroke width")
        .basic()
        .unit(U::Pixels),
    field("Color", "Color", "Stroke color").basic(),
    field("Transparency", "Transparency", "Stroke transparency")
        .basic()
        .unit(U::Fraction),
    field(
        "Alignment",
        "Alignment",
        "Stroke position relative to the edge",
    ),
    field(
        "Mode",
        "Outlines",
        "Applies the stroke to the border or to the text, if present",
    ),
    field(
        "DashLength",
        "Dash",
        "Dash length. Set to 0 for a solid stroke",
    )
    .unit(U::Pixels),
    field("DashGap", "Dash gap", "Spacing between dashes").unit(U::Pixels),
    field("Stops", "Gradient", "Gradient stops along the stroke"),
    field(
        "Direction",
        "Gradient direction",
        "Direction of the stroke gradient",
    ),
    field("Enabled", "Enabled", "Draws the stroke"),
];
const OUTLINE: &[FieldInfo] = &[
    field("Thickness", "Thickness", "Outline width")
        .basic()
        .unit(U::Pixels),
    field("Color", "Color", "Outline color").basic(),
    field("Transparency", "Transparency", "Outline transparency")
        .basic()
        .unit(U::Fraction),
    field("Enabled", "Enabled", "Draws the outline"),
];
const GRADIENT: &[FieldInfo] = &[
    field("Stops", "Stops", "Gradient colors and their positions").basic(),
    field("Sweep", "Sweep", "Linear, radial or angular gradient").basic(),
    field("Direction", "Direction", "Direction of the linear gradient").basic(),
    field(
        "Paints",
        "Paints",
        "Applies the gradient to the fill, stroke or both",
    ),
    field(
        "Origin",
        "Origin",
        "Center of the radial or angular gradient",
    ),
    field("Reach", "Reach", "Radius of the radial gradient"),
    field(
        "Round",
        "Round",
        "Preserves a circular gradient on rectangular elements",
    ),
    field("Enabled", "Enabled", "Applies the gradient"),
];
const SHADOW: &[FieldInfo] = &[
    field("Color", "Color", "Shadow color").basic(),
    field("Opacity", "Opacity", "Shadow opacity")
        .basic()
        .unit(U::Fraction),
    field("Blur", "Blur", "Shadow blur radius")
        .basic()
        .unit(U::Pixels),
    field("Cast", "Offset", "Shadow offset")
        .basic()
        .unit(U::Pixels),
    field(
        "Spread",
        "Spread",
        "Distance the shadow extends beyond the edge",
    )
    .unit(U::Pixels),
    field("Enabled", "Enabled", "Draws the shadow"),
];
const INNER_SHADOW: &[FieldInfo] = &[
    field(
        "Color",
        "Color",
        "Inner shadow color. Use white to highlight the edge",
    )
    .basic(),
    field("Opacity", "Opacity", "Inner shadow opacity")
        .basic()
        .unit(U::Fraction),
    field("Blur", "Blur", "Shadow blur radius")
        .basic()
        .unit(U::Pixels),
    field("Cast", "Offset", "Offset of the inner shadow")
        .basic()
        .unit(U::Pixels),
    field(
        "Spread",
        "Spread",
        "Distance the shadow extends into the element",
    )
    .unit(U::Pixels),
    field("Enabled", "Enabled", "Draws the inner shadow"),
];
const BACKDROP: &[FieldInfo] = &[
    field("Blur", "Blur", "Blur radius for content behind the element")
        .basic()
        .unit(U::Pixels),
    field(
        "Saturation",
        "Saturation",
        "Saturation of the background after filtering",
    )
    .unit(U::Times),
    field("Enabled", "Enabled", "Applies the backdrop blur"),
];
const EFFECT: &[FieldInfo] = &[
    field("Shader", "Shader", "GuiShader used to draw the effect").basic(),
    field(
        "Target",
        "Target",
        "Applies the shader to the box, text, image or entire subtree",
    )
    .basic(),
    field(
        "Progress",
        "Progress",
        "Transition progress from 0 to 1. Sets params.progress and supplies progress() when Duration is 0",
    )
    .basic()
    .range(0.0, 1.0)
    .unit(U::Fraction),
    field(
        "Intensity",
        "Intensity",
        "Effect strength passed as params.intensity",
    )
    .basic()
    .range(0.0, 4.0),
    field("Color", "Color", "Primary color passed as params.color").basic(),
    field("Color2", "Second color", "Secondary color passed as params.color2"),
    field("Color3", "Third color", "Third color passed as params.color3"),
    field(
        "Speed",
        "Speed",
        "Playback rate for time(), passed as params.speed",
    )
    .unit(U::Times),
    field("Scale", "Scale", "Pattern scale passed as params.scale").unit(U::Times),
    field(
        "Origin",
        "Origin",
        "Normalized position within the box, measured from the top left (params.origin)",
    ),
    field(
        "Direction",
        "Direction",
        "Effect direction, such as the direction of a wipe (params.direction)",
    ),
    field(
        "Seed",
        "Seed",
        "Random seed for this element (params.seed)",
    ),
    field(
        "Overflow",
        "Overflow",
        "Extra drawing space outside the box for effects such as glows",
    )
    .unit(U::Pixels)
    .range(0.0, 512.0),
    field(
        "Duration",
        "Duration",
        "Timeline length for elapsed() and progress() after the element appears. At 0, progress() returns Progress",
    )
    .unit(U::Seconds)
    .range(0.0, 600.0),
    field(
        "Replay",
        "Replay",
        "Changing this value restarts the timeline",
    ),
    field(
        "BehindBlur",
        "Behind blur",
        "Background blur radius for sample_behind_blurred",
    )
    .unit(U::Pixels)
    .range(0.0, 128.0),
    field("Enabled", "Enabled", "Draws the effect"),
];
const LINE: &[FieldInfo] = &[
    field(
        "Points",
        "Points",
        "Path coordinates in pixels relative to the top left of the element",
    )
    .basic()
    .hidden(),
    field(
        "Curved",
        "Curved",
        "Interprets points as cubic Bézier segments. Each segment adds two control points and an endpoint",
    ),
    field(
        "Closed",
        "Closed",
        "Connects the last point to the first so the path can be filled",
    ),
    field(
        "Thickness",
        "Thickness",
        "Line width. Set to 0 to hide the line",
    )
    .basic()
    .unit(U::Pixels),
    field("Color", "Color", "Stroke color").basic(),
    field("Transparency", "Transparency", "Stroke transparency")
        .basic()
        .unit(U::Fraction),
    field(
        "Stops",
        "Gradient",
        "Gradient stops from the start of the path to the end",
    ),
    field(
        "DashLength",
        "Dash",
        "Dash length. Set to 0 for a solid stroke",
    )
    .unit(U::Pixels),
    field("DashGap", "Dash gap", "Spacing between dashes").unit(U::Pixels),
    field("Glow", "Glow", "Radius of the glow around the line").unit(U::Pixels),
    field("GlowTransparency", "Glow transparency", "Glow transparency").unit(U::Fraction),
    field("FillColor", "Fill color", "The color inside a closed path"),
    field(
        "FillTransparency",
        "Fill transparency",
        "Fill transparency. Set to 1 to disable the fill",
    )
    .unit(U::Fraction),
    field("Enabled", "Enabled", "Draws the line"),
];

const SKY: &[FieldInfo] = &[
    field("SkyboxHdr", "Environment map", "Equirectangular .hdr environment map for the sky and lighting. Overrides the six skybox faces").basic(),
    field("StarCount", "Stars", "Number of stars visible at night").basic().range(0.0, 5000.0).step(100.0),
    field("CelestialBodiesShown", "Sun and moon", "Draws the sun and moon").basic(),
    field("SkyBrightness", "Brightness", "Physical sky brightness, independent of direct sunlight on surfaces").basic().range(0.0, 4.0).step(0.05),
    field("TwilightGlow", "Twilight glow", "Sky glow at sunrise and sunset").basic().range(0.0, 4.0).step(0.05),
    field("SkyboxBrightness", "Map brightness", "Intensity multiplier for environment lighting").range(0.0, 10_000.0),
    field("SkyboxRotation", "Map rotation", "Rotation of the environment map around the up axis").unit(U::Degrees).range(0.0, 360.0),
    field("SunAngularSize", "Sun size", "Apparent angular diameter of the sun").unit(U::Degrees).range(0.0, 60.0),
    field("MoonAngularSize", "Moon size", "Apparent angular diameter of the moon").unit(U::Degrees).range(0.0, 60.0),
    field("MoonPhase", "Moon phase", "Lunar phase from 0 to 1. Both endpoints represent a new moon and 0.5 represents a full moon").unit(U::Fraction).range(0.0, 1.0),
    field("SkyboxBk", "Back face", "Image asset for the back skybox face"),
    field("SkyboxDn", "Bottom face", "Image asset for the bottom skybox face"),
    field("SkyboxFt", "Front face", "Image asset for the front skybox face"),
    field("SkyboxLf", "Left face", "Image asset for the left skybox face"),
    field("SkyboxRt", "Right face", "Image asset for the right skybox face"),
    field("SkyboxUp", "Top face", "Image asset for the top skybox face"),
];
const ATMOSPHERE: &[FieldInfo] = &[
    field("Density", "Density", "Atmospheric density")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field(
        "Color",
        "Color",
        "Tint applied to objects viewed through the atmosphere",
    )
    .basic(),
    field(
        "DecayColor",
        "Decay color",
        "Atmospheric tint away from the sun",
    )
    .basic(),
    field("Glare", "Glare", "Intensity of the glow around the sun")
        .basic()
        .range(0.0, 10.0),
    field("Haze", "Haze", "Haze intensity at the horizon")
        .basic()
        .range(0.0, 10.0),
    field(
        "DistanceOffset",
        "Starts at",
        "Haze start position from −1 at the camera to 1 at the horizon",
    )
    .range(-1.0, 1.0),
    field(
        "HeightFalloff",
        "Height falloff",
        "Rate at which air density decreases with altitude",
    )
    .range(0.0, 1.0e6),
    field(
        "HeightOffset",
        "Height offset",
        "Reference altitude for air density",
    )
    .unit(U::Metres),
    field(
        "PlanetRadius",
        "Planet radius",
        "Planet radius used to calculate the horizon distance. Earth has a radius of about 6360 km",
    )
    .unit(U::Kilometres)
    .range(10.0, 100_000.0),
    field(
        "RayleighScattering",
        "Rayleigh",
        "Rayleigh scattering relative to Earth. Higher values produce a bluer sky",
    )
    .unit(U::Times)
    .range(0.0, 20.0),
    field(
        "MieScattering",
        "Mie",
        "Scattering by dust and haze relative to Earth",
    )
    .unit(U::Times)
    .range(0.0, 50.0),
    field(
        "OzoneAbsorption",
        "Ozone",
        "Ozone absorption relative to Earth. Affects the blue tint after sunset",
    )
    .unit(U::Times)
    .range(0.0, 20.0),
];
const CLOUDS: &[FieldInfo] = &[
    field("Cover", "Cover", "Fraction of sky covered by clouds")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("Density", "Density", "Cloud opacity")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("Color", "Color", "Cloud color").basic(),
    field("WindSpeed", "Wind speed", "Cloud drift speed")
        .basic()
        .unit(U::MetresPerSecond)
        .range(0.0, 140.0),
    field("WindDirection", "Wind direction", "Cloud drift direction"),
    field(
        "Altitude",
        "Altitude",
        "Height of the volumetric cloud base above the ground",
    )
    .unit(U::Metres)
    .range(0.0, 14_000.0),
    field(
        "Thickness",
        "Thickness",
        "Vertical thickness of the volumetric cloud layer",
    )
    .unit(U::Metres)
    .range(56.0, 11_200.0),
    field(
        "Detail",
        "Detail",
        "Amount of fine detail along cloud edges",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("Seed", "Seed", "Seed for the cloud distribution"),
    field(
        "Scale",
        "Scale",
        "Scale of cloud formations and their spacing. A value of 2 doubles both",
    )
    .unit(U::Times)
    .range(0.1, 10.0),
    field(
        "Variation",
        "Variation",
        "Cloud distribution from uniform cover at 0 to distinct banks at 1",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "Evolution",
        "Evolution",
        "Rate at which drifting clouds change shape",
    )
    .range(0.0, 10.0),
    field(
        "HighCover",
        "High cloud",
        "Coverage of thin clouds above the main layer",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "HighImage",
        "High cloud image",
        "Optional equirectangular map of high clouds lit by the sun. White represents cloud and black represents clear sky. Defaults to procedural clouds",
    ),
    field("Enabled", "Enabled", "Draws the cloud layer"),
];
const LIGHTMAPS: &[FieldInfo] = &[
    field(
        "Enabled",
        "Enabled",
        "Uses baked lightmaps for static objects. When disabled, lighting comes from probes and dynamic global illumination",
    )
    .basic(),
    field(
        "TexelsPerMetre",
        "Texels per meter",
        "Lightmap resolution in texels per meter of surface",
    )
    .basic()
    .range(0.05, 64.0),
    field(
        "MaxAtlasSize",
        "Page size",
        "Each lightmap page's width and height in texels",
    )
    .range(128.0, 8192.0),
    field(
        "Padding",
        "Padding",
        "Padding in texels around each chart to prevent sampling adjacent charts",
    )
    .range(0.0, 16.0),
    field(
        "MaxCharts",
        "Most charts",
        "Objects exceeding this chart count receive no lightmap",
    )
    .range(1.0, 4096.0),
    field(
        "Bounces",
        "Bounces",
        "Number of light bounces to bake",
    )
    .basic()
    .range(1.0, 4.0),
    field(
        "Samples",
        "Samples",
        "Rays per texel per bounce. More rays reduce noise and increase bake time",
    )
    .range(8.0, 4096.0),
    field(
        "BakedLighting",
        "Baked lightmaps",
        "Lightmap data written by Studio during baking",
    ),
];
const fn on_off(doc: &'static str) -> FieldInfo {
    field("Enabled", "Enabled", doc)
}
const BLOOM: &[FieldInfo] = &[
    field("Intensity", "Intensity", "Bloom intensity")
        .basic()
        .range(0.0, 1.0e3),
    field("Size", "Size", "Bloom radius")
        .basic()
        .range(0.0, 1.0e3),
    field(
        "Threshold",
        "Threshold",
        "Minimum pixel brightness that contributes to bloom",
    )
    .basic()
    .range(0.0, 1.0e3),
    field(
        "EnergyConserving",
        "Energy conserving",
        "Redistributes light from bright pixels to preserve overall frame brightness",
    ),
    field(
        "GlowHalo",
        "Glow halo",
        "Strength of the separate Glow halo. Set to 0 to use bloom alone",
    )
    .range(0.0, 8.0),
    field(
        "GlowHaloSize",
        "Glow halo size",
        "Scale factor for the default Glow halo radius",
    )
    .unit(U::Times)
    .range(0.25, 4.0),
    on_off("Applies the effect"),
];
const BLUR: &[FieldInfo] = &[
    field("Size", "Size", "Blur radius for the full frame")
        .basic()
        .unit(U::Pixels)
        .range(0.0, 56.0),
    on_off("Applies the effect"),
];
const COLOR_CORRECTION: &[FieldInfo] = &[
    field("Brightness", "Brightness", "Brightness adjustment")
        .basic()
        .range(-1.0e3, 1.0e3)
        .step(0.01),
    field("Contrast", "Contrast", "Contrast adjustment")
        .basic()
        .range(-1.0e3, 1.0e3)
        .step(0.01),
    field("Saturation", "Saturation", "Color saturation adjustment")
        .basic()
        .range(-1.0e3, 1.0e3)
        .step(0.01),
    field("TintColor", "Tint", "Color multiplier applied to the frame").basic(),
    on_off("Applies the effect"),
];
const COLOR_GRADING: &[FieldInfo] = &[
    field("ShadowsTint", "Shadows", "Shadow tint").basic(),
    field("MidtonesTint", "Midtones", "Midtone tint").basic(),
    field("HighlightsTint", "Highlights", "Highlight tint").basic(),
    field(
        "Temperature",
        "White balance",
        "White point in kelvin. Values above 6500 warm the image and lower values cool it",
    )
    .basic()
    .range(1000.0, 15000.0)
    .step(50.0),
    field(
        "Tint",
        "Tint",
        "White balance shift toward magenta for positive values and green for negative values",
    )
    .range(-1.0, 1.0)
    .step(0.01),
    field(
        "LookupTable",
        "Lookup table",
        "Lookup table asset for color grading",
    ),
    field(
        "LookupStrength",
        "Lookup strength",
        "Strength of the color grading lookup table",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    on_off("Applies the effect"),
];
const DEPTH_OF_FIELD: &[FieldInfo] = &[
    field(
        "FocusDistance",
        "Focus distance",
        "Distance from the camera to the focal plane",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, 1.0e6),
    field(
        "InFocusRadius",
        "In-focus depth",
        "Depth of the region in focus",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, 1.0e6),
    field(
        "NearIntensity",
        "Near blur",
        "Blur strength in front of the focus region",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "FarIntensity",
        "Far blur",
        "Blur strength behind the focus region",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    on_off("Applies the effect"),
];
const SUN_RAYS: &[FieldInfo] = &[
    field("Intensity", "Intensity", "Ray intensity")
        .basic()
        .range(0.0, 1.0e3)
        .step(0.01),
    field("Spread", "Spread", "Ray spread")
        .basic()
        .range(0.0, 1.0e3)
        .step(0.01),
    on_off("Applies the effect"),
];
const VIGNETTE: &[FieldInfo] = &[
    field(
        "Intensity",
        "Intensity",
        "Vignette strength at the edges of the frame",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "Size",
        "Size",
        "Distance the vignette extends toward the center",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("Smoothness", "Smoothness", "Softness of the vignette edge")
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("Color", "Color", "Vignette color"),
    on_off("Applies the effect"),
];
const CHROMATIC_ABERRATION: &[FieldInfo] = &[
    field(
        "Intensity",
        "Intensity",
        "Color channel separation at the frame edges",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    on_off("Applies the effect"),
];
const LENS_DISTORTION: &[FieldInfo] = &[
    field(
        "Intensity",
        "Intensity",
        "Lens distortion strength. Negative values pinch the image",
    )
    .basic()
    .range(-1.0, 1.0),
    field("Zoom", "Zoom", "Zoom factor used to crop distorted edges")
        .unit(U::Times)
        .range(0.5, 2.0),
    on_off("Applies the effect"),
];
const FILM_GRAIN: &[FieldInfo] = &[
    field("Intensity", "Intensity", "Film grain intensity")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("Size", "Size", "Grain size")
        .basic()
        .unit(U::Times)
        .range(0.5, 4.0),
    on_off("Applies the effect"),
];
const MOTION_BLUR: &[FieldInfo] = &[
    field("Intensity", "Intensity", "Blur strength for moving objects")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    on_off("Applies the effect"),
];
const LOCAL_EXPOSURE: &[FieldInfo] = &[
    field(
        "HighlightContrastScale",
        "Highlight contrast",
        "Fraction of highlight contrast preserved",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "ShadowContrastScale",
        "Shadow contrast",
        "Fraction of shadow contrast preserved",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("DetailStrength", "Detail", "Fine detail enhancement").range(0.0, 4.0),
    on_off("Applies the effect"),
];
const GLOBAL_ILLUMINATION: &[FieldInfo] = &[
    field(
        "IndirectIntensity",
        "Indirect light",
        "Intensity of bounced light and skylight",
    )
    .basic()
    .unit(U::Times)
    .range(0.0, 4.0),
    on_off("Enables dynamic global illumination"),
];
const LENS_FLARE: &[FieldInfo] = &[
    field("Intensity", "Intensity", "Lens flare intensity")
        .basic()
        .range(0.0, 4.0),
    field(
        "Threshold",
        "Threshold",
        "Minimum apparent brightness for a light to produce a flare",
    )
    .basic()
    .range(0.0, 50.0),
    field("Color", "Color", "Lens flare tint"),
    field("Halo", "Halo", "Intensity of the ring around bright lights").range(0.0, 2.0),
    field(
        "Dirt",
        "Lens dirt",
        "Light scattered by dust and smudges on the lens",
    )
    .range(0.0, 2.0),
    on_off("Applies the effect"),
];
const WETNESS: &[FieldInfo] = &[
    field(
        "Wetness",
        "Wetness",
        "Surface wetness in areas exposed to the sky",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("Puddles", "Puddles", "Puddle coverage on flat ground")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("Rain", "Rain", "Rain intensity on puddles")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    on_off("Applies the effect"),
];
const FOG: &[FieldInfo] = &[
    field(
        "Density",
        "Density",
        "Fraction of light absorbed per meter at the specified height",
    )
    .basic()
    .range(0.0, 2.0)
    .step(0.002),
    field("Color", "Color", "Color of light scattered by fog").basic(),
    field("Height", "Height", "Altitude below which fog density is highest")
        .basic()
        .unit(U::Metres),
    field(
        "HeightFalloff",
        "Height falloff",
        "Height over which density drops by two thirds. Set to 0 for uniform density",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, 1.0e4),
    field(
        "StartDistance",
        "Start distance",
        "Distance from the camera to the start of the fog",
    )
    .unit(U::Metres)
    .range(0.0, 1.0e5),
    field(
        "Anisotropy",
        "Anisotropy",
        "Bias toward forward scattering. Positive values create a glow around light sources seen through fog",
    )
    .range(-0.9, 0.9)
    .step(0.05),
    field("Emission", "Emission", "Color of light emitted by fog"),
    field(
        "EmissionBrightness",
        "Emission brightness",
        "Brightness of light emitted by fog",
    )
    .range(0.0, 100.0),
    field(
        "SunScattering",
        "Sun scattering",
        "Scattering intensity for sunlight and moonlight",
    )
    .unit(U::Times)
    .range(0.0, 16.0),
    field(
        "LightScattering",
        "Light scattering",
        "Scattering intensity for lights marked Volumetric",
    )
    .unit(U::Times)
    .range(0.0, 16.0),
    field(
        "AmbientScattering",
        "Ambient scattering",
        "Scattering intensity for skylight and indirect light",
    )
    .unit(U::Times)
    .range(0.0, 16.0),
    field(
        "MultipleScattering",
        "Multiple scattering",
        "Multiple scattering carries light deeper into dense fog and softens shadows",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "Diffusion",
        "Diffusion",
        "Light spread through fog and fog volumes. Higher values soften distant objects and add halos around lights",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "DiffusionSize",
        "Diffusion size",
        "Radius of the diffusion effect",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("Noise", "Noise", "Strength of the noise that breaks fog into wisps")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field("NoiseScale", "Noise scale", "Size of fog wisps")
        .unit(U::Metres)
        .range(0.1, 1.0e3),
    field(
        "NoiseVelocity",
        "Noise velocity",
        "Wisp drift speed",
    )
    .unit(U::MetresPerSecond),
    field(
        "Volumetric",
        "Volumetric",
        "Enables fog shadows, light shafts, local lights and wisps when supported by the quality preset. Disable for faster, uniform fog",
    ),
    field(
        "VolumetricDistance",
        "Volumetric distance",
        "Distance at which volumetric fog switches to smooth fog. Set to 0 to use the quality preset",
    )
    .unit(U::Metres)
    .range(0.0, 2.0e3),
    field(
        "Smoothing",
        "Smoothing",
        "Fraction of the previous frame retained. Higher values reduce flicker but delay lighting changes",
    )
    .unit(U::Fraction)
    .range(0.0, 0.98),
    on_off("Applies the effect"),
];
const SNOW: &[FieldInfo] = &[
    field(
        "Coverage",
        "Coverage",
        "Snow coverage on upward-facing surfaces exposed to the sky",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    on_off("Applies the effect"),
];

#[allow(clippy::too_many_arguments)]
const fn environment_kind(
    kind: ComponentKind,
    label: &'static str,
    icon: &'static str,
    tint: &'static str,
    summary: &'static str,
    docs: &'static str,
    category: Category,
    on: &'static [Host],
    enabled: Option<EnabledField>,
    fields: &'static [FieldInfo],
) -> KindInfo {
    KindInfo {
        kind,
        label,
        icon,
        tint,
        summary,
        docs,
        category,
        on,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled,
        fields,
        events: &[],
    }
}

const fn gui_kind(
    kind: ComponentKind,
    label: &'static str,
    icon: &'static str,
    summary: &'static str,
    docs: &'static str,
    category: Category,
    enabled: Option<EnabledField>,
    fields: &'static [FieldInfo],
) -> KindInfo {
    KindInfo {
        kind,
        label,
        icon,
        tint: "gui",
        summary,
        docs,
        category,
        on: GUI,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled,
        fields,
        events: &[],
    }
}

const ENABLED: Option<EnabledField> = Some(EnabledField {
    name: "Enabled",
    inverted: false,
});

const GEOMETRY: &[FieldInfo] = &[
    field(
        "Shape",
        "Shape",
        "Primitive shape, such as Block, Ball, Cylinder, or Wedge",
    )
    .basic(),
    field("Size", "Size", "Full dimensions along each axis")
        .basic()
        .unit(U::Metres)
        .step(0.05),
    field("Asset", "Mesh asset", "Mesh file for asset-based geometry"),
    field("MeshOffset", "Mesh offset", "Mesh offset within the Object").unit(U::Metres),
    field("MeshScale", "Mesh scale", "Local mesh scale").unit(U::Times),
    field("Extent", "Mesh extent", "Original dimensions of the mesh")
        .unit(U::Metres)
        .hidden(),
    field("Mesh", "Mesh", "Mesh data").hidden(),
    field("Deformation", "Deformation", "Mesh deformation settings").hidden(),
    field(
        "Operands",
        "Operands",
        "Source shapes used by Separate to undo a solid operation",
    )
    .hidden(),
];

const RENDERABLE: &[FieldInfo] = &[
    field("Visible", "Visible", "Enables rendering").basic(),
    field("Color", "Color", "Surface color").basic(),
    field("Material", "Material", "Surface material").basic(),
    field(
        "Transparency",
        "Transparency",
        "Surface transparency (1 hides the surface)",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0)
    .step(0.05),
    field(
        "CastShadow",
        "Casts shadow",
        "Casts shadows on other surfaces",
    )
    .basic(),
    field(
        "Reflectance",
        "Reflectance",
        "Strength of environmental reflections",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0)
    .step(0.05),
    field(
        "MaterialVariant",
        "Material variant",
        "Name of the MaterialVariant used for rendering",
    ),
    field(
        "MaterialAsset",
        "Project material",
        "Project material that overrides the built-in material (asset://…/Materials/…)",
    ),
    field(
        "TextureId",
        "Texture",
        "Texture applied to the entire object",
    ),
    field(
        "VertexColor",
        "Texture tint",
        "Multiplies a mesh texture's colors",
    ),
    field("RenderLayer", "Render layer", "Render pass for this object"),
    field(
        "VisibilityMask",
        "Camera layers",
        "Visibility layers. A camera renders the object if its culling mask shares at least one bit",
    ),
    field(
        "Surface",
        "Surface maps",
        "Color, normal, metalness and roughness maps",
    )
    .hidden(),
    field(
        "LightmapScale",
        "Lightmap scale",
        "Lightmap resolution multiplier for static objects. Set to 0 to disable lightmapping",
    )
    .unit(U::Times)
    .range(0.0, 16.0),
    field(
        "HiddenBones",
        "Hidden bones",
        "Comma-separated bone names to exclude from rendering and shadows, including their descendants",
    ),
];

const COLLIDER: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Enables collision detection").basic(),
    field(
        "Shape",
        "Shape",
        "Collision primitive (defaults to the Geometry shape)",
    )
    .basic(),
    field("Size", "Size", "Dimensions of the collision primitive")
        .basic()
        .unit(U::Metres)
        .step(0.05),
    field(
        "Fidelity",
        "Fit",
        "Collision approximation for the geometry (Box, convex Hull or Exact)",
    )
    .basic(),
    field(
        "Sensor",
        "Trigger",
        "Detects overlaps without blocking movement",
    )
    .basic(),
    field(
        "Material",
        "Physics material",
        "Material that supplies density, friction and restitution",
    )
    .basic(),
    field(
        "CanTouch",
        "Touch events",
        "Emits Touched and TouchEnded events",
    ),
    field(
        "CanQuery",
        "Hit by raycasts",
        "Includes this collider in raycasts and overlap queries",
    ),
    field(
        "Massless",
        "Massless",
        "Excludes this collider from mass calculations while retaining collisions",
    ),
    field(
        "CustomPhysicalProperties",
        "Custom physics",
        "Overrides the material's density, friction, and restitution",
    ),
    field(
        "CollisionGroup",
        "Collision group",
        "Group used to filter collisions with other groups",
    ),
    field(
        "SurfaceVelocity",
        "Surface velocity",
        "Surface velocity for effects such as conveyors and currents",
    )
    .unit(U::MetresPerSecond),
];

const RIGID_BODY: &[FieldInfo] = &[
    field(
        "Mode",
        "Mode",
        "Dynamic bodies follow physics. Scripts control kinematic bodies",
    )
    .basic(),
    field(
        "Mass",
        "Mass",
        "Body mass override. Set to 0 to derive mass from colliders",
    )
    .basic()
    .unit(U::Kilograms)
    .range(0.0, 1.0e7),
    field(
        "GravityScale",
        "Gravity scale",
        "Gravity multiplier. Set to 0 to disable gravity",
    )
    .basic()
    .unit(U::Times)
    .range(-64.0, 64.0)
    .step(0.1),
    field("LinearVelocity", "Velocity", "Linear velocity").unit(U::MetresPerSecond),
    field("AngularVelocity", "Angular velocity", "Angular velocity").unit(U::RadiansPerSecond),
    field(
        "Target",
        "Kinematic target",
        "Source of the kinematic body's transform",
    ),
    field(
        "Massless",
        "Massless",
        "Excludes this body from the mass of the jointed mechanism",
    ),
    field(
        "ParentOffset",
        "Parent offset",
        "Transform relative to the parent while following it",
    )
    .hidden(),
];

const WALK_MODE: &[FieldInfo] = &[
    field("WalkSpeed", "Walk speed", "Walking speed")
        .basic()
        .unit(U::MetresPerSecond),
    field("Acceleration", "Acceleration", "Ground acceleration"),
    field("Deceleration", "Deceleration", "Ground braking rate"),
    field(
        "Responsiveness",
        "Responsiveness",
        "Response speed when changing direction",
    ),
    field("StepHeight", "Step height", "Maximum step height").unit(U::Metres),
    field("MaxSlopeAngle", "Steepest slope", "Maximum walkable slope").unit(U::Degrees),
    field(
        "FloorSnapDistance",
        "Floor snap",
        "Maximum downward distance for snapping to the floor",
    )
    .unit(U::Metres),
    field(
        "CoyoteTime",
        "Coyote time",
        "Time after leaving a ledge during which the character still counts as grounded",
    )
    .unit(U::Seconds),
    field(
        "AutoJump",
        "Auto jump",
        "Jumps onto ledges in the movement path",
    ),
    field(
        "RootMotion",
        "Root motion",
        "Uses root motion from the animation to move the character",
    ),
];

const FALL_MODE: &[FieldInfo] = &[
    field(
        "JumpHeight",
        "Jump height",
        "Jump height. Set to 0 to disable jumping",
    )
    .basic()
    .unit(U::Metres),
    field(
        "AirAcceleration",
        "Air control",
        "Acceleration available for steering in midair",
    ),
    field(
        "AirJumps",
        "Air jumps",
        "Additional jumps allowed before landing",
    ),
    field(
        "JumpBufferTime",
        "Jump buffer",
        "Time before landing during which a jump input is queued",
    )
    .unit(U::Seconds),
    field(
        "GravityScale",
        "Gravity scale",
        "Gravity multiplier. A value of 1 uses world gravity",
    )
    .unit(U::Times),
];

const SWIM_MODE: &[FieldInfo] = &[
    field(
        "Speed",
        "Swim speed",
        "Swimming speed as a fraction of walking speed",
    )
    .basic()
    .unit(U::Times),
    field("Acceleration", "Acceleration", "Swimming acceleration"),
    field(
        "VerticalAcceleration",
        "Rising",
        "Acceleration when swimming up or down",
    ),
    field(
        "Responsiveness",
        "Responsiveness",
        "Response speed when changing direction in water",
    ),
    field(
        "Depth",
        "Depth",
        "Depth of the character's center while floating",
    )
    .unit(U::Metres),
];

const CLIMB_MODE: &[FieldInfo] = &[
    field(
        "Speed",
        "Climb speed",
        "Climbing speed as a fraction of walking speed",
    )
    .basic()
    .unit(U::Times),
    field("Reach", "Reach", "Maximum distance to a climbable surface").unit(U::Metres),
    field(
        "Engage",
        "Engage",
        "Cosine threshold for the approach angle required to start climbing",
    ),
];

const FLY_MODE: &[FieldInfo] = &[
    field("Active", "Flying", "Whether the character is flying").basic(),
    field("Speed", "Fly speed", "Flight speed").unit(U::MetresPerSecond),
    field("Acceleration", "Acceleration", "Flight acceleration"),
];

const CAMERA_RIG: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Allows the camera to select this rig").basic(),
    field(
        "Priority",
        "Priority",
        "The camera selects the eligible rig with the highest priority",
    )
    .basic(),
    field(
        "Channels",
        "Channels",
        "Bit mask of eligible cameras. Must overlap Camera.ChannelMask",
    ),
    field("FieldOfView", "Field of view", "Vertical field of view")
        .unit(U::Degrees)
        .basic(),
    field(
        "BlendTime",
        "Blend time",
        "Transition duration. Negative values use the camera default",
    )
    .unit(U::Seconds),
    field(
        "BlendStyle",
        "Blend style",
        "Transition style. Default uses the camera setting",
    ),
    field(
        "UpdateAlways",
        "Update always",
        "Tracks targets while inactive so the rig is ready for a cut",
    ),
];

const FOLLOW: &[FieldInfo] = &[
    field("Target", "Target", "Follow target").basic(),
    field("Offset", "Offset", "Position relative to the target")
        .unit(U::Metres)
        .basic(),
    field(
        "InTargetSpace",
        "Turns with target",
        "Rotates the offset with the target. Disable to use world coordinates",
    ),
    field("Damping", "Damping", "Time to catch up to the target").unit(U::Seconds),
];

const ORBIT: &[FieldInfo] = &[
    field("Target", "Target", "Orbit target").basic(),
    field("Distance", "Distance", "Orbit radius")
        .unit(U::Metres)
        .basic(),
    field("MinDistance", "Nearest", "Minimum zoom distance").unit(U::Metres),
    field("MaxDistance", "Farthest", "Maximum zoom distance").unit(U::Metres),
    field("Yaw", "Yaw", "Orbit angle around the target").unit(U::Degrees),
    field(
        "Pitch",
        "Pitch",
        "Vertical orbit angle. Negative values place the camera above the target",
    )
    .unit(U::Degrees),
    field("Height", "Height", "Aim height above the target origin").unit(U::Metres),
    field(
        "Damping",
        "Damping",
        "Time to catch up to the moving target",
    )
    .unit(U::Seconds),
    field(
        "ZoomAction",
        "Zoom action",
        "Axis1 zoom action. Positive values zoom in and negative values zoom out",
    ),
    field(
        "FirstPersonBelow",
        "First person below",
        "Switches to first person below this distance",
    )
    .unit(U::Metres),
    field(
        "ZoomDamping",
        "Zoom damping",
        "Zoom transition time. Set to 0 for instant zoom",
    )
    .unit(U::Seconds),
];

const THIRD_PERSON: &[FieldInfo] = &[
    field("Target", "Target", "Target for the over-the-shoulder view").basic(),
    field(
        "Distance",
        "Distance",
        "Camera distance behind the shoulder",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "ShoulderOffset",
        "Shoulder",
        "Shoulder position in the target's local coordinates",
    )
    .unit(U::Metres),
    field("Damping", "Damping", "Time to catch up to the target").unit(U::Seconds),
];

const FIRST_PERSON: &[FieldInfo] = &[
    field("Target", "Target", "First-person view target").basic(),
    field("Height", "Height", "Eye height above the target origin").unit(U::Metres),
];

const DOLLY: &[FieldInfo] = &[
    field(
        "Path",
        "Path",
        "Object with the Curve component that defines the camera rail",
    )
    .basic(),
    field(
        "Position",
        "Position",
        "Normalized position along the rail from 0 to 1",
    )
    .unit(U::Fraction)
    .basic(),
    field(
        "Track",
        "Track",
        "Keeps the camera at the nearest point on the rail to this target",
    ),
    field("Damping", "Damping", "Time to reach the target position").unit(U::Seconds),
];

const CURVE: &[FieldInfo] = &[
    field(
        "Type",
        "Type",
        "CatmullRom interpolates through the points. Bezier uses each point's handles",
    )
    .basic(),
    field("Closed", "Closed", "Connects the last point to the first").basic(),
    field(
        "Points",
        "Points",
        "Control points with handles, roll, scale and custom data",
    )
    .hidden(),
];

const FOLLOW_CURVE: &[FieldInfo] = &[
    field(
        "Curve",
        "Curve",
        "Object whose Curve component defines the path",
    )
    .basic(),
    field(
        "Speed",
        "Speed",
        "Travel speed. Negative values reverse direction",
    )
    .unit(U::MetresPerSecond)
    .basic(),
    field("Distance", "Distance", "Distance along the curve").unit(U::Metres),
    field(
        "End",
        "At the end",
        "Stops, loops to the start or reverses direction at each endpoint",
    ),
    field(
        "Align",
        "Faces along",
        "Orients the object along the curve tangent",
    ),
    field("Playing", "Playing", "Advances along the curve"),
    field(
        "Offset",
        "Offset",
        "Offset in the local coordinate frame of the curve",
    )
    .unit(U::Metres),
];

const CURVE_MESH: &[FieldInfo] = &[
    field(
        "Curve",
        "Curve",
        "Object that supplies the sweep path. Defaults to the object's own Curve, then its parent's",
    ),
    field("Profile", "Profile", "Road, Pipe, Rail, Wall or Fence").basic(),
    field(
        "Width",
        "Width",
        "Road width, pipe width or gap between rails",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "Height",
        "Height",
        "Road thickness or height of the wall, rail or fence",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "Sides",
        "Sides",
        "Number of sides in the pipe cross section",
    ),
    field("Spacing", "Post spacing", "Spacing between fence posts").unit(U::Metres),
    field(
        "TextureLength",
        "Texture length",
        "Distance covered by one texture repeat",
    )
    .unit(U::Metres),
];

const DESTRUCTIBLE: &[FieldInfo] = &[
    field(
        "Strength",
        "Strength",
        "Damage required to detach a piece. Impact damage equals the impulse in N·s",
    )
    .basic(),
    field(
        "DamageRadius",
        "Damage radius",
        "Distance from the impact at which damage falls to zero",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "BreakOnImpact",
        "Breaks on impact",
        "Allows impact damage. Scripts can always call ApplyDamage",
    )
    .basic(),
    field(
        "Collapse",
        "Collapse",
        "Detaches pieces that lose structural support",
    ),
    field(
        "DebrisLifetime",
        "Debris lifetime",
        "Lifetime of detached pieces. Set to 0 to keep them indefinitely",
    )
    .unit(U::Seconds),
    field(
        "MaxDebris",
        "Max debris",
        "Maximum number of detached pieces. Removes the oldest first",
    ),
    field(
        "Pattern",
        "Pattern",
        "Voronoi distributes pieces evenly, Clustered groups them near points, Slices uses planes and Points creates one piece per point",
    ),
    field("Pieces", "Pieces", "Target number of fracture pieces"),
    field("Seed", "Seed", "Seed for the fracture pattern"),
    field("InsideColor", "Inside color", "Color of exposed cut faces"),
    field(
        "InsideMaterial",
        "Inside material",
        "Material of exposed cut faces",
    ),
    field(
        "InsideTexture",
        "Inside texture",
        "Texture on cut faces (image or texture graph output)",
    ),
];

const DESTRUCTIBLE_EVENTS: &[EventInfo] = &[EventInfo {
    name: "Broken",
    hub: "Destructible.Broken",
    args: &[("pieces", "number"), ("position", "Vector3")],
    doc: "Reports the number of pieces detached and the position of the impact or damage.",
}];

const FAR_LOOK: &[FieldInfo] = &[
    field(
        "FromLevel",
        "From level",
        "First automatic level of detail that uses these maps. Level 1 is the first simplified mesh",
    )
    .basic(),
    field(
        "ColorMap",
        "Color map",
        "Surface color sampled at the mesh UV coordinates",
    )
    .basic(),
    field("NormalMap", "Normal map", "Tangent-space normals"),
    field("RoughnessMap", "Roughness map", "Roughness"),
    field("MetalnessMap", "Metalness map", "Metalness"),
    field("OcclusionMap", "Occlusion map", "Ambient occlusion"),
    field("EmissiveMask", "Emissive mask", "Mask that selects emissive areas"),
];

const CURVE_TERRAIN: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Applies the terrain modification"),
    field(
        "Mode",
        "Mode",
        "Flatten (a road bed), Carve (a river bed), Raise (an embankment), Paint or Tunnel",
    )
    .basic(),
    field("Width", "Width", "Width perpendicular to the curve")
        .unit(U::Metres)
        .basic(),
    field(
        "Depth",
        "Depth",
        "Depth below the curve in Carve mode or tunnel height in Tunnel mode",
    )
    .unit(U::Metres),
    field(
        "Shoulder",
        "Shoulder",
        "Distance over which the modified surface blends into the surrounding terrain",
    )
    .unit(U::Metres)
    .basic(),
    field("Material", "Material", "Material of the modified terrain").basic(),
    field(
        "Layer",
        "Layer",
        "Name of the terrain layer to use instead of Material",
    ),
    field(
        "Softness",
        "Softness",
        "Material transition width from a sharp boundary at 0 to half the path width at 1",
    )
    .range(0.0, 1.0),
    field(
        "Breakup",
        "Breakup",
        "Amount of random variation along the material boundary",
    )
    .range(0.0, 1.0),
    field(
        "Curve",
        "Curve",
        "Object that supplies the path. Defaults to the object's own Curve, then its parent's",
    ),
    field(
        "Order",
        "Order",
        "Higher values take precedence at intersections",
    ),
];

const TERRAIN_STAMP: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Applies the terrain modification"),
    field(
        "Shape",
        "Shape",
        "Hill, Mountain, Ridge (its crest runs along X), Mesa, Crater, or Image for a heightmap",
    )
    .basic(),
    field(
        "Image",
        "Image",
        "Grayscale heightmap. White marks the highest elevation. Use 16-bit images for smoother slopes",
    )
    .basic(),
    field(
        "Size",
        "Size",
        "Width along X, height range along Y and depth along Z",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "Seed",
        "Seed",
        "Seed for terrain shape variation",
    )
    .basic(),
    field(
        "Mode",
        "Mode",
        "Add offsets the ground. Raise and Lower keep the higher and lower elevations respectively. Replace uses the stamp height",
    )
    .basic(),
    field(
        "Falloff",
        "Falloff",
        "Fraction of the stamp that blends into the terrain from the edge inward",
    )
    .range(0.0, 1.0)
    .basic(),
    field(
        "Material",
        "Material",
        "Material on steep slopes",
    )
    .basic(),
    field(
        "Layer",
        "Layer",
        "Name of the terrain layer to use on steep slopes instead of Material",
    ),
    field(
        "BareSlope",
        "Bare slope",
        "Minimum slope for applying Material. Use 0 for full coverage or 90 to retain the original material",
    )
    .unit(U::Degrees)
    .range(0.0, 90.0),
    field(
        "Order",
        "Order",
        "Applies overlapping stamps in ascending order",
    ),
];

const WATER: &[FieldInfo] = &[
    field(
        "Enabled",
        "Enabled",
        "Enables the water surface",
    ),
    field(
        "Form",
        "Form",
        "Lake fills a basin, River follows a curve, Sea extends indefinitely and Pool uses the object's shape",
    )
    .basic(),
    field(
        "Width",
        "Width",
        "River width perpendicular to the curve",
    )
    .unit(U::Metres)
    .range(0.5, 400.0)
    .basic(),
    field(
        "Depth",
        "Depth",
        "Riverbed depth. Set to 0 to preserve the terrain",
    )
    .unit(U::Metres)
    .range(0.0, 50.0)
    .basic(),
    field(
        "Speed",
        "Speed",
        "Flow speed on gentle slopes. Steeper slopes increase the speed",
    )
    .unit(U::MetresPerSecond)
    .range(0.05, 12.0)
    .basic(),
    field(
        "Bank",
        "Bank",
        "Distance over which the riverbank blends into the surrounding terrain",
    )
    .unit(U::Metres)
    .range(0.0, 100.0),
    field(
        "BedMaterial",
        "Bed material",
        "Riverbed material",
    ),
    field(
        "BedLayer",
        "Bed layer",
        "Name of the terrain layer to use for the riverbed instead of BedMaterial",
    ),
    field(
        "Reach",
        "Reach",
        "Maximum lake extent from the object",
    )
    .unit(U::Metres)
    .range(1.0, 2000.0),
    field(
        "Curve",
        "Curve",
        "Object that defines the river path. Defaults to the object's own Curve, then its parent's",
    ),
    field(
        "Color",
        "Color",
        "Deep water color viewed from above",
    )
    .basic(),
    field(
        "Transparency",
        "Transparency",
        "Water clarity from opaque at 0 to clear at 1",
    )
    .range(0.0, 1.0)
    .basic(),
    field(
        "WaveSize",
        "Wave size",
        "Wave height",
    )
    .unit(U::Metres)
    .range(0.0, 0.5)
    .basic(),
    field(
        "WaveSpeed",
        "Wave speed",
        "Wave travel speed",
    )
    .unit(U::MetresPerSecond)
    .range(0.0, 25.0),
    field(
        "WaveLength",
        "Wave length",
        "Distance between crests. Set to 0 to derive it from wave size",
    )
    .unit(U::Metres)
    .range(0.0, 500.0),
    field(
        "WaveDirection",
        "Wave direction",
        "Wave direction. A zero vector follows the wind",
    ),
    field(
        "WaveSpread",
        "Wave spread",
        "Directional spread from waves traveling in all directions at 0 to a single swell at 1",
    )
    .range(0.0, 1.0),
    field(
        "Choppiness",
        "Choppiness",
        "Sharpness of wave crests",
    )
    .range(0.0, 2.0),
    field(
        "Ripples",
        "Ripples",
        "Small wave intensity",
    )
    .range(0.0, 4.0),
    field(
        "Reflectance",
        "Reflectance",
        "Strength of sky reflections",
    )
    .range(0.0, 1.0),
    field(
        "Roughness",
        "Roughness",
        "Surface roughness from mirror-like at 0 to matte at 1",
    )
    .range(0.0, 1.0),
    field(
        "Refraction",
        "Refraction",
        "Distortion of submerged objects seen through the surface",
    )
    .range(0.0, 4.0),
    field(
        "Caustics",
        "Caustics",
        "Intensity of light patterns on the bed",
    )
    .range(0.0, 4.0),
    field(
        "Scattering",
        "Scattering",
        "Backlighting intensity at wave crests",
    )
    .range(0.0, 4.0),
    field(
        "ScatterColor",
        "Scatter color",
        "Light scattering color at wave crests",
    ),
    field(
        "Foam",
        "Foam",
        "Amount of foam on waves and rapids",
    )
    .range(0.0, 4.0)
    .basic(),
    field(
        "ShoreFoam",
        "Shore foam",
        "Amount of foam along the shoreline",
    )
    .range(0.0, 4.0),
    field(
        "FoamColor",
        "Foam color",
        "Foam color",
    ),
    field(
        "Live",
        "Live",
        "Simulates lake and river drainage as terrain changes during play. When disabled, water settles immediately",
    ),
    field(
        "SoundVolume",
        "Sound volume",
        "Volume of waterfalls, rapids and shore sounds. Set to 0 to mute",
    )
    .range(0.0, 4.0),
];

const CURVE_SCATTER: &[FieldInfo] = &[
    field("Template", "Template", "Object to copy along the curve").basic(),
    field(
        "Curve",
        "Curve",
        "Object that defines the scatter path. Defaults to the object's own Curve, then its parent's",
    ),
    field("Spacing", "Spacing", "Distance between copies")
        .unit(U::Metres)
        .basic(),
    field(
        "Jitter",
        "Jitter",
        "Maximum displacement along the curve as a fraction of Spacing",
    ),
    field(
        "Spread",
        "Spread",
        "Maximum displacement to either side of the path",
    )
    .unit(U::Metres),
    field(
        "Align",
        "Faces along",
        "Aligns each copy with the curve tangent",
    ),
    field(
        "Turn",
        "Random turn",
        "Maximum rotation around each copy's up axis",
    )
    .unit(U::Degrees),
    field("Seed", "Seed", "Seed for the distribution of copies"),
    field(
        "Offset",
        "Offset",
        "Offset in the local curve frame (X right, Y up, Z forward)",
    )
    .unit(U::Metres),
    field(
        "Stretch",
        "Stretch",
        "Stretches each copy to fill the distance to the next one",
    ),
];

const LOOK_AT: &[FieldInfo] = &[
    field("Target", "Target", "Look target").basic(),
    field(
        "Offset",
        "Offset",
        "Aim point relative to the target origin",
    )
    .unit(U::Metres),
    field("Damping", "Damping", "Time to turn toward the target").unit(U::Seconds),
];

const COMPOSER: &[FieldInfo] = &[
    field("Target", "Target", "Framing target").basic(),
    field(
        "Offset",
        "Offset",
        "Framing point relative to the target origin",
    )
    .unit(U::Metres),
    field(
        "ScreenX",
        "Screen X",
        "Horizontal position of the target in the frame",
    )
    .unit(U::Fraction),
    field(
        "ScreenY",
        "Screen Y",
        "Vertical position of the target in the frame",
    )
    .unit(U::Fraction),
    field(
        "DeadZoneWidth",
        "Dead zone width",
        "Fraction of frame width the target can traverse without rotating the camera",
    )
    .unit(U::Fraction),
    field(
        "DeadZoneHeight",
        "Dead zone height",
        "Fraction of frame height the target can traverse without rotating the camera",
    )
    .unit(U::Fraction),
    field(
        "SoftZoneWidth",
        "Soft zone width",
        "Horizontal correction zone as a fraction of frame width",
    )
    .unit(U::Fraction),
    field(
        "SoftZoneHeight",
        "Soft zone height",
        "Vertical correction zone as a fraction of frame height",
    )
    .unit(U::Fraction),
    field(
        "Damping",
        "Damping",
        "Time to restore the target's screen position",
    )
    .unit(U::Seconds),
];

const CONFINER: &[FieldInfo] = &[
    field(
        "Bounds",
        "Bounds",
        "Object whose bounds constrain the camera position",
    )
    .basic(),
    field(
        "Padding",
        "Padding",
        "Minimum distance from the inside faces of the box",
    )
    .unit(U::Metres),
];

const CAMERA_NOISE: &[FieldInfo] = &[
    field("Amplitude", "Amplitude", "Angular sway amplitude")
        .unit(U::Degrees)
        .basic(),
    field(
        "PositionAmplitude",
        "Position amplitude",
        "Positional sway amplitude",
    )
    .unit(U::Metres),
    field(
        "Frequency",
        "Frequency",
        "Approximate sway cycles per second",
    )
    .unit(U::Times)
    .basic(),
];

const IMPULSE_SOURCE: &[FieldInfo] = &[
    field("Shape", "Shape", "Change in shake amplitude over time").basic(),
    field("Strength", "Strength", "Shake amplitude at the source")
        .unit(U::Metres)
        .basic(),
    field("Duration", "Duration", "Duration of a single shake")
        .unit(U::Seconds)
        .basic(),
    field(
        "Radius",
        "Radius",
        "Maximum range. Set to 0 for uniform strength at any distance",
    )
    .unit(U::Metres),
    field(
        "PropagationSpeed",
        "Propagation speed",
        "Speed of propagation to listeners. Set to 0 for instant delivery",
    )
    .unit(U::MetresPerSecond),
    field(
        "Channels",
        "Channels",
        "Bit mask of listener channels that receive this impulse",
    ),
];

const IMPULSE_LISTENER: &[FieldInfo] = &[
    field(
        "Channels",
        "Channels",
        "Bit mask of impulse channels the listener accepts",
    ),
    field("Gain", "Gain", "Multiplier for received impulse strength")
        .unit(U::Times)
        .basic(),
];

const TRACKED_POSE: &[FieldInfo] = &[field(
    "Source",
    "Source",
    "Tracked device to follow (head or hand)",
)
.basic()];

const TARGET_GROUP: &[FieldInfo] = &[
    field("Tag", "Tag", "Tag that identifies group members").basic(),
    field("Padding", "Padding", "Extra space around each group member").unit(U::Metres),
];

const GROUP_COMPOSER: &[FieldInfo] = &[
    field(
        "Target",
        "Target",
        "Object with the TargetGroup component to frame",
    )
    .basic(),
    field(
        "Framing",
        "Framing",
        "Fraction of screen height occupied by the group",
    )
    .unit(U::Fraction)
    .basic(),
    field(
        "AdjustFieldOfView",
        "Adjust field of view",
        "Widens the field of view to fit the group without moving the camera back",
    ),
    field("MinFieldOfView", "Narrowest", "Minimum field of view").unit(U::Degrees),
    field("MaxFieldOfView", "Widest", "Maximum field of view").unit(U::Degrees),
    field(
        "MinDistance",
        "Nearest",
        "Minimum distance from the group center",
    )
    .unit(U::Metres),
    field(
        "MaxDistance",
        "Farthest",
        "Maximum distance from the group center",
    )
    .unit(U::Metres),
    field("Damping", "Damping", "Time to reframe the group").unit(U::Seconds),
];

const STATE_DRIVEN_RIG: &[FieldInfo] = &[field(
    "Target",
    "Target",
    "Object whose Movement mode selects the child rig",
)
.basic()];

const PAN_TILT: &[FieldInfo] = &[
    field("Yaw", "Yaw", "Rotation around the up axis")
        .unit(U::Degrees)
        .basic(),
    field(
        "Pitch",
        "Pitch",
        "Vertical rotation. Positive values look up",
    )
    .unit(U::Degrees)
    .basic(),
    field("MinPitch", "Lowest", "Lower limit on vertical rotation").unit(U::Degrees),
    field("MaxPitch", "Highest", "Upper limit on vertical rotation").unit(U::Degrees),
    field(
        "Action",
        "Action",
        "Name of the 2D input action for rotation. Leave empty to disable input",
    ),
    field(
        "Sensitivity",
        "Sensitivity",
        "Degrees of rotation per unit of input",
    )
    .unit(U::Times),
];

const CAMERA_COLLISION: &[FieldInfo] = &[
    field(
        "Radius",
        "Radius",
        "Minimum clearance between the camera and obstacles",
    )
    .unit(U::Metres)
    .basic(),
    field(
        "Damping",
        "Damping",
        "Time to return to the desired camera distance after clearing an obstacle",
    )
    .unit(U::Seconds),
];

const TRIGGER: &[FieldInfo] = &[
    field(
        "Enabled",
        "Enabled",
        "Enables overlap tracking. Disabling the trigger emits Left for each current occupant",
    ),
    field(
        "Below",
        "Everything below",
        "Includes all objects whose centers lie below the top plane, without horizontal or depth limits",
    )
    .basic(),
];

const TRIGGER_EVENTS: &[EventInfo] = &[
    EventInfo {
        name: "Entered",
        hub: "Trigger.Entered",
        args: &[("object", "Object")],
        doc: "Fires once per object with Movement or RigidBody when it enters the region, regardless of part count.",
    },
    EventInfo {
        name: "Left",
        hub: "Trigger.Left",
        args: &[("object", "Object")],
        doc: "Fires when an occupant leaves, is destroyed or the trigger is disabled. Destroying the trigger suppresses this event.",
    },
];

const CONTROLLABLE: &[FieldInfo] = &[field(
    "Contexts",
    "Input contexts",
    "Comma-separated names of input contexts from input.json for the controlling player",
)
.basic()];

const LOD_GROUP: &[FieldInfo] = &[
    field("Mode", "Detail", "Rendering mode for distant groups").basic(),
    field(
        "VisibilityRange",
        "Draw distance",
        "Maximum rendering distance. Set to 0 for unlimited range",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, 1.0e6),
];

const NAV_AREA: &[FieldInfo] = &[
    field(
        "Label",
        "Label",
        "Key in the agent's Costs table for traversing this area",
    )
    .basic(),
    field(
        "PassThrough",
        "Pass through",
        "Allows agents to plan paths through this object",
    )
    .basic(),
];

const CLICKABLE_EVENTS: &[EventInfo] = &[
    EventInfo {
        name: "Clicked",
        hub: "Clickable.Clicked",
        args: &[("player", "Player")],
        doc: "Fires when a player within range clicks the object. Trigger zones, water and the player's body do not block clicks.",
    },
    EventInfo {
        name: "HoverEnter",
        hub: "Clickable.HoverEnter",
        args: &[("player", "Player")],
        doc: "Fires when a player's pointer enters the object.",
    },
    EventInfo {
        name: "HoverLeave",
        hub: "Clickable.HoverLeave",
        args: &[("player", "Player")],
        doc: "Fires when a player's pointer leaves the object.",
    },
];

const CLICKABLE: &[FieldInfo] = &[field(
    "MaxActivationDistance",
    "Reach",
    "Maximum distance from the player's character for a click",
)
.basic()
.unit(U::Metres)
.range(0.0, 1000.0)];

const PROXIMITY_PROMPT: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Shows the prompt and accepts input"),
    field("ActionText", "Action", "Action label, such as Open").basic(),
    field("ObjectText", "Object", "Object label, such as Door").basic(),
    field(
        "HoldDuration",
        "Hold",
        "Required hold time. Set to 0 to activate on press",
    )
    .basic()
    .unit(U::Seconds)
    .range(0.0, 60.0)
    .step(0.1),
    field(
        "MaxActivationDistance",
        "Reach",
        "Maximum distance for prompt activation",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, 1000.0),
    field(
        "RequiresLineOfSight",
        "Needs line of sight",
        "Shows the prompt only when the player has an unobstructed view",
    ),
    field(
        "ClickablePrompt",
        "Click to use",
        "Allows clicks and taps on the prompt to activate it",
    ),
    field(
        "KeyboardKeyCode",
        "Key",
        "Keyboard key that activates the prompt",
    )
    .basic(),
    field(
        "GamepadKeyCode",
        "Gamepad button",
        "Gamepad button that activates the prompt",
    ),
    field(
        "Exclusivity",
        "Beside others",
        "Determines which prompts can appear together",
    ),
    field(
        "Style",
        "Drawn by",
        "Uses the default prompt UI or a custom interface supplied by the game",
    ),
    field(
        "UIOffset",
        "Card offset",
        "Screen offset from the default prompt position",
    )
    .unit(U::Pixels),
];

const PROXIMITY_PROMPT_EVENTS: &[EventInfo] = &[
    EventInfo {
        name: "Triggered",
        hub: "ProximityPrompt.Triggered",
        args: &[("player", "Player")],
        doc: "Fires when a player holds the activation key for HoldDuration.",
    },
    EventInfo {
        name: "TriggerEnded",
        hub: "ProximityPrompt.TriggerEnded",
        args: &[("player", "Player")],
        doc: "Fires when a player releases the key before activation.",
    },
    EventInfo {
        name: "PromptShown",
        hub: "ProximityPrompt.PromptShown",
        args: &[("inputType", "EnumItem")],
        doc: "Reports the input type (Enum.UserInputType) when the prompt appears.",
    },
    EventInfo {
        name: "PromptHidden",
        hub: "ProximityPrompt.PromptHidden",
        args: &[],
        doc: "Fires when the prompt disappears.",
    },
    EventInfo {
        name: "PromptButtonHoldBegan",
        hub: "ProximityPrompt.PromptButtonHoldBegan",
        args: &[("player", "Player")],
        doc: "Fires when a player starts holding the activation key.",
    },
    EventInfo {
        name: "PromptButtonHoldEnded",
        hub: "ProximityPrompt.PromptButtonHoldEnded",
        args: &[("player", "Player")],
        doc: "Fires when the hold ends, even if the prompt never activated.",
    },
];

const PARTICLE_ATTRACTOR: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Enables the force field"),
    field(
        "Strength",
        "Strength",
        "Attraction strength. Negative values repel",
    )
    .basic()
    .unit(U::MetresPerSecondSquared),
    field(
        "Shape",
        "Shape",
        "Spherical region or the object's bounding box",
    )
    .basic(),
    field("Radius", "Radius", "Radius of the spherical region")
        .basic()
        .unit(U::Metres)
        .range(0.0, f64::INFINITY),
    field(
        "Attenuation",
        "Falloff",
        "Rate at which attraction decreases with distance",
    )
    .range(0.0, f64::INFINITY),
    field(
        "Directionality",
        "Directionality",
        "Bias toward motion along the axis instead of toward the center",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
];

const ENTITY_SPAWNER: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Maintains the target entity count"),
    field("Count", "Count", "Number of live entities to maintain")
        .basic()
        .range(0.0, 10_000_000.0),
    field("Shape", "Shape", "Shape of each spawned entity").basic(),
    field("Color", "Color", "Color of each spawned entity").basic(),
    field(
        "EntitySize",
        "Size of each",
        "Dimensions of each spawned entity",
    )
    .basic()
    .unit(U::Metres)
    .range(0.001, f64::INFINITY),
    field(
        "Speed",
        "Speed",
        "Movement speed in each entity's individual direction",
    )
    .unit(U::MetresPerSecond)
    .range(0.0, f64::INFINITY),
    field("Spin", "Spin", "Rotation speed of each entity")
        .unit(U::RadiansPerSecond)
        .range(0.0, f64::INFINITY),
    field(
        "Lifetime",
        "Lifetime",
        "Entity lifetime. Set to 0 to disable expiry",
    )
    .unit(U::Seconds)
    .range(0.0, f64::INFINITY),
    field(
        "GravityScale",
        "Gravity",
        "World gravity multiplier for spawned entities",
    )
    .unit(U::Times),
];

const FOG_VOLUME: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Renders the fog volume"),
    field("Shape", "Shape", "Fog shape within the bounding box").basic(),
    field(
        "Density",
        "Density",
        "Light attenuation per meter. A density of 0.1 transmits about one third of the light over 10 meters",
    )
        .basic()
        .range(0.0, f64::INFINITY),
    field("Albedo", "Color", "Color of scattered light").basic(),
    field("Emission", "Glow", "Color of light emitted by the fog"),
    field(
        "EmissionBrightness",
        "Glow brightness",
        "Brightness of emitted light",
    )
    .unit(U::Times)
    .range(0.0, f64::INFINITY),
    field(
        "HeightFalloff",
        "Height falloff",
        "Height above the base over which density falls by two thirds. Set to 0 for uniform density",
    )
    .unit(U::Metres)
    .range(0.0, f64::INFINITY),
    field(
        "EdgeFade",
        "Edge fade",
        "Softness of the transition at the volume boundary",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "Anisotropy",
        "Anisotropy",
        "Bias between backward and forward scattering",
    )
    .range(-0.9, 0.9),
    field("Noise", "Noise", "Strength of the noise that breaks fog into wisps")
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field(
        "NoiseScale",
        "Noise size",
        "Size of features in the noise pattern",
    )
    .unit(U::Metres)
    .range(0.01, f64::INFINITY),
    field(
        "NoiseVelocity",
        "Noise drift",
        "Drift velocity of the noise pattern",
    )
    .unit(U::MetresPerSecond),
    field(
        "DensityTexture",
        "Density texture",
        "3D texture or flipbook of slices mapped across the volume to control fog density",
    ),
];

const REFLECTION_PROBE: &[FieldInfo] = &[
    field(
        "Enabled",
        "Enabled",
        "Applies reflections to surfaces inside the probe bounds",
    ),
    field("Intensity", "Intensity", "Strength of the reflected image")
        .basic()
        .unit(U::Times)
        .range(0.0, 16.0),
    field(
        "BlendDistance",
        "Blend distance",
        "Distance over which reflections fade in from the box boundary",
    )
    .unit(U::Metres)
    .range(0.0, f64::INFINITY),
    field(
        "ParallaxCorrection",
        "Fit to box",
        "Projects reflections onto the box to align them with room surfaces",
    ),
    field(
        "UpdateMode",
        "Captures",
        "Determines when the probe captures its surroundings",
    )
    .basic(),
    field(
        "ProjectionSize",
        "Projection size",
        "Size of the reflection projection box. Zero uses the probe bounds",
    )
    .unit(U::Metres)
    .range(0.0, f64::INFINITY),
    field(
        "ProjectionOffset",
        "Projection offset",
        "Projection box offset from the probe center",
    )
    .unit(U::Metres),
    field(
        "Priority",
        "Priority",
        "The highest priority probe takes precedence in overlapping regions",
    )
    .range(-1_000_000.0, 1_000_000.0),
    field("BakedLighting", "Bake", "Baked data written by Studio"),
];

const REFLECTION_PROBE_EVENTS: &[EventInfo] = &[EventInfo {
    name: "BakeCompleted",
    hub: "ReflectionProbe.BakeCompleted",
    args: &[],
    doc: "Fires when the probe receives new baked lighting data.",
}];

const LIGHT_PROBE_VOLUME: &[FieldInfo] = &[
    field(
        "Enabled",
        "Enabled",
        "Applies probe lighting inside the volume",
    ),
    field("Intensity", "Intensity", "Probe lighting intensity")
        .basic()
        .unit(U::Times)
        .range(0.0, 16.0),
    field(
        "ProbeSpacing",
        "Probe spacing",
        "Distance between adjacent probes",
    )
    .basic()
    .unit(U::Metres)
    .range(0.125, f64::INFINITY),
    field("Bounces", "Bounces", "Number of light bounces to bake")
        .basic()
        .range(1.0, 4.0),
    field(
        "BlendDistance",
        "Blend distance",
        "Distance over which reflections fade in from the box boundary",
    )
    .unit(U::Metres)
    .range(0.0, f64::INFINITY),
    field(
        "SkyOcclusion",
        "Live sky",
        "Uses current sky lighting for areas exposed to the sky",
    ),
    field(
        "NormalBias",
        "Normal bias",
        "Sample offset along the surface normal to reduce light leaking through walls",
    )
    .unit(U::Metres)
    .range(0.0, 2.0),
    field("ViewBias", "View bias", "Sample offset toward the camera")
        .unit(U::Metres)
        .range(0.0, 2.0),
    field(
        "Priority",
        "Priority",
        "The highest priority volume takes precedence in overlapping regions",
    )
    .range(-1_000_000.0, 1_000_000.0),
    field("BakedLighting", "Bake", "Baked data written by Studio"),
];

const LIGHT_PROBE_VOLUME_EVENTS: &[EventInfo] = &[EventInfo {
    name: "BakeCompleted",
    hub: "LightProbeVolume.BakeCompleted",
    args: &[],
    doc: "Fires when the volume receives new baked lighting data.",
}];

const DECAL_PROJECTOR: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Draws the effect"),
    field("Texture", "Texture", "Projected texture").basic(),
    field("NormalMap", "Normal map", "Projected normal map"),
    field(
        "SurfaceMap",
        "Surface map",
        "Projected roughness, metalness and height maps",
    ),
    field(
        "Color",
        "Color",
        "Color multiplier for the projected texture",
    )
    .basic(),
    field(
        "Transparency",
        "Transparency",
        "Projected texture transparency",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "AngleFade",
        "Angle fade",
        "Fade strength on surfaces facing away from the projector",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "SortOrder",
        "Sort order",
        "Projectors with higher values draw last",
    ),
];

const VOLUME: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Enables volume blending"),
    field(
        "Global",
        "Everywhere",
        "Applies the volume everywhere using only its weight",
    )
    .basic(),
    field("Shape", "Shape", "Fog shape within the bounding box").basic(),
    field(
        "Priority",
        "Priority",
        "Volumes with higher priority apply last in overlapping regions",
    )
    .range(-1_000_000.0, 1_000_000.0),
    field(
        "BlendDistance",
        "Blend distance",
        "Distance outside the box over which the volume fades in",
    )
    .basic()
    .unit(U::Metres)
    .range(0.0, f64::INFINITY),
    field("Weight", "Weight", "Blend weight at full influence")
        .basic()
        .unit(U::Fraction)
        .range(0.0, 1.0),
    field(
        "Reverb",
        "Echo",
        "Reverb while the camera is inside the volume. NoReverb preserves Audio.AmbientReverb",
    ),
];

const GRAVITY_FIELD: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Enables the force field"),
    field(
        "Shape",
        "Shape",
        "Spherical field or box with a uniform direction",
    )
    .basic(),
    field(
        "Strength",
        "Strength",
        "Attraction strength. Negative values repel",
    )
    .basic()
    .unit(U::MetresPerSecondSquared)
    .range(-10000.0, 10000.0),
    field("Radius", "Radius", "Radius of the spherical field")
        .basic()
        .unit(U::Metres)
        .range(0.0, 280000.0),
    field(
        "Direction",
        "Direction",
        "Gravity direction in the box's local coordinates",
    ),
    field(
        "Falloff",
        "Falloff",
        "Rate at which gravity decreases with distance from the sphere center",
    ),
    field(
        "Priority",
        "Priority",
        "The highest priority field takes precedence where fields overlap",
    ),
    field(
        "Additive",
        "Additive",
        "Adds this field to the existing gravity",
    ),
];

const HIGHLIGHT: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Draws the highlight"),
    field("Shape", "Shape", "Box or sphere centered on the object").basic(),
    field("Color", "Outline", "Outline color").basic(),
    field(
        "Transparency",
        "Outline transparency",
        "Outline transparency",
    )
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field("LineThickness", "Thickness", "Outline width")
        .unit(U::Metres)
        .range(0.0, 10.0),
    field("FillColor", "Fill", "Interior color").basic(),
    field(
        "FillTransparency",
        "Fill transparency",
        "Interior transparency",
    )
    .basic()
    .unit(U::Fraction)
    .range(0.0, 1.0),
    field(
        "AlwaysOnTop",
        "Through walls",
        "Draws over objects that would otherwise obscure the highlight",
    ),
];

const MOVEMENT: &[FieldInfo] = &[
    field("Enabled", "Enabled", "Enables character movement"),
    field(
        "HipHeight",
        "Hip height",
        "Distance from the root to the ground",
    )
    .unit(U::Metres),
    field("TurnSpeed", "Turn speed", "Angular velocity"),
    field(
        "Mass",
        "Mass",
        "Mass used during pushing. Set to 0 to calculate it from character size",
    )
    .unit(U::Kilograms),
    field(
        "PushStrength",
        "Push strength",
        "Force applied to objects on contact. Set to 0 to disable pushing",
    )
    .unit(U::Times),
    field(
        "AutoRotate",
        "Turns to move",
        "Turns the character to face the direction of movement",
    ),
    field("Root", "Root", "Object to move. Defaults to the body root"),
    field(
        "HitboxSize",
        "Hitbox size",
        "Dimensions of the collision box",
    )
    .unit(U::Metres),
    field(
        "UpDirection",
        "Up direction",
        "Up vector. A zero vector derives the up direction from gravity",
    ),
    field(
        "CollisionType",
        "Collision",
        "Collision mode for the character body",
    ),
];

const ANIMATOR_EVENTS: &[EventInfo] = &[EventInfo {
    name: "AnimationPlayed",
    hub: "Animator.AnimationPlayed",
    args: &[("animationTrack", "AnimationTrack")],
    doc: "Fires when an animation track starts playing on the rig.",
}];

const ANIMATOR: &[FieldInfo] = &[field(
    "SkeletonRoot",
    "Skeleton root",
    "Root limb of the skeleton. Defaults to this object",
)
.basic()];

pub static KINDS: [KindInfo; ComponentKind::COUNT] = [
    KindInfo {
        kind: K::Geometry,
        label: "Geometry",
        icon: "class/polygon",
        tint: "world",
        summary: "Defines the shape as a sized primitive, mesh, or solid",
        docs: "geometry",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[K::Renderable],
        conflicts: &[],
        enabled: None,
        fields: GEOMETRY,
        events: &[],
    },
    KindInfo {
        kind: K::Renderable,
        label: "Renderable",
        icon: "class/paint-brush-broad",
        tint: "appearance",
        summary: "Controls geometry color, material, and transparency",
        docs: "renderable",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Visible",
            inverted: false,
        }),
        fields: RENDERABLE,
        events: &[],
    },
    KindInfo {
        kind: K::Collider,
        label: "Collider",
        icon: "class/bounding-box",
        tint: "physics",
        summary: "Uses a custom primitive or the Geometry shape for collision",
        docs: "collider",
        category: Category::Physics,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: COLLIDER,
        events: &[],
    },
    KindInfo {
        kind: K::RigidBody,
        label: "RigidBody",
        icon: "class/bowling-ball",
        tint: "physics",
        summary: "Simulates a rigid body with its descendant colliders",
        docs: "rigidbody",
        category: Category::Physics,
        on: OBJECT,
        needs: &[],
        implies: &[K::Collider],
        conflicts: &[],
        enabled: None,
        fields: RIGID_BODY,
        events: &[],
    },
    KindInfo {
        kind: K::Climbable,
        label: "Climbable",
        icon: "class/ladder-simple",
        tint: "people",
        summary: "Allows characters to climb the attached colliders",
        docs: "climbable",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: &[],
        events: &[],
    },
    KindInfo {
        kind: K::Controllable,
        label: "Controllable",
        icon: "class/game-controller",
        tint: "people",
        summary: "Applies input contexts to the controlling player",
        docs: "controllable",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CONTROLLABLE,
        events: &[],
    },
    KindInfo {
        kind: K::WalkMode,
        label: "WalkMode",
        icon: "class/person-simple-walk",
        tint: "people",
        summary: "Configures walking",
        docs: "walkmode",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Movement],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: WALK_MODE,
        events: &[],
    },
    KindInfo {
        kind: K::FallMode,
        label: "FallMode",
        icon: "class/parachute",
        tint: "people",
        summary: "Configures jumping and falling",
        docs: "fallmode",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Movement],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: FALL_MODE,
        events: &[],
    },
    KindInfo {
        kind: K::SwimMode,
        label: "SwimMode",
        icon: "class/person-simple-swim",
        tint: "people",
        summary: "Enables swimming in water",
        docs: "swimmode",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Movement],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: SWIM_MODE,
        events: &[],
    },
    KindInfo {
        kind: K::ClimbMode,
        label: "ClimbMode",
        icon: "class/person-simple-hike",
        tint: "people",
        summary: "Enables climbing on climbable surfaces",
        docs: "climbmode",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Movement],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CLIMB_MODE,
        events: &[],
    },
    KindInfo {
        kind: K::FlyMode,
        label: "FlyMode",
        icon: "class/airplane-tilt",
        tint: "people",
        summary: "Enables flight while active",
        docs: "flymode",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Movement],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: FLY_MODE,
        events: &[],
    },
    KindInfo {
        kind: K::Trigger,
        label: "Trigger",
        icon: "class/door-open",
        tint: "world",
        summary: "Detects entry into and exit from the collider",
        docs: "trigger",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: TRIGGER,
        events: TRIGGER_EVENTS,
    },
    KindInfo {
        kind: K::CameraCollision,
        label: "CameraCollision",
        icon: "class/shield",
        tint: "world",
        summary: "Prevents camera clipping through walls",
        docs: "cameracollision",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CAMERA_COLLISION,
        events: &[],
    },
    KindInfo {
        kind: K::CameraRig,
        label: "CameraRig",
        icon: "class/film-slate",
        tint: "world",
        summary: "Defines a camera shot",
        docs: "camerarig",
        category: Category::Camera,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: CAMERA_RIG,
        events: &[],
    },
    KindInfo {
        kind: K::Follow,
        label: "Follow",
        icon: "class/navigation-arrow",
        tint: "world",
        summary: "Stays at an offset from a target",
        docs: "follow",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Orbit, K::ThirdPerson, K::FirstPerson, K::Dolly],
        enabled: None,
        fields: FOLLOW,
        events: &[],
    },
    KindInfo {
        kind: K::Orbit,
        label: "Orbit",
        icon: "class/camera-rotate",
        tint: "world",
        summary: "Circles a target at a distance",
        docs: "orbit",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Follow, K::ThirdPerson, K::FirstPerson, K::Dolly],
        enabled: None,
        fields: ORBIT,
        events: &[],
    },
    KindInfo {
        kind: K::ThirdPerson,
        label: "ThirdPerson",
        icon: "class/person-simple-circle",
        tint: "world",
        summary: "Positions the camera over the target's shoulder",
        docs: "thirdperson",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Follow, K::Orbit, K::FirstPerson, K::Dolly],
        enabled: None,
        fields: THIRD_PERSON,
        events: &[],
    },
    KindInfo {
        kind: K::FirstPerson,
        label: "FirstPerson",
        icon: "class/user-focus",
        tint: "world",
        summary: "Positions the camera at eye level",
        docs: "firstperson",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Follow, K::Orbit, K::ThirdPerson, K::Dolly],
        enabled: None,
        fields: FIRST_PERSON,
        events: &[],
    },
    KindInfo {
        kind: K::Dolly,
        label: "Dolly",
        icon: "class/road-horizon",
        tint: "world",
        summary: "Moves the camera along a rail",
        docs: "dolly",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Follow, K::Orbit, K::ThirdPerson, K::FirstPerson],
        enabled: None,
        fields: DOLLY,
        events: &[],
    },
    KindInfo {
        kind: K::LookAt,
        label: "LookAt",
        icon: "class/eye",
        tint: "world",
        summary: "Turns to face a target",
        docs: "lookat",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::Composer, K::PanTilt],
        enabled: None,
        fields: LOOK_AT,
        events: &[],
    },
    KindInfo {
        kind: K::Composer,
        label: "Composer",
        icon: "class/selection-all",
        tint: "world",
        summary: "Keeps a target framed",
        docs: "composer",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::LookAt, K::PanTilt],
        enabled: None,
        fields: COMPOSER,
        events: &[],
    },
    KindInfo {
        kind: K::PanTilt,
        label: "PanTilt",
        icon: "class/arrows-out",
        tint: "world",
        summary: "Lets the player rotate the camera",
        docs: "pantilt",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::LookAt, K::Composer],
        enabled: None,
        fields: PAN_TILT,
        events: &[],
    },
    KindInfo {
        kind: K::Confiner,
        label: "Confiner",
        icon: "class/corners-in",
        tint: "world",
        summary: "Confines the camera to a box",
        docs: "confiner",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CONFINER,
        events: &[],
    },
    KindInfo {
        kind: K::CameraNoise,
        label: "CameraNoise",
        icon: "class/pulse",
        tint: "world",
        summary: "Simulates handheld camera motion",
        docs: "cameranoise",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CAMERA_NOISE,
        events: &[],
    },
    KindInfo {
        kind: K::ImpulseSource,
        label: "ImpulseSource",
        icon: "class/waves",
        tint: "world",
        summary: "Emits camera shake impulses",
        docs: "impulsesource",
        category: Category::Camera,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: IMPULSE_SOURCE,
        events: &[],
    },
    KindInfo {
        kind: K::ImpulseListener,
        label: "ImpulseListener",
        icon: "class/vibrate",
        tint: "world",
        summary: "Applies camera shake impulses",
        docs: "impulselistener",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: IMPULSE_LISTENER,
        events: &[],
    },
    KindInfo {
        kind: K::TargetGroup,
        label: "TargetGroup",
        icon: "class/users-three",
        tint: "world",
        summary: "Groups camera targets",
        docs: "targetgroup",
        category: Category::Camera,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: TARGET_GROUP,
        events: &[],
    },
    KindInfo {
        kind: K::GroupComposer,
        label: "GroupComposer",
        icon: "class/users-four",
        tint: "world",
        summary: "Frames a group",
        docs: "groupcomposer",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[K::LookAt, K::Composer, K::PanTilt, K::StateDrivenRig],
        enabled: None,
        fields: GROUP_COMPOSER,
        events: &[],
    },
    KindInfo {
        kind: K::StateDrivenRig,
        label: "StateDrivenRig",
        icon: "class/selection-foreground",
        tint: "world",
        summary: "Selects a child rig based on state",
        docs: "statedrivenrig",
        category: Category::Camera,
        on: OBJECT,
        needs: &[K::CameraRig],
        implies: &[],
        conflicts: &[
            K::Follow,
            K::Orbit,
            K::ThirdPerson,
            K::FirstPerson,
            K::Dolly,
            K::LookAt,
            K::Composer,
            K::PanTilt,
            K::GroupComposer,
        ],
        enabled: None,
        fields: STATE_DRIVEN_RIG,
        events: &[],
    },
    KindInfo {
        kind: K::LodGroup,
        label: "LodGroup",
        icon: "class/cell-signal-full",
        tint: "world",
        summary: "Controls rendering of distant groups",
        docs: "lodgroup",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: LOD_GROUP,
        events: &[],
    },
    KindInfo {
        kind: K::Animator,
        label: "Animator",
        icon: "class/person-simple-tai-chi",
        tint: "people",
        summary: "Plays animations on the rig below this Object",
        docs: "animator",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: ANIMATOR,
        events: ANIMATOR_EVENTS,
    },
    KindInfo {
        kind: K::NavArea,
        label: "NavArea",
        icon: "class/map-pin-area",
        tint: "world",
        summary: "Sets the pathfinding cost within the volume",
        docs: "navarea",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: NAV_AREA,
        events: &[],
    },
    KindInfo {
        kind: K::Clickable,
        label: "Clickable",
        icon: "class/hand-pointing",
        tint: "network",
        summary: "Enables player clicks",
        docs: "clickable",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CLICKABLE,
        events: CLICKABLE_EVENTS,
    },
    KindInfo {
        kind: K::ProximityPrompt,
        label: "ProximityPrompt",
        icon: "class/hand-tap",
        tint: "network",
        summary: "Displays an interaction key to nearby players",
        docs: "proximityprompt",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: PROXIMITY_PROMPT,
        events: PROXIMITY_PROMPT_EVENTS,
    },
    KindInfo {
        kind: K::ParticleAttractor,
        label: "ParticleAttractor",
        icon: "class/magnet",
        tint: "effect",
        summary: "Attracts nearby particles",
        docs: "particleattractor",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: PARTICLE_ATTRACTOR,
        events: &[],
    },
    KindInfo {
        kind: K::EntitySpawner,
        label: "EntitySpawner",
        icon: "class/copy",
        tint: "effect",
        summary: "Maintains lightweight copies of a shape inside the box",
        docs: "entityspawner",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: ENTITY_SPAWNER,
        events: &[],
    },
    KindInfo {
        kind: K::FogVolume,
        label: "FogVolume",
        icon: "class/cloud-fog",
        tint: "light",
        summary: "Fills its box with fog",
        docs: "fogvolume",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: FOG_VOLUME,
        events: &[],
    },
    KindInfo {
        kind: K::ReflectionProbe,
        label: "ReflectionProbe",
        icon: "class/disc",
        tint: "light",
        summary: "Defines reflections for glossy surfaces inside the box",
        docs: "reflectionprobe",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: REFLECTION_PROBE,
        events: REFLECTION_PROBE_EVENTS,
    },
    KindInfo {
        kind: K::LightProbeVolume,
        label: "LightProbeVolume",
        icon: "class/cube-focus",
        tint: "light",
        summary: "Stores baked indirect light for objects inside the box",
        docs: "lightprobevolume",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: LIGHT_PROBE_VOLUME,
        events: LIGHT_PROBE_VOLUME_EVENTS,
    },
    KindInfo {
        kind: K::DecalProjector,
        label: "DecalProjector",
        icon: "class/projector-screen",
        tint: "appearance",
        summary: "Projects a texture onto surfaces inside the box",
        docs: "decalprojector",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: DECAL_PROJECTOR,
        events: &[],
    },
    KindInfo {
        kind: K::Volume,
        label: "Volume",
        icon: "class/cube-transparent",
        tint: "light",
        summary: "Overrides atmosphere, post-processing, and reverb while the camera is inside the box",
        docs: "volume",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: VOLUME,
        events: &[],
    },
    KindInfo {
        kind: K::GravityField,
        label: "GravityField",
        icon: "class/planet",
        tint: "physics",
        summary: "Applies local gravity within a volume",
        docs: "gravityfield",
        category: Category::Physics,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: GRAVITY_FIELD,
        events: &[],
    },
    KindInfo {
        kind: K::Highlight,
        label: "Highlight",
        icon: "class/highlighter",
        tint: "effect",
        summary: "Adds an outline and fill",
        docs: "highlight",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: HIGHLIGHT,
        events: &[],
    },
    KindInfo {
        kind: K::Movement,
        label: "Movement",
        icon: "class/sneaker-move",
        tint: "people",
        summary: "Controls character movement",
        docs: "movement",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[K::WalkMode, K::FallMode, K::SwimMode, K::ClimbMode],
        conflicts: &[],
        enabled: Some(EnabledField {
            name: "Enabled",
            inverted: false,
        }),
        fields: MOVEMENT,
        events: &[],
    },
    KindInfo {
        kind: K::TrackedPose,
        label: "TrackedPose",
        icon: "class/target",
        tint: "world",
        summary: "Follows the VR player's head or hand",
        docs: "trackedpose",
        category: Category::Camera,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: TRACKED_POSE,
        events: &[],
    },
    KindInfo {
        kind: K::Curve,
        label: "Curve",
        icon: "class/scribble",
        tint: "world",
        summary: "A line through space: roads, rails, rivers and paths",
        docs: "curve",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CURVE,
        events: &[],
    },
    KindInfo {
        kind: K::FollowCurve,
        label: "FollowCurve",
        icon: "class/flow-arrow",
        tint: "world",
        summary: "Moves along a curve",
        docs: "followcurve",
        category: Category::Gameplay,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: FOLLOW_CURVE,
        events: &[],
    },
    KindInfo {
        kind: K::CurveMesh,
        label: "CurveMesh",
        icon: "class/bridge",
        tint: "world",
        summary: "A mesh swept along a curve",
        docs: "curvemesh",
        category: Category::Shape,
        on: OBJECT,
        needs: &[K::Geometry],
        implies: &[K::Renderable],
        conflicts: &[],
        enabled: None,
        fields: CURVE_MESH,
        events: &[],
    },
    KindInfo {
        kind: K::CurveScatter,
        label: "CurveScatter",
        icon: "class/circles-three",
        tint: "world",
        summary: "Copies of an Object spaced along a curve",
        docs: "curvescatter",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: CURVE_SCATTER,
        events: &[],
    },
    KindInfo {
        kind: K::CurveTerrain,
        label: "CurveTerrain",
        icon: "class/curve-terrain",
        tint: "world",
        summary: "Shapes terrain along a curve",
        docs: "curveterrain",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: CURVE_TERRAIN,
        events: &[],
    },
    KindInfo {
        kind: K::TerrainStamp,
        label: "TerrainStamp",
        icon: "class/terrain-stamp",
        tint: "world",
        summary: "A hill, a mountain, a crater or a heightmap that shapes the terrain",
        docs: "terrainstamp",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: TERRAIN_STAMP,
        events: &[],
    },
    KindInfo {
        kind: K::Water,
        label: "Water",
        icon: "class/water",
        tint: "world",
        summary: "A lake, a river, a sea or a pool",
        docs: "water",
        category: Category::Shape,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: ENABLED,
        fields: WATER,
        events: &[],
    },
    KindInfo {
        kind: K::Destructible,
        label: "Destructible",
        icon: "class/cracked-block",
        tint: "physics",
        summary: "Defines fragments that detach on impact",
        docs: "destructible",
        category: Category::Physics,
        on: OBJECT,
        needs: &[],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: DESTRUCTIBLE,
        events: DESTRUCTIBLE_EVENTS,
    },
    KindInfo {
        kind: K::FarLook,
        label: "FarLook",
        icon: "class/swatches",
        tint: "appearance",
        summary: "Uses baked maps starting at the specified level of detail",
        docs: "far-look",
        category: Category::Rendering,
        on: OBJECT,
        needs: &[K::Renderable],
        implies: &[],
        conflicts: &[],
        enabled: None,
        fields: FAR_LOOK,
        events: &[],
    },
    gui_kind(
        K::Layout,
        "Layout",
        "class/stack-simple",
        "Arranges its children: a row, a column, a grid or pages",
        "layout",
        Category::Layout,
        ENABLED,
        LAYOUT,
    ),
    gui_kind(
        K::Padding,
        "Padding",
        "class/arrows-in-simple",
        "Space inside its edges",
        "padding",
        Category::Layout,
        None,
        PADDING,
    ),
    gui_kind(
        K::Scale,
        "Scale",
        "class/arrows-out-simple",
        "Scales it and everything in it",
        "scale",
        Category::Layout,
        None,
        SCALE,
    ),
    gui_kind(
        K::SizeLimit,
        "SizeLimit",
        "class/resize",
        "The smallest and largest it gets",
        "sizelimit",
        Category::Layout,
        None,
        SIZE_LIMIT,
    ),
    gui_kind(
        K::TextSizeLimit,
        "TextSizeLimit",
        "class/text-h",
        "The smallest and largest its scaled text gets",
        "textsizelimit",
        Category::Layout,
        None,
        TEXT_SIZE_LIMIT,
    ),
    gui_kind(
        K::AspectRatio,
        "AspectRatio",
        "class/crop",
        "Keeps its width and height in proportion",
        "aspectratio",
        Category::Layout,
        None,
        ASPECT_RATIO,
    ),
    gui_kind(
        K::Corner,
        "Corner",
        "class/corners-out",
        "Rounds its corners",
        "corner",
        Category::Style,
        None,
        CORNER,
    ),
    gui_kind(
        K::Stroke,
        "Stroke",
        "class/pen-nib",
        "A line round its edge or its text",
        "stroke",
        Category::Style,
        ENABLED,
        STROKE,
    ),
    gui_kind(
        K::Outline,
        "Outline",
        "class/rectangle-dashed",
        "A ring just outside its edge, such as a focus ring",
        "outline",
        Category::Style,
        ENABLED,
        OUTLINE,
    ),
    gui_kind(
        K::Gradient,
        "Gradient",
        "class/gradient",
        "Paints its fill or stroke with blended colors",
        "gradient",
        Category::Style,
        ENABLED,
        GRADIENT,
    ),
    gui_kind(
        K::Shadow,
        "Shadow",
        "class/square-half-bottom",
        "A soft shadow behind it",
        "shadow",
        Category::Style,
        ENABLED,
        SHADOW,
    ),
    gui_kind(
        K::InnerShadow,
        "InnerShadow",
        "class/selection-inverse",
        "A shadow or lit edge inside it",
        "innershadow",
        Category::Style,
        ENABLED,
        INNER_SHADOW,
    ),
    gui_kind(
        K::Backdrop,
        "Backdrop",
        "class/drop-half",
        "Blurs what is behind it",
        "backdrop",
        Category::Style,
        ENABLED,
        BACKDROP,
    ),
    gui_kind(
        K::Line,
        "Line",
        "class/chart-line",
        "A smooth line through points, or a shape they enclose",
        "line",
        Category::Style,
        ENABLED,
        LINE,
    ),
    gui_kind(
        K::Effect,
        "Effect",
        "class/magic-wand",
        "Applies a custom GPU shader",
        "effect",
        Category::Style,
        ENABLED,
        EFFECT,
    ),
    environment_kind(
        K::Sky,
        "Sky",
        "class/cloud-sun",
        "light",
        "The sky dome, its sun, moon and stars, or an environment map",
        "sky",
        Category::Environment,
        LIGHTING,
        None,
        SKY,
    ),
    environment_kind(
        K::Atmosphere,
        "Atmosphere",
        "class/wind",
        "light",
        "The air: haze, its color and how the sky scatters light",
        "atmosphere",
        Category::Environment,
        AIR,
        None,
        ATMOSPHERE,
    ),
    environment_kind(
        K::Clouds,
        "Clouds",
        "class/cloud",
        "light",
        "A layer of clouds drifting overhead",
        "clouds",
        Category::Environment,
        LIGHTING,
        ENABLED,
        CLOUDS,
    ),
    environment_kind(
        K::Lightmaps,
        "Lightmaps",
        "class/lightmap",
        "light",
        "Stores baked lighting for static objects",
        "lightmaps",
        Category::Environment,
        &[Host::Environment],
        ENABLED,
        LIGHTMAPS,
    ),
    environment_kind(
        K::Bloom,
        "Bloom",
        "class/sun-dim",
        "effect",
        "Adds a glow around bright regions",
        "bloom",
        Category::PostEffect,
        VIEW,
        ENABLED,
        BLOOM,
    ),
    environment_kind(
        K::Blur,
        "Blur",
        "class/eyeglasses",
        "effect",
        "Blurs the whole frame",
        "blur",
        Category::PostEffect,
        VIEW,
        ENABLED,
        BLUR,
    ),
    environment_kind(
        K::ColorCorrection,
        "ColorCorrection",
        "class/circle-half-tilt",
        "effect",
        "Brightness, contrast, saturation and tint of the frame",
        "colorcorrection",
        Category::PostEffect,
        VIEW,
        ENABLED,
        COLOR_CORRECTION,
    ),
    environment_kind(
        K::ColorGrading,
        "ColorGrading",
        "class/faders",
        "effect",
        "Tints shadows, midtones and highlights, or grades through a lookup table",
        "colorgrading",
        Category::PostEffect,
        VIEW,
        ENABLED,
        COLOR_GRADING,
    ),
    environment_kind(
        K::DepthOfField,
        "DepthOfField",
        "class/aperture",
        "effect",
        "Blurs regions in front of and behind the focal plane",
        "depthoffield",
        Category::PostEffect,
        VIEW,
        ENABLED,
        DEPTH_OF_FIELD,
    ),
    environment_kind(
        K::SunRays,
        "SunRays",
        "class/sun-horizon",
        "effect",
        "Rays of light streaming from the sun",
        "sunrays",
        Category::PostEffect,
        VIEW,
        ENABLED,
        SUN_RAYS,
    ),
    environment_kind(
        K::Vignette,
        "Vignette",
        "class/circle-dashed",
        "effect",
        "Darkens the edges of the frame",
        "vignette",
        Category::PostEffect,
        VIEW,
        ENABLED,
        VIGNETTE,
    ),
    environment_kind(
        K::ChromaticAberration,
        "ChromaticAberration",
        "class/rainbow-cloud",
        "effect",
        "Separates color channels near the frame edges",
        "chromaticaberration",
        Category::PostEffect,
        VIEW,
        ENABLED,
        CHROMATIC_ABERRATION,
    ),
    environment_kind(
        K::LensDistortion,
        "LensDistortion",
        "class/magnifying-glass",
        "effect",
        "Bends the frame as a wide lens does",
        "lensdistortion",
        Category::PostEffect,
        VIEW,
        ENABLED,
        LENS_DISTORTION,
    ),
    environment_kind(
        K::FilmGrain,
        "FilmGrain",
        "class/dots-nine",
        "effect",
        "A film's grain over the frame",
        "filmgrain",
        Category::PostEffect,
        VIEW,
        ENABLED,
        FILM_GRAIN,
    ),
    environment_kind(
        K::MotionBlur,
        "MotionBlur",
        "class/fast-forward",
        "effect",
        "Blurs fast motion across the frame",
        "motionblur",
        Category::PostEffect,
        VIEW,
        ENABLED,
        MOTION_BLUR,
    ),
    environment_kind(
        K::LocalExposure,
        "LocalExposure",
        "class/circle-half",
        "effect",
        "Brings bright and dark regions toward middle gray, keeping their detail",
        "localexposure",
        Category::PostEffect,
        VIEW,
        ENABLED,
        LOCAL_EXPOSURE,
    ),
    environment_kind(
        K::GlobalIllumination,
        "GlobalIllumination",
        "class/lightbulb-filament",
        "effect",
        "Controls the intensity of dynamic indirect lighting",
        "globalillumination",
        Category::PostEffect,
        VIEW,
        ENABLED,
        GLOBAL_ILLUMINATION,
    ),
    environment_kind(
        K::LensFlare,
        "LensFlare",
        "class/star-four",
        "effect",
        "Ghosts and a halo from the brightest lights, as a camera's lens makes",
        "lensflare",
        Category::PostEffect,
        VIEW,
        ENABLED,
        LENS_FLARE,
    ),
    environment_kind(
        K::Wetness,
        "Wetness",
        "class/drop-half-bottom",
        "effect",
        "The place after rain: darker, glossier surfaces and puddles",
        "wetness",
        Category::PostEffect,
        VIEW,
        ENABLED,
        WETNESS,
    ),
    environment_kind(
        K::Snow,
        "Snow",
        "class/snowflake",
        "effect",
        "Adds snow to upward-facing surfaces exposed to the sky",
        "snow",
        Category::PostEffect,
        VIEW,
        ENABLED,
        SNOW,
    ),
    environment_kind(
        K::Fog,
        "Fog",
        "class/fog-layer",
        "light",
        "Mist over the ground, lit with light shafts and lamps, and how light diffuses through fog",
        "fog",
        Category::Environment,
        VIEW,
        ENABLED,
        FOG,
    ),
];

impl ComponentKind {
    #[inline]
    pub fn info(self) -> &'static KindInfo {
        &KINDS[self.index()]
    }

    pub fn conflicts_with(self, other: ComponentKind) -> bool {
        self.info().conflicts.contains(&other) || other.info().conflicts.contains(&self)
    }

    pub fn with_needs(self) -> Vec<ComponentKind> {
        fn visit(
            kind: ComponentKind,
            seen: &mut [bool; ComponentKind::COUNT],
            out: &mut Vec<ComponentKind>,
        ) {
            if std::mem::replace(&mut seen[kind.index()], true) {
                return;
            }
            for need in kind.info().needs {
                visit(*need, seen, out);
            }
            out.push(kind);
        }
        let mut seen = [false; ComponentKind::COUNT];
        let mut out = Vec::new();
        visit(self, &mut seen, &mut out);
        out
    }
}

pub fn reference_markdown() -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let sections: [(&str, &[Host]); 3] = [
        ("Objects", &[Host::Object]),
        ("GUI elements", &[Host::Gui]),
        ("Lighting and Cameras", &[Host::Environment, Host::Camera]),
    ];
    let names = |kinds: &[ComponentKind]| {
        kinds
            .iter()
            .map(|kind| format!("[`{0}`](#{1})", kind.name(), kind.info().docs))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for (title, hosts) in sections {
        let _ = writeln!(out, "### {title}\n");
        for kind in ComponentKind::ALL {
            let info = kind.info();
            if !hosts.contains(&info.on[0]) {
                continue;
            }
            let _ = writeln!(out, "#### {}\n", info.label);
            let on = info
                .on
                .iter()
                .map(|host| format!("`{}`", host.name()))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(
                out,
                "{}. Host: {on}. Category: {}.",
                info.summary,
                info.category.name()
            );
            if !info.needs.is_empty() {
                let _ = write!(out, " Requires: {}.", names(info.needs));
            }
            if !info.implies.is_empty() {
                let _ = write!(out, " Usually with: {}.", names(info.implies));
            }
            let conflicts: Vec<ComponentKind> = ComponentKind::ALL
                .iter()
                .copied()
                .filter(|other| kind.conflicts_with(*other))
                .collect();
            if !conflicts.is_empty() {
                let _ = write!(out, " Incompatible with: {}.", names(&conflicts));
            }
            out.push_str("\n\n");
            let fields: Vec<&FieldInfo> =
                info.fields.iter().filter(|field| !field.hidden).collect();
            if !fields.is_empty() {
                out.push_str("| Field | Description |\n|---|---|\n");
                for field in fields {
                    let unit = field.unit.suffix();
                    let unit = if unit.is_empty() {
                        String::new()
                    } else {
                        format!(" ({unit})")
                    };
                    let _ = writeln!(out, "| `{}` | {}{unit} |", field.name, field.doc);
                }
                out.push('\n');
            }
            for event in info.events {
                let args = event
                    .args
                    .iter()
                    .map(|(name, ty)| format!("{name}: {ty}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(out, "- `{}({args})`: {}", event.name, event.doc);
            }
            if !info.events.is_empty() {
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod docs_tests {
    #[test]
    fn docs_reference_is_current() {
        const BEGIN: &str = "<!-- registry:begin -->\n";
        const END: &str = "<!-- registry:end -->";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/guides/composition.md");
        let text =
            asterune_platform::fs::read_to_string(&path).expect("docs/guides/composition.md");
        let start = text.find(BEGIN).expect("the registry:begin marker") + BEGIN.len();
        let end = text.find(END).expect("the registry:end marker");
        let rendered = super::reference_markdown();
        if asterune_env::BLESS.flag() {
            asterune_platform::fs::write(
                &path,
                format!("{}{rendered}{}", &text[..start], &text[end..]),
            )
            .unwrap();
            return;
        }
        assert!(
            text[start..end] == rendered,
            "docs/guides/composition.md's component reference is out of date: \
             ASTERUNE_BLESS=1 cargo nextest run -p asterune-runtime docs_reference_is_current"
        );
        for kind in super::ComponentKind::ALL {
            assert!(
                text.contains(&format!("#### {}\n", kind.info().label)),
                "{} has its heading",
                kind.name()
            );
        }
    }

    #[test]
    fn registry_is_in_kind_order() {
        for (index, kind) in super::K::ALL.iter().enumerate() {
            assert_eq!(super::KINDS[index].kind, *kind, "row {index}");
        }
    }
}
