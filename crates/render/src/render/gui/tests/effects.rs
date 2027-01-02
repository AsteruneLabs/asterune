use asterune_runtime::gui::{
    EffectTarget, GuiLayerComponent, GuiLayoutComponent, GuiLayoutKind, GuiObjectComponent,
    GuiObjectKind,
};
use asterune_runtime::instance::{
    ClassId, GUI_SHADER_TEMPLATE, InstanceArena, InstanceComponent, InstanceId,
    ShaderSourceComponent,
};
use asterune_runtime::reflection::UDimValue;

use crate::render::gui::effects::{CLOCK_PERIOD, Job, compile, reads, since, validate};
use crate::render::gui::expand::{render_gui_clocked_sequence, render_gui_window_sequence};
use crate::render::gui::render_gui_to_rgba;
use crate::render::gui::types::GuiRenderData;

const SIZE: (u32, u32) = (128, 64);
const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

pub(super) struct Scene {
    pub(super) arena: InstanceArena,
    screen: InstanceId,
}

impl Scene {
    pub(super) fn new() -> Self {
        let mut arena = InstanceArena::new();
        let ui = arena.allocate(ClassId::PlayerUI, "UI", InstanceComponent::None);
        let screen = arena.allocate(
            ClassId::ScreenGui,
            "ScreenGui",
            InstanceComponent::GuiLayer(GuiLayerComponent::default()),
        );
        arena.set_parent(screen, Some(ui)).unwrap();
        Self { arena, screen }
    }

    pub(super) fn frame(
        &mut self,
        parent: Option<InstanceId>,
        rect: [i32; 4],
        color: [f32; 3],
    ) -> InstanceId {
        let udim = |offset| UDimValue { scale: 0.0, offset };
        let mut frame = GuiObjectComponent::new(GuiObjectKind::Frame);
        frame.position = [udim(rect[0]), udim(rect[1])];
        frame.size = [udim(rect[2]), udim(rect[3])];
        frame.background_color = color;
        frame.border_size_pixel = 0;
        let id = self
            .arena
            .allocate(ClassId::Frame, "Frame", InstanceComponent::GuiObject(frame));
        self.arena
            .set_parent(id, Some(parent.unwrap_or(self.screen)))
            .unwrap();
        id
    }

    pub(super) fn shader(&mut self, source: &str) -> InstanceId {
        self.arena.allocate(
            ClassId::GuiShader,
            "Shader",
            InstanceComponent::ShaderSource(ShaderSourceComponent {
                source: source.to_owned(),
            }),
        )
    }

    pub(super) fn effect(
        &mut self,
        on: InstanceId,
        shader: Option<InstanceId>,
        target: EffectTarget,
        configure: impl FnOnce(&mut asterune_runtime::gui::GuiEffect),
    ) {
        let mut component = GuiLayoutComponent::new(GuiLayoutKind::Effect);
        component.effect.shader = shader;
        component.effect.target = target;
        configure(&mut component.effect);
        self.arena.add_gui_component(on, component).unwrap();
    }

    fn data(&self) -> GuiRenderData {
        GuiRenderData::from_arena(&self.arena, SIZE, (0.0, 0.0, 0.0, 0.0))
    }

    fn render(&self) -> Option<Vec<u8>> {
        render_gui_to_rgba(&self.data(), SIZE, GREY)
    }
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIZE.0 + x) * 4) as usize;
    rgba[at..at + 4].try_into().unwrap()
}

fn near(actual: [u8; 4], expected: [u8; 4]) -> bool {
    actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2)
}

const SOLID_GREEN: &str =
    "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(0.0, 1.0, 0.0, 1.0);\n}\n";

#[test]
fn template_validates() {
    validate(GUI_SHADER_TEMPLATE).unwrap();
}

#[test]
fn shader_without_shade_rejected() {
    let error = validate("fn other() -> f32 {\n    return 1.0;\n}\n").unwrap_err();
    assert!(error.contains("fn shade"), "{error}");
}

#[test]
fn shade_with_wrong_signature_rejected() {
    let error = validate(
        "fn shade(uv: vec2<f32>) -> vec4<f32> {\n    return vec4<f32>(uv, 0.0, 1.0);\n}\n",
    )
    .unwrap_err();
    assert!(error.contains("fn shade"), "{error}");
}

#[test]
fn shader_bindings_rejected() {
    let source = format!("@group(0) @binding(0) var<uniform> mine: vec4<f32>;\n{SOLID_GREEN}");
    assert!(validate(&source).is_err());
}

#[test]
fn errors_name_shader_lines() {
    let error = validate(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(nope, 0.0, 0.0, 1.0);\n}\n",
    )
    .unwrap_err();
    assert!(error.contains("shader:2"), "{error}");
    assert!(!error.contains("wgsl:"), "{error}");
}

#[test]
fn reads_follow_called_functions() {
    let template = reads(GUI_SHADER_TEMPLATE);
    assert_eq!(template, Default::default());
    let moving =
        reads("fn shade(input: EffectInput) -> vec4<f32> { return vec4<f32>(fract(time())); }");
    assert!(moving.time && !moving.elapsed && !moving.progress);
    let once = reads("fn shade(input: EffectInput) -> vec4<f32> { return vec4<f32>(progress()); }");
    assert!(once.progress && !once.time && !once.elapsed);
    let glass = reads(
        "fn shade(input: EffectInput) -> vec4<f32> { return sample_behind_blurred(input.screen_uv); }",
    );
    assert!(glass.behind);
    let follow = reads(
        "fn shade(input: EffectInput) -> vec4<f32> { return vec4<f32>(length(input.pointer)); }",
    );
    assert!(follow.pointer);
}

#[test]
fn fill_effect_marks_fill() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(SOLID_GREEN);
    scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    let data = scene.data();
    assert_eq!(data.effects.len(), 1);
    assert_eq!(data.effects[0].element, frame);
    assert_eq!(data.effects[0].rect, [8.0, 8.0, 40.0, 30.0]);
    let marked: Vec<_> = data
        .quads
        .iter()
        .filter(|quad| quad.effect.is_some())
        .collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].rect, [8.0, 8.0, 40.0, 30.0]);
}

#[test]
fn missing_shader_falls_back_to_plain_draw() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    scene.effect(frame, None, EffectTarget::Fill, |_| {});
    let empty = scene.shader("");
    let other = scene.frame(None, [50, 8, 20, 20], [1.0, 0.0, 0.0]);
    scene.effect(other, Some(empty), EffectTarget::Fill, |_| {});
    let data = scene.data();
    assert!(data.effects.is_empty());
    assert!(data.quads.iter().all(|quad| quad.effect.is_none()));
}

#[test]
fn transparent_fill_keeps_effect_quad() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    scene
        .arena
        .edit_gui(frame, |gui| gui.background_transparency = 1.0);
    let shader = scene.shader(SOLID_GREEN);
    scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    let data = scene.data();
    assert!(data.quads.iter().any(|quad| quad.effect == Some(0)));
}

#[test]
fn layer_span_holds_descendants_only() {
    let mut scene = Scene::new();
    let before = scene.frame(None, [0, 0, 4, 4], [0.1, 0.0, 0.0]);
    let parent = scene.frame(None, [8, 8, 40, 30], [0.2, 0.0, 0.0]);
    scene.frame(Some(parent), [2, 2, 8, 8], [0.3, 0.0, 0.0]);
    scene.frame(Some(parent), [12, 2, 8, 8], [0.4, 0.0, 0.0]);
    let after = scene.frame(None, [60, 0, 4, 4], [0.5, 0.0, 0.0]);
    let shader = scene.shader(GUI_SHADER_TEMPLATE);
    scene.effect(parent, Some(shader), EffectTarget::Layer, |_| {});
    let data = scene.data();
    let span = data.effects[0].layer.expect("a layer span");
    let red = |range: std::ops::Range<u32>| -> Vec<f32> {
        data.quads[range.start as usize..range.end as usize]
            .iter()
            .map(|quad| (quad.color[0] * 10.0).round() / 10.0)
            .collect()
    };
    assert_eq!(red(span.start.0..span.end.0), vec![0.2, 0.3, 0.4]);
    assert_eq!(red(0..span.start.0), vec![0.1]);
    assert_eq!(red(span.end.0..data.quads.len() as u32), vec![0.5]);
    let _ = (before, after);
}

#[test]
fn fill_effect_paints_box() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(SOLID_GREEN);
    scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(near(pixel(&rgba, 28, 22), [0, 255, 0, 255]));
    assert!(near(pixel(&rgba, 70, 50), [128, 128, 128, 255]));
}

#[test]
fn unused_shader_prebuilt() {
    let mut scene = Scene::new();
    scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let source = "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(0.25, 0.5, 0.75, 1.0);\n}\n";
    scene.shader(source);
    assert_eq!(crate::render::shader_reports::compile_result(source), None);
    if scene.render().is_none() {
        return;
    }
    assert_eq!(
        crate::render::shader_reports::compile_result(source),
        Some(None)
    );
}

#[test]
fn effect_off_screen_is_skipped() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let below = scene.frame(None, [8, 90, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(SOLID_GREEN);
    scene.effect(below, Some(shader), EffectTarget::Fill, |_| {});
    scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(near(pixel(&rgba, 28, 22), [0, 255, 0, 255]));
    assert!(near(pixel(&rgba, 28, 60), [128, 128, 128, 255]));
}

#[test]
fn overflow_widens_draw_area() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [20, 20, 30, 20], [1.0, 0.0, 0.0]);
    let shader = scene.shader(SOLID_GREEN);
    scene.effect(frame, Some(shader), EffectTarget::Fill, |effect| {
        effect.overflow = 8.0;
    });
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(near(pixel(&rgba, 15, 30), [0, 255, 0, 255]));
    assert!(near(pixel(&rgba, 8, 30), [128, 128, 128, 255]));
}

#[test]
fn effect_fields_reach_shader() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(params.color2.r, params.intensity, params.progress, 1.0);\n}\n",
    );
    scene.effect(frame, Some(shader), EffectTarget::Fill, |effect| {
        effect.color2 = [0.2, 0.0, 0.0];
        effect.intensity = 0.6;
        effect.progress = 1.0;
    });
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(
        near(pixel(&rgba, 28, 22), [51, 153, 255, 255]),
        "{:?}",
        pixel(&rgba, 28, 22)
    );
}

#[test]
fn layer_effect_redraws_children() {
    let mut scene = Scene::new();
    let parent = scene.frame(None, [8, 8, 60, 40], [0.0, 0.0, 0.0]);
    scene
        .arena
        .edit_gui(parent, |gui| gui.background_transparency = 1.0);
    scene.frame(Some(parent), [10, 10, 20, 20], [1.0, 1.0, 1.0]);
    let shader = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(vec3<f32>(1.0) - input.base.rgb, input.base.a);\n}\n",
    );
    scene.effect(parent, Some(shader), EffectTarget::Layer, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(
        near(pixel(&rgba, 28, 28), [0, 0, 0, 255]),
        "{:?}",
        pixel(&rgba, 28, 28)
    );
    assert!(near(pixel(&rgba, 60, 40), [128, 128, 128, 255]));
}

#[test]
fn effect_clock_per_shader() {
    let progress = |name: &str| {
        format!(
            "// {name}\nfn shade(input: EffectInput) -> vec4<f32> {{\n    return vec4<f32>(progress(), 0.0, 0.0, 1.0);\n}}\n"
        )
    };
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [0.0, 0.0, 0.0]);
    let first = scene.shader(&progress("first"));
    let second = scene.shader(&progress("second"));
    scene.effect(frame, Some(first), EffectTarget::Fill, |effect| {
        effect.duration = 10.0
    });
    let before = scene.data();
    scene
        .arena
        .edit_gui_component(frame, GuiLayoutKind::Effect, |component| {
            component.effect.shader = Some(second)
        });
    let after = scene.data();
    let Some((frames, ..)) = crate::render::gui::expand::render_gui_clocked_sequence(
        &[(100.0, before.clone()), (105.0, before), (105.0, after)],
        SIZE,
        GREY,
    ) else {
        return;
    };
    let red = |rgba: &[u8]| pixel(rgba, 28, 22)[0];
    assert!(
        (120..=135).contains(&red(&frames[1])),
        "halfway: {}",
        red(&frames[1])
    );
    assert!(
        red(&frames[2]) < 8,
        "the new shader starts at 0: {}",
        red(&frames[2])
    );
}

#[test]
fn all_layers_render() {
    let mut scene = Scene::new();
    let invert = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(vec3<f32>(1.0) - input.base.rgb, input.base.a);\n}\n",
    );
    for index in 0..40 {
        let cell = scene.frame(
            None,
            [(index % 10) * 12, (index / 10) * 12, 10, 10],
            [1.0, 1.0, 1.0],
        );
        scene.effect(cell, Some(invert), EffectTarget::Layer, |_| {});
    }
    let Some(rgba) = scene.render() else {
        return;
    };
    for (x, y) in [(5, 5), (113, 41)] {
        assert!(
            near(pixel(&rgba, x, y), [0, 0, 0, 255]),
            "{x},{y}: {:?}",
            pixel(&rgba, x, y)
        );
    }
}

#[test]
fn behind_reads_content_below() {
    let mut scene = Scene::new();
    scene.frame(None, [0, 0, 48, 64], [1.0, 0.0, 0.0]);
    scene.frame(None, [48, 0, 48, 64], [0.0, 0.0, 1.0]);
    let glass = scene.frame(None, [24, 16, 48, 32], [1.0, 1.0, 1.0]);
    let shader = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_behind(input.screen_uv);\n}\n",
    );
    scene.effect(glass, Some(shader), EffectTarget::Fill, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(
        near(pixel(&rgba, 30, 30), [255, 0, 0, 255]),
        "{:?}",
        pixel(&rgba, 30, 30)
    );
    assert!(
        near(pixel(&rgba, 66, 30), [0, 0, 255, 255]),
        "{:?}",
        pixel(&rgba, 66, 30)
    );
}

#[test]
fn behind_in_layer_reads_layer_content() {
    let mut scene = Scene::new();
    let panel = scene.frame(None, [8, 8, 80, 48], [1.0, 0.0, 0.0]);
    let glass = scene.frame(Some(panel), [10, 10, 40, 20], [1.0, 1.0, 1.0]);
    let behind = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_behind(input.screen_uv);\n}\n",
    );
    let unchanged =
        scene.shader("fn shade(input: EffectInput) -> vec4<f32> {\n    return input.base;\n}\n");
    scene.effect(glass, Some(behind), EffectTarget::Fill, |_| {});
    scene.effect(panel, Some(unchanged), EffectTarget::Layer, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    assert!(
        near(pixel(&rgba, 30, 28), [255, 0, 0, 255]),
        "{:?}",
        pixel(&rgba, 30, 28)
    );
}

#[test]
fn behind_in_layer_keeps_translucent_content() {
    let mut scene = Scene::new();
    let panel = scene.frame(None, [8, 8, 80, 48], [0.0, 0.0, 0.0]);
    let veil = scene.frame(Some(panel), [10, 10, 60, 30], [1.0, 1.0, 1.0]);
    let glass = scene.frame(Some(panel), [20, 14, 30, 20], [1.0, 1.0, 1.0]);
    for (id, transparency) in [(panel, 1.0), (veil, 0.5)] {
        if let Some(InstanceComponent::GuiObject(gui)) =
            scene.arena.get_mut(id).map(|node| &mut node.component)
        {
            gui.background_transparency = transparency;
        }
    }
    let behind = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_behind(input.screen_uv);\n}\n",
    );
    let unchanged =
        scene.shader("fn shade(input: EffectInput) -> vec4<f32> {\n    return input.base;\n}\n");
    scene.effect(glass, Some(behind), EffectTarget::Fill, |_| {});
    scene.effect(panel, Some(unchanged), EffectTarget::Layer, |_| {});
    let Some(rgba) = scene.render() else {
        return;
    };
    let [red, ..] = pixel(&rgba, 34, 24);
    assert!(red.abs_diff(191) <= 4, "{:?}", pixel(&rgba, 34, 24));
}

#[test]
fn text_effect_captures_once() {
    let mut scene = Scene::new();
    let mut label = GuiObjectComponent::new(GuiObjectKind::TextLabel);
    label.position = [UDimValue {
        scale: 0.0,
        offset: 4,
    }; 2];
    label.size = [
        UDimValue {
            scale: 0.0,
            offset: 120,
        },
        UDimValue {
            scale: 0.0,
            offset: 40,
        },
    ];
    label.background_transparency = 1.0;
    label.border_size_pixel = 0;
    label.text.as_mut().unwrap().text = "Glass".to_owned();
    let id = scene.arena.allocate(
        ClassId::TextLabel,
        "Label",
        InstanceComponent::GuiObject(label),
    );
    scene.arena.set_parent(id, Some(scene.screen)).unwrap();
    let behind = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_behind_blurred(input.screen_uv);\n}\n",
    );
    scene.effect(id, Some(behind), EffectTarget::Text, |_| {});
    let Some(batches) = prepared_batches(&scene.data()) else {
        return;
    };
    let drawn_by_effect: u32 = batches
        .iter()
        .filter(|batch| batch.pipeline > 0)
        .map(|batch| batch.instance_count)
        .sum();
    assert_eq!(drawn_by_effect, 5, "a glyph each");
    let captures = batches.iter().filter(|batch| batch.backdrop > 0).count();
    assert_eq!(captures, 1);
}

#[test]
fn effect_recaptures_after_another_capture() {
    let mut scene = Scene::new();
    let lens = scene.frame(None, [8, 8, 30, 20], [1.0, 1.0, 1.0]);
    let frosted = scene.frame(None, [50, 8, 30, 20], [1.0, 1.0, 1.0]);
    scene
        .arena
        .add_gui_component(frosted, GuiLayoutComponent::new(GuiLayoutKind::Backdrop))
        .unwrap();
    let behind = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return sample_behind(input.screen_uv);\n}\n",
    );
    scene.effect(lens, Some(behind), EffectTarget::Fill, |_| {});
    let mut data = scene.data();
    let mut quads = data.quads.to_vec();
    let lens_quad = *quads.iter().find(|quad| quad.effect.is_some()).unwrap();
    quads.push(lens_quad);
    data.quads = quads.into();
    let Some(batches) = prepared_batches(&data) else {
        return;
    };
    let captures = batches.iter().filter(|batch| batch.backdrop > 0).count();
    assert_eq!(captures, 3, "the lens, the backdrop, the lens again");
}

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        apply_limit_buckets: false,
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        experimental_features: Default::default(),
        trace: wgpu::Trace::Off,
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .ok()
}

fn prepared_batches(data: &GuiRenderData) -> Option<Vec<crate::render::gui::pipeline::GuiBatch>> {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let (device, queue) = device()?;
    let mut gui = crate::render::gui::pipeline::GuiPipeline::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
    )
    .ok()?;
    gui.prepare(&device, &queue, SIZE, data, &[], &[]).ok()?;
    gui.finish_effects();
    gui.prepare(&device, &queue, SIZE, data, &[], &[]).ok()?;
    Some(gui.prepared.batches.clone())
}

#[test]
fn gui_pipeline_drop_joins_device_workers() {
    let _lease = crate::render::gpu_lease::GpuLease::acquire();
    let Some((device, queue)) = device() else {
        eprintln!("skipping GUI pipeline test: no compatible GPU adapter");
        return;
    };
    let released = crate::render::tests::released_with(&device);
    let mut scene = Scene::new();
    for shade in 0..8 {
        let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
        let shader = scene.shader(&format!(
            "fn shade(input: EffectInput) -> vec4<f32> {{\n    return vec4<f32>({shade}.0 / 8.0);\n}}\n"
        ));
        scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    }
    let data = scene.data();
    let mut gui = crate::render::gui::pipeline::GuiPipeline::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
    )
    .expect("a GUI pipeline");
    gui.prepare(&device, &queue, SIZE, &data, &[], &[])
        .expect("prepared");
    drop((device, queue));
    drop(gui);
    assert_eq!(
        released.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
}

#[test]
fn panicking_compile_reports_failure() {
    let broken: Job = Box::new(|| panic!("compiler bug"));
    let (hash, built) = compile((7, broken));
    assert_eq!((hash, built.is_none()), (7, true));
}

#[test]
fn since_spans_clock_wrap() {
    assert_eq!(since(10.0, CLOCK_PERIOD - 5.0), 15.0);
    assert_eq!(since(12.5, 10.0), 2.5);
    assert_eq!(since(3.0, 5.0), 0.0, "a held clock set back");
}

#[test]
fn reduced_motion_ends_timelines() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(progress(), 0.0, 0.0, 1.0);\n}\n",
    );
    scene.effect(frame, Some(shader), EffectTarget::Fill, |effect| {
        effect.duration = 1000.0;
    });
    let Some(moving) = scene.render() else {
        return;
    };
    let lease = crate::render::gpu_lease::GpuLease::acquire();
    crate::render::gui::set_reduced_motion(true);
    let still = scene.render();
    crate::render::gui::set_reduced_motion(false);
    drop(lease);
    assert!(pixel(&moving, 28, 22)[0] < 8);
    assert!(near(pixel(&still.unwrap(), 28, 22), [255, 0, 0, 255]));
}

const CATALOGUE: &str = include_str!("../../../../../../engine/assets/scripts/ui/Effects.astra");
const SETUP: &str =
    include_str!("../../../../../../engine/assets/studio/home/HomeSetupEffects.astra");

const HOME_ART: &str = include_str!("../../../../../../engine/assets/studio/home/HomeArt.astra");

fn long_string(text: &str) -> Option<(String, &str)> {
    let (_, rest) = text.split_once("[==[")?;
    let (body, after) = rest.split_once("]==]")?;
    Some((body.trim_start_matches('\n').to_owned(), after))
}

fn composed(entry: &str, snippets: &[(String, String)]) -> Option<String> {
    let (_, mut rest) = entry.split_once("source = ")?;
    let mut source = String::new();
    loop {
        rest = rest.trim_start();
        if rest.starts_with("[==[") {
            let (body, _) = long_string(rest)?;
            source.push_str(&body);
            return Some(source);
        }
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let (_, body) = snippets.iter().find(|(known, _)| *known == name)?;
        source.push_str(body);
        rest = rest[name.len()..].trim_start().strip_prefix("..")?;
    }
}

fn snippets(file: &str) -> Vec<(String, String)> {
    let mut snippets = Vec::new();
    for line in file.split("\nlocal ").skip(1) {
        let Some((name, value)) = line.split_once(" = ") else {
            continue;
        };
        if value.starts_with("[==[") {
            let (body, _) = long_string(value).unwrap();
            snippets.push((name.to_owned(), body));
        }
    }
    snippets
}

fn recipes(file: &str, snippets: &[(String, String)]) -> Vec<(String, EffectTarget, String)> {
    let mut found = Vec::new();
    let entries = file
        .split("\ncatalogue.")
        .skip(1)
        .chain(file.split("\n\t[\"").skip(1));
    for entry in entries {
        let name: String = entry
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '"')
            .collect();
        let entry = entry.split("\n\t[\"").next().unwrap();
        let target = if entry.contains("target = \"layer\"") {
            EffectTarget::Layer
        } else {
            EffectTarget::Fill
        };
        let source = composed(entry, snippets).unwrap_or_else(|| panic!("{name} has no source"));
        found.push((name, target, source));
    }
    found
}

fn catalogue() -> Vec<(String, EffectTarget, String)> {
    let core = snippets(CATALOGUE);
    let mut found = recipes(CATALOGUE, &core);
    for file in [SETUP, HOME_ART] {
        let mut known = snippets(file);
        known.extend(core.iter().cloned());
        found.extend(recipes(file, &known));
    }
    found
}

#[test]
fn catalogue_shaders_validate() {
    let catalogue = catalogue();
    let names: Vec<&str> = catalogue.iter().map(|(name, ..)| name.as_str()).collect();
    for name in [
        "shimmer",
        "chromatic",
        "contours",
        "setup.dusk",
        "setup.sunrise",
        "setup.title",
        "home.scene",
        "home.contours",
    ] {
        assert!(names.contains(&name), "{name} is read: {names:?}");
    }
    assert_eq!(names.len(), 19 + 9 + 2, "{names:?}");
    for (name, _, source) in &catalogue {
        if let Err(error) = validate(source) {
            panic!("{name}: {error}");
        }
    }
}

#[test]
fn catalogue_shaders_build_on_gpu() {
    let mut scene = Scene::new();
    for (index, (_, target, source)) in catalogue().iter().enumerate() {
        let x = (index as i32 % 6) * 20;
        let y = (index as i32 / 6) * 20;
        let frame = scene.frame(None, [x, y, 16, 16], [0.3, 0.4, 0.9]);
        scene.frame(Some(frame), [4, 4, 8, 8], [1.0, 1.0, 1.0]);
        let shader = scene.shader(source);
        scene.effect(frame, Some(shader), *target, |effect| effect.duration = 1.0);
    }
    if scene.render().is_none() {
        return;
    }
    for (name, _, source) in catalogue() {
        assert_eq!(
            crate::render::shader_reports::compile_result(&source),
            Some(None),
            "{name}"
        );
    }
}

#[test]
fn software_renderer_disables_effect_animation() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [1.0, 0.0, 0.0]);
    let shader = scene.shader(
        "fn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(progress(), 0.0, 0.0, 1.0);\n}\n",
    );
    scene.effect(frame, Some(shader), EffectTarget::Fill, |effect| {
        effect.duration = 1000.0;
    });
    let Some(moving) = scene.render() else {
        return;
    };
    crate::render::gui::expand::AS_SOFTWARE.with(|software| software.set(true));
    let still = scene.render();
    crate::render::gui::expand::AS_SOFTWARE.with(|software| software.set(false));
    assert!(pixel(&moving, 28, 22)[0] < 8);
    assert!(near(pixel(&still.unwrap(), 28, 22), [255, 0, 0, 255]));
}

#[test]
fn redraw_rate_steps_time() {
    let mut scene = Scene::new();
    let frame = scene.frame(None, [8, 8, 40, 30], [0.0, 0.0, 0.0]);
    let shader = scene.shader(
        "const REDRAW_RATE: f32 = 2.0;\nfn shade(input: EffectInput) -> vec4<f32> {\n    return vec4<f32>(time() / 10.0, 0.0, 0.0, 1.0);\n}\n",
    );
    scene.effect(frame, Some(shader), EffectTarget::Fill, |_| {});
    let data = scene.data();
    let timed = [3.0, 3.4, 3.6].map(|at| (at, data.clone()));
    let Some(shown) = render_gui_window_sequence(&timed, SIZE, GREY) else {
        return;
    };
    let (drawn, ..) = render_gui_clocked_sequence(&timed, SIZE, GREY).expect("the same adapter");
    for frames in [shown, drawn] {
        let red = [0, 1, 2].map(|at| pixel(&frames[at], 28, 22)[0]);
        assert_eq!(red[0], red[1], "3.0 s is still shown at 3.4 s");
        assert!(
            red[2].abs_diff(89) <= 2,
            "3.5 s is shown at 3.6 s: {}",
            red[2]
        );
    }
}
