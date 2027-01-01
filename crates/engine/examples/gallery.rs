use std::path::{Path, PathBuf};
use std::process::Command;

struct Shot {
    name: &'static str,
    scene: &'static str,
    argument: &'static str,
    view: &'static str,
    frame: u32,
    anti_aliasing: &'static str,
    render_scale: f32,
    tolerance: f64,
    about: &'static str,
}

const DEFAULT_TOLERANCE: f64 = 0.002;

const SHOTS: &[Shot] = &[
    Shot {
        name: "sun-shadows",
        scene: "engine/dev/places/lighting/01-sun-shadows.astra",
        argument: "14.5",
        view: "0,12.6,30.8:0,1.4,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Sun shadows across scales: thin casters, contact, penumbrae.",
    },
    Shot {
        name: "indoor",
        scene: "engine/dev/places/lighting/02-indoor.astra",
        argument: "15",
        view: "-2.24,3.92,11.2:-2.8,1.96,-0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Interiors against open sky: where unoccluded ambient gives itself away.",
    },
    Shot {
        name: "local-lights",
        scene: "engine/dev/places/lighting/03-local-lights.astra",
        argument: "0",
        view: "0,8.4,22.4:0,1.12,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Night: point, spot and surface lights, their falloff and shadows.",
    },
    Shot {
        name: "materials",
        scene: "engine/dev/places/lighting/04-materials.astra",
        argument: "15",
        view: "0,7,19.6:0,1.68,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Every material and a reflectance sweep under one light.",
    },
    Shot {
        name: "modern",
        scene: "engine/dev/places/lighting/07-modern.astra",
        argument: "7.5",
        view: "-7.84,2.52,-6.16:-7.84,1.12,3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Atmosphere, automatic exposure, depth of field and bloom together.",
    },
    Shot {
        name: "sky-sunset",
        scene: "engine/dev/places/lighting/08-sky.astra",
        argument: "18.2",
        view: "0,1.68,16.8:0,5.6,-11.2",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The dome at sunset.",
    },
    Shot {
        name: "taa-motion",
        scene: "crates/engine/gallery/scenes/taa-motion.astra",
        argument: "",
        view: "0,2.24,7.28:0,1.96,-2.24",
        frame: 100,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Temporal anti-aliasing under motion: no trails, no dirty halo.",
    },
    Shot {
        name: "taa-motion-smaa-t2x",
        scene: "crates/engine/gallery/scenes/taa-motion.astra",
        argument: "",
        view: "0,2.24,7.28:0,1.96,-2.24",
        frame: 100,
        anti_aliasing: "smaa_t2x",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The motion scene under SMAA T2x: two frames, so no trail at all.",
    },
    Shot {
        name: "taa-motion-msaa-taa",
        scene: "crates/engine/gallery/scenes/taa-motion.astra",
        argument: "",
        view: "0,2.24,7.28:0,1.96,-2.24",
        frame: 100,
        anti_aliasing: "msaa_taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The motion scene under MSAA + TAA: the shorter history smears less.",
    },
    Shot {
        name: "taa-tracking",
        scene: "crates/engine/gallery/scenes/taa-tracking.astra",
        argument: "",
        view: "0.56,1.4,3.92:0.56,1.26,0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A camera following its subject: what the subject uncovers is background.",
    },
    Shot {
        name: "thin-geometry-taa",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Fences, wires and glints: what anti-aliasing is for.",
    },
    Shot {
        name: "thin-geometry-msaa",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same, multisampled: silhouettes only.",
    },
    Shot {
        name: "thin-geometry-fxaa",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "fxaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same, with FXAA: the cheap tier.",
    },
    Shot {
        name: "thin-geometry-smaa",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "smaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same, with SMAA: edges only, sharper than FXAA.",
    },
    Shot {
        name: "thin-geometry-smaa-t2x",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "smaa_t2x",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same, with SMAA T2x: two jittered frames.",
    },
    Shot {
        name: "thin-geometry-msaa-taa",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "msaa_taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same, multisampled and then resolved temporally.",
    },
    Shot {
        name: "tonemapper-neutral",
        scene: "crates/engine/gallery/scenes/tonemappers.astra",
        argument: "Neutral",
        view: "0,2.52,9.52:0,1.12,-1.68",
        frame: 60,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Enum.Tonemapper.Neutral: authored colours kept, highlights rolled off.",
    },
    Shot {
        name: "tonemapper-agx",
        scene: "crates/engine/gallery/scenes/tonemappers.astra",
        argument: "AgX",
        view: "0,2.52,9.52:0,1.12,-1.68",
        frame: 60,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Enum.Tonemapper.AgX: bright colour travels toward white.",
    },
    Shot {
        name: "tonemapper-aces",
        scene: "crates/engine/gallery/scenes/tonemappers.astra",
        argument: "ACES",
        view: "0,2.52,9.52:0,1.12,-1.68",
        frame: 60,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Enum.Tonemapper.ACES: punchy and contrasty.",
    },
    Shot {
        name: "tonemapper-tony-mc-mapface",
        scene: "crates/engine/gallery/scenes/tonemappers.astra",
        argument: "TonyMcMapface",
        view: "0,2.52,9.52:0,1.12,-1.68",
        frame: 60,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Enum.Tonemapper.TonyMcMapface: hue held, smooth bleach.",
    },
    Shot {
        name: "tonemapper-none",
        scene: "crates/engine/gallery/scenes/tonemappers.astra",
        argument: "None",
        view: "0,2.52,9.52:0,1.12,-1.68",
        frame: 60,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Enum.Tonemapper.None: scene light as it is, clipped.",
    },
    Shot {
        name: "timelapse-0530",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "5.5",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Before dawn: stars, airglow, the first light low in the east.",
    },
    Shot {
        name: "timelapse-0610",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "6.1",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The sun at the horizon: a red disc, a gold haze, a pink town.",
    },
    Shot {
        name: "timelapse-0700",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "7",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Morning: long shadows, warm key, the haze lit from behind.",
    },
    Shot {
        name: "timelapse-0900",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "9",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Mid-morning: the sky's blue deepening overhead.",
    },
    Shot {
        name: "timelapse-1200",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "12",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Noon: the white block, the grey block and the mirror ball in full light.",
    },
    Shot {
        name: "timelapse-1600",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "16",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Afternoon, looking away from the sun.",
    },
    Shot {
        name: "timelapse-1800",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "18",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The sun low behind the camera: the town lit gold, the east going blue.",
    },
    Shot {
        name: "timelapse-1840",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "18.66",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Dusk: the Earth's shadow rising in the east.",
    },
    Shot {
        name: "timelapse-1920",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "19.33",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Twilight: the last blue, the first stars.",
    },
    Shot {
        name: "timelapse-2200",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "22",
        view: "11.2,3.92,12.32:-33.6,7.28,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Night: moon, stars and the galaxy, and what they light.",
    },
    Shot {
        name: "classic-day",
        scene: "crates/engine/gallery/scenes/classic.astra",
        argument: "14",
        view: "0,3.92,11.2:0,1.68,-2.8",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Classic, untouched: a default place at two in the afternoon.",
    },
    Shot {
        name: "classic-dusk",
        scene: "crates/engine/gallery/scenes/classic.astra",
        argument: "17.8",
        view: "0,3.92,11.2:0,1.68,-2.8",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Classic, untouched: the dome at dusk, and the sky in a reflection.",
    },
    Shot {
        name: "clouds",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "10",
        view: "0,1.68,0:16.8,19.6,-22.4",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Clouds.Cover 0.45 overhead: billows, their shaded bases, their lit edges.",
    },
    Shot {
        name: "flight",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "8.5",
        view: "0,12320,0:56000,8400,16800",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Twelve kilometres up in the morning: the sky marched rather than read from its table, darker overhead, the haze left below.",
    },
    Shot {
        name: "clouds-flight",
        scene: "crates/engine/gallery/scenes/cloud-flight.astra",
        argument: "fast",
        view: "",
        frame: 150,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Flying under the layer at 1.7 km/s and turning: the clouds keep their shape rather than morphing and ghosting behind the camera.",
    },
    Shot {
        name: "clouds-above",
        scene: "crates/engine/gallery/scenes/cloud-flight.astra",
        argument: "above",
        view: "",
        frame: 150,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Over the layer, looking down: the clouds lie between the camera and the ground, and their shadows on it are soft.",
    },
    Shot {
        name: "clouds-inside",
        scene: "crates/engine/gallery/scenes/cloud-flight.astra",
        argument: "inside",
        view: "",
        frame: 150,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Flying into the side of a cloud in the layer: its wall close by, the ground and the far clouds seen past it, then through it.",
    },
    Shot {
        name: "space-view",
        scene: "crates/engine/gallery/scenes/timelapse.astra",
        argument: "8.5",
        view: "0,112000,0:392000,44800,84000",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A hundred and twelve kilometres up: the planet's limb, the thin blue shell of its air, black space and the sun.",
    },
    Shot {
        name: "volumetric-fog",
        scene: "crates/engine/gallery/scenes/volumetric-fog.astra",
        argument: "",
        view: "-7.28,2.8,-4.48:2.8,3.08,1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's volumetric_fog.rs: a shaft through a window, a red lamp and a spotlight in the air.",
    },
    Shot {
        name: "fog-forest",
        scene: "crates/engine/gallery/scenes/fog-forest.astra",
        argument: "",
        view: "0,1.7,-2:0,2.4,20",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Ground fog in a forest: wisps drifting, a green lamp's halo, distant trees softened by the light the fog spreads (Fog.Diffusion).",
    },
    Shot {
        name: "fog-forest-smooth",
        scene: "crates/engine/gallery/scenes/fog-forest.astra",
        argument: "smooth",
        view: "0,1.7,-2:0,2.4,20",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same Fog drawn smooth (Volumetric off): no froxels, as the Low preset draws it; it must meet the sky with no seam.",
    },
    Shot {
        name: "fog-volumes",
        scene: "crates/engine/gallery/scenes/fog-volumes.astra",
        argument: "",
        view: "0,3.92,-12.88:0,2.24,0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's fog_volumes.rs: a box, an ellipsoid and a cylinder of fog in a low sun, and one glowing.",
    },
    Shot {
        name: "bloom-none",
        scene: "crates/engine/gallery/scenes/bloom.astra",
        argument: "none",
        view: "-1.008,1.26,2.52:0,0,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's bloom_3d.rs with no BloomEffect: the neon's own glow, for the two below.",
    },
    Shot {
        name: "bloom-additive",
        scene: "crates/engine/gallery/scenes/bloom.astra",
        argument: "additive",
        view: "-1.008,1.26,2.52:0,0,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's bloom_3d.rs, BloomEffect: thresholded, added on.",
    },
    Shot {
        name: "bloom-energy",
        scene: "crates/engine/gallery/scenes/bloom.astra",
        argument: "energy",
        view: "-1.008,1.26,2.52:0,0,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's bloom_3d.rs, EnergyConserving: every width of glow, mixed in by Intensity.",
    },
    Shot {
        name: "post-none",
        scene: "crates/engine/gallery/scenes/post-stack.astra",
        argument: "",
        view: "0,1.96,5.6:0,1.68,-3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The post-stack scene with no effect on it: what the next two are compared with.",
    },
    Shot {
        name: "post-grading",
        scene: "crates/engine/gallery/scenes/post-stack.astra",
        argument: "grading",
        view: "0,1.96,5.6:0,1.68,-3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's color_grading.rs: the bundled teal-orange table and a split tone.",
    },
    Shot {
        name: "post-lens",
        scene: "crates/engine/gallery/scenes/post-stack.astra",
        argument: "lens",
        view: "0,1.96,5.6:0,1.68,-3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Vignette, chromatic aberration, barrel distortion and grain together.",
    },
    Shot {
        name: "post-bokeh",
        scene: "crates/engine/gallery/scenes/post-stack.astra",
        argument: "bokeh",
        view: "0,1.96,5.6:0,1.68,-3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Godot's bokeh_dof: lamps behind the focus open into discs, a post in front melts over it.",
    },
    Shot {
        name: "motion-blur",
        scene: "crates/engine/gallery/scenes/taa-tracking.astra",
        argument: "blur",
        view: "0.56,1.4,3.92:0.56,1.26,0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's motion_blur.rs: a camera keeping pace with its subject, the world streaking past.",
    },
    Shot {
        name: "ssr",
        scene: "crates/engine/gallery/scenes/ssr.astra",
        argument: "0.85",
        view: "0,1.96,7.28:0,0.56,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's ssr.rs: things mirrored in a dark polished floor by screen-space reflections.",
    },
    Shot {
        name: "mirror-room",
        scene: "crates/engine/gallery/scenes/mirror-room.astra",
        argument: "",
        view: "1.68,1.68,3.36:-0.56,1.4,-4.2",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A mirror on a room's wall must show the room turned around, walls behind the camera included.",
    },
    Shot {
        name: "rect-lights",
        scene: "crates/engine/gallery/scenes/rect-lights.astra",
        argument: "",
        view: "0,2.52,7.28:0,0.84,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's rect_light.rs: strip, softbox and two-sided panel lights shaded as rectangles (LTC).",
    },
    Shot {
        name: "light-textures",
        scene: "crates/engine/gallery/scenes/light-textures.astra",
        argument: "",
        view: "2.8,2.52,5.6:-1.12,1.68,-1.68",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's light_textures.rs: a window and leaves cookie, and three lamps told apart by IES profiles.",
    },
    Shot {
        name: "pcss",
        scene: "crates/engine/gallery/scenes/pcss.astra",
        argument: "1.5",
        view: "3.36,3.36,5.04:0,0.28,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's pcss.rs: a lamp's SourceRadius sets a shadow sharp at contact and soft away from it.",
    },
    Shot {
        name: "irradiance-volumes",
        scene: "crates/engine/gallery/scenes/window-room.astra",
        argument: "baked",
        view: "-2.8,1.68,2.8:1.68,0.84,-1.68",
        frame: 240,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's irradiance_volumes.rs: a room lit only through a window, readable after one bake.",
    },
    Shot {
        name: "irradiance-volumes-fog",
        scene: "crates/engine/gallery/scenes/window-room.astra",
        argument: "fog",
        view: "-2.8,1.68,2.8:1.68,0.84,-1.68",
        frame: 240,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The window room hazy: its fog scatters the volume's baked light and the sunbeam, not the sky outside.",
    },
    Shot {
        name: "probe-leak",
        scene: "crates/engine/gallery/scenes/probe-leak.astra",
        argument: "",
        view: "0,1.68,6.16:0,1.12,0",
        frame: 240,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Two rooms under one LightProbeVolume, a red lamp in one: the thin wall between them keeps the red out of the other.",
    },
    Shot {
        name: "probe-leak-none",
        scene: "crates/engine/gallery/scenes/probe-leak.astra",
        argument: "none",
        view: "0,1.68,6.16:0,1.12,0",
        frame: 240,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same two rooms without the volume, to compare the bounce light it adds.",
    },
    Shot {
        name: "lighting-scenarios",
        scene: "crates/engine/gallery/scenes/lighting-scenarios.astra",
        argument: "",
        view: "2.24,1.96,2.52:-2.24,0.84,-1.68",
        frame: 300,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A room in afternoon light under one LightProbeVolume, its two warm lamps in a LightingScenario: their light and its bounce on.",
    },
    Shot {
        name: "lighting-scenarios-dim",
        scene: "crates/engine/gallery/scenes/lighting-scenarios.astra",
        argument: "dim",
        view: "2.24,1.96,2.52:-2.24,0.84,-1.68",
        frame: 300,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same room, the lamps' scenario at a third: the baked bounce dims with the lamps, no rebake.",
    },
    Shot {
        name: "lighting-scenarios-off",
        scene: "crates/engine/gallery/scenes/lighting-scenarios.astra",
        argument: "off",
        view: "2.24,1.96,2.52:-2.24,0.84,-1.68",
        frame: 300,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same room, the lamps' scenario off: the window's light alone, its bounce baked apart from the lamps'.",
    },
    Shot {
        name: "reflection-probes",
        scene: "crates/engine/gallery/scenes/reflection-probes.astra",
        argument: "",
        view: "0,1.96,5.04:0,1.12,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's reflection_probes.rs: a mirror ball shows the cubes around it, behind the camera too, from its probe.",
    },
    Shot {
        name: "pccm",
        scene: "crates/engine/gallery/scenes/pccm.astra",
        argument: "",
        view: "0,3.92,2.52:0,1.12,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's pccm.rs: a glossy cube shows each wall of its room where that wall is (parallax-corrected).",
    },
    Shot {
        name: "contact-shadows",
        scene: "crates/engine/gallery/scenes/contact-shadows.astra",
        argument: "",
        view: "-1.12,1.12,1.68:0.14,0.14,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's contact_shadows.rs: coins, pencils and a figurine grounded by shadows the map is too coarse for.",
    },
    Shot {
        name: "smooth-folds-body",
        scene: "crates/engine/gallery/scenes/smooth-folds.astra",
        argument: "body",
        view: "-0.151,1.228,0.356:0,1.108,0.07",
        frame: 64,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Grazing sun across the mannequin's neck and shoulder blades.",
    },
    Shot {
        name: "smooth-folds-sheet",
        scene: "crates/engine/gallery/scenes/smooth-folds.astra",
        argument: "sheet",
        view: "0.028,1.138,0.28:0,1.08,0",
        frame: 64,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Every fold faces the sun. Only the orange bar should cast a shadow.",
    },
    Shot {
        name: "ssao",
        scene: "crates/engine/gallery/scenes/ssao.astra",
        argument: "",
        view: "-2.24,3.64,-2.24:0.14,1.4,0.14",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's ssao.rs: three cubes' inner corner and seams darkened, a ball's contact with them too.",
    },
    Shot {
        name: "underwater",
        scene: "crates/engine/gallery/scenes/underwater.astra",
        argument: "",
        view: "0,-5.04,5.6:0,-1.68,-3.36",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Under water the lake is a lit medium: shallows bright, the deep end dark, the surface seen from below.",
    },
    Shot {
        name: "clearcoat",
        scene: "crates/engine/gallery/scenes/clearcoat.astra",
        argument: "",
        view: "0,0.28,5.32:0,0,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's clearcoat.rs: car paint, a coated ball and lacquered gold beside bare gold, each a MaterialVariant with ClearCoat.",
    },
    Shot {
        name: "clearcoat-none",
        scene: "crates/engine/gallery/scenes/clearcoat.astra",
        argument: "none",
        view: "0,0.28,5.32:0,0,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same four spheres with their coats off, to see what the coat adds.",
    },
    Shot {
        name: "anisotropy",
        scene: "crates/engine/gallery/scenes/anisotropy.astra",
        argument: "",
        view: "0,2.24,5.6:0,0.56,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's anisotropy.rs: brushed metal whose highlight stretches across the grain, round and over a sphere and turning on a disc.",
    },
    Shot {
        name: "specular-tint",
        scene: "crates/engine/gallery/scenes/specular-tint.astra",
        argument: "",
        view: "0,1.68,6.16:0,0.84,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's specular_tint.rs: one black glossy plastic, its reflection tinted white, red, green, blue and gold.",
    },
    Shot {
        name: "surfaces",
        scene: "crates/engine/gallery/scenes/surfaces.astra",
        argument: "",
        view: "0,2.24,5.04:0,0.56,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Material 2's other channels: velvet sheen, wax and skin subsurface, emission in nits, tiling break, a SurfaceAppearance.",
    },
    Shot {
        name: "transmission",
        scene: "crates/engine/gallery/scenes/transmission.astra",
        argument: "",
        view: "0,1.4,5.6:0,0.7,-0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's transmission.rs: clear, thick, frosted, bottle and diamond glass refracting a striped backdrop through its thickness.",
    },
    Shot {
        name: "transmission-msaa",
        scene: "crates/engine/gallery/scenes/transmission.astra",
        argument: "",
        view: "0,1.4,5.6:0,0.7,-0.56",
        frame: 90,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Multisampled: the scene resolved for refraction in the opaque pass (`WorldTail::TransmissionSource`).",
    },
    Shot {
        name: "transmission-flat",
        scene: "crates/engine/gallery/scenes/transmission.astra",
        argument: "flat",
        view: "0,1.4,5.6:0,0.7,-0.56",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same glass with Transmission at 0: blended over the frame, not refracted.",
    },
    Shot {
        name: "parallax-mapping",
        scene: "crates/engine/gallery/scenes/parallax-mapping.astra",
        argument: "",
        view: "3.92,1.96,4.48:0,0.84,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's parallax_mapping.rs: modern Brick and Cobblestone marched through their height maps on flat faces.",
    },
    Shot {
        name: "parallax-flat",
        scene: "crates/engine/gallery/scenes/parallax-mapping.astra",
        argument: "flat",
        view: "3.92,1.96,4.48:0,0.84,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same faces with ParallaxDepth 0, to compare.",
    },
    Shot {
        name: "clustered-decals",
        scene: "crates/engine/gallery/scenes/clustered-decals.astra",
        argument: "",
        view: "1.96,0.84,4.2:-0.56,0.56,-1.12",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's clustered_decals.rs: a crack round a corner, a glossy puddle, grime and a road arrow projected by DecalProjectors.",
    },
    Shot {
        name: "order-independent-transparency",
        scene: "crates/engine/gallery/scenes/order-independent-transparency.astra",
        argument: "",
        view: "0.84,2.24,5.04:0.84,1.12,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Bevy's order_independent_transparency.rs: interpenetrating spheres and crossed panes, weighted and blended in any order.",
    },
    Shot {
        name: "order-independent-transparency-msaa",
        scene: "crates/engine/gallery/scenes/order-independent-transparency.astra",
        argument: "",
        view: "0.84,2.24,5.04:0.84,1.12,0",
        frame: 90,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Multisampled: order-independent transparency keeps its own passes; only the sky joins the opaque pass (`WorldTail::Sky`).",
    },
    Shot {
        name: "viewmodel",
        scene: "crates/engine/gallery/scenes/viewmodel.astra",
        argument: "",
        view: "0,1.4,-0.6:0,1.4,-4",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A first-person viewmodel pushed into a wall: drawn over it with its own depth, its pieces hiding and shading each other.",
    },
    Shot {
        name: "viewmodel-msaa",
        scene: "crates/engine/gallery/scenes/viewmodel.astra",
        argument: "",
        view: "0,1.4,-0.6:0,1.4,-4",
        frame: 90,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Multisampled: the viewmodel keeps its own depth; only the sky joins the opaque pass (`WorldTail::Sky`).",
    },
    Shot {
        name: "terrain-vista",
        scene: "crates/engine/gallery/scenes/terrain-vista.astra",
        argument: "",
        view: "25.2,4.48,42:0,1.68,-16.8",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A terrain vista of parts: world-projected grass, rock, sand and snow blended by height.",
    },
    Shot {
        name: "terrain-vista-near",
        scene: "crates/engine/gallery/scenes/terrain-vista.astra",
        argument: "",
        view: "5.6,1.4,11.2:0,0.28,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The meadow close up: the modern set's Grass on the ground, boulders and the hills behind.",
    },
    Shot {
        name: "terrain-valley",
        scene: "engine/dev/places/showcase/terrain-showcase",
        argument: "",
        view: "90,20,40:-50,50,-280",
        frame: 900,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A fjord: generated and eroded mountains, stamped walls, rock shaped along its beds, rules that lay grass, shingle and snow, spruces and oaks, a river down to the sea.",
    },
    Shot {
        name: "terrain-shore",
        scene: "engine/dev/places/showcase/terrain-showcase",
        argument: "",
        view: "26,2.6,14:40,4,-20",
        frame: 900,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The sea on its shingle, a path laid along a curve, and oaks close enough to see their leaves.",
    },
    Shot {
        name: "terrain-river",
        scene: "engine/dev/places/showcase/terrain-showcase",
        argument: "",
        view: "-34,9.5,-92:-50,8,-70",
        frame: 900,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A river solved over the bed it cut, under a bridge, down to a sea arch dug through the point.",
    },
    Shot {
        name: "terrain-falls",
        scene: "engine/dev/places/showcase/terrain-showcase",
        argument: "",
        view: "-64,19,-196:-54,38,-276",
        frame: 900,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A river falling 58 metres into its pool, and the wall it falls down.",
    },
    Shot {
        name: "terrain-falls-behind",
        scene: "engine/dev/places/showcase/terrain-showcase",
        argument: "",
        view: "-56,13,-284:-50,16,-262",
        frame: 900,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The falls from the hollow dug behind them.",
    },
    Shot {
        name: "terrain-materials",
        scene: "crates/engine/gallery/scenes/terrain-materials.astra",
        argument: "",
        view: "0,34,58:0,-2,4",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Every solid terrain material on its own mound in afternoon light: what the materials' colours are tuned on.",
    },
    Shot {
        name: "pool",
        scene: "crates/engine/gallery/scenes/pool.astra",
        argument: "0",
        view: "0,3.92,4.48:0,-0.84,0",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A pool at midday: the surface's own ripples focusing the sun into a network of filaments on the floor.",
    },
    Shot {
        name: "pool-msaa",
        scene: "crates/engine/gallery/scenes/pool.astra",
        argument: "0",
        view: "0,3.92,4.48:0,-0.84,0",
        frame: 90,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Multisampled, as a tile GPU draws it: the sky and the scene resolved for the water to see through are drawn in the opaque pass (`WorldTail::WaterSource`).",
    },
    Shot {
        name: "particles",
        scene: "crates/engine/gallery/scenes/particles.astra",
        argument: "",
        view: "0,2.8,10.08:0.56,1.68,-0.56",
        frame: 150,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: 0.01,
        about: "GPU particles: sparks bouncing off floor and wall into embers, rain dying in splashes, lit flipbook smoke over a fire glowing into haze, sparkles held by a ParticleAttractor.",
    },
    Shot {
        name: "particle-storm",
        scene: "crates/engine/gallery/scenes/particle-storm.astra",
        argument: "",
        view: "0,11.2,25.2:0,1.4,0",
        frame: 300,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Fifty thousand particles bouncing off the floor from sixteen fountains: the GPU simulation's budget scene.",
    },
    Shot {
        name: "beams",
        scene: "crates/engine/gallery/scenes/beams.astra",
        argument: "",
        view: "0.56,2.52,8.4:1.12,1.12,0",
        frame: 120,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Beams and trails as GPU ribbons: a curved arc blooming through Brightness, a scrolling laser, a flat fading ribbon, trails behind spinning blades.",
    },
    Shot {
        name: "city-street",
        scene: "crates/engine/gallery/scenes/city.astra",
        argument: "",
        view: "0,1.68,322:0,5.6,0",
        frame: 200,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A city of 100,000 anchored parts from the street, where nearly all of it is behind the first towers: the scale scene.",
    },
    Shot {
        name: "city-aerial",
        scene: "crates/engine/gallery/scenes/city.astra",
        argument: "",
        view: "252,196,420:0,0,0",
        frame: 200,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same city from the air, where nearly all of it is in view.",
    },
    Shot {
        name: "lamps",
        scene: "crates/engine/gallery/scenes/lamps.astra",
        argument: "",
        view: "0,11.2,44.8:0,0,0",
        frame: 120,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A night market under a thousand lamps: points, spots and awnings, every patch of ground inside several of them.",
    },
    Shot {
        name: "lod-path",
        scene: "crates/engine/gallery/scenes/lod.astra",
        argument: "",
        view: "0,1.96,2.8:0,1.12,-33.6",
        frame: 200,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Boulders simplified on import into lighter levels by distance, bushes that go at their VisibilityRange, a forest that turns to impostors.",
    },
    Shot {
        name: "lod-forest",
        scene: "crates/engine/gallery/scenes/lod.astra",
        argument: "",
        view: "8.4,11.2,-33.6:0,1.4,-84",
        frame: 200,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Four hundred trees from above: those past 25 metres are pictures of themselves, captured twice and shared.",
    },
    Shot {
        name: "upscale-temporal",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "taa",
        render_scale: 0.67,
        tolerance: DEFAULT_TOLERANCE,
        about: "thin-geometry-taa drawn at 67% and upscaled temporally: the wires and railings have to come back.",
    },
    Shot {
        name: "upscale-spatial",
        scene: "crates/engine/gallery/scenes/thin-geometry.astra",
        argument: "",
        view: "0,1.12,3.92:0,0.84,-11.2",
        frame: 90,
        anti_aliasing: "fxaa",
        render_scale: 0.67,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same at 67% with FXAA: the spatial upscaler (Lanczos and RCAS) that stands in when there is no history.",
    },
    Shot {
        name: "hangar",
        scene: "crates/engine/gallery/scenes/hangar.astra",
        argument: "",
        view: "-6,1.7,-18:2,3.5,10",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Blockout hangar: clerestory sun shafts through fog, trusses, GI bounce off the patches, polished slab, local exposure.",
    },
    Shot {
        name: "hangar-door",
        scene: "crates/engine/gallery/scenes/hangar.astra",
        argument: "",
        view: "-30,3,48:0,4,22",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Blockout hangar from outside: physical sky, clouds, grid ground and form-tie concrete in raking sun.",
    },
    Shot {
        name: "colonnade",
        scene: "crates/engine/gallery/scenes/colonnade.astra",
        argument: "",
        view: "0.5,1.7,26:-1,2.2,-10",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Blockout brutalist colonnade: skewed sun bars, bounce-lit coffers, tie-hole relief at grazing light.",
    },
    Shot {
        name: "colonnade-spheres",
        scene: "crates/engine/gallery/scenes/colonnade.astra",
        argument: "",
        view: "-2.5,1.4,17:-1,1.4,4",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Chrome, gloss and matte spheres under a roof: GI-traced reflections where the screen has none.",
    },
    Shot {
        name: "light-lab",
        scene: "crates/engine/gallery/scenes/light-lab.astra",
        argument: "",
        view: "0,2.4,7.5:0,1.6,-4",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Night light lab: area light, shadowed spot, bulb, an emission-only neon cove, red/blue bleeding.",
    },
    Shot {
        name: "plinths-sun",
        scene: "crates/engine/gallery/scenes/plinths.astra",
        argument: "",
        view: "6.4,2.3,8.5:6.4,1.3,-1",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Roughness ramp and metals on plinths in the sun.",
    },
    Shot {
        name: "thin-room",
        scene: "crates/engine/gallery/scenes/thin-room.astra",
        argument: "",
        view: "2.8,1.6,3.2:-3,1.2,-3",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Leak test: 0.2 m walls and roof in full sun, lit inside only through a door.",
    },
    Shot {
        name: "lens-flares",
        scene: "crates/engine/gallery/scenes/lens-flares.astra",
        argument: "",
        view: "-20,1.7,0:10,-1.5,9",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "LensFlareEffect: a low sun between piers, its ghosts soft discs through the middle of the view, the lens's dirt catching them.",
    },
    Shot {
        name: "vista",
        scene: "crates/engine/gallery/scenes/vista.astra",
        argument: "",
        view: "0,30,40:200,0,-900",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A plain to the 2.4 km draw distance in a low sun: towers and mesas out to 2 km, their shadows past the view cascades from the far cascade, the far field fading into the sky rather than ending at an edge.",
    },
    Shot {
        name: "vista-air",
        scene: "crates/engine/gallery/scenes/vista.astra",
        argument: "",
        view: "0,250,-300:100,0,-1700",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The plain from 250 m up: mesas 1-2 km off standing on their long shadows (the far cascade; ASTERUNE_FAR_SHADOWS=0 shows them floating).",
    },
    Shot {
        name: "light-lab-lens",
        scene: "crates/engine/gallery/scenes/light-lab.astra",
        argument: "flare",
        view: "0,1.6,6:0.5,3.2,-4",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "LensFlareEffect looking into a ceiling panel: a light only a few times white must cast no ghosts.",
    },
    Shot {
        name: "translucency",
        scene: "crates/engine/gallery/scenes/translucency.astra",
        argument: "",
        view: "-2.6,1.2,0.2:3,0.9,0.2",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Subsurface transmission toward a low sun: a 4 mm leaf glows beside a plain one, thin candles shine through and a thick one does not, a jade wedge fades with thickness, a leaf in a pier's shadow stays dark.",
    },
    Shot {
        name: "translucency-msaa",
        scene: "crates/engine/gallery/scenes/translucency.astra",
        argument: "",
        view: "-2.6,1.2,0.2:3,0.9,0.2",
        frame: 180,
        anti_aliasing: "msaa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Multisampled: every blended surface drawn and resolved in the opaque pass (`WorldTail::Everything`).",
    },
    Shot {
        name: "translucency-night",
        scene: "crates/engine/gallery/scenes/translucency.astra",
        argument: "night",
        view: "-2.6,1.2,0.2:3,0.9,0.2",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "The same things lit from behind at night by a bulb and a spot: their shadow maps' depths give the thickness the light crosses.",
    },
    Shot {
        name: "rain",
        scene: "crates/engine/gallery/scenes/rain.astra",
        argument: "",
        view: "-3,1.7,-24:-1,1.2,10",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "WetnessEffect on a street at dusk: dark glossy concrete, puddles mirroring the lamps and the neon, the walkway under the colonnade's roof dry.",
    },
    Shot {
        name: "rain-colonnade",
        scene: "crates/engine/gallery/scenes/rain.astra",
        argument: "",
        view: "-6,1.6,-10:-10,0.2,0",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "Where the shelter ends: the street wet up to the colonnade, its walkway and back wall dry with no wet band under the roof.",
    },
    Shot {
        name: "plinths-snow",
        scene: "crates/engine/gallery/scenes/plinths.astra",
        argument: "snow",
        view: "-2,3,10:0,1,-2",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "SnowEffect: snow on what faces up and sees the sky — the plaza, the plinths' and spheres' tops — the ground under the canopy bare.",
    },
    Shot {
        name: "new-place",
        scene: "crates/engine/gallery/scenes/new-place.astra",
        argument: "",
        view: "4,2.6,9:-0.5,1.2,-1",
        frame: 180,
        anti_aliasing: "taa",
        render_scale: 1.0,
        tolerance: DEFAULT_TOLERANCE,
        about: "A brand-new place as Studio makes it (sky, haze, clouds, exposure, the grey ground) with a few Objects in the default materials: the first thing a user sees.",
    },
];

const RESOLUTION: &str = "960x540";

fn main() -> anyhow::Result<()> {
    if let Some(name) = asterune_env::GALLERY_SHOT.string() {
        return draw(shot_named(&name)?);
    }
    if let Some(scene) = asterune_env::GALLERY_SCENE.string() {
        let argument = asterune_env::GALLERY_ARGUMENT.string().unwrap_or_default();
        return run_scene(&repo_root().join(scene), argument);
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let bless = arguments.iter().any(|argument| argument == "--bless");
    let quality = arguments
        .iter()
        .find_map(|argument| argument.strip_prefix("--quality="))
        .unwrap_or("ultra");
    anyhow::ensure!(
        matches!(quality, "low" | "medium" | "high" | "ultra"),
        "unknown quality {quality:?}; expected low, medium, high or ultra"
    );
    let review = quality != "ultra";
    anyhow::ensure!(
        !(review && bless),
        "goldens are Ultra's: --bless with --quality"
    );
    let filters: Vec<&str> = arguments
        .iter()
        .filter(|argument| !argument.starts_with("--"))
        .map(String::as_str)
        .collect();
    let shots: Vec<&Shot> = SHOTS
        .iter()
        .filter(|shot| {
            filters.is_empty() || filters.iter().any(|filter| shot.name.contains(filter))
        })
        .collect();
    anyhow::ensure!(!shots.is_empty(), "no shot matches {filters:?}");
    let output = if review {
        repo_root().join(format!("target/gallery-{quality}"))
    } else {
        output_directory()
    };
    std::fs::create_dir_all(&output)?;
    let settings = output.join("settings.json");
    std::fs::write(&settings, format!(r#"{{"quality":"{quality}"}}"#))?;

    let mut results = Vec::new();
    for shot in shots {
        let capture = output.join(format!("{}.png", shot.name));
        let _ = std::fs::remove_file(&capture);
        let mut command = Command::new(std::env::current_exe()?);
        if !shot.view.is_empty() {
            command.env(asterune_env::CAPTURE_VIEW.name(), shot.view);
        }
        let status = command
            .env(asterune_env::GALLERY_SHOT.name(), shot.name)
            .env(asterune_env::HEADLESS.name(), "1")
            .env(asterune_env::RESOLUTION.name(), RESOLUTION)
            .env(asterune_env::FIXED_TIMESTEP.name(), "0.016666668")
            .env(asterune_env::SETTINGS_PATH.name(), &settings)
            .env(asterune_env::ANTI_ALIASING.name(), shot.anti_aliasing)
            .env(
                asterune_env::RENDER_SCALE.name(),
                shot.render_scale.to_string(),
            )
            .env(asterune_env::CAPTURE_PATH.name(), &capture)
            .env(asterune_env::CAPTURE_FRAME.name(), shot.frame.to_string())
            .env(asterune_env::CAPTURE_HIDE_UI.name(), "1")
            .env(asterune_env::WORLD_VARIANTS.name(), "sync")
            .env(
                asterune_env::MATERIAL_LIBRARY.name(),
                repo_root().join("engine/content/materials"),
            )
            .stdout(std::process::Stdio::null())
            .stderr(std::fs::File::create(
                output.join(format!("{}.log", shot.name)),
            )?)
            .status()?;
        let outcome = if !status.success() || !capture.exists() {
            Outcome::Failed(format!("the engine exited with {status}"))
        } else {
            compare(shot, &capture, &output)?
        };
        if bless && !matches!(outcome, Outcome::Failed(_)) {
            std::fs::create_dir_all(golden_directory())?;
            std::fs::copy(&capture, golden_path(shot))?;
        }
        println!("{:<28} {}", shot.name, outcome.describe(bless));
        results.push((shot, outcome));
    }
    write_contact_sheet(&output, &results)?;
    println!("\ncontact sheet: {}", output.join("index.html").display());
    let failed = results
        .iter()
        .filter(|(_, outcome)| outcome.is_failure() && !bless && !review)
        .count();
    anyhow::ensure!(failed == 0, "{failed} shot(s) did not match");
    Ok(())
}

fn shot_named(name: &str) -> anyhow::Result<&'static Shot> {
    SHOTS
        .iter()
        .find(|shot| shot.name == name)
        .ok_or_else(|| anyhow::anyhow!("no gallery shot is called {name}"))
}

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    asterune_fs::canonicalize(&root).unwrap_or(root)
}

fn golden_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("gallery/golden")
}

fn golden_path(shot: &Shot) -> PathBuf {
    golden_directory().join(format!("{}.png", shot.name))
}

fn output_directory() -> PathBuf {
    repo_root().join("target/gallery")
}

fn draw(shot: &Shot) -> anyhow::Result<()> {
    run_scene(&repo_root().join(shot.scene), shot.argument.to_owned())
}

fn scene_source(scene: &Path, depth: u32) -> anyhow::Result<String> {
    anyhow::ensure!(depth < 8, "{} includes itself", scene.display());
    let source = std::fs::read_to_string(scene)
        .map_err(|error| anyhow::anyhow!("{}: {error}", scene.display()))?;
    let directory = scene.parent().unwrap_or(Path::new("."));
    let mut expanded = String::with_capacity(source.len());
    for line in source.lines() {
        match line.trim().strip_prefix("--#include ") {
            Some(file) => {
                expanded.push_str(&scene_source(&directory.join(file.trim()), depth + 1)?);
                expanded.push('\n');
            }
            None => {
                expanded.push_str(line);
                expanded.push('\n');
            }
        }
    }
    Ok(expanded)
}

fn bare_game(root: &Path) -> anyhow::Result<Vec<u8>> {
    use asterune_game_core::game;
    let packed = game::pack_game(root).map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut bundle = game::load_bundle(&packed).map_err(|error| anyhow::anyhow!("{error}"))?;
    bundle.packages.clear();
    Ok(game::save_bundle(&bundle))
}

fn run_scene(scene: &Path, argument: String) -> anyhow::Result<()> {
    let (script_source, game_astg) = if scene.is_dir() {
        asterune_game_core::assets::set_project_root(Some(scene.join("assets")));
        asterune_game_core::blobs::set_project_dir(Some(scene.to_path_buf()));
        (None, Some(bare_game(scene)?))
    } else {
        (Some(scene_source(scene, 0)?), None)
    };
    asterune_engine::run(asterune_engine::EngineConfig {
        system: Default::default(),
        native: None,
        console: None,
        vr: None,
        vr_required: false,
        launch: asterune_engine::GameLaunch {
            game_name: argument,
            script_source,
            game_astg,
            packages: Some(Vec::new()),
            ..Default::default()
        },
        application: None,
        player: asterune_engine::LocalPlayer::named("gallery"),
        networking: asterune_engine::NetworkConfig::offline(),
        providers: asterune_engine::local_providers(None, false)
            .with_storage(asterune_engine::providers::MemoryStorage::new()),
        restore: None,
        shaders: Vec::new(),
        snapshot_request: None,
    })
}

enum Outcome {
    New,
    Matched { differing: f64 },
    Differed { differing: f64, tolerance: f64 },
    Failed(String),
}

impl Outcome {
    fn is_failure(&self) -> bool {
        matches!(self, Self::Differed { .. } | Self::Failed(_))
    }

    fn describe(&self, blessed: bool) -> String {
        let blessed = if blessed { " — blessed" } else { "" };
        match self {
            Self::New => format!("new{blessed}"),
            Self::Matched { differing } => {
                format!(
                    "matches ({:.3}% of pixels differ){blessed}",
                    differing * 100.0
                )
            }
            Self::Differed {
                differing,
                tolerance,
            } => format!(
                "DIFFERS: {:.3}% of pixels, {:.3}% allowed{blessed}",
                differing * 100.0,
                tolerance * 100.0
            ),
            Self::Failed(why) => format!("FAILED: {why}"),
        }
    }
}

const VISIBLE_STEP: u8 = 6;

fn compare(shot: &Shot, capture: &Path, output: &Path) -> anyhow::Result<Outcome> {
    let golden = golden_path(shot);
    if !golden.exists() {
        return Ok(Outcome::New);
    }
    let (drawn, expected) = (
        image::open(capture)?.to_rgba8(),
        image::open(&golden)?.to_rgba8(),
    );
    if drawn.dimensions() != expected.dimensions() {
        return Ok(Outcome::Failed(format!(
            "drawn at {:?}, golden is {:?}",
            drawn.dimensions(),
            expected.dimensions()
        )));
    }
    let mut diff = image::RgbaImage::new(drawn.width(), drawn.height());
    let mut differing = 0_u64;
    for ((a, b), out) in drawn.pixels().zip(expected.pixels()).zip(diff.pixels_mut()) {
        let step = (0..3)
            .map(|channel| a[channel].abs_diff(b[channel]))
            .max()
            .unwrap_or(0);
        *out = if step > VISIBLE_STEP {
            differing += 1;
            image::Rgba([255, 40, 40, 255])
        } else {
            image::Rgba([a[0] / 4, a[1] / 4, a[2] / 4, 255])
        };
    }
    diff.save(output.join(format!("{}.diff.png", shot.name)))?;
    let fraction = differing as f64 / f64::from(drawn.width() * drawn.height());
    Ok(if fraction <= shot.tolerance {
        Outcome::Matched {
            differing: fraction,
        }
    } else {
        Outcome::Differed {
            differing: fraction,
            tolerance: shot.tolerance,
        }
    })
}

fn write_contact_sheet(output: &Path, results: &[(&Shot, Outcome)]) -> anyhow::Result<()> {
    let mut rows = String::new();
    for (shot, outcome) in results {
        let golden = golden_path(shot);
        let golden_cell = if golden.exists() {
            format!(
                "<img src=\"file://{}\">",
                asterune_fs::canonicalize(&golden)?.display()
            )
        } else {
            "<p>no golden</p>".to_owned()
        };
        let diff = output.join(format!("{}.diff.png", shot.name));
        let diff_cell = if diff.exists() {
            format!("<img src=\"{}.diff.png\">", shot.name)
        } else {
            String::new()
        };
        rows.push_str(&format!(
            "<section><h2>{name}</h2><p>{about}</p><p class=\"{class}\">{outcome}</p>\
             <div><figure><img src=\"{name}.png\"><figcaption>drawn</figcaption></figure>\
             <figure>{golden_cell}<figcaption>golden</figcaption></figure>\
             <figure>{diff_cell}<figcaption>differs</figcaption></figure></div></section>\n",
            name = shot.name,
            about = shot.about,
            class = if outcome.is_failure() { "bad" } else { "good" },
            outcome = outcome.describe(false),
        ));
    }
    std::fs::write(
        output.join("index.html"),
        format!(
            "<!doctype html><meta charset=utf-8><title>Asterune graphics gallery</title>\
             <style>body{{font:14px system-ui;background:#16171b;color:#ddd;margin:24px}}\
             section{{margin-bottom:32px}}div{{display:flex;gap:8px}}figure{{margin:0}}\
             img{{width:480px;display:block}}.bad{{color:#f66}}.good{{color:#8c8}}</style>\
             <h1>Graphics gallery</h1>\n{rows}"
        ),
    )?;
    Ok(())
}
