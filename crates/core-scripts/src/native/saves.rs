use asterune_game_core::world_api::{FileLocation, FileRoot, FilesMut, WorldEdit, WorldError};
use serde_json::{Value, json};

pub const PACKAGE: &str = "@asterune/saves";

const SLOTS: &str = "slots";

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub slot: String,
    pub title: String,
    pub saved: f64,
    pub thumbnail: Option<FileLocation>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WriteOptions {
    pub title: Option<String>,
    pub thumbnail: Option<Vec<u8>>,
}

fn refused(reason: String) -> WorldError {
    WorldError::Refused {
        operation: "Saves",
        reason,
    }
}

fn folder(slot: &str) -> Result<String, WorldError> {
    let valid = (1..=64).contains(&slot.len())
        && slot
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !valid {
        return Err(refused(format!(
            "'{slot}' is not a slot name: letters, digits, _ and -, at most 64"
        )));
    }
    Ok(format!("{SLOTS}/{slot}"))
}

fn at(path: &str) -> Result<FileLocation, WorldError> {
    FilesMut::at(FileRoot::Saves, path)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs() as f64)
}

pub fn list_slots(scene: &mut WorldEdit) -> Result<Vec<Slot>, WorldError> {
    let files = scene.files();
    let root = at(SLOTS)?;
    if !files.info(&root)?.is_some_and(|info| info.is_folder) {
        return Ok(Vec::new());
    }
    let mut slots = Vec::new();
    for entry in files.list(&root)? {
        let base = format!("{SLOTS}/{}", entry.name);
        if !entry.is_folder || !files.exists(&at(&format!("{base}/data.json"))?) {
            continue;
        }
        let info: Value = files
            .read(&at(&format!("{base}/info.json"))?)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        let thumbnail = at(&format!("{base}/thumbnail.png"))?;
        slots.push(Slot {
            title: info["Title"].as_str().unwrap_or(&entry.name).to_owned(),
            saved: info["Saved"].as_f64().or(entry.modified).unwrap_or(0.0),
            thumbnail: files.exists(&thumbnail).then_some(thumbnail),
            slot: entry.name,
        });
    }
    slots.sort_by(|a, b| {
        b.saved
            .total_cmp(&a.saved)
            .then_with(|| a.slot.cmp(&b.slot))
    });
    Ok(slots)
}

pub fn write(
    scene: &mut WorldEdit,
    slot: &str,
    data: &Value,
    options: WriteOptions,
) -> Result<(), WorldError> {
    let base = folder(slot)?;
    let title = options.title.unwrap_or_else(|| slot.to_owned());
    let mut files = scene.files();
    let encode =
        |value: &Value| serde_json::to_vec(value).map_err(|error| refused(error.to_string()));
    files.write(&at(&format!("{base}/data.json"))?, &encode(data)?)?;
    files.write(
        &at(&format!("{base}/info.json"))?,
        &encode(&json!({ "Title": title, "Saved": now() }))?,
    )?;
    if let Some(png) = options.thumbnail {
        files.write(&at(&format!("{base}/thumbnail.png"))?, &png)?;
    }
    Ok(())
}

pub fn read(scene: &mut WorldEdit, slot: &str) -> Result<Option<Value>, WorldError> {
    let data = at(&format!("{}/data.json", folder(slot)?))?;
    let files = scene.files();
    if !files.exists(&data) {
        return Ok(None);
    }
    let bytes = files.read(&data)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| refused(format!("{} is not JSON: {error}", data.display())))
}

pub fn delete(scene: &mut WorldEdit, slot: &str) -> Result<bool, WorldError> {
    let base = at(&folder(slot)?)?;
    scene.files().remove(&base, true)
}
