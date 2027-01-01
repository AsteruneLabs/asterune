mod args;
mod complete;
mod config;
mod doctor;
mod files;
mod game;
mod help;
mod info;
mod modules;
mod native;
mod new;
mod package;
mod project;
mod shaders;
mod spec;
mod ui;
mod update;

use std::process::ExitCode;

use anyhow::Result;

use crate::args::{Matches, Parsed, UsageError};
use crate::ui::prompt::Cancelled;
use crate::ui::style;
use crate::ui::{ColorChoice, text};

fn main() -> ExitCode {
    asterune_game_core::packages::store::locate_bundled_with(|| {
        let sdk = asterune_build::native::Sdk::locate().ok()?;
        Some(sdk.root().join("engine/packages"))
    });
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (globals, args) = match args::take_globals(spec::COMMANDS, args) {
        Ok(taken) => taken,
        Err(error) => {
            ui::init(ColorChoice::Auto, false, false);
            report(&error.into());
            return ExitCode::from(2);
        }
    };
    let color = globals
        .color
        .as_deref()
        .and_then(ColorChoice::parse)
        .unwrap_or(ColorChoice::Auto);
    ui::init(color, globals.quiet, globals.verbose);
    if let Some(dir) = &globals.directory
        && let Err(error) = std::env::set_current_dir(dir)
    {
        report(&anyhow::anyhow!("cannot work in {dir}: {error}"));
        return ExitCode::FAILURE;
    }
    let result = if globals.version {
        version(args.iter().any(|arg| arg == "--json"))
    } else {
        run(&args)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            if error.downcast_ref::<Cancelled>().is_some() {
                ExitCode::from(130)
            } else if error.downcast_ref::<UsageError>().is_some() {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    if args.is_empty() {
        return info::home();
    }
    match args::parse(spec::COMMANDS, args)? {
        Parsed::Help(path) if path.is_empty() => {
            help::print_top();
            Ok(())
        }
        Parsed::Help(path) => help::print_command(&path),
        Parsed::Run(matches) => {
            let notice = update::Notice::start(&matches);
            let result = dispatch(&matches);
            if let Some(notice) = notice {
                notice.finish();
            }
            result
        }
    }
}

fn dispatch(m: &Matches) -> Result<()> {
    match m.path[0] {
        "new" => new::new(m),
        "templates" => new::templates(m),
        "run" => game::run(m),
        "build" => game::build(m),
        "check" => game::check(m),
        "test" => game::test(m),
        "fmt" => files::fmt(m),
        "info" => info::info(m),
        "config" => config::run(m),
        "modules" => modules::run(m),
        "package" => package::run(m),
        "shaders" => shaders::run(m),
        "native" => native::run(m),
        "export" => game::export(m),
        "init-git" => files::init_git(m),
        "merge-driver" => files::merge_driver(m),
        "doctor" => doctor::doctor(m),
        "clean" => files::clean(m),
        "update" => update::run(m),
        "completions" => completions(m),
        "help" => {
            if m.positionals.is_empty() {
                help::print_top();
                Ok(())
            } else {
                let path: Vec<&str> = m.positionals.iter().map(String::as_str).collect();
                help::print_command(&path)
            }
        }
        "version" => version(m.has("json")),
        "__complete" => complete::run_hidden(&m.positionals),
        other => unreachable!("{other} is in the table but not dispatched"),
    }
}

fn version(json: bool) -> Result<()> {
    let build = asterune_version::BUILD;
    if json {
        outln!("{}", build.json());
        return Ok(());
    }
    let date = build
        .date
        .map(|date| format!(", {date}"))
        .unwrap_or_default();
    outln!(
        "{} {} {}",
        style::brand("asterune"),
        build.full,
        style::faint(format!(
            "({}, SDK {}, {}{date})",
            build.channel.id(),
            build.sdk(),
            build.short_commit()
        ))
    );
    Ok(())
}

fn completions(m: &Matches) -> Result<()> {
    let shell = m.positional(0).unwrap_or_default();
    let script = complete::script(shell).expect("the table allows only known shells");
    ui::out_text(script);
    if ui::ui().out_tty && !ui::ui().quiet {
        errln!();
        errln!(
            "{}",
            ui::widgets::hint("run `asterune completions --help` for installation instructions")
        );
    }
    Ok(())
}

fn report(error: &anyhow::Error) {
    let g = ui::widgets::glyphs();
    if error.downcast_ref::<Cancelled>().is_some() {
        errln!("{} {}", style::faint(g.fail), style::faint("Cancelled"));
        return;
    }
    let mut chain = error.chain();
    let head = chain.next().map(ToString::to_string).unwrap_or_default();
    let mut lines = head.lines();
    errln!(
        "{} {}",
        style::Style::fg(style::ERROR).bold().paint("error:"),
        lines.next().unwrap_or("")
    );
    for line in lines {
        errln!("       {line}");
    }
    for cause in chain {
        let cause = cause.to_string();
        if head.contains(&cause) {
            continue;
        }
        for (index, line) in cause.lines().enumerate() {
            if index == 0 {
                errln!("  {} {line}", style::faint(g.last));
            } else {
                errln!("     {line}");
            }
        }
    }
    if let Some(usage) = error.downcast_ref::<UsageError>() {
        if let Some(hint) = usage.hint.as_deref().filter(|hint| !hint.is_empty()) {
            errln!("  {} {}", style::accent("hint:"), hint);
        }
        let help = if usage.path.is_empty() {
            "asterune help".to_owned()
        } else {
            format!("asterune {} --help", usage.path.join(" "))
        };
        errln!(
            "  {} {}",
            style::faint("more:"),
            style::faint(text::truncate(&help, 80))
        );
        return;
    }
    if let Some(hint) = hint_for(&error.to_string()) {
        errln!("  {} {hint}", style::accent("hint:"));
    }
}

fn hint_for(message: &str) -> Option<&'static str> {
    if message.contains("is not an Asterune game") {
        Some("cd into a game's folder, or name it: asterune build path/to/game")
    } else if message.contains("not an Asterune SDK") || message.contains("cannot start cargo") {
        Some("asterune doctor checks the toolchain and the SDK")
    } else if message.contains("this machine cannot build for")
        || message.contains("needs Apple's SDK")
        || message.contains("no Android NDK")
        || message.contains("no cargo-ndk")
        || message.contains("rustup target add")
    {
        Some("asterune doctor lists what each target needs")
    } else if message.contains("the project has problems") {
        Some("asterune fmt fixes ids; the lines above say where the rest are")
    } else {
        None
    }
}
