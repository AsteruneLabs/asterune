pub const RUNS_ON_AUTO: u8 = 0;
pub const RUNS_ON_SERVER: u8 = 1;
pub const RUNS_ON_CLIENT: u8 = 2;

const RESERVED_SUFFIXES: [&str; 10] = [
    "meta",
    "data",
    "server",
    "client",
    "script",
    "component",
    "system",
    "json",
    "astra",
    "conflicts",
];

const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn percent(out: &mut String, byte: u8) {
    out.push_str(&format!("%{byte:02X}"));
}

pub fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (index, c) in name.char_indices() {
        let escape = matches!(
            c,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%' | '~'
        ) || c.is_control()
            || (index == 0 && c == '.');
        if escape {
            let mut buffer = [0u8; 4];
            for byte in c.encode_utf8(&mut buffer).bytes() {
                percent(&mut out, byte);
            }
        } else {
            out.push(c);
        }
    }
    let kept = out.trim_end_matches(['.', ' ']).len();
    if kept < out.len() {
        let tail: String = out[kept..].bytes().map(|b| format!("%{b:02X}")).collect();
        out.truncate(kept);
        out.push_str(&tail);
    }
    if out.is_empty() {
        return "%00".to_owned();
    }
    if let Some(dot) = out.rfind('.')
        && RESERVED_SUFFIXES.contains(&out[dot + 1..].to_ascii_lowercase().as_str())
    {
        out.replace_range(dot..=dot, "%2E");
    }
    let lower = out.to_ascii_lowercase();
    let base = lower.split('.').next().unwrap_or_default();
    if DEVICE_NAMES.contains(&base) || base == "init" || base == "place" {
        let first = out.as_bytes()[0];
        out.replace_range(0..1, &format!("%{first:02X}"));
    }
    out
}

pub fn unescape_stem(stem: &str) -> String {
    let stem = stem.split('~').next().unwrap_or_default();
    let bytes = stem.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(hex) = stem.get(at + 1..at + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            at += 3;
            continue;
        }
        out.push(bytes[at]);
        at += 1;
    }
    let name = String::from_utf8_lossy(&out).into_owned();
    if name == "\0" { String::new() } else { name }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScriptKind {
    Script(u8),
    Module,
    Component,
    System,
}

impl ScriptKind {
    pub fn class_name(self) -> &'static str {
        match self {
            Self::Script(_) => "Script",
            Self::Module => "ModuleScript",
            Self::Component => "ComponentDefinition",
            Self::System => "System",
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            Self::Script(RUNS_ON_SERVER) => ".server",
            Self::Script(RUNS_ON_CLIENT) => ".client",
            Self::Script(_) => ".script",
            Self::Module => "",
            Self::Component => ".component",
            Self::System => ".system",
        }
    }
}

pub const CONFLICTS_SUFFIX: &str = ".conflicts.json";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entry {
    Scene { stem: String },
    Script { stem: String, kind: ScriptKind },
    Meta,
    Init,
    Data,
    ConflictReport,
    Directory { stem: String },
    Other,
}

pub fn classify(file_name: &str, directory: bool) -> Entry {
    if file_name.starts_with('.') {
        return Entry::Other;
    }
    if directory {
        return match file_name.strip_suffix(".data") {
            Some(_) => Entry::Data,
            None => Entry::Directory {
                stem: file_name.to_owned(),
            },
        };
    }
    if file_name == "init.json"
        || (file_name.starts_with("init.")
            && (file_name.ends_with(".astra") || file_name.ends_with(".meta.json")))
    {
        return Entry::Init;
    }
    if file_name.ends_with(CONFLICTS_SUFFIX) {
        return Entry::ConflictReport;
    }
    if file_name.ends_with(".meta.json") {
        return Entry::Meta;
    }
    if let Some(stem) = file_name.strip_suffix(".json") {
        return Entry::Scene {
            stem: stem.to_owned(),
        };
    }
    if let Some(stem) = file_name.strip_suffix(".astra") {
        for (suffix, kind) in [
            (".script", ScriptKind::Script(RUNS_ON_AUTO)),
            (".server", ScriptKind::Script(RUNS_ON_SERVER)),
            (".client", ScriptKind::Script(RUNS_ON_CLIENT)),
            (".component", ScriptKind::Component),
            (".system", ScriptKind::System),
        ] {
            if let Some(stem) = stem.strip_suffix(suffix) {
                return Entry::Script {
                    stem: stem.to_owned(),
                    kind,
                };
            }
        }
        return Entry::Script {
            stem: stem.to_owned(),
            kind: ScriptKind::Module,
        };
    }
    Entry::Other
}

pub fn init_script(kind: ScriptKind) -> String {
    format!("init{}.astra", kind.suffix())
}

pub fn meta_of(script_file: &str) -> String {
    format!(
        "{}.meta.json",
        script_file.strip_suffix(".astra").unwrap_or(script_file)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_escape_and_read_back() {
        for name in [
            "Baseplate",
            "a/b\\c:d*e?f\"g<h>i|j",
            "100%",
            "tilde~name",
            ".hidden",
            "trailing. ",
            "CON",
            "con.txt",
            "Config.server",
            "init",
            "place",
            "Ünïcödé ✓",
            "tab\there",
            "",
            "v1.2",
            "House.json",
            "Main.astra",
            "Part.json.conflicts",
        ] {
            let stem = escape_name(name);
            assert!(
                !stem.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '~']),
                "{stem}"
            );
            assert!(!stem.ends_with(['.', ' ']), "{stem}");
            assert_eq!(unescape_stem(&stem), name, "{stem}");
            assert!(!matches!(
                classify(&format!("{stem}.astra"), false),
                Entry::Init | Entry::Meta
            ));
            assert_eq!(
                classify(&format!("{stem}.astra"), false),
                Entry::Script {
                    stem: stem.clone(),
                    kind: ScriptKind::Module
                }
            );
            assert_eq!(
                classify(&format!("{stem}.json"), false),
                Entry::Scene { stem: stem.clone() }
            );
        }
        assert_eq!(escape_name("v1.2"), "v1.2");
        assert_ne!(escape_name("House.json"), "House.json");
        assert_ne!(escape_name("Main.astra"), "Main.astra");
        assert_eq!(
            classify(
                &format!("{}.json", escape_name("Part.json.conflicts")),
                false
            ),
            Entry::Scene {
                stem: escape_name("Part.json.conflicts")
            }
        );
        assert_eq!(unescape_stem("Part~k3f9q"), "Part");
    }

    #[test]
    fn entries_classify() {
        assert_eq!(classify("init.json", false), Entry::Init);
        assert_eq!(classify("init.server.astra", false), Entry::Init);
        assert_eq!(classify("init.meta.json", false), Entry::Init);
        assert_eq!(classify("Main.server.meta.json", false), Entry::Meta);
        assert_eq!(classify("Terrain.data", true), Entry::Data);
        assert_eq!(classify("README.md", false), Entry::Other);
        assert_eq!(
            classify("Part.json.conflicts.json", false),
            Entry::ConflictReport
        );
        assert_eq!(
            classify("Main.client.astra", false),
            Entry::Script {
                stem: "Main".into(),
                kind: ScriptKind::Script(RUNS_ON_CLIENT)
            }
        );
        assert_eq!(meta_of("Main.server.astra"), "Main.server.meta.json");
        assert_eq!(init_script(ScriptKind::Module), "init.astra");
    }
}
