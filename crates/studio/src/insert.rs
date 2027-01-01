use crate::i18n::{StudioPolicy, tr};
use asterune_game_core::api::Family;
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
pub(crate) use asterune_studio_document::insert::{authored_service, destination};

pub(crate) fn refusal(
    arena: &InstanceArena,
    class: ClassId,
    selection: Option<InstanceId>,
) -> String {
    asterune_studio_document::insert::refusal::<StudioPolicy>(arena, class, selection)
}

pub(crate) fn family_label(family: Family) -> String {
    match family {
        Family::Object => tr!("common.labels.objects"),
        Family::Lighting => tr!("common.labels.lighting"),
        Family::Effect => tr!("common.labels.effects"),
        Family::Appearance => tr!("common.labels.appearance"),
        Family::Sound => tr!("settings.audio.sound"),
        Family::Script => tr!("common.labels.scripts"),
        Family::Value => tr!("common.labels.values"),
        Family::Interface => tr!("common.labels.interface"),
        Family::Physics => tr!("common.labels.physics"),
        Family::Animation => tr!("common.labels.animation"),
        Family::Service => tr!("common.labels.services"),
        Family::Other => tr!("insert.labels.other"),
    }
}

pub(crate) fn describe(arena: &InstanceArena, id: Option<InstanceId>) -> String {
    id.and_then(|id| arena.get(id))
        .map(|node| node.name.clone())
        .unwrap_or_else(|| tr!("insert.labels.nowhere"))
}
