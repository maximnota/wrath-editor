//! Play mode's scripts. Every language sees the same small API, implemented once here:
//! read and write an object's transform/colour/active flag, find objects by name, spawn,
//! copy and destroy them, check overlaps, and read input. Each language module only turns
//! these into its own idioms.
//!
//! While scripts run, the world they act on is reached through a thread-local pointer set by
//! `World::enter`, so the language runtimes don't need to own it.

pub mod luau;
pub mod rbx;
#[cfg(feature = "python")]
pub mod python;
pub mod rust;

use std::cell::Cell;
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3, Vec4};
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
    /// The game view's size in pixels.
    pub view: Vec2,
    mouse_held: [bool; 3],
    mouse_pressed: [bool; 3],
    /// How far the mouse wheel turned this frame (up is positive).
    pub wheel: f32,
}

impl Input {
    pub fn empty() -> Self {
        Self { held: vec![false; 512], pressed: vec![false; 512], mouse: Vec2::ZERO, view: Vec2::new(1280.0, 720.0), mouse_held: [false; 3], mouse_pressed: [false; 3], wheel: 0.0 }
    }

    /// This frame's keys and buttons; the mouse is measured from `origin` (the game view's corner).
    pub fn read(engine: &Engine, origin: Vec2, view: Vec2) -> Self {
        let held = (0..512).map(|k| engine.key_held(Key(k))).collect();
        let pressed = (0..512).map(|k| engine.key_pressed(Key(k))).collect();
        let buttons = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];
        let mut input = Self {
            held,
            pressed,
            mouse: engine.mouse_position() - origin,
            view,
            mouse_held: buttons.map(|b| engine.mouse_held(b)),
            mouse_pressed: buttons.map(|b| engine.mouse_pressed(b)),
            wheel: engine.mouse_wheel().y,
        };
        //a click the test harness asked for: pressed for a few frames at that point, then let go
        TEST_CLICK.with(|c| {
            if let Some((at, frame)) = c.get() {
                input.mouse = at;
                input.mouse_held[0] = frame < 4;
                input.mouse_pressed[0] = frame == 0;
                c.set((frame < 6).then_some((at, frame + 1)));
            }
        });
        TEST_WHEEL.with(|c| {
            if let Some((at, turn)) = c.take() {
                input.mouse = at;
                input.wheel = turn;
            }
        });
        input
    }
}

thread_local! {
    static TEST_CLICK: Cell<Option<(Vec2, u32)>> = const { Cell::new(None) };
    static TEST_WHEEL: Cell<Option<(Vec2, f32)>> = const { Cell::new(None) };
}

/// For the test harness: turns the mouse wheel (up is positive) with the mouse at `at`.
pub fn test_wheel(at: Vec2, turn: f32) {
    TEST_WHEEL.with(|c| c.set(Some((at, turn))));
}

/// For the test harness: clicks the game view at `at` (pixels from its top left).
pub fn test_click(at: Vec2) {
    TEST_CLICK.with(|c| c.set(Some((at, 0))));
}

/// The running game: a copy of the scene that scripts change, plus this frame's input.
pub struct World {
    pub scene: Scene,
    pub input: Input,
    pub time: f32,
    pub logs: Vec<Log>,
    pub project: PathBuf,
    /// The player's character in an imported Roblox place: what its Humanoid says, shared by
    /// the character controller and Roblox scripts.
    pub player: Option<PlayerState>,
    /// Parts that scripts moved, resized, made or destroyed this frame, so collisions can follow.
    pub changed: Vec<EntityId>,
    /// A Roblox place's GUIs this frame, laid out by its scripts runtime, to draw.
    pub gui: Vec<crate::gui::Cmd>,
    /// Where the game was last seen from (for BillboardGuis).
    pub camera: crate::gui::CameraInfo,
    /// The mouse is over a GUI that takes it (a button, a scrolling list): the game's camera
    /// leaves the mouse wheel alone then.
    pub gui_mouse: bool,
    /// What scripts asked of sounds this frame.
    pub sounds: Vec<SoundCmd>,
    /// Sound objects that finished playing since scripts last looked.
    pub sounds_ended: Vec<EntityId>,
    /// ParticleEmitter:Emit calls this frame: emitter, how many.
    pub particle_bursts: Vec<(EntityId, u32)>,
    /// Emitter properties scripts set (Enabled, Rate...).
    pub particle_changes: Vec<(EntityId, String, serde_json::Value)>,
}

/// Playing, stopping or changing a Sound object.
#[derive(Clone, Debug)]
pub enum SoundCmd {
    /// `rolloff`: how far it's heard at full volume and at all, for one in a part.
    Play { entity: EntityId, content: String, volume: f32, speed: f32, looped: bool, from: f32, rolloff: (f32, f32) },
    Stop(EntityId),
    Set { entity: EntityId, volume: f32, speed: f32 },
    /// A sound file of the project, played once from start to end (scripts' `play_sound`).
    PlayFile { path: String, volume: f32 },
}

/// A Roblox character's state.
#[derive(Clone, Debug)]
pub struct PlayerState {
    /// The character Model, its Humanoid, HumanoidRootPart and the Player object.
    pub model: EntityId,
    pub humanoid: EntityId,
    pub root_part: EntityId,
    pub player: Option<EntityId>,
    /// The middle of the character (where the HumanoidRootPart is).
    pub position: Vec3,
    pub health: f32,
    pub max_health: f32,
    pub walk_speed: f32,
    pub jump_power: f32,
    /// Seconds from dying to coming back (Players.RespawnTime).
    pub respawn_time: f32,
    /// Counting down to respawning, while dead.
    pub respawn_in: Option<f32>,
    /// A script moved the character: put it here.
    pub teleport: Option<Vec3>,
    /// A script chose where it comes back (a SpawnLocation's top).
    pub spawn: Option<Vec3>,
    /// What happened this frame, for scripts: died, spawned.
    pub events: Vec<PlayerEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerEvent {
    Died,
    Spawned,
}

impl PlayerState {
    pub fn new(model: EntityId, humanoid: EntityId, root_part: EntityId, position: Vec3) -> Self {
        Self {
            model,
            humanoid,
            root_part,
            player: None,
            position,
            health: 100.0,
            max_health: 100.0,
            walk_speed: 16.0,
            jump_power: 50.0,
            respawn_time: 5.0,
            respawn_in: None,
            teleport: None,
            spawn: None,
            events: Vec::new(),
        }
    }

    pub fn dead(&self) -> bool {
        self.respawn_in.is_some() || self.health <= 0.0
    }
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
    } else if crate::shapes::known(shape) {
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

/// The point of the game world under the mouse, on the z = 0 plane (where a 2D game is).
pub fn mouse_world() -> Vec3 {
    with_world(|w| {
        //the mouse is in window points, the view's size too
        w.camera.on_ground_plane(w.input.mouse * (w.camera.view / w.input.view.max(Vec2::ONE)))
    })
    .flatten()
    .unwrap_or(Vec3::ZERO)
}

pub fn time() -> f32 {
    with_world(|w| w.time).unwrap_or(0.0)
}

/// Plays a sound file from the project ("sounds/jump.wav"), 0-1 volume. Many can play at once.
pub fn play_sound(path: &str, volume: f32) {
    with_world(|w| w.sounds.push(SoundCmd::PlayFile { path: path.to_string(), volume: volume.max(0.0) }));
}

/// Where a game's saved values live: `~/.wrath/saves/<project name>.json`, outside the project
/// so an exported game (and its read-only app bundle) keeps them too.
fn save_file(project: &Path) -> PathBuf {
    let name = std::fs::read_to_string(project.join("project.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("name")?.as_str().map(String::from))
        .or_else(|| project.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "game".into());
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".wrath").join("saves").join(format!("{name}.json"))
}

fn read_saves(file: &Path) -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(file).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| match v {
            serde_json::Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// Keeps a value (a number, text or true/false; null forgets it) between runs of the game.
pub fn save(key: &str, value: serde_json::Value) -> Result<(), String> {
    let project = with_world(|w| w.project.clone()).ok_or("Not playing")?;
    let file = save_file(&project);
    let mut saves = read_saves(&file);
    if value.is_null() {
        saves.remove(key);
    } else {
        saves.insert(key.to_string(), value);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't save {key}: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&serde_json::Value::Object(saves)).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| format!("Couldn't save {key}: {e}"))
}

/// A value kept with `save`, or None if there isn't one.
pub fn load(key: &str) -> Option<serde_json::Value> {
    let project = with_world(|w| w.project.clone())?;
    read_saves(&save_file(&project)).remove(key)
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
    /// Roblox's API, for the Script/LocalScript/ModuleScript objects of an imported place.
    roblox: Option<rbx::Runtime>,
    roblox_failed: bool,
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
            roblox: None,
            roblox_failed: false,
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

            if self.roblox.is_none() && !self.roblox_failed
                && with_world(|w| rbx::wanted(&w.scene)).unwrap_or(false)
            {
                match rbx::Runtime::new() {
                    Ok(runtime) => self.roblox = Some(runtime),
                    Err(e) => {
                        log(Level::Error, format!("Roblox scripts couldn't start: {e}"));
                        self.roblox_failed = true;
                    }
                }
            }
            if let Some(runtime) = &mut self.roblox {
                runtime.update(dt);
            }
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
