use std::collections::VecDeque;

use mlua::{Lua, MultiValue, RegistryKey, Value};

use crate::api::Capability;
use crate::instance::InstanceId;
use crate::scripting::context::{Ctx, ScriptIdentity, VmThread};
use crate::scripting::script_identity::tag_identity;
use crate::shared_state::Shared;

use crate::console_access::{ConsoleAccess, console_access};

pub(crate) const CONSOLE_LINES: usize = 2000;

const TEXT_LIMIT: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Output,
    Info,
    Warning,
    Error,
    Input,
}

impl EntryKind {
    fn name(self) -> &'static str {
        match self {
            Self::Output => "output",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Input => "input",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "output" => Self::Output,
            "info" => Self::Info,
            "warning" => Self::Warning,
            "error" => Self::Error,
            "input" => Self::Input,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ConsoleEntry {
    id: u64,
    kind: EntryKind,
    text: String,
    time: f64,
    source: Option<(String, u32)>,
    trace: Option<String>,
}

struct Answer {
    id: u64,
    values: Result<RegistryKey, String>,
}

#[derive(Default)]
pub(crate) struct ConsoleState {
    entries: VecDeque<ConsoleEntry>,
    next_id: u64,
    answers: Vec<Answer>,
    keys: Vec<(InstanceId, String, bool, bool)>,
    input: Option<InstanceId>,
    navigate_input: bool,
    request: Option<Option<bool>>,
    access: Option<ConsoleAccess>,
}

impl ConsoleState {
    fn push(
        &mut self,
        kind: EntryKind,
        text: String,
        time: f64,
        source: Option<(String, u32)>,
        trace: Option<String>,
    ) -> u64 {
        self.next_id += 1;
        if self.entries.len() == CONSOLE_LINES {
            self.entries.pop_front();
        }
        let text = if text.len() > TEXT_LIMIT {
            let mut end = TEXT_LIMIT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}…", &text[..end])
        } else {
            text
        };
        self.entries.push_back(ConsoleEntry {
            id: self.next_id,
            kind,
            text,
            time,
            source,
            trace,
        });
        self.next_id
    }

    pub(crate) fn queue_key(
        &mut self,
        target: InstanceId,
        key: &str,
        shift: bool,
        ctrl: bool,
    ) -> bool {
        if self.input != Some(target) {
            return false;
        }
        if self.keys.len() < 64 {
            self.keys.push((target, key.to_owned(), shift, ctrl));
        }
        !matches!(key, "Up" | "Down") || ctrl || self.navigate_input
    }

    pub(crate) fn request(&mut self, visible: Option<bool>) {
        self.request = match (self.request, visible) {
            (_, Some(visible)) => Some(Some(visible)),
            (Some(Some(visible)), None) => Some(Some(!visible)),
            (Some(None), None) => None,
            (None, None) => Some(None),
        };
    }

    pub(crate) fn set_access(&mut self, access: ConsoleAccess) {
        self.access = Some(access);
    }
}

fn tidy(message: &str) -> String {
    let message = message
        .strip_prefix("runtime error: ")
        .or_else(|| message.strip_prefix("syntax error: "))
        .unwrap_or(message);
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("[string \"") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "[string \"".len()..];
        match after.find("\"]") {
            Some(end) => {
                out.push_str(&after[..end]);
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[at..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn split_error(message: &str) -> (String, Option<(String, u32)>, Option<String>) {
    let message = tidy(message);
    let (head, trace) = match message.split_once("\nstack traceback:") {
        Some((head, trace)) => (head.trim_end(), Some(trace.trim().to_owned())),
        None => (message.as_str(), None),
    };
    (
        head.to_owned(),
        located(head),
        trace.filter(|trace| !trace.is_empty()),
    )
}

fn chunk_name(chunk: &str) -> String {
    let chunk = chunk.trim_start_matches(['=', '@']);
    chunk
        .strip_prefix("[string \"")
        .and_then(|rest| rest.strip_suffix("\"]"))
        .unwrap_or(chunk)
        .to_owned()
}

fn located(message: &str) -> Option<(String, u32)> {
    let first = message.lines().next()?;
    let mut search = 0;
    while let Some(at) = first[search..].find(':') {
        let colon = search + at;
        let rest = &first[colon + 1..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(':') && colon > 0 {
            let line = rest[..digits].parse().ok()?;
            return Some((chunk_name(&first[..colon]), line));
        }
        search = colon + 1;
    }
    None
}

pub(crate) fn caller(lua: &Lua, level: usize) -> Option<(String, u32)> {
    let debug = lua.inspect_stack(level)?;
    let line = u32::try_from(debug.curr_line())
        .ok()
        .filter(|line| *line > 0)?;
    let source = debug.source();
    let chunk = source.source.as_deref().or(source.short_src.as_deref())?;
    let chunk = chunk_name(chunk);
    (!chunk.is_empty() && chunk != "[C]").then_some((chunk, line))
}

impl Ctx {
    pub(crate) fn console_line(
        &self,
        kind: EntryKind,
        message: &str,
        source: Option<(String, u32)>,
    ) {
        let time = self.scheduler.borrow().time;
        let (text, source, trace) = if kind == EntryKind::Error {
            let (head, located, trace) = split_error(message);
            (head, source.or(located), trace)
        } else {
            (message.to_owned(), source, None)
        };
        self.console
            .borrow_mut()
            .push(kind, text, time, source, trace);
    }

    pub(crate) fn console_engine_line(&self, kind: EntryKind, text: &str) {
        let time = self.scheduler.borrow().time;
        self.console
            .borrow_mut()
            .push(kind, text.to_owned(), time, None, None);
    }

    pub(crate) fn console(&self) -> &Shared<ConsoleState> {
        &self.console
    }

    pub(crate) fn console_access(&self) -> ConsoleAccess {
        self.console.borrow().access.unwrap_or_else(console_access)
    }
}

fn running_as(ctx: &Ctx, side: Option<&str>) -> mlua::Result<ScriptIdentity> {
    let host = ctx.host_identity;
    let solo = host == ScriptIdentity::Server && ctx.run_local_scripts.get();
    match side {
        None => Ok(host),
        Some("server") if host == ScriptIdentity::Server => Ok(ScriptIdentity::Server),
        Some("client") if host == ScriptIdentity::Client || solo => Ok(ScriptIdentity::Client),
        Some(other) => Err(mlua::Error::runtime(format!(
            "this game cannot run console code as the {other}"
        ))),
    }
}

fn require_core(ctx: &Ctx, member: &str) -> mlua::Result<()> {
    if ctx.identity().holds(Capability::Internal) {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "AstConsole.{member} is the engine's own console; a place's scripts cannot reach it"
    )))
}

fn require_full(ctx: &Ctx, member: &str) -> mlua::Result<()> {
    require_core(ctx, member)?;
    if ctx.console_access() == ConsoleAccess::Full {
        return Ok(());
    }
    Err(mlua::Error::runtime(
        "this game's console shows its log only; it runs no code",
    ))
}

fn compile(lua: &Lua, code: &str) -> Result<mlua::Function, String> {
    lua.load(format!("return {code}"))
        .set_name("=console")
        .into_function()
        .or_else(|_| lua.load(code).set_name("=console").into_function())
        .map_err(|error| {
            let text = error.to_string();
            text.strip_prefix("syntax error: ")
                .unwrap_or(&text)
                .to_owned()
        })
}

fn entry_table(lua: &Lua, entry: &ConsoleEntry) -> mlua::Result<mlua::Table> {
    let row = lua.create_table_with_capacity(0, 7)?;
    row.set("id", entry.id)?;
    row.set("kind", entry.kind.name())?;
    row.set("text", entry.text.as_str())?;
    row.set("time", entry.time)?;
    if let Some((chunk, line)) = &entry.source {
        row.set("source", chunk.as_str())?;
        row.set("line", *line)?;
    }
    if let Some(trace) = &entry.trace {
        row.set("trace", trace.as_str())?;
    }
    Ok(row)
}

pub(super) fn install_console(lua: &Lua, ctx: &Ctx) -> mlua::Result<()> {
    let console = lua.create_table()?;

    {
        let ctx = ctx.clone();
        console.set(
            "entries",
            lua.create_function(move |lua, since: Option<u64>| {
                require_core(&ctx, "entries")?;
                let since = since.unwrap_or(0);
                let state = ctx.console.borrow();
                let list = lua.create_table()?;
                let first = state.entries.partition_point(|entry| entry.id <= since);
                for entry in state.entries.range(first..) {
                    list.push(entry_table(lua, entry)?)?;
                }
                Ok((list, state.next_id))
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "clear",
            lua.create_function(move |_, ()| {
                require_core(&ctx, "clear")?;
                ctx.console.borrow_mut().entries.clear();
                Ok(())
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "note",
            lua.create_function(move |_, (kind, text): (String, String)| {
                require_core(&ctx, "note")?;
                let kind = EntryKind::parse(&kind)
                    .ok_or_else(|| mlua::Error::runtime(format!("{kind} is not a line kind")))?;
                let time = ctx.scheduler.borrow().time;
                Ok(ctx.console.borrow_mut().push(kind, text, time, None, None))
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "evaluate",
            lua.create_function(move |lua, (code, side): (String, Option<String>)| {
                require_full(&ctx, "evaluate")?;
                let identity = Some(running_as(&ctx, side.as_deref())?);
                let time = ctx.scheduler.borrow().time;
                let id =
                    ctx.console
                        .borrow_mut()
                        .push(EntryKind::Input, code.clone(), time, None, None);
                let function = match compile(lua, &code) {
                    Ok(function) => function,
                    Err(problem) => {
                        ctx.console.borrow_mut().answers.push(Answer {
                            id,
                            values: Err(problem),
                        });
                        return Ok(id);
                    }
                };
                let report = {
                    let ctx = ctx.clone();
                    lua.create_function(move |lua, values: MultiValue| {
                        let mut values = values.into_iter();
                        let ok = matches!(values.next(), Some(Value::Boolean(true)));
                        let answer = if ok {
                            let list = lua.create_table()?;
                            let mut count = 0;
                            for value in values {
                                count += 1;
                                list.raw_set(count, value)?;
                            }
                            list.raw_set("n", count)?;
                            Ok(lua.create_registry_value(list)?)
                        } else {
                            Err(values
                                .next()
                                .map(|value| value.to_string().unwrap_or_default())
                                .unwrap_or_else(|| "error".to_owned()))
                        };
                        ctx.console
                            .borrow_mut()
                            .answers
                            .push(Answer { id, values: answer });
                        Ok(())
                    })?
                };
                let wrapper = lua
                    .load(
                        "local run, report = ...\n\
                         report(xpcall(run, function(problem)\n\
                             return debug.traceback(tostring(problem), 2)\n\
                         end))",
                    )
                    .set_name("=console")
                    .into_function()?;
                let thread = lua.create_thread(wrapper)?;
                tag_identity(lua, thread.clone(), identity);
                ctx.resume_thread_as(
                    VmThread::new(lua, thread),
                    MultiValue::from_iter([Value::Function(function), Value::Function(report)]),
                    identity,
                );
                Ok(id)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "answers",
            lua.create_function(move |lua, ()| {
                require_core(&ctx, "answers")?;
                let answers = std::mem::take(&mut ctx.console.borrow_mut().answers);
                let list = lua.create_table()?;
                for answer in answers {
                    let row = lua.create_table()?;
                    row.set("id", answer.id)?;
                    match answer.values {
                        Ok(key) => {
                            let values: mlua::Table = lua.registry_value(&key)?;
                            lua.remove_registry_value(key)?;
                            row.set("ok", true)?;
                            row.set("n", values.raw_get::<i64>("n").unwrap_or(0))?;
                            row.set("values", values)?;
                        }
                        Err(problem) => {
                            row.set("ok", false)?;
                            row.set("error", problem)?;
                        }
                    }
                    list.push(row)?;
                }
                Ok(list)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "peek",
            lua.create_function(move |lua, (code, side): (String, Option<String>)| {
                require_full(&ctx, "peek")?;
                let identity = Some(running_as(&ctx, side.as_deref())?);
                let failed = |problem: String| {
                    Ok(MultiValue::from_iter([
                        Value::Boolean(false),
                        Value::String(lua.create_string(problem)?),
                    ]))
                };
                let function = match compile(lua, &code) {
                    Ok(function) => function,
                    Err(problem) => return failed(problem),
                };
                let thread = lua.create_thread(function)?;
                tag_identity(lua, thread.clone(), identity);
                match ctx.resume_detached(&thread, identity) {
                    Err(error) => failed(error.to_string()),
                    Ok(None) => failed("it waits; a watch cannot".to_owned()),
                    Ok(Some(values)) => {
                        let mut out = MultiValue::from_iter([Value::Boolean(true)]);
                        out.extend(values);
                        Ok(out)
                    }
                }
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "globals",
            lua.create_function(move |lua, ()| {
                require_full(&ctx, "globals")?;
                let names = lua.create_table()?;
                for (name, _) in crate::scripting::host::runtime::loading::reachable_globals(lua)? {
                    if !name.starts_with("__") && !name.starts_with("Ast") {
                        names.push(name)?;
                    }
                }
                Ok(names)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "members",
            lua.create_function(move |lua, class: String| {
                require_full(&ctx, "members")?;
                let list = lua.create_table()?;
                #[cfg(feature = "dev-tools")]
                for (name, kind) in crate::scripting::dev_tools::class_members(&class) {
                    let row = lua.create_table()?;
                    row.set("name", name)?;
                    row.set("kind", kind)?;
                    list.push(row)?;
                }
                #[cfg(not(feature = "dev-tools"))]
                let _ = class;
                Ok(list)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "bindInput",
            lua.create_function(move |_, (input, navigate): (Value, bool)| {
                require_core(&ctx, "bindInput")?;
                let input = crate::scripting::instances::tree::tree_instance_reference(input)?;
                if let Some(id) = input {
                    let world = ctx.world.borrow();
                    let arena = world.instances();
                    let core = world
                        .data_model
                        .get_service(crate::instance::ClassId::EngineUI);
                    if !arena
                        .get(id)
                        .is_some_and(|node| node.class == crate::instance::ClassId::TextBox)
                        || !core.is_some_and(|core| arena.is_descendant_of(id, core))
                    {
                        return Err(mlua::Error::runtime(
                            "the console's prompt must be a TextBox under EngineUI",
                        ));
                    }
                }
                let mut state = ctx.console.borrow_mut();
                state.input = input;
                state.navigate_input = navigate;
                Ok(())
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "takeKeys",
            lua.create_function(move |lua, ()| {
                require_core(&ctx, "takeKeys")?;
                let keys = std::mem::take(&mut ctx.console.borrow_mut().keys);
                let list = lua.create_table()?;
                for (target, key, shift, ctrl) in keys {
                    let row = lua.create_table()?;
                    row.set(
                        "target",
                        crate::scripting::instance_value(lua, &ctx, target)?,
                    )?;
                    row.set("key", key)?;
                    row.set("shift", shift)?;
                    row.set("ctrl", ctrl)?;
                    list.push(row)?;
                }
                Ok(list)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "takeRequests",
            lua.create_function(move |lua, ()| {
                require_core(&ctx, "takeRequests")?;
                let request = ctx.console.borrow_mut().request.take();
                let list = lua.create_table()?;
                if let Some(request) = request {
                    match request {
                        Some(visible) => list.push(visible)?,
                        None => list.push("toggle")?,
                    }
                }
                Ok(list)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "openSource",
            lua.create_function(move |_, (chunk, line): (String, u32)| {
                require_core(&ctx, "openSource")?;
                let Some(prefix) = crate::log_pipe::log_pipe() else {
                    return Ok(false);
                };
                asterune_log::pipe_line(prefix,
                    serde_json::json!({ "studio": { "openScript": { "chunk": chunk, "line": line } } })
                );
                Ok(true)
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "context",
            lua.create_function(move |_, ()| {
                require_core(&ctx, "context")?;
                Ok(match ctx.host_identity {
                    ScriptIdentity::Server if ctx.run_local_scripts.get() => "solo",
                    ScriptIdentity::Server => "server",
                    _ => "client",
                })
            })?,
        )?;
    }

    {
        let ctx = ctx.clone();
        console.set(
            "access",
            lua.create_function(move |_, ()| {
                require_core(&ctx, "access")?;
                Ok(ctx.console_access().key())
            })?,
        )?;
    }

    console.set(
        "studio",
        lua.create_function(|_, ()| Ok(crate::log_pipe::log_pipe().is_some()))?,
    )?;

    let globals = lua.globals();
    globals.set_readonly(false);
    globals.set("AstConsole", console)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_include_source_location() {
        let (head, at, _) = split_error(
            "runtime error: [string \"World.Door\"]:5: no\nstack traceback:\n[string \"World.Door\"]:5",
        );
        assert_eq!(head, "World.Door:5: no");
        assert_eq!(at, Some(("World.Door".to_owned(), 5)));
        let (head, at, trace) =
            split_error("World.Door:12: attempt to index nil\nstack traceback:\n  here");
        assert_eq!(head, "World.Door:12: attempt to index nil");
        assert_eq!(at, Some(("World.Door".to_owned(), 12)));
        assert_eq!(trace.as_deref(), Some("here"));
        assert_eq!(located("no place here"), None);
        assert_eq!(
            located("[string \"World.Door\"]:3: no"),
            Some(("World.Door".to_owned(), 3))
        );
        assert_eq!(
            located("C:\\x:3: odd"),
            Some(("C:\\x".to_owned(), 3)),
            "a colon before the line is part of the chunk"
        );
    }

    #[test]
    fn console_keeps_last_lines() {
        let mut state = ConsoleState::default();
        for index in 0..CONSOLE_LINES + 5 {
            state.push(EntryKind::Output, index.to_string(), 0.0, None, None);
        }
        assert_eq!(state.entries.len(), CONSOLE_LINES);
        assert_eq!(state.entries.front().unwrap().text, "5");
        let long = "x".repeat(TEXT_LIMIT + 10);
        state.push(EntryKind::Output, long, 0.0, None, None);
        assert!(state.entries.back().unwrap().text.ends_with('…'));
    }

    #[test]
    fn visibility_requests_compose_without_accumulating() {
        let mut state = ConsoleState::default();
        state.request(None);
        state.request(None);
        assert_eq!(state.request, None);
        state.request(Some(true));
        state.request(None);
        assert_eq!(state.request, Some(Some(false)));
        state.request(None);
        assert_eq!(state.request, Some(Some(true)));
        state.request(Some(false));
        assert_eq!(state.request, Some(Some(false)));
    }
}
