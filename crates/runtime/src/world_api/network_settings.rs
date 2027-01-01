use super::component_view::component_view;
use crate::instance::NetworkSettingsComponent;

component_view!(
    NetworkSettingsRef,
    NetworkSettingsMut,
    NetworkSettingsComponent,
    "Network",
    network_settings,
    network_settings_mut
);

impl NetworkSettingsRef<'_> {
    pub fn default_transport(&self) -> String {
        self.component.default_transport.key().to_owned()
    }
    pub fn replication_rate(&self) -> i64 {
        i64::from(self.component.replication_rate)
    }
    pub fn max_players_default(&self) -> i64 {
        i64::from(self.component.max_players_default)
    }
    pub fn join_in_progress(&self) -> bool {
        self.component.join_in_progress
    }
    pub fn connection_timeout(&self) -> f32 {
        self.component.connection_timeout
    }
    pub fn keepalive_interval(&self) -> f32 {
        self.component.keepalive_interval
    }
    pub fn default_bandwidth_budget(&self) -> i64 {
        i64::from(self.component.default_bandwidth_budget)
    }
}
