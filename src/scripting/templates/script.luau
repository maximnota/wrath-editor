--!strict
-- Each object this script is on gets its own copy of this table and its locals.
local script = {}
local speed = 5

-- Runs once, before the first update.
function script.start(obj)
	wrath.log("Hello from " .. obj.name)
end

-- Runs every frame. dt is the seconds since the last frame.
function script.update(obj, dt: number)
	local move = 0
	if wrath.key_held("left") or wrath.key_held("a") then
		move -= 1
	end
	if wrath.key_held("right") or wrath.key_held("d") then
		move += 1
	end
	obj.position += vector.create(move * speed * dt, 0, 0)
end

return script
