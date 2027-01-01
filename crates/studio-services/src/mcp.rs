pub mod clients;
pub mod session;
#[cfg(test)]
mod tests;
mod transport;

use std::io::{BufRead, Read, Write};

use serde_json::{Value, json};
pub use transport::{Announcement, BridgeConfig, BridgeStatus, Target, run_stdio};
#[doc(hidden)]
pub use transport::{Bridge, Reply};

const VERSION: &str = "2025-06-18";
pub(crate) const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const GUIDE: &str = include_str!("mcp/guide.md");
const GAMEPLAY_ASTRA: &str = include_str!("mcp/gameplay-astra.md");
const GAMEPLAY_RUST: &str = include_str!("mcp/gameplay-rust.md");

pub(crate) fn guide(language: Option<&str>) -> String {
    let gameplay = match language {
        Some("rust") => GAMEPLAY_RUST.to_owned(),
        Some("astra") => GAMEPLAY_ASTRA.to_owned(),
        _ => format!("{GAMEPLAY_ASTRA}\n\n{GAMEPLAY_RUST}"),
    };
    GUIDE.replace("{{gameplay}}", gameplay.trim_end())
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
}
fn tool(name: &str, description: &str, schema: Value, read_only: bool) -> Value {
    json!({"name":name,"description":description,"inputSchema":schema,
        "annotations":{"readOnlyHint":read_only,"destructiveHint":!read_only,"openWorldHint":false}})
}
fn operations_schema() -> Value {
    let reference = json!({"oneOf":[{"type":"integer","minimum":1},{"type":"string","minLength":1,"maxLength":128}]});
    let key = json!({"type":"string","minLength":1,"maxLength":128});
    let properties = json!({"type":"object","description":"Property names and values from get_instance; a component's field is Kind.Field (Geometry.Size, Renderable.Color, Collider.Sensor); Source accepts Astra text."});
    use asterune_game_core::instance::object::{ComponentKind, RECIPES};
    let recipe_names: Vec<&str> = RECIPES.iter().map(|recipe| recipe.key).collect();
    let recipe_help: Vec<String> = RECIPES
        .iter()
        .map(|recipe| format!("{} ({})", recipe.key, recipe.summary.to_lowercase()))
        .collect();
    let recipes = json!({"type":"string","enum":recipe_names,"description":format!("Preset Object recipe (defaults to recipe name if name is omitted): {}. Shape recipes include Geometry, Renderable, Collider, and RigidBody.", recipe_help.join("; "))});
    let kind_names: Vec<&str> = ComponentKind::ALL.iter().map(|kind| kind.name()).collect();
    let kinds = json!({"type":"array","items":{"type":"string","minLength":1,"maxLength":128},"maxItems":ComponentKind::COUNT,"uniqueItems":true,"description":format!("Component names: built-in ({}), or defined by the project or its packages (e.g. SpawnPoint, KillVolume, FirstPersonBody from @asterune/character). Required dependencies are added with them.", kind_names.join(", "))});
    json!({"oneOf":[
        object(json!({"op":{"type":"string","enum":["create"]},"class":{"type":"string"},"recipe":recipes,"physics":{"type":"string","enum":["Static","Dynamic","Kinematic"],"description":"Physics mode for recipe objects. Static omits the RigidBody component."},"components":kinds,"parent":reference,"name":{"type":"string"},"properties":properties,"key":key}), &["op","class"]),
        object(json!({"op":{"type":"string","enum":["component"]},"id":reference,"add":kinds,"remove":kinds}), &["op","id"]),
        object(json!({"op":{"type":"string","enum":["set"]},"id":reference,"properties":properties}), &["op","id","properties"]),
        object(json!({"op":{"type":"string","enum":["delete"]},"id":reference}), &["op","id"]),
        object(json!({"op":{"type":"string","enum":["duplicate"]},"id":reference,"key":key}), &["op","id"]),
        object(json!({"op":{"type":"string","enum":["reparent"]},"id":reference,"parent":reference}), &["op","id","parent"])
    ]})
}
pub(crate) fn tools() -> Vec<Value> {
    let id = json!({"type":"integer","minimum":1});
    let text = json!({"type":"string","maxLength":262144});
    let ids = json!({"type":"array","items":id,"maxItems":256,"uniqueItems":true});
    vec![
        tool(
            "get_scene",
            "Inspect the open project's name, dirty state, selection, and paginated instance hierarchy. Instance IDs are stable within the open document; re-inspect after reload. Scene instances carry linked={source, missing} (source: scene key; missing: true if the source scene failed to load, preserving serialized state); edits inside a scene instance are stored as overrides on save. packages lists project packages from asterune.json with version, source, features, scenes (@scope/name:key), copies (ejected scripts), and off (disabled scripts). Manage package scripts via the packages tool (eject, off/on, feature). Built-in EngineUI subtrees are omitted from unfiltered listings unless modified; use query to inspect them.",
            object(
                json!({"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":500},"query":{"type":"string","maxLength":256}}),
                &[],
            ),
            true,
        ),
        tool(
            "get_instance",
            "Read an instance, its children, editable property metadata (types, ranges, options), attributes, and script source. Positions and sizes are in meters; Rotation is XYZ Euler degrees; colors are RGB 0..255. linked is null or describes the containing scene instance: copy (root instance id), source (scene key), inside (true for descendants of the root), and missing (true if source failed to load).",
            object(json!({"id":id}), &["id"]),
            true,
        ),
        tool(
            "get_api",
            "Inspect the engine Astra API: classes, enums, dataTypes (including built-in components), globals, and types (table shapes and settings by category). query searches names and docs across all kinds or a given kind (\"look vector\", \"Camera.Transform\"), paged by limit (default 40) and offset. name returns an exact entry with member signatures (classes omit base Instance members; query name=\"Instance\" for those). name with member returns full docs for that member. With no filters, lists all names of kind (default: classes).",
            object(
                json!({"kind":{"type":"string","enum":["classes","enums","dataTypes","globals","types"]},"name":{"type":"string","maxLength":128},"member":{"type":"string","maxLength":128},"query":{"type":"string","minLength":1,"maxLength":128},"limit":{"type":"integer","minimum":1,"maximum":200},"offset":{"type":"integer","minimum":0}}),
                &[],
            ),
            true,
        ),
        tool(
            "edit_scene",
            "Atomically build/edit a scene in one undo step. Up to 256 operations: create {class,recipe?,physics?,components?,parent?,name?,properties?,key?}, component {id,add?,remove?}, set {id,properties}, delete {id}, duplicate {id,key?}, reparent {id,parent}. Spatial things are class Object: a shape recipe (Block, Ball, …) gives it Geometry, Renderable, Collider and a RigidBody; physics:\"Static\" makes it without one, or remove RigidBody later (component {remove:[\"RigidBody\"]}). Component fields are Kind.Field properties. Use a prior operation's key as an id/parent string. Properties use get_instance's exact names and types, including Source for scripts. Default insertion uses Studio's service routing. Returns operation IDs. No changes are committed on failure.",
            object(
                json!({"label":{"type":"string","minLength":1,"maxLength":120},"operations":{"type":"array","minItems":1,"maxItems":256,"items":operations_schema()}}),
                &["label", "operations"],
            ),
            false,
        ),
        tool(
            "execute_astra",
            "Procedurally construct or inspect the live scene with the engine's Astra API (Instance.new, Vector3, Transform, Enum, game, world). Runs synchronously on an isolated copy; success commits one undo step. Errors, timeouts, yields, or deferred work discard the copy. No simulation or automatic place-script execution. print/warn return output. Use saved Script/ModuleScript Source for gameplay. VM memory and work limits apply: budget sets the time limit in seconds (1..100, default 10); increase it for large builds.",
            object(
                json!({"code":text,"label":{"type":"string","minLength":1,"maxLength":120},"budget":{"type":"number","minimum":1,"maximum":100}}),
                &["code", "label"],
            ),
            false,
        ),
        tool(
            "select_instances",
            "Select instances in the live Explorer and viewport. An empty array clears selection.",
            object(json!({"ids":ids}), &["ids"]),
            false,
        ),
        tool(
            "render_scene",
            "Return an offscreen PNG preview rendered from the current unsaved scene. Optional ids frame specific instances; otherwise frames the entire scene. Views: Perspective, Front, Back, Left, Right, Top, Bottom. camera {eye:[x,y,z], focus:[x,y,z]} sets an explicit camera pose (recommended for large outdoor scenes). grid toggles the editor floor grid (off by default).",
            object(
                json!({"ids":ids,"view":{"type":"string","enum":["Perspective","Front","Back","Left","Right","Top","Bottom"]},"width":{"type":"integer","minimum":64,"maximum":1280},"height":{"type":"integer","minimum":64,"maximum":1280},"grid":{"type":"boolean"},"camera":{"type":"object","properties":{"eye":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"focus":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3}},"required":["eye","focus"]}}),
                &[],
            ),
            true,
        ),
        tool(
            "analyze_script",
            "Compile Astra source and return syntax diagnostics without running it.",
            object(json!({"source":text}), &["source"]),
            true,
        ),
        tool(
            "list_code",
            "List code files for a Rust project: package manifests, modules (path, kind, execution side: shared, client, or server), and auxiliary files. Returns an empty list for Astra projects.",
            object(json!({}), &[]),
            true,
        ),
        tool(
            "read_code",
            "Read a Rust project file by relative path (e.g. game/src/server.rs), including unsaved editor buffer changes.",
            object(
                json!({"path":{"type":"string","minLength":1,"maxLength":512}}),
                &["path"],
            ),
            true,
        ),
        tool(
            "write_code",
            "Write text to an existing Rust project file (e.g. game/src/server.rs) and trigger a background rebuild. Inspect build diagnostics with code_problems or get_console. Use create_code to add a new module.",
            object(
                json!({"path":{"type":"string","minLength":1,"maxLength":512},"text":text}),
                &["path", "text"],
            ),
            false,
        ),
        tool(
            "create_code",
            "Create a new Rust module inside parent (a module path such as game/src/server.rs, or game/src for the crate root), scaffolding an install function and wiring mod declaration and registration in the parent. Returns the created file path.",
            object(
                json!({"parent":{"type":"string","minLength":1,"maxLength":512},"name":{"type":"string","minLength":1,"maxLength":128}}),
                &["parent", "name"],
            ),
            false,
        ),
        tool(
            "code_problems",
            "Return Rust compiler/analyzer errors and warnings by file with line and column (from rust-analyzer when active, otherwise the last rustc build). Pass path to filter to a single file.",
            object(
                json!({"path":{"type":"string","minLength":1,"maxLength":512}}),
                &[],
            ),
            true,
        ),
        tool(
            "get_console",
            "Read recent Studio/playtest output without consuming the editor's console events. Use after as a cursor; reports when older output was dropped.",
            object(json!({"after":{"type":"integer","minimum":0}}), &[]),
            true,
        ),
        tool(
            "playtest",
            "Start an engine playtest of the unsaved document, stop it, or inspect its running state. Starts in the open scene, with scenes opened via open_beside loaded alongside it as Scenes:Load would. A Rust game builds first in the background: start returns building state (task, progress, stage) with running=false until launch, so poll state; build errors appear in get_console. stop while building cancels the build. Use get_console for output and errors.",
            object(
                json!({"action":{"type":"string","enum":["start","stop","state"]}}),
                &["action"],
            ),
            false,
        ),
        tool(
            "inspect_game",
            "Pause and inspect a running playtest (started via playtest). state: each process's clock (frames simulated, world time, paused, speed). pause / resume; step (advance frames then pause); speed (value 0.05..4). tree: live instance hierarchy snapshot matching Explorer (open: ids to expand). get: properties and component fields for id. set: modify a running instance (id, name, value as in edit_scene: a property, a component field component:Name.field, an attribute attribute:Name with null to remove, or Tags list). process selects a client (Client, Client 2...; defaults to first client). scenes: loaded scenes per process (handle, key, main, state, players, instances, loadSeconds); unload_scene / reload_scene unload or reload handle from source. Dedicated servers cannot be paused or inspected.",
            object(
                json!({
                    "action":{"type":"string","enum":["state","pause","resume","step","speed","tree","get","set","scenes","unload_scene","reload_scene"]},
                    "handle":{"type":"integer","minimum":1},
                    "process":{"type":"string","minLength":1,"maxLength":64},
                    "frames":{"type":"integer","minimum":1,"maximum":600},
                    "value":{},
                    "open":{"type":"array","items":{"type":"integer"}},
                    "id":{"type":"integer","minimum":1},
                    "name":{"type":"string","minLength":1,"maxLength":128},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "profile",
            "Profile playtests. record/stop toggle recording (a playtest started while recording is profiled from its first frame; start one with playtest). report summarizes recorded data: frame rate, frame-time percentiles, hitches, time by category and by stage, and from sampled Astra the costliest scripts, functions, lines, and debug.profilebegin scopes. frame inspects one frame (the worst when frame is omitted). seconds limits a report to the most recent window; source selects a process (Client, Server, Client 2...) or an opened capture.",
            object(
                json!({
                    "action":{"type":"string","enum":["record","stop","state","report","frame","clear"]},
                    "source":{"type":"string","minLength":1,"maxLength":128},
                    "seconds":{"type":"number","minimum":0.5,"maximum":900},
                    "frame":{"type":"integer","minimum":1},
                    "budgetFps":{"type":"number","minimum":10,"maximum":500},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "terrain",
            "Edit World.Terrain (voxel terrain with 0.5m base resolution and 0.25m detail). state: terrain bounds, materials, and biome names. generate: replace terrain in min..max using seed, biomes, biomeSize, amplitude, seaLevel (0..0.8 of box height), and caves. sculpt: apply brush op (Add/Subtract/Grow/Erode/Smooth/Flatten/Paint/Replace) along points (meters) with radius, shape (Sphere/Cube/Cylinder), strength, falloff (0..1), material, and from (for Replace). region: run fill/clear/replace/smooth/rotate/mirror over min..max. clear: reset terrain. features: list water bodies, terrain-shaping Objects, and spilling lakes. TerrainStamp Objects (via edit_scene recipe TerrainStamp) add movable hills, mountains, ridges, mesas, craters, or heightmaps. water: lay generates drainage rivers and lakes (rivers max count, leastLand minimum catchment in m², seaLevel in meters); river/lake/sea create Water component Objects. materials: configure terrain layers and procedural splat rules (slope, height, flow, sediment) via layer, removeLayer, and rules. Each edit is a single undo step.",
            object(
                json!({
                    "action":{"type":"string","enum":["state","generate","sculpt","region","clear","features","water","materials"]},
                    "min":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "max":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "points":{"type":"array","items":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"minItems":1,"maxItems":512},
                    "op":{"type":"string","enum":["Add","Subtract","Grow","Erode","Smooth","Flatten","Paint","Replace"]},
                    "region":{"type":"string","enum":["fill","clear","replace","smooth","rotate","mirror"]},
                    "radius":{"type":"number","minimum":0.5,"maximum":512},
                    "shape":{"type":"string","enum":["Sphere","Cube","Cylinder"]},
                    "strength":{"type":"number","minimum":0,"maximum":1},
                    "falloff":{"type":"number","minimum":0,"maximum":1},
                    "material":{"type":"string","maxLength":32},
                    "from":{"type":"string","maxLength":32},
                    "seed":{"type":"integer","minimum":1},
                    "biomes":{"type":"array","items":{"type":"string","maxLength":32},"maxItems":16},
                    "biomeSize":{"type":"number","minimum":32,"maximum":8192},
                    "amplitude":{"type":"number","minimum":0.1,"maximum":4},
                    "seaLevel":{"type":"number","description":"Normalized box height (0..0.8) for generate; elevation in meters for water lay."},
                    "caves":{"type":"boolean"},
                    "erosion":{"type":"number","minimum":0,"maximum":1,"description":"Hydraulic erosion intensity for generate (default 0.7)."},
                    "water":{"type":"string","enum":["lay","river","lake","sea"]},
                    "point":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "width":{"type":"number","minimum":0.5,"maximum":400},
                    "level":{"type":"number"},
                    "rivers":{"type":"integer","minimum":0,"maximum":64},
                    "leastLand":{"type":"number","minimum":100},
                    "layer":{"type":"object","properties":{
                        "name":{"type":"string","maxLength":64},
                        "material":{"type":"string","maxLength":32,"description":"Built-in material name."},
                        "variant":{"type":"string","maxLength":128,"description":"MaterialVariant asset reference."},
                        "color":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3,"description":"RGB color in 0..1."},
                        "ruggedness":{"type":"number","minimum":0,"maximum":3,"description":"Displacement amplitude on steep faces, in meters."},
                    },"required":["name","material"]},
                    "removeLayer":{"type":"string","maxLength":64},
                    "rules":{"type":"array","maxItems":64,"description":"Ordered splat rules; later rules override earlier ones.","items":{"type":"object","properties":{
                        "material":{"type":"string","maxLength":64},
                        "over":{"type":"array","items":{"type":"string","maxLength":64},"description":"Restrict rule to these underlying materials."},
                        "slope":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Slope range in degrees from horizontal."},
                        "height":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Elevation range in meters."},
                        "flow":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Water flow range (0..1)."},
                        "sediment":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Sediment accumulation range (0..1)."},
                        "softness":{"type":"number","minimum":0,"maximum":1},
                        "breakup":{"type":"number","minimum":0,"maximum":1},
                    },"required":["material"]}},
                    "background":{"type":"boolean","description":"generate and region only: run as a Studio background task and return {pending, task} immediately (poll with tasks)."},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "commands",
            "Studio commands: every tool in the Tools panel, ribbon, menus, command palette, and plugins, by id. list: each id, title, and whether it can run now (and why not), optionally matching query; Studio refreshes the list every two seconds. run: runs id on target (e.g. a view mode number for preferences.renderView, a level or -1 for viewport.lod, a preset name for viewport.view, \"Union\" for modelling.combine) on Studio's next frame as one undo step when it edits; returns a request ID. results: outcomes of recent runs (succeeded or refusal reason).",
            object(
                json!({
                    "action":{"type":"string","enum":["list","run","results"]},
                    "id":{"type":"string","minLength":1,"maxLength":128},
                    "target":{"description":"The command's argument, as JSON."},
                    "query":{"type":"string","maxLength":128},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "inspect",
            "Read the Inspector view for a subject (omit subject for the current Inspector target): an instance (instance:12), a component (instance:12/Renderable), an asset (asset://Materials/Paint), a texture graph node or output (asset://T/Bricks.texgraph#node=3, #BaseColor), a bake (asset://Bakes/Rock.bake), a generated image (generated://...), a problem (problem:<key>), a code file (code:<id>), a package (package:<row>), a task (task:<id>), a setting (setting:<page>:<id>), a Foliage type (foliage:<index>), a Curve point (point:<curve>:<index>), a keyframe (key:<keyframe>), the open scene (scene:), or another scene (scene:<key>). Returns a request ID processed on the next frame; call again with request to read the page: title, kind, detail, cards of rows (name, label, value, kind, readOnly, action), primary actions, freshness and lineage (madeFrom, usedBy, madeBy), and custom graph/curve widgets.",
            object(
                json!({
                    "subject":{"type":"string","minLength":1,"maxLength":512},
                    "request":{"type":"integer","minimum":1},
                }),
                &[],
            ),
            true,
        ),
        tool(
            "act",
            "Acts on a subject as the Inspector would, on Studio's next frame, as one undo step when it edits (read the outcome with commands action results). verb focus: shows it in the Inspector (instances are selected). open: opens it with its default opener (a script in the editor, a graph in its panel, an image in the 2D view). set: sets the row name of its page to value. press: presses the button on row name. action: runs a primary action by name (listed by inspect).",
            object(
                json!({
                    "subject":{"type":"string","minLength":1,"maxLength":512},
                    "verb":{"type":"string","enum":["focus","open","set","press","action"]},
                    "name":{"type":"string","minLength":1,"maxLength":256},
                    "value":{"description":"set: the row's new value, as JSON."},
                }),
                &["subject", "verb"],
            ),
            false,
        ),
        tool(
            "texture_graph",
            "Texture graphs: procedural .texgraph assets whose outputs work anywhere an image texture is accepted (asset://TextureGraphs/Rock.texgraph#BaseColor, with ?Name=value parameters, ?seed=N and ?size=N per use). path opens a graph (all actions except nodes and create operate on the open graph). nodes: every node kind, its inputs, and defaults. view: the graph (nodes with values, wires, thumbnails, issues; parameters; outputs; exports and staleness). create: a new graph under assets (name, folder, template Material or Blank), opened. edit: atomic batch of edits as one undo step: op add {kind, at [x,y], values?, from?}, remove {ids}, move {moves [{id, at}]}, set {id, name, value} (value {parameter} binds a parameter), connect {from, to, input}, disconnect {to, input}, duplicate {ids}, settings {width?, height?, seed?}, addParameter {name, default, min?, max?}, removeParameter {name}, setParameter {name, rename?, default?, min?, max?}, expose {id, name, parameter?}, unexpose {id, name}. export: outputs (all when omitted) to image files, format Png, Exr, Bc1, Bc3, Bc4, Bc5, or Auto. apply: assign outputs to Objects' surface maps (BaseColor → ColorMap, Normal → NormalMap, Roughness → RoughnessMap...), ids or selection. show: open a node's output in the 2D view. uses: graphs referenced by instance id and its parameter values. setUse: set a parameter on one use (id, path, name, value; null for default). Colors are RGBA 0..1.",
            object(
                json!({
                    "action":{"type":"string","enum":["nodes","view","create","edit","export","apply","show","uses","setUse"]},
                    "path":{"type":"string","minLength":1,"maxLength":512},
                    "name":{"type":"string","minLength":1,"maxLength":128},
                    "folder":{"type":"string","maxLength":256},
                    "template":{"type":"string","enum":["Material","Blank"]},
                    "label":{"type":"string","maxLength":128},
                    "edits":{"type":"array","items":{"type":"object"},"maxItems":512},
                    "outputs":{"type":"array","items":{"type":"string","maxLength":128},"maxItems":64},
                    "format":{"type":"string","enum":["Png","Exr","Bc1","Bc3","Bc4","Bc5","Auto"]},
                    "ids":{"type":"array","items":{"type":"integer","minimum":1},"maxItems":512},
                    "id":{"type":"integer","minimum":1},
                    "node":{"type":"integer","minimum":1},
                    "value":{"description":"setUse: the parameter's value, as JSON (null for the graph's default)."},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "bake",
            "Bakes, stored as .bake assets (asset://Bakes/Rock.bake) referencing sources by instance path and running as background tasks (see tasks). list: all bakes (sources, settings, outputs, stale/running state, problems). view: inspect one (path). maps: bake maps from a detailed mesh (high, Object id) onto a low-poly mesh (low) using its UVs: Normal (tangent space), Occlusion, Curvature, Position, Thickness, Id, plus UvMask (islands white on black) and UvIslands (unique color per island) from low's UVs alone; without high, low bakes onto itself (Occlusion, Curvature, UvMask, UvIslands). Map outputs can feed a texture graph's Image node. material: bake an Object's surface appearance (id: color, maps, vertex colors, MaterialVariant surface shader) into Color, Normal, Roughness, Metalness, Emissive, and Occlusion maps on its UVs. Both start immediately unless run is false. set: update bake settings (path; width, height, padding, maps, distance, samples, occlusionDistance, apply, low, high, target), one undo step. run: re-run a bake (path). Maps write to Images/Bakes/<name>/ and with apply (default true) assign to the low or target Object's surface maps in one undo step. Meshes from model files need Make Editable first. lightmaps: bake scene lightmaps as a background task over static opaque Objects (requires a Lightmaps component on Lighting; Renderable.LightmapScale=0 excludes an Object), quality preview or production; writes to BakedLighting/<place>/ and updates Lightmaps.BakedLighting in one undo step. lightmapStatus: baked, stale, or missing status with page and Object counts.",
            object(
                json!({
                    "action":{"type":"string","enum":["list","view","maps","material","set","run","lightmaps","lightmapStatus"]},
                    "quality":{"type":"string","enum":["preview","production"]},
                    "path":{"type":"string","minLength":1,"maxLength":512},
                    "name":{"type":"string","minLength":1,"maxLength":128},
                    "low":{"description":"maps: an Object id; set: an instance path."},
                    "high":{"description":"maps: an Object id (defaults to low); set: an instance path."},
                    "target":{"type":"string","maxLength":512},
                    "id":{"type":"integer","minimum":1},
                    "run":{"type":"boolean"},
                    "width":{"type":"integer","minimum":16,"maximum":8192},
                    "height":{"type":"integer","minimum":16,"maximum":8192},
                    "padding":{"type":"integer","minimum":0,"maximum":64},
                    "maps":{"type":"array","items":{"type":"string","maxLength":32},"maxItems":16},
                    "distance":{"type":"number","minimum":0},
                    "samples":{"type":"integer","minimum":1,"maximum":1024},
                    "occlusionDistance":{"type":"number","minimum":0},
                    "apply":{"type":"boolean"},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "fracture",
            "Fracture: splits an Object (id or current selection; a piece or guide point resolves to its parent Object) into child piece Objects with hull colliders and adds Destructible: pieces start welded and break off on impact, Explosions, or script calls (ApplyDamage, Shatter; Destructible.Broken). Configure Destructible fields (Strength, DamageRadius, BreakOnImpact, Collapse, DebrisLifetime, MaxDebris, Pattern, Pieces, Seed, InsideColor, InsideMaterial, InsideTexture) with edit_scene. view: settings, pieces, and guide points. apply: refracture with pattern Voronoi, Clustered (smaller pieces around guide points), Slices, or Points (one piece per guide point), pieces, and seed; one undo step; runs as a background task (see tasks) unless wait is true. addPoint: add a movable guide point Object at position (world coordinates in meters; defaults to Object center). preview: simulate the fracture in the viewport (full break, or amount damage at position) for seconds on a copy without modifying the scene. remove: delete the pieces and restore the original mesh. Model-file meshes need Make Editable first.",
            object(
                json!({
                    "action":{"type":"string","enum":["view","apply","preview","remove","addPoint"]},
                    "id":{"type":"integer","minimum":1},
                    "pattern":{"type":"string","enum":["Voronoi","Clustered","Slices","Points"]},
                    "pieces":{"type":"integer","minimum":1,"maximum":512},
                    "seed":{"type":"integer","minimum":0},
                    "position":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                    "wait":{"type":"boolean"},
                    "amount":{"type":"number","minimum":0},
                    "seconds":{"type":"number","minimum":0.1,"maximum":10},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "list_scenes",
            "List the open game's scenes: key (its path under scenes/), name, summary, tags, which is the start scene, which is open in the editor, and which have unsaved work.",
            object(json!({}), &[]),
            true,
        ),
        tool(
            "open_scene",
            "Make another scene of the open game the one being edited. The current scene is parked with its history and unsaved work intact. A scene not opened this session is read on a background thread: the answer has loading=true, and get_scene reports `loading` progress until `pending` is false. Instance IDs belong to one scene's world, so inspect again after switching.",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":512}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "insert_scene",
            "Insert a linked instance of another scene (key from list_scenes, e.g. props/Crate) into the open scene's root and select it (one undo step). Source scene edits propagate to all instances; local edits on the instance are saved as overrides.",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":512}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "make_scene",
            "Extract an instance (by id or current selection) and its subtree into a new scene at scenes/<key>.json (written immediately, not undoable) and replace it with a linked instance (one undo step). Use insert_scene to place additional copies.",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":512},"id":{"type":"integer","minimum":0}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "scene_overrides",
            "Inspect or modify overrides on a linked scene instance node (id). action=\"list\" (default) returns overridden properties, attribute/tag diffs, and added=true for added nodes; \"revert\" resets property to the source value (one undo step); \"apply\" writes property to the source scene file on disk (not undoable), updating all instances.",
            object(
                json!({"id":{"type":"integer","minimum":0},"action":{"type":"string","enum":["list","revert","apply"]},"property":{"type":"string","minLength":1,"maxLength":200}}),
                &["id"],
            ),
            false,
        ),
        tool(
            "edit_in_context",
            "Edit a scene instance in place (action=start with id or selection): dims the rest of the scene in the Explorer while editing descendants; done writes the instance state back to the source scene file on disk (not undoable, updates all instances, clears local overrides); discard exits in-place editing and keeps changes as local overrides.",
            object(
                json!({"action":{"type":"string","enum":["start","done","discard"]},"id":{"type":"integer","minimum":0}}),
                &["action"],
            ),
            false,
        ),
        tool(
            "open_beside",
            "Load another scene (key from list_scenes) alongside the open scene, matching runtime Scenes:Load. Its contents appear in World under a returned instance id without becoming part of the open scene. save_project writes edits back to its own files; playtest loads it alongside the active scene. list_scenes marks it with beside (instance id) and dirty. Unload with close_beside.",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":512}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "close_beside",
            "Unload a scene opened alongside the active scene (key), discarding its unsaved edits (call save_project first to keep them).",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":512}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "scene_dependencies",
            "Return the scene dependency graph: for each scene, its referenced scenes, referencing scenes, missing scene references, and dependency cycles.",
            object(json!({}), &[]),
            true,
        ),
        tool(
            "find_references",
            "Everything that names a scene (key, e.g. \"props/Crate\") or an asset (an asset:// reference): instances of it in scene files, the manifest's start, its name in the generated Assets module in Astra or Rust code (how=module), and strings that spell it (how=text); each with file and line.",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":400}}),
                &["key"],
            ),
            true,
        ),
        tool(
            "packages",
            "Manage project packages (asterune.json \"packages\", locked in asterune.lock). action=list (default): installed packages (version, source, roles, permissions, features, ejected files, overridden scenes) and available built-in packages. add: install a built-in package (name=@asterune/...), Git repo (git=<url>, optional version/tag), or local folder (path=<folder>). remove, update (name or all packages; reports overrides invalidated by the update). eject / compare: target=@scope/name:scene (copy package scene into project) or @scope/name/path (eject file override). make: extract project scenes and code into a new local package (name=@scope/name, scenes=[keys], code=[\"Shared/Folder\"]), rewriting require paths and listing dynamic requires in checkByHand. preview: compute an update without writing files (name or all; to=<version>), showing version changes, changelog, new permissions, and invalidated overrides. off / on: disable or re-enable a package script (target=@scope/name/Client/Script). feature: toggle feature=@scope/name:feature (on=true|false, scope=project or scene). Writes files immediately (not undoable).",
            object(
                json!({
                    "action":{"type":"string","enum":["list","add","remove","update","preview","eject","compare","make","off","on","feature"]},
                    "name":{"type":"string","maxLength":200},
                    "target":{"type":"string","maxLength":400},
                    "git":{"type":"string","maxLength":2000},
                    "version":{"type":"string","maxLength":100},
                    "path":{"type":"string","maxLength":2000},
                    "to":{"type":"string","maxLength":100},
                    "feature":{"type":"string","maxLength":400},
                    "on":{"type":"boolean"},
                    "scope":{"type":"string","enum":["project","scene"]},
                    "scenes":{"type":"array","items":{"type":"string","maxLength":400},"maxItems":200},
                    "code":{"type":"array","items":{"type":"string","maxLength":400},"maxItems":200}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "rename_scene",
            "Rename or move a scene from one key to another: moves its file or folder under scenes/, updates scene instances, the manifest start scene, and Assets.Scenes/assets::scenes references; string literals containing the old key are reported without modification. Requires the scene to be closed and the project saved (writes immediately, not undoable).",
            object(
                json!({"from":{"type":"string","minLength":1,"maxLength":400},"to":{"type":"string","minLength":1,"maxLength":400}}),
                &["from", "to"],
            ),
            false,
        ),
        tool(
            "delete_scene",
            "Delete a scene (key) from scenes/ on disk (immediate, not undoable). Refused if open, set as start scene, or referenced by another scene or Assets.Scenes (use find_references to inspect references).",
            object(
                json!({"key":{"type":"string","minLength":1,"maxLength":400}}),
                &["key"],
            ),
            false,
        ),
        tool(
            "unlink",
            "Unlink scene instances (by ids or current selection) into plain local content in the open scene (one undo step).",
            object(json!({"ids":ids}), &[]),
            false,
        ),
        tool(
            "list_assets",
            "List the project's own asset library: images, audio, videos, materials, light profiles (.ies) and color grades (.cube) under assets/, with their asset:// references, folders, sizes, image dimensions and each material's base Enum.Material. A property takes the reference as-is: Decal.Texture = asset://Images/signs/Exit.png, Sound.Asset = asset://Audio/door.ogg, VideoFrame.Asset = asset://Videos/intro.mp4, Renderable.MaterialAsset = asset://Materials/walls/Bricks (with Material set to the material's base), SpotLight.IesProfile = asset://Lighting/Downlight.ies, ColorGradingEffect.LookupTable = asset://Lighting/Dusk.cube (a LUT strip image works too).",
            object(
                json!({"kind":{"type":"string","enum":["image","audio","material","lightProfile","colorGrade","font"]}}),
                &[],
            ),
            true,
        ),
        tool(
            "import_assets",
            "Import image, audio, light profile (.ies), and color grade (.cube) files into the project asset library. Files are identified by content, decoded and re-encoded (images stripped of metadata and clamped to 4096px) or validated (audio: Ogg/MP3/WAV/FLAC up to 20 min; .ies and .cube parsed by engine loaders). folder is relative to the asset kind directory (e.g. ui/icons -> Images/ui/icons). Writes directly to disk (not undoable). Returns each imported asset:// URI or rejection reason.",
            object(
                json!({"paths":{"type":"array","minItems":1,"maxItems":100,"items":{"type":"string","minLength":1,"maxLength":4096}},"folder":{"type":"string","maxLength":512},"replace":{"type":"boolean"}}),
                &["paths"],
            ),
            false,
        ),
        tool(
            "import_model",
            "Import a 3D model file (glTF/GLB, OBJ, FBX, STL, PLY) into the open document as one undo step, creating a root group Object under parent (defaults to World) and importing textures into the asset library. The root group is placed at the file origin regardless of part count; parts with off-center pivots are wrapped in a pivot group at their file origin. position places the bounding-box bottom-center at that point (omitted preserves file coordinates); if parent is an Object, transforms are relative to it. scale multiplies file units (meters); fit scales the largest dimension to that length in meters. group: faithful (part per mesh, default), material (part per material), or single. up: y or z axis override. weld: vertex merge threshold in file units (defaults to a model-scaled tolerance). Skinned glTF/FBX models import as skinned meshes driven by bone Objects under an Animator, with KeyframeSequences for animations (skeleton:false imports static geometry in bind pose). Morph targets import with their weights; colliders:false omits Collider components. Unique meshes are deduplicated. Returns the root id, part count, and import report.",
            object(
                json!({"path":{"type":"string","minLength":1,"maxLength":4096},"parent":{"type":"integer","minimum":1},"position":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"scale":{"type":"number","exclusiveMinimum":0},"fit":{"type":"number","exclusiveMinimum":0},"group":{"type":"string","enum":["faithful","material","single"]},"up":{"type":"string","enum":["y","z"]},"keepTriangles":{"type":"boolean"},"materials":{"type":"boolean"},"anchored":{"type":"boolean"},"colliders":{"type":"boolean"},"skeleton":{"type":"boolean"},"weld":{"type":"number","minimum":0},"lights":{"type":"boolean"},"environment":{"type":"boolean"}}),
                &["path"],
            ),
            false,
        ),
        tool(
            "import_material",
            "Import a PBR material into the project asset library from texture map files: color (required), normal (OpenGL, +Y), roughness, metalness, occlusion, and height (white = high; derived from normal when omitted). base sets the Enum.Material for physics and audio properties. Maps are decoded and stored as PNG, and the material is compiled for validation before committing. Apply with use_asset. Not undoable.",
            object(
                json!({"name":{"type":"string","minLength":1,"maxLength":64},"base":{"type":"string","minLength":1,"maxLength":64},"maps":{"type":"object","properties":{"color":{"type":"string","maxLength":4096},"normal":{"type":"string","maxLength":4096},"roughness":{"type":"string","maxLength":4096},"metalness":{"type":"string","maxLength":4096},"occlusion":{"type":"string","maxLength":4096},"height":{"type":"string","maxLength":4096}},"required":["color"],"additionalProperties":false},"folder":{"type":"string","maxLength":512},"tiling":{"type":"number"},"replace":{"type":"boolean"}}),
                &["name", "base", "maps"],
            ),
            false,
        ),
        tool(
            "use_asset",
            "Use a library asset on instances (ids, else the selection) as one undo step: an image sets an Image/Texture/TextureId property or a Sky's six faces, becomes a Decal on a part, or an ImageLabel inside a GUI; audio sets a Sound's SoundId or adds a Sound (to Audio with nothing selected); a material is applied to every part in the targets. Returns changed and created ids.",
            object(
                json!({"path":{"type":"string","minLength":1,"maxLength":512},"ids":ids}),
                &["path"],
            ),
            false,
        ),
        tool(
            "save_project",
            "Save the current document (and all dirty scenes in a game project) via Studio persistence. Writes only modified files and returns their paths. Does not publish. Set background=true to run asynchronously as a background task; returns {pending, task} immediately (poll with tasks).",
            object(json!({"background":{"type":"boolean"}}), &[]),
            false,
        ),
        tool(
            "tasks",
            "Inspect and manage Studio background tasks (saving, terrain, imports, booleans, exports, plugins, scene loading). list returns {live, finished} entries with id, title, state (queued/running/cancelling/committing/done/failed/cancelled), progress (0..1 or null), stage, error, waitingFor, elapsed, and eta. get returns a single task with error details and logs. cancel stops a running task at a safe checkpoint (saves cannot be cancelled). Agent-started tasks have owner.kind=agent. Tools accepting background=true return {pending, task}; poll get until terminal state. stalls lists recent UI-thread stalls >= 50 ms (method, ms, ago).",
            object(
                json!({
                    "action":{"type":"string","enum":["list","get","cancel","stalls"]},
                    "id":{"type":"integer","minimum":1},
                }),
                &["action"],
            ),
            false,
        ),
        tool(
            "undo",
            "Undo the last document edit, including an entire MCP construction command.",
            object(json!({}), &[]),
            false,
        ),
        tool(
            "redo",
            "Redo the last undone document edit.",
            object(json!({}), &[]),
            false,
        ),
    ]
}

pub fn validate(name: &str, arguments: &Value) -> Result<(), String> {
    let entry = tools()
        .into_iter()
        .find(|tool| tool["name"] == name)
        .ok_or_else(|| format!("unknown tool {name}"))?;
    validate_value(arguments, &entry["inputSchema"], "arguments")
}
fn validate_value(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let fail = || format!("{path} does not match the tool input schema");
    if let Some(choices) = schema["oneOf"].as_array()
        && choices
            .iter()
            .filter(|choice| validate_value(value, choice, path).is_ok())
            .count()
            != 1
    {
        return Err(fail());
    }
    match schema["type"].as_str() {
        Some("object") => {
            let map = value.as_object().ok_or_else(fail)?;
            if let Some(required) = schema["required"].as_array() {
                for key in required {
                    if !map.contains_key(key.as_str().unwrap()) {
                        return Err(format!("{path}.{} is required", key.as_str().unwrap()));
                    }
                }
            }
            for (key, child) in map {
                if let Some(rule) = schema["properties"].get(key) {
                    validate_value(child, rule, &format!("{path}.{key}"))?;
                } else if schema["additionalProperties"] == false {
                    return Err(format!("unknown field {path}.{key}"));
                }
            }
        }
        Some("array") => {
            let values = value.as_array().ok_or_else(fail)?;
            if values.len() < schema["minItems"].as_u64().unwrap_or(0) as usize
                || values.len() > schema["maxItems"].as_u64().unwrap_or(u64::MAX) as usize
            {
                return Err(fail());
            }
            for (i, v) in values.iter().enumerate() {
                validate_value(v, &schema["items"], path)?;
                if schema["uniqueItems"] == true && values[..i].contains(v) {
                    return Err(fail());
                }
            }
        }
        Some("string") => {
            let s = value.as_str().ok_or_else(fail)?;
            if s.chars().count() < schema["minLength"].as_u64().unwrap_or(0) as usize
                || s.chars().count() > schema["maxLength"].as_u64().unwrap_or(u64::MAX) as usize
            {
                return Err(fail());
            }
        }
        Some("integer") => {
            let n = value.as_u64().ok_or_else(fail)?;
            if n < schema["minimum"].as_u64().unwrap_or(0)
                || n > schema["maximum"].as_u64().unwrap_or(u64::MAX)
            {
                return Err(fail());
            }
        }
        _ => {}
    }
    if let Some(options) = schema["enum"].as_array()
        && !options.contains(value)
    {
        return Err(fail());
    }
    Ok(())
}

#[derive(Default)]
struct Session {
    initialized: bool,
    ready: bool,
    client: Option<String>,
}
fn error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.into()}})
}
pub fn text_result(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"isError":false})
}
fn project_language(
    call: &mut impl FnMut(&str, &Value, Option<&str>) -> Result<Value, String>,
) -> Option<String> {
    let answer = call("project_language", &json!({}), None).ok()?;
    let text = answer["content"][0]["text"].as_str()?;
    let value: Value = serde_json::from_str(text).ok()?;
    value["language"].as_str().map(str::to_owned)
}

impl Session {
    fn handle(
        &mut self,
        request: Value,
        call: &mut impl FnMut(&str, &Value, Option<&str>) -> Result<Value, String>,
    ) -> Option<Value> {
        let id = request.get("id").cloned();
        if request["jsonrpc"] != "2.0"
            || !request["method"].is_string()
            || id
                .as_ref()
                .is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_u64())
        {
            return Some(error(Value::Null, -32600, "Invalid JSON-RPC request"));
        }
        let method = request["method"].as_str().unwrap();
        if id.is_none() {
            if method == "notifications/initialized" && self.initialized {
                self.ready = true;
            }
            return None;
        }
        let id = id.unwrap();
        let params = request.get("params").cloned().unwrap_or(json!({}));
        if !params.is_object() {
            return Some(error(id, -32602, "params must be an object"));
        }
        let result = match method {
            "initialize" => {
                if self.initialized {
                    return Some(error(id, -32600, "Already initialized"));
                }
                if !params["protocolVersion"].is_string()
                    || !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return Some(error(id, -32602, "Invalid initialize parameters"));
                }
                self.initialized = true;
                self.client = params["clientInfo"]["name"].as_str().map(str::to_owned);
                let language = project_language(call);
                json!({"protocolVersion":VERSION,"capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"asterune-studio","version":crate::VERSION},"instructions":guide(language.as_deref())})
            }
            "ping" => json!({}),
            _ if !self.ready => {
                return Some(error(
                    id,
                    -32000,
                    "Initialize and send notifications/initialized first",
                ));
            }
            "tools/list" => json!({"tools":tools()}),
            "resources/list" => {
                json!({"resources":[{"uri":"asterune://studio/guide","name":"Studio authoring guide","mimeType":"text/markdown","description":"Coordinate conventions, workflow, and procedural building example"}]})
            }
            "resources/read" if params["uri"] == "asterune://studio/guide" => {
                let language = project_language(call);
                json!({"contents":[{"uri":"asterune://studio/guide","mimeType":"text/markdown","text":guide(language.as_deref())}]})
            }
            "resources/read" => return Some(error(id, -32002, "Unknown resource")),
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Tool name is required"));
                };
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                if let Err(message) = validate(name, &args) {
                    return Some(error(id, -32602, message));
                }
                match call(name, &args, self.client.as_deref()) {
                    Ok(result) => result,
                    Err(message) => {
                        json!({"content":[{"type":"text","text":message}],"isError":true})
                    }
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn serve_stdio(
    mut input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(&str, &Value, Option<&str>) -> Result<Value, String>,
) -> anyhow::Result<()> {
    let mut session = Session::default();
    loop {
        let mut line = Vec::new();
        let count = input
            .by_ref()
            .take((MAX_MESSAGE + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok(());
        }
        if count > MAX_MESSAGE {
            anyhow::bail!("MCP message exceeds 4 MiB");
        }
        let response = match serde_json::from_slice(&line) {
            Ok(request) => session.handle(request, &mut call),
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}
