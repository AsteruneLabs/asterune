use std::collections::HashMap;
use std::hash::{Hash, Hasher};

pub const SHADER_PARAMETERS: usize = 16;
pub const MATERIAL_SHADER_PARAMETERS: usize = 8;
pub const PARTICLE_OPERATOR_PARAMETERS: usize = 4;
pub const MAX_SHADER_SOURCE: usize = 64 * 1024;

pub fn source_hash(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug, Default)]
pub struct ShaderReports {
    results: HashMap<u64, Option<String>>,
    pending: u32,
}

impl ShaderReports {
    pub fn absorb(&mut self, fresh: Vec<(u64, Option<String>)>, pending: u32) {
        if self.results.len() > 4096 {
            self.results.clear();
        }
        self.results.extend(fresh);
        self.pending = pending;
    }

    pub fn compile_result(&self, source: &str) -> Option<Option<String>> {
        self.results.get(&source_hash(source)).cloned()
    }

    pub fn pending(&self) -> u32 {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_caches_shader_compile_results() {
        let mut reports = ShaderReports::default();
        assert_eq!(reports.compile_result("fn a() {}"), None);
        reports.absorb(
            vec![
                (source_hash("fn a() {}"), None),
                (source_hash("fn b( {"), Some("expected ')'".into())),
            ],
            3,
        );
        assert_eq!(reports.compile_result("fn a() {}"), Some(None));
        assert_eq!(
            reports.compile_result("fn b( {"),
            Some(Some("expected ')'".into()))
        );
        assert_eq!(reports.pending(), 3);
    }
}
