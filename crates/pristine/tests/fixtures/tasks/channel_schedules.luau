--!strict
local tasks = require("./tasks")
type Step = () -> ()
local ready: {Step} = {}
local function enqueue(f: Step) table.insert(ready, f) end
local function step() assert(table.remove(ready, 1))() end
local host = tasks.host(enqueue)
local function cancelRace(notify: boolean)
	local sender, receiver = host.channel(false)
	local scope = tasks.newScope(enqueue)
	local completion = scope.spawn({run = function(_ctx): never
		receiver.receive()
		error("cancelled receive returned")
	end, drop = function() end})
	step()
	if notify then assert(sender.send(nil)) end
	local close = coroutine.create(scope.close)
	assert(coroutine.resume(close))
	if not notify then assert(sender.send(nil)) end
	assert(sender.send(9))
	while #ready > 0 do step() end
	assert(completion.await().tag == "Cancelled" and coroutine.status(close) == "dead")
	local drained = receiver.finish()
	assert(drained.n == 2 and drained[1] == nil and drained[2] == 9)
	local token = {}
	local ok, returned = sender.send(token)
	assert(not ok and returned == token)
end
cancelRace(true)
cancelRace(false)

-- Cancellation at the forced handoff leaves the 64th ready value in place.
local tx, rx = host.channel(false)
local tx2, rx2 = host.channel(false)
local function nextItem(r: typeof(rx)) assert(r.receive()) end
local scope = tasks.newScope(enqueue)
local count = 0
local done = scope.spawn({run = function(_ctx)
	for n = 1, 64 do
		if n % 2 == 0 then tx.send(n); nextItem(rx)
		else tx2.send(n); nextItem(rx2) end
		count += 1
	end
	return true
end, drop = function() end})
step()
assert(count == 63)
local close = coroutine.create(scope.close)
assert(coroutine.resume(close))
while #ready > 0 do step() end
assert(done.await().tag == "Cancelled" and rx.finish()[1] == 64)
assert(rx2.finish().n == 0)

local compiled = require("./compiled")
local acquired, released = 0, 0
compiled["$setTaskHost"](tasks.host(enqueue, function(_, event)
	if event == "acquired" then acquired += 1 else released += 1 end
end))
assert(compiled.drain_leases() == 379 and acquired == 2 and released == 2)
assert(not pcall(compiled.unwind_leases))
assert(acquired == 4 and released == 4)
compiled.retry_lease()
assert(acquired == 5 and released == 5)

-- A real suspension clears the previous streak. Inline engine calls preserve it.
local function resetCheck(mode: string)
	local sender, receiver = host.channel(false)
	local owner = tasks.newScope(enqueue)
	local completed = false
	local doneReset = owner.spawn({run = function(ctx)
		for n = 1, 63 do sender.send(n); assert(receiver.receive()) end
		if mode == "wait" then
			ctx.wait(function(wake) wake(); return function() end end)
		elseif mode == "blocked" then
			enqueue(function() sender.send(90) end)
			assert(receiver.receive())
		else
			ctx.engine(function()
				if mode == "engine" then
					local thread = coroutine.running()
					enqueue(function() assert(coroutine.resume(thread)) end)
					coroutine.yield()
				end
				return true
			end, function(_) end)
		end
		enqueue(function() assert(completed == (mode ~= "inline")) end)
		sender.send(99)
		assert(receiver.receive())
		completed = true
		return true
	end, drop = function() end})
	while #ready > 0 do step() end
	assert(doneReset.await().tag == "Done" and completed)
	assert(receiver.finish().n == 0)
end
for _, mode in {"wait", "blocked", "engine", "inline"} do resetCheck(mode) end

-- A creator may unwind after moving a receiver into offered work.
-- Rejection preserves both the queued token and its finalizer until Work.drop.
local function rejectedCapture(failCreator: boolean)
	local sealedScope = tasks.newScope(enqueue)
	sealedScope.close()
	local returned: any
	local sender: any
	local disposed = 0
	local ok = pcall(function()
		host.withChannel(false, function(tx, rx)
			sender = tx
			local token = tx.transfer({take = function()
				return function() disposed += 1 end
			end})
			assert(tx.send(token))
			local work = host.captureWork({rx}, function(_, _handles): never
				error("rejected work ran")
			end)
			local admission = sealedScope.spawner().submit(work)
			assert(admission.tag == "Err")
			returned = admission.work
			if failCreator then error("creator unwound") end
			return true
		end)
		return true
	end)
	assert(ok ~= failCreator and disposed == 0)
	assert(sender.send(2))
	returned.drop()
	returned.drop()
	assert(disposed == 1 and not sender.send(3))
end
rejectedCapture(false)
rejectedCapture(true)

-- A moved oneshot sender survives the creator. Its independently moved reader
-- observes abandonment or the sent optional nil, even after the creator exits.
for _, deliver in {false, true} do
	local sender: any
	local reader: any
	host.withChannel(true, function(tx, rx)
		sender, reader = tx.move(), rx.move()
		return true
	end)
	if deliver then assert(sender.send(nil)) end
	sender.drop()
	sender.drop()
	local present, value = reader.receive()
	assert(present == deliver and value == nil)
	reader.drop()
end

-- Dropping the creator's receiver makes a moved oneshot sender return its input.
local capturedSender: any
host.withChannel(true, function(tx, _rx) capturedSender=tx.move(); return true end)
local original = {}
local accepted, payload = capturedSender.send(original)
assert(not accepted and payload == original)

-- Pre-entry cancellation and normal accepted completion share Work.drop.
for _, cancel in {true,false} do
	local owner = tasks.newScope(enqueue)
	local tokenDrops, started = 0, false
	host.withChannel(false, function(tx, rx)
		local token = tx.transfer({take = function() return function() tokenDrops += 1 end end})
		assert(tx.send(token))
		local work = host.captureWork({rx}, function(_, moved)
			started = true
			local present, item = moved[1].receive()
			assert(present)
			moved[1].drop()
			assert(tokenDrops == 0)
			item.close()
			return true
		end)
		owner.spawn(work)
		return true
	end)
	local drain = coroutine.create(if cancel then owner.close else owner.join)
	assert(coroutine.resume(drain))
	while #ready > 0 do step() end
	assert(started ~= cancel and tokenDrops == 1)
end
