use asterune_platform::time::{Duration, Instant};
use std::collections::{HashMap, HashSet, VecDeque};

use asterune_game_core::blobs::{BlobHash, BlobKind};
use asterune_game_protocol::{BlobId, ServerMessage};

const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const MAX_RETRIES: u8 = 5;

#[derive(Default)]
pub(in crate::app) struct BlobGate {
    waiting: HashSet<BlobId>,
    retry_at: Option<Instant>,
    retries: u8,
    unavailable: HashSet<BlobId>,
    pieces: HashMap<BlobId, Vec<Option<Vec<u8>>>>,
    queue: VecDeque<ServerMessage>,
}

#[derive(Default)]
pub(in crate::app) struct Released {
    pub(in crate::app) ready: Vec<ServerMessage>,
    pub(in crate::app) request: Vec<BlobId>,
}

fn named(message: &ServerMessage) -> &[BlobId] {
    match message {
        ServerMessage::PlaceContent { blobs, .. } | ServerMessage::Instances { blobs, .. } => blobs,
        _ => &[],
    }
}

fn missing_in_store(blobs: &[BlobId]) -> Vec<BlobId> {
    if blobs.is_empty() {
        return Vec::new();
    }
    let store = asterune_game_core::blobs::project_store();
    blobs
        .iter()
        .copied()
        .filter(|(kind, hash)| {
            let Some(kind) = BlobKind::from_byte(*kind) else {
                return false;
            };
            store
                .as_ref()
                .is_none_or(|store| !store.contains(kind, BlobHash(*hash)))
        })
        .collect()
}

impl BlobGate {
    pub(super) fn retry(&mut self, now: Instant) -> Result<Vec<BlobId>, &'static str> {
        if self.retry_at.is_none_or(|deadline| now < deadline) {
            return Ok(Vec::new());
        }
        if self.retries == MAX_RETRIES {
            return Err("Timed out waiting for game assets.");
        }
        self.retries += 1;
        self.retry_at = Some(now + RETRY_INTERVAL);
        Ok(self.waiting.iter().copied().collect())
    }

    fn missing(&self, blobs: &[BlobId]) -> Vec<BlobId> {
        let mut lacking = missing_in_store(blobs);
        lacking.retain(|blob| !self.unavailable.contains(blob));
        lacking
    }

    pub(in crate::app) fn hold(
        &mut self,
        message: &ServerMessage,
        current: u32,
    ) -> Option<Vec<BlobId>> {
        if !self.queue.is_empty() {
            if matches!(message, ServerMessage::Physics { delivery, .. }
                | ServerMessage::Predicted { delivery, .. } if *delivery == current)
            {
                return None;
            }
            self.queue.push_back(message.clone());
            return Some(Vec::new());
        }
        let lacking = self.missing(named(message));
        if lacking.is_empty() {
            return None;
        }
        let request: Vec<BlobId> = lacking
            .iter()
            .copied()
            .filter(|blob| self.waiting.insert(*blob))
            .collect();
        self.queue.push_back(message.clone());
        self.retry_at = Some(Instant::now() + RETRY_INTERVAL);
        Some(request)
    }

    pub(in crate::app) fn receive(
        &mut self,
        blob: BlobId,
        index: u32,
        count: u32,
        bytes: Vec<u8>,
    ) -> Released {
        if !self.waiting.contains(&blob) {
            return Released::default();
        }
        if count == 0 {
            tracing::warn!(hash = %BlobHash(blob.1), "The server has no blob it named");
            self.waiting.remove(&blob);
            self.pieces.remove(&blob);
            self.unavailable.insert(blob);
        } else {
            let pieces = self
                .pieces
                .entry(blob)
                .or_insert_with(|| vec![None; count as usize]);
            let Some(slot @ None) = pieces.get_mut(index as usize) else {
                return Released::default();
            };
            *slot = Some(bytes);
            if pieces.iter().all(Option::is_some) {
                let whole: Vec<u8> = self
                    .pieces
                    .remove(&blob)
                    .unwrap_or_default()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .collect();
                self.store(blob, &whole);
                self.waiting.remove(&blob);
            }
        }
        self.retries = 0;
        self.retry_at = Some(Instant::now() + RETRY_INTERVAL);
        if !self.waiting.is_empty() {
            return Released::default();
        }
        let mut released = Released::default();
        while let Some(message) = self.queue.pop_front() {
            let lacking: Vec<BlobId> = self
                .missing(named(&message))
                .into_iter()
                .filter(|blob| !self.pieces.contains_key(blob))
                .collect();
            if lacking.is_empty() {
                released.ready.push(message);
                continue;
            }
            released.request = lacking
                .iter()
                .copied()
                .filter(|blob| self.waiting.insert(*blob))
                .collect();
            self.queue.push_front(message);
            break;
        }
        if self.waiting.is_empty() {
            self.retry_at = None;
        }
        released
    }

    fn store(&self, (kind, hash): BlobId, bytes: &[u8]) {
        let (Some(kind), Some(store)) = (
            BlobKind::from_byte(kind),
            asterune_game_core::blobs::project_store(),
        ) else {
            return;
        };
        let hash = BlobHash(hash);
        if BlobHash::of(bytes) != hash {
            tracing::warn!(%hash, "A blob from the server did not match its hash; dropped");
            return;
        }
        if let Err(error) = store.write_hashed(kind, hash, bytes) {
            tracing::warn!(%hash, %error, "A blob from the server could not be kept");
        }
        #[cfg(all(target_family = "wasm", feature = "net-udp"))]
        crate::web::received::keep((kind as u8, hash.0), bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static PROJECT_DIR: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn instances(blobs: Vec<BlobId>) -> ServerMessage {
        ServerMessage::Instances {
            delivery: 0,
            updates: Vec::new(),
            records: Vec::new(),
            bytes: Vec::new(),
            blobs,
        }
    }

    #[test]
    fn messages_wait_for_referenced_blobs_in_order() {
        let _guard = PROJECT_DIR.lock().unwrap();
        let root = asterune_testkit::scratch("engine-blob-gate");
        asterune_game_core::blobs::set_project_dir(Some(root.clone()));
        let bytes = b"a mesh".to_vec();
        let blob = (BlobKind::Mesh as u8, BlobHash::of(&bytes).0);
        let mut gate = BlobGate::default();
        assert_eq!(
            gate.hold(&instances(Vec::new()), 0),
            None,
            "nothing named: applied at once"
        );
        assert_eq!(
            gate.hold(&instances(vec![blob]), 0),
            Some(vec![blob]),
            "held, and asked for"
        );
        assert_eq!(
            gate.hold(&ServerMessage::Pong(7), 0),
            Some(Vec::new()),
            "what follows waits behind it"
        );
        let released = gate.receive(blob, 0, 2, bytes[..3].to_vec());
        assert!(released.ready.is_empty(), "half a blob lets nothing go");
        let released = gate.receive(blob, 1, 2, bytes[3..].to_vec());
        assert_eq!(released.ready.len(), 2, "both, in order");
        assert!(matches!(released.ready[1], ServerMessage::Pong(7)));
        assert_eq!(
            gate.hold(&instances(vec![blob]), 0),
            None,
            "kept: named again, nothing to fetch"
        );
        asterune_game_core::blobs::set_project_dir(None);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_server_blob_is_not_requested_again() {
        let _guard = PROJECT_DIR.lock().unwrap();
        let root = asterune_testkit::scratch("engine-blob-gate-lacking");
        asterune_game_core::blobs::set_project_dir(Some(root.clone()));
        let blob = (BlobKind::Mesh as u8, BlobHash::of(b"nowhere").0);
        let mut gate = BlobGate::default();
        assert_eq!(gate.hold(&instances(vec![blob]), 0), Some(vec![blob]));
        gate.hold(&instances(vec![blob]), 0);
        let released = gate.receive(blob, 0, 0, Vec::new());
        assert_eq!(released.ready.len(), 2, "both go ahead without it");
        assert!(released.request.is_empty(), "and it is not asked for again");
        assert_eq!(gate.hold(&instances(vec![blob]), 0), None);
        asterune_game_core::blobs::set_project_dir(None);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retry_requests_only_outstanding_blobs() {
        let mut gate = BlobGate::default();
        let a = (0, [71; 16]);
        let b = (0, [72; 16]);
        assert_eq!(gate.hold(&instances(vec![a, b]), 0), Some(vec![a, b]));
        gate.receive(a, 0, 0, Vec::new());
        let now = Instant::now();
        assert!(gate.retry(now).unwrap().is_empty());
        let later = now + Duration::from_secs(6);
        assert_eq!(gate.retry(later).unwrap(), [b]);
        assert!(gate.retry(later).unwrap().is_empty());
        assert_eq!(gate.receive(b, 0, 0, Vec::new()).ready.len(), 1);
        assert!(
            gate.retry(later + Duration::from_secs(10))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn missing_blob_retries_expire() {
        let mut gate = BlobGate::default();
        let blob = (0, [73; 16]);
        assert_eq!(gate.hold(&instances(vec![blob]), 0), Some(vec![blob]));
        let now = Instant::now();
        for attempt in 1..=5 {
            assert_eq!(
                gate.retry(now + Duration::from_secs(5 * attempt)).unwrap(),
                [blob]
            );
        }
        assert!(gate.retry(now + Duration::from_secs(30)).is_err());
    }

    #[test]
    fn current_motion_bypasses_blob_wait() {
        let mut gate = BlobGate::default();
        gate.queue.push_back(instances(Vec::new()));
        let motion = |delivery| ServerMessage::Physics {
            delivery,
            server_tick: 90,
            bodies: Vec::new(),
        };
        assert_eq!(gate.hold(&motion(2), 2), None);
        assert_eq!(gate.hold(&motion(3), 2), Some(Vec::new()));
        assert_eq!(gate.queue.len(), 2);
    }
}
