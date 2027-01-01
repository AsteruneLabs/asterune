-- Asterune's own syntax: `|>` pipelines, `try` and `opaque type`
-- (docs/astra.md). Each is lowered by the compiler; this checks what
-- the lowered code does, in order.

print("testing dialect")

-- opaque types are erased like any type
do
	opaque type Brand = number
	export opaque type Exported = string
	local b: Brand = 4
	assert(b == 4)
end

-- |> inserts the value as the first argument
local function add(a, b) return a + b end
local function pair(a, b) return a, b end
assert((3 |> add(4)) == 7)
assert((1 |> add(2) |> add(3)) == 6, "chains left to right")
local M = { inner = { twice = function(x) return x * 2 end } }
assert((5 |> M.inner.twice()) == 10, "a field path stage")

-- the last stage returns every value it returns
local x, y = 1 |> pair(2)
assert(x == 1 and y == 2)

-- a left side with several values gives only the first
local function two() return 10, 20 end
assert((two() |> add(1)) == 11)

-- the left side is worked out before the stage's other arguments
local log = {}
local function note(tag, value) table.insert(log, tag); return value end
local function join(a, b, c) return a .. b .. c end
assert((note("left", "L") |> join(note("first", "A"), note("second", "B"))) == "LAB")
assert(table.concat(log, ",") == "left,first,second")

-- a pipeline is a call, so it can stand as a statement
local said = {}
local function push(value, list) table.insert(list, value) end
local first, second = "first", "second"
first |> push(said)
second |> string.upper() |> push(said)
assert(said[1] == "first" and said[2] == "SECOND")

-- precedence: below concatenation, above comparison
assert(("a" .. "b" |> string.upper()) == "AB")
assert((2 |> add(2) == 4) == true)

-- try: the value when ok, the Result itself returned otherwise
local function ok(v) return { ok = true, value = v } end
local function err(e) return { ok = false, error = e } end

local function sum(a, b)
	local first = try a
	local second = try b
	return ok(first + second)
end
assert(sum(ok(1), ok(2)).value == 3)
local failed = sum(ok(1), err("boom"))
assert(failed.ok == false and failed.error == "boom", "the Err is returned as it is")
assert(sum(err("first"), err("second")).error == "first", "the first Err wins")

-- false and nil are values like any other
local function passthrough(r)
	local v = try r
	return ok(v == nil and "nil" or tostring(v))
end
assert(passthrough(ok(false)).value == "false")
assert(passthrough(ok(nil)).value == "nil")

-- the Result is worked out once
local calls = 0
local function counted() calls += 1; return ok(calls) end
local function once() return ok(try counted()) end
assert(once().value == 1 and calls == 1)

-- try with a pipeline, as one expression
local function double(r) if r.ok then return ok(r.value * 2) end return r end
local function piped(r) return ok(try r |> double()) end
assert(piped(ok(4)).value == 8)
assert(piped(err("x")).error == "x")

-- inside loops and with captured locals, the early return closes upvalues
local function collect(results)
	local seen = {}
	for i, r in results do
		local value = try r
		seen[i] = function() return value end
	end
	return ok(seen)
end
local good = collect({ ok(1), ok(2) })
assert(good.value[2]() == 2)
assert(collect({ ok(1), err("third"), ok(3) }).error == "third")

-- try as a statement: the failure returned, the value dropped
do
	local flushed = 0
	local function flush(r) flushed += 1; return r end
	local function save(first, second)
		try flush(first)
		try flush(second) |> double()
		return ok("saved")
	end
	local saved = save(ok(1), ok(2))
	assert(saved.ok and saved.value == "saved" and flushed == 2)
	local failed = save(err("disk"), ok(2))
	assert(not failed.ok and failed.error == "disk" and flushed == 3)
end

-- `try` is still a name where a name can be
local try = { again = function(v) return v end }
assert(try.again(1) == 1)
local function call(try) return try(5) end
assert(call(function(v) return v + 1 end) == 6)

return "OK"
