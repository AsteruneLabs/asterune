use asterune_game_core::world_api::{
    Builtin, ClimbMode, FallMode, Handle, Object, WalkMode, WorldEdit, WorldError,
};

pub struct MovementPreset {
    pub name: &'static str,
    pub turn_speed: Option<f32>,
    pub walk: Option<fn(&mut WalkMode)>,
    pub fall: Option<fn(&mut FallMode)>,
    pub climb: Option<fn(&mut ClimbMode)>,
}

pub const PRESETS: &[MovementPreset] = &[
    MovementPreset {
        name: "Default",
        turn_speed: Some(8.0),
        walk: Some(|walk| {
            walk.walk_speed = 4.5;
            walk.acceleration = 140.0;
            walk.deceleration = 140.0;
            walk.responsiveness = 150.0;
            walk.step_height = 0.7;
            walk.max_slope_angle = 89.0;
            walk.floor_snap = 0.4;
            walk.coyote_time = 0.125;
            walk.auto_jump = true;
            walk.root_motion = false;
        }),
        fall: Some(|fall| {
            fall.jump_height = 2.0;
            fall.air_acceleration = 40.0;
            fall.air_jumps = 0;
            fall.jump_buffer = 0.0;
            fall.gravity_scale = 5.0;
        }),
        climb: Some(|climb| {
            climb.speed = 0.7;
            climb.reach = 0.21;
            climb.engage = 0.5;
        }),
    },
    MovementPreset {
        name: "Platformer",
        turn_speed: Some(16.0),
        walk: Some(|walk| {
            walk.walk_speed = 5.6;
            walk.acceleration = 73.0;
            walk.deceleration = 90.0;
            walk.responsiveness = 60.0;
            walk.coyote_time = 0.15;
        }),
        fall: Some(|fall| {
            fall.jump_height = 2.5;
            fall.air_acceleration = 62.0;
            fall.air_jumps = 1;
            fall.jump_buffer = 0.12;
            fall.gravity_scale = 7.0;
        }),
        climb: None,
    },
    MovementPreset {
        name: "Tactical",
        turn_speed: Some(6.0),
        walk: Some(|walk| {
            walk.walk_speed = 3.4;
            walk.acceleration = 22.0;
            walk.deceleration = 34.0;
            walk.responsiveness = 20.0;
            walk.step_height = 0.42;
            walk.coyote_time = 0.05;
        }),
        fall: Some(|fall| {
            fall.jump_height = 1.1;
            fall.air_acceleration = 5.6;
            fall.air_jumps = 0;
            fall.jump_buffer = 0.0;
            fall.gravity_scale = 5.0;
        }),
        climb: None,
    },
    MovementPreset {
        name: "Skating",
        turn_speed: Some(3.0),
        walk: Some(|walk| {
            walk.walk_speed = 7.8;
            walk.acceleration = 11.0;
            walk.deceleration = 1.7;
            walk.responsiveness = 4.0;
            walk.coyote_time = 0.2;
        }),
        fall: Some(|fall| {
            fall.jump_height = 1.7;
            fall.air_acceleration = 2.8;
            fall.air_jumps = 0;
            fall.jump_buffer = 0.1;
            fall.gravity_scale = 5.0;
        }),
        climb: None,
    },
    MovementPreset {
        name: "Parkour",
        turn_speed: Some(12.0),
        walk: Some(|walk| {
            walk.walk_speed = 6.2;
            walk.acceleration = 112.0;
            walk.deceleration = 112.0;
            walk.responsiveness = 120.0;
            walk.step_height = 0.84;
            walk.coyote_time = 0.2;
        }),
        fall: Some(|fall| {
            fall.jump_height = 2.2;
            fall.air_acceleration = 34.0;
            fall.air_jumps = 1;
            fall.jump_buffer = 0.15;
            fall.gravity_scale = 5.5;
        }),
        climb: Some(|climb| {
            climb.speed = 1.2;
            climb.reach = 0.34;
        }),
    },
    MovementPreset {
        name: "LowGravity",
        turn_speed: None,
        walk: Some(|walk| walk.coyote_time = 0.2),
        fall: Some(|fall| {
            fall.air_acceleration = 56.0;
            fall.gravity_scale = 1.75;
        }),
        climb: None,
    },
];

pub fn named(name: &str) -> Option<&'static MovementPreset> {
    PRESETS.iter().find(|preset| preset.name == name)
}

impl MovementPreset {
    pub fn apply(&self, scene: &mut WorldEdit, body: Handle<Object>) -> Result<(), WorldError> {
        let mut movement = scene.movement_mut(body)?;
        if let Some(turn_speed) = self.turn_speed {
            movement.set_turn_speed(turn_speed)?;
        }
        if let Some(walk) = self.walk {
            mode::<WalkMode>(scene, body, walk)?;
        }
        if let Some(fall) = self.fall {
            mode::<FallMode>(scene, body, fall)?;
        }
        if let Some(climb) = self.climb {
            mode::<ClimbMode>(scene, body, climb)?;
        }
        Ok(())
    }
}

fn mode<C: Builtin>(
    scene: &mut WorldEdit,
    body: Handle<Object>,
    set: fn(&mut C),
) -> Result<(), WorldError> {
    let mut object = scene.object_mut(body)?;
    if !object.has_component::<C>() {
        object.add_component::<C>()?;
    }
    object.component_mut::<C>()?.edit(C::KIND.name(), set)
}

#[cfg(test)]
mod tests {
    use asterune_game_core::WorldRef;
    use asterune_game_core::instance::InstanceId;
    use asterune_game_core::scripting::ScriptHost;
    use asterune_game_core::world_api::Vec3;

    use super::*;
    use crate::astra_twins_tests::client_with;
    use crate::test_support::no_errors;

    fn run_checked(host: &ScriptHost, source: &str) {
        host.run(source, "presets").unwrap();
        no_errors(host);
    }

    const SCRAMBLE: &str = r#"
        local fields = {
            Movement = { "TurnSpeed" },
            WalkMode = { "WalkSpeed", "Acceleration", "Deceleration", "Responsiveness", "StepHeight",
                "MaxSlopeAngle", "FloorSnapDistance", "CoyoteTime" },
            FallMode = { "JumpHeight", "AirAcceleration", "AirJumps", "JumpBufferTime", "GravityScale" },
            ClimbMode = { "Speed", "Reach", "Engage" },
        }
        local kinds = { Movement = Movement, WalkMode = WalkMode, FallMode = FallMode, ClimbMode = ClimbMode }
        for _, name in { "Rust", "Astra" } do
            local body = world:FindFirstChild(name)
            for kind, names in fields do
                local component = body:GetComponent(kinds[kind])
                for index, field in names do component[field] = index + 2 end
            end
            body:GetComponent(WalkMode).AutoJump = false
            body:GetComponent(WalkMode).RootMotion = true
        end
    "#;

    fn bodies() -> (WorldRef, ScriptHost, [InstanceId; 2]) {
        let (world, host) = client_with(&[], &[]);
        let ids = ["Rust", "Astra"].map(|name| {
            world
                .borrow_mut()
                .add_body(name, Vec3::X * 5.0, false)
                .unwrap()
        });
        (world, host, ids)
    }

    fn numbers(world: &WorldRef, id: InstanceId) -> String {
        let world = world.borrow();
        let object = world.object(id).unwrap();
        let mut walk = object.walk_mode().unwrap().clone();
        let mut fall = object.fall_mode().unwrap().clone();
        let mut climb = object.climb_mode().unwrap().clone();
        (walk.stamp, fall.stamp, climb.stamp) = (0, 0, 0);
        let turn = object.movement().unwrap().tuning.turn_speed;
        format!("{turn} {walk:?} {fall:?} {climb:?}")
    }

    fn apply(world: &WorldRef, id: InstanceId, name: &str) {
        let mut world = world.borrow_mut();
        let body = Handle::new(world.scene_id(), id);
        let mut scene = WorldEdit::new(&mut world);
        named(name).unwrap().apply(&mut scene, body).unwrap();
    }

    #[test]
    fn native_presets_match_astra() {
        let (world, host, [rust, astra]) = bodies();
        let names: Vec<&str> = {
            let mut names: Vec<_> = PRESETS.iter().map(|preset| preset.name).collect();
            names.sort_unstable();
            names
        };
        run_checked(
            &host,
            &format!(
                "local Presets = require('@asterune/character/MovementPresets') \
                 assert(table.concat(Presets.GetNames(), ' ') == '{}', table.concat(Presets.GetNames(), ' ')) \
                 assert(not pcall(Presets.Apply, world.Astra, 'Nope'))",
                names.join(" ")
            ),
        );
        for name in names {
            run_checked(&host, SCRAMBLE);
            let scrambled = numbers(&world, rust);
            assert_eq!(scrambled, numbers(&world, astra));
            apply(&world, rust, name);
            run_checked(
                &host,
                &format!(
                    "require('@asterune/character/MovementPresets').Apply(world.Astra, '{name}')"
                ),
            );
            assert_ne!(numbers(&world, rust), scrambled, "{name}");
            assert_eq!(numbers(&world, rust), numbers(&world, astra), "{name}");
        }
    }

    #[test]
    fn default_preset_matches_package_body() {
        let (world, host, [rust, _]) = bodies();
        let own = numbers(&world, rust);
        run_checked(&host, SCRAMBLE);
        assert_ne!(numbers(&world, rust), own);
        apply(&world, rust, "Default");
        assert_eq!(numbers(&world, rust), own);
    }

    #[test]
    fn presets_have_human_scale() {
        for preset in PRESETS {
            let (mut walk, mut fall, mut climb) = (
                WalkMode::default(),
                FallMode::default(),
                ClimbMode::default(),
            );
            preset.walk.iter().for_each(|set| set(&mut walk));
            preset.fall.iter().for_each(|set| set(&mut fall));
            preset.climb.iter().for_each(|set| set(&mut climb));
            let name = preset.name;
            assert!((2.0..10.0).contains(&walk.walk_speed), "{name}");
            assert!((1.0..3.0).contains(&fall.jump_height), "{name}");
            assert!(walk.step_height < 1.0, "{name}");
            assert!(climb.reach < 0.5, "{name}");
        }
    }
}
