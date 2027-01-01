use crate::providers::{Providers, Side};
use crate::scripting::ScriptHost;

impl ScriptHost {
    pub fn settle_service_requests(&self, providers: &mut Providers, side: Side) {
        providers.settle(&mut self.ctx.world.borrow_mut(), side);
        self.resume_answers();
    }
}
