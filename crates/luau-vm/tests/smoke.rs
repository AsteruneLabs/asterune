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
fn arithmetic_and_print() {
    check(
        "print(1 + 2, 10 / 4, 7 // 2, 7 % 3, 2 ^ 10, -3)",
        "3\t2.5\t3\t1\t1024\t-3\n",
    );
    check(
        "print(0.1, 1e21, 1/0, -1/0, 100, 2^53)",
        "0.1\t1e+21\tinf\t-inf\t100\t9007199254740992\n",
    );
}

#[test]
fn native_random_preserves_sequence_and_fallbacks() {
    check(
        r#"
        local saved = {math.random}
        local function reference(mode, lo, hi)
            if mode == 0 then return saved[1]() end
            if mode == 1 then return saved[1](hi) end
            return saved[1](lo, hi)
        end
        local function direct(mode, lo, hi)
            if mode == 0 then return math.random() end
            if mode == 1 then return math.random(hi) end
            return math.random(lo, hi)
        end
        for _, bounds in {{1, 100}, {-2147483648, 2147483646},
                          {-23, 17}, {1, 2147483647}, {1.5, 19.75}} do
            for mode = 0, 2 do
                local expected = {}
                math.randomseed(8675309)
                for i = 1, 1200 do expected[i] = reference(mode, bounds[1], bounds[2]) end
                math.randomseed(8675309)
                for i = 1, 1200 do
                    assert(direct(mode, bounds[1], bounds[2]) == expected[i])
                end
            end
        end
        -- Invalid intervals and a numeric-string fallback must not consume extra draws.
        math.randomseed(42)
        local expected = reference(1, 1, 100)
        math.randomseed(42)
        assert(not pcall(function() return math.random(0) end))
        assert(not pcall(function() return math.random(4, 3) end))
        assert(not pcall(function() return math.random(-2147483648, 2147483647) end))
        assert(math.random('100') == expected)
        local a, b = math.random()
        assert(type(a) == 'number' and b == nil)
        print('ok')
    "#,
        "ok\n",
    );
}

#[test]
fn native_paired_trig_matches_individual_calls() {
    check(
        r#"
        local separate = {math.sin, math.cos}
        local function pair(x)
            local s = math.sin(x)
            local c = math.cos(x)
            return s, c
        end
        local function reversed(x)
            local c = math.cos(x)
            local s = math.sin(x)
            return s, c
        end
        local function changed(x)
            local s = math.sin(x)
            x += 1
            local c = math.cos(x)
            return s, c
        end
        local function same(x, y)
            if x ~= x then return y ~= y end
            return x == y and (x ~= 0 or 1 / x == 1 / y)
        end
        local inputs = {0, -1 / math.huge, 1e-300, -1e-300, 1e300, -1e300,
                        math.huge, -math.huge, 0/0, math.pi, -math.pi}
        for i = 1, 2000 do table.insert(inputs, i * 1.23456789) end
        for _, x in inputs do
            local expectedS, expectedC = separate[1](x), separate[2](x)
            local s, c = pair(x)
            assert(same(s, expectedS) and same(c, expectedC))
            s, c = reversed(x)
            assert(same(s, expectedS) and same(c, expectedC))
            s, c = changed(x)
            assert(same(s, expectedS) and same(c, separate[2](x + 1)))
        end
        print('ok')
    "#,
        "ok\n",
    );
}

#[test]
fn specialized_key_metamethod_chains() {
    check(
        r#"
        local reads = setmetatable({}, {__index = function(_, k) return k end})
        local writes = {}
        local target = setmetatable({}, {__newindex = function(_, k, v) writes[k] = v end})
        local head = setmetatable({}, {__index = reads, __newindex = target})
        for i = 1, 3000 do
            assert(head[1] == 1 and head.field == 'field')
            head[1] = i
            head.field = i + 1
            assert(writes[1] == i and writes.field == i + 1)
        end
        -- A table-valued cycle must terminate for specialized keys as well.
        local a, b = {}, {}
        setmetatable(a, {__index = b, __newindex = b})
        setmetatable(b, {__index = a, __newindex = a})
        for i = 1, 100 do
            assert(not pcall(function() return a.field end))
            assert(not pcall(function() a.field = i end))
            assert(not pcall(function() return a[1] end))
            assert(not pcall(function() a[1] = i end))
        end
        local frozen = table.freeze({1, field = 2})
        local proxy = setmetatable({}, {__index = frozen, __newindex = frozen})
        assert(proxy[1] == 1 and proxy.field == 2)
        assert(not pcall(function() proxy[1] = 3 end))
        assert(not pcall(function() proxy.field = 3 end))
        print('ok')
    "#,
        "ok\n",
    );
}

#[test]
fn short_strings_and_fixed_arity_char() {
    check(
        r#"
        local saved = {string.char}
        for i = 1, 1500 do
            local a, b, c = i % 256, (i + 7) % 256, (i + 13) % 256
            assert(string.char() == saved[1]())
            assert(string.char(a) == saved[1](a))
            assert(string.char(a, b) == saved[1](a, b))
            assert(string.char(a, b, c) == saved[1](a, b, c))
            assert(string.char(a, b, c, 0) == saved[1](a, b, c, 0))
            assert(string.char(a, b, c, 0, 255) == saved[1](a, b, c, 0, 255))
            assert(string.char(a, b, c, 0, 255, a) == saved[1](a, b, c, 0, 255, a))
            assert(string.char(a, b, c, 0, 255, a, b) == saved[1](a, b, c, 0, 255, a, b))
            assert(string.char(a, b, c, 0, 255, a, b, c) == saved[1](a, b, c, 0, 255, a, b, c))
        end
        for _, n in {0/0, math.huge, -math.huge, -1, 256, 65.75, '65'} do
            local ok, result = pcall(function() return string.char(1, n, 2) end)
            local expectedOK, expected = pcall(function() return saved[1](1, n, 2) end)
            assert(ok == expectedOK and (not ok or result == expected))
        end
        for n = 0, 70 do
            local prefix = string.rep('x', n)
            assert(prefix .. '\0' .. 123 == string.format('%s\000123', prefix))
        end
        local a, b = string.char(65, 66, 67)
        assert(a == 'ABC' and b == nil)
        local function make(x) return string.char(x) end
        for i = 1, 500 do assert(make(65) == 'A') end
        setfenv(make, {string = {char = function(x) return x end}})
        local object = {}
        for i = 1, 500 do assert(make(object) == object) end
        print('ok')
    "#,
        "ok\n",
    );
}

#[test]
fn large_table_moves_preserve_overlap_and_readonly_checks() {
    check(
        r#"
        local n = 65539
        local t = table.create(n * 2)
        for i = 1, n do t[i] = vector.create(i, i + 1, i + 2) end
        assert(table.move(t, 1, n, n + 1) == t)
        for i = 1, n do assert(t[n + i] == vector.create(i, i + 1, i + 2)) end
        table.move(t, 1, n - 1, 2)
        for i = 2, n do assert(t[i] == vector.create(i - 1, i, i + 1)) end
        table.move(t, 2, n, 1)
        for i = 1, n - 1 do assert(t[i] == vector.create(i, i + 1, i + 2)) end
        local frozen = table.freeze(table.create(n))
        assert(not pcall(table.move, t, 1, n, 1, frozen))
        print('ok')
    "#,
        "ok\n",
    );
}

#[test]
fn locals_loops_closures() {
    check(
        "local s = 0 for i = 1, 10 do s += i end print(s)
         local function counter() local n = 0 return function() n += 1 return n end end
         local c = counter() c() c() print(c())
         local t = {} for i = 1, 5 do t[i] = function() return i end end print(t[3]())",
        "55\n3\n3\n",
    );
}

#[test]
fn tables_and_iteration() {
    check(
        "local t = {10, 20, 30, x = 1} print(#t)
         local sum = 0 for i, v in ipairs(t) do sum += v end print(sum)
         local keys = 0 for k, v in pairs(t) do keys += 1 end print(keys)
         local s = 0 for _, v in t do s += 1 end print(s)
         table.insert(t, 40) print(#t, t[4])
         print(table.concat({1, 2, 3}, ','))
         local u = {5, 3, 8, 1} table.sort(u) print(table.concat(u, ' '))",
        "3\n60\n4\n4\n4\t40\n1,2,3\n1 3 5 8\n",
    );
}

#[test]
fn strings() {
    check(
        "print(('hello'):upper(), #'abc', ('x'):rep(3), string.format('%d %5.2f %s %x', 42, 3.14159, 'hi', 255))
         print(string.find('hello world', 'wor'), string.match('key=val', '(%w+)=(%w+)'))
         print((string.gsub('hello', 'l', 'L')))
         local parts = string.split('a,b,c', ',') print(#parts, parts[2])
         print(`interp {1 + 1} done`)",
        "HELLO\t3\txxx\t42  3.14 hi ff\n7\tkey\tval\nheLLo\n3\tb\ninterp 2 done\n",
    );
}

#[test]
fn metatables_and_methods() {
    check(
        "local V = {} V.__index = V
         function V.new(x) return setmetatable({x = x}, V) end
         function V:get() return self.x end
         V.__add = function(a, b) return V.new(a.x + b.x) end
         V.__tostring = function(v) return 'V(' .. v.x .. ')' end
         local a = V.new(1) + V.new(2) print(a:get(), tostring(a))",
        "3\tV(3)\n",
    );
}

#[test]
fn errors_and_pcall() {
    check(
        "print(pcall(error, 'boom'))
         print(pcall(function() local x = nil; return x.y end))
         print(select('#', pcall(function() return 1, 2, 3 end)))
         print(xpcall(function() error({}) end, function(e) return type(e) end))",
        "false\tboom\nfalse\ttest:2: attempt to index nil with 'y'\n4\nfalse\ttable\n",
    );
}

#[test]
fn coroutines() {
    check(
        "local co = coroutine.create(function(a) local b = coroutine.yield(a + 1) return b * 2 end)
         print(coroutine.resume(co, 1)) print(coroutine.resume(co, 10)) print(coroutine.status(co))
         local gen = coroutine.wrap(function() for i = 1, 3 do coroutine.yield(i) end end)
         print(gen(), gen(), gen())
         local co2 = coroutine.create(function() pcall(function() coroutine.yield(1) error('x') end) return 'done' end)
         print(coroutine.resume(co2)) print(coroutine.resume(co2))",
        "true\t2\ntrue\t20\ndead\n1\t2\t3\ntrue\t1\ntrue\tdone\n",
    );
}

#[test]
fn vectors_and_buffers() {
    check(
        "local v = vector.create(1, 2, 3) print(v.x, v.Y, vector.magnitude(vector.create(3, 4, 0)), v * 2)
         local b = buffer.create(8) buffer.writef32(b, 0, 1.5) buffer.writeu8(b, 7, 200) print(buffer.readf32(b, 0), buffer.readu8(b, 7), buffer.len(b))",
        "1\t2\t5\t2, 4, 6\n1.5\t200\t8\n",
    );
}

#[test]
fn frozen_metatables_keep_metamethods() {
    check(
        r#"
        local small = table.freeze({ __index = function(_, k) return k .. "!" end, __eq = function() return true end })
        local a, b = setmetatable({}, small), setmetatable({}, small)
        assert(a.hi == "hi!" and a == b)
        local wide = { __index = { x = 1 } }
        for i = 1, 40 do wide["field" .. i] = i end
        table.freeze(wide)
        assert(setmetatable({}, wide).x == 1)
        local plain = table.freeze({ kind = "row", id = 1, name = "x" })
        local c, d = setmetatable({}, plain), setmetatable({}, plain)
        assert(c ~= d and c.kind == nil)
        local underscored = table.freeze({ _private = 1, __call = function() return "called" end })
        assert(setmetatable({}, underscored)() == "called")
        print("ok")
    "#,
        "ok\n",
    );
}

#[test]
fn closing_deep_coroutine_keeps_bounds_in_stack() {
    let vm = asterune_luau_vm::Vm::new();
    let bytecode = compile(
        r#"
        local co = coroutine.create(function()
            local function deep(n)
                if n == 0 then coroutine.yield() else deep(n - 1) end
            end
            deep(40)
        end)
        coroutine.resume(co)
        -- so the frames freed by the close aren't merged back into the heap's end
        local after = string.rep("x", 100000)
        assert(coroutine.close(co))
        return co, after
        "#,
        1,
    );
    unsafe {
        let l = vm.state();
        assert_eq!(asterune_luau_vm::load::load(l, "=test", &bytecode, 0), 0);
        assert_eq!(asterune_luau_vm::ldo::resume(l, std::ptr::null_mut(), 0), 0);
        let co = (*asterune_luau_vm::api::index2addr(l, -2)).th();
        let stack = (*co).stack;
        let end = stack.add((*co).stacksize as usize);
        let (base, top) = ((*co).base, (*co).top);
        assert!(
            stack < base && base == top && top < end,
            "base {} top {} of a {}-slot stack",
            base.offset_from(stack),
            top.offset_from(stack),
            (*co).stacksize
        );
    }
}
