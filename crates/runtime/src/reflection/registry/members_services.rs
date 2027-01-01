use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{
    MemberDescriptor, declared, event, method, property,
};
use crate::reflection::{EnumValue, PropertyCategory, Variant};

pub(super) fn add_members_services(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Graphics {
        members.extend([
            property(
                "QualityLevel",
                Variant::Enum(EnumValue {
                    enum_name: "GraphicsQuality",
                    value: 3,
                }),
            )
            .read_only(),
            property(
                "AntiAliasing",
                Variant::Enum(EnumValue {
                    enum_name: "AntiAliasing",
                    value: 3,
                }),
            )
            .read_only(),
        ]);
    }
    if id == Network {
        let entries: Vec<MemberDescriptor> = [
            crate::world_api::network_service_traffic_reflection(id),
            crate::world_api::network_service_listening_reflection(id),
            crate::world_api::network_service_joining_reflection(id),
            crate::world_api::network_service_session_reflection(id),
        ]
        .concat();
        members.extend(
            [
                "Mode",
                "Transport",
                "Connected",
                "ServerTime",
                "ServerTickRate",
                "ClientCount",
                "Port",
                "Ping",
                "SentBytes",
                "ReceivedBytes",
                "ConnectionChanged",
                "GetStats",
                "GetConnections",
                "GetClientCount",
                "GetConnectionQuality",
            ]
            .map(|name| declared(&entries, name)),
        );
    }
    if id == Reflection {
        members.extend([
            method("CanParent"),
            method("GetAcceptedChildren"),
            method("GetHome"),
            method("GetClass"),
            method("GetClasses"),
            method("GetFamilies"),
            method("ClassIsA"),
            method("GetThreadSafety"),
        ]);
    }
    if id == Text {
        members.push(method("GetTextSize"));
        members.push(method("GetRichTextSize"));
    }
    if id == Stats {
        let entries: Vec<MemberDescriptor> = [
            crate::world_api::stats_memory_reflection(id),
            crate::world_api::stats_reports_reflection(id),
        ]
        .concat();
        members.extend(
            ["GetMemoryUsageMb", "GetTotalMemoryUsageMb", "Report"]
                .map(|name| declared(&entries, name)),
        );
    }
    if id == StatsItem {
        let entries: Vec<MemberDescriptor> = [
            crate::world_api::stats_item_value_reflection(id),
            crate::world_api::stats_item_queries_reflection(id),
        ]
        .concat();
        members.extend(
            ["Value", "StringValue", "GetValue", "GetValueString"]
                .map(|name| declared(&entries, name)),
        );
    }
    if id == Assets {
        members.extend(crate::world_api::asset_service_preload_reflection(id));
        let content = crate::world_api::asset_service_content_reflection(id);
        let queries = crate::world_api::asset_service_queries_reflection(id);
        members.extend([
            declared(&content, "GetStatus"),
            declared(&queries, "GetPendingShaderCount"),
            declared(&queries, "GetTextureGraphOutput"),
            declared(&content, "CreateEditableImage"),
        ]);
    }
    if id == Settings {
        members.extend(crate::world_api::settings_queries_reflection(id));
        members.extend(crate::world_api::settings_registry_reflection(id));
    }
    if id == Selection {
        members.extend([method("Get"), method("Set"), event("SelectionChanged")]);
    }
    if id == UI {
        let families = [
            crate::world_api::gui_service_focus_reflection(id),
            crate::world_api::gui_service_screen_reflection(id),
            crate::world_api::gui_service_queries_reflection(id),
            crate::world_api::gui_service_core_reflection(id),
            crate::world_api::gui_service_signals_reflection(id),
        ];
        let declared = |name: &str| {
            families
                .iter()
                .flatten()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend([
            declared("TouchControlsEnabled"),
            declared("FocusedObject"),
            declared("FocusVisible"),
            declared("ScreenReaderActive"),
            declared("KeyboardNavigation"),
            declared("FocusRingColor"),
            declared("FocusRingThickness"),
            declared("MenuIsOpen"),
            declared("GetScreenResolution"),
            declared("GetGuiInset"),
            declared("IsWindows"),
            declared("IsTenFootInterface"),
            declared("FocusFirst"),
            declared("Announce"),
            declared("SetGlobalGuiInset"),
            declared("SetMenuIsOpen"),
            declared("GetBuiltInEnabled"),
            declared("SetBuiltInEnabled"),
            method("SetCore"),
            method("RegisterSetCore"),
            method("GetCore"),
            method("RegisterGetCore"),
            declared("SetCoreSetting"),
            declared("RequestCoreAction"),
            declared("SendCoreChatMessage"),
            declared("MenuOpened"),
            declared("MenuClosed"),
        ]);
    }
    if id == Log {
        members.extend([method("History"), method("Clear"), event("Message")]);
    }
    if id == TranslationTable {
        let entries: Vec<MemberDescriptor> = [
            crate::world_api::translation_table_entries_reflection(id),
            crate::world_api::translation_table_lookup_reflection(id),
        ]
        .concat();
        members.extend(
            ["Set", "Get", "Remove", "RemoveAll", "Keys", "Locales"]
                .map(|name| declared(&entries, name)),
        );
    }
    if id == Localization {
        let entries = crate::world_api::localization_service_locale_reflection(id);
        members.extend(["Translator", "TranslatorFor"].map(|name| declared(&entries, name)));
    }
    if id == Tests {
        members.extend([
            property("Running", Variant::Bool(true)).read_only(),
            property("Checks", Variant::Int(0)).read_only(),
            property("Failures", Variant::Int(0)).read_only(),
            property("Input", Variant::Nil).read_only(),
            method("Check"),
            method("Fail"),
            method("Finish"),
            method("Summary"),
            event("Checked"),
            event("Finished"),
        ]);
    }
    if id == History {
        members.extend([
            property("CanUndo", Variant::Bool(false)).read_only(),
            property("CanRedo", Variant::Bool(false)).read_only(),
            property("UndoLabel", Variant::Nil).read_only(),
            property("RedoLabel", Variant::Nil).read_only(),
            method("Undo"),
            method("Redo"),
            event("Undone"),
            event("Redone"),
        ]);
    }
    if id == Replication {
        let rules = crate::world_api::replication_service_rules_reflection(id);
        let queries = crate::world_api::replication_service_queries_reflection(id);
        let declared = |name: &str| {
            rules
                .iter()
                .chain(&queries)
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend(
            [
                "SetAlwaysRelevant",
                "IsAlwaysRelevant",
                "SetAudience",
                "GetAudience",
                "AddInterestVolume",
                "RemoveInterestVolume",
                "SetStreamingRadius",
                "GetSimulationSettings",
                "SetSimulationSettings",
            ]
            .map(declared),
        );
    }
    if id == Players {
        let mut roster = crate::world_api::players_roster_reflection(id);
        roster.extend(crate::world_api::players_actions_reflection(id));
        roster.extend(crate::world_api::players_signals_reflection(id));
        let declared = |name: &str| {
            roster
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend([
            declared("LocalPlayer"),
            method("SetJoinFilter").server_only(),
            method("SetAdminCommand").server_only(),
            declared("PlayerAdded"),
            declared("PlayerRemoving"),
            declared("GetPlayers"),
            declared("GetPlayerFromBody"),
            declared("GetPlayerByUserId"),
            declared("Chat"),
        ]);
    }
    if id == Player {
        let mut settings = crate::world_api::player_settings_reflection(id);
        settings.extend(crate::world_api::player_account_reflection(id));
        settings.extend(crate::world_api::player_actions_reflection(id));
        settings.extend(crate::world_api::player_chat_reflection(id));
        let declared = |name: &str| {
            settings
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend([
            declared("UserId"),
            declared("DisplayName"),
            property("ControlsEnabled", Variant::Bool(true))
                .in_category(PropertyCategory::Behavior)
                .live_only(),
            declared("Move"),
            method("GetIPAddress").server_only(),
            method("GetConnectionInfo").server_only(),
            method("SendNotice").server_only(),
            declared("Kick"),
            declared_in(
                &crate::world_api::player_social_reflection(id),
                "IsFriendsWith",
            ),
            declared("Chatted"),
            declared_in(&crate::world_api::player_notices_reflection(id), "Idled"),
            declared_in(
                &crate::world_api::player_notices_reflection(id),
                "OnTeleport",
            ),
        ]);
    }
    if id == Tweens {
        let tweens = crate::world_api::tween_service_tweens_reflection(id);
        members.extend([
            declared(&tweens, "Create"),
            method("GetValue"),
            method("SmoothDamp"),
        ]);
    }
    if id == Time {
        members.extend(crate::world_api::time_state_reflection(id));
        members.extend([
            method("BindRender"),
            event("Render"),
            event("BeforeAnimation"),
            event("BeforeSimulation"),
            event("Update"),
        ]);
    }
    if id == Tags {
        members.extend([
            method("GetTagged"),
            method("GetAllTags"),
            method("GetAddedSignal"),
            method("GetRemovedSignal"),
        ]);
    }
    if id == Tweens {
        members.push(declared(
            &crate::world_api::tween_service_tweens_reflection(id),
            "Create",
        ));
    }
    if id == Input {
        members.extend([event("Began"), event("Ended"), event("Changed")]);
    }
    if id == Http {
        members.extend(crate::world_api::http_service_requests_reflection(id));
    }
    if id == Scenes {
        let entries: Vec<MemberDescriptor> = [
            crate::world_api::place_service_listing_reflection(id),
            crate::world_api::place_service_moves_reflection(id),
        ]
        .concat();
        members.extend(
            [
                "Current", "All", "Arrival", "Origin", "Spawn", "Session", "Find", "Tagged", "Go",
                "Back", "Send", "Leaving",
            ]
            .map(|name| declared(&entries, name)),
        );
    }
    if id == Navigation && crate::world::navigation::is_available() {
        members.extend(crate::world_api::pathfinding_service_paths_reflection(id));
    }
    if id == Physics {
        let groups = crate::world_api::physics_service_groups_reflection(id);
        let queries = crate::world_api::physics_service_queries_reflection(id);
        let declared = |name: &str| {
            groups
                .iter()
                .chain(&queries)
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} is declared with its family"))
                .clone()
        };
        members.extend(
            [
                "CreateCollisionGroup",
                "CollisionGroupSetCollidable",
                "CollisionGroupsAreCollidable",
            ]
            .map(declared),
        );
    }
    if id == Chat {
        let entries = crate::world_api::chat_bubbles_reflection(id);
        members.extend(["Chatted", "Chat"].map(|name| declared(&entries, name)));
    }
    if id == Storage {
        members.extend(crate::world_api::storage_service_stores_reflection(id));
    }
}

fn declared_in(entries: &[MemberDescriptor], name: &str) -> MemberDescriptor {
    declared(entries, name)
}
