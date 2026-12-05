--!strict
-- A tiny platformer controller: A/D or arrows to run, Space/W/Up to jump.
local script = {}
local speed = 6
local jump = 11
local gravity = 30
local vy = 0
local ground

function script.start(obj)
	ground = wrath.find("Ground")
	wrath.log("A/D to move, Space to jump")
end

function script.update(obj, dt: number)
	local p = obj.position
	local x = p.x
	if wrath.key_held("a") or wrath.key_held("left") then x -= speed * dt end
	if wrath.key_held("d") or wrath.key_held("right") then x += speed * dt end

	vy -= gravity * dt
	local y = p.y + vy * dt
	obj.position = vector.create(x, y, p.z)

	local on_ground = false
	if ground and vy <= 0 and obj:overlaps(ground) then
		-- stand on top of the ground
		local top = ground.position.y + ground.scale.y / 2
		obj.position = vector.create(x, top + obj.scale.y / 2, p.z)
		vy = 0
		on_ground = true
	end
	if on_ground and (wrath.key_pressed("space") or wrath.key_pressed("w") or wrath.key_pressed("up")) then
		vy = jump
	end
	if y < -20 then -- fell off: start again
		obj.position = vector.create(0, 2, p.z)
		vy = 0
	end
end

return script
