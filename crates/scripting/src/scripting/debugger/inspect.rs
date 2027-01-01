use std::collections::{HashMap, HashSet};
use std::ffi::{CString, c_int};
use std::sync::OnceLock;

use mlua::ffi;
use serde_json::{Value, json};

use super::Debugger;
use super::hooks::{Inside, text};

const HELPER: &str = include_str!("helper.astra");
const API: &str = include_str!("../../../../game-core/astra-api.json");

pub(super) struct Session<'a> {
    debugger: &'a Debugger,
    state: *mut ffi::lua_State,
    base: c_int,
    worker: *mut ffi::lua_State,
    worker_ref: c_int,
    refs_ref: c_int,
    helper_ref: Option<c_int>,
    next: u64,
    lists: HashSet<u64>,
}

fn zeroed() -> ffi::lua_Debug {
    // SAFETY: lua_Debug is plain data; the VM fills what it is asked for.
    unsafe { std::mem::zeroed() }
}

/// # Safety
/// `state` must be a live thread with at least one value on its stack.
pub(super) unsafe fn top_string(state: *mut ffi::lua_State) -> Option<String> {
    // SAFETY: as the caller promises.
    unsafe {
        if ffi::lua_type(state, -1) != ffi::LUA_TSTRING {
            return None;
        }
        let mut length = 0usize;
        let data = ffi::lua_tolstring(state, -1, &mut length);
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.cast::<u8>(), length);
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

unsafe fn string_at(state: *mut ffi::lua_State, index: c_int) -> Option<String> {
    // SAFETY: as the caller promises.
    unsafe {
        match ffi::lua_type(state, index) {
            ffi::LUA_TSTRING => {
                let mut length = 0usize;
                let data = ffi::lua_tolstring(state, index, &mut length);
                if data.is_null() {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(data.cast::<u8>(), length);
                Some(String::from_utf8_lossy(bytes).into_owned())
            }
            _ => None,
        }
    }
}

fn compile(expression: &str) -> Result<Vec<u8>, String> {
    let compiler = mlua::Compiler::new().set_debug_level(1);
    match compiler.compile(format!("return {expression}")) {
        Ok(bytecode) => Ok(bytecode),
        Err(_) => compiler.compile(expression).map_err(|error| {
            let text = error.to_string();
            text.rsplit_once(": ")
                .map(|(_, message)| message.to_owned())
                .unwrap_or(text)
        }),
    }
}

fn properties_of(class: &str) -> Vec<String> {
    static CLASSES: OnceLock<HashMap<String, (Option<String>, Vec<String>)>> = OnceLock::new();
    let classes = CLASSES.get_or_init(|| {
        let mut map = HashMap::new();
        let Ok(api) = serde_json::from_str::<Value>(API) else {
            return map;
        };
        for class in api["classes"].as_array().into_iter().flatten() {
            let Some(name) = class["name"].as_str() else {
                continue;
            };
            let superclass = class["superclass"].as_str().map(str::to_owned);
            let properties = class["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|member| {
                    member["kind"] == "property"
                        && member["deprecated"] != true
                        && member["scriptable"] != false
                })
                .filter_map(|member| member["name"].as_str().map(str::to_owned))
                .collect();
            map.insert(name.to_owned(), (superclass, properties));
        }
        map
    });
    let mut out: Vec<String> = Vec::new();
    let mut cursor = Some(class.to_owned());
    let mut guard = 0;
    while let Some(name) = cursor.take() {
        guard += 1;
        if guard > 32 {
            break;
        }
        let Some((superclass, properties)) = classes.get(&name) else {
            break;
        };
        for property in properties {
            if !out.contains(property) {
                out.push(property.clone());
            }
        }
        cursor = superclass.clone();
    }
    const FIRST: [&str; 3] = ["Name", "ClassName", "Parent"];
    out.retain(|name| !FIRST.contains(&name.as_str()));
    out.sort();
    let mut ordered: Vec<String> = FIRST.iter().map(|name| (*name).to_owned()).collect();
    ordered.extend(out);
    ordered
}

impl<'a> Session<'a> {
    /// # Safety
    /// `state` must be the paused thread, on its VM's OS thread, with room
    /// on its stack (the pause checks for it).
    pub(super) unsafe fn open(
        debugger: &'a Debugger,
        state: *mut ffi::lua_State,
        base: c_int,
    ) -> Self {
        // SAFETY: as the caller promises.
        unsafe {
            let worker = ffi::lua_newthread(state);
            let worker_ref = ffi::lua_ref(state, -1);
            ffi::lua_pop(state, 1);
            ffi::lua_createtable(state, 0, 0);
            let refs_ref = ffi::lua_ref(state, -1);
            ffi::lua_pop(state, 1);
            Session {
                debugger,
                state,
                base,
                worker,
                worker_ref,
                refs_ref,
                helper_ref: None,
                next: 0,
                lists: HashSet::new(),
            }
        }
    }

    pub(super) fn close(&mut self) {
        // SAFETY: the references are this session's own.
        unsafe {
            ffi::lua_unref(self.state, self.refs_ref);
            if let Some(helper) = self.helper_ref.take() {
                ffi::lua_unref(self.state, helper);
            }
            ffi::lua_settop(self.worker, 0);
            ffi::lua_unref(self.state, self.worker_ref);
        }
    }

    /// # Safety
    /// `state` must be a live (or errored) thread of an attached VM.
    pub(super) unsafe fn script_at(
        debugger: &Debugger,
        state: *mut ffi::lua_State,
        level: c_int,
    ) -> Option<(u64, String)> {
        // SAFETY: as the caller promises; the stack is left as found.
        unsafe {
            if ffi::lua_checkstack(state, 2) == 0 {
                return None;
            }
            let mut ar = zeroed();
            if ffi::lua_getinfo(state, level, c"f".as_ptr(), &mut ar) == 0 {
                return None;
            }
            if ffi::lua_iscfunction(state, -1) != 0 {
                ffi::lua_pop(state, 1);
                return None;
            }
            ffi::lua_getfenv(state, -1);
            let env = ffi::lua_topointer(state, -1) as usize;
            ffi::lua_pop(state, 2);
            let main = ffi::lua_mainthread(state) as usize;
            debugger.script_of_env(main, env)
        }
    }

    pub(super) fn line_at(&self, level: c_int) -> c_int {
        let mut ar = zeroed();
        // SAFETY: the paused thread.
        if unsafe { ffi::lua_getinfo(self.state, level, c"l".as_ptr(), &mut ar) } == 0 {
            return -1;
        }
        ar.currentline
    }

    pub(super) fn stack(&mut self) -> Vec<Value> {
        let mut frames = Vec::new();
        for index in 0..128 {
            let level = self.base + index;
            let mut ar = zeroed();
            // SAFETY: the paused thread.
            if unsafe { ffi::lua_getinfo(self.state, level, c"sln".as_ptr(), &mut ar) } == 0 {
                break;
            }
            let what = text(ar.what).unwrap_or_default();
            let name = text(ar.name);
            let source = text(ar.short_src)
                .or_else(|| text(ar.source))
                .unwrap_or_default();
            // SAFETY: the paused thread.
            let script = unsafe { Self::script_at(self.debugger, self.state, level) };
            // SAFETY: the paused thread.
            let root = unsafe { self.is_root(level) };
            let label = match (&name, what.as_str()) {
                _ if root => "main chunk".to_owned(),
                (Some(name), _) if !name.is_empty() => name.clone(),
                (_, "main") => "main chunk".to_owned(),
                (_, "C") => "[C]".to_owned(),
                _ => "anonymous function".to_owned(),
            };
            frames.push(json!({
                "index": index,
                "name": label,
                "kind": if what == "C" { "c" } else { "lua" },
                "line": ar.currentline,
                "chunk": source,
                "script": script.as_ref().map(|(uid, _)| uid.to_string()),
                "scriptName": script.map(|(_, name)| name),
            }));
        }
        frames
    }

    unsafe fn is_root(&self, level: c_int) -> bool {
        // SAFETY: the paused thread; the stack is left as found.
        unsafe {
            let mut ar = zeroed();
            if ffi::lua_getinfo(self.state, level, c"f".as_ptr(), &mut ar) == 0 {
                return false;
            }
            let main = ffi::lua_mainthread(self.state) as usize;
            let references: Vec<c_int> = self
                .debugger
                .vms
                .lock()
                .ok()
                .and_then(|vms| {
                    vms.get(&main)
                        .map(|vm| vm.chunks.iter().map(|chunk| chunk.function).collect())
                })
                .unwrap_or_default();
            let mut root = false;
            for reference in references {
                ffi::lua_rawgeti(
                    self.state,
                    ffi::LUA_REGISTRYINDEX,
                    reference as ffi::lua_Integer,
                );
                root = ffi::lua_rawequal(self.state, -1, -2) != 0;
                ffi::lua_pop(self.state, 1);
                if root {
                    break;
                }
            }
            ffi::lua_pop(self.state, 1);
            root
        }
    }

    fn is_lua(&self, level: c_int) -> bool {
        let mut ar = zeroed();
        // SAFETY: the paused thread.
        if unsafe { ffi::lua_getinfo(self.state, level, c"s".as_ptr(), &mut ar) } == 0 {
            return false;
        }
        text(ar.what).is_some_and(|what| what != "C")
    }

    unsafe fn keep(&mut self) -> u64 {
        self.next += 1;
        // SAFETY: a value is on top of the paused thread.
        unsafe {
            ffi::lua_rawgeti(
                self.state,
                ffi::LUA_REGISTRYINDEX,
                self.refs_ref as ffi::lua_Integer,
            );
            ffi::lua_insert(self.state, -2);
            ffi::lua_rawseti(self.state, -2, self.next as ffi::lua_Integer);
            ffi::lua_pop(self.state, 1);
        }
        self.next
    }

    unsafe fn fetch(&self, reference: u64) {
        // SAFETY: the refs table lives in the registry for the pause.
        unsafe {
            ffi::lua_rawgeti(
                self.state,
                ffi::LUA_REGISTRYINDEX,
                self.refs_ref as ffi::lua_Integer,
            );
            ffi::lua_rawgeti(self.state, -1, reference as ffi::lua_Integer);
            ffi::lua_remove(self.state, -2);
        }
    }

    unsafe fn helper(&mut self, name: &std::ffi::CStr) -> bool {
        // SAFETY: the worker is this session's thread.
        unsafe {
            if self.helper_ref.is_none() {
                let Ok(bytecode) = mlua::Compiler::new().set_debug_level(1).compile(HELPER) else {
                    return false;
                };
                let status = ffi::luau_load(
                    self.worker,
                    c"=debugger".as_ptr(),
                    bytecode.as_ptr().cast(),
                    bytecode.len(),
                    0,
                );
                if status != 0 || ffi::lua_pcall(self.worker, 0, 1, 0) != 0 {
                    ffi::lua_settop(self.worker, 0);
                    return false;
                }
                self.helper_ref = Some(ffi::lua_ref(self.worker, -1));
                ffi::lua_pop(self.worker, 1);
            }
            let Some(helper) = self.helper_ref else {
                return false;
            };
            ffi::lua_rawgeti(
                self.worker,
                ffi::LUA_REGISTRYINDEX,
                helper as ffi::lua_Integer,
            );
            ffi::lua_rawgetfield(self.worker, -1, name.as_ptr());
            ffi::lua_remove(self.worker, -2);
            ffi::lua_isfunction(self.worker, -1) != 0
        }
    }

    /// Calls helper `name` with the top `args` values of the paused thread
    /// (popped); its `results` are left on the worker.
    unsafe fn call(
        &mut self,
        name: &std::ffi::CStr,
        args: c_int,
        results: c_int,
    ) -> Result<(), String> {
        // SAFETY: the paused thread holds the arguments.
        unsafe {
            if ffi::lua_checkstack(self.worker, args + results + 4) == 0 {
                ffi::lua_pop(self.state, args);
                return Err("out of stack".into());
            }
            if !self.helper(name) {
                ffi::lua_settop(self.worker, 0);
                ffi::lua_pop(self.state, args);
                return Err("the debugger's helper did not load".into());
            }
            ffi::lua_xmove(self.state, self.worker, args);
            let _inside = Inside::enter();
            if ffi::lua_pcall(self.worker, args, results, 0) != 0 {
                let error = top_string(self.worker).unwrap_or_else(|| "error".into());
                ffi::lua_settop(self.worker, 0);
                return Err(error);
            }
            Ok(())
        }
    }

    /// Describes the value on top of the paused thread (popping it):
    /// `{type, value, reference}`.
    unsafe fn describe(&mut self) -> Value {
        // SAFETY: a value is on top of the paused thread.
        unsafe {
            ffi::lua_pushvalue(self.state, -1);
            if let Err(error) = self.call(c"describe", 1, 3) {
                ffi::lua_pop(self.state, 1);
                return json!({ "type": "?", "value": format!("<{error}>"), "reference": 0 });
            }
            let kind = string_at(self.worker, -3).unwrap_or_default();
            let shown = string_at(self.worker, -2).unwrap_or_default();
            let expandable = ffi::lua_toboolean(self.worker, -1) != 0;
            ffi::lua_settop(self.worker, 0);
            let reference = if expandable {
                self.keep()
            } else {
                ffi::lua_pop(self.state, 1);
                0
            };
            json!({ "type": kind, "value": shown, "reference": reference })
        }
    }

    unsafe fn keep_list_from_worker(&mut self) -> u64 {
        // SAFETY: the worker holds names, values and n.
        unsafe {
            ffi::lua_xmove(self.worker, self.state, 3);
            ffi::lua_createtable(self.state, 0, 3);
            ffi::lua_insert(self.state, -4);
            ffi::lua_setfield(self.state, -4, c"n".as_ptr());
            ffi::lua_setfield(self.state, -3, c"values".as_ptr());
            ffi::lua_setfield(self.state, -2, c"names".as_ptr());
            let reference = self.keep();
            self.lists.insert(reference);
            reference
        }
    }

    unsafe fn keep_list(
        &mut self,
        fill: impl FnOnce(&mut Self, c_int, c_int) -> i64,
    ) -> (u64, i64) {
        // SAFETY: the paused thread has room (checked at the pause).
        unsafe {
            ffi::lua_createtable(self.state, 0, 0);
            let names = ffi::lua_gettop(self.state);
            ffi::lua_createtable(self.state, 0, 0);
            let values = ffi::lua_gettop(self.state);
            let count = fill(self, names, values);
            ffi::lua_createtable(self.state, 0, 3);
            ffi::lua_insert(self.state, names);
            ffi::lua_setfield(self.state, names, c"values".as_ptr());
            ffi::lua_setfield(self.state, names, c"names".as_ptr());
            ffi::lua_pushinteger(self.state, count as ffi::lua_Integer);
            ffi::lua_setfield(self.state, -2, c"n".as_ptr());
            let reference = self.keep();
            self.lists.insert(reference);
            (reference, count)
        }
    }

    pub(super) fn scopes(&mut self, frame: c_int) -> Result<Value, String> {
        let level = self.base + frame;
        if !self.is_lua(level) {
            return Ok(json!([]));
        }
        let state = self.state;
        // SAFETY: the paused thread, on its VM's OS thread.
        unsafe {
            let (locals, local_count) = self.keep_list(|_, names, values| {
                let mut count = 0i64;
                let mut seen: HashMap<String, i64> = HashMap::new();
                for n in 1..=250 {
                    let name = ffi::lua_getlocal(state, level, n);
                    let Some(name) = text(name) else { break };
                    if name.starts_with('(') {
                        ffi::lua_pop(state, 1);
                        continue;
                    }
                    let slot = match seen.get(&name) {
                        Some(slot) => *slot,
                        None => {
                            count += 1;
                            seen.insert(name.clone(), count);
                            count
                        }
                    };
                    ffi::lua_rawseti(state, values, slot as ffi::lua_Integer);
                    if let Ok(name) = CString::new(name) {
                        ffi::lua_pushstring(state, name.as_ptr());
                        ffi::lua_rawseti(state, names, slot as ffi::lua_Integer);
                    }
                }
                count
            });
            let (upvalues, upvalue_count) = self.keep_list(|_, names, values| {
                let mut count = 0i64;
                let mut ar = zeroed();
                if ffi::lua_getinfo(state, level, c"f".as_ptr(), &mut ar) == 0 {
                    return 0;
                }
                let function = ffi::lua_gettop(state);
                for n in 1..=250 {
                    let name = ffi::lua_getupvalue(state, function, n);
                    if name.is_null() {
                        break;
                    }
                    let name = text(name).unwrap_or_default();
                    if name.is_empty() || name.starts_with('(') {
                        ffi::lua_pop(state, 1);
                        continue;
                    }
                    count += 1;
                    ffi::lua_rawseti(state, values, count as ffi::lua_Integer);
                    if let Ok(name) = CString::new(name) {
                        ffi::lua_pushstring(state, name.as_ptr());
                        ffi::lua_rawseti(state, names, count as ffi::lua_Integer);
                    }
                }
                ffi::lua_settop(state, function - 1);
                count
            });
            let mut scopes =
                vec![json!({ "name": "Locals", "reference": locals, "count": local_count })];
            if upvalue_count > 0 {
                scopes.push(
                    json!({ "name": "Upvalues", "reference": upvalues, "count": upvalue_count }),
                );
            }
            let mut ar = zeroed();
            if ffi::lua_getinfo(state, level, c"f".as_ptr(), &mut ar) != 0 {
                ffi::lua_getfenv(state, -1);
                ffi::lua_remove(state, -2);
                self.push_builtins();
                if self.call(c"userGlobals", 2, 3).is_ok() {
                    let count = ffi::lua_tointegerx(self.worker, -1, std::ptr::null_mut());
                    let reference = self.keep_list_from_worker();
                    if count > 0 {
                        scopes.push(
                            json!({ "name": "Globals", "reference": reference, "count": count }),
                        );
                    }
                }
            }
            Ok(json!(scopes))
        }
    }

    unsafe fn push_builtins(&mut self) {
        // SAFETY: the main thread is paused under us (it resumed this one or
        // is in the engine); a value is pushed and moved off at once.
        unsafe {
            let main = ffi::lua_mainthread(self.state);
            if main == self.state || ffi::lua_checkstack(main, 3) == 0 {
                ffi::lua_pushnil(self.state);
                return;
            }
            ffi::lua_pushvalue(main, ffi::LUA_GLOBALSINDEX);
            if ffi::lua_getmetatable(main, -1) != 0 {
                ffi::lua_rawgetfield(main, -1, c"__index".as_ptr());
                ffi::lua_remove(main, -2);
                ffi::lua_remove(main, -2);
            }
            ffi::lua_xmove(main, self.state, 1);
        }
    }

    pub(super) fn variables(&mut self, reference: u64) -> Result<Value, String> {
        if reference == 0 || reference > self.next {
            return Err("that value is no longer there".into());
        }
        let state = self.state;
        // SAFETY: the paused thread.
        unsafe {
            if !self.lists.contains(&reference) {
                self.fetch(reference);
                ffi::lua_pushvalue(state, -1);
                let class = if self.call(c"describe", 1, 3).is_ok() {
                    let kind = string_at(self.worker, -3);
                    let shown = string_at(self.worker, -2);
                    ffi::lua_settop(self.worker, 0);
                    match kind.as_deref() {
                        Some("Instance") => {
                            shown.and_then(|text| text.split(' ').next().map(str::to_owned))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let properties = class.map(|class| properties_of(&class)).unwrap_or_default();
                ffi::lua_createtable(state, properties.len() as c_int, 0);
                for (index, property) in properties.iter().enumerate() {
                    if let Ok(name) = CString::new(property.as_str()) {
                        ffi::lua_pushstring(state, name.as_ptr());
                        ffi::lua_rawseti(state, -2, (index + 1) as ffi::lua_Integer);
                    }
                }
                self.call(c"children", 2, 3)?;
                let list = self.keep_list_from_worker();
                return self.variables(list);
            }
            self.fetch(reference);
            let list = ffi::lua_gettop(state);
            ffi::lua_rawgetfield(state, list, c"n".as_ptr());
            let count = ffi::lua_tointegerx(state, -1, std::ptr::null_mut());
            ffi::lua_pop(state, 1);
            let mut rows = Vec::new();
            for index in 1..=count.min(2000) {
                ffi::lua_rawgetfield(state, list, c"names".as_ptr());
                ffi::lua_rawgeti(state, -1, index as ffi::lua_Integer);
                let name = string_at(state, -1).unwrap_or_else(|| format!("[{index}]"));
                ffi::lua_pop(state, 2);
                ffi::lua_rawgetfield(state, list, c"values".as_ptr());
                ffi::lua_rawgeti(state, -1, index as ffi::lua_Integer);
                ffi::lua_remove(state, -2);
                let mut row = self.describe();
                row["name"] = json!(name);
                rows.push(row);
            }
            ffi::lua_settop(state, list - 1);
            Ok(json!(rows))
        }
    }

    unsafe fn push_scope_env(&mut self, level: c_int) {
        let state = self.state;
        // SAFETY: the paused thread, with room checked at the pause.
        unsafe {
            ffi::lua_createtable(state, 0, 8);
            let env = ffi::lua_gettop(state);
            for n in 1..=250 {
                let name = ffi::lua_getlocal(state, level, n);
                let Some(name) = text(name) else { break };
                match CString::new(name) {
                    Ok(name) if !name.as_bytes().starts_with(b"(") => {
                        ffi::lua_setfield(state, env, name.as_ptr());
                    }
                    _ => ffi::lua_pop(state, 1),
                }
            }
            let mut ar = zeroed();
            if ffi::lua_getinfo(state, level, c"f".as_ptr(), &mut ar) != 0 {
                let function = ffi::lua_gettop(state);
                for n in 1..=250 {
                    let name = ffi::lua_getupvalue(state, function, n);
                    if name.is_null() {
                        break;
                    }
                    match text(name).and_then(|name| CString::new(name).ok()) {
                        Some(name) if !name.as_bytes().is_empty() => {
                            ffi::lua_rawgetfield(state, env, name.as_ptr());
                            let taken = ffi::lua_isnil(state, -1) == 0;
                            ffi::lua_pop(state, 1);
                            if taken {
                                ffi::lua_pop(state, 1);
                            } else {
                                ffi::lua_setfield(state, env, name.as_ptr());
                            }
                        }
                        _ => ffi::lua_pop(state, 1),
                    }
                }
                ffi::lua_createtable(state, 0, 1);
                ffi::lua_getfenv(state, function);
                ffi::lua_setfield(state, -2, c"__index".as_ptr());
                ffi::lua_setmetatable(state, env);
                ffi::lua_settop(state, env);
            }
        }
    }

    /// Runs `expression` in a frame; leaves its value on the paused thread.
    unsafe fn run(&mut self, level: c_int, expression: &str) -> Result<(), String> {
        let bytecode = compile(expression)?;
        let state = self.state;
        // SAFETY: the paused thread and the session's worker.
        unsafe {
            self.push_scope_env(level);
            let status = ffi::luau_load(
                state,
                c"=watch".as_ptr(),
                bytecode.as_ptr().cast(),
                bytecode.len(),
                0,
            );
            if status != 0 {
                let error = top_string(state).unwrap_or_else(|| "does not compile".into());
                ffi::lua_pop(state, 2);
                return Err(error);
            }
            ffi::lua_insert(state, -2);
            ffi::lua_setfenv(state, -2);
            ffi::lua_xmove(state, self.worker, 1);
            let _inside = Inside::enter();
            if ffi::lua_pcall(self.worker, 0, 1, 0) != 0 {
                let error = top_string(self.worker).unwrap_or_else(|| "error".into());
                ffi::lua_settop(self.worker, 0);
                return Err(error
                    .strip_prefix("watch:1: ")
                    .map(str::to_owned)
                    .unwrap_or(error));
            }
            ffi::lua_xmove(self.worker, state, 1);
            Ok(())
        }
    }

    pub(super) fn evaluate(&mut self, frame: c_int, expression: &str) -> Result<Value, String> {
        let level = self.base + frame;
        if !self.is_lua(level) {
            return Err("that frame is not Astra".into());
        }
        // SAFETY: the paused thread.
        unsafe {
            self.run(level, expression)?;
            Ok(self.describe())
        }
    }

    /// # Safety
    /// As for a pause: the VM's callback, on its thread.
    pub(super) unsafe fn condition(
        state: *mut ffi::lua_State,
        level: c_int,
        expression: &str,
    ) -> Result<bool, String> {
        let debugger = super::for_state(state).ok_or("no debugger")?;
        // SAFETY: as the caller promises.
        unsafe {
            let top = ffi::lua_gettop(state);
            if ffi::lua_checkstack(state, 32) == 0 {
                return Err("out of stack".into());
            }
            let mut session = Session::open(&debugger, state, level);
            let result = session
                .run(level, expression)
                .map(|()| ffi::lua_toboolean(state, -1) != 0);
            session.close();
            ffi::lua_settop(state, top);
            result
        }
    }

    /// # Safety
    /// As for a pause: the VM's callback, on its thread.
    pub(super) unsafe fn interpolate(
        state: *mut ffi::lua_State,
        level: c_int,
        message: &str,
    ) -> String {
        let Some(debugger) = super::for_state(state) else {
            return message.to_owned();
        };
        // SAFETY: as the caller promises.
        unsafe {
            let top = ffi::lua_gettop(state);
            if ffi::lua_checkstack(state, 32) == 0 {
                return message.to_owned();
            }
            let mut session = Session::open(&debugger, state, level);
            let mut out = String::new();
            let mut rest = message;
            while let Some(open) = rest.find('{') {
                out.push_str(&rest[..open]);
                let after = &rest[open + 1..];
                let Some(close) = after.find('}') else {
                    out.push_str(&rest[open..]);
                    rest = "";
                    break;
                };
                let expression = &after[..close];
                match session.run(level, expression) {
                    Ok(()) => {
                        if session.call(c"format", 1, 1).is_ok() {
                            out.push_str(&string_at(session.worker, -1).unwrap_or_default());
                            ffi::lua_settop(session.worker, 0);
                        }
                    }
                    Err(error) => out.push_str(&format!("<{error}>")),
                }
                rest = &after[close + 1..];
            }
            out.push_str(rest);
            session.close();
            ffi::lua_settop(state, top);
            out
        }
    }
}
