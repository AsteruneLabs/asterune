use super::value::{get_blob, get_f32, get_string};
use super::{PropMap, PropVal};
use crate::instance::{ClassId, FoliageComponent};
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    debug_assert_eq!(class, ClassId::Foliage);
    decode_foliage(p)
}

fn decode_foliage(p: &PropMap) -> Component {
    let d = FoliageComponent::default();
    let types = get_string(p, "FoliageTypes")
        .and_then(|text| FoliageComponent::types_from_json(&text))
        .unwrap_or(d.types);
    let (cells, problems) = get_blob(p, "FoliageCells")
        .map(FoliageComponent::cells_from_bytes)
        .unwrap_or_default();
    for problem in problems {
        tracing::warn!("Foliage: a saved cell was dropped: {problem}");
    }
    Component::Foliage(Box::new(
        FoliageComponent {
            types,
            cells: cells.into(),
            stream_distance: get_f32(p, "StreamDistance").unwrap_or(d.stream_distance),
            revision: 0,
        }
        .sanitized(),
    ))
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    let Component::Foliage(v) = &record.component else {
        unreachable!("component routed to the entity property codec");
    };
    p.insert("FoliageTypes", PropVal::String(v.types_json()));
    p.insert("FoliageCells", PropVal::Blob(v.cells_bytes().into()));
    p.insert("StreamDistance", PropVal::Float(v.stream_distance));
}
