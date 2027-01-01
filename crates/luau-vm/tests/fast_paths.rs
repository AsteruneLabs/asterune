use super::common;
use common::*;

#[track_caller]
fn check(source: &str, expected: &str) {
    for opt in [0, 1, 2] {
        for sandbox in [false, true] {
            let got = run_with(source, opt, sandbox).unwrap_or_else(|e| format!("ERROR: {e}"));
            assert_eq!(got, expected, "opt {opt} sandbox {sandbox}\n{source}");
        }
    }
}

#[test]
fn table_find_matches_by_equality() {
    check(
        r#"
        local function run_find(t, v, init)
            local r
            for i = 1, 800 do
                r = table.find(t, v, init)
            end
            return r
        end

        local nums = { 10, 0, 20, 0/0, 30, 0 }
        assert(run_find(nums, -0.0) == 2)
        assert(run_find(nums, 0.0, 3) == 6)
        assert(run_find(nums, 0/0) == nil)
        assert(run_find(nums, 30, 5) == 5)
        assert(run_find(nums, 30, 6) == nil)

        local strs = { "alpha", "beta", "gamma", "beta" }
        assert(run_find(strs, "beta") == 2)
        assert(run_find(strs, "beta", 3) == 4)
        assert(run_find(strs, "delta") == nil)

        local bools = { false, true, false }
        assert(run_find(bools, true) == 2)
        assert(run_find(bools, false, 2) == 3)

        local mt = { __eq = function(a, b) return a.k == b.k end }
        local a = setmetatable({ k = 7 }, mt)
        local b = setmetatable({ k = 7 }, mt)
        local c = setmetatable({ k = 9 }, mt)
        local objs = { c, a }
        assert(run_find(objs, b) == 2)
        assert(run_find(objs, { k = 7 }) == nil)

        print("ok")
        "#,
        "ok\n",
    );
}

#[test]
fn table_concat_joins_strings_and_numbers() {
    check(
        r#"
        for count = 1, 40 do
            local t = {}
            local expected = ""
            for i = 1, count do
                local s = string.rep("x", 9) .. tostring(i)
                t[i] = s
                if i > 1 then
                    expected = expected .. "::"
                end
                expected = expected .. s
            end
            local got = table.concat(t, "::")
            assert(got == expected, "mismatch at count " .. count)
        end

        local edge = { string.rep("a", 254), "bb", "cc" }
        assert(table.concat(edge, "||") == string.rep("a", 254) .. "||bb||cc")

        local mixed = { 0, -0.0, 42, 255, 256, 1.5, "z" }
        assert(table.concat(mixed, ",") == "0,-0,42,255,256,1.5,z")

        print("ok")
        "#,
        "ok\n",
    );
}

#[test]
fn format_rounds_fixed_floats() {
    check(
        r#"
        assert(string.format("%f", 0) == "0.000000")
        assert(string.format("%f", -0.0) == "-0.000000")
        assert(string.format("%.0f", 0.5) == "0")
        assert(string.format("%.0f", 1.5) == "2")
        assert(string.format("%.0f", 2.5) == "2")
        assert(string.format("%.0f", 3.5) == "4")
        assert(string.format("%.1f", 0.25) == "0.2")
        assert(string.format("%.1f", 0.75) == "0.8")
        assert(string.format("%.2f", -1234.567) == "-1234.57")
        assert(string.format("%.9f", 1.25) == "1.250000000")
        assert(string.format("%.2f", 99.999) == "100.00")
        assert(string.format("%+8.2f", 3.5) == "   +3.50")
        assert(string.format("%.2f", 1e16) == "10000000000000000.00")
        assert(string.format("%f", 1/0) == "inf")
        assert(string.format("%f", -1/0) == "-inf")
        assert(string.format("%f", 0/0):find("nan") ~= nil)
        print("ok")
        "#,
        "ok\n",
    );
}

#[test]
fn concat_joins_numbers_strings_and_metamethods() {
    check(
        r#"
        local function make_keys(n)
            local last = ""
            for i = 0, n do
                last = "k_" .. i
            end
            return last
        end

        assert(make_keys(500) == "k_500")
        assert(("v:" .. -0.0) == "v:-0")
        assert(("v:" .. -42) == "v:-42")
        assert(("v:" .. 3.25) == "v:3.25")
        assert(("" .. "abc") == "abc")
        assert(("abc" .. "") == "abc")

        local big = string.rep("q", 200)
        assert((big .. 7) == big .. "7")

        local mt = { __concat = function(a, b) return tostring(a.v or a) .. "+" .. tostring(b.v or b) end }
        local box = setmetatable({ v = 99 }, mt)
        assert(("x" .. box) == "x+99")
        assert((box .. "y") == "99+y")

        print("ok")
        "#,
        "ok\n",
    );
}

#[test]
fn grown_and_frozen_tables_survive_gc() {
    check(
        r#"
        local kept = {}
        for i = 1, 2000 do
            local t = { a = i, b = i + 1 }
            if i % 3 == 0 then
                -- Force hash growth past inline storage.
                for k = 1, 16 do
                    t["k" .. k] = i + k
                end
            elseif i % 3 == 1 then
                -- Force array growth past inline storage.
                for k = 1, 20 do
                    t[k] = i * k
                end
            end
            if i % 5 == 0 then
                table.freeze(t)
                assert(table.isfrozen(t))
                assert(not pcall(function() t.a = 0 end))
            end
            if i % 4 == 0 then
                kept[#kept + 1] = t
            end
            if i % 400 == 0 then
                collectgarbage("collect")
            end
        end
        collectgarbage("collect")
        assert(#kept == 500)
        for idx, t in ipairs(kept) do
            local i = idx * 4
            assert(t.a == i and t.b == i + 1)
            if i % 3 == 0 then
                assert(t.k16 == i + 16)
            elseif i % 3 == 1 then
                assert(t[20] == i * 20)
            end
        end
        print("ok")
        "#,
        "ok\n",
    );
}

#[test]
fn compiled_table_loops_interrupt_once_per_stride() {
    use asterune_luau_vm::{api, ldo, load, native, state::State};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C-unwind" fn count(_: *mut State, _: i32) {
        INTERRUPTS.fetch_add(1, Ordering::Relaxed);
    }

    const STRIDE: usize = 1000;
    const ITERATIONS: usize = 2 * 100_000;
    let bytecode = compile(
        "local list = table.create(100000, 1)
         function loops()
             for _ in ipairs(list) do end
             for _ in pairs(list) do end
         end",
        1,
    );
    let vm = asterune_luau_vm::Vm::new();
    unsafe {
        vm.sandbox().unwrap();
        vm.protected(|l| asterune_luau_vm::stdlib::sandboxthread(l))
            .unwrap();
        let l = vm.state();
        assert_eq!(load::load(l, "=test", &bytecode, 0), 0);
        assert_eq!(ldo::resume(l, std::ptr::null_mut(), 0), 0);
        let loops = || {
            vm.protected(|l| {
                api::getfield(l, api::LUA_GLOBALSINDEX, "loops")?;
                api::call(l, 0, 0)
            })
            .unwrap()
        };
        loops();
        while !native::idle(l) {
            std::thread::yield_now();
        }
        let global = (*l).global;
        (*global).cb.interrupt = Some(count);
        (*global).interrupt_stride = STRIDE as i32;
        (*global).interrupt_countdown = 0;
        loops();
    }
    let interrupts = INTERRUPTS.load(Ordering::Relaxed);
    let expected = ITERATIONS / STRIDE;
    assert!(
        (expected / 2..=expected * 3 / 2).contains(&interrupts),
        "{interrupts} interrupts, not about {expected}"
    );
}
