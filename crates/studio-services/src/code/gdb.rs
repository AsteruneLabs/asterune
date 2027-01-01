use asterune_platform::time::{Duration, Instant};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use super::debugger::{Breakpoint, Event, Frame, Local, NativeDebugger, StopReason};

const PATIENCE: Duration = Duration::from_secs(20);

pub struct Gdb {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    token: u64,
    events: Vec<Event>,
    thread: Option<String>,
    stopped: bool,
    attached: bool,
    pid: u32,
}

fn rust_pretty_printers() -> Option<PathBuf> {
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let output = asterune_spawn::output(
                Command::new("rustc")
                    .args(["--print", "sysroot"])
                    .stderr(Stdio::null()),
            )
            .ok()?;
            let sysroot = String::from_utf8(output.stdout).ok()?;
            let path = PathBuf::from(sysroot.trim())
                .join("lib/rustlib/etc/gdb_load_rust_pretty_printers.py");
            asterune_platform::fs::is_file(&path).then_some(path)
        })
        .clone()
}

pub fn install_command() -> String {
    let release = asterune_platform::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let like = release
        .lines()
        .filter(|line| line.starts_with("ID=") || line.starts_with("ID_LIKE="))
        .collect::<Vec<_>>()
        .join(" ");
    if like.contains("fedora") || like.contains("rhel") {
        "sudo dnf install gdb"
    } else if like.contains("arch") {
        "sudo pacman -S gdb"
    } else if like.contains("suse") {
        "sudo zypper install gdb"
    } else {
        "sudo apt install gdb"
    }
    .to_owned()
}

pub fn available() -> bool {
    cfg!(target_os = "linux") && which("gdb").is_some()
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|path| asterune_platform::fs::is_file(path))
    })
}

impl Gdb {
    pub fn attach(pid: u32) -> Result<Self> {
        let gdb = which("gdb").ok_or_else(|| anyhow!("gdb is not installed"))?;
        Self::attach_with(&gdb, pid)
    }

    fn attach_with(gdb: &Path, pid: u32) -> Result<Self> {
        let mut child = Command::new(gdb)
            .args(["--interpreter=mi3", "-q", "-nx"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("start gdb")?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (tx, lines) = channel();
        asterune_platform::thread::Builder::new()
            .name("studio-gdb".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })?;
        let mut gdb = Self {
            child,
            stdin,
            lines,
            token: 0,
            events: Vec::new(),
            thread: None,
            stopped: false,
            attached: false,
            pid,
        };
        if let Some(printers) = rust_pretty_printers() {
            let _ = gdb.command(&format!(
                "-interpreter-exec console {}",
                quote(&format!("source {}", printers.display()))
            ));
        }
        for setting in [
            "-gdb-set mi-async on",
            "-gdb-set pagination off",
            "-gdb-set confirm off",
            "-gdb-set print pretty off",
            "-gdb-set breakpoint pending on",
        ] {
            let _ = gdb.command(setting);
        }
        gdb.command(&format!("-target-attach {pid}"))
            .with_context(|| format!("attach to process {pid}"))?;
        gdb.attached = true;
        let deadline = Instant::now() + PATIENCE;
        while !gdb.stopped && !gdb.events.contains(&Event::Exited) {
            let left = deadline.saturating_duration_since(Instant::now());
            match gdb.lines.recv_timeout(left) {
                Ok(line) => gdb.take_async(&line),
                Err(RecvTimeoutError::Timeout) => bail!("process {pid} did not stop"),
                Err(RecvTimeoutError::Disconnected) => bail!("gdb ended"),
            }
        }
        gdb.events.retain(|event| *event == Event::Exited);
        Ok(gdb)
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    fn command(&mut self, command: &str) -> Result<Value> {
        self.token += 1;
        let token = self.token;
        writeln!(self.stdin, "{token}{command}")?;
        self.stdin.flush()?;
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => bail!("GDB timed out running {command}"),
                Err(RecvTimeoutError::Disconnected) => bail!("gdb ended"),
            };
            if let Some(rest) = line.strip_prefix(&token.to_string())
                && let Some(record) = rest.strip_prefix('^')
            {
                let (class, results) = split_record(record);
                return match class {
                    "done" | "running" | "connected" => Ok(parse_results(results)),
                    "error" => {
                        let message = parse_results(results)["msg"]
                            .as_str()
                            .unwrap_or("GDB rejected the command")
                            .to_owned();
                        bail!("{message}")
                    }
                    "exit" => {
                        self.events.push(Event::Exited);
                        bail!("gdb ended")
                    }
                    other => bail!("Unexpected GDB response: {other}"),
                };
            }
            self.take_async(&line);
        }
    }

    fn take_async(&mut self, line: &str) {
        let line = line.trim_start_matches(|c: char| c.is_ascii_digit());
        if let Some(record) = line.strip_prefix('*') {
            let (class, results) = split_record(record);
            match class {
                "stopped" => {
                    self.stopped = true;
                    let results = parse_results(results);
                    let reason = results["reason"].as_str().unwrap_or("").to_owned();
                    if reason.starts_with("exited") {
                        self.events.push(Event::Exited);
                        return;
                    }
                    if let Some(thread) = results["thread-id"].as_str() {
                        self.thread = Some(thread.to_owned());
                    }
                    let in_panic = results["frame"]["func"]
                        .as_str()
                        .is_some_and(|function| function.contains("rust_panic"));
                    self.events
                        .push(Event::Stopped(stop_reason(&reason, in_panic)));
                }
                "running" => {
                    self.stopped = false;
                    self.events.push(Event::Running);
                }
                _ => {}
            }
        } else if let Some(record) = line.strip_prefix('=') {
            let (class, _) = split_record(record);
            if class == "thread-group-exited" {
                self.events.push(Event::Exited);
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Event> {
        while let Ok(line) = self.lines.try_recv() {
            self.take_async(&line);
        }
        if let Ok(Some(_)) = self.child.try_wait() {
            self.events.push(Event::Exited);
        }
        std::mem::take(&mut self.events)
    }

    pub fn break_at(
        &mut self,
        file: &Path,
        line: i64,
        condition: Option<&str>,
    ) -> Result<Option<i64>> {
        let mut command = String::from("-break-insert -f");
        if let Some(condition) = condition.filter(|condition| !condition.trim().is_empty()) {
            command.push_str(&format!(" -c {}", quote(condition)));
        }
        command.push_str(&format!(
            " {}",
            quote(&format!("{}:{line}", file.display()))
        ));
        let answer = self.command(&command)?;
        Ok(answer["bkpt"]["line"]
            .as_str()
            .and_then(|line| line.parse().ok()))
    }

    pub fn break_on_panic(&mut self) -> Result<()> {
        self.command("-break-insert -f rust_panic").map(|_| ())
    }

    pub fn clear_breakpoints(&mut self) -> Result<()> {
        self.command("-break-delete").map(|_| ())
    }

    pub fn resume(&mut self) -> Result<()> {
        self.command("-exec-continue").map(|_| ())
    }

    pub fn step_over(&mut self) -> Result<()> {
        self.command(&format!("-exec-next{}", self.on_thread()))
            .map(|_| ())
    }

    pub fn step_into(&mut self) -> Result<()> {
        self.command(&format!("-exec-step{}", self.on_thread()))
            .map(|_| ())
    }

    pub fn step_out(&mut self) -> Result<()> {
        self.command(&format!("-exec-finish{}", self.on_thread()))
            .map(|_| ())
    }

    pub fn pause(&mut self) -> Result<()> {
        self.command("-exec-interrupt --all").map(|_| ())
    }

    fn on_thread(&self) -> String {
        self.thread
            .as_ref()
            .map(|thread| format!(" --thread {thread}"))
            .unwrap_or_default()
    }

    pub fn stack(&mut self) -> Result<Vec<Frame>> {
        let answer = self.command(&format!("-stack-list-frames{} 0 63", self.on_thread()))?;
        Ok(answer["stack"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let frame = &entry["frame"];
                Frame {
                    level: frame["level"]
                        .as_str()
                        .and_then(|level| level.parse().ok())
                        .unwrap_or(0),
                    function: frame["func"].as_str().unwrap_or("??").to_owned(),
                    file: frame["fullname"].as_str().map(PathBuf::from),
                    line: frame["line"].as_str().and_then(|line| line.parse().ok()),
                }
            })
            .collect())
    }

    pub fn locals(&mut self, level: u64) -> Result<Vec<Local>> {
        let answer = self.command(&format!(
            "-stack-list-variables{} --frame {level} --all-values",
            self.on_thread()
        ))?;
        Ok(answer["variables"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|variable| Local {
                name: variable["name"].as_str().unwrap_or("?").to_owned(),
                kind: variable["type"].as_str().unwrap_or("").to_owned(),
                value: variable["value"].as_str().unwrap_or("").to_owned(),
            })
            .collect())
    }

    pub fn evaluate(&mut self, level: u64, expression: &str) -> Result<String> {
        let answer = self.command(&format!(
            "-data-evaluate-expression{} --frame {level} {}",
            self.on_thread(),
            quote(expression)
        ))?;
        Ok(answer["value"].as_str().unwrap_or("").to_owned())
    }
}

fn stop_reason(reason: &str, in_panic: bool) -> StopReason {
    match reason {
        "breakpoint-hit" if in_panic => StopReason::Panic,
        "breakpoint-hit" => StopReason::Breakpoint,
        "end-stepping-range" | "function-finished" => StopReason::Step,
        "signal-received" => StopReason::Pause,
        other => StopReason::Other(other.to_owned()),
    }
}

impl NativeDebugger for Gdb {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn is_stopped(&self) -> bool {
        self.stopped
    }

    fn poll(&mut self) -> Vec<Event> {
        Gdb::poll(self)
    }

    fn set_breakpoints(&mut self, breakpoints: &[Breakpoint], on_panic: bool) -> Vec<Option<i64>> {
        let _ = self.clear_breakpoints();
        if on_panic {
            let _ = self.break_on_panic();
        }
        breakpoints
            .iter()
            .map(|breakpoint| {
                self.break_at(
                    &breakpoint.file,
                    breakpoint.line,
                    breakpoint.condition.as_deref(),
                )
                .ok()
                .flatten()
            })
            .collect()
    }

    fn resume(&mut self) -> Result<()> {
        Gdb::resume(self)
    }

    fn step_over(&mut self) -> Result<()> {
        Gdb::step_over(self)
    }

    fn step_into(&mut self) -> Result<()> {
        Gdb::step_into(self)
    }

    fn step_out(&mut self) -> Result<()> {
        Gdb::step_out(self)
    }

    fn pause(&mut self) -> Result<()> {
        Gdb::pause(self)
    }

    fn stack(&mut self) -> Result<Vec<Frame>> {
        Gdb::stack(self)
    }

    fn locals(&mut self, level: u64) -> Result<Vec<Local>> {
        Gdb::locals(self, level)
    }

    fn evaluate(&mut self, level: u64, expression: &str) -> Result<String> {
        Gdb::evaluate(self, level, expression)
    }

    fn instance(&mut self, level: u64, handle: &str) -> Option<String> {
        let said = Gdb::evaluate(
            self,
            level,
            &format!("(char*)asterune_debug_instance({handle}.id)"),
        )
        .ok()?;
        said.split_once('"')
            .map(|(_, rest)| rest.trim_end_matches('"').to_owned())
    }
}

impl Drop for Gdb {
    fn drop(&mut self) {
        let exited =
            self.events.contains(&Event::Exited) || matches!(self.child.try_wait(), Ok(Some(_)));
        if self.attached && !exited {
            while let Ok(line) = self.lines.try_recv() {
                self.take_async(&line);
            }
            if !self.stopped && self.command("-exec-interrupt --all").is_ok() {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !self.stopped && Instant::now() < deadline {
                    if let Ok(line) = self.lines.recv_timeout(Duration::from_millis(50)) {
                        self.take_async(&line);
                    }
                }
            }
            let _ = self.command("-target-detach");
        }
        let _ = writeln!(self.stdin, "-gdb-exit");
        let _ = self.stdin.flush();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn split_record(record: &str) -> (&str, &str) {
    match record.split_once(',') {
        Some((class, results)) => (class, results),
        None => (record, ""),
    }
}

pub fn parse_results(text: &str) -> Value {
    let mut parser = Parser {
        text: text.as_bytes(),
        at: 0,
    };
    let mut map = Map::new();
    while parser.at < parser.text.len() {
        let Some((name, value)) = parser.result() else {
            break;
        };
        map.insert(name, value);
        if !parser.eat(b',') {
            break;
        }
    }
    Value::Object(map)
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn result(&mut self) -> Option<(String, Value)> {
        let start = self.at;
        while let Some(byte) = self.peek() {
            if byte == b'=' {
                break;
            }
            self.at += 1;
        }
        let name = String::from_utf8_lossy(&self.text[start..self.at]).into_owned();
        if !self.eat(b'=') {
            return None;
        }
        Some((name, self.value()?))
    }

    fn value(&mut self) -> Option<Value> {
        match self.peek()? {
            b'"' => self.string().map(Value::String),
            b'{' => {
                self.at += 1;
                let mut map = Map::new();
                if self.eat(b'}') {
                    return Some(Value::Object(map));
                }
                loop {
                    let (name, value) = self.result()?;
                    map.insert(name, value);
                    if self.eat(b'}') {
                        return Some(Value::Object(map));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.eat(b']') {
                    return Some(Value::Array(items));
                }
                loop {
                    let item = match self.peek()? {
                        b'"' | b'{' | b'[' => self.value()?,
                        _ => {
                            let (name, value) = self.result()?;
                            json!({ name: value })
                        }
                    };
                    items.push(item);
                    if self.eat(b']') {
                        return Some(Value::Array(items));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        self.at += 1;
        let mut out = Vec::new();
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'"' => return Some(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let escaped = self.peek()?;
                    self.at += 1;
                    out.push(match escaped {
                        b'n' => b'\n',
                        b't' => b'\t',
                        other => other,
                    });
                }
                other => out.push(other),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mi_results_become_json() {
        let parsed = parse_results(
            r#"reason="breakpoint-hit",thread-id="1",frame={addr="0x1",func="game::turn",args=[],file="src/shared.rs",fullname="/p/game/src/shared.rs",line="12"},stopped-threads="all""#,
        );
        assert_eq!(parsed["reason"], "breakpoint-hit");
        assert_eq!(parsed["frame"]["line"], "12");
        assert_eq!(parsed["frame"]["args"], json!([]));
        let stack =
            parse_results(r#"stack=[frame={level="0",func="a"},frame={level="1",func="b"}]"#);
        assert_eq!(stack["stack"][1]["frame"]["func"], "b");
        let quoted = parse_results(r#"value="\"hi\" \\ there""#);
        assert_eq!(quoted["value"], "\"hi\" \\ there");
    }

    #[cfg(unix)]
    fn scripted_gdb(tag: &str, after_attach: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = asterune_testkit::scratch_path(tag);
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gdb");
        asterune_platform::fs::write(
            &path,
            format!(
                "#!/bin/sh\nwhile read -r line; do\n  echo \"${{line%%-*}}^done\"\n  case \"$line\" in\n    *-target-attach*) {after_attach} ;;\n    *-gdb-exit*) exit ;;\n  esac\ndone\n"
            ),
        )
        .unwrap();
        asterune_platform::fs::set_permissions(
            &path,
            asterune_platform::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        path
    }

    #[test]
    #[cfg(unix)]
    fn attach_waits_for_late_stop() {
        let gdb = scripted_gdb(
            "gdb-late-stop",
            r#"sleep 3.5; echo '*stopped,frame={func="main"},thread-id="1"'"#,
        );
        let mut gdb = Gdb::attach_with(&gdb, 1).expect("attach");
        assert!(gdb.is_stopped());
        assert_eq!(gdb.poll(), [], "the attach's own stop is not reported");
    }

    #[test]
    #[cfg(unix)]
    fn attach_fails_when_gdb_ends_before_stop() {
        let gdb = scripted_gdb("gdb-ends", "exit");
        let started = Instant::now();
        assert!(Gdb::attach_with(&gdb, 1).is_err());
        assert!(started.elapsed() < PATIENCE / 2, "without waiting it out");
    }

    #[test]
    fn gdb_stops_reads_and_resumes_rust_program() {
        if !available() || which("rustc").is_none() {
            eprintln!("no gdb or rustc; skipping");
            return;
        }
        let dir = asterune_testkit::scratch_path("gdb-attach");
        asterune_platform::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("tick.rs");
        asterune_platform::fs::write(
            &source,
            "fn tick(count: u64, name: &String) -> u64 {\n    let doubled = count * 2 + name.len() as u64 * 0;\n    doubled + 1\n}\n\nfn main() {\n    let mut total = 0;\n    let name = String::from(\"orb\");\n    for count in 0.. {\n        total = tick(count, &name);\n        std::thread::sleep(std::time::Duration::from_millis(5));\n        if total == u64::MAX { break; }\n    }\n}\n",
        )
        .unwrap();
        let exe = dir.join("tick");
        let built = Command::new("rustc")
            .args(["-g", "-C", "opt-level=0", "-o"])
            .arg(&exe)
            .arg(&source)
            .status()
            .unwrap();
        assert!(built.success());
        let mut program = Command::new(&exe).spawn().unwrap();
        asterune_platform::thread::sleep(Duration::from_millis(200));
        let mut gdb = Gdb::attach(program.id()).expect("attach");
        assert!(gdb.is_stopped(), "it waits while its breakpoints go in");
        let landed = gdb.break_at(&source, 2, None).unwrap();
        assert_eq!(landed, Some(2), "placed on its line");
        gdb.resume().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let stopped = loop {
            if let Some(event) = gdb
                .poll()
                .into_iter()
                .find(|event| matches!(event, Event::Stopped(_)))
            {
                break event;
            }
            assert!(Instant::now() < deadline, "the breakpoint was not hit");
            asterune_platform::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(stopped, Event::Stopped(StopReason::Breakpoint));
        let stack = gdb.stack().unwrap();
        assert!(stack[0].function.contains("tick"), "{stack:?}");
        assert_eq!(stack[0].line, Some(2));
        assert_eq!(stack[0].file.as_deref(), Some(source.as_path()));
        let locals = gdb.locals(0).unwrap();
        assert!(
            locals.iter().any(|local| local.name == "count"),
            "{locals:?}"
        );
        let count: u64 = gdb.evaluate(0, "count").unwrap().parse().unwrap();
        let name = gdb.evaluate(0, "*name").unwrap();
        assert!(name.contains("\"orb\""), "{name}");
        gdb.clear_breakpoints().unwrap();
        gdb.step_over().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if gdb
                .poll()
                .iter()
                .any(|event| matches!(event, Event::Stopped(_)))
            {
                break;
            }
            assert!(Instant::now() < deadline, "the step did not end");
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        let doubled: u64 = gdb.evaluate(0, "doubled").unwrap().parse().unwrap();
        assert_eq!(doubled, count * 2);
        gdb.resume().unwrap();
        drop(gdb);
        asterune_platform::thread::sleep(Duration::from_millis(100));
        assert!(
            program.try_wait().unwrap().is_none(),
            "the program runs on after gdb lets go"
        );
        let _ = program.kill();
        let _ = program.wait();
        let _ = asterune_platform::fs::remove_dir_all(dir);
    }
}
