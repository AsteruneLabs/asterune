#![cfg_attr(not(feature = "render-shadows"), allow(dead_code))]

#[cfg(feature = "render-shadows")]
mod context;
#[cfg(feature = "render-shadows")]
mod job;
#[cfg(not(feature = "render-shadows"))]
#[path = "bake/job_absent.rs"]
mod job;

use std::sync::Arc;

use asterune_runtime::baked_lighting::{BakeOwner, BakeQuality, ProbeGridOrCube};
use asterune_runtime::instance::object::ComponentKind;
use asterune_runtime::world::World;
use glam::Vec3;

#[cfg(feature = "render-shadows")]
pub(crate) use self::context::BakeKit;
pub(crate) use self::job::BakeJob;
#[cfg(not(feature = "render-shadows"))]
pub(crate) use self::job::BakeKit;
use super::ProbeVolumeDescription;
use crate::render::effects::LocalLight;
use crate::render::lighting::light_probes::ReflectionProbeDescription;
use crate::render::lighting::light_tree::MAX_LOCAL_LIGHTS;
use crate::render::lighting::local_lights::{
    LightView, collect_local_lights, scenario_light_reaches, scenario_lights,
};
use crate::render::lighting::scenarios::bake_weights;

#[derive(Clone, Debug)]
pub enum BakeTargetKind {
    Volume(ProbeVolumeDescription),
    Reflection(ReflectionProbeDescription),
}

#[derive(Clone, Debug)]
pub struct BakeTarget {
    pub kind: BakeTargetKind,
    pub lights: Vec<(LocalLight, f32)>,
    pub inputs: u64,
    pub scenario: Option<String>,
    pub scenario_lights: Vec<(Vec3, f32)>,
}

impl BakeTarget {
    pub fn owner(&self) -> BakeOwner {
        match &self.kind {
            BakeTargetKind::Volume(volume) => (volume.id, ComponentKind::LightProbeVolume),
            BakeTargetKind::Reflection(probe) => (probe.id, ComponentKind::ReflectionProbe),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BakeRequest {
    pub targets: Vec<BakeTarget>,
    pub quality: BakeQuality,
}

#[derive(Clone, Debug)]
pub struct BakeOutput {
    pub id: u64,
    pub bake: Arc<ProbeGridOrCube>,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum BakeOutcome {
    Finished(Vec<BakeOutput>),
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeProgress {
    pub fraction: f32,
    pub target: usize,
    pub targets: usize,
    pub stage: BakeStage,
    pub scenario: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakeStage {
    Preparing,
    Placing,
    Bouncing(u8),
    Reflecting,
    Saving,
}

impl BakeStage {
    pub fn describe(self) -> String {
        match self {
            Self::Preparing => "Preparing".to_owned(),
            Self::Placing => "Placing probes".to_owned(),
            Self::Bouncing(bounce) => format!("Bounce {bounce}"),
            Self::Reflecting => "Capturing reflections".to_owned(),
            Self::Saving => "Saving".to_owned(),
        }
    }
}

pub fn bake_request(
    world: &World,
    only: Option<&[BakeOwner]>,
    quality: BakeQuality,
) -> BakeRequest {
    let wanted = |owner: BakeOwner| only.is_none_or(|only| only.contains(&owner));
    let realistic = world.lighting.is_realistic();
    let scenarios = world.lighting_scenarios();
    let mut names: Vec<&str> = scenarios
        .iter()
        .map(|scenario| scenario.name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let lights_around = |center: Vec3, scenario: Option<&str>| {
        collect_local_lights(
            world,
            realistic,
            LightView {
                eye: center,
                forward: Vec3::NEG_Z,
            },
            MAX_LOCAL_LIGHTS,
            &bake_weights(&scenarios, scenario),
            |_, _| None,
        )
    };
    let scenario_lights: Vec<(&str, Vec<(Vec3, f32)>)> = names
        .iter()
        .map(|name| (*name, scenario_lights(world, name)))
        .collect();
    let passes = |kind: BakeTargetKind, inputs: u64, center: Vec3, radius: f32| {
        let mut passes = vec![BakeTarget {
            lights: lights_around(center, None),
            inputs,
            scenario: None,
            scenario_lights: Vec::new(),
            kind: kind.clone(),
        }];
        for (name, lights) in &scenario_lights {
            if scenario_light_reaches(lights, center, radius) {
                passes.push(BakeTarget {
                    lights: lights_around(center, Some(name)),
                    inputs,
                    scenario: Some((*name).to_owned()),
                    scenario_lights: lights.clone(),
                    kind: kind.clone(),
                });
            }
        }
        passes
    };
    let mut targets = Vec::new();
    let mut volumes = super::light_probe_volumes(world);
    volumes.sort_by(|a, b| super::volume_order(b, a));
    for volume in volumes {
        if !wanted((volume.id, ComponentKind::LightProbeVolume)) {
            continue;
        }
        let inputs = volume.inputs(world, quality.to_wire());
        let (center, radius) = (volume.position, volume_reach(volume.size));
        targets.extend(passes(
            BakeTargetKind::Volume(volume),
            inputs,
            center,
            radius,
        ));
    }
    for probe in crate::render::lighting::light_probes::reflection_probes(world) {
        if !wanted((probe.id, ComponentKind::ReflectionProbe))
            || (only.is_none() && probe.update_mode != 0)
        {
            continue;
        }
        let inputs = probe.inputs(world, quality.to_wire());
        let (center, radius) = (probe.position, reflection_reach(probe.size));
        targets.extend(passes(
            BakeTargetKind::Reflection(probe),
            inputs,
            center,
            radius,
        ));
    }
    BakeRequest { targets, quality }
}

fn volume_reach(size: Vec3) -> f32 {
    (size * 0.5).length() + 16.0
}

fn reflection_reach(size: Vec3) -> f32 {
    (size * 0.5).length() + 32.0
}
