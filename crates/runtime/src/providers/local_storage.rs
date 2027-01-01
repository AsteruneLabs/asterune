use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{DataStoreRequestMessage, DataStoreResponse, ServiceError, StorageProvider};
use crate::session::DataStoreRequestKind;

pub const MAX_VALUE_BYTES: usize = 256 * 1024;
pub const MAX_KEYS: usize = 20_000;
pub const MAX_SCOPE_BYTES: usize = 64 * 1024 * 1024;

type Scope = BTreeMap<String, Entry>;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Entry {
    value: serde_json::Value,
    version: u64,
}

pub struct LocalStorage {
    root: PathBuf,
    loaded: BTreeMap<PathBuf, Scope>,
}

impl LocalStorage {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            loaded: BTreeMap::new(),
        }
    }

    pub fn directory_for(base: &Path) -> PathBuf {
        base.join("storage")
    }

    fn path_for(&self, store_name: &str, scope: &str) -> PathBuf {
        self.root
            .join(file_segment(store_name))
            .join(format!("{}.json", file_segment(scope)))
    }

    fn scope_mut(&mut self, path: &Path) -> Result<&mut Scope, ServiceError> {
        if !self.loaded.contains_key(path) {
            let scope = read_scope(path)?;
            self.loaded.insert(path.to_path_buf(), scope);
        }
        Ok(self
            .loaded
            .get_mut(path)
            .expect("inserted directly above when absent"))
    }

    fn flush(&self, path: &Path, scope: &Scope) -> Result<(), ServiceError> {
        let text = serde_json::to_vec(scope).map_err(|error| {
            ServiceError::failed(format!("failed to encode the store: {error}"))
        })?;
        if text.len() > MAX_SCOPE_BYTES {
            return Err(ServiceError::failed(format!(
                "this store is full: {} holds {} bytes, and the limit is {MAX_SCOPE_BYTES}",
                path.display(),
                text.len()
            )));
        }
        let directory = path.parent().unwrap_or(&self.root);
        asterune_platform::fs::create_dir_all(directory).map_err(|error| {
            ServiceError::failed(format!("failed to create {}: {error}", directory.display()))
        })?;
        // Requests are settled inside the frame: an fsync per write would
        // stall the game loop. The replacement itself stays atomic.
        asterune_fs::atomic::Options::default()
            .sync(false)
            .write(path, &text)
            .map_err(|error| {
                ServiceError::failed(format!("failed to save {}: {error}", path.display()))
            })
    }

    fn write(
        &mut self,
        path: &Path,
        key: &str,
        value: serde_json::Value,
        version: u64,
    ) -> Result<DataStoreResponse, ServiceError> {
        check_value_size(key, &value)?;
        let mut scope = self.scope_mut(path)?.clone();
        if !scope.contains_key(key) && scope.len() >= MAX_KEYS {
            return Err(ServiceError::failed(format!(
                "this store holds its limit of {MAX_KEYS} keys; '{key}' was not written"
            )));
        }
        scope.insert(
            key.to_owned(),
            Entry {
                value: value.clone(),
                version,
            },
        );
        self.commit_scope(path, scope)?;
        Ok(DataStoreResponse::Value { value, version })
    }

    fn commit_scope(&mut self, path: &Path, scope: Scope) -> Result<(), ServiceError> {
        self.flush(path, &scope)?;
        self.loaded.insert(path.to_path_buf(), scope);
        Ok(())
    }
}

impl StorageProvider for LocalStorage {
    fn request(
        &mut self,
        request: &DataStoreRequestMessage,
    ) -> Result<DataStoreResponse, ServiceError> {
        let path = self.path_for(&request.store_name, &request.scope);
        let key = request.key.clone();
        let current = self.scope_mut(&path)?.get(&key).cloned().unwrap_or(Entry {
            value: serde_json::Value::Null,
            version: 0,
        });
        match &request.kind {
            DataStoreRequestKind::Get => Ok(DataStoreResponse::Value {
                value: current.value,
                version: current.version,
            }),
            DataStoreRequestKind::Set { value } => {
                self.write(&path, &key, value.clone(), current.version + 1)
            }
            DataStoreRequestKind::CompareAndSwap {
                expected_version,
                value,
            } => {
                if current.version == *expected_version {
                    self.write(&path, &key, value.clone(), current.version + 1)
                } else {
                    Ok(DataStoreResponse::Conflict {
                        value: current.value,
                        version: current.version,
                    })
                }
            }
            DataStoreRequestKind::Increment { delta } => {
                let updated = current.value.as_i64().unwrap_or(0) + delta;
                self.write(&path, &key, serde_json::json!(updated), current.version + 1)
            }
            DataStoreRequestKind::Delete => {
                let version = current.version + 1;
                let mut scope = self.scope_mut(&path)?.clone();
                scope.remove(&key);
                self.commit_scope(&path, scope)?;
                Ok(DataStoreResponse::Value {
                    value: serde_json::Value::Null,
                    version,
                })
            }
        }
    }
}

fn check_value_size(key: &str, value: &serde_json::Value) -> Result<(), ServiceError> {
    let size = serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_VALUE_BYTES {
        return Err(ServiceError::failed(format!(
            "'{key}' is {size} bytes, and one stored value may be at most {MAX_VALUE_BYTES}"
        )));
    }
    Ok(())
}

fn read_scope(path: &Path) -> Result<Scope, ServiceError> {
    match asterune_platform::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
            ServiceError::failed(format!(
                "{} is not a readable store ({error}); file left unchanged",
                path.display()
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Scope::new()),
        Err(error) => Err(ServiceError::failed(format!(
            "failed to read {}: {error}",
            path.display()
        ))),
    }
}

fn file_segment(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => encoded.push(byte as char),
            _ => encoded.push_str(&format!("%{byte:02x}")),
        }
    }
    let upper = encoded.to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit());
    if encoded.is_empty() || encoded.len() > 100 || reserved {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(name.as_bytes());
        return format!("h{}", hex(&digest[..12]));
    }
    encoded
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        asterune_testkit::scratch(&format!("local-storage-{name}"))
    }

    fn request(key: &str, kind: DataStoreRequestKind) -> DataStoreRequestMessage {
        DataStoreRequestMessage {
            call_id: 1,
            place_id: 0,
            store_name: "saves".to_owned(),
            scope: "global".to_owned(),
            key: key.to_owned(),
            kind,
        }
    }

    #[test]
    fn saved_value_persists_across_instances() {
        let root = scratch("restart");
        let mut storage = LocalStorage::new(root.clone());
        storage
            .request(&request(
                "coins",
                DataStoreRequestKind::Set {
                    value: serde_json::json!(12),
                },
            ))
            .unwrap();

        let mut restarted = LocalStorage::new(root.clone());
        let answer = restarted
            .request(&request("coins", DataStoreRequestKind::Get))
            .unwrap();
        assert_eq!(
            answer,
            DataStoreResponse::Value {
                value: serde_json::json!(12),
                version: 1
            }
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saves_are_isolated_per_game() {
        let base = scratch("isolation");
        let mut first = LocalStorage::new(base.join("com.example.one"));
        let mut second = LocalStorage::new(base.join("com.example.two"));
        first
            .request(&request(
                "coins",
                DataStoreRequestKind::Set {
                    value: serde_json::json!(5),
                },
            ))
            .unwrap();
        let answer = second
            .request(&request("coins", DataStoreRequestKind::Get))
            .unwrap();
        assert_eq!(
            answer,
            DataStoreResponse::Value {
                value: serde_json::Value::Null,
                version: 0
            },
            "the second game read the first game's save"
        );
        asterune_platform::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn stale_compare_and_swap_conflicts() {
        let root = scratch("cas");
        let mut storage = LocalStorage::new(root.clone());
        storage
            .request(&request(
                "coins",
                DataStoreRequestKind::Set {
                    value: serde_json::json!(1),
                },
            ))
            .unwrap();
        let stale = storage
            .request(&request(
                "coins",
                DataStoreRequestKind::CompareAndSwap {
                    expected_version: 0,
                    value: serde_json::json!(99),
                },
            ))
            .unwrap();
        assert_eq!(
            stale,
            DataStoreResponse::Conflict {
                value: serde_json::json!(1),
                version: 1
            }
        );
        let fresh = storage
            .request(&request(
                "coins",
                DataStoreRequestKind::CompareAndSwap {
                    expected_version: 1,
                    value: serde_json::json!(99),
                },
            ))
            .unwrap();
        assert_eq!(
            fresh,
            DataStoreResponse::Value {
                value: serde_json::json!(99),
                version: 2
            }
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_saves_preserve_value_and_version_in_memory_and_on_disk() {
        let root = scratch("failed-save");
        let mut storage = LocalStorage::new(root.clone());
        let original = storage
            .request(&request(
                "coins",
                DataStoreRequestKind::Set {
                    value: serde_json::json!(12),
                },
            ))
            .unwrap();
        let path = storage.path_for("saves", "global");
        let saved = asterune_platform::fs::read(&path).unwrap();

        asterune_platform::fs::remove_file(&path).unwrap();
        asterune_platform::fs::create_dir(&path).unwrap();
        for kind in [
            DataStoreRequestKind::Set {
                value: serde_json::json!(99),
            },
            DataStoreRequestKind::Increment { delta: 1 },
            DataStoreRequestKind::CompareAndSwap {
                expected_version: 1,
                value: serde_json::json!(99),
            },
            DataStoreRequestKind::Delete,
        ] {
            assert!(storage.request(&request("coins", kind)).is_err());
            assert_eq!(
                storage
                    .request(&request("coins", DataStoreRequestKind::Get))
                    .unwrap(),
                original
            );
            assert_eq!(
                asterune_platform::fs::read_dir(path.parent().unwrap())
                    .unwrap()
                    .count(),
                1
            );
        }
        asterune_platform::fs::remove_dir(&path).unwrap();
        asterune_platform::fs::write(&path, &saved).unwrap();

        let updated = storage
            .request(&request(
                "coins",
                DataStoreRequestKind::CompareAndSwap {
                    expected_version: 1,
                    value: serde_json::json!(20),
                },
            ))
            .unwrap();
        assert_eq!(
            updated,
            DataStoreResponse::Value {
                value: serde_json::json!(20),
                version: 2,
            }
        );
        let mut restarted = LocalStorage::new(root.clone());
        assert_eq!(
            restarted
                .request(&request("coins", DataStoreRequestKind::Get))
                .unwrap(),
            updated
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn oversized_value_rejected() {
        let root = scratch("quota");
        let mut storage = LocalStorage::new(root.clone());
        let oversized = serde_json::json!("x".repeat(MAX_VALUE_BYTES + 1));
        let error = storage
            .request(&request(
                "blob",
                DataStoreRequestKind::Set { value: oversized },
            ))
            .unwrap_err();
        assert!(matches!(error, ServiceError::Failed(_)), "{error}");
        let answer = storage
            .request(&request("blob", DataStoreRequestKind::Get))
            .unwrap();
        assert_eq!(
            answer,
            DataStoreResponse::Value {
                value: serde_json::Value::Null,
                version: 0
            }
        );
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn store_name_is_sanitized() {
        assert_eq!(file_segment("saves"), "saves");
        assert_eq!(
            file_segment("../../etc/passwd"),
            "%2e%2e%2f%2e%2e%2fetc%2fpasswd"
        );
        assert!(!file_segment("").is_empty());
        assert!(
            file_segment("LPT9").starts_with('h'),
            "a device name is not a file name"
        );
        assert!(file_segment(&"a".repeat(400)).starts_with('h'));
        for name in ["../x", "", "LPT9", &"a".repeat(400)] {
            let segment = file_segment(name);
            assert!(
                !segment.contains('/') && !segment.contains('\\'),
                "{segment}"
            );
        }
    }
}
