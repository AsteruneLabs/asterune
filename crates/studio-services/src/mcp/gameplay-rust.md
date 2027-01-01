This project's gameplay is Rust (get_scene says language "rust" and lists
its code files). Gameplay is Rust code, not Script instances: a Script in a
Rust game does not run (Play refuses it unless the game adds the astra
module). list_code shows the files; read_code and write_code read and save
one (the build runs on each save); create_code makes a module, declared and
installed by its parent the way a new Script runs at once; code_problems
gives rustc's and rust-analyzer's errors with file and line. A module's
`install(app)` adds systems: functions over typed parameters (WorldEdit,
Res<T>, Events<T>) that run each frame. Build the level once in a startup
system (`app.add_startup_systems(build)`), or in Studio and find it from code
(`scene.find_first_child`, `scene.get_tagged`). Log with info!, warn! and
error!: they reach get_console with their file and line. Keep state in a
`#[asterune::state]` type inserted with `app.insert_state(..)` (it survives
a restart: with Settings › Playtesting › Restart on edit on, off by default,
each save while playing rebuilds and restarts from where it was); declare remotes with `remote! { pub struct
Hit(String, u32); }`, `scene.declare_remote(Hit)` on the server, then
`send_all`/`send_to`/`send_server` and a `Received<Hit>` parameter. Gate
side-only code with `#[cfg(asterune_server)]` / `#[cfg(asterune_client)]`.
Tests are `#[asterune::test] fn t(game: &mut TestGame)` (TestGame::from_project
starts from the project's start place, as Studio saved it); the Studio Tests panel and `asterune test` run them. playtest builds the
game first (poll its state); a failed build's errors are in get_console and
code_problems. A system's error or panic is reported with its file and line,
and the game keeps running. get_api names classes and members as Astra does;
in Rust a member is snake_case on the typed handle (part.Transparency is
`scene.part_mut(part)?.set_transparency(x)`); in a Rust game get_api's class
entries carry `rust`: each member's Rust operation and how a system reaches
its view. profile report's scopes name each system by its ID
(`game.server.score`) and each `ProfileScope::new("…")`.