use asterune_luau::{
    Error, Function, Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value,
    Variadic, VmState,
};

struct Counter {
    n: i32,
}

impl UserData for Counter {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("n", |_, this| Ok(this.n));
        f.add_field_method_set("n", |_, this, v: i32| {
            this.n = v;
            Ok(())
        });
    }
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("read", |_, this, ()| Ok(this.n));
        m.add_method_mut("bump", |_, this, by: Option<i32>| {
            this.n += by.unwrap_or(1);
            Ok(this.n)
        });
        m.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Counter({})", this.n))
        });
        m.add_meta_function(
            MetaMethod::Add,
            |_, (a, b): (asterune_luau::UserDataRef<Counter>, i32)| Ok(a.n + b),
        );
    }
}

#[test]
fn values_tables_functions() {
    let lua = Lua::new();
    let globals = lua.globals();
    globals.set("x", 5).unwrap();
    assert_eq!(globals.get::<i32>("x").unwrap(), 5);
    let t: Table = lua.load("return {1, 2, 3, a = 'b'}").eval().unwrap();
    assert_eq!(t.raw_len(), 3);
    assert_eq!(t.get::<String>("a").unwrap(), "b");
    let sum: f64 = t.clone().sequence_values::<f64>().map(|v| v.unwrap()).sum();
    assert_eq!(sum, 6.0);
    let mut pairs = 0;
    for pair in t.pairs::<Value, Value>() {
        pair.unwrap();
        pairs += 1;
    }
    assert_eq!(pairs, 4);
    let f = lua
        .create_function(|_, (a, b): (i32, Variadic<i32>)| Ok(a + b.iter().sum::<i32>()))
        .unwrap();
    assert_eq!(f.call::<i32>((1, 2, 3)).unwrap(), 6);
    globals.set("f", f).unwrap();
    assert_eq!(lua.load("return f(4, 5)").eval::<i32>().unwrap(), 9);
    let g: Function = lua
        .load("return function(...) return select('#', ...), ... end")
        .eval()
        .unwrap();
    let (n, a, b): (i32, String, bool) = g.call(("s", true)).unwrap();
    assert_eq!((n, a.as_str(), b), (2, "s", true));
}

#[test]
fn userdata() {
    let lua = Lua::new();
    lua.globals().set("c", Counter { n: 1 }).unwrap();
    let r: (i32, i32, String, i32) = lua
        .load("c.n = 10; local a = c:bump(); return a, c.n, tostring(c), c + 2")
        .eval::<(i32, i32, String, i32)>()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r, (11, 11, "Counter(11)".to_owned(), 13));
    let c: asterune_luau::AnyUserData = lua.globals().get("c").unwrap();
    assert!(c.is::<Counter>());
    assert_eq!(c.borrow::<Counter>().unwrap().n, 11);
    assert!(lua
        .load("return c.missing")
        .eval::<Value>()
        .unwrap()
        .is_nil());
}

#[test]
fn methods_reject_invalid_receivers() {
    struct Other;
    impl UserData for Other {}

    let lua = Lua::new();
    let c = lua.create_userdata(Counter { n: 7 }).unwrap();
    lua.globals().set("c", c.clone()).unwrap();
    lua.globals().set("other", Other).unwrap();
    lua.load(
        r#"
        local read, bump = c.read, c.bump
        assert(read(c) == 7)
        assert(not pcall(read, other))
        assert(not pcall(bump, other, 3))
        assert(not pcall(read, 1))
        assert(not pcall(bump))
        assert(read(c) == 7)
        "#,
    )
    .exec()
    .unwrap();
    let guard = c.borrow_mut::<Counter>().unwrap();
    assert!(lua.load("return c:read()").eval::<i32>().is_err());
    assert!(lua.load("return c:bump(3)").eval::<i32>().is_err());
    drop(guard);
    assert_eq!(lua.load("return c:bump(3)").eval::<i32>().unwrap(), 10);
}

#[test]
fn errors() {
    let lua = Lua::new();
    let f = lua
        .create_function(|_, ()| -> asterune_luau::Result<()> { Err(Error::runtime("boom")) })
        .unwrap();
    lua.globals().set("f", f).unwrap();
    let e = lua.load("f()").exec().unwrap_err().to_string();
    assert!(e.contains("boom"), "{e}");
    let ok: (bool, String) = lua
        .load("local ok, e = pcall(f); return ok, tostring(e)")
        .eval()
        .unwrap();
    assert!(!ok.0 && ok.1.contains("boom"), "{}", ok.1);
    let e = lua.load("error('x')").exec().unwrap_err();
    match &e {
        Error::RuntimeError(m) => assert!(m.contains("x") && m.contains("stack traceback"), "{m}"),
        other => panic!("{other:?}"),
    }
    let e = lua.load("this is not lua").exec().unwrap_err();
    assert!(matches!(e, Error::SyntaxError { .. }), "{e:?}");
}

#[test]
fn panics_propagate() {
    let lua = Lua::new();
    let f = lua
        .create_function(|_, ()| -> asterune_luau::Result<()> { panic!("rust panic") })
        .unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.call::<()>(())));
    assert!(r.is_err());
    assert_eq!(lua.load("return 1 + 1").eval::<i32>().unwrap(), 2);
}

#[test]
fn threads_and_interrupt() {
    let lua = Lua::new();
    let co = lua.load("return coroutine.create(function(a) local b = coroutine.yield(a + 1); return b * 2 end)").eval::<asterune_luau::Thread>().unwrap();
    assert_eq!(co.resume::<i32>(1).unwrap(), 2);
    assert_eq!(co.resume::<i32>(10).unwrap(), 20);
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let m = n.clone();
    lua.set_interrupt(move |_| {
        if m.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 1000 {
            return Err(Error::runtime("too long"));
        }
        Ok(VmState::Continue)
    });
    let e = lua
        .load("while true do end")
        .exec()
        .unwrap_err()
        .to_string();
    assert!(e.contains("too long"), "{e}");
    lua.remove_interrupt();
}

#[test]
fn numeric_loop_interrupts_with_unaligned_starts() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let lua = Lua::new();
    for step in [2, -2, 3, -3, 6, -6, 1024, -1024] {
        let source = format!(
            "return function() local s = 0 for i = 1, {}, {step} do s += i end return s end",
            1 + 20000 * step,
        );
        let f: asterune_luau::Function = lua.load(&source).eval().unwrap();
        for _ in 0..3 {
            let _: f64 = f.call(()).unwrap();
        }
        let checks = Arc::new(AtomicUsize::new(0));
        let observed = checks.clone();
        lua.set_interrupt(move |_| {
            observed.fetch_add(1, Ordering::Relaxed);
            Ok(VmState::Continue)
        });
        let _: f64 = f.call(()).unwrap();
        lua.remove_interrupt();
        assert!(
            checks.load(Ordering::Relaxed) > 10,
            "step {step} missed loop interrupt checks"
        );
    }
}

#[test]
fn native_loop_resumes_after_safepoint_interrupts() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    std::env::set_var("LUAU_NATIVE_SYNC", "1");
    let lua = Lua::new();
    for body in [
        "local n = 0 while n < 20000 do n += 1 end return n",
        "local n = 0 for i = 1, 20000 do n += 1 end return n",
        "local n = 0 for _, v in table.create(20000, 1) do n += v end return n",
        "local n = 0 for _, v in ipairs(table.create(20000, 1)) do n += v end return n",
    ] {
        let f: asterune_luau::Function = lua
            .load(format!("return function() {body} end"))
            .eval()
            .unwrap();
        for _ in 0..3 {
            let _: i64 = f.call(()).unwrap();
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        lua.set_interrupt(move |_| {
            if observed.fetch_add(1, Ordering::Relaxed) > 1_000_000 {
                return Err(Error::runtime("stuck at a safepoint"));
            }
            Ok(VmState::Continue)
        });
        let result = f.call::<i64>(());
        lua.remove_interrupt();
        assert_eq!(result.unwrap(), 20000, "{body}");
        let calls = calls.load(Ordering::Relaxed);
        assert!((10..=20_016).contains(&calls), "{body}: {calls} interrupts");
    }
}

#[test]
fn host_retains_reference_per_large_table_row() {
    let lua = Lua::new();
    let rows: Vec<Table> = lua
        .load("local rows = {} for i = 1, 100000 do rows[i] = { i } end return rows")
        .eval()
        .unwrap();
    lua.gc_collect().unwrap();
    assert_eq!(rows.len(), 100_000);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.get::<usize>(1).unwrap(), index + 1);
    }
    drop(rows);
    assert_eq!(lua.load("return #{ 1, 2 }").eval::<usize>().unwrap(), 2);
}

#[test]
fn registry_app_data_memory() {
    let lua = Lua::new();
    let k = lua.create_registry_value("hello").unwrap();
    assert_eq!(lua.registry_value::<String>(&k).unwrap(), "hello");
    lua.remove_registry_value(k).unwrap();
    lua.set_app_data(7u32);
    assert_eq!(*lua.app_data_ref::<u32>().unwrap(), 7);
    let used = lua.used_memory();
    assert!(used > 0);
    lua.set_memory_limit(used + 64 * 1024).unwrap();
    let e = lua
        .load("local t = {} for i = 1, 1e7 do t[i] = tostring(i) end")
        .exec()
        .unwrap_err();
    assert!(matches!(e, Error::MemoryError(_)), "{e:?}");
    lua.set_memory_limit(0).unwrap();
    lua.gc_collect().unwrap();
    lua.sandbox(true).unwrap();
    assert!(lua.load("string.x = 1").exec().is_err());
}

#[test]
fn dead_thread_keeps_frames() {
    use asterune_luau::ffi;
    let lua = Lua::new();
    let f: Function = lua
        .load("local reason = 'boom'\nlocal function fail()\n\terror(reason)\nend\nreturn function() fail() end")
        .eval()
        .unwrap();
    let co = lua.create_thread(f).unwrap();
    assert!(co.resume::<()>(()).is_err());
    let state = co.to_pointer() as *mut ffi::lua_State;
    unsafe {
        assert_eq!(ffi::lua_status(state), ffi::LUA_ERRRUN);
        assert_ne!(ffi::lua_checkstack(state, 64), 0);
        let depth = ffi::lua_stackdepth(state);
        assert!(depth >= 2, "depth {depth}");
        let mut names = Vec::new();
        for level in 0..depth {
            let mut ar: ffi::lua_Debug = std::mem::zeroed();
            assert_ne!(ffi::lua_getinfo(state, level, c"sln".as_ptr(), &mut ar), 0);
            names.push((
                if ar.name.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(ar.name)
                        .to_string_lossy()
                        .into_owned()
                },
                ar.currentline,
            ));
        }
        assert!(
            names.iter().any(|(n, line)| n == "fail" && *line == 3),
            "{names:?}"
        );
    }
}

#[test]
fn protected_host_operations_keep_errors() {
    let lua = Lua::new();

    let t: Table = lua
        .load(
            "return setmetatable({}, {
                __newindex = function(_, k) error('no ' .. k) end,
                __index = function(_, k) error('none ' .. k) end,
            })",
        )
        .eval()
        .unwrap();
    let message = t.set("a", 1).unwrap_err().to_string();
    assert!(message.contains("no a"), "{message}");
    assert!(message.contains("stack traceback"), "{message}");
    let message = t.get::<Value>("b").unwrap_err().to_string();
    assert!(message.contains("none b"), "{message}");
    let plain = lua.create_table().unwrap();
    for i in 1..=100 {
        plain.set(i, format!("v{i}")).unwrap();
        assert!(t.set("x", i).is_err());
    }
    assert_eq!(plain.get::<String>(100).unwrap(), "v100");
    assert_eq!(plain.raw_len(), 100);

    let raw = lua.create_table().unwrap();
    raw.raw_set("k", 1).unwrap();
    raw.raw_set(1.5, "x").unwrap();
    let nil_key = raw.raw_set(Value::Nil, 1).unwrap_err().to_string();
    assert!(nil_key.contains("table index is nil"), "{nil_key}");
    let nan_key = raw.raw_set(f64::NAN, 1).unwrap_err().to_string();
    assert!(nan_key.contains("table index is NaN"), "{nan_key}");
    assert_eq!(raw.raw_get::<i32>("k").unwrap(), 1);
    assert_eq!(raw.raw_get::<String>(1.5).unwrap(), "x");

    let metatable = lua.create_table().unwrap();
    raw.try_set_metatable(Some(metatable.clone())).unwrap();
    let other_lua = Lua::new();
    assert!(raw
        .try_set_metatable(Some(other_lua.create_table().unwrap()))
        .is_err());
    raw.set_readonly(true);
    assert!(raw
        .try_set_metatable(None)
        .unwrap_err()
        .to_string()
        .contains("readonly"));
    assert_eq!(raw.metatable().as_ref(), Some(&metatable));
    raw.set_readonly(false);
    raw.try_set_metatable(None).unwrap();
    assert!(raw.metatable().is_none());

    let set = lua
        .create_function(|_, (t, k): (Table, String)| t.set(k, true))
        .unwrap();
    lua.globals().set("hostset", set).unwrap();
    lua.globals().set("t", t).unwrap();
    let (ok, message): (bool, String) = lua
        .load("local ok, e = pcall(hostset, t, 'deep'); return ok, tostring(e)")
        .eval()
        .unwrap();
    assert!(!ok);
    assert!(message.contains("no deep"), "{message}");

    let names = lua
        .create_function(|_, n: usize| Ok("x".repeat(n)))
        .unwrap();
    lua.globals().set("names", names).unwrap();
    lua.gc_collect().unwrap();
    let used = lua.used_memory();
    lua.set_memory_limit(used + 64 * 1024).unwrap();
    let big = lua.load("return names(1000000)").eval::<String>();
    match &big {
        Err(Error::CallbackError { cause, .. }) => {
            assert!(matches!(**cause, Error::MemoryError(_)), "{big:?}")
        }
        _ => panic!("{big:?}"),
    }
    let s = lua.create_string(vec![b'y'; 1_000_000]);
    assert!(matches!(s, Err(Error::MemoryError(_))), "{s:?}");
    let table = lua.create_table_with_capacity(1_000_000, 0);
    assert!(matches!(table, Err(Error::MemoryError(_))), "{table:?}");
    lua.set_memory_limit(0).unwrap();
    assert_eq!(lua.load("return #names(10)").eval::<usize>().unwrap(), 10);
    assert_eq!(lua.create_string("ok").unwrap(), "ok");
}

struct Reentering(i32);

impl asterune_luau::FromLua for Reentering {
    fn from_lua(value: Value, lua: &Lua) -> asterune_luau::Result<Self> {
        match value {
            Value::String(_) => Ok(Self(lua.globals().get::<Function>("f")?.call(1)?)),
            Value::Integer(n) => Ok(Self(n)),
            Value::Number(n) => Ok(Self(n as i32)),
            other => Err(Error::runtime(format!("not a number: {other:?}"))),
        }
    }
}

#[test]
fn mut_callback_borrows_after_argument_conversion() {
    let lua = Lua::new();
    let mut calls = 0;
    let f = lua
        .create_function_mut(move |_, Reentering(n): Reentering| {
            calls += 1;
            Ok(n * 10 + calls)
        })
        .unwrap();
    lua.globals().set("f", f.clone()).unwrap();
    assert_eq!(f.call::<i32>("again").unwrap(), 112);
    let e = f.call::<i32>(true).unwrap_err().to_string();
    assert!(e.contains("not a number"), "{e}");
    let g = lua
        .create_function_mut(|lua, ()| lua.globals().get::<Function>("g")?.call::<()>(()))
        .unwrap();
    lua.globals().set("g", g.clone()).unwrap();
    let e = g.call::<()>(()).unwrap_err().to_string();
    assert!(e.contains("mutable callback called recursively"), "{e}");
}

#[test]
fn shallow_copy_is_writable_and_detached() {
    let lua = Lua::new();
    let source: Table = lua
        .load("return setmetatable({ 7, inner = {} }, { __index = { inherited = true } })")
        .eval()
        .unwrap();
    source.set_readonly(true);
    let copy = source.shallow_copy().unwrap();
    copy.set("added", 1).unwrap();
    assert_eq!(copy.get::<i32>(1).unwrap(), 7);
    assert_eq!(
        copy.get::<Table>("inner").unwrap(),
        source.get::<Table>("inner").unwrap(),
        "its values are the same ones"
    );
    assert!(copy.get::<Value>("inherited").unwrap().is_nil());
    assert!(source.get::<Value>("added").unwrap().is_nil());
}

#[test]
fn chunk_loads_bytecode_only_in_binary_mode() {
    use asterune_luau::{ChunkMode, Compiler};
    let lua = Lua::new();
    let bytecode = Compiler::new().compile("return 7").unwrap();
    let error = lua.load(&bytecode[..]).into_function().unwrap_err();
    assert!(error.to_string().contains("binary chunk"), "{error}");
    let chunk = lua.load(&bytecode[..]).set_mode(ChunkMode::Binary);
    assert_eq!(chunk.eval::<i32>().unwrap(), 7);
}
