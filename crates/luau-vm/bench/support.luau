--!nocheck
local bench = {}

bench.runs = 20
bench.extraRuns = 4

local budget = __bench_budget or 0.4
local minRuns = 3
local maxRuns = 60

function bench.setCounterOptions(_) end

local only = nil

function bench.runCode(f, description)
    if only and not string.find(description, only, 1, true) then
        return nil
    end
    collectgarbage()
    local warm = f()
    local samples = {}
    local spent = 0
    local settled = 0
    while (settled < minRuns or spent < budget) and #samples < maxRuns do
        if not __bench_settled or __bench_settled() then
            settled += 1
        end
        collectgarbage()
        local t0 = os.clock()
        local result = f()
        local elapsed = os.clock() - t0
        if not result then
            result = elapsed
        end
        spent += elapsed
        table.insert(samples, result)
    end
    table.sort(samples)
    __bench_report(description, samples[1], samples[(#samples + 1) // 2], #samples)
    return warm
end

function bench.runScriptCodeUnderActor(_, f, description)
    bench.runCode(f, description)
    return true
end

return bench
