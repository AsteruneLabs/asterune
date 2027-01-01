use mlua::MultiValue;

use crate::scripting::context::PendingRequestKind;
use crate::scripting::host::runtime::executor::outcome;
use crate::scripting::host::setup::ScriptHost;

impl ScriptHost {
    pub(super) fn expire_overdue_requests(&self, now: f64) {
        let mut overdue = Vec::new();
        {
            let mut scheduler = self.ctx.scheduler.borrow_mut();
            while scheduler
                .request_deadlines
                .peek()
                .is_some_and(|deadline| deadline.at <= now)
            {
                let deadline = scheduler.request_deadlines.pop().expect("peeked");
                overdue.push((deadline.kind, deadline.id));
            }
        }
        for (kind, id) in overdue {
            self.expire_request(kind, id);
        }
    }

    fn expire_request(&self, kind: PendingRequestKind, id: u64) {
        let message = format!(
            "{} timed out after {} seconds without an answer",
            kind.label(),
            kind.deadline_seconds()
        );
        let thread = match kind {
            PendingRequestKind::Invocation => self.ctx.pending_invocations.borrow_mut().remove(&id),
            PendingRequestKind::Http => self.ctx.pending_http.borrow_mut().remove(&id),
            PendingRequestKind::DataStore => {
                let thread = self.ctx.pending_data_stores.borrow_mut().remove(&id);
                if thread.is_some() {
                    self.ctx.data_store_operations.borrow_mut().remove(&id);
                }
                thread
            }
            PendingRequestKind::ContentPreload => {
                let thread = self.ctx.pending_content_preloads.borrow_mut().remove(&id);
                if thread.is_some() {
                    self.ctx.world.borrow_mut().forget_content_batch(id);
                }
                thread
            }
        };
        let Some(thread) = thread else {
            return;
        };
        if kind == PendingRequestKind::ContentPreload {
            tracing::warn!("{message}");
            self.resume_thread(thread, MultiValue::new());
        } else {
            self.resume_in(thread, |vm| outcome(vm, Err(message)));
        }
    }
}
