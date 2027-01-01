# Flex Lab

One walkable place with a station for each kind of gameplay Astra can write:
movement presets, a dash, glide and jetpack written as a predicted custom
movement mode, gravity fields, impulses and contacts, colliders, the fixed
tick, pathfinding with costs, links and replanning, hit points of the game's
own, controlling something other than a body, input contexts, live world
views, surface shaders, post effects, editable images, mesh edits and
skinning, particle operators, PCM audio and streams, terrain jobs, scenes
instanced at run time, component collections, JSON, typed remotes and
replication audiences.

## Opening and playing it

```sh
cargo run -p asterune-studio -- open engine/dev/places/showcase/flex-lab
```

Then press Play. Set the Graphics preset to Quality or Ultra for the GPU
particle features (operators, world collision, surface emission).

You spawn at the hub, facing north. Every station has captions that show
when you walk up to them; the panel at the bottom left says what the station
you are in shows.

| Key | |
| --- | --- |
| `T` | warp menu (then `0`–`9`) |
| `H` | every key (`Input:GetBindings()`) and the contexts that are on |
| `Q` | dash |
| `G` (hold) | glide |
| `F` (hold) | jetpack, once you have fuel from the pump in the gym |
| `R` | a new body, also once you died |
| `V` | cycle the post effects: toon, night vision, underwater, off |
| `O` | your camera orthographic and back |
| `M` | hide the minimap |
| `E` | use the prompt you are next to |
| `1` `2` `3` | at the signal booth in the plaza: send typed remote messages |
| `X` | get out of the strider, or back into your own body from the spider |

A gamepad works too (stick to walk, A to jump, X to dash, triggers to glide
and fly, Y to warp), and the moves have touch buttons. The keys are actions in
`input.json`; the status line lists connected pads, and they rumble.

## The stations

The hub is in the middle; the stations sit round it (north is up on the
minimap).

| Where | Station | What it uses |
| --- | --- | --- |
| hub | Hub | minimap = `SceneFrame.ShowsWorld` + orthographic `Camera`, `CullingMask` 3 against markers with `VisibilityMask` 2 (the main camera's mask is 1); station tags placed with `Camera:WorldToViewportPoint`; the beacon's colour is set by the server every frame (generic instance replication); the floor is `Locked` (Studio won't select it) |
| north | Movement Gym | pads apply the character package's `MovementPresets` (Default, Platformer, Tactical, Skating, Parkour, LowGravity) on the client and the server; jump course; ice rink; launch pad = server `Movement:Launch`; fuel pump = six seconds in your `Abilities` component's `Fuel`; `Q`/`G`/`F` are a custom movement mode (`MovementModes.Define` in `Shared.FlexLab.Abilities`) with predicted fields |
| north-east | Gravity Park | planet with a Ball `GravityField` (the lift pad throws you into it; walk all round; the pad on top brings you down); funhouse with a Box `GravityField` pulling you onto a wall; zero-g crates (`GravityScale` 0) and feather balls (0.12); a lever that tilts the `Physics.GravityDirection` setting for eight seconds |
| east | Physics Lab | cannon (`ApplyImpulse`), sparks from `Touched`'s `ContactPoint` sized by its impulse; wheel on a hinge (`ApplyAngularImpulse`, rim speed from `GetVelocityAtPosition`); ramp with a cube that has a Sphere `Collider` (rolls) next to a plain one; a gate whose only collider is a `Trigger`; two wedges, `CollisionFidelity` Default and Box; a chain stepped in `Time.PhysicsStep` and drawn between steps with `GetFixedTick`/`GetFixedAlpha` |
| south-east | Health Arena | hit points are this game's own: a `Vitality` component and its rules in `Server.FlexLab.Vitals`; three dummies (punch them with `E`): one breaks and a new one comes, one gets up again, one is immune half the time; lava, a healing spring, a pad that makes you immune, and a checkpoint your next bodies start on (`Character.OnBody`, `Movement:StandAt`). Dying hands you a ghost light (`Player:Control`), which keeps the character package from giving you a body until you press `R` |
| south | Pathfinding Yard | a rover (a `Movement` on a shape of the game's own) that follows you with `Path:Compute` (searched off the main thread); mud costs 5× (a `NavArea` component), lava is `math.huge`; a one-way `PathfindingLink` zipline up to the lookout; the gate shuts every 12 s (or at its switch) and `AutoReplan` routes round it; `Path.Progress` follows the rover; neon dots are the waypoints |
| south-west | Robot Garage | drive the strider (`E`): `Player:Control(strider)` sends your keys to its `Movement` and your camera after it (it jumps twice); the spider is a custom rig, the scene `spider`, with its `Object:GetRigJoints()` on a board: use its plinth and you are it |
| west | Render Gallery | two monitors (`SurfaceGui` `SceneFrame`s showing the world from a perspective and an orthographic camera); holograms, a ripple pool and the arena's lava are `SurfaceShader`s (in `Materials.Shaders`) their `MaterialVariant.Shader`s point at; the life wall is an `EditableImage`; the flag is `Mesh:SetVertexPositions` every frame with `CollisionUpdates = false`; the tentacle is a skinned mesh (`BindSkin`, `AutoSkin`) with a morph target; particles: a `ParticleOperator` vortex (`ParticleEmitter.Shader`), `WorldCollision` sparks on the stairs, `EmitFromSurface` on a mesh orb; `V` runs the Environment's `ShaderEffect`s |
| north-west | Sound Stage | walk the floor piano (each note is a plucked string made in Astra, `Sound:SetPcm`); the radio streams a song written sample by sample (`Sound:CreateStream`, `AudioStream:Push`, its queue on the board); the music group is ducked by the piano's (`DuckedBy`) and sends to an echo bus (`SendTo`); the metronome schedules `Sound:PlayAt` on `Audio:GetAudioTime()` |
| far north | Terrain Garden | two buttons start `TerrainJob`s, `GenerateAsync` and `ClearRegionAsync`, whose `Progress` the board shows; one floods the plot with a `Lake`; one turns its grass to moss (`SetMaterialVariant(Grass, "Moss")` with a darker `SetMaterialColor`) |
| between hub and yard | Data Plaza | five lamps are `Scenes:Instantiate("lamp")` copies, each with a shade of its own; the button restyles them all; the chest holds a component with a list of structs, a map and an optional; the terminal round-trips JSON with `json.null`, `keepNull`, `json.array`; the signal booth sends typed remotes; the vault's gold is sent only to its `Replication` audience |

## Performance

The graphics preset still controls the main view. The minimap refreshes at
20 Hz and gallery monitors at 30 Hz, using `SceneRenderMode.Manual` and
`Redraw()`. Their camera arrow and nearby cloth, skinning and chain motion
remain at display rate; text readouts refresh at 10 Hz. SurfaceGui canvases
turn on within 28 m of the camera and turn off beyond 31 m, so
walking across that boundary does not make them flicker. The life wall
pauses while its canvas is disabled; distant cloth, skinning and chain
presentation also pause, while the fixed-tick chain simulation continues.

The renderer reuses unchanged SurfaceGui canvases. Live world pictures
invalidate them when redrawn; editable and asynchronously loaded images
continue refreshing.

For a reproducible standalone profile at 1080p, from the repository root:

```sh
cargo build --release -p asterune-engine --example play_place
cargo build --release -p asterune-game-core --features examples --example pack_game_project
python tools/engine-bench/profile-flex-lab.py target/release/examples/play_place \
  --output /path/to/results
```

The runner uses Ultra with the settings file disabled, warms up each station,
and records three ten-second samples at the hub, gallery, gym and physics
lab. Use `--windowed` for uncapped window presentation, `--place` for another
project or a packed `.astg`, and `--stations` to select stations. Reports include CPU
stages, GPU passes, scene counters, frame-time percentiles and source hashes.
Standalone results exclude Studio's editor overhead.

## Trying the network parts

A solo Play runs the server and client scripts in one place, so a few
features only show against a real server: use the Play menu's **Run 2
Clients** (or **Run Client + Server**):

- **The vault.** Only players who took the keycard are sent the gold.
- **Strict remote.** Key `3` at the signal booth sends arguments that break
  `Strict`'s types. The client doesn't declare them, so the message travels
  and the server's `Rejected` fires: the board says why. Key `2` breaks
  `Typed`, which both sides declare, so it is refused before it is sent.
- **Prediction.** The server and your client both step the dash, glide and
  jetpack; when they disagree the client is corrected, `Movement.Corrected`
  fires and the HUD says so.
- **Instance replication.** The hub beacon's light, the boards' text and the
  terminal are changed by the server and reach clients through the instance
  publisher.

## Rebuilding

The scripts and the scenes `lamp` and `spider` are ordinary project files:
change them here or in Studio. The scene `main`, the materials and the rest
that stands in the place are laid by `tools/build.astra`:

```sh
engine/dev/places/showcase/flex-lab/tools/rebuild.sh
```

A rebuild lays them again, so what was moved or added in Studio since the
last one is lost; the scripts stay.
