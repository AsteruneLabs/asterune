#![allow(dead_code, clippy::unused_self)]

pub(crate) enum ScriptHost {}

impl ScriptHost {
    pub(crate) fn allow_early_scripts(&self) -> ! {
        match *self {}
    }

    pub(crate) fn allow_local_scripts(&self) -> ! {
        match *self {}
    }

    pub(crate) fn begin_remote_invocation(
        &self,
        _instance_id: asterune_game_core::instance::InstanceId,
        _player_id: Option<i64>,
        _arguments: &[asterune_game_protocol::RemoteValue],
    ) -> u64 {
        match *self {}
    }

    pub(crate) fn build<A0, A1, A2, A3>(&self, _: A0, _: A1, _: A2, _: A3) -> ! {
        match *self {}
    }

    pub(crate) fn clear(&self) -> ! {
        match *self {}
    }

    pub(crate) fn close(&self) -> ! {
        match *self {}
    }

    pub(crate) fn close_pending(&self) -> bool {
        match *self {}
    }

    pub(crate) fn compile_deferred_native<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn console_engine_line<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn control_intent(&self) -> ! {
        match *self {}
    }

    pub(crate) fn copy<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn defer_native_code(&self) -> ! {
        match *self {}
    }

    pub(crate) fn deliver_local_remotes(&self) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_input<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_input_processed<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_touch<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_touch_tap<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn drain_logs(&self) -> ! {
        match *self {}
    }

    pub(crate) fn drain_remote_invocation_results(&self) -> ! {
        match *self {}
    }

    pub(crate) fn drain_remote_messages(
        &self,
    ) -> Vec<asterune_game_core::session::RemoteScriptMessage> {
        match *self {}
    }

    pub(crate) fn due<A0, A1, A2>(&self, _: A0, _: A1, _: A2) -> ! {
        match *self {}
    }

    pub(crate) fn entries(&self) -> ! {
        match *self {}
    }

    pub(crate) fn entry<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn finish<A0, A1, A2>(&self, _: A0, _: A1, _: A2) -> ! {
        match *self {}
    }

    pub(crate) fn fire_clicked<A0, A1>(&self, _: A0, _: A1) -> anyhow::Result<()> {
        match *self {}
    }

    pub(crate) fn set_click_hover<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_gui_input(&self) -> ! {
        match *self {}
    }

    pub(crate) fn dispatch_instance_signals(&self) -> ! {
        match *self {}
    }

    pub(crate) fn fire_player_added<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn fire_player_chatted<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn fire_player_removing<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn fire_remote_client_event<A0, A1>(&self, _: A0, _: A1) -> anyhow::Result<()> {
        match *self {}
    }

    pub(crate) fn gamepad_axis<A0, A1, A2>(&self, _: A0, _: A1, _: A2) -> bool {
        match *self {}
    }

    pub(crate) fn gamepad_button<A0, A1, A2, A3>(&self, _: A0, _: A1, _: A2, _: A3) -> bool {
        match *self {}
    }

    pub(crate) fn gamepad_connected<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn gamepad_disconnected<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn get<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn handle_gui_key(
        &self,
        _target: asterune_game_core::instance::InstanceId,
        _key: u32,
        _ctrl: bool,
        _shift: bool,
        _alt: bool,
    ) -> Option<bool> {
        match *self {}
    }

    pub(crate) fn has_key_handler(
        &self,
        _target: asterune_game_core::instance::InstanceId,
    ) -> bool {
        match *self {}
    }

    pub(crate) fn has_key_handlers(&self) -> bool {
        match *self {}
    }

    pub(crate) fn has_timed_work(&self) -> bool {
        match *self {}
    }

    pub(crate) fn hold_place_scripts(&self) -> ! {
        match *self {}
    }

    pub(crate) fn id(&self) -> ! {
        match *self {}
    }

    pub(crate) fn is_empty(&self) -> ! {
        match *self {}
    }

    pub(crate) fn len(&self) -> ! {
        match *self {}
    }

    pub(crate) fn node<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn node_mut<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn note_core_text_key<A0, A1, A2, A3>(&self, _: A0, _: A1, _: A2, _: A3) -> ! {
        match *self {}
    }

    pub(crate) fn peek<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn precompile_scripts(&self) -> ! {
        match *self {}
    }

    pub(crate) fn prefers_touch(&self) -> bool {
        match *self {}
    }

    pub(crate) fn release_all_inputs(&self) -> ! {
        match *self {}
    }

    pub(crate) fn release_place_scripts(&self) -> ! {
        match *self {}
    }

    pub(crate) fn remove<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn report_definition_messages<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn request<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn request_console<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn run(&self, _source: &str, _name: &str) -> anyhow::Result<()> {
        match *self {}
    }

    pub(crate) fn schedule_report_for<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn set_gui_viewport<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set_host_bridge<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set_mouse_position<A0, A1, A2, A3, A4>(
        &self,
        _: A0,
        _: A1,
        _: A2,
        _: A3,
        _: A4,
    ) -> ! {
        match *self {}
    }

    pub(crate) fn set_network_stats<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set_on_screen_keyboard<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set_vr_device<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn set_vr_frame<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn settle_service_requests<A0, A1>(&self, _: A0, _: A1) {
        match *self {}
    }

    pub(crate) fn resume_answers(&self) -> ! {
        match *self {}
    }

    pub(crate) fn state<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn step<A0>(&self, _: A0) -> ! {
        match *self {}
    }

    pub(crate) fn step_simulation<A0>(&self, _: A0) {
        match *self {}
    }

    pub(crate) fn take_gamepad_vibrations(&self) -> ! {
        match *self {}
    }

    pub(crate) fn update<A0, A1>(&self, _: A0, _: A1) -> ! {
        match *self {}
    }

    pub(crate) fn used_memory(&self) -> usize {
        match *self {}
    }

    pub(crate) fn world_ref(&self) -> ! {
        match *self {}
    }

    pub(crate) fn gui_inset(&self) -> (f32, f32, f32, f32) {
        match *self {}
    }
}

impl asterune_game_core::schedule::ScriptRuntime for ScriptHost {
    fn run_script_system(
        &self,
        _system: asterune_game_core::schedule::ScriptSystem,
        _frame: &mut asterune_game_core::schedule::Frame,
    ) {
        match *self {}
    }

    fn wants_fixed_ticks(&self) -> bool {
        match *self {}
    }

    fn collect_between_frames(&self) {
        match *self {}
    }

    fn record_frame_timings(&self, _frame: &asterune_game_core::schedule::Frame, _total_ms: f32) {
        match *self {}
    }
}
