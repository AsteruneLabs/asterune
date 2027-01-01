use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::assets::{AssetPath, SCHEME};
use crate::instance::InstanceId;
use crate::serialize;
use crate::session::{ContentRequestMessage, ContentResponse};
use crate::world::model::{EventLog, World};

const MAX_CONTENT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PRELOAD_ITEMS: usize = 1024;
const MAX_CONTENT_TRACKED: usize = 4096;
const CONTENT_CACHE_SIZE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetStatus {
    None,
    Loading,
    Loaded,
    Failed,
}

impl AssetStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Loading => "Loading",
            Self::Loaded => "Loaded",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentPreloaded {
    pub batch: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureRequest {
    pub request_id: u64,
    pub objects: Vec<InstanceId>,
    pub pictures: Vec<String>,
}

struct CacheEntry {
    bytes: Vec<u8>,
    content_type: Option<String>,
}

#[derive(Default)]
pub(crate) struct ContentStore {
    next_id: u64,
    outbox: Vec<ContentRequestMessage>,
    inflight: HashMap<String, u64>,
    waiters: HashMap<u64, Vec<u64>>,
    batches: HashMap<u64, usize>,
    cache: HashMap<String, CacheEntry>,
    cache_order: VecDeque<String>,
    failures: BTreeMap<String, String>,
    picture_outbox: Vec<PictureRequest>,
    pictures_inflight: HashMap<u64, Vec<String>>,
    pictures: HashSet<String>,
    events: EventLog<ContentPreloaded>,
}

pub fn valid_content_id(value: &str) -> bool {
    value.is_empty() || (value.starts_with(SCHEME) && AssetPath::parse(value).is_ok())
}

impl ContentStore {
    fn touch(&mut self, content_id: &str) {
        self.cache_order.retain(|url| url != content_id);
        self.cache_order.push_back(content_id.to_owned());
    }

    fn fail(&mut self, content_id: String, message: String) {
        if self.failures.len() >= MAX_CONTENT_TRACKED
            && let Some(oldest) = self.failures.keys().next().cloned()
        {
            self.failures.remove(&oldest);
        }
        self.failures.insert(content_id, message);
    }

    fn enqueue(&mut self, content_id: String, batch: u64) -> bool {
        if self.cache.contains_key(&content_id) {
            self.touch(&content_id);
            return false;
        }
        if self.failures.contains_key(&content_id) {
            return false;
        }
        if self.inflight.len() >= MAX_PRELOAD_ITEMS {
            self.fail(content_id, "content request queue is full".to_owned());
            return false;
        }
        let request_id = match self.inflight.get(&content_id) {
            Some(request_id) => *request_id,
            None => {
                self.next_id += 1;
                let request_id = self.next_id;
                self.inflight.insert(content_id.clone(), request_id);
                self.outbox.push(ContentRequestMessage {
                    request_id,
                    content_id,
                });
                request_id
            }
        };
        self.waiters.entry(request_id).or_default().push(batch);
        true
    }

    fn answered(&mut self, request_id: u64) {
        for batch in self.waiters.remove(&request_id).unwrap_or_default() {
            if let Some(remaining) = self.batches.get_mut(&batch) {
                *remaining = remaining.saturating_sub(1);
                if *remaining == 0 {
                    self.batches.remove(&batch);
                    self.events.push(ContentPreloaded { batch });
                }
            }
        }
    }
}

fn validate(response: ContentResponse) -> Result<CacheEntry, String> {
    if response.bytes.is_empty() {
        return Err("content response was empty".to_owned());
    }
    if response.bytes.len() > MAX_CONTENT_BYTES {
        return Err(format!("content exceeds {MAX_CONTENT_BYTES} bytes"));
    }
    if let Some(content_type) = response.content_type.as_deref() {
        if content_type.len() > 256 {
            return Err("content type is too long".to_owned());
        }
        if content_type
            .split(';')
            .next()
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/html"))
        {
            return Err("content endpoint returned HTML".to_owned());
        }
    }
    if response.bytes.starts_with(b"ASTX\r\n\x1a\n") {
        serialize::load_astx(&response.bytes).map_err(|error| error.to_string())?;
    } else if response.bytes.starts_with(b"glTF") {
        if response.bytes.len() < 12 {
            return Err("truncated GLB content".to_owned());
        }
        let declared = u32::from_le_bytes(response.bytes[8..12].try_into().unwrap()) as usize;
        if declared != response.bytes.len() {
            return Err("invalid GLB content length".to_owned());
        }
    } else if response.bytes.starts_with(b"\x89PNG\r\n\x1a\n") && response.bytes.len() < 24 {
        return Err("truncated PNG content".to_owned());
    }
    Ok(CacheEntry {
        bytes: response.bytes,
        content_type: response.content_type,
    })
}

impl World {
    pub fn preload_content(&mut self, content_ids: &[String]) -> Result<Option<u64>, String> {
        self.preload(content_ids, Vec::new(), Vec::new())
    }

    pub(crate) fn preload(
        &mut self,
        content_ids: &[String],
        objects: Vec<InstanceId>,
        pictures: Vec<String>,
    ) -> Result<Option<u64>, String> {
        let mut unique = Vec::new();
        let mut seen = HashSet::new();
        for content_id in content_ids {
            if !valid_content_id(content_id) {
                return Err(format!("{content_id} is not one of this game's assets"));
            }
            if seen.insert(content_id.as_str()) {
                if unique.len() == MAX_PRELOAD_ITEMS {
                    return Err("too many assets in one call".to_owned());
                }
                unique.push(content_id.clone());
            }
        }
        if unique.is_empty() && objects.is_empty() {
            return Ok(None);
        }
        let store = &mut self.content;
        store.next_id += 1;
        let batch = store.next_id;
        let mut remaining = unique
            .into_iter()
            .filter(|content_id| store.enqueue(content_id.clone(), batch))
            .count();
        if !objects.is_empty() {
            store.next_id += 1;
            let request_id = store.next_id;
            store.pictures_inflight.insert(request_id, pictures.clone());
            store.picture_outbox.push(PictureRequest {
                request_id,
                objects,
                pictures,
            });
            store.waiters.entry(request_id).or_default().push(batch);
            remaining += 1;
        }
        if remaining == 0 {
            return Ok(None);
        }
        store.batches.insert(batch, remaining);
        Ok(Some(batch))
    }

    pub fn drain_content_requests(&mut self) -> Vec<ContentRequestMessage> {
        std::mem::take(&mut self.content.outbox)
    }

    pub fn complete_content_request(
        &mut self,
        request: &ContentRequestMessage,
        result: Result<ContentResponse, String>,
    ) {
        let store = &mut self.content;
        if store.inflight.get(&request.content_id).copied() != Some(request.request_id) {
            return;
        }
        store.inflight.remove(&request.content_id);
        match result.and_then(validate) {
            Ok(entry) => {
                store.failures.remove(&request.content_id);
                store.cache.insert(request.content_id.clone(), entry);
                store.touch(&request.content_id);
                if store.cache_order.len() > CONTENT_CACHE_SIZE
                    && let Some(evicted) = store.cache_order.pop_front()
                {
                    store.cache.remove(&evicted);
                }
            }
            Err(message) => {
                store.cache.remove(&request.content_id);
                store.fail(request.content_id.clone(), message);
            }
        }
        store.answered(request.request_id);
    }

    pub fn drain_picture_requests(&mut self) -> Vec<PictureRequest> {
        std::mem::take(&mut self.content.picture_outbox)
    }

    pub fn complete_picture_request(
        &mut self,
        request: &PictureRequest,
        failed: Vec<(String, String)>,
    ) {
        let store = &mut self.content;
        let Some(pictures) = store.pictures_inflight.remove(&request.request_id) else {
            return;
        };
        if store.pictures.len() >= MAX_CONTENT_TRACKED {
            store.pictures.clear();
        }
        for picture in pictures {
            store.failures.remove(&picture);
            store.pictures.insert(picture);
        }
        for (picture, message) in failed {
            store.pictures.remove(&picture);
            store.fail(picture, message);
        }
        store.answered(request.request_id);
    }

    pub fn forget_content_batch(&mut self, batch: u64) {
        let store = &mut self.content;
        if store.batches.remove(&batch).is_some() {
            for waiters in store.waiters.values_mut() {
                waiters.retain(|waiting| *waiting != batch);
            }
        }
    }

    pub fn cached_content(&mut self, content_id: &str) -> Option<ContentResponse> {
        let store = &mut self.content;
        let value = store.cache.get(content_id).map(|entry| ContentResponse {
            bytes: entry.bytes.clone(),
            content_type: entry.content_type.clone(),
        });
        if value.is_some() {
            store.touch(content_id);
        }
        value
    }

    pub fn asset_status(&mut self, content_id: &str) -> AssetStatus {
        let store = &mut self.content;
        if store.cache.contains_key(content_id) {
            store.touch(content_id);
            AssetStatus::Loaded
        } else if store.pictures.contains(content_id) {
            AssetStatus::Loaded
        } else if store.inflight.contains_key(content_id)
            || store
                .pictures_inflight
                .values()
                .flatten()
                .any(|picture| picture == content_id)
        {
            AssetStatus::Loading
        } else if store.failures.contains_key(content_id) {
            AssetStatus::Failed
        } else {
            AssetStatus::None
        }
    }

    pub fn content_is_cached(&self, content_id: &str) -> bool {
        self.content.cache.contains_key(content_id)
    }

    pub fn content_events(&self) -> &EventLog<ContentPreloaded> {
        &self.content.events
    }

    pub(crate) fn begin_frame_content(&mut self) {
        self.content.events.begin_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::valid_content_id;

    #[test]
    fn content_id_rejects_remote() {
        assert!(valid_content_id("asset://images/ui/logo.png"));
        assert!(!valid_content_id("asset://images/../secret.png"));
        assert!(!valid_content_id("astassetid://123"));
        assert!(!valid_content_id("https://example.test/hat.png"));
        assert!(!valid_content_id("http://example.test/hat.png"));
        assert!(!valid_content_id("example://123"));
        assert!(!valid_content_id("example://textures/icon.png"));
    }
}
