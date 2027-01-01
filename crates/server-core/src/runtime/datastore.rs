use crate::runtime::types::Runtime;
impl Runtime {
    pub(crate) fn shutdown(&mut self, step: std::time::Duration) {
        self.scripts.close();
        let rounds = (30.0 / step.as_secs_f32().max(1.0 / 240.0)).ceil() as usize;
        for _ in 0..rounds {
            if !self.scripts.close_pending() {
                break;
            }
            self.flush_data_store_requests();
            self.scripts.step(step.as_secs_f32());
        }
        self.flush_data_store_requests();
        if self.scripts.close_pending() {
            tracing::warn!("Close callbacks still running at shutdown deadline");
        }
        #[cfg(feature = "astra")]
        for log in self.scripts.drain_logs() {
            if log.level == asterune_game_core::ScriptLogLevel::Error {
                tracing::error!(message = %log.message, "Close callback failed");
            }
        }
    }

    pub(super) fn flush_data_store_requests(&mut self) {
        self.providers.settle_storage(
            &mut self.world.borrow_mut(),
            asterune_game_core::providers::Side::Authority,
        );
        #[cfg(feature = "astra")]
        self.scripts.resume_data_stores();
    }
}
