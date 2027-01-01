use super::*;

pub use asterune_game_core::layout::MANIFEST_FILE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectManifest {
    pub name: String,
    pub project_id: String,
}

impl ProjectManifest {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            project_id: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplicationSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_profile: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_storage: bool,
    #[serde(
        default,
        skip_serializing_if = "asterune_player_meta::player::VrSupport::is_off"
    )]
    pub vr: VrSupport,
    #[serde(
        default,
        skip_serializing_if = "asterune_core_types::console_access::ConsoleAccess::is_default"
    )]
    pub console: asterune_core_types::console_access::ConsoleAccess,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verbose_log: bool,
    #[serde(
        default,
        skip_serializing_if = "asterune_core_types::capabilities::Capabilities::is_default"
    )]
    pub capabilities: asterune_core_types::capabilities::Capabilities,
    #[serde(default = "remembers_window", skip_serializing_if = "Clone::clone")]
    pub remember_window: bool,
}

fn remembers_window() -> bool {
    true
}

impl Default for ApplicationSettings {
    fn default() -> Self {
        Self {
            id: None,
            display_name: None,
            version: None,
            vendor: None,
            icon: None,
            local_profile: false,
            local_storage: false,
            vr: VrSupport::default(),
            console: Default::default(),
            verbose_log: false,
            capabilities: Default::default(),
            remember_window: true,
        }
    }
}

pub(crate) fn set_manifest_field(
    root: &Path,
    key: &str,
    value: serde_json::Value,
) -> Result<PathBuf> {
    let path = root.join(MANIFEST_FILE);
    let mut manifest = layout::manifest::read_value(root).map_err(|error| anyhow!("{error}"))?;
    let Some(object) = manifest.as_object_mut() else {
        bail!(
            "{}",
            tr!(
                "project.errors.path_not_json_object",
                path = path.display().to_string()
            )
        );
    };
    object.insert(key.to_owned(), value);
    atomic_write(&path, layout::manifest::manifest_text(&manifest).as_bytes())?;
    Ok(path)
}
