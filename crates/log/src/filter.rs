pub(crate) const CRATES: &[&str] = &[
    "android",
    "api-meta",
    "astra",
    "astra-project",
    "audio",
    "avatar",
    "bake",
    "bridge",
    "bridge-jni",
    "build",
    "cli",
    "collaborate-protocol",
    "core-scripts",
    "core-types",
    "engine",
    "entities",
    "env",
    "foliage",
    "fs",
    "game-core",
    "game-protocol",
    "geometry",
    "http",
    "launcher",
    "log",
    "luau",
    "luau-contract",
    "luau-ffi",
    "luau-lang",
    "luau-native",
    "luau-vm",
    "macros",
    "media",
    "mesh-import",
    "message",
    "models",
    "navigation",
    "net",
    "net-loopback",
    "net-relay",
    "net-udp",
    "physics",
    "platform",
    "player",
    "player-meta",
    "project-assets",
    "release",
    "render",
    "runtime",
    "scripting",
    "server",
    "server-core",
    "shaders",
    "spawn",
    "studio",
    "studio-document",
    "studio-services",
    "telemetry",
    "terrain",
    "testkit",
    "text",
    "texture",
    "texture-graph",
    "tls",
    "update",
    "version",
    "video",
    "volume",
];

pub const SCRIPT: &str = "script";

pub fn is_engine_crate(name: &str) -> bool {
    name == "asterune" || CRATES.contains(&name)
}

const LEVELS: &[&str] = &["off", "error", "warn", "info", "debug", "trace"];

const QUIET: &[&str] = &["wgpu", "wgpu_core", "wgpu_hal", "naga"];

const MUTED: &[&str] = &["gilrs", "calloop"];

pub fn default_spec() -> String {
    spec("info", "error")
}

pub fn verbose_spec() -> String {
    spec("debug", "warn")
}

fn spec(engine: &str, quiet: &str) -> String {
    let mut spec = format!("warn,asterune={engine}");
    for library in QUIET {
        spec.push_str(&format!(",{library}={quiet}"));
    }
    for library in MUTED {
        spec.push_str(&format!(",{library}=error"));
    }
    spec
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Directive {
    area: Option<String>,
    level: String,
}

fn parse(spec: &str) -> Vec<Directive> {
    let mut directives: Vec<Directive> = Vec::new();
    for part in spec
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (area, level) = match part.rsplit_once('=') {
            Some((area, level)) => (Some(area.trim()), level.trim()),
            None if LEVELS.contains(&part.to_ascii_lowercase().as_str()) => (None, part),
            None if is_area(part) => (Some(part), "trace"),
            None => continue,
        };
        let level = level.to_ascii_lowercase();
        if !LEVELS.contains(&level.as_str()) || area.is_some_and(str::is_empty) {
            continue;
        }
        let directive = Directive {
            area: area.map(|area| area.replace("::", ".")),
            level,
        };
        directives.retain(|kept| kept.area != directive.area);
        directives.push(directive);
    }
    directives
}

fn is_area(word: &str) -> bool {
    let head = word.split(['.', ':']).next().unwrap_or_default();
    word.contains(['.', ':'])
        || head == "asterune"
        || head == SCRIPT
        || CRATES.contains(&head)
        || head.starts_with("asterune_")
}

fn crate_target(name: &str) -> String {
    format!("asterune_{}", name.replace('-', "_"))
}

fn target_for(area: &str) -> String {
    if area.contains('[') {
        return area.to_owned();
    }
    let path = area.replace('.', "::");
    let (head, rest) = match path.split_once("::") {
        Some((head, rest)) => (head, Some(rest)),
        None => (path.as_str(), None),
    };
    let head = if CRATES.contains(&head) {
        crate_target(head)
    } else {
        head.to_owned()
    };
    match rest {
        Some(rest) => format!("{head}::{rest}"),
        None => head,
    }
}

fn render(directives: &[Directive]) -> String {
    directives
        .iter()
        .map(|directive| match &directive.area {
            Some(area) => format!("{area}={}", directive.level),
            None => directive.level.clone(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub fn merge(base: &str, overrides: Option<&str>) -> String {
    let mut directives = parse(base);
    for directive in overrides.map(parse).unwrap_or_default() {
        directives.retain(|kept| kept.area != directive.area);
        directives.push(directive);
    }
    render(&directives)
}

pub fn to_tracing(spec: &str) -> String {
    let mut targets: Vec<(Option<String>, String)> = Vec::new();
    let mut set = |target: Option<String>, level: &str| {
        targets.retain(|(kept, _)| *kept != target);
        targets.push((target, level.to_owned()));
    };
    for directive in parse(spec) {
        match directive.area.as_deref() {
            None => set(None, &directive.level),
            Some("asterune") => {
                for name in CRATES {
                    set(Some(crate_target(name)), &directive.level);
                }
                set(Some(SCRIPT.to_owned()), &directive.level);
            }
            Some(area) => set(Some(target_for(area)), &directive.level),
        }
    }
    targets
        .iter()
        .map(|(target, level)| match target {
            Some(target) => format!("{target}={level}"),
            None => level.clone(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub fn is_valid(spec: &str) -> bool {
    !parse(spec).is_empty()
}

pub fn area(target: &str) -> String {
    let mut parts = target.split("::");
    let head = parts.next().unwrap_or_default();
    let mut area = match head.strip_prefix("asterune_") {
        Some(name) => name.replace('_', "-"),
        None => head.to_owned(),
    };
    for part in parts.take(2) {
        area.push('.');
        area.push_str(part);
    }
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_shorten_targets() {
        assert_eq!(
            area("asterune_engine::render::gfx::device"),
            "engine.render.gfx"
        );
        assert_eq!(area("asterune_game_core::scripting"), "game-core.scripting");
        assert_eq!(area("asterune_studio"), "studio");
        assert_eq!(
            area("wgpu_core::device::resource"),
            "wgpu_core.device.resource"
        );
        assert_eq!(area(SCRIPT), "script");
    }

    #[test]
    fn areas_become_targets() {
        assert_eq!(
            to_tracing("engine.render=debug"),
            "asterune_engine::render=debug"
        );
        assert_eq!(to_tracing("game-core=trace"), "asterune_game_core=trace");
        assert_eq!(
            to_tracing("asterune_engine::render=debug"),
            "asterune_engine::render=debug"
        );
        assert_eq!(to_tracing("wgpu_core=warn"), "wgpu_core=warn");
        assert_eq!(to_tracing("script=off"), "script=off");
    }

    #[test]
    fn overrides_affect_only_named_fields() {
        let merged = merge("warn,engine=info,naga=error", Some("debug,engine=trace"));
        assert_eq!(merged, "naga=error,debug,engine=trace");
        let merged = merge("warn,engine=info", Some("engine.render=debug"));
        assert_eq!(merged, "warn,engine=info,engine.render=debug");
    }

    #[test]
    fn asterune_filter_expands_to_areas_and_last_rule_wins() {
        let spec = to_tracing("asterune=info,engine=debug");
        assert!(spec.contains("asterune_studio=info"), "{spec}");
        assert!(spec.contains("script=info"), "{spec}");
        assert!(spec.contains("asterune_engine=debug"), "{spec}");
        assert!(!spec.contains("asterune_engine=info"), "{spec}");
        assert!(!spec.contains("asterune="), "{spec}");
    }

    #[test]
    fn nonsense_is_ignored() {
        assert!(!is_valid("loud"));
        assert!(!is_valid("engine=shouting"));
        assert!(is_valid("engine=debug"));
        assert!(is_valid("engine"));
        assert_eq!(merge("warn", Some("engine=shouting")), "warn");
    }

    #[test]
    fn verbose_logging_exposes_engine_debug_and_dependency_warnings() {
        use tracing::Level;
        use tracing_subscriber::filter::Targets;

        let normal: Targets = to_tracing(&default_spec()).parse().unwrap();
        let verbose: Targets = to_tracing(&verbose_spec()).parse().unwrap();
        assert!(normal.would_enable("asterune_engine::render", &Level::INFO));
        assert!(!normal.would_enable("asterune_engine::render", &Level::DEBUG));
        assert!(verbose.would_enable("asterune_engine::render", &Level::DEBUG));
        assert!(!normal.would_enable("wgpu_core", &Level::WARN));
        assert!(verbose.would_enable("wgpu_core", &Level::WARN));
    }

    #[test]
    fn unactionable_library_warnings_need_named_filter() {
        use tracing::Level;
        use tracing_subscriber::filter::Targets;

        let enables = |spec: &str, target: &str, level: Level| {
            let targets: Targets = to_tracing(spec).parse().unwrap();
            targets.would_enable(target, &level)
        };
        for target in ["calloop::loop_logic", "gilrs::gamepad"] {
            for spec in [default_spec(), verbose_spec()] {
                assert!(!enables(&spec, target, Level::WARN), "{target}: {spec}");
                assert!(enables(&spec, target, Level::ERROR), "{target}: {spec}");
            }
        }
        let asked = merge(&verbose_spec(), Some("calloop=warn"));
        assert!(
            enables(&asked, "calloop::loop_logic", Level::WARN),
            "{asked}"
        );
    }
}
