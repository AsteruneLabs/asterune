use std::collections::HashMap;

use mlua::{Lua, MultiValue, ThreadStatus, Value};

use crate::instance::ecs::ComponentKey;
use crate::instance::{ClassId, InstanceEventKind, InstanceId};
use crate::scripting::components::api::{
    ComponentEvent, component_event_hubs, definition_signal_args,
};
use crate::scripting::context::{Ctx, KeyedSignal, PendingChildWait, PendingRequestKind, VmThread};
use crate::scripting::host::helpers::value_as_f32;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::{
    args_for, instance_value, known_instance_value, tree_instance_reference,
};
use crate::scripting::parallel::groups::{ParallelWork, current_group, tag_group, tagged_group};
use crate::scripting::script_identity::{current_identity, tag_identity, tag_run, tagged_identity};
use crate::scripting::signals::{Hub, IdleThread, LuaSignal, VmFunction};
use crate::shared_state::Shared;

impl ScriptHost {
    pub(crate) fn step_sounds(&self, dt: f32) {
        self.ctx.world.borrow_mut().step_sounds(dt);
        self.ctx.dispatch_sound_events(&self.lua);
    }

    pub(super) fn step_videos(&self, dt: f32) {
        self.ctx.world.borrow_mut().step_videos(dt);
        self.ctx.dispatch_video_events(&self.lua);
    }

    fn fire_keyed(&self, target: InstanceId, kind: KeyedSignal, key: &str) {
        let hub = self
            .ctx
            .keyed_instance_events
            .borrow()
            .get(&(target, kind))
            .and_then(|hubs| hubs.get(key))
            .cloned();
        if let Some(hub) = hub {
            self.fire(&hub, &[]);
        }
    }

    fn fire_component_changed(&self, target: InstanceId, property: &str) {
        let Some((kind, field)) = property.split_once('.').and_then(|(kind, field)| {
            Some((
                crate::instance::object::ComponentKind::from_name(kind)?,
                field,
            ))
        }) else {
            return;
        };
        let hub = self
            .ctx
            .instance_events
            .borrow()
            .get(&(target, kind.saved_key()))
            .cloned();
        let Some(hub) = hub else { return };
        if hub.borrow().listeners.is_empty() && hub.borrow().waiters.is_empty() {
            return;
        }
        let Ok(field) = self.lua.create_string(field) else {
            return;
        };
        self.fire(&hub, &[Value::String(field)]);
    }

    fn fire_tag_signal(&self, hubs: &Shared<HashMap<String, Hub>>, tag: &str, target: InstanceId) {
        let Some(hub) = hubs.borrow().get(tag).cloned() else {
            return;
        };
        let Ok(value) = instance_value(&self.lua, &self.ctx, target) else {
            return;
        };
        self.fire(&hub, &[value]);
    }

    fn fire_component_event(&self, target: InstanceId, key: ComponentKey, event: ComponentEvent) {
        let Some((name, field, hubs)) = component_event_hubs(&self.ctx, target, key, &event) else {
            return;
        };
        let destroyed = {
            let world = self.ctx.world.borrow();
            let arena = world.instances();
            arena.get(target).is_none() && arena.get_including_destroyed(target).is_some()
        };
        if destroyed && !matches!(event, ComponentEvent::Removed) {
            return;
        }
        let lifecycle = LifecycleView::open(&self.ctx, destroyed.then_some(target));
        for (hub, definition) in hubs {
            let args = if definition {
                definition_signal_args(
                    &self.lua,
                    &self.ctx,
                    target,
                    &name,
                    field.as_deref(),
                    &event,
                )
            } else {
                self.lua
                    .create_string(field.as_deref().unwrap_or_default())
                    .map(|field| vec![Value::String(field)])
            };
            match args {
                Ok(args) => self.fire(&hub, &args),
                Err(error) => {
                    tracing::warn!("Failed to build component signal arguments: {error}")
                }
            }
        }
        drop(lifecycle);
    }

    fn fire_for_each_descendant(
        &self,
        target: InstanceId,
        name: &'static str,
        moved: &[InstanceId],
    ) {
        let hub = self
            .ctx
            .instance_events
            .borrow()
            .get(&(target, name))
            .cloned();
        let Some(hub) = hub else { return };
        if hub.borrow().listeners.is_empty() && hub.borrow().waiters.is_empty() {
            return;
        }
        for id in moved {
            let lifecycle = LifecycleView::open(&self.ctx, Some(*id));
            let Ok(value) = instance_value(&self.lua, &self.ctx, *id) else {
                continue;
            };
            self.fire(&hub, &[value]);
            drop(lifecycle);
        }
    }

    pub(crate) fn dispatch_instance_events(&self) {
        let events = self.ctx.world.borrow_mut().drain_instance_events();
        if events.is_empty() {
            return;
        }
        for event in events {
            let name = match &event.kind {
                InstanceEventKind::AttributeChanged(attribute) => {
                    if !self.ctx.keyed_instance_events.borrow().is_empty() {
                        self.fire_keyed(event.target, KeyedSignal::Attribute, attribute);
                    }
                    "AttributeChanged"
                }
                InstanceEventKind::Changed(property) => {
                    if property == "ExecutionMode" {
                        self.ctx.invalidate_group_state(event.target);
                    }
                    if property == "Source" || property == "Disabled" {
                        self.ctx.note_script_changed(event.target);
                    }
                    if !self.ctx.keyed_instance_events.borrow().is_empty() {
                        self.fire_keyed(event.target, KeyedSignal::Property, property);
                    }
                    if self.ctx.instance_events.borrow().is_empty() {
                        continue;
                    }
                    self.fire_component_changed(event.target, property);
                    "Changed"
                }
                InstanceEventKind::TagAdded(tag) => {
                    self.fire_tag_signal(&self.ctx.collection_added, tag, event.target);
                    continue;
                }
                InstanceEventKind::TagRemoved(tag) => {
                    self.fire_tag_signal(&self.ctx.collection_removed, tag, event.target);
                    continue;
                }
                InstanceEventKind::AncestryChanged { .. } => "AncestryChanged",
                InstanceEventKind::ChildAdded(_) => "ChildAdded",
                InstanceEventKind::ChildRemoved(_) => "ChildRemoved",
                InstanceEventKind::DescendantsAdded(moved) => {
                    self.fire_for_each_descendant(event.target, "DescendantAdded", moved);
                    continue;
                }
                InstanceEventKind::DescendantsRemoving(moved) => {
                    self.fire_for_each_descendant(event.target, "DescendantRemoving", moved);
                    continue;
                }
                InstanceEventKind::Destroyed => {
                    self.fire_destroying(event.target);
                    self.ctx.drop_instance_script_state(event.target);
                    continue;
                }
                InstanceEventKind::ComponentAdded(key) => {
                    self.fire_component_event(event.target, *key, ComponentEvent::Added);
                    continue;
                }
                InstanceEventKind::ComponentRemoved(key) => {
                    self.fire_component_event(event.target, *key, ComponentEvent::Removed);
                    continue;
                }
                InstanceEventKind::ComponentChanged(key, field) => {
                    self.fire_component_event(event.target, *key, ComponentEvent::Changed(*field));
                    continue;
                }
                InstanceEventKind::OutfitChanged
                | InstanceEventKind::ClumpChanged
                | InstanceEventKind::SleepingChanged(_)
                | InstanceEventKind::CharacterChanged(_) => continue,
            };
            let hub = self
                .ctx
                .instance_events
                .borrow()
                .get(&(event.target, name))
                .cloned();
            let Some(hub) = hub else { continue };
            if hub.borrow().listeners.is_empty() && hub.borrow().waiters.is_empty() {
                continue;
            }
            let subject = match &event.kind {
                InstanceEventKind::AncestryChanged { .. } => Some(event.target),
                InstanceEventKind::ChildRemoved(id) => Some(*id),
                _ => None,
            };
            let lifecycle = LifecycleView::open(&self.ctx, subject);
            let args = match event.kind {
                InstanceEventKind::AttributeChanged(property) => {
                    let Ok(value) = self.lua.create_string(&property) else {
                        continue;
                    };
                    vec![Value::String(value)]
                }
                InstanceEventKind::Changed(property) => {
                    let Ok(value) = self.lua.create_string(&*property) else {
                        continue;
                    };
                    vec![Value::String(value)]
                }
                InstanceEventKind::AncestryChanged { parent, .. } => {
                    let Ok(value) = instance_value(&self.lua, &self.ctx, event.target) else {
                        continue;
                    };
                    vec![
                        value,
                        match parent.and_then(|id| instance_value(&self.lua, &self.ctx, id).ok()) {
                            Some(value) => value,
                            None => Value::Nil,
                        },
                    ]
                }
                InstanceEventKind::ChildAdded(id) | InstanceEventKind::ChildRemoved(id) => {
                    let Ok(value) = instance_value(&self.lua, &self.ctx, id) else {
                        continue;
                    };
                    vec![value]
                }
                _ => Vec::new(),
            };
            self.fire(&hub, &args);
            drop(lifecycle);
        }
    }

    fn fire_destroying(&self, target: InstanceId) {
        let hub = self
            .ctx
            .instance_events
            .borrow()
            .get(&(target, "Destroying"))
            .cloned();
        let Some(hub) = hub else { return };
        if hub.borrow().listeners.is_empty() && hub.borrow().waiters.is_empty() {
            return;
        }
        let lifecycle = LifecycleView::open(&self.ctx, Some(target));
        self.fire(&hub, &[]);
        drop(lifecycle);
    }

    pub(super) fn step_camera_interpolation(&self, dt: f32) {
        self.ctx.world.borrow_mut().step_camera_interpolation(dt);
        self.ctx.dispatch_instance_signals(&self.lua);
    }

    pub fn request_prompt_hold(&self, prompt: InstanceId, player: i64, holding: bool) {
        {
            let mut world = self.ctx.world.borrow_mut();
            let now = world.clock();
            if holding {
                world.request_prompt_hold(prompt, player, now);
            } else if world.prompt_holder(prompt) == Some(player) {
                world.end_prompt_hold(prompt);
            }
        }
        self.ctx.dispatch_prompt_events(&self.lua);
    }

    pub(super) fn dispatch_proximity_prompts(&self) {
        {
            let mut world = self.ctx.world.borrow_mut();
            let now = world.clock();
            world.step_proximity_prompts(now);
        }
        self.ctx.dispatch_prompt_events(&self.lua);
    }

    pub fn dispatch_touches(&self) {
        let (touches, scene) = {
            let mut world = self.ctx.world.borrow_mut();
            let touches = world.step_touches();
            world.step_triggers();
            (touches, world.scene_id())
        };
        for touch in touches {
            for side in crate::world_api::TouchSide::of(&touch, scene) {
                self.fire_touch(side);
            }
        }
        self.ctx.dispatch_trigger_events(&self.lua);
    }

    pub fn fire_touched(&self, part_id: u64, other_id: u64) {
        let (scene, position) = {
            let world = self.ctx.world.borrow();
            (
                world.scene_id(),
                world
                    .world_pose(part_id)
                    .map_or(glam::Vec3::ZERO, |pose| pose.position),
            )
        };
        let part = crate::world_api::Handle::new(scene, part_id);
        let other = crate::world_api::Handle::new(scene, other_id);
        self.fire_touch(crate::world_api::TouchSide {
            part,
            other,
            contact: crate::world_api::Contact {
                collider: part,
                other,
                position,
                normal: glam::Vec3::Y,
                impulse: 0.0,
            },
            began: true,
        });
    }

    fn fire_touch(&self, side: crate::world_api::TouchSide) {
        {
            let world = self.ctx.world.borrow();
            let participates = |id: u64| {
                world
                    .object(id)
                    .and_then(|object| object.collider.as_ref())
                    .is_none_or(|collider| collider.can_touch)
            };
            if !participates(side.part.id()) || !participates(side.other.id()) {
                return;
            }
        }
        let hubs = if side.began {
            &self.ctx.touched
        } else {
            &self.ctx.touch_ended
        };
        let Some(hub) = hubs.borrow().get(&side.part.id()).cloned() else {
            return;
        };
        let mut args: Option<Vec<Value>> = None;
        macro_rules! decode_touch {
            ($side:ident; method_read $($rest:tt)*) => {};
            ($side:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                if args.is_none()
                    && let Some(decoded) = $decode($side)
                {
                    args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                        decoded, &self.lua, &self.ctx,
                    ));
                }
            };
        }
        let side_ref = &side;
        {
            use crate::world_api::ObjectRef;
            crate::world_api::object_contact!(decode_touch, side_ref);
        }
        if let Some(args) = args {
            self.fire(&hub, &args);
        }
    }

    pub fn fire_player_joining(&self, player_id: i64) {
        self.ctx.world.borrow_mut().note_player_joining(player_id);
        self.dispatch_player_events();
    }

    pub fn fire_player_added(&self, player_id: i64) {
        self.ctx.world.borrow_mut().note_player_joined(player_id);
        self.dispatch_player_events();
    }

    pub fn fire_player_removing(&self, player_id: i64) {
        self.ctx.world.borrow_mut().note_player_leaving(player_id);
        self.dispatch_player_events();
        self.ctx.player_connections.borrow_mut().remove(&player_id);
    }

    fn dispatch_player_events(&self) {
        let events: Vec<crate::world_api::PlayerEvent> = {
            let world = self.ctx.world.borrow();
            let log = world.player_events();
            let events = log.since(self.ctx.player_cursor.get()).copied().collect();
            self.ctx.player_cursor.set(log.end());
            events
        };
        for event in events {
            let known = self
                .ctx
                .world
                .borrow()
                .data_model
                .player_records()
                .iter()
                .any(|(candidate, _)| *candidate == event.player_id);
            if !known {
                continue;
            }
            let mut fired: Option<(&'static str, Vec<Value>)> = None;
            macro_rules! decode_player_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if fired.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        fired = Some((
                            $name,
                            crate::scripting::values::AstraSignalArgs::to_values(
                                decoded, &self.lua, &self.ctx,
                            ),
                        ));
                    }
                };
            }
            let event_ref = &event;
            {
                use crate::world_api::RosterRef;
                crate::world_api::players_signals!(decode_player_signal, event_ref);
            }
            if let Some((name, args)) = fired {
                let hub = match name {
                    "PlayerAdded" => Some(self.player_added.clone()),
                    "PlayerRemoving" => Some(self.player_removing.clone()),
                    _ => {
                        let players = self
                            .ctx
                            .world
                            .borrow()
                            .data_model
                            .get_service(ClassId::Players);
                        players.map(|players| {
                            crate::scripting::instances::tree::instance_hub(
                                &self.ctx, players, "Joining",
                            )
                        })
                    }
                };
                if let Some(hub) = hub {
                    self.fire(&hub, &args);
                }
            }
        }
    }

    pub fn fire_player_chatted(&self, player_id: i64, message: &str) {
        self.ctx.world.borrow_mut().record_chat(player_id, message);
        let Some(id) = self
            .ctx
            .world
            .borrow()
            .data_model
            .player_instance(player_id)
        else {
            return;
        };
        let Some(hub) = self
            .ctx
            .instance_events
            .borrow()
            .get(&(id, "Chatted"))
            .cloned()
        else {
            return;
        };
        let heard = crate::world_api::ChatMessage {
            player_id,
            message: message.to_owned(),
        };
        let mut args: Option<Vec<Value>> = None;
        macro_rules! decode_chat_signal {
            ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                if args.is_none()
                    && let Some(decoded) = $decode($event_ref)
                {
                    args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                        decoded, &self.lua, &self.ctx,
                    ));
                }
            };
        }
        let heard_ref = &heard;
        {
            use crate::world_api::PlayerRef;
            crate::world_api::player_chat!(decode_chat_signal, heard_ref);
        }
        if let Some(args) = args {
            self.fire(&hub, &args);
        }
    }

    pub(crate) fn fire(&self, hub: &Hub, args: &[Value]) {
        self.ctx.fire_from(&self.lua, hub, args);
    }
}

impl Ctx {
    pub(crate) fn fire_from(&self, from: &Lua, hub: &Hub, args: &[Value]) {
        self.fire_from_before(from, hub, args, u64::MAX);
    }

    pub(crate) fn drop_ended_listeners(&self, hub: &Hub) {
        let ended = |(_, listener): &(u64, VmFunction)| {
            listener.run.is_some() && !self.script_run_live(listener.run)
        };
        let mut inner = hub.borrow_mut();
        if inner
            .listeners
            .iter()
            .chain(inner.parallel.iter())
            .any(ended)
        {
            inner.listeners.retain(|listener| !ended(listener));
            inner.parallel.retain(|listener| !ended(listener));
        }
    }

    pub(crate) fn fire_from_before(&self, from: &Lua, hub: &Hub, args: &[Value], before: u64) {
        self.drop_ended_listeners(hub);
        self.queue_parallel_listeners_before(hub, args, before);
        let listeners: Vec<VmFunction> = hub
            .borrow()
            .listeners
            .iter()
            .filter(|(id, _)| *id < before)
            .map(|(_, callback)| callback.clone())
            .collect();
        for listener in listeners {
            if !self.script_run_live(listener.run) {
                continue;
            }
            let Some(vm) = listener.vm() else { continue };
            let Some(args) = args_for(from, &vm, self, args) else {
                self.push_error_log(
                    "a handler in another ExecutionGroup could not be given this signal's \
                     arguments: only values a SharedTable can hold cross a group boundary. \
                     Send an id or a name and let the handler look the Instance up itself."
                        .to_string(),
                );
                continue;
            };
            let idle = listener.idle.borrow_mut().take().filter(|idle| {
                (!idle.identity_from_firer || current_identity(&vm) == idle.identity)
                    && (!idle.group_from_firer || current_group(&vm) == idle.group)
                    && idle.thread.reset(listener.function.clone()).is_ok()
            });
            let idle = match idle {
                Some(idle) => idle,
                None => match vm.create_thread(listener.function.clone()) {
                    Ok(thread) => {
                        let own_identity = tagged_identity(&vm, listener.function.clone());
                        let identity = own_identity.or_else(|| current_identity(&vm));
                        tag_identity(&vm, thread.clone(), identity);
                        let own_group = tagged_group(&vm, listener.function.clone());
                        let group = own_group.or_else(|| current_group(&vm));
                        tag_group(&vm, thread.clone(), group);
                        tag_run(&vm, thread.clone(), listener.run);
                        IdleThread {
                            thread,
                            identity,
                            identity_from_firer: own_identity.is_none(),
                            group,
                            group_from_firer: own_group.is_none(),
                        }
                    }
                    Err(error) => {
                        tracing::warn!("Failed to start handler: {error}");
                        continue;
                    }
                },
            };
            self.resume_thread_as(
                VmThread::new(&vm, idle.thread.clone()),
                MultiValue::from_iter(args),
                idle.identity,
            );
            if idle.thread.status() == ThreadStatus::Finished {
                *listener.idle.borrow_mut() = Some(idle);
            }
        }
        self.wake_waiters(from, hub, args);
    }

    pub(crate) fn wake_waiters(&self, from: &Lua, hub: &Hub, args: &[Value]) {
        let waiters = std::mem::take(&mut hub.borrow_mut().waiters);
        for waiter in waiters {
            let Some(vm) = waiter.vm() else { continue };
            let Some(args) = args_for(from, &vm, self, args) else {
                self.push_error_log(
                    "a Wait() in another ExecutionGroup could not be given this signal's \
                     arguments: only values a SharedTable can hold cross a group boundary. \
                     Send an id or a name and let the waiter look the Instance up itself."
                        .to_owned(),
                );
                hub.borrow_mut().waiters.push(waiter);
                continue;
            };
            self.forget_signal_wait(&waiter);
            self.resume_thread(waiter, MultiValue::from_iter(args));
        }
    }
}

impl Ctx {
    pub(crate) fn park_yielded(&self, thread: VmThread, values: MultiValue) {
        if thread.status() != ThreadStatus::Resumable {
            return;
        }
        let mut iter = values.into_iter();
        let marker = match iter.next() {
            Some(Value::String(marker)) => marker.to_str().ok().map(|m| m.to_owned()),
            _ => None,
        };
        match marker.as_deref() {
            Some("__asterune_wait") => {
                let seconds = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(f64::from)
                    .unwrap_or(1.0 / 30.0)
                    .max(1.0 / 60.0);
                let mut scheduler = self.scheduler.borrow_mut();
                let now = scheduler.time;
                scheduler.sleep(thread, now + seconds, now, Vec::new());
            }
            Some("__asterune_desynchronize") => {
                let Some(lua) = thread.vm() else { return };
                if let Some(group) = tagged_group(&lua, thread.thread.clone()) {
                    self.queue_parallel(group, ParallelWork::Resume(thread));
                }
            }
            Some("__asterune_synchronize") => {
                self.parallel.resynchronizing.borrow_mut().push(thread);
            }
            Some("__asterune_signal_wait") => {
                if let Some(Value::UserData(signal)) = iter.next()
                    && let Ok(signal) = signal.borrow::<LuaSignal>()
                {
                    self.signal_waits
                        .borrow_mut()
                        .insert(thread.key(), signal.hub.clone());
                    signal.hub.borrow_mut().waiters.push(thread);
                }
            }
            Some("__asterune_wait_for_child") => {
                let parent = iter
                    .next()
                    .and_then(|value| tree_instance_reference(value).ok().flatten());
                let name = match iter.next() {
                    Some(Value::String(name)) => name.to_str().ok().map(|n| n.to_owned()),
                    _ => None,
                };
                let timeout = iter.next().and_then(|value| value_as_f32(&value));
                if let (Some(parent), Some(name)) = (parent, name) {
                    let now = self.scheduler.borrow().time;
                    self.pending_child_waits
                        .borrow_mut()
                        .push(PendingChildWait {
                            thread,
                            parent,
                            name,
                            deadline: timeout.map(|seconds| now + f64::from(seconds.max(0.0))),
                            warn_at: timeout.is_none().then_some(now + 5.0),
                        });
                }
            }
            Some("__asterune_remote_invoke") => {
                if let Some(call_id) = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(|n| n as u64)
                {
                    self.pending_invocations
                        .borrow_mut()
                        .insert(call_id, thread);
                    self.scheduler
                        .borrow_mut()
                        .expect_answer(PendingRequestKind::Invocation, call_id);
                }
            }
            Some("__asterune_http_request") => {
                if let Some(call_id) = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(|n| n as u64)
                {
                    self.pending_http.borrow_mut().insert(call_id, thread);
                    self.scheduler
                        .borrow_mut()
                        .expect_answer(PendingRequestKind::Http, call_id);
                }
            }
            Some("__asterune_system_call") => {
                if let Some(call_id) = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(|n| n as u64)
                {
                    self.system_calls
                        .borrow_mut()
                        .threads
                        .insert(call_id, thread);
                }
            }
            Some("__asterune_data_store") => {
                if let Some(call_id) = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(|n| n as u64)
                {
                    self.pending_data_stores
                        .borrow_mut()
                        .insert(call_id, thread);
                    self.scheduler
                        .borrow_mut()
                        .expect_answer(PendingRequestKind::DataStore, call_id);
                }
            }
            Some("__asterune_content_preload") => {
                if let Some(batch_id) = iter
                    .next()
                    .and_then(|value| value_as_f32(&value))
                    .map(|n| n as u64)
                {
                    self.pending_content_preloads
                        .borrow_mut()
                        .insert(batch_id, thread);
                    self.scheduler
                        .borrow_mut()
                        .expect_answer(PendingRequestKind::ContentPreload, batch_id);
                }
            }
            _ => {}
        }
    }
}

struct LifecycleView<'a> {
    ctx: &'a Ctx,
    previous: Option<InstanceId>,
}

impl<'a> LifecycleView<'a> {
    fn open(ctx: &'a Ctx, subject: Option<InstanceId>) -> Option<Self> {
        let subject = subject?;
        let previous = ctx
            .world
            .borrow_mut()
            .instances_mut()
            .set_lifecycle_subject(Some(subject));
        Some(Self { ctx, previous })
    }
}

impl Drop for LifecycleView<'_> {
    fn drop(&mut self) {
        self.ctx
            .world
            .borrow_mut()
            .instances_mut()
            .set_lifecycle_subject(self.previous);
    }
}

impl Ctx {
    pub(crate) fn dispatch_gui_service_events(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world::UiEvent)> = {
            let world = self.world.borrow();
            let log = world.gui_service_events();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.gui_service_cursor.get())
                .filter_map(|event| {
                    use crate::world::GuiServiceEventKind as K;
                    let name = match event.kind {
                        K::MenuOpened => "MenuOpened",
                        K::MenuClosed => "MenuClosed",
                    };
                    hubs.get(&(event.target, name))
                        .map(|hub| (hub.clone(), *event))
                })
                .collect();
            self.gui_service_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_gui_service_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
            }
            let event_ref = &event;
            {
                use crate::world_api::UiRef;
                crate::world_api::gui_service_signals!(decode_gui_service_signal, event_ref);
            }
            self.fire_from(from, &hub, &args.unwrap_or_default());
        }
    }

    pub(crate) fn dispatch_video_events(&self, from: &Lua) {
        let heard: Vec<(Hub, (InstanceId, crate::video::VideoEvent))> = {
            let world = self.world.borrow();
            let log = world.video_events();
            let hubs = self.instance_events.borrow();
            let name = |event: &crate::video::VideoEvent| {
                use crate::video::VideoEvent as E;
                match event {
                    E::Loaded => "Loaded",
                    E::LoadFailed(_) => "LoadFailed",
                    E::Played => "Played",
                    E::Paused => "Paused",
                    E::Stopped => "Stopped",
                    E::DidLoop => "DidLoop",
                    E::Ended => "Ended",
                }
            };
            let heard = log
                .since(self.video_cursor.get())
                .filter_map(|event| {
                    hubs.get(&(event.0, name(&event.1)))
                        .map(|hub| (hub.clone(), event.clone()))
                })
                .collect();
            self.video_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_video_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
            }
            let event_ref = &event;
            {
                use crate::world_api::VideoFrameRef;
                crate::world_api::video_frame_signals!(decode_video_signal, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_prompt_events(&self, from: &Lua) {
        let (events, scene, service) = {
            let world = self.world.borrow();
            let log = world.prompt_events();
            let events: Vec<crate::world_api::PromptEvent> =
                log.since(self.prompt_cursor.get()).copied().collect();
            self.prompt_cursor.set(log.end());
            (
                events,
                world.scene_id(),
                world
                    .data_model
                    .get_service(crate::instance::ClassId::Prompts),
            )
        };
        for event in events {
            let prompt = match event {
                crate::world_api::PromptEvent::Shown { prompt, .. }
                | crate::world_api::PromptEvent::Hidden { prompt }
                | crate::world_api::PromptEvent::HoldBegan { prompt, .. }
                | crate::world_api::PromptEvent::Triggered { prompt, .. }
                | crate::world_api::PromptEvent::HoldEnded { prompt, .. } => prompt,
            };
            let object = known_instance_value(from, self, prompt).unwrap_or(Value::Nil);
            let heard = (scene, event);
            let mut fired: Vec<(InstanceId, &'static str, Vec<Value>)> = Vec::new();
            macro_rules! decode_prompt_signal {
                ($heard:ident, $target:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if let Some(target) = $target
                        && let Some(decoded) = $decode($heard)
                    {
                        fired.push((
                            target,
                            $name,
                            crate::scripting::values::AstraSignalArgs::to_values(
                                decoded, from, self,
                            ),
                        ));
                    }
                };
            }
            let heard_ref = &heard;
            fired.extend(
                component_prompt_signals(event)
                    .into_iter()
                    .flatten()
                    .map(|name| (prompt, name, prompt_signal_args(event, from, self))),
            );
            {
                use crate::world_api::PromptsRef;
                let target = service;
                crate::world_api::proximity_prompt_service_signals!(
                    decode_prompt_signal,
                    heard_ref,
                    target
                );
            }
            for (target, name, mut args) in fired {
                if Some(target) == service
                    && let Some(first) = args.first_mut()
                {
                    *first = object.clone();
                }
                let hub = self.instance_events.borrow().get(&(target, name)).cloned();
                if let Some(hub) = hub {
                    self.fire_from(from, &hub, &args);
                }
            }
        }
    }

    pub(crate) fn dispatch_trigger_events(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world::TriggerChange)> = {
            let world = self.world.borrow();
            let log = world.trigger_changes();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.trigger_cursor.get())
                .filter_map(|change| {
                    let name = if change.entered {
                        "Trigger.Entered"
                    } else {
                        "Trigger.Left"
                    };
                    hubs.get(&(change.trigger, name))
                        .map(|hub| (hub.clone(), *change))
                })
                .collect();
            self.trigger_cursor.set(log.end());
            heard
        };
        for (hub, change) in heard {
            if let Ok(object) = known_instance_value(from, self, change.object) {
                self.fire_from(from, &hub, &[object]);
            }
        }
    }

    pub(crate) fn dispatch_click_events(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world_api::ClickEvent)> = {
            let world = self.world.borrow();
            let log = world.click_events();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.click_cursor.get())
                .filter_map(|event| {
                    let name = match event.kind {
                        crate::world_api::ClickKind::Click => "Clickable.Clicked",
                        crate::world_api::ClickKind::HoverEnter => "Clickable.HoverEnter",
                        crate::world_api::ClickKind::HoverLeave => "Clickable.HoverLeave",
                    };
                    hubs.get(&(event.object, name))
                        .map(|hub| (hub.clone(), *event))
                })
                .collect();
            self.click_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let args = crate::scripting::values::AstraSignalArgs::to_values(
                (crate::world_api::PlayerId(event.player_id),),
                from,
                self,
            );
            self.fire_from(from, &hub, &args);
        }
    }

    pub(crate) fn dispatch_remote_events(&self, from: &Lua) {
        let (events, rejections): (
            Vec<(Option<Hub>, crate::world::RemoteEventReceived)>,
            Vec<(Option<Hub>, crate::world::RemoteRejection)>,
        ) = {
            let world = self.world.borrow();
            let hubs = self.instance_events.borrow();
            let log = world.remote_events();
            let events = log
                .since(self.remote_event_cursor.get())
                .map(|event| {
                    let name = if event.player.is_some() {
                        "OnServerEvent"
                    } else {
                        "OnClientEvent"
                    };
                    (hubs.get(&(event.remote, name)).cloned(), event.clone())
                })
                .collect();
            self.remote_event_cursor.set(log.end());
            let log = world.remote_rejections();
            let rejections = log
                .since(self.remote_rejection_cursor.get())
                .map(|rejection| {
                    (
                        hubs.get(&(rejection.remote, "Rejected")).cloned(),
                        rejection.clone(),
                    )
                })
                .collect();
            self.remote_rejection_cursor.set(log.end());
            (events, rejections)
        };
        for (hub, rejection) in rejections {
            let Some(hub) = hub else {
                self.record_log(
                    crate::scripting::host::setup::ScriptLogLevel::Warning,
                    format!("a remote call was rejected: {}", rejection.reason),
                );
                continue;
            };
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_rejection {
                ($event_ref:ident; event "Rejected", $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &rejection;
            {
                use crate::world_api::RemoteEventMut;
                crate::world_api::remote_event_transport!(decode_rejection, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
        for (hub, event) in events {
            let Some(hub) = hub else { continue };
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_remote_event {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &event;
            {
                use crate::world_api::RemoteEventMut;
                crate::world_api::remote_event_firing!(decode_remote_event, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_bindable_fires(&self, from: &Lua) {
        let heard: Vec<(Hub, Vec<asterune_game_protocol::RemoteValue>)> = {
            let world = self.world.borrow();
            let log = world.bindable_fires();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.bindable_cursor.get())
                .filter(|fired| fired.origin != self.bindable_origin)
                .filter_map(|fired| {
                    let hub = hubs.get(&(fired.event, "Event"))?;
                    Some((hub.clone(), fired.arguments.clone()))
                })
                .collect();
            self.bindable_cursor.set(log.end());
            heard
        };
        for (hub, arguments) in heard {
            let args = crate::scripting::values::AstraSignalArgs::to_values(
                (crate::world_api::RemoteArguments(arguments),),
                from,
                self,
            );
            self.fire_from(from, &hub, &args);
        }
    }

    pub(crate) fn dispatch_player_notices(&self, from: &Lua) {
        use crate::world::player_notices::PlayerNoticeKind as K;
        type Notice = (
            crate::world_api::SceneId,
            crate::world::player_notices::PlayerNotice,
        );
        let heard: Vec<(Hub, Notice)> = {
            let world = self.world.borrow();
            let scene = world.scene_id();
            let log = world.player_notices();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.player_notice_cursor.get())
                .filter_map(|notice| {
                    let name = match notice.kind {
                        K::Idled { .. } => "Idled",
                        K::Teleport { .. } => "OnTeleport",
                        K::ControlChanged { .. } => "ControlChanged",
                        K::ViewChanged { .. } => "ViewChanged",
                        K::EmoteRequested { .. } => "EmoteRequested",
                    };
                    let player = world.data_model.player_instance(notice.player_id)?;
                    hubs.get(&(player, name))
                        .map(|hub| (hub.clone(), (scene, notice.clone())))
                })
                .collect();
            self.player_notice_cursor.set(log.end());
            heard
        };
        for (hub, notice) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_player_notice {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
            }
            let event_ref = &notice;
            {
                use crate::world_api::PlayerRef;
                crate::world_api::player_notices!(decode_player_notice, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_departures(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::places::Departure)> = {
            let world = self.world.borrow();
            let log = world.places().departures();
            let hub = world
                .data_model
                .get_service(ClassId::Scenes)
                .and_then(|id| self.instance_events.borrow().get(&(id, "Leaving")).cloned());
            let heard = hub.map_or_else(Vec::new, |hub| {
                log.since(self.departure_cursor.get())
                    .map(|departure| (hub.clone(), departure.clone()))
                    .collect()
            });
            self.departure_cursor.set(log.end());
            heard
        };
        for (hub, departure) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_departure {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &departure;
            {
                use crate::world_api::ScenesMut;
                crate::world_api::place_service_moves!(decode_departure, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_bubbles(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world_api::Bubble)> = {
            let world = self.world.borrow();
            let log = world.bubbles();
            let hub = world
                .data_model
                .get_service(ClassId::Chat)
                .and_then(|id| self.instance_events.borrow().get(&(id, "Chatted")).cloned());
            let heard = hub.map_or_else(Vec::new, |hub| {
                log.since(self.bubble_cursor.get())
                    .map(|bubble| (hub.clone(), bubble.clone()))
                    .collect()
            });
            self.bubble_cursor.set(log.end());
            heard
        };
        for (hub, bubble) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_bubble {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &bubble;
            {
                use crate::world_api::ChatMut;
                crate::world_api::chat_bubbles!(decode_bubble, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_instance_signals(&self, from: &Lua) {
        use crate::instance::object::ComponentKind;
        use crate::world::instance_signals::InstanceSignal;
        let heard: Vec<Hub> = {
            let world = self.world.borrow();
            let log = world.instance_signals();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.instance_signal_cursor.get())
                .filter_map(|(id, signal)| {
                    let name = match signal {
                        InstanceSignal::InterpolationFinished => "InterpolationFinished",
                        InstanceSignal::BakeCompleted(ComponentKind::ReflectionProbe) => {
                            "ReflectionProbe.BakeCompleted"
                        }
                        InstanceSignal::BakeCompleted(_) => "LightProbeVolume.BakeCompleted",
                    };
                    hubs.get(&(*id, name)).cloned()
                })
                .collect();
            self.instance_signal_cursor.set(log.end());
            heard
        };
        for hub in heard {
            self.fire_from(from, &hub, &[]);
        }
    }

    pub(crate) fn dispatch_gui_input(&self, from: &Lua) {
        use crate::world::gui_input::GuiInputKind as K;
        let heard: Vec<(
            Option<Hub>,
            crate::world::gui_input::GuiInputEvent,
            &'static str,
        )> = {
            let world = self.world.borrow();
            let log = world.gui_input();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.gui_input_cursor.get())
                .filter_map(|event| {
                    let name = match event.kind {
                        K::PointerEntered { .. } => "PointerEntered",
                        K::PointerExited { .. } => "PointerExited",
                        K::PointerMoved { .. } => "PointerMoved",
                        K::Pressed { .. } => "Pressed",
                        K::Released { .. } => "Released",
                        K::Activated => "Activated",
                        K::LinkActivated { .. } => "LinkActivated",
                        K::WheelForward { .. } => "MouseWheelForward",
                        K::WheelBackward { .. } => "MouseWheelBackward",
                        K::Input(input) => match input.state {
                            0 => "InputBegan",
                            1 => "InputChanged",
                            _ => "InputEnded",
                        },
                        K::DragBegin { .. } => "DragBegin",
                        K::DragStopped { .. } => "DragStopped",
                        K::Focused => "Focused",
                        K::FocusLost { .. } => "FocusLost",
                        K::ContextRequested { .. } => "ContextRequested",
                        K::Key(_) => return None,
                    };
                    Some((hubs.get(&(event.target, name)).cloned(), *event, name))
                })
                .collect();
            self.gui_input_cursor.set(log.end());
            heard
        };
        for (hub, event, name) in heard {
            let Some(hub) = hub else { continue };
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_gui_input {
                ($event_ref:ident; event $astra:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && $astra == name
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
            }
            let event_ref = &event;
            {
                use crate::world_api::{GuiButtonRef, GuiRef, TextBoxRef};
                crate::world_api::gui_object_input!(decode_gui_input, event_ref);
                crate::world_api::gui_object_links!(decode_gui_input, event_ref);
                crate::world_api::gui_button_press!(decode_gui_input, event_ref);
                crate::world_api::gui_button_activation!(decode_gui_input, event_ref);
                crate::world_api::text_box_press!(decode_gui_input, event_ref);
                crate::world_api::gui_object_focus_signals!(decode_gui_input, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_network_events(&self, from: &Lua) {
        let heard: Vec<(Hub, bool)> = {
            let world = self.world.borrow();
            let log = world.network_events();
            let hub = world.network_service_id().and_then(|id| {
                self.instance_events
                    .borrow()
                    .get(&(id, "ConnectionChanged"))
                    .cloned()
            });
            let heard = hub.map_or_else(Vec::new, |hub| {
                log.since(self.network_cursor.get())
                    .map(|connected| (hub.clone(), *connected))
                    .collect()
            });
            self.network_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_network_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
                ($event_ref:ident; $($rest:tt)*) => {};
            }
            let event_ref = &event;
            {
                use crate::world_api::NetworkRef;
                crate::world_api::network_service_session!(decode_network_signal, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_break_events(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world::BreakEvent)> = {
            let world = self.world.borrow();
            let log = world.break_events();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.break_cursor.get())
                .filter_map(|event| {
                    hubs.get(&(event.object, "Destructible.Broken"))
                        .map(|hub| (hub.clone(), *event))
                })
                .collect();
            self.break_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let args = crate::scripting::values::AstraSignalArgs::to_values(
                (f64::from(event.pieces), event.position),
                from,
                self,
            );
            self.fire_from(from, &hub, &args);
        }
    }

    pub(crate) fn dispatch_explosion_hits(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world_api::ExplosionHit)> = {
            let world = self.world.borrow();
            let log = world.explosion_hits();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.explosion_cursor.get())
                .filter_map(|hit| {
                    hubs.get(&(hit.explosion, "Hit"))
                        .map(|hub| (hub.clone(), *hit))
                })
                .collect();
            self.explosion_cursor.set(log.end());
            heard
        };
        for (hub, hit) in heard {
            let mut args: Option<Vec<Value>> = None;
            macro_rules! decode_explosion_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if args.is_none()
                        && let Some(decoded) = $decode($event_ref)
                    {
                        args = Some(crate::scripting::values::AstraSignalArgs::to_values(
                            decoded, from, self,
                        ));
                    }
                };
            }
            let event_ref = &hit;
            {
                use crate::world_api::ExplosionRef;
                crate::world_api::explosion_signals!(decode_explosion_signal, event_ref);
            }
            if let Some(args) = args {
                self.fire_from(from, &hub, &args);
            }
        }
    }

    pub(crate) fn dispatch_sound_events(&self, from: &Lua) {
        let heard: Vec<(Hub, crate::world::SoundEvent)> = {
            let world = self.world.borrow();
            let log = world.sound_events();
            let hubs = self.instance_events.borrow();
            let heard = log
                .since(self.sound_cursor.get())
                .filter_map(|event| {
                    hubs.get(&(event.sound, event.kind.name()))
                        .map(|hub| (hub.clone(), event.clone()))
                })
                .collect();
            self.sound_cursor.set(log.end());
            heard
        };
        for (hub, event) in heard {
            let mut declared: Option<(&'static str, Vec<Value>)> = None;
            macro_rules! decode_sound_signal {
                ($event_ref:ident; event $name:literal, $decode:path, $event_ty:ty, ($($arg:ty,)*)) => {
                    if declared.is_none()
                        && let Some(args) = $decode($event_ref)
                    {
                        declared = Some((
                            $name,
                            crate::scripting::values::AstraSignalArgs::to_values(args, from, self),
                        ));
                    }
                };
            }
            let event_ref = &event;
            {
                use crate::world_api::SoundRef;
                crate::world_api::sound_signals!(decode_sound_signal, event_ref);
            }
            if let Some((_, args)) = declared {
                self.fire_from(from, &hub, &args);
            }
        }
    }
}

fn component_prompt_signals(event: crate::world_api::PromptEvent) -> [Option<&'static str>; 2] {
    use crate::world_api::PromptEvent as E;
    const HOLD_ENDED: Option<&str> = Some("ProximityPrompt.PromptButtonHoldEnded");
    match event {
        E::Shown { .. } => [Some("ProximityPrompt.PromptShown"), None],
        E::Hidden { .. } => [Some("ProximityPrompt.PromptHidden"), None],
        E::HoldBegan { .. } => [Some("ProximityPrompt.PromptButtonHoldBegan"), None],
        E::Triggered { .. } => [HOLD_ENDED, Some("ProximityPrompt.Triggered")],
        E::HoldEnded { .. } => [HOLD_ENDED, Some("ProximityPrompt.TriggerEnded")],
    }
}

fn prompt_signal_args(event: crate::world_api::PromptEvent, lua: &Lua, ctx: &Ctx) -> Vec<Value> {
    use crate::scripting::values::AstraSignalArgs;
    use crate::world_api::PromptEvent as E;
    match event {
        E::Hidden { .. } => Vec::new(),
        E::Shown { input_type, .. } => {
            AstraSignalArgs::to_values((crate::world_api::InputType(input_type),), lua, ctx)
        }
        E::HoldBegan { player, .. } | E::Triggered { player, .. } | E::HoldEnded { player, .. } => {
            AstraSignalArgs::to_values((crate::world_api::PlayerId(player),), lua, ctx)
        }
    }
}
