use asterune_platform::time::Duration;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub running: bool,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<HashMap<i64, mpsc::Sender<Result<Value, String>>>>,
    diagnostics: Mutex<HashMap<PathBuf, Vec<Value>>>,
    revision: AtomicU64,
    status: Mutex<Status>,
    progress: Mutex<HashMap<String, String>>,
    alive: AtomicBool,
}

type Writer = Box<dyn std::io::Write + Send>;

pub struct Analyzer {
    child: asterune_spawn::Child,
    writer: Arc<Mutex<Writer>>,
    next: AtomicI64,
    shared: Arc<Shared>,
    opened: HashMap<PathBuf, i32>,
    legend: Option<Legend>,
}

#[derive(Clone, Debug, Default)]
pub struct Legend {
    pub types: Vec<String>,
    pub modifiers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub line: u32,
    pub column: u32,
    pub length: u32,
    pub kind: &'static str,
    pub modifiers: u8,
}

pub fn uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%' && index + 2 < raw.len() {
            let hex = std::str::from_utf8(&raw[index + 1..index + 3]).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            bytes.push(raw[index]);
            index += 1;
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    let text = if cfg!(windows) {
        text.trim_start_matches('/').to_owned()
    } else {
        text
    };
    Some(PathBuf::from(text))
}

fn send(writer: &Mutex<Writer>, message: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(message).unwrap_or_default();
    let mut writer = writer.lock().unwrap_or_else(|poison| poison.into_inner());
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

impl Analyzer {
    pub fn start(binary: &Path, root: &Path, manifest: &Path, target: &Path) -> Result<Self> {
        let mut command = Command::new(binary);
        command
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        asterune_build::native::below_interface(&mut command);
        let mut child = asterune_spawn::Child::start_with(
            &mut command,
            asterune_spawn::Piped {
                stdin: true,
                stdout: true,
                stderr: false,
            },
            asterune_spawn::Options {
                own_group: false,
                nice: 10,
            },
        )
        .with_context(|| format!("cannot start {}", binary.display()))?;
        let stdin = child.take_stdin().expect("piped");
        let stdout = child.take_stdout().expect("piped");
        let writer = Arc::new(Mutex::new(stdin));
        let shared = Arc::new(Shared::default());
        shared.alive.store(true, Ordering::SeqCst);
        {
            let shared = Arc::clone(&shared);
            let writer = Arc::clone(&writer);
            asterune_platform::thread::Builder::new()
                .name("rust-analyzer".into())
                .spawn(move || read_loop(BufReader::new(stdout), &shared, &writer))?;
        }
        let analyzer = Self {
            child,
            writer,
            next: AtomicI64::new(1),
            shared,
            opened: HashMap::new(),
            legend: None,
        };
        let mut analyzer = analyzer;
        let initialized = analyzer.request(
            "initialize",
            json!({
                "processId": asterune_platform::process_id(),
                "rootUri": uri(root),
                "workspaceFolders": [{ "uri": uri(root), "name": "game" }],
                "capabilities": {
                    "general": { "positionEncodings": ["utf-8"] },
                    "window": { "workDoneProgress": true },
                    "experimental": { "serverStatusNotification": true },
                    "textDocument": {
                        "synchronization": { "didSave": true },
                        "publishDiagnostics": { "relatedInformation": false },
                        "completion": {
                            "completionItem": {
                                "snippetSupport": true,
                                "documentationFormat": ["markdown", "plaintext"],
                                "labelDetailsSupport": true,
                            }
                        },
                        "hover": { "contentFormat": ["plaintext", "markdown"] },
                        "signatureHelp": {
                            "signatureInformation": {
                                "documentationFormat": ["plaintext"],
                                "parameterInformation": { "labelOffsetSupport": true },
                            }
                        },
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        "foldingRange": { "lineFoldingOnly": true },
                        "rename": { "prepareSupport": true },
                        "codeAction": {
                            "codeActionLiteralSupport": {
                                "codeActionKind": {
                                    "valueSet": [
                                        "", "quickfix", "refactor", "refactor.extract",
                                        "refactor.inline", "refactor.rewrite", "source",
                                        "source.organizeImports",
                                    ],
                                },
                            },
                            "isPreferredSupport": true,
                            "dataSupport": true,
                            "resolveSupport": { "properties": ["edit"] },
                        },
                        "inlayHint": { "dynamicRegistration": false },
                        "semanticTokens": {
                            "requests": { "full": true, "range": false },
                            "tokenTypes": [],
                            "tokenModifiers": [],
                            "formats": ["relative"],
                            "overlappingTokenSupport": false,
                            "multilineTokenSupport": false,
                        },
                    },
                    "workspace": {
                        "workspaceEdit": {
                            "documentChanges": true,
                            "resourceOperations": ["create", "rename", "delete"],
                        },
                        "didChangeWatchedFiles": { "dynamicRegistration": true },
                    },
                },
                "initializationOptions": {
                    "linkedProjects": [manifest],
                    "cargo": { "targetDir": target, "buildScripts": { "enable": true } },
                    "procMacro": { "enable": true },
                    "files": { "watcher": "client" },
                    "checkOnSave": true,
                    "check": { "command": "check" },
                    "completion": { "autoimport": { "enable": true } },
                },
            }),
            Duration::from_secs(30),
        );
        let initialized =
            initialized.map_err(|error| anyhow!("rust-analyzer did not start: {error}"))?;
        let legend = &initialized["capabilities"]["semanticTokensProvider"]["legend"];
        let names = |key: &str| -> Vec<String> {
            legend[key]
                .as_array()
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|name| name.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        analyzer.legend = Some(Legend {
            types: names("tokenTypes"),
            modifiers: names("tokenModifiers"),
        })
        .filter(|legend| !legend.types.is_empty());
        analyzer.notify("initialized", json!({}));
        Ok(analyzer)
    }

    pub fn running(&mut self) -> bool {
        self.shared.alive.load(Ordering::SeqCst) && matches!(self.child.try_wait(), Ok(None))
    }

    pub fn status(&self) -> Status {
        let mut status = self
            .shared
            .status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default();
        status.running = self.shared.alive.load(Ordering::SeqCst);
        if status.doing.is_none() {
            status.doing = self
                .shared
                .progress
                .lock()
                .ok()
                .and_then(|progress| progress.values().next().cloned());
        }
        status
    }

    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::SeqCst)
    }

    pub fn request(&self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
        if !self.shared.alive.load(Ordering::SeqCst) {
            return Err("rust-analyzer is not running".into());
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tell, answer) = mpsc::channel();
        self.shared
            .pending
            .lock()
            .map_err(|_| "poisoned")?
            .insert(id, tell);
        send(
            &self.writer,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .map_err(|error| error.to_string())?;
        match answer.recv_timeout(wait) {
            Ok(result) => result,
            Err(_) => {
                if let Ok(mut pending) = self.shared.pending.lock() {
                    pending.remove(&id);
                }
                self.notify("$/cancelRequest", json!({ "id": id }));
                Err("rust-analyzer request timed out".into())
            }
        }
    }

    pub fn request_later(
        &self,
        method: &str,
        params: Value,
    ) -> Result<mpsc::Receiver<Result<Value, String>>, String> {
        self.request_tagged(method, params)
            .map(|(_, answer)| answer)
    }

    pub fn cancel(&self, id: i64) {
        if let Ok(mut pending) = self.shared.pending.lock()
            && pending.remove(&id).is_some()
        {
            self.notify("$/cancelRequest", json!({ "id": id }));
        }
    }

    pub fn request_tagged(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(i64, mpsc::Receiver<Result<Value, String>>), String> {
        if !self.shared.alive.load(Ordering::SeqCst) {
            return Err("rust-analyzer is not running".into());
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tell, answer) = mpsc::channel();
        self.shared
            .pending
            .lock()
            .map_err(|_| "poisoned")?
            .insert(id, tell);
        send(
            &self.writer,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .map_err(|error| error.to_string())?;
        Ok((id, answer))
    }

    pub fn semantic_tokens(&self, path: &Path) -> Option<mpsc::Receiver<Result<Value, String>>> {
        self.legend.as_ref()?;
        self.request_later(
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri(path) } }),
        )
        .ok()
    }

    pub fn tokens(&self, answer: &Value) -> Vec<Token> {
        let Some(legend) = &self.legend else {
            return Vec::new();
        };
        decode_tokens(legend, answer)
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = send(
            &self.writer,
            &json!({ "jsonrpc": "2.0", "method": method, "params": params }),
        );
    }

    pub fn sync(&mut self, path: &Path, text: &str) {
        match self.opened.get_mut(path) {
            Some(version) => {
                *version += 1;
                let version = *version;
                self.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": { "uri": uri(path), "version": version },
                        "contentChanges": [{ "text": text }],
                    }),
                );
            }
            None => {
                self.opened.insert(path.to_path_buf(), 1);
                self.notify(
                    "textDocument/didOpen",
                    json!({
                        "textDocument": {
                            "uri": uri(path),
                            "languageId": language_id(path),
                            "version": 1,
                            "text": text,
                        }
                    }),
                );
            }
        }
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.opened.contains_key(path)
    }

    pub fn close(&mut self, path: &Path) {
        if self.opened.remove(path).is_some() {
            self.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": uri(path) } }),
            );
        }
    }

    pub fn saved(&self, path: &Path) {
        self.notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": uri(path) } }),
        );
    }

    pub fn diagnostics(&self, path: &Path) -> Vec<Value> {
        self.shared
            .diagnostics
            .lock()
            .ok()
            .and_then(|all| all.get(path).cloned())
            .unwrap_or_default()
    }

    pub fn all_diagnostics(&self) -> HashMap<PathBuf, Vec<Value>> {
        self.shared
            .diagnostics
            .lock()
            .map(|all| all.clone())
            .unwrap_or_default()
    }

    pub fn at_params(path: &Path, line: u64, column: u64, extra: Value) -> Value {
        let mut params = json!({
            "textDocument": { "uri": uri(path) },
            "position": { "line": line.saturating_sub(1), "character": column.saturating_sub(1) },
        });
        if let (Value::Object(params), Value::Object(extra)) = (&mut params, extra) {
            params.extend(extra);
        }
        params
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        let _ = self.request("shutdown", Value::Null, Duration::from_millis(300));
        self.notify("exit", Value::Null);
        asterune_platform::thread::sleep(Duration::from_millis(20));
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn language_id(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("rs") => "rust",
        Some("toml") => "toml",
        _ => "plaintext",
    }
}

fn read_loop(mut reader: impl BufRead, shared: &Shared, writer: &Mutex<Writer>) {
    while let Some(message) = read_message(&mut reader) {
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").cloned();
        match (method, id) {
            (None, Some(id)) => {
                let Some(id) = id.as_i64() else { continue };
                let tell = shared
                    .pending
                    .lock()
                    .ok()
                    .and_then(|mut pending| pending.remove(&id));
                if let Some(tell) = tell {
                    let answer = match message.get("error") {
                        Some(error) => Err(error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("error")
                            .to_owned()),
                        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = tell.send(answer);
                }
            }
            (Some(method), Some(id)) => {
                let result = match method {
                    "workspace/configuration" => {
                        let count = message["params"]["items"].as_array().map_or(0, Vec::len);
                        Value::Array(vec![Value::Null; count])
                    }
                    _ => Value::Null,
                };
                let _ = send(
                    writer,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                );
            }
            (Some("textDocument/publishDiagnostics"), None) => {
                let params = &message["params"];
                let Some(path) = params["uri"].as_str().and_then(path_of) else {
                    continue;
                };
                let list = params["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if let Ok(mut all) = shared.diagnostics.lock() {
                    if list.is_empty() {
                        all.remove(&path);
                    } else {
                        all.insert(path, list);
                    }
                }
                shared.revision.fetch_add(1, Ordering::SeqCst);
            }
            (Some("experimental/serverStatus"), None) => {
                let params = &message["params"];
                if let Ok(mut status) = shared.status.lock() {
                    status.ready = params["quiescent"].as_bool().unwrap_or(false);
                    status.problem = params["message"]
                        .as_str()
                        .filter(|_| params["health"].as_str() != Some("ok"))
                        .map(str::to_owned);
                }
                shared.revision.fetch_add(1, Ordering::SeqCst);
            }
            (Some("$/progress"), None) => {
                let params = &message["params"];
                let token = params["token"].to_string();
                let value = &params["value"];
                if let Ok(mut progress) = shared.progress.lock() {
                    match value["kind"].as_str() {
                        Some("begin") => {
                            let title = value["title"].as_str().unwrap_or_default().to_owned();
                            progress.insert(token, title);
                        }
                        Some("end") => {
                            progress.remove(&token);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    shared.alive.store(false, Ordering::SeqCst);
    if let Ok(mut pending) = shared.pending.lock() {
        for (_, tell) in pending.drain() {
            let _ = tell.send(Err("rust-analyzer stopped".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_round_trip() {
        let path = if cfg!(windows) {
            PathBuf::from("C:/Games/My Game/src/a#b.rs")
        } else {
            PathBuf::from("/home/me/My Game/src/a#b.rs")
        };
        let uri = uri(&path);
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(
            uri.contains("My%20Game") && uri.contains("a%23b.rs"),
            "{uri}"
        );
        assert_eq!(path_of(&uri), Some(path));
    }

    #[test]
    fn messages_are_framed_by_length() {
        let body = br#"{"jsonrpc":"2.0","id":3,"result":{"a":1}}"#;
        let framed = [
            format!("Content-Length: {}\r\nContent-Type: x\r\n\r\n", body.len()).as_bytes(),
            body.as_slice(),
        ]
        .concat();
        let message = read_message(&mut std::io::Cursor::new(framed)).unwrap();
        assert_eq!(message["result"]["a"], 1);
    }
}

pub fn decode_tokens(legend: &Legend, answer: &Value) -> Vec<Token> {
    let Some(data) = answer["data"].as_array() else {
        return Vec::new();
    };
    let numbers: Vec<u32> = data
        .iter()
        .map(|number| number.as_u64().unwrap_or(0) as u32)
        .collect();
    let mut tokens = Vec::with_capacity(numbers.len() / 5);
    let (mut line, mut column) = (0u32, 0u32);
    for chunk in numbers.as_chunks::<5>().0 {
        let [delta_line, delta_start, length, kind, bits] =
            [chunk[0], chunk[1], chunk[2], chunk[3], chunk[4]];
        if delta_line > 0 {
            line += delta_line;
            column = delta_start;
        } else {
            column += delta_start;
        }
        let modifier = |name: &str| {
            legend
                .modifiers
                .iter()
                .position(|candidate| candidate == name)
                .is_some_and(|index| index < 32 && bits & (1 << index) != 0)
        };
        let name = legend.types.get(kind as usize).map_or("", String::as_str);
        let Some(kind) = highlight_kind(name, modifier("documentation")) else {
            continue;
        };
        let mut modifiers = 0u8;
        if modifier("declaration") {
            modifiers |= 1;
        }
        if modifier("deprecated") {
            modifiers |= 2;
        }
        tokens.push(Token {
            line,
            column,
            length,
            kind,
            modifiers,
        });
    }
    tokens
}

fn highlight_kind(name: &str, documentation: bool) -> Option<&'static str> {
    Some(match name {
        "comment" if documentation => "docComment",
        "comment" => "comment",
        "keyword" => "keyword",
        "selfKeyword" => "selfName",
        "selfTypeKeyword" | "builtinType" | "typeAlias" | "typeParameter" | "lifetime" => "type",
        "struct" | "enum" | "union" | "interface" => "class",
        "enumMember" => "enumItem",
        "function" => "function",
        "method" => "method",
        "macro" | "procMacro" | "derive" | "deriveHelper" | "attribute" | "builtinAttribute"
        | "decorator" | "namespace" | "crateRoot" | "toolModule" => "library",
        "variable" => "local",
        "parameter" | "constParameter" => "parameter",
        "property" => "field",
        "const" | "static" => "constant",
        "string" | "char" | "escapeSequence" | "formatSpecifier" | "invalidEscapeSequence" => {
            "string"
        }
        "number" => "number",
        "boolean" => "literal",
        "operator" | "arithmetic" | "bitwise" | "comparison" | "logical" => "operator",
        "punctuation" | "brace" | "bracket" | "parenthesis" | "colon" | "comma" | "dot"
        | "semicolon" | "angle" | "attributeBracket" | "macroBang" => "punctuation",
        "unresolvedReference" => "unresolved",
        "label" | "generic" => "plain",
        _ => return None,
    })
}

#[cfg(test)]
mod token_tests {
    use super::*;

    #[test]
    fn semantic_tokens_map_to_editor_kinds() {
        let legend = Legend {
            types: [
                "keyword",
                "function",
                "struct",
                "comment",
                "variable",
                "unknownThing",
            ]
            .map(String::from)
            .to_vec(),
            modifiers: ["declaration", "documentation"].map(String::from).to_vec(),
        };
        let answer = json!({ "data": [
            0, 0, 2, 0, 0,
            0, 3, 4, 1, 1,
            1, 0, 7, 3, 2,
            1, 6, 1, 4, 1,
            0, 3, 7, 2, 0,
            0, 8, 1, 5, 0,
        ]});
        let tokens = decode_tokens(&legend, &answer);
        let seen: Vec<(u32, u32, u32, &str, u8)> = tokens
            .iter()
            .map(|token| {
                (
                    token.line,
                    token.column,
                    token.length,
                    token.kind,
                    token.modifiers,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (0, 0, 2, "keyword", 0),
                (0, 3, 4, "function", 1),
                (1, 0, 7, "docComment", 0),
                (2, 6, 1, "local", 1),
                (2, 9, 7, "class", 0),
            ]
        );
    }
}
