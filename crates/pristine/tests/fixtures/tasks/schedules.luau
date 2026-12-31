--!strict
local Tasks = require("./tasks")
type Step = () -> ()
local ready: {Step} = {}
local function enqueue(action: Step)
	table.insert(ready, action)
end
local function run()
	while #ready > 0 do assert(table.remove(ready, 1))() end
end
local function start(action: Step)
	local thread = coroutine.create(action)
	local ok, why = coroutine.resume(thread)
	assert(ok, why)
	return thread
end
local function noop() end
local trace: {string} = {}
local function mark(event: string) table.insert(trace, event) end
local function expect(events: string)
	assert(table.concat(trace, ",") == events, table.concat(trace, ","))
end
local function heldEngine()
	local owner: thread? = nil
	return function(): string
		assert(not owner)
		owner = coroutine.running()
		mark("engine held")
		return coroutine.yield()
	end, function()
		local thread = assert(owner)
		owner = nil
		mark("lease acquired")
		local ok, why = coroutine.resume(thread, "lease")
		assert(ok, why)
	end
end

-- Engine release is the only action that can advance the blocked child.
for _, siblingPanic in {false, true} do
	table.clear(trace)
	local scope = Tasks.newScope(enqueue)
	local call, release = heldEngine()
	local disposed = 0
	local child = scope.spawn({ run = function(ctx: Tasks.Context): never
		ctx.defer(function() mark("outer") end)
		ctx.defer(function() mark("inner") end)
		ctx.engine(call, function(lease: string)
			assert(lease == "lease")
			disposed += 1
			mark("lease disposed")
		end)
		error("abandoned result reached user code")
	end, drop = function() mark("drop") end })
	run()
	local fault: Tasks.Panic? = nil
	if siblingPanic then
		local sibling = scope.spawn({ run = function(ctx: Tasks.Context): never
			ctx.defer(function() mark("cleanup panic"); error("secondary", 0) end)
			error("original", 0)
		end, drop = function() mark("sibling drop") end })
		run()
		local outcome = sibling.await()
		assert(outcome.tag == "Panicked")
		local report = outcome.panic
		fault = report
		assert(report.cause == "original" and report.attached[1].cause == "secondary")
		assert(#report.attached == 1 and string.find(report.traceback, "schedules"))
	end
	local prefix = if siblingPanic then "engine held,cleanup panic,sibling drop" else "engine held"
	local observer = start(function()
		assert(child.await().tag == "Cancelled")
		mark("observed")
	end)
	local closer = start(function()
		local ok, why = pcall(function()
			if siblingPanic then scope.join() else scope.close() end
			return true
		end)
		if siblingPanic then assert(not ok and (why :: unknown) == fault) else assert(ok) end
		mark("drained")
	end)
	run()
	expect(prefix)
	assert(coroutine.status(closer) == "suspended" and coroutine.status(observer) == "suspended")
	assert(disposed == 0)
	release()
	run()
	expect(prefix .. ",lease acquired,lease disposed,inner,outer,drop,observed,drained")
	assert(disposed == 1 and child.await().tag == "Cancelled")
end

-- Both events arrive before the queued resumption, in either order. Even a
-- stale host notification after disposal must have no effect.
for _, signalFirst in {true, false} do
	table.clear(trace)
	local scope = Tasks.newScope(enqueue)
	local notify: Step = noop
	local child = scope.spawn({ run = function(ctx: Tasks.Context): never
		ctx.defer(function() mark("cleanup") end)
		ctx.wait(function(wake)
			notify = wake
			mark("registered")
			return function() mark("unregistered") end
		end)
		error("cancelled wait continued")
	end, drop = noop })
	run()
	if signalFirst then notify() end
	start(function() scope.close(); mark("closed") end)
	notify()
	assert(#ready == 1)
	run()
	notify()
	assert(#ready == 0 and child.await().tag == "Cancelled")
	expect("registered,unregistered,cleanup,closed")
end

-- Cancellation before first entry disposes moved captures.
table.clear(trace)
local fresh = Tasks.newScope(enqueue)
local unstarted = fresh.spawn({ run = function(_: Tasks.Context): never error("unexpected entry") end,
	drop = function() mark("drop") end })
start(fresh.close)
run()
assert(unstarted.await().tag == "Cancelled")
expect("drop")

-- A cancelled owner in join remains suspended until its child's successful
-- engine call completes. Late submissions return their actual capture owner.
table.clear(trace)
local parent = Tasks.newScope(enqueue)
local scope = Tasks.newScope(enqueue)
local copied = scope.spawner()
local call, release = heldEngine()
local admitted = copied.submit({ run = function(ctx: Tasks.Context)
	return ctx.engine(call, function(_: string) error("unexpected abandonment") end)
end, drop = noop })
assert(admitted.tag == "Ok")
local owner = parent.spawn({ run = function(ctx: Tasks.Context)
	ctx.defer(function() mark("owner cleanup") end)
	scope.join()
	mark("after join")
	return nil
end, drop = noop })
run()
local work: Tasks.Work<boolean> = { run = function(_: Tasks.Context): boolean error("late work ran") end, drop = function() mark("sender disposed") end }
local rejected = copied.submit(work)
assert(rejected.tag == "Err" and rejected.work == work and #ready == 0)
rejected.work.drop()
start(function() parent.close(); mark("closed") end)
run()
expect("engine held,sender disposed")
release()
run()
expect("engine held,sender disposed,lease acquired,owner cleanup,closed")
local outcome = admitted.completion.await()
assert(outcome.tag == "Done" and outcome.value == "lease")
assert(owner.await().tag == "Cancelled")

-- A normal signal can arrive before registration returns or after suspension.
for _, synchronous in {false, true} do
	for _, throws in {false, true} do
		table.clear(trace)
		local target = Tasks.newScope(enqueue)
		local signal = noop
		local child = target.spawn({run = function(ctx: Tasks.Context)
			ctx.defer(function() mark("cleanup") end)
			ctx.wait(function(wake)
				signal = wake
				if synchronous then wake() end
				return function()
					mark("disconnect")
					wake() -- a reentrant signal during disposal
					if throws then error("disconnect failed", 0) end
				end
			end)
			mark("continued")
			return 42
		end, drop = function() mark("drop") end})
		run()
		signal()
		run()
		signal()
		assert(#ready == 0)
		local waitOutcome = child.await()
		if throws then
			assert(waitOutcome.tag == "Panicked" and waitOutcome.panic.cause == "disconnect failed")
			expect("disconnect,cleanup,drop")
		else
			assert(waitOutcome.tag == "Done" and waitOutcome.value == 42)
			expect("disconnect,continued,cleanup,drop")
		end
	end
end

-- Registration can fail before or after a signal. A retained callback is inert.
for _, synchronous in {false, true} do
	table.clear(trace)
	local broken = Tasks.newScope(enqueue)
	local signal = noop
	local failed = broken.spawn({ run = function(ctx: Tasks.Context)
		ctx.own(function() mark("dispose"); error("dispose failed", 0) end)
		ctx.wait(function(wake): Step
			signal = wake
			if synchronous then wake() end
			error("registration failed", 0)
		end)
		return nil
	end, drop = function() mark("drop") end })
	run()
	signal()
	assert(#ready == 0)
	local failure = failed.await()
	assert(failure.tag == "Panicked" and failure.panic.cause == "registration failed")
	assert(#failure.panic.attached == 1 and failure.panic.attached[1].cause == "dispose failed")
	expect("dispose,drop")
end

-- Exercise compiler-produced functions through the same FIFO as the ABI cases.
local compiled = require("./compiled")
compiled["$setTaskHost"](Tasks.host(enqueue))
local function invoke(body: () -> true, check: (boolean, any) -> ())
    local settled = false
    local thread = start(function()
        local ok, why = pcall(body)
        check(ok, why)
        settled = true
    end)
    assert(not settled and coroutine.status(thread) == "suspended")
    run()
    assert(settled and coroutine.status(thread) == "dead")
end
invoke(function() return compiled.joined(7) end, function(ok, why) assert(ok, why) end)
invoke(compiled.cancelled, function(ok, why) assert(ok, why) end)
invoke(function() return compiled.joined(8) end, function(ok, why)
    assert(not ok and #why.attached == 1) -- body panic followed by defer panic
end)
invoke(compiled.cleanup_order, function(ok, why)
    assert(not ok and #why.attached == 1)
    local inner = tonumber(string.match(why.cause, "byte (%d+)"))
    local outer = tonumber(string.match(why.attached[1].cause, "byte (%d+)"))
    assert(inner and outer and inner > outer)
end)
invoke(compiled.unwound, function(ok, why)
    assert(not ok and type(why) == "string" and string.find(why, "R0002"))
end)
invoke(compiled.cancel_during_join, function(ok, why)
    -- Only the registered cleanup panics. The assertion after the nested
    -- join would become the primary panic if cancellation missed its checkpoint.
    assert(not ok and type(why) == "table" and #why.attached == 0)
end)

-- A weak-key registry's disposer may itself close over its key. Each way of
-- consuming the ticket must unlink it before invoking user cleanup.
do
    local host = Tasks.host(enqueue)
    local observed: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
    local function cycle()
        host.owned(function(handle)
            observed[handle] = true
            local moved = handle.move()
            observed[moved] = true
            moved.take()()
            return true
        end)
        host.owned(function(handle) observed[handle] = true; handle.close(); return true end)
        host.owned(function(handle) observed[handle] = true; handle.join(); return true end)
        host.owned(function(handle) observed[handle] = true; return true end)
        local record = host.record({}, {}, noop)
        observed[record] = true
        record.drop()
    end
    coroutine.wrap(function()
        for _ = 1, 100 do cycle() end
    end)()
    for _ = 1, 100 do
        local pressure = table.create(1000)
        for i = 1, 1000 do pressure[i] = table.create(64, i) end
    end
    assert(next(observed) == nil, "consumed ownership tickets stayed reachable")
end
