use crate::instance::ClassId;
use crate::world::model::World;

pub use asterune_core_types::event_log::EventLog;

pub const CHAT_MAX_CHARS: usize = 200;

pub fn chat_text(message: &str) -> String {
    message
        .trim()
        .chars()
        .filter(|ch| !ch.is_control() || *ch == ' ')
        .take(CHAT_MAX_CHARS)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    pub player_id: i64,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub category: String,
    pub severity: String,
    pub title: Option<String>,
    pub message: String,
    pub duration: Option<f32>,
}

impl Notice {
    pub fn game(severity: &str, message: impl Into<String>) -> Self {
        Self {
            category: "game".into(),
            severity: severity.into(),
            title: None,
            message: message.into(),
            duration: None,
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self::game("info", message)
    }

    pub fn success(message: impl Into<String>) -> Self {
        Self::game("success", message)
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Self::game("warning", message)
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::game("error", message)
    }

    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn for_seconds(mut self, seconds: f32) -> Self {
        self.duration = Some(seconds);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EmoteRequest {
    pub player_id: i64,
    pub emote: String,
}

impl World {
    pub fn request_core_action(&mut self, action: crate::session::CoreActionRequest) {
        self.core_actions.push(action);
    }

    pub fn session_status(&self) -> &crate::session::SessionStatus {
        &self.session
    }

    pub fn set_session_status(&mut self, status: crate::session::SessionStatus) {
        if self.session != status {
            self.session = status;
        }
    }

    pub fn request_core_setting(&mut self, request: crate::session::CoreSettingRequest) {
        if let Some(pending) = self
            .core_settings
            .iter_mut()
            .find(|pending| pending.name == request.name)
        {
            pending.value = request.value;
        } else {
            self.core_settings.push(request);
        }
    }

    pub fn take_core_settings(&mut self) -> Vec<crate::session::CoreSettingRequest> {
        std::mem::take(&mut self.core_settings)
    }

    pub fn client_settings(&self) -> &serde_json::Value {
        &self.client_settings
    }

    pub fn set_client_settings(&mut self, settings: serde_json::Value) {
        if settings != self.client_settings {
            self.take_player_settings(&settings);
            self.read_user_bindings(&settings);
            if let Some(service) = self.data_model.get_service(ClassId::Graphics) {
                for (key, property) in [
                    ("vsync", "VSync"),
                    ("frameCap", "FrameCap"),
                    ("renderScale", "RenderScale"),
                ] {
                    if settings.get(key) != self.client_settings.get(key) {
                        self.instances_mut().notify_changed(service, property);
                    }
                }
            }
        }
        self.client_settings = settings;
    }

    pub fn set_package_permissions(
        &mut self,
        permissions: std::collections::HashMap<String, Vec<String>>,
    ) {
        let mut names: Vec<&str> = permissions.keys().map(String::as_str).collect();
        names.sort_unstable();
        self.set_used_packages(&names);
        self.package_permissions = permissions;
    }

    pub fn set_used_packages(&mut self, names: &[impl AsRef<str>]) {
        let list = names
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(settings) = self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
        {
            let _ = self.instances_mut().set_attribute(
                settings,
                PACKAGES_ATTRIBUTE,
                crate::reflection::Variant::String(list),
            );
        }
    }

    pub fn used_packages(&self) -> Option<Vec<String>> {
        match self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
            .and_then(|settings| self.instances().attribute(settings, PACKAGES_ATTRIBUTE))
        {
            Some(crate::reflection::Variant::String(list)) => {
                Some(list.lines().map(str::to_owned).collect())
            }
            _ => None,
        }
    }

    pub fn uses_package(&self, name: &str) -> bool {
        let listed = self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
            .and_then(|settings| self.instances().attribute(settings, PACKAGES_ATTRIBUTE));
        match listed {
            Some(crate::reflection::Variant::String(list)) => list.lines().any(|line| line == name),
            _ => true,
        }
    }

    pub fn set_natives_left_out(&mut self, ids: impl IntoIterator<Item = impl AsRef<str>>) {
        let list = ids
            .into_iter()
            .map(|id| id.as_ref().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(settings) = self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
        {
            let value = if list.is_empty() {
                crate::reflection::Variant::Nil
            } else {
                crate::reflection::Variant::String(list)
            };
            let _ = self
                .instances_mut()
                .set_attribute(settings, NATIVES_LEFT_OUT_ATTRIBUTE, value);
        }
    }

    pub fn natives_left_out(&self) -> Vec<String> {
        match self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
            .and_then(|settings| {
                self.instances()
                    .attribute(settings, NATIVES_LEFT_OUT_ATTRIBUTE)
            }) {
            Some(crate::reflection::Variant::String(list)) => {
                list.lines().map(str::to_owned).collect()
            }
            _ => Vec::new(),
        }
    }

    pub fn native_left_out(&self, id: &str, root: &str) -> bool {
        match self
            .data_model
            .get_service(crate::instance::ClassId::Settings)
            .and_then(|settings| {
                self.instances()
                    .attribute(settings, NATIVES_LEFT_OUT_ATTRIBUTE)
            }) {
            Some(crate::reflection::Variant::String(list)) => {
                list.lines().any(|line| line == id || line == root)
            }
            _ => false,
        }
    }

    pub fn package_may(&self, package: &str, permission: &str) -> Result<(), String> {
        match self.package_permissions.get(package) {
            Some(held) if !held.iter().any(|held| held == permission) => Err(format!(
                "{package} did not declare the \"{permission}\" permission in its package.json"
            )),
            _ => Ok(()),
        }
    }

    pub fn take_core_actions(&mut self) -> Vec<crate::session::CoreActionRequest> {
        std::mem::take(&mut self.core_actions)
    }

    pub fn request_session_switch(
        &mut self,
        switch: crate::session::SessionSwitch,
    ) -> Result<(), String> {
        let (join, host) = self.session_switching;
        match &switch {
            crate::session::SessionSwitch::Join { .. }
            | crate::session::SessionSwitch::Host { .. }
                if !join =>
            {
                return Err(
                    "this build of the game cannot switch sessions while it runs \
                    (play the exported game, or start it with --connect or --host)"
                        .into(),
                );
            }
            crate::session::SessionSwitch::Host { .. } if !host => {
                return Err(
                    "this build of the game cannot host (it is an online client, or was \
                    built without networking)"
                        .into(),
                );
            }
            crate::session::SessionSwitch::Join { address } => check_join_address(address)?,
            crate::session::SessionSwitch::Host { .. } => {}
        }
        self.session_switch = Some(switch);
        Ok(())
    }

    pub fn take_session_switch(&mut self) -> Option<crate::session::SessionSwitch> {
        self.session_switch.take()
    }

    pub fn set_session_switching(&mut self, join: bool, host: bool) {
        self.session_switching = (join, host);
    }

    pub fn chat_messages(&self) -> &EventLog<ChatMessage> {
        &self.chat
    }

    pub fn record_chat(&mut self, player_id: i64, message: &str) {
        self.chat.push(ChatMessage {
            player_id,
            message: message.to_owned(),
        });
    }

    pub fn local_chat_enabled(&self) -> bool {
        !self.networked && !self.serving
    }

    pub fn request_chat(&mut self, message: &str) -> Result<(), crate::world_api::WorldError> {
        if !self.local_chat_enabled() {
            return Err(crate::world_api::WorldError::Refused {
                operation: "chat",
                reason: "Local chat is unavailable in multiplayer. Use the @asterune/chat package or a game RemoteEvent.".into(),
            });
        }
        let message = message.trim();
        if !message.is_empty() {
            self.chat_outbox.push(message.to_owned());
        }
        Ok(())
    }

    pub fn take_chat_requests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.chat_outbox)
    }

    pub fn ui_toggles(&self) -> &EventLog<String> {
        &self.ui_toggles
    }

    pub fn toggle_ui(&mut self, name: &str) {
        self.ui_toggles.push(name.to_owned());
    }

    pub fn shader_reports(&self) -> &crate::shaders::ShaderReports {
        &self.shader_reports
    }

    pub fn shader_reports_mut(&mut self) -> &mut crate::shaders::ShaderReports {
        &mut self.shader_reports
    }

    pub fn places(&self) -> &crate::places::Places {
        &self.places
    }

    pub fn places_mut(&mut self) -> &mut crate::places::Places {
        &mut self.places
    }

    pub fn drain_instance_events(&mut self) -> Vec<crate::instance::InstanceEvent> {
        let events = self.instances_mut().drain_events();
        for event in &events {
            if matches!(event.kind, crate::instance::InstanceEventKind::Destroyed) {
                self.spawn_play_on_remove(event.target);
            }
            self.instance_events.push(event.clone());
        }
        events
    }

    fn spawn_play_on_remove(&mut self, target: crate::instance::InstanceId) {
        use crate::instance::{ClassId, InstanceComponent};
        let Some(node) = self.instances().get_including_destroyed(target) else {
            return;
        };
        let InstanceComponent::Sound(sound) = &node.component else {
            return;
        };
        if !sound.play_on_remove || sound.sound_id.is_empty() {
            return;
        }
        let mut copy = sound.clone();
        copy.play_on_remove = false;
        copy.transient = true;
        copy.is_playing = true;
        copy.time_position = 0.0;
        copy.playback_generation = copy.playback_generation.wrapping_add(1);
        let name = node.name.clone();
        let parent = self.world_root_id();
        let id =
            self.instances_mut()
                .allocate(ClassId::Sound, name, InstanceComponent::Sound(copy));
        let _ = self.instances_mut().set_parent(id, Some(parent));
    }

    pub fn instance_events(&self) -> &EventLog<crate::instance::InstanceEvent> {
        &self.instance_events
    }

    pub fn notices(&self) -> &EventLog<Notice> {
        &self.notices
    }

    pub fn notify(&mut self, mut notice: Notice) {
        notice.message = notice.message.chars().take(500).collect();
        self.notices.push(notice);
    }

    pub fn emote_requests(&self) -> &EventLog<EmoteRequest> {
        &self.emotes
    }

    pub fn request_emote(&mut self, player_id: i64, emote: &str) {
        self.emotes.push(EmoteRequest {
            player_id,
            emote: emote.to_owned(),
        });
        self.note_player(
            player_id,
            crate::world::player_notices::PlayerNoticeKind::EmoteRequested {
                emote: emote.to_owned(),
            },
        );
    }

    #[doc(hidden)]
    pub fn begin_frame_events(&mut self) {
        self.begin_frame_data_stores();
        self.begin_frame_remotes();
        self.begin_frame_tweens();
        self.begin_frame_paths();
        self.begin_frame_terrain_jobs();
        self.begin_frame_content();
        self.begin_frame_interactions();
        self.begin_frame_destruction();
        self.chat.begin_frame();
        self.notices.begin_frame();
        self.video_events.begin_frame();
        self.instance_events.begin_frame();
        self.ui_toggles.begin_frame();
        self.places.begin_frame();
        self.begin_frame_scenes();
        self.sound_events.begin_frame();
        self.gui_service_events.begin_frame();
        self.explosion_hits.begin_frame();
        self.network_events.begin_frame();
        self.gui_input.begin_frame();
        self.instance_signals.begin_frame();
        self.bubbles.begin_frame();
        self.player_notices.begin_frame();
        self.controller_events.begin_frame();
        self.begin_frame_menu();
        self.emotes.begin_frame();
        self.input.begin_frame();
        self.input_frame = self.input_frame.wrapping_add(1);
        self.vr.navigation.begin_frame();
        self.vr.events.begin_frame();
        self.begin_animation_frame();
    }
}

pub const PACKAGES_ATTRIBUTE: &str = "Packages";

pub const NATIVES_LEFT_OUT_ATTRIBUTE: &str = "NativesLeftOut";

fn check_join_address(address: &str) -> Result<(), String> {
    let (host, port) = address
        .rsplit_once(':')
        .ok_or_else(|| format!("{address:?} is not host:port"))?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(format!("{address:?} names no host"));
    }
    match port.parse::<u16>() {
        Ok(port) if port > 0 => Ok(()),
        _ => Err(format!("{address:?} has no port (1-65535)")),
    }
}

#[cfg(test)]
mod tests {
    use super::EventLog;

    #[test]
    fn world_uses_declared_packages() {
        let mut world = crate::world::World::new();
        assert!(
            world.uses_package("@asterune/character"),
            "naming none, it uses them all"
        );
        world.set_used_packages(&["@asterune/hud"]);
        assert!(world.uses_package("@asterune/hud"));
        assert!(!world.uses_package("@asterune/character"));
        world.set_used_packages(&[] as &[&str]);
        assert!(
            !world.uses_package("@asterune/hud"),
            "an empty list is none"
        );
    }

    #[test]
    fn reader_sees_each_event_once_across_frames() {
        let mut log = EventLog::default();
        log.push(1);
        log.push(2);
        let mut cursor = 0;
        let read = |log: &EventLog<i32>, cursor: &mut u64| {
            let seen: Vec<i32> = log.since(*cursor).copied().collect();
            *cursor = log.end();
            seen
        };
        assert_eq!(read(&log, &mut cursor), [1, 2]);
        log.begin_frame();
        log.push(3);
        assert_eq!(read(&log, &mut cursor), [3]);
        log.push(4);
        log.begin_frame();
        log.push(5);
        assert_eq!(read(&log, &mut cursor), [4, 5]);
        log.begin_frame();
        log.begin_frame();
        assert!(log.since(0).next().is_none());
    }
}
