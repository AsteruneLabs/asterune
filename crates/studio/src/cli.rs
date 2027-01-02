use std::ffi::OsString;

use anyhow::{Result, anyhow, bail};
use asterune_studio_services::cli::{
    assets, i18n, import, lighting, mcp, plugin, project, release, serve,
};

mod window;

fn prepare_window() {
    crate::i18n::prepare();
    asterune_text::raster::use_system_text();
    let font = &crate::settings::resolved()["appearance.font"];
    asterune_text::set_system_fonts(font == "system");
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    crate::compress_textures();
    let Some(command) = args.next() else {
        prepare_window();
        return window::home(std::iter::empty());
    };
    let command = command
        .into_string()
        .map_err(|value| anyhow!("invalid Studio command {value:?}"))?;
    if !matches!(
        command.as_str(),
        "open" | "home" | "play-internal" | "update-helper"
    ) {
        crate::i18n::english_only();
        crate::logging::start_command();
    }
    if matches!(command.as_str(), "open" | "home") {
        prepare_window();
    }
    match command.as_str() {
        "open" => window::open(args),
        "home" => window::home(args),
        "mcp" => mcp::mcp(args),
        "new" => project::new(args),
        "inspect" => project::inspect(args),
        "classes" => {
            project::classes();
            Ok(())
        }
        "insert" => project::insert(args),
        "insert-object" => project::insert_object(args),
        "import" => import::import(args),
        "assets" => assets::assets(args),
        "bake" => lighting::bake(args, crate::bake_without_window),
        "plugin" => plugin::plugin(args, crate::run_plugin_tests),
        "i18n" => i18n::i18n(args),
        "play-internal" => window::play_internal(args),
        "export" => release::export(args, asterune_engine::shaders::check_with_renderer),
        "templates" => release::templates(args),
        "doctor" => release::doctor(args),
        "verify" => release::verify(args),
        "serve" => serve::serve(args),
        "update-helper" => {
            let rest: Vec<OsString> = args.collect();
            crate::updates::run_helper(&rest)
        }
        "--version" | "-V" | "version" => {
            let build = asterune_version::BUILD;
            if args.any(|arg| arg == "--json") {
                println!("{}", build.json());
            } else {
                println!(
                    "{} {} ({}, {})",
                    build.app_name(),
                    build.full,
                    build.label(),
                    build.commit
                );
            }
            Ok(())
        }
        "--help" | "-h" | "help" => {
            print_usage();
            Ok(())
        }
        other => bail!("unknown Studio command {other:?}"),
    }
}

fn print_usage() {
    println!(
        "Asterune Studio {}\n\n\
         Opens a project directory containing asterune.json.\n\n\
         Usage:\n  \
         asterune-studio (open the home screen)\n  \
         asterune-studio home [--new]\n  \
         asterune-studio --version\n  \
         asterune-studio new <directory> [name | --name <name>]\n  \
         asterune-studio open [<directory>] [--scene <key>] [--no-agents]\n  \
         asterune-studio mcp [--project <name>] (stdio server for an MCP client)\n  \
         asterune-studio mcp install [client...] (register Studio in a client's config)\n  \
         asterune-studio mcp status | config | uninstall [client...]\n  \
         asterune-studio inspect <directory> [place]\n  \
         asterune-studio classes\n  \
         asterune-studio insert <directory> <class>\n  \
         asterune-studio insert-object <directory> [preset]\n  \
         asterune-studio import <directory> <model> [--scene <key>] [--into <service>]\n    \
         [--scale <n>] [--fit <meters>] [--group faithful|material|single] [--up y|z]\n    \
         [--weld <file units>] [--keep-triangles] [--no-materials] [--unanchored]\n    \
         [--no-colliders]\n    \
         [--no-skeleton] [--no-animations] [--no-lights] [--no-cameras]\n    \
         [--emissive-lights|--no-emissive-lights] [--environment|--no-environment]\n    \
         [--emissive-light-scale <factor>] [--max-surface-lights <count>] [--dry-run]\n  \
         asterune-studio assets <directory> [list [--kind image|audio|material]]\n  \
         asterune-studio assets <directory> import <file>... [--folder <path>] [--replace] [--dry-run]\n  \
         asterune-studio assets <directory> material <name> --base <Material> --color <file>\n    \
         [--normal <file>] [--roughness <file>] [--metalness <file>] [--occlusion <file>]\n    \
         [--folder <path>] [--tiling <n>] [--replace]\n  \
         asterune-studio bake <directory> [--scene <key>] [--quality preview|production]\n    \
         [--stale] [--timeout <s>] (bake light probe volumes and reflection probes headless)\n  \
         asterune-studio export <directory> [<out-directory>]\n    \
         [--profile <id>] [--list-profiles] [--write-profile]\n    \
         [--target windows-x86_64,linux-x86_64,macos-aarch64,macos-x86_64]\n    \
         [--scene <key>] [--name <title>] [--allow-partial] [--player-profile debug]\n    \
         [--cooking all|used] [--package zip,tar.zst] [--icon <file.png>]\n    \
         [--app-id <com.example.game>] [--app-version <1.0.0>] [--vendor <company>]\n    \
         (export runnable builds and build reports per target)\n  \
         asterune-studio doctor [<directory>] [--json]\n    \
         (check release build prerequisites on this machine)\n  \
         asterune-studio serve <directory> [--port <n>] (serve a web export locally)\n  \
         asterune-studio verify <Name-target.build.json>\n    \
         (verify build output integrity against a build report)\n  \
         asterune-studio templates [--player-profile debug]\n  \
         asterune-studio plugin new <folder> <name> [--publisher <name>]\n  \
         asterune-studio plugin validate <plugin folder> [--strict] [--json]\n    \
         (validate plugin manifest, scripts, imports, and API types)\n  \
         asterune-studio plugin test <plugin folder> [--filter <text>] [--timeout <s>]\n    \
         [--keep] [--json] [--no-validate]\n    \
         (run plugin tests/*.spec.astra headless)\n  \
         asterune-studio plugin types <plugin folder> (emit Studio plugin API types)\n  \
         asterune-studio i18n extract (validate message IDs and generate feature templates)\n  \
         asterune-studio i18n check [code...] (validate translations against language rules)\n  \
         asterune-studio i18n stats (show translation coverage per language)\n  \
         asterune-studio i18n audit [--loose] [file...] (find untranslated UI strings)",
        crate::VERSION
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_rejects_notice_without_message() {
        let error = run(["home", "--notice"].map(OsString::from).into_iter()).unwrap_err();
        assert!(error.to_string().contains("needs a message"));
    }

    #[cfg(unix)]
    #[test]
    fn invalid_utf8_commands_and_flags_are_rejected() {
        use std::os::unix::ffi::OsStringExt;

        let invalid = OsString::from_vec(vec![0xff]);
        let error = run([invalid.clone()].into_iter()).unwrap_err();
        assert!(error.to_string().contains("invalid Studio command"));

        let error = run([OsString::from("open"), OsString::from("unused"), invalid].into_iter())
            .unwrap_err();
        assert!(error.to_string().contains("unknown flag"));
    }
}
