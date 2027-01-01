use std::path::{Path, PathBuf};

use asterune_build::native::astra_modules;
use asterune_game_core::providers::NativeModules;

pub fn for_playtest(root: &Path) -> NativeModules {
    if built(root) {
        load(root)
    } else {
        NativeModules::default()
    }
}

pub fn server_list(root: &Path) -> Option<PathBuf> {
    use asterune_core_types::natives::{LIST_FILE, NativeLibrary, platform_key, write_list};
    if !built(root) {
        return None;
    }
    let folder = root.join(astra_modules::OUTPUT_DIR);
    let platform = platform_key()?;
    let libraries: Vec<NativeLibrary> = astra_modules::read_list(root)
        .into_iter()
        .filter_map(|module| {
            let file = module
                .library
                .strip_prefix(&folder)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            Some(NativeLibrary {
                name: module.name,
                platform: platform.to_owned(),
                file,
                sha256: module.sha256,
            })
        })
        .collect();
    let list = folder.join(format!("server-{LIST_FILE}"));
    match write_list(&list, &libraries) {
        Ok(()) => Some(list),
        Err(error) => {
            tracing::error!("Native modules for the server: {}: {error}", list.display());
            None
        }
    }
}

fn built(root: &Path) -> bool {
    let sources = match astra_modules::discover(root) {
        Ok(sources) => sources,
        Err(error) => {
            tracing::error!("Native modules: {error}");
            return false;
        }
    };
    if sources.is_empty() {
        return false;
    }
    if !crate::code::trust::trusted(root) {
        tracing::error!(
            "Native modules run project Rust code. Turn on Project Settings → Capabilities → Trust this project to load them"
        );
        return false;
    }
    build(root);
    true
}

fn build(root: &Path) {
    let sdk = match asterune_build::native::Sdk::locate() {
        Ok(sdk) => sdk,
        Err(error) => {
            tracing::error!("Failed to build native modules: {error}");
            return;
        }
    };
    let started = asterune_platform::time::Instant::now();
    let options = asterune_build::native::BuildOptions {
        status: asterune_build::native::CargoStatus::Events,
        background: true,
        ..Default::default()
    };
    let built = astra_modules::build_all(root, &sdk, &options, |module, event| {
        if let asterune_build::native::BuildEvent::Diagnostic(diagnostic) = event {
            match diagnostic.level {
                asterune_build::native::Level::Error => {
                    tracing::error!("native/{module}: {}", diagnostic.headline());
                }
                asterune_build::native::Level::Warning => {
                    tracing::warn!("native/{module}: {}", diagnostic.headline());
                }
                _ => {}
            }
        }
    });
    match built {
        Ok(built) => tracing::info!(
            "Native modules built in {:.1} s: {}",
            started.elapsed().as_secs_f32(),
            built
                .iter()
                .map(|module| module.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err(error) => tracing::error!("{error}. Using the last successful build"),
    }
}

pub fn load(root: &Path) -> NativeModules {
    let listed: Vec<(String, PathBuf, Option<String>)> = astra_modules::read_list(root)
        .into_iter()
        .map(|module| (module.name, module.library, Some(module.sha256)))
        .collect();
    let (modules, errors) = NativeModules::load(&listed);
    for error in errors {
        tracing::error!("{error}");
    }
    modules
}
