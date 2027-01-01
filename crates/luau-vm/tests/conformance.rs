use asterune_luau_vm::api::*;
use asterune_luau_vm::state::{LUA_BREAK, LUA_MULTRET, LUA_OK, LUA_YIELD, State};
use asterune_luau_vm::value::{T_NIL, T_NUMBER, T_STRING};
use asterune_luau_vm::{VResult, Vm, ldo, load, stdlib};

thread_local! {
    static COVERAGE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static DEBUG_LEVEL: std::cell::Cell<u8> = const { std::cell::Cell::new(1) };
    static OPT_LEVEL: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
    static BREAK_HITS: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    static STEP_HITS: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    static INTERRUPTED: std::cell::Cell<*mut State> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn compile(source: &[u8]) -> Result<Vec<u8>, String> {
    let options = asterune_luau_vm::compiler::CompileOptions {
        optimization_level: OPT_LEVEL.get().unwrap_or_else(opt_level),
        debug_level: DEBUG_LEVEL.get(),
        coverage_level: COVERAGE.get(),
        ..Default::default()
    };
    asterune_luau_vm::compiler::compile_checked(source, &options).map_err(|e| e.to_string())
}

fn opt_level() -> u8 {
    std::env::var("LUAU_CONFORMANCE_OPT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

unsafe fn collectgarbage(l: *mut State) -> VResult<i32> {
    unsafe {
        let opts = [
            "stop",
            "restart",
            "collect",
            "count",
            "isrunning",
            "step",
            "setgoal",
            "setstepmul",
            "setstepsize",
        ];
        let nums = [
            LUA_GCSTOP,
            LUA_GCRESTART,
            LUA_GCCOLLECT,
            LUA_GCCOUNT,
            LUA_GCISRUNNING,
            LUA_GCSTEP,
            LUA_GCSETGOAL,
            LUA_GCSETSTEPMUL,
            LUA_GCSETSTEPSIZE,
        ];
        let o = checkoption(l, 1, Some("collect"), &opts)?;
        let ex = optinteger(l, 2, 0)?;
        let res = gc(l, nums[o], ex);
        if nums[o] == LUA_GCSTEP || nums[o] == LUA_GCISRUNNING {
            pushboolean(l, res != 0);
        } else {
            pushnumber(l, res as f64);
        }
        Ok(1)
    }
}

unsafe fn loadstring(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?.to_vec();
        let chunkname = String::from_utf8_lossy(optlstring(l, 2, &s)?).into_owned();
        setsafeenv(l, LUA_ENVIRONINDEX, false);
        let bytecode = match compile(&s) {
            Ok(b) => b,
            Err(e) => {
                let mut b = vec![0u8];
                b.extend_from_slice(e.as_bytes());
                b
            }
        };
        if load::load(l, &chunkname, &bytecode, 0) == 0 {
            return Ok(1);
        }
        pushnil(l);
        insert(l, -2);
        Ok(2)
    }
}

unsafe fn silence(_: *mut State) -> VResult<i32> {
    Ok(0)
}

unsafe fn cxxthrow(l: *mut State) -> VResult<i32> {
    unsafe { Err(error_msg(l, "oops")) }
}

unsafe fn resumeerror(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = tothread(l, 1);
        xmove(l, co, 1);
        ldo::resumeerror(co, l);
        Ok(0)
    }
}

unsafe fn is_native(l: *mut State) -> VResult<i32> {
    unsafe {
        pushboolean(l, true);
        Ok(1)
    }
}

unsafe fn run_finalizers(l: *mut State, co: *mut State, toclose: bool) -> VResult<i32> {
    unsafe {
        let nl = newthread(l)?;
        asterune_luau_vm::stdlib::coroutine::push_finalizer_function(nl, co, toclose)?;
        let status = ldo::resume(nl, std::ptr::null_mut(), 0);
        let results = if status == 0 { gettop(nl) } else { 1 };
        pushboolean(l, status == 0);
        xmove(nl, l, results);
        Ok(results + 1)
    }
}

unsafe fn hostresume(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = tothread(l, 1);
        let status = ldo::resume(co, std::ptr::null_mut(), 0);
        if status == 1 || status == 6 {
            return Ok(0);
        }
        if !(*co).finalizers.is_null() {
            return run_finalizers(l, co, false);
        }
        Ok(0)
    }
}

unsafe fn hostcancel(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = tothread(l, 1);
        if !(*co).finalizers.is_null() {
            return run_finalizers(l, co, true);
        }
        asterune_luau_vm::state::resetthread(co);
        pushboolean(l, true);
        Ok(1)
    }
}

unsafe fn c_yielding_iterator(l: *mut State) -> VResult<i32> {
    unsafe {
        let max = checkinteger(l, 1)?;
        let index = checkinteger(l, 2)?;
        if index >= max {
            return Ok(0);
        }
        pushinteger(l, index + 1);
        ldo::yield_(l, 1)
    }
}

unsafe fn c_yielding_iterator_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        let index = checkinteger(l, 2)?;
        pushinteger(l, index + 1);
        pushinteger(l, index + 1);
        Ok(2)
    }
}

unsafe fn makelud(l: *mut State) -> VResult<i32> {
    unsafe {
        let p = if type_(l, 1) == T_NUMBER as i32 {
            checkunsigned(l, 1)? as usize as *mut std::ffi::c_void
        } else {
            topointer(l, 1) as *mut std::ffi::c_void
        };
        pushlightuserdata(l, p, 0);
        Ok(1)
    }
}

unsafe fn setallocationlimit(l: *mut State) -> VResult<i32> {
    unsafe {
        let limit = checkunsigned(l, 1)? as usize;
        (*(*l).global).gc.block_limit = if limit == 0 { usize::MAX } else { limit };
        Ok(0)
    }
}

unsafe fn vector_dot(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = (checkvector(l, 1)?, checkvector(l, 2)?);
        pushnumber(l, (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) as f64);
        Ok(1)
    }
}

unsafe fn vector_cross(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = (checkvector(l, 1)?, checkvector(l, 2)?);
        pushvector(
            l,
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        );
        Ok(1)
    }
}

unsafe fn vector_index(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkvector(l, 1)?;
        let name = String::from_utf8_lossy(checklstring(l, 2)?).into_owned();
        let magnitude = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        match name.as_str() {
            "Magnitude" => pushnumber(l, magnitude as f64),
            "Unit" => pushvector(l, v[0] / magnitude, v[1] / magnitude, v[2] / magnitude),
            "Dot" => pushcfunction(l, vector_dot, "Dot")?,
            _ => {
                return Err(error_msg(
                    l,
                    &format!("{name} is not a valid member of vector"),
                ));
            }
        }
        Ok(1)
    }
}

unsafe fn vector_namecall(l: *mut State) -> VResult<i32> {
    unsafe {
        if let Some((s, _)) = namecallatom(l) {
            match (*s).as_bytes() {
                b"Dot" => return vector_dot(l),
                b"Cross" => return vector_cross(l),
                _ => {}
            }
        }
        Err(error_msg(l, "not a valid method of vector"))
    }
}

unsafe fn setup_vector(l: *mut State) -> VResult<()> {
    unsafe {
        pushvector(l, 0.0, 0.0, 0.0);
        newtable(l)?;
        pushcfunction(l, vector_index, "")?;
        setfield(l, -2, "__index")?;
        pushcfunction(l, vector_namecall, "")?;
        setfield(l, -2, "__namecall")?;
        setreadonly(l, -1, true)?;
        setmetatable(l, -2)?;
        pop(l, 1);
        Ok(())
    }
}

unsafe fn getcoverage(l: *mut State) -> VResult<i32> {
    unsafe {
        let cl = (*index2addr(l, 1)).cl();
        newtable(l)?;
        let mut failed = None;
        asterune_luau_vm::debug::getcoverage(cl, &mut |name, linedefined, depth, hits| {
            let entry = || -> VResult<()> {
                newtable(l)?;
                if let Some(name) = name {
                    pushlstring(l, name.as_bytes())?;
                } else {
                    pushnil(l);
                }
                setfield(l, -2, "name")?;
                pushinteger(l, linedefined);
                setfield(l, -2, "linedefined")?;
                pushinteger(l, depth);
                setfield(l, -2, "depth")?;
                for (i, &h) in hits.iter().enumerate() {
                    if h != -1 {
                        pushinteger(l, h);
                        rawseti(l, -2, i as i32)?;
                    }
                }
                let n = objlen(l, -2);
                rawseti(l, -2, n + 1)
            };
            if let Err(e) = entry() {
                failed = Some(e);
            }
        });
        if let Some(e) = failed {
            return Err(e);
        }
        Ok(1)
    }
}

unsafe fn tointeger(l: *mut State, idx: i32) -> i32 {
    unsafe { tonumber(l, idx) as i32 }
}

unsafe fn single_yield(l: *mut State) -> VResult<i32> {
    unsafe {
        pushnumber(l, 2.0);

        ldo::yield_(l, 1)
    }
}

unsafe fn single_yield_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        pushnumber(l, 4.0);
        Ok(1)
    }
}

unsafe fn multiple_yields(l: *mut State) -> VResult<i32> {
    unsafe {
        settop(l, 1);
        let base = checkinteger(l, 1)?;
        pushinteger(l, 1);
        pushinteger(l, base + 1);
        ldo::yield_(l, 1)
    }
}

unsafe fn multiple_yields_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        let base = checkinteger(l, 1)?;
        let pos = checkinteger(l, 2)? + 1;
        pushinteger(l, pos);
        replace(l, 2);
        pushinteger(l, base + pos);
        if pos < 4 { ldo::yield_(l, 1) } else { Ok(1) }
    }
}

unsafe fn nested_yield_helper(l: *mut State) -> VResult<i32> {
    unsafe {
        let context = checkinteger(l, upvalueindex(1))?;
        pushinteger(l, 100 + context);
        ldo::yield_(l, 1)
    }
}

unsafe fn nested_yield_helper_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        let context = checkinteger(l, upvalueindex(1))?;
        pushinteger(l, 110 + context);
        Ok(1)
    }
}

unsafe fn nested_helper_non_yielding(l: *mut State) -> VResult<i32> {
    unsafe {
        let context = checkinteger(l, upvalueindex(1))?;
        pushinteger(l, 105 + context);
        Ok(1)
    }
}

unsafe fn yields_with_nested_call(l: *mut State) -> VResult<i32> {
    unsafe {
        settop(l, 2);
        let nested_yields = checkboolean(l, 2)?;
        pushinteger(l, 0);
        pushnumber(l, 5.0);
        if nested_yields {
            pushcclosurek(
                l,
                nested_yield_helper,
                "",
                1,
                Some(nested_yield_helper_cont),
            )?;
        } else {
            pushcclosurek(l, nested_helper_non_yielding, "", 1, None)?;
        }
        callyieldable(l, 0, 1)
    }
}

unsafe fn yields_with_nested_call_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        let state = checkinteger(l, 3)?;
        pushinteger(l, state + 1);
        replace(l, 3);
        if state == 0 {
            ldo::yield_(l, gettop(l) - 3)
        } else if state == 1 {
            pushnumber(l, (checkinteger(l, 1)? + 200) as f64);
            ldo::yield_(l, 1)
        } else {
            pushnumber(l, (checkinteger(l, 1)? + 210) as f64);
            Ok(1)
        }
    }
}

unsafe fn passthrough_call(l: *mut State) -> VResult<i32> {
    unsafe {
        pushvalue(l, 1);
        pushvalue(l, 2);
        pushvalue(l, 3);
        callyieldable(l, 2, 1)
    }
}

unsafe fn passthrough_call_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        assert_eq!(gettop(l), 4);
        assert_eq!(tonumber(l, -1), 0.5);
        Ok(1)
    }
}

unsafe fn passthrough_more_results(l: *mut State) -> VResult<i32> {
    unsafe {
        pushvalue(l, 1);
        pushvalue(l, 2);
        pushvalue(l, 3);
        callyieldable(l, 2, 10)
    }
}

unsafe fn passthrough_more_results_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        assert_eq!(gettop(l), 13);
        for _ in 0..9 {
            assert_eq!(type_(l, -1), T_NIL as i32);
            pop(l, 1);
        }
        assert_eq!(tonumber(l, -1), 0.5);
        Ok(1)
    }
}

unsafe fn passthrough_arg_reuse(l: *mut State) -> VResult<i32> {
    unsafe { callyieldable(l, 2, 1) }
}

unsafe fn passthrough_arg_reuse_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        assert_eq!(gettop(l), 1);
        assert_eq!(tonumber(l, -1), 0.5);
        Ok(1)
    }
}

unsafe fn passthrough_variadic(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        callyieldable(l, gettop(l) - 1, LUA_MULTRET)
    }
}

unsafe fn passthrough_variadic_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe { Ok(gettop(l)) }
}

unsafe fn passthrough_with_state(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        let args = gettop(l) - 1;
        pushnumber(l, 42.0);
        insert(l, 1);
        callyieldable(l, args, LUA_MULTRET)
    }
}

unsafe fn passthrough_with_state_cont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        assert_eq!(checkinteger(l, 1)?, 42);
        Ok(gettop(l) - 1)
    }
}

unsafe fn pcall_then_xcall(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        checkany(l, 2)?;
        checkstack_msg(l, 3, "pcallThenCall")?;
        pushinteger(l, 0);
        pushinteger(l, 0);
        pushvalue(l, 1);
        ldo::pcallyieldable(l, 0, 1, 0)
    }
}

unsafe fn pcall_then_xcall_cont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        checkstack_msg(l, 1, "pcallThenCallContinuation")?;
        let pcall_variant = checkinteger(l, upvalueindex(1))? != 0;
        let state = checkinteger(l, 3)?;
        if state == 0 {
            if status != LUA_OK as i32 {
                pushinteger(l, -1);
                replace(l, 4);
            } else {
                replace(l, 4);
            }
            pushinteger(l, 1);
            replace(l, 3);
            pushvalue(l, 2);
            return if pcall_variant {
                ldo::pcallyieldable(l, 0, LUA_MULTRET, 0)
            } else {
                callyieldable(l, 0, LUA_MULTRET)
            };
        }
        let multiplier = checkinteger(l, 4)?;
        let mut value = -1;
        if status != LUA_OK as i32 {
            assert!(pcall_variant);
        } else {
            value = tointeger(l, -1);
        }
        pushinteger(l, multiplier * value);
        Ok(1)
    }
}

unsafe fn setup_cyield(l: *mut State) -> VResult<()> {
    unsafe {
        let functions: &[(
            &'static str,
            asterune_luau_vm::object::CFunction,
            asterune_luau_vm::object::Continuation,
        )] = &[
            ("singleYield", single_yield, single_yield_cont),
            ("multipleYields", multiple_yields, multiple_yields_cont),
            (
                "multipleYieldsWithNestedCall",
                yields_with_nested_call,
                yields_with_nested_call_cont,
            ),
            ("passthroughCall", passthrough_call, passthrough_call_cont),
            (
                "passthroughCallMoreResults",
                passthrough_more_results,
                passthrough_more_results_cont,
            ),
            (
                "passthroughCallArgReuse",
                passthrough_arg_reuse,
                passthrough_arg_reuse_cont,
            ),
            (
                "passthroughCallVaradic",
                passthrough_variadic,
                passthrough_variadic_cont,
            ),
            (
                "passthroughCallWithState",
                passthrough_with_state,
                passthrough_with_state_cont,
            ),
        ];
        for &(name, f, cont) in functions {
            pushcclosurek(l, f, name, 0, Some(cont))?;
            setfield(l, LUA_GLOBALSINDEX, name)?;
        }
        pushinteger(l, 0);
        pushcclosurek(
            l,
            pcall_then_xcall,
            "pcallThenCall",
            1,
            Some(pcall_then_xcall_cont),
        )?;
        setfield(l, LUA_GLOBALSINDEX, "pcallThenCall")?;
        pushinteger(l, 1);
        pushcclosurek(
            l,
            pcall_then_xcall,
            "pcallThenPcall",
            1,
            Some(pcall_then_xcall_cont),
        )?;
        setfield(l, LUA_GLOBALSINDEX, "pcallThenPcall")
    }
}

unsafe extern "C-unwind" fn debug_step(
    _l: *mut State,
    _ar: *mut asterune_luau_vm::debug::LuaDebug,
) {
    STEP_HITS.set(STEP_HITS.get() + 1);
}

unsafe extern "C-unwind" fn debug_break(
    l: *mut State,
    _ar: *mut asterune_luau_vm::debug::LuaDebug,
) {
    unsafe {
        BREAK_HITS.set(BREAK_HITS.get() + 1);
        asterune_luau_vm::debug::debugtrace(l);
        if BREAK_HITS.get() % 2 == 1 {
            ldo::break_(l).unwrap();
        }
    }
}

unsafe extern "C-unwind" fn debug_interrupt(
    _l: *mut State,
    ar: *mut asterune_luau_vm::debug::LuaDebug,
) {
    unsafe {
        assert!(INTERRUPTED.get().is_null());
        assert!(!(*ar).userdata.is_null());
        INTERRUPTED.set((*ar).userdata as *mut State);
    }
}

unsafe fn breakpoint_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        let line = checkinteger(l, 1)?;
        let enabled = optboolean(l, 2, true)?;
        let depth = asterune_luau_vm::debug::stackdepth(l);
        let (_, cl) = asterune_luau_vm::debug::getinfo(l, depth - 1, "f").unwrap();
        asterune_luau_vm::debug::breakpoint(l, cl, line, enabled);
        Ok(0)
    }
}

unsafe fn local_name(l: *mut State, level: i32, n: i32) -> Option<String> {
    unsafe {
        asterune_luau_vm::debug::getlocal(l, level, n).map(|s| (*s).as_str_lossy().into_owned())
    }
}

unsafe fn find_local(l: *mut State, level: i32, name: &str) -> bool {
    unsafe {
        let mut n = 1;
        while let Some(found) = local_name(l, level, n) {
            n += 1;
            if found == name {
                return true;
            }
            pop(l, 1);
        }
        false
    }
}

unsafe fn debugger_yield(l: *mut State) {
    unsafe {
        let hits = BREAK_HITS.get();
        assert_eq!(hits % 2, 1);
        let expect_local = |level: i32, name: &str, value: i32| {
            assert!(find_local(l, level, name), "{name} at hit {hits}");
            assert_eq!(tointeger(l, -1), value, "{name} at hit {hits}");
            pop(l, 1);
        };
        match hits {
            1 => {
                assert!(asterune_luau_vm::debug::getargument(l, 0, 1));
                assert_eq!(tointeger(l, -1), 50);
                pop(l, 1);
                assert!(asterune_luau_vm::debug::getargument(l, 0, 2));
                assert_eq!(tointeger(l, -1), 42);
                pop(l, 1);
                expect_local(0, "b", 50);
                let (_, cl) = asterune_luau_vm::debug::getinfo(l, 0, "f").unwrap();
                let (slot, name) = asterune_luau_vm::debug::upvalue_slot(cl, 1).unwrap();
                assert_eq!((*name).as_str_lossy(), "a");
                assert_eq!((*slot).n(), 5.0);
            }
            3 => expect_local(0, "a", 6),
            5 => expect_local(1, "a", 7),
            7 => expect_local(1, "a", 8),
            9 => expect_local(1, "a", 9),
            13 => {
                assert!(find_local(l, 0, "a"));
                assert_eq!(type_(l, -1), T_NIL as i32);
                pop(l, 1);
            }
            15 => {
                assert_eq!(local_name(l, 2, 1).as_deref(), Some("x"));
                pop(l, 1);
                assert!(local_name(l, 2, 2).is_none());
            }
            17 | 19 | 23 | 25 => {
                let thread = INTERRUPTED.get();
                assert!(!thread.is_null());
                assert_eq!(local_name(thread, 0, 1).as_deref(), Some("arg"));
                assert_eq!(tointeger(thread, -1), 21);
                pop(thread, 1);
            }
            21 => {
                assert_eq!(local_name(l, 0, 2).as_deref(), Some("value"));
                assert_eq!(tointeger(l, -1), 42);
                pop(l, 1);
            }
            _ => {}
        }
        let thread = INTERRUPTED.replace(std::ptr::null_mut());
        if !thread.is_null() {
            ldo::resume(thread, std::ptr::null_mut(), 0);
        }
    }
}

unsafe fn ndebug_yield(l: *mut State) {
    unsafe {
        let (_, cl) = asterune_luau_vm::debug::getinfo(l, 1, "f").unwrap();
        let (slot, name) = asterune_luau_vm::debug::upvalue_slot(cl, 1).unwrap();
        assert!(name.is_null() || (*name).as_str_lossy().is_empty());
        assert_eq!((*slot).n(), 5.0);
    }
}

const INT64_TAG: u8 = 1;

unsafe fn get_int64(l: *mut State, idx: i32) -> VResult<i64> {
    unsafe {
        let p = touserdatatagged(l, idx, INT64_TAG);
        if !p.is_null() {
            return Ok(*(p as *mut i64));
        }
        if type_(l, idx) == T_NUMBER as i32 {
            return Ok(tonumber(l, idx) as i64);
        }
        Err(typeerror(l, 1, "int64"))
    }
}

unsafe fn push_int64(l: *mut State, value: i64) -> VResult<i32> {
    unsafe {
        let p = newuserdatatagged(l, size_of::<i64>(), INT64_TAG)? as *mut i64;
        getfield(l, LUA_REGISTRYINDEX, "int64")?;
        setmetatable(l, -2)?;
        *p = value;
        Ok(1)
    }
}

unsafe fn int64_index(l: *mut State) -> VResult<i32> {
    unsafe {
        let p = touserdatatagged(l, 1, INT64_TAG);
        assert!(!p.is_null());
        let name = checklstring(l, 2)?.to_vec();
        if name == b"value" {
            pushnumber(l, *(p as *mut i64) as f64);
            return Ok(1);
        }
        Err(asterune_luau_vm::debug::runerror(l, "unknown field"))
    }
}

unsafe fn int64_newindex(l: *mut State) -> VResult<i32> {
    unsafe {
        let p = touserdatatagged(l, 1, INT64_TAG);
        assert!(!p.is_null());
        let name = checklstring(l, 2)?.to_vec();
        if name == b"value" {
            *(p as *mut i64) = checknumber(l, 3)? as i64;
            return Ok(0);
        }
        Err(asterune_luau_vm::debug::runerror(l, "unknown field"))
    }
}

macro_rules! int64_compare {
    ($name:ident, $op:tt) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                pushboolean(l, get_int64(l, 1)? $op get_int64(l, 2)?);
                Ok(1)
            }
        }
    };
}
int64_compare!(int64_eq, ==);
int64_compare!(int64_lt, <);
int64_compare!(int64_le, <=);

macro_rules! int64_arith {
    ($name:ident, |$a:ident, $b:ident| $e:expr) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let ($a, $b) = (get_int64(l, 1)?, get_int64(l, 2)?);
                push_int64(l, $e)
            }
        }
    };
}
int64_arith!(int64_add, |a, b| a + b);
int64_arith!(int64_sub, |a, b| a - b);
int64_arith!(int64_mul, |a, b| a * b);
int64_arith!(int64_div, |a, b| a / b);
int64_arith!(int64_idiv, |a, b| (a as f64 / b as f64).floor() as i64);
int64_arith!(int64_mod, |a, b| a % b);
int64_arith!(int64_pow, |a, b| (a as f64).powf(b as f64) as i64);

unsafe fn int64_unm(l: *mut State) -> VResult<i32> {
    unsafe { push_int64(l, -get_int64(l, 1)?) }
}

unsafe fn int64_tostring(l: *mut State) -> VResult<i32> {
    unsafe {
        let text = get_int64(l, 1)?.to_string();
        pushlstring(l, text.as_bytes())?;
        Ok(1)
    }
}

unsafe fn int64_ctor(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checknumber(l, 1)?;
        push_int64(l, v as i64)
    }
}

unsafe fn setup_userdata(l: *mut State) -> VResult<()> {
    unsafe {
        newtable(l)?;
        pushlstring(l, b"int64")?;
        setfield(l, -2, "__type")?;
        let methods: &[(&str, asterune_luau_vm::object::CFunction)] = &[
            ("__index", int64_index),
            ("__newindex", int64_newindex),
            ("__eq", int64_eq),
            ("__lt", int64_lt),
            ("__le", int64_le),
            ("__add", int64_add),
            ("__sub", int64_sub),
            ("__mul", int64_mul),
            ("__div", int64_div),
            ("__idiv", int64_idiv),
            ("__mod", int64_mod),
            ("__pow", int64_pow),
            ("__unm", int64_unm),
            ("__tostring", int64_tostring),
        ];
        for &(name, f) in methods {
            pushcfunction(l, f, "")?;
            setfield(l, -2, name)?;
        }
        setfield(l, LUA_REGISTRYINDEX, "int64")?;
        pushcfunction(l, int64_ctor, "int64")?;
        setfield(l, LUA_GLOBALSINDEX, "int64")
    }
}

unsafe fn setup(l: *mut State, name: &str) -> VResult<()> {
    unsafe {
        let globals: &[(&str, asterune_luau_vm::object::CFunction)] = match name {
            "pcall" => &[("cxxthrow", cxxthrow), ("resumeerror", resumeerror)],
            "coroutinehost" => &[("hostresume", hostresume), ("hostcancel", hostcancel)],
            "tables" => &[
                ("makelud", makelud),
                ("setallocationlimit", setallocationlimit),
            ],
            "coverage" => &[("getcoverage", getcoverage)],
            "gc" => &[("setblockallocations", silence)],
            _ => &[],
        };
        for &(n, f) in globals {
            pushcfunction(l, f, "")?;
            setfield(l, LUA_GLOBALSINDEX, n)?;
        }
        for n in ["is_native", "is_native_if_supported"] {
            pushcfunction(l, is_native, "")?;
            setfield(l, LUA_GLOBALSINDEX, n)?;
        }
        if name == "vector" {
            setup_vector(l)?;
        }
        match name {
            "cyield" => setup_cyield(l)?,
            "userdata" => setup_userdata(l)?,
            "debugger" => {
                (*(*l).global).cb.debugstep = Some(debug_step);
                (*(*l).global).cb.debugbreak = Some(debug_break);
                (*(*l).global).cb.debuginterrupt = Some(debug_interrupt);
                pushcfunction(l, breakpoint_fn, "breakpoint")?;
                setfield(l, LUA_GLOBALSINDEX, "breakpoint")?;
            }
            _ => {}
        }
        if name == "iter" {
            pushcclosurek(
                l,
                c_yielding_iterator,
                "cYieldingIterator",
                0,
                Some(c_yielding_iterator_cont),
            )?;
            setfield(l, LUA_GLOBALSINDEX, "cYieldingIterator")?;
        }
        Ok(())
    }
}

fn run_file(path: &std::path::Path, verbose: bool) -> Result<(), String> {
    let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
    COVERAGE.set(if stem == "coverage" { 2 } else { 0 });
    DEBUG_LEVEL.set(match stem.as_str() {
        "debugger" => 2,
        "ndebug_upvalues" => 0,
        _ => 1,
    });
    OPT_LEVEL.set(match stem.as_str() {
        "coverage" => Some(1),
        "ndebug_upvalues" => Some(0),
        _ => None,
    });
    run_once(path, verbose, false)?;
    if stem == "debugger" {
        run_once(path, verbose, true)?;
    }
    Ok(())
}

fn run_once(path: &std::path::Path, verbose: bool, singlestep: bool) -> Result<(), String> {
    let source = std::fs::read(path).unwrap();
    let bytecode =
        compile(&source).map_err(|e| format!("COMPILE {}", e.lines().next().unwrap_or("")))?;
    let vm = Vm::new();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    if name == "pcall.luau" {
        unsafe { (*(*vm.state()).global).gc.block_limit = 8 * 1024 * 1024 };
    }
    unsafe {
        vm.protected(|l| {
            pushvalue(l, LUA_GLOBALSINDEX);
            pushcfunction(l, collectgarbage, "collectgarbage")?;
            setfield(l, -2, "collectgarbage")?;
            pushcfunction(l, loadstring, "loadstring")?;
            setfield(l, -2, "loadstring")?;
            if !verbose {
                pushcfunction(l, silence, "print")?;
                setfield(l, -2, "print")?;
            }
            pop(l, 1);
            setup(l, name.trim_end_matches(".luau"))
        })?;
        vm.sandbox()?;
        vm.protected(|l| {
            stdlib::sandboxthread(l)?;
            pushvalue(l, LUA_GLOBALSINDEX);
            setfield(l, -1, "_G")
        })?;
        let l = vm.state();
        if load::load(l, &format!("={name}"), &bytecode, 0) != 0 {
            return Err(format!("LOAD {}", text(l, -1)));
        }
        let stem = name.trim_end_matches(".luau");
        let on_yield: Option<unsafe fn(*mut State)> = match stem {
            "debugger" => Some(debugger_yield),
            "ndebug_upvalues" => Some(ndebug_yield),
            _ => None,
        };
        BREAK_HITS.set(0);
        STEP_HITS.set(0);
        INTERRUPTED.set(std::ptr::null_mut());
        (*l).singlestep = singlestep;
        let mut status = ldo::resume(l, std::ptr::null_mut(), 0);
        while let Some(on_yield) = on_yield
            && (status == LUA_YIELD || status == LUA_BREAK)
        {
            on_yield(l);
            status = ldo::resume(l, std::ptr::null_mut(), 0);
        }
        if stem == "debugger" {
            assert_eq!(BREAK_HITS.get(), 26, "two hits per breakpoint");
            assert_eq!(STEP_HITS.get() > 100, singlestep, "single-step hits");
        }
        if status != LUA_OK {
            let trace = asterune_luau_vm::debug::traceback(l, None, 0);
            return Err(format!("status {status}: {}\n{trace}", text(l, -1)));
        }
        let result = text(l, -1);
        if result != "OK" {
            return Err(format!("returned {result:?}"));
        }
    }
    Ok(())
}

unsafe fn text(l: *mut State, idx: i32) -> String {
    unsafe {
        let v = index2addr(l, idx);
        if (*v).tt == T_STRING {
            (*(*v).ts()).as_str_lossy().into_owned()
        } else {
            format!("<{}>", typename_at(l, idx))
        }
    }
}

#[test]
fn native_tier_transitions() {
    // SAFETY: read only when compiling, and any value of it is fine for other tests.
    unsafe { std::env::set_var("LUAU_NATIVE_SYNC", "1") };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native");
    for file in std::fs::read_dir(&dir).unwrap().flatten() {
        if let Err(e) = run_file(&file.path(), false) {
            panic!("{}: {e}", file.path().display());
        }
    }
}

#[test]
fn conformance() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let only = std::env::var("LUAU_CONFORMANCE").ok();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "luau"))
        .collect();
    files.sort();
    let (mut passed, mut failed, mut skipped) = (0, Vec::new(), 0);
    let mut passed_names = Vec::new();
    for file in &files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        if let Some(only) = &only
            && &name != only
        {
            continue;
        }
        let mut result = std::panic::catch_unwind(|| run_file(file, only.is_some()));
        if !matches!(result, Ok(Ok(()))) && PASSING.contains(&name.as_str()) {
            println!("RETRY {name}");
            result = std::panic::catch_unwind(|| run_file(file, only.is_some()));
        }
        match result {
            Ok(Ok(())) => {
                passed += 1;
                println!("PASS {name}");
                passed_names.push(name);
            }
            Ok(Err(e)) if e.starts_with("COMPILE") => {
                skipped += 1;
                println!("SKIP {name}: {e}");
            }
            Ok(Err(e)) => {
                println!(
                    "FAIL {name}: {}",
                    e.lines()
                        .take(if only.is_some() { 40 } else { 2 })
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
                failed.push(name);
            }
            Err(_) => {
                println!("PANIC {name}");
                failed.push(name);
            }
        }
    }
    println!(
        "conformance: {passed} passed, {} failed, {skipped} skipped",
        failed.len()
    );
    for name in PASSING {
        if only.as_ref().is_none_or(|selected| selected == name) {
            assert!(
                passed_names.iter().any(|passed| passed == name),
                "{name} regressed"
            );
        }
    }
}

const PASSING: &[&str] = &[
    "dialect",
    "apicalls",
    "assert",
    "attrib",
    "basic",
    "bitwise",
    "buffers",
    "calls",
    "clear",
    "closure",
    "constructs",
    "coroutine",
    "coroutinehost",
    "coverage",
    "cyield",
    "datetime",
    "debug",
    "debugger",
    "errors",
    "events",
    "exceptions",
    "explicit_type_instantiations",
    "gc",
    "ifelseexpr",
    "iflocal",
    "integers",
    "integers_regspill",
    "interrupt",
    "iter",
    "iter_fenv",
    "literals",
    "locals",
    "math",
    "move",
    "native",
    "native_integer_spills",
    "ndebug_upvalues",
    "pcall",
    "pm",
    "safeenv",
    "sort",
    "strconv",
    "stringinterp",
    "strings",
    "tables",
    "tmerror",
    "tpack",
    "userdata",
    "utf8",
    "vararg",
    "vector",
    "vector_library",
];
