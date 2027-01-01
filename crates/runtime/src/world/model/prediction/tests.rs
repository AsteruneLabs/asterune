use std::collections::VecDeque;

use asterune_game_protocol::{ObjectState, TickInput};
use glam::Vec3;

use super::{PredictionClient, PredictionServer, TICK_DT};
use crate::WorldRef;
use crate::instance::InstanceId;
use crate::instance::object::{BuiltinComponent, ComponentKind};
use crate::world::World;
use crate::world_api::Object;

struct Link<T> {
    queue: VecDeque<(u32, T)>,
    latency: u32,
    jitter: u32,
    loss: f32,
    seed: u64,
    sent: usize,
    lost: usize,
}

impl<T> Link<T> {
    fn new(latency: u32, jitter: u32, loss: f32, seed: u64) -> Self {
        Self {
            queue: VecDeque::new(),
            latency,
            jitter,
            loss,
            seed,
            sent: 0,
            lost: 0,
        }
    }

    fn random(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    fn send(&mut self, now: u32, message: T) {
        self.sent += 1;
        if self.random() < self.loss {
            self.lost += 1;
            return;
        }
        let jitter = if self.jitter == 0 {
            0
        } else {
            (self.random() * (2 * self.jitter + 1) as f32) as u32
        };
        let at = now + self.latency + jitter - self.jitter.min(self.latency + jitter);
        self.queue.push_back((at, message));
    }

    fn arrived(&mut self, now: u32) -> Vec<T> {
        let mut out = Vec::new();
        let mut kept = VecDeque::new();
        while let Some((at, message)) = self.queue.pop_front() {
            if at <= now {
                out.push(message)
            } else {
                kept.push_back((at, message))
            }
        }
        self.queue = kept;
        out
    }
}

fn world_with_walker() -> (World, InstanceId) {
    let mut world = World::new();
    world.add_floor();
    let id = world.spawn(
        Object::block().transform(crate::world_api::Transform::from_position(Vec3::new(
            0.0, 3.0, 0.0,
        ))),
    );
    world
        .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Movement))
        .unwrap();
    world.set_predicted_movement(id, true);
    (world, id)
}

fn position(world: &World, id: InstanceId) -> Vec3 {
    world
        .controller_motion(id)
        .map(|motor| motor.position)
        .unwrap_or(Vec3::NAN)
}

fn intent(tick: u32) -> (Vec3, bool) {
    match tick {
        0..60 => (Vec3::X, false),
        60..62 => (Vec3::X, true),
        62..150 => (Vec3::new(0.0, 0.0, -1.0), false),
        150..152 => (Vec3::ZERO, true),
        _ => (Vec3::ZERO, false),
    }
}

struct Run {
    client_at: Vec3,
    server_at: Vec3,
    corrections: u32,
    lost: usize,
}

fn run(latency: u32, jitter: u32, loss: f32, server_push_at: Option<u32>) -> Run {
    let (client, client_id) = world_with_walker();
    let (server, server_id) = world_with_walker();
    let (client, server) = (WorldRef::new(client), WorldRef::new(server));
    let mut predicted = PredictionClient::new(client_id);
    let mut simulated = PredictionServer::new(server_id);
    let mut up: Link<Vec<TickInput>> = Link::new(latency, jitter, loss, 7);
    let mut down: Link<ObjectState> = Link::new(latency, jitter, loss, 99);
    for _ in 0..30 {
        client.borrow_mut().step(TICK_DT);
        server.borrow_mut().step(TICK_DT);
    }
    for now in 0..360u32 {
        let (direction, jump) = intent(now);
        if let Some(component) = client.borrow_mut().controller_mut(client_id) {
            component.input.direction = direction;
            component.input.jump = jump;
        }
        if predicted.tick(&client, TICK_DT, &mut |_| {}).is_some() && predicted.send_due() {
            up.send(now, predicted.inputs_to_send());
        }
        client.borrow_mut().step(TICK_DT);
        for inputs in up.arrived(now) {
            simulated.receive(inputs);
        }
        if server_push_at == Some(now) {
            server.borrow_mut().launch_movement(
                server_id,
                crate::world::motor::MoveLaunch {
                    velocity: Vec3::new(0.0, 6.0, 8.0),
                    horizontal: false,
                    vertical: false,
                },
            );
        }
        if let Some(state) = simulated.step(&server, TICK_DT, &mut |_| {}) {
            down.send(now, state);
        }
        server.borrow_mut().step(TICK_DT);
        for state in down.arrived(now) {
            predicted.reconcile(&client, &state, TICK_DT, &mut |_| {});
        }
    }
    Run {
        client_at: position(&client.borrow(), client_id),
        server_at: position(&server.borrow(), server_id),
        corrections: predicted.corrections,
        lost: up.lost + down.lost,
    }
}

#[test]
fn predicted_movement_agrees_with_server_without_corrections() {
    let run = run(6, 0, 0.0, None);
    assert!(
        run.client_at.distance(run.server_at) < 0.02,
        "client {} server {}",
        run.client_at,
        run.server_at
    );
    assert!(
        run.server_at.x > 3.5 && run.server_at.z < -5.0,
        "the server walked it as told: {}",
        run.server_at
    );
    assert_eq!(run.corrections, 0, "the same inputs, the same steps");
}

#[test]
fn prediction_holds_under_latency_jitter_and_loss() {
    let run = run(9, 3, 0.15, None);
    assert!(run.lost > 20, "the link lost packets: {}", run.lost);
    assert!(
        run.client_at.distance(run.server_at) < 0.05,
        "client {} server {}",
        run.client_at,
        run.server_at
    );
    assert!(
        run.server_at.x > 3.5 && run.server_at.z < -5.0,
        "the server walked it as told: {}",
        run.server_at
    );
    assert!(
        run.corrections <= 3,
        "redundant inputs make up for lost ones: {} corrections",
        run.corrections
    );
}

#[test]
fn client_corrects_server_only_impulse() {
    let run = run(6, 0, 0.0, Some(100));
    assert!(run.corrections >= 1, "the client was put right");
    assert!(
        run.client_at.distance(run.server_at) < 0.05,
        "and ends where the server has it: client {} server {}",
        run.client_at,
        run.server_at
    );
}

#[test]
fn pre_tick_handlers_receive_current_intent() {
    let directions: Vec<Vec3> = (0..super::JITTER_TICKS + 3)
        .map(|tick| {
            [
                Vec3::X,
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::new(-1.0, 0.0, 0.0),
            ][tick % 3]
        })
        .collect();
    let heard =
        |world: &WorldRef, id: InstanceId| world.borrow().controller(id).unwrap().input.direction;
    let close = |seen: &[Vec3], wanted: &[Vec3]| {
        seen.len() == wanted.len() && seen.iter().zip(wanted).all(|(a, b)| a.distance(*b) < 0.02)
    };

    let (client, client_id) = world_with_walker();
    let client = WorldRef::new(client);
    let mut predicted = PredictionClient::new(client_id);
    let mut sent = Vec::new();
    for &direction in &directions {
        client
            .borrow_mut()
            .controller_mut(client_id)
            .unwrap()
            .input
            .direction = direction;
        sent.push(
            predicted
                .tick(&client, TICK_DT, &mut |_| {})
                .expect("a tick"),
        );
    }

    let (server, server_id) = world_with_walker();
    let server = WorldRef::new(server);
    let mut simulated = PredictionServer::new(server_id);
    simulated.receive(sent.clone());
    let mut seen = Vec::new();
    for _ in 0..directions.len() {
        simulated.step(&server, TICK_DT, &mut |_| {
            seen.push(heard(&server, server_id))
        });
    }
    assert!(
        close(&seen, &directions),
        "the server's modes heard {seen:?}"
    );

    let mut state = client
        .borrow()
        .predicted_state(client_id, sent[0].tick)
        .unwrap();
    state.position.0[1] += 2.0;
    client
        .borrow_mut()
        .controller_mut(client_id)
        .unwrap()
        .input
        .direction = Vec3::ZERO;
    let mut seen = Vec::new();
    predicted.reconcile(&client, &state, TICK_DT, &mut |_| {
        seen.push(heard(&client, client_id))
    });
    assert!(
        close(&seen, &directions[1..]),
        "the client's modes heard {seen:?}"
    );
}

#[test]
fn correction_applies_room_step_once() {
    let (mut world, id) = world_with_walker();
    world.set_vr_device(Some("Test Headset"));
    let client = WorldRef::new(world);
    let mut predicted = PredictionClient::new(id);
    for _ in 0..60 {
        client.borrow_mut().step(TICK_DT);
    }
    client
        .borrow_mut()
        .set_room_step(id, Vec3::new(0.3, 0.0, 0.0));
    let first = predicted
        .tick(&client, TICK_DT, &mut |_| {})
        .expect("it steps")
        .tick;
    let mut state = client
        .borrow()
        .predicted_state(id, first)
        .expect("it has a state");
    client
        .borrow_mut()
        .set_room_step(id, Vec3::new(0.0, 0.0, 0.1));
    predicted
        .tick(&client, TICK_DT, &mut |_| {})
        .expect("it steps");
    let taken = client.borrow_mut().take_room_step_taken(id);
    assert!(
        (taken - Vec3::new(0.3, 0.0, 0.1)).length() < 0.01,
        "both steps were taken: {taken}"
    );
    client
        .borrow_mut()
        .set_room_step(id, Vec3::new(-0.2, 0.0, 0.0));

    state.position.0[0] += 0.5;
    let offset = predicted
        .reconcile(&client, &state, TICK_DT, &mut |_| {})
        .expect("a correction");
    assert!(
        (offset.x - 0.5).abs() < 0.01,
        "it was put where the server had it: {offset}"
    );
    let world = client.borrow();
    let taken = world.controller(id).unwrap().runtime.room_step_taken;
    assert_eq!(taken, Vec3::ZERO, "the replay took the tick 1 step again");
    let waiting = world.controller(id).unwrap().input.room_step;
    assert_eq!(
        waiting,
        Vec3::new(-0.2, 0.0, 0.0),
        "the next tick's step still waits"
    );
}

#[test]
fn predicted_object_drawn_between_ticks() {
    let (mut world, id) = world_with_walker();
    let child = world.spawn(Object::block().at(Vec3::new(0.0, 5.0, 0.0)));
    world.instances_mut().set_parent(child, Some(id)).unwrap();
    let world = WorldRef::new(world);
    for _ in 0..30 {
        world.borrow_mut().step(TICK_DT);
    }
    let mut predicted = PredictionClient::new(id);
    let mut from = None;
    for _ in 0..20 {
        if let Some(component) = world.borrow_mut().controller_mut(id) {
            component.input.direction = Vec3::X;
        }
        from = world.borrow().world_pose(id);
        predicted.tick(&world, TICK_DT, &mut |_| {}).unwrap();
    }
    let from = from.unwrap();
    let mut world = world.borrow_mut();
    let now = world.world_pose(id).unwrap();
    let child_now = world.world_pose(child).unwrap();
    assert!(
        now.position.x - from.position.x > 0.01,
        "it walked in the last tick"
    );

    world.set_predicted_draw(id, from, 0.25);
    let (drawn, _) = world.render_pose(id).unwrap();
    let expected = from.position + (now.position - from.position) * 0.25;
    assert!(drawn.distance(expected) < 1e-4, "{drawn} vs {expected}");
    let (child_drawn, _) = world.render_pose(child).unwrap();
    assert!(
        (child_drawn - drawn).distance(child_now.position - now.position) < 1e-4,
        "the child keeps its place on the drawn Object"
    );

    world.set_predicted_draw(id, from, 1.0);
    assert!(world.render_pose(id).unwrap().0.distance(now.position) < 1e-5);

    let far = crate::instance::object::Pose::at(now.position - Vec3::X * 50.0);
    world.set_predicted_draw(id, far, 0.5);
    assert_ne!(
        world.render_pose(id).map(|pose| pose.0),
        Some(far.position.lerp(now.position, 0.5))
    );
}

#[test]
fn walker_and_camera_move_evenly_between_steps() {
    const STEP: f32 = 1.0 / 240.0;
    const FRAME: f32 = 1.0 / 130.0;
    let (mut world, id) = world_with_walker();
    world.set_predicted_movement(id, false);
    let hand = world.spawn(Object::block().at(Vec3::new(0.0, 3.5, 0.0)));
    world.instances_mut().set_parent(hand, Some(id)).unwrap();
    let rig = world.spawn(Object::empty());
    let mut follow = BuiltinComponent::default_of(ComponentKind::Follow);
    if let BuiltinComponent::Follow(follow) = &mut follow {
        follow.target = Some(id);
    }
    for component in [
        BuiltinComponent::default_of(ComponentKind::CameraRig),
        follow,
    ] {
        world.add_builtin(rig, component).unwrap();
    }
    for _ in 0..60 {
        world.step(STEP);
    }
    world.controller_mut(id).unwrap().input.direction = Vec3::X;

    let mut kept = 0.0;
    let mut frame = |world: &mut World| {
        kept += FRAME;
        let steps = (kept / STEP).floor();
        kept -= steps * STEP;
        world.set_fixed_lag(kept);
        world.step(steps * STEP);
        world.step_camera_brain(FRAME, None);
        let camera = world.camera_brain_shot().unwrap().position.x;
        let drawn = |id| world.render_pose(id).map_or(f32::NAN, |pose| pose.0.x);
        [camera, drawn(id), drawn(hand)]
    };
    for _ in 0..130 {
        frame(&mut world);
    }
    let speed = world.controller_motion(id).unwrap().velocity.x;
    assert!(speed > 1.0, "it walks: {speed}");
    let mut last = frame(&mut world);
    for _ in 0..40 {
        let now = frame(&mut world);
        for (what, (now, last)) in ["camera", "body", "hand"].iter().zip(now.iter().zip(last)) {
            let moved = now - last;
            let expected = speed * FRAME;
            assert!(
                (moved - expected).abs() < expected * 0.02,
                "{what} moved {moved} in a frame, not {expected}"
            );
        }
        last = now;
    }

    let away = crate::instance::object::Pose::at(Vec3::new(0.0, 3.0, 2.0));
    world.instances_mut().set_world_frame(id, away);
    assert_eq!(world.render_pose(id), None, "put elsewhere, drawn there");
}

fn opposing_players() -> (World, [InstanceId; 2]) {
    let mut world = World::new();
    world.add_floor();
    world.set_serving(true);
    let left = world.add_player_with_body(1, "A", -Vec3::Z).unwrap();
    let right = world.add_player_with_body(2, "B", Vec3::Z).unwrap();
    (world, [left, right])
}

fn approach(world: &mut World, players: [InstanceId; 2]) -> f32 {
    for tick in 1..=60 {
        for (player, direction) in players.into_iter().zip([Vec3::Z, -Vec3::Z]) {
            world.controller_mut(player).unwrap().input.direction = direction;
            let input = world.sample_tick_input(player, tick).unwrap();
            assert!(world.step_predicted(player, &input, TICK_DT));
        }
    }
    position(world, players[1]).z - position(world, players[0]).z
}

#[test]
fn predicted_players_block_head_on() {
    let (mut world, players) = opposing_players();
    let gap = approach(&mut world, players);
    assert!((0.275..0.30).contains(&gap), "root separation {gap}");
}

#[test]
fn player_collision_groups_allow_crossing() {
    let (mut world, players) = opposing_players();
    world
        .collision_groups_mut()
        .create_group("Ghost".into())
        .unwrap();
    world
        .collision_groups_mut()
        .set_collidable("Ghost".into(), "Default".into(), false)
        .unwrap();
    let root = world.controller_root(players[0]).unwrap();
    assert!(world.set_collision_group(root, "Ghost"));
    assert!(approach(&mut world, players) < -2.0);
}

#[test]
fn disabling_player_collisions_allows_crossing() {
    let (mut world, players) = opposing_players();
    let mut settings = world.simulation_settings();
    settings.player_collisions = false;
    world.set_simulation_settings(settings).unwrap();
    assert!(approach(&mut world, players) < -2.0);
}

fn push_scene() -> (World, InstanceId, InstanceId) {
    let mut world = World::new();
    world.add_floor();
    world.set_serving(true);
    let pawn = world.add_player_with_body(1, "A", -Vec3::Z * 1.6).unwrap();
    let ball = world.spawn(Object::ball(0.8).at(Vec3::Y * 0.4));
    (world, pawn, ball)
}

#[test]
fn replay_does_not_repeat_ball_impulses() {
    let speed = |live| {
        let (mut world, pawn, ball) = push_scene();
        world.set_serving(false);
        world.set_networked(true);
        world.set_local_player_id(Some(1));
        world.set_body_owner(ball, crate::world::NetworkOwner::Player(1));
        for tick in 1..=30 {
            let mut input = world.sample_tick_input(pawn, tick).unwrap();
            input.direction = [0, 0, 127];
            let yaw = world.install_tick_input(pawn, &input);
            assert!(world.step_input(pawn, TICK_DT, yaw, live));
        }
        world.body_state(ball).unwrap().linear.z
    };
    assert!(speed(true) > 0.1);
    assert_eq!(speed(false), 0.0);
}

#[test]
fn server_forwards_only_other_players_pushes() {
    use crate::world::NetworkOwner;
    for owner in [1, 2] {
        let (mut world, pawn, ball) = push_scene();
        world.add_player(2, "B");
        assert!(world.set_network_owner(ball, Some(owner)));
        let mut forwarded = Vec::new();
        for tick in 1..=30 {
            let mut input = world.sample_tick_input(pawn, tick).unwrap();
            input.direction = [0, 0, 127];
            assert!(world.step_predicted(pawn, &input, TICK_DT));
            world.step_server(TICK_DT);
            forwarded.extend(world.drain_remote_impulses());
        }
        assert_eq!(world.body_state(ball).unwrap().linear, Vec3::ZERO);
        if owner == 1 {
            assert!(forwarded.is_empty());
        } else {
            assert!(forwarded.iter().any(|impulse| {
                impulse.body == ball
                    && impulse.owner == NetworkOwner::Player(2)
                    && impulse.delta_velocity.z > 0.1
            }));
        }
    }
}
