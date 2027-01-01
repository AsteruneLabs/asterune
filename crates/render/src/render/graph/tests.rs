use super::*;

#[test]
fn every_built_in_id_is_known() {
    for pass in builtin_passes() {
        assert!(ALL_BUILTIN_IDS.contains(&pass.id), "{} is missing", pass.id);
    }
}
