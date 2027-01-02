use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};

use crate::render::Gfx;
use crate::settings::ClientSettings;

/// Frames drawn in a row with the same inputs before the picture is held:
/// what settles after a change (anti-aliasing, exposure, pictures still
/// arriving) has time to.
pub(crate) const STEADY_FRAMES: u32 = 30;

#[derive(Default)]
pub(crate) struct HeldWorld {
    allowed: Cell<bool>,
    revision: Cell<u64>,
    inputs: Cell<u64>,
    last_key: Cell<u64>,
    steady: Cell<u32>,
    animated: Cell<bool>,
    settings: Cell<Option<ClientSettings>>,
    picture: RefCell<Option<Picture>>,
    blit: RefCell<Option<Blit>>,
    decided: Cell<Option<bool>>,
    #[cfg(test)]
    pub(crate) held_frames: Cell<usize>,
}

struct Picture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    key: u64,
}

struct Blit {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

const SHADER: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(position.xy), 0);
}
";

check_on_demand!(|gfx| drop(Blit::new(&gfx.device, gfx.config.format)));

impl Blit {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("held_world_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let shader = crate::render::builtin_shaders::module(device, "held_world_shader", SHADER);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("held_world_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("held_world_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            format,
            layout,
            pipeline,
        }
    }
}

impl HeldWorld {
    pub(crate) fn note_inputs(&self, camera: &[u8], sky: &[u8]) {
        let mut hasher = rustc_hash::FxHasher::default();
        camera.hash(&mut hasher);
        sky.hash(&mut hasher);
        self.inputs.set(hasher.finish());
    }

    pub(crate) fn note_world_change(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }
}

impl Gfx {
    pub fn allow_held_world(&self, allowed: bool) {
        let held = &self.held_world;
        held.allowed.set(allowed);
        held.decided.set(None);
        if !allowed {
            held.steady.set(0);
        }
    }

    fn held_world_key(&self) -> u64 {
        let held = &self.held_world;
        let mut hasher = rustc_hash::FxHasher::default();
        held.revision.get().hash(&mut hasher);
        held.inputs.get().hash(&mut hasher);
        self.world_viewport
            .get()
            .map(|rect| rect.map(f32::to_bits))
            .hash(&mut hasher);
        (self.config.width, self.config.height).hash(&mut hasher);
        self.culling_mask.get().hash(&mut hasher);
        self.active_environment.get().hash(&mut hasher);
        self.render_scale.current.get().to_bits().hash(&mut hasher);
        hasher.finish()
    }

    pub fn world_held(&self) -> bool {
        let held = &self.held_world;
        if let Some(decided) = held.decided.get() {
            return decided;
        }
        let settings = crate::settings::current();
        let key = self.held_world_key();
        let reuse = held.allowed.get()
            && !self.secondary_view.get()
            && !self.interface_only.get()
            && !self.keep_scene_first.get()
            && self.bake.is_none()
            && self.lightmaps.pending.borrow().is_none()
            && !held.animated.get()
            && !self.reflection_probes.unsettled.get()
            && held.settings.get() == Some(settings)
            && held.steady.get() + 1 >= STEADY_FRAMES
            && held
                .picture
                .borrow()
                .as_ref()
                .is_some_and(|picture| picture.key == key)
            && !self.temporal_settling();
        held.decided.set(Some(reuse));
        reuse
    }

    pub(super) fn held_world_frame_done(&self, held: bool, animated: bool) {
        let state = &self.held_world;
        state.decided.set(None);
        #[cfg(test)]
        if held {
            state.held_frames.set(state.held_frames.get() + 1);
        }
        if !held {
            state.animated.set(animated);
        }
    }

    pub(super) fn under_interface(&self, frame: &super::passes::FrameContext<'_>) -> wgpu::Texture {
        if frame.display.wants_filter() {
            self.post.texture(frame.display.current).clone()
        } else {
            frame.frame_texture.clone()
        }
    }

    pub(super) fn hold_world_picture(&self, frame: &mut super::passes::FrameContext<'_>) {
        let state = &self.held_world;
        if !state.allowed.get() || self.secondary_view.get() {
            return;
        }
        let key = self.held_world_key();
        let settings = Some(crate::settings::current());
        if state.last_key.get() == key && state.settings.get() == settings {
            state.steady.set(state.steady.get().saturating_add(1));
        } else {
            state.last_key.set(key);
            state.settings.set(settings);
            state.steady.set(0);
            self.reflection_probes
                .steady_from
                .set(self.reflection_probes.captures.get());
        }
        let source = self.under_interface(frame);
        if !source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return;
        }
        let mut picture = state.picture.borrow_mut();
        let fits = picture.as_ref().is_some_and(|picture| {
            picture.texture.size() == source.size() && picture.texture.format() == source.format()
        });
        if !fits {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("held_world_picture"),
                size: source.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: source.format(),
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let mut blit = state.blit.borrow_mut();
            if blit
                .as_ref()
                .is_none_or(|blit| blit.format != source.format())
            {
                *blit = Some(Blit::new(&self.device, source.format()));
            }
            let layout = &blit.as_ref().expect("made above").layout;
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("held_world_bind_group"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                }],
            });
            *picture = Some(Picture {
                texture,
                bind_group,
                key,
            });
        }
        let picture = picture.as_mut().expect("made above");
        picture.key = key;
        if state.steady.get() + 1 >= STEADY_FRAMES {
            frame.encoder.copy_texture_to_texture(
                source.as_image_copy(),
                picture.texture.as_image_copy(),
                source.size(),
            );
        }
    }

    pub(super) fn restore_world_picture(&self, frame: &mut super::passes::FrameContext<'_>) {
        let target = self.under_interface(frame);
        let picture = self.held_world.picture.borrow();
        let blit = self.held_world.blit.borrow();
        let (Some(picture), Some(blit)) = (picture.as_ref(), blit.as_ref()) else {
            return;
        };
        let view = target.create_view(&Default::default());
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("held_world_restore"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("held_world_restore"),
                ..Default::default()
            });
        pass.set_pipeline(&blit.pipeline);
        pass.set_bind_group(0, &picture.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
