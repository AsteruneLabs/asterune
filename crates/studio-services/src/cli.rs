use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Result, anyhow};

pub mod assets;
pub mod i18n;
pub mod import;
pub mod lighting;
pub mod mcp;
pub mod plugin;
pub mod project;
pub mod release;
pub mod serve;

pub fn required_path(value: Option<OsString>, label: &str) -> Result<PathBuf> {
    value
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("{label} is required"))
}

pub fn flag_value(flag: &str, value: Option<OsString>, wanted: &str) -> Result<String> {
    value
        .and_then(|value| value.into_string().ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("{flag} requires {wanted}"))
}
