-- Types for the Wrath editor's Luau API, for the Luau Language Server in VS Code.
-- Written by the editor; changes are overwritten.

declare class WrathObject
	id: number
	name: string
	position: vector
	rotation: vector
	scale: vector
	color: { number }
	active: boolean
	exists: boolean
	function overlaps(self, other: WrathObject): boolean
	function destroy(self): ()
end

declare wrath: {
	log: (...any) -> (),
	find: (name: string) -> WrathObject?,
	spawn: (shape: string?) -> WrathObject,
	instantiate: (object: WrathObject) -> WrathObject,
	destroy: (object: WrathObject) -> (),
	overlaps: (a: WrathObject, b: WrathObject) -> boolean,
	key_held: (key: string) -> boolean,
	key_pressed: (key: string) -> boolean,
	mouse_held: (button: string?) -> boolean,
	mouse_pressed: (button: string?) -> boolean,
	mouse_position: () -> vector,
	time: () -> number,
}
