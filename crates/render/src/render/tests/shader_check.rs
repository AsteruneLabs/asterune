use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{LazyLock, Mutex};

use naga::back::{hlsl, msl, spv};
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use rayon::prelude::*;

use crate::render::geometry::impostors::IMPOSTOR_CAPTURE_SAMPLES;
use crate::render::gfx::{Gfx, device::open_device};

pub(in crate::render) struct OnDemand(pub(in crate::render) fn(&Gfx));

inventory::collect!(OnDemand);

static RECORDED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

pub(in crate::render) fn record(descriptor: &wgpu::ShaderModuleDescriptor<'_>) {
    if let wgpu::ShaderSource::Wgsl(source) = &descriptor.source {
        let label = descriptor.label.unwrap_or_default().to_owned();
        RECORDED.lock().unwrap().insert(source.to_string(), label);
    }
}

struct Shader {
    label: String,
    source: String,
}

static SHADERS: LazyLock<Vec<Shader>> = LazyLock::new(|| {
    for method in ["taa", "msaa", "msaa_taa"] {
        let _ = crate::render::forget_sampling();
        crate::settings::store("antiAliasing", method.into());
        let gfx = renderer_without_gpu();
        for OnDemand(build) in inventory::iter::<OnDemand> {
            build(&gfx);
        }
    }
    std::mem::take(&mut *RECORDED.lock().unwrap())
        .into_iter()
        .map(|(source, label)| Shader { label, source })
        .collect()
});

fn renderer_without_gpu() -> Gfx {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::NOOP,
        backend_options: wgpu::BackendOptions {
            noop: wgpu::NoopBackendOptions {
                enable: true,
                // The noop adapter reports that it supports no texture format.
                features: Some(
                    wgpu::Features::all()
                        - wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
                ),
                ..Default::default()
            },
            ..Default::default()
        },
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = open_device(&adapter).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    Gfx::new_on_device(None, instance, adapter, device, queue, None, 64, 64, format).unwrap()
}

impl Shader {
    fn parse(&self) -> Result<(naga::Module, ModuleInfo), String> {
        let module = naga::front::wgsl::parse_str(&self.source)
            .map_err(|error| error.emit_to_string(&self.source))?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .map_err(|error| error.emit_to_string(&self.source))?;
        Ok((module, info))
    }
}

fn override_values(name: &str, kind: &naga::TypeInner) -> Vec<f64> {
    match (name, kind) {
        (_, naga::TypeInner::Scalar(naga::Scalar::BOOL)) => vec![0.0, 1.0],
        ("CAPTURE_SAMPLE", _) => (0..IMPOSTOR_CAPTURE_SAMPLES).map(f64::from).collect(),
        _ => panic!("list the values the renderer gives the override {name}"),
    }
}

fn constant_choices(module: &naga::Module) -> Vec<naga::back::PipelineConstants> {
    let mut choices = vec![naga::back::PipelineConstants::default()];
    for (_, constant) in module.overrides.iter() {
        let name = constant.name.as_ref().expect("WGSL names every override");
        let values = override_values(name, &module.types[constant.ty].inner);
        choices = choices
            .iter()
            .flat_map(|choice| {
                values.iter().map(|value| {
                    let mut choice = choice.clone();
                    choice.insert(name.clone(), *value);
                    choice
                })
            })
            .collect();
    }
    choices
}

fn assert_entry_points(
    check: impl Fn(&naga::Module, &ModuleInfo, &naga::EntryPoint, &str) -> Result<(), String> + Sync,
) {
    let failures: Vec<String> = SHADERS
        .par_iter()
        .enumerate()
        .flat_map(|(index, shader)| {
            let label = &shader.label;
            let (module, info) = match shader.parse() {
                Ok(parsed) => parsed,
                Err(error) => return vec![format!("{label}: {error}")],
            };
            let constants = constant_choices(&module);
            let check = |entry: &naga::EntryPoint| {
                for (choice, constants) in constants.iter().enumerate() {
                    let (module, info) = naga::back::pipeline_constants::process_overrides(
                        &module,
                        &info,
                        Some((entry.stage, &entry.name)),
                        constants,
                    )
                    .map_err(|error| error.to_string())?;
                    let file = format!("{index}-{label}-{}-{choice}", entry.name);
                    check(&module, &info, entry, &file)
                        .map_err(|error| format!("{constants:?}: {error}"))?;
                }
                Ok::<_, String>(())
            };
            module
                .entry_points
                .par_iter()
                .filter_map(|entry| Some((&entry.name, check(entry).err()?)))
                .map(|(name, error)| format!("{label} {name}: {error}"))
                .collect()
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn to_hlsl(
    module: &naga::Module,
    info: &ModuleInfo,
    entry: &naga::EntryPoint,
) -> Result<(String, String), String> {
    let options = hlsl::Options {
        shader_model: hlsl::ShaderModel::V6_5,
        ..Default::default()
    };
    let pipeline = hlsl::PipelineOptions {
        entry_point: Some((entry.stage, entry.name.clone())),
        ..Default::default()
    };
    let mut text = String::new();
    let written = hlsl::Writer::new(&mut text, &options, &pipeline)
        .write(module, info, None)
        .map_err(|error| error.to_string())?;
    let name = written
        .entry_point_names
        .into_iter()
        .next()
        .ok_or("no entry point was written")?
        .map_err(|error| error.to_string())?;
    Ok((name, text))
}

#[test]
fn every_shader_file_is_checked() {
    let unchecked: Vec<&str> = asterune_shaders::builtins()
        .iter()
        .filter(|(id, text)| {
            let text = text.replace("//REFLECTIONS ", "");
            !id.ends_with("_absent") && !SHADERS.iter().any(|shader| shader.source.contains(&text))
        })
        .map(|(id, _)| *id)
        .collect();
    assert!(
        unchecked.is_empty(),
        "build these shaders' pipelines with check_on_demand!: {unchecked:?}"
    );
}

#[test]
fn shaders_translate_for_every_backend() {
    assert_entry_points(|module, info, entry, _| {
        let spirv = spv::PipelineOptions {
            shader_stage: entry.stage,
            entry_point: entry.name.clone(),
        };
        spv::write_vec(module, info, &Default::default(), Some(&spirv))
            .map_err(|error| format!("SPIR-V: {error}"))?;
        let options = msl::Options {
            lang_version: (2, 4),
            ..Default::default()
        };
        let metal = msl::PipelineOptions {
            entry_point: Some((entry.stage, entry.name.clone())),
            ..Default::default()
        };
        msl::write_string(module, info, &options, &metal)
            .map_err(|error| format!("Metal: {error}"))?;
        to_hlsl(module, info, entry).map_err(|error| format!("HLSL: {error}"))?;
        Ok(())
    });
}

#[test]
#[ignore = "needs dxc; run engine/scripts/check-shaders.mjs"]
fn shaders_compile_for_direct3d() {
    let dxc = std::env::var_os("DXC").expect("DXC names the dxc executable");
    let folder = asterune_testkit::scratch("direct3d-shaders");
    assert_entry_points(|module, info, entry, file| {
        let (name, text) = to_hlsl(module, info, entry)?;
        let file = folder.join(file).with_extension("hlsl");
        std::fs::write(&file, text).unwrap();
        let stage = match entry.stage {
            naga::ShaderStage::Vertex => "vs",
            naga::ShaderStage::Fragment => "ps",
            naga::ShaderStage::Compute => "cs",
            stage => return Err(format!("no Direct3D profile for {stage:?}")),
        };
        // The arguments wgpu compiles with.
        let output = Command::new(&dxc)
            .args(["-E", &name, "-T", &format!("{stage}_6_5")])
            .args(["-HV", "2018", "-no-warnings", "-Ges", "-Fo", "/dev/null"])
            .arg(&file)
            .output()
            .unwrap();
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    });
}
