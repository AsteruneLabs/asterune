use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{MemberDescriptor, event, method, property};
use crate::reflection::{EnumValue, PropertyCategory, Variant};

pub(super) fn add_members_scripting(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    let declared = |entries: &[MemberDescriptor], name: &str| {
        entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("{name} is declared with its family"))
            .clone()
    };
    if id == RemoteEvent {
        let firing = crate::world_api::remote_event_firing_reflection(id);
        members.extend(
            [
                "OnServerEvent",
                "OnClientEvent",
                "FireServer",
                "FireClient",
                "FireAllClients",
            ]
            .map(|name| declared(&firing, name)),
        );
    }
    if id == RemoteFunction {
        members.extend([
            event("OnServerInvoke"),
            event("OnClientInvoke"),
            method("InvokeServer"),
            method("InvokeClient"),
        ]);
    }
    if id == RemoteEvent || id == RemoteFunction {
        let entries: Vec<MemberDescriptor> = if id == RemoteEvent {
            [
                crate::world_api::remote_event_transport_reflection(id),
                crate::world_api::remote_event_queries_reflection(id),
            ]
            .concat()
        } else {
            [
                crate::world_api::remote_function_transport_reflection(id),
                crate::world_api::remote_function_queries_reflection(id),
            ]
            .concat()
        };
        members.extend(
            [
                "DeliveryMode",
                "Channel",
                "Priority",
                "RateLimit",
                "SetArgumentTypes",
                "GetArgumentTypes",
                "Rejected",
            ]
            .map(|name| declared(&entries, name)),
        );
    }
    if id == BindableEvent {
        members.extend([event("Event"), method("Fire")]);
    }
    if id == BindableFunction {
        members.extend([property("OnInvoke", Variant::Nil), method("Invoke")]);
    }
    if id.is_a("LuaSourceContainer") {
        members.push(property("Source", Variant::String(String::new())));
        if id.is_a("BaseScript") {
            members.push(
                property("Disabled", Variant::Bool(false)).in_category(PropertyCategory::Behavior),
            );
        }
        if id == Script {
            members.push(
                property(
                    "RunsOn",
                    Variant::Enum(EnumValue {
                        enum_name: "RunsOn",
                        value: 0,
                    }),
                )
                .in_category(PropertyCategory::Behavior),
            );
            members.push(
                property("StartsEarly", Variant::Bool(false))
                    .in_category(PropertyCategory::Behavior),
            );
        }
    }
    if id == ExecutionGroup {
        members.extend([
            property(
                "ExecutionMode",
                Variant::Enum(EnumValue {
                    enum_name: "ExecutionMode",
                    value: 0,
                }),
            )
            .in_category(PropertyCategory::Behavior),
            method("Message"),
            method("OnMessage"),
            method("OnMessageParallel"),
            method("GetScripts"),
        ]);
    }
}
