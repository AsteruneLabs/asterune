use asterune_game_core::PrimitiveCollider;
use glam::{Quat, Vec3};

#[derive(Default)]
pub(crate) struct RoomScale {
    absorbed: Vec3,
}

impl RoomScale {
    pub(crate) fn offset(head: Vec3, feet: Vec3) -> Vec3 {
        let delta = head - feet;
        if !delta.is_finite() {
            return Vec3::ZERO;
        }
        Vec3::new(delta.x, 0.0, delta.z).clamp_length_max(2.0)
    }

    pub(crate) fn absorb(&mut self, taken: Vec3) {
        self.absorbed += Vec3::new(taken.x, 0.0, taken.z);
    }

    pub(crate) fn follow(&mut self, origin: Vec3, body_delta: Vec3) -> (Vec3, f32) {
        let artificial = body_delta - std::mem::take(&mut self.absorbed);
        (origin + artificial, artificial.length())
    }

    pub(crate) fn reset(&mut self) {
        self.absorbed = Vec3::ZERO;
    }
}

#[derive(Default)]
pub(crate) struct HeadCollision {
    safe: Option<Vec3>,
    pub(crate) fade: f32,
}

impl HeadCollision {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn update(
        &mut self,
        head: Vec3,
        world_scale: f32,
        colliders: &[PrimitiveCollider],
        dt: f32,
    ) {
        if !head.is_finite() {
            self.fade = 1.0;
            return;
        }
        let inner = Vec3::splat(0.10 * world_scale);
        let outer = Vec3::splat(0.20 * world_scale);
        let mut safe = self.safe.unwrap_or(head);
        let mut blocked = false;
        // Sweep from the last safe point, not just an overlap at the end:
        // a thin wall must stay occluded after the head crosses right through.
        for _ in 0..3 {
            let delta = head - safe;
            if delta.length_squared() < 1e-8 {
                break;
            }
            let hit = colliders
                .iter()
                .filter_map(|c| c.cast_box(safe, inner, Quat::IDENTITY, delta))
                .min_by(|a, b| a.time_of_impact.total_cmp(&b.time_of_impact));
            let Some(hit) = hit else {
                safe = head;
                break;
            };
            blocked = true;
            let distance = delta.length();
            safe += delta * (hit.time_of_impact - 0.002 / distance).max(0.0);
            let rest = head - safe;
            let slide = rest - hit.normal * rest.dot(hit.normal).min(0.0);
            if slide.length_squared() < 1e-8 {
                break;
            }
            let time = colliders
                .iter()
                .filter_map(|c| c.cast_box(safe, inner, Quat::IDENTITY, slide))
                .map(|h| h.time_of_impact)
                .fold(1.0_f32, f32::min);
            safe += slide * (time - 0.002 / slide.length()).max(0.0);
        }
        blocked &= safe.distance_squared(head) > 1e-6;
        let mut target: f32 = if blocked { 1.0 } else { 0.0 };
        for collider in colliders {
            if collider
                .penetration_of_box(head, inner, Quat::IDENTITY)
                .is_some_and(|push| push.length_squared() > 1e-8)
            {
                target = 1.0;
            }
            if let Some(push) = collider.penetration_of_box(head, outer, Quat::IDENTITY) {
                target = target.max((push.length() / (outer.x - inner.x)).clamp(0.0, 1.0));
            }
        }
        if target < 1.0 || self.safe.is_some() {
            self.safe = Some(safe);
        }
        self.fade = target.max(self.fade - dt.clamp(0.0, 0.1) * 5.0);
    }
}

#[cfg(test)]
mod tests {
    use asterune_game_core::Aabb;
    use asterune_game_core::instance::object::Shape;

    use super::*;

    fn wall() -> PrimitiveCollider {
        let position = Vec3::new(0.0, 2.0, 1.0);
        let size = Vec3::new(6.0, 6.0, 0.1);
        PrimitiveCollider {
            object: Some(1),
            body: None,
            position,
            size,
            rotation: Quat::IDENTITY,
            shape: Shape::Block,
            bounds: Aabb::from_center_size(position, size),
            mesh: None,
            climbable: false,
        }
    }

    #[test]
    fn head_collision_blocks_thin_wall_peeking() {
        let mut collision = HeadCollision::default();
        let colliders = [wall()];
        collision.update(Vec3::new(0.0, 2.0, 0.0), 1.0, &colliders, 0.01);
        assert_eq!(collision.fade, 0.0);
        collision.update(Vec3::new(0.0, 2.0, 2.0), 1.0, &colliders, 0.01);
        assert_eq!(collision.fade, 1.0);
        collision.update(Vec3::new(0.0, 2.0, 2.0), 1.0, &colliders, 0.01);
        assert_eq!(
            collision.fade, 1.0,
            "still across the wall, despite no end overlap"
        );
        for _ in 0..30 {
            collision.update(Vec3::new(0.0, 2.0, 0.0), 1.0, &colliders, 0.01);
        }
        assert_eq!(collision.fade, 0.0);
    }

    #[test]
    fn proximity_fade_allows_corner_peeking() {
        let mut collision = HeadCollision::default();
        let colliders = [wall()];
        collision.update(Vec3::new(0.0, 2.0, 0.8), 1.0, &colliders, 0.01);
        assert!(collision.fade > 0.0 && collision.fade < 1.0);
        collision.update(Vec3::new(0.0, 2.0, 2.0), 1.0, &colliders, 0.01);
        assert_eq!(collision.fade, 1.0);
        for _ in 0..30 {
            collision.update(Vec3::new(4.0, 2.0, 2.0), 1.0, &colliders, 0.01);
        }
        assert_eq!(collision.fade, 0.0);
    }
}
