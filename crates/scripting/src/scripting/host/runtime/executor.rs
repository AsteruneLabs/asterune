use mlua::{IntoLua, Lua, MultiValue, ThreadStatus, Value};

use crate::instance::ClassId;
use crate::phase;
use crate::scripting;
use crate::scripting::context::{Ctx, ScriptIdentity, VmThread};
use crate::scripting::debugger;
use crate::scripting::host::setup::{InstructionFrame, ScriptHost, ScriptLogLevel};
use crate::scripting::instances::tree::fire_hub;
use crate::scripting::parallel::groups::inherit_group;
use crate::scripting::script_identity::{inherit_identity, tagged_identity, tagged_run};
use crate::scripting::signals::VmFunction;

impl Ctx {
    pub(crate) fn resume_thread(&self, thread: VmThread, args: MultiValue) {
        let result = self.resume_thread_for(&thread, args);
        self.after_resume(thread, result);
    }

    pub(crate) fn resume_detached(
        &self,
        thread: &mlua::Thread,
        identity: Option<ScriptIdentity>,
    ) -> mlua::Result<Option<MultiValue>> {
        let _budget = InstructionFrame::open();
        let values = self.with_identity(identity, || thread.resume::<MultiValue>(()))?;
        Ok((thread.status() != ThreadStatus::Resumable).then_some(values))
    }

    pub(crate) fn resume_thread_as(
        &self,
        thread: VmThread,
        args: MultiValue,
        identity: Option<ScriptIdentity>,
    ) {
        let result = (thread.status() == ThreadStatus::Resumable).then(|| {
            let _budget = InstructionFrame::open();
            self.with_identity(identity, || thread.resume::<MultiValue>(args))
        });
        self.after_resume(thread, result);
    }

    fn after_resume(&self, thread: VmThread, result: Option<mlua::Result<MultiValue>>) {
        match result {
            Some(Ok(values)) => self.park_yielded(thread, values),
            Some(Err(error)) => {
                debugger::uncaught_error(&thread.thread, &error.to_string());
                self.report_script_error(error)
            }
            None => {}
        }
    }

    pub(crate) fn resume_thread_for(
        &self,
        thread: &VmThread,
        args: MultiValue,
    ) -> Option<mlua::Result<MultiValue>> {
        if thread.status() != ThreadStatus::Resumable {
            return None;
        }
        let vm = thread.vm()?;
        if !self.script_run_live(tagged_run(&vm, thread.thread.clone())) {
            return None;
        }
        let identity = tagged_identity(&vm, thread.thread.clone());
        let _budget = InstructionFrame::open();
        Some(self.with_identity(identity, || thread.resume::<MultiValue>(args)))
    }

    fn resume_in(&self, thread: VmThread, build: impl FnOnce(&Lua) -> MultiValue) {
        if thread.status() != ThreadStatus::Resumable {
            return;
        }
        let Some(vm) = thread.vm() else { return };
        let args = build(&vm);
        self.resume_thread(thread, args);
    }

    pub(crate) fn call_callback<R: mlua::FromLuaMulti>(
        &self,
        callback: &VmFunction,
        build: impl FnOnce(&Lua) -> mlua::Result<MultiValue>,
    ) -> mlua::Result<R> {
        let Some(vm) = callback.vm() else {
            return Err(mlua::Error::runtime(
                "the callback's ExecutionGroup has been destroyed, and its Astra state with it",
            ));
        };
        let args = build(&vm)?;
        let identity = tagged_identity(&vm, callback.function.clone());
        let _budget = InstructionFrame::open();
        self.with_identity(identity, || callback.function.call::<R>(args))
    }

    pub(crate) fn start_callback(
        &self,
        callback: &VmFunction,
        what: &str,
        build: impl FnOnce(&Lua) -> mlua::Result<Vec<Value>>,
    ) -> Option<VmThread> {
        let Some(vm) = callback.vm() else {
            self.push_error_log(format!(
                "{what} was not run: its ExecutionGroup has been destroyed, and its Astra state \
                 with it"
            ));
            return None;
        };
        let args = match build(&vm) {
            Ok(args) => args,
            Err(error) => {
                self.push_error_log(format!("{what} could not be given its arguments: {error}"));
                return None;
            }
        };
        let thread = match vm.create_thread(callback.function.clone()) {
            Ok(thread) => thread,
            Err(error) => {
                self.push_error_log(format!("{what} failed to start: {error}"));
                return None;
            }
        };
        inherit_identity(&vm, &thread, &callback.function);
        inherit_group(&vm, &thread, &callback.function);
        let thread = VmThread::new(&vm, thread);
        self.resume_thread(thread.clone(), MultiValue::from_iter(args));
        Some(thread)
    }

    fn report_script_error(&self, error: mlua::Error) {
        let message = error.to_string();
        if scripting::script_stdio_echo() {
            eprintln!("script error: {message}");
        }
        self.push_error_log(message);
    }

    pub(crate) fn push_error_log(&self, message: String) {
        if phase::defer_error_in_parallel(&message) {
            return;
        }
        self.record_log(ScriptLogLevel::Error, message.clone());
        self.raise_script_context_error(&message);
    }

    fn raise_script_context_error(&self, message: &str) {
        let Some(id) = self.world.borrow().data_model.get_service(ClassId::Scripts) else {
            return;
        };
        let hub = match self.instance_events.borrow().get(&(id, "Error")).cloned() {
            Some(hub) => hub,
            None => return,
        };
        if hub.borrow().listeners.is_empty() {
            return;
        }
        let Some(lua) = self.prompt_lua() else { return };
        let (head, trace) = match message.split_once("\nstack traceback:") {
            Some((head, trace)) => (head.trim_end(), trace.trim()),
            None => (message, ""),
        };
        let Ok(head) = head.to_owned().into_lua(&lua) else {
            return;
        };
        let Ok(trace) = trace.to_owned().into_lua(&lua) else {
            return;
        };
        fire_hub(&lua, self, &hub, &[head, trace, Value::Nil]);
    }
}

impl ScriptHost {
    pub(crate) fn resume_thread(&self, thread: VmThread, args: MultiValue) {
        self.ctx.resume_thread(thread, args);
    }

    pub(crate) fn resume_in(&self, thread: VmThread, build: impl FnOnce(&Lua) -> MultiValue) {
        self.ctx.resume_in(thread, build);
    }

    pub(crate) fn push_error_log(&self, message: String) {
        self.ctx.push_error_log(message);
    }
}

pub(crate) fn outcome(lua: &Lua, result: std::result::Result<Value, String>) -> MultiValue {
    match result {
        Ok(value) => MultiValue::from_iter([Value::Boolean(true), value]),
        Err(message) => MultiValue::from_iter([
            Value::Boolean(false),
            lua.create_string(&message)
                .map(Value::String)
                .unwrap_or(Value::Nil),
        ]),
    }
}
