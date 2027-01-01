use std::sync::Arc;

use mlua::{FromLua, IntoLua, UserData, UserDataFields, UserDataMethods, Value};

use crate::animation::ParameterKind;
use crate::animation::player::{AnimationSource, GraphId, GraphPlayer};
use crate::enums;
use crate::scripting::characters::animation::{Lease, hub, lease, marker_hub};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::signals::LuaSignal;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::transform::LuaTransform;
use crate::shared_state::{WorldLockRead, WorldLockWrite};

#[derive(Clone)]
pub(crate) struct LuaAnimationGraph {
    pub(crate) ctx: Ctx,
    pub(crate) id: GraphId,
    lease: Arc<Lease>,
}

#[derive(Clone)]
pub(crate) struct LuaAnimationGraphLayer {
    ctx: Ctx,
    id: GraphId,
    layer: usize,
    _lease: Arc<Lease>,
}

fn graph_state(ctx: &Ctx, id: GraphId) -> WorldLockRead<'_, GraphPlayer> {
    WorldLockRead::map(ctx.world.borrow(), |world| {
        world
            .animations()
            .graph(id)
            .expect("a leased graph player is kept")
    })
}

fn graph_state_mut(ctx: &Ctx, id: GraphId) -> WorldLockWrite<'_, GraphPlayer> {
    WorldLockWrite::map(ctx.world.borrow_mut(), |world| {
        world
            .animations_mut()
            .graph_mut(id)
            .expect("a leased graph player is kept")
    })
}

impl LuaAnimationGraphLayer {
    fn state(&self) -> WorldLockRead<'_, GraphPlayer> {
        graph_state(&self.ctx, self.id)
    }

    fn state_mut(&self) -> WorldLockWrite<'_, GraphPlayer> {
        graph_state_mut(&self.ctx, self.id)
    }
}

fn fade_arg(value: Option<f32>, default: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .unwrap_or(default)
        .max(0.0)
}

impl LuaAnimationGraph {
    pub(crate) fn of(ctx: &Ctx, id: GraphId) -> Self {
        Self {
            ctx: ctx.clone(),
            id,
            lease: lease(ctx, AnimationSource::Graph(id)),
        }
    }

    fn source(&self) -> AnimationSource {
        AnimationSource::Graph(self.id)
    }

    fn state(&self) -> WorldLockRead<'_, GraphPlayer> {
        graph_state(&self.ctx, self.id)
    }

    fn state_mut(&self) -> WorldLockWrite<'_, GraphPlayer> {
        graph_state_mut(&self.ctx, self.id)
    }

    fn layer(&self, layer: usize) -> LuaAnimationGraphLayer {
        LuaAnimationGraphLayer {
            ctx: self.ctx.clone(),
            id: self.id,
            layer,
            _lease: Arc::clone(&self.lease),
        }
    }

    fn layer_index(&self, layer: Option<&str>) -> mlua::Result<usize> {
        let state = self.state();
        match layer {
            None => Ok(0),
            Some(name) => state.runtime().layer_index(name).ok_or_else(|| {
                mlua::Error::runtime(format!("the graph has no layer called {name}"))
            }),
        }
    }

    fn graph_name(&self) -> String {
        let graph = self.state().graph();
        self.ctx
            .world
            .borrow()
            .node(graph)
            .map_or_else(|| "AnimationGraph".to_owned(), |node| node.name.clone())
    }
}

fn parameter_value(kind: ParameterKind, value: f32) -> Value {
    match kind {
        ParameterKind::Bool | ParameterKind::Trigger => Value::Boolean(value != 0.0),
        ParameterKind::Int => Value::Integer(value as i32),
        ParameterKind::Float => Value::Number(f64::from(value)),
    }
}

fn set_parameter(state: &mut GraphPlayer, name: &str, value: Value) -> mlua::Result<()> {
    let Some(kind) = state.runtime().kind(name) else {
        return Err(mlua::Error::runtime(format!(
            "the graph has no parameter called {name}"
        )));
    };
    let number = match (&value, kind) {
        (Value::Boolean(flag), ParameterKind::Bool | ParameterKind::Trigger) => {
            f32::from(u8::from(*flag))
        }
        (Value::Number(number), _) => *number as f32,
        (Value::Integer(number), _) => *number as f32,
        (Value::Boolean(_), _) => {
            return Err(mlua::Error::runtime(format!(
                "{name} is a {} parameter: pass a number",
                kind.name()
            )));
        }
        _ => {
            return Err(mlua::Error::runtime(format!(
                "{name} takes a {}, not a {}",
                if kind.is_numeric() {
                    "number"
                } else {
                    "boolean"
                },
                value.type_name()
            )));
        }
    };
    if !number.is_finite() {
        return Err(mlua::Error::runtime(format!(
            "{name} must be a finite number"
        )));
    }
    state
        .runtime_mut()
        .set(name, number)
        .map_err(mlua::Error::runtime)
}

impl UserData for LuaAnimationGraph {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AnimationGraphPlayer");
        fields.add_field_method_get("ClassName", |_, _| Ok("AnimationGraphPlayer"));
        fields.add_field_method_get("Name", |_, this| Ok(this.graph_name()));
        fields.add_field_method_get("Graph", |lua, this| {
            let graph = this.state().graph();
            instance_value(lua, &this.ctx, graph)
        });
        fields.add_field_method_get("IsPlaying", |_, this| Ok(this.state().is_playing()));
        fields.add_field_method_get("Speed", |_, this| Ok(this.state().runtime().speed()));
        fields.add_field_method_set("Speed", |_, this, speed: f32| {
            this.state_mut().runtime_mut().set_speed(speed);
            Ok(())
        });
        fields.add_field_method_get("Weight", |_, this| Ok(this.state().weight()));
        fields.add_field_method_set("Weight", |_, this, weight: f32| {
            this.state_mut().fade_to(weight, 0.0);
            Ok(())
        });
        fields.add_field_method_get("State", |_, this| {
            Ok(this.state().runtime().state(0).map(str::to_owned))
        });
        fields.add_field_method_get("RootMotion", |_, this| {
            let motion = this.state().root_motion();
            Ok(LuaTransform {
                position: motion.translation,
                rotation: motion.rotation,
                ..LuaTransform::IDENTITY
            })
        });
        fields.add_field_method_get("Priority", |lua, this| {
            let priority = this.state().priority();
            let (name, value) = match enums::animation_priority_name(priority) {
                Some(name) => (name, priority),
                None => ("Core", 1000),
            };
            LuaEnumItem {
                enum_type: "AnimationPriority",
                name,
                value,
            }
            .into_lua(lua)
        });
        fields.add_field_method_set("Priority", |lua, this, value: Value| {
            let value = LuaEnumItem::from_lua(value, lua)?;
            if value.enum_type != "AnimationPriority"
                || enums::animation_priority_name(value.value).is_none()
            {
                return Err(mlua::Error::runtime("expected Enum.AnimationPriority"));
            }
            this.state_mut().set_priority(value.value);
            Ok(())
        });
        fields.add_field_method_get("StateChanged", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.state_changed),
            })
        });
        fields.add_field_method_get("MarkerReached", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.marker_reached),
            })
        });
        fields.add_field_method_get("Stopped", |_, this| {
            Ok(LuaSignal {
                hub: hub(&this.ctx, this.source(), |hubs| &mut hubs.stopped),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("IsA", |_, _, wanted: String| {
            Ok(matches!(wanted.as_str(), "AnimationGraphPlayer"))
        });
        methods.add_method("Play", |_, this, fade: Option<f32>| {
            this.ctx
                .world
                .borrow_mut()
                .play_graph(this.id, fade_arg(fade, 0.2))
                .map_err(|error| mlua::Error::runtime(error.to_string()))
        });
        methods.add_method("Stop", |lua, this, fade: Option<f32>| {
            this.ctx
                .world
                .borrow_mut()
                .stop_graph(this.id, fade_arg(fade, 0.2))
                .map_err(|error| mlua::Error::runtime(error.to_string()))?;
            this.ctx.dispatch_animation_events(lua);
            Ok(())
        });
        methods.add_method("Destroy", |_, this, ()| {
            this.ctx.world.borrow_mut().destroy_graph(this.id);
            Ok(())
        });
        methods.add_method(
            "AdjustWeight",
            |_, this, (weight, fade): (f32, Option<f32>)| {
                this.state_mut().fade_to(weight, fade_arg(fade, 0.1));
                Ok(())
            },
        );
        methods.add_method("AdjustSpeed", |_, this, speed: f32| {
            this.state_mut().runtime_mut().set_speed(speed);
            Ok(())
        });
        methods.add_method("Set", |_, this, (name, value): (String, Value)| {
            set_parameter(&mut this.state_mut(), &name, value)
        });
        methods.add_method("Get", |_, this, name: String| {
            let state = this.state();
            let kind = state.runtime().kind(&name).ok_or_else(|| {
                mlua::Error::runtime(format!("the graph has no parameter called {name}"))
            })?;
            Ok(parameter_value(
                kind,
                state.runtime().get(&name).unwrap_or(0.0),
            ))
        });
        methods.add_method("Fire", |_, this, name: String| {
            let mut state = this.state_mut();
            match state.runtime().kind(&name) {
                Some(ParameterKind::Trigger | ParameterKind::Bool) => state
                    .runtime_mut()
                    .fire(&name)
                    .map_err(mlua::Error::runtime),
                Some(kind) => Err(mlua::Error::runtime(format!(
                    "{name} is a {} parameter; Fire sets triggers",
                    kind.name()
                ))),
                None => Err(mlua::Error::runtime(format!(
                    "the graph has no parameter called {name}"
                ))),
            }
        });
        methods.add_method("ResetTrigger", |_, this, name: String| {
            this.state_mut()
                .runtime_mut()
                .reset_trigger(&name)
                .map_err(mlua::Error::runtime)
        });
        methods.add_method("GetParameters", |lua, this, ()| {
            let table = lua.create_table()?;
            for (name, kind, value) in this.state().runtime().parameters() {
                table.set(name, parameter_value(kind, value))?;
            }
            Ok(table)
        });
        methods.add_method("GetState", |_, this, layer: Option<String>| {
            let index = this.layer_index(layer.as_deref())?;
            Ok(this.state().runtime().state(index).map(str::to_owned))
        });
        methods.add_method(
            "CrossFade",
            |_, this, (state, fade, layer): (String, Option<f32>, Option<String>)| {
                let index = this.layer_index(layer.as_deref())?;
                this.state_mut()
                    .runtime_mut()
                    .play(index, &state, fade_arg(fade, 0.2))
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_method(
            "Travel",
            |_, this, (state, layer): (String, Option<String>)| {
                let index = this.layer_index(layer.as_deref())?;
                this.state_mut()
                    .runtime_mut()
                    .travel(index, &state)
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_method("GetLayer", |_, this, name: String| {
            let index = this.layer_index(Some(&name))?;
            Ok(this.layer(index))
        });
        methods.add_method("GetLayers", |lua, this, ()| {
            let table = lua.create_table()?;
            let count = this.state().runtime().layer_count();
            for layer in 0..count {
                table.push(this.layer(layer))?;
            }
            Ok(table)
        });
        methods.add_method("GetMarkerReachedSignal", |_, this, name: String| {
            Ok(LuaSignal {
                hub: marker_hub(&this.ctx, this.source(), name),
            })
        });
    }
}

impl UserData for LuaAnimationGraphLayer {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "AnimationGraphLayer");
        fields.add_field_method_get("ClassName", |_, _| Ok("AnimationGraphLayer"));
        fields.add_field_method_get("Name", |_, this| {
            Ok(this
                .state()
                .runtime()
                .layer_name(this.layer)
                .unwrap_or_default()
                .to_owned())
        });
        fields.add_field_method_get("Index", |_, this| Ok(this.layer + 1));
        fields.add_field_method_get("Weight", |_, this| {
            Ok(this.state().runtime().layer_weight(this.layer))
        });
        fields.add_field_method_set("Weight", |_, this, weight: f32| {
            this.state_mut()
                .runtime_mut()
                .set_layer_weight(this.layer, weight, 0.0);
            Ok(())
        });
        fields.add_field_method_get("State", |_, this| {
            Ok(this.state().runtime().state(this.layer).map(str::to_owned))
        });
        fields.add_field_method_get("Progress", |_, this| {
            Ok(this.state().runtime().progress(this.layer).unwrap_or(0.0))
        });
        fields.add_field_method_get("IsTransitioning", |_, this| {
            Ok(this.state().runtime().is_fading(this.layer))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("IsA", |_, _, wanted: String| {
            Ok(matches!(wanted.as_str(), "AnimationGraphLayer"))
        });
        methods.add_method(
            "AdjustWeight",
            |_, this, (weight, fade): (f32, Option<f32>)| {
                this.state_mut().runtime_mut().set_layer_weight(
                    this.layer,
                    weight,
                    fade_arg(fade, 0.1),
                );
                Ok(())
            },
        );
        methods.add_method(
            "CrossFade",
            |_, this, (state, fade): (String, Option<f32>)| {
                this.state_mut()
                    .runtime_mut()
                    .play(this.layer, &state, fade_arg(fade, 0.2))
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_method("Travel", |_, this, state: String| {
            this.state_mut()
                .runtime_mut()
                .travel(this.layer, &state)
                .map_err(mlua::Error::runtime)
        });
    }
}

impl crate::scripting::values::AstraOut for GraphId {
    type Out = LuaAnimationGraph;

    fn to_astra_out(self, _: &mlua::Lua, ctx: &Ctx) -> mlua::Result<LuaAnimationGraph> {
        Ok(LuaAnimationGraph::of(ctx, self))
    }
}

impl crate::scripting::values::AstraOut for Vec<GraphId> {
    type Out = mlua::Table;

    fn to_astra_out(self, lua: &mlua::Lua, ctx: &Ctx) -> mlua::Result<mlua::Table> {
        let table = lua.create_table_with_capacity(self.len(), 0)?;
        for id in self {
            table.push(LuaAnimationGraph::of(ctx, id))?;
        }
        Ok(table)
    }
}
