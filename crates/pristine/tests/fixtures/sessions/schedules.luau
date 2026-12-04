--!strict
local policy = require('../../../../../examples/player-sessions/lease')
local mock = require('./mock')
local tasks = require('../../../src/tasks')
local config = {ttl = 10, margin = 2, renewAfter = 4, attempts = 3}
local function setup()
	local m, server, pump = mock.new()
	local a = policy.new(server('A'), config)
	local b = policy.new(server('B'), config)
	return m, a, b, pump
end
local function start(body: () -> ()): thread
	local thread = coroutine.create(body)
	local ok, msg = coroutine.resume(thread)
	assert(ok, tostring(msg))
	return thread
end
local function resume(thread: thread)
	assert(coroutine.status(thread) == 'suspended')
	local ok, msg = coroutine.resume(thread)
	assert(ok, tostring(msg))
end
local function sticky(l: policy.Lease, result: string)
	assert(l.ownership().await(function() error('late observer parked') end) == result)
end

-- Two callbacks propose takeover of the same version. Only B wins.
do
	local m, a, b = setup()
	local first = assert(a.acquire('p'))
	local token = m.inspect('p').token
	m.time = 11
	assert(b.acquire('p') == nil and m.calls['B.acquire'] == 3)
	m.time = 12
	local winner: policy.Lease? = nil
	m.hook = function(name, op, phase)
		if name == 'A' and op == 'acquire' and phase == 'proposed' then winner = assert(b.acquire('p')) end
	end
	assert(a.acquire('p') == nil and winner ~= nil)
	assert(m.inspect('p').token ~= token and not first.isActive())
	assert(not first.saveAndRelease(100) and m.inspect('p').profile == 0)
	assert(m.callbacks['A.acquire'] == 5)
end

-- Authorization before D, engine retry at D, no successor, no timer delivery.
for _, operation in {'save', 'renew', 'release'} do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	m.replay['A.' .. operation] = 1
	m.hook = function(_, op, phase)
		if op == operation and phase == 'proposed' then m.time = 8 end
	end
	if operation == 'save' then assert(not l.saveAndRelease(42))
	elseif operation == 'release' then assert(not l.close())
	else m.time = 4; pump() end
	assert(m.callbacks['A.' .. operation] == 2 and m.inspect('p').expiry == 10 and m.inspect('p').profile == 0)
	assert(not l.isActive() and not l.close())
	sticky(l, 'Lost')
end

-- Renewal committed, but its ack is the first local event at D.
do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	m.hook = function(_, op, phase)
		if op == 'renew' and phase == 'committed' then m.time = 8 end
	end
	m.time = 4
	pump()
	assert(m.inspect('p').expiry == 14 and not l.isActive())
	sticky(l, 'Lost')
	assert(not l.saveAndRelease(88) and not m.calls['A.save'] and not m.calls['A.release'])
end

-- Pause on either side of the final save's linearization point.
for _, pause in {'proposed', 'committed'} do
	local m, a, b = setup()
	local l = assert(a.acquire('p'))
	local successor: policy.Lease? = nil
	m.cache.p = -1
	m.hook = function(name, op, phase)
		if name == 'A' and op == 'save' and phase == pause then
			m.time = 12
			successor = assert(b.acquire('p'))
		end
	end
	assert(not l.saveAndRelease(41)) -- release is fenced even when the save committed
	local expected = if pause == 'committed' then 41 else 0
	assert(assert(successor).readProfile() == expected and m.inspect('p').profile == expected)
	assert(m.callbacks['A.save'] == (if pause == 'committed' then 1 else 2))
end

-- Renew through a suspended save. Rejoin's last bounded attempt reads that save.
do
	local m, a, b, pump = setup()
	local l = assert(a.acquire('p'))
	m.cache.p = 2
	local saver: thread? = nil
	m.hook = function(name, op, phase, n)
		if name == 'A' and op == 'save' and phase == 'proposed' and n == 1 then coroutine.yield() end
		if name == 'B' and op == 'acquire' and phase == 'before' and n == 3 then resume(assert(saver)) end
	end
	saver = start(function() assert(l.saveAndRelease(77)) end)
	for t = 4, 16, 4 do m.time = t; pump() end
	assert(l.isActive() and m.inspect('p').expiry == 26 and m.calls['A.renew'] == 4)
	local nextLease = assert(b.acquire('p'))
	assert(nextLease.readProfile() == 77 and m.cache.p == 2)
	assert(m.callbacks['A.save'] == 2 and m.calls['B.acquire'] == 3 and m.calls['A.release'] == 1)
	assert(l.close() and m.calls['A.release'] == 1)
	sticky(l, 'Released')
end

-- Terminal release failure leaves the row locked through the skew margin.
do
	local m, a, b = setup()
	local l = assert(a.acquire('p'))
	m.faults['A.release'] = 3
	assert(not l.close())
	assert(not l.close() and m.calls['A.release'] == 3)
	assert(not l.saveAndRelease(12) and not m.calls['A.save'])
	sticky(l, 'Released')
	m.time = 11
	assert(not b.acquire('p'))
	m.time = 12
	assert(b.acquire('p') and m.inspect('p').profile == 0)
end

-- A sticky watch parks with the existing task runtime's cancellation-aware wait.
for _, crossing in {'before-check', 'after-check'} do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	local queue: {() -> ()} = {}
	local scope = tasks.newScope(function(step) table.insert(queue, step) end)
	local function drain() while #queue > 0 do assert(table.remove(queue, 1))() end end
	local trace: {string} = {}
	m.hook = function(_, op)
		if op == 'read' then m.time = if crossing == 'before-check' then 8 else 7 end
	end
	scope.spawn({run = function(ctx)
		assert(l.readProfile() == 0)
		if l.isActive() then
			m.time = 8 -- clock movement without a scheduler handoff
			table.insert(trace, 'Some')
			assert(l.ownership().await(ctx.wait) == 'Lost')
			table.insert(trace, 'None')
		end
		assert(not l.close())
		table.insert(trace, 'kick')
		return true
	end, drop = function() end})
	drain()
	pump()
	drain()
	scope.join()
	assert(table.concat(trace, ',') == (if crossing == 'before-check' then 'kick' else 'Some,None,kick'))
	assert(not m.calls['A.release'] and not m.calls['A.save'])
end
-- Bounded faults propagate once at the loader/saver boundary.
for _, fault in {'acquire', 'read', 'save', 'busy'} do
	local m, a, b = setup()
	if fault == 'busy' then assert(b.acquire('p')) end
	if fault == 'read' then m.faults.read = 3 else m.faults['A.' .. fault] = 3 end
	local published, reports = false, 0
	local l, failure = a.acquire('p')
	if l then
		local data, err = l.readProfile()
		if data == nil then
			assert(err == 'Retry' and m.calls.read == 3 and l.close())
			reports += 1
		else
			published = true
			local saved, reason = l.saveAndRelease(data + 1)
			assert(not saved and reason == 'Retry')
			reports += 1
		end
	else
		assert(failure == (if fault == 'busy' then 'Busy' else 'Retry'))
		reports += 1
	end
	assert(reports == 1 and published == (fault == 'save'))
	if fault == 'save' or fault == 'read' then
		assert(m.calls['A.release'] == 1 and not m.inspect('p').token and m.inspect('p').profile == 0)
	else
		assert(m.calls['A.acquire'] == 3 and not m.calls['A.release'])
	end
end

-- Renewal observes a foreign version while its refusal is still in flight.
do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	local profile = assert(l.readProfile())
	local held: thread? = nil
	local wakes = 0
	local waiter: thread? = nil
	waiter = start(function()
		assert(l.ownership().await(function(register)
			register(function() wakes += 1; resume(assert(waiter)) end)
			coroutine.yield()
		end) == 'Lost')
	end)
	m.time = 4
	m.write('p', {profile = 19, token = 'foreign', expiry = 27})
	m.hook = function(_, op, phase)
		if op == 'renew' and phase == 'refused' then
			assert(wakes == 0)
			held = coroutine.running()
			coroutine.yield()
		end
	end
	pump()
	assert(held and wakes == 1 and coroutine.status(assert(waiter)) == 'dead')
	local published: number? = nil
	if l.isActive() then published = profile end
	assert(published == nil and profile == 0)
	sticky(l, 'Lost')
	assert(not l.saveAndRelease(33))
	resume(assert(held))
	m.time = 30
	pump()
	assert(m.calls['A.renew'] == 1 and not m.calls['A.save'] and not m.calls['A.release'])
	assert(m.inspect('p').profile == 19 and m.inspect('p').token == 'foreign')
end

-- A renewal retry during close sees either a successor or our own unlock.
for _, successor in {true, false} do
	local m, a, _, pump = setup()
	local lease = assert(a.acquire('p'))
	local renewal: thread? = nil
	m.hook = function(_, op, phase)
		if op == 'renew' and (phase == 'proposed' or phase == 'refused') then
			renewal = coroutine.running()
			coroutine.yield()
		elseif op == 'release' and phase == (if successor then 'before' else 'committed') then
			coroutine.yield()
		end
	end
	m.time = 4
	pump()
	local closer = start(function() assert(lease.close() == not successor) end)
	if successor then m.write('p', {profile = 19, token = 'successor', expiry = 27}) end
	resume(assert(renewal))
	assert(m.callbacks['A.renew'] == 2 and coroutine.status(assert(renewal)) == 'suspended')
	if successor then sticky(lease, 'Lost') end
	resume(closer)
	resume(assert(renewal))
	sticky(lease, if successor then 'Lost' else 'Released')
	if successor then assert(m.inspect('p').token == 'successor' and m.inspect('p').profile == 19) end
end

-- An intervening write invalidates a proposed release before the local deadline.
do
	local m, a = setup()
	local l = assert(a.acquire('p'))
	m.hook = function(_, op, phase)
		if op == 'release' and phase == 'proposed' then
			m.write('p', {profile = 19, token = 'successor', expiry = 27})
		end
	end
	local ok, err = l.close()
	assert(not ok and err == 'Lost' and m.callbacks['A.release'] == 2)
	assert(m.inspect('p').token == 'successor' and m.inspect('p').profile == 19)
	sticky(l, 'Lost')
end

-- An unacknowledged commit is never replayed or reported as confirmed.
for _, op in {'acquire', 'release', 'save', 'renew'} do
	local m, a, b, pump = setup()
	m.lostAck['A.' .. op] = 1
	local l, err = a.acquire('p')
	if op == 'acquire' then
		assert(l == nil and err == 'Ambiguous')
	else
		local lease = assert(l)
		if op == 'renew' then
			m.time = 4
			pump()
			assert(m.inspect('p').expiry == 14)
		else
			local ok, reason
			if op == 'save' then ok, reason = lease.saveAndRelease(42)
			else ok, reason = lease.close() end
			assert(not ok and reason == 'Ambiguous')
		end
		sticky(lease, 'Lost')
		assert(not lease.isActive() and not lease.close() and not lease.saveAndRelease(99))
	end
	assert(m.calls['A.' .. op] == 1)
	assert((m.calls['A.release'] or 0) == (if op == 'release' then 1 else 0))
	if op ~= 'release' then
		assert(not b.acquire('p'))
		m.time = m.inspect('p').expiry + config.margin
	end
	assert(assert(b.acquire('p')).readProfile() == (if op == 'save' then 42 else 0))
end

-- A definite save failure and an uncertain release share one caller report.
do
	local m, a, b = setup()
	local l = assert(a.acquire('p'))
	m.faults['A.save'] = config.attempts
	m.lostAck['A.release'] = 1
	local ok, err = l.saveAndRelease(42)
	assert(not ok and err == 'Ambiguous' and m.calls['A.save'] == config.attempts)
	local again, reason = l.close()
	assert(not again and reason == 'Ambiguous' and m.calls['A.release'] == 1)
	assert(assert(b.acquire('p')).readProfile() == 0)
end

-- Late first invocation, even with no successor and a remotely valid token.
do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	m.hook = function(_, op, phase)
		if op == 'renew' and phase == 'before' then m.time = 8 end
	end
	m.time = 4
	pump()
	assert(m.callbacks['A.renew'] == 1 and m.inspect('p').expiry == 10)
	sticky(l, 'Lost')
end

-- A callback retry before D must see a changed guard, even when the clock stands still.
do
	local m, a, _, pump = setup()
	local l = assert(a.acquire('p'))
	m.hook = function(_, op, phase)
		if op == 'renew' and phase == 'proposed' then assert(l.close()) end
	end
	m.time = 4
	pump()
	assert(m.callbacks['A.renew'] == 2 and not m.inspect('p').token)
	sticky(l, 'Released')
end

-- Cancellation after acquisition unwinds the owning task and permits immediate rejoin.
do
	local m, a, b = setup()
	local queue: {() -> ()} = {}
	local scope = tasks.newScope(function(step) table.insert(queue, step) end)
	local outcome = scope.spawn({run = function(ctx)
		local l = assert(a.acquire('p'))
		ctx.own(function() assert(l.close()) end)
		ctx.wait(function(_) return function() end end)
		error('cancelled loader resumed past its wait')
		return true
	end, drop = function() end})
	assert(table.remove(queue, 1))()
	local closer = start(scope.close)
	while #queue > 0 do assert(table.remove(queue, 1))() end
	assert(coroutine.status(closer) == 'dead' and outcome.await().tag == 'Cancelled')
	assert(m.calls['A.release'] == 1 and b.acquire('p'))
end
print('session lease schedules passed')
