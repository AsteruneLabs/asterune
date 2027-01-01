use std::sync::Arc;

use mlua::{IntoLua, Table, UserData, UserDataFields, UserDataMethods, Value};

use crate::instance::terrain::region::TerrainRegion;
use crate::scripting::context::Ctx;
use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::sequences::LuaNumberRange;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;
use crate::scripting::values::{AstraIn, AstraOut, AstraValue, LuaMaterial};
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world_api::{
    GenerateSettings, GroundMaterial, HeightRows, NumberRange, SculptOptions, TerrainCopy,
    TerrainLayer, TerrainLayers, TerrainMut, TerrainRef, TerrainRule, TerrainRules, TraceSettings,
    TracedWater,
};

#[derive(Clone)]
pub(crate) struct LuaTerrainRegion(pub(crate) Arc<TerrainRegion>);

impl mlua::FromLua for LuaTerrainRegion {
    fn from_lua(value: Value, _: &mlua::Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(data) => Ok(data.borrow::<LuaTerrainRegion>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "TerrainRegion".into(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaTerrainRegion {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "TerrainRegion");
        fields.add_field_method_get("Size", |_, this| Ok(LuaVec3(this.0.span())));
        fields.add_field_method_get("IsEmpty", |_, this| Ok(this.0.is_empty()));
        fields.add_field_method_get("ClassName", |_, _| Ok("TerrainRegion"));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Rotated", |lua, this, turns: i32| {
            lua.create_userdata(LuaTerrainRegion(Arc::new(this.0.rotated(turns))))
        });
        methods.add_method("Mirrored", |lua, this, axis: String| {
            let axis = match axis.as_str() {
                "X" | "x" => 0,
                "Y" | "y" => 1,
                "Z" | "z" => 2,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "TerrainRegion:Mirrored expects \"X\", \"Y\" or \"Z\", not {other:?}"
                    )));
                }
            };
            lua.create_userdata(LuaTerrainRegion(Arc::new(this.0.mirrored(axis))))
        });
        methods.add_meta_method(mlua::MetaMethod::ToString, |_, this, ()| {
            let size = this.0.span();
            Ok(format!("TerrainRegion({}×{}×{})", size.x, size.y, size.z))
        });
    }
}

pub(crate) fn add_terrain_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("Terrain", || {
        crate::world_api::terrain_extent!(astra_view, fields, TerrainRef<'_>, TerrainMut<'_>);
    });
}

pub(crate) fn add_terrain_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    for_class("Terrain", || {
        crate::world_api::terrain_queries!(
            astra_view_method,
            methods,
            TerrainRef<'_>,
            TerrainMut<'_>
        );
        crate::world_api::terrain_edits!(
            astra_view_method,
            methods,
            TerrainRef<'_>,
            TerrainMut<'_>
        );
        crate::world_api::terrain_materials!(
            astra_view_method,
            methods,
            TerrainRef<'_>,
            TerrainMut<'_>
        );
        crate::world_api::terrain_jobs!(astra_view_method, methods, TerrainRef<'_>, TerrainMut<'_>);
    });
}

fn option<T: mlua::FromLua>(table: &Table, key: &str, method: &str) -> mlua::Result<Option<T>> {
    match table.get::<Value>(key)? {
        Value::Nil => Ok(None),
        value => table.get::<T>(key).map(Some).map_err(|_| {
            mlua::Error::runtime(format!(
                "Terrain:{method}: option {key} cannot be a {}",
                value.type_name()
            ))
        }),
    }
}

fn option_material(table: &Table, key: &str, method: &str) -> mlua::Result<Option<GroundMaterial>> {
    Ok(option::<LuaGroundMaterial>(table, key, method)?.map(|material| material.0))
}

pub(crate) struct LuaGroundMaterial(GroundMaterial);

impl mlua::FromLua for LuaGroundMaterial {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        Ok(Self(match value {
            Value::String(name) => GroundMaterial::Layer(name.to_str()?.to_owned()),
            value => GroundMaterial::Material(LuaMaterial::from_lua(value, lua)?.0),
        }))
    }
}

impl AstraIn for GroundMaterial {
    type AstraIn = LuaGroundMaterial;

    fn from_astra_in(value: LuaGroundMaterial, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

impl AstraIn for Option<GroundMaterial> {
    type AstraIn = Option<LuaGroundMaterial>;

    fn from_astra_in(value: Option<LuaGroundMaterial>, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.map(|material| material.0))
    }
}

fn material_value(lua: &mlua::Lua, material: GroundMaterial) -> mlua::Result<Value> {
    match material {
        GroundMaterial::Material(material) => material.to_astra().into_lua(lua),
        GroundMaterial::Layer(name) => name.into_lua(lua),
    }
}

pub(crate) struct LuaTerrainLayer(TerrainLayer);

impl mlua::FromLua for LuaTerrainLayer {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let table = Table::from_lua(value, lua)?;
        let m = "SetLayer";
        Ok(Self(TerrainLayer {
            material: option::<LuaMaterial>(&table, "Material", m)?.map(|material| material.0),
            variant: option(&table, "Variant", m)?,
            color: option::<LuaColor>(&table, "Color", m)?
                .map(|color| crate::world_api::Color::from_array(color.0)),
            ruggedness: option(&table, "Ruggedness", m)?,
        }))
    }
}

impl AstraIn for TerrainLayer {
    type AstraIn = LuaTerrainLayer;

    fn from_astra_in(value: LuaTerrainLayer, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

impl AstraOut for TerrainLayers {
    type Out = Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<Table> {
        let layers = lua.create_table()?;
        for (name, layer) in self.0 {
            let row = lua.create_table()?;
            row.set("Material", layer.material.map(AstraValue::to_astra))?;
            row.set("Variant", layer.variant)?;
            row.set("Color", layer.color.map(|color| LuaColor(color.to_array())))?;
            row.set("Ruggedness", layer.ruggedness)?;
            layers.set(name, row)?;
        }
        Ok(layers)
    }
}

pub(crate) struct LuaTerrainRules(TerrainRules);

impl mlua::FromLua for LuaTerrainRules {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let m = "SetMaterialRules";
        let range = |table: &Table, key: &str| -> mlua::Result<_> {
            Ok(option::<LuaNumberRange>(table, key, m)?
                .map(|range| NumberRange::new(range.min, range.max)))
        };
        Table::from_lua(value, lua)?
            .sequence_values::<Table>()
            .map(|rule| {
                let rule = rule?;
                let over = option::<Vec<LuaGroundMaterial>>(&rule, "Over", m)?;
                Ok(TerrainRule {
                    material: option_material(&rule, "Material", m)?.ok_or_else(|| {
                        mlua::Error::runtime(format!("Terrain:{m}: a rule needs a Material"))
                    })?,
                    over: over
                        .unwrap_or_default()
                        .into_iter()
                        .map(|material| material.0)
                        .collect(),
                    slope: range(&rule, "Slope")?,
                    height: range(&rule, "Height")?,
                    flow: range(&rule, "Flow")?,
                    sediment: range(&rule, "Sediment")?,
                    softness: option(&rule, "Softness", m)?,
                    breakup: option(&rule, "Breakup", m)?,
                })
            })
            .collect::<mlua::Result<_>>()
            .map(|rules| Self(TerrainRules(rules)))
    }
}

impl AstraIn for TerrainRules {
    type AstraIn = LuaTerrainRules;

    fn from_astra_in(value: LuaTerrainRules, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

impl AstraOut for TerrainRules {
    type Out = Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<Table> {
        let rules = lua.create_table_with_capacity(self.0.len(), 0)?;
        for rule in self.0 {
            let row = lua.create_table()?;
            row.set("Material", material_value(lua, rule.material)?)?;
            if !rule.over.is_empty() {
                let over = lua.create_table()?;
                for material in rule.over {
                    over.push(material_value(lua, material)?)?;
                }
                row.set("Over", over)?;
            }
            for (key, range) in [
                ("Slope", rule.slope),
                ("Height", rule.height),
                ("Flow", rule.flow),
                ("Sediment", rule.sediment),
            ] {
                let range = range.map(|range| LuaNumberRange {
                    min: range.min,
                    max: range.max,
                });
                row.set(key, range)?;
            }
            row.set("Softness", rule.softness)?;
            row.set("Breakup", rule.breakup)?;
            rules.push(row)?;
        }
        Ok(rules)
    }
}

pub(crate) struct LuaSculptOptions(Option<SculptOptions>);

impl mlua::FromLua for LuaSculptOptions {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let Some(table) = Option::<Table>::from_lua(value, lua)? else {
            return Ok(Self(None));
        };
        let m = "Sculpt";
        Ok(Self(Some(SculptOptions {
            shape: option(&table, "Shape", m)?,
            rotation: option::<LuaTransform>(&table, "Rotation", m)?.map(|frame| {
                crate::world_api::Transform {
                    position: frame.position,
                    rotation: frame.rotation,
                }
            }),
            height: option(&table, "Height", m)?,
            strength: option(&table, "Strength", m)?,
            falloff: option(&table, "Falloff", m)?,
            material: option_material(&table, "Material", m)?,
            auto_material: option(&table, "AutoMaterial", m)?,
            plane_position: option::<LuaVec3>(&table, "PlanePosition", m)?.map(|point| point.0),
            plane_normal: option::<LuaVec3>(&table, "PlaneNormal", m)?.map(|normal| normal.0),
            flatten_mode: option(&table, "FlattenMode", m)?,
            from: option_material(&table, "From", m)?,
        })))
    }
}

impl AstraIn for Option<SculptOptions> {
    type AstraIn = LuaSculptOptions;

    fn from_astra_in(value: LuaSculptOptions, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

pub(crate) struct LuaGenerateSettings(Option<GenerateSettings>);

impl mlua::FromLua for LuaGenerateSettings {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let Some(table) = Option::<Table>::from_lua(value, lua)? else {
            return Ok(Self(None));
        };
        let m = "Generate";
        let biomes = match option::<Table>(&table, "Biomes", m)? {
            Some(list) => Some(
                list.sequence_values::<String>()
                    .collect::<mlua::Result<Vec<_>>>()?,
            ),
            None => None,
        };
        Ok(Self(Some(GenerateSettings {
            seed: option(&table, "Seed", m)?,
            biomes,
            biome_size: option(&table, "BiomeSize", m)?,
            amplitude: option(&table, "Amplitude", m)?,
            caves: option(&table, "Caves", m)?,
            erosion: option(&table, "Erosion", m)?,
            sea_level: option(&table, "SeaLevel", m)?,
        })))
    }
}

impl AstraIn for Option<GenerateSettings> {
    type AstraIn = LuaGenerateSettings;

    fn from_astra_in(value: LuaGenerateSettings, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

pub(crate) struct LuaTraceSettings(Option<TraceSettings>);

impl mlua::FromLua for LuaTraceSettings {
    fn from_lua(value: Value, lua: &mlua::Lua) -> mlua::Result<Self> {
        let Some(table) = Option::<Table>::from_lua(value, lua)? else {
            return Ok(Self(None));
        };
        let m = "TraceWater";
        Ok(Self(Some(TraceSettings {
            sea_level: option(&table, "SeaLevel", m)?,
            rivers: option(&table, "Rivers", m)?,
            least_land: option(&table, "LeastLand", m)?,
        })))
    }
}

impl AstraIn for Option<TraceSettings> {
    type AstraIn = LuaTraceSettings;

    fn from_astra_in(value: LuaTraceSettings, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

impl AstraOut for TracedWater {
    type Out = Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<Table> {
        let rivers = lua.create_table_with_capacity(self.0.rivers.len(), 0)?;
        for river in self.0.rivers {
            let row = lua.create_table()?;
            let points: Vec<LuaVec3> = river.points.into_iter().map(LuaVec3).collect();
            row.set("Points", points)?;
            row.set("Widths", river.widths)?;
            rivers.push(row)?;
        }
        let lakes = lua.create_table_with_capacity(self.0.lakes.len(), 0)?;
        for lake in self.0.lakes {
            let row = lua.create_table()?;
            row.set("Position", LuaVec3(lake.surface))?;
            row.set("Depth", lake.depth)?;
            row.set("Area", lake.area)?;
            row.set("Reach", lake.reach)?;
            lakes.push(row)?;
        }
        let found = lua.create_table()?;
        found.set("Rivers", rivers)?;
        found.set("Lakes", lakes)?;
        Ok(found)
    }
}

pub(crate) struct LuaHeightRows(HeightRows);

impl mlua::FromLua for LuaHeightRows {
    fn from_lua(value: Value, _: &mlua::Lua) -> mlua::Result<Self> {
        let Value::Table(rows) = value else {
            return Err(mlua::Error::runtime("heights are a table of rows"));
        };
        rows.sequence_values::<Table>()
            .map(|row| row?.sequence_values::<f32>().collect())
            .collect::<mlua::Result<_>>()
            .map(|rows| Self(HeightRows(rows)))
    }
}

impl AstraIn for HeightRows {
    type AstraIn = LuaHeightRows;

    fn from_astra_in(value: LuaHeightRows, _: &Ctx) -> mlua::Result<Self> {
        Ok(value.0)
    }
}

impl AstraOut for HeightRows {
    type Out = Table;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<Table> {
        let rows = lua.create_table_with_capacity(self.0.len(), 0)?;
        for row in self.0 {
            rows.push(lua.create_sequence_from(row)?)?;
        }
        Ok(rows)
    }
}

impl AstraIn for TerrainCopy {
    type AstraIn = LuaTerrainRegion;

    fn from_astra_in(value: LuaTerrainRegion, _: &Ctx) -> mlua::Result<Self> {
        Ok(TerrainCopy(value.0))
    }
}

impl AstraOut for TerrainCopy {
    type Out = mlua::AnyUserData;

    fn to_astra_out(self, lua: &mlua::Lua, _: &Ctx) -> mlua::Result<mlua::AnyUserData> {
        lua.create_userdata(LuaTerrainRegion(self.0))
    }
}

impl AstraOut for crate::world::terrain_jobs::TerrainJobHandle {
    type Out = crate::scripting::bindings::terrain_jobs::LuaTerrainJob;

    fn to_astra_out(
        self,
        _: &mlua::Lua,
        ctx: &Ctx,
    ) -> mlua::Result<crate::scripting::bindings::terrain_jobs::LuaTerrainJob> {
        Ok(crate::scripting::bindings::terrain_jobs::held_handle(
            ctx, self,
        ))
    }
}
