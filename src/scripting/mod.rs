//! Play mode's scripts. Every language sees the same small API, implemented once here:
//! read and write an object's transform/colour/active flag, find objects by name, spawn,
//! copy and destroy them, check overlaps, and read input. Each language module only turns
//! these into its own idioms.
//!
//! While scripts run, the world they act on is reached through a thread-local pointer set by
//! `World::enter`, so the language runtimes don't need to own it.

pub mod luau;
#[cfg(feature = "python")]
pub mod python;
pub mod rust;

use std::cell::Cell;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec4};
use wrath_game_engine::{Engine, Key, MouseButton};

use crate::scene::{Entity, EntityId, Scene, Shape};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Clone)]
pub struct Log {
    pub level: Level,
    pub text: String,
}

pub struct Input {
    held: Vec<bool>,
    pressed: Vec<bool>,
    pub mouse: Vec2,
    mouse_held: [bool; 3],
    mouse_pressed: [bool; 3],
}

impl Input {
    pub fn empty() -> Self {
        Self { held: vec![false; 512], pressed: vec![false; 512], mouse: Vec2::ZERO, mouse_held: [false; 3], mouse_pressed: [false; 3] }
    }

    /// This frame's keys and buttons; the mouse is measured from `origin` (the game view's corner).
    pub fn read(engine: &Engine, origin: Vec2) -> Self {
        let held = (0..512).map(|k| engine.key_held(Key(k))).collect();
        let pressed = (0..512).map(|k| engine.key_pressed(Key(k))).collect();
        let buttons = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];
        Self {
            held,
            pressed,
            mouse: engine.mouse_position() - origin,
            mouse_held: buttons.map(|b| engine.mouse_held(b)),
            mouse_pressed: buttons.map(|b| engine.mouse_pressed(b)),
        }
    }
}

/// The running game: a copy of the scene that scripts change, plus this frame's input.
pub struct World {
    pub scene: Scene,
    pub input: Input,
    pub time: f32,
    pub logs: Vec<Log>,
    pub project: PathBuf,
}

thread_local! {
    static WORLD: Cell<*mut World> = const { Cell::new(std::ptr::null_mut()) };
}

impl World {
    /// Makes this world the one script calls act on while `f` runs.
    pub fn enter<R>(&mut self, f: impl FnOnce() -> R) -> R {
        let previous = WORLD.with(|w| w.replace(self));
        let result = f();
        WORLD.with(|w| w.set(previous));
        result
    }
}

/// Runs `f` on the current world. Script calls outside play mode get None.
pub fn with_world<R>(f: impl FnOnce(&mut World) -> R) -> Option<R> {
    let ptr = WORLD.with(Cell::get);
    // Safety: the pointer is only set inside `World::enter`, which holds `&mut World` for as long
    // as it stays set, and the scripts it calls run on this thread.
    unsafe { ptr.as_mut() }.map(f)
}

pub fn log(level: Level, text: impl Into<String>) {
    let text = text.into();
    if with_world(|w| w.logs.push(Log { level, text: text.clone() })).is_none() {
        eprintln!("{text}");
    }
}

// ---- the API every language shares ----

#[derive(Clone, Copy)]
pub enum Field {
    Position,
    Rotation,
    Scale,
    Color,
    Active,
}

impl Field {
    pub fn from_index(i: u32) -> Option<Field> {
        Some(match i {
            0 => Field::Position,
            1 => Field::Rotation,
            2 => Field::Scale,
            3 => Field::Color,
            4 => Field::Active,
            _ => return None,
        })
    }
}

/// Reads a field into up to 4 numbers. None if the object is gone.
pub fn get(id: EntityId, field: Field) -> Option<Vec4> {
    with_world(|w| {
        let e = w.scene.get(id)?;
        Some(match field {
            Field::Position => e.transform.position.extend(0.0),
            Field::Rotation => e.transform.rotation.extend(0.0),
            Field::Scale => e.transform.scale.extend(0.0),
            Field::Color => e.color,
            Field::Active => Vec4::splat(if e.active { 1.0 } else { 0.0 }),
        })
    })
    .flatten()
}

pub fn set(id: EntityId, field: Field, v: Vec4) -> bool {
    with_world(|w| {
        let Some(e) = w.scene.get_mut(id) else { return false };
        match field {
            Field::Position => e.transform.position = v.truncate(),
            Field::Rotation => e.transform.rotation = v.truncate(),
            Field::Scale => e.transform.scale = v.truncate(),
            Field::Color => e.color = v,
            Field::Active => e.active = v.x != 0.0,
        }
        true
    })
    .unwrap_or(false)
}

pub fn name(id: EntityId) -> Option<String> {
    with_world(|w| w.scene.get(id).map(|e| e.name.clone())).flatten()
}

pub fn set_name(id: EntityId, name: &str) {
    with_world(|w| {
        if let Some(e) = w.scene.get_mut(id) {
            e.name = name.to_string();
        }
    });
}

pub fn exists(id: EntityId) -> bool {
    with_world(|w| w.scene.get(id).is_some()).unwrap_or(false)
}

pub fn find(name: &str) -> Option<EntityId> {
    with_world(|w| w.scene.find_by_name(name)).flatten()
}

/// A new object with a built-in shape ("cube", "sphere", "quad"...), or an empty one for "".
pub fn spawn(shape: &str) -> Result<EntityId, String> {
    let shape = if shape.is_empty() {
        Shape::None
    } else if crate::names::primitive(shape).is_some() {
        Shape::Primitive(shape.to_lowercase())
    } else {
        return Err(format!("Unknown shape {shape:?}"));
    };
    with_world(|w| {
        let unlit = w.scene.settings.mode == crate::scene::Mode::TwoD;
        let mut e = Entity { name: crate::scene::capitalise(shape_name(&shape)), shape, ..Default::default() };
        if unlit {
            e.material.shading = crate::scene::Shading::Unlit;
        }
        w.scene.add(e)
    })
    .ok_or_else(|| "Not playing".into())
}

fn shape_name(shape: &Shape) -> &str {
    match shape {
        Shape::Primitive(p) => p,
        _ => "object",
    }
}

/// A copy of an object and everything under it (its script runs too, like a prefab).
pub fn instantiate(id: EntityId) -> Option<EntityId> {
    with_world(|w| {
        let copy = w.scene.duplicate(id)?;
        let name = w.scene.get(id)?.name.clone();
        w.scene.get_mut(copy)?.name = name;
        Some(copy)
    })
    .flatten()
}

pub fn destroy(id: EntityId) {
    with_world(|w| w.scene.remove(id));
}

/// Whether two objects' boxes overlap, using their world position and scale
/// (a unit cube/quad scaled by the object, which matches the built-in shapes).
pub fn overlaps(a: EntityId, b: EntityId) -> bool {
    with_world(|w| {
        let bounds = |id| {
            let m = w.scene.world_matrix(id);
            let (scale, _, position) = m.to_scale_rotation_translation();
            let half = scale.abs() / 2.0;
            (position - half, position + half)
        };
        if w.scene.get(a).is_none() || w.scene.get(b).is_none() {
            return false;
        }
        let ((amin, amax), (bmin, bmax)) = (bounds(a), bounds(b));
        let two_d = w.scene.settings.mode == crate::scene::Mode::TwoD;
        let axes = if two_d { 2 } else { 3 };
        (0..axes).all(|i| amin[i] <= bmax[i] && bmin[i] <= amax[i])
    })
    .unwrap_or(false)
}

pub fn key(name: &str, pressed: bool) -> Result<bool, String> {
    let key = crate::names::key(name)?;
    Ok(with_world(|w| {
        let list = if pressed { &w.input.pressed } else { &w.input.held };
        list.get(key.0 as usize).copied().unwrap_or(false)
    })
    .unwrap_or(false))
}

pub fn mouse_button(name: &str) -> Result<usize, String> {
    match name.to_lowercase().as_str() {
        "left" => Ok(0),
        "middle" => Ok(1),
        "right" => Ok(2),
        _ => Err(format!("Unknown mouse button {name:?}, use \"left\", \"middle\" or \"right\"")),
    }
}

pub fn mouse(button: usize, pressed: bool) -> bool {
    with_world(|w| if pressed { w.input.mouse_pressed[button] } else { w.input.mouse_held[button] }).unwrap_or(false)
}

pub fn mouse_position() -> Vec2 {
    with_world(|w| w.input.mouse).unwrap_or(Vec2::ZERO)
}

pub fn time() -> f32 {
    with_world(|w| w.time).unwrap_or(0.0)
}

// ---- running scripts ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Python,
    Luau,
    Rust,
}

impl Language {
    pub fn of(path: &str) -> Option<Language> {
        match Path::new(path).extension()?.to_str()? {
            "py" => Some(Language::Python),
            "luau" | "lua" => Some(Language::Luau),
            "rs" => Some(Language::Rust),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Language::Python => "py",
            Language::Luau => "luau",
            Language::Rust => "rs",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Language::Python => include_str!("templates/script.py"),
            Language::Luau => include_str!("templates/script.luau"),
            Language::Rust => include_str!("templates/script.rs"),
        }
    }
}

/// A script attached to one object.
struct Instance {
    entity: EntityId,
    language: Language,
    /// Index into that language's own list of loaded scripts.
    handle: usize,
    started: bool,
    failed: bool,
}

/// All the scripts of one play session.
pub struct Scripts {
    instances: Vec<Instance>,
    luau: luau::Luau,
    #[cfg(feature = "python")]
    python: Option<python::PyScripts>,
    rust: Option<rust::RustScripts>,
}

impl Scripts {
    /// Rust scripts must be compiled first; see `rust::build`.
    pub fn new(rust: Option<rust::RustScripts>) -> Self {
        Self {
            instances: Vec::new(),
            luau: luau::Luau::new(),
            #[cfg(feature = "python")]
            python: None,
            rust,
        }
    }

    /// Loads scripts for objects that don't have one running yet (new ones from instantiate
    /// too), then calls their start and update.
    pub fn update(&mut self, world: &mut World, dt: f32) {
        world.enter(|| {
            self.attach_new();
            for i in 0..self.instances.len() {
                let inst = &self.instances[i];
                if inst.failed || !exists(inst.entity) {
                    continue;
                }
                let active = with_world(|w| w.scene.active_in_hierarchy(inst.entity)).unwrap_or(false);
                if !active {
                    continue;
                }
                let (entity, language, handle) = (inst.entity, inst.language, inst.handle);
                let mut result = Ok(());
                if !self.instances[i].started {
                    self.instances[i].started = true;
                    result = self.call(language, handle, entity, None);
                }
                if result.is_ok() {
                    result = self.call(language, handle, entity, Some(dt));
                }
                if let Err(e) = result {
                    log(Level::Error, e);
                    self.instances[i].failed = true;
                }
            }
            self.instances.retain(|i| exists(i.entity));
        });
    }

    fn attach_new(&mut self) {
        let wanted: Vec<(EntityId, String, PathBuf)> = with_world(|w| {
            w.scene.entities.iter()
                .filter_map(|e| Some((e.id, e.script.clone()?, w.project.clone())))
                .filter(|(id, _, _)| !self.instances.iter().any(|i| i.entity == *id))
                .collect()
        })
        .unwrap_or_default();
        for (entity, script, project) in wanted {
            let path = project.join(&script);
            let Some(language) = Language::of(&script) else {
                log(Level::Error, format!("{script}: scripts must end in .py, .luau or .rs"));
                self.instances.push(Instance { entity, language: Language::Luau, handle: 0, started: true, failed: true });
                continue;
            };
            let loaded = match language {
                Language::Luau => self.luau.load(&path, entity),
                #[cfg(feature = "python")]
                Language::Python => match &mut self.python {
                    Some(py) => py.load(&path, entity),
                    None => python::PyScripts::new().and_then(|mut py| {
                        let handle = py.load(&path, entity);
                        self.python = Some(py);
                        handle
                    }),
                },
                #[cfg(not(feature = "python"))]
                Language::Python => Err("This editor was built without Python support".to_string()),
                Language::Rust => match &mut self.rust {
                    Some(rust) => rust.load(&script, entity),
                    None => Err(format!("{script}: the Rust scripts weren't compiled")),
                },
            };
            match loaded {
                Ok(handle) => self.instances.push(Instance { entity, language, handle, started: false, failed: false }),
                Err(e) => {
                    log(Level::Error, e);
                    self.instances.push(Instance { entity, language, handle: 0, started: true, failed: true });
                }
            }
        }
    }

    /// `dt` None calls start, Some calls update.
    fn call(&mut self, language: Language, handle: usize, entity: EntityId, dt: Option<f32>) -> Result<(), String> {
        match language {
            Language::Luau => self.luau.call(handle, entity, dt),
            #[cfg(feature = "python")]
            Language::Python => self.python.as_mut().map_or(Ok(()), |py| py.call(handle, entity, dt)),
            #[cfg(not(feature = "python"))]
            Language::Python => Ok(()),
            Language::Rust => self.rust.as_mut().map_or(Ok(()), |r| r.call(handle, entity, dt)),
        }
    }
}
