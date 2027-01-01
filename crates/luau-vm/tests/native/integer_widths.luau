local N = 3000

local bytes = buffer.create(4)

local M = {}
function M.widen(x) return x + 999999999 end
function M.narrow(x) return x - 999999999 end

local function from_byte(n)
    local r
    for _ = 1, n do r = (buffer.readu8(bytes, 0) + 999999999) * 32767 * 32767 % 2 end
    return r
end
local function from_short(n)
    local r
    for _ = 1, n do r = (buffer.readu16(bytes, 0) - 999999999) * 32767 * 32767 % 2 end
    return r
end
local function from_modulus(n)
    local r
    for i = 1, n do r = (i % 1 + 999999999) * 32767 * 32767 % 2 end
    return r
end
local function through_calls(n)
    local r
    for _ = 1, n do
        r = M.widen(buffer.readu8(bytes, 0)) * 32767 * 32767 % 2
        r += M.narrow(buffer.readu8(bytes, 0)) * 32767 * 32767 % 2
    end
    return r
end
for _ = 1, 3 do
    assert(from_byte(N) == 0)
    assert(from_short(N) == 0)
    assert(from_modulus(N) == 0)
    assert(through_calls(N) == 0)
end

return "OK"
