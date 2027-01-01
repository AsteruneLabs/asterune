use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use asterune_core_types::assets::AssetError;
use glam::{Vec2, Vec3, Vec4, Vec4Swizzles};
use serde::Serialize;

use crate::model::{Stop, Value};
use crate::picture::{Picture, cells, fractal_noise, luminance, random};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Category {
    Generate,
    Adjust,
    Combine,
    Filter,
    Custom,
    Output,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ValueKind {
    Number { min: f64, max: f64 },
    Whole { min: f64, max: f64 },
    Choice { options: &'static [&'static str] },
    Color,
    Bool,
    Text,
    Code,
    Stops,
    Image,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(untagged)]
pub enum Default {
    Number(f64),
    Color([f32; 4]),
    Text(&'static str),
    Bool(bool),
    Stops(&'static [Stop]),
}

impl Default {
    pub fn value(&self) -> Value {
        match self {
            Self::Number(value) => Value::Number(*value),
            Self::Color(value) => Value::Color(*value),
            Self::Text(value) => Value::Text((*value).to_owned()),
            Self::Bool(value) => Value::Bool(*value),
            Self::Stops(stops) => Value::Stops(stops.to_vec()),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ValueDef {
    pub name: &'static str,
    #[serde(flatten)]
    pub kind: ValueKind,
    pub default: Default,
}

#[derive(Serialize)]
pub struct NodeDef {
    pub kind: &'static str,
    pub category: Category,
    pub doc: &'static str,
    pub inputs: &'static [&'static str],
    pub values: &'static [ValueDef],
    #[serde(skip)]
    pub run: fn(&Run) -> Picture,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unmade {
    Later,
    Failed(String),
}

impl From<String> for Unmade {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<AssetError> for Unmade {
    fn from(error: AssetError) -> Self {
        match error {
            AssetError::StillMaking => Self::Later,
            error => Self::Failed(error.to_string()),
        }
    }
}

#[derive(Clone)]
pub struct Shading {
    pub key: u64,
    pub code: String,
    pub width: u32,
    pub height: u32,
    pub inputs: [Option<Arc<Picture>>; 4],
    pub params: [f32; 4],
}

pub type Awaited<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + 'a>>;

pub trait ShaderRunner: Send + Sync {
    fn run(&self, shading: Shading) -> Result<Picture, Unmade>;

    fn run_surface<'a>(
        &'a self,
        _code: &'a str,
        _points: &'a [SurfacePoint],
        _params: &'a [[f32; 4]],
    ) -> Awaited<'a, Result<Vec<SurfaceResult>, String>> {
        Box::pin(std::future::ready(Err(
            "surface shaders cannot run here".into()
        )))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfacePoint {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub object_position: [f32; 3],
    pub object_normal: [f32; 3],
    pub uv: [f32; 2],
    pub base: SurfaceResult,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceResult {
    pub color: [f32; 4],
    pub normal: [f32; 3],
    pub roughness: f32,
    pub metallic: f32,
    pub emission: f32,
    pub occlusion: f32,
}

pub struct Run<'a> {
    pub width: u32,
    pub height: u32,
    pub seed: u32,
    pub values: &'a std::collections::BTreeMap<&'static str, Value>,
    pub inputs: Vec<Option<Arc<Picture>>>,
    pub key: u64,
    pub load: &'a (dyn Fn(&str) -> Result<Picture, Unmade> + Sync),
    pub shader: Option<&'a dyn ShaderRunner>,
    pub issue: Mutex<Option<String>>,
    pub later: AtomicBool,
}

impl Run<'_> {
    pub fn number(&self, name: &str) -> f32 {
        self.values.get(name).and_then(Value::number).unwrap_or(0.0) as f32
    }

    pub fn whole(&self, name: &str) -> i32 {
        self.number(name).round() as i32
    }

    pub fn flag(&self, name: &str) -> bool {
        self.number(name) != 0.0
    }

    pub fn color(&self, name: &str) -> Vec4 {
        match self.values.get(name) {
            Some(Value::Color(color)) => Vec4::from_array(*color),
            Some(Value::Number(value)) => {
                Vec4::new(*value as f32, *value as f32, *value as f32, 1.0)
            }
            _ => Vec4::ONE,
        }
    }

    pub fn text(&self, name: &str) -> &str {
        match self.values.get(name) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    pub fn stops(&self, name: &str) -> Vec<Stop> {
        match self.values.get(name) {
            Some(Value::Stops(stops)) if !stops.is_empty() => {
                let mut stops = stops.clone();
                stops.sort_by(|a, b| a.at.total_cmp(&b.at));
                stops
            }
            _ => vec![
                Stop {
                    at: 0.0,
                    color: [0.0, 0.0, 0.0, 1.0],
                },
                Stop {
                    at: 1.0,
                    color: [1.0; 4],
                },
            ],
        }
    }

    pub fn input(&self, index: usize) -> Option<&Picture> {
        self.inputs.get(index).and_then(|input| input.as_deref())
    }

    pub fn texel(&self, index: usize, x: u32, y: u32, missing: Vec4) -> Vec4 {
        self.input(index).map_or(missing, |picture| {
            picture.texels[(y * picture.width + x) as usize]
        })
    }

    pub fn node_seed(&self) -> u32 {
        self.seed
            .wrapping_add((self.number("seed") as i64 as u32).wrapping_mul(0x9e37_79b9))
    }

    pub fn warn(&self, message: impl Into<String>) {
        if let Ok(mut issue) = self.issue.lock() {
            *issue = Some(message.into());
        }
    }

    fn ask_again(&self) -> Picture {
        self.later.store(true, Ordering::Relaxed);
        Picture::filled(1, 1, GREY)
    }

    fn make(&self, make: impl Fn(Vec2, u32, u32) -> Vec4 + Sync) -> Picture {
        Picture::from_fn(self.width, self.height, make)
    }
}

const GREY: Vec4 = Vec4::new(0.0, 0.0, 0.0, 1.0);
const BLACK_TO_WHITE: &[Stop] = &[
    Stop {
        at: 0.0,
        color: [0.0, 0.0, 0.0, 1.0],
    },
    Stop {
        at: 1.0,
        color: [1.0, 1.0, 1.0, 1.0],
    },
];

const fn number(name: &'static str, min: f64, max: f64, default: f64) -> ValueDef {
    ValueDef {
        name,
        kind: ValueKind::Number { min, max },
        default: Default::Number(default),
    }
}

const fn whole(name: &'static str, min: f64, max: f64, default: f64) -> ValueDef {
    ValueDef {
        name,
        kind: ValueKind::Whole { min, max },
        default: Default::Number(default),
    }
}

const fn choice(
    name: &'static str,
    options: &'static [&'static str],
    default: &'static str,
) -> ValueDef {
    ValueDef {
        name,
        kind: ValueKind::Choice { options },
        default: Default::Text(default),
    }
}

const fn color(name: &'static str, default: [f32; 4]) -> ValueDef {
    ValueDef {
        name,
        kind: ValueKind::Color,
        default: Default::Color(default),
    }
}

const SEED: ValueDef = whole("seed", 0.0, 9999.0, 0.0);

fn grey(value: f32) -> Vec4 {
    Vec4::new(value, value, value, 1.0)
}

pub static NODES: &[NodeDef] = &[
    NodeDef {
        kind: "Color",
        category: Category::Generate,
        doc: "One colour everywhere.",
        inputs: &[],
        values: &[color("color", [0.5, 0.5, 0.5, 1.0])],
        run: |run| Picture::filled(run.width, run.height, run.color("color")),
    },
    NodeDef {
        kind: "Noise",
        category: Category::Generate,
        doc: "Cloudy fractal noise, grey 0–1; tiles.",
        inputs: &[],
        values: &[
            whole("scale", 1.0, 256.0, 4.0),
            whole("octaves", 1.0, 12.0, 5.0),
            number("roughness", 0.0, 1.0, 0.5),
            SEED,
        ],
        run: |run| {
            let (scale, octaves, roughness, seed) = (
                run.whole("scale"),
                run.whole("octaves") as u32,
                run.number("roughness"),
                run.node_seed(),
            );
            run.make(|uv, _, _| grey(fractal_noise(uv, scale, octaves, roughness, seed)))
        },
    },
    NodeDef {
        kind: "Cells",
        category: Category::Generate,
        doc: "Cellular (Voronoi) noise: distance to the nearest point, the edges between cells, or a random value a cell; tiles.",
        inputs: &[],
        values: &[
            whole("scale", 1.0, 256.0, 8.0),
            number("jitter", 0.0, 1.0, 1.0),
            choice("mode", &["Distance", "Edges", "Random"], "Distance"),
            SEED,
        ],
        run: |run| {
            let (scale, jitter, seed, mode) = (
                run.whole("scale"),
                run.number("jitter"),
                run.node_seed(),
                run.text("mode"),
            );
            run.make(|uv, _, _| {
                let (first, second, id) = cells(uv, scale, jitter, seed);
                grey(match mode {
                    "Edges" => ((second - first) * 2.0).clamp(0.0, 1.0),
                    "Random" => id,
                    _ => first.clamp(0.0, 1.0),
                })
            })
        },
    },
    NodeDef {
        kind: "Gradient",
        category: Category::Generate,
        doc: "A ramp 0–1: along a direction, out from the middle, or around it.",
        inputs: &[],
        values: &[
            choice("shape", &["Linear", "Radial", "Angular"], "Linear"),
            number("angle", -180.0, 180.0, 0.0),
            whole("repeat", 1.0, 64.0, 1.0),
        ],
        run: |run| {
            let (shape, angle, repeat) = (
                run.text("shape"),
                run.number("angle").to_radians(),
                run.number("repeat").max(1.0),
            );
            let direction = Vec2::new(angle.cos(), angle.sin());
            run.make(|uv, _, _| {
                let centred = uv - Vec2::splat(0.5);
                let t = match shape {
                    "Radial" => centred.length() * 2.0,
                    "Angular" => centred.y.atan2(centred.x) / std::f32::consts::TAU + 0.5,
                    _ => centred.dot(direction) + 0.5,
                };
                grey(if repeat > 1.0 {
                    (t * repeat).fract()
                } else {
                    t.clamp(0.0, 1.0)
                })
            })
        },
    },
    NodeDef {
        kind: "Checker",
        category: Category::Generate,
        doc: "Black and white squares, `count` a side.",
        inputs: &[],
        values: &[whole("count", 1.0, 256.0, 8.0)],
        run: |run| {
            let count = run.number("count").max(1.0);
            run.make(|uv, _, _| {
                let cell = (uv * count).floor();
                grey(((cell.x + cell.y) as i64 & 1) as f32)
            })
        },
    },
    NodeDef {
        kind: "Bricks",
        category: Category::Generate,
        doc: "Bricks (white, each a little different) in mortar (black), alternate rows offset; tiles.",
        inputs: &[],
        values: &[
            whole("columns", 1.0, 64.0, 4.0),
            whole("rows", 1.0, 128.0, 8.0),
            number("mortar", 0.0, 0.5, 0.06),
            number("offset", 0.0, 1.0, 0.5),
            number("bevel", 0.0, 0.5, 0.05),
            number("variation", 0.0, 1.0, 0.2),
            SEED,
        ],
        run: |run| {
            let (columns, rows) = (run.number("columns").max(1.0), run.number("rows").max(1.0));
            let (mortar, offset, bevel, variation, seed) = (
                run.number("mortar"),
                run.number("offset"),
                run.number("bevel"),
                run.number("variation"),
                run.node_seed(),
            );
            run.make(|uv, _, _| {
                let row = (uv.y * rows).floor();
                let shift = if row as i64 % 2 == 1 { offset } else { 0.0 };
                let x = uv.x * columns + shift;
                let column = x.floor();
                let local = Vec2::new(x.fract(), (uv.y * rows).fract());
                let aspect = rows / columns;
                let edge = (local.x.min(1.0 - local.x) / aspect).min(local.y.min(1.0 - local.y));
                let inside = ((edge - mortar * 0.5) / bevel.max(1.0e-4)).clamp(0.0, 1.0);
                let id = random(column.rem_euclid(columns) as i32, row as i32, seed);
                grey(inside * (1.0 - variation * id))
            })
        },
    },
    NodeDef {
        kind: "Shape",
        category: Category::Generate,
        doc: "A circle, square, ring or diamond, `repeat` times a side.",
        inputs: &[],
        values: &[
            choice("shape", &["Circle", "Square", "Ring", "Diamond"], "Circle"),
            number("size", 0.0, 1.0, 0.6),
            number("softness", 0.0, 1.0, 0.05),
            whole("repeat", 1.0, 64.0, 1.0),
        ],
        run: |run| {
            let (shape, size, softness, repeat) = (
                run.text("shape"),
                run.number("size"),
                run.number("softness"),
                run.number("repeat").max(1.0),
            );
            run.make(|uv, _, _| {
                let p = ((uv * repeat).fract() - Vec2::splat(0.5)) * 2.0;
                let distance = match shape {
                    "Square" => p.abs().max_element(),
                    "Diamond" => p.abs().element_sum(),
                    "Ring" => (p.length() - size * 0.8).abs() + size * 0.8,
                    _ => p.length(),
                };
                let edge = size.max(1.0e-4);
                let soft = softness.max(1.0e-4) * edge;
                grey(((edge - distance) / soft).clamp(0.0, 1.0))
            })
        },
    },
    NodeDef {
        kind: "Image",
        category: Category::Generate,
        doc: "A project image (or another graph's output), stretched to the graph's size.",
        inputs: &[],
        values: &[ValueDef {
            name: "image",
            kind: ValueKind::Image,
            default: Default::Text(""),
        }],
        run: |run| {
            let source = run.text("image").trim();
            if source.is_empty() {
                return Picture::filled(run.width, run.height, GREY);
            }
            match (run.load)(source) {
                Ok(picture) => picture.resized(run.width, run.height),
                Err(Unmade::Later) => run.ask_again(),
                Err(Unmade::Failed(error)) => {
                    run.warn(error);
                    Picture::filled(run.width, run.height, Vec4::new(1.0, 0.0, 1.0, 1.0))
                }
            }
        },
    },
    NodeDef {
        kind: "Levels",
        category: Category::Adjust,
        doc: "Moves the dark and light points and the midtones (gamma).",
        inputs: &["input"],
        values: &[
            number("inLow", 0.0, 1.0, 0.0),
            number("inHigh", 0.0, 1.0, 1.0),
            number("gamma", 0.05, 10.0, 1.0),
            number("outLow", 0.0, 1.0, 0.0),
            number("outHigh", 0.0, 1.0, 1.0),
        ],
        run: |run| {
            let (in_low, in_high, gamma) = (
                run.number("inLow"),
                run.number("inHigh"),
                run.number("gamma").max(0.01),
            );
            let (out_low, out_high) = (run.number("outLow"), run.number("outHigh"));
            let span = match in_high - in_low {
                span if span.abs() < 1.0e-5 => 1.0e-5,
                span => span,
            };
            run.make(|_, x, y| {
                let texel = run.texel(0, x, y, GREY);
                let level = |v: f32| {
                    let t = ((v - in_low) / span).clamp(0.0, 1.0).powf(1.0 / gamma);
                    out_low + (out_high - out_low) * t
                };
                Vec4::new(level(texel.x), level(texel.y), level(texel.z), texel.w)
            })
        },
    },
    NodeDef {
        kind: "Invert",
        category: Category::Adjust,
        doc: "One minus each colour channel.",
        inputs: &["input"],
        values: &[],
        run: |run| {
            run.make(|_, x, y| {
                let texel = run.texel(0, x, y, GREY);
                Vec4::new(1.0 - texel.x, 1.0 - texel.y, 1.0 - texel.z, texel.w)
            })
        },
    },
    NodeDef {
        kind: "Grayscale",
        category: Category::Adjust,
        doc: "Its brightness as grey.",
        inputs: &["input"],
        values: &[],
        run: |run| {
            run.make(|_, x, y| {
                let texel = run.texel(0, x, y, GREY);
                let value = luminance(texel);
                Vec4::new(value, value, value, texel.w)
            })
        },
    },
    NodeDef {
        kind: "HSV",
        category: Category::Adjust,
        doc: "Turns the hue (degrees) and scales saturation and value.",
        inputs: &["input"],
        values: &[
            number("hue", -180.0, 180.0, 0.0),
            number("saturation", 0.0, 4.0, 1.0),
            number("value", 0.0, 4.0, 1.0),
        ],
        run: |run| {
            let (hue, saturation, value) = (
                run.number("hue") / 360.0,
                run.number("saturation"),
                run.number("value"),
            );
            run.make(|_, x, y| {
                let texel = run.texel(0, x, y, GREY);
                let hsv = to_hsv(texel.xyz());
                let shifted = Vec3::new(
                    (hsv.x + hue).rem_euclid(1.0),
                    (hsv.y * saturation).clamp(0.0, 1.0),
                    hsv.z * value,
                );
                from_hsv(shifted).extend(texel.w)
            })
        },
    },
    NodeDef {
        kind: "Ramp",
        category: Category::Adjust,
        doc: "Colours its input's brightness from a ramp (a gradient map).",
        inputs: &["input"],
        values: &[ValueDef {
            name: "stops",
            kind: ValueKind::Stops,
            default: Default::Stops(BLACK_TO_WHITE),
        }],
        run: |run| {
            let stops = run.stops("stops");
            run.make(|uv, x, y| {
                let t = run
                    .input(0)
                    .map_or(uv.x, |_| luminance(run.texel(0, x, y, GREY)));
                ramp(&stops, t)
            })
        },
    },
    NodeDef {
        kind: "Threshold",
        category: Category::Adjust,
        doc: "White where brighter than `level`, black elsewhere, `softness` between.",
        inputs: &["input"],
        values: &[
            number("level", 0.0, 1.0, 0.5),
            number("softness", 0.0, 1.0, 0.02),
        ],
        run: |run| {
            let (level, softness) = (run.number("level"), run.number("softness").max(1.0e-4));
            run.make(|_, x, y| {
                let t = ((luminance(run.texel(0, x, y, GREY)) - level) / softness + 0.5)
                    .clamp(0.0, 1.0);
                grey(t * t * (3.0 - 2.0 * t))
            })
        },
    },
    NodeDef {
        kind: "Extract",
        category: Category::Adjust,
        doc: "One channel as grey.",
        inputs: &["input"],
        values: &[choice("channel", &["Red", "Green", "Blue", "Alpha"], "Red")],
        run: |run| {
            let channel = match run.text("channel") {
                "Green" => 1,
                "Blue" => 2,
                "Alpha" => 3,
                _ => 0,
            };
            run.make(|_, x, y| grey(run.texel(0, x, y, GREY)[channel]))
        },
    },
    NodeDef {
        kind: "Merge",
        category: Category::Combine,
        doc: "Four greys into one picture's red, green, blue and alpha (a packed mask).",
        inputs: &["red", "green", "blue", "alpha"],
        values: &[],
        run: |run| {
            run.make(|_, x, y| {
                let channel = |index: usize, missing: f32| {
                    run.input(index)
                        .map_or(missing, |_| luminance(run.texel(index, x, y, GREY)))
                };
                Vec4::new(
                    channel(0, 0.0),
                    channel(1, 0.0),
                    channel(2, 0.0),
                    channel(3, 1.0),
                )
            })
        },
    },
    NodeDef {
        kind: "Blend",
        category: Category::Combine,
        doc: "Lays `foreground` over `background` by a blend mode, as strong as `opacity` times the `mask`'s brightness.",
        inputs: &["background", "foreground", "mask"],
        values: &[
            choice(
                "mode",
                &[
                    "Mix",
                    "Add",
                    "Subtract",
                    "Multiply",
                    "Screen",
                    "Overlay",
                    "Lighten",
                    "Darken",
                    "Difference",
                ],
                "Mix",
            ),
            number("opacity", 0.0, 1.0, 1.0),
        ],
        run: |run| {
            let (mode, opacity) = (run.text("mode"), run.number("opacity"));
            run.make(|_, x, y| {
                let back = run.texel(0, x, y, GREY);
                let front = run.texel(1, x, y, GREY);
                let strength = opacity
                    * run
                        .input(2)
                        .map_or(1.0, |_| luminance(run.texel(2, x, y, GREY)));
                let (b, f) = (back.xyz(), front.xyz());
                let blended = match mode {
                    "Add" => b + f,
                    "Subtract" => b - f,
                    "Multiply" => b * f,
                    "Screen" => Vec3::ONE - (Vec3::ONE - b) * (Vec3::ONE - f),
                    "Overlay" => Vec3::select(
                        b.cmplt(Vec3::splat(0.5)),
                        2.0 * b * f,
                        Vec3::ONE - 2.0 * (Vec3::ONE - b) * (Vec3::ONE - f),
                    ),
                    "Lighten" => b.max(f),
                    "Darken" => b.min(f),
                    "Difference" => (b - f).abs(),
                    _ => f,
                };
                let alpha = if mode == "Mix" { front.w } else { back.w };
                back.lerp(
                    blended
                        .clamp(Vec3::ZERO, Vec3::splat(f32::MAX))
                        .extend(alpha),
                    strength.clamp(0.0, 1.0),
                )
            })
        },
    },
    NodeDef {
        kind: "Blur",
        category: Category::Filter,
        doc: "Softens it; `radius` is a share of its width. Wraps at the edges.",
        inputs: &["input"],
        values: &[number("radius", 0.0, 0.25, 0.01)],
        run: |run| {
            let Some(input) = run.input(0) else {
                return Picture::filled(run.width, run.height, GREY);
            };
            let radius = (run.number("radius") * run.width as f32).round() as i64;
            if radius < 1 {
                return input.clone();
            }
            let mut picture = input.clone();
            for _ in 0..3 {
                picture = box_blur(&picture, radius, true);
                picture = box_blur(&picture, radius, false);
            }
            picture
        },
    },
    NodeDef {
        kind: "Warp",
        category: Category::Filter,
        doc: "Pushes its input about by `by`'s red and green (0.5 is still), up to `intensity` of its width.",
        inputs: &["input", "by"],
        values: &[number("intensity", 0.0, 1.0, 0.05)],
        run: |run| {
            let intensity = run.number("intensity");
            let Some(input) = run.input(0) else {
                return Picture::filled(run.width, run.height, GREY);
            };
            run.make(|uv, x, y| {
                let by = run.texel(1, x, y, Vec4::splat(0.5));
                input.sample(uv + (by.xy() * 2.0 - Vec2::ONE) * intensity)
            })
        },
    },
    NodeDef {
        kind: "Transform",
        category: Category::Filter,
        doc: "Moves, turns and scales its input, repeating it.",
        inputs: &["input"],
        values: &[
            number("offsetX", -1.0, 1.0, 0.0),
            number("offsetY", -1.0, 1.0, 0.0),
            number("rotation", -180.0, 180.0, 0.0),
            number("scale", 0.01, 64.0, 1.0),
        ],
        run: |run| {
            let Some(input) = run.input(0) else {
                return Picture::filled(run.width, run.height, GREY);
            };
            let offset = Vec2::new(run.number("offsetX"), run.number("offsetY"));
            let (sin, cos) = (-run.number("rotation").to_radians()).sin_cos();
            let scale = run.number("scale").max(0.01);
            run.make(|uv, _, _| {
                let p = (uv - offset) - Vec2::splat(0.5);
                let turned = Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
                input.sample(turned * scale + Vec2::splat(0.5))
            })
        },
    },
    NodeDef {
        kind: "Normal",
        category: Category::Filter,
        doc: "A tangent-space normal map (green up) from a height map's brightness.",
        inputs: &["height"],
        values: &[number("strength", 0.0, 32.0, 2.0)],
        run: |run| {
            let Some(height) = run.input(0) else {
                return Picture::filled(run.width, run.height, Vec4::new(0.5, 0.5, 1.0, 1.0));
            };
            let strength = run.number("strength") * run.width as f32 / 256.0;
            run.make(|_, x, y| {
                let (x, y) = (i64::from(x), i64::from(y));
                let h = |dx: i64, dy: i64| luminance(height.at(x + dx, y + dy));
                let dx = (h(1, 0) - h(-1, 0)) * 0.5;
                let dy = (h(0, -1) - h(0, 1)) * 0.5;
                let normal = Vec3::new(-dx * strength, -dy * strength, 1.0).normalize();
                (normal * 0.5 + Vec3::splat(0.5)).extend(1.0)
            })
        },
    },
    NodeDef {
        kind: "Custom",
        category: Category::Custom,
        doc: "Your own WGSL: `fn shade(uv: vec2<f32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, p: vec4<f32>) -> vec4<f32>`, run on the GPU; p is (x, y, z, w).",
        inputs: &["a", "b", "c", "d"],
        values: &[
            ValueDef {
                name: "code",
                kind: ValueKind::Code,
                default: Default::Text(
                    "fn shade(uv: vec2<f32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, p: vec4<f32>) -> vec4<f32> {\n    return mix(a, b, p.x);\n}\n",
                ),
            },
            number("x", -1000.0, 1000.0, 0.5),
            number("y", -1000.0, 1000.0, 0.0),
            number("z", -1000.0, 1000.0, 0.0),
            number("w", -1000.0, 1000.0, 0.0),
        ],
        run: |run| {
            let passed = || {
                run.input(0)
                    .cloned()
                    .unwrap_or_else(|| Picture::filled(run.width, run.height, GREY))
            };
            let Some(shader) = run.shader else {
                run.warn("custom nodes run on a GPU, and there is none here: its first input passes through");
                return passed();
            };
            let shading = Shading {
                key: run.key,
                code: run.text("code").to_owned(),
                width: run.width,
                height: run.height,
                inputs: std::array::from_fn(|index| run.inputs.get(index).cloned().flatten()),
                params: ["x", "y", "z", "w"].map(|name| run.number(name)),
            };
            match shader.run(shading) {
                Ok(picture) => picture,
                Err(Unmade::Later) => run.ask_again(),
                Err(Unmade::Failed(error)) => {
                    run.warn(error);
                    passed()
                }
            }
        },
    },
    NodeDef {
        kind: "Output",
        category: Category::Output,
        doc: "A texture the graph makes, by name: `asset://Graph.texgraph#name`. Its use picks the compressed format it exports to.",
        inputs: &["input"],
        values: &[
            ValueDef {
                name: "name",
                kind: ValueKind::Text,
                default: Default::Text("BaseColor"),
            },
            choice("usage", &["Color", "Normal", "Data"], "Color"),
        ],
        run: |run| {
            run.input(0)
                .cloned()
                .unwrap_or_else(|| Picture::filled(run.width, run.height, GREY))
        },
    },
];

pub fn node_def(kind: &str) -> Option<&'static NodeDef> {
    NODES.iter().find(|def| def.kind == kind)
}

fn ramp(stops: &[Stop], t: f32) -> Vec4 {
    let t = t.clamp(0.0, 1.0);
    let first = stops[0];
    if t <= first.at {
        return Vec4::from_array(first.color);
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.at {
            let span = (b.at - a.at).max(1.0e-6);
            return Vec4::from_array(a.color).lerp(Vec4::from_array(b.color), (t - a.at) / span);
        }
    }
    Vec4::from_array(stops[stops.len() - 1].color)
}

fn box_blur(picture: &Picture, radius: i64, across: bool) -> Picture {
    let count = (radius * 2 + 1) as f32;
    Picture::from_fn(picture.width, picture.height, |_, x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        let mut sum = Vec4::ZERO;
        for offset in -radius..=radius {
            sum += if across {
                picture.at(x + offset, y)
            } else {
                picture.at(x, y + offset)
            };
        }
        sum / count
    })
}

fn to_hsv(rgb: Vec3) -> Vec3 {
    let (max, min) = (rgb.max_element(), rgb.min_element());
    let delta = max - min;
    let hue = if delta <= 1.0e-6 {
        0.0
    } else if max == rgb.x {
        ((rgb.y - rgb.z) / delta).rem_euclid(6.0) / 6.0
    } else if max == rgb.y {
        ((rgb.z - rgb.x) / delta + 2.0) / 6.0
    } else {
        ((rgb.x - rgb.y) / delta + 4.0) / 6.0
    };
    let saturation = if max <= 1.0e-6 { 0.0 } else { delta / max };
    Vec3::new(hue, saturation, max)
}

fn from_hsv(hsv: Vec3) -> Vec3 {
    let h = hsv.x * 6.0;
    let c = hsv.z * hsv.y;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = hsv.z - c;
    let rgb = match h as i32 {
        0 => Vec3::new(c, x, 0.0),
        1 => Vec3::new(x, c, 0.0),
        2 => Vec3::new(0.0, c, x),
        3 => Vec3::new(0.0, x, c),
        4 => Vec3::new(x, 0.0, c),
        _ => Vec3::new(c, 0.0, x),
    };
    rgb + Vec3::splat(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for rgb in [
            Vec3::new(0.8, 0.2, 0.1),
            Vec3::new(0.1, 0.7, 0.3),
            Vec3::new(0.2, 0.3, 0.9),
            Vec3::splat(0.5),
        ] {
            let back = from_hsv(to_hsv(rgb));
            assert!(back.distance(rgb) < 1e-5, "{rgb} → {back}");
        }
        assert!((to_hsv(Vec3::new(1.0, 0.0, 0.0)).x - 0.0).abs() < 1e-6);
        assert!(
            (to_hsv(Vec3::new(0.0, 0.0, 1.0)).x - 2.0 / 3.0).abs() < 1e-6,
            "blue is two thirds round"
        );
    }

    #[test]
    fn ramps_interpolate_between_stops() {
        let stops = [
            Stop {
                at: 0.0,
                color: [0.0, 0.0, 0.0, 1.0],
            },
            Stop {
                at: 0.5,
                color: [1.0, 0.0, 0.0, 1.0],
            },
            Stop {
                at: 1.0,
                color: [1.0, 1.0, 1.0, 1.0],
            },
        ];
        assert_eq!(ramp(&stops, 0.25), Vec4::new(0.5, 0.0, 0.0, 1.0));
        assert_eq!(ramp(&stops, 0.75), Vec4::new(1.0, 0.5, 0.5, 1.0));
        assert_eq!(ramp(&stops, 2.0), Vec4::ONE);
    }

    #[test]
    fn every_node_has_unique_kind_and_value_names() {
        let mut kinds = std::collections::HashSet::new();
        for def in NODES {
            assert!(kinds.insert(def.kind), "{} twice", def.kind);
            let mut names = std::collections::HashSet::new();
            for value in def.values {
                assert!(
                    names.insert(value.name),
                    "{}.{} twice",
                    def.kind,
                    value.name
                );
            }
        }
    }
}
