use std::collections::BTreeMap;

use asterune_engine::assets::icons::VECTOR_SOURCES;

const SAME: &[(&str, &[&str])] = &[
    ("dock tabs", &["Properties", "Inspector2"]),
    ("Model tab", &["empty", "point"]),
    ("Test tab", &["problems", "vr-runtime"]),
];

#[test]
fn neighbouring_icons_are_distinct() {
    let lines = super::tasks::run_feature_spec(include_str!("icons_feature.astra"), "icons");
    let mut wearers: BTreeMap<(&str, &str), Vec<(&str, &str)>> = BTreeMap::new();
    for line in &lines {
        let Some(row) = line.strip_prefix("ICON|") else {
            continue;
        };
        let [surface, id, name] = row.split('|').collect::<Vec<_>>()[..] else {
            panic!("malformed row: {row}");
        };
        let drawing = VECTOR_SOURCES
            .iter()
            .find(|(icon, _)| *icon == name)
            .unwrap_or_else(|| panic!("{surface}: {id} names no icon: {name}"))
            .1;
        wearers
            .entry((surface, drawing.trim()))
            .or_default()
            .push((id, name));
    }
    let surfaces: std::collections::BTreeSet<&str> =
        wearers.keys().map(|(surface, _)| *surface).collect();
    assert_eq!(surfaces.len(), 12, "{surfaces:?}");
    let shared: Vec<String> = wearers
        .iter()
        .filter(|((surface, _), worn)| {
            let ids: Vec<&str> = worn.iter().map(|(id, _)| *id).collect();
            worn.len() > 1 && !SAME.contains(&(*surface, ids.as_slice()))
        })
        .map(|((surface, _), worn)| format!("{surface}: {worn:?}"))
        .collect();
    assert!(shared.is_empty(), "{}", shared.join("\n"));
}
