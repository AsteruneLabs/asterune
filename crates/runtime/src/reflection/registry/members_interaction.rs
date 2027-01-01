use crate::instance::ClassId;
use crate::reflection::registry::descriptors::MemberDescriptor;

pub(super) fn add_members_interaction(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Prompts {
        members.extend(crate::world_api::proximity_prompt_service_options_reflection(id));
        members.extend(crate::world_api::proximity_prompt_service_shown_reflection(
            id,
        ));
        members.extend(crate::world_api::proximity_prompt_service_signals_reflection(id));
    }
    if id == Explosion {
        members.extend(crate::world_api::explosion_signals_reflection(id));
    }
}
