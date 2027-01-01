mod codec;
mod file;

pub use self::file::{
    BinaryError, instance_ids, load_binary, load_binary_numbered, save_binary,
    save_binary_excluding, save_binary_filtered, save_binary_subtree,
};
pub(crate) use self::file::{
    blob_refs_of, blobs_in, load_prop_records, save_binary_local, save_binary_records_open,
    save_binary_records_open_local, save_prop_records,
};

const FORMAT_VERSION: u16 = 3;

const CHUNK_TYPE: [u8; 4] = *b"TYPE";
const CHUNK_FIELD: [u8; 4] = *b"FILD";
const CHUNK_TREE: [u8; 4] = *b"TREE";
const CHUNK_DONE: [u8; 4] = *b"DONE";

const F_STRING: u8 = 1;
const F_BOOL: u8 = 2;
const F_INT: u8 = 3;
const F_FLOAT: u8 = 4;
const F_DOUBLE: u8 = 5;
const F_UDIM2: u8 = 6;
const F_COLOR: u8 = 7;
const F_VECTOR2: u8 = 8;
const F_VECTOR3: u8 = 9;
const F_TRANSFORM_QUAT: u8 = 10;
const F_ENUM: u8 = 11;
const F_REF: u8 = 12;
const F_PHYSICAL: u8 = 13;
const F_BLOB: u8 = 14;
const F_BLOB_TABLE: u8 = 15;
const F_BLOB_REF: u8 = 16;
