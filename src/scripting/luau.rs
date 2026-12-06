//! Luau scripts. A script returns a table with `start(obj)` and `update(obj, dt)`; it's run once
//! per object, so each object gets its own table and locals.

use std::path::Path;

use glam::Vec4;
use mlua::{FromLua, Function, IntoLua, Lua, Table, UserData, UserDataFields, UserDataMethods, Value, Variadic};

use super::{Field, Level};
use crate::scene::EntityId;

fn fail(e: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(e.into())
}

/// An object in the running scene, as scripts see it.
#[derive(Clone, Copy)]
struct Obj(EntityId);

impl FromLua for Obj {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(*ud.borrow::<Obj>()?),
            other => Err(fail(format!("Expected an object, got {}", other.type_name()))),
        }
    }
}

fn vector(v: Vec4) -> Value {
    Value::Vector(mlua::Vector::new(v.x, v.y, v.z))
}

fn read3(value: Value) -> mlua::Result<Vec4> {
    match value {
        Value::Vector(v) => Ok(Vec4::new(v.x(), v.y(), v.z(), 0.0)),
        Value::Table(t) => Ok(Vec4::new(t.get(1)?, t.get(2)?, t.get(3)?, 0.0)),
        other => Err(fail(format!("Expected a vector, got {}", other.type_name()))),
    }
}

fn color_table(lua: &Lua, c: Vec4) -> mlua::Result<Table> {
    let v = (c * 255.0).to_array().map(|v| (v * 100.0).round() / 100.0);
    //readable as c[1] or c.r
    let t = lua.create_sequence_from(v)?;
    for (key, value) in ["r", "g", "b", "a"].into_iter().zip(v) {
        t.set(key, value)?;
    }
    Ok(t)
}

/// A colour from a table of 0-255 numbers ({255, 128, 0} or {r = 255, g = 128, b = 0}, alpha
/// 255 if left out) or a hex code string.
fn read_color(v: Value) -> mlua::Result<Vec4> {
    match v {
        Value::String(code) => {
            let code = code.to_str()?.to_string();
            wrath_game_engine::color::hex(&code).ok_or_else(|| fail(format!("{code:?} isn't a colour code; use one like \"#ff8000\"")))
        }
        Value::Table(t) => {
            let n = |i: usize, k: &str| -> mlua::Result<Option<f32>> {
                Ok(t.get::<Option<f32>>(i)?.or(t.get::<Option<f32>>(k)?))
            };
            let (Some(r), Some(g), Some(b)) = (n(1, "r")?, n(2, "g")?, n(3, "b")?) else {
                return Err(fail("A colour needs red, green and blue: {255, 128, 0}"));
            };
            Ok(Vec4::new(r, g, b, n(4, "a")?.unwrap_or(255.0)) / 255.0)
        }
        _ => Err(fail("Use a colour like {255, 128, 0} or \"#ff8000\"")),
    }
}

fn get(o: Obj, field: Field) -> mlua::Result<Vec4> {
    super::get(o.0, field).ok_or_else(|| fail("This object has been destroyed"))
}

fn set(o: Obj, field: Field, v: Vec4) -> mlua::Result<()> {
    if super::set(o.0, field, v) { Ok(()) } else { Err(fail("This object has been destroyed")) }
}

impl UserData for Obj {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("id", |_, o| Ok(o.0));
        fields.add_field_method_get("name", |_, o| super::name(o.0).ok_or_else(|| fail("This object has been destroyed")));
        fields.add_field_method_set("name", |_, o, v: String| {
            super::set_name(o.0, &v);
            Ok(())
        });
        for (name, field) in [("position", Field::Position), ("rotation", Field::Rotation), ("scale", Field::Scale)] {
            fields.add_field_method_get(name, move |_, o| Ok(vector(get(*o, field)?)));
            fields.add_field_method_set(name, move |_, o, v: Value| set(*o, field, read3(v)?));
        }
        //0-255, like the inspector: {r, g, b, a}; set with a table or a hex code ("#ff8000")
        fields.add_field_method_get("color", |lua, o| color_table(lua, get(*o, Field::Color)?));
        fields.add_field_method_set("color", |_, o, v: Value| set(*o, Field::Color, read_color(v)?));
        fields.add_field_method_get("active", |_, o| Ok(get(*o, Field::Active)?.x != 0.0));
        fields.add_field_method_set("active", |_, o, v: bool| set(*o, Field::Active, Vec4::splat(if v { 1.0 } else { 0.0 })));
        fields.add_field_method_get("exists", |_, o| Ok(super::exists(o.0)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("overlaps", |_, o, other: Obj| Ok(super::overlaps(o.0, other.0)));
        methods.add_method("destroy", |_, o, ()| {
            super::destroy(o.0);
            Ok(())
        });
        methods.add_meta_method(mlua::MetaMethod::Eq, |_, o, other: Obj| Ok(o.0 == other.0));
        methods.add_meta_method(mlua::MetaMethod::ToString, |_, o, ()| Ok(format!("Object({})", super::name(o.0).unwrap_or_default())));
    }
}

fn to_text(values: &Variadic<Value>) -> String {
    values.iter().map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}"))).collect::<Vec<_>>().join("\t")
}

/// A value `wrath.save` can keep: a number, text, true/false, or nil to forget it.
fn to_json(value: Value) -> mlua::Result<serde_json::Value> {
    Ok(match value {
        Value::Nil => serde_json::Value::Null,
        Value::Boolean(b) => b.into(),
        Value::Integer(i) => i.into(),
        Value::Number(n) => serde_json::Number::from_f64(n).map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::String(s) => s.to_str()?.to_string().into(),
        other => return Err(fail(format!("wrath.save keeps numbers, text and true/false, not a {}", other.type_name()))),
    })
}

fn from_json(lua: &Lua, value: serde_json::Value) -> mlua::Result<Value> {
    Ok(match value {
        serde_json::Value::Bool(b) => Value::Boolean(b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => Value::String(lua.create_string(&s)?),
        _ => Value::Nil,
    })
}

pub struct Luau {
    lua: Lua,
    instances: Vec<Table>,
}

impl Luau {
    pub fn new() -> Self {
        let lua = Lua::new();
        if let Err(e) = Self::install(&lua) {
            super::log(Level::Error, format!("Couldn't set up Luau: {e}"));
        }
        Self { lua, instances: Vec::new() }
    }

    /// The `wrath` global and a `print` that writes to the console.
    fn install(lua: &Lua) -> mlua::Result<()> {
        let wrath = lua.create_table()?;
        let f = |lua: &Lua, t: &Table, name: &str, func: Function| -> mlua::Result<()> {
            let _ = lua;
            t.set(name, func)
        };
        f(lua, &wrath, "log", lua.create_function(|_, values: Variadic<Value>| {
            super::log(Level::Info, to_text(&values));
            Ok(())
        })?)?;
        f(lua, &wrath, "find", lua.create_function(|_, name: String| Ok(super::find(&name).map(Obj)))?)?;
        f(lua, &wrath, "spawn", lua.create_function(|_, shape: Option<String>| {
            super::spawn(shape.as_deref().unwrap_or("")).map(Obj).map_err(fail)
        })?)?;
        f(lua, &wrath, "instantiate", lua.create_function(|_, o: Obj| super::instantiate(o.0).map(Obj).ok_or_else(|| fail("That object has been destroyed")))?)?;
        f(lua, &wrath, "destroy", lua.create_function(|_, o: Obj| {
            super::destroy(o.0);
            Ok(())
        })?)?;
        f(lua, &wrath, "overlaps", lua.create_function(|_, (a, b): (Obj, Obj)| Ok(super::overlaps(a.0, b.0)))?)?;
        f(lua, &wrath, "key_held", lua.create_function(|_, k: String| super::key(&k, false).map_err(fail))?)?;
        f(lua, &wrath, "key_pressed", lua.create_function(|_, k: String| super::key(&k, true).map_err(fail))?)?;
        f(lua, &wrath, "mouse_held", lua.create_function(|_, b: Option<String>| {
            Ok(super::mouse(super::mouse_button(b.as_deref().unwrap_or("left")).map_err(fail)?, false))
        })?)?;
        f(lua, &wrath, "mouse_pressed", lua.create_function(|_, b: Option<String>| {
            Ok(super::mouse(super::mouse_button(b.as_deref().unwrap_or("left")).map_err(fail)?, true))
        })?)?;
        f(lua, &wrath, "mouse_position", lua.create_function(|_, ()| {
            let p = super::mouse_position();
            Ok(Value::Vector(mlua::Vector::new(p.x, p.y, 0.0)))
        })?)?;
        f(lua, &wrath, "mouse_world", lua.create_function(|_, ()| {
            let p = super::mouse_world();
            Ok(Value::Vector(mlua::Vector::new(p.x, p.y, p.z)))
        })?)?;
        f(lua, &wrath, "time", lua.create_function(|_, ()| Ok(super::time()))?)?;
        f(lua, &wrath, "play_sound", lua.create_function(|_, (path, volume): (String, Option<f32>)| {
            super::play_sound(&path, volume.unwrap_or(1.0));
            Ok(())
        })?)?;
        f(lua, &wrath, "save", lua.create_function(|_, (key, value): (String, Value)| {
            super::save(&key, to_json(value)?).map_err(fail)
        })?)?;
        f(lua, &wrath, "load", lua.create_function(|lua, (key, default): (String, Value)| {
            Ok(match super::load(&key) {
                Some(v) => from_json(lua, v)?,
                None => default,
            })
        })?)?;
        f(lua, &wrath, "rgb", lua.create_function(|lua, (r, g, b, a): (f32, f32, f32, Option<f32>)| lua.create_sequence_from([r, g, b, a.unwrap_or(255.0)]))?)?;
        f(lua, &wrath, "hex", lua.create_function(|lua, code: String| color_table(lua, read_color(Value::String(lua.create_string(&code)?))?))?)?;
        lua.globals().set("wrath", wrath)?;
        lua.globals().set("print", lua.create_function(|_, values: Variadic<Value>| {
            super::log(Level::Info, to_text(&values));
            Ok(())
        })?)?;
        Ok(())
    }

    pub fn load(&mut self, path: &Path, _entity: EntityId) -> Result<usize, String> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let source = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let table: Table = self.lua.load(&source).set_name(format!("@{name}")).eval()
            .map_err(|e| e.to_string())
            .and_then(|v: Value| match v {
                Value::Table(t) => Ok(t),
                _ => Err(format!("{name} must end with `return script` (a table with start and update)")),
            })?;
        self.instances.push(table);
        Ok(self.instances.len() - 1)
    }

    pub fn call(&mut self, handle: usize, entity: EntityId, dt: Option<f32>) -> Result<(), String> {
        let table = &self.instances[handle];
        let name = if dt.is_some() { "update" } else { "start" };
        let Some(func) = table.get::<Option<Function>>(name).map_err(|e| e.to_string())? else { return Ok(()) };
        let obj = Obj(entity).into_lua(&self.lua).map_err(|e| e.to_string())?;
        match dt {
            Some(dt) => func.call::<()>((obj, dt)),
            None => func.call::<()>(obj),
        }
        .map_err(|e| e.to_string())
    }
}
