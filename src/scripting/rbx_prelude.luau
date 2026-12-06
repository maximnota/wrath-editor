--!nocheck
-- Roblox's script API for imported places, written on top of a few native functions (`N`,
-- see rbx.rs). Every Instance is a scene entity, known by its id; `game` is id 0.

local N = __native
__native = nil

local rawtypeof = typeof
local now = 0          -- seconds since Play
local frame_dt = 1 / 60

-- ============================================================================================
-- errors and printing
-- ============================================================================================

local function text_of(...)
	local parts = table.pack(...)
	for i = 1, parts.n do
		parts[i] = tostring(parts[i])
	end
	return table.concat(parts, " ", 1, parts.n)
end

print = function(...) N.log("info", text_of(...)) end
warn = function(...) N.log("warn", text_of(...)) end

typeof = function(v)
	if type(v) == "table" then
		local mt = getmetatable(v)
		if type(mt) == "table" and rawget(mt, "__type") then
			return mt.__type
		end
	end
	return rawtypeof(v)
end

-- ============================================================================================
-- the scheduler: every script, event handler and task runs in its own coroutine
-- ============================================================================================

local SLEEP = {}   -- yielded by task.wait: wake me later
local PARK = {}    -- yielded while waiting for a signal: whoever fires it wakes me
local sleeping = {}
local deferred = {}
local thread_names = setmetatable({}, { __mode = "k" })

local function report(co, err)
	local where = thread_names[co]
	local trace = debug.traceback(co, tostring(err))
	N.log("error", (where and (where .. ": ") or "") .. trace)
end

local function resume(co, ...)
	local ok, what, arg = coroutine.resume(co, ...)
	if not ok then
		report(co, what)
		return
	end
	if coroutine.status(co) == "dead" then
		return
	end
	if what == SLEEP then
		table.insert(sleeping, { co = co, wake = now + (arg or 0), start = now })
	end
	-- PARK, or user code yielding on its own: it waits for whoever holds it
end

local function spawn_fn(fn, name, ...)
	local co = coroutine.create(fn)
	thread_names[co] = name or thread_names[coroutine.running()]
	resume(co, ...)
	return co
end

local function wait_seconds(seconds)
	local co = coroutine.running()
	if not coroutine.isyieldable() then
		error("Can't wait here: wait only works in scripts and event handlers", 2)
	end
	local elapsed = coroutine.yield(SLEEP, math.max(seconds or 0, 0))
	return elapsed, now
end

task = {}
function task.wait(seconds) return (wait_seconds(seconds)) end
function task.spawn(f, ...)
	if type(f) == "thread" then resume(f, ...) return f end
	return spawn_fn(f, nil, ...)
end
function task.defer(f, ...)
	local co = type(f) == "thread" and f or coroutine.create(f)
	thread_names[co] = thread_names[co] or thread_names[coroutine.running()]
	table.insert(deferred, { co = co, args = table.pack(...) })
	return co
end
function task.delay(seconds, f, ...)
	local args = table.pack(...)
	local co = coroutine.create(function()
		wait_seconds(seconds)
		f(table.unpack(args, 1, args.n))
	end)
	thread_names[co] = thread_names[coroutine.running()]
	resume(co)
	return co
end
function task.cancel(co)
	for i = #sleeping, 1, -1 do
		if sleeping[i].co == co then table.remove(sleeping, i) end
	end
	pcall(coroutine.close, co)
end
function task.synchronize() end
function task.desynchronize() end

wait = function(seconds) return wait_seconds(seconds or 0.03) end
spawn = function(f) task.defer(f) end
delay = function(seconds, f) task.delay(seconds, f) end
tick = function() return os.clock() end
time = function() return now end
elapsedTime = function() return now end
Wait, Spawn, Delay = wait, spawn, delay

-- ============================================================================================
-- signals
-- ============================================================================================

local Connection = { __type = "RBXScriptConnection" }
Connection.__index = Connection
function Connection:Disconnect()
	self.Connected = false
	local list = self.signal.connections
	for i = #list, 1, -1 do
		if list[i] == self then table.remove(list, i) end
	end
end
Connection.disconnect = Connection.Disconnect

local Signal = { __type = "RBXScriptSignal" }
Signal.__index = Signal

local function new_signal(on_connect)
	return setmetatable({ connections = {}, waiting = {}, on_connect = on_connect }, Signal)
end

function Signal:Connect(fn)
	if type(fn) ~= "function" then error("Connect needs a function", 2) end
	local c = setmetatable({ Connected = true, fn = fn, signal = self, name = thread_names[coroutine.running()] }, Connection)
	table.insert(self.connections, c)
	if self.on_connect then self.on_connect() end
	return c
end
Signal.connect = Signal.Connect
function Signal:Once(fn)
	local c
	c = self:Connect(function(...)
		c:Disconnect()
		fn(...)
	end)
	return c
end
function Signal:Wait()
	table.insert(self.waiting, coroutine.running())
	if self.on_connect then self.on_connect() end
	return coroutine.yield(PARK)
end
Signal.wait = Signal.Wait
function Signal:Fire(...)
	for _, c in ipairs(table.clone(self.connections)) do
		if c.Connected then spawn_fn(c.fn, c.name, ...) end
	end
	local waiting = self.waiting
	self.waiting = {}
	for _, co in ipairs(waiting) do resume(co, ...) end
end
function Signal:has_listeners()
	return #self.connections > 0 or #self.waiting > 0
end

-- ============================================================================================
-- data types
-- ============================================================================================

local function immutable(t, k) error(tostring(k) .. " cannot be assigned to", 2) end

-- ---- Vector3 ----
local V3 = { __type = "Vector3" }
local V3m = {}
Vector3 = {}
local function v3(x, y, z) return setmetatable({ X = x, Y = y, Z = z }, V3) end
local function is_v3(v) return getmetatable(v) == V3 end
V3.__index = function(v, k)
	if k == "Magnitude" or k == "magnitude" then return math.sqrt(v.X * v.X + v.Y * v.Y + v.Z * v.Z) end
	if k == "Unit" or k == "unit" then
		local m = math.sqrt(v.X * v.X + v.Y * v.Y + v.Z * v.Z)
		if m == 0 then return v3(0, 0, 0) end
		return v3(v.X / m, v.Y / m, v.Z / m)
	end
	if k == "x" then return v.X elseif k == "y" then return v.Y elseif k == "z" then return v.Z end
	return V3m[k]
end
V3.__newindex = immutable
V3.__add = function(a, b) return v3(a.X + b.X, a.Y + b.Y, a.Z + b.Z) end
V3.__sub = function(a, b) return v3(a.X - b.X, a.Y - b.Y, a.Z - b.Z) end
V3.__mul = function(a, b)
	if type(a) == "number" then return v3(a * b.X, a * b.Y, a * b.Z) end
	if type(b) == "number" then return v3(a.X * b, a.Y * b, a.Z * b) end
	return v3(a.X * b.X, a.Y * b.Y, a.Z * b.Z)
end
V3.__div = function(a, b)
	if type(b) == "number" then return v3(a.X / b, a.Y / b, a.Z / b) end
	if type(a) == "number" then return v3(a / b.X, a / b.Y, a / b.Z) end
	return v3(a.X / b.X, a.Y / b.Y, a.Z / b.Z)
end
V3.__idiv = function(a, b)
	local q = V3.__div(a, b)
	return v3(math.floor(q.X), math.floor(q.Y), math.floor(q.Z))
end
V3.__unm = function(a) return v3(-a.X, -a.Y, -a.Z) end
V3.__eq = function(a, b) return a.X == b.X and a.Y == b.Y and a.Z == b.Z end
V3.__tostring = function(v) return string.format("%g, %g, %g", v.X, v.Y, v.Z) end
function V3m:Dot(o) return self.X * o.X + self.Y * o.Y + self.Z * o.Z end
function V3m:Cross(o) return v3(self.Y * o.Z - self.Z * o.Y, self.Z * o.X - self.X * o.Z, self.X * o.Y - self.Y * o.X) end
function V3m:Lerp(o, t) return v3(self.X + (o.X - self.X) * t, self.Y + (o.Y - self.Y) * t, self.Z + (o.Z - self.Z) * t) end
function V3m:Abs() return v3(math.abs(self.X), math.abs(self.Y), math.abs(self.Z)) end
function V3m:Floor() return v3(math.floor(self.X), math.floor(self.Y), math.floor(self.Z)) end
function V3m:Ceil() return v3(math.ceil(self.X), math.ceil(self.Y), math.ceil(self.Z)) end
function V3m:Sign() return v3(math.sign(self.X), math.sign(self.Y), math.sign(self.Z)) end
function V3m:Min(o) return v3(math.min(self.X, o.X), math.min(self.Y, o.Y), math.min(self.Z, o.Z)) end
function V3m:Max(o) return v3(math.max(self.X, o.X), math.max(self.Y, o.Y), math.max(self.Z, o.Z)) end
function V3m:FuzzyEq(o, e) e = e or 1e-5 return (self - o).Magnitude <= e end
function V3m:Angle(o)
	local d = self:Dot(o) / math.max(self.Magnitude * o.Magnitude, 1e-12)
	return math.acos(math.clamp(d, -1, 1))
end
V3m.lerp, V3m.Dot, V3m.dot, V3m.cross = V3m.Lerp, V3m.Dot, V3m.Dot, V3m.Cross
function Vector3.new(x, y, z) return v3(x or 0, y or 0, z or 0) end
Vector3.zero, Vector3.one = v3(0, 0, 0), v3(1, 1, 1)
Vector3.xAxis, Vector3.yAxis, Vector3.zAxis = v3(1, 0, 0), v3(0, 1, 0), v3(0, 0, 1)
function Vector3.FromNormalId(n)
	local name = type(n) == "table" and n.Name or n
	local map = { Right = v3(1, 0, 0), Left = v3(-1, 0, 0), Top = v3(0, 1, 0), Bottom = v3(0, -1, 0), Back = v3(0, 0, 1), Front = v3(0, 0, -1) }
	return map[name] or v3(0, 0, 0)
end

-- ---- Vector2 ----
local V2 = { __type = "Vector2" }
local V2m = {}
Vector2 = {}
local function v2(x, y) return setmetatable({ X = x, Y = y }, V2) end
V2.__index = function(v, k)
	if k == "Magnitude" then return math.sqrt(v.X * v.X + v.Y * v.Y) end
	if k == "Unit" then local m = math.sqrt(v.X * v.X + v.Y * v.Y) return m == 0 and v2(0, 0) or v2(v.X / m, v.Y / m) end
	if k == "x" then return v.X elseif k == "y" then return v.Y end
	return V2m[k]
end
V2.__newindex = immutable
V2.__add = function(a, b) return v2(a.X + b.X, a.Y + b.Y) end
V2.__sub = function(a, b) return v2(a.X - b.X, a.Y - b.Y) end
V2.__mul = function(a, b)
	if type(a) == "number" then return v2(a * b.X, a * b.Y) end
	if type(b) == "number" then return v2(a.X * b, a.Y * b) end
	return v2(a.X * b.X, a.Y * b.Y)
end
V2.__div = function(a, b) if type(b) == "number" then return v2(a.X / b, a.Y / b) end return v2(a.X / b.X, a.Y / b.Y) end
V2.__unm = function(a) return v2(-a.X, -a.Y) end
V2.__eq = function(a, b) return a.X == b.X and a.Y == b.Y end
V2.__tostring = function(v) return string.format("%g, %g", v.X, v.Y) end
function V2m:Dot(o) return self.X * o.X + self.Y * o.Y end
function V2m:Lerp(o, t) return v2(self.X + (o.X - self.X) * t, self.Y + (o.Y - self.Y) * t) end
function V2m:Cross(o) return self.X * o.Y - self.Y * o.X end
function Vector2.new(x, y) return v2(x or 0, y or 0) end
Vector2.zero, Vector2.one = v2(0, 0), v2(1, 1)
Vector2.xAxis, Vector2.yAxis = v2(1, 0), v2(0, 1)

-- ---- CFrame: a position and a rotation (by rows), like Roblox's ----
local CF = { __type = "CFrame" }
local CFm = {}
CFrame = {}
local function cf(x, y, z, a, b, c, d, e, f, g, h, i)
	return setmetatable({ X = x, Y = y, Z = z, a, b, c, d, e, f, g, h, i }, CF)
end
local function is_cf(v) return getmetatable(v) == CF end
CF.__index = function(m, k)
	if k == "Position" or k == "p" then return v3(m.X, m.Y, m.Z) end
	if k == "LookVector" or k == "lookVector" then return v3(-m[3], -m[6], -m[9]) end
	if k == "RightVector" or k == "XVector" then return v3(m[1], m[4], m[7]) end
	if k == "UpVector" or k == "YVector" then return v3(m[2], m[5], m[8]) end
	if k == "ZVector" then return v3(m[3], m[6], m[9]) end
	if k == "Rotation" then return cf(0, 0, 0, m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9]) end
	if k == "x" then return m.X elseif k == "y" then return m.Y elseif k == "z" then return m.Z end
	return CFm[k]
end
CF.__newindex = immutable
local function rotate(m, x, y, z)
	return m[1] * x + m[2] * y + m[3] * z, m[4] * x + m[5] * y + m[6] * z, m[7] * x + m[8] * y + m[9] * z
end
CF.__mul = function(a, b)
	if is_cf(b) then
		local x, y, z = rotate(a, b.X, b.Y, b.Z)
		local r = {}
		for row = 0, 2 do
			for col = 1, 3 do
				r[row * 3 + col] = a[row * 3 + 1] * b[col] + a[row * 3 + 2] * b[3 + col] + a[row * 3 + 3] * b[6 + col]
			end
		end
		return cf(a.X + x, a.Y + y, a.Z + z, table.unpack(r))
	end
	local x, y, z = rotate(a, b.X, b.Y, b.Z)
	return v3(a.X + x, a.Y + y, a.Z + z)
end
CF.__add = function(a, b) return cf(a.X + b.X, a.Y + b.Y, a.Z + b.Z, a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9]) end
CF.__sub = function(a, b) return cf(a.X - b.X, a.Y - b.Y, a.Z - b.Z, a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9]) end
CF.__eq = function(a, b)
	for i = 1, 9 do if a[i] ~= b[i] then return false end end
	return a.X == b.X and a.Y == b.Y and a.Z == b.Z
end
CF.__tostring = function(m)
	return string.format("%g, %g, %g, %g, %g, %g, %g, %g, %g, %g, %g, %g", m.X, m.Y, m.Z, m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9])
end

local function from_axes(px, py, pz, r, u, b)
	return cf(px, py, pz, r.X, u.X, b.X, r.Y, u.Y, b.Y, r.Z, u.Z, b.Z)
end
local function look_at(pos, target, up)
	up = up or v3(0, 1, 0)
	local forward = (target - pos).Unit
	if forward.Magnitude == 0 then return cf(pos.X, pos.Y, pos.Z, 1, 0, 0, 0, 1, 0, 0, 0, 1) end
	local right = forward:Cross(up)
	if right.Magnitude < 1e-6 then right = forward:Cross(v3(0, 0, 1)) end
	right = right.Unit
	local top = right:Cross(forward).Unit
	return from_axes(pos.X, pos.Y, pos.Z, right, top, -forward)
end
local function from_quat(px, py, pz, qx, qy, qz, qw)
	local n = math.sqrt(qx * qx + qy * qy + qz * qz + qw * qw)
	if n == 0 then n = 1 end
	qx, qy, qz, qw = qx / n, qy / n, qz / n, qw / n
	return cf(px, py, pz,
		1 - 2 * (qy * qy + qz * qz), 2 * (qx * qy - qz * qw), 2 * (qx * qz + qy * qw),
		2 * (qx * qy + qz * qw), 1 - 2 * (qx * qx + qz * qz), 2 * (qy * qz - qx * qw),
		2 * (qx * qz - qy * qw), 2 * (qy * qz + qx * qw), 1 - 2 * (qx * qx + qy * qy))
end
local function to_quat(m)
	local trace = m[1] + m[5] + m[9]
	if trace > 0 then
		local s = math.sqrt(trace + 1) * 2
		return (m[8] - m[6]) / s, (m[3] - m[7]) / s, (m[4] - m[2]) / s, 0.25 * s
	elseif m[1] > m[5] and m[1] > m[9] then
		local s = math.sqrt(1 + m[1] - m[5] - m[9]) * 2
		return 0.25 * s, (m[2] + m[4]) / s, (m[3] + m[7]) / s, (m[8] - m[6]) / s
	elseif m[5] > m[9] then
		local s = math.sqrt(1 + m[5] - m[1] - m[9]) * 2
		return (m[2] + m[4]) / s, 0.25 * s, (m[6] + m[8]) / s, (m[3] - m[7]) / s
	else
		local s = math.sqrt(1 + m[9] - m[1] - m[5]) * 2
		return (m[3] + m[7]) / s, (m[6] + m[8]) / s, 0.25 * s, (m[4] - m[2]) / s
	end
end
local function rx(a) local c, s = math.cos(a), math.sin(a) return cf(0, 0, 0, 1, 0, 0, 0, c, -s, 0, s, c) end
local function ry(a) local c, s = math.cos(a), math.sin(a) return cf(0, 0, 0, c, 0, s, 0, 1, 0, -s, 0, c) end
local function rz(a) local c, s = math.cos(a), math.sin(a) return cf(0, 0, 0, c, -s, 0, s, c, 0, 0, 0, 1) end

function CFrame.new(a, b, c, ...)
	if a == nil then return cf(0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1) end
	if is_v3(a) then
		if is_v3(b) then return look_at(a, b) end
		return cf(a.X, a.Y, a.Z, 1, 0, 0, 0, 1, 0, 0, 0, 1)
	end
	local rest = { ... }
	if #rest == 9 then return cf(a, b, c, table.unpack(rest)) end
	if #rest == 4 then return from_quat(a, b, c, rest[1], rest[2], rest[3], rest[4]) end
	return cf(a, b or 0, c or 0, 1, 0, 0, 0, 1, 0, 0, 0, 1)
end
CFrame.identity = CFrame.new()
function CFrame.lookAt(pos, target, up) return look_at(pos, target, up) end
function CFrame.fromEulerAnglesXYZ(x, y, z) return rx(x or 0) * ry(y or 0) * rz(z or 0) end
CFrame.Angles = CFrame.fromEulerAnglesXYZ
function CFrame.fromEulerAnglesYXZ(x, y, z) return ry(y or 0) * rx(x or 0) * rz(z or 0) end
CFrame.fromOrientation = CFrame.fromEulerAnglesYXZ
function CFrame.fromAxisAngle(axis, angle)
	local u = axis.Unit
	local s = math.sin(angle / 2)
	return from_quat(0, 0, 0, u.X * s, u.Y * s, u.Z * s, math.cos(angle / 2))
end
function CFrame.fromMatrix(pos, right, up, back)
	back = back or right:Cross(up).Unit
	return from_axes(pos.X, pos.Y, pos.Z, right, up, back)
end
function CFrame.lookAlong(pos, direction, up) return look_at(pos, pos + direction, up) end

function CFm:Inverse()
	local m = self
	local t = { m[1], m[4], m[7], m[2], m[5], m[8], m[3], m[6], m[9] }
	local x, y, z = rotate(t, -m.X, -m.Y, -m.Z)
	return cf(x, y, z, table.unpack(t))
end
function CFm:Lerp(goal, alpha)
	local ax, ay, az, aw = to_quat(self)
	local bx, by, bz, bw = to_quat(goal)
	local dot = ax * bx + ay * by + az * bz + aw * bw
	if dot < 0 then bx, by, bz, bw, dot = -bx, -by, -bz, -bw, -dot end
	local qx, qy, qz, qw
	if dot > 0.9995 then
		qx, qy, qz, qw = ax + (bx - ax) * alpha, ay + (by - ay) * alpha, az + (bz - az) * alpha, aw + (bw - aw) * alpha
	else
		local theta = math.acos(dot)
		local s = math.sin(theta)
		local wa, wb = math.sin((1 - alpha) * theta) / s, math.sin(alpha * theta) / s
		qx, qy, qz, qw = ax * wa + bx * wb, ay * wa + by * wb, az * wa + bz * wb, aw * wa + bw * wb
	end
	return from_quat(self.X + (goal.X - self.X) * alpha, self.Y + (goal.Y - self.Y) * alpha, self.Z + (goal.Z - self.Z) * alpha, qx, qy, qz, qw)
end
function CFm:ToWorldSpace(o) return self * o end
function CFm:ToObjectSpace(o) return self:Inverse() * o end
function CFm:PointToWorldSpace(v) return self * v end
function CFm:PointToObjectSpace(v) return self:Inverse() * v end
function CFm:VectorToWorldSpace(v) local x, y, z = rotate(self, v.X, v.Y, v.Z) return v3(x, y, z) end
function CFm:VectorToObjectSpace(v)
	local m = self
	return v3(m[1] * v.X + m[4] * v.Y + m[7] * v.Z, m[2] * v.X + m[5] * v.Y + m[8] * v.Z, m[3] * v.X + m[6] * v.Y + m[9] * v.Z)
end
function CFm:GetComponents() return self.X, self.Y, self.Z, self[1], self[2], self[3], self[4], self[5], self[6], self[7], self[8], self[9] end
CFm.components = CFm.GetComponents
function CFm:ToEulerAnglesXYZ()
	local m = self
	return math.atan2(-m[6], m[9]), math.asin(math.clamp(m[3], -1, 1)), math.atan2(-m[2], m[1])
end
function CFm:ToEulerAnglesYXZ()
	local m = self
	return math.asin(math.clamp(-m[6], -1, 1)), math.atan2(m[3], m[9]), math.atan2(m[4], m[5])
end
CFm.ToOrientation = CFm.ToEulerAnglesYXZ
function CFm:ToAxisAngle()
	local x, y, z, w = to_quat(self)
	local angle = 2 * math.acos(math.clamp(w, -1, 1))
	local s = math.sqrt(1 - w * w)
	if s < 1e-6 then return v3(1, 0, 0), 0 end
	return v3(x / s, y / s, z / s), angle
end
function CFm:Orthonormalize() return self end
CFm.inverse, CFm.lerp, CFm.toWorldSpace, CFm.toObjectSpace = CFm.Inverse, CFm.Lerp, CFm.ToWorldSpace, CFm.ToObjectSpace
CFm.pointToWorldSpace, CFm.pointToObjectSpace = CFm.PointToWorldSpace, CFm.PointToObjectSpace

-- ---- Color3 ----
local C3 = { __type = "Color3" }
local C3m = {}
Color3 = {}
local function c3(r, g, b) return setmetatable({ R = r, G = g, B = b }, C3) end
C3.__index = function(c, k)
	if k == "r" then return c.R elseif k == "g" then return c.G elseif k == "b" then return c.B end
	return C3m[k]
end
C3.__newindex = immutable
C3.__eq = function(a, b) return a.R == b.R and a.G == b.G and a.B == b.B end
C3.__tostring = function(c) return string.format("%g, %g, %g", c.R, c.G, c.B) end
function Color3.new(r, g, b) return c3(r or 0, g or 0, b or 0) end
function Color3.fromRGB(r, g, b) return c3((r or 0) / 255, (g or 0) / 255, (b or 0) / 255) end
function Color3.fromHSV(h, s, v)
	local i = math.floor(h * 6)
	local f = h * 6 - i
	local p, q, t = v * (1 - s), v * (1 - f * s), v * (1 - (1 - f) * s)
	i = i % 6
	if i == 0 then return c3(v, t, p) elseif i == 1 then return c3(q, v, p) elseif i == 2 then return c3(p, v, t)
	elseif i == 3 then return c3(p, q, v) elseif i == 4 then return c3(t, p, v) else return c3(v, p, q) end
end
function Color3.fromHex(hex)
	hex = hex:gsub("#", "")
	return c3(tonumber(hex:sub(1, 2), 16) / 255, tonumber(hex:sub(3, 4), 16) / 255, tonumber(hex:sub(5, 6), 16) / 255)
end
function Color3.toHSV(c)
	local max, min = math.max(c.R, c.G, c.B), math.min(c.R, c.G, c.B)
	local d = max - min
	local h = 0
	if d > 0 then
		if max == c.R then h = ((c.G - c.B) / d) % 6 elseif max == c.G then h = (c.B - c.R) / d + 2 else h = (c.R - c.G) / d + 4 end
		h = h / 6
	end
	return h, max == 0 and 0 or d / max, max
end
C3m.ToHSV = Color3.toHSV
function C3m:Lerp(o, t) return c3(self.R + (o.R - self.R) * t, self.G + (o.G - self.G) * t, self.B + (o.B - self.B) * t) end
function C3m:ToHex() return string.format("%02X%02X%02X", math.floor(self.R * 255 + 0.5), math.floor(self.G * 255 + 0.5), math.floor(self.B * 255 + 0.5)) end
C3m.lerp = C3m.Lerp

-- ---- BrickColor: the common ones ----
local BRICK = {
	[1] = { "White", 242, 243, 243 }, [194] = { "Medium stone grey", 163, 162, 165 }, [199] = { "Dark stone grey", 99, 95, 98 },
	[21] = { "Bright red", 196, 40, 28 }, [23] = { "Bright blue", 13, 105, 172 }, [24] = { "Bright yellow", 245, 205, 48 },
	[26] = { "Black", 27, 42, 53 }, [28] = { "Dark green", 40, 127, 71 }, [37] = { "Bright green", 75, 151, 75 },
	[106] = { "Bright orange", 218, 133, 65 }, [192] = { "Reddish brown", 105, 64, 40 }, [1001] = { "Institutional white", 248, 248, 248 },
	[1003] = { "Really black", 17, 17, 17 }, [1004] = { "Really red", 255, 0, 0 }, [1009] = { "New Yeller", 255, 255, 0 },
	[1010] = { "Really blue", 0, 0, 255 }, [1020] = { "Lime green", 0, 255, 0 }, [1019] = { "Toothpaste", 0, 255, 255 },
	[1032] = { "Hot pink", 255, 0, 191 }, [1005] = { "Deep orange", 255, 176, 0 }, [1013] = { "Cyan", 4, 175, 236 },
	[1015] = { "Magenta", 170, 0, 170 }, [119] = { "Br. yellowish green", 164, 189, 71 }, [5] = { "Brick yellow", 215, 197, 154 },
	[18] = { "Nougat", 204, 142, 105 }, [38] = { "Dark orange", 160, 95, 53 }, [102] = { "Medium blue", 110, 153, 202 },
	[141] = { "Earth green", 39, 70, 45 }, [151] = { "Sand green", 120, 144, 130 }, [217] = { "Brown", 124, 92, 70 },
	[226] = { "Cool yellow", 253, 234, 141 }, [325] = { "Grime", 127, 142, 100 }, [1002] = { "Mid gray", 205, 205, 205 },
	[1006] = { "Alder", 180, 128, 255 }, [1007] = { "Dusty Rose", 163, 75, 75 }, [1008] = { "Olive", 193, 190, 66 },
	[1011] = { "Navy blue", 0, 32, 96 }, [1012] = { "Deep blue", 33, 84, 185 }, [1014] = { "CGA brown", 170, 85, 0 },
	[1016] = { "Pink", 255, 102, 204 }, [1017] = { "Deep orange", 255, 175, 0 }, [1018] = { "Teal", 18, 238, 212 },
	[1021] = { "Camo", 58, 125, 21 }, [1022] = { "Grime", 127, 142, 100 }, [1023] = { "Lavender", 140, 91, 159 },
	[1024] = { "Pastel light blue", 175, 221, 255 }, [1025] = { "Pastel orange", 255, 201, 201 }, [1026] = { "Pastel violet", 177, 167, 255 },
	[1027] = { "Pastel blue-green", 159, 243, 233 }, [1028] = { "Pastel green", 204, 255, 204 }, [1029] = { "Pastel yellow", 255, 255, 204 },
	[1030] = { "Pastel brown", 255, 204, 153 }, [1031] = { "Royal purple", 98, 37, 209 },
}
local brick_by_name = {}
for number, b in pairs(BRICK) do brick_by_name[b[1]] = number end
local BC = { __type = "BrickColor" }
BrickColor = {}
local function brick(number)
	local b = BRICK[number] or BRICK[194]
	return setmetatable({ Number = number, Name = b[1], Color = c3(b[2] / 255, b[3] / 255, b[4] / 255), r = b[2] / 255, g = b[3] / 255, b = b[4] / 255 }, BC)
end
BC.__index = function(b, k) return nil end
BC.__eq = function(a, b) return a.Number == b.Number end
BC.__tostring = function(b) return b.Name end
local function closest_brick(c)
	local best, dist = 194, math.huge
	for number, b in pairs(BRICK) do
		local d = (b[2] / 255 - c.R) ^ 2 + (b[3] / 255 - c.G) ^ 2 + (b[4] / 255 - c.B) ^ 2
		if d < dist then best, dist = number, d end
	end
	return brick(best)
end
function BrickColor.new(v, g, b)
	if type(v) == "number" and g then return closest_brick(c3(v, g, b)) end
	if type(v) == "number" then return brick(v) end
	if type(v) == "string" then return brick(brick_by_name[v] or 194) end
	if getmetatable(v) == C3 then return closest_brick(v) end
	return brick(194)
end
BrickColor.palette = function(i) return brick(194) end
BrickColor.random = function()
	local keys = {}
	for k in pairs(BRICK) do table.insert(keys, k) end
	return brick(keys[math.random(#keys)])
end
for fn, number in pairs({ White = 1, Gray = 194, DarkGray = 199, Black = 26, Red = 21, Yellow = 24, Green = 28, Blue = 23 }) do
	BrickColor[fn] = function() return brick(number) end
end

-- ---- UDim, UDim2, ranges, sequences, rays, TweenInfo, Random ----
local UD = { __type = "UDim" }
UD.__index = UD
UD.__add = function(a, b) return UDim.new(a.Scale + b.Scale, a.Offset + b.Offset) end
UD.__sub = function(a, b) return UDim.new(a.Scale - b.Scale, a.Offset - b.Offset) end
UD.__eq = function(a, b) return a.Scale == b.Scale and a.Offset == b.Offset end
UDim = { new = function(s, o) return setmetatable({ Scale = s or 0, Offset = o or 0 }, UD) end }
local UD2 = { __type = "UDim2" }
UD2.__index = function(u, k)
	if k == "Width" then return u.X elseif k == "Height" then return u.Y end
	if k == "Lerp" then return function(self, g, t) return UDim2.new(self.X.Scale + (g.X.Scale - self.X.Scale) * t, self.X.Offset + (g.X.Offset - self.X.Offset) * t, self.Y.Scale + (g.Y.Scale - self.Y.Scale) * t, self.Y.Offset + (g.Y.Offset - self.Y.Offset) * t) end end
end
UD2.__add = function(a, b) return UDim2.new(a.X.Scale + b.X.Scale, a.X.Offset + b.X.Offset, a.Y.Scale + b.Y.Scale, a.Y.Offset + b.Y.Offset) end
UD2.__sub = function(a, b) return UDim2.new(a.X.Scale - b.X.Scale, a.X.Offset - b.X.Offset, a.Y.Scale - b.Y.Scale, a.Y.Offset - b.Y.Offset) end
UD2.__eq = function(a, b) return a.X == b.X and a.Y == b.Y end
UDim2 = {}
function UDim2.new(xs, xo, ys, yo)
	if getmetatable(xs) == UD then return setmetatable({ X = xs, Y = xo }, UD2) end
	return setmetatable({ X = UDim.new(xs, xo), Y = UDim.new(ys, yo) }, UD2)
end
function UDim2.fromScale(x, y) return UDim2.new(x, 0, y, 0) end
function UDim2.fromOffset(x, y) return UDim2.new(0, x, 0, y) end

NumberRange = { new = function(a, b) return setmetatable({ Min = a, Max = b or a }, { __type = "NumberRange" }) end }
NumberSequenceKeypoint = { new = function(t, v, e) return setmetatable({ Time = t, Value = v, Envelope = e or 0 }, { __type = "NumberSequenceKeypoint" }) end }
ColorSequenceKeypoint = { new = function(t, c) return setmetatable({ Time = t, Value = c }, { __type = "ColorSequenceKeypoint" }) end }
-- a sequence: one value all along, from one value to another, or keypoints
local NumberSequenceMT = { __type = "NumberSequence" }
NumberSequence = { new = function(a, b)
	if type(a) == "table" then return setmetatable({ Keypoints = a }, NumberSequenceMT) end
	return setmetatable({ Keypoints = { NumberSequenceKeypoint.new(0, a or 0), NumberSequenceKeypoint.new(1, b or a or 0) } }, NumberSequenceMT)
end }
local ColorSequenceMT = { __type = "ColorSequence" }
ColorSequence = { new = function(a, b)
	if type(a) == "table" and a[1] ~= nil then return setmetatable({ Keypoints = a }, ColorSequenceMT) end
	return setmetatable({ Keypoints = { ColorSequenceKeypoint.new(0, a), ColorSequenceKeypoint.new(1, b or a) } }, ColorSequenceMT)
end }
PhysicalProperties = { new = function(...) return setmetatable({ ... }, { __type = "PhysicalProperties" }) end }
Rect = { new = function(a, b, c, d) return setmetatable({ Min = v2(a or 0, b or 0), Max = v2(c or 0, d or 0) }, { __type = "Rect" }) end }
Region3 = { new = function(a, b) return setmetatable({ CFrame = CFrame.new((a + b) / 2), Size = (b - a):Abs() }, { __type = "Region3" }) end }
Ray = { new = function(o, d) return setmetatable({ Origin = o, Direction = d, Unit = { Origin = o, Direction = d.Unit } }, { __type = "Ray" }) end }

local RandomMT = { __type = "Random" }
RandomMT.__index = RandomMT
function RandomMT:NextNumber(a, b) a, b = a or 0, b or 1 return a + math.random() * (b - a) end
function RandomMT:NextInteger(a, b) return math.random(a, b) end
function RandomMT:NextUnitVector() local v repeat v = v3(math.random() * 2 - 1, math.random() * 2 - 1, math.random() * 2 - 1) until v.Magnitude > 0.01 and v.Magnitude <= 1 return v.Unit end
function RandomMT:Shuffle(t) for i = #t, 2, -1 do local j = math.random(i) t[i], t[j] = t[j], t[i] end end
function RandomMT:Clone() return setmetatable({}, RandomMT) end
Random = { new = function(seed) if seed then math.randomseed(seed) end return setmetatable({}, RandomMT) end }

-- ---- Enum: any Enum.Type.Item works; items compare by identity ----
local enum_items = {}
local EnumItemMT = { __type = "EnumItem" }
EnumItemMT.__index = function(item, k) if k == "IsA" then return function(self, t) return self.EnumType == t or tostring(self.EnumType) == tostring(t) end end end
EnumItemMT.__tostring = function(i) return "Enum." .. i.EnumTypeName .. "." .. i.Name end
local EnumTypeMT = { __type = "Enum" }
EnumTypeMT.__tostring = function(t) return rawget(t, "__name") end
EnumTypeMT.__index = function(t, name)
	if name == "GetEnumItems" then
		return function(self)
			local list = {}
			for _, item in pairs(enum_items[rawget(self, "__name")] or {}) do table.insert(list, item) end
			table.sort(list, function(a, b) return a.Value < b.Value end)
			return list
		end
	end
	if name == "FromName" then return function(self, n) return self[n] end end
	local type_name = rawget(t, "__name")
	local items = enum_items[type_name]
	if not items then items = {} enum_items[type_name] = items end
	local item = items[name]
	if not item then
		local count = 0
		for _ in pairs(items) do count += 1 end
		item = setmetatable({ Name = name, Value = count, EnumType = t, EnumTypeName = type_name }, EnumItemMT)
		items[name] = item
	end
	return item
end
local enum_types = {}
Enum = setmetatable({}, {
	__index = function(_, type_name)
		local t = enum_types[type_name]
		if not t then
			t = setmetatable({ __name = type_name }, EnumTypeMT)
			enum_types[type_name] = t
		end
		return t
	end,
	__type = "Enums",
})
-- a few Roblox enums whose numbers scripts compare against
for i, n in ipairs({ "Linear", "Sine", "Back", "Quad", "Quart", "Quint", "Bounce", "Elastic", "Exponential", "Circular", "Cubic" }) do local _ = Enum.EasingStyle[n] end
for _, n in ipairs({ "In", "Out", "InOut" }) do local _ = Enum.EasingDirection[n] end

local function enum_name(v)
	if type(v) == "table" and getmetatable(v) == EnumItemMT then return v.Name end
	return v
end

-- fonts: a family, weight and style
local function font_weight_item(w)
	local names = { [100] = "Thin", [200] = "ExtraLight", [300] = "Light", [400] = "Regular", [500] = "Medium", [600] = "SemiBold", [700] = "Bold", [800] = "ExtraBold", [900] = "Heavy" }
	return Enum.FontWeight[names[math.clamp(math.floor((tonumber(w) or 400) / 100 + 0.5) * 100, 100, 900)]]
end
local FontMT = { __type = "Font" }
FontMT.__index = FontMT
FontMT.__eq = function(a, b) return a.Family == b.Family and a.Weight == b.Weight and a.Style == b.Style end
Font = {}
function Font.new(family, weight, style)
	return setmetatable({ Family = family, Weight = weight or Enum.FontWeight.Regular, Style = style or Enum.FontStyle.Normal, Bold = false }, FontMT)
end
function Font.fromEnum(font) return Font.new("rbxasset://fonts/families/" .. tostring(enum_name(font)) .. ".json") end
function Font.fromName(name, weight, style) return Font.new("rbxasset://fonts/families/" .. name .. ".json", weight, style) end
function Font.fromId(id, weight, style) return Font.new("rbxassetid://" .. tostring(id), weight, style) end

TweenInfo = {
	new = function(time, style, direction, repeats, reverses, delay_time)
		return setmetatable({
			Time = time or 1,
			EasingStyle = style or Enum.EasingStyle.Quad,
			EasingDirection = direction or Enum.EasingDirection.Out,
			RepeatCount = repeats or 0,
			Reverses = reverses or false,
			DelayTime = delay_time or 0,
		}, { __type = "TweenInfo" })
	end,
}

-- ============================================================================================
-- Instances
-- ============================================================================================

local GAME = 0
local Inst = { __type = "Instance" }
local proxies = setmetatable({}, { __mode = "v" })
local props = {}      -- id -> properties only scripts know about
local signals = {}    -- id -> event name -> Signal
local attributes = {}
local methods = {}
local game_service
local special = {}    -- class -> getters/setters for properties of that class
local sound_moved     -- (id): an instance moved: sounds in it start or stop (set with the sounds)
local players_id, player_id, character_id, humanoid_id, root_part_id
-- the player joins on the first frame, after the scripts first run (as on a Roblox server)
local player_joined_yet = false

-- the one player and their character, as soon as they exist (scripts start before the first frame)
local function know_player()
	if not player_id then
		local p, character, humanoid, root = N.player()
		if p then
			player_id, character_id, humanoid_id, root_part_id = p, character, humanoid, root
			players_id = N.parent(p)
		end
	end
	return player_id
end

local function wrap(id)
	if id == nil then return nil end
	local p = proxies[id]
	if not p then
		p = setmetatable({ __id = id }, Inst)
		proxies[id] = p
	end
	return p
end
-- the player's character, with its HumanoidRootPart as PrimaryPart like Roblox's
local function character()
	if not character_id then return nil end
	props[character_id] = props[character_id] or {}
	if props[character_id].PrimaryPart == nil and root_part_id then
		props[character_id].PrimaryPart = wrap(root_part_id)
	end
	return wrap(character_id)
end
local function id_of(v)
	if type(v) == "table" and getmetatable(v) == Inst then return rawget(v, "__id") end
	return nil
end
local function check(v, what)
	local id = id_of(v)
	if not id then error((what or "Expected an Instance") .. ", got " .. typeof(v), 3) end
	return id
end

local class_parents = {
	Part = "BasePart", SpawnLocation = "Part", WedgePart = "BasePart", CornerWedgePart = "BasePart", TrussPart = "BasePart",
	MeshPart = "BasePart", UnionOperation = "BasePart", NegateOperation = "BasePart", Seat = "Part", VehicleSeat = "BasePart",
	BasePart = "PVInstance", Model = "PVInstance", Workspace = "Model", PVInstance = "Instance",
	Script = "BaseScript", LocalScript = "Script", BaseScript = "LuaSourceContainer", ModuleScript = "LuaSourceContainer",
	IntValue = "ValueBase", NumberValue = "ValueBase", StringValue = "ValueBase", BoolValue = "ValueBase", ObjectValue = "ValueBase",
	Vector3Value = "ValueBase", CFrameValue = "ValueBase", Color3Value = "ValueBase", BrickColorValue = "ValueBase", RayValue = "ValueBase",
	PointLight = "Light", SpotLight = "Light", SurfaceLight = "Light",
	Players = "Instance", Player = "Instance", Humanoid = "Instance", Folder = "Instance",
	ScreenGui = "LayerCollector", BillboardGui = "LayerCollector", SurfaceGui = "LayerCollector", LayerCollector = "GuiBase2d",
	Frame = "GuiObject", TextLabel = "GuiObject", TextButton = "GuiButton", ImageButton = "GuiButton", ImageLabel = "GuiObject",
	TextBox = "GuiObject", ScrollingFrame = "GuiObject", GuiButton = "GuiObject", GuiObject = "GuiBase2d",
}
local function is_a(class, wanted)
	while class do
		if class == wanted then return true end
		class = class_parents[class]
	end
	return wanted == "Instance"
end

local VALUE_DEFAULTS = {
	IntValue = 0, NumberValue = 0, StringValue = "", BoolValue = false, ObjectValue = nil,
	Vector3Value = Vector3.zero, CFrameValue = CFrame.identity, Color3Value = Color3.new(), BrickColorValue = BrickColor.new(194),
}
local PROP_DEFAULTS = {
	BasePart = { Velocity = Vector3.zero, AssemblyLinearVelocity = Vector3.zero, AssemblyAngularVelocity = Vector3.zero, Reflectance = 0, Locked = false, Massless = false, Shape = Enum.PartType.Block },
	Model = { PrimaryPart = nil },
	Sound = { Volume = 0.5, Playing = false, Looped = false, SoundId = "", TimePosition = 0, PlaybackSpeed = 1, IsPlaying = false, RollOffMinDistance = 10, RollOffMaxDistance = 10000, TimeLength = 0 },
	ClickDetector = { MaxActivationDistance = 32 },
	ProximityPrompt = { ActionText = "Interact", ObjectText = "", MaxActivationDistance = 10, HoldDuration = 0, KeyboardKeyCode = Enum.KeyCode.E, Enabled = true },
	Player = { UserId = 1, DisplayName = "Player1", AccountAge = 365, MembershipType = Enum.MembershipType.None, Team = nil, Neutral = true, RespawnLocation = nil },
	Humanoid = { DisplayName = "Player1", Sit = false, PlatformStand = false, AutoRotate = true, HipHeight = 0, UseJumpPower = true, JumpHeight = 7.2, MoveDirection = Vector3.zero, FloorMaterial = Enum.Material.Plastic, RigType = Enum.HumanoidRigType.R6 },
	Workspace = { Gravity = 196.2, FallenPartsDestroyHeight = -500, StreamingEnabled = false },
}
local function default_of(class, key)
	if key == "Value" and VALUE_DEFAULTS[class] ~= nil then return VALUE_DEFAULTS[class] end
	local c = class
	while c do
		local d = PROP_DEFAULTS[c]
		if d and d[key] ~= nil then return d[key] end
		c = class_parents[c]
	end
	return nil
end

local EVENTS = {
	Changed = true, ChildAdded = true, ChildRemoved = true, DescendantAdded = true, DescendantRemoving = true,
	Destroying = true, AncestryChanged = true, AttributeChanged = true,
	Touched = true, TouchEnded = true,
	Died = true, HealthChanged = true, Running = true, Jumping = true, StateChanged = true, MoveToFinished = true, FreeFalling = true,
	Climbing = true, GettingUp = true, Swimming = true, Seated = true, PlatformStanding = true, Ragdoll = true, FallingDown = true,
	Strafing = true, StateEnabledChanged = true, AnimationPlayed = true, ApplyDescriptionFinished = true,
	MouseButton1Up = true, MouseButton2Click = true, MouseButton2Down = true, MouseButton2Up = true, MouseEnter = true,
	MouseLeave = true, MouseMoved = true, MouseWheelForward = true, MouseWheelBackward = true, FocusLost = true, Focused = true,
	ReturnPressedFromOnScreenKeyboard = true, DidLoop = true, KeyframeReached = true,
	ChildRemoving = true,
	PlayerAdded = true, PlayerRemoving = true, CharacterAdded = true, CharacterRemoving = true, CharacterAppearanceLoaded = true, Chatted = true,
	Heartbeat = true, Stepped = true, RenderStepped = true, PreSimulation = true, PostSimulation = true, PreRender = true, PreAnimation = true,
	InputBegan = true, InputEnded = true, InputChanged = true, JumpRequest = true,
	MouseClick = true, RightMouseClick = true, MouseHoverEnter = true, MouseHoverLeave = true,
	Triggered = true, TriggerEnded = true, PromptButtonHoldBegan = true, PromptButtonHoldEnded = true, PromptShown = true, PromptHidden = true,
	Close = true, Event = true, OnServerEvent = true, OnClientEvent = true, Completed = true, Activated = true, MouseButton1Click = true, MouseButton1Down = true,
	Equipped = true, Unequipped = true, Ended = true, Played = true, Stopped = true, Loaded = true,
}

local touch_listeners = {}
local function get_signal(id, name)
	local list = signals[id]
	if not list then list = {} signals[id] = list end
	local s = list[name]
	if not s then
		local on_connect = nil
		if name == "Touched" or name == "TouchEnded" then
			on_connect = function()
				if not touch_listeners[id] then
					touch_listeners[id] = true
					N.listen_touch(id)
				end
			end
		end
		s = new_signal(on_connect)
		list[name] = s
	end
	return s
end
local function fire(id, name, ...)
	local list = signals[id]
	local s = list and list[name]
	if s then s:Fire(...) end
end
local function prop_signal(id, prop)
	return get_signal(id, "Changed:" .. prop)
end

local function children_ids(id) return N.children(id) end

-- a property or attribute the place was saved with (see the "prop" native)
local function decode(kind, ...)
	if kind == nil then return nil end
	if kind == "value" then return (...) end
	if kind == "Vector3" then return v3(...) end
	if kind == "Vector2" then return v2(...) end
	if kind == "Color3" then return c3(...) end
	if kind == "BrickColor" then return BrickColor.new(c3(...)) end
	if kind == "CFrame" then return cf(...) end
	if kind == "UDim" then return UDim.new(...) end
	if kind == "UDim2" then return UDim2.new(...) end
	if kind == "NumberRange" then return NumberRange.new(...) end
	if kind == "Enum" then
		local type_name, item = ...
		return Enum[type_name][item]
	end
	if kind == "Instance" then return wrap((...)) end
	if kind == "Font" then
		local family, weight, style = ...
		return Font.new(family, font_weight_item(weight), Enum.FontStyle[style or "Normal"])
	end
	if kind == "Rect" then return Rect.new(...) end
	if kind == "ColorSequence" then
		local v, points = table.pack(...), {}
		for i = 1, v.n - 3, 4 do table.insert(points, ColorSequenceKeypoint.new(v[i], c3(v[i + 1], v[i + 2], v[i + 3]))) end
		return ColorSequence.new(points)
	end
	if kind == "NumberSequence" then
		local v, points = table.pack(...), {}
		for i = 1, v.n - 2, 3 do table.insert(points, NumberSequenceKeypoint.new(v[i], v[i + 1], v[i + 2])) end
		return NumberSequence.new(points)
	end
	return nil
end
local function saved_attributes(id)
	local a = attributes[id]
	if not a then
		a = {}
		for _, name in ipairs(N.attribute_names(id)) do
			a[name] = decode(N.prop(id, name, true))
		end
		attributes[id] = a
	end
	return a
end
local function class_of(id) return N.class(id) end

-- ---- converting the scene's numbers to Roblox values ----
local function get_native(id, key)
	if key == "Position" then local x, y, z = N.get(id, key) if x then return v3(x, y, z) end
	elseif key == "Size" then local x, y, z = N.get(id, key) if x then return v3(x, y, z) end
	elseif key == "CFrame" then
		local t = table.pack(N.get(id, "CFrame"))
		if t.n == 12 then return cf(table.unpack(t, 1, 12)) end
	elseif key == "Orientation" or key == "Rotation" then
		local t = table.pack(N.get(id, "CFrame"))
		if t.n == 12 then
			local x, y, z = cf(table.unpack(t, 1, 12)):ToOrientation()
			return v3(math.deg(x), math.deg(y), math.deg(z))
		end
	elseif key == "Color" then local r, g, b = N.get(id, key) if r then return c3(r, g, b) end
	elseif key == "BrickColor" then local r, g, b = N.get(id, "Color") if r then return closest_brick(c3(r, g, b)) end
	elseif key == "Material" then local m = N.get(id, key) if m then return Enum.Material[m] end
	elseif key == "Transparency" or key == "Anchored" or key == "CanCollide" or key == "CanTouch" or key == "CastShadow"
		or key == "Disabled" or key == "Enabled" or key == "Brightness" or key == "Range" then
		return N.get(id, key)
	end
	return nil
end
-- properties Wrath keeps in the entity itself, and the type each has there (a GUI object's Size
-- is a UDim2 and its Rotation a number: those are ordinary properties instead)
local NATIVE = {
	Position = "Vector3", Size = "Vector3", CFrame = "CFrame", Orientation = "Vector3", Rotation = "Vector3", Color = "Color3",
	BrickColor = "BrickColor", Material = "EnumItem", Transparency = "number", Anchored = "boolean", CanCollide = "boolean",
	CanTouch = "boolean", CastShadow = "boolean", Disabled = "boolean", Enabled = "boolean", Brightness = "number", Range = "number",
}
local function set_native(id, key, v)
	if key == "Position" then N.set(id, key, v.X, v.Y, v.Z)
	elseif key == "Size" then N.set(id, key, v.X, v.Y, v.Z)
	elseif key == "CFrame" then N.set(id, key, v:GetComponents())
	elseif key == "Orientation" or key == "Rotation" then
		local p = get_native(id, "Position")
		local r = CFrame.fromOrientation(math.rad(v.X), math.rad(v.Y), math.rad(v.Z))
		N.set(id, "CFrame", (CFrame.new(p) * r):GetComponents())
	elseif key == "Color" then N.set(id, key, v.R, v.G, v.B)
	elseif key == "BrickColor" then local c = v.Color N.set(id, "Color", c.R, c.G, c.B)
	elseif key == "Material" then N.set(id, key, enum_name(v))
	else N.set(id, key, v) end
end

-- ---- class-specific properties ----
special.Humanoid = {
	get = function(id, key)
		if id ~= humanoid_id then return nil end
		if key == "Health" or key == "MaxHealth" or key == "WalkSpeed" or key == "JumpPower" then return N.humanoid_get(key) end
		if key == "RootPart" then return wrap(root_part_id) end
		if key == "SeatPart" then return nil end
	end,
	set = function(id, key, v)
		if id ~= humanoid_id then return false end
		if key == "Health" or key == "MaxHealth" or key == "WalkSpeed" or key == "JumpPower" then
			local before = N.humanoid_get("Health")
			N.humanoid_set(key, v)
			local after = N.humanoid_get("Health")
			if after ~= before then
				fire(id, "HealthChanged", after)
				if after <= 0 and before > 0 then fire(id, "Died") end
			end
			return true
		end
		if key == "Jump" and v then return true end
		return false
	end,
}
special.Player = {
	get = function(id, key)
		if key == "Character" then return id == player_id and character() or nil end
		if key == "Name" then return N.name(id) end
	end,
	set = function(id, key, v)
		if key == "RespawnLocation" then
			props[id] = props[id] or {}
			props[id].RespawnLocation = v
			if v then N.set_spawn(check(v)) end
			return true
		end
		if key == "Character" then return true end
		return false
	end,
}
special.Players = {
	get = function(id, key)
		if key == "LocalPlayer" then return wrap(know_player()) end
		if key == "RespawnTime" then return N.humanoid_get("RespawnTime") end
		if key == "MaxPlayers" then return 1 end
		if key == "CharacterAutoLoads" then return true end
	end,
	set = function(id, key, v)
		if key == "RespawnTime" then N.humanoid_set("RespawnTime", v) return true end
		return false
	end,
}
special.Lighting = {
	get = function(id, key)
		if key == "ClockTime" then return N.lighting_get(key) end
		if key == "TimeOfDay" then
			local t = N.lighting_get("ClockTime")
			local h = math.floor(t)
			local m = math.floor((t - h) * 60)
			local s = math.floor(((t - h) * 60 - m) * 60)
			return string.format("%02d:%02d:%02d", h, m, s)
		end
		if key == "FogEnd" or key == "FogStart" or key == "GeographicLatitude" or key == "GlobalShadows" or key == "ExposureCompensation" then return N.lighting_get(key) end
		if key == "FogColor" or key == "Ambient" or key == "OutdoorAmbient" then local r, g, b = N.lighting_get(key) return c3(r, g, b) end
		if key == "Brightness" then return 2 end
	end,
	set = function(id, key, v)
		if key == "ClockTime" or key == "FogEnd" or key == "FogStart" or key == "GeographicLatitude" or key == "ExposureCompensation" then N.lighting_set(key, v) return true end
		if key == "GlobalShadows" then N.lighting_set(key, v and 1 or 0) return true end
		if key == "TimeOfDay" then
			local h, m, s = tostring(v):match("(%d+):?(%d*):?(%d*)")
			N.lighting_set("ClockTime", (tonumber(h) or 0) + (tonumber(m) or 0) / 60 + (tonumber(s) or 0) / 3600)
			return true
		end
		if key == "FogColor" or key == "Ambient" or key == "OutdoorAmbient" then N.lighting_set(key, v.R, v.G, v.B) return true end
		return false
	end,
}
special.Camera = {
	get = function(id, key)
		if key == "ViewportSize" then return v2(N.viewport()) end
		if key == "FieldOfView" then return 70 end
		if key == "CameraType" then return Enum.CameraType.Custom end
		if key == "CameraSubject" then know_player() return wrap(humanoid_id) end
		if key == "Focus" then return get_native(id, "CFrame") end
	end,
	set = function() return false end,
}
-- the DataModel (game): this place, running on this computer
local closing = {}
special.DataModel = {
	get = function(id, key)
		if key == "PlaceId" or key == "GameId" or key == "CreatorId" or key == "PlaceVersion" then return 0 end
		if key == "JobId" then return "" end
		if key == "CreatorType" then return Enum.CreatorType.User end
		if key == "PrivateServerId" then return "" end
		if key == "PrivateServerOwnerId" then return 0 end
		if key == "Name" then return "Game" end
	end,
	set = function() return false end,
}
methods.BindToClose = function(self, fn) table.insert(closing, fn) end
methods.IsLoaded = function() return true end

local function special_for(class)
	while class do
		if special[class] then return special[class] end
		class = class_parents[class]
	end
end

local SERVICE_NAMES = {
	Workspace = true, Players = true, Lighting = true, ReplicatedStorage = true, ReplicatedFirst = true, ServerStorage = true,
	ServerScriptService = true, StarterGui = true, StarterPack = true, StarterPlayer = true, Teams = true, SoundService = true,
	Chat = true, TextChatService = true, RunService = true, TweenService = true, UserInputService = true, Debris = true,
	CollectionService = true, HttpService = true, MarketplaceService = true,
}
Inst.__index = function(self, key)
	local id = rawget(self, "__id")
	local m = methods[key]
	if m then return m end
	if EVENTS[key] then return get_signal(id, key) end
	if key == "Name" then return N.name(id) end
	if key == "ClassName" then return class_of(id) end
	if key == "Parent" then return wrap(N.parent(id)) end
	if key == "Archivable" then return true end
	local class = class_of(id)
	local sp = special_for(class)
	if sp then
		local v = sp.get(id, key)
		if v ~= nil then return v end
	end
	local own = props[id]
	if own and own[key] ~= nil then return own[key] end
	if own == nil or own[key] == nil then
		local saved = decode(N.prop(id, key, false))
		if saved ~= nil then
			props[id] = own or {}
			props[id][key] = saved
			return saved
		end
	end
	if NATIVE[key] and not (is_a(class, "GuiBase2d") or is_a(class, "UIComponent")) then
		local v = get_native(id, key)
		if v ~= nil then return v end
	end
	-- game.Lighting, game.Players...: services by name
	if id == GAME and type(key) == "string" and SERVICE_NAMES[key] then return game_service(key) end
	-- children by name, after properties (like Roblox)
	for _, child in ipairs(children_ids(id)) do
		if N.name(child) == key then return wrap(child) end
	end
	local d = default_of(class, key)
	if d ~= nil then return d end
	if class == "Workspace" and key == "CurrentCamera" then
		for _, c in ipairs(children_ids(GAME)) do if class_of(c) == "Camera" then return wrap(c) end end
	end
	return nil
end

Inst.__newindex = function(self, key, value)
	local id = rawget(self, "__id")
	if key == "Parent" then
		local before = N.parent(id)
		local parent = value and check(value, "Parent must be an Instance or nil") or nil
		if parent == id then error("Attempt to set " .. N.name(id) .. " as its own parent", 2) end
		N.set_parent(id, parent)
		sound_moved(id)
		if before then fire(before, "ChildRemoved", self) end
		if parent then fire(parent, "ChildAdded", self) end
		fire(id, "AncestryChanged", self, value)
		return
	end
	if key == "Name" then
		N.set_name(id, tostring(value))
	else
		local class = class_of(id)
		local sp = special_for(class)
		if not (sp and sp.set(id, key, value)) then
			local kind = NATIVE[key]
			if kind and (is_a(class, "GuiBase2d") or is_a(class, "UIComponent")) then kind = nil end
			local fits = kind and (typeof(value) == kind or (kind == "EnumItem" and type(value) == "string"))
			if fits and N.get(id, key == "BrickColor" and "Color" or (key == "Orientation" or key == "Rotation") and "CFrame" or key) ~= nil then
				set_native(id, key, value)
			else
				props[id] = props[id] or {}
				props[id][key] = value
			end
		end
		if is_a(class, "ValueBase") and key == "Value" then
			fire(id, "Changed", value)
			fire(id, "Changed:Value", value)
			return
		end
	end
	fire(id, "Changed", key)
	fire(id, "Changed:" .. key)
end
Inst.__eq = function(a, b) return rawget(a, "__id") == rawget(b, "__id") end
Inst.__tostring = function(self) return N.name(rawget(self, "__id")) end

-- ---- Instance methods ----
function methods:FindFirstChild(name, recursive)
	local id = check(self)
	for _, child in ipairs(children_ids(id)) do
		if N.name(child) == name then return wrap(child) end
	end
	if recursive then
		for _, child in ipairs(children_ids(id)) do
			local found = methods.FindFirstChild(wrap(child), name, true)
			if found then return found end
		end
	end
	return nil
end
function methods:FindFirstChildOfClass(class)
	for _, child in ipairs(children_ids(check(self))) do
		if class_of(child) == class then return wrap(child) end
	end
end
function methods:FindFirstChildWhichIsA(class, recursive)
	local id = check(self)
	for _, child in ipairs(children_ids(id)) do
		if is_a(class_of(child), class) then return wrap(child) end
	end
	if recursive then
		for _, child in ipairs(children_ids(id)) do
			local found = methods.FindFirstChildWhichIsA(wrap(child), class, true)
			if found then return found end
		end
	end
end
function methods:FindFirstDescendant(name) return methods.FindFirstChild(self, name, true) end
function methods:FindFirstAncestor(name)
	local p = N.parent(check(self))
	while p do
		if N.name(p) == name then return wrap(p) end
		p = N.parent(p)
	end
end
function methods:FindFirstAncestorOfClass(class)
	local p = N.parent(check(self))
	while p do
		if class_of(p) == class then return wrap(p) end
		p = N.parent(p)
	end
end
function methods:FindFirstAncestorWhichIsA(class)
	local p = N.parent(check(self))
	while p do
		if is_a(class_of(p), class) then return wrap(p) end
		p = N.parent(p)
	end
end
function methods:WaitForChild(name, timeout)
	local id = check(self)
	local start = now
	local warned = false
	while true do
		local found = methods.FindFirstChild(self, name)
		if found then return found end
		if timeout and now - start >= timeout then return nil end
		if not warned and not timeout and now - start > 5 then
			warned = true
			warn("Infinite yield possible on '" .. methods.GetFullName(self) .. ":WaitForChild(\"" .. tostring(name) .. "\")'")
		end
		if not N.exists(id) then return nil end
		wait_seconds(0)
	end
end
function methods:GetChildren()
	local list = {}
	for i, child in ipairs(children_ids(check(self))) do list[i] = wrap(child) end
	return list
end
function methods:GetDescendants()
	local list = {}
	local function walk(id)
		for _, child in ipairs(children_ids(id)) do
			table.insert(list, wrap(child))
			walk(child)
		end
	end
	walk(check(self))
	return list
end
function methods:IsA(class) return is_a(class_of(check(self)), class) end
function methods:IsDescendantOf(other)
	local target = check(other)
	local p = N.parent(check(self))
	while p do
		if p == target then return true end
		p = N.parent(p)
	end
	return false
end
function methods:IsAncestorOf(other) return methods.IsDescendantOf(other, self) end
function methods:Destroy()
	local id = check(self)
	if id == GAME then return end
	local parent = N.parent(id)
	if props[id] and props[id].IsPlaying then N.sound_stop(id) end
	fire(id, "Destroying")
	for _, d in ipairs(methods.GetDescendants(self)) do
		local did = rawget(d, "__id")
		if props[did] and props[did].IsPlaying then N.sound_stop(did) end
		signals[did] = nil
		props[did] = nil
	end
	N.destroy(id)
	if parent then fire(parent, "ChildRemoved", self) end
	signals[id] = nil
	props[id] = nil
end
methods.Remove = methods.Destroy
function methods:ClearAllChildren()
	for _, child in ipairs(methods.GetChildren(self)) do methods.Destroy(child) end
end
function methods:Clone()
	local id = check(self)
	local copy = N.clone(id)
	if not copy then return nil end
	-- copy what only scripts know about, child by child
	local function copy_props(from, to)
		if props[from] then props[to] = table.clone(props[from]) end
		if attributes[from] then attributes[to] = table.clone(attributes[from]) end
		local a, b = children_ids(from), children_ids(to)
		for i = 1, math.min(#a, #b) do copy_props(a[i], b[i]) end
	end
	copy_props(id, copy)
	return wrap(copy)
end
function methods:GetFullName()
	local parts = {}
	local id = check(self)
	while id and id ~= GAME do
		table.insert(parts, 1, N.name(id))
		id = N.parent(id)
	end
	return table.concat(parts, ".")
end
function methods:GetAttribute(name) return saved_attributes(check(self))[name] end
function methods:SetAttribute(name, value)
	local id = check(self)
	saved_attributes(id)[name] = value
	fire(id, "AttributeChanged", name)
	fire(id, "Attribute:" .. name)
end
function methods:GetAttributes() return table.clone(saved_attributes(check(self))) end
function methods:GetAttributeChangedSignal(name) return get_signal(check(self), "Attribute:" .. name) end
function methods:GetPropertyChangedSignal(prop) return prop_signal(check(self), prop) end
function methods:AddTag(tag) N.set_tag(check(self), tag, true) end
function methods:RemoveTag(tag) N.set_tag(check(self), tag, false) end
function methods:HasTag(tag) return table.find(N.tags(check(self)), tag) ~= nil end
function methods:GetTags() return N.tags(check(self)) end
function methods:GetDebugId() return tostring(check(self)) end
function methods:IsPropertyModified() return false end

-- models and parts
local function model_parts(self)
	local list = {}
	for _, d in ipairs(methods.GetDescendants(self)) do
		if methods.IsA(d, "BasePart") then table.insert(list, d) end
	end
	return list
end
function methods:GetPivot()
	local id = check(self)
	if is_a(class_of(id), "BasePart") then return get_native(id, "CFrame") end
	know_player()
	if id == character_id and root_part_id then return get_native(root_part_id, "CFrame") end
	local primary = self.PrimaryPart
	if primary then return primary.CFrame end
	-- a model's pivot, once known, is kept (as Roblox keeps WorldPivot) and moves with PivotTo
	local kept = props[id] and props[id].__pivot
	if kept then return kept end
	local x, y, z = N.parts_middle(id)
	local pivot = x and CFrame.new(x, y, z) or CFrame.identity
	props[id] = props[id] or {}
	props[id].__pivot = pivot
	return pivot
end
function methods:PivotTo(target)
	local id = check(self)
	if is_a(class_of(id), "BasePart") then
		set_native(id, "CFrame", target)
		return
	end
	local pivot = methods.GetPivot(self)
	local delta = target * pivot:Inverse()
	know_player()
	if id == character_id and root_part_id then
		-- the character is one body: moving its root part teleports it (the limbs follow)
		set_native(root_part_id, "CFrame", delta * get_native(root_part_id, "CFrame"))
		return
	end
	N.move_parts(id, delta:GetComponents())
	if not self.PrimaryPart then
		props[id] = props[id] or {}
		props[id].__pivot = target
	end
end
methods.SetPrimaryPartCFrame = methods.PivotTo
function methods:GetPrimaryPartCFrame() return methods.GetPivot(self) end
function methods:MoveTo(position)
	local id = check(self)
	if class_of(id) == "Humanoid" then
		-- walking to a point isn't simulated: arrive at once
		task.defer(function() fire(id, "MoveToFinished", true) end)
		return
	end
	local pivot = methods.GetPivot(self)
	methods.PivotTo(self, pivot - pivot.Position + position)
end
function methods:TranslateBy(offset) methods.PivotTo(self, methods.GetPivot(self) + offset) end
function methods:GetBoundingBox()
	local parts = model_parts(self)
	if #parts == 0 then return CFrame.identity, Vector3.zero end
	local lo, hi = Vector3.new(math.huge, math.huge, math.huge), Vector3.new(-math.huge, -math.huge, -math.huge)
	for _, p in ipairs(parts) do
		local half = p.Size / 2
		lo = lo:Min(p.Position - half)
		hi = hi:Max(p.Position + half)
	end
	return CFrame.new((lo + hi) / 2), hi - lo
end
function methods:GetExtentsSize() local _, size = methods.GetBoundingBox(self) return size end
function methods:BreakJoints() end
function methods:MakeJoints() end
function methods:GetMass() local s = self.Size return s.X * s.Y * s.Z * 0.7 end
function methods:GetTouchingParts() return {} end
function methods:ApplyImpulse() end
function methods:ApplyAngularImpulse() end
function methods:SetNetworkOwner() end
function methods:GetNetworkOwner() return nil end
function methods:CanSetNetworkOwnership() return true end
function methods:GetConnectedParts() return { self } end
function methods:GetJoints() return {} end
function methods:ScaleTo() end
function methods:GetScale() return 1 end

-- humanoids
function methods:TakeDamage(amount)
	local id = check(self)
	if id == humanoid_id then
		self.Health = math.max(N.humanoid_get("Health") - amount, 0)
	end
end
function methods:ChangeState(state)
	if enum_name(state) == "Dead" then self.Health = 0 end
end
function methods:GetState()
	if N.humanoid_get("Health") <= 0 then return Enum.HumanoidStateType.Dead end
	return Enum.HumanoidStateType.Running
end
function methods:SetStateEnabled() end
function methods:GetStateEnabled() return true end
function methods:UnequipTools() end
function methods:EquipTool() end
function methods:GetAccessories() return {} end
function methods:AddAccessory() end
function methods:RemoveAccessories() end
function methods:ApplyDescription() end
function methods:GetAppliedDescription() return Instance.new("HumanoidDescription") end
function methods:GetLimb() return Enum.Limb.Unknown end
function methods:Move() end
local Track = {}
Track.__index = Track
function Track:Play() self.IsPlaying = true end
function Track:Stop() self.IsPlaying = false self.Stopped:Fire() end
function Track:AdjustSpeed(s) self.Speed = s end
function Track:AdjustWeight() end
function Track:GetMarkerReachedSignal() return new_signal() end
function Track:GetTimeOfKeyframe() return 0 end
function methods:LoadAnimation(animation)
	return setmetatable({ Animation = animation, IsPlaying = false, Length = 1, Speed = 1, Looped = false, TimePosition = 0,
		Stopped = new_signal(), Ended = new_signal(), DidLoop = new_signal(), KeyframeReached = new_signal() }, Track)
end
function methods:GetPlayingAnimationTracks() return {} end

-- players
function methods:GetPlayers()
	if player_joined_yet and know_player() then return { wrap(player_id) } end
	return {}
end
function methods:GetPlayerFromCharacter(model)
	know_player()
	if model and id_of(model) == character_id then return wrap(player_id) end
	return nil
end
function methods:GetPlayerByUserId(user) if user == 1 then return wrap(player_id) end end
function methods:GetUserIdFromNameAsync() return 1 end
function methods:GetNameFromUserIdAsync() return "Player1" end
function methods:GetUserThumbnailAsync() return "", true end
function methods:Kick(message)
	warn("Kicked: " .. tostring(message or ""))
end
function methods:LoadCharacter() N.respawn() end
function methods:GetMouse()
	local mouse = {}
	mouse.Button1Down, mouse.Button1Up, mouse.Button2Down, mouse.Button2Up, mouse.Move, mouse.Idle, mouse.KeyDown, mouse.KeyUp =
		new_signal(), new_signal(), new_signal(), new_signal(), new_signal(), new_signal(), new_signal(), new_signal()
	return setmetatable(mouse, { __index = function(_, k)
		local x, y = N.mouse()
		if k == "X" then return x elseif k == "Y" then return y end
		if k == "Hit" then return CFrame.new(root_part_id and get_native(root_part_id, "Position") or Vector3.zero) end
		if k == "Target" then return nil end
		if k == "UnitRay" then return Ray.new(Vector3.zero, Vector3.new(0, 0, -1)) end
	end })
end
function methods:IsInGroup() return false end
function methods:GetRankInGroup() return 0 end
function methods:GetRoleInGroup() return "Guest" end
function methods:IsFriendsWith() return false end
function methods:HasAppearanceLoaded() return true end
function methods:GetJoinData() return {} end

-- scripts
function methods:GetService(name) return game_service(name) end
methods.service = methods.GetService
function methods:FindService(name) return game_service(name) end

-- events, functions, values
function methods:Fire(...) fire(check(self), "Event", ...) end
function methods:Invoke(...)
	local f = props[check(self)] and props[check(self)].OnInvoke
	if f then return f(...) end
end
function methods:FireServer(...) fire(check(self), "OnServerEvent", wrap(player_id), ...) end
function methods:FireClient(_, ...) fire(check(self), "OnClientEvent", ...) end
function methods:FireAllClients(...) fire(check(self), "OnClientEvent", ...) end
function methods:InvokeServer(...)
	local f = props[check(self)] and props[check(self)].OnServerInvoke
	if f then return f(wrap(player_id), ...) end
end
function methods:InvokeClient(_, ...)
	local f = props[check(self)] and props[check(self)].OnClientInvoke
	if f then return f(...) end
end

-- sounds: played by the editor from the project's copy of the file (imported into Roblox/Sounds)
local sound_started = {} -- sound id -> when it started, and from where, for TimePosition
local function sound_prop(id, key)
	return wrap(id)[key]
end
local function play_sound(id, from)
	props[id] = props[id] or {}
	props[id].Playing, props[id].IsPlaying = true, true
	from = from or 0
	sound_started[id] = { now, from }
	local volume = tonumber(sound_prop(id, "Volume")) or 0.5
	local speed = tonumber(sound_prop(id, "PlaybackSpeed")) or 1
	local near = tonumber(sound_prop(id, "RollOffMinDistance")) or 10
	local far = tonumber(sound_prop(id, "RollOffMaxDistance")) or 10000
	N.sound_play(id, tostring(sound_prop(id, "SoundId") or ""), volume, speed, sound_prop(id, "Looped") == true, from, near, far)
	fire(id, "Played", sound_prop(id, "SoundId"))
end
local function stop_sound(id, event)
	props[id] = props[id] or {}
	local was = props[id].IsPlaying
	props[id].Playing, props[id].IsPlaying = false, false
	sound_started[id] = nil
	N.sound_stop(id)
	if was and event then fire(id, event, sound_prop(id, "SoundId")) end
end
local function sound_position(id)
	local started = sound_started[id]
	if not started then return (props[id] and props[id].TimePosition) or 0 end
	return started[2] + (now - started[1]) * (tonumber(sound_prop(id, "PlaybackSpeed")) or 1)
end
special.Sound = {
	get = function(id, key)
		if key == "TimePosition" then return sound_position(id) end
		if key == "IsPaused" then return not (props[id] and props[id].IsPlaying) end
	end,
	set = function(id, key, v)
		props[id] = props[id] or {}
		if key == "Playing" then
			if v and not props[id].IsPlaying then play_sound(id) elseif not v and props[id].IsPlaying then stop_sound(id, "Paused") end
			return true
		end
		props[id][key] = v
		if props[id].IsPlaying then
			if key == "Volume" or key == "PlaybackSpeed" then
				N.sound_set(id, tonumber(sound_prop(id, "Volume")) or 0.5, tonumber(sound_prop(id, "PlaybackSpeed")) or 1)
			elseif key == "SoundId" or key == "Looped" then
				play_sound(id, sound_position(id))
			elseif key == "TimePosition" then
				play_sound(id, tonumber(v) or 0)
			end
		end
		return true
	end,
}
-- the editor says which sounds finished
local function step_sounds()
	for _, id in ipairs(N.sound_ended()) do
		if props[id] and props[id].IsPlaying then
			props[id].Playing, props[id].IsPlaying = false, false
			sound_started[id] = nil
			fire(id, "Ended", sound_prop(id, "SoundId"))
		end
	end
end
-- where sounds are heard: the world, SoundService, the player's GUI (not storage)
local function audible(id)
	local p = N.parent(id)
	while p do
		local class = class_of(p)
		if class == "Workspace" or class == "SoundService" or class == "PlayerGui" then return true end
		if class == "DataModel" then return false end
		p = N.parent(p)
	end
	return false
end
sound_moved = function(id)
	local list = { wrap(id) }
	if #N.children(id) > 0 then for _, d in ipairs(methods.GetDescendants(wrap(id))) do table.insert(list, d) end end
	for _, d in ipairs(list) do
		local did = rawget(d, "__id")
		if class_of(did) == "Sound" then
			local here = audible(did)
			local playing = props[did] and props[did].IsPlaying
			if here and not playing and sound_prop(did, "Playing") == true then
				play_sound(did, 0)
			elseif not here and playing then
				N.sound_stop(did)
				props[did].IsPlaying = false
				sound_started[did] = nil
			end
		end
	end
end
-- sounds saved playing start when the game does, as in Roblox
local function start_playing_sounds()
	for _, root in ipairs({ workspace, game:GetService("SoundService") }) do
		for _, d in ipairs(root:GetDescendants()) do
			if d.ClassName == "Sound" and d.Playing == true then play_sound(check(d)) end
		end
	end
end

function methods:Play()
	play_sound(check(self), 0)
end
function methods:Stop()
	local id = check(self)
	stop_sound(id, "Stopped")
	props[id].TimePosition = 0
end
function methods:Pause()
	local id = check(self)
	local at = sound_position(id)
	stop_sound(id, "Paused")
	props[id].TimePosition = at
end
function methods:Resume()
	local id = check(self)
	play_sound(id, (props[id] and props[id].TimePosition) or 0)
	fire(id, "Resumed")
end
function methods:Emit(count)
	N.particle_emit(check(self), math.max(0, math.floor(tonumber(count) or 16)))
end
-- emitters' settings scripts change reach the particles drawn
special.ParticleEmitter = {
	get = function() return nil end,
	set = function(id, key, v)
		if type(v) == "boolean" or type(v) == "number" then
			N.particle_set(id, key, v)
		elseif type(v) == "table" and v.Min ~= nil then
			N.particle_set(id, key, { v.Min, v.Max })
		elseif type(v) == "table" and v.Keypoints and v.Keypoints[1] and type(v.Keypoints[1].Value) == "number" then
			local flat = {}
			for _, k in ipairs(v.Keypoints) do
				table.insert(flat, k.Time) table.insert(flat, k.Value) table.insert(flat, k.Envelope or 0)
			end
			N.particle_set(id, key, flat)
		end
		return false
	end,
}
function methods:Clear() end

-- ============================================================================================
-- Instance.new, game, workspace, services
-- ============================================================================================

local PART_CLASSES = { Part = true, SpawnLocation = true, WedgePart = true, CornerWedgePart = true, TrussPart = true, MeshPart = true, UnionOperation = true, Seat = true, VehicleSeat = true }
Instance = {}
function Instance.new(class, parent)
	if type(class) ~= "string" then error("Instance.new needs a class name", 2) end
	local id = N.create(class)
	local inst = wrap(id)
	if class == "Model" or class == "Folder" then end
	if parent then inst.Parent = parent end
	return inst
end
function Instance.fromExisting(other) return methods.Clone(other) end

game = wrap(GAME)
local service_cache = {}
local SERVICE_ALIASES = { Workspace = "Workspace" }
game_service = function(name)
	local cached = service_cache[name]
	if cached and N.exists(rawget(cached, "__id")) then return cached end
	local id = N.service(SERVICE_ALIASES[name] or name)
	local s = wrap(id)
	service_cache[name] = s
	return s
end
Game = game
workspace = game_service("Workspace")
Workspace = workspace

-- services' members that are functions, beyond the Instance ones
local function service_methods(name, list)
	for k, f in pairs(list) do
		methods[k] = methods[k] or f
	end
end

-- RunService
local run_service = game_service("RunService")
service_methods("RunService", {
	IsServer = function() return true end,
	IsClient = function() return true end,
	IsStudio = function() return true end,
	IsRunning = function() return true end,
	IsRunMode = function() return false end,
	IsEdit = function() return false end,
	BindToRenderStep = function(self, name, priority, fn)
		local c = get_signal(rawget(run_service, "__id"), "RenderStepped"):Connect(fn)
		props.__render_steps = props.__render_steps or {}
		props.__render_steps[name] = c
	end,
	UnbindFromRenderStep = function(self, name)
		local list = props.__render_steps
		if list and list[name] then list[name]:Disconnect() list[name] = nil end
	end,
})

-- UserInputService and ContextActionService
local KEYS = {
	"A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
	"Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
	"Space", "Return", "Escape", "Tab", "Backspace", "LeftShift", "RightShift", "LeftControl", "RightControl", "LeftAlt", "RightAlt",
	"Up", "Down", "Left", "Right", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "Delete", "Insert", "Home", "End", "PageUp", "PageDown",
}
local DIGITS = { Zero = "0", One = "1", Two = "2", Three = "3", Four = "4", Five = "5", Six = "6", Seven = "7", Eight = "8", Nine = "9" }
local KEY_NAMES = { LeftControl = "leftctrl", RightControl = "rightctrl", Return = "return" }
local function engine_key(name) return DIGITS[name] or KEY_NAMES[name] or name end
local uis = game_service("UserInputService")
local cas = game_service("ContextActionService")
local actions = {}
local gui_focused = false
service_methods("UserInputService", {
	IsKeyDown = function(self, key) return (N.key(engine_key(enum_name(key)))) end,
	IsMouseButtonPressed = function(self, button)
		local _, _, left, _, right = N.mouse()
		local n = enum_name(button)
		return (n == "MouseButton1" and left) or (n == "MouseButton2" and right) or false
	end,
	GetMouseLocation = function() local x, y = N.mouse() return v2(x, y) end,
	GetKeysPressed = function()
		local list = {}
		for _, k in ipairs(KEYS) do if N.key(engine_key(k)) then table.insert(list, { KeyCode = Enum.KeyCode[k], UserInputType = Enum.UserInputType.Keyboard }) end end
		return list
	end,
	GetFocusedTextBox = function() return nil end,
	GetLastInputType = function() return Enum.UserInputType.Keyboard end,
	GetConnectedGamepads = function() return {} end,
	GetGamepadConnected = function() return false end,
	GetMouseDelta = function() return v2(0, 0) end,
	BindAction = function(self, name, fn, touch_button, ...)
		actions[name] = { fn = fn, keys = { ... } }
	end,
	BindActionAtPriority = function(self, name, fn, touch_button, priority, ...)
		actions[name] = { fn = fn, keys = { ... } }
	end,
	UnbindAction = function(self, name) actions[name] = nil end,
	UnbindAllActions = function() actions = {} end,
	SetTitle = function() end, SetImage = function() end, SetPosition = function() end, SetDescription = function() end,
	GetButton = function() return nil end,
})
local uis_props = { MouseEnabled = true, KeyboardEnabled = true, TouchEnabled = false, GamepadEnabled = false, AccelerometerEnabled = false,
	GyroscopeEnabled = false, VREnabled = false, MouseBehavior = Enum.MouseBehavior.Default, MouseIconEnabled = true }
props[rawget(uis, "__id")] = uis_props

-- TweenService
local tween_service = game_service("TweenService")
local tweens = {}
local function ease(style, direction, t)
	style, direction = enum_name(style), enum_name(direction)
	local function e_in(x)
		if style == "Linear" then return x
		elseif style == "Sine" then return 1 - math.cos(x * math.pi / 2)
		elseif style == "Quad" then return x * x
		elseif style == "Cubic" then return x * x * x
		elseif style == "Quart" then return x ^ 4
		elseif style == "Quint" then return x ^ 5
		elseif style == "Exponential" then return x == 0 and 0 or 2 ^ (10 * x - 10)
		elseif style == "Circular" then return 1 - math.sqrt(1 - x * x)
		elseif style == "Back" then local c = 1.70158 return (c + 1) * x ^ 3 - c * x * x
		elseif style == "Elastic" then
			if x == 0 or x == 1 then return x end
			return -(2 ^ (10 * x - 10)) * math.sin((x * 10 - 10.75) * (2 * math.pi) / 3)
		elseif style == "Bounce" then
			local function out(y)
				if y < 1 / 2.75 then return 7.5625 * y * y
				elseif y < 2 / 2.75 then y -= 1.5 / 2.75 return 7.5625 * y * y + 0.75
				elseif y < 2.5 / 2.75 then y -= 2.25 / 2.75 return 7.5625 * y * y + 0.9375
				else y -= 2.625 / 2.75 return 7.5625 * y * y + 0.984375 end
			end
			return 1 - out(1 - x)
		end
		return x * x
	end
	if direction == "In" then return e_in(t)
	elseif direction == "InOut" then
		if t < 0.5 then return e_in(t * 2) / 2 end
		return 1 - e_in((1 - t) * 2) / 2
	end
	return 1 - e_in(1 - t)
end
local function lerp_value(a, b, t)
	local kind = typeof(a)
	if kind == "number" then return a + (b - a) * t
	elseif kind == "Vector3" or kind == "Vector2" or kind == "Color3" or kind == "CFrame" or kind == "UDim2" then return a:Lerp(b, t)
	elseif kind == "UDim" then return UDim.new(a.Scale + (b.Scale - a.Scale) * t, a.Offset + (b.Offset - a.Offset) * t)
	end
	return t < 1 and a or b
end
local TweenMT = { __type = "Instance" }
TweenMT.__index = TweenMT
function TweenMT:Play()
	if self.PlaybackState == Enum.PlaybackState.Playing then return end
	self.start = {}
	for k in pairs(self.goals) do self.start[k] = self.Instance[k] end
	self.elapsed = -self.TweenInfo.DelayTime
	self.repeats = 0
	self.backwards = false
	self.PlaybackState = Enum.PlaybackState.Playing
	tweens[self] = true
end
function TweenMT:Pause() tweens[self] = nil self.PlaybackState = Enum.PlaybackState.Paused end
function TweenMT:Cancel() tweens[self] = nil self.PlaybackState = Enum.PlaybackState.Cancelled self.Completed:Fire(Enum.PlaybackState.Cancelled) end
function TweenMT:Destroy() tweens[self] = nil end
local function step_tweens(dt)
	for tween in pairs(tweens) do
		local info = tween.TweenInfo
		tween.elapsed += dt
		if tween.elapsed >= 0 then
			local t = info.Time > 0 and math.clamp(tween.elapsed / info.Time, 0, 1) or 1
			local alpha = ease(info.EasingStyle, info.EasingDirection, tween.backwards and 1 - t or t)
			if N.exists(rawget(tween.Instance, "__id")) then
				for k, goal in pairs(tween.goals) do
					tween.Instance[k] = lerp_value(tween.start[k], goal, alpha)
				end
			else
				tweens[tween] = nil
			end
			if t >= 1 then
				if info.Reverses and not tween.backwards then
					tween.backwards = true
					tween.elapsed = 0
				elseif info.RepeatCount < 0 or tween.repeats < info.RepeatCount then
					tween.repeats += 1
					tween.backwards = false
					tween.elapsed = -info.DelayTime
				else
					tweens[tween] = nil
					tween.PlaybackState = Enum.PlaybackState.Completed
					tween.Completed:Fire(Enum.PlaybackState.Completed)
				end
			end
		end
	end
end
service_methods("TweenService", {
	Create = function(self, instance, info, goals)
		return setmetatable({ Instance = instance, TweenInfo = info, goals = goals, PlaybackState = Enum.PlaybackState.Begin, Completed = new_signal() }, TweenMT)
	end,
	GetValue = function(self, alpha, style, direction) return ease(style, direction, alpha) end,
})

-- Debris, CollectionService, HttpService, DataStoreService, MarketplaceService, others
service_methods("Debris", {
	AddItem = function(self, item, lifetime)
		task.delay(lifetime or 10, function() if id_of(item) and N.exists(id_of(item)) then item:Destroy() end end)
	end,
})
local tag_added, tag_removed = {}, {}
service_methods("CollectionService", {
	GetTagged = function(self, tag)
		local list = {}
		for i, id in ipairs(N.tagged(tag)) do list[i] = wrap(id) end
		return list
	end,
	GetInstanceAddedSignal = function(self, tag) tag_added[tag] = tag_added[tag] or new_signal() return tag_added[tag] end,
	GetInstanceRemovedSignal = function(self, tag) tag_removed[tag] = tag_removed[tag] or new_signal() return tag_removed[tag] end,
	GetAllTags = function() return {} end,
})
local AddTag, RemoveTag = methods.AddTag, methods.RemoveTag
methods.AddTag = function(self, inst, tag)
	if tag == nil then return AddTag(self, inst) end -- part:AddTag(tag)
	AddTag(inst, tag)
	if tag_added[tag] then tag_added[tag]:Fire(inst) end
end
methods.RemoveTag = function(self, inst, tag)
	if tag == nil then return RemoveTag(self, inst) end
	RemoveTag(inst, tag)
	if tag_removed[tag] then tag_removed[tag]:Fire(inst) end
end
local HasTag = methods.HasTag
methods.HasTag = function(self, inst, tag)
	if tag == nil then return HasTag(self, inst) end
	return HasTag(inst, tag)
end
local GetTags = methods.GetTags
methods.GetTags = function(self, inst)
	if inst == nil then return GetTags(self) end
	return GetTags(inst)
end
service_methods("HttpService", {
	JSONEncode = function(self, v) return N.json_encode(v) end,
	JSONDecode = function(self, s) return N.json_decode(s) end,
	GenerateGUID = function(self, braces)
		local g = N.guid()
		if braces == false then return g end
		return "{" .. g .. "}"
	end,
	UrlEncode = function(self, s) return (tostring(s):gsub("[^%w%-_%.~]", function(c) return string.format("%%%02X", string.byte(c)) end)) end,
	GetAsync = function() error("Wrath doesn't make web requests from Roblox scripts yet", 2) end,
	PostAsync = function() error("Wrath doesn't make web requests from Roblox scripts yet", 2) end,
	RequestAsync = function() error("Wrath doesn't make web requests from Roblox scripts yet", 2) end,
})
-- data stores live for the play session (saving them between sessions comes later)
local stores = {}
local StoreMT = {}
StoreMT.__index = StoreMT
function StoreMT:GetAsync(key) return self.data[tostring(key)] end
function StoreMT:SetAsync(key, value) self.data[tostring(key)] = value end
function StoreMT:UpdateAsync(key, fn)
	local new = fn(self.data[tostring(key)])
	if new ~= nil then self.data[tostring(key)] = new end
	return new
end
function StoreMT:IncrementAsync(key, delta)
	local v = (self.data[tostring(key)] or 0) + (delta or 1)
	self.data[tostring(key)] = v
	return v
end
function StoreMT:RemoveAsync(key) local v = self.data[tostring(key)] self.data[tostring(key)] = nil return v end
function StoreMT:GetSortedAsync(ascending, size)
	local list = {}
	for k, v in pairs(self.data) do if type(v) == "number" then table.insert(list, { key = k, value = v }) end end
	table.sort(list, function(a, b) if ascending then return a.value < b.value end return a.value > b.value end)
	local page = {}
	for i = 1, math.min(size or 50, #list) do page[i] = list[i] end
	return { GetCurrentPage = function() return page end, AdvanceToNextPageAsync = function() end, IsFinished = true }
end
service_methods("DataStoreService", {
	GetDataStore = function(self, name, scope)
		local key = tostring(name) .. "/" .. tostring(scope or "global")
		stores[key] = stores[key] or setmetatable({ data = {} }, StoreMT)
		return stores[key]
	end,
	GetOrderedDataStore = function(self, name, scope)
		local key = "ordered:" .. tostring(name) .. "/" .. tostring(scope or "global")
		stores[key] = stores[key] or setmetatable({ data = {} }, StoreMT)
		return stores[key]
	end,
	GetGlobalDataStore = function(self)
		stores.__global = stores.__global or setmetatable({ data = {} }, StoreMT)
		return stores.__global
	end,
	GetRequestBudgetForRequestType = function() return 100 end,
})
service_methods("MarketplaceService", {
	UserOwnsGamePassAsync = function() return false end,
	PlayerOwnsAsset = function() return false end,
	PromptGamePassPurchase = function() warn("Purchases don't work in Wrath") end,
	PromptProductPurchase = function() warn("Purchases don't work in Wrath") end,
	PromptPurchase = function() warn("Purchases don't work in Wrath") end,
	GetProductInfo = function() return { Name = "", PriceInRobux = 0 } end,
})
service_methods("StarterGui", {
	SetCoreGuiEnabled = function() end,
	GetCoreGuiEnabled = function() return true end,
	SetCore = function() end,
	GetCore = function() return nil end,
})
service_methods("SoundService", { PlayLocalSound = function(_, sound) if sound then play_sound(check(sound), 0) end end })
-- text isn't drawn yet, so sizes are a fair guess: about half the text size per letter
local function text_size(text, size, frame)
	local lines, longest = 1, 0
	for line in (tostring(text) .. "\n"):gmatch("(.-)\n") do
		longest = math.max(longest, utf8.len(line) or #line)
		lines += 1
	end
	lines -= 1
	local w, h = longest * size * 0.55, lines * size
	if frame then w, h = math.min(w, frame.X), math.min(h, frame.Y) end
	return v2(math.ceil(w), math.ceil(h))
end
service_methods("TextService", {
	GetTextSize = function(self, text, size, font, frame) return text_size(text, size or 14, frame) end,
	GetTextBoundsAsync = function(self, params) return text_size(params.Text or "", params.Size or 14, params.Width and v2(params.Width, math.huge)) end,
	FilterStringAsync = function(self, text)
		return { GetNonChatStringForBroadcastAsync = function() return text end, GetNonChatStringForUserAsync = function() return text end,
			GetChatForUserAsync = function() return text end }
	end,
})
GetTextBoundsParams = { new = function() return { Text = "", Size = 14, Width = math.huge } end }
service_methods("ContentProvider", { PreloadAsync = function(self, list, callback) end })
service_methods("PhysicsService", {
	RegisterCollisionGroup = function() end, CreateCollisionGroup = function() end, CollisionGroupSetCollidable = function() end,
	SetPartCollisionGroup = function(self, part, group) part.CollisionGroup = group end, IsCollisionGroupRegistered = function() return true end,
	CollisionGroupsAreCollidable = function() return true end, GetRegisteredCollisionGroups = function() return {} end,
})
service_methods("BadgeService", {
	UserHasBadgeAsync = function() return false end, AwardBadge = function() return false end,
	GetBadgeInfoAsync = function() return { Name = "", Description = "", IsEnabled = false } end,
})
service_methods("PolicyService", {
	GetPolicyInfoForPlayerAsync = function()
		return { AreAdsAllowed = false, ArePaidRandomItemsRestricted = false, AllowedExternalLinkReferences = {}, IsPaidItemTradingAllowed = true, IsSubjectToChinaPolicies = false }
	end,
})
service_methods("MessagingService", { PublishAsync = function() end, SubscribeAsync = function() return { Disconnect = function() end } end })
service_methods("AnalyticsService", { LogEconomyEvent = function() end, LogCustomEvent = function() end, LogOnboardingFunnelStepEvent = function() end, LogProgressionEvent = function() end, FireCustomEvent = function() end })
service_methods("LocalizationService", {
	GetTranslatorForPlayerAsync = function() return { Translate = function(_, _, text) return text end, FormatByKey = function(_, key) return key end, LocaleId = "en-us" } end,
	GetCountryRegionForPlayerAsync = function() return "US" end,
})
service_methods("GuiService", { IsTenFootInterface = function() return false end, GetGuiInset = function() return v2(0, 0), v2(0, 0) end, Select = function() end, CloseInspectMenu = function() end })
service_methods("SocialService", { CanSendGameInviteAsync = function() return false end, PromptGameInvite = function() end })
service_methods("GroupService", { GetGroupInfoAsync = function() return { Name = "", Owner = {} } end, GetGroupsAsync = function() return {} end })
service_methods("TeleportService", { Teleport = function() warn("Teleporting to other places doesn't work in Wrath") end, TeleportAsync = function() warn("Teleporting to other places doesn't work in Wrath") end })
service_methods("PathfindingService", {
	CreatePath = function()
		local path = { Status = Enum.PathStatus.NoPath, Blocked = new_signal() }
		function path:ComputeAsync(from, to) self.points = { from, to } self.Status = Enum.PathStatus.Success end
		function path:GetWaypoints()
			local list = {}
			for i, p in ipairs(self.points or {}) do list[i] = { Position = p, Action = Enum.PathWaypointAction.Walk } end
			return list
		end
		return path
	end,
})
service_methods("Workspace", {
	Raycast = function(self, origin, direction, params)
		local list, include = nil, false
		if params then
			list = {}
			for _, inst in ipairs(params.FilterDescendantsInstances or {}) do table.insert(list, id_of(inst)) end
			include = enum_name(params.FilterType) == "Include" or enum_name(params.FilterType) == "Whitelist"
		end
		local hit, x, y, z, nx, ny, nz = N.raycast(origin.X, origin.Y, origin.Z, direction.X, direction.Y, direction.Z, list, include)
		if not hit then return nil end
		local part = wrap(hit)
		return setmetatable({ Instance = part, Position = v3(x, y, z), Normal = v3(nx, ny, nz), Material = part.Material,
			Distance = (v3(x, y, z) - origin).Magnitude }, { __type = "RaycastResult" })
	end,
	FindPartOnRay = function(self, ray, ignore)
		local result = methods.Raycast(self, ray.Origin, ray.Direction, ignore and RaycastParams.new() or nil)
		if result then return result.Instance, result.Position, result.Normal, result.Material end
		return nil, ray.Origin + ray.Direction
	end,
	GetPartBoundsInBox = function() return {} end,
	GetPartBoundsInRadius = function() return {} end,
	GetPartsInPart = function() return {} end,
	GetServerTimeNow = function() return os.time() end,
	GetRealPhysicsFPS = function() return 60 end,
})
RaycastParams = { new = function() return setmetatable({ FilterDescendantsInstances = {}, FilterType = Enum.RaycastFilterType.Exclude, IgnoreWater = false, CollisionGroup = "Default" }, { __type = "RaycastParams" }) end }
OverlapParams = { new = function() return setmetatable({ FilterDescendantsInstances = {}, FilterType = Enum.RaycastFilterType.Exclude }, { __type = "OverlapParams" }) end }
methods.FindPartOnRayWithIgnoreList = methods.FindPartOnRay
methods.FindPartOnRayWithWhitelist = methods.FindPartOnRay

-- anything else a service is asked for: say so instead of crashing the script
local missing_warned = {}
local plain_index = Inst.__index
Inst.__index = function(self, key)
	local v = plain_index(self, key)
	if v ~= nil then return v end
	local id = rawget(self, "__id")
	if N.parent(id) == GAME and type(key) == "string" and key:match("^%u") and id ~= rawget(workspace, "__id") then
		return function()
			local what = N.class(id) .. ":" .. key
			if not missing_warned[what] then
				missing_warned[what] = true
				warn(what .. " isn't supported in Wrath yet")
			end
		end
	end
	return nil
end

local step_gui, gui_input, gui_mouse_taken
do
-- ============================================================================================
-- GUIs: laid out each frame and handed to the editor to draw (see gui.rs); buttons clicked
-- ============================================================================================

local GUI_OBJECT = { Frame = true, TextLabel = true, TextButton = true, TextBox = true, ImageLabel = true, ImageButton = true,
	ScrollingFrame = true, CanvasGroup = true, ViewportFrame = true, VideoFrame = true }
local TEXT_CLASS = { TextLabel = true, TextButton = true, TextBox = true }
local IMAGE_CLASS = { ImageLabel = true, ImageButton = true }
local BUTTON_CLASS = { TextButton = true, ImageButton = true }
for class in pairs(GUI_OBJECT) do class_parents[class] = class_parents[class] or "GuiObject" end
for _, class in ipairs({ "UICorner", "UIStroke", "UIGradient", "UIPadding", "UIScale", "UIListLayout", "UIGridLayout", "UIPageLayout",
	"UITableLayout", "UIAspectRatioConstraint", "UISizeConstraint", "UITextSizeConstraint", "UIFlexItem" }) do
	class_parents[class] = "UIComponent"
end

local NONE = Enum.AutomaticSize.None
local GUI_DEFAULTS = {
	Visible = true, Size = UDim2.new(0, 100, 0, 100), Position = UDim2.new(0, 0, 0, 0), AnchorPoint = v2(0, 0), Rotation = 0, ZIndex = 1,
	LayoutOrder = 0, BackgroundColor3 = c3(1, 1, 1), BackgroundTransparency = 0, BorderColor3 = c3(27 / 255, 42 / 255, 53 / 255),
	BorderSizePixel = 1, ClipsDescendants = false, AutomaticSize = NONE, Active = false, Selectable = false, Interactable = true,
	GroupTransparency = 0, GroupColor3 = c3(1, 1, 1),
	Text = "", TextColor3 = c3(27 / 255, 42 / 255, 53 / 255), TextSize = 14, TextTransparency = 0, TextStrokeColor3 = c3(0, 0, 0),
	TextStrokeTransparency = 1, TextScaled = false, TextWrapped = false, TextXAlignment = Enum.TextXAlignment.Center,
	TextYAlignment = Enum.TextYAlignment.Center, RichText = false, LineHeight = 1, MaxVisibleGraphemes = -1, PlaceholderText = "",
	PlaceholderColor3 = c3(0.7, 0.7, 0.7), ClearTextOnFocus = true, MultiLine = false, TextEditable = true,
	FontFace = Font.new("rbxasset://fonts/families/LegacyArial.json"), Font = Enum.Font.Legacy,
	Image = "", ImageColor3 = c3(1, 1, 1), ImageTransparency = 0, ScaleType = Enum.ScaleType.Stretch, SliceCenter = Rect.new(0, 0, 0, 0),
	SliceScale = 1, TileSize = UDim2.new(1, 0, 1, 0), ImageRectOffset = v2(0, 0), ImageRectSize = v2(0, 0), HoverImage = "", PressedImage = "",
	AutoButtonColor = true, Modal = false, Selected = false,
	Enabled = true, DisplayOrder = 0, IgnoreGuiInset = false, ResetOnSpawn = true, ZIndexBehavior = Enum.ZIndexBehavior.Sibling,
	Face = Enum.NormalId.Front, CanvasSize = v2(800, 600), SizingMode = Enum.SurfaceGuiSizingMode.FixedSize, PixelsPerStud = 50,
	AlwaysOnTop = false, LightInfluence = 1, Brightness = 1, StudsOffset = Vector3.zero, StudsOffsetWorldSpace = Vector3.zero,
	ExtentsOffset = Vector3.zero, ExtentsOffsetWorldSpace = Vector3.zero, SizeOffset = v2(0, 0), MaxDistance = math.huge,
	FillDirection = Enum.FillDirection.Vertical, Padding = UDim.new(0, 0), HorizontalAlignment = Enum.HorizontalAlignment.Left,
	VerticalAlignment = Enum.VerticalAlignment.Top, SortOrder = Enum.SortOrder.LayoutOrder, Wraps = false,
	CellSize = UDim2.new(0, 100, 0, 100), CellPadding = UDim2.new(0, 5, 0, 5), FillDirectionMaxCells = 0, StartCorner = Enum.StartCorner.TopLeft,
	PaddingTop = UDim.new(0, 0), PaddingBottom = UDim.new(0, 0), PaddingLeft = UDim.new(0, 0), PaddingRight = UDim.new(0, 0),
	Scale = 1, CornerRadius = UDim.new(0, 8), Thickness = 1, ApplyStrokeMode = Enum.ApplyStrokeMode.Contextual,
	BorderStrokePosition = Enum.BorderStrokePosition.Outer, BorderOffset = UDim.new(0, 0),
	LineJoinMode = Enum.LineJoinMode.Round, Offset = v2(0, 0), AspectRatio = 1, AspectType = Enum.AspectType.FitWithinMaxSize,
	DominantAxis = Enum.DominantAxis.Width, MinSize = v2(0, 0), MaxSize = v2(math.huge, math.huge), MinTextSize = 1, MaxTextSize = 100,
	CanvasPosition = v2(0, 0), ScrollBarThickness = 12, ScrollingEnabled = true, AutomaticCanvasSize = NONE,
	ScrollingDirection = Enum.ScrollingDirection.XY, ScrollBarImageColor3 = c3(0, 0, 0), ScrollBarImageTransparency = 0,
}
PROP_DEFAULTS.GuiBase2d = GUI_DEFAULTS
PROP_DEFAULTS.UIComponent = GUI_DEFAULTS
PROP_DEFAULTS.UIStroke = { Color = c3(0, 0, 0), Transparency = 0 }
PROP_DEFAULTS.UIGradient = { Color = ColorSequence.new(c3(1, 1, 1)), Transparency = NumberSequence.new(0), Rotation = 0 }
PROP_DEFAULTS.UIGridLayout = { FillDirection = Enum.FillDirection.Horizontal }
PROP_DEFAULTS.ScrollingFrame = { CanvasSize = UDim2.new(0, 0, 2, 0) }
PROP_DEFAULTS.BillboardGui = { Size = UDim2.new(0, 0, 0, 0) }
PROP_DEFAULTS.TextLabel = { Text = "Label" }
PROP_DEFAULTS.TextButton = { Text = "Button" }
PROP_DEFAULTS.Frame = { BackgroundColor3 = c3(163 / 255, 162 / 255, 165 / 255) }

local FONT_WEIGHTS = { Thin = 100, ExtraLight = 200, Light = 300, Regular = 400, Medium = 500, SemiBold = 600, Bold = 700, ExtraBold = 800, Heavy = 900 }

-- properties, quickly: what scripts set, else what the place was saved with, else the default
local gui_missing = {}
local gui_classes = {}
local function gclass(id)
	local c = gui_classes[id]
	if not c then c = class_of(id) gui_classes[id] = c end
	return c
end
local function gp(id, key)
	local own = props[id]
	if own then
		local v = own[key]
		if v ~= nil then return v end
	end
	local miss = gui_missing[id]
	if not (miss and miss[key]) then
		local v = decode(N.prop(id, key, false))
		if v ~= nil then
			if not own then own = {} props[id] = own end
			own[key] = v
			return v
		end
		if not miss then miss = {} gui_missing[id] = miss end
		miss[key] = true
	end
	return default_of(gclass(id), key)
end

local kid_cache = {}
local function kids(id)
	local k = kid_cache[id]
	if not k then k = N.children(id) kid_cache[id] = k end
	return k
end
-- the first enabled child of this class
local function component(id, class)
	for _, k in ipairs(kids(id)) do
		if gclass(k) == class and gp(k, "Enabled") ~= false then return k end
	end
end

-- where each object was put last frame: id -> { x, y, w, h, screen }
local gui_abs = {}
local G = N.gui

local function udim(u, size, scale) return u.Scale * size + u.Offset * scale end

local function strip_rich(text)
	text = text:gsub("<[^<>]->", "")
	return (text:gsub("&lt;", "<"):gsub("&gt;", ">"):gsub("&quot;", "\""):gsub("&apos;", "'"):gsub("&amp;", "&"))
end
local function display_text(id, class)
	local text = gp(id, "Text")
	text = text == nil and "" or tostring(text)
	if gp(id, "RichText") then text = strip_rich(text) end
	return text
end

-- a guess at how big text is: about half the text size per letter
local function guess_text(text, size)
	local lines, longest = 0, 0
	for line in (text .. "\n"):gmatch("(.-)\n") do
		longest = math.max(longest, utf8.len(line) or #line)
		lines += 1
	end
	return longest * size * 0.55, lines * size
end

-- the size children and text need, for AutomaticSize; `avail` is the width it has
local function natural_size(id, class, scale, avail)
	avail = avail or math.huge
	local w, h = 0, 0
	if TEXT_CLASS[class] then
		w, h = guess_text(display_text(id, class), gp(id, "TextSize") * scale)
	end
	local pad = component(id, "UIPadding")
	local pw, ph = 0, 0
	if pad then
		pw = (gp(pad, "PaddingLeft").Offset + gp(pad, "PaddingRight").Offset) * scale
		ph = (gp(pad, "PaddingTop").Offset + gp(pad, "PaddingBottom").Offset) * scale
	end
	local inner = math.max(avail - pw, 0)
	local grid = component(id, "UIGridLayout")
	local list = not grid and component(id, "UIListLayout")
	local horizontal = list and enum_name(gp(list, "FillDirection")) == "Horizontal"
	local gap = list and gp(list, "Padding").Offset * scale or 0
	local count = 0
	for _, k in ipairs(kids(id)) do
		local c = gclass(k)
		if GUI_OBJECT[c] and gp(k, "Visible") then
			count += 1
			if not grid then
				local s = gp(k, "Size")
				local kw = s.X.Offset * scale + (inner < math.huge and s.X.Scale * inner or 0)
				local kh = s.Y.Offset * scale
				local auto = enum_name(gp(k, "AutomaticSize"))
				if auto ~= "None" then
					local nw, nh = natural_size(k, c, scale, auto == "Y" and kw or math.huge)
					if auto ~= "Y" then kw = math.max(kw, nw) end
					if auto ~= "X" then kh = math.max(kh, nh) end
				end
				if list and horizontal then w += kw h = math.max(h, kh)
				elseif list then h += kh w = math.max(w, kw)
				else
					local p = gp(k, "Position")
					w = math.max(w, p.X.Offset * scale + kw)
					h = math.max(h, p.Y.Offset * scale + kh)
				end
			end
		end
	end
	if grid and count > 0 then
		local cell, cgap = gp(grid, "CellSize"), gp(grid, "CellPadding")
		local cw = cell.X.Offset * scale + (inner < math.huge and cell.X.Scale * inner or 0)
		local ch = cell.Y.Offset * scale
		local ratio = component(grid, "UIAspectRatioConstraint")
		if ratio and gp(ratio, "AspectRatio") > 0 then ch = cw / gp(ratio, "AspectRatio") end
		local gx, gy = cgap.X.Offset * scale, cgap.Y.Offset * scale
		local per = inner < math.huge and math.max(1, math.floor((inner + gx) / math.max(cw + gx, 1))) or count
		local most = gp(grid, "FillDirectionMaxCells")
		if most > 0 then per = math.min(per, most) end
		local cols, rows = math.min(count, per), math.ceil(count / per)
		if enum_name(gp(grid, "FillDirection")) == "Vertical" then cols, rows = rows, cols end
		w, h = math.max(w, cols * cw + (cols - 1) * gx), math.max(h, rows * ch + (rows - 1) * gy)
	end
	if list and count > 1 then
		if horizontal then w += gap * (count - 1) else h += gap * (count - 1) end
	end
	return w + pw, h + ph
end

-- an object's size in its parent (cw x ch), and the UI scale for what's inside it
local function size_of(id, class, cw, ch, scale)
	local s = gp(id, "Size")
	local w, h = udim(s.X, cw, scale), udim(s.Y, ch, scale)
	local auto = enum_name(gp(id, "AutomaticSize"))
	if auto ~= "None" then
		local nw, nh = natural_size(id, class, scale, auto == "Y" and w or nil)
		if auto ~= "Y" then w = math.max(w, nw) end
		if auto ~= "X" then h = math.max(h, nh) end
	end
	local inner = scale
	for _, k in ipairs(kids(id)) do
		local c = gclass(k)
		if c == "UIAspectRatioConstraint" then
			local ratio = gp(k, "AspectRatio")
			if ratio > 0 and h > 0 then
				if w / h > ratio then w = h * ratio else h = w / ratio end
			end
		elseif c == "UISizeConstraint" then
			local lo, hi = gp(k, "MinSize"), gp(k, "MaxSize")
			w = math.clamp(w, lo.X, math.max(lo.X, hi.X))
			h = math.clamp(h, lo.Y, math.max(lo.Y, hi.Y))
		elseif c == "UIScale" then
			local f = gp(k, "Scale")
			w, h, inner = w * f, h * f, inner * f
		end
	end
	return math.max(w, 0), math.max(h, 0), inner
end

-- ---- colour gradients ----
local function sample_color(seq, t)
	local kp = seq.Keypoints
	if #kp == 0 then return c3(1, 1, 1) end
	if t <= kp[1].Time then return kp[1].Value end
	for i = 2, #kp do
		local a, b = kp[i - 1], kp[i]
		if t <= b.Time then
			local f = (t - a.Time) / math.max(b.Time - a.Time, 1e-6)
			return a.Value:Lerp(b.Value, f)
		end
	end
	return kp[#kp].Value
end
local function sample_number(seq, t)
	if type(seq) == "number" then return seq end
	local kp = seq.Keypoints
	if #kp == 0 then return 0 end
	if t <= kp[1].Time then return kp[1].Value end
	for i = 2, #kp do
		local a, b = kp[i - 1], kp[i]
		if t <= b.Time then
			local f = (t - a.Time) / math.max(b.Time - a.Time, 1e-6)
			return a.Value + (b.Value - a.Value) * f
		end
	end
	return kp[#kp].Value
end
-- the gradient's colour and opacity at a point (in -1..1 across the object)
local function gradient_at(g, nx, ny)
	local r = math.rad(gp(g, "Rotation") or 0)
	local o = gp(g, "Offset")
	local dx, dy = math.cos(r), math.sin(r)
	local t = math.clamp(0.5 + 0.5 * ((nx - o.X * 2) * dx + (ny - o.Y * 2) * dy), 0, 1)
	local color = gp(g, "Color")
	local c = typeof(color) == "Color3" and color or sample_color(color, t)
	return c, 1 - sample_number(gp(g, "Transparency"), t)
end
local function emit_fill(clip, x, y, w, h, color, alpha, radius, g)
	if alpha <= 0.004 then return end
	local cx, cy, cw, ch = nil, nil, nil, nil
	if clip then cx, cy, cw, ch = clip[1], clip[2], clip[3], clip[4] end
	if not g then
		G("rect", cx, cy, cw, ch, x, y, w, h, color.R, color.G, color.B, alpha, radius)
		return
	end
	local corners = {}
	for i, p in ipairs({ { -1, -1 }, { 1, -1 }, { 1, 1 }, { -1, 1 } }) do
		local gc, ga = gradient_at(g, p[1], p[2])
		corners[i] = { color.R * gc.R, color.G * gc.G, color.B * gc.B, alpha * ga }
	end
	local a, b, c, d = corners[1], corners[2], corners[3], corners[4]
	G("grad", cx, cy, cw, ch, x, y, w, h, radius, a[1], a[2], a[3], a[4], b[1], b[2], b[3], b[4], c[1], c[2], c[3], c[4], d[1], d[2], d[3], d[4])
end

-- ---- buttons ----
local gui_hovered, gui_pressed = nil, nil
local gui_hits = {}   -- what the mouse can land on, in drawing order: { id, x, y, w, h, clip }
local world_maps = {} -- SurfaceGui/BillboardGui root -> how the mouse finds its own pixels on it
local gui_scrolls = {} -- ScrollingFrames, in drawing order: { id, x, y, w, h, clip }

local SCALE_TYPES = { Stretch = 0, Slice = 1, Tile = 2, Fit = 3, Crop = 4 }
local X_ALIGN = { Left = 0, Center = 1, Right = 2 }
local Y_ALIGN = { Top = 0, Center = 1, Bottom = 2 }

local function draw_object(e)
	local id, class, x, y, w, h, clip, scale, alpha = e.id, e.class, e.x, e.y, e.w, e.h, e.clip, e.scale, e.alpha
	local cx, cy, cw, ch = nil, nil, nil, nil
	if clip then cx, cy, cw, ch = clip[1], clip[2], clip[3], clip[4] end
	local radius, gradient, strokes = 0, nil, nil
	for _, k in ipairs(kids(id)) do
		local c = gclass(k)
		if c == "UICorner" then
			radius = math.min(udim(gp(k, "CornerRadius"), math.min(w, h), scale), math.min(w, h) / 2)
		elseif c == "UIGradient" and gp(k, "Enabled") ~= false then
			gradient = k
		elseif c == "UIStroke" and gp(k, "Enabled") ~= false then
			strokes = strokes or {}
			table.insert(strokes, k)
		end
	end
	local text_stroke = nil
	-- the background
	local bt = gp(id, "BackgroundTransparency")
	if bt < 1 then
		local color = gp(id, "BackgroundColor3")
		if BUTTON_CLASS[class] and gp(id, "AutoButtonColor") then
			if gui_pressed == id and gui_hovered == id then color = color:Lerp(c3(0, 0, 0), 0.3)
			elseif gui_hovered == id then color = color:Lerp(c3(0, 0, 0), 0.15) end
		end
		emit_fill(clip, x, y, w, h, color, (1 - bt) * alpha, radius, gradient)
		local border = gp(id, "BorderSizePixel")
		if border > 0 and radius < 0.5 and class ~= "ScrollingFrame" then
			local bc = gp(id, "BorderColor3")
			G("stroke", cx, cy, cw, ch, x - border, y - border, w + 2 * border, h + 2 * border, bc.R, bc.G, bc.B, (1 - bt) * alpha, 0, border)
		end
	end
	-- the image
	if IMAGE_CLASS[class] then
		local image = gp(id, "Image")
		if class == "ImageButton" then
			if gui_pressed == id and gui_hovered == id and gp(id, "PressedImage") ~= "" then image = gp(id, "PressedImage")
			elseif gui_hovered == id and gp(id, "HoverImage") ~= "" then image = gp(id, "HoverImage") end
		end
		local it = gp(id, "ImageTransparency")
		if image ~= "" and it < 1 then
			local color = gp(id, "ImageColor3")
			local a = (1 - it) * alpha
			if gradient then
				local gc, ga = gradient_at(gradient, 0, 0)
				color, a = c3(color.R * gc.R, color.G * gc.G, color.B * gc.B), a * ga
			end
			if class == "ImageButton" and gp(id, "AutoButtonColor") and gp(id, "HoverImage") == "" then
				if gui_pressed == id and gui_hovered == id then color = color:Lerp(c3(0, 0, 0), 0.3)
				elseif gui_hovered == id then color = color:Lerp(c3(0, 0, 0), 0.15) end
			end
			local slice, tile = gp(id, "SliceCenter"), gp(id, "TileSize")
			local ro, rs = gp(id, "ImageRectOffset"), gp(id, "ImageRectSize")
			G("image", cx, cy, cw, ch, x, y, w, h, color.R, color.G, color.B, a, tostring(image),
				SCALE_TYPES[enum_name(gp(id, "ScaleType"))] or 0, slice.Min.X, slice.Min.Y, slice.Max.X, slice.Max.Y, gp(id, "SliceScale") * scale,
				udim(tile.X, w, scale), udim(tile.Y, h, scale), ro.X, ro.Y, rs.X, rs.Y)
		end
	end
	-- outlines: around the box, or (on text, by default) around the letters
	if strokes then
		for _, s in ipairs(strokes) do
			local mode = enum_name(gp(s, "ApplyStrokeMode"))
			local color, t = gp(s, "Color"), gp(s, "Transparency")
			local thick = gp(s, "Thickness") * scale
			if gradient == nil then
				local sg = component(s, "UIGradient")
				if sg then local gc = gradient_at(sg, 0, 0) color = c3(color.R * gc.R, color.G * gc.G, color.B * gc.B) end
			end
			if TEXT_CLASS[class] and mode == "Contextual" then
				text_stroke = { color, (1 - t) * alpha, thick }
			elseif t < 1 and thick > 0 then
				-- outside the box, across its edge or inside it, and moved out by BorderOffset
				local where = enum_name(gp(s, "BorderStrokePosition"))
				local out = (where == "Inner" and 0 or where == "Center" and thick / 2 or thick) + udim(gp(s, "BorderOffset"), math.min(w, h), scale)
				G("stroke", cx, cy, cw, ch, x - out, y - out, w + 2 * out, h + 2 * out, color.R, color.G, color.B, (1 - t) * alpha,
					radius > 0 and math.max(radius + out, 0) or 0, thick)
			end
		end
	end
	-- a ScrollingFrame's bar, when there's more than fits
	if e.canvas and e.canvas[2] > h + 0.5 and gp(id, "ScrollBarImageTransparency") < 1 then
		local thick = gp(id, "ScrollBarThickness") * scale
		local bar = math.max(h * h / e.canvas[2], thick * 2)
		local by = y + (h - bar) * (e.canvas[4] / math.max(e.canvas[2] - h, 1))
		local bc = gp(id, "ScrollBarImageColor3")
		G("rect", cx, cy, cw, ch, x + w - thick, by, thick, bar, bc.R, bc.G, bc.B, (1 - gp(id, "ScrollBarImageTransparency")) * alpha, thick / 2)
	end
	-- the text
	if TEXT_CLASS[class] then
		local text = display_text(id, class)
		local color, tt = gp(id, "TextColor3"), gp(id, "TextTransparency")
		if text == "" and class == "TextBox" then
			text, color = tostring(gp(id, "PlaceholderText") or ""), gp(id, "PlaceholderColor3")
		end
		if text ~= "" and tt < 1 then
			local a = (1 - tt) * alpha
			if gradient then
				local gc, ga = gradient_at(gradient, 0, 0)
				color, a = c3(color.R * gc.R, color.G * gc.G, color.B * gc.B), a * ga
			end
			local font = gp(id, "FontFace")
			local family = font and font.Family or "rbxasset://fonts/families/LegacyArial.json"
			local weight = font and FONT_WEIGHTS[enum_name(font.Weight)] or 400
			local italic = font and enum_name(font.Style) == "Italic" or false
			local scaled = gp(id, "TextScaled")
			local size = gp(id, "TextSize") * scale
			local limit = component(id, "UITextSizeConstraint")
			if scaled then size = limit and gp(limit, "MaxTextSize") * scale or 100 * scale
			elseif limit then size = math.clamp(size, gp(limit, "MinTextSize") * scale, gp(limit, "MaxTextSize") * scale) end
			local sc, sa, st = c3(0, 0, 0), 0, 0
			if text_stroke then
				sc, sa, st = text_stroke[1], text_stroke[2], text_stroke[3]
			elseif gp(id, "TextStrokeTransparency") < 1 then
				sc, sa, st = gp(id, "TextStrokeColor3"), (1 - gp(id, "TextStrokeTransparency")) * alpha, math.max(1, scale)
			end
			G("text", cx, cy, cw, ch, x, y, w, h, color.R, color.G, color.B, a, text, family, weight, italic, size,
				X_ALIGN[enum_name(gp(id, "TextXAlignment"))] or 1, Y_ALIGN[enum_name(gp(id, "TextYAlignment"))] or 1,
				gp(id, "TextWrapped") or scaled, scaled, sc.R, sc.G, sc.B, sa, st, gp(id, "LineHeight"))
		end
	end
end

-- ---- layout ----
local order_seq = 0
local lay_children

-- one object at (x, y), w x h: noted for drawing and clicking, then what's inside it
local function place(list, id, class, x, y, w, h, inner, ctx)
	order_seq += 1
	-- scrolled or clipped out of sight: nothing of it (or what's inside it) can be seen or
	-- clicked, so only where it is gets kept, for scripts that ask
	local outer = ctx.clip
	if outer and (x >= outer[1] + outer[3] or y >= outer[2] + outer[4] or x + w <= outer[1] or y + h <= outer[2]) then
		local old = gui_abs[id]
		gui_abs[id] = { x, y, w, h, ctx.screen }
		if old and signals[id] and (old[3] ~= w or old[4] ~= h) then fire(id, "Changed:AbsoluteSize") end
		if old and signals[id] and (old[1] ~= x or old[2] ~= y) then fire(id, "Changed:AbsolutePosition") end
		return
	end
	local alpha = ctx.alpha
	local entry = { id = id, class = class, x = x, y = y, w = w, h = h, clip = ctx.clip, scale = ctx.scale, alpha = alpha,
		z = gp(id, "ZIndex"), seq = order_seq }
	table.insert(list, entry)
	local old = gui_abs[id]
	gui_abs[id] = { x, y, w, h, ctx.screen }
	if old and signals[id] and (old[3] ~= w or old[4] ~= h) then fire(id, "Changed:AbsoluteSize") end
	if old and signals[id] and (old[1] ~= x or old[2] ~= y) then fire(id, "Changed:AbsolutePosition") end
	if (ctx.screen or world_maps[ctx.root]) and (BUTTON_CLASS[class] or gp(id, "Active") or class == "TextBox") then
		table.insert(gui_hits, { id = id, x = x, y = y, w = w, h = h, clip = ctx.clip, seq = order_seq, z = entry.z, root = ctx.root })
	end
	local clip = ctx.clip
	if gp(id, "ClipsDescendants") or class == "ScrollingFrame" then
		local x0, y0, x1, y1 = x, y, x + w, y + h
		if clip then
			x0, y0 = math.max(x0, clip[1]), math.max(y0, clip[2])
			x1, y1 = math.min(x1, clip[1] + clip[3]), math.min(y1, clip[2] + clip[4])
		end
		clip = { x0, y0, math.max(x1 - x0, 0), math.max(y1 - y0, 0) }
	end
	if class == "CanvasGroup" then alpha *= 1 - gp(id, "GroupTransparency") end
	local inner_ctx = { scale = inner, clip = clip, alpha = alpha, screen = ctx.screen, root = ctx.root }
	if class == "ScrollingFrame" then
		local cs, cp = gp(id, "CanvasSize"), gp(id, "CanvasPosition")
		local canvas_w, canvas_h = udim(cs.X, w, inner), udim(cs.Y, h, inner)
		local auto = enum_name(gp(id, "AutomaticCanvasSize"))
		local nw, nh = 0, 0
		if auto ~= "None" then nw, nh = natural_size(id, class, inner, auto == "Y" and w or nil) end
		if auto == "X" or auto == "XY" then canvas_w = math.max(canvas_w, nw) end
		if auto == "Y" or auto == "XY" then canvas_h = math.max(canvas_h, nh) end
		props[id] = props[id] or {}
		props[id].AbsoluteCanvasSize = v2(canvas_w, canvas_h)
		props[id].AbsoluteWindowSize = v2(w, h)
		local px = math.clamp(cp.X, 0, math.max(canvas_w - w, 0))
		local py = math.clamp(cp.Y, 0, math.max(canvas_h - h, 0))
		entry.canvas = { canvas_w, canvas_h, px, py }
		if ctx.screen and gp(id, "ScrollingEnabled") then
			table.insert(gui_scrolls, { id = id, x = x, y = y, w = w, h = h, clip = ctx.clip })
		end
		lay_children(list, id, x - px, y - py, math.max(canvas_w, w), math.max(canvas_h, h), inner_ctx)
	else
		lay_children(list, id, x, y, w, h, inner_ctx)
	end
end

local function by_layout_order(sort_order)
	if sort_order == "Name" then
		return function(a, b) if a.name ~= b.name then return a.name < b.name end return a.i < b.i end
	end
	return function(a, b) if a.order ~= b.order then return a.order < b.order end return a.i < b.i end
end

-- the GUI objects in `parent`, whose inside is (x, y) w x h
lay_children = function(list, parent, x, y, w, h, ctx)
	local scale = ctx.scale
	local objects, layout, grid = {}, nil, nil
	for _, k in ipairs(kids(parent)) do
		local c = gclass(k)
		if GUI_OBJECT[c] then
			if gp(k, "Visible") then table.insert(objects, k) end
		elseif c == "UIListLayout" then layout = k
		elseif c == "UIGridLayout" then grid = k
		elseif c == "UIPadding" then
			local l, r = udim(gp(k, "PaddingLeft"), w, scale), udim(gp(k, "PaddingRight"), w, scale)
			local t, b = udim(gp(k, "PaddingTop"), h, scale), udim(gp(k, "PaddingBottom"), h, scale)
			x, y, w, h = x + l, y + t, math.max(w - l - r, 0), math.max(h - t - b, 0)
		end
	end
	if #objects == 0 then return end
	local items = {}
	for i, k in ipairs(objects) do
		local c = gclass(k)
		local kw, kh, inner = size_of(k, c, w, h, scale)
		items[i] = { id = k, class = c, w = kw, h = kh, inner = inner, i = i, order = gp(k, "LayoutOrder") or 0, z = gp(k, "ZIndex") or 1 }
	end
	local arranger = layout or grid
	if arranger then
		local sort_order = enum_name(gp(arranger, "SortOrder"))
		if sort_order == "Name" then for _, it in ipairs(items) do it.name = N.name(it.id) end end
		if sort_order ~= "Custom" then table.sort(items, by_layout_order(sort_order)) end
		local halign = enum_name(gp(arranger, "HorizontalAlignment"))
		local valign = enum_name(gp(arranger, "VerticalAlignment"))
		local horizontal = enum_name(gp(arranger, "FillDirection")) == "Horizontal"
		if layout then
			local pad = udim(gp(layout, "Padding"), horizontal and w or h, scale)
			local total = -pad
			for _, it in ipairs(items) do total += (horizontal and it.w or it.h) + pad end
			local at
			if horizontal then
				at = halign == "Center" and x + (w - total) / 2 or halign == "Right" and x + w - total or x
			else
				at = valign == "Center" and y + (h - total) / 2 or valign == "Bottom" and y + h - total or y
			end
			for _, it in ipairs(items) do
				if horizontal then
					it.x = at
					it.y = valign == "Center" and y + (h - it.h) / 2 or valign == "Bottom" and y + h - it.h or y
					at += it.w + pad
				else
					it.y = at
					it.x = halign == "Center" and x + (w - it.w) / 2 or halign == "Right" and x + w - it.w or x
					at += it.h + pad
				end
			end
		else
			local cell, gap = gp(grid, "CellSize"), gp(grid, "CellPadding")
			local cwid, chei = udim(cell.X, w, scale), udim(cell.Y, h, scale)
			local ratio = component(grid, "UIAspectRatioConstraint")
			if ratio and gp(ratio, "AspectRatio") > 0 then chei = cwid / gp(ratio, "AspectRatio") end
			local gx, gy = udim(gap.X, w, scale), udim(gap.Y, h, scale)
			local most = gp(grid, "FillDirectionMaxCells")
			local per
			if horizontal then per = math.max(1, math.floor((w + gx) / math.max(cwid + gx, 1)))
			else per = math.max(1, math.floor((h + gy) / math.max(chei + gy, 1))) end
			if most > 0 then per = math.min(per, most) end
			local n = #items
			local lines = math.ceil(n / per)
			local cols = horizontal and math.min(n, per) or lines
			local rows = horizontal and lines or math.min(n, per)
			local gw, gh = cols * cwid + (cols - 1) * gx, rows * chei + (rows - 1) * gy
			local ox = halign == "Center" and x + (w - gw) / 2 or halign == "Right" and x + w - gw or x
			local oy = valign == "Center" and y + (h - gh) / 2 or valign == "Bottom" and y + h - gh or y
			for i, it in ipairs(items) do
				local a, b = (i - 1) % per, math.floor((i - 1) / per)
				local col, row = horizontal and a or b, horizontal and b or a
				it.w, it.h = cwid, chei
				it.x, it.y = ox + col * (cwid + gx), oy + row * (chei + gy)
			end
		end
	else
		for _, it in ipairs(items) do
			local p, anchor = gp(it.id, "Position"), gp(it.id, "AnchorPoint")
			it.x = x + udim(p.X, w, scale) - anchor.X * it.w
			it.y = y + udim(p.Y, h, scale) - anchor.Y * it.h
		end
	end
	-- higher ZIndex in front, among siblings
	table.sort(items, function(a, b) if a.z ~= b.z then return a.z < b.z end return a.i < b.i end)
	for _, it in ipairs(items) do
		place(list, it.id, it.class, it.x, it.y, it.w, it.h, it.inner, ctx)
	end
end

-- where a world GUI is drawn: its canvas size, after telling the editor where it is (nil: unseen)
local FACES = {
	Right = { v3(1, 0, 0), v3(0, 1, 0) }, Left = { v3(-1, 0, 0), v3(0, 1, 0) }, Top = { v3(0, 1, 0), v3(0, 0, -1) },
	Bottom = { v3(0, -1, 0), v3(0, 0, 1) }, Back = { v3(0, 0, 1), v3(0, 1, 0) }, Front = { v3(0, 0, -1), v3(0, 1, 0) },
}
local function world_space(id, class)
	local adornee = gp(id, "Adornee")
	local target = adornee and id_of(adornee) or N.parent(id)
	if not target or target == GAME or not N.exists(target) then return nil end
	local target_class = gclass(target)
	if class == "SurfaceGui" then
		if not is_a(target_class, "BasePart") then return nil end
		local cf, size = get_native(target, "CFrame"), get_native(target, "Size")
		if not cf or not size then return nil end
		local face = FACES[enum_name(gp(id, "Face"))] or FACES.Front
		local n, up = face[1], face[2]
		local right = up:Cross(n)
		local abs = function(v) return v3(math.abs(v.X), math.abs(v.Y), math.abs(v.Z)) end
		local width, height, depth = abs(right):Dot(size), abs(up):Dot(size), abs(n):Dot(size)
		local cw, ch
		if enum_name(gp(id, "SizingMode")) == "PixelsPerStud" then
			local pps = gp(id, "PixelsPerStud")
			cw, ch = width * pps, height * pps
		else
			local canvas = gp(id, "CanvasSize")
			cw, ch = canvas.X, canvas.Y
		end
		if cw <= 0 or ch <= 0 then return nil end
		local nw, uw, rw = cf:VectorToWorldSpace(n), cf:VectorToWorldSpace(up), cf:VectorToWorldSpace(right)
		local origin = cf.Position + nw * (depth / 2 + 0.02) + uw * (height / 2) - rw * (width / 2)
		local px, py = rw * (width / cw), uw * (-height / ch)
		G("plane", origin.X, origin.Y, origin.Z, px.X, px.Y, px.Z, py.X, py.Y, py.Z, nw.X, nw.Y, nw.Z, target, cw, ch)
		world_maps[id] = { plane = true, origin = origin, px = px, py = py, n = nw }
		return cw, ch
	end
	-- BillboardGui: at a part, attachment or model, sized in studs (scale) and pixels (offset)
	local at
	if target_class == "Model" then
		local ok, pivot = pcall(methods.GetPivot, wrap(target))
		at = ok and pivot and pivot.Position
	else
		at = get_native(target, "Position")
	end
	if not at then return nil end
	local px, py, pz, fx, fy, fz, ux, uy, uz, fov, vh = N.camera()
	local cam, fwd, up = v3(px, py, pz), v3(fx, fy, fz), v3(ux, uy, uz)
	local right = fwd:Cross(up).Unit
	up = right:Cross(fwd).Unit
	local so = gp(id, "StudsOffset")
	local anchor = at + gp(id, "StudsOffsetWorldSpace") + right * so.X + up * so.Y - fwd * so.Z
	local depth = (anchor - cam):Dot(fwd)
	if depth <= 0.1 or (anchor - cam).Magnitude > gp(id, "MaxDistance") then return nil end
	local pps = vh / (2 * math.tan(math.rad(fov) / 2) * depth)
	local size = gp(id, "Size")
	local w, h = size.X.Scale * pps + size.X.Offset, size.Y.Scale * pps + size.Y.Offset
	if w <= 0 or h <= 0 then return nil end
	local sizeoff = gp(id, "SizeOffset")
	G("billboard", anchor.X, anchor.Y, anchor.Z, sizeoff.X * w, -sizeoff.Y * h, w, h, gp(id, "AlwaysOnTop"), target)
	-- where it lands on screen (its top left), for clicks
	local vw = N.viewport()
	local rel = anchor - cam
	local f = vh / (2 * math.tan(math.rad(fov) / 2) * depth)
	local cx, cy = vw / 2 + rel:Dot(right) * f + sizeoff.X * w, vh / 2 - rel:Dot(up) * f - sizeoff.Y * h
	world_maps[id] = { plane = false, x = cx - w / 2, y = cy - h / 2 }
	return w, h
end

step_gui = function()
	kid_cache = {}
	G("begin")
	local roots = N.gui_roots()
	if #roots == 0 then
		gui_hits = {}
		return
	end
	local vw, vh = N.viewport()
	local screens, worlds = {}, {}
	for _, id in ipairs(roots) do
		if gp(id, "Enabled") ~= false then
			if gclass(id) == "ScreenGui" then table.insert(screens, id) else table.insert(worlds, id) end
		end
	end
	table.sort(screens, function(a, b)
		local da, db = gp(a, "DisplayOrder"), gp(b, "DisplayOrder")
		if da ~= db then return da < db end
		return a < b
	end)
	gui_hits = {}
	gui_scrolls = {}
	world_maps = {}
	order_seq = 0
	local function draw_root(id, w, h, screen)
		local list = {}
		local s = component(id, "UIScale")
		local scale = s and gp(s, "Scale") or 1
		gui_abs[id] = { 0, 0, w, h, screen }
		lay_children(list, id, 0, 0, w, h, { scale = scale, clip = nil, alpha = 1, screen = screen, root = id })
		if enum_name(gp(id, "ZIndexBehavior")) == "Global" then
			table.sort(list, function(a, b) if a.z ~= b.z then return a.z < b.z end return a.seq < b.seq end)
		end
		for _, e in ipairs(list) do draw_object(e) end
	end
	for _, id in ipairs(worlds) do
		local w, h = world_space(id, gclass(id))
		if w then draw_root(id, w, h, false) end
	end
	G("screen")
	for _, id in ipairs(screens) do draw_root(id, vw, vh, true) end
end

-- the topmost thing under the mouse that takes clicks
-- the mouse on a SurfaceGui or BillboardGui, in that GUI's own pixels (nil: not on it)
local function mouse_on(root, mx, my, cache)
	local map = world_maps[root]
	if not map then return mx, my end
	if cache[root] ~= nil then local c = cache[root] if c then return c[1], c[2] end return nil end
	local x, y
	if map.plane then
		local px, py, pz, fx, fy, fz, ux, uy, uz, fov = N.camera()
		local vw, vh = N.viewport()
		local cam, fwd, up = v3(px, py, pz), v3(fx, fy, fz), v3(ux, uy, uz)
		local right = fwd:Cross(up).Unit
		up = right:Cross(fwd).Unit
		local f = vh / (2 * math.tan(math.rad(fov) / 2))
		local dir = fwd + right * ((mx - vw / 2) / f) - up * ((my - vh / 2) / f)
		local facing = dir:Dot(map.n)
		if facing < 0 then
			local t = (map.origin - cam):Dot(map.n) / facing
			if t > 0 then
				local d = cam + dir * t - map.origin
				x, y = d:Dot(map.px) / map.px:Dot(map.px), d:Dot(map.py) / map.py:Dot(map.py)
			end
		end
	else
		x, y = mx - map.x, my - map.y
	end
	cache[root] = x and { x, y } or false
	return x, y
end

local function gui_under(mx, my)
	local best = nil
	local cache = {}
	for _, hit in ipairs(gui_hits) do
		local hx, hy = mouse_on(hit.root, mx, my, cache)
		local inside = hx and hx >= hit.x and hy >= hit.y and hx < hit.x + hit.w and hy < hit.y + hit.h
		local mx, my = hx, hy
		local c = hit.clip
		if inside and c then inside = mx >= c[1] and my >= c[2] and mx < c[1] + c[3] and my < c[2] + c[4] end
		if inside and N.exists(hit.id) then best = hit.id end
	end
	return best
end

gui_input = function()
	if #gui_hits == 0 and #gui_scrolls == 0 and not gui_hovered and not gui_pressed then
		N.gui_mouse(false)
		return
	end
	local mx, my, held, pressed, _, _, wheel = N.mouse()
	-- the mouse wheel scrolls the innermost ScrollingFrame under the mouse
	if wheel ~= 0 then
		for i = #gui_scrolls, 1, -1 do
			local f = gui_scrolls[i]
			local c = f.clip
			local inside = mx >= f.x and my >= f.y and mx < f.x + f.w and my < f.y + f.h
			if inside and c then inside = mx >= c[1] and my >= c[2] and mx < c[1] + c[3] and my < c[2] + c[4] end
			if inside and N.exists(f.id) then
				local canvas, view = props[f.id].AbsoluteCanvasSize, props[f.id].AbsoluteWindowSize
				local p = gp(f.id, "CanvasPosition")
				local y = math.clamp(p.Y - wheel * 60, 0, math.max(canvas.Y - view.Y, 0))
				if y ~= p.Y then
					props[f.id].CanvasPosition = v2(p.X, y)
					fire(f.id, "Changed", "CanvasPosition")
					fire(f.id, "Changed:CanvasPosition")
				end
				break
			end
		end
	end
	local top = gui_under(mx, my)
	if top ~= gui_hovered then
		if gui_hovered and N.exists(gui_hovered) then fire(gui_hovered, "MouseLeave", mx, my) end
		if top then fire(top, "MouseEnter", mx, my) end
		gui_hovered = top
	end
	if top then fire(top, "MouseMoved", mx, my) end
	local over_scroll = false
	for _, f in ipairs(gui_scrolls) do
		if mx >= f.x and my >= f.y and mx < f.x + f.w and my < f.y + f.h then over_scroll = true break end
	end
	N.gui_mouse(top ~= nil or over_scroll)
	local function input(state)
		return setmetatable({ KeyCode = Enum.KeyCode.Unknown, UserInputType = Enum.UserInputType.MouseButton1, UserInputState = state,
			Position = Vector3.new(mx, my, 0), Delta = Vector3.zero }, { __type = "InputObject" })
	end
	if pressed and top then
		gui_pressed = top
		fire(top, "MouseButton1Down", mx, my)
		fire(top, "InputBegan", input(Enum.UserInputState.Begin))
	end
	if not held and gui_pressed then
		local was = gui_pressed
		gui_pressed = nil
		if N.exists(was) then
			fire(was, "MouseButton1Up", mx, my)
			fire(was, "InputEnded", input(Enum.UserInputState.End))
			if was == top then
				fire(was, "MouseButton1Click")
				fire(was, "Activated", input(Enum.UserInputState.End), 1)
			end
		end
	end
end
gui_mouse_taken = function() return gui_hovered ~= nil end

-- ---- what scripts read of a laid-out GUI ----
local gui_special = {
	get = function(id, key)
		if key == "AbsoluteSize" or key == "AbsolutePosition" then
			local a = gui_abs[id]
			if not a then
				if gclass(id) == "ScreenGui" then local w, h = N.viewport() return key == "AbsoluteSize" and v2(w, h) or v2(0, 0) end
				return v2(0, 0)
			end
			return key == "AbsoluteSize" and v2(a[3], a[4]) or v2(a[1], a[2])
		end
		if key == "AbsoluteRotation" then return 0 end
		if key == "TextBounds" then
			local size = gp(id, "TextSize")
			local w, h = guess_text(display_text(id, gclass(id)), size)
			return v2(math.ceil(w), math.ceil(h))
		end
		if key == "TextFits" then return true end
		if key == "ContentText" then return display_text(id, gclass(id)) end
		if key == "GuiState" then
			if gui_pressed == id then return Enum.GuiState.Press end
			if gui_hovered == id then return Enum.GuiState.Hover end
			return Enum.GuiState.Idle
		end
	end,
	set = function(id, key, v)
		if key == "Font" then
			props[id] = props[id] or {}
			props[id].Font = v
			props[id].FontFace = Font.fromEnum(v)
			fire(id, "Changed", "Font")
			return true
		end
		if key == "AbsoluteSize" or key == "AbsolutePosition" or key == "TextBounds" then return true end
		return false
	end,
}
special.GuiObject = gui_special
special.GuiBase2d = gui_special
end

-- shared, legacy globals
_G = _G or {}
shared = {}
version = function() return "0.0.0" end
settings = function() return setmetatable({}, { __index = function() return setmetatable({}, { __index = function() return 0 end }) end }) end
UserSettings = settings
stats = function() return game_service("Stats") end
DateTime = {
	now = function() return { UnixTimestamp = os.time(), UnixTimestampMillis = os.time() * 1000, ToIsoDate = function() return os.date("!%Y-%m-%dT%H:%M:%SZ") end } end,
	fromUnixTimestamp = function(t) return { UnixTimestamp = t, UnixTimestampMillis = t * 1000 } end,
}
utf8 = utf8 or {}

-- ============================================================================================
-- require, script environments, starting scripts
-- ============================================================================================

local modules = {}
local loading = {}
local failed = {}
local script_env = getfenv and getfenv(1) or _G

function require(module)
	if type(module) == "number" then
		error("require(" .. module .. "): modules from the Roblox website aren't available in Wrath", 2)
	end
	local id = check(module, "require needs a ModuleScript")
	if modules[id] ~= nil then return modules[id] end
	if failed[id] then error("Requested module experienced an error while loading", 2) end
	if loading[id] then error("Requested module was required recursively", 2) end
	local source, name = N.source(id)
	if not source then error(tostring(N.name(id)) .. " has no code to run", 2) end
	loading[id] = true
	local chunk, err = loadstring(source, "=" .. name)
	if not chunk then
		loading[id] = nil
		error(err, 2)
	end
	setfenv(chunk, __make_env(id))
	local ok, result = pcall(chunk)
	loading[id] = nil
	if not ok then
		failed[id] = true
		error(result, 2)
	end
	if result == nil then error("Module code did not return exactly one value", 2) end
	modules[id] = result
	return result
end

function __make_env(id)
	return setmetatable({ script = wrap(id) }, { __index = script_env })
end

function __start_script(fn, id)
	spawn_fn(fn, N.name(id))
end

-- ============================================================================================
-- each frame
-- ============================================================================================

local players_ready = false
local input_was = {}

local function player_joined()
	if not know_player() then return end
	local p, character = player_id, character_id
	fire(players_id, "PlayerAdded", wrap(p))
	fire(p, "CharacterAdded", wrap(character))
end

local function step_input()
	local listening = signals[rawget(uis, "__id")]
	local any_actions = next(actions) ~= nil
	if not listening and not any_actions then return end
	for _, name in ipairs(KEYS) do
		local held = N.key(engine_key(name))
		local was = input_was[name] or false
		if held ~= was then
			input_was[name] = held
			local input = setmetatable({ KeyCode = Enum.KeyCode[name], UserInputType = Enum.UserInputType.Keyboard,
				UserInputState = held and Enum.UserInputState.Begin or Enum.UserInputState.End, Position = Vector3.zero, Delta = Vector3.zero }, { __type = "InputObject" })
			fire(rawget(uis, "__id"), held and "InputBegan" or "InputEnded", input, gui_focused)
			for action_name, a in pairs(actions) do
				for _, k in ipairs(a.keys) do
					if enum_name(k) == name then spawn_fn(a.fn, action_name, action_name, input.UserInputState, input) end
				end
			end
			if held and name == "Space" then fire(rawget(uis, "__id"), "JumpRequest") end
		end
	end
	local _, _, left, left_pressed, right, right_pressed = N.mouse()
	for button, held in pairs({ MouseButton1 = left, MouseButton2 = right }) do
		local was = input_was[button] or false
		if held ~= was then
			input_was[button] = held
			local input = setmetatable({ KeyCode = Enum.KeyCode.Unknown, UserInputType = Enum.UserInputType[button],
				UserInputState = held and Enum.UserInputState.Begin or Enum.UserInputState.End, Position = Vector3.new(N.mouse()) }, { __type = "InputObject" })
			fire(rawget(uis, "__id"), held and "InputBegan" or "InputEnded", input, gui_mouse_taken())
		end
	end
end

-- ProximityPrompts: press their key near them
local function step_prompts()
	if not root_part_id or N.humanoid_get("Health") <= 0 then return end
	for id, list in pairs(signals) do
		local triggered = list.Triggered
		if triggered and triggered:has_listeners() and N.exists(id) and class_of(id) == "ProximityPrompt" then
			local prompt = wrap(id)
			if prompt.Enabled ~= false then
				local key = enum_name(prompt.KeyboardKeyCode or Enum.KeyCode.E)
				local _, pressed = N.key(engine_key(key))
				if pressed then
					local parent = N.parent(id)
					local at = parent and get_native(parent, "Position")
					local me = get_native(root_part_id, "Position")
					if at and me and (at - me).Magnitude <= (prompt.MaxActivationDistance or 10) then
						triggered:Fire(wrap(player_id))
						fire(id, "TriggerEnded", wrap(player_id))
					end
				end
			end
		end
	end
end

function __step(dt, t, began, ended, events)
	now = t
	frame_dt = dt
	if not players_ready then
		players_ready = true
		player_joined_yet = true
		player_joined()
		start_playing_sounds()
	end
	step_sounds()

	-- the character died or came back
	for _, e in ipairs(events) do
		if e == "died" and humanoid_id then
			fire(humanoid_id, "HealthChanged", 0)
			fire(humanoid_id, "Died")
		elseif e == "spawned" and player_id then
			fire(humanoid_id, "HealthChanged", N.humanoid_get("Health"))
			fire(player_id, "CharacterAdded", character())
		end
	end

	-- touches
	for _, pair in ipairs(began) do
		fire(pair[1], "Touched", wrap(pair[2]))
	end
	for _, pair in ipairs(ended) do
		local hit = root_part_id and wrap(root_part_id)
		fire(pair[1], "TouchEnded", hit)
	end

	step_input()
	gui_input()
	step_prompts()

	-- RunService's events, then whoever's sleep is over, then deferred threads
	local rs = rawget(run_service, "__id")
	fire(rs, "Stepped", t, dt)
	fire(rs, "PreSimulation", dt)
	step_tweens(dt)
	fire(rs, "Heartbeat", dt)
	fire(rs, "PostSimulation", dt)
	fire(rs, "RenderStepped", dt)
	fire(rs, "PreRender", dt)

	local due = {}
	local i = 1
	while i <= #sleeping do
		local s = sleeping[i]
		if s.wake <= now then
			table.insert(due, s)
			table.remove(sleeping, i)
		else
			i += 1
		end
	end
	for _, s in ipairs(due) do resume(s.co, now - s.start) end

	local queue = deferred
	deferred = {}
	for _, d in ipairs(queue) do resume(d.co, table.unpack(d.args, 1, d.args.n)) end

	step_gui()
end
