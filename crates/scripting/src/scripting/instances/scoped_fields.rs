use mlua::{FromLua, IntoLua, Lua, UserDataFields};

use crate::instance::ClassId;
use crate::reflection::ReflectionRegistry;
use crate::scripting::access::not_a_member;
use crate::scripting::instances::tree::{LuaTreeInstance, instance_value};

pub(super) struct ClassScopedFields<'a, F>(pub(super) &'a mut F);

fn owns(reflection: &ReflectionRegistry, class: ClassId, name: &str) -> Option<bool> {
    let reflected = || reflection.member(class.name(), name).is_some();
    Some(match name {
        "CellPadding" | "CellSize" | "CurrentPage" | "FillDirection" | "MaxSize"
        | "MaxTextSize" | "MinSize" | "MinTextSize" | "Padding" | "Scale" | "Angle" | "Height"
        | "Width" | "TwoSided" | "Active" | "Adornee" | "AlwaysOnTop" | "CanvasSize"
        | "ExtentsOffset" | "Size" | "SizeOffset" | "ViewOffset" | "PlayerToHideFrom"
        | "SizingMode" | "PixelsPerMeter" | "BaseTextureId" | "Bevel" | "BodyPart" | "Bulge"
        | "LODX" | "LODY" | "MeshId" | "MeshType" | "OverlayTextureId" | "Roundness"
        | "SlicePrefix" | "VertexColor" | "Attachment0" | "Attachment1" | "Object0" | "Object1"
        | "PrimaryPart" | "SoundGroup" | "ParallaxDepth" | "TilingBreak" => reflected(),
        "AbsolutePosition" | "AbsoluteRotation" | "AbsoluteSize" => {
            reflected() || class.is_a("GuiBase2d")
        }
        "Face" => reflected(),
        "Value" => reflected(),
        "Placeholder" | "PlaceholderColor" => class == ClassId::TextBox,
        "From" | "To" | "Character" | "Part" | "Point" | "TargetSurface" => false,
        _ => return None,
    })
}

fn foreign_class(this: &LuaTreeInstance, name: &str) -> Option<ClassId> {
    let world = this.ctx.world.borrow();
    let class = world.node(this.id)?.class;
    (owns(world.data_model.reflection, class, name) == Some(false)).then_some(class)
}

impl<F: UserDataFields<LuaTreeInstance>> UserDataFields<LuaTreeInstance>
    for ClassScopedFields<'_, F>
{
    fn add_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_field(name, value);
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        #[cfg(debug_assertions)]
        {
            add_scoped_field_get(self.0, name.to_string(), Box::new(method));
        }
        #[cfg(not(debug_assertions))]
        {
            let name = name.to_string();
            let key = name.clone();
            self.0.add_field_method_get(name, move |lua, this| {
                let child = {
                    let world = this.ctx.world.borrow();
                    let node = world
                        .node(this.id)
                        .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
                    let is_member = world
                        .data_model
                        .reflection
                        .member(node.class.name(), &key)
                        .is_some();
                    if is_member {
                        None
                    } else {
                        world.instances().find_first_child(this.id, &key, false)
                    }
                };
                match child {
                    Some(child) => instance_value(lua, &this.ctx, child),
                    None => match foreign_class(this, &key) {
                        Some(class) => Err(not_a_member(&key, class.name())),
                        None => method(lua, this)?.into_lua(lua),
                    },
                }
            });
        }
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        #[cfg(debug_assertions)]
        {
            add_scoped_field_set(self.0, name.to_string(), Box::new(method));
        }
        #[cfg(not(debug_assertions))]
        {
            let mut method = method;
            let name = name.to_string();
            let key = name.clone();
            self.0.add_field_method_set(name, move |lua, this, value| {
                match foreign_class(this, &key) {
                    Some(class) => Err(not_a_member(&key, class.name())),
                    None => method(lua, this, value),
                }
            });
        }
    }
    fn add_field_function_get<M, R>(&mut self, name: impl ToString, function: M)
    where
        M: Fn(&Lua, mlua::AnyUserData) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        self.0.add_field_function_get(name, function);
    }
    fn add_field_function_set<M, A>(&mut self, name: impl ToString, function: M)
    where
        M: FnMut(&Lua, mlua::AnyUserData, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        self.0.add_field_function_set(name, function);
    }
    fn add_meta_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_meta_field(name, value);
    }
    fn add_meta_field_with<M, R>(&mut self, name: impl ToString, f: M)
    where
        M: FnOnce(&Lua) -> mlua::Result<R> + 'static,
        R: IntoLua,
    {
        self.0.add_meta_field_with(name, f);
    }
}

#[cfg(debug_assertions)]
fn add_scoped_field_get<F: UserDataFields<LuaTreeInstance>, R: IntoLua + 'static>(
    inner: &mut F,
    name: String,
    method: Box<dyn Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + Send + 'static>,
) {
    let key = name.clone();
    inner.add_field_method_get(name, move |lua, this| {
        let child = {
            let world = this.ctx.world.borrow();
            let node = world
                .node(this.id)
                .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
            let is_member = world
                .data_model
                .reflection
                .member(node.class.name(), &key)
                .is_some();
            if is_member {
                None
            } else {
                world.instances().find_first_child(this.id, &key, false)
            }
        };
        match child {
            Some(child) => instance_value(lua, &this.ctx, child),
            None => match foreign_class(this, &key) {
                Some(class) => Err(not_a_member(&key, class.name())),
                None => method(lua, this)?.into_lua(lua),
            },
        }
    });
}

#[cfg(debug_assertions)]
fn add_scoped_field_set<F: UserDataFields<LuaTreeInstance>, A: FromLua + 'static>(
    inner: &mut F,
    name: String,
    mut method: Box<dyn FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + Send + 'static>,
) {
    let key = name.clone();
    inner.add_field_method_set(name, move |lua, this, value| {
        match foreign_class(this, &key) {
            Some(class) => Err(not_a_member(&key, class.name())),
            None => method(lua, this, value),
        }
    });
}
