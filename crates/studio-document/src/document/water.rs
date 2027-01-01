use anyhow::{Result, anyhow};
use asterune_game_core::instance::object::{
    ComponentKind, Curve, Pose, Recipe, TerrainStamp, Water, WaterForm,
};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use asterune_game_core::reflection::Variant;
use asterune_game_core::terrain::generate::{Traced, TracedLake, TracedRiver};
use asterune_geometry::{CurveKind, CurvePoint};
use glam::{Vec2, Vec3, Vec3Swizzles};

use super::Document;
use crate::text::Policy;

pub const LAID: &str = "LaidWater";

fn made(
    arena: &mut InstanceArena,
    recipe: Recipe,
    name: &str,
    under: InstanceId,
) -> Result<InstanceId> {
    let id = arena.allocate(recipe.class(), name.to_owned(), recipe.component());
    arena
        .set_parent(id, Some(under))
        .map_err(|error| anyhow!("{error:?}"))?;
    Ok(id)
}

fn put(arena: &mut InstanceArena, id: InstanceId, at: Vec3) {
    arena.set_world_frame(id, Pose::at(at));
}

fn river(
    arena: &mut InstanceArena,
    under: InstanceId,
    name: &str,
    course: &TracedRiver,
) -> Result<InstanceId> {
    let Some(source) = course.points.first().copied() else {
        return Err(anyhow!("river requires at least two points"));
    };
    let widest = course.widths.iter().copied().fold(0.5, f32::max);
    let id = made(arena, Recipe::River, name, under)?;
    put(arena, id, source);
    let points = course.points.iter().zip(&course.widths);
    let shape = asterune_geometry::Curve::new(
        CurveKind::CatmullRom,
        false,
        points
            .map(|(point, width)| CurvePoint {
                scale: width / widest,
                ..CurvePoint::at(*point - source)
            })
            .collect(),
    );
    arena
        .edit_builtin(id, ComponentKind::Curve, |object| {
            if let Some(curve) = object.curve_mut() {
                *curve = Curve::of(shape);
            }
        })
        .ok_or_else(|| anyhow!("the new river has no Curve"))?;
    edit(arena, id, |water| water.width = widest)?;
    Ok(id)
}

fn lake(
    arena: &mut InstanceArena,
    under: InstanceId,
    name: &str,
    lake: &TracedLake,
) -> Result<InstanceId> {
    let id = made(arena, Recipe::Lake, name, under)?;
    put(arena, id, lake.surface);
    let reach = lake.reach * 1.25 + 8.0;
    edit(arena, id, |water| water.reach = reach)?;
    Ok(id)
}

fn edit(arena: &mut InstanceArena, id: InstanceId, change: impl FnOnce(&mut Water)) -> Result<()> {
    arena
        .edit_builtin(id, ComponentKind::Water, |object| {
            if let Some(water) = object.water_mut() {
                change(water);
            }
        })
        .ok_or_else(|| anyhow!("{id} has no Water"))
}

impl<P: Policy> Document<P> {
    pub fn sea(&self) -> Option<(InstanceId, f32)> {
        let arena = self.arena();
        arena.iter().find_map(|node| {
            let water = arena.object(node.id)?.water()?;
            (water.form == WaterForm::Sea && water.enabled)
                .then(|| Some((node.id, arena.world_pose(node.id)?.position.y)))?
        })
    }

    pub fn add_river(&mut self, course: &TracedRiver) -> Result<InstanceId> {
        if course.points.len() < 2 || course.points.len() != course.widths.len() {
            return Err(anyhow!("river requires at least two points"));
        }
        if course.points.len() > Curve::MAX_POINTS {
            return Err(anyhow!("river cannot exceed {} points", Curve::MAX_POINTS));
        }
        let world = self.world_id()?;
        self.edit("Add river", |arena| river(arena, world, "River", course))
    }

    pub fn add_lake(&mut self, found: &TracedLake) -> Result<InstanceId> {
        let arena = self.arena();
        let held = arena.iter().find_map(|node| {
            let water = arena.object(node.id)?.water()?;
            let at = arena.world_pose(node.id)?.position;
            let inside = at.xz().distance(found.surface.xz()) < found.reach
                && (at.y - found.surface.y).abs() < found.depth.max(1.0);
            (water.form == WaterForm::Lake && water.enabled && inside).then_some((node.id, at))
        });
        if let Some((id, at)) = held {
            if (at.y - found.surface.y).abs() > 0.01 {
                let brim = at.with_y(found.surface.y);
                self.edit("Fill lake", |arena| {
                    put(arena, id, brim);
                    Ok(())
                })?;
            }
            return Ok(id);
        }
        let world = self.world_id()?;
        self.edit("Add lake", |arena| lake(arena, world, "Lake", found))
    }

    pub fn add_stamp(&mut self, name: &str, at: Vec3, stamp: TerrainStamp) -> Result<InstanceId> {
        let world = self.world_id()?;
        self.edit("Add terrain stamp", |arena| {
            let id = made(arena, Recipe::TerrainStamp, name, world)?;
            put(arena, id, at);
            arena
                .edit_builtin(id, ComponentKind::TerrainStamp, |object| {
                    if let Some(held) = object.terrain_stamp_mut() {
                        let kept = held.stamp;
                        *held = TerrainStamp {
                            stamp: kept,
                            ..stamp
                        };
                    }
                })
                .ok_or_else(|| anyhow!("{id} has no TerrainStamp"))?;
            Ok(id)
        })
    }

    pub fn add_sea(&mut self, level: f32) -> Result<InstanceId> {
        let world = self.world_id()?;
        self.edit("Add sea", |arena| sea(arena, world, level))
    }

    pub fn lay_water(
        &mut self,
        traced: &Traced,
        (min, max): (Vec2, Vec2),
        level: Option<f32>,
    ) -> Result<Option<InstanceId>> {
        let level = level.filter(|_| self.sea().is_none());
        let arena = self.arena();
        let mut laid = Vec::new();
        for group in arena
            .iter()
            .filter(|node| node.attributes.contains_key(LAID))
        {
            let held = arena.children(group.id);
            let here = |id: &InstanceId| {
                arena.world_pose(*id).is_some_and(|pose| {
                    let at = pose.position.xz();
                    at.cmpge(min).all() && at.cmple(max).all()
                })
            };
            let gone: Vec<InstanceId> = held.iter().copied().filter(here).collect();
            if gone.len() == held.len() {
                laid.push(group.id);
            } else {
                laid.extend(gone);
            }
        }
        let nothing = traced.rivers.is_empty() && traced.lakes.is_empty() && level.is_none();
        if nothing && laid.is_empty() {
            return Ok(None);
        }
        let world = self.world_id()?;
        self.edit("Lay water", |arena| {
            for old in laid {
                arena.destroy(old).map_err(|error| anyhow!("{error:?}"))?;
            }
            if let Some(level) = level {
                sea(arena, world, level)?;
            }
            if traced.rivers.is_empty() && traced.lakes.is_empty() {
                return Ok(None);
            }
            let group = made(arena, Recipe::Empty, "Water", world)?;
            arena
                .set_attribute(group, LAID, Variant::Bool(true))
                .map_err(|error| anyhow!("{error:?}"))?;
            for (at, course) in traced.rivers.iter().enumerate() {
                river(arena, group, &format!("River {}", at + 1), course)?;
            }
            for (at, found) in traced.lakes.iter().enumerate() {
                lake(arena, group, &format!("Lake {}", at + 1), found)?;
            }
            Ok(Some(group))
        })
    }

    pub fn clear_landscape(&mut self) -> Result<()> {
        const CLEAR: &str = "Clear terrain";
        self.terrain_edit(CLEAR, |field| {
            field.clear();
            Ok(())
        })?;
        let arena = self.arena();
        let mut whole = Vec::new();
        let mut parts = Vec::new();
        for node in arena.iter() {
            let Some(object) = arena.object(node.id) else {
                continue;
            };
            let kind = match object.water() {
                Some(water) if water.form != WaterForm::Pool => ComponentKind::Water,
                _ if object.terrain_stamp().is_some() => ComponentKind::TerrainStamp,
                _ => continue,
            };
            if self.is_locked(node.id) {
                continue;
            }
            if object.geometry.is_none() && node.children.is_empty() {
                whole.push(node.id);
            } else {
                parts.push((node.id, kind));
            }
        }
        let emptied = arena
            .iter()
            .filter(|node| node.attributes.contains_key(LAID))
            .filter(|node| node.children.iter().all(|child| whole.contains(child)))
            .map(|node| node.id);
        let emptied: Vec<InstanceId> = emptied.collect();
        if whole.is_empty() && parts.is_empty() && emptied.is_empty() {
            return Ok(());
        }
        self.edit("Clear water", |arena| {
            for id in whole.into_iter().chain(emptied) {
                arena.destroy(id).map_err(|error| anyhow!("{error:?}"))?;
            }
            for (id, kind) in parts {
                arena
                    .remove_builtin(id, kind)
                    .map_err(|error| anyhow!("{error:?}"))?;
            }
            Ok(())
        })?;
        self.join_last_to(CLEAR);
        Ok(())
    }

    fn world_id(&self) -> Result<InstanceId> {
        let arena = self.arena();
        arena
            .children(self.root())
            .into_iter()
            .find(|id| {
                arena
                    .get(*id)
                    .is_some_and(|node| node.class == ClassId::World)
            })
            .ok_or_else(|| anyhow!("no World"))
    }
}

fn sea(arena: &mut InstanceArena, under: InstanceId, level: f32) -> Result<InstanceId> {
    let id = made(arena, Recipe::Sea, "Sea", under)?;
    put(arena, id, Vec3::Y * level);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StudioDocument;

    fn course(points: &[(f32, f32)]) -> TracedRiver {
        TracedRiver {
            points: points.iter().map(|(x, y)| Vec3::new(*x, *y, 5.0)).collect(),
            widths: points.iter().map(|(x, _)| 4.0 + x * 0.1).collect(),
        }
    }

    #[test]
    fn river_keeps_course_and_widths() {
        let mut document = StudioDocument::blank();
        let course = course(&[(20.0, 9.0), (40.0, 7.0), (60.0, 4.0)]);
        let id = document.add_river(&course).unwrap();
        let pose = document.arena().world_pose(id).unwrap();
        assert_eq!(pose.position, course.points[0]);
        let curve = document.curve(id).unwrap();
        let width = document.arena().object(id).unwrap().water().unwrap().width;
        for (point, (at, wide)) in curve
            .points
            .iter()
            .zip(course.points.iter().zip(&course.widths))
        {
            assert!((pose.position + point.position).distance(*at) < 1e-4);
            assert!((point.scale * width - wide).abs() < 1e-4);
        }
    }

    #[test]
    fn water_replacement_is_single_undo_step() {
        let mut document = StudioDocument::blank();
        let water = |document: &StudioDocument| {
            let arena = document.arena();
            let named = arena.iter().filter(|node| {
                arena
                    .object(node.id)
                    .is_some_and(|object| object.water().is_some())
            });
            let mut names: Vec<String> = named.map(|node| node.name.to_string()).collect();
            names.sort();
            names
        };
        let mine = document
            .add_river(&course(&[(0.0, 5.0), (30.0, 2.0)]))
            .unwrap();
        let lake = TracedLake {
            surface: Vec3::new(3.0, 1.0, 3.0),
            depth: 2.0,
            area: 100.0,
            reach: 6.0,
        };
        let rivers = |count| Traced {
            rivers: vec![course(&[(0.0, 5.0), (30.0, 2.0)]); count],
            lakes: vec![lake],
        };
        let all = (Vec2::splat(-100.0), Vec2::splat(100.0));
        document.lay_water(&rivers(2), all, Some(0.0)).unwrap();
        assert_eq!(
            water(&document),
            ["Lake 1", "River", "River 1", "River 2", "Sea"]
        );
        document.lay_water(&rivers(1), all, Some(3.0)).unwrap();
        assert_eq!(water(&document), ["Lake 1", "River", "River 1", "Sea"]);
        assert!(document.arena().get(mine).is_some());
        assert_eq!(document.sea().unwrap().1, 0.0);
        document.undo().unwrap();
        assert_eq!(water(&document).len(), 5);
    }

    #[test]
    fn bounded_water_edit_preserves_exterior() {
        let mut document = StudioDocument::blank();
        let at = |x: f32| Traced {
            rivers: vec![course(&[(x, 5.0), (x + 30.0, 2.0)])],
            lakes: Vec::new(),
        };
        let near = |x: f32| (Vec2::new(x - 10.0, -50.0), Vec2::new(x + 40.0, 50.0));
        let mut lay = |x: f32| {
            let group = document.lay_water(&at(x), near(x), None).unwrap().unwrap();
            let river = document.arena().children(group)[0];
            let kept = move |document: &StudioDocument| document.arena().get(river).is_some();
            (kept, document.arena().children(group).len())
        };
        let (west, _) = lay(-200.0);
        let (east, _) = lay(200.0);
        let (again, count) = lay(200.0);
        assert_eq!(count, 1);
        assert!(west(&document), "it is not in the box");
        assert!(!east(&document), "it was laid again");
        assert!(again(&document));
    }
}
