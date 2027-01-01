use asterune_platform::time::{SystemTime, UNIX_EPOCH};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Guid {
    pub scope: Arc<str>,
    pub index: u64,
}

impl Guid {
    pub fn readable_string(&self, scope_length: usize) -> String {
        if scope_length == 0 {
            return self.index.to_string();
        }
        let start = self.scope.len().min(3);
        let trimmed: String = self.scope[start..].chars().take(scope_length).collect();
        format!("{trimmed}_{}", self.index)
    }

    pub fn readable_debug_id(&self) -> String {
        self.readable_string(4)
    }
}

#[derive(Clone, Debug)]
pub struct GuidGenerator {
    scope: Arc<str>,
    next_index: u64,
}

impl GuidGenerator {
    pub fn new() -> Self {
        Self {
            scope: generate_scope(),
            next_index: 1,
        }
    }

    pub(crate) fn reserve(&mut self, count: u64) -> (Arc<str>, u64) {
        let first = self.next_index;
        self.next_index += count;
        (self.scope.clone(), first)
    }

    pub fn allocate(&mut self) -> Guid {
        let index = self.next_index;
        self.next_index += 1;
        Guid {
            scope: self.scope.clone(),
            index,
        }
    }
}

impl Default for GuidGenerator {
    fn default() -> Self {
        Self::new()
    }
}

fn generate_scope() -> Arc<str> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut mix = nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    mix = (mix ^ (mix >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mix = (mix ^ (mix >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mix ^= mix >> 31;
    Arc::from(format!("AST{mix:016X}").as_str())
}

pub fn fresh_unique_id() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut mix = nanos
        ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(asterune_platform::process_id()).rotate_left(32);
    mix = (mix ^ (mix >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mix = (mix ^ (mix >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mix ^= mix >> 31;
    mix.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_string_strips_prefix_and_clamps() {
        let guid = Guid {
            scope: Arc::from("ASTABCDEF0123"),
            index: 42,
        };
        assert_eq!(guid.readable_string(4), "ABCD_42");
        assert_eq!(guid.readable_string(0), "42");
        assert_eq!(guid.readable_debug_id(), "ABCD_42");
    }

    #[test]
    fn distinct_generators_use_distinct_scopes() {
        let mut a = GuidGenerator::new();
        let mut b = GuidGenerator::new();
        assert_ne!(a.allocate().scope, b.allocate().scope);
    }
}
