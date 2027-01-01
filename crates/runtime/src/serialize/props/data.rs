use super::value::{get_f64, get_string};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        TranslationTable => {
            Component::TranslationTable(crate::instance::TranslationTableComponent {
                entries: get_string(p, "Entries")
                    .and_then(|json| serde_json::from_str(&json).ok())
                    .unwrap_or_default(),
            })
        }
        StatsItem => Component::StatsItem(crate::instance::StatsItemComponent {
            value: get_f64(p, "Value").unwrap_or(0.0),
            string_value: get_string(p, "StringValue")
                .unwrap_or_else(|| get_f64(p, "Value").unwrap_or(0.0).to_string()),
            metric: crate::instance::StatsMetric::None,
        }),
        _ => unreachable!("class routed to the data property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::StatsItem(v) => {
            p.insert("Value", PropVal::Double(v.value));
            p.insert("StringValue", PropVal::String(v.string_value.clone()));
        }
        Component::TranslationTable(v) => {
            if !v.entries.is_empty()
                && let Ok(json) = serde_json::to_string(&v.entries)
            {
                p.insert("Entries", PropVal::String(json));
            }
        }
        _ => unreachable!("component routed to the data property codec"),
    }
}
