-- Keep the failing multiplication on line 5 for the stack trace assertion.
local N = 3000

local M = {}
function M.double(x) return x * 2 end
function M.inc(x) return x + 1 end
function M.sum(a, b) return (a :: number) + (b :: number) end
function M.second(_, b) return b end
function M.name(t) return t.name end
function M.first(t) return t[1] end
function M.constant() return 7 end

local function nested(n, x)
    local r
    for _ = 1, n do r = M.inc(M.double(M.inc(x))) end
    return r
end
local function piped(n, x)
    local r
    for _ = 1, n do r = x |> M.inc() |> M.double() |> M.inc() end
    return r
end
local function trailing(n, x)
    local r
    for _ = 1, n do r = M.sum(10, M.double(x)) end
    return r
end
local function arity(n, x)
    local missing, extra
    for _ = 1, n do
        missing = M.second(x)
        extra = M.second(x, 2, 3)
    end
    return missing, extra
end
local function tail(n, x)
    local r
    for _ = 1, n do r = (function() return M.inc(M.double(x)) end)() end
    return r
end
local function fields(n, t)
    local a, b
    for _ = 1, n do a, b = M.name(t), M.first(t) end
    return a, b
end
for _ = 1, 3 do
    assert(nested(N, 5) == 13)
    assert(piped(N, 5) == 13)
    assert(trailing(N, 5) == 20)
    assert(tail(N, 5) == 11)
    local missing, extra = arity(N, 1)
    assert(missing == nil and extra == 2)
    local name, first = fields(N, { "one", name = "n" })
    assert(name == "n" and first == "one")
end

do
    local results = 1
    local function source(x)
        if results == 1 then return x end
        if results == 0 then return end
        return x, x + 100
    end
    local function run(n, x)
        local r
        for _ = 1, n do r = M.second(0, source(x)) end
        return r
    end
    local function passthrough(n, x)
        local a, b, c
        for _ = 1, n do a, b, c = M.inc(source(x)), nil, 3 end
        return a, b, c
    end
    for _ = 1, 3 do
        for want = 1, 0, -1 do
            results = want
            assert(run(N, 5) == (if want == 1 then 5 else nil))
        end
        results = 2
        assert(run(N, 5) == 5)
        local a, b, c = passthrough(N, 5)
        assert(a == 6 and b == nil and c == 3)
        results = 1
    end
end

do
    local Num = {}
    Num.__add = function(a, b) return "added" end
    Num.__mul = function(a, b) return setmetatable({}, Num) end
    Num.__index = function(_, key) return key .. "!" end
    local boxed = setmetatable({}, Num)
    assert(M.inc(M.double(boxed)) == "added")
    assert(trailing(20, boxed) == "added")
    local name = fields(20, boxed)
    assert(name == "name!")
    assert(nested(20, "5") == 13)
    assert(nested(N, 5) == 13)

    local ok, message = pcall(trailing, 1, nil)
    assert(not ok and string.find(message, "leaf_inlining.luau:5: ", 1, true), message)
end

do
    local inc = M.inc
    function M.inc(x) return x + 10 end
    assert(nested(100, 5) == 40)
    assert(piped(100, 5) == 40)
    M.inc = setmetatable({ by = 3 }, { __call = function(self, x) return x + self.by end })
    assert(nested(100, 5) == 19)
    assert(piped(100, 5) == 19)
    M.inc = inc
    assert(nested(100, 5) == 13)
end

return "OK"
