use std::path::{Path, PathBuf};

pub mod player;

pub const ENGINE_ABI: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationMetadata {
    pub application_id: String,
    pub display_name: String,
    pub version: String,
    pub vendor: Option<String>,
    pub icon: Option<AppIcon>,
    pub build_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppIcon {
    File(std::path::PathBuf),
    Png(std::sync::Arc<[u8]>),
}

impl From<std::path::PathBuf> for AppIcon {
    fn from(path: std::path::PathBuf) -> Self {
        Self::File(path)
    }
}

impl ApplicationMetadata {
    pub fn asterune_client() -> Self {
        Self {
            application_id: "Asterune".to_owned(),
            display_name: "Asterune".to_owned(),
            version: asterune_version::VERSION.to_owned(),
            vendor: Some("Asterune".to_owned()),
            icon: None,
            build_id: None,
        }
    }

    pub fn is_asterune_client(&self) -> bool {
        self.application_id == "Asterune"
    }
}

pub fn directory_for(application: &ApplicationMetadata) -> Option<PathBuf> {
    let id = &application.application_id;
    if cfg!(target_family = "wasm") {
        return Some(Path::new("/saved").join(id));
    }
    if cfg!(target_os = "windows") {
        let mut directory = PathBuf::from(std::env::var_os("APPDATA")?);
        if let Some(vendor) = application
            .vendor
            .as_deref()
            .filter(|vendor| !vendor.trim().is_empty())
            && !application.is_asterune_client()
        {
            directory.push(vendor);
        }
        Some(directory.join(id))
    } else if cfg!(target_os = "macos") {
        Some(
            PathBuf::from(std::env::var_os("HOME")?)
                .join("Library")
                .join("Application Support")
                .join(id),
        )
    } else {
        let name = if application.is_asterune_client() {
            "asterune".to_owned()
        } else {
            id.clone()
        };
        Some(
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?
                .join(name),
        )
    }
}

pub fn utc_stamp(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let time = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}
