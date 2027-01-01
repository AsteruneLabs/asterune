mod eval;
mod export;
mod model;
mod nodes;
mod picture;
mod queue;

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use asterune_core_types::assets::{self, AssetError, AssetKind, AssetPath, ImageGenerator};

pub use eval::{Env, Evaluation, Evaluator, Overrides, parse_color, parse_overrides, resolve};
pub use export::{ExportFormat, export};
pub use model::{
    Export, Graph, MAX_NODES, MAX_SIDE, Node, Parameter, Stop, Value, output_name, surface_map,
};
pub use nodes::{
    Awaited, Category, NODES, NodeDef, ShaderRunner, Shading, SurfacePoint, SurfaceResult, Unmade,
    ValueDef, ValueKind, node_def,
};
pub use picture::Picture;
pub use queue::ShadingQueue;

pub struct ShaderRunnerRegistration(pub fn() -> Box<dyn ShaderRunner>);

inventory::collect!(ShaderRunnerRegistration);

pub fn shader_runner() -> Option<&'static dyn ShaderRunner> {
    static RUNNER: OnceLock<Option<Box<dyn ShaderRunner>>> = OnceLock::new();
    RUNNER
        .get_or_init(|| {
            inventory::iter::<ShaderRunnerRegistration>
                .into_iter()
                .next()
                .map(|registration| (registration.0)())
        })
        .as_deref()
}

thread_local! {
    static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const MAX_DEPTH: usize = 4;

pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    if asterune_texture::is_dds(bytes) {
        let dds = asterune_texture::Dds::parse(bytes).map_err(|error| error.to_string())?;
        let rgba = dds
            .decode(0)
            .ok_or_else(|| format!("{:?} DDS pictures cannot be read here", dds.format))?;
        return Ok(Picture::from_rgba8(dds.width, dds.height, &rgba));
    }
    let image = image::load_from_memory(bytes)
        .map_err(|error| error.to_string())?
        .to_rgba8();
    Ok(Picture::from_rgba8(
        image.width(),
        image.height(),
        image.as_raw(),
    ))
}

pub fn load_project_image(source: &str) -> Result<Picture, Unmade> {
    let depth = DEPTH.with(|depth| depth.get());
    if depth >= MAX_DEPTH {
        return Err(Unmade::Failed(format!(
            "graphs read each other more than {MAX_DEPTH} deep"
        )));
    }
    DEPTH.with(|cell| cell.set(depth + 1));
    let read = assets::read_content(source, AssetKind::Image);
    DEPTH.with(|cell| cell.set(depth));
    Ok(decode(&read?)?)
}

pub async fn load_project_image_when_made(source: &str) -> Result<Picture, String> {
    loop {
        let seen = assets::made_count();
        match load_project_image(source) {
            Ok(picture) => return Ok(picture),
            Err(Unmade::Failed(error)) => return Err(error),
            Err(Unmade::Later) => assets::made_after(seen).await,
        }
    }
}

pub fn evaluate_output(
    graph: &Graph,
    picked: &str,
    evaluator: &mut Evaluator,
    env: &Env,
) -> Result<(Picture, Vec<(u32, String)>), Unmade> {
    let picked = picked.trim_start_matches('#');
    let (name, query) = picked.split_once('?').unwrap_or((picked, ""));
    let output = graph.output_node(name).ok_or_else(|| {
        if name.is_empty() {
            "it has no Output node".to_owned()
        } else {
            format!("it has no output {name}")
        }
    })?;
    let (overrides, size) = parse_overrides(graph, query);
    let size = match size {
        Some(side) => {
            let scale = side as f32 / graph.width.max(graph.height) as f32;
            (
                ((graph.width as f32 * scale).round() as u32).max(1),
                ((graph.height as f32 * scale).round() as u32).max(1),
            )
        }
        None => (graph.width, graph.height),
    };
    let done = evaluator.evaluate(graph, &[output.id], size, &overrides, env);
    if done.waiting.contains(&output.id) {
        return Err(Unmade::Later);
    }
    let picture = done
        .pictures
        .get(&output.id)
        .ok_or_else(|| "the output made nothing".to_owned())?;
    Ok(((**picture).clone(), done.issues))
}

struct Made {
    key: u64,
    bytes: Arc<Vec<u8>>,
}

fn made() -> &'static Mutex<VecDeque<Made>> {
    static MADE: OnceLock<Mutex<VecDeque<Made>>> = OnceLock::new();
    MADE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn evaluator() -> &'static Mutex<Evaluator> {
    static EVALUATORS: OnceLock<[Mutex<Evaluator>; MAX_DEPTH + 1]> = OnceLock::new();
    &EVALUATORS.get_or_init(Default::default)[DEPTH.with(|depth| depth.get())]
}

const KEPT_IMAGES: usize = 24;

fn generate(_path: &AssetPath, bytes: &[u8], picked: &str) -> Result<Vec<u8>, AssetError> {
    let key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        picked.hash(&mut hasher);
        assets::library_generation().hash(&mut hasher);
        assets::touched_count().hash(&mut hasher);
        hasher.finish()
    };
    let found = made().lock().ok().and_then(|made| {
        made.iter()
            .find(|made| made.key == key)
            .map(|made| Arc::clone(&made.bytes))
    });
    if let Some(bytes) = found {
        return Ok(bytes.to_vec());
    }
    let graph = Graph::parse(bytes).map_err(AssetError::Invalid)?;
    let env = Env {
        load: &load_project_image,
        shader: shader_runner(),
    };
    let made_now = match evaluator().try_lock() {
        Ok(mut shared) => evaluate_output(&graph, picked, &mut shared, &env),
        Err(_) => evaluate_output(&graph, picked, &mut Evaluator::new(), &env),
    };
    let (picture, _) = made_now.map_err(|unmade| match unmade {
        Unmade::Later => AssetError::StillMaking,
        Unmade::Failed(error) => AssetError::Invalid(error),
    })?;
    let file = asterune_texture::dds_with_mips(
        asterune_texture::Format::Rgba8,
        picture.width,
        picture.height,
        &picture.to_rgba8(),
    )
    .ok_or_else(|| AssetError::Invalid("could not write the picture".into()))?;
    if let Ok(mut made) = made().lock() {
        made.push_front(Made {
            key,
            bytes: Arc::new(file.clone()),
        });
        made.truncate(KEPT_IMAGES);
    }
    Ok(file)
}

inventory::submit! {
    ImageGenerator { kind: AssetKind::TextureGraph, generate }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"{
        "width": 16, "height": 8,
        "parameters": [{ "name": "Tint", "default": [1, 0, 0, 1] }],
        "nodes": [
            { "id": 1, "kind": "Color", "values": { "color": { "parameter": "Tint" } } },
            { "id": 2, "kind": "Output", "values": { "name": "BaseColor" }, "inputs": { "input": 1 } },
            { "id": 3, "kind": "Invert", "inputs": { "input": 1 } },
            { "id": 4, "kind": "Output", "values": { "name": "Inverse" }, "inputs": { "input": 3 } }
        ]
    }"#;

    static ROOT: Mutex<()> = Mutex::new(());

    static LATER: Mutex<Option<ShadingQueue>> = Mutex::new(None);

    struct AnswersLater;

    impl ShaderRunner for AnswersLater {
        fn run(&self, shading: Shading) -> Result<Picture, Unmade> {
            LATER.lock().unwrap().get_or_insert_default().ask(shading)
        }
    }

    inventory::submit! {
        ShaderRunnerRegistration(|| Box::new(AnswersLater))
    }

    fn make_one() -> bool {
        let mut later = LATER.lock().unwrap();
        let queue = later.get_or_insert_default();
        let Some(asked) = queue.start() else {
            return false;
        };
        let before = asked.inputs[0].as_ref().map_or(0.0, |a| a.texels[0].x);
        queue.finish(Ok(Picture::filled(
            asked.width,
            asked.height,
            glam::Vec4::new(before + 0.4, 0.0, 0.0, 1.0),
        )));
        true
    }

    #[test]
    fn graph_evaluation_waits_for_pending_dependency() {
        let _root = ROOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = asterune_platform::fs::temp_dir().join(format!(
            "texgraph-later-{}",
            asterune_platform::process_id()
        ));
        let folder = root.join("TextureGraphs");
        asterune_platform::fs::create_dir_all(&folder).unwrap();
        asterune_platform::fs::write(
            folder.join("Inner.texgraph"),
            r#"{ "width": 4, "height": 4, "nodes": [
                { "id": 1, "kind": "Custom" },
                { "id": 2, "kind": "Custom", "inputs": { "a": 1 } },
                { "id": 3, "kind": "Output", "inputs": { "input": 2 } } ] }"#,
        )
        .unwrap();
        asterune_platform::fs::write(
            folder.join("Outer.texgraph"),
            r#"{ "width": 4, "height": 4, "nodes": [
                { "id": 1, "kind": "Image", "values": { "image": "asset://TextureGraphs/Inner.texgraph" } },
                { "id": 2, "kind": "Invert", "inputs": { "input": 1 } },
                { "id": 3, "kind": "Output", "inputs": { "input": 2 } } ] }"#,
        )
        .unwrap();
        assets::set_project_root(Some(root.clone()));
        let outer = "asset://TextureGraphs/Outer.texgraph";
        let seen = assets::made_count();
        assert_eq!(
            assets::read_content(outer, AssetKind::Image).unwrap_err(),
            AssetError::StillMaking
        );
        assert_eq!(assets::made_count(), seen);

        let gpu = asterune_platform::thread::spawn(|| {
            let mut made = 0;
            for _ in 0..200 {
                made += usize::from(make_one());
                asterune_platform::thread::sleep(std::time::Duration::from_millis(1));
            }
            made
        });
        let picture = pollster::block_on(load_project_image_when_made(outer)).unwrap();
        let texel = picture.texels[0];
        assert!((texel.x - 0.2).abs() < 0.01, "1 - (0.4 + 0.4): {texel}");
        assert_eq!(gpu.join().unwrap(), 2, "each node is made once");
        assets::set_project_root(None);
        let _ = asterune_platform::fs::remove_dir_all(root);
    }

    #[test]
    fn graph_references_read_as_images_anywhere() {
        let _root = ROOT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = asterune_platform::fs::temp_dir()
            .join(format!("texgraph-{}", asterune_platform::process_id()));
        let folder = root.join("TextureGraphs");
        asterune_platform::fs::create_dir_all(&folder).unwrap();
        asterune_platform::fs::write(folder.join("Tile.texgraph"), GRAPH).unwrap();
        assets::set_project_root(Some(root.clone()));

        let first = |reference: &str| {
            let bytes = assets::read_content(reference, AssetKind::Image)
                .unwrap_or_else(|error| panic!("{reference}: {error}"));
            let picture = decode(&bytes).unwrap();
            (picture.width, picture.height, picture.texels[0])
        };
        let (width, height, texel) = first("asset://TextureGraphs/Tile.texgraph");
        assert_eq!((width, height), (16, 8));
        assert_eq!(
            texel,
            glam::Vec4::new(1.0, 0.0, 0.0, 1.0),
            "the first output, the default tint"
        );
        assert_eq!(
            first("asset://TextureGraphs/Tile.texgraph#Inverse").2,
            glam::Vec4::new(0.0, 1.0, 1.0, 1.0)
        );
        assert_eq!(
            first("asset://TextureGraphs/Tile.texgraph#BaseColor?Tint=0000ff").2,
            glam::Vec4::new(0.0, 0.0, 1.0, 1.0),
            "a use's own tint"
        );
        let (width, height, _) = first("asset://TextureGraphs/Tile.texgraph#BaseColor?size=4");
        assert_eq!((width, height), (4, 2), "a size keeps the shape");

        let missing = assets::read_content(
            "asset://TextureGraphs/Tile.texgraph#Roughness",
            AssetKind::Image,
        )
        .unwrap_err();
        assert!(
            missing.to_string().contains("no output Roughness"),
            "{missing}"
        );
        assert!(
            assets::AssetPath::parse("asset://Images/a.png#x").is_err(),
            "only graphs take an output"
        );
        assert!(assets::names_entry(
            "asset://TextureGraphs/Tile.texgraph#Inverse",
            "asset://TextureGraphs/Tile.texgraph"
        ));

        asterune_platform::fs::write(
            folder.join("Reader.texgraph"),
            r#"{ "width": 4, "height": 4, "nodes": [
                { "id": 1, "kind": "Image", "values": { "image": "asset://TextureGraphs/Tile.texgraph#Inverse" } },
                { "id": 2, "kind": "Output", "inputs": { "input": 1 } } ] }"#,
        )
        .unwrap();
        assert_eq!(
            first("asset://TextureGraphs/Reader.texgraph").2,
            glam::Vec4::new(0.0, 1.0, 1.0, 1.0)
        );
        assets::set_project_root(None);
        let _ = asterune_platform::fs::remove_dir_all(root);
    }
}
