use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
pub use asterune_bridge::launch::{Launch, StudioLink};
use asterune_engine::player;
use asterune_engine::player::{
    ASSETS_DIRECTORY, GAME_FILE, MANIFEST_FILE, PLACE_FILE, PlayerManifest,
};
use asterune_game_core::capabilities::ShippedScripts;
use asterune_game_core::{ConsoleAccess, assets, game};

pub trait LaunchExt: Sized {
    fn from_environment() -> Result<Self>;
    fn found_in(directory: &Path) -> Result<Self>;
    fn config(&self) -> Result<asterune_engine::EngineConfig>;
    fn exported_code(&self) -> Option<String>;
}

pub fn check_build(mine: Option<&str>, exported: Option<&str>) -> Result<()> {
    let short = |id: &str| {
        id.trim_start_matches("sha256:")
            .chars()
            .take(12)
            .collect::<String>()
    };
    match (mine, exported) {
        (Some(mine), Some(exported)) if mine != exported => bail!(
            "this game's content is from another build of it ({}; this app is {}): reinstall the game",
            short(exported),
            short(mine)
        ),
        (None, Some(_)) => bail!(
            "this content is a Rust game's: it plays in the game's own app, not Asterune's player"
        ),
        _ => Ok(()),
    }
}

impl LaunchExt for Launch {
    fn exported_code(&self) -> Option<String> {
        let directory = self.game.parent()?;
        PlayerManifest::read(&directory.join(MANIFEST_FILE))
            .ok()?
            .code_id
    }

    fn from_environment() -> Result<Self> {
        use asterune_env::{ANDROID_FILES, ANDROID_LAUNCH};
        if let Some(path) = ANDROID_LAUNCH.path() {
            return Launch::read(&path);
        }
        let files = ANDROID_FILES.path().ok_or_else(|| {
            anyhow!(
                "no {} and no {}: nothing says what to play",
                ANDROID_LAUNCH.name(),
                ANDROID_FILES.name()
            )
        })?;
        Self::found_in(&files)
    }

    fn found_in(directory: &Path) -> Result<Self> {
        let launch_file = directory.join("launch.json");
        if launch_file.is_file() {
            return Launch::read(&launch_file);
        }
        let manifest_file = directory.join(MANIFEST_FILE);
        if manifest_file.is_file() {
            let manifest = PlayerManifest::read(&manifest_file)?;
            let assets = manifest
                .assets
                .as_ref()
                .map(|assets| directory.join(assets));
            return Ok(Launch {
                name: manifest.name.clone(),
                game: directory.join(&manifest.game),
                assets: assets.filter(|assets| assets.is_dir()),
                place: manifest.start_place.clone(),
                ..Launch::default()
            });
        }
        let game = [GAME_FILE, PLACE_FILE]
            .into_iter()
            .map(|name| directory.join(name))
            .find(|path| path.is_file())
            .ok_or_else(|| {
                anyhow!(
                    "nothing to play: no launch.json, {} or {} in {}",
                    GAME_FILE,
                    PLACE_FILE,
                    directory.display()
                )
            })?;
        let assets = directory.join(ASSETS_DIRECTORY);
        Ok(Self {
            name: String::new(),
            game,
            assets: assets.is_dir().then_some(assets),
            ..Self::default()
        })
    }

    fn config(&self) -> Result<asterune_engine::EngineConfig> {
        let bytes = std::fs::read(&self.game)
            .with_context(|| format!("failed to read the game at {}", self.game.display()))?;
        let extension = self
            .game
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let bundled = match extension.as_deref() {
            Some("astg") => true,
            Some("astx") => false,
            _ => bail!(
                "{} is not a game (.astg) or a place (.astx)",
                self.game.display()
            ),
        };
        let name = if bundled {
            game::load_bundle(&bytes)
                .map_err(|error| anyhow!("{} would not load: {error}", self.game.display()))?
                .manifest
                .name
        } else if self.name.trim().is_empty() {
            "Game".to_owned()
        } else {
            self.name.clone()
        };
        assets::set_project_root(
            self.assets
                .as_ref()
                .filter(|assets| assets.is_dir())
                .cloned(),
        );
        let manifest = self
            .game
            .parent()
            .map(|directory| (directory, directory.join(MANIFEST_FILE)))
            .filter(|(_, file)| file.is_file())
            .and_then(|(directory, file)| {
                PlayerManifest::read(&file)
                    .ok()
                    .map(|manifest| (directory.to_path_buf(), manifest))
            });
        let application = match &manifest {
            Some((directory, manifest)) => manifest.application_from(directory),
            None => asterune_engine::ApplicationMetadata {
                application_id: player::derived_application_id(&name),
                display_name: name.clone(),
                version: "1.0.0".to_owned(),
                vendor: None,
                icon: None,
                build_id: None,
            },
        };
        let (keep_profile, keep_storage) = match &manifest {
            Some((_, manifest)) => (
                self.keep_data || manifest.local_profile,
                self.keep_data || manifest.local_storage,
            ),
            None => (self.keep_data, self.keep_data),
        };
        let system = match &manifest {
            Some((_, manifest)) => asterune_engine::SystemOptions {
                capabilities: manifest.capabilities.clone(),
                shipped: ShippedScripts::of_export(
                    manifest.shipped_scripts.as_deref(),
                    self.connect.is_none(),
                ),
                ..Default::default()
            },
            None => asterune_engine::SystemOptions {
                shipped: if self.untrusted {
                    ShippedScripts::Untrusted
                } else {
                    ShippedScripts::All
                },
                ..Default::default()
            },
        };
        Ok(asterune_engine::EngineConfig {
            system,
            restore: None,
            shaders: Vec::new(),
            snapshot_request: None,
            native: None,
            console: Some(if self.studio.is_some() {
                ConsoleAccess::Full
            } else if let Some((_, manifest)) = &manifest {
                manifest.console
            } else if asterune_game_core::devtools::available() {
                ConsoleAccess::Full
            } else {
                ConsoleAccess::Log
            }),
            vr: None,
            vr_required: false,
            launch: asterune_engine::GameLaunch {
                game_name: name,
                place_astx: (!bundled).then(|| bytes.clone()),
                game_astg: bundled.then_some(bytes),
                start_place: self.place.clone(),
                script_source: Some(String::new()),
                join_payload: Default::default(),
                packages: None,
            },
            application: Some(application),
            player: asterune_engine::LocalPlayer::Standalone { keep_profile },
            networking: match &self.connect {
                Some(endpoint) => asterune_engine::NetworkConfig::open(endpoint),
                None => asterune_engine::NetworkConfig::offline(),
            },
            providers: asterune_engine::local_providers(None, keep_storage),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        asterune_testkit::scratch(&format!("android-{name}"))
    }

    #[test]
    fn launch_file_round_trips() {
        let dir = scratch("roundtrip");
        let mut launch = Launch {
            name: "Tower".into(),
            game: dir.join("game.astg"),
            place: Some("lobby".into()),
            studio: Some(StudioLink {
                address: "10.0.2.2:47460".into(),
                run: "r1".into(),
                token: "secret".into(),
                ..StudioLink::default()
            }),
            ..Launch::default()
        };
        launch
            .env
            .insert(asterune_env::LOG_PIPE.name().into(), "abc".into());
        launch.write(&dir.join("launch.json")).unwrap();
        assert_eq!(Launch::found_in(&dir).unwrap(), launch);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dropped_game_is_found() {
        let dir = scratch("dropped");
        assert!(
            Launch::found_in(&dir)
                .unwrap_err()
                .to_string()
                .contains("nothing to play")
        );
        std::fs::write(dir.join("place.astx"), b"").unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let launch = Launch::found_in(&dir).unwrap();
        assert_eq!(launch.game, dir.join("place.astx"));
        assert_eq!(launch.assets, Some(dir.join("assets")));
        std::fs::write(dir.join("game.astg"), b"").unwrap();
        assert_eq!(
            Launch::found_in(&dir).unwrap().game,
            dir.join("game.astg"),
            "a bundle wins"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exported_game_loads_from_manifest() {
        let dir = scratch("exported");
        let mut manifest = asterune_engine::player::PlayerManifest::new("Tower", "Tower.astg");
        manifest.assets = Some("assets".into());
        manifest.start_place = Some("lobby".into());
        manifest.local_storage = true;
        std::fs::write(
            dir.join(asterune_engine::player::MANIFEST_FILE),
            manifest.to_json(),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let launch = Launch::found_in(&dir).unwrap();
        assert_eq!(launch.game, dir.join("Tower.astg"));
        assert_eq!(launch.assets, Some(dir.join("assets")));
        assert_eq!(launch.place.as_deref(), Some("lobby"));
        assert!(
            !launch.keep_data,
            "the manifest says what is kept, one thing at a time"
        );
        assert_eq!(launch.name, "Tower");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn studio_run_enables_full_console() {
        let dir = scratch("console");
        std::fs::write(dir.join(PLACE_FILE), b"").unwrap();
        let mut manifest = PlayerManifest::new("Tower", PLACE_FILE);
        for access in [ConsoleAccess::Log, ConsoleAccess::Full, ConsoleAccess::Off] {
            manifest.console = access;
            std::fs::write(dir.join(MANIFEST_FILE), manifest.to_json()).unwrap();
            let launch = Launch::found_in(&dir).unwrap();
            assert_eq!(launch.config().unwrap().console, Some(access));
            let linked = Launch {
                studio: Some(StudioLink::default()),
                ..launch
            };
            assert_eq!(linked.config().unwrap().console, Some(ConsoleAccess::Full));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn studio_run_preserves_project_trust() {
        let dir = scratch("trust");
        std::fs::write(dir.join(PLACE_FILE), b"").unwrap();
        for (untrusted, shipped) in [
            (true, ShippedScripts::Untrusted),
            (false, ShippedScripts::All),
        ] {
            let launch = Launch {
                game: dir.join(PLACE_FILE),
                untrusted,
                studio: Some(StudioLink::default()),
                ..Launch::default()
            };
            assert_eq!(launch.config().unwrap().system.shipped, shipped);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exported_game_uses_manifest_permissions() {
        use asterune_game_core::capabilities::{Capabilities, Capability, script_hash};
        let dir = scratch("grants");
        std::fs::write(dir.join(PLACE_FILE), b"").unwrap();
        let mut manifest = PlayerManifest::new("Tower", PLACE_FILE);
        manifest.capabilities = Capabilities::none().with(Capability::ClientHttp);
        manifest.shipped_scripts = Some(vec![script_hash(b"compiled by the export")]);
        std::fs::write(dir.join(MANIFEST_FILE), manifest.to_json()).unwrap();
        let launch = Launch::found_in(&dir).unwrap();
        let system = launch.config().unwrap().system;
        assert_eq!(system.capabilities, manifest.capabilities);
        assert!(system.shipped.runs_compiled("compiled by the export"));
        assert!(!system.shipped.contains(&script_hash(b"a server's script")));

        manifest.shipped_scripts = None;
        std::fs::write(dir.join(MANIFEST_FILE), manifest.to_json()).unwrap();
        let compiled = |connect: Option<&str>| {
            let launch = Launch {
                connect: connect.map(str::to_owned),
                ..Launch::found_in(&dir).unwrap()
            };
            launch.config().unwrap().system.shipped.runs_compiled("any")
        };
        assert!(compiled(None), "offline, all of it is the export's");
        assert!(!compiled(Some("play.example:7777")), "a server's is not");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_games_and_places_are_played() {
        let dir = scratch("kinds");
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        let launch = Launch {
            game: dir.join("notes.txt"),
            ..Launch::default()
        };
        assert!(
            launch
                .config()
                .unwrap_err()
                .to_string()
                .contains("is not a game")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
