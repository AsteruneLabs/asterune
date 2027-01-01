pub const MACHINERY: &[&str] = &[
    "std::backtrace",
    "std::panicking",
    "core::panicking",
    "std::panic",
    "core::panic",
    "rust_begin_unwind",
    "__rustc::rust_begin_unwind",
    "asterune_engine::diagnostics::describe_panic",
    "asterune_engine::diagnostics::install",
    "<alloc::boxed::Box<",
    "std::sys::backtrace",
    "backtrace::",
    "asterune_telemetry::stack::",
];

pub fn is_machinery(function: &str) -> bool {
    MACHINERY.iter().any(|noise| function.starts_with(noise))
}

pub const MESSAGE_LIMIT: usize = 400;

const KEPT_ROOTS: &[&str] = &[
    "/rustc/",
    "/.cargo/registry/src/",
    "/.cargo/git/checkouts/",
    "/crates/",
    "/engine/assets/",
    "/library/",
];

const PROJECT_FILES: &[&str] = &[
    "astg", "astmat", "astra", "astx", "blend", "bmp", "dae", "dds", "exr", "fbx", "flac", "gif",
    "glb", "gltf", "hdr", "ies", "jpeg", "jpg", "json", "ktx2", "lua", "luau", "md", "mp3", "mp4",
    "obj", "ogg", "otf", "png", "stl", "svg", "tga", "tif", "tiff", "toml", "ttf", "txt", "wav",
    "webm", "webp", "wgsl", "zip",
];

pub fn text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (index, line) in input.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&line_text(line, false));
    }
    out
}

pub fn message(input: &str) -> String {
    let first = input.lines().next().unwrap_or_default();
    let cleaned = line_text(first, true);
    clip(&cleaned, MESSAGE_LIMIT)
}

pub fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(limit.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

pub fn location(input: &str) -> String {
    if is_path(input) {
        token_text(input)
    } else {
        text(input)
    }
}

fn line_text(line: &str, message: bool) -> String {
    let line = if message {
        unquote(line)
    } else {
        line.to_owned()
    };
    let mut out = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while !rest.is_empty() {
        let start = rest.find(|c: char| !is_separator(c)).unwrap_or(rest.len());
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if rest.is_empty() {
            break;
        }
        let mut end = rest.find(is_separator).unwrap_or(rest.len());
        // An unquoted path may hold spaces, so it runs to the end of its clause.
        if message && is_absolute(&rest[..end]) && !rest[..end].ends_with(':') {
            end = rest.find(": ").unwrap_or(rest.len());
        }
        let token = &rest[..end];
        out.push_str(&token_text(token));
        rest = &rest[end..];
    }
    out
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '='
        )
}

fn token_text(token: &str) -> String {
    if token.contains("://") {
        return "<url>".to_owned();
    }
    if is_email(token) {
        return "<email>".to_owned();
    }
    if !is_path(token) {
        return file_name(token).unwrap_or_else(|| token.to_owned());
    }
    let normalized = token.replace('\\', "/");
    let rooted = format!("/{normalized}");
    for root in KEPT_ROOTS {
        if let Some(at) = rooted.find(root) {
            let keep = match *root {
                "/crates/" | "/library/" | "/engine/assets/" => &rooted[at + 1..],
                _ => &rooted[at + root.len()..],
            };
            return keep.to_owned();
        }
    }
    let (body, suffix) = split_location(&normalized);
    match extension(body) {
        Some(extension) => format!("<path>.{extension}{suffix}"),
        None => format!("<path>{suffix}"),
    }
}

fn file_name(token: &str) -> Option<String> {
    let (body, suffix) = split_location(token);
    let extension = extension(body)?;
    PROJECT_FILES
        .contains(&extension.to_ascii_lowercase().as_str())
        .then(|| format!("<file>.{extension}{suffix}"))
}

fn is_absolute(token: &str) -> bool {
    let bytes = token.as_bytes();
    let rooted = token.starts_with('/')
        || token.starts_with("~/")
        || token.starts_with("~\\")
        || token.starts_with("\\\\")
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/'));
    rooted
        && token
            .trim_start_matches(['/', '\\'])
            .chars()
            .any(char::is_alphabetic)
}

fn is_path(token: &str) -> bool {
    if is_absolute(token) {
        return true;
    }
    if token.starts_with("./") || token.starts_with("../") {
        return true;
    }
    let separated = token.contains('/') || token.contains('\\');
    let (body, _) = split_location(token);
    separated
        && extension(body).is_some()
        && !token.starts_with("crates/")
        && !token.starts_with("engine/")
}

fn split_location(token: &str) -> (&str, &str) {
    let trimmed = token.trim_end_matches([':', '.']);
    let mut body = trimmed;
    while let Some((head, tail)) = body.rsplit_once(':') {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            body = head;
        } else {
            break;
        }
    }
    (body, &token[body.len()..])
}

fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && (1..=6).contains(&extension.len())
        && extension.chars().all(|c| c.is_ascii_alphanumeric())
        && extension.chars().any(|c| c.is_ascii_alphabetic()))
    .then_some(extension)
}

fn is_email(token: &str) -> bool {
    let Some((user, domain)) = token.split_once('@') else {
        return false;
    };
    !user.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
}

fn unquote(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = opening_quote(rest) {
        let quote = rest[at..].chars().next().expect("a quote is there");
        out.push_str(&rest[..at]);
        out.push(quote);
        out.push('…');
        rest = &rest[at + quote.len_utf8()..];
        let Some((end, close)) = closing_quote(rest, quote) else {
            return out;
        };
        out.push(close);
        rest = &rest[end + close.len_utf8()..];
    }
    out.push_str(rest);
    out
}

fn opening_quote(text: &str) -> Option<usize> {
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        if matches!(c, '"' | '“' | '‘') || (c == '\'' && !before.is_alphanumeric()) {
            return Some(at);
        }
        before = c;
    }
    None
}

fn closing_quote(text: &str, open: char) -> Option<(usize, char)> {
    let close = match open {
        '“' => '”',
        '‘' => '’',
        same => same,
    };
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        let after = text[at + c.len_utf8()..].chars().next();
        let apostrophe = matches!(c, '\'' | '’') && after.is_some_and(char::is_alphanumeric);
        if c == close && !escaped && !apostrophe {
            return Some((at, close));
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_paths_preserve_engine_relative_location() {
        assert_eq!(
            text("Cannot read /home/ada/Games/Kart/places/start.astx: denied"),
            "Cannot read <path>.astx: denied"
        );
        assert_eq!(
            text("at ~/Secret Project/level.glb"),
            "at <path> <path>.glb"
        );
        assert_eq!(
            text("C:\\Users\\ada\\Documents\\kart.astg is locked"),
            "<path>.astg is locked"
        );
        assert_eq!(text("opened /home/ada/Games/Kart"), "opened <path>");
        assert_eq!(
            text(
                "  at /home/ada/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/wgpu-25.0.0/src/lib.rs:812:9"
            ),
            "  at index.crates.io-1949cf8c6b5b557f/wgpu-25.0.0/src/lib.rs:812:9"
        );
        assert_eq!(
            text(
                "at /rustc/4d91de4e48198da2e33413efdcd9cd2cc0c46688/library/core/src/option.rs:2015:5"
            ),
            "at 4d91de4e48198da2e33413efdcd9cd2cc0c46688/library/core/src/option.rs:2015:5"
        );
        assert_eq!(
            text("at /home/ada/src/asterune/crates/render/src/render/gfx.rs:120:14"),
            "at crates/render/src/render/gfx.rs:120:14"
        );
        assert_eq!(
            text("at: crates/studio/src/document.rs:1402:18"),
            "at: crates/studio/src/document.rs:1402:18",
            "the engine's own source locations are kept"
        );
        assert_eq!(
            text("I/O error, 1/2 done, read/write"),
            "I/O error, 1/2 done, read/write"
        );
        assert_eq!(text("Imported Props/crate.fbx"), "Imported <path>.fbx");
    }

    #[test]
    fn message_paths_with_spaces_removed_whole() {
        assert_eq!(
            message("Cannot read /home/ada/My Games/Kart Two/start.astx: denied"),
            "Cannot read <path>.astx: denied"
        );
        assert_eq!(
            message(r"Opened C:\Users\Ada Byron\Secret Kart"),
            "Opened <path>"
        );
        assert_eq!(
            location("/home/ada/My Secret Kart/src/boss.rs:10:5"),
            "<path>.rs:10:5"
        );
    }

    #[test]
    fn windows_engine_location_preserved() {
        assert_eq!(
            location(r"crates\studio\src\document.rs:1402:18"),
            "crates/studio/src/document.rs:1402:18"
        );
    }

    #[test]
    fn bare_project_file_names_removed() {
        assert_eq!(
            message("Skipped castle.glb, see lib.rs:12 and wgpu 25.0.0"),
            "Skipped <file>.glb, see lib.rs:12 and wgpu 25.0.0"
        );
    }

    #[test]
    fn sanitization_removes_addresses_and_quoted_text() {
        assert_eq!(
            message("fetch https://cdn.example.com/a.png failed for ada@example.com"),
            "fetch <url> failed for <email>"
        );
        assert_eq!(
            message("Model \"Grandma's House\" has no root part"),
            "Model \"…\" has no root part"
        );
        assert_eq!(
            message("called `Option::unwrap()` on a `None` value"),
            "called `Option::unwrap()` on a `None` value",
            "code in backticks is kept"
        );
        assert_eq!(
            message("Place 'Grandma's House' isn't 'ready'"),
            "Place '…' isn't '…'"
        );
        assert_eq!(
            message(r#"Scene "the \"old\" castle" is empty"#),
            r#"Scene "…" is empty"#
        );
        assert_eq!(message("Scene “Castle” is empty"), "Scene “…” is empty");
        assert_eq!(message("Scene 'Castle\nKeep' is empty"), "Scene '…");
        assert_eq!(message("first line\nsecond line"), "first line");
        assert_eq!(message(&"x".repeat(1000)).chars().count(), MESSAGE_LIMIT);
    }
}
