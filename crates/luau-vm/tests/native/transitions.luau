local N = 5000

local function add(a, b) return a + b end
for _ = 1, N do assert(add(1, 2) == 3) end
for _ = 1, N do assert(add(vector.create(1, 2, 3), vector.create(1, 1, 1)) == vector.create(2, 3, 4)) end
local Num = {}
Num.__add = function(a, b) return setmetatable({ v = a.v + b.v }, Num) end
for _ = 1, N do assert(add(setmetatable({ v = 1 }, Num), setmetatable({ v = 2 }, Num)).v == 3) end
for _ = 1, N do assert(add(4, 5) == 9) end

local function scale(a, b) return a * b end
for _ = 1, N do assert(scale(vector.create(1, 2, 3), 2) == vector.create(2, 4, 6)) end
for _ = 1, N do assert(scale(2, vector.create(1, 2, 3)) == vector.create(2, 4, 6)) end

local Frame = {}
Frame.__mul = function(a, b) return setmetatable({ n = a.n * (type(b) == "table" and b.n or b) }, Frame) end
local function identity(...) return ... end
local function pivot(rounds)
    local total = 0
    for _ = 1, rounds do
        local p = setmetatable({ n = 2 }, Frame) * setmetatable({ n = 3 }, Frame)
        for _, entry in { 1, 2, 3 } do
            local q = p * entry
            identity(q)
            total += q.n
        end
    end
    return total
end
for _ = 1, 40 do assert(pivot(50) == 50 * 36) end

local Eq = { __eq = function(a, b) return a.id == b.id end }
local function same(a, b)
    if a == b then return true end
    return false
end
local one, other, two = setmetatable({ id = 1 }, Eq), setmetatable({ id = 1 }, Eq), setmetatable({ id = 2 }, Eq)
for _ = 1, N do
    assert(same(one, other))
    assert(not same(one, two))
    assert(same(one, one))
end

local function less(a, b) return a < b end
for _ = 1, N do assert(less(1, 2)) end
for _ = 1, N do assert(less("a", "b") and not less("b", "a")) end

local function accumulate(values)
    local s = 0
    for _, v in values do s = s + v end
    return s
end
local numbers = table.create(100, 1)
for _ = 1, 100 do assert(accumulate(numbers) == 100) end
local mixed = table.create(100, 1)
mixed[50] = setmetatable({}, { __add = function(a, b) return 1000 end, __radd = nil })
local ok, result = pcall(accumulate, mixed)
assert(ok and result == 1050)

local weak = setmetatable({}, { __mode = "v" })
local function drop()
    local x = {}
    weak[1] = x
    x = nil
    return x
end
for _ = 1, N do drop() end
collectgarbage()
assert(weak[1] == nil)

local function deep(n) if n == 0 then return 0 end return 1 + deep(n - 1) end
for _ = 1, 100 do assert(deep(1000) == 1000) end
assert(deep(15000) == 15000)
local function forever(n) return 1 + forever(n + 1) end
assert(not pcall(forever, 1))

local function yielder(n)
    local s = 0
    for i = 1, n do s += coroutine.yield(i) end
    return s
end
for _ = 1, 20 do
    local co = coroutine.wrap(yielder)
    assert(co(N) == 1)
    for i = 2, N do assert(co(1) == i) end
    assert(co(1) == N)
end

local function fails(i) if i % 2 == 0 then error("even") end return i end
local caught = 0
for i = 1, N do
    local good, message = pcall(fails, i)
    if not good then
        caught += 1
        assert(string.find(message, "even"))
    end
end
assert(caught == N // 2)

local Proxy = {}
Proxy.__index = function(t, k) return k * 2 end
Proxy.__newindex = function(t, k, v) rawset(t, k, v + 1) end
local function touch(p, k)
    local v = p[k]
    p[k + 1000] = v
    return p[k + 1000]
end
for i = 1, N do
    local p = setmetatable({}, Proxy)
    assert(touch(p, i) == i * 2 + 1)
end

local function mix(x)
    local a = bit32.bxor(bit32.lrotate(x, 5), 0xffffffff)
    local b = bit32.band(a, 0xff00ff00) + 0.5
    return bit32.rshift(a, 3), b, a / 2
end
for i = 1, N do
    local r, b, half = mix(i)
    local a = bit32.bxor(bit32.lrotate(i, 5), 0xffffffff)
    assert(r == bit32.rshift(a, 3) and b == bit32.band(a, 0xff00ff00) + 0.5 and half == a / 2)
end
assert(bit32.band(1.9, 3) == 1 and bit32.lshift(1, 31) == 2147483648)

local function strings(from, to)
    local count = 0
    for _ = from, to do count += 1 end
    return count
end
for _ = 1, N do assert(strings(1, 3) == 3) end

local function captured(n)
    local x = 0
    local function bump() x += 1 end
    for _ = 1, n do
        bump()
        x = x + 1
    end
    return x
end
for _ = 1, 100 do assert(captured(100) == 200) end

local function count(from, to, step)
    local n, last = 0, nil
    for i = from, to, step do
        n += 1
        last = i
    end
    return n, last
end
local function upward(a, b)
    local n, last = 0, nil
    for i = a, b do
        n += 1
        last = i
    end
    return n, last
end
local function downward(a, b)
    local n, last = 0, nil
    for i = a, b, -1 do
        n += 1
        last = i
    end
    return n, last
end
local function check(f, a, b, n, last)
    for _ = 1, 3000 do
        local gotn, gotlast = f(a, b)
        assert(gotn == n and gotlast == last)
    end
end
check(upward, 1, 10, 10, 10)
check(upward, 1, 10.5, 10, 10)
check(upward, 1, 0, 0, nil)
check(upward, -3, 3, 7, 3)
check(upward, 1.5, 4, 3, 3.5)
check(upward, 1, 0 / 0, 0, nil)
check(upward, 4294967296, 4294967298, 3, 4294967298)
check(upward, 1, "3", 3, 3)
check(downward, 10, 1, 10, 1)
check(downward, 10, 1.5, 9, 2)
check(downward, 3, 2.5, 1, 3)
check(downward, 1, 2, 0, nil)
assert(select(1, count(1, 10, 2)) == 5)
assert(select(1, count(10, 1, -3)) == 4)
for i = 1, math.huge do if i == 5 then assert(1 / (i - 5) == math.huge) break end end
local function fromzero(s) for i = s, 0 do assert(1 / i == -math.huge) end end
local negative_zero = tonumber("-0")
for _ = 1, 3000 do fromzero(negative_zero) end

local function neighbours(t, n)
    local total = 0
    for i = 1, n do
        total += t[i] + (t[i + 1] or 0) + (t[i - 1] or 100)
    end
    return total
end
local array = table.create(100, 1)
for _ = 1, 200 do assert(neighbours(array, 100) == 100 + 99 + 99 + 100) end

local function mixes(n)
    local sum, half, bits, text = 0, 0, 0, nil
    local seen = {}
    for i = 1, n do
        sum += i
        half += i / 2
        bits = bit32.bxor(bits, i)
        seen[i * 2] = i
        text = "v" .. i
        identity(i)
    end
    return sum, half, bits, seen[n * 2], text
end
for _ = 1, 100 do
    local sum, half, bits, value, text = mixes(100)
    assert(sum == 5050 and half == 2525 and bits == 100 and value == 100 and text == "v100")
end

local function surprise(t)
    local total = 0
    for i = 1, #t do
        local v = t[i]
        total += i * v
    end
    return total
end
local plain = table.create(50, 2)
for _ = 1, 200 do assert(surprise(plain) == 2 * 1275) end
local odd = table.create(50, 2)
odd[25] = "2"
for _ = 1, 200 do assert(surprise(odd) == 2 * 1275) end

local Class = {}
Class.__index = Class
function Class.get(self) return self.value end
local Child = setmetatable({}, Class)
Child.__index = Child
local function call_get(o) return o:get() end
local function reuse(o) o = o:get() return o end
local object = setmetatable({ value = 1 }, Class)
local with_own = setmetatable({ value = 2, get = function(self) return self.value * 10 end }, Class)
local inherited = setmetatable({ value = 3 }, Child)
local by_function = setmetatable({ value = 4 }, { __index = function(_, k) return Class[k] end })
for _ = 1, N do
    assert(call_get(object) == 1)
    assert(reuse(object) == 1)
end
for _ = 1, N do
    assert(call_get(with_own) == 20)
    assert(call_get(inherited) == 3)
    assert(call_get(by_function) == 4)
    assert(call_get(object) == 1)
end
local function upper(s) return s:upper() end
for _ = 1, N do assert(upper("a") == "A") end
Class.get = function(self) return -self.value end
for _ = 1, N do assert(call_get(object) == -1) end
Class.__index = nil
assert(not pcall(call_get, object))
Class.__index = Class
assert(call_get(object) == -1)


do
    local function outer(limit)
        local base = limit
        local function count(n)
            if n <= 0 then return base end
            return count(n - 1) + 1
        end
        return count(limit)
    end
    for _ = 1, N do assert(outer(5) == 10) end
    local function make(v)
        local mutated = v
        local function bump() mutated += 1; return mutated end
        local function pass() return v, bump end
        return pass, bump
    end
    for i = 1, N do
        local pass, bump = make(i)
        local v, b = pass()
        assert(v == i and b == bump and bump() == i + 1)
    end
end

do
    local function fresh(i)
        local t = {}
        assert(next(t) == nil and #t == 0 and getmetatable(t) == nil)
        t.x = i
        t[1] = i
        assert(t.x == i and t[1] == i and #t == 1)
        return setmetatable(t, { __index = function() return "miss" end })
    end
    for i = 1, N do assert(fresh(i).nothing == "miss") end
end

do
    local function count_to(limit, by)
        local t = { 1, 2, 3, 4 }
        local j, seen = 1, 0
        while j <= limit do
            seen += t[(j % 4) + 1] and 1 or 0
            j += by
        end
        return j, seen
    end
    for _ = 1, N do
        local j, seen = count_to(100, 3)
        assert(j == 103 and seen == 34)
    end
    local j, seen = count_to(2 ^ 34, 2 ^ 33 - 1)
    assert(j == 3 * (2 ^ 33 - 1) + 1 and seen == 3)
    local j2, seen2 = count_to(10, 0.5)
    assert(j2 == 10.5 and seen2 == 10)
    for _ = 1, N do assert((count_to(100, 3)) == 103) end

    local function index_of(t, start, step, stop)
        local i, sum = start, 0
        while i ~= stop do
            sum += t[i]
            i += step
        end
        return sum, i
    end
    local list = { 10, 20, 30, 40 }
    for _ = 1, N do assert(index_of(list, 1, 1, 5) == 100) end
    assert(index_of(list, 4, -1, 0) == 100)
    local function neg(t, x) local i = x * -1; return t[i] end
    for _ = 1, N do assert(neg({ [0] = "zero" }, 0) == "zero") end
end

do
    local function forms(limit)
        local sum = 0
        for i = -limit, limit do
            assert(i % 8 == i - math.floor(i / 8) * 8)
            assert(i // 8 == math.floor(i / 8))
            assert(i * 3 == i + i + i)
            assert(5 - i == -(i - 5))
            local t = { 1, 2, 3, 4, 5, 6, 7, 8 }
            sum += t[(i % 8) + 1]
        end
        return sum
    end
    assert(forms(4000) ~= nil)
    local function zero(i)
        return 1 / (i % 8), 1 / (i // 8), 1 / (i * 3), 1 / (0 - i)
    end
    for i = 1, N do
        local a, b, c, d = zero(0)
        assert(a == math.huge and b == math.huge and c == math.huge and d == math.huge)
    end
end

do
    local function fill(n)
        local t = {}
        for i = 1, n do table.insert(t, i); assert(#t == i) end
        return t
    end
    for n = 1, 64 do assert(#fill(n) == n) end
    for _ = 1, N do assert(#fill(9) == 9) end
    local function appends(n)
        local t = {}
        for i = 1, n do t[#t + 1] = i end
        return t
    end
    for _ = 1, N do
        local t = appends(9)
        assert(#t == 9 and t[9] == 9)
        t[#t] = nil
        assert(#t == 8)
        table.insert(t, 7)
        assert(#t == 9 and t[9] == 7)
    end
    local function len(t) return #t end
    for _ = 1, N do
        assert(len(table.create(4)) == 0)
        assert(len(table.create(4, 1)) == 4)
        assert(len({ 1, 2, x = 3 }) == 2)
        assert(len(setmetatable({ 1 }, { __len = function() return 42 end })) == 42)
        assert(len("four") == 4)
    end
    local frozen = table.freeze({ 1, 2 })
    local function insert(t, v) table.insert(t, v) end
    for _ = 1, N do insert({}, 1) end
    assert(not pcall(insert, frozen, 3))
    assert(#frozen == 2)
    local inserted = setmetatable({}, { __newindex = function() error("not raw") end })
    insert(inserted, 1)
    assert(rawget(inserted, 1) == 1)
end

do
    local function sum(t, k) return t[k] + 1 end
    local function field(t) return t.v + 1 end
    local function first(t) return t[1] + 1 end
    for _ = 1, N do
        assert(sum({ 1, 2 }, 2) == 3 and field({ v = 1 }) == 2 and first({ 1 }) == 2)
    end
    local two = vector.create(2, 2, 2)
    assert(not pcall(sum, { two }, 1))
    assert(sum({ "2" }, 1) == 3 and field({ v = "2" }) == 3 and first({ "2" }) == 3)
    assert(not pcall(sum, {}, 1))
    assert(not pcall(field, {}))
    local meta = setmetatable({}, { __index = function() return 41 end })
    for _ = 1, N do assert(sum(meta, 1) == 42 and field(meta) == 42 and first(meta) == 42) end
    local hash = { [100] = 1, x = 2 }
    for _ = 1, N do assert(sum(hash, 100) == 2 and sum(hash, "x") == 3) end
    local function deep(t) return t.a.b end
    for _ = 1, N do assert(deep({ a = { b = 1 } }) == 1) end
    assert(deep({ a = setmetatable({}, { __index = { b = 2 } }) }) == 2)
    assert(not pcall(deep, { a = 1 }))
    assert(deep({ a = "str" }) == nil)
    assert(deep({ a = newproxy and setmetatable({}, { __index = function() return 3 end }) }) == 3)
    local function put(t, k, v) t[k] = v end
    for _ = 1, N do local t = { 0 }; put(t, 1, 5); assert(t[1] == 5) end
    local log = {}
    put(setmetatable({}, { __newindex = log }), 1, 7)
    assert(log[1] == 7)
    assert(not pcall(put, table.freeze({ 1 }), 1, 2))
end

do
    local function count(...) return select("#", ...) end
    local function second(a, ...) local _, b = ...; return a, b end
    local function missing(a, b, c) return a, b, c end
    local function caller()
        assert(count() == 0 and count(1) == 1 and count(nil, nil) == 2)
        local a, b = second(1, 2, 3)
        assert(a == 1 and b == 3)
        local x, y, z = missing(1)
        assert(x == 1 and y == nil and z == nil)
        local p, q, r = missing(1, 2, 3)
        assert(p == 1 and q == 2 and r == 3)
        assert(count(table.unpack({ 1, 2, 3 })) == 3)
        assert(count(table.unpack({ 1, 2, 3 }, 1, 2)) == 2)
        assert(select("#", missing()) == 3)
    end
    for _ = 1, N do caller() end
    local function dirty() local a, b, c, d = 1, 2, 3, 4; return a + b + c + d end
    local function after() dirty(); return missing() end
    for _ = 1, N do
        local x, y, z = after()
        assert(x == nil and y == nil and z == nil)
    end
    local function deep(n, ...)
        if n == 0 then return select("#", ...) end
        return deep(n - 1, n, ...)
    end
    for _ = 1, 50 do assert(deep(150) == 150) end
end

do
    local function build(a, b)
        return { a, b, a + b, "s", { a }, nil, false, b }
    end
    for i = 1, N do
        local t = build(i, 1)
        assert(t[1] == i and t[3] == i + 1 and t[4] == "s" and t[5][1] == i and t[6] == nil)
        assert(t[7] == false and t[8] == 1)
    end
    local function spread(...) return { 1, 2, ... } end
    for _ = 1, N do assert(#spread(3, 4) == 4) end
end

do
    local function truth(v) if v then return 1 else return 0 end end
    local function untruth(v) if not v then return 1 else return 0 end end
    for _ = 1, N do
        assert(truth(nil) == 0 and truth(false) == 0 and truth(true) == 1)
        assert(truth(0) == 1 and truth("") == 1 and truth({}) == 1)
        assert(untruth(nil) == 1 and untruth(false) == 1 and untruth(true) == 0)
        assert(untruth(0) == 0)
    end
end

do
    local function strs(i)
        local s = tostring(i) .. "/" .. tostring(i + 0.5) .. tostring(nil) .. tostring(true)
        return #s, string.sub(s, 1, 1), string.byte(s, 1), string.char(65, 66, 67)
    end
    for i = 1, N do
        local n, c, b, abc = strs(i)
        assert(n > 0 and c == string.char(b) and abc == "ABC")
    end
    local function floor(x) return math.floor(x) end
    for _ = 1, N do assert(floor(1.5) == 1) end
    assert(floor("2.5") == 2)
    assert(not pcall(floor, {}))
    assert(tostring(setmetatable({}, { __tostring = function() return "mine" end })) == "mine")
    local function format_all(v) return string.format("%*", v), `{v}` end
    for i = 1, N do
        local a, b = format_all(i)
        assert(a == tostring(i) and b == a)
    end
    assert(format_all(-0) == "-0" or format_all(-0) == "0")
    assert(format_all(1.5) == "1.5" and format_all(1e22) == "1e+22" and format_all(0 / 0) ~= nil)
    assert(format_all("x") == "x" and format_all(true) == "true")
    assert(tostring(123456789012345) == "123456789012345" and tostring(-7) == "-7")
    assert(string.gsub("hello world", "o", "0") == "hell0 w0rld")
    assert(string.gsub("aab", "ab", "x") == "ax" and string.gsub("abc", "", "-") == "-a-b-c-")
    assert(string.gsub("abc", "b", "%%") == "a%c" and select(2, string.gsub("aaa", "a", "b", 2)) == 2)
    assert(table.concat({ "a", "b", 3 }, ", ") == "a, b, 3" and table.concat({}) == "")
    local parts = string.split("aXYbXYc", "XY")
    assert(#parts == 3 and parts[1] == "a" and parts[3] == "c")
    parts = string.split("aaa", "aa")
    assert(#parts == 2 and parts[1] == "" and parts[2] == "a")
    assert("abc" < "abd" and "ab" < "abc" and not ("b" < "a") and "" < "a" and "a\0b" < "a\0c")
    assert("\xff" > "a" and "aaaaaaaaZ" < "aaaaaaaaa" and "aaaaaaaa" < "aaaaaaaaa")
end

do
    local function gen(n)
        return coroutine.wrap(function(a)
            for i = 1, n do a = coroutine.yield(i + a) end
            return "done"
        end)
    end
    for _ = 1, 200 do
        local g = gen(20)
        assert(g(0) == 1)
        for i = 2, 20 do assert(g(1) == i + 1) end
        assert(g(0) == "done")
    end
    local function chain(depth)
        if depth == 0 then return coroutine.wrap(function() for i = 1, 3 do coroutine.yield(i) end end) end
        local inner = chain(depth - 1)
        return coroutine.wrap(function()
            for _ = 1, 3 do coroutine.yield(inner()) end
        end)
    end
    for _ = 1, 50 do
        local c = chain(30)
        assert(c() == 1 and c() == 2 and c() == 3)
    end
end
do
    local held = nil
    local function swap(v)
        local old = held
        held = v
        return old
    end
    local fields = { a = false }
    local function swap_field(t, v)
        local old = t.a
        t.a = v
        return old
    end
    local list = { false }
    local function swap_slot(t, v)
        local old = t[1]
        t[1] = v
        return old
    end
    collectgarbage()
    collectgarbage()
    for i = 1, N do
        local v = { i }
        local before = swap(v)
        assert(before == nil or before[1] == i - 1)
        assert(held == v)
        local f = swap_field(fields, v)
        assert(f == false or f[1] == i - 1)
        local s = swap_slot(list, v)
        assert(s == false or s[1] == i - 1)
        if i % 512 == 0 then
            held = nil
            fields.a = false
            list[1] = false
            collectgarbage()
            collectgarbage()
        end
    end
    collectgarbage()
    assert(held[1] == N and fields.a[1] == N and list[1][1] == N)

    local function holder()
        local value
        return function(v)
            local old = value
            value = v
            return old
        end
    end
    local warm = holder()
    for i = 1, N do warm(i) end
    for _ = 1, 100 do
        local put = holder()
        collectgarbage()
        collectgarbage()
        assert(put({ 1 }) == nil)
        assert(put(2)[1] == 1)
    end
end

do
    local obj = {}
    function obj:next(a, b) return (a + b) * 0.5 end
    function obj:point() return vector.create(100, 200, 300) end
    local function start(self, from)
        local queue = {}
        for _, salvo in { { count = 6, from = from, at = 1, ripple = 0.5 } } do
            local count = math.max(1, math.floor(salvo.count * 1 + 0.5))
            local origin = if salvo.from ~= "Sea" then self:point() else nil
            for i = 1, count do
                local jitter = if origin then vector.create(self:next(-60, 60), 0, self:next(-60, 60)) else vector.zero
                table.insert(queue, { at = salvo.at + (i - 1) * salvo.ripple, origin = origin and origin + jitter })
            end
        end
        return queue
    end
    for _ = 1, 40 do
        for _, e in start(obj, "North") do assert(e.origin == vector.create(100, 200, 300)) end
    end
end

do
    local function sum_pairs(t) local s = 0 for _, v in pairs(t) do s += v end return s end
    local function sum_ipairs(t) local s = 0 for _, v in ipairs(t) do s += v end return s end
    local function sum_plain(t) local s = 0 for _, v in t do s += v end return s end
    local function keys(t) local n = 0 for k in pairs(t) do n += #tostring(k) end return n end
    local mixed = { 1, 2, 3, x = 4, y = 5 }
    for _ = 1, N do
        assert(sum_pairs(mixed) == 15 and sum_plain(mixed) == 15 and sum_ipairs(mixed) == 6)
        assert(keys(mixed) == 5)
    end
    local function range(limit, at) if at < limit then return at + 1, at * 2 end end
    local function over(a, b, c) local s = 0 for i, v in a, b, c do s += i + v end return s end
    for _ = 1, N do assert(over(range, 3, 0) == 12) end
    local light = {}
    for i = 1, 4 do light[i] = i end
    for _ = 1, N do assert(over(next, light, nil) == 20) end
    local function ipair_state(t) local s = 0 for i, v in ipairs(t) do s += i * v end return s end
    for _ = 1, N do assert(ipair_state({ 2, 3 }) == 8) end
    local function busy(t)
        local s = 0
        for k, v in pairs(t) do
            local other = {}
            for i, w in ipairs({ v, v }) do other[i] = w end
            s += other[1] + #tostring(k)
            if type(v) == "number" and v > 100 then break end
            if s % 50 == 0 then collectgarbage("step") end
        end
        return s
    end
    for _ = 1, N // 10 do assert(busy(mixed) == 20) end
    assert(busy({ 1000, 2 }) == 1001)
    local function clear(t) for k in pairs(t) do t[k] = nil end return next(t) end
    for _ = 1, N do assert(clear({ 1, 2, a = 3 }) == nil) end
    local function values(t) local s = 0 for _, v in t do s += (type(v) == "number" and v or 1) end return s end
    local list = table.create(64, 1)
    list[40] = "x"
    for _ = 1, 200 do assert(values(list) == 64) end
    local function resumes()
        local s = 0
        for _, v in { 1, 2, 3 } do
            coroutine.yield(v)
            s += v
        end
        return s
    end
    for _ = 1, 500 do
        local co = coroutine.wrap(resumes)
        assert(co() == 1 and co() == 2 and co() == 3 and co() == 6)
    end
end

do
    local function lt(a, b) return a < b end
    local function le(a, b) return a <= b end
    local function branch_lt(a, b) if a < b then return "yes" end return "no" end
    local function not_le(a, b) if not (a <= b) then return "yes" end return "no" end
    local M = {}
    M.__lt = function(a, b) return a.v < b.v end
    M.__le = function(a, b) return a.v <= b.v end
    local one, two = setmetatable({ v = 1 }, M), setmetatable({ v = 2 }, M)
    for _ = 1, N do
        assert(lt(1, 2) and not lt(2, 1) and le(2, 2) and not le(3, 2))
        assert(lt("a", "b") and not lt("b", "a") and le("a", "a") and not le("b", "a"))
        assert(lt(one, two) and not lt(two, one) and le(one, one) and not le(two, one))
        assert(branch_lt("a", "b") == "yes" and branch_lt(2, 1) == "no" and branch_lt(one, two) == "yes")
        assert(not_le("b", "a") == "yes" and not_le(1, 2) == "no" and not_le(one, two) == "no")
    end
    assert(not pcall(lt, 1, "x") and not pcall(lt, "x", 1) and not pcall(lt, {}, {}) and not pcall(le, nil, 1))
    assert(not lt(0 / 0, 1) and not le(1, 0 / 0) and branch_lt(0 / 0, 1) == "no" and not_le(0 / 0, 1) == "yes")
    local function around(a, b, x)
        local y = x * 2
        local z = { y }
        local less = a < b
        return less, y + x, z[1]
    end
    for i = 1, N do
        local less, sum, kept = around(one, two, i)
        assert(less and sum == i * 3 and kept == i * 2)
    end
end

return "OK"
