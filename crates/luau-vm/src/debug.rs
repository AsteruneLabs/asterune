use crate::Status;
use crate::bytecode::{LOP_BREAK, LOP_COVERAGE, LOP_PREPVARARGS, insn_e};
use crate::object::*;
use crate::state::*;
use crate::tm::{self, EVENT_NAMES, TM_LE, TM_LT, TMS};
use crate::value::*;

const LUA_BUFFERSIZE: usize = 512;

pub fn chunkid(source: &[u8]) -> String {
    let buflen = LUA_IDSIZE;
    if let Some(rest) = source.strip_prefix(b"=") {
        if source.len() <= buflen {
            return String::from_utf8_lossy(rest).into_owned();
        }
        return String::from_utf8_lossy(&rest[..buflen - 1]).into_owned();
    }
    if let Some(rest) = source.strip_prefix(b"@") {
        if source.len() <= buflen {
            return String::from_utf8_lossy(rest).into_owned();
        }
        let tail = &source[source.len() - (buflen - 4)..];
        return format!("...{}", String::from_utf8_lossy(tail));
    }
    let len = source
        .iter()
        .position(|&c| c == b'\n' || c == b'\r')
        .unwrap_or(source.len());
    let limit = buflen - "[string \"...\"]".len() - 1;
    let shown = len.min(limit);
    if shown < source.len() {
        format!(
            "[string \"{}...\"]",
            String::from_utf8_lossy(&source[..shown])
        )
    } else {
        format!("[string \"{}\"]", String::from_utf8_lossy(source))
    }
}

pub unsafe fn getline(p: *const Proto, pc: i32) -> i32 {
    unsafe {
        if (*p).lineinfo.is_empty() || pc < 0 {
            return 0;
        }
        (*p).abslineinfo[(pc >> (*p).linegaplog2) as usize] + (*p).lineinfo[pc as usize] as i32
    }
}

pub unsafe fn currentpc(ci: *const CallInfo) -> i32 {
    unsafe {
        let p = (*ci).p;
        if p.is_null() || (*ci).savedpc.is_null() {
            return -1;
        }
        ((*ci).savedpc.offset_from((*p).code.as_mut_ptr()) as i32 - 1).max(0)
    }
}

pub unsafe fn currentline(ci: *const CallInfo) -> i32 {
    unsafe { getline((*ci).p, currentpc(ci)) }
}

pub unsafe fn pusherror(l: *mut State, msg: &str) -> Status {
    unsafe {
        let ci = (*l).ci;
        let text = if is_lua(ci) && !(*ci).p.is_null() {
            let source = (*(*ci).p).source;
            let src = if source.is_null() {
                "?".to_owned()
            } else {
                chunkid((*source).as_bytes())
            };
            format!("{}:{}: {}", src, currentline(ci), msg)
        } else {
            msg.to_owned()
        };
        push_message(l, text.as_bytes())
    }
}

pub unsafe fn push_message(l: *mut State, msg: &[u8]) -> Status {
    unsafe {
        if crate::state::checkstack(l, 1).is_err() {
            return Status::Mem;
        }
        match crate::string::new_lstr(l, msg) {
            Ok(s) => {
                *(*l).top = Value::string(s);
                (*l).top = (*l).top.add(1);
                Status::Run
            }
            Err(e) => e,
        }
    }
}

#[cold]
pub unsafe fn runerror(l: *mut State, msg: &str) -> Status {
    unsafe {
        let msg = if msg.len() >= LUA_BUFFERSIZE {
            let mut end = LUA_BUFFERSIZE - 1;
            while !msg.is_char_boundary(end) {
                end -= 1;
            }
            &msg[..end]
        } else {
            msg
        };
        pusherror(l, msg)
    }
}

#[cold]
pub unsafe fn typeerror(l: *mut State, o: *const Value, op: &str) -> Status {
    unsafe {
        let t = tm::objtypename(l, o);
        runerror(l, &format!("attempt to {op} a {t} value"))
    }
}

#[cold]
pub unsafe fn forerror(l: *mut State, o: *const Value, what: &str) -> Status {
    unsafe {
        let t = tm::objtypename(l, o);
        runerror(
            l,
            &format!("invalid 'for' {what} (number expected, got {t})"),
        )
    }
}

#[cold]
pub unsafe fn concaterror(l: *mut State, p1: *const Value, p2: *const Value) -> Status {
    unsafe {
        let t1 = tm::objtypename(l, p1);
        let t2 = tm::objtypename(l, p2);
        runerror(l, &format!("attempt to concatenate {t1} with {t2}"))
    }
}

#[cold]
pub unsafe fn aritherror(l: *mut State, p1: *const Value, p2: *const Value, op: TMS) -> Status {
    unsafe {
        let t1 = tm::objtypenamestr(l, p1);
        let t2 = tm::objtypenamestr(l, p2);
        let opname = &EVENT_NAMES[op as usize][2..];
        let n1 = (*t1).as_str_lossy().into_owned();
        if t1 == t2 {
            runerror(
                l,
                &format!("attempt to perform arithmetic ({opname}) on {n1}"),
            )
        } else {
            let n2 = (*t2).as_str_lossy().into_owned();
            runerror(
                l,
                &format!("attempt to perform arithmetic ({opname}) on {n1} and {n2}"),
            )
        }
    }
}

#[cold]
pub unsafe fn ordererror(l: *mut State, p1: *const Value, p2: *const Value, op: TMS) -> Status {
    unsafe {
        let t1 = tm::objtypename(l, p1);
        let t2 = tm::objtypename(l, p2);
        let opname = if op == TM_LT {
            "<"
        } else if op == TM_LE {
            "<="
        } else {
            "=="
        };
        runerror(l, &format!("attempt to compare {t1} {opname} {t2}"))
    }
}

#[cold]
pub unsafe fn indexerror(l: *mut State, p1: *const Value, p2: *const Value) -> Status {
    unsafe {
        let t1 = tm::objtypename(l, p1);
        if (*p2).tt == T_STRING && (*(*p2).ts()).len <= 64 {
            let key = (*(*p2).ts()).as_str_lossy().into_owned();
            runerror(l, &format!("attempt to index {t1} with '{key}'"))
        } else {
            let t2 = tm::objtypename(l, p2);
            runerror(l, &format!("attempt to index {t1} with {t2}"))
        }
    }
}

#[cold]
pub unsafe fn methoderror(l: *mut State, p1: *const Value, p2: *const LString) -> Status {
    unsafe {
        let t1 = tm::objtypename(l, p1);
        let name = (*p2).as_str_lossy().into_owned();
        runerror(
            l,
            &format!("attempt to call missing method '{name}' of {t1}"),
        )
    }
}

#[cold]
pub unsafe fn readonlyerror(l: *mut State) -> Status {
    unsafe { runerror(l, "attempt to modify a readonly table") }
}

#[derive(Clone, Debug, Default)]
pub struct DebugInfo {
    pub name: Option<String>,
    pub what: &'static str,
    pub source: String,
    pub short_src: String,
    pub linedefined: i32,
    pub currentline: i32,
    pub nupvals: u8,
    pub nparams: u8,
    pub isvararg: bool,
}

pub unsafe fn funcname(cl: *const Closure) -> Option<String> {
    unsafe {
        if (*cl).is_c != 0 {
            let name = (*(*cl).native()).debugname;
            if name.is_empty() {
                None
            } else {
                Some(name.to_owned())
            }
        } else {
            let p = (*cl).p;
            if (*p).debugname.is_null() {
                None
            } else {
                Some((*(*p).debugname).as_str_lossy().into_owned())
            }
        }
    }
}

pub unsafe fn getinfo_closure(cl: *const Closure, ci: *const CallInfo, what: &str) -> DebugInfo {
    unsafe {
        let mut ar = DebugInfo::default();
        let p = if !ci.is_null() && !(*ci).p.is_null() {
            (*ci).p
        } else {
            (*cl).p
        };
        for c in what.chars() {
            match c {
                's' => {
                    if (*cl).is_c != 0 {
                        ar.source = "=[C]".into();
                        ar.what = "C";
                        ar.linedefined = -1;
                        ar.short_src = "[C]".into();
                    } else {
                        let source = (*p).source;
                        let bytes = if source.is_null() {
                            &b"=?"[..]
                        } else {
                            (*source).as_bytes()
                        };
                        ar.source = String::from_utf8_lossy(bytes).into_owned();
                        ar.what = "Lua";
                        ar.linedefined = (*p).linedefined;
                        ar.short_src = chunkid(bytes);
                    }
                }
                'l' => {
                    ar.currentline = if !ci.is_null() {
                        if is_lua(ci) { currentline(ci) } else { -1 }
                    } else if (*cl).is_c != 0 {
                        -1
                    } else {
                        (*p).linedefined
                    };
                }
                'u' => ar.nupvals = (*cl).nupvalues,
                'a' => {
                    if (*cl).is_c != 0 {
                        ar.isvararg = true;
                        ar.nparams = 0;
                    } else {
                        ar.isvararg = (*p).is_vararg != 0;
                        ar.nparams = (*p).numparams;
                    }
                }
                'n' => ar.name = funcname(cl),
                _ => {}
            }
        }
        ar
    }
}

pub unsafe fn getinfo(l: *mut State, level: i32, what: &str) -> Option<(DebugInfo, *mut Closure)> {
    unsafe {
        let depth = (*l).ci.offset_from((*l).base_ci) as i32;
        if level < 0 || level >= depth {
            return None;
        }
        let ci = (*l).ci.sub(level as usize);
        let cl = (*(*ci).func).cl();
        Some((getinfo_closure(cl, ci, what), cl))
    }
}

pub unsafe fn stackdepth(l: *mut State) -> i32 {
    unsafe { (*l).ci.offset_from((*l).base_ci) as i32 }
}

pub unsafe fn traceback(l: *mut State, msg: Option<&str>, level: i32) -> String {
    unsafe {
        let mut out = String::new();
        if let Some(msg) = msg {
            out.push_str(msg);
            out.push('\n');
        }
        let mut level = level;
        while let Some((ar, _)) = getinfo(l, level, "sln") {
            level += 1;
            if ar.what == "C" {
                continue;
            }
            out.push_str(&ar.short_src);
            if ar.currentline > 0 {
                out.push_str(&format!(":{}", ar.currentline));
            }
            if let Some(name) = ar.name {
                out.push_str(" function ");
                out.push_str(&name);
            }
            out.push('\n');
        }
        out
    }
}

#[repr(C)]
pub struct LuaDebug {
    pub name: *const std::ffi::c_char,
    pub what: *const std::ffi::c_char,
    pub source: *const std::ffi::c_char,
    pub short_src: *const std::ffi::c_char,

    pub linedefined: i32,
    pub currentline: i32,
    pub nupvals: u8,
    pub nparams: u8,
    pub isvararg: std::ffi::c_char,
    pub userdata: *mut std::ffi::c_void,
    pub ssbuf: [std::ffi::c_char; 256],
}

pub type DebugHook = unsafe extern "C-unwind" fn(l: *mut State, ar: *mut LuaDebug);

pub unsafe fn call_hook(l: *mut State, hook: DebugHook, userdata: *mut std::ffi::c_void) {
    unsafe {
        let base = savestack(l, (*l).base);
        let top = savestack(l, (*l).top);
        let ci_top = savestack(l, (*(*l).ci).top);
        let status = (*l).status;
        if status == LUA_YIELD || status == LUA_BREAK {
            (*l).status = LUA_OK;
            (*l).base = (*(*l).ci).base;
        }
        let ci = (*l).ci;
        let cl = (*(*ci).func).cl();
        let oldsavedpc = (*ci).savedpc;
        if !(*ci).savedpc.is_null() && (*cl).is_c == 0 {
            let p = (*cl).p;
            if (*ci).savedpc != (*p).code.as_mut_ptr().add((*p).code.len()) {
                (*ci).savedpc = (*ci).savedpc.add(1);
            }
        }
        let _ = checkstack(l, LUA_MINSTACK);
        (*(*l).ci).top = (*l).top.add(LUA_MINSTACK as usize);
        let mut ar: LuaDebug = std::mem::zeroed();
        ar.currentline = if (*cl).is_c != 0 {
            -1
        } else {
            currentline((*l).ci)
        };
        ar.userdata = userdata;
        hook(l, &mut ar);
        (*(*l).ci).savedpc = oldsavedpc;
        (*(*l).ci).top = restorestack(l, ci_top);
        (*l).top = restorestack(l, top);
        if status == LUA_YIELD && (*l).status != LUA_YIELD {
            (*l).status = LUA_YIELD;
            (*l).base = restorestack(l, base);
        } else if status == LUA_BREAK {
            (*l).status = LUA_BREAK;
            (*l).base = restorestack(l, base);
        }
    }
}

unsafe fn frame_proto(l: *mut State, level: i32) -> Option<(*const CallInfo, *mut Proto)> {
    unsafe {
        if level < 0 || level >= stackdepth(l) {
            return None;
        }
        let ci = (*l).ci.sub(level as usize);
        let cl = (*(*ci).func).cl();
        if (*cl).is_c != 0 {
            return None;
        }
        Some((ci, (*cl).p))
    }
}

pub unsafe fn getargument(l: *mut State, level: i32, n: i32) -> bool {
    unsafe {
        let Some((ci, p)) = frame_proto(l, level) else {
            return false;
        };
        if n <= 0 {
            return false;
        }
        let v = if n <= (*p).numparams as i32 {
            *(*ci).base.add(n as usize - 1)
        } else if (*p).is_vararg != 0 && (n as isize) < (*ci).base.offset_from((*ci).func) {
            *(*ci).func.add(n as usize)
        } else {
            return false;
        };
        *(*l).top = v;
        (*l).top = (*l).top.add(1);
        true
    }
}

unsafe fn getlocalvar(p: *const Proto, mut n: i32, pc: i32) -> Option<*const LocVar> {
    unsafe {
        for v in (*p).locvars.iter() {
            if pc >= v.startpc && pc < v.endpc {
                n -= 1;
                if n == 0 {
                    return Some(v);
                }
            }
        }
        None
    }
}

pub unsafe fn getlocal(l: *mut State, level: i32, n: i32) -> Option<*mut LString> {
    unsafe {
        let (ci, p) = frame_proto(l, level)?;
        let var = getlocalvar(p, n, currentpc(ci))?;
        *(*l).top = *(*ci).base.add((*var).reg as usize);
        (*l).top = (*l).top.add(1);
        Some((*var).varname)
    }
}

pub unsafe fn setlocal(l: *mut State, level: i32, n: i32) -> Option<*mut LString> {
    unsafe {
        let found = frame_proto(l, level)
            .and_then(|(ci, p)| getlocalvar(p, n, currentpc(ci)).map(|v| (ci, v)));
        (*l).top = (*l).top.sub(1);
        let (ci, var) = found?;
        *(*ci).base.add((*var).reg as usize) = *(*l).top;
        Some((*var).varname)
    }
}

pub unsafe fn upvalue_slot(cl: *mut Closure, n: i32) -> Option<(*mut Value, *mut LString)> {
    unsafe {
        if n < 1 {
            return None;
        }
        let i = n as usize - 1;
        if (*cl).is_c != 0 {
            if n > (*cl).nupvalues as i32 {
                return None;
            }
            return Some(((*cl).upval(i), std::ptr::null_mut()));
        }
        let p = (*cl).p;
        if n > (*p).nups as i32 {
            return None;
        }
        let r = (*cl).upval(i);
        let slot = if (*r).tt == T_UPVAL {
            (*(*r).uv()).v
        } else {
            r
        };
        let name = (*p)
            .upvalues
            .get(i)
            .copied()
            .unwrap_or(std::ptr::null_mut());
        Some((slot, name))
    }
}

fn getnextline(p: *const Proto, line: i32) -> i32 {
    unsafe {
        let mut closest = -1;
        if !(*p).lineinfo.is_empty() {
            for i in 0..(*p).code.len() {
                if (*p).code[i] as u8 == LOP_PREPVARARGS {
                    continue;
                }
                let candidate = getline(p, i as i32);
                if candidate == line {
                    return line;
                }
                if candidate > line && (closest == -1 || candidate < closest) {
                    closest = candidate;
                }
            }
        }
        for &child in (*p).p.iter() {
            let candidate = getnextline(child, line);
            if candidate == line {
                return line;
            }
            if candidate > line && (closest == -1 || candidate < closest) {
                closest = candidate;
            }
        }
        closest
    }
}

unsafe fn set_breakpoint(p: *mut Proto, line: i32, enable: bool) {
    unsafe {
        if !(*p).lineinfo.is_empty() {
            for i in 0..(*p).code.len() {
                let insn = (*p).code[i];
                if insn as u8 == LOP_PREPVARARGS || getline(p, i as i32) != line {
                    continue;
                }
                if (*p).debuginsn.is_empty() {
                    let ops: Vec<u8> = (*p).code.iter().map(|&c| c as u8).collect();
                    (*p).debuginsn = ops;
                }
                let op = if enable { LOP_BREAK } else { (*p).debuginsn[i] };
                (*p).code[i] = (insn & !0xff) | op as u32;
                break;
            }
        }
        for &child in (*p).p.iter() {
            set_breakpoint(child, line, enable);
        }
    }
}

pub unsafe fn breakpoint(l: *mut State, cl: *mut Closure, line: i32, enabled: bool) -> i32 {
    unsafe {
        crate::native::invalidate_tree((*cl).p, (*l).global);
        let p = (*cl).p;
        let target = getnextline(p, line);
        if target != -1 {
            set_breakpoint(p, target, enabled);
        }
        target
    }
}

fn getmaxline(p: *const Proto) -> i32 {
    unsafe {
        let mut result = -1;
        for i in 0..(*p).code.len() {
            result = result.max(getline(p, i as i32));
        }
        for &child in (*p).p.iter() {
            result = result.max(getmaxline(child));
        }
        result
    }
}

pub unsafe fn getcoverage(
    cl: *mut Closure,
    callback: &mut dyn FnMut(Option<&LString>, i32, i32, &[i32]),
) {
    unsafe fn walk(
        p: *const Proto,
        depth: i32,
        buffer: &mut [i32],
        callback: &mut dyn FnMut(Option<&LString>, i32, i32, &[i32]),
    ) {
        unsafe {
            buffer.fill(-1);
            for i in 0..(*p).code.len() {
                let insn = (*p).code[i];
                if insn as u8 != LOP_COVERAGE {
                    continue;
                }
                let line = getline(p, i as i32) as usize;
                let hits = insn_e(insn);
                buffer[line] = buffer[line].max(hits);
            }
            let name = if (*p).debugname.is_null() {
                None
            } else {
                Some(&*(*p).debugname)
            };
            callback(name, (*p).linedefined, depth, buffer);
            for &child in (*p).p.iter() {
                walk(child, depth + 1, buffer, callback);
            }
        }
    }
    unsafe {
        let p = (*cl).p;
        let size = (getmaxline(p) + 1) as usize;
        if size == 0 {
            return;
        }
        let mut buffer = vec![-1i32; size];
        walk(p, 0, &mut buffer, callback);
    }
}

pub unsafe fn debugtrace(l: *mut State) -> String {
    unsafe {
        const LIMIT1: i32 = 10;
        const LIMIT2: i32 = 10;
        let depth = stackdepth(l);
        let mut out = String::new();
        let mut level = 0;
        while let Some((ar, _)) = getinfo(l, level, "sln") {
            out.push_str(&ar.short_src);
            if ar.currentline > 0 {
                out.push_str(&format!(":{}", ar.currentline));
            }
            if let Some(name) = &ar.name {
                out.push_str(" function ");
                out.push_str(name);
            }
            out.push('\n');
            if depth > LIMIT1 + LIMIT2 && level == LIMIT1 - 1 {
                out.push_str(&format!("... (+{} frames)\n", depth - LIMIT1 - LIMIT2));
                level = depth - LIMIT2 - 1;
            }
            level += 1;
        }
        out
    }
}
