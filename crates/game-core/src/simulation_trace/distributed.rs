use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};

use super::{SimulationScenario, SimulationTrace, TRACE_HZ, TraceFrame};
use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::instance::InstanceId;
use crate::schedule::{Frame, FrameHost, HostSystem, Role, run_frame};
use crate::system_phase::SystemPhase;
use crate::world::instance_replica::InstancePublisher;
use crate::world::replica::{ReplicaMirror, ReplicaPublisher};
use crate::world::{BodyState, MotionInbox, NetworkOwner, SimulationAuthority, World, replica};
use crate::{ScriptHost, game, serialize};

const REPLICATION_HZ: u32 = 20;
const OWNED_PART_MAX_STEP: f32 = 16.8;
const OWNED_PART_MAX_VELOCITY: f32 = 140.0;

#[derive(Clone, Debug)]
pub struct DistributedTrace {
    pub server: SimulationTrace,
    pub clients: Vec<SimulationTrace>,
    pub replicas: Vec<BTreeMap<String, String>>,
    pub entities: Vec<EntityReplicaReport>,
    pub server_frame_ms: Vec<f32>,
    pub entity_publish_ms: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct EntityReplicaReport {
    pub bytes: u64,
    pub seconds: f32,
    pub largest_pass: usize,
    pub mirrored: usize,
    pub server_near: usize,
    pub mirrored_near: usize,
    pub max_error: f32,
}

impl EntityReplicaReport {
    pub fn bytes_per_second(&self) -> f64 {
        self.bytes as f64 / f64::from(self.seconds.max(1e-6))
    }
}

impl DistributedTrace {
    pub fn peers(&self) -> impl Iterator<Item = &SimulationTrace> {
        std::iter::once(&self.server).chain(&self.clients)
    }
}

struct ServerPeer<'a> {
    scripts: &'a ScriptHost,
    clients: &'a mut Vec<ClientPeer>,
}

impl FrameHost for ServerPeer<'_> {
    fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
        Some(self.scripts)
    }

    fn world(&self) -> &WorldRef {
        self.scripts.world_ref()
    }

    fn run(&mut self, system: HostSystem, _: &mut Frame) {
        match system {
            HostSystem::RemoteImpulses => {
                for impulse in self
                    .scripts
                    .world_ref()
                    .borrow_mut()
                    .drain_remote_impulses()
                {
                    if let NetworkOwner::Player(owner) = impulse.owner
                        && let Some(client) =
                            self.clients.iter_mut().find(|peer| peer.player_id == owner)
                    {
                        client.world.apply_impulse(
                            impulse.body,
                            impulse.delta_velocity,
                            impulse.delta_rot_velocity,
                        );
                    }
                }
            }
            HostSystem::ServerCommands
            | HostSystem::MotionBaseline
            | HostSystem::AuthoredMotion
            | HostSystem::LateMotionBaseline
            | HostSystem::LateAuthoredMotion
            | HostSystem::ServiceRequests
            | HostSystem::Lifecycle
            | HostSystem::ServerReplication
            | HostSystem::Broadcast => {}
            HostSystem::ClientInput
            | HostSystem::NetworkPoll
            | HostSystem::GuiFocus
            | HostSystem::RemoteInterpolation
            | HostSystem::CameraBrain
            | HostSystem::WorldSubsteps
            | HostSystem::ClientRemotes
            | HostSystem::ClientReplication
            | HostSystem::PlaceRequests
            | HostSystem::CoreRequests
            | HostSystem::ScriptCamera => {}
        }
    }
}

struct ClientPeer {
    player_id: i64,
    world: World,
    motion: MotionInbox,
    mirror: ReplicaMirror,
    frames: Vec<TraceFrame>,
    entities: EntityReplicaReport,
}

type ClientPlace = (Vec<u8>, Vec<InstanceId>);

impl ClientPeer {
    fn new(player_id: i64, server: &World, place: &ClientPlace) -> Self {
        let mut world = match serialize::load_astx_numbered(&place.0, &place.1) {
            Ok(mut arena) => {
                arena.use_client_ids();
                World::from_instance_arena(RuntimeContext::Client, arena)
                    .unwrap_or_else(|_| World::new_with_context(RuntimeContext::Client))
            }
            Err(_) => World::new_with_context(RuntimeContext::Client),
        };
        world.instances_mut().use_client_ids();
        world.set_networked(true);
        world.set_local_player_id(Some(player_id));
        world.apply_scene_snapshot(&server.scene_snapshot(), &[]);
        Self {
            player_id,
            world,
            motion: MotionInbox::new(),
            mirror: ReplicaMirror::new(),
            frames: Vec::new(),
            entities: EntityReplicaReport::default(),
        }
    }

    fn owned_reports(&self) -> Vec<BodyState> {
        self.world
            .replicated_bodies()
            .into_iter()
            .filter(|body| body.owner == NetworkOwner::Player(self.player_id))
            .collect()
    }
}

impl SimulationScenario {
    pub fn run_distributed(&self) -> Result<DistributedTrace> {
        if self.version != 1 {
            return Err(anyhow!(
                "unsupported simulation scenario version {}",
                self.version
            ));
        }
        if self.sample_every == 0 {
            return Err(anyhow!("simulation scenario sample_every must be non-zero"));
        }
        if self.players.is_empty() {
            return Err(anyhow!(
                "simulation scenario {} declares no players; a distributed run needs at least one",
                self.name
            ));
        }
        let tracked: BTreeSet<&str> = self.tracked.iter().map(String::as_str).collect();
        let (server, scripts) = self.build_world()?;
        let place: ClientPlace = {
            let world = server.borrow();
            let arena = world.instances();
            let copy = serialize::save_astx(arena)
                .map_err(|error| anyhow!("the scene's place does not save: {error:?}"))
                .and_then(|bytes| {
                    serialize::load_astx_numbered(&bytes, &serialize::instance_ids(arena))
                        .map_err(|error| anyhow!("the scene's place does not load: {error:?}"))
                })?;
            game::client_place_of(copy).map_err(|error| anyhow!(error))?
        };
        let mut publisher = ReplicaPublisher::new();
        publisher.set_content(&place.1);
        let mut instances = InstancePublisher::new();
        instances.set_content(&place.0, &place.1);
        server
            .borrow_mut()
            .entities_mut()
            .publisher_mut()
            .activate();
        let entity_budget = crate::entities::net::SERVER_BYTES_PER_SECOND / REPLICATION_HZ as usize;
        let join_tick = |index: usize| self.join_ticks.get(index).copied().unwrap_or(0);

        let join = |index: usize, publisher: &mut ReplicaPublisher| {
            let mut peer = ClientPeer::new(player_id(index), &server.borrow(), &place);
            let update = publisher.join(&server.borrow(), peer.player_id);
            let _ = peer.mirror.apply(&mut peer.world, peer.player_id, update);
            peer
        };
        let mut clients: Vec<Option<ClientPeer>> = (0..self.players.len())
            .map(|index| (join_tick(index) == 0).then(|| join(index, &mut publisher)))
            .collect();

        let mut server_frames = vec![server.borrow().capture_trace_frame(0, &tracked)];
        for client in clients.iter_mut().flatten() {
            client
                .frames
                .push(client.world.capture_trace_frame(0, &tracked));
        }

        let (mut server_frame_ms, mut entity_publish_ms) = (Vec::new(), Vec::new());
        let dt = 1.0 / TRACE_HZ as f32;
        let divisor = (TRACE_HZ / REPLICATION_HZ).max(1) as u64;
        for tick in 1..=self.duration_ticks {
            for (index, slot) in clients.iter_mut().enumerate() {
                if slot.is_none() && join_tick(index) == tick {
                    let mut peer = join(index, &mut publisher);
                    peer.frames
                        .push(peer.world.capture_trace_frame(tick, &tracked));
                    *slot = Some(peer);
                }
            }
            let mut joined: Vec<ClientPeer> = Vec::new();
            let mut order: Vec<usize> = Vec::new();
            for (index, slot) in clients.iter_mut().enumerate() {
                if let Some(peer) = slot.take() {
                    order.push(index);
                    joined.push(peer);
                }
            }
            let mut frame =
                Frame::new(dt, Role::Server).with_world_step(dt, SimulationAuthority::Server);
            let started = asterune_platform::time::Instant::now();
            run_frame(
                &mut ServerPeer {
                    scripts: &scripts,
                    clients: &mut joined,
                },
                &mut frame,
            );
            server_frame_ms.push(started.elapsed().as_secs_f32() * 1000.0);

            let settings = server.borrow().simulation_settings();
            for client in &mut joined {
                if client.world.simulation_settings() != settings {
                    client
                        .world
                        .set_simulation_settings(settings)
                        .map_err(anyhow::Error::msg)?;
                }
                client.world.step_owned(dt, client.player_id);
                client.world.interpolate_remote(dt, Some(client.player_id));
                for phase in SystemPhase::ALL {
                    client.world.run_entity_phase(phase, dt);
                }
                client.entities.seconds += dt;
            }

            if u64::from(tick).is_multiple_of(divisor) {
                replicate_instances(&server.borrow(), &mut instances, &mut joined);
                let ms = replicate_entities(&mut server.borrow_mut(), &mut joined, entity_budget)?;
                entity_publish_ms.push(ms);
                let output = publisher.pass(&mut server.borrow_mut());
                for client in &mut joined {
                    let update = output.for_player(client.player_id);
                    if !update.is_empty() {
                        let _ = client
                            .mirror
                            .apply(&mut client.world, client.player_id, update);
                    }
                    client.mirror.parts_arrived();
                    let _ = client.mirror.retry(&mut client.world, client.player_id);
                }
                for client in &joined {
                    apply_owned_reports(&mut server.borrow_mut(), &client.owned_reports());
                }
            }
            let hz = if settings.motion_rate == 0 {
                REPLICATION_HZ
            } else {
                u32::from(settings.motion_rate)
            };
            let clock = u64::from(asterune_game_protocol::SERVER_TICK_RATE);
            let broadcast = u64::from(tick) * clock / u64::from(TRACE_HZ);
            let prior = u64::from(tick - 1) * clock / u64::from(TRACE_HZ);
            if broadcast != prior && broadcast * u64::from(hz) % clock < u64::from(hz) {
                let motion: Vec<_> = server
                    .borrow()
                    .replicated_bodies()
                    .iter()
                    .map(BodyState::to_motion)
                    .collect();
                for client in &mut joined {
                    let local = NetworkOwner::Player(client.player_id);
                    for report in &motion {
                        client
                            .motion
                            .receive(&mut client.world, local, true, broadcast, report);
                    }
                }
            }

            if tick % self.sample_every == 0 || tick == self.duration_ticks {
                server_frames.push(server.borrow().capture_trace_frame(tick, &tracked));
                for client in &mut joined {
                    client
                        .frames
                        .push(client.world.capture_trace_frame(tick, &tracked));
                }
            }
            for (index, peer) in order.into_iter().zip(joined) {
                clients[index] = Some(peer);
            }
        }

        let trace = |frames| SimulationTrace {
            version: 1,
            scene: self.name.clone(),
            hz: TRACE_HZ,
            frames,
        };
        let mut clients: Vec<ClientPeer> = clients.into_iter().flatten().collect();
        for client in &mut clients {
            entity_agreement(&server.borrow(), client);
        }
        let entities = clients
            .iter()
            .map(|client| client.entities.clone())
            .collect();
        let mut replicas = vec![replica::digest(&server.borrow())];
        replicas.extend(clients.iter().map(|client| replica::digest(&client.world)));
        Ok(DistributedTrace {
            server: trace(server_frames),
            clients: clients
                .into_iter()
                .map(|client| trace(client.frames))
                .collect(),
            replicas,
            entities,
            server_frame_ms,
            entity_publish_ms,
        })
    }
}

fn replicate_entities(
    server: &mut World,
    clients: &mut [ClientPeer],
    budget: usize,
) -> Result<f32> {
    let started = asterune_platform::time::Instant::now();
    let foliage = server.entities_mut().publisher_mut().take_foliage_payload();
    let requests: Vec<(i64, Option<glam::Vec3>)> = clients
        .iter()
        .map(|client| {
            let focus = server.focus_position(client.player_id);
            (client.player_id, focus)
        })
        .collect();
    let payloads = server.entities_mut().publish_all(&requests, budget);
    let ms = started.elapsed().as_secs_f32() * 1000.0;
    for (client, mut payload) in clients.iter_mut().zip(payloads) {
        payload.extend_from_slice(&foliage);
        if payload.is_empty() {
            continue;
        }
        client.entities.bytes += payload.len() as u64;
        client.entities.largest_pass = client.entities.largest_pass.max(payload.len());
        let root = client.world.world_root_id();
        let entities = client.world.entities_mut();
        let owner = entities.owner_for(root);
        entities
            .apply_payload(&payload, owner)
            .map_err(|error| anyhow!("client {}: {error}", client.player_id))?;
    }
    Ok(ms)
}

fn entity_agreement(server: &World, client: &mut ClientPeer) {
    use crate::entities::Transform;
    use crate::entities::storage::Cell;
    let report = &mut client.entities;
    let held = client.world.entities();
    report.mirrored = held.mirror().len();
    let Some(focus) = server.focus_position(client.player_id) else {
        return;
    };
    let entities = server.entities();
    let (ids, f) = (entities.ids(), entities.fields());
    let world = entities.world();
    let home = Cell::of(focus, crate::entities::CELL_SIZE);
    let mut query = world.read_query(&[ids.replicated, ids.transform], &[]);
    query.for_each_chunk_ref(world, |chunk| {
        if chunk.cell() != home {
            return;
        }
        for (id, position) in chunk.read(f.replicated).iter().zip(chunk.read(f.position)) {
            report.server_near += 1;
            let Some(mine) = held
                .mirror()
                .get(*id)
                .and_then(|entity| held.world().get::<Transform>(entity))
            else {
                continue;
            };
            report.mirrored_near += 1;
            report.max_error = report.max_error.max(mine.position.distance(*position));
        }
    });
}

fn player_id(index: usize) -> i64 {
    index as i64 + 1
}

fn replicate_instances(
    server: &World,
    publisher: &mut InstancePublisher,
    clients: &mut [ClientPeer],
) {
    let players: Vec<i64> = clients.iter().map(|client| client.player_id).collect();
    for (player, batches) in publisher.pass(server, &players) {
        let Some(client) = clients.iter_mut().find(|client| client.player_id == player) else {
            continue;
        };
        for batch in batches {
            let destroyed: Vec<u64> = batch
                .updates
                .iter()
                .filter_map(|update| match update {
                    asterune_game_protocol::InstanceUpdate::Destroy { id } => Some(*id),
                    _ => None,
                })
                .collect();
            let _ =
                client
                    .world
                    .apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            if !destroyed.is_empty() {
                client.mirror.forget(&destroyed);
                for id in &destroyed {
                    client.world.clear_remote_motion(*id);
                    client.motion.forget(*id);
                }
            }
        }
        let local = NetworkOwner::Player(client.player_id);
        client.motion.retry(&mut client.world, local, true);
    }
}

fn apply_owned_reports(server: &mut World, reports: &[BodyState]) {
    for report in reports {
        let Some(body) = server.body_state(report.id) else {
            continue;
        };
        if body.owner != report.owner
            || body.epoch != report.epoch
            || body.topology != report.topology
        {
            continue;
        }
        if report.world.position.distance(body.world.position) > OWNED_PART_MAX_STEP
            || report.linear.length() > OWNED_PART_MAX_VELOCITY
            || report.angular.length() > OWNED_PART_MAX_VELOCITY
        {
            continue;
        }
        server.apply_body_motion(report.id, report.world, report.linear, report.angular);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_motion_uses_server_time_and_delay() {
        let scene: SimulationScenario = serde_json::from_value(serde_json::json!({
            "version": 1,
            "name": "delayed ball",
            "duration_ticks": 240,
            "sample_every": 240,
            "tracked": ["Ball"],
            "players": [[0.0, 3.0, 0.0], [10.0, 3.0, 0.0]],
            "setup_astra": r#"
                game:GetService("Replication"):SetSimulationSettings({
                    motionRate = 30, interpolationDelayMs = 200,
                })
                local ball = Object.ball({Name = "Ball", Position = Vector3.new(0, 10, 0), Parent = world})
                local body = ball:GetComponent(RigidBody)
                body.GravityScale = 0
                body.LinearVelocity = Vector3.new(4, 0, 0)
            "#
        })).unwrap();
        let trace = scene.run_distributed().unwrap();
        let x = |peer: &SimulationTrace| {
            peer.frames
                .last()
                .unwrap()
                .parts
                .iter()
                .find(|part| part.name == "Ball")
                .unwrap()
                .position[0]
        };
        assert!((x(&trace.server) - 4.0).abs() < 0.05);
        assert_eq!(trace.clients.len(), 2);
        for client in &trace.clients {
            assert!((x(client) - 3.2).abs() < 0.05, "ball at {}", x(client));
        }
    }

    #[test]
    fn components_tags_attributes_replicate_to_permitted_clients() {
        let scene: SimulationScenario = serde_json::from_value(serde_json::json!({
            "version": 1,
            "name": "components",
            "duration_ticks": 240,
            "sample_every": 240,
            "tracked": ["Zombie"],
            "players": [[0.0, 3.0, 0.0], [12.0, 3.0, 0.0], [-12.0, 3.0, 0.0]],
            "join_ticks": [0, 0, 150],
            "setup_astra": r#"
                local function define(parent, name, source)
                    local definition = Instance.new("ComponentDefinition")
                    definition.Name = name
                    definition.Source = source
                    definition.Parent = parent
                    return require(definition)
                end
                local Vitality = define(game.Shared, "Vitality", [[
                    return Component.define({
                        Current = Component.number(100, { min = 0 }),
                        Max = Component.number(100),
                    })
                ]])
                local Ammo = define(game.Shared, "Ammo", [[
                    return Component.define({ Rounds = Component.integer(6) }, { replicate = "Owner" })
                ]])
                local Secret = define(game.Server, "Secret", [[
                    return Component.define({ Code = Component.string("hunter2") })
                ]])
                game:GetService("Settings").Streaming.Enabled = true
                game:GetService("Settings").Streaming.TargetRadius = 64

                local zombie = Object.block()
                zombie.Name = "Zombie"
                zombie:RemoveComponent(RigidBody)
                zombie.Position = Vector3.new(0, 20, 0)
                zombie.Parent = world
                zombie:AddComponent(Vitality)
                zombie:AddComponent(Secret)
                zombie:AddTag("Enemy")
                zombie:SetAttribute("Speed", 2)

                local far = Object.block()
                far.Name = "Far"
                far:RemoveComponent(RigidBody)
                far.Position = Vector3.new(4000, 20, 0)
                far.Parent = world
                far:AddComponent(Vitality, { Current = 5 })

                local loose = Instance.new("Folder")
                loose.Name = "Loose"
                loose.Parent = world
                loose:AddComponent(Vitality)

                local horde = Instance.new("Folder")
                horde.Name = "Horde"
                horde.Parent = world
                local ghoul = Instance.new("Object")
                ghoul.Name = "Ghoul"
                ghoul.Parent = horde
                local body = Object.block()
                body.Name = "Body"
                body:RemoveComponent(RigidBody)
                body.Position = Vector3.new(8, 20, 0)
                body.Parent = ghoul
                ghoul:AddComponent(Vitality, { Current = 70 })

                local score = Instance.new("BindableEvent")
                score.Name = "Score"
                score.Parent = world
                score:AddComponent(Vitality)

                local frames = 0
                game:GetService("Time").Update:Connect(function()
                    frames += 1
                    local health = zombie:GetComponent(Vitality)
                    health.Current = math.max(0, 100 - frames * 0.25)
                    ghoul:GetComponent(Vitality).Current = 70 - frames * 0.25
                    if frames == 120 then
                        zombie:RemoveTag("Enemy")
                        zombie:AddTag("Wounded")
                        zombie:SetAttribute("Speed", nil)
                        zombie:SetAttribute("Mood", "angry")
                    end
                    for _, player in game.Players:GetPlayers() do
                        local bodyModel = player.Controlled
                        if bodyModel and not bodyModel:HasComponent(Ammo) then
                            bodyModel:AddComponent(Ammo, { Rounds = player.UserId })
                        end
                    end
                end)
            "#,
        }))
        .unwrap();
        let trace = scene.run_distributed().unwrap();
        assert_eq!(trace.replicas.len(), 4);
        let server = &trace.replicas[0];
        let zombie = server
            .get("World.Zombie")
            .expect("the server's zombie carries its data");
        assert!(zombie.contains("Vitality{Current=40,Max=100}"), "{zombie}");
        assert!(zombie.contains("Secret{"), "{zombie}");
        assert!(zombie.contains("tags[Wounded]"), "{zombie}");
        assert!(zombie.contains("@Mood="), "{zombie}");

        for (index, client) in trace.replicas[1..].iter().enumerate() {
            let player = index + 1;
            let zombie = client
                .get("World.Zombie")
                .unwrap_or_else(|| panic!("client {player} has the zombie's data: {client:#?}"));
            assert!(
                zombie.contains("Vitality{Current=40,Max=100}"),
                "client {player}: {zombie}"
            );
            assert!(!zombie.contains("Secret"), "client {player}: {zombie}");
            assert!(
                zombie.contains("tags[Wounded]"),
                "client {player}: {zombie}"
            );
            assert!(!zombie.contains("Speed"), "client {player}: {zombie}");
            assert!(zombie.contains("@Mood="), "client {player}: {zombie}");
            assert_eq!(
                client.get("World.Far").map(String::as_str),
                Some("Vitality{Current=5,Max=100}"),
                "client {player}: streaming filters motion, not components"
            );
            assert_eq!(
                client.get("World.Loose").map(String::as_str),
                Some("Vitality{Current=100,Max=100}"),
                "client {player}: a Folder in world reaches clients"
            );
            assert_eq!(
                client.get("World.Horde.Ghoul").map(String::as_str),
                Some("Vitality{Current=10,Max=100}"),
                "client {player}: so does a Model, and its component, in the server's tree"
            );
            assert!(
                !client.contains_key("World.Score"),
                "client {player}: a component on what is not in the tree is not sent"
            );
            for other in 1..=3 {
                let body_model = client.get(&format!("World.Player{other}"));
                if other == player {
                    assert_eq!(
                        body_model.map(String::as_str),
                        Some(format!("Ammo{{Rounds={other}}}").as_str()),
                        "client {player} sees its own ammo"
                    );
                } else {
                    assert!(
                        body_model.is_none_or(|line| !line.contains("Ammo")),
                        "client {player} sees player {other}'s ammo: {body_model:?}"
                    );
                }
            }
        }
        assert!(
            trace.replicas[1..]
                .iter()
                .all(|client| client.keys().all(|path| !path.contains("Secret"))),
            "no client learned the server-only definition"
        );
    }
}
