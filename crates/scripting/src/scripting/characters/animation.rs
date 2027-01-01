use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use mlua::{Lua, UserData, UserDataFields, UserDataMethods, Value, Variadic};

use crate::animation::player::{AnimationEventKind, AnimationSource, TrackId};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::scripting::values::AstraValue;
use crate::world_api::{TrackMut, TrackRef, WorldError};

pub(crate) struct Lease {
    source: AnimationSource,
    queue: Arc<Mutex<Vec<AnimationSource>>>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(self.source);
    }
}

#[derive(Default)]
pub(crate) struct AnimationHubs {
    pub(crate) keyframe_reached: Option<Hub>,
    pub(crate) stopped: Option<Hub>,
    pub(crate) did_loop: Option<Hub>,
    pub(crate) state_changed: Option<Hub>,
    pub(crate) marker_reached: Option<Hub>,
    markers: HashMap<String, Hub>,
}

#[derive(Default)]
pub(crate) struct AnimationHandles {
    leases: HashMap<AnimationSource, Weak<Lease>>,
    hubs: HashMap<AnimationSource, AnimationHubs>,
}

pub(crate) fn lease(ctx: &Ctx, source: AnimationSource) -> Arc<Lease> {
    if let Some(lease) = ctx
        .animation_handles
        .borrow()
        .leases
        .get(&source)
        .and_then(Weak::upgrade)
    {
        return lease;
    }
    let queue = {
        let mut world = ctx.world.borrow_mut();
        world.animations_mut().reclaim(source);
        world.animations().release_queue()
    };
    let lease = Arc::new(Lease { source, queue });
    ctx.animation_handles
        .borrow_mut()
        .leases
        .insert(source, Arc::downgrade(&lease));
    lease
}

pub(crate) fn hub(
    ctx: &Ctx,
    source: AnimationSource,
    pick: impl FnOnce(&mut AnimationHubs) -> &mut Option<Hub>,
) -> Hub {
    let mut handles = ctx.animation_handles.borrow_mut();
    let hubs = handles.hubs.entry(source).or_default();
    pick(hubs).get_or_insert_with(new_hub).clone()
}

pub(crate) fn marker_hub(ctx: &Ctx, source: AnimationSource, name: String) -> Hub {
    let mut handles = ctx.animation_handles.borrow_mut();
    let hubs = handles.hubs.entry(source).or_default();
    hubs.markers.entry(name).or_insert_with(new_hub).clone()
}

#[derive(Clone)]
pub(crate) struct LuaAnimationTrack {
    pub(crate) ctx: Ctx,
    pub(crate) id: TrackId,
    _lease: Arc<Lease>,
}

impl LuaAnimationTrack {
    pub(crate) fn of(ctx: &Ctx, id: TrackId) -> Self {
        Self {
            ctx: ctx.clone(),
            id,
            _lease: lease(ctx, AnimationSource::Track(id)),
        }
    }

    fn source(&self) -> AnimationSource {
        AnimationSource::Track(self.id)
    }

    fn read<R>(&self, read: impl FnOnce(&crate::animation::player::Track) -> R) -> mlua::Result<R> {
        let world = self.ctx.world.borrow();
        let track = world
            .animations()
            .track(self.id)
            .ok_or_else(|| mlua::Error::runtime("the AnimationTrack is gone"))?;
        Ok(read(track))
    }

    fn write<R>(
        &self,
        write: impl FnOnce(&mut crate::animation::player::Track) -> R,
    ) -> mlua::Result<R> {
        let mut world = self.ctx.world.borrow_mut();
        let track = world
            .animations_mut()
            .track_mut(self.id)
            .ok_or_else(|| mlua::Error::runtime("the AnimationTrack is gone"))?;
        Ok(write(track))
    }
}

fn scene_error(error: WorldError) -> mlua::Error {
    match error {
        WorldError::Refused { .. } => mlua::Error::runtime("the AnimationTrack is gone"),
        other => mlua::Error::runtime(other.to_string()),
    }
}

macro_rules! astra_track_property {
    ($fields:ident; property $name:literal, $get:path, $set:path) => {
        track_property(
            $fields,
            $name,
            |track| $get(track),
            |track, value| $set(track, value),
        );
    };
}

fn track_property<F, V, G, S>(fields: &mut F, name: &'static str, get: G, set: S)
where
    F: UserDataFields<LuaAnimationTrack>,
    V: AstraValue + 'static,
    G: for<'a> Fn(&TrackRef<'a>) -> V + Send + Sync + 'static,
    S: for<'a, 'w> Fn(&'a mut TrackMut<'w>, V) -> Result<(), WorldError> + Send + Sync + 'static,
{
    fields.add_field_method_get(name, move |_, this| {
        let world = this.ctx.world.borrow();
        let track = TrackRef::of(&world, this.id).map_err(scene_error)?;
        Ok(get(&track).to_astra())
    });
    fields.add_field_method_set(name, move |_, this, value: V::Astra| {
        let mut world = this.ctx.world.borrow_mut();
        set(
            &mut TrackMut::unchecked(&mut world, this.id),
            V::from_astra(value),
        )
        .map_err(scene_error)
    });
}

fn animation_error(error: crate::animation::player::AnimationError) -> mlua::Error {
    mlua::Error::runtime(error.to_string())
}

impl Ctx {
    pub(crate) fn dispatch_animation_events(&self, lua: &Lua) {
        let (events, live): (Vec<_>, Vec<AnimationSource>) = {
            let world = self.world.borrow();
            let log = world.animations().events();
            let events: Vec<_> = log.since(self.animation_cursor.get()).cloned().collect();
            self.animation_cursor.set(log.end());
            let animations = world.animations();
            let live = self
                .animation_handles
                .borrow()
                .hubs
                .keys()
                .copied()
                .filter(|source| match source {
                    AnimationSource::Track(id) => animations.track(*id).is_some(),
                    AnimationSource::Graph(id) => animations.graph(*id).is_some(),
                })
                .collect();
            (events, live)
        };
        {
            let mut handles = self.animation_handles.borrow_mut();
            handles.hubs.retain(|source, _| live.contains(source));
            handles.leases.retain(|_, lease| lease.strong_count() > 0);
        }
        let text = |value: &str| lua.create_string(value).map_or(Value::Nil, Value::String);
        for event in events {
            if event.kind == AnimationEventKind::Played {
                if let Some(track) = crate::world_api::animators::played_track(&event) {
                    let heard: Vec<Hub> = {
                        let world = self.world.borrow();
                        let target = world.track_target(track);
                        self.instance_events
                            .borrow()
                            .iter()
                            .filter(|((id, name), _)| {
                                matches!(*name, "AnimationPlayed" | "Animator.AnimationPlayed")
                                    && target.is_some()
                                    && world.animator_target(*id) == target
                            })
                            .map(|(_, hub)| hub.clone())
                            .collect()
                    };
                    for hub in heard {
                        let args = crate::scripting::values::AstraSignalArgs::to_values(
                            (track,),
                            lua,
                            self,
                        );
                        self.fire_from(lua, &hub, &args);
                    }
                }
                continue;
            }
            let fires: Vec<(Hub, Vec<Value>)> = {
                let handles = self.animation_handles.borrow();
                let Some(hubs) = handles.hubs.get(&event.source) else {
                    continue;
                };
                let mut fires = Vec::new();
                match &event.kind {
                    AnimationEventKind::Played => {}
                    AnimationEventKind::KeyframeReached(name) => {
                        if let Some(hub) = &hubs.keyframe_reached {
                            fires.push((hub.clone(), vec![text(name)]));
                        }
                    }
                    AnimationEventKind::MarkerReached { name, value } => {
                        if let Some(hub) = hubs.markers.get(name) {
                            fires.push((hub.clone(), vec![text(value)]));
                        }
                    }
                    AnimationEventKind::DidLoop => {
                        if let Some(hub) = &hubs.did_loop {
                            fires.push((hub.clone(), Vec::new()));
                        }
                    }
                    AnimationEventKind::Stopped => {
                        if let Some(hub) = &hubs.stopped {
                            fires.push((hub.clone(), Vec::new()));
                        }
                    }
                    AnimationEventKind::Graph(crate::animation::GraphEvent::StateChanged {
                        layer,
                        from,
                        to,
                    }) => {
                        if let Some(hub) = &hubs.state_changed {
                            let from = from.as_deref().map_or(Value::Nil, text);
                            fires.push((hub.clone(), vec![text(layer), text(to), from]));
                        }
                    }
                    AnimationEventKind::Graph(crate::animation::GraphEvent::Marker {
                        layer,
                        name,
                        value,
                        ..
                    }) => {
                        if let Some(hub) = &hubs.marker_reached {
                            fires.push((hub.clone(), vec![text(name), text(value), text(layer)]));
                        }
                        if let Some(hub) = hubs.markers.get(name) {
                            fires.push((hub.clone(), vec![text(value), text(layer)]));
                        }
                    }
                }
                fires
            };
            for (hub, args) in fires {
                self.fire_from(lua, &hub, &args);
            }
        }
    }
}

impl UserData for LuaAnimationTrack {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AnimationTrack");
        crate::world_api::animation_track!(astra_track_property, fields);
        fields.add_field_method_get("ClassName", |_, this| {
            let _ = this;
            Ok("AnimationTrack")
        });
        fields.add_field_method_get("WeightTarget", |_, this| {
            this.read(|track| track.weight_target())
        });
        fields.add_field_method_get("DidLoop", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.did_loop),
            })
        });
        fields.add_field_method_get("Ended", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.stopped),
            })
        });
        fields.add_field_method_get("IsPlaying", |_, this| this.read(|track| track.is_playing()));
        fields.add_field_method_get("Speed", |_, this| this.read(|track| track.speed()));
        fields.add_field_method_get("WeightCurrent", |_, this| this.read(|track| track.weight()));
        fields.add_field_method_get("Length", |_, this| {
            let world = this.ctx.world.borrow();
            Ok(TrackRef::of(&world, this.id).map_or(0.0, |track| track.length()))
        });
        fields.add_field_method_get("Animation", |lua, this| {
            let animation = this.read(|track| track.animation())?;
            instance_value(lua, &this.ctx, animation)
        });
        fields.add_field_method_get("KeyframeReached", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.keyframe_reached),
            })
        });
        fields.add_field_method_get("Stopped", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.stopped),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Play", |lua, this, args: Variadic<Value>| {
            let fade = numeric_arg(args.first(), 0.1);
            let weight = numeric_arg(args.get(1), 1.0);
            let speed = numeric_arg(args.get(2), 1.0);
            this.ctx
                .world
                .borrow_mut()
                .play_track(this.id, fade, weight, speed)
                .map_err(animation_error)?;
            this.ctx.dispatch_animation_events(lua);
            Ok(())
        });
        methods.add_method("Stop", |lua, this, args: Variadic<Value>| {
            let fade = numeric_arg(args.first(), 0.1);
            this.ctx
                .world
                .borrow_mut()
                .stop_track(this.id, fade)
                .map_err(animation_error)?;
            this.ctx.dispatch_animation_events(lua);
            Ok(())
        });
        methods.add_method("IsA", |_, this, wanted: String| {
            let _ = this;
            Ok(matches!(wanted.as_str(), "Instance" | "AnimationTrack"))
        });
        methods.add_method("GetMarkerReachedSignal", |_, this, name: String| {
            this.write(|track| track.watch_marker(name.clone()))?;
            Ok(LuaSignal {
                hub: marker_hub(&this.ctx, this.source(), name),
            })
        });
        methods.add_method("AdjustSpeed", |_, this, speed: f32| {
            this.write(|track| track.adjust_speed(speed))
        });
        methods.add_method("AdjustWeight", |_, this, args: Variadic<Value>| {
            let weight = numeric_arg(args.first(), 1.0);
            let fade = numeric_arg(args.get(1), 0.1);
            this.ctx
                .world
                .borrow_mut()
                .adjust_track_weight(this.id, weight, fade)
                .map_err(animation_error)
        });
        methods.add_method("Destroy", |_, this, ()| {
            this.ctx.world.borrow_mut().destroy_track(this.id);
            Ok(())
        });
    }
}

fn numeric_arg(value: Option<&Value>, default: f32) -> f32 {
    match value {
        Some(Value::Number(value)) => *value as f32,
        Some(Value::Integer(value)) => *value as f32,
        _ => default,
    }
}

impl crate::scripting::host::setup::ScriptHost {
    pub(crate) fn step_animations(&self, dt: f32) {
        self.ctx.world.borrow_mut().step_animations(dt);
        self.ctx.dispatch_animation_events(&self.lua);
    }
}

impl crate::scripting::values::AstraOut for TrackId {
    type Out = LuaAnimationTrack;

    fn to_astra_out(self, _: &mlua::Lua, ctx: &Ctx) -> mlua::Result<LuaAnimationTrack> {
        Ok(LuaAnimationTrack::of(ctx, self))
    }
}

impl crate::scripting::values::AstraOut for Vec<TrackId> {
    type Out = mlua::Table;

    fn to_astra_out(self, lua: &mlua::Lua, ctx: &Ctx) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for id in self {
            table.push(LuaAnimationTrack::of(ctx, id))?;
        }
        Ok(table)
    }
}
