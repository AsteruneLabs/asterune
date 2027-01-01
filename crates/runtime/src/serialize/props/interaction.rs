use super::value::{get_bool, get_i32, get_string};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Prompts => {
            let fresh = crate::instance::PromptsComponent::default();
            Component::Prompts(crate::instance::PromptsComponent {
                enabled: get_bool(p, "Enabled").unwrap_or(fresh.enabled),
                max_prompts_visible: get_i32(p, "MaxPromptsVisible")
                    .map_or(fresh.max_prompts_visible, |value| value.max(0) as usize),
                card: get_string(p, "Card").unwrap_or_default(),
            })
        }
        Chat => Component::Chat(crate::instance::ChatComponent {
            bubble: get_string(p, "Bubble").unwrap_or_default(),
        }),
        _ => unreachable!("class routed to the interaction property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Prompts(v) => {
            p.insert("Enabled", PropVal::Bool(v.enabled));
            p.insert(
                "MaxPromptsVisible",
                PropVal::Int(i32::try_from(v.max_prompts_visible).unwrap_or(i32::MAX)),
            );
            p.insert("Card", PropVal::String(v.card.clone()));
        }
        Component::Chat(v) => {
            p.insert("Bubble", PropVal::String(v.bubble.clone()));
        }
        _ => unreachable!("component routed to the interaction property codec"),
    }
}
