use asterune_platform::thread::JoinHandle;
use asterune_platform::time::Instant;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use asterune_runtime::instance::{ClassId, ComponentClass, InstanceArena, InstanceComponent};
use asterune_runtime::shaders::source_hash;

use crate::render::gui::types::GuiShaderCode;
use crate::render::materials::surface_shaders;
use crate::render::shaders::Wgsl;

pub(super) const COMMON_SOURCE: Wgsl = Wgsl::new(|| wgsl!("gui_common"));
pub(super) const PRELUDE_SOURCE: Wgsl = Wgsl::new(|| wgsl!("gui_effect"));

pub(super) const EFFECT_ROWS: usize = 12;

pub(super) const MAX_EFFECTS: usize = 4096;

const SHADE: &str = "a GuiShader defines fn shade(input: EffectInput) -> vec4<f32>";

pub(super) fn shaders_in(arena: &InstanceArena) -> Arc<[GuiShaderCode]> {
    type Seen = Vec<(u64, u64, Arc<[GuiShaderCode]>)>;
    static SEEN: Mutex<Seen> = Mutex::new(Vec::new());
    let key = arena.identity();
    let revision = arena.class_revision(ComponentClass::ShaderEffect);
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, _, shaders)) = seen
        .iter()
        .find(|(at, at_revision, _)| *at == key && *at_revision == revision)
    {
        return shaders.clone();
    }
    let shaders: Arc<[GuiShaderCode]> = arena
        .component_ids(ComponentClass::ShaderEffect)
        .iter()
        .filter_map(|&id| {
            let node = arena.get(id)?;
            match &node.component {
                InstanceComponent::ShaderSource(shader)
                    if node.class == ClassId::GuiShader && !shader.source.trim().is_empty() =>
                {
                    Some(code(&shader.source))
                }
                _ => None,
            }
        })
        .collect();
    seen.retain(|(at, ..)| *at != key);
    if seen.len() >= 8 {
        seen.remove(0);
    }
    seen.push((key, revision, shaders.clone()));
    shaders
}

static HELD_CLOCK: AtomicU32 = AtomicU32::new(u32::MAX);

pub(super) const CLOCK_PERIOD: f32 = 65536.0;

pub(crate) fn clock() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    match HELD_CLOCK.load(Ordering::Relaxed) {
        u32::MAX => {
            let seconds = START.get_or_init(Instant::now).elapsed().as_secs_f64();
            seconds.rem_euclid(f64::from(CLOCK_PERIOD)) as f32
        }
        held => f32::from_bits(held),
    }
}

pub(super) fn since(now: f32, start: f32) -> f32 {
    let since = now - start;
    if since < -CLOCK_PERIOD * 0.5 {
        since + CLOCK_PERIOD
    } else {
        since.max(0.0)
    }
}

pub fn set_gui_clock(seconds: Option<f32>) {
    let bits = seconds
        .filter(|seconds| seconds.is_finite())
        .map_or(u32::MAX, |seconds| {
            seconds.rem_euclid(CLOCK_PERIOD).to_bits()
        });
    HELD_CLOCK.store(bits, Ordering::Relaxed);
}

static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);

pub fn set_reduced_motion(reduced: bool) {
    REDUCED_MOTION.store(reduced, Ordering::Relaxed);
}

pub fn reduced_motion() -> bool {
    REDUCED_MOTION.load(Ordering::Relaxed)
}

pub(super) fn code(source: &str) -> GuiShaderCode {
    static INTERNED: Mutex<Option<HashMap<u64, Arc<str>>>> = Mutex::new(None);
    let hash = source_hash(source);
    let mut interned = INTERNED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let interned = interned.get_or_insert_with(HashMap::new);
    if interned.len() > 512 {
        interned.retain(|_, source| Arc::strong_count(source) > 1);
    }
    let source = interned
        .entry(hash)
        .or_insert_with(|| Arc::from(source))
        .clone();
    GuiShaderCode { hash, source }
}

fn prelude() -> String {
    format!("{}\n{}\n", &*COMMON_SOURCE, &*PRELUDE_SOURCE)
}

pub(super) fn module_source(source: &str) -> String {
    format!("{}{source}\n{}", prelude(), missing_rate(source))
}

const REDRAW_RATE: &str = "REDRAW_RATE";

/// The prelude reads the rate, so a shader that names none gets "every frame".
fn missing_rate(source: &str) -> &'static str {
    if surface_shaders::declared_names(source).contains(REDRAW_RATE) {
        ""
    } else {
        "const REDRAW_RATE: f32 = 0.0;\n"
    }
}

/// How many times a second `time()` moves on, 0 for every frame.
fn redraw_rate(source: &str) -> f32 {
    let code = source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""));
    code.filter_map(|line| line.split_once(REDRAW_RATE)?.1.split_once('='))
        .find_map(|(_, value)| value.split(';').next()?.trim().parse().ok())
        .filter(|rate: &f32| rate.is_finite() && *rate > 0.0)
        .unwrap_or(0.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Reads {
    pub(super) rate: f32,
    pub(super) time: bool,
    pub(super) elapsed: bool,
    pub(super) progress: bool,
    pub(super) behind: bool,
    pub(super) pointer: bool,
}

pub(super) fn reads(source: &str) -> Reads {
    let mut reads = Reads {
        rate: redraw_rate(source),
        ..Reads::default()
    };
    let mut previous = "";
    for word in source
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
    {
        if previous != "fn" {
            match word {
                "time" => reads.time = true,
                "elapsed" => reads.elapsed = true,
                "progress" => reads.progress = true,
                "sample_behind" | "sample_behind_blurred" => reads.behind = true,
                "pointer" => reads.pointer = true,
                _ => {}
            }
        }
        previous = word;
    }
    reads
}

pub(crate) fn validate(source: &str) -> Result<(), String> {
    surface_shaders::refuse_declarations(source, "a GuiShader")?;
    if !surface_shaders::declared_names(source).contains("shade") {
        return Err(SHADE.into());
    }
    let prelude = prelude();
    let full = module_source(source);
    let offset = prelude.lines().count();
    let module = naga::front::wgsl::parse_str(&full)
        .map_err(|error| explained(own_lines(&error.emit_to_string(&full), offset)))?;
    let shade = module
        .functions
        .iter()
        .find(|(_, function)| function.name.as_deref() == Some("shade"))
        .map(|(_, function)| function);
    let signature = shade.is_some_and(|shade| {
        let takes_input = shade.arguments.len() == 1
            && module.types[shade.arguments[0].ty].name.as_deref() == Some("EffectInput");
        let gives_colour = shade.result.as_ref().is_some_and(|result| {
            matches!(
                module.types[result.ty].inner,
                naga::TypeInner::Vector {
                    size: naga::VectorSize::Quad,
                    scalar: naga::Scalar::F32,
                }
            )
        });
        takes_input && gives_colour
    });
    if !signature {
        return Err(SHADE.into());
    }
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| explained(own_lines(&error.emit_to_string(&full), offset)))?;
    Ok(())
}

fn explained(message: String) -> String {
    if message.contains("prelude:") && !message.contains("shader:") {
        format!("{SHADE}, and names nothing the prelude has\n{message}")
    } else {
        message
    }
}

fn own_lines(message: &str, offset: usize) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("wgsl:") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 5..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        match after[..digits].parse::<usize>() {
            Ok(line) if line > offset => out.push_str(&format!("shader:{}", line - offset)),
            Ok(line) => out.push_str(&format!("prelude:{line}")),
            Err(_) => out.push_str("wgsl:"),
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

pub(super) struct EffectPipeline {
    pub(super) screen: wgpu::RenderPipeline,
    pub(super) layer: wgpu::RenderPipeline,
    pub(super) reads: Reads,
}

enum Slot {
    Building,
    Ready(Arc<EffectPipeline>),
    Failed,
}

pub(super) type Built = (u64, Option<EffectPipeline>);
pub(super) type Job = Box<dyn FnOnce() -> Option<EffectPipeline> + Send>;

const KEPT_SLOTS: usize = 256;

check_on_demand!(|gfx| {
    let source = asterune_runtime::instance::GUI_SHADER_TEMPLATE;
    let EffectPipelines { layout, format, .. } = &gfx.gui.effect_pipelines;
    let built = build(&gfx.device, layout, *format, source);
    let error = crate::render::shader_reports::compile_result(source).flatten();
    assert!(built.is_some(), "gui_effect_shader: {error:?}");
});

pub(super) struct EffectPipelines {
    layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    slots: HashMap<u64, (Slot, u64)>,
    frame: u64,
    jobs: Option<Sender<(u64, Job)>>,
    done: (Sender<Built>, Receiver<Built>),
    workers: Vec<JoinHandle<()>>,
    closing: Arc<AtomicBool>,
}

impl Drop for EffectPipelines {
    /// Waits for the shaders being built: their jobs hold the device, which
    /// must not be let go by a worker while the process exits.
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl EffectPipelines {
    pub(super) fn new(layout: wgpu::PipelineLayout, format: wgpu::TextureFormat) -> Self {
        Self {
            layout,
            format,
            slots: HashMap::new(),
            frame: 0,
            jobs: None,
            done: channel(),
            workers: Vec::new(),
            closing: Arc::default(),
        }
    }

    pub(super) fn next_frame(&mut self) {
        self.frame += 1;
    }

    pub(super) fn get(
        &mut self,
        device: &wgpu::Device,
        code: &GuiShaderCode,
    ) -> Option<Arc<EffectPipeline>> {
        if let Some((slot, asked)) = self.slots.get_mut(&code.hash) {
            *asked = self.frame;
            return match slot {
                Slot::Ready(pipeline) => Some(pipeline.clone()),
                Slot::Building | Slot::Failed => None,
            };
        }
        if self.slots.len() >= KEPT_SLOTS {
            let frame = self.frame;
            self.slots
                .retain(|_, (slot, asked)| matches!(slot, Slot::Building) || *asked + 1 >= frame);
        }
        let (device, layout, format) = (device.clone(), self.layout.clone(), self.format);
        let source = code.source.clone();
        let closing = self.closing.clone();
        let job: Job = Box::new(move || {
            if closing.load(Ordering::Relaxed) {
                return None;
            }
            let verdict = validate(&source);
            crate::render::shader_reports::report(&source, verdict.clone().err());
            verdict
                .ok()
                .and_then(|()| build(&device, &layout, format, &source))
        });
        let queued = self
            .jobs()
            .is_some_and(|jobs| jobs.send((code.hash, job)).is_ok());
        let slot = if queued { Slot::Building } else { Slot::Failed };
        self.slots.insert(code.hash, (slot, self.frame));
        None
    }

    fn jobs(&mut self) -> Option<&Sender<(u64, Job)>> {
        if self.jobs.is_none() {
            let (jobs, queue) = channel::<(u64, Job)>();
            let count = asterune_platform::thread::available_parallelism()
                .map_or(1, |cores| (cores.get() / 2).clamp(1, 4));
            let done = self.done.0.clone();
            self.workers =
                asterune_platform::thread::serve("gui-effect-compile", count, queue, move |job| {
                    done.send(compile(job)).is_ok()
                });
            if asterune_platform::HAS_THREADS && self.workers.is_empty() {
                return None;
            }
            self.jobs = Some(jobs);
        }
        self.jobs.as_ref()
    }

    fn settle(&mut self, (hash, built): Built) {
        let slot = match built {
            Some(pipeline) => Slot::Ready(Arc::new(pipeline)),
            None => Slot::Failed,
        };
        if let Some((held, _)) = self.slots.get_mut(&hash) {
            *held = slot;
        }
    }

    pub(super) fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok(built) = self.done.1.try_recv() {
            any = true;
            self.settle(built);
        }
        any
    }

    pub(super) fn building(&self) -> bool {
        self.slots
            .values()
            .any(|(slot, _)| matches!(slot, Slot::Building))
    }

    pub(crate) fn finish_building(&mut self) {
        while self.building() {
            match self.done.1.recv() {
                Ok(built) => self.settle(built),
                Err(_) => break,
            }
        }
    }
}

pub(super) fn compile((hash, job): (u64, Job)) -> Built {
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
        .ok()
        .flatten();
    (hash, built)
}

fn build(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    source: &str,
) -> Option<EffectPipeline> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(crate::render::builtin_shaders::for_browsers(
        wgpu::ShaderModuleDescriptor {
            label: Some("gui_effect_shader"),
            source: wgpu::ShaderSource::Wgsl(module_source(source).into()),
        },
    ));
    let make = |blend| {
        super::pipeline::gui_render_pipeline(
            device,
            layout,
            &module,
            ("vs_effect", "fs_effect"),
            format,
            Some(blend),
            "gui_effect_pipeline",
        )
    };
    let screen = make(wgpu::BlendState::ALPHA_BLENDING);
    let layer = make(super::pipeline::LAYER_BLENDING);
    if let Some(error) = crate::render::shader_reports::error_in(scope) {
        crate::render::shader_reports::report(source, Some(error.to_string()));
        return None;
    }
    Some(EffectPipeline {
        screen,
        layer,
        reads: reads(source),
    })
}
