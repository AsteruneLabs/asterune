use std::sync::Mutex;
#[cfg(target_family = "wasm")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use asterune_texture_graph::{
    Awaited, Picture, ShaderRunner, ShaderRunnerRegistration, Shading, SurfacePoint, SurfaceResult,
    Unmade,
};
use glam::Vec4;

struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
    #[cfg(target_family = "wasm")]
    lost: Arc<AtomicBool>,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
pub struct GraphShaders {
    device: std::sync::OnceLock<Option<Device>>,
    running: Mutex<()>,
}

#[cfg(target_family = "wasm")]
#[derive(Default)]
pub struct GraphShaders {
    page: Arc<Page>,
}

#[cfg(target_family = "wasm")]
#[derive(Default)]
struct Page {
    device: Mutex<Option<Arc<Device>>>,
    nodes: Mutex<asterune_texture_graph::ShadingQueue>,
    working: AtomicBool,
}

const WRAPPER: &str = r"
struct Info { size: vec2<u32>, pad: vec2<u32>, p: vec4<f32> }
@group(0) @binding(0) var<uniform> info: Info;
// The four inputs, a texel's four side by side.
@group(0) @binding(1) var<storage, read> inputs: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> output: array<vec4<f32>>;

@compute @workgroup_size(8, 8)
fn asterune_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= info.size.x || id.y >= info.size.y) {
        return;
    }
    let i = id.y * info.size.x + id.x;
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / vec2<f32>(info.size);
    output[i] = shade(uv, inputs[i * 4u], inputs[i * 4u + 1u], inputs[i * 4u + 2u], inputs[i * 4u + 3u], info.p);
}
";

const SURFACE_WRAPPER: &str = r"
struct SurfaceInput {
    position: vec3<f32>,
    normal: vec3<f32>,
    object_position: vec3<f32>,
    object_normal: vec3<f32>,
    uv: vec2<f32>,
    view_direction: vec3<f32>,
    view_distance: f32,
}
struct SurfaceOutput {
    color: vec4<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    emission: f32,
    occlusion: f32,
}
struct BakeInfo { count: u32, stride: u32, pad0: u32, pad1: u32, params: array<vec4<f32>, 8> }
@group(0) @binding(0) var<uniform> bake_info: BakeInfo;
@group(0) @binding(1) var<storage, read> bake_in: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> bake_out: array<vec4<f32>>;
fn param(i: u32) -> vec4<f32> {
    if i >= 8u {
        return vec4<f32>(0.0);
    }
    return bake_info.params[i];
}
fn time() -> f32 {
    return 0.0;
}
";

fn surface_helpers() -> String {
    let mut helpers = String::from("const PI: f32 = 3.14159265359;\n");
    for file in ["materials/common"] {
        helpers.push_str(asterune_shaders::source(file));
        helpers.push('\n');
    }
    helpers
}

const SURFACE_MAIN: &str = r"
@compute @workgroup_size(64)
fn asterune_bake(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.y * bake_info.stride + id.x;
    if i >= bake_info.count {
        return;
    }
    let a = bake_in[i * 7u];
    let b = bake_in[i * 7u + 1u];
    let c = bake_in[i * 7u + 2u];
    let d = bake_in[i * 7u + 3u];
    let e = bake_in[i * 7u + 4u];
    let colour = bake_in[i * 7u + 5u];
    let f = bake_in[i * 7u + 6u];
    var input: SurfaceInput;
    input.position = a.xyz;
    input.normal = b.xyz;
    input.object_position = c.xyz;
    input.object_normal = d.xyz;
    input.uv = e.xy;
    input.view_direction = b.xyz;
    input.view_distance = 1.0;
    let base = SurfaceOutput(colour, f.xyz, c.w, d.w, b.w, a.w);
    let out = surface__bake(input, base);
    bake_out[i * 3u] = out.color;
    bake_out[i * 3u + 1u] = vec4<f32>(out.normal, out.roughness);
    bake_out[i * 3u + 2u] = vec4<f32>(out.metallic, out.emission, out.occlusion, 0.0);
}
";

const SURFACE_BATCH: usize = 1 << 18;

async fn open_device() -> Option<Device> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            apply_limit_buckets: false,
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        })
        .await
        .ok()?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            experimental_features: Default::default(),
            trace: wgpu::Trace::Off,
            label: Some("texture_graph_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::default(),
            default_queue: Default::default(),
        })
        .await
        .ok()?;
    #[cfg(target_family = "wasm")]
    let lost = {
        let lost = Arc::new(AtomicBool::new(false));
        let told = Arc::clone(&lost);
        device.set_device_lost_callback(move |_, _| told.store(true, Ordering::Relaxed));
        lost
    };
    Some(Device {
        device,
        queue,
        #[cfg(target_family = "wasm")]
        lost,
    })
}

const NO_NODE_GPU: &str = "there is no GPU to run custom nodes on";
const NO_SURFACE_GPU: &str = "there is no GPU to run surface shaders on";

#[cfg(not(target_family = "wasm"))]
impl GraphShaders {
    fn device(&self) -> Option<&Device> {
        self.device
            .get_or_init(|| pollster::block_on(open_device()))
            .as_ref()
    }
}

#[cfg(not(target_family = "wasm"))]
impl ShaderRunner for GraphShaders {
    fn run(&self, shading: Shading) -> Result<Picture, Unmade> {
        let device = self.device().ok_or_else(|| NO_NODE_GPU.to_owned())?;
        let _running = self
            .running
            .lock()
            .map_err(|_| "the GPU is busy".to_owned())?;
        Ok(pollster::block_on(shade(device, &shading))?)
    }

    fn run_surface<'a>(
        &'a self,
        code: &'a str,
        points: &'a [SurfacePoint],
        params: &'a [[f32; 4]],
    ) -> Awaited<'a, Result<Vec<SurfaceResult>, String>> {
        let answer = || {
            let device = self.device().ok_or(NO_SURFACE_GPU)?;
            let _running = self.running.lock().map_err(|_| "the GPU is busy")?;
            pollster::block_on(shade_surface(device, code, points, params))
        };
        Box::pin(std::future::ready(answer()))
    }
}

#[cfg(target_family = "wasm")]
impl Page {
    async fn device(&self) -> Option<Arc<Device>> {
        let held = self.device.lock().ok()?.clone();
        if let Some(held) = held.filter(|held| !held.lost.load(Ordering::Relaxed)) {
            return Some(held);
        }
        let opened = Arc::new(open_device().await?);
        *self.device.lock().ok()? = Some(Arc::clone(&opened));
        Some(opened)
    }

    async fn shade(&self, shading: &Shading) -> Result<Picture, String> {
        let device = self.device().await.ok_or(NO_NODE_GPU)?;
        let made = shade(&device, shading).await;
        if !device.lost.load(Ordering::Relaxed) {
            return made;
        }
        let device = self.device().await.ok_or(NO_NODE_GPU)?;
        shade(&device, shading).await
    }

    async fn work(self: Arc<Self>) {
        loop {
            let next = self.nodes.lock().ok().and_then(|mut nodes| nodes.start());
            let Some(shading) = next else {
                self.working.store(false, Ordering::Relaxed);
                return;
            };
            let made = self.shade(&shading).await;
            if let Ok(mut nodes) = self.nodes.lock() {
                nodes.finish(made);
            }
        }
    }
}

#[cfg(target_family = "wasm")]
impl ShaderRunner for GraphShaders {
    fn run(&self, shading: Shading) -> Result<Picture, Unmade> {
        let answer = self
            .page
            .nodes
            .lock()
            .map_err(|_| "the GPU is busy".to_owned())?
            .ask(shading);
        if matches!(answer, Err(Unmade::Later)) && !self.page.working.swap(true, Ordering::Relaxed)
        {
            wasm_bindgen_futures::spawn_local(Arc::clone(&self.page).work());
        }
        answer
    }

    fn run_surface<'a>(
        &'a self,
        code: &'a str,
        points: &'a [SurfacePoint],
        params: &'a [[f32; 4]],
    ) -> Awaited<'a, Result<Vec<SurfaceResult>, String>> {
        Box::pin(async move {
            let device = self.page.device().await.ok_or(NO_SURFACE_GPU)?;
            shade_surface(&device, code, points, params).await
        })
    }
}

async fn compile(
    device: &wgpu::Device,
    label: &str,
    code: String,
    entry_point: &str,
) -> Result<wgpu::ComputePipeline, wgpu::Error> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(crate::render::builtin_shaders::for_browsers(
        wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(code.into()),
        },
    ));
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: None,
        module: &module,
        entry_point: Some(entry_point),
        compilation_options: Default::default(),
        cache: None,
    });
    scope.pop().await.map_or(Ok(pipeline), Err)
}

struct Pass<'a> {
    label: &'a str,
    info: &'a [u8],
    input: &'a [u8],
    bytes: u64,
    groups: (u32, u32),
}

async fn dispatch<R>(
    Device { device, queue, .. }: &Device,
    pipeline: &wgpu::ComputePipeline,
    pass: Pass<'_>,
    read: impl FnOnce(&[f32]) -> R,
) -> Result<R, String> {
    use wgpu::util::DeviceExt;
    let label = Some(pass.label);
    let info = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label,
        contents: pass.info,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label,
        contents: pass.input,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label,
        size: pass.bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label,
        size: pass.bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let entries =
        [(0, &info), (1, &input), (2, &output)].map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut compute = encoder.begin_compute_pass(&Default::default());
        compute.set_pipeline(pipeline);
        compute.set_bind_group(0, &group, &[]);
        compute.dispatch_workgroups(pass.groups.0, pass.groups.1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, pass.bytes);
    queue.submit([encoder.finish()]);
    if let Some(error) = scope.pop().await {
        return Err(format!("the GPU refused it: {error}"));
    }
    let (tell, told) = futures_channel::oneshot::channel();
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tell.send(result);
        });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    told.await
        .map_err(|_| "the GPU went away".to_owned())?
        .map_err(|error| error.to_string())?;
    let mapped = readback
        .slice(..)
        .get_mapped_range()
        .map_err(|error| format!("{error:?}"))?;
    Ok(read(bytemuck::cast_slice(&mapped)))
}

async fn shade(on: &Device, shading: &Shading) -> Result<Picture, String> {
    let (width, height) = (shading.width, shading.height);
    let texels = u64::from(width) * u64::from(height);
    let bytes = texels * 16;
    let most = on.device.limits().max_storage_buffer_binding_size;
    if bytes * 4 > most {
        return Err(format!(
            "custom nodes run up to {} texels on this GPU",
            most / 64
        ));
    }
    let label = "texture_graph_custom";
    let code = format!("{}\n{WRAPPER}", shading.code);
    let pipeline = compile(&on.device, label, code, "asterune_main")
        .await
        .map_err(|error| format!("its WGSL does not compile: {error}"))?;
    let mut info = Vec::with_capacity(32);
    for word in [width, height, 0, 0] {
        info.extend_from_slice(&word.to_le_bytes());
    }
    for value in shading.params {
        info.extend_from_slice(&value.to_le_bytes());
    }
    let resized = shading
        .inputs
        .each_ref()
        .map(|input| input.as_ref().map(|picture| picture.resized(width, height)));
    let mut packed: Vec<[f32; 4]> = Vec::with_capacity(texels as usize * 4);
    for texel in 0..texels as usize {
        for input in &resized {
            packed.push(input.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |picture| {
                picture.texels[texel].to_array()
            }));
        }
    }
    drop(resized);
    let pass = Pass {
        label,
        info: &info,
        input: bytemuck::cast_slice(&packed),
        bytes,
        groups: (width.div_ceil(8), height.div_ceil(8)),
    };
    let texels = dispatch(on, &pipeline, pass, |floats| {
        floats
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| Vec4::from_array(*texel))
            .collect()
    })
    .await?;
    Ok(Picture {
        width,
        height,
        texels,
    })
}

async fn shade_surface(
    on: &Device,
    code: &str,
    points: &[SurfacePoint],
    params: &[[f32; 4]],
) -> Result<Vec<SurfaceResult>, String> {
    let code = crate::render::materials::surface_shaders::rename(
        code,
        &crate::render::materials::surface_shaders::declared_names(code),
        "__bake",
    );
    let code = format!(
        "{}\n{SURFACE_WRAPPER}\n{code}\n{SURFACE_MAIN}",
        surface_helpers()
    );
    let pipeline = compile(&on.device, "surface_bake", code, "asterune_bake")
        .await
        .map_err(|error| format!("its WGSL does not compile on its own: {error}"))?;
    let mut results = Vec::with_capacity(points.len());
    for batch in points.chunks(SURFACE_BATCH) {
        results.extend(surface_batch(on, &pipeline, batch, params).await?);
    }
    Ok(results)
}

async fn surface_batch(
    on: &Device,
    pipeline: &wgpu::ComputePipeline,
    points: &[SurfacePoint],
    params: &[[f32; 4]],
) -> Result<Vec<SurfaceResult>, String> {
    let count = points.len() as u32;
    let groups = count.div_ceil(64);
    let (columns, rows) = (groups.min(65_535), groups.div_ceil(65_535));
    let mut info = Vec::with_capacity(16 + 128);
    for word in [count, columns * 64, 0, 0] {
        info.extend_from_slice(&word.to_le_bytes());
    }
    for slot in 0..8 {
        for value in params.get(slot).copied().unwrap_or([0.0; 4]) {
            info.extend_from_slice(&value.to_le_bytes());
        }
    }
    let mut packed: Vec<f32> = Vec::with_capacity(points.len() * 28);
    for point in points {
        let base = &point.base;
        packed.extend(point.position);
        packed.push(base.occlusion);
        packed.extend(point.normal);
        packed.push(base.emission);
        packed.extend(point.object_position);
        packed.push(base.roughness);
        packed.extend(point.object_normal);
        packed.push(base.metallic);
        packed.extend([point.uv[0], point.uv[1], 0.0, 0.0]);
        packed.extend(base.color);
        packed.extend(base.normal);
        packed.push(0.0);
    }
    let pass = Pass {
        label: "surface_bake",
        info: &info,
        input: bytemuck::cast_slice(&packed),
        bytes: points.len() as u64 * 48,
        groups: (columns, rows),
    };
    dispatch(on, pipeline, pass, |floats| {
        floats
            .as_chunks::<12>()
            .0
            .iter()
            .map(|v| SurfaceResult {
                color: [v[0], v[1], v[2], v[3]],
                normal: [v[4], v[5], v[6]],
                roughness: v[7],
                metallic: v[8],
                emission: v[9],
                occlusion: v[10],
            })
            .collect()
    })
    .await
}

fn runner() -> Box<dyn ShaderRunner> {
    Box::new(GraphShaders::default())
}

inventory::submit! {
    ShaderRunnerRegistration(runner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_shaders_run_per_point_for_bake() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let shaders = GraphShaders::default();
        if shaders.device().is_none() {
            return;
        }
        let code = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.color = vec4<f32>(base.color.rgb * param(0u).x, 1.0);\n    out.roughness = input.uv.x;\n    out.metallic = input.position.y;\n    return out;\n}\n";
        let points: Vec<SurfacePoint> = (0..300)
            .map(|i| SurfacePoint {
                position: [0.0, i as f32, 0.0],
                uv: [i as f32 / 300.0, 0.0],
                base: SurfaceResult {
                    color: [0.5, 0.25, 1.0, 1.0],
                    roughness: 0.9,
                    occlusion: 0.7,
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect();
        let out = pollster::block_on(shaders.run_surface(code, &points, &[[2.0, 0.0, 0.0, 0.0]]))
            .expect("runs");
        assert_eq!(out.len(), 300);
        assert_eq!(out[10].color, [1.0, 0.5, 2.0, 1.0]);
        assert!((out[150].roughness - 0.5).abs() < 1e-6);
        assert_eq!(out[299].metallic, 299.0);
        assert!(
            (out[7].occlusion - 0.7).abs() < 1e-6,
            "untouched values pass through"
        );
        let broken = pollster::block_on(shaders.run_surface(
            "fn surface(input: SurfaceInput) -> f32 { return nope; }",
            &points,
            &[],
        ));
        assert!(broken.unwrap_err().contains("does not compile"));
    }

    #[test]
    fn surface_shaders_call_world_shaders_helpers_in_bake() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let shaders = GraphShaders::default();
        if shaders.device().is_none() {
            return;
        }
        let code = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.roughness = fbm(input.uv * 8.0);\n    out.metallic = value_noise(material_uv(input.position, input.normal) * 3.0);\n    return out;\n}\n";
        let points: Vec<SurfacePoint> = (0..64)
            .map(|i| SurfacePoint {
                position: [i as f32 * 0.37, 0.0, 0.0],
                normal: [0.0, 1.0, 0.0],
                uv: [i as f32 / 64.0, 0.3],
                ..Default::default()
            })
            .collect();
        let out = pollster::block_on(shaders.run_surface(code, &points, &[]))
            .expect("the helpers are there");
        let spread = |values: Vec<f32>| {
            values.iter().copied().fold(f32::MIN, f32::max)
                - values.iter().copied().fold(f32::MAX, f32::min)
        };
        assert!(
            spread(out.iter().map(|r| r.roughness).collect()) > 0.05,
            "fbm varies over the UVs"
        );
        assert!(
            spread(out.iter().map(|r| r.metallic).collect()) > 0.05,
            "noise varies over the surface"
        );
        let own = "fn hash21(p: vec2<f32>) -> f32 { return 0.25; }\nfn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.roughness = hash21(input.uv);\n    return out;\n}\n";
        let out = pollster::block_on(shaders.run_surface(own, &points, &[]))
            .expect("its own hash21 beside the helper's");
        assert_eq!(out[3].roughness, 0.25);
    }

    #[test]
    fn custom_nodes_run_wgsl_on_gpu() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let shaders = GraphShaders::default();
        if shaders.device().is_none() {
            return;
        }
        let a = Picture::filled(8, 4, Vec4::new(1.0, 0.0, 0.0, 1.0));
        let code = "fn shade(uv: vec2<f32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, p: vec4<f32>) -> vec4<f32> {\n    return vec4<f32>(a.x * p.x, uv.x, b.w, 1.0);\n}";
        let shading = Shading {
            key: 1,
            code: code.into(),
            width: 8,
            height: 4,
            inputs: [Some(a.into()), None, None, None],
            params: [0.5, 0.0, 0.0, 0.0],
        };
        let made = shaders.run(shading.clone()).unwrap();
        assert_eq!(
            made.texels[0],
            Vec4::new(0.5, 1.0 / 16.0, 1.0, 1.0),
            "a scaled by p, uv at the texel centre, a missing input is opaque"
        );
        assert_eq!(made.texels[7].y, 15.0 / 16.0);
        let broken = shaders.run(Shading {
            code: "fn shade(uv: vec2<f32>) -> f32 { return nope; }".into(),
            ..shading
        });
        assert!(matches!(broken, Err(Unmade::Failed(error)) if error.contains("does not compile")));
    }
}
