use asterune_platform::time::{Duration, Instant};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::scene::SourceFormat;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Blender {
    pub program: PathBuf,
    pub leading: Vec<String>,
    pub version: String,
}

impl Blender {
    pub fn describe(&self) -> String {
        format!("{} ({})", self.version, self.program.display())
    }
}

const SCRIPT_ERROR_PREFIX: &str = "asterune-import:";

pub fn find() -> Option<Blender> {
    if let Some(explicit) = asterune_env::BLENDER.os() {
        let explicit = PathBuf::from(explicit);
        if let Some(found) = probe(&explicit, &[]) {
            return Some(found);
        }
    }
    let candidates: [(&str, &[&str]); 6] = [
        ("blender", &[]),
        ("/usr/bin/blender", &[]),
        ("/usr/local/bin/blender", &[]),
        (
            "flatpak",
            &[
                "run",
                "--filesystem=host",
                "--filesystem=/tmp",
                "org.blender.Blender",
            ],
        ),
        ("/Applications/Blender.app/Contents/MacOS/Blender", &[]),
        ("/var/lib/flatpak/exports/bin/org.blender.Blender", &[]),
    ];
    candidates
        .into_iter()
        .find_map(|(program, leading)| probe(Path::new(program), leading))
        .or_else(|| {
            let programs = std::env::var_os("ProgramFiles")?;
            installed_on_windows(&Path::new(&programs).join("Blender Foundation"))
                .into_iter()
                .find_map(|program| probe(&program, &[]))
        })
}

fn installed_on_windows(foundation: &Path) -> Vec<PathBuf> {
    let Ok(entries) = asterune_platform::fs::read_dir(foundation) else {
        return Vec::new();
    };
    let mut found: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version = name.strip_prefix("Blender")?.trim();
            let version = version
                .split('.')
                .map(|part| part.parse().ok())
                .collect::<Option<Vec<u32>>>()
                .unwrap_or_default();
            let program = entry.path().join("blender.exe");
            asterune_platform::fs::is_file(&program).then_some((version, program))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, program)| program).collect()
}

fn probe(program: &Path, leading: &[&str]) -> Option<Blender> {
    let output = Command::new(program)
        .args(leading)
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Blender"))?
        .to_owned();
    Some(Blender {
        program: program.to_path_buf(),
        leading: leading.iter().map(|value| (*value).to_owned()).collect(),
        version,
    })
}

fn importer(format: SourceFormat) -> Option<&'static str> {
    match format {
        SourceFormat::Blend => None,
        SourceFormat::Fbx => Some("bpy.ops.import_scene.fbx(filepath=source)"),
        SourceFormat::Collada => Some("bpy.ops.wm.collada_import(filepath=source)"),
        SourceFormat::Usd => Some("bpy.ops.wm.usd_import(filepath=source)"),
        _ => None,
    }
}

pub fn convert(blender: &Blender, source: &Path, format: SourceFormat) -> Result<Vec<u8>> {
    if !format.needs_blender() {
        bail!(
            "{} is read directly and does not need Blender",
            format.label()
        );
    }
    let source = source
        .canonicalize()
        .map(asterune_fs::path::simplified)
        .with_context(|| format!("{} could not be found", source.display()))?;

    let workspace = Workspace::new()?;
    let output = workspace.path.join("import.glb");
    let script_path = workspace.path.join("convert.py");
    asterune_platform::fs::write(&script_path, script(&source, &output, format)?)
        .context("the conversion script could not be written")?;

    let mut command = Command::new(&blender.program);
    command
        .args(&blender.leading)
        .arg("--background")
        .arg("--factory-startup")
        .arg("--python-exit-code")
        .arg("81")
        .arg("--python")
        .arg(&script_path);
    let run = run_with_deadline(command, CONVERT_DEADLINE)
        .with_context(|| format!("{} could not be run", blender.program.display()))?;

    if !run.status.success() {
        let detail = last_meaningful_line(&run.stderr)
            .or_else(|| last_meaningful_line(&run.stdout))
            .unwrap_or_else(|| "no reason given".to_owned());
        bail!(
            "Blender could not convert {}: {detail}",
            source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
    }
    let bytes = crate::read_model_file(&output).with_context(|| {
        format!(
            "Blender produced no output; {} may contain no importable geometry",
            source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
    })?;
    if bytes.is_empty() {
        bail!("Blender wrote an empty model");
    }
    Ok(bytes)
}

const CONVERT_DEADLINE: Duration = Duration::from_secs(10 * 60);
const MAX_CAPTURED_OUTPUT: usize = 1024 * 1024;

struct Run {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_with_deadline(mut command: Command, deadline: Duration) -> Result<Run> {
    use std::io::Read;
    use std::process::Stdio;

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let drain = |stream: Option<std::process::ChildStdout>,
                 err: Option<std::process::ChildStderr>| {
        asterune_platform::thread::Builder::new().spawn(move || {
            let mut kept = Vec::new();
            let mut reader: Box<dyn Read + Send> = match (stream, err) {
                (Some(out), _) => Box::new(out),
                (_, Some(err)) => Box::new(err),
                _ => return kept,
            };
            let mut chunk = [0u8; 8192];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        kept.extend_from_slice(&chunk[..read]);
                        if kept.len() > MAX_CAPTURED_OUTPUT {
                            kept.drain(..kept.len() - MAX_CAPTURED_OUTPUT);
                        }
                    }
                }
            }
            kept
        })
    };
    let stdout = drain(child.stdout.take(), None)?;
    let stderr = drain(None, child.stderr.take())?;

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "Blender did not finish within {} minutes and was stopped",
                deadline.as_secs() / 60
            );
        }
        asterune_platform::thread::sleep(Duration::from_millis(50));
    };
    Ok(Run {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn script(source: &Path, output: &Path, format: SourceFormat) -> Result<String> {
    let source = python_string(source)?;
    let output = python_string(output)?;
    let load = match importer(format) {
        None => "bpy.ops.wm.open_mainfile(filepath=source)\n    # Packed textures have to be on disk for the exporter to see them.\n    try:\n        bpy.ops.file.unpack_all(method='USE_LOCAL')\n    except Exception:\n        pass".to_owned(),
        Some(call) => format!(
            "bpy.ops.wm.read_factory_settings(use_empty=True)\n    {call}"
        ),
    };
    Ok(format!(
        r#"# Written by asterune-mesh-import. Runs under `blender --background --factory-startup`.
import bpy
import sys
from mathutils import Matrix

source = {source}
output = {output}

def editable_meshes():
    return [obj for obj in bpy.context.scene.objects
            if obj.type == 'MESH' and not (obj.library or obj.data.library)]

def settle(obj, posed):
    """Applies the modifiers that shape a mesh, and its rigs' when posed,
    keeping its shape keys: Blender only applies them to a mesh without."""
    bends = [(m, m.show_viewport) for m in obj.modifiers if m.type == 'ARMATURE']
    shaping = [m for m in obj.modifiers if m.type != 'ARMATURE']
    if not (posed or shaping):
        return
    graph = bpy.context.evaluated_depsgraph_get()
    def shown():
        graph.update()
        return bpy.data.meshes.new_from_object(
            obj.evaluated_get(graph), preserve_all_data_layers=True, depsgraph=graph)
    for bend, _ in bends:
        bend.show_viewport = posed
    keys = obj.data.shape_keys
    obj.show_only_shape_key = False
    targets = []
    if keys:
        keys.animation_data_clear()
        targets = [(key, key.name, 0.0 if key.mute else key.value)
                   for key in keys.key_blocks if key != keys.reference_key]
        for key, _, _ in targets:
            key.mute = False
            key.slider_min, key.slider_max = 0.0, 1.0
            key.value = 0.0
    rest = shown()
    moved = []
    for key, name, value in targets:
        key.value = 1.0
        shape = shown()
        key.value = 0.0
        # A modifier that makes other points for it has no offsets to give.
        if len(shape.vertices) == len(rest.vertices):
            points = [0.0] * (3 * len(shape.vertices))
            shape.vertices.foreach_get('co', points)
            moved.append((name, value, points))
        bpy.data.meshes.remove(shape)
    obj.data = rest
    for modifier in shaping:
        obj.modifiers.remove(modifier)
    for bend, visible in bends:
        bend.show_viewport = visible
    if moved:
        obj.shape_key_add(name='Basis', from_mix=False)
    for name, value, points in moved:
        key = obj.shape_key_add(name=name, from_mix=False)
        key.data.foreach_set('co', points)
        key.slider_min, key.slider_max = min(value, 0.0), max(value, 1.0)
        key.value = value

def rest_as_posed(rig):
    """Makes the pose of a rig nothing animates its rest pose, which is what
    a skin is exported in."""
    data = rig.animation_data
    if data and (data.action or data.nla_tracks):
        return
    still = Matrix.Identity(4)
    if all(bone.matrix_basis == still for bone in rig.pose.bones):
        return
    for obj in editable_meshes():
        if any(m.type == 'ARMATURE' and m.object == rig for m in obj.modifiers):
            settle(obj, True)
    bpy.context.view_layer.objects.active = rig
    bpy.ops.object.mode_set(mode='POSE')
    bpy.ops.pose.armature_apply(selected=False)
    bpy.ops.object.mode_set(mode='OBJECT')

def main():
    {load}
    for obj in list(bpy.context.scene.objects):
        if obj.type == 'ARMATURE' and obj.visible_get() and not (obj.library or obj.data.library):
            rest_as_posed(obj)
    shapes = any(obj.data.shape_keys for obj in editable_meshes())
    if shapes:
        for obj in editable_meshes():
            settle(obj, False)
    # glTF has no area-light primitive. Export a punctual proxy with private
    # metadata so our reader can restore the rectangle, rather than losing it.
    for obj in bpy.context.scene.objects:
        if obj.type != 'LIGHT':
            continue
        light = obj.data
        hints = {{'name': obj.name, 'shadows': bool(getattr(light, 'use_shadow', True))}}
        if light.type == 'AREA':
            height = light.size_y if light.shape in ('RECTANGLE', 'ELLIPSE') else light.size
            hints['areaSize'] = [light.size, height]
            proxy = light.copy()
            proxy.type = 'POINT'
            obj.data = proxy
        obj['_asterune_light'] = hints
    bpy.ops.export_scene.gltf(
        filepath=output,
        export_format='GLB',
        export_yup=True,
        export_apply=not shapes,
        export_materials='EXPORT',
        export_cameras=True,
        export_lights=True,
        export_extras=True,
        export_animations=True,
        export_skins=True,
        export_morph=True,
        use_selection=False,
        use_visible=False,
        use_renderable=False,
    )

try:
    main()
except Exception as error:
    sys.stderr.write("{SCRIPT_ERROR_PREFIX} %s\n" % error)
    sys.exit(1)
"#
    ))
}

fn python_string(path: &Path) -> Result<String> {
    let Some(text) = path.to_str() else {
        bail!(
            "{} is not valid UTF-8, and Blender is handed its paths as text",
            path.display()
        );
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    Ok(out)
}

fn last_meaningful_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    if let Some(ours) = text
        .lines()
        .map(str::trim)
        .rfind(|line| line.starts_with(SCRIPT_ERROR_PREFIX))
    {
        return Some(ours[SCRIPT_ERROR_PREFIX.len()..].trim().to_owned());
    }
    text.lines()
        .map(str::trim)
        .rfind(|line| {
            !line.is_empty()
                && !line.starts_with("Blender quit")
                && !line.starts_with("Info:")
                && !line.starts_with("found bundled")
                && !line.starts_with("Read blend:")
                && !line.starts_with("Error: script failed")
        })
        .map(str::to_owned)
}

struct Workspace {
    path: PathBuf,
}

impl Workspace {
    fn new() -> Result<Self> {
        let stamp = asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path = asterune_platform::fs::temp_dir().join(format!(
            "asterune-import-{}-{stamp:x}",
            asterune_platform::process_id()
        ));
        asterune_platform::fs::create_dir_all(&path)
            .with_context(|| format!("{} could not be created", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = asterune_platform::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_installs_are_tried_newest_first() {
        let foundation = asterune_testkit::scratch("blender-foundation");
        for folder in [
            "Blender 3.6",
            "Blender 4.10",
            "Blender 4.2",
            "Blender",
            "Blender 5.0",
        ] {
            asterune_platform::fs::create_dir_all(foundation.join(folder)).unwrap();
            if folder != "Blender 5.0" {
                asterune_platform::fs::write(foundation.join(folder).join("blender.exe"), b"")
                    .unwrap();
            }
        }
        let found = super::installed_on_windows(&foundation);
        let folders: Vec<_> = found
            .iter()
            .map(|program| program.parent().unwrap().file_name().unwrap().to_owned())
            .collect();
        assert_eq!(
            folders,
            ["Blender 4.10", "Blender 4.2", "Blender 3.6", "Blender"]
        );
        asterune_platform::fs::remove_dir_all(foundation).unwrap();
    }

    #[test]
    fn python_string_escapes_path() {
        let path = Path::new("C:\\models\\my \" crate.blend");
        let literal = python_string(path).expect("utf-8");
        assert!(literal.starts_with('"') && literal.ends_with('"'));
        assert!(literal.contains(r"\\models\\"), "{literal}");
        assert!(literal.contains(r#"\""#), "{literal}");
    }

    #[test]
    fn script_includes_paths_and_operator() {
        let script = script(
            Path::new("/tmp/thing.fbx"),
            Path::new("/tmp/out/import.glb"),
            SourceFormat::Fbx,
        )
        .expect("script");
        assert!(script.contains("import_scene.fbx"), "{script}");
        assert!(script.contains("/tmp/out/import.glb"), "{script}");
        assert!(script.contains("export_yup=True"));
    }

    #[test]
    fn blend_uses_open_mainfile() {
        let script = script(
            Path::new("/tmp/thing.blend"),
            Path::new("/tmp/out/import.glb"),
            SourceFormat::Blend,
        )
        .expect("script");
        assert!(script.contains("open_mainfile"), "{script}");
        assert!(!script.contains("read_factory_settings"), "{script}");
    }

    #[test]
    fn bridge_rejects_native_format() {
        let blender = Blender {
            program: PathBuf::from("blender"),
            leading: Vec::new(),
            version: "Blender 4.2".to_owned(),
        };
        let error =
            convert(&blender, Path::new("/tmp/x.obj"), SourceFormat::Obj).expect_err("refused");
        assert!(
            error.to_string().contains("does not need Blender"),
            "{error}"
        );
    }

    #[test]
    fn workspace_removed_on_drop() {
        let path = {
            let workspace = Workspace::new().expect("made");
            let path = workspace.path.clone();
            assert!(path.is_dir());
            path
        };
        assert!(!path.exists(), "the directory should be gone");
    }

    #[test]
    fn last_meaningful_line_skips_blender_noise() {
        let output = b"Read blend: /tmp/x.blend\nsomething went wrong\nBlender quit\n";
        assert_eq!(
            last_meaningful_line(output).as_deref(),
            Some("something went wrong")
        );
    }

    #[test]
    fn script_error_line_preferred() {
        let output = b"asterune-import: Cannot read file /x.blend\n                       Error: script failed, file: '/tmp/a/convert.py', exiting.\n";
        assert_eq!(
            last_meaningful_line(output).as_deref(),
            Some("Cannot read file /x.blend")
        );
    }
}
