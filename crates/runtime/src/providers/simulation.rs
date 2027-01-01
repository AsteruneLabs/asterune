use std::collections::HashMap;

use super::{DataStoreRequestMessage, DataStoreResponse, ServiceError, StorageProvider};
use crate::session::DataStoreRequestKind;

#[derive(Default)]
pub struct MemoryStorage {
    entries: HashMap<(i64, String, String, String), (serde_json::Value, u64)>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    fn store(
        &mut self,
        request: &DataStoreRequestMessage,
    ) -> std::result::Result<DataStoreResponse, ServiceError> {
        let key = (
            request.place_id,
            request.store_name.clone(),
            request.scope.clone(),
            request.key.clone(),
        );
        Ok(match &request.kind {
            DataStoreRequestKind::Get => {
                let (value, version) = self
                    .entries
                    .get(&key)
                    .cloned()
                    .unwrap_or((serde_json::Value::Null, 0));
                DataStoreResponse::Value { value, version }
            }
            DataStoreRequestKind::Set { value } => {
                let version = self.entries.get(&key).map_or(0, |(_, v)| *v) + 1;
                self.entries.insert(key, (value.clone(), version));
                DataStoreResponse::Value {
                    value: value.clone(),
                    version,
                }
            }
            DataStoreRequestKind::CompareAndSwap {
                expected_version,
                value,
            } => {
                let current = self
                    .entries
                    .get(&key)
                    .cloned()
                    .unwrap_or((serde_json::Value::Null, 0));
                if current.1 == *expected_version {
                    let version = current.1 + 1;
                    self.entries.insert(key, (value.clone(), version));
                    DataStoreResponse::Value {
                        value: value.clone(),
                        version,
                    }
                } else {
                    DataStoreResponse::Conflict {
                        value: current.0,
                        version: current.1,
                    }
                }
            }
            DataStoreRequestKind::Increment { delta } => {
                let current = self
                    .entries
                    .get(&key)
                    .cloned()
                    .unwrap_or((serde_json::Value::Null, 0));
                let updated = match &current.0 {
                    serde_json::Value::Null => Some(*delta),
                    serde_json::Value::Number(number) => {
                        number.as_i64().and_then(|value| value.checked_add(*delta))
                    }
                    _ => None,
                }
                .ok_or_else(|| {
                    ServiceError::failed(
                        "Store:Increment needs an integer, and this key holds something else",
                    )
                })?;
                let version = current.1 + 1;
                let value = serde_json::json!(updated);
                self.entries.insert(key, (value.clone(), version));
                DataStoreResponse::Value { value, version }
            }
            DataStoreRequestKind::Delete => {
                let version = self.entries.remove(&key).map_or(0, |(_, v)| v) + 1;
                DataStoreResponse::Value {
                    value: serde_json::Value::Null,
                    version,
                }
            }
        })
    }
}

impl StorageProvider for MemoryStorage {
    fn request(
        &mut self,
        request: &DataStoreRequestMessage,
    ) -> std::result::Result<DataStoreResponse, ServiceError> {
        self.store(request)
    }
}
