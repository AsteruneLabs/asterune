--!strict
local bench = require("bench_support")

local N = 2000000

bench.runCode(function() for i = 1, N do end end, "empty loop x2M")
bench.runCode(function() local s = 0 for i = 1, N do s += i * 0.5 end return nil end, "number add x2M")
bench.runCode(function()
    local a: vector, b: vector = vector.create(1, 2, 3), vector.create(0.5, 0.25, 0.125)
    local d = 0
    for i = 1, N do a = a + b * 0.001; d += vector.dot(a, b) end
end, "vector add+dot x2M")
local function add(a: number, b: number): number return a + b end
bench.runCode(function() local s = 0 for i = 1, N do s = add(s, i) end end, "luau call x2M")
bench.runCode(function()
    local t = table.create(1024, 0)
    for i = 1, N do local k = (i % 1024) + 1; t[k] = t[k] + 1 end
end, "table array rw x2M")
bench.runCode(function()
    local t = { x = 1, y = 2, z = 3 }
    for i = 1, N do t.x = t.y + t.z end
end, "table field rw x2M")
bench.runCode(function() for i = 1, N // 4 do local t = { x = i, y = i, z = i } end end, "table alloc {x,y,z} x500k")
bench.runCode(function()
    local b = buffer.create(4096)
    for i = 1, N do local k = (i % 1024) * 4; buffer.writef32(b, k, buffer.readf32(b, k) + 1) end
end, "buffer f32 rw x2M")
bench.runCode(function() for i = 1, N // 4 do local f = function() return i end end end, "closure alloc x500k")
bench.runCode(function() local f = math.floor for i = 1, N do local x = f(i * 0.5) end end, "math.floor x2M")
bench.runCode(function()
    local s = 0
    for i = 1, N // 4 do local ok, v = pcall(add, i, 1); s += v end
end, "pcall x500k")
bench.runCode(function()
    local parts = table.create(64)
    for i = 1, N // 8 do
        table.clear(parts)
        for j = 1, 8 do parts[j] = tostring(j) end
        local s = table.concat(parts, ",")
    end
end, "tostring+concat x250k")
bench.runCode(function()
    local Class = {}
    Class.__index = Class
    function Class.new(x: number) return setmetatable({ x = x }, Class) end
    function Class:get() return self.x end
    local o = Class.new(3)
    local s = 0
    for i = 1, N do s += o:get() end
end, "method call x2M")
bench.runCode(function()
    local t = {}
    for i = 1, N // 4 do t["k" .. (i % 1000)] = i end
end, "string key insert x500k")
bench.runCode(function()
    local s = 0
    local t = table.create(1000, 1)
    for _ = 1, N // 1000 do for _, v in t do s += v end end
end, "generic for x2M")

local function nbody(steps: number)
    local bodies = {
        { x = 0., y = 0., z = 0., vx = 0., vy = 0., vz = 0., m = 39.47 },
        { x = 4.84, y = -1.16, z = -0.10, vx = 0.606, vy = 2.81, vz = -0.02, m = 0.037 },
        { x = 8.34, y = 4.12, z = -0.40, vx = -1.01, vy = 1.82, vz = 0.008, m = 0.011 },
        { x = 12.89, y = -15.11, z = -0.22, vx = 1.08, vy = 0.868, vz = -0.01, m = 0.0017 },
        { x = 15.37, y = -25.91, z = 0.179, vx = 0.979, vy = 0.594, vz = -0.034, m = 0.002 },
    }
    local dt = 0.01
    for _ = 1, steps do
        for i = 1, 5 do
            local a = bodies[i]
            for j = i + 1, 5 do
                local b = bodies[j]
                local dx, dy, dz = a.x - b.x, a.y - b.y, a.z - b.z
                local d2 = dx * dx + dy * dy + dz * dz
                local mag = dt / (d2 * math.sqrt(d2))
                local mi, mj = a.m, b.m
                a.vx -= dx * mj * mag; a.vy -= dy * mj * mag; a.vz -= dz * mj * mag
                b.vx += dx * mi * mag; b.vy += dy * mi * mag; b.vz += dz * mi * mag
            end
        end
        for i = 1, 5 do local p = bodies[i]; p.x += dt * p.vx; p.y += dt * p.vy; p.z += dt * p.vz end
    end
    return bodies[1].x
end
bench.runCode(function() nbody(200000) end, "nbody tables x200k steps")

local function sieve(n: number)
    local s = table.create(n + 1, true)
    local c = 0
    for i = 2, n do
        if s[i] then c += 1; local j = i * 2; while j <= n do s[j] = false; j += i end end
    end
    return c
end
bench.runCode(function() sieve(2000000) end, "sieve x2M")
bench.runCode(function() for i = 1, N // 4 do local t = { kind = "row", id = i, name = "x", depth = 1 } end end, "record alloc x500k")
bench.runCode(function() for i = 1, N // 4 do local t = table.freeze({ kind = "row", id = i, name = "x", depth = 1 }) end end, "record alloc+freeze x500k")
bench.runCode(function()
    for i = 1, N // 8 do
        local t = table.freeze({ a = i, b = i, c = i, d = i, e = i, f = i, g = i, h = i, i = i, j = i, k = i, l = i })
    end
end, "wide record alloc+freeze x250k")
bench.runCode(function() for i = 1, N // 4 do local t = table.freeze({ i, i, i, i }) end end, "array alloc+freeze x500k")
bench.runCode(function()
    local t = table.freeze({ x = 1, y = 2, z = 3 })
    local s = 0
    for i = 1, N do s += t.x + t.y end
end, "frozen field read x2M")
type Result<T, E> = { read ok: true, read value: T } | { read ok: false, read error: E }
local function ok<T>(value: T): Result<T, string> return { ok = true, value = value } end
local function half(n: number): Result<number, string>
    if n % 2 == 1 then return { ok = false, error = "odd" } end
    return ok(n / 2)
end
bench.runCode(function()
    local s = 0
    for i = 1, N // 2 do
        local r = half(i * 2)
        if r.ok then s += r.value end
    end
end, "result make+narrow x1M")
local function quarterTry(n: number): Result<number, string>
    local h = try half(n)
    local q = try half(h)
    return ok(q)
end
local function quarterHand(n: number): Result<number, string>
    local h = half(n)
    if not h.ok then return h end
    local q = half(h.value)
    if not q.ok then return q end
    return ok(q.value)
end
bench.runCode(function() for i = 1, N // 2 do local _ = quarterTry(i * 4) end end, "try chain x1M")
bench.runCode(function() for i = 1, N // 2 do local _ = quarterHand(i * 4) end end, "hand-written chain x1M")
local function double(n: number): number return n * 2 end
local function inc(n: number): number return n + 1 end
bench.runCode(function() local s = 0 for i = 1, N do s += i |> double() |> inc() end end, "pipe x2M")
bench.runCode(function() local s = 0 for i = 1, N do s += inc(double(i)) end end, "nested call x2M")
local Module = {}
function Module.step(n: number): number return n + 1 end
local service = table.freeze({ step = function(n: number): number return n + 1 end })
bench.runCode(function() local s = 0 for i = 1, N do s = Module.step(s) end end, "module function x2M")
bench.runCode(function() local s = 0 for i = 1, N do s = service.step(s) end end, "frozen service closure x2M")
