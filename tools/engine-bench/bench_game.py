"""The Rust game the build and restart benchmarks edit and rebuild.

`make` runs `asterune new` in a folder of its own and gives the game a
system that turns the spinners at `Spin.speed` every frame: `EDIT` changes
that constant, a body-only edit. `build` builds a role and says where its
executable is.
"""

import json
import pathlib
import subprocess

SHARED = """//! What every role runs: the spinners turn.

use asterune::prelude::*;

/// How fast spinners turn, in radians a second.
pub struct Spin {
    pub speed: f32,
}

pub fn install(app: &mut App) -> Result {
    app.insert_transient_resource(Spin { speed: 1.5 }, "configuration: each build sets its own");
    app.add_systems(Stage::BeforeSimulation, turn)?;
    Ok(())
}

fn turn(time: Res<Time>, spin: Res<Spin>, mut scene: WorldEdit) -> Result {
    let step = Transform::rotation_y(spin.speed * time.dt());
    for spinner in scene.get_tagged("Spinner").of::<Object>() {
        let mut spinner = scene.object_mut(spinner)?;
        spinner.set_transform(spinner.transform() * step)?;
    }
    Ok(())
}
"""

EDIT = ("game/src/shared.rs", "speed: 1.5", "speed: 1.{n}")


def make(cli, folder):
    game = pathlib.Path(folder) / "spin"
    subprocess.run([str(cli), "new", str(game), "--yes", "--name", "Spin"], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    (game / EDIT[0]).write_text(SHARED)
    return game


def build(cli, game, role="offline", extra=(), env=None, cwd=None):
    built = subprocess.run([str(cli), "build", str(game), "--role", role, "--json", *extra], check=True,
                           cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    return pathlib.Path(json.loads(built.stdout.strip().splitlines()[-1])["executable"])
