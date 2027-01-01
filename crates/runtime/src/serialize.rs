mod astx;
mod binary;
pub mod json;
pub(crate) mod props;

#[cfg(test)]
mod tests;

pub use astx::{
    AstxError, MAX_FILE_BYTES as MAX_ASTX_FILE_BYTES, blob_refs, blobs_in, is_local_astx,
    load_astx, load_astx_numbered, missing_blobs, save_astx, save_astx_excluding,
    save_astx_filtered, save_astx_local, save_astx_subtree,
};
pub(crate) use astx::{save_astx_records_open, save_astx_records_open_local};
pub use binary::{
    BinaryError, instance_ids, load_binary, load_binary_numbered, save_binary,
    save_binary_excluding, save_binary_filtered, save_binary_subtree,
};
pub(crate) use binary::{load_prop_records, save_prop_records};
pub(crate) use props::saved_props;

pub fn object_json(object: &crate::instance::object::ObjectComponent) -> serde_json::Value {
    serde_json::to_value(props::ObjectRecord::of(object)).unwrap_or(serde_json::Value::Null)
}

pub fn object_from_json(
    value: &serde_json::Value,
) -> Option<crate::instance::object::ObjectComponent> {
    serde_json::from_value::<props::ObjectRecord>(value.clone())
        .ok()
        .map(|record| record.to_object())
}
