use crate::args::{Arg, Cmd, Flag, Group, Values, arg, option, switch};

const CLIENT: (&str, &str) = ("client", "joins a server and draws");
const SERVER: (&str, &str) = ("server", "runs the world, no window");
const OFFLINE: (&str, &str) = ("offline", "both in one process: the game alone");

const ROLES: Values = Values::Fixed(&[CLIENT, SERVER, OFFLINE, ("all", "every role")]);

const PLAY_ROLES: Values = Values::Fixed(&[OFFLINE, CLIENT, SERVER]);

const BUILD_TARGETS: Values = Values::Dynamic(build_targets);

fn build_targets() -> Vec<(String, String)> {
    let mut targets = vec![
        ("host".to_owned(), "this machine (the default)".to_owned()),
        (
            "android".to_owned(),
            "the app's native library, per ABI".to_owned(),
        ),
    ];
    targets.extend(
        asterune_build::native::desktop::Desktop::ALL
            .iter()
            .map(|desktop| (desktop.key().to_owned(), desktop.label().to_owned())),
    );
    targets
}

const ABIS: Values = Values::Fixed(&[
    ("arm64-v8a", "phones and tablets"),
    ("x86_64", "the emulator"),
]);

const TEMPLATES: Values = Values::Dynamic(crate::complete::templates);

const PLATFORMS: Values = Values::Fixed(&[
    ("desktop", "the default"),
    ("mobile", "phones and tablets"),
    ("vr", "headsets"),
    ("server", "dedicated servers"),
]);

const SHELLS: Values =
    Values::Fixed(&[("bash", ""), ("zsh", ""), ("fish", ""), ("powershell", "")]);

const DIR_HELP: &str =
    "The game's folder (default: the nearest one up from here with an asterune.json)";
const DIR_FLAG: Flag = option("dir", "dir", DIR_HELP, Values::Path);
const DIR_ARG: Arg = arg("dir", DIR_HELP, Values::Path).optional();

const SETTING_ARG: Arg = arg(
    "id",
    "The setting (Physics.Gravity, runtime.preset, ...)",
    Values::Dynamic(crate::complete::settings),
);
const MODULE_ARG: Arg = arg(
    "module",
    "The module",
    Values::Dynamic(crate::complete::modules),
);
const MODULE_TARGET: Flag = option(
    "target",
    "target",
    "One role's build",
    Values::Dynamic(crate::complete::module_targets),
);
const PIECE_ARG: Arg = arg(
    "piece",
    "@scope/name:scene or @scope/name/path",
    Values::Any,
);
const SCRIPT_ARG: Arg = arg("script", "@scope/name/Client/Script", Values::Any);
const SHADER_ARG: Arg = arg(
    "id",
    "The shader",
    Values::Dynamic(crate::complete::shaders),
);

const JSON: Flag = switch("json", "Machine-readable output: one JSON object per line");
const LOCKED: Flag = switch("locked", "Fail if Cargo.lock needs updates");
const SHIPPING: Flag = switch("shipping", "Build optimized shipping binary");

pub static COMMANDS: &[Cmd] = &[
    Cmd {
        name: "new",
        aliases: &["init"],
        group: Group::Create,
        summary: "Make a game from a template",
        about: "Makes a game: a Rust game (one gameplay package with shared, client and server \
                modules; --split makes them crates of their own) or, with --astra, an Astra game. \
                It starts from a template. At a terminal with no folder named, it asks for each.",
        args: &[arg(
            "dir",
            "Where to make it (an empty or new folder)",
            Values::Path,
        )
        .optional()],
        flags: &[
            option(
                "name",
                "title",
                "The game's title (default: the folder's name)",
                Values::Any,
            ),
            option("template", "template", "What it starts from", TEMPLATES).short('t'),
            switch("astra", "An Astra game: scripts, no Rust"),
            switch("split", "Shared, client and server as crates of their own"),
            switch("yes", "Skip prompts and use defaults").short('y'),
        ],
        examples: &[
            (
                "asterune new",
                "asks for the name, the language and the template",
            ),
            ("asterune new my-game", "a Rust game from the Baseplate"),
            ("asterune new fps --template first-person", ""),
            ("asterune new tycoon --astra --name \"My Tycoon\"", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "templates",
        group: Group::Create,
        summary: "The templates a game can start from",
        about: "All templates support both Rust and Astra.",
        flags: &[JSON],
        ..Cmd::BLANK
    },
    Cmd {
        name: "run",
        aliases: &["play"],
        group: Group::Develop,
        summary: "Build one role and play it",
        about: "Builds one role (default: offline) and runs it on the game's start scene. An Astra \
                game needs no build: it plays in Asterune Studio's player. With --watch, every \
                saved change builds again while the game plays, and the game restarts from a \
                snapshot of where it was, as Studio's Play does.",
        args: &[DIR_ARG],
        flags: &[
            option("role", "role", "The role to play", PLAY_ROLES).short('r'),
            switch(
                "watch",
                "Rebuild and restart, state kept, on every saved change",
            )
            .short('w'),
            SHIPPING,
            LOCKED,
            DIR_FLAG,
        ],
        rest: Some("game arguments"),
        examples: &[
            ("asterune run", "run the current project offline"),
            (
                "asterune run my-game --watch",
                "the edit loop: save, and it restarts where it was",
            ),
            ("asterune run --role server", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "build",
        aliases: &["b"],
        group: Group::Develop,
        summary: "Build the game's roles",
        about: "Builds the game's roles (default: all), each in its own Cargo run, with live \
                progress. --target android builds the app's native library \
                (libasterune_game.so) per ABI with the Android NDK and cargo-ndk; package it with \
                `node engine/scripts/build-android.mjs --player <export> --library <dir>`.",
        usage: &[
            "[<dir>] [--role <role>] [--shipping] [--target <platform>] [--locked] [--json]",
            "[<dir>] --target android [--abi <abi>]... [--role client|offline]",
        ],
        args: &[DIR_ARG],
        flags: &[
            option("role", "role", "The roles to build (default: all)", ROLES).short('r'),
            option(
                "target",
                "platform",
                "The platform to build for (default: host)",
                BUILD_TARGETS,
            ),
            option(
                "abi",
                "abi",
                "An Android ABI; again for more (default: both)",
                ABIS,
            ),
            SHIPPING,
            LOCKED,
            JSON,
            DIR_FLAG,
        ],
        examples: &[
            ("asterune build", "build all roles for the current project"),
            ("asterune build my-game --role offline", ""),
            (
                "asterune build --target windows-x86_64 --shipping",
                "a cross build (see asterune doctor)",
            ),
            ("asterune build --target android --abi arm64-v8a", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "check",
        group: Group::Develop,
        summary: "Check the project's files, then build every role",
        about: "Validates project files: scene parsing, instance references, unique IDs, class \
                parenting rules, blob hashes, script compilation, and component definitions. Lists \
                unused blobs and assets, including save history and recovery copies (--prune \
                deletes unused blobs and imported model images when Studio does not have the \
                project open). For Rust projects, builds all roles afterward.",
        args: &[DIR_ARG],
        flags: &[
            switch("prune", "Delete unused blobs and imported images"),
            option(
                "role",
                "role",
                "The roles to build after the files (default: all)",
                ROLES,
            ),
            LOCKED,
            JSON,
            DIR_FLAG,
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "test",
        aliases: &["t"],
        group: Group::Develop,
        summary: "Run the game's tests in every role",
        about: "Runs the game's tests (#[asterune::test], #[test]) built as each role (default: \
                all), headless, with test doubles for every service. A filter after -- runs \
                the tests whose names contain it.",
        args: &[DIR_ARG],
        flags: &[
            option("role", "role", "The roles to test as (default: all)", ROLES).short('r'),
            LOCKED,
            JSON,
            DIR_FLAG,
        ],
        rest: Some("filter"),
        examples: &[
            ("asterune test", ""),
            (
                "asterune test --role server -- scoring",
                "the server's tests with \"scoring\" in their names",
            ),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "fmt",
        group: Group::Develop,
        summary: "Write the scene files in canonical form",
        about: "Writes every scene's files again in canonical form, gives every instance its \
                id, and refreshes .gitignore and .gitattributes.",
        args: &[DIR_ARG],
        flags: &[DIR_FLAG],
        ..Cmd::BLANK
    },
    Cmd {
        name: "info",
        aliases: &["status"],
        group: Group::Project,
        summary: "What the game is: its scenes, build, packages and sessions",
        about: "A dashboard of the game: its name and language, its composition, its scenes, \
                packages and shader overrides, the roles last built, and the sessions of it \
                running now.",
        args: &[DIR_ARG],
        flags: &[JSON, DIR_FLAG],
        ..Cmd::BLANK
    },
    Cmd {
        name: "config",
        group: Group::Project,
        summary: "The project's settings, and a running game's",
        about: "The composition in asterune.json (runtime.preset, runtime.language), checked as a \
                build checks it, and the project settings in settings.json (Physics.Gravity, \
                Network.ReplicationRate, ...); --platform edits a platform's overrides. With \
                --live, the live ones in the game while it runs.",
        flags: &[
            DIR_FLAG,
            option(
                "platform",
                "platform",
                "Edit overrides for a specific platform",
                PLATFORMS,
            ),
            switch("live", "Target a running game session"),
            option(
                "session",
                "pid",
                "Target session PID when multiple games are running",
                Values::Dynamic(crate::complete::sessions),
            ),
        ],
        default_sub: Some("list"),
        subs: &[
            Cmd {
                name: "list",
                aliases: &["ls"],
                summary: "Every setting, its value and what it does",
                flags: &[option(
                    "category",
                    "name",
                    "Only one category's (Physics, Network, ...)",
                    Values::Dynamic(crate::complete::categories),
                )],
                ..Cmd::BLANK
            },
            Cmd {
                name: "get",
                summary: "A setting's value, and where it comes from",
                args: &[SETTING_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "set",
                summary: "Change a setting, checked before it is written",
                args: &[SETTING_ARG, arg("value", "Its new value", Values::Any)],
                ..Cmd::BLANK
            },
            Cmd {
                name: "sessions",
                summary: "The running sessions of this project",
                ..Cmd::BLANK
            },
        ],
        examples: &[
            ("asterune config", "every setting"),
            ("asterune config set Physics.Gravity 30", ""),
            (
                "asterune config set Physics.Gravity 12 --platform mobile",
                "",
            ),
            (
                "asterune config set Physics.Gravity 9.8 --live",
                "in the game while it plays",
            ),
            (
                "asterune config set runtime.preset standard-3d",
                "applies on next build",
            ),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "modules",
        group: Group::Project,
        summary: "The engine modules the game is built from",
        about: "The modules the game is built from, resolved as Studio and every build resolve \
                them, with the composition's digest; why one is in the build; add or remove one \
                in asterune.json, checked first.",
        flags: &[DIR_FLAG],
        default_sub: Some("list"),
        subs: &[
            Cmd {
                name: "list",
                aliases: &["ls"],
                summary: "Every module, and which are in the build",
                flags: &[MODULE_TARGET, JSON],
                ..Cmd::BLANK
            },
            Cmd {
                name: "explain",
                aliases: &["why"],
                summary: "Why a module is in the build, and what it needs",
                args: &[MODULE_ARG],
                flags: &[MODULE_TARGET],
                ..Cmd::BLANK
            },
            Cmd {
                name: "add",
                summary: "Put a module in the build",
                args: &[MODULE_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "remove",
                aliases: &["rm"],
                summary: "Take a module out of the build",
                args: &[MODULE_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "template",
                summary: "What the prebuilt Astra template of a preset carries",
                args: &[arg(
                    "preset",
                    "The preset",
                    Values::Dynamic(crate::complete::template_presets),
                )],
                flags: &[JSON],
                ..Cmd::BLANK
            },
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "package",
        aliases: &["packages", "pkg"],
        group: Group::Project,
        summary: "The packages the game uses",
        about: "The packages the game uses (asterune.json \"packages\"), resolved into \
                asterune.lock: add one (an @asterune package from the engine, or from a folder or \
                git repository), remove one, resolve again, see newer versions, or fill this \
                machine's cache from the lock. eject copies a package's scene or file into the \
                game to own it; compare shows the game's copy against the package's. make moves \
                scenes and code into a new local package; publish checks one and tags its \
                repository at its version.",
        flags: &[DIR_FLAG],
        default_sub: Some("list"),
        subs: &[
            Cmd {
                name: "list",
                aliases: &["ls"],
                summary: "The packages locked, the game's own first",
                ..Cmd::BLANK
            },
            Cmd {
                name: "add",
                summary: "Use a package",
                usage: &[
                    "<@scope/name> [<range>] [--path <dir> | --git <url> [--tag <t> | --rev <r>]]",
                ],
                args: &[
                    arg(
                        "package",
                        "@scope/name",
                        Values::Dynamic(crate::complete::engine_packages),
                    ),
                    arg(
                        "range",
                        "A version range (default: the newest's caret range)",
                        Values::Any,
                    )
                    .optional(),
                ],
                flags: &[
                    option("path", "dir", "From a folder", Values::Path),
                    option("git", "url", "From a git repository", Values::Any),
                    option("tag", "tag", "The repository's tag", Values::Any),
                    option("rev", "rev", "The repository's commit", Values::Any),
                ],
                ..Cmd::BLANK
            },
            Cmd {
                name: "remove",
                aliases: &["rm"],
                summary: "Stop using a package",
                args: &[arg(
                    "package",
                    "@scope/name",
                    Values::Dynamic(crate::complete::packages),
                )],
                ..Cmd::BLANK
            },
            Cmd {
                name: "update",
                aliases: &["up"],
                summary: "Resolve again, to the newest versions in range",
                args: &[arg(
                    "package",
                    "Only these",
                    Values::Dynamic(crate::complete::packages),
                )
                .optional()
                .many()],
                ..Cmd::BLANK
            },
            Cmd {
                name: "outdated",
                summary: "Packages with newer versions",
                ..Cmd::BLANK
            },
            Cmd {
                name: "fetch",
                summary: "Fill this machine's cache from the lock",
                ..Cmd::BLANK
            },
            Cmd {
                name: "eject",
                summary: "Copy a package's scene or file into the game, to own it",
                args: &[PIECE_ARG],
                flags: &[option(
                    "as",
                    "key",
                    "The scene's key in the game",
                    Values::Any,
                )],
                ..Cmd::BLANK
            },
            Cmd {
                name: "compare",
                aliases: &["diff"],
                summary: "The game's copy against the package's",
                args: &[PIECE_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "make",
                summary: "Move scenes and code into a new local package",
                args: &[arg("package", "@scope/name", Values::Any)],
                flags: &[
                    option(
                        "scene",
                        "key",
                        "A scene to move; again for more",
                        Values::Any,
                    ),
                    option(
                        "code",
                        "Root/path",
                        "Code to move; again for more",
                        Values::Any,
                    ),
                ],
                ..Cmd::BLANK
            },
            Cmd {
                name: "publish",
                summary: "Check a package and tag its repository at its version",
                args: &[arg(
                    "package dir",
                    "The package's folder (default: --dir)",
                    Values::Path,
                )
                .optional()],
                flags: &[switch("no-verify", "Skip running its crate's tests")],
                ..Cmd::BLANK
            },
            Cmd {
                name: "off",
                summary: "Turn a package's script off",
                args: &[SCRIPT_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "on",
                summary: "Turn a package's script on again",
                args: &[SCRIPT_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "feature",
                summary: "Turn a package's feature on or off",
                args: &[
                    arg("feature", "@scope/name:feature", Values::Any),
                    arg(
                        "state",
                        "on or off",
                        Values::Fixed(&[("on", ""), ("off", "")]),
                    ),
                ],
                flags: &[option(
                    "scene",
                    "key",
                    "Apply to a single scene",
                    Values::Any,
                )],
                ..Cmd::BLANK
            },
        ],
        examples: &[
            ("asterune package add @asterune/hud", "an engine package"),
            ("asterune package add @me/tools --path ../tools", ""),
            ("asterune package update", ""),
            ("asterune package compare @asterune/character:Body", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "shaders",
        group: Group::Project,
        summary: "The engine's built-in shaders, and the game's overrides",
        about: "The engine's built-in shaders by ID (builtin://post/tonemap, ...): copy one into \
                the game to change it; after an engine upgrade, see what changed on both sides and \
                take this SDK's as the new base.",
        flags: &[DIR_FLAG],
        default_sub: Some("list"),
        subs: &[
            Cmd {
                name: "list",
                aliases: &["ls"],
                summary: "Every built-in shader, and which are overridden",
                flags: &[JSON],
                ..Cmd::BLANK
            },
            Cmd {
                name: "override",
                summary: "Copy a built-in into the game to change it",
                args: &[SHADER_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "remove",
                aliases: &["rm"],
                summary: "Use the built-in again (the file stays)",
                args: &[SHADER_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "status",
                summary: "Whether the engine changed what each override copied",
                ..Cmd::BLANK
            },
            Cmd {
                name: "diff",
                summary: "What changed, on both sides",
                args: &[SHADER_ARG],
                ..Cmd::BLANK
            },
            Cmd {
                name: "rebase",
                summary: "Take this SDK's built-in as the override's base",
                args: &[SHADER_ARG],
                ..Cmd::BLANK
            },
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "native",
        group: Group::Project,
        summary: "An Astra game's native modules: Rust its scripts require",
        about: "A native module is a Rust package in native/<name>/ that builds a small library \
                (no engine in it); scripts call its #[astra_export] functions with \
                require(\"@native/<name>\"). Playtests build modules as they start; exports \
                ship them. Loading one needs the NativeModules capability.",
        flags: &[DIR_FLAG],
        default_sub: Some("list"),
        subs: &[
            Cmd {
                name: "list",
                aliases: &["ls"],
                summary: "The game's modules, and their functions' types",
                flags: &[JSON],
                ..Cmd::BLANK
            },
            Cmd {
                name: "new",
                summary: "Make a module (and turn NativeModules on)",
                args: &[arg(
                    "name",
                    "Lowercase letters, digits, - and _",
                    Values::Any,
                )],
                ..Cmd::BLANK
            },
            Cmd {
                name: "build",
                aliases: &["b"],
                summary: "Build every module, release",
                flags: &[
                    option(
                        "target",
                        "platform",
                        "The platform to build for (default: host)",
                        BUILD_TARGETS,
                    ),
                    JSON,
                ],
                ..Cmd::BLANK
            },
        ],
        examples: &[
            (
                "asterune native new noise",
                "native/noise/, loaded with require(\"@native/noise\")",
            ),
            ("asterune native build", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "export",
        group: Group::Ship,
        summary: "Export the game for players, as Studio's Export does",
        about: "Exports the game via `asterune-studio export`. With one path before flags, \
                exports the current project to that output folder. Exporter flags are listed \
                below when `asterune-studio` is available.",
        usage: &["[<dir>] <out-dir> [flags…]"],
        raw: true,
        examples: &[("asterune export my-game dist --target linux", "")],
        ..Cmd::BLANK
    },
    Cmd {
        name: "init-git",
        group: Group::Git,
        summary: "Set the repository up to merge scene files per instance",
        about: "Writes .gitignore and .gitattributes and sets this repository's `asterune` merge \
                driver, which merges scene files per instance and per property.",
        args: &[DIR_ARG],
        flags: &[DIR_FLAG],
        ..Cmd::BLANK
    },
    Cmd {
        name: "merge-driver",
        group: Group::Git,
        summary: "What git runs to merge a scene file",
        about: "What git runs for a scene file (%O %A %B %P): the merge goes into <ours>; \
                properties both sides changed keep ours and are listed in \
                <path>.conflicts.json, and the merge is reported as a conflict.",
        usage: &["<base> <ours> <theirs> <path>"],
        raw: true,
        ..Cmd::BLANK
    },
    Cmd {
        name: "doctor",
        group: Group::Tools,
        summary: "Check this machine can build, cross-build and export",
        about: "Checks the toolchain (Rust, Cargo, rustup), the Asterune SDK, Studio's exporter, \
                each cross-build target and Android's NDK, git and the merge driver, and the \
                project's files, and says how to fix each thing missing.",
        args: &[DIR_ARG],
        flags: &[JSON, DIR_FLAG],
        ..Cmd::BLANK
    },
    Cmd {
        name: "clean",
        group: Group::Tools,
        summary: "Delete what the project can make again",
        about: "Deletes the project's caches (.asterune/cache) and run files (.asterune/run); \
                with --builds, the generated build roots too (.asterune/build: the next build \
                writes them again). History and per-user state in .asterune stay. The SDK's \
                shared build cache is never touched.",
        args: &[DIR_ARG],
        flags: &[
            switch("builds", "The generated build roots too"),
            switch(
                "dry-run",
                "Show what would be deleted without removing files",
            )
            .short('n'),
            DIR_FLAG,
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "update",
        group: Group::Tools,
        summary: "Update this asterune within its channel",
        about: "Updates asterune within its release channel (stable, beta, or nightly) to the \
                latest build or a specific <version>. --check only checks for updates. Installs \
                managed by a package manager are not modified. Interactive terminals check once \
                daily unless CI is set or ASTERUNE_UPDATES=off.",
        args: &[arg(
            "version",
            "A build the channel offers (26.1.2); never a withdrawn one",
            Values::Any,
        )
        .optional()],
        flags: &[switch("check", "Only say whether there is a newer build")],
        examples: &[
            (
                "asterune update --check",
                "is there a newer build on this channel?",
            ),
            (
                "asterune update",
                "download, verify and replace this asterune",
            ),
            ("asterune update 26.1.2", "a specific listed version"),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "completions",
        group: Group::Tools,
        summary: "Tab completion for bash, zsh, fish or PowerShell",
        about: "Prints the script that gives the shell tab completion of asterune's commands, \
                flags and values (templates, modules, settings, the project's packages).",
        args: &[arg("shell", "The shell", SHELLS)],
        examples: &[
            ("asterune completions bash >> ~/.bashrc", ""),
            ("asterune completions zsh > \"${fpath[1]}/_asterune\"", ""),
            (
                "asterune completions fish > ~/.config/fish/completions/asterune.fish",
                "",
            ),
            ("asterune completions powershell >> $PROFILE", ""),
        ],
        ..Cmd::BLANK
    },
    Cmd {
        name: "help",
        group: Group::Tools,
        summary: "Help on asterune, or on a command",
        args: &[arg(
            "command",
            "The command",
            Values::Dynamic(crate::complete::command_names),
        )
        .optional()
        .many()],
        ..Cmd::BLANK
    },
    Cmd {
        name: "version",
        group: Group::Tools,
        summary: "The version, its channel, the SDK and the commit",
        flags: &[JSON],
        hidden: true,
        ..Cmd::BLANK
    },
    Cmd {
        name: "__complete",
        summary: "What the shell completion scripts ask",
        raw: true,
        hidden: true,
        ..Cmd::BLANK
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Parsed, parse, take_globals};

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn run(line: &str) -> crate::args::Matches {
        let (_, args) = take_globals(COMMANDS, words(line)).unwrap();
        match parse(COMMANDS, &args) {
            Ok(Parsed::Run(matches)) => matches,
            Ok(Parsed::Help(path)) => panic!("{line}: help for {path:?}"),
            Err(error) => panic!("{line}: {error} ({:?})", error.hint),
        }
    }

    fn fails(line: &str) -> crate::args::UsageError {
        let (_, args) = take_globals(COMMANDS, words(line)).unwrap();
        match parse(COMMANDS, &args) {
            Err(error) => error,
            Ok(_) => panic!("{line} parsed"),
        }
    }

    #[test]
    fn legacy_usage_examples_parse() {
        let m = run("new my-game --name Title --template first-person --split");
        assert_eq!(m.positional(0), Some("my-game"));
        assert_eq!(m.value("template"), Some("first-person"));
        assert!(m.has("split"));
        run("new g --astra");
        let m = run("build g --role client --shipping --target windows-x86_64 --locked --json");
        assert_eq!(m.value("role"), Some("client"));
        assert_eq!(m.value("target"), Some("windows-x86_64"));
        let m = run("build g --target android --abi arm64-v8a --abi x86_64 --role offline --json");
        assert_eq!(m.all("abi"), ["arm64-v8a", "x86_64"]);
        let m = run("run g --role server -- --port 4000");
        assert_eq!(m.rest, ["--port", "4000"]);
        run("run --watch --role offline");
        run("check g --prune --json");
        run("fmt g");
        run("init-git g");
        let m = run("merge-driver %O %A %B %P");
        assert_eq!(m.positionals.len(), 4);
        let m = run("test g --role all --locked --json -- scoring");
        assert_eq!(m.rest, ["scoring"]);
        let m = run("export g out --target linux --foo");
        assert_eq!(m.positionals, ["g", "out", "--target", "linux", "--foo"]);
        run("config list");
        run("config sessions --dir g");
        let m = run("config set Physics.Gravity -9.8 --platform mobile");
        assert_eq!(m.positionals, ["Physics.Gravity", "-9.8"]);
        let m = run("config get Physics.Gravity --live --session 1234");
        assert_eq!(m.value("session"), Some("1234"));
        run("modules list --target client --json");
        run("modules explain render --target server");
        run("modules add render-gi --dir g");
        run("modules remove audio");
        run("modules template full --json");
        run("package list");
        run("package add @asterune/hud");
        run("package add @me/tools ^1.2 --git https://x/y --tag v1");
        run("package add @me/tools --path ../tools");
        run("package remove @asterune/hud");
        run("package update");
        run("package update @a/b @c/d");
        run("package outdated");
        run("package fetch");
        run("package eject @a/b:Scene --as Mine");
        run("package compare @a/b/Client/Script");
        run("package make @me/new --scene Lobby --scene Shop --code Client/Shop");
        run("package publish packages/me/new --no-verify --dir g");
        run("package off @a/b/Client/Script");
        run("package on @a/b/Client/Script");
        run("package feature @a/b:music off --scene Lobby");
        run("shaders list --json");
        run("shaders override post/tonemap");
        run("shaders remove post/tonemap");
        run("shaders status --dir g");
        run("shaders diff post/tonemap");
        run("shaders rebase post/tonemap");
        let m = run("update 26.1.2 --check");
        assert_eq!(m.positional(0), Some("26.1.2"));
        assert!(m.has("check"));
    }

    #[test]
    fn bare_command_with_subcommands_runs_default() {
        assert_eq!(run("config").path, ["config", "list"]);
        assert_eq!(run("modules --json").path, ["modules", "list"]);
        assert_eq!(run("package").path, ["package", "list"]);
    }

    #[test]
    fn global_flags_skip_raw_command_arguments() {
        let (globals, rest) = take_globals(COMMANDS, words("-q build --color never g -v")).unwrap();
        assert!(globals.quiet && globals.verbose);
        assert_eq!(globals.color.as_deref(), Some("never"));
        assert_eq!(rest, ["build", "g"]);
        let (globals, rest) = take_globals(COMMANDS, words("export out -v")).unwrap();
        assert!(!globals.verbose);
        assert_eq!(rest, ["export", "out", "-v"]);
        let (globals, rest) = take_globals(COMMANDS, words("run -- -q")).unwrap();
        assert!(!globals.quiet, "after -- it is the game's");
        assert_eq!(rest, ["run", "--", "-q"]);
        assert!(take_globals(COMMANDS, words("--color sometimes")).is_err());
        let (globals, rest) = take_globals(COMMANDS, words("build -V")).unwrap();
        assert!(globals.version, "-V after the command too");
        assert_eq!(rest, ["build"]);
        let (globals, rest) = take_globals(COMMANDS, words("--version --json")).unwrap();
        assert!(globals.version);
        assert_eq!(
            rest,
            ["--json"],
            "build-android.mjs reads `asterune --version --json`"
        );
        assert!(
            take_globals(COMMANDS, words("--quiet=no build")).is_err(),
            "a switch takes no value"
        );
    }

    #[test]
    fn invalid_input_suggests_correction() {
        assert_eq!(
            fails("biuld").hint.as_deref(),
            Some("did you mean `asterune build`?")
        );
        assert_eq!(
            fails("build --rol client").hint.as_deref(),
            Some("did you mean --role?")
        );
        assert_eq!(
            fails("build --role clinet").hint.as_deref(),
            Some("did you mean --role client?")
        );
        assert_eq!(
            fails("package ad @a/b").hint.as_deref(),
            Some("did you mean `asterune package add`?")
        );
        assert!(
            fails("config set Physics.Gravity")
                .message
                .contains("value")
        );
        assert_eq!(
            fails("package feature @a/b:music offf").hint.as_deref(),
            Some("did you mean off?")
        );
        assert!(fails("fmt a b").message.contains("unexpected"));
        assert!(fails("build -- x").message.contains("nothing after --"));
    }

    #[test]
    fn help_accepts_every_flag_form() {
        for line in [
            "",
            "--help",
            "build --help",
            "build -h",
            "package add --help",
            "export --help",
        ] {
            let (_, args) = take_globals(COMMANDS, words(line)).unwrap();
            assert!(
                matches!(parse(COMMANDS, &args), Ok(Parsed::Help(_))),
                "{line:?}"
            );
        }
    }
}
