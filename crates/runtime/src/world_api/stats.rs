use super::WorldError;
use super::component_view::component_view;
use crate::instance::{ClassId, InstanceId, StatsItemComponent};
use crate::world::World;

component_view!(
    StatsItemRef,
    StatsItemMut,
    StatsItemComponent,
    "StatsItem",
    stats_item,
    stats_item_mut
);

impl StatsItemRef<'_> {
    pub fn value(&self) -> f64 {
        self.component.value
    }
    pub fn string_value(&self) -> String {
        self.component.string_value.clone()
    }
}

#[asterune_macros::api(class = "StatsItem", family = "stats_item.value", read = StatsItemRef)]
impl StatsItemMut<'_> {
    /// Its value as a number; setting it sets the text too.
    #[api(
        property = "Value", get = value, replicate, changed,
        reflect = property("Value", Variant::Float(0.0))
    )]
    pub fn set_value(&mut self, value: f64) -> Result<(), WorldError> {
        self.set("Value", value, |item| &mut item.value)?;
        self.set("StringValue", value.to_string(), |item| {
            &mut item.string_value
        })
    }

    /// Its value as text.
    #[api(
        property = "StringValue", get = string_value, replicate, changed,
        reflect = property("StringValue", Variant::String("0".into()))
    )]
    pub fn set_string_value(&mut self, value: String) -> Result<(), WorldError> {
        self.set("StringValue", value, |item| &mut item.string_value)
    }
}

#[asterune_macros::api(class = "StatsItem", family = "stats_item.queries", read = StatsItemRef)]
impl StatsItemRef<'_> {
    /// Its value as a number.
    #[api(
        method = "GetValue", returns = "number", parallel = "SerialOnly",
        reflect = method("GetValue")
    )]
    pub fn get_value(&self) -> Result<f64, WorldError> {
        Ok(self.value())
    }

    /// Its value as text.
    #[api(
        method = "GetValueString", returns = "string", parallel = "SerialOnly",
        reflect = method("GetValueString")
    )]
    pub fn get_value_string(&self) -> Result<String, WorldError> {
        Ok(self.string_value())
    }
}

#[derive(Clone, Copy)]
pub struct StatsRef<'w> {
    world: &'w World,
}

impl<'w> StatsRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
        match world.node(id) {
            Some(node) if node.class == ClassId::Stats => Ok(Self { world }),
            _ => Err(super::component_view::wrong(world, id, "Stats")),
        }
    }
}

pub struct StatsMut<'w> {
    world: &'w mut World,
}

impl<'w> StatsMut<'w> {
    #[doc(hidden)]
    pub fn unchecked(world: &'w mut World, _id: InstanceId) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "Stats", family = "stats.memory", read = StatsRef)]
impl StatsRef<'_> {
    /// The script VM's heap, in MiB (0 with no VM).
    #[api(
        method = "GetMemoryUsageMb", returns = "number", parallel = "SerialOnly",
        reflect = method("GetMemoryUsageMb")
    )]
    pub fn get_memory_usage_mb(&self) -> Result<f64, WorldError> {
        Ok(self.world.memory_usage_mb(false))
    }

    /// The whole process's memory, in MiB.
    #[api(
        method = "GetTotalMemoryUsageMb", returns = "number", parallel = "SerialOnly",
        reflect = method("GetTotalMemoryUsageMb")
    )]
    pub fn get_total_memory_usage_mb(&self) -> Result<f64, WorldError> {
        Ok(self.world.memory_usage_mb(true))
    }
}

#[asterune_macros::api(class = "Stats", family = "stats.reports", read = StatsRef)]
impl StatsMut<'_> {
    /// Sends `data` (a JSON object, at most 64 KiB) under `category`, for
    /// `percentage` of sessions (100 when none), at most once every ten
    /// seconds per category.
    #[api(
        method = "Report", args = "category, data, percentage",
        arg_types = "string, { [string]: any }?, number?", parallel = "SerialOnly",
        reflect = method("Report")
    )]
    pub fn report(
        &mut self,
        category: String,
        data: Option<serde_json::Value>,
        percentage: Option<i64>,
    ) -> Result<(), WorldError> {
        let data = data.unwrap_or_else(|| serde_json::Value::Object(Default::default()));
        if !data.is_object() {
            return Err(WorldError::Refused {
                operation: "Report",
                reason: "data must be a table".into(),
            });
        }
        self.world
            .report_stats(&category, data, percentage.unwrap_or(100))
            .map(drop)
            .map_err(|reason| WorldError::Refused {
                operation: "Report",
                reason,
            })
    }
}

impl<'w> super::WorldRead<'w> {
    pub fn stats(&self) -> StatsRef<'w> {
        StatsRef { world: self.world }
    }
}

impl super::WorldEdit<'_> {
    pub fn stats_mut(&mut self) -> StatsMut<'_> {
        StatsMut { world: self.world }
    }
}
