use asterune_runtime::instance::{ColorSequenceComponent, NumberSequenceComponent};
use bytemuck::{Pod, Zeroable};

use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::multisample::{sample_count, scene_multisampled};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::Wgsl;
use crate::render::translucency::oit::oit_targets;
use crate::render::{bind, buffers, effects, layout};

const RIBBON_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        crate::render::shaders::ATMOSPHERE,
        wgsl!("screen_trace"),
        crate::render::shaders::LIGHTING,
        wgsl!("light_probes"),
        wgsl!("particles_gi_none"),
        wgsl!("particles_light"),
        wgsl!("ribbons"),
    )
});

pub const MAX_RIBBON_POINTS: usize = 1024;
const RIBBON_FACE_CAMERA: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RibbonPoint {
    position_width: [f32; 4],
    side_u: [f32; 4],
    color: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<RibbonPoint>() == 48);

impl RibbonPoint {
    pub fn new(
        position: glam::Vec3,
        half_width: f32,
        side: glam::Vec3,
        u: f32,
        color: glam::Vec4,
    ) -> Self {
        Self {
            position_width: position.extend(half_width.max(0.0)).to_array(),
            side_u: side.normalize_or_zero().extend(u).to_array(),
            color: color.to_array(),
        }
    }

    pub(crate) fn position(&self) -> glam::Vec3 {
        glam::Vec3::from_slice(&self.position_width[..3])
    }

    #[cfg(test)]
    pub(crate) fn half_width(&self) -> f32 {
        self.position_width[3]
    }

    #[cfg(test)]
    pub(crate) fn u(&self) -> f32 {
        self.side_u[3]
    }

    #[cfg(test)]
    pub(crate) fn color(&self) -> glam::Vec4 {
        glam::Vec4::from_array(self.color)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct GpuRibbon {
    range: [u32; 4],
    shading: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuRibbon>() == 32);

#[derive(Clone, Debug, Default)]
pub struct RibbonInput {
    pub points: Vec<RibbonPoint>,
    pub texture: u32,
    pub face_camera: bool,
    pub emission: f32,
    pub influence: f32,
    pub scroll: f32,
    pub z_offset: f32,
    pub on_top: bool,
}

#[derive(Clone, Copy, Debug)]
struct RibbonDraw {
    texture: u32,
    ribbon: u32,
    vertices: u32,
    emission: f32,
    on_top: bool,
}

pub(crate) struct Ribbons {
    points: wgpu::Buffer,
    ribbons: wgpu::Buffer,
    frame: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    point_capacity: usize,
    ribbon_capacity: usize,
    blend_pipeline: wgpu::RenderPipeline,
    additive_pipeline: wgpu::RenderPipeline,
    blend_on_top_pipeline: wgpu::RenderPipeline,
    oit_pipeline: Option<wgpu::RenderPipeline>,
    draws: Vec<RibbonDraw>,
}

impl Ribbons {
    pub fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        model_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        let storage = |binding| layout::storage(binding, wgpu::ShaderStages::VERTEX);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ribbon_bgl"),
            entries: &[
                storage(0),
                storage(1),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let frame = buffers::uniform(device, "ribbon_frame", 16);
        let (points, ribbons) = Self::buffers(device, 256, 16);
        let bind_group = Self::bind(device, &layout, &points, &ribbons, &frame);
        let shader =
            crate::render::builtin_shaders::module(device, "ribbons", RIBBON_SHADER_SOURCE);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ribbons"),
            bind_group_layouts: &[Some(camera_bgl), Some(model_bgl), Some(&layout)],
            immediate_size: 0,
        });
        let premultiplied = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline_tested =
            |label, entry, targets: &[Option<wgpu::ColorTargetState>], samples, compare| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_ribbon"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets,
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleStrip,
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(compare),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: samples,
                        ..Default::default()
                    },
                    multiview_mask: None,
                    cache: pipeline_cache::current().as_ref(),
                })
            };
        let scene = [
            Some(wgpu::ColorTargetState {
                format: HDR_FORMAT,
                blend: Some(premultiplied),
                write_mask: wgpu::ColorWrites::ALL,
            }),
            None,
        ];
        let pipeline = |label, entry, targets: &[Option<wgpu::ColorTargetState>], samples| {
            pipeline_tested(label, entry, targets, samples, DEPTH_NEARER_OR_EQUAL)
        };
        let blend_pipeline = pipeline("ribbon_blend", "fs_ribbon", &scene, sample_count());
        let blend_on_top_pipeline = pipeline_tested(
            "ribbon_blend_on_top",
            "fs_ribbon",
            &scene,
            sample_count(),
            wgpu::CompareFunction::Always,
        );

        let additive_pipeline = pipeline(
            "ribbon_additive",
            "fs_ribbon_additive",
            &scene,
            sample_count(),
        );
        let oit_pipeline = (!scene_multisampled())
            .then(|| pipeline("ribbon_oit", "fs_ribbon_oit", &oit_targets(), 1));
        Self {
            points,
            ribbons,
            frame,
            layout,
            bind_group,
            point_capacity: 256,
            ribbon_capacity: 16,
            blend_pipeline,
            additive_pipeline,
            blend_on_top_pipeline,
            oit_pipeline,
            draws: Vec::new(),
        }
    }

    fn buffers(
        device: &wgpu::Device,
        points: usize,
        ribbons: usize,
    ) -> (wgpu::Buffer, wgpu::Buffer) {
        let buffer = |label, size| buffers::storage(device, label, size);
        (
            buffer(
                "ribbon_points",
                (points * std::mem::size_of::<RibbonPoint>()) as u64,
            ),
            buffer(
                "ribbons",
                (ribbons * std::mem::size_of::<GpuRibbon>()) as u64,
            ),
        )
    }

    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        points: &wgpu::Buffer,
        ribbons: &wgpu::Buffer,
        frame: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ribbon_bg"),
            layout,
            entries: &[
                bind::buffer(0, points),
                bind::buffer(1, ribbons),
                bind::buffer(2, frame),
            ],
        })
    }

    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &[RibbonInput],
        camera: glam::Vec3,
        realistic: bool,
    ) {
        self.draws.clear();
        let mut order: Vec<(f32, &RibbonInput)> = inputs
            .iter()
            .filter(|input| input.points.len() >= 2)
            .map(|input| {
                let middle = input.points[input.points.len() / 2].position();
                (middle.distance_squared(camera), input)
            })
            .collect();
        if order.is_empty() {
            return;
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut points = Vec::new();
        let mut ribbons = Vec::with_capacity(order.len());
        for (index, (_, input)) in order.iter().enumerate() {
            let count = input.points.len().min(MAX_RIBBON_POINTS);
            let first = points.len() as u32;
            points.extend_from_slice(&input.points[input.points.len() - count..]);
            ribbons.push(GpuRibbon {
                range: [
                    first,
                    count as u32,
                    if input.face_camera {
                        RIBBON_FACE_CAMERA
                    } else {
                        0
                    },
                    0,
                ],
                shading: [
                    input.emission.clamp(0.0, 1.0),
                    input.influence.clamp(0.0, 1.0),
                    input.scroll,
                    input.z_offset,
                ],
            });
            self.draws.push(RibbonDraw {
                texture: input.texture,
                ribbon: index as u32,
                vertices: count as u32 * 2,
                emission: input.emission.clamp(0.0, 1.0),
                on_top: input.on_top,
            });
        }
        if points.len() > self.point_capacity || ribbons.len() > self.ribbon_capacity {
            self.point_capacity = self.point_capacity.max(points.len().next_power_of_two());
            self.ribbon_capacity = self.ribbon_capacity.max(ribbons.len().next_power_of_two());
            (self.points, self.ribbons) =
                Self::buffers(device, self.point_capacity, self.ribbon_capacity);
            self.bind_group = Self::bind(
                device,
                &self.layout,
                &self.points,
                &self.ribbons,
                &self.frame,
            );
        }
        queue.write_buffer(&self.points, 0, bytemuck::cast_slice(&points));
        queue.write_buffer(&self.ribbons, 0, bytemuck::cast_slice(&ribbons));
        let flags = [if realistic { 1.0_f32 } else { 0.0 }, 0.0, 0.0, 0.0];
        queue.write_buffer(&self.frame, 0, bytemuck::cast_slice(&flags));
    }

    fn texture(textures: &ParticleBatcher, key: u32) -> Option<&wgpu::BindGroup> {
        textures
            .textures
            .get(&key)
            .or_else(|| textures.textures.get(&RIBBON_PLAIN_TEXTURE))
    }

    pub(crate) fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
        oit: bool,
    ) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_bind_group(2, &self.bind_group, &[]);
        for on_top in [false, true] {
            pass.set_pipeline(if on_top {
                &self.blend_on_top_pipeline
            } else if oit {
                &self.additive_pipeline
            } else {
                &self.blend_pipeline
            });
            for draw in self.draws.iter().filter(|draw| draw.on_top == on_top) {
                if oit && !on_top && draw.emission <= 0.0 {
                    continue;
                }
                let Some(bind_group) = Self::texture(textures, draw.texture) else {
                    continue;
                };
                pass.set_bind_group(1, bind_group, &[]);
                pass.draw(0..draw.vertices, draw.ribbon..draw.ribbon + 1);
            }
        }
    }

    pub(crate) fn has_oit_draws(&self) -> bool {
        self.oit_pipeline.is_some()
            && self
                .draws
                .iter()
                .any(|draw| draw.emission < 1.0 && !draw.on_top)
    }

    pub(crate) fn has_draws(&self) -> bool {
        !self.draws.is_empty()
    }

    pub(crate) fn draw_oit<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
    ) {
        let Some(pipeline) = &self.oit_pipeline else {
            return;
        };
        if self.draws.is_empty() {
            return;
        }
        pass.set_bind_group(2, &self.bind_group, &[]);
        pass.set_pipeline(pipeline);
        for draw in &self.draws {
            if draw.emission >= 1.0 || draw.on_top {
                continue;
            }
            let Some(bind_group) = Self::texture(textures, draw.texture) else {
                continue;
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..draw.vertices, draw.ribbon..draw.ribbon + 1);
        }
    }
}

impl Gfx {
    pub fn set_ribbons(&mut self, inputs: &[RibbonInput], camera: glam::Vec3) {
        let realistic = self.frame_camera.get().lighting_params[0] > 0.5;
        self.ribbons
            .update(&self.device, &self.queue, inputs, camera, realistic);
    }
}

pub const RIBBON_PLAIN_TEXTURE: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonAnchor {
    pub position: glam::Vec3,
    pub axis: glam::Vec3,
    pub up: glam::Vec3,
}

impl RibbonAnchor {
    pub fn new(position: glam::Vec3, rotation: glam::Quat) -> Self {
        Self {
            position,
            axis: rotation * glam::Vec3::X,
            up: rotation * glam::Vec3::Y,
        }
    }
}

enum ColorSampler {
    Constant(glam::Vec3),
    Curve(effects::ColorSequenceCurve),
}

impl ColorSampler {
    fn new(sequence: &ColorSequenceComponent, fallback: [f32; 3]) -> Self {
        if sequence.is_empty() {
            return Self::Constant(glam::Vec3::from_array(fallback).map(|channel| {
                let channel = channel.clamp(0.0, 1.0);
                if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            }));
        }
        Self::Curve(effects::ColorSequenceCurve::from_component(sequence))
    }

    fn sample(&self, t: f32) -> glam::Vec3 {
        match self {
            Self::Constant(value) => *value,
            Self::Curve(curve) => curve.sample(t),
        }
    }
}

enum NumberSampler {
    Constant(f32),
    Curve(effects::NumberSequenceCurve),
}

impl NumberSampler {
    fn new(sequence: &NumberSequenceComponent, fallback: f32) -> Self {
        if sequence.is_empty() {
            Self::Constant(fallback)
        } else {
            Self::Curve(effects::NumberSequenceCurve::from_component(sequence))
        }
    }

    fn sample(&self, t: f32) -> f32 {
        match self {
            Self::Constant(value) => *value,
            Self::Curve(curve) => curve.sample(t, 0.5, f32::MIN, f32::MAX),
        }
    }
}

pub fn beam_points(
    beam: &asterune_runtime::instance::BeamComponent,
    start: RibbonAnchor,
    end: RibbonAnchor,
) -> Vec<RibbonPoint> {
    let segments = beam.segments.clamp(1, MAX_RIBBON_POINTS as u32 - 1) as usize;
    let p0 = start.position;
    let p1 = start.position + start.axis * beam.curve_size0;
    let p2 = end.position - end.axis * beam.curve_size1;
    let p3 = end.position;
    let at = |t: f32| {
        let s = 1.0 - t;
        p0 * (s * s * s) + p1 * (3.0 * s * s * t) + p2 * (3.0 * s * t * t) + p3 * (t * t * t)
    };
    let frames: Vec<RibbonFrame> = (0..=segments)
        .map(|i| {
            let t = i as f32 / segments as f32;
            RibbonFrame {
                position: at(t),
                up: start.up.lerp(end.up, t),
                scale: 1.0,
            }
        })
        .collect();
    ribbon_along(beam, &frames)
}

pub fn beam_in(
    world: &asterune_runtime::World,
    beam: &asterune_runtime::instance::BeamComponent,
) -> Option<Vec<RibbonPoint>> {
    if let Some(curve) = beam.curve {
        let spans = world.object(curve)?.curve()?.shape().spans();
        let pieces = (beam.segments as usize)
            .max(spans * 8)
            .min(MAX_RIBBON_POINTS - 1);
        let frames: Vec<RibbonFrame> = world
            .curve_samples(curve, pieces)?
            .into_iter()
            .map(|sample| RibbonFrame {
                position: sample.position,
                up: sample.normal,
                scale: sample.scale,
            })
            .collect();
        return Some(beam_points_along(beam, &frames));
    }
    let anchor = |id: Option<asterune_runtime::instance::InstanceId>| -> Option<RibbonAnchor> {
        let id = id?;
        world.world_object(id)?;
        let pose = world.world_pose(id)?;
        Some(RibbonAnchor::new(pose.position, pose.rotation))
    };
    Some(beam_points(
        beam,
        anchor(beam.attachment0)?,
        anchor(beam.attachment1)?,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RibbonFrame {
    pub position: glam::Vec3,
    pub up: glam::Vec3,
    pub scale: f32,
}

pub fn beam_points_along(
    beam: &asterune_runtime::instance::BeamComponent,
    frames: &[RibbonFrame],
) -> Vec<RibbonPoint> {
    let frames = &frames[..frames.len().min(MAX_RIBBON_POINTS)];
    if frames.len() < 2 {
        return Vec::new();
    }
    ribbon_along(beam, frames)
}

fn ribbon_along(
    beam: &asterune_runtime::instance::BeamComponent,
    frames: &[RibbonFrame],
) -> Vec<RibbonPoint> {
    let segments = frames.len() - 1;
    let positions: Vec<glam::Vec3> = frames.iter().map(|frame| frame.position).collect();
    let mut travelled = vec![0.0_f32; positions.len()];
    for i in 1..positions.len() {
        travelled[i] = travelled[i - 1] + positions[i].distance(positions[i - 1]);
    }
    let length = travelled.last().copied().unwrap_or(0.0).max(1e-4);
    let repeat = beam.texture_length.max(1e-3);
    let color = ColorSampler::new(&beam.color_sequence, beam.color);
    let transparency = NumberSampler::new(&beam.transparency_sequence, beam.transparency);
    positions
        .iter()
        .enumerate()
        .map(|(i, &position)| {
            let t = i as f32 / segments as f32;
            let before = positions[i.saturating_sub(1)];
            let after = positions[(i + 1).min(segments)];
            let tangent = (after - before).normalize_or_zero();
            let up = frames[i].up;
            let side = tangent.cross(up);
            let u = match beam.texture_mode {
                1 => travelled[i] / repeat,
                2 => (1.0 - travelled[i] / length) * repeat,
                _ => travelled[i] / length * repeat,
            };
            let color = color.sample(t) * beam.brightness.max(0.0);
            let alpha = 1.0 - transparency.sample(t).clamp(0.0, 1.0);
            let width = (beam.width0 + (beam.width1 - beam.width0) * t) * frames[i].scale;
            RibbonPoint::new(position, width.abs() * 0.5, side, u, color.extend(alpha))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailSample {
    pub start: glam::Vec3,
    pub end: glam::Vec3,
    pub time: f32,
    pub travelled: f32,
}

pub fn trail_points(
    trail: &asterune_runtime::instance::TrailComponent,
    samples: &[TrailSample],
    now: f32,
) -> Vec<RibbonPoint> {
    let lifetime = trail.lifetime.max(1e-3);
    let mut kept: Vec<&TrailSample> = Vec::with_capacity(samples.len());
    let mut length = 0.0;
    for sample in samples.iter().rev() {
        if now - sample.time > lifetime {
            break;
        }
        if let Some(previous) = kept.last() {
            let middle = (sample.start + sample.end) * 0.5;
            length += middle.distance((previous.start + previous.end) * 0.5);
            if trail.max_length > 0.0 && length > trail.max_length {
                break;
            }
        }
        kept.push(sample);
    }
    let total = length.max(1e-4);
    let repeat = trail.texture_length.max(1e-3);
    let head_travelled = kept.first().map_or(0.0, |sample| sample.travelled);
    let width_scale = NumberSampler::new(&trail.width_scale, 1.0);
    let color = ColorSampler::new(&trail.color_sequence, trail.color);
    let transparency = NumberSampler::new(&trail.transparency_sequence, trail.transparency);
    kept.iter()
        .rev()
        .map(|sample| {
            let age = ((now - sample.time) / lifetime).clamp(0.0, 1.0);
            let middle = (sample.start + sample.end) * 0.5;
            let across = sample.end - sample.start;
            let scale = width_scale.sample(age).max(0.0);
            let from_head = head_travelled - sample.travelled;
            let u = match trail.texture_mode {
                1 => from_head / repeat,
                2 => sample.travelled / repeat,
                _ => from_head / total * repeat,
            };
            let color = color.sample(age) * trail.brightness.max(0.0);
            let alpha = 1.0 - transparency.sample(age).clamp(0.0, 1.0);
            RibbonPoint::new(
                middle,
                across.length() * 0.5 * scale,
                across,
                u,
                color.extend(alpha),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use asterune_runtime::instance::{BeamComponent, TrailComponent};

    use super::*;

    #[test]
    fn untextured_ribbon_uses_plain_sheet() {
        let (path, _) =
            crate::assets::textures::particles::SHEETS[RIBBON_PLAIN_TEXTURE as usize - 1];
        assert_eq!(path, "textures/particles/white_main.dds");
    }

    #[test]
    fn beam_segments_between_attachments() {
        let beam = BeamComponent {
            segments: 4,
            width0: 0.56,
            width1: 1.12,
            ..Default::default()
        };
        let start = RibbonAnchor::new(glam::Vec3::ZERO, glam::Quat::IDENTITY);
        let end = RibbonAnchor::new(glam::Vec3::new(0.0, 0.0, -2.24), glam::Quat::IDENTITY);
        let points = beam_points(&beam, start, end);
        assert_eq!(points.len(), 5);
        assert!(
            points[2]
                .position()
                .distance(glam::Vec3::new(0.0, 0.0, -1.12))
                < 1e-4
        );
        assert!((points[0].half_width() - 0.28).abs() < 1e-5);
        assert!((points[4].half_width() - 0.56).abs() < 1e-5);
        assert!((points[4].u() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn beam_runs_along_curve_widened_by_scale() {
        use asterune_runtime::instance::object::{BuiltinComponent, Curve};
        use asterune_runtime::world_api::Object;
        let mut world = asterune_runtime::World::new_with_context(
            asterune_runtime::datamodel::RuntimeContext::Studio,
        );
        let mut shape = Curve::through([glam::Vec3::ZERO, glam::Vec3::new(10.0, 0.0, 0.0)]);
        shape.edit(|curve| curve.points[1].scale = 3.0);
        let road = world.spawn(Object::empty().at(glam::Vec3::new(0.0, 5.0, 0.0)));
        world.set_instance_parent(road, Some(world.world_root_id()));
        world
            .add_builtin(road, BuiltinComponent::Curve(shape))
            .unwrap();
        let beam = BeamComponent {
            curve: Some(road),
            segments: 4,
            width0: 2.0,
            width1: 2.0,
            ..Default::default()
        };
        let points = beam_in(&world, &beam).expect("a ribbon along the curve");
        assert_eq!(points.len(), 9, "a span drawn in at least 8 pieces");
        assert!(
            points[0]
                .position()
                .distance(glam::Vec3::new(0.0, 5.0, 0.0))
                < 1e-3
        );
        assert!(
            points[4]
                .position()
                .distance(glam::Vec3::new(5.0, 5.0, 0.0))
                < 1e-2,
            "{}",
            points[4].position()
        );
        assert!(
            points[8]
                .position()
                .distance(glam::Vec3::new(10.0, 5.0, 0.0))
                < 1e-3
        );
        assert!((points[0].half_width() - 1.0).abs() < 1e-4);
        assert!(
            (points[8].half_width() - 3.0).abs() < 1e-3,
            "{}",
            points[8].half_width()
        );
        let gone = BeamComponent {
            curve: Some(road + 999),
            ..Default::default()
        };
        assert!(beam_in(&world, &gone).is_none());
    }

    #[test]
    fn beam_curve_sizes_bend() {
        let beam = BeamComponent {
            curve_size0: 4.0,
            curve_size1: 4.0,
            ..Default::default()
        };
        let start = RibbonAnchor::new(glam::Vec3::ZERO, glam::Quat::IDENTITY);
        let end = RibbonAnchor::new(glam::Vec3::new(0.0, 0.0, -10.0), glam::Quat::IDENTITY);
        let points = beam_points(&beam, start, end);
        assert!(points[2].position().x > 0.5);
        assert!(points[8].position().x < -0.5);
        assert!(points[5].position().x.abs() < 1e-4);
    }

    #[test]
    fn beam_wrap_texture_repeats() {
        let beam = BeamComponent {
            texture_mode: 1,
            texture_length: 2.0,
            segments: 5,
            ..Default::default()
        };
        let start = RibbonAnchor::new(glam::Vec3::ZERO, glam::Quat::IDENTITY);
        let end = RibbonAnchor::new(glam::Vec3::new(10.0, 0.0, 0.0), glam::Quat::IDENTITY);
        let points = beam_points(&beam, start, end);
        assert!((points[5].u() - 5.0).abs() < 1e-4);
    }

    #[test]
    fn trail_fades_and_trims() {
        use asterune_runtime::instance::NumberSequenceKeypointComponent as Key;
        let trail = TrailComponent {
            lifetime: 1.0,
            transparency_sequence: vec![
                Key {
                    time: 0.0,
                    value: 0.0,
                    envelope: 0.0,
                },
                Key {
                    time: 1.0,
                    value: 1.0,
                    envelope: 0.0,
                },
            ],
            max_length: 25.0,
            ..Default::default()
        };
        let samples: Vec<TrailSample> = (0..20)
            .map(|i| TrailSample {
                start: glam::Vec3::new(i as f32 * 10.0, 0.0, 0.0),
                end: glam::Vec3::new(i as f32 * 10.0, 2.0, 0.0),
                time: i as f32 * 0.1,
                travelled: i as f32 * 10.0,
            })
            .collect();
        let points = trail_points(&trail, &samples, 1.9);
        assert_eq!(points.len(), 3);
        let newest = points.last().unwrap();
        assert!((newest.color().w - 1.0).abs() < 1e-5);
        assert!((newest.half_width() - 1.0).abs() < 1e-5);
        assert!(points[0].color().w < newest.color().w);
    }
}
