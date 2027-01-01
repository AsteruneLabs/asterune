use std::path::Path;

pub fn write_game(root: &Path, name: &str, places: &[&str]) {
    use crate::project::application;
    asterune_platform::fs::create_dir_all(root).unwrap();
    asterune_platform::fs::write(
        root.join(asterune_game_core::layout::MANIFEST_FILE),
        format!(
            "{{ \"format\": 1, \"projectId\": \"test-{}\", \"name\": \"{name}\", \"start\": \"{}\" }}",
            name.to_lowercase().replace(' ', "-"),
            places.first().copied().unwrap_or("main")
        ),
    )
    .unwrap();
    for key in places {
        let scene = root.join("scenes").join(key);
        asterune_platform::fs::create_dir_all(&scene).unwrap();
        asterune_platform::fs::write(scene.join("scene.json"), "{ \"class\": \"Folder\" }\n")
            .unwrap();
    }
    application::write(
        root,
        &application::AppManifest::new(application::new_project_runtime()),
    )
    .expect("write the runtime");
}

static HELD: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
static RELEASED: std::sync::Condvar = std::sync::Condvar::new();

pub fn hold_scene_loads() -> SceneLoadsHeld {
    *HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    SceneLoadsHeld(())
}

pub struct SceneLoadsHeld(());

impl Drop for SceneLoadsHeld {
    fn drop(&mut self) {
        *HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = false;
        RELEASED.notify_all();
    }
}

pub(crate) fn wait_for_scene_loads() {
    let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while *held {
        held = RELEASED
            .wait(held)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}
