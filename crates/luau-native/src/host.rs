use std::path::{Path, PathBuf};

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::abi::{ABI_VERSION, AbiBytes, AbiHost, AbiModule, AbiOwned, ENTRY_SYMBOL};
use crate::{Value, decode, encode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub signature: String,
    pub game: bool,
}

pub type Requests<'a> = &'a mut dyn FnMut(Value) -> Result<Value, String>;

extern "C" fn host_request(
    context: *mut std::ffi::c_void,
    request: AbiBytes,
    failed: *mut bool,
) -> AbiOwned {
    // SAFETY: `call` made the context from a `Requests` that outlives the call.
    let requests = unsafe { &mut *(context as *mut Requests<'_>) };
    // SAFETY: the module's bytes, valid for the length of the request.
    let request = unsafe { request.as_slice() };
    let answer = catch_unwind(AssertUnwindSafe(|| {
        decode(request).and_then(&mut **requests)
    }))
    .unwrap_or_else(|_| Err("the engine panicked answering a request".into()));
    let (bytes, error) = match answer {
        Ok(value) => (encode(&value), false),
        Err(text) => (text.into_bytes(), true),
    };
    if !failed.is_null() {
        // SAFETY: the module's flag, valid for the request.
        unsafe { *failed = error };
    }
    AbiOwned::from(bytes)
}

#[cfg(not(target_family = "wasm"))]
use libloading::Library;

#[cfg(target_family = "wasm")]
struct Library(std::convert::Infallible);

#[cfg(target_family = "wasm")]
impl Library {
    unsafe fn new(_path: &Path) -> Result<Self, &'static str> {
        Err("native modules do not run in a web export")
    }

    unsafe fn get<T>(&self, _symbol: &[u8]) -> Result<Box<T>, std::convert::Infallible> {
        match self.0 {}
    }
}

pub struct NativeModule {
    name: String,
    table: &'static AbiModule,
    functions: Vec<Function>,
    _library: Option<Library>,
    copy: Option<PathBuf>,
}

impl std::fmt::Debug for NativeModule {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NativeModule")
            .field("name", &self.name)
            .field("functions", &self.functions)
            .finish_non_exhaustive()
    }
}

impl Drop for NativeModule {
    fn drop(&mut self) {
        self._library.take();
        if let Some(copy) = self.copy.take() {
            let _ = std::fs::remove_file(copy);
        }
    }
}

fn owned(table: &AbiModule, owned: AbiOwned) -> Vec<u8> {
    // SAFETY: the module's answer, valid until it is freed below.
    let bytes = unsafe {
        AbiBytes {
            ptr: owned.ptr,
            len: owned.len,
        }
        .as_slice()
    }
    .to_vec();
    (table.free)(owned);
    bytes
}

fn listed(table: &AbiModule) -> Result<Vec<Function>, String> {
    let Value::Array(items) = decode(&owned(table, (table.list)()))? else {
        return Err("the module's list is not an array".into());
    };
    let text = |entry: &std::collections::BTreeMap<String, Value>, key: &str| match entry.get(key) {
        Some(Value::String(bytes)) => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    };
    items
        .into_iter()
        .map(|item| match item {
            Value::Map(entry) => Ok(Function {
                name: text(&entry, "name").ok_or("a listed function has no name")?,
                signature: text(&entry, "signature").unwrap_or_default(),
                game: entry.get("game") == Some(&Value::Bool(true)),
            }),
            _ => Err("a listed function is not a table".to_owned()),
        })
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl NativeModule {
    pub fn load(name: &str, path: &Path) -> Result<Self, String> {
        Self::load_checked(name, path, None)
    }

    pub fn load_checked(name: &str, path: &Path, sha256: Option<&str>) -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let file = path
            .file_name()
            .ok_or("a library path names a file")?
            .to_string_lossy();
        let copy = std::env::temp_dir().join(format!(
            "asterune-native-{}-{stamp}-{file}",
            std::process::id()
        ));
        std::fs::copy(path, &copy).map_err(|error| format!("{}: {error}", path.display()))?;
        if let Some(expected) = sha256 {
            let found = std::fs::read(&copy)
                .map(|bytes| sha256_hex(&bytes))
                .unwrap_or_default();
            if !found.eq_ignore_ascii_case(expected) {
                let _ = std::fs::remove_file(&copy);
                return Err(format!(
                    "{} is not the library the game shipped (its SHA-256 differs); reinstall the game",
                    path.display()
                ));
            }
        }
        // SAFETY: loading runs the library's initialisers; a native module
        // is the game's own code, which its capability allows.
        let library = unsafe { Library::new(&copy) }.map_err(|error| {
            let _ = std::fs::remove_file(&copy);
            format!("{}: {error}", path.display())
        })?;
        let mut module = Self {
            name: name.to_owned(),
            table: &crate::abi::MODULE,
            functions: Vec::new(),
            _library: Some(library),
            copy: Some(copy),
        };
        let library = module._library.as_ref().expect("just loaded");
        // SAFETY: the symbol's type is the ABI's entry.
        let entry = unsafe { library.get::<extern "C" fn() -> *const AbiModule>(ENTRY_SYMBOL) }
            .map_err(|_| {
                format!(
                    "{} is not a native module (no asterune_luau_native::module!() in its lib.rs?)",
                    path.display()
                )
            })?;
        // SAFETY: the table is a static of the library, which lives as long
        // as the module holds it.
        let table: &'static AbiModule = unsafe { &*entry() };
        if table.abi != ABI_VERSION {
            return Err(format!(
                "{} was built for native module ABI {}, this engine has {ABI_VERSION}: rebuild it",
                path.display(),
                table.abi
            ));
        }
        module.functions = listed(table)?;
        module.table = table;
        Ok(module)
    }

    pub fn linked(name: &str) -> Self {
        let table = &crate::abi::MODULE;
        Self {
            name: name.to_owned(),
            table,
            functions: listed(table).unwrap_or_default(),
            _library: None,
            copy: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn functions(&self) -> &[Function] {
        &self.functions
    }

    pub fn async_functions(&self) -> impl Iterator<Item = (&Function, String)> {
        self.functions.iter().filter_map(|function| {
            let name = format!("{}Async", function.name);
            let taken = function.game
                || function.name.ends_with("Async")
                || self.functions.iter().any(|other| other.name == name);
            (!taken).then_some((function, name))
        })
    }

    pub fn call(
        &self,
        function: &str,
        args: Vec<Value>,
        mut requests: Option<Requests<'_>>,
    ) -> Result<Value, String> {
        let args = encode(&Value::Array(args));
        let host = requests.as_mut().map(|requests| AbiHost {
            context: (requests as *mut Requests<'_>).cast(),
            request: host_request,
            free: crate::abi::free,
        });
        let mut failed = false;
        let answer = (self.table.call)(
            AbiBytes::of(function.as_bytes()),
            AbiBytes::of(&args),
            host.as_ref()
                .map_or(std::ptr::null(), |host| host as *const AbiHost),
            &mut failed,
        );
        let bytes = owned(self.table, answer);
        if failed {
            return Err(String::from_utf8_lossy(&bytes).into_owned());
        }
        decode(&bytes)
    }

    pub fn astra_type(&self) -> String {
        let fields: Vec<String> = self
            .functions
            .iter()
            .map(|function| format!("{}: {}", function.name, function.signature))
            .chain(
                self.async_functions()
                    .map(|(function, name)| format!("{name}: {}", function.signature)),
            )
            .collect();
        format!("{{ {} }}", fields.join(", "))
    }
}
