use std::path::PathBuf;
use std::process::Command;

use super::{Source, Sources};
use crate::GuiFontFace;
use crate::text_metrics::fallback::weight_rank;

const NORMAL_WIDTH: u32 = 100;

#[cfg_attr(test, allow(dead_code))]
pub(super) fn find() -> Sources {
    let (interface, mono) = std::thread::scope(|scope| {
        let mono = scope.spawn(|| chosen(true));
        (chosen(false), mono.join().unwrap_or_default())
    });
    GuiFontFace::ALL.map(|face| {
        let family = if face.monospaced() { &mono } else { &interface };
        pick(family, face)
    })
}

/// The fonts of the family the desktop's settings name.
fn chosen(mono: bool) -> Vec<Listed> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let family = if desktop.split(':').any(|name| name == "KDE") {
        kde_family(&kde_settings().unwrap_or_default(), mono)
    } else {
        let key = if mono {
            "monospace-font-name"
        } else {
            "font-name"
        };
        output("gsettings", &["get", "org.gnome.desktop.interface", key])
            .and_then(|value| pango_family(&value))
    };
    let Some(family) = family else {
        return Vec::new();
    };
    let listed = list(&family);
    if !listed.is_empty() || !is_alias(&family) {
        return listed;
    }
    output("fc-match", &["--format=%{family[0]}", &pattern(&family)])
        .map(|family| list(&family))
        .unwrap_or_default()
}

fn output(program: &str, arguments: &[&str]) -> Option<String> {
    let output = asterune_spawn::output(Command::new(program).args(arguments)).ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn kde_settings() -> Option<String> {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    asterune_platform::fs::read_to_string(folder.join("kdeglobals")).ok()
}

pub(super) fn kde_family(settings: &str, mono: bool) -> Option<String> {
    let (key, default) = if mono {
        ("fixed", "Hack")
    } else {
        ("font", "Noto Sans")
    };
    let chosen = settings
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[General]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.split(',').next().unwrap_or("").trim())
        });
    Some(
        chosen
            .filter(|family| !family.is_empty())
            .unwrap_or(default)
            .to_owned(),
    )
}

/// The family in a Pango description such as `'Cantarell Bold 11'`.
pub(super) fn pango_family(value: &str) -> Option<String> {
    const STYLES: [&str; 24] = [
        "thin",
        "ultralight",
        "extralight",
        "light",
        "semilight",
        "demilight",
        "book",
        "regular",
        "normal",
        "roman",
        "medium",
        "semibold",
        "demibold",
        "bold",
        "ultrabold",
        "extrabold",
        "heavy",
        "black",
        "italic",
        "oblique",
        "condensed",
        "semicondensed",
        "extracondensed",
        "expanded",
    ];
    let value = value.trim().trim_matches(['\'', '"']);
    let mut words: Vec<&str> = value.split_whitespace().collect();
    let sized = |word: &&str| word.trim_end_matches("px").parse::<f32>().is_ok();
    words.pop_if(|word| sized(&&**word));
    while words.len() > 1
        && let Some(last) = words.last()
        && STYLES.contains(&last.replace('-', "").to_ascii_lowercase().as_str())
    {
        words.pop();
    }
    let family = words.join(" ");
    let family = family.trim_end_matches(',');
    (!family.is_empty()).then(|| family.to_owned())
}

fn is_alias(family: &str) -> bool {
    [
        "sans",
        "sans-serif",
        "serif",
        "monospace",
        "mono",
        "system-ui",
    ]
    .iter()
    .any(|alias| family.eq_ignore_ascii_case(alias))
}

fn pattern(family: &str) -> String {
    let mut pattern = String::new();
    for character in family.chars() {
        if matches!(character, '\\' | '-' | ':' | ',') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern
}

fn list(family: &str) -> Vec<Listed> {
    output(
        "fc-list",
        &[
            "--format=%{index}|%{weight}|%{slant}|%{width}|%{file}\n",
            &pattern(family),
        ],
    )
    .map(|lines| lines.lines().filter_map(Listed::parse).collect())
    .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    path: PathBuf,
    index: u32,
    weights: [u32; 2],
    italic: bool,
    width: u32,
}

impl Listed {
    pub(super) fn parse(line: &str) -> Option<Listed> {
        let mut fields = line.splitn(5, '|');
        let index = fields.next()?.parse::<u32>().ok()?;
        let [light, heavy] = range(fields.next()?)?;
        let [_, slant] = range(fields.next()?)?;
        let [narrow, wide] = range(fields.next()?)?;
        Some(Listed {
            path: PathBuf::from(fields.next().filter(|path| !path.is_empty())?),
            // The upper half numbers a variable font's named instances.
            index: index & 0xFFFF,
            weights: [css_weight(light), css_weight(heavy)],
            italic: slant > 0.0,
            width: (NORMAL_WIDTH as f32).clamp(narrow, wide) as u32,
        })
    }
}

/// `80`, or `[0 210]` for an axis.
fn range(field: &str) -> Option<[f32; 2]> {
    let mut ends = field
        .trim_matches(['[', ']'])
        .split_whitespace()
        .map(|end| end.parse::<f32>().ok());
    let low = ends.next()??;
    let high = ends.next().flatten().unwrap_or(low);
    (low <= high).then_some([low, high])
}

fn css_weight(weight: f32) -> u32 {
    const WEIGHTS: [(f32, f32); 11] = [
        (0.0, 100.0),
        (40.0, 200.0),
        (50.0, 300.0),
        (55.0, 350.0),
        (75.0, 380.0),
        (80.0, 400.0),
        (100.0, 500.0),
        (180.0, 600.0),
        (200.0, 700.0),
        (205.0, 800.0),
        (210.0, 900.0),
    ];
    let css = WEIGHTS.windows(2).find_map(|pair| {
        let [(low, from), (high, to)] = [pair[0], pair[1]];
        (weight <= high).then(|| from + (to - from) * (weight - low).max(0.0) / (high - low))
    });
    css.unwrap_or(900.0).round() as u32
}

pub(super) fn pick(family: &[Listed], face: GuiFontFace) -> Option<Source> {
    let italic = matches!(face, GuiFontFace::Italic | GuiFontFace::MonoItalic);
    let weight = |listed: &Listed| face.weight().clamp(listed.weights[0], listed.weights[1]);
    family
        .iter()
        .filter(|listed| listed.italic == italic)
        .min_by_key(|listed| {
            (
                listed.width.abs_diff(NORMAL_WIDTH),
                weight_rank(face.weight(), weight(listed)),
                &listed.path,
                listed.index,
            )
        })
        .map(|listed| Source {
            path: listed.path.clone(),
            index: listed.index,
            weight: weight(listed),
        })
}
