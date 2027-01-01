use std::sync::Arc;

use glam::{Quat, Vec3};

use super::Shot;
use crate::instance::InstanceId;
use crate::world::World;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraStage {
    Position,
    Aim,
    Extension,
}

impl CameraStage {
    pub fn name(self) -> &'static str {
        match self {
            CameraStage::Position => "Position",
            CameraStage::Aim => "Aim",
            CameraStage::Extension => "Extension",
        }
    }

    pub fn from_name(name: &str) -> Option<CameraStage> {
        match name {
            "Position" => Some(CameraStage::Position),
            "Aim" => Some(CameraStage::Aim),
            "Extension" => Some(CameraStage::Extension),
            _ => None,
        }
    }
}

pub struct RigContext<'a> {
    pub world: &'a World,
    pub rig: InstanceId,
    pub stage: CameraStage,
    pub dt: f32,
    pub time: f64,
}

pub trait CameraBehaviourLogic: Send + Sync + 'static {
    fn update(&mut self, rig: &RigContext<'_>, shot: &mut Shot);
}

pub(crate) struct NativeCameraBehaviour {
    pub(crate) name: Arc<str>,
    pub(crate) stage: CameraStage,
    pub(crate) logic: Box<dyn CameraBehaviourLogic>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Handed {
    rig: InstanceId,
    stage: CameraStage,
    position: Option<Vec3>,
    rotation: Option<Quat>,
    field_of_view: Option<f32>,
}

impl Handed {
    fn extend(&self, shot: &mut Shot) {
        if let Some(moved) = self.position {
            shot.position += moved;
        }
        if let Some(turned) = self.rotation {
            shot.rotation = (shot.rotation * turned).normalize();
        }
        if let Some(widened) = self.field_of_view {
            shot.field_of_view += widened;
        }
    }
}

#[derive(Default)]
pub(super) struct CustomPass {
    native: Option<Box<crate::native::NativeRuntime>>,
    handed: Vec<Handed>,
}

impl CustomPass {
    fn is_empty(&self) -> bool {
        self.native.is_none() && self.handed.is_empty()
    }
}

impl World {
    pub fn hand_camera_shot(
        &mut self,
        rig: InstanceId,
        stage: CameraStage,
        from: Shot,
        shot: Shot,
    ) {
        let finite = shot.position.is_finite()
            && shot.rotation.is_finite()
            && shot.field_of_view.is_finite();
        if !finite {
            return;
        }
        let base = self.camera_rig_builtin_shot(rig, stage).unwrap_or(from);
        let rotation = shot.rotation.normalize();
        let widened = match stage {
            CameraStage::Extension => {
                (shot.field_of_view != from.field_of_view).then_some(shot.field_of_view)
            }
            _ => (shot.field_of_view != base.field_of_view).then_some(shot.field_of_view),
        };
        let handed = match stage {
            CameraStage::Position => Handed {
                rig,
                stage,
                position: Some(shot.position),
                rotation: (rotation != base.rotation.normalize()).then_some(rotation),
                field_of_view: widened,
            },
            CameraStage::Aim => Handed {
                rig,
                stage,
                position: None,
                rotation: Some(rotation),
                field_of_view: widened,
            },
            CameraStage::Extension => Handed {
                rig,
                stage,
                position: Some(shot.position - from.position),
                rotation: Some((from.rotation.normalize().inverse() * rotation).normalize()),
                field_of_view: widened.map(|wide| wide - from.field_of_view),
            },
        };
        self.camera_brain.handed.push(handed);
    }

    pub fn camera_rig_shot(&self, rig: InstanceId) -> Option<Shot> {
        self.remembered(rig, |memory| memory.shot)
            .or_else(|| self.camera_rig_own_shot(rig))
    }

    pub fn camera_rig_stage_shot(&self, rig: InstanceId, stage: CameraStage) -> Option<Shot> {
        let extension = stage == CameraStage::Extension;
        let mut shot = self
            .remembered(rig, |memory| {
                if extension {
                    memory.extended
                } else {
                    memory.aimed
                }
            })
            .or_else(|| self.camera_rig_own_shot(rig))?;
        if extension {
            for handed in &self.camera_brain.handed {
                if handed.rig == rig && handed.stage == stage {
                    handed.extend(&mut shot);
                }
            }
        }
        Some(shot)
    }

    fn camera_rig_own_shot(&self, rig: InstanceId) -> Option<Shot> {
        let field_of_view = self.object(rig)?.camera_rig()?.field_of_view;
        let pose = self.world_pose(rig)?;
        Some(Shot {
            position: pose.position,
            rotation: pose.rotation,
            field_of_view,
        })
    }

    fn remembered(
        &self,
        rig: InstanceId,
        of: impl Fn(&super::RigMemory) -> Option<Shot>,
    ) -> Option<Shot> {
        let brain = &self.camera_brain;
        std::iter::once(&brain.view)
            .chain(brain.views.values())
            .find_map(|view| of(view.memory.get(&rig)?))
    }

    fn camera_rig_builtin_shot(&self, rig: InstanceId, stage: CameraStage) -> Option<Shot> {
        self.remembered(rig, |memory| match stage {
            CameraStage::Position => memory.staged_builtin,
            CameraStage::Aim => memory.aimed_builtin,
            CameraStage::Extension => None,
        })
    }

    pub(super) fn take_custom_pass(&mut self) -> CustomPass {
        let native = match &self.native {
            Some(native) if !native.camera_behaviours().is_empty() => self.native.take(),
            _ => None,
        };
        CustomPass {
            native,
            handed: std::mem::take(&mut self.camera_brain.handed),
        }
    }

    pub(super) fn return_custom_pass(&mut self, pass: CustomPass) {
        if pass.native.is_some() {
            self.native = pass.native;
        }
        self.camera_brain.handed = pass.handed;
    }

    pub(super) fn shape_custom(
        &self,
        pass: &mut CustomPass,
        rig: InstanceId,
        stage: CameraStage,
        dt: f32,
        shot: &mut Shot,
    ) -> Shot {
        if pass.is_empty() {
            return *shot;
        }
        if let Some(native) = pass.native.as_mut() {
            for behaviour in native.camera_behaviours_mut() {
                if behaviour.stage != stage || !self.has_component_named(rig, &behaviour.name) {
                    continue;
                }
                let context = RigContext {
                    world: self,
                    rig,
                    stage,
                    dt,
                    time: self.camera_brain.time,
                };
                let before = *shot;
                let logic = &mut behaviour.logic;
                let outcome = crate::native::guarded(|| {
                    logic.update(&context, shot);
                    Ok(())
                });
                let finite = shot.position.is_finite()
                    && shot.rotation.is_finite()
                    && shot.field_of_view.is_finite();
                if let Err(error) = outcome {
                    tracing::error!("camera behaviour {} failed: {error}", behaviour.name);
                    *shot = before;
                } else if !finite {
                    tracing::error!("camera behaviour {} gave a non-finite shot", behaviour.name);
                    *shot = before;
                } else {
                    shot.rotation = shot.rotation.normalize();
                }
            }
        }
        let found = *shot;
        for handed in pass
            .handed
            .iter()
            .filter(|handed| handed.rig == rig && handed.stage == stage)
        {
            match stage {
                CameraStage::Position | CameraStage::Aim => {
                    if let Some(position) = handed.position {
                        shot.position = position;
                    }
                    if let Some(rotation) = handed.rotation {
                        shot.rotation = rotation;
                    }
                    if let Some(field_of_view) = handed.field_of_view {
                        shot.field_of_view = field_of_view;
                    }
                }
                CameraStage::Extension => handed.extend(shot),
            }
        }
        found
    }
}
