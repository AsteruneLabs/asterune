use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value as JsonValue, json};
use toml_edit::{Array, DocumentMut, Item, Table, Value as TomlValue};

use crate::atomic_file;

pub const SERVER: &str = "asterune-studio";

#[derive(Clone, Copy)]
enum Format {
    Json { key: &'static str },
    Toml { key: &'static str },
}

pub struct Client {
    pub id: &'static str,
    pub label: &'static str,
    format: Format,
    path: fn() -> Option<PathBuf>,
}

fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|home| !home.as_os_str().is_empty())
}

fn application(name: &str) -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(name))
    } else if cfg!(target_os = "macos") {
        Some(
            home()?
                .join("Library")
                .join("Application Support")
                .join(name),
        )
    } else {
        Some(
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or(home()?.join(".config"))
                .join(name),
        )
    }
}

pub const CLIENTS: &[Client] = &[
    Client {
        id: "codex",
        label: "Codex",
        format: Format::Toml { key: "mcp_servers" },
        path: || {
            Some(
                std::env::var_os("CODEX_HOME")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or(home()?.join(".codex"))
                    .join("config.toml"),
            )
        },
    },
    Client {
        id: "claude-code",
        label: "Claude Code",
        format: Format::Json { key: "mcpServers" },
        path: || Some(home()?.join(".claude.json")),
    },
    Client {
        id: "claude-desktop",
        label: "Claude Desktop",
        format: Format::Json { key: "mcpServers" },
        path: || Some(application("Claude")?.join("claude_desktop_config.json")),
    },
    Client {
        id: "cursor",
        label: "Cursor",
        format: Format::Json { key: "mcpServers" },
        path: || Some(home()?.join(".cursor").join("mcp.json")),
    },
    Client {
        id: "windsurf",
        label: "Windsurf",
        format: Format::Json { key: "mcpServers" },
        path: || {
            Some(
                home()?
                    .join(".codeium")
                    .join("windsurf")
                    .join("mcp_config.json"),
            )
        },
    },
    Client {
        id: "vscode",
        label: "VS Code",
        format: Format::Json { key: "servers" },
        path: || Some(application("Code")?.join("User").join("mcp.json")),
    },
];

pub fn display_name(reported: &str) -> String {
    const REPORTED: &[(&str, &str)] = &[
        ("claude-ai", "claude-desktop"),
        ("codex-mcp-client", "codex"),
        ("cursor-vscode", "cursor"),
    ];
    let id = REPORTED
        .iter()
        .find(|(name, _)| *name == reported)
        .map_or(reported, |(_, id)| id);
    CLIENTS
        .iter()
        .find(|client| client.id == id)
        .map_or_else(|| reported.to_owned(), |client| client.label.to_owned())
}

impl Client {
    pub fn path(&self) -> Option<PathBuf> {
        (self.path)()
    }
    pub fn present(&self) -> bool {
        let Some(path) = self.path() else {
            return false;
        };
        asterune_platform::fs::exists(&path) || path.parent().is_some_and(Path::exists)
    }
    pub fn installed(&self) -> Option<String> {
        let path = self.path()?;
        match self.format {
            Format::Json { key } => {
                let value: JsonValue =
                    serde_json::from_slice(&asterune_platform::fs::read(path).ok()?).ok()?;
                value[key][SERVER]["command"].as_str().map(str::to_owned)
            }
            Format::Toml { key } => asterune_platform::fs::read_to_string(path)
                .ok()?
                .parse::<DocumentMut>()
                .ok()?
                .get(key)?
                .get(SERVER)?
                .get("command")?
                .as_str()
                .map(str::to_owned),
        }
    }
    pub fn install(&self, executable: &Path) -> Result<PathBuf> {
        let path = self.path().with_context(|| {
            format!("Cannot locate the configuration folder for {}", self.label)
        })?;
        match self.format {
            Format::Json { key } => install_json(&path, key, executable)?,
            Format::Toml { key } => install_toml(&path, key, executable, self.label)?,
        }
        Ok(path)
    }
    pub fn uninstall(&self) -> Result<bool> {
        let Some(path) = self
            .path()
            .filter(|path| asterune_platform::fs::exists(path))
        else {
            return Ok(false);
        };
        match self.format {
            Format::Json { key } => uninstall_json(&path, key),
            Format::Toml { key } => uninstall_toml(&path, key),
        }
    }
}

fn install_json(path: &Path, key: &str, executable: &Path) -> Result<()> {
    let mut document = match asterune_platform::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<JsonValue>(&bytes).with_context(|| {
            format!(
                "{} is not valid JSON; fix or move it, then install again",
                path.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    if !document.is_object() {
        document = json!({});
    }
    let servers = document
        .as_object_mut()
        .expect("object")
        .entry(key)
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers
        .as_object_mut()
        .expect("object")
        .insert(SERVER.to_owned(), entry(executable));
    write_atomic(path, &format!("{document:#}\n"))
}

fn install_toml(path: &Path, key: &str, executable: &Path, label: &str) -> Result<()> {
    let mut document = match asterune_platform::fs::read_to_string(path) {
        Ok(text) => text.parse::<DocumentMut>().with_context(|| {
            format!(
                "{} is not valid TOML; fix or move it, then install again",
                path.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => DocumentMut::new(),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    let servers = document
        .as_table_mut()
        .entry(key)
        .or_insert_with(|| Item::Table(Table::new()));
    if !servers.is_table() {
        *servers = Item::Table(Table::new());
    }
    let mut server = Table::new();
    server.insert(
        "command",
        toml_edit::value(executable.display().to_string()),
    );
    let mut args = Array::new();
    args.push("mcp");
    server.insert("args", Item::Value(TomlValue::Array(args)));
    servers
        .as_table_mut()
        .expect("table")
        .insert(SERVER, Item::Table(server));
    write_atomic(path, &document.to_string()).with_context(|| format!("cannot configure {label}"))
}

fn uninstall_json(path: &Path, key: &str) -> Result<bool> {
    let mut document: JsonValue = serde_json::from_slice(&asterune_platform::fs::read(path)?)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    let removed = document
        .get_mut(key)
        .and_then(JsonValue::as_object_mut)
        .is_some_and(|servers| servers.remove(SERVER).is_some());
    if removed {
        write_atomic(path, &format!("{document:#}\n"))?;
    }
    Ok(removed)
}

fn uninstall_toml(path: &Path, key: &str) -> Result<bool> {
    let mut document = asterune_platform::fs::read_to_string(path)?
        .parse::<DocumentMut>()
        .with_context(|| format!("{} is not valid TOML", path.display()))?;
    let removed = document
        .get_mut(key)
        .and_then(Item::as_table_mut)
        .is_some_and(|servers| servers.remove(SERVER).is_some());
    if removed {
        write_atomic(path, &document.to_string())?;
    }
    Ok(removed)
}

fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        asterune_platform::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    atomic_file::write(path, contents.as_bytes())
}

pub fn find(id: &str) -> Option<&'static Client> {
    CLIENTS.iter().find(|client| client.id == id)
}

pub fn entry(executable: &Path) -> JsonValue {
    json!({"command": executable.display().to_string(), "args": ["mcp"]})
}

pub fn snippet(executable: &Path) -> String {
    let mut servers = Map::new();
    servers.insert(SERVER.to_owned(), entry(executable));
    format!("{:#}", json!({ "mcpServers": servers }))
}

pub fn executable() -> Result<PathBuf> {
    asterune_update::client::lasting_executable().context("cannot find this executable's path")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_maps_reported_ids() {
        assert_eq!(display_name("claude-code"), "Claude Code");
        assert_eq!(display_name("claude-ai"), "Claude Desktop");
        assert_eq!(display_name("codex-mcp-client"), "Codex");
        assert_eq!(display_name("my-own-agent"), "my-own-agent");
    }

    #[test]
    fn install_replaces_entry() {
        let directory = asterune_testkit::scratch_path("clients");
        let _ = asterune_platform::fs::remove_dir_all(&directory);
        asterune_platform::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("mcp.json");
        asterune_platform::fs::write(
            &path,
            r#"{"mcpServers":{"other":{"command":"keep-me"},"asterune-studio":{"command":"/old/studio","args":["mcp","9877"]}},"unrelated":true}"#,
        )
        .unwrap();
        let client = Client {
            id: "test",
            label: "Test",
            format: Format::Json { key: "mcpServers" },
            path: || None,
        };
        let written = install_at(&client, &path, Path::new("/new/asterune-studio")).unwrap();
        let value: JsonValue =
            serde_json::from_slice(&asterune_platform::fs::read(&written).unwrap()).unwrap();
        assert_eq!(value["mcpServers"]["other"]["command"], "keep-me");
        assert_eq!(value["unrelated"], true);
        assert_eq!(
            value["mcpServers"][SERVER],
            json!({"command":"/new/asterune-studio","args":["mcp"]}),
            "a reinstall replaces the stale port and token, and adds no second entry"
        );
        let _ = asterune_platform::fs::remove_dir_all(&directory);
    }

    #[test]
    fn install_creates_missing_file() {
        let directory = asterune_testkit::scratch_path("clients-new");
        let _ = asterune_platform::fs::remove_dir_all(&directory);
        let path = directory.join("nested").join("mcp.json");
        let client = Client {
            id: "test",
            label: "Test",
            format: Format::Json { key: "servers" },
            path: || None,
        };
        install_at(&client, &path, Path::new("/opt/asterune-studio")).unwrap();
        let value: JsonValue =
            serde_json::from_slice(&asterune_platform::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["servers"][SERVER]["args"], json!(["mcp"]));
        let _ = asterune_platform::fs::remove_dir_all(&directory);
    }

    fn install_at(client: &Client, path: &Path, executable: &Path) -> Result<PathBuf> {
        PINNED.with(|pinned| *pinned.borrow_mut() = Some(path.to_path_buf()));
        let pinned = Client {
            id: client.id,
            label: client.label,
            format: client.format,
            path: || PINNED.with(|pinned| pinned.borrow().clone()),
        };
        let outcome = pinned.install(executable);
        PINNED.with(|pinned| *pinned.borrow_mut() = None);
        outcome
    }

    #[test]
    fn codex_toml_install_round_trip() {
        let directory = asterune_testkit::scratch_path("codex");
        let _ = asterune_platform::fs::remove_dir_all(&directory);
        asterune_platform::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("config.toml");
        asterune_platform::fs::write(
            &path,
            "# keep this comment\nmodel = \"gpt-5\"\n\n[mcp_servers.other]\ncommand = \"keep-me\"\n\n[mcp_servers.asterune-studio]\ncommand = \"/old/studio\"\nargs = [\"mcp\", \"9877\"]\n",
        )
        .unwrap();
        let client = find("codex").expect("the Codex client is offered");
        assert_eq!(client.label, "Codex");

        install_at(client, &path, Path::new("/new/asterune-studio")).unwrap();
        install_at(client, &path, Path::new("/new/asterune-studio")).unwrap();
        let written = asterune_platform::fs::read_to_string(&path).unwrap();
        let value = written.parse::<DocumentMut>().unwrap();
        assert!(written.contains("# keep this comment"));
        assert_eq!(value["model"].as_str(), Some("gpt-5"));
        assert_eq!(
            value["mcp_servers"]["other"]["command"].as_str(),
            Some("keep-me")
        );
        assert_eq!(
            value["mcp_servers"][SERVER]["command"].as_str(),
            Some("/new/asterune-studio")
        );
        assert_eq!(
            value["mcp_servers"][SERVER]["args"]
                .as_array()
                .map(Array::len),
            Some(1),
            "a reinstall replaces stale arguments instead of appending"
        );
        assert_eq!(
            value["mcp_servers"][SERVER]["args"][0].as_str(),
            Some("mcp")
        );

        PINNED.with(|pinned| *pinned.borrow_mut() = Some(path.clone()));
        let pinned = Client {
            id: client.id,
            label: client.label,
            format: client.format,
            path: || PINNED.with(|pinned| pinned.borrow().clone()),
        };
        assert_eq!(pinned.installed().as_deref(), Some("/new/asterune-studio"));
        assert!(pinned.uninstall().unwrap());
        PINNED.with(|pinned| *pinned.borrow_mut() = None);
        let value = asterune_platform::fs::read_to_string(&path)
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        assert!(value["mcp_servers"].get(SERVER).is_none());
        assert_eq!(
            value["mcp_servers"]["other"]["command"].as_str(),
            Some("keep-me")
        );
        let _ = asterune_platform::fs::remove_dir_all(&directory);
    }

    thread_local! {
        static PINNED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    }
}
