use asterune_game_core::instance::ClassId;
use asterune_game_core::native::{App, CoreScript, ResMut, Result, Role, Stage, WorldEdit};
use asterune_game_core::world_api::{KeyframeSequence, WorldError};

pub const SCRIPT: CoreScript = CoreScript {
    id: "character/Clips",
    package: Some("@asterune/character"),
    parent: None,
    roles: &[Role::Server, Role::Client],
    install,
    source: include_str!("character_clips.rs"),
};

pub const ASTRA_TWIN: &str =
    include_str!("../../../../engine/packages/asterune/character/Shared/Clips.astra");

pub const CLIPS_SCENE: &str = "@asterune/character:Animations";

pub const CLIP_PREFIX: &str = "character/";

fn install(app: &mut App) -> Result {
    app.insert_snapshot_resource("core.Clips", Clips::default());
    app.add_system("core.Clips", Stage::Input, register)?;
    Ok(())
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Clips {
    registered: bool,
}

fn register(mut scene: WorldEdit, mut clips: ResMut<Clips>) -> Result {
    if clips.registered {
        return Ok(());
    }
    clips.registered = true;
    let holder = scene.instantiate_scene(CLIPS_SCENE, None, None)?;
    let service = scene
        .read()
        .service(ClassId::Animations)
        .ok_or(WorldError::Refused {
            operation: "character/Clips",
            reason: "the game has no Animations service".into(),
        })?;
    let sequences: Vec<_> = scene
        .read()
        .get_children(holder)
        .into_iter()
        .filter_map(|child| scene.read().cast::<KeyframeSequence>(child))
        .collect();
    for sequence in sequences {
        let name = scene.read().instance(sequence)?.name();
        scene
            .animations_mut(service)?
            .register(sequence, Some(format!("{CLIP_PREFIX}{name}")))?;
    }
    Ok(())
}

pub fn shipped() -> Option<std::sync::Arc<asterune_game_core::scene::SceneTemplate>> {
    use asterune_game_core::scene::live::SceneSource;
    asterune_game_core::scene::live::BundledScenes
        .read(CLIPS_SCENE)
        .ok()
}

pub fn shipped_names() -> Vec<String> {
    use std::hash::{Hash, Hasher};

    let scene_key = shipped_scene_key();
    static MEMORY: std::sync::Mutex<Option<(u64, Vec<String>)>> = std::sync::Mutex::new(None);
    if let Some(key) = scene_key
        && let Ok(guard) = MEMORY.lock()
        && let Some((cached_key, names)) = guard.as_ref()
        && *cached_key == key
    {
        return names.clone();
    }
    let cache_path = scene_key.map(|key| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        asterune_fs::cache::dir("shipped-clips").join(format!("{:016x}.txt", hasher.finish()))
    });
    if let Some(path) = &cache_path
        && let Ok(text) = std::fs::read_to_string(path)
        && !text.is_empty()
    {
        let names: Vec<String> = text.lines().map(str::to_owned).collect();
        if let Some(key) = scene_key
            && let Ok(mut guard) = MEMORY.lock()
        {
            *guard = Some((key, names.clone()));
        }
        return names;
    }
    let Some(template) = shipped() else {
        return Vec::new();
    };
    let names: Vec<String> = template
        .arena
        .children(template.root)
        .into_iter()
        .filter_map(|id| template.arena.get(id))
        .filter(|node| node.class == ClassId::KeyframeSequence)
        .map(|node| node.name.clone())
        .collect();
    if let Some(key) = scene_key
        && let Ok(mut guard) = MEMORY.lock()
    {
        *guard = Some((key, names.clone()));
    }
    if let Some(path) = &cache_path
        && let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let payload = names.join("\n");
        let _ = asterune_fs::atomic::Options::default()
            .sync(false)
            .write(path, payload.as_bytes());
        asterune_fs::cache::prune(dir, path, 16);
    }
    names
}

fn shipped_scene_key() -> Option<u64> {
    use std::hash::{Hash, Hasher};

    let (pkg_name, inner) = CLIPS_SCENE.split_once(':')?;
    let parsed = asterune_game_core::packages::PackageName::parse(pkg_name).ok()?;
    let scenes = asterune_game_core::packages::store::bundled_dir(&parsed)
        .join(asterune_game_core::layout::SCENES_DIRECTORY);
    let flat = scenes.join(format!("{inner}.json"));
    let folder = scenes.join(inner);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if asterune_platform::fs::is_file(&flat) {
        let meta = std::fs::metadata(&flat).ok()?;
        flat.hash(&mut hasher);
        meta.len().hash(&mut hasher);
        meta.modified().ok()?.hash(&mut hasher);
        return Some(hasher.finish());
    }
    if asterune_platform::fs::is_dir(&folder) {
        let mut stack = vec![folder];
        let mut paths = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).ok()?.flatten() {
                let p = entry.path();
                if asterune_platform::fs::is_dir(&p) {
                    stack.push(p);
                } else {
                    paths.push(p);
                }
            }
        }
        paths.sort();
        if paths.is_empty() {
            return None;
        }
        for p in paths {
            let meta = std::fs::metadata(&p).ok()?;
            p.hash(&mut hasher);
            meta.len().hash(&mut hasher);
            meta.modified().ok()?.hash(&mut hasher);
        }
        return Some(hasher.finish());
    }
    None
}
