#![cfg(feature = "astra")]

use asterune_game_core::*;

#[path = "runtime_cases/component_definition.rs"]
mod component_definition_tests;
#[path = "runtime_cases/entities_script.rs"]
mod entities_script_tests;
#[path = "runtime_cases/instance_replica.rs"]
mod instance_replica_tests;
#[path = "runtime_cases/native.rs"]
mod native_tests;
#[path = "runtime_cases/profiler.rs"]
mod profiler_tests;
#[path = "runtime_cases/project_check.rs"]
mod project_check;
#[path = "runtime_cases/scene.rs"]
mod scene_tests;
#[path = "runtime_cases/schedule.rs"]
mod schedule_tests;
#[path = "runtime_cases/world_replica.rs"]
mod world_replica_tests;

#[cfg(feature = "physics")]
#[path = "runtime_cases/objects_fixtures.rs"]
mod objects_fixtures_tests;
#[cfg(feature = "physics")]
#[path = "runtime_cases/physics_basics.rs"]
mod physics_basics_tests;
#[cfg(feature = "physics")]
#[path = "runtime_cases/physics_multiplayer_regression.rs"]
mod physics_multiplayer_regression_tests;
#[cfg(all(feature = "terrain", feature = "physics"))]
#[path = "runtime_cases/terrain.rs"]
mod terrain;
#[cfg(feature = "physics")]
#[path = "runtime_cases/triggers.rs"]
mod triggers;
