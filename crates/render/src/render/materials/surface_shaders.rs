use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use asterune_runtime::shaders;

use crate::render::shaders::WORLD_SHADER_SOURCE;

pub(crate) const MAX_SCRIPTS: usize = 255;

const STAND_IN: &str = "fn surface_script(index: u32, input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    return base;\n}\n";
const CLOCK: &str = "const SCRIPT_CLOCK_ROW: u32 = 0u;";

#[derive(Default)]
struct Registry {
    sources: Vec<String>,
    refused: HashMap<u64, String>,
    clock_row: u32,
    generated: HashMap<u64, Arc<Generated>>,
    current: u64,
}

struct Generated {
    clock: String,
    code: String,
    scripts: usize,
}

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn script_index(source: &str) -> Result<u32, String> {
    let hash = shaders::source_hash(source);
    {
        let registry = registry();
        if let Some(index) = registry.sources.iter().position(|known| known == source) {
            return Ok(index as u32 + 1);
        }
        if let Some(error) = registry.refused.get(&hash) {
            return Err(error.clone());
        }
        if registry.sources.len() >= MAX_SCRIPTS {
            return Err(format!(
                "at most {MAX_SCRIPTS} different surface shaders can run"
            ));
        }
    }
    let verdict = validate(source);
    crate::render::shader_reports::report(source, verdict.clone().err());
    let mut registry = registry();
    match verdict {
        Ok(()) => {
            if let Some(index) = registry.sources.iter().position(|known| known == source) {
                return Ok(index as u32 + 1);
            }
            registry.sources.push(source.to_owned());
            regenerate(&mut registry);
            Ok(registry.sources.len() as u32)
        }
        Err(error) => {
            if registry.refused.len() > 1024 {
                registry.refused.clear();
            }
            registry.refused.insert(hash, error.clone());
            Err(error)
        }
    }
}

pub(crate) fn set_clock_row(row: u32) {
    let mut registry = registry();
    if registry.clock_row != row {
        registry.clock_row = row;
        regenerate(&mut registry);
    }
}

pub(crate) fn current() -> u64 {
    registry().current
}

pub(crate) fn with_scripts(source: &str, scripts: u64) -> String {
    let Some(generated) = registry().generated.get(&scripts).cloned() else {
        return source.to_owned();
    };
    debug_assert!(source.contains(STAND_IN) && source.contains(CLOCK));
    source
        .replacen(CLOCK, &generated.clock, 1)
        .replacen(STAND_IN, &generated.code, 1)
}

pub(crate) fn shared(one: u64, other: u64) -> Option<usize> {
    if one == other {
        return Some(usize::MAX);
    }
    let registry = registry();
    let (one, other) = (
        registry.generated.get(&one)?,
        registry.generated.get(&other)?,
    );
    (one.clock == other.clock).then_some(one.scripts.min(other.scripts))
}

fn regenerate(registry: &mut Registry) {
    if registry.sources.is_empty() {
        registry.current = 0;
        return;
    }
    let (clock, code) = generate(&registry.sources, registry.clock_row);
    let hash = shaders::source_hash(&format!("{clock}\n{code}")).max(1);
    let scripts = registry.sources.len();
    registry.generated.insert(
        hash,
        Arc::new(Generated {
            clock,
            code,
            scripts,
        }),
    );
    registry.current = hash;
}

fn generate(sources: &[String], clock_row: u32) -> (String, String) {
    let mut code = String::new();
    let mut dispatch = String::from(
        "fn surface_script(index: u32, input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    switch index {\n",
    );
    for (position, source) in sources.iter().enumerate() {
        let index = position + 1;
        let suffix = format!("__script{index}");
        code.push_str(&format!("// surface shader {index}\n"));
        code.push_str(&rename(source, &declared_names(source), &suffix));
        code.push('\n');
        dispatch.push_str(&format!(
            "        case {index}u: {{ return surface{suffix}(input, base); }}\n"
        ));
    }
    dispatch.push_str("        default: { return base; }\n    }\n}\n");
    code.push_str(&dispatch);
    (format!("const SCRIPT_CLOCK_ROW: u32 = {clock_row}u;"), code)
}

enum Token<'a> {
    Ident(&'a str),
    Other(&'a str),
}

fn tokens(source: &str) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let byte = bytes[at];
        if source[at..].starts_with("//") {
            at = source[at..].find('\n').map_or(bytes.len(), |end| at + end);
            out.push(Token::Other(&source[start..at]));
        } else if source[at..].starts_with("/*") {
            let mut depth = 0;
            while at < bytes.len() {
                if source[at..].starts_with("/*") {
                    depth += 1;
                    at += 2;
                } else if source[at..].starts_with("*/") {
                    depth -= 1;
                    at += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    at += source[at..].chars().next().map_or(1, char::len_utf8);
                }
            }
            out.push(Token::Other(&source[start..at.min(bytes.len())]));
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            out.push(Token::Ident(&source[start..at]));
        } else if byte.is_ascii_digit() {
            while at < bytes.len()
                && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'.' || bytes[at] == b'_')
            {
                at += 1;
            }
            out.push(Token::Other(&source[start..at]));
        } else {
            at += source[at..].chars().next().map_or(1, char::len_utf8);
            out.push(Token::Other(&source[start..at]));
        }
    }
    out
}

pub(crate) fn declared_names(source: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut depth = 0i32;
    let mut expect_name = false;
    let mut angle = 0i32;
    for token in tokens(source) {
        match token {
            Token::Other(text) => match text {
                "{" => depth += 1,
                "}" => depth -= 1,
                "<" if expect_name => angle += 1,
                ">" if expect_name => angle -= 1,
                _ => {}
            },
            Token::Ident(word) => {
                if depth != 0 {
                    continue;
                }
                if expect_name && angle == 0 {
                    names.insert(word.to_owned());
                    expect_name = false;
                } else if matches!(
                    word,
                    "fn" | "const" | "struct" | "alias" | "var" | "override"
                ) {
                    expect_name = true;
                    angle = 0;
                }
            }
        }
    }
    names
}

pub(crate) fn rename(source: &str, names: &HashSet<String>, suffix: &str) -> String {
    let mut out = String::with_capacity(source.len() + names.len() * 16);
    let mut after_dot = false;
    for token in tokens(source) {
        match token {
            Token::Ident(word) => {
                out.push_str(word);
                if !after_dot && names.contains(word) {
                    out.push_str(suffix);
                }
                after_dot = false;
            }
            Token::Other(text) => {
                out.push_str(text);
                if !text.trim().is_empty() && !text.starts_with("//") && !text.starts_with("/*") {
                    after_dot = text == ".";
                }
            }
        }
    }
    out
}

pub(crate) fn script_line(full: &str, line: u32, offset: usize) -> Option<usize> {
    let first = full[..offset].lines().count() + 1;
    (line as usize)
        .checked_sub(first)
        .map(|line| line + 1)
        .filter(|_| (line as usize) >= first)
}

pub(crate) fn check_module(full: &str, script_start: usize) -> Result<(), String> {
    let located = |message: String, line: Option<u32>| match line
        .and_then(|line| script_line(full, line, script_start))
    {
        Some(line) => format!("line {line}: {message}"),
        None => message,
    };
    let module = naga::front::wgsl::parse_str(full).map_err(|error| {
        let line = error
            .labels()
            .find(|(span, _)| {
                span.to_range()
                    .is_some_and(|range| range.start >= script_start)
            })
            .map(|(span, _)| span.location(full).line_number)
            .or_else(|| error.location(full).map(|location| location.line_number));
        located(error.message().to_owned(), line)
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|error| {
        let line = error.location(full).map(|location| location.line_number);
        let mut message = error.as_inner().to_string();
        let mut source = std::error::Error::source(error.as_inner());
        while let Some(cause) = source {
            message.push_str(": ");
            message.push_str(&cause.to_string());
            source = cause.source();
        }
        located(message, line)
    })?;
    Ok(())
}

pub(crate) fn refuse_declarations(source: &str, what: &str) -> Result<(), String> {
    if source.len() > 64 * 1024 {
        return Err(format!("{what} is at most 64 KB"));
    }
    let mut attribute = false;
    for token in tokens(source) {
        match token {
            Token::Other(text)
                if text.trim().is_empty() || text.starts_with("//") || text.starts_with("/*") => {}
            Token::Other(text) => attribute = text == "@",
            Token::Ident(word) => {
                if matches!(word, "enable" | "requires") {
                    return Err(format!("{what} cannot use `{word}`"));
                }
                if attribute
                    && matches!(
                        word,
                        "group" | "binding" | "vertex" | "fragment" | "compute"
                    )
                {
                    return Err(format!("{what} cannot use `@{word}`"));
                }
                attribute = false;
            }
        }
    }
    Ok(())
}

pub(crate) fn validate(source: &str) -> Result<(), String> {
    refuse_declarations(source, "a SurfaceShader")?;
    if !declared_names(source).contains("surface") {
        return Err(
            "a SurfaceShader defines fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput".into(),
        );
    }
    let (clock, code) = generate(std::slice::from_ref(&source.to_owned()), 0);
    let full = WORLD_SHADER_SOURCE.replacen(CLOCK, &clock, 1);
    let offset = full
        .find(STAND_IN)
        .expect("the world shader has the surface_script stand-in");
    let full = full.replacen(STAND_IN, &code, 1);
    check_module(&full, offset + code.find('\n').map_or(0, |end| end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINT: &str = "const STRENGTH: f32 = 0.5;\nfn tint(c: vec3<f32>) -> vec3<f32> { return c * STRENGTH; }\nfn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.color = vec4<f32>(tint(param(0u).xyz) + vec3<f32>(sin(time())), 1.0);\n    out.normal = input.normal;\n    return out;\n}\n";

    #[test]
    fn declaration_restrictions_follow_tokens() {
        assert!(
            refuse_declarations(
                "// @group and enable are only comments\n/* @binding */",
                "test"
            )
            .is_ok()
        );
        for source in [
            "@ /* café */ group(0)",
            "@\nbinding(1)",
            "enable\tf16;",
            "requires\nunrestricted_pointer_parameters;",
        ] {
            assert!(refuse_declarations(source, "test").is_err(), "{source}");
        }
    }

    #[test]
    fn declarations_are_renamed_and_fields_are_not() {
        let names = declared_names(TINT);
        assert_eq!(
            names,
            ["STRENGTH", "tint", "surface"]
                .into_iter()
                .map(String::from)
                .collect()
        );
        let renamed = rename(TINT, &names, "__script3");
        assert!(renamed.contains("fn surface__script3(input: SurfaceInput"));
        assert!(renamed.contains("c * STRENGTH__script3"));
        assert!(renamed.contains("input.normal;"));
        assert!(renamed.contains("param(0u)"));
    }

    #[test]
    fn unicode_comments_preserve_tokens_and_member_access() {
        let source = "/* café /* 雪 */ */ fn surface() { input. /* café */ surface; }";
        let names = declared_names(source);
        assert_eq!(names, ["surface".to_owned()].into_iter().collect());
        let renamed = rename(source, &names, "__script1");
        assert!(renamed.contains("fn surface__script1()"));
        assert!(renamed.contains("input. /* café */ surface;"));
    }

    #[test]
    fn world_shader_errors_report_script_line() {
        let started = asterune_platform::time::Instant::now();
        assert_eq!(validate(TINT), Ok(()));
        eprintln!("validated in {} ms", started.elapsed().as_millis());
        let broken = "fn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput {\n    var out = base;\n    out.color = nope;\n    return out;\n}\n";
        let error = validate(broken).unwrap_err();
        assert!(error.starts_with("line 3:"), "{error}");
        assert!(
            validate("fn other() {}")
                .unwrap_err()
                .contains("fn surface")
        );
        assert!(validate("@group(0) @binding(99) var<uniform> x: f32;\nfn surface(input: SurfaceInput, base: SurfaceOutput) -> SurfaceOutput { return base; }").is_err());
        let (clock, code) = generate(&[TINT.to_owned(), TINT.replace("0.5", "0.25")], 7);
        let full = WORLD_SHADER_SOURCE
            .replacen(CLOCK, &clock, 1)
            .replacen(STAND_IN, &code, 1);
        let module = naga::front::wgsl::parse_str(&full)
            .map_err(|error| error.emit_to_string(&full))
            .unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }
}
