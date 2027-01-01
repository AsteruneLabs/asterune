use anyhow::{Result, anyhow};
use mlua::{Function, Lua, MultiValue, ThreadStatus, Value};

use crate::input::InputEvent;
use crate::instance::{ClassId, InstanceComponent, InstanceId, InstanceOrigin};
use crate::scripting::context::{
    Ctx, Invocation, InvocationOrigin, PendingRequestKind, RemoteInvocationResult, ScriptIdentity,
    VmThread,
};
use crate::scripting::host::runtime::executor::outcome;
use crate::scripting::host::runtime::loading::{
    load_script, lua_player_value, protocol_value_to_lua, script_environment,
};
use crate::scripting::host::setup::{ScriptHost, ScriptLog, lua_err};
use crate::scripting::instances::tree::instance_value;
use crate::scripting::parallel::groups::{tag_group, tagged_group};
use crate::scripting::script_identity::{tag_identity, tag_run, tagged_identity};
use crate::scripting::services::stats::refresh_stats;
use crate::scripting::signals::VmFunction;
use crate::session::{NetworkRuntimeStats, RemoteScriptMessage, StatsReportMessage};
use crate::side::{self, Side};
use crate::system_phase::SystemPlace;

impl ScriptHost {
    pub fn control_intent(&self) -> crate::world::ControlIntent {
        self.ctx.world.borrow().control_intent()
    }

    pub fn clear_control_intent(&self) {
        self.ctx.world.borrow_mut().clear_control_intent();
    }

    pub fn drain_core_chat_requests(&self) -> Vec<String> {
        self.ctx.world.borrow_mut().take_chat_requests()
    }

    pub fn fire_chat_message(&self, origin_id: InstanceId, message: &str, color: u8) {
        let color = <crate::world_api::BubbleColor as crate::world_api::EngineEnum>::from_value(
            u32::from(color),
        )
        .unwrap_or(crate::world_api::BubbleColor::Blue);
        let said = self
            .ctx
            .world
            .borrow_mut()
            .say_bubble(origin_id, message, color);
        if said.is_ok() {
            self.ctx.dispatch_bubbles(&self.lua);
        }
    }

    pub fn drain_remote_messages(&self) -> Vec<RemoteScriptMessage> {
        let mut messages = self.ctx.world.borrow_mut().drain_remote_messages();
        messages.extend(self.ctx.remote_outbox.borrow_mut().drain(..));
        messages
    }

    pub fn fire_remote_event(
        &self,
        instance_id: InstanceId,
        player_id: i64,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> Result<()> {
        self.ctx.world.borrow_mut().receive_remote_event(
            instance_id,
            Some(player_id),
            arguments.to_vec(),
        );
        self.dispatch_remote_events();
        Ok(())
    }

    pub fn fire_remote_client_event(
        &self,
        instance_id: InstanceId,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> Result<()> {
        self.ctx
            .world
            .borrow_mut()
            .receive_remote_event(instance_id, None, arguments.to_vec());
        self.dispatch_remote_events();
        Ok(())
    }

    pub fn dispatch_remote_events(&self) {
        self.ctx.dispatch_remote_events(&self.lua);
    }

    pub fn begin_remote_invocation(
        &self,
        instance_id: InstanceId,
        player_id: Option<i64>,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> u64 {
        let call_id = self.ctx.next_call_id();
        self.note_invocation(call_id, InvocationOrigin::Host);
        self.start_invoke(instance_id, call_id, player_id, arguments);
        call_id
    }

    pub fn drain_remote_invocation_results(&self) -> Vec<RemoteInvocationResult> {
        self.settle_remote_invocations();
        std::mem::take(&mut *self.ctx.host_invoke_results.borrow_mut())
    }

    pub fn complete_remote_invocation(
        &self,
        call_id: u64,
        result: std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String>,
    ) {
        let Some(thread) = self.ctx.pending_invocations.borrow_mut().remove(&call_id) else {
            return;
        };
        let ctx = &self.ctx;
        self.resume_in(thread, |vm| match result {
            Ok(values) => {
                let mut args = MultiValue::from_iter([Value::Boolean(true)]);
                for value in &values {
                    args.push_back(protocol_value_to_lua(vm, ctx, value).unwrap_or(Value::Nil));
                }
                args
            }
            Err(message) => outcome(vm, Err(message)),
        });
    }

    /// Loop this host's remotes back to itself. Networked hosts must not: that would double every message.
    pub fn deliver_local_remotes(&self) -> Vec<RemoteScriptMessage> {
        let local_player = self.ctx.resolve_local_player_id();
        self.dispatch_remote_events();
        let mut undelivered = Vec::new();
        for message in self.drain_remote_messages() {
            match (message.to_server, message.function) {
                (true, false) => {
                    let Some(player_id) = local_player else {
                        undelivered.push(message);
                        continue;
                    };
                    let _ =
                        self.fire_remote_event(message.instance_id, player_id, &message.arguments);
                }
                (false, false) => {
                    if message.player_id.is_some() && message.player_id != local_player {
                        continue;
                    }
                    let _ = self.fire_remote_client_event(message.instance_id, &message.arguments);
                }
                (true, true) => {
                    let Some(player_id) = local_player else {
                        self.complete_remote_invocation(
                            message.call_id,
                            Err("InvokeServer has no local player to attribute".to_owned()),
                        );
                        continue;
                    };
                    self.note_invocation(message.call_id, InvocationOrigin::Script);
                    self.start_invoke(
                        message.instance_id,
                        message.call_id,
                        Some(player_id),
                        &message.arguments,
                    );
                }
                (false, true) => {
                    self.note_invocation(message.call_id, InvocationOrigin::Script);
                    self.start_invoke(
                        message.instance_id,
                        message.call_id,
                        None,
                        &message.arguments,
                    );
                }
            }
        }
        self.settle_remote_invocations();
        undelivered
    }

    fn accept_remote_arguments(
        &self,
        instance_id: InstanceId,
        sender: Option<i64>,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> bool {
        let accepted =
            self.ctx
                .world
                .borrow_mut()
                .accept_remote_arguments(instance_id, sender, arguments);
        if !accepted {
            self.dispatch_remote_events();
        }
        accepted
    }

    fn start_invoke(
        &self,
        instance_id: InstanceId,
        call_id: u64,
        receiver: Option<i64>,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) {
        let side = if receiver.is_some() {
            "OnServerInvoke"
        } else {
            "OnClientInvoke"
        };
        let answer =
            |result: std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String>| {
                self.ctx.invoke_results.borrow_mut().push((call_id, result));
                self.settle_remote_invocations();
            };
        if !self.accept_remote_arguments(instance_id, receiver, arguments) {
            answer(Err(
                "the RemoteFunction's arguments do not fit its types".to_owned()
            ));
            return;
        }
        let callback = self
            .ctx
            .remote_callbacks
            .borrow()
            .get(&instance_id)
            .cloned();
        let Some(callback) = callback else {
            answer(Err(format!("RemoteFunction has no {side} callback")));
            return;
        };
        let Some(vm) = callback.vm() else {
            answer(Err(format!(
                "the {side} callback's ExecutionGroup has been destroyed, and its Astra state \
                 with it"
            )));
            return;
        };
        let Ok(wrapper) = vm.named_registry_value::<Function>("asterune_local_invoke") else {
            answer(Err(
                "the RemoteFunction runner is missing from the Astra state".to_owned(),
            ));
            return;
        };
        let mut values = vec![
            Value::Function(callback.function.clone()),
            Value::Number(call_id as f64),
        ];
        if let Some(player_id) = receiver {
            match lua_player_value(&vm, &self.ctx, player_id) {
                Ok(player) => values.push(player),
                Err(error) => {
                    answer(Err(error.to_string()));
                    return;
                }
            }
        }
        for argument in arguments {
            match protocol_value_to_lua(&vm, &self.ctx, argument) {
                Ok(value) => values.push(value),
                Err(error) => {
                    answer(Err(error.to_string()));
                    return;
                }
            }
        }
        let thread = match vm.create_thread(wrapper) {
            Ok(thread) => thread,
            Err(error) => {
                answer(Err(error.to_string()));
                return;
            }
        };
        let identity =
            tagged_identity(&vm, callback.function.clone()).or(Some(if receiver.is_some() {
                ScriptIdentity::Server
            } else {
                ScriptIdentity::Client
            }));
        tag_identity(&vm, thread.clone(), identity);
        tag_group(
            &vm,
            thread.clone(),
            tagged_group(&vm, callback.function.clone()),
        );
        self.resume_thread(VmThread::new(&vm, thread), MultiValue::from_vec(values));
    }

    pub(crate) fn answer_bindable_invocations(&self) {
        let calls: Vec<crate::world::BindableInvoked> = {
            let world = self.ctx.world.borrow();
            let log = world.bindable_invocations();
            let calls = log
                .since(self.ctx.bindable_call_cursor.get())
                .cloned()
                .collect();
            self.ctx.bindable_call_cursor.set(log.end());
            calls
        };
        for call in calls {
            if let Err(error) = self.start_bindable_invoke(&call) {
                self.ctx
                    .world
                    .borrow_mut()
                    .complete_invocation(call.call, Err(error));
            }
        }
        let answers = std::mem::take(&mut *self.ctx.bindable_answers.borrow_mut());
        for (call, result) in answers {
            if let Err(error) = &result {
                self.push_error_log(format!("OnInvoke failed: {error}"));
            }
            self.ctx
                .world
                .borrow_mut()
                .complete_invocation(call, result);
        }
    }

    fn start_bindable_invoke(
        &self,
        call: &crate::world::BindableInvoked,
    ) -> std::result::Result<(), String> {
        let callback = self
            .ctx
            .remote_callbacks
            .borrow()
            .get(&call.function)
            .cloned()
            .ok_or(crate::world::NO_ON_INVOKE)?;
        let vm = callback.vm().ok_or(
            "the OnInvoke callback's ExecutionGroup has been destroyed, and its Astra state with it",
        )?;
        let wrapper = vm
            .named_registry_value::<Function>("asterune_bindable_answer")
            .map_err(|error| error.to_string())?;
        let mut values = vec![
            Value::Function(callback.function.clone()),
            Value::Number(call.call as f64),
        ];
        for argument in &call.arguments {
            values.push(
                protocol_value_to_lua(&vm, &self.ctx, argument)
                    .map_err(|error| error.to_string())?,
            );
        }
        let thread = vm
            .create_thread(wrapper)
            .map_err(|error| error.to_string())?;
        tag_identity(
            &vm,
            thread.clone(),
            tagged_identity(&vm, callback.function.clone()),
        );
        tag_group(
            &vm,
            thread.clone(),
            tagged_group(&vm, callback.function.clone()),
        );
        self.resume_thread(VmThread::new(&vm, thread), MultiValue::from_vec(values));
        Ok(())
    }

    fn note_invocation(&self, call_id: u64, origin: InvocationOrigin) {
        let started = self.ctx.scheduler.borrow().time;
        self.ctx
            .invocations
            .borrow_mut()
            .insert(call_id, Invocation { origin, started });
    }

    pub(super) fn settle_remote_invocations(&self) {
        let finished = std::mem::take(&mut *self.ctx.invoke_results.borrow_mut());
        for (call_id, result) in finished {
            let invocation = self.ctx.invocations.borrow_mut().remove(&call_id);
            match invocation.map(|invocation| invocation.origin) {
                Some(InvocationOrigin::Script) => self.complete_remote_invocation(call_id, result),
                Some(InvocationOrigin::Host) => self
                    .ctx
                    .host_invoke_results
                    .borrow_mut()
                    .push(RemoteInvocationResult { call_id, result }),
                None => {}
            }
        }
        let now = self.ctx.scheduler.borrow().time;
        let deadline = PendingRequestKind::Invocation.deadline_seconds();
        let overdue: Vec<(u64, InvocationOrigin)> = self
            .ctx
            .invocations
            .borrow()
            .iter()
            .filter(|(_, invocation)| now - invocation.started >= deadline)
            .map(|(call_id, invocation)| (*call_id, invocation.origin))
            .collect();
        for (call_id, origin) in overdue {
            self.ctx.invocations.borrow_mut().remove(&call_id);
            if origin == InvocationOrigin::Host {
                self.ctx
                    .host_invoke_results
                    .borrow_mut()
                    .push(RemoteInvocationResult {
                        call_id,
                        result: Err(format!(
                            "the RemoteFunction callback did not answer within {deadline} seconds"
                        )),
                    });
            }
        }
    }

    pub(super) fn runs_local_scripts(&self) -> bool {
        self.identity == ScriptIdentity::Client || self.ctx.run_local_scripts.get()
    }

    pub fn close(&self) {
        let callbacks = std::mem::take(&mut *self.ctx.close_callbacks.borrow_mut());
        let mut tasks = Vec::with_capacity(callbacks.len());
        for callback in &callbacks {
            if let Some(task) = self
                .ctx
                .start_callback(callback, "a BindToClose callback", |_| Ok(Vec::new()))
            {
                tasks.push(task);
            }
        }
        self.ctx.close_tasks.borrow_mut().extend(tasks);
        const CLOSE_BUDGET_SECONDS: f32 = 30.0;
        let mut elapsed = 0.0;
        while elapsed < CLOSE_BUDGET_SECONDS && self.close_pending() && self.has_timed_work() {
            self.step_simulation(1.0 / 60.0);
            elapsed += 1.0 / 60.0;
        }
        if elapsed >= CLOSE_BUDGET_SECONDS && self.close_pending() {
            let unfinished = self.ctx.close_tasks.borrow().len();
            self.push_error_log(format!(
                "{unfinished} close callback(s) were still running after {CLOSE_BUDGET_SECONDS} \
                 seconds and were abandoned"
            ));
            self.ctx.close_tasks.borrow_mut().clear();
        }
    }

    pub fn close_pending(&self) -> bool {
        let mut tasks = self.ctx.close_tasks.borrow_mut();
        tasks.retain(|task| task.status() == ThreadStatus::Resumable);
        !tasks.is_empty()
    }

    pub fn drain_logs(&self) -> Vec<ScriptLog> {
        self.logs.borrow_mut().drain(..).collect()
    }

    pub fn drain_stats_reports(&self) -> Vec<StatsReportMessage> {
        self.ctx.world.borrow_mut().drain_stats_reports()
    }

    pub fn set_network_stats(&self, stats: NetworkRuntimeStats) {
        self.ctx.world.borrow_mut().set_network_stats(stats);
        self.ctx.dispatch_network_events(&self.lua);
    }

    pub fn set_instruction_budget(&self, budget: u64) {
        self.instruction_budget
            .store(budget.max(1), std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_time_limit(&self, limit: Option<asterune_platform::time::Duration>) {
        let nanos = limit.map_or(0, |limit| {
            limit.as_nanos().clamp(1, u128::from(u64::MAX)) as u64
        });
        self.time_limit
            .store(nanos, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_state_memory_limit(&self, bytes: usize) -> Result<()> {
        self.ctx.state_memory_limit.set(bytes);
        self.lua.set_memory_limit(bytes).map_err(lua_err)?;
        for lane in self.lanes.borrow().values() {
            lane.set_memory_limit(bytes).map_err(lua_err)?;
        }
        Ok(())
    }

    pub fn state_memory_limit(&self) -> usize {
        self.ctx.state_memory_limit.get()
    }

    pub fn used_memory(&self) -> usize {
        self.ctx.lua_memory_used()
    }

    pub fn used_memory_by_state(&self) -> Vec<(String, usize)> {
        let mut states = vec![("main".to_owned(), self.lua.used_memory())];
        for (lane, vm) in self.lanes.borrow().iter() {
            states.push((format!("lane {lane}"), vm.used_memory()));
        }
        states
    }
    pub fn set_local_player_id(&self, player_id: i64) {
        self.ctx
            .world
            .borrow_mut()
            .set_local_player_id(Some(player_id));
    }

    pub fn fire_gui_pointer_signal(
        &self,
        instance_id: InstanceId,
        name: &'static str,
        x: i32,
        y: i32,
    ) {
        use crate::world::gui_input::GuiInputKind as K;
        let kind = match name {
            "PointerEntered" => K::PointerEntered { x, y },
            "PointerExited" => K::PointerExited { x, y },
            "PointerMoved" => K::PointerMoved { x, y },
            "Pressed" => K::Pressed { x, y },
            "Released" => K::Released { x, y },
            "MouseWheelForward" => K::WheelForward { x, y },
            "MouseWheelBackward" => K::WheelBackward { x, y },
            "DragStopped" => K::DragStopped { x, y },
            _ => return self.fire_gui_signal(instance_id, name),
        };
        self.record_gui_input(instance_id, kind);
    }

    pub fn record_gui_input(
        &self,
        instance_id: InstanceId,
        kind: crate::world::gui_input::GuiInputKind,
    ) {
        self.ctx
            .world
            .borrow_mut()
            .record_gui_input(instance_id, kind);
        self.dispatch_gui_input();
    }

    pub fn dispatch_gui_input(&self) {
        self.ctx.dispatch_gui_input(&self.lua);
    }

    pub fn note_core_text_key(
        &self,
        target: InstanceId,
        key: &str,
        shift: bool,
        ctrl: bool,
    ) -> bool {
        self.ctx
            .console()
            .borrow_mut()
            .queue_key(target, key, shift, ctrl)
    }

    pub fn has_key_handlers(&self) -> bool {
        !self.ctx.key_callbacks.borrow().is_empty()
    }

    pub fn has_key_handler(&self, target: InstanceId) -> bool {
        self.ctx.key_callbacks.borrow().contains_key(&target)
    }

    pub fn handle_gui_key(
        &self,
        target: InstanceId,
        key: u32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<bool> {
        let callback = self.ctx.key_callbacks.borrow().get(&target).cloned()?;
        let result = self.ctx.call_callback::<Value>(&callback, |lua| {
            let modifiers = lua.create_table()?;
            modifiers.set("Ctrl", ctrl)?;
            modifiers.set("Shift", shift)?;
            modifiers.set("Alt", alt)?;
            let key = crate::scripting::input::enum_item_by_value(
                "KeyCode",
                crate::enums::KEY_CODES,
                key,
                "Unknown",
            );
            Ok(MultiValue::from_iter([
                mlua::IntoLua::into_lua(key, lua)?,
                Value::Table(modifiers),
            ]))
        });
        self.dispatch_gui_input();
        match result {
            Ok(value) => Some(matches!(value, Value::Boolean(true))),
            Err(error) => {
                self.ctx.push_error_log(format!("OnKey: {error}"));
                Some(false)
            }
        }
    }

    pub fn set_console_access(&self, access: crate::ConsoleAccess) {
        self.ctx.console().borrow_mut().set_access(access);
    }

    pub fn request_console(&self, visible: Option<bool>) {
        self.ctx.console().borrow_mut().request(visible);
    }

    pub fn note_bake_completed(&self, owner: crate::baked_lighting::BakeOwner) {
        self.ctx.world.borrow_mut().note_bake_completed(owner);
        self.dispatch_instance_signals();
    }

    pub fn dispatch_instance_signals(&self) {
        self.ctx.dispatch_instance_signals(&self.lua);
    }

    pub fn fire_gui_signal(&self, instance_id: InstanceId, name: &'static str) {
        use crate::world::gui_input::GuiInputKind as K;
        match name {
            "Activated" => return self.record_gui_input(instance_id, K::Activated),
            "Focused" => return self.record_gui_input(instance_id, K::Focused),
            _ => {}
        }
        let hub = self
            .ctx
            .instance_events
            .borrow()
            .get(&(instance_id, name))
            .cloned();
        if let Some(hub) = hub {
            self.fire(&hub, &[]);
        }
    }

    pub fn fire_gui_drag_begin(&self, instance_id: InstanceId) {
        let position =
            self.ctx
                .world
                .borrow()
                .node(instance_id)
                .and_then(|node| match &node.component {
                    InstanceComponent::GuiObject(gui) => Some(crate::world::UDim2::new(
                        gui.position[0].scale,
                        gui.position[0].offset,
                        gui.position[1].scale,
                        gui.position[1].offset,
                    )),
                    _ => None,
                });
        if let Some(position) = position {
            self.record_gui_input(
                instance_id,
                crate::world::gui_input::GuiInputKind::DragBegin { position },
            );
        }
    }

    pub fn fire_gui_input_signal(
        &self,
        instance_id: InstanceId,
        name: &'static str,
        event: InputEvent,
    ) {
        self.ctx
            .fire_gui_input_signal_from(&self.lua, instance_id, name, event);
    }

    pub fn fire_gui_focus_lost(&self, instance_id: InstanceId, enter_pressed: bool) {
        self.record_gui_input(
            instance_id,
            crate::world::gui_input::GuiInputKind::FocusLost {
                enter_pressed,
                cancelled: false,
            },
        );
    }

    pub fn fire_clicked(&self, instance_id: InstanceId, player_id: i64) -> Result<()> {
        self.ctx
            .world
            .borrow_mut()
            .record_click(instance_id, player_id);
        self.ctx.dispatch_click_events(&self.lua);
        Ok(())
    }

    pub fn set_click_hover(&self, player_id: i64, object: Option<InstanceId>) {
        let changed = self
            .ctx
            .world
            .borrow_mut()
            .set_click_hover(player_id, object);
        if changed {
            self.ctx.dispatch_click_events(&self.lua);
        }
    }

    pub fn run(&self, source: &str, chunk_name: &str) -> Result<()> {
        refresh_stats(&self.ctx);
        self.ctx.sync_component_definitions();
        self.run_with_script(source, chunk_name, None, None)
    }

    pub fn run_authoring(&self, source: &str) -> Result<()> {
        let task = self.lua.create_table().map_err(lua_err)?;
        for name in ["spawn", "defer", "delay", "wait", "cancel"] {
            let reject = self.lua.create_function(move |_, _: MultiValue| -> mlua::Result<()> {
                Err(mlua::Error::runtime(format!("task.{name} is unavailable in synchronous authoring; write a gameplay Script instead")))
            }).map_err(lua_err)?;
            task.set(name, reject.clone()).map_err(lua_err)?;
            if matches!(name, "spawn" | "delay" | "wait") {
                self.lua.globals().set(name, reject).map_err(lua_err)?;
            }
        }
        task.set_readonly(true);
        self.lua.globals().set("task", task).map_err(lua_err)?;
        self.ctx.sync_component_definitions();
        let function = self
            .lua
            .load(source)
            .set_name("Studio MCP")
            .into_function()
            .map_err(lua_err)?;
        let thread = self.lua.create_thread(function).map_err(lua_err)?;
        tag_identity(&self.lua, thread.clone(), Some(self.identity));
        let thread = VmThread::new(&self.lua, thread);
        if let Some(outcome) = self.ctx.resume_thread_for(&thread, MultiValue::new()) {
            outcome.map_err(lua_err)?;
        }
        {
            let mut world = self.ctx.world.borrow_mut();
            world.settle_lighting_record();
            world.settle_project_settings();
        }
        if thread.status() == ThreadStatus::Resumable {
            return Err(anyhow!(
                "authoring commands must finish synchronously; task.wait and yielding are not supported"
            ));
        }
        if !self.ctx.scheduler.borrow().deferred.is_empty()
            || !self.ctx.scheduler.borrow().sleeping.is_empty()
        {
            return Err(anyhow!(
                "authoring commands cannot schedule deferred work; use a saved Script for gameplay"
            ));
        }
        Ok(())
    }

    pub fn run_internal(&self, source: &str, chunk_name: &str) -> Result<()> {
        refresh_stats(&self.ctx);
        self.run_with_script(
            source,
            chunk_name,
            None,
            Some(ScriptIdentity::EngineInternal),
        )
    }

    pub fn run_game_core(&self, source: &str, chunk_name: &str) -> Result<()> {
        refresh_stats(&self.ctx);
        self.run_with_script(source, chunk_name, None, Some(ScriptIdentity::GameCore))
    }

    fn run_with_script(
        &self,
        source: &str,
        chunk_name: &str,
        script_id: Option<InstanceId>,
        identity: Option<ScriptIdentity>,
    ) -> Result<()> {
        let mut outcome = Ok(());
        self.ctx.world.session(|| {
            outcome = self.run_with_script_in_session(source, chunk_name, script_id, identity)
        });
        outcome
    }

    fn run_with_script_in_session(
        &self,
        source: &str,
        chunk_name: &str,
        script_id: Option<InstanceId>,
        identity: Option<ScriptIdentity>,
    ) -> Result<()> {
        let vm = self.vm_for_script(script_id);
        let run = script_id.map(|id| self.ctx.start_script_run(id));
        let function = match script_id {
            Some(_) => {
                let env = script_environment(&vm, &self.ctx, script_id).map_err(lua_err)?;
                tag_run(&vm, env.clone(), run);
                load_script(
                    &vm,
                    &self.ctx,
                    source,
                    chunk_name.to_owned(),
                    env,
                    script_id,
                )
            }
            None => {
                let authored = identity.is_none();
                crate::scripting::system::note_shipped(&self.ctx, source, chunk_name, authored);
                let script = instance_value(&vm, &self.ctx, self.ctx.free_script_instance())
                    .map_err(lua_err)?;
                vm.globals().set("script", script).map_err(lua_err)?;
                vm.load(source)
                    .set_name(chunk_name)
                    .into_function()
                    .inspect(|function| {
                        if let Some(waiting) = self.ctx.deferred_native.borrow_mut().as_mut() {
                            waiting.push_back(VmFunction::new(&vm, function.clone()));
                        }
                    })
            }
        }
        .map_err(|error| anyhow!("script '{chunk_name}' failed to compile: {error}"))?;
        let thread = vm.create_thread(function).map_err(lua_err)?;
        tag_identity(&vm, thread.clone(), identity);
        tag_run(&vm, thread.clone(), run);
        if let Some(id) = script_id {
            tag_group(&vm, thread.clone(), self.ctx.owning_group(id));
        }
        self.resume_thread(VmThread::new(&vm, thread), MultiValue::new());
        {
            let mut world = self.ctx.world.borrow_mut();
            world.settle_lighting_record();
            world.settle_project_settings();
        }
        Ok(())
    }

    pub fn has_timed_work(&self) -> bool {
        let scheduler = self.ctx.scheduler.borrow();
        !scheduler.sleeping.is_empty()
            || !scheduler.deferred.is_empty()
            || self.ctx.world.borrow().has_timed_destroys()
            || self.ctx.world.borrow().active_tween_count() > 0
            || self
                .ctx
                .world
                .borrow()
                .animations()
                .active_tracks()
                .next()
                .is_some()
            || self
                .ctx
                .pending_child_waits
                .borrow()
                .iter()
                .any(|wait| wait.deadline.is_some() || wait.warn_at.is_some())
    }

    pub(super) fn resume_child_waits(&self) {
        if self.ctx.pending_child_waits.borrow().is_empty() {
            return;
        }
        let now = self.ctx.scheduler.borrow().time;
        let mut ready = Vec::new();
        let mut warn = Vec::new();
        {
            let world = self.ctx.world.borrow();
            let mut waits = self.ctx.pending_child_waits.borrow_mut();
            let mut index = 0;
            while index < waits.len() {
                let wait = &mut waits[index];
                let found = world
                    .instances()
                    .find_first_child(wait.parent, &wait.name, false);
                let expired = wait.deadline.is_some_and(|deadline| deadline <= now);
                let orphaned = world.node(wait.parent).is_none();
                if found.is_some() || expired || orphaned {
                    let wait = waits.swap_remove(index);
                    ready.push((wait.thread, found));
                    continue;
                }
                if wait.warn_at.is_some_and(|at| at <= now) {
                    wait.warn_at = None;
                    warn.push((wait.parent, wait.name.clone()));
                }
                index += 1;
            }
        }
        for (parent, name) in warn {
            let full = self
                .ctx
                .world
                .borrow()
                .instances()
                .full_name(parent)
                .unwrap_or_default();
            self.push_error_log(format!(
                "Infinite yield possible on '{full}:WaitForChild(\"{name}\")'"
            ));
        }
        for (thread, found) in ready {
            self.resume_in(thread, |vm| {
                let argument = match found.and_then(|id| instance_value(vm, &self.ctx, id).ok()) {
                    Some(value) => value,
                    None => Value::Nil,
                };
                MultiValue::from_iter([argument])
            });
        }
    }

    pub(super) fn drain_deferred(&self) {
        let batch = std::mem::take(&mut self.ctx.scheduler.borrow_mut().deferred);
        for (thread, arguments) in batch {
            self.resume_thread(thread, MultiValue::from_vec(arguments));
        }
    }

    pub(super) fn start_eligible_scripts(&self) {
        self.ctx.sync_component_definitions();
        let revision = self.ctx.world.borrow().instances().topology_revision();
        let eligibility = self.ctx.script_eligibility_revision.get();
        if self.ctx.last_script_scan_revision.get() == Some((revision, eligibility)) {
            return;
        }
        self.ctx
            .last_script_scan_revision
            .set(Some((revision, eligibility)));
        let local_player = self.ctx.resolve_local_player_id();
        let held = self.ctx.place_scripts_held.get();
        let scripts = {
            let world = self.ctx.world.borrow();
            let arena = world.instances();
            let within =
                |id: InstanceId, root: InstanceId| id == root || arena.is_descendant_of(id, root);
            let world_root = world.world_root_id();
            let server_root = world.data_model.get_service(ClassId::Server);
            let client_root = world.data_model.get_service(ClassId::Client);
            let engine_ui = world.data_model.get_service(ClassId::EngineUI);
            let player_roots: Vec<InstanceId> = world
                .data_model
                .player_records()
                .into_iter()
                .filter_map(|(id, _)| world.data_model.player_instance(id))
                .collect();
            let own_player =
                local_player.and_then(|player| world.data_model.player_instance(player));
            let characters: Vec<(i64, InstanceId)> = world.player_bodies();
            let run_server_scripts = self.identity == ScriptIdentity::Server;
            let run_local_scripts = self.runs_local_scripts();
            arena
                .iter()
                .filter_map(|node| {
                    let InstanceComponent::Script(script) = &node.component else {
                        return None;
                    };
                    if script.disabled || script.source.trim().is_empty() || node.parent.is_none() {
                        return None;
                    }
                    let in_world = within(node.id, world_root);
                    let in_players = || player_roots.iter().any(|&root| within(node.id, root));
                    let interface = engine_ui.is_some_and(|root| within(node.id, root));
                    let (can_run, client) = match node.class {
                        ClassId::Script => match side::script_side(arena, node.id) {
                            Ok(Side::Server) => (
                                run_server_scripts
                                    && (in_world
                                        || server_root.is_some_and(|root| within(node.id, root))
                                        || in_players()),
                                false,
                            ),
                            Ok(Side::Client) => {
                                let body = characters
                                    .iter()
                                    .find(|(_, model)| within(node.id, *model))
                                    .map(|(player, _)| *player);
                                let early = script.starts_early;
                                let allowed = run_local_scripts
                                    || (early && self.ctx.run_early_scripts.get());
                                let joined = early || own_player.is_some();
                                let place = (!held || early)
                                    && joined
                                    && (client_root.is_some_and(|root| within(node.id, root))
                                        || own_player.is_some_and(|root| within(node.id, root))
                                        || match body {
                                            Some(player) => {
                                                local_player.is_none_or(|local| local == player)
                                            }
                                            None => in_world,
                                        });
                                (allowed && (interface || place), true)
                            }
                            Err(_) => (false, false),
                        },
                        ClassId::System => {
                            match crate::system_phase::system_place(arena, node.id) {
                                Some(SystemPlace::Server) => (run_server_scripts, false),
                                Some(SystemPlace::Client) => (run_local_scripts && !held, true),
                                _ => (false, false),
                            }
                        }
                        _ => (false, false),
                    };
                    let identity = if client && node.origin == InstanceOrigin::ToolTrusted {
                        ScriptIdentity::EngineInternal
                    } else if client && interface {
                        ScriptIdentity::GameCore
                    } else if client {
                        ScriptIdentity::Client
                    } else {
                        ScriptIdentity::Server
                    };
                    can_run.then(|| {
                        (
                            node.id,
                            node.name.clone(),
                            node.class.name().to_owned(),
                            script.source.clone(),
                            identity,
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        let new = |id: &InstanceId| !self.ctx.auto_started_scripts.borrow().contains(id);
        let (interface, place): (Vec<_>, Vec<_>) = scripts
            .into_iter()
            .filter(|(id, ..)| new(id))
            .partition(|(.., identity)| {
                matches!(
                    identity,
                    ScriptIdentity::GameCore | ScriptIdentity::EngineInternal
                )
            });
        let waited = self.ctx.interface_waits.get();
        let now = match (waited, place.is_empty()) {
            (true, _) => 1,
            (false, false) => 0,
            (false, true) => interface.len(),
        };
        let waits = interface.len() > now;
        self.ctx.interface_waits.set(waits);
        if waits {
            self.ctx.last_script_scan_revision.set(None);
        }
        let started = place.into_iter().chain(interface.into_iter().take(now));
        for (id, name, class, source, identity) in started {
            if !self.ctx.auto_started_scripts.borrow_mut().insert(id) {
                continue;
            }
            if class == "System" {
                self.start_system(id, &name, &source, identity);
                continue;
            }
            let chunk_name = format!("{class}.{name}");
            if let Err(error) = self.run_with_script(&source, &chunk_name, Some(id), Some(identity))
            {
                self.push_error_log(format!("{error}"));
            }
        }
    }
}

impl Ctx {
    pub(crate) fn fire_gui_input_signal_from(
        &self,
        from: &Lua,
        instance_id: InstanceId,
        name: &'static str,
        mut event: InputEvent,
    ) {
        event.state = match name {
            "InputBegan" => 0,
            "InputChanged" => 1,
            _ => 2,
        };
        self.world.borrow_mut().record_gui_input(
            instance_id,
            crate::world::gui_input::GuiInputKind::Input(event),
        );
        self.dispatch_gui_input(from);
    }
}
