use anyhow::{Result, anyhow};
use asterune_game_core::instance::InstanceId;
use asterune_game_core::instance::object::ComponentKind;
use asterune_geometry::Curve;

use super::Document;
use crate::text::Policy;

impl<P: Policy> Document<P> {
    pub fn curve(&self, id: InstanceId) -> Option<Curve> {
        Some(self.arena().object(id)?.curve()?.shape().clone())
    }

    pub fn edit_curve<T>(
        &mut self,
        id: InstanceId,
        label: impl Into<String>,
        edit: impl FnOnce(&mut Curve) -> Result<T>,
    ) -> Result<T> {
        let mut shape = self.curve(id).ok_or_else(|| anyhow!("{id} has no Curve"))?;
        let result = edit(&mut shape)?;
        let (label, key) = match &self.transform_gesture {
            Some((key, label)) => (label.clone(), Some(key.clone())),
            None => (label.into(), None),
        };
        self.edit_internal(label, key, move |arena| {
            arena
                .edit_builtin(id, ComponentKind::Curve, |object| {
                    if let Some(curve) = object.curve_mut() {
                        curve.set_shape(shape);
                    }
                })
                .ok_or_else(|| anyhow!("{id} has no Curve"))
        })?;
        Ok(result)
    }
}

impl<P: Policy> Document<P> {
    pub fn sweep_curve(&mut self, id: InstanceId, profile: &str) -> Result<InstanceId> {
        use asterune_game_core::instance::object::{BuiltinComponent, CurveMesh, Recipe};
        let index = CurveMesh::PROFILES
            .iter()
            .position(|name| *name == profile)
            .ok_or_else(|| anyhow!("no sweep profile {profile:?}"))?;
        if self.curve(id).is_none() {
            return Err(anyhow!("{id} has no Curve"));
        }
        self.edit(format!("Sweep {profile} along curve"), move |arena| {
            let recipe = Recipe::Block;
            let mut object = recipe.object();
            object.body = None;
            let made = arena.allocate(
                recipe.class(),
                profile,
                asterune_game_core::instance::InstanceComponent::Object(object),
            );
            arena
                .set_parent(made, Some(id))
                .map_err(|error| anyhow!("{error:?}"))?;
            arena
                .add_builtin(
                    made,
                    BuiltinComponent::CurveMesh(CurveMesh::of(index as u8)),
                )
                .map_err(|error| anyhow!("{error:?}"))?;
            asterune_game_core::instance::object::curve_mesh::rebuild(arena, made)
                .map_err(|problem| anyhow!(problem))?;
            Ok(made)
        })
    }
}

impl<P: Policy> Document<P> {
    pub fn scatter_along_curve(
        &mut self,
        id: InstanceId,
        template: InstanceId,
        spacing: f32,
    ) -> Result<InstanceId> {
        use asterune_game_core::instance::object::{
            BuiltinComponent, CurveScatter, Recipe, curve_scatter,
        };
        if self.curve(id).is_none() {
            return Err(anyhow!("{id} has no Curve"));
        }
        if template == id || self.arena().object(template).is_none() {
            return Err(anyhow!(
                "Select a different Object to scatter along the curve"
            ));
        }
        let name = format!(
            "{} along curve",
            self.arena()
                .get(template)
                .map_or("Copies", |node| node.name.as_str())
        );
        self.edit(format!("Scatter {name}"), move |arena| {
            let recipe = Recipe::Empty;
            let made = arena.allocate(recipe.class(), name, recipe.component());
            arena
                .set_parent(made, Some(id))
                .map_err(|error| anyhow!("{error:?}"))?;
            let scatter = CurveScatter {
                template: Some(template),
                spacing: spacing.max(0.1),
                ..CurveScatter::default()
            };
            arena
                .add_builtin(made, BuiltinComponent::CurveScatter(scatter))
                .map_err(|error| anyhow!("{error:?}"))?;
            curve_scatter::rebuild(arena, made).map_err(|problem| anyhow!(problem))?;
            Ok(made)
        })
    }
}

impl<P: Policy> Document<P> {
    pub fn terrain_along_curve(
        &mut self,
        id: InstanceId,
        mode: u8,
        width: f32,
        depth: f32,
        material: u8,
    ) -> Result<InstanceId> {
        use asterune_game_core::instance::object::{BuiltinComponent, CurveTerrain, Recipe};
        if self.curve(id).is_none() {
            return Err(anyhow!("{id} has no Curve"));
        }
        if self.terrain().is_none() {
            return Err(anyhow!("Add Terrain to the scene first"));
        }
        let name = CurveTerrain::MODES
            .get(usize::from(mode))
            .ok_or_else(|| anyhow!("no terrain mode {mode}"))?;
        let label = format!("{name} terrain along curve");
        let made = self.edit(&label, move |arena| {
            let empty = Recipe::Empty;
            let shaper = arena.allocate(empty.class(), format!("{name}Terrain"), empty.component());
            arena
                .set_parent(shaper, Some(id))
                .map_err(|error| anyhow!("{error:?}"))?;
            let settings = CurveTerrain {
                mode,
                width: width.max(1.0),
                depth: depth.max(0.1),
                material,
                ..CurveTerrain::default()
            };
            arena
                .add_builtin(shaper, BuiltinComponent::CurveTerrain(settings))
                .map_err(|error| anyhow!("{error:?}"))?;
            Ok(shaper)
        })?;
        Ok(made)
    }

    pub fn water_along_curve(
        &mut self,
        id: InstanceId,
        width: f32,
        depth: f32,
    ) -> Result<InstanceId> {
        use asterune_game_core::instance::object::{BuiltinComponent, Recipe, Water, WaterForm};
        if self.curve(id).is_none() {
            return Err(anyhow!("{id} has no Curve"));
        }
        let river = Water {
            form: WaterForm::River,
            width: width.max(0.5),
            depth: depth.max(0.0),
            ..Water::default()
        };
        self.edit("Water along curve", move |arena| {
            let empty = Recipe::Empty;
            let made = arena.allocate(empty.class(), "River", empty.component());
            arena
                .set_parent(made, Some(id))
                .map_err(|error| anyhow!("{error:?}"))?;
            arena
                .add_builtin(made, BuiltinComponent::Water(river))
                .map_err(|error| anyhow!("{error:?}"))?;
            Ok(made)
        })
    }
}

impl<P: Policy> Document<P> {
    pub fn curve_through(&mut self, name: &str, points: &[glam::Vec3]) -> Result<InstanceId> {
        use asterune_game_core::instance::ClassId;
        use asterune_game_core::instance::object::{Curve, Recipe};
        if points.len() < 2 {
            return Err(anyhow!("curve requires at least two points"));
        }
        const KEPT: usize = 64;
        let last = points.len() - 1;
        let mut kept: Vec<glam::Vec3> = if points.len() <= KEPT {
            points.to_vec()
        } else {
            (0..KEPT).map(|i| points[i * last / (KEPT - 1)]).collect()
        };
        kept.dedup_by(|a, b| a.distance(*b) < 1e-4);
        if kept.len() < 2 {
            return Err(anyhow!("curve path has zero length"));
        }
        let root = self.root();
        let name = name.to_owned();
        self.edit(format!("Curve through {name}"), move |arena| {
            let world = arena
                .children(root)
                .into_iter()
                .find(|child| {
                    arena
                        .get(*child)
                        .is_some_and(|node| node.class == ClassId::World)
                })
                .ok_or_else(|| anyhow!("no World"))?;
            let recipe = Recipe::Curve;
            let made = arena.allocate(recipe.class(), name, recipe.component());
            arena
                .set_parent(made, Some(world))
                .map_err(|error| anyhow!("{error:?}"))?;
            let shape = Curve::through(kept).shape().clone();
            arena
                .edit_builtin(made, ComponentKind::Curve, |object| {
                    if let Some(curve) = object.curve_mut() {
                        curve.set_shape(shape);
                    }
                })
                .ok_or_else(|| anyhow!("the new curve has no Curve"))?;
            Ok(made)
        })
    }
}
