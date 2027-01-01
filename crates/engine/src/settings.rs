use serde_json::{Value, json};

#[cfg(test)]
pub(crate) use asterune_player_meta::directory_for;
pub use asterune_render::settings::player;
pub(crate) use asterune_render::settings::{
    ClientSettings, QualityProfile, application, application_directory, current, set_application,
    store, stored_json,
};

pub(crate) fn value_json(value: &asterune_game_core::CoreSettingValue) -> Value {
    match value {
        asterune_game_core::CoreSettingValue::Bool(value) => json!(value),
        asterune_game_core::CoreSettingValue::Number(value) => json!(value),
        asterune_game_core::CoreSettingValue::Text(value) => json!(value),
    }
}

pub fn store_requested(world: &mut asterune_game_core::World) -> Option<ClientSettings> {
    let mut changed = None;
    for request in world.take_core_settings() {
        if let Some(settings) = store(&request.name, value_json(&request.value)) {
            changed = Some(settings);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_directory_per_game() {
        use crate::ApplicationMetadata;
        let directory = super::directory_for;
        let game = |id: &str| ApplicationMetadata {
            application_id: id.to_owned(),
            display_name: id.to_owned(),
            version: "1.0.0".to_owned(),
            vendor: None,
            icon: None,
            build_id: None,
        };
        let one = directory(&game("com.example.tower")).expect("a home directory");
        let two = directory(&game("com.example.cold")).expect("a home directory");
        let client = directory(&ApplicationMetadata::asterune_client()).expect("a home directory");
        assert_ne!(one, two, "two games share a settings directory");
        assert_ne!(
            one, client,
            "a game writes into the Asterune client's directory"
        );
        assert!(
            one.ends_with("com.example.tower")
                || one.to_string_lossy().contains("com.example.tower")
        );
        assert!(ApplicationMetadata::asterune_client().is_asterune_client());
    }
}

pub mod profile {
    use std::path::PathBuf;

    use serde::{Deserialize, Serialize};

    pub const DEFAULT_NAME: &str = "Player";
    pub const DEFAULT_USER_ID: i64 = 0;

    const FILE: &str = "profile.json";

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct LocalProfile {
        pub schema_version: u16,
        pub display_name: String,
        pub local_id: i64,
    }

    impl LocalProfile {
        pub const SCHEMA_VERSION: u16 = 1;

        pub fn new(display_name: impl Into<String>, local_id: i64) -> Self {
            Self {
                schema_version: Self::SCHEMA_VERSION,
                display_name: display_name.into(),
                local_id,
            }
        }
    }

    fn path() -> Option<PathBuf> {
        Some(super::application_directory()?.join(FILE))
    }

    pub fn read() -> Option<LocalProfile> {
        let path = path()?;
        let contents = asterune_platform::fs::read_to_string(&path).ok()?;
        match serde_json::from_str::<LocalProfile>(&contents) {
            Ok(profile) if profile.schema_version <= LocalProfile::SCHEMA_VERSION => Some(profile),
            Ok(profile) => {
                eprintln!(
                    "engine: {} is schema {}, which this engine does not read; starting fresh",
                    path.display(),
                    profile.schema_version
                );
                None
            }
            Err(error) => {
                eprintln!(
                    "engine: {} is not readable and is ignored: {error}",
                    path.display()
                );
                None
            }
        }
    }

    pub fn write(profile: &LocalProfile) -> std::io::Result<()> {
        let Some(path) = path() else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_string_pretty(profile).unwrap_or_else(|_| "{}".into());
        asterune_fs::atomic::write(&path, contents.as_bytes())
    }

    pub fn ensure() -> LocalProfile {
        if let Some(profile) = read() {
            return profile;
        }
        let local_id = asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map(|elapsed| (elapsed.as_nanos() & 0x7fff_ffff) as i64)
            .unwrap_or(1)
            .max(1);
        let profile = LocalProfile::new(DEFAULT_NAME, local_id);
        if let Err(error) = write(&profile) {
            eprintln!("engine: the local profile could not be saved: {error}");
        }
        profile
    }
}
