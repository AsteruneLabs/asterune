use glam::Vec3;

use crate::instance::InstanceId;
use crate::instance::object::ComponentKind;
use crate::instance::terrain::tiles::HEIGHT_LIMIT;
use crate::world::ground::Ground;
use crate::world::model::World;

const TEST_BODY: &str = "@asterune/character:Body";
const TEST_BODY_OWNER: &str = "CharacterOf";

impl World {
    pub fn stand_on(&self, object: InstanceId) -> Option<(Vec3, f32)> {
        const HEADROOM: f32 = 1.0;
        let pose = self.world_pose(object)?;
        let top = pose.position + Vec3::Y * (self.object(object)?.size().y * 0.5 + 0.1);
        let buried = |ground: &Ground| ground.sample(top + Vec3::Y * HEADROOM).distance < 0.0;
        let feet = self
            .ground()
            .filter(buried)
            .and_then(|ground| {
                let floors = ground.floors(top.x, top.z, top.y, HEIGHT_LIMIT);
                Some(top.with_y(floors.last()?.height + 0.1))
            })
            .unwrap_or(top);
        let front = pose.rotation * -Vec3::Z;
        let level = front.x.abs() + front.z.abs() > 1e-4;
        Some((feet, if level { front.x.atan2(front.z) } else { 0.0 }))
    }

    #[doc(hidden)]
    pub fn add_floor(&mut self) -> InstanceId {
        self.spawn(
            crate::world_api::Object::block()
                .named("Floor")
                .size(Vec3::new(150.0, 4.0, 150.0))
                .anchored()
                .at(Vec3::NEG_Y * 2.0),
        )
    }

    #[doc(hidden)]
    pub fn add_body(&mut self, name: &str, feet: Vec3, solid: bool) -> Option<InstanceId> {
        let root = self.world_root_id();
        let body = self
            .instantiate_scene(TEST_BODY, Some(root), Some((feet, glam::Quat::IDENTITY)))
            .ok()?;
        let _ = self.instances_mut().set_name(body, name.to_owned());
        if solid {
            let root = self
                .object(body)
                .and_then(|object| object.animator()?.skeleton_root);
            for limb in self.instances().descendants(body) {
                if Some(limb) != root
                    && self
                        .object(limb)
                        .is_some_and(|object| object.collider.is_some())
                {
                    let _ = self.instances_mut().edit_builtin(
                        limb,
                        ComponentKind::Collider,
                        |object| {
                            if let Some(collider) = object.collider.as_mut() {
                                collider.sensor = false;
                            }
                        },
                    );
                }
            }
        }
        Some(body)
    }

    pub fn add_player(&mut self, player_id: i64, username: &str) {
        let _ = self.data_model.on_player_join(player_id, username);
        if self.local_player_id().is_none() && !self.serving && !self.networked {
            self.set_local_player_id(Some(player_id));
        }
    }

    #[doc(hidden)]
    pub fn add_player_with_body(
        &mut self,
        player_id: i64,
        username: &str,
        feet: Vec3,
    ) -> Option<InstanceId> {
        self.add_player(player_id, username);
        let body = self.add_body(username, feet, false)?;
        let _ = self.instances_mut().set_attribute(
            body,
            TEST_BODY_OWNER,
            crate::reflection::Variant::Float(player_id as f64),
        );
        let _ = self.control(player_id, Some(body));
        Some(body)
    }

    #[doc(hidden)]
    pub fn add_player_standing(&mut self, player_id: i64, username: &str, at: Vec3) -> InstanceId {
        self.add_player(player_id, username);
        let marker = self.spawn(crate::world_api::Object::empty().named(username).at(at));
        let _ = self.control(player_id, Some(marker));
        marker
    }

    #[doc(hidden)]
    pub fn move_player_to(&mut self, player_id: i64, at: Vec3) {
        if let Some(body) = self.controlled_by(player_id)
            && let Some(mut pose) = self.world_pose(body)
        {
            pose.position = at;
            let _ = self.pivot_object(body, pose);
        }
    }

    pub fn remove_player(&mut self, player_id: i64) {
        self.set_click_hover(player_id, None);
        if !self.networked && self.controlled_by(player_id).is_some() {
            let _ = self.control(player_id, None);
        }
        let _ = self.data_model.on_player_removing(player_id);
        self.join_payloads.remove(&player_id);
    }

    pub fn set_join_payload(
        &mut self,
        player_id: i64,
        payload: asterune_game_protocol::RemoteValue,
    ) {
        if payload == asterune_game_protocol::RemoteValue::Nil {
            self.join_payloads.remove(&player_id);
        } else {
            self.join_payloads.insert(player_id, payload);
        }
    }

    pub fn join_payload(&self, player_id: i64) -> Option<&asterune_game_protocol::RemoteValue> {
        self.join_payloads.get(&player_id)
    }
}
