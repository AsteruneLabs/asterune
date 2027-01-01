#[cfg(feature = "astra")]
use std::collections::BTreeSet;

#[cfg(feature = "astra")]
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

#[cfg(feature = "astra")]
use crate::schedule::{Frame, Role, run_frame};

#[cfg(feature = "astra")]
use crate::scripting::HeadlessHost;
#[cfg(feature = "astra")]
use crate::{ScriptHost, World};

#[cfg(feature = "astra")]
mod distributed;

#[cfg(feature = "astra")]
pub use distributed::{DistributedTrace, EntityReplicaReport};

#[cfg(feature = "astra")]
use crate::WorldRef;
#[cfg(feature = "astra")]
use crate::world::SimulationAuthority;

pub use asterune_runtime::simulation_trace::*;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SimulationScenario {
    pub version: u32,
    pub name: String,
    pub duration_ticks: u32,
    #[serde(default = "default_sample_every")]
    pub sample_every: u32,
    #[serde(default = "default_repeat_tolerance")]
    pub repeat_tolerance: Option<f32>,
    pub tracked: Vec<String>,
    #[serde(default)]
    pub players: Vec<[f32; 3]>,
    #[serde(default)]
    pub join_ticks: Vec<u32>,
    pub setup_astra: String,
    #[serde(default)]
    pub expectations: Vec<TraceExpectation>,
}

fn default_sample_every() -> u32 {
    1
}

fn default_repeat_tolerance() -> Option<f32> {
    Some(1e-3)
}

#[cfg(feature = "astra")]
impl SimulationScenario {
    pub fn run(&self) -> Result<SimulationTrace> {
        if self.version != 1 {
            return Err(anyhow!(
                "unsupported simulation scenario version {}",
                self.version
            ));
        }
        if self.sample_every == 0 {
            return Err(anyhow!("simulation scenario sample_every must be non-zero"));
        }
        let tracked: BTreeSet<&str> = self.tracked.iter().map(String::as_str).collect();
        let (world, scripts) = self.build_world()?;

        let mut frames = vec![world.borrow().capture_trace_frame(0, &tracked)];
        let dt = 1.0 / TRACE_HZ as f32;
        for tick in 1..=self.duration_ticks {
            let mut frame =
                Frame::new(dt, Role::Solo).with_world_step(dt, SimulationAuthority::Standalone);
            run_frame(&mut HeadlessHost(&scripts), &mut frame);
            if tick % self.sample_every == 0 || tick == self.duration_ticks {
                frames.push(world.borrow().capture_trace_frame(tick, &tracked));
            }
        }
        Ok(SimulationTrace {
            version: 1,
            scene: self.name.clone(),
            hz: TRACE_HZ,
            frames,
        })
    }

    fn build_world(&self) -> Result<(WorldRef, ScriptHost)> {
        let tracked: BTreeSet<&str> = self.tracked.iter().map(String::as_str).collect();
        if tracked.len() != self.tracked.len() {
            return Err(anyhow!("simulation scenario has duplicate tracked names"));
        }

        let world = WorldRef::new(World::new());
        world.borrow_mut().add_floor();
        let scripts = ScriptHost::new(world.clone(), &self.name)?;
        scripts.run(&self.setup_astra, &format!("simulation/{}", self.name))?;
        let errors: Vec<String> = scripts
            .drain_logs()
            .into_iter()
            .filter(|log| log.level == crate::scripting::ScriptLogLevel::Error)
            .map(|log| log.message)
            .collect();
        if !errors.is_empty() {
            return Err(anyhow!("simulation {} setup failed: {errors:?}", self.name));
        }
        for (index, position) in self.players.iter().enumerate() {
            let mut world = world.borrow_mut();
            let player = index as i64 + 1;
            let name = format!("Player{player}");
            world.add_player(player, &name);
            if let Some(body) = world.add_body(&name, glam::Vec3::from_array(*position), false) {
                let _ = world.control(player, Some(body));
            }
        }

        let found: BTreeSet<String> = {
            let world = world.borrow();
            world
                .objects()
                .filter_map(|(id, _)| world.instances().get(id))
                .filter(|node| tracked.contains(node.name.as_str()))
                .map(|node| node.name.to_string())
                .collect()
        };
        let missing: Vec<&String> = self
            .tracked
            .iter()
            .filter(|name| !found.contains(*name))
            .collect();
        if !missing.is_empty() {
            return Err(anyhow!(
                "tracked parts were not created by Astra: {missing:?}"
            ));
        }
        Ok((world, scripts))
    }
}
