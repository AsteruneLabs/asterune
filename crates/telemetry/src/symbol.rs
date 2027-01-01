pub const OTHER_CRATE: &str = "(other crate)";

const RUST_CRATES: &[&str] = &["alloc", "core", "proc_macro", "std", "test"];

/// Hides the paths in a symbol's type arguments that come from unknown crates.
/// The symbol's own path stays: its source location already places it.
pub fn type_arguments(symbol: &str, dependencies: &[String]) -> String {
    struct Bracket {
        owner_hidden: Option<bool>,
        last_hidden: bool,
    }
    let is_known = |name: &str| {
        RUST_CRATES.contains(&name)
            || name == "asterune"
            || name
                .strip_prefix("asterune_")
                .is_some_and(|name| asterune_log::is_engine_crate(&name.replace('_', "-")))
            || dependencies.iter().any(|known| known == name)
    };
    let mut out = String::with_capacity(symbol.len());
    let mut open: Vec<Bracket> = Vec::new();
    let mut hidden: Option<bool> = None;
    let mut rest = symbol;
    while let Some(next) = rest.chars().next() {
        let taken;
        if rest.starts_with("->") {
            taken = 2;
            out.push_str("->");
            hidden = None;
        } else if let Some(after) = rest.strip_prefix("::") {
            let segment = segment_length(after);
            taken = 2 + segment;
            if segment == 0 || hidden != Some(true) {
                out.push_str(&rest[..taken]);
            }
        } else if next.is_alphanumeric() || next == '_' {
            taken = segment_length(rest);
            let name = &rest[..taken];
            let is_path = rest[taken..].starts_with("::");
            let hide = is_path && !open.is_empty() && !is_known(name);
            out.push_str(if hide { OTHER_CRATE } else { name });
            hidden = Some(hide);
            if is_path && let Some(bracket) = open.last_mut() {
                bracket.last_hidden = hide;
            }
        } else {
            taken = next.len_utf8();
            out.push(next);
            if next == '<' {
                open.push(Bracket {
                    owner_hidden: hidden.take(),
                    last_hidden: false,
                });
            } else if next == '>' {
                hidden = open
                    .pop()
                    .map(|closed| closed.owner_hidden.unwrap_or(closed.last_hidden));
                if let (Some(bracket), Some(hide)) = (open.last_mut(), hidden) {
                    bracket.last_hidden = hide;
                }
            } else {
                hidden = None;
            }
        }
        rest = &rest[taken..];
    }
    out
}

fn segment_length(text: &str) -> usize {
    if text.starts_with('{') {
        return text.find('}').map_or(text.len(), |end| end + 1);
    }
    text.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .unwrap_or(text.len())
}

pub fn registry_crate(place: &str) -> Option<String> {
    let (registry, rest) = place.split_once('/')?;
    if !registry.starts_with("index.crates.io-") {
        return None;
    }
    let folder = rest.split('/').next()?;
    let version = folder
        .match_indices('-')
        .find(|(at, _)| folder[at + 1..].starts_with(|c: char| c.is_ascii_digit()))?
        .0;
    Some(folder[..version].replace('-', "_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_arguments_hide_unknown_crates() {
        for (symbol, expected) in [
            (
                "<secret_kart::boss::lose::{closure#0} as core::ops::function::FnOnce<()>>::call_once",
                "<(other crate) as core::ops::function::FnOnce<()>>::call_once",
            ),
            (
                "core::ptr::drop_in_place::<secret_kart::Boss>",
                "core::ptr::drop_in_place::<(other crate)>",
            ),
            (
                "std::thread::spawn::<<secret_kart::Kart<secret_kart::Boost>>::race, ()>",
                "std::thread::spawn::<<(other crate)<(other crate)>>, ()>",
            ),
            (
                "core::iter::Map<alloc::vec::Vec<u8>, fn(u8) -> secret_kart::Lap>::next",
                "core::iter::Map<alloc::vec::Vec<u8>, fn(u8) -> (other crate)>::next",
            ),
            (
                "core::ops::function::FnOnce::call_once<<u32 as secret_kart::Honk>::honk, ()>",
                "core::ops::function::FnOnce::call_once<<u32 as (other crate)>, ()>",
            ),
            (
                "core::ptr::drop_in_place::<asterune_kart::Boss>",
                "core::ptr::drop_in_place::<(other crate)>",
            ),
        ] {
            assert_eq!(type_arguments(symbol, &[]), expected);
        }
    }

    #[test]
    fn type_arguments_keep_known_crates() {
        let dependencies = ["winit".to_owned()];
        for symbol in [
            "<alloc::boxed::Box<dyn for<'a> core::ops::function::Fn<(&'a winit::window::Window,), Output = ()> + core::marker::Send> as core::ops::drop::Drop>::drop",
            "std::panicking::catch_unwind::<(), asterune_engine::diagnostics::guard::{closure#0}>",
            "<asterune_studio_services::code::Code>::open::<[u8; 4]>",
            "rayon::join::<(), ()>",
            "main",
        ] {
            assert_eq!(type_arguments(symbol, &dependencies), symbol);
        }
    }

    #[test]
    fn registry_crate_drops_version() {
        for (place, expected) in [
            (
                "index.crates.io-1949cf8c6b5b557f/wgpu-core-25.0.0/src/lib.rs:812:9",
                Some("wgpu_core"),
            ),
            (
                "index.crates.io-1949cf8c6b5b557f/x11rb-0.13.1/src/lib.rs:1:1",
                Some("x11rb"),
            ),
            ("crates/studio/src/document.rs:1402:18", None),
            ("<path>.rs:10:5", None),
        ] {
            assert_eq!(registry_crate(place).as_deref(), expected);
        }
    }
}
