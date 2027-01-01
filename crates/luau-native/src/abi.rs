use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::{Value, decode, encode, exports};

pub const ABI_VERSION: u32 = 2;
pub const ENTRY_SYMBOL: &[u8] = b"asterune_luau_native_v2";

#[repr(C)]
pub struct AbiBytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl AbiBytes {
    pub fn of(data: &[u8]) -> Self {
        Self {
            ptr: data.as_ptr(),
            len: data.len(),
        }
    }

    /// # Safety
    /// `ptr` and `len` name readable bytes that outlive the slice.
    pub unsafe fn as_slice<'a>(&self) -> &'a [u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: the caller's promise.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

#[repr(C)]
pub struct AbiOwned {
    pub ptr: *mut u8,
    pub len: usize,
    pub capacity: usize,
}

impl AbiOwned {
    pub(crate) fn from(bytes: Vec<u8>) -> Self {
        let mut bytes = std::mem::ManuallyDrop::new(bytes);
        Self {
            ptr: bytes.as_mut_ptr(),
            len: bytes.len(),
            capacity: bytes.capacity(),
        }
    }
}

#[repr(C)]
pub struct AbiHost {
    pub context: *mut std::ffi::c_void,
    pub request: extern "C" fn(
        context: *mut std::ffi::c_void,
        request: AbiBytes,
        failed: *mut bool,
    ) -> AbiOwned,
    pub free: extern "C" fn(AbiOwned),
}

#[repr(C)]
pub struct AbiModule {
    pub abi: u32,
    pub list: extern "C" fn() -> AbiOwned,
    pub call: extern "C" fn(
        name: AbiBytes,
        args: AbiBytes,
        host: *const AbiHost,
        failed: *mut bool,
    ) -> AbiOwned,
    pub free: extern "C" fn(AbiOwned),
}

pub static MODULE: AbiModule = AbiModule {
    abi: ABI_VERSION,
    list,
    call,
    free,
};

extern "C" fn list() -> AbiOwned {
    let listed = catch_unwind(|| {
        let mut listed: Vec<&crate::Export> = exports().collect();
        listed.sort_by_key(|export| export.name);
        let functions: Vec<Value> = listed
            .into_iter()
            .map(|export| {
                let mut entry = BTreeMap::new();
                entry.insert(
                    "name".to_owned(),
                    Value::String(export.name.as_bytes().to_vec()),
                );
                entry.insert(
                    "signature".to_owned(),
                    Value::String((export.signature)().into_bytes()),
                );
                entry.insert("game".to_owned(), Value::Bool(export.game));
                Value::Map(entry)
            })
            .collect();
        encode(&Value::Array(functions))
    });
    AbiOwned::from(listed.unwrap_or_else(|_| encode(&Value::Array(Vec::new()))))
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".to_owned())
}

pub(crate) fn call_export(
    name: &[u8],
    args: &[u8],
    host: Option<&AbiHost>,
) -> Result<Value, String> {
    let name = std::str::from_utf8(name).map_err(|_| "a function name is not UTF-8".to_owned())?;
    let export = exports()
        .find(|export| export.name == name)
        .ok_or_else(|| format!("the module has no function '{name}'"))?;
    let args = match decode(args)? {
        Value::Array(items) => items,
        _ => return Err("the arguments are not an array".into()),
    };
    let mut game = host.map(crate::Game::new);
    if export.game && game.is_none() {
        return Err(format!(
            "{name} uses the game, so only a plain call runs it (not an …Async one)"
        ));
    }
    match catch_unwind(AssertUnwindSafe(|| (export.call)(game.as_mut(), &args))) {
        Ok(result) => result,
        Err(payload) => Err(format!("{name} panicked: {}", panic_text(payload.as_ref()))),
    }
}

extern "C" fn call(
    name: AbiBytes,
    args: AbiBytes,
    host: *const AbiHost,
    failed: *mut bool,
) -> AbiOwned {
    // SAFETY: the host passes slices it owns, and its table, for the length
    // of the call.
    let (name, args, host) = unsafe { (name.as_slice(), args.as_slice(), host.as_ref()) };
    let answer = catch_unwind(AssertUnwindSafe(|| call_export(name, args, host)))
        .unwrap_or_else(|_| Err("a panic".into()));
    let (bytes, error) = match answer {
        Ok(value) => (encode(&value), false),
        Err(text) => (text.into_bytes(), true),
    };
    if !failed.is_null() {
        // SAFETY: a host's flag, valid for the call.
        unsafe { *failed = error };
    }
    AbiOwned::from(bytes)
}

pub(crate) extern "C" fn free(owned: AbiOwned) {
    if owned.ptr.is_null() {
        return;
    }
    // SAFETY: made by `AbiOwned::from` in this library, freed once.
    drop(unsafe { Vec::from_raw_parts(owned.ptr, owned.len, owned.capacity) });
}
