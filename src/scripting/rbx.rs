//! Roblox scripts in imported places: Script, LocalScript and ModuleScript code runs as it is,
//! against Roblox's API (game, workspace, Instance, Vector3, CFrame, Touched, task.wait...).
//!
//! Most of the API is Luau, in `rbx_prelude.luau`. This side gives it a few plain functions
//! (`__native`) over the running scene, finds the scripts to start, and each frame tells it the
//! time, the touches and the input. Every Roblox object is an entity in the scene; the API's
//! `game` is the scene itself, its services are the top-level entities.
//!
//! One Luau state runs everything, the way Roblox Studio's play solo does: server and client
//! scripts side by side, a RemoteEvent fired by one arrives straight at the other.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glam::{Mat3, Mat4, Quat, Vec3, Vec4};
use mlua::{Function, Lua, MultiValue, Table, Value, Variadic};

use super::{with_world, Level, PlayerEvent, World};
use crate::scene::{Entity, EntityId, RobloxData, Scene, Shape};

const PRELUDE: &str = include_str!("rbx_prelude.luau");

/// `game` in scripts: the scene itself, not an entity.
const GAME: EntityId = 0;
/// Where things with Parent = nil wait (Instance.new, Clone, removed parts): a hidden entity.
const NIL_NAME: &str = "__nil";

fn fail(e: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(e.into())
}

pub struct Runtime {
    lua: Lua,
    step: Function,
    start_script: Function,
    make_env: Function,
    /// Scripts already started (or that failed to load).
    started: HashSet<EntityId>,
    /// Parts with a Touched or TouchEnded connection, and those touching the character now.
    touch: Rc<RefCell<TouchState>>,
    /// How many frames have run; nothing starts until the world is ready.
    frames: u64,
}

#[derive(Default)]
struct TouchState {
    listened: HashSet<EntityId>,
    touching: HashSet<EntityId>,
}

/// Whether a scene is a Roblox place (it has a Workspace).
pub fn wanted(scene: &Scene) -> bool {
    scene.entities.iter().any(|e| class_of(e) == "Workspace")
}

fn class_of(e: &Entity) -> &str {
    match &e.roblox {
        Some(r) if !r.class.is_empty() => &r.class,
        _ if e.camera.is_some() => "Camera",
        _ if e.light.is_some() => "PointLight",
        _ if e.shape != Shape::None => "Part",
        _ => "Folder",
    }
}

fn is_part_class(class: &str) -> bool {
    matches!(class, "Part" | "SpawnLocation" | "WedgePart" | "CornerWedgePart" | "TrussPart" | "MeshPart" | "UnionOperation" | "Seat" | "VehicleSeat" | "NegateOperation")
}

impl Runtime {
    pub fn new() -> Result<Self, String> {
        let lua = Lua::new();
        let touch = Rc::new(RefCell::new(TouchState::default()));
        install(&lua, touch.clone()).map_err(|e| format!("Couldn't set up the Roblox API: {e}"))?;
        lua.load(PRELUDE).set_name("@roblox").exec().map_err(|e| format!("The Roblox API failed to load: {e}"))?;
        let get = |name: &str| lua.globals().get::<Function>(name).map_err(|e| format!("Roblox API: {e}"));
        let (step, start_script, make_env) = (get("__step")?, get("__start_script")?, get("__make_env")?);
        Ok(Self { lua, step, start_script, make_env, started: HashSet::new(), touch, frames: 0 })
    }

    /// One frame: starts scripts that can run now, then runs everything waiting on time,
    /// touches and input. Call inside `World::enter`.
    pub fn update(&mut self, dt: f32) {
        self.frames += 1;
        ensure_nil_holder();
        if self.frames == 1 {
            ensure_player();
        }
        with_world(|w| check_tree(&w.scene));
        self.start_scripts();

        let (began, ended) = self.touches();
        let events: Vec<&str> = with_world(|w| {
            w.player.as_mut().map(|p| {
                p.events.drain(..).map(|e| match e {
                    PlayerEvent::Died => "died",
                    PlayerEvent::Spawned => "spawned",
                }).collect()
            })
        })
        .flatten()
        .unwrap_or_default();
        let time = with_world(|w| w.time).unwrap_or(0.0);
        let result = (|| -> mlua::Result<()> {
            let pairs = |list: Vec<(EntityId, EntityId)>| -> mlua::Result<Table> {
                let t = self.lua.create_table()?;
                for (i, (a, b)) in list.into_iter().enumerate() {
                    t.raw_set(i + 1, self.lua.create_sequence_from([a, b])?)?;
                }
                Ok(t)
            };
            let began = pairs(began)?;
            let ended = pairs(ended)?;
            let events = self.lua.create_sequence_from(events)?;
            self.step.call::<()>((dt, time, began, ended, events))
        })();
        if let Err(e) = result {
            super::log(Level::Error, format!("Roblox scripts: {e}"));
        }
    }

    /// Scripts whose place lets them run (a Script in the Workspace or ServerScriptService, a
    /// LocalScript in StarterPlayerScripts, the character or ReplicatedFirst...), that haven't
    /// started yet. Scripts parented into those places later start then, like Roblox's.
    fn start_scripts(&mut self) {
        let wanted: Vec<(EntityId, String, String, String)> = with_world(|w| {
            w.scene.entities.iter()
                .filter_map(|e| {
                    let r = e.roblox.as_ref()?;
                    if !matches!(r.class.as_str(), "Script" | "LocalScript") || r.disabled || self.started.contains(&e.id) {
                        return None;
                    }
                    let path = r.source.clone()?;
                    let client = r.class == "LocalScript" || path.ends_with(".client.luau");
                    let full = w.project.join(&path).to_string_lossy().into_owned();
                    runs_here(&w.scene, e.id, client).then(|| (e.id, path, e.name.clone(), full))
                })
                .collect()
        })
        .unwrap_or_default();
        for (id, _rel, name, full) in wanted {
            self.started.insert(id);
            let source = match std::fs::read_to_string(&full) {
                Ok(s) => s,
                Err(e) => {
                    super::log(Level::Error, format!("{name}: couldn't read {full}: {e}"));
                    continue;
                }
            };
            let result = (|| -> mlua::Result<()> {
                let env: Table = self.make_env.call(id)?;
                let chunk = self.lua.load(&source).set_name(format!("@{name}")).set_environment(env).into_function()?;
                self.start_script.call::<()>((chunk, id))
            })();
            if let Err(e) = result {
                super::log(Level::Error, format!("{name}: {e}"));
            }
        }
    }

    /// Which listened-to parts started and stopped touching the character this frame.
    fn touches(&mut self) -> (Vec<(EntityId, EntityId)>, Vec<(EntityId, EntityId)>) {
        let mut touch = self.touch.borrow_mut();
        let now: Vec<(EntityId, EntityId)> = with_world(|w| {
            let Some(p) = &w.player else { return Vec::new() };
            if p.dead() {
                return Vec::new();
            }
            let model = p.model;
            let limb = |name: &str| w.scene.children(Some(model)).find(|c| c.name == name).map(|c| c.id).unwrap_or(p.root_part);
            let (leg, torso) = (limb("Left Leg"), limb("Torso"));
            let feet = p.position.y - 2.5;
            touch.listened.iter()
                .filter_map(|&id| {
                    let e = w.scene.get(id)?;
                    let r = e.roblox.as_ref()?;
                    if !r.can_touch || !w.scene.active_in_hierarchy(id) || w.scene.is_descendant(id, model) {
                        return None;
                    }
                    let contact = capsule_touches(w.scene.world_matrix(id), p.position)?;
                    Some((id, if contact.y < feet + 2.0 { leg } else { torso }))
                })
                .collect()
        })
        .unwrap_or_default();
        let ids: HashSet<EntityId> = now.iter().map(|(id, _)| *id).collect();
        let began = now.iter().filter(|(id, _)| !touch.touching.contains(id)).copied().collect();
        let ended = touch.touching.iter().filter(|id| !ids.contains(id)).map(|&id| (id, 0)).collect();
        touch.touching = ids;
        (began, ended)
    }
}

/// Where the character's capsule (5 studs tall, 2 across, centred on `centre`) touches a box
/// part, if it does.
fn capsule_touches(world: Mat4, centre: Vec3) -> Option<Vec3> {
    let (scale, rotation, position) = world.to_scale_rotation_translation();
    let half = scale.abs() * 0.5;
    let inverse = rotation.inverse();
    let mut best: Option<(f32, Vec3)> = None;
    for i in 0..=8 {
        let p = centre + Vec3::Y * (-1.5 + 3.0 * i as f32 / 8.0);
        let local = inverse * (p - position);
        let closest = local.clamp(-half, half);
        let d = (local - closest).length();
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, position + rotation * closest));
        }
    }
    best.filter(|(d, _)| *d <= 1.0 + 0.15).map(|(_, at)| at)
}

/// Whether a script at `id` runs: Roblox only runs scripts in certain places.
fn runs_here(scene: &Scene, id: EntityId, client: bool) -> bool {
    let mut at = scene.get(id).and_then(|e| e.parent);
    while let Some(p) = at {
        let Some(e) = scene.get(p) else { return false };
        if e.name == NIL_NAME && e.parent.is_none() {
            return false;
        }
        let class = class_of(e);
        let place = if client {
            matches!(class, "StarterPlayerScripts" | "StarterCharacterScripts" | "ReplicatedFirst" | "PlayerScripts" | "PlayerGui" | "Backpack" | "Workspace")
        } else {
            matches!(class, "Workspace" | "ServerScriptService")
        };
        if place {
            return true;
        }
        if matches!(class, "ReplicatedStorage" | "ServerStorage" | "Lighting") {
            return false;
        }
        at = e.parent;
    }
    false
}

// ---- the native functions ----

// Scripts ask for children, parents and tags all the time, and a Roblox place has thousands of
// instances: so the answers are worked out once and kept. Natives that reparent an instance
// update them in place; ones that make or remove many at once start them afresh; and each frame
// checks a fingerprint of the whole tree, since the game can move things between frames too.
thread_local! {
    static NIL_HOLDER: std::cell::Cell<Option<EntityId>> = const { std::cell::Cell::new(None) };
    static TREE: RefCell<Option<Tree>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct Tree {
    /// Each parent's children, in scene order (which is id order).
    children: HashMap<Option<EntityId>, Vec<EntityId>>,
    /// Built the first time a tag is asked for.
    tagged: Option<HashMap<String, Vec<EntityId>>>,
    /// `fingerprint` of the tree these were built from, kept up to date by `tree_moved`.
    fingerprint: u64,
}

fn link_hash(id: EntityId, parent: Option<EntityId>) -> u64 {
    let v = id.wrapping_mul(0x9e3779b97f4a7c15) ^ parent.map_or(0x51ed27, |p| p.wrapping_add(1).wrapping_mul(0xc2b2ae3d27d4eb4f));
    (v ^ (v >> 29)).wrapping_mul(0xbf58476d1ce4e5b9)
}

/// Every entity's link to its parent, in any order: changes when the tree's shape does.
fn fingerprint(scene: &Scene) -> u64 {
    scene.entities.iter().fold(0u64, |h, e| h.wrapping_add(link_hash(e.id, e.parent)))
}

/// Forget the kept children and tags: the tree changed in a way not worth following.
fn tree_changed() {
    TREE.with(|t| *t.borrow_mut() = None);
}

/// At the start of a frame: forget the kept tree if the game changed its shape since.
fn check_tree(scene: &Scene) {
    let now = fingerprint(scene);
    TREE.with(|t| {
        let mut t = t.borrow_mut();
        if t.as_ref().is_some_and(|tree| tree.fingerprint != now) {
            *t = None;
        }
    });
}

/// One entity moved from `old` to `new` parent: keep the tree in step.
fn tree_moved(id: EntityId, old: Option<EntityId>, new: Option<EntityId>) {
    if old == new {
        return;
    }
    TREE.with(|t| {
        let mut t = t.borrow_mut();
        let Some(tree) = t.as_mut() else { return };
        if let Some(list) = tree.children.get_mut(&old) {
            list.retain(|&c| c != id);
        }
        let list = tree.children.entry(new).or_default();
        let at = list.partition_point(|&c| c < id);
        list.insert(at, id);
        tree.fingerprint = tree.fingerprint.wrapping_sub(link_hash(id, old)).wrapping_add(link_hash(id, new));
    });
}

fn with_tree<R>(scene: &Scene, f: impl FnOnce(&Tree) -> R) -> R {
    TREE.with(|t| {
        let mut t = t.borrow_mut();
        let tree = t.get_or_insert_with(|| {
            let mut tree = Tree { fingerprint: fingerprint(scene), ..Default::default() };
            for e in &scene.entities {
                tree.children.entry(e.parent).or_default().push(e.id);
            }
            tree
        });
        f(tree)
    })
}

fn with_tags<R>(scene: &Scene, f: impl FnOnce(&HashMap<String, Vec<EntityId>>) -> R) -> R {
    with_tree(scene, |_| ());
    TREE.with(|t| {
        let mut t = t.borrow_mut();
        let tree = t.as_mut().expect("just made");
        let tagged = tree.tagged.get_or_insert_with(|| {
            let mut tagged: HashMap<String, Vec<EntityId>> = HashMap::new();
            for e in &scene.entities {
                for tag in e.roblox.iter().flat_map(|r| &r.tags) {
                    tagged.entry(tag.clone()).or_default().push(e.id);
                }
            }
            tagged
        });
        f(tagged)
    })
}

fn nil_holder(scene: &Scene) -> Option<EntityId> {
    let is_holder = |e: &Entity| e.parent.is_none() && e.name == NIL_NAME && !e.active;
    if let Some(id) = NIL_HOLDER.get() {
        if scene.get(id).is_some_and(is_holder) {
            return Some(id);
        }
    }
    let found = scene.entities.iter().find(|e| is_holder(e)).map(|e| e.id);
    NIL_HOLDER.set(found);
    found
}

fn ensure_nil_holder() {
    with_world(|w| {
        if nil_holder(&w.scene).is_none() {
            w.scene.add(Entity { name: NIL_NAME.into(), active: false, ..Default::default() });
        }
    });
}

/// Players.Player1 with its Backpack and PlayerGui, for scripts that look for the player.
fn ensure_player() {
    with_world(|w| {
        let Some(state) = &w.player else { return };
        let character = state.model;
        let players = service(&mut w.scene, "Players");
        let class = |c: &str| Some(RobloxData { class: c.into(), ..Default::default() });
        let player = w.scene.add(Entity { name: "Player1".into(), parent: Some(players), roblox: class("Player"), ..Default::default() });
        let mut player_gui = None;
        for folder in ["Backpack", "PlayerGui", "PlayerScripts"] {
            let id = w.scene.add(Entity { name: folder.into(), parent: Some(player), roblox: class(folder), ..Default::default() });
            if folder == "PlayerGui" {
                player_gui = Some(id);
            }
        }
        //like Roblox, the player gets a copy of the StarterGui's GUIs (and the scripts in them)
        let starter = w.scene.entities.iter().find(|e| e.parent.is_none() && class_of(e) == "StarterGui").map(|e| e.id);
        if let (Some(starter), Some(player_gui)) = (starter, player_gui) {
            let guis: Vec<EntityId> = w.scene.children(Some(starter)).map(|e| e.id).collect();
            for gui in guis {
                if let Some(copy) = w.scene.duplicate(gui) {
                    let name = w.scene.get(gui).map(|e| e.name.clone()).unwrap_or_default();
                    if let Some(e) = w.scene.get_mut(copy) {
                        e.name = name;
                        e.parent = Some(player_gui);
                    }
                }
            }
        }
        tree_changed();
        let _ = character;
        if let Some(p) = &mut w.player {
            p.player = Some(player);
        }
    });
}

/// The top-level service of this class, made (hidden, like Roblox's storage) if it isn't there.
fn service(scene: &mut Scene, class: &str) -> EntityId {
    if let Some(e) = scene.entities.iter().find(|e| e.parent.is_none() && class_of(e) == class) {
        return e.id;
    }
    let active = class == "Workspace";
    scene.add(Entity { name: class.into(), active, roblox: Some(RobloxData { class: class.into(), ..Default::default() }), ..Default::default() })
}

/// A part's real size (balls and cylinders keep it apart from their scale).
fn part_size(e: &Entity, world: Mat4) -> Vec3 {
    e.roblox.as_ref().and_then(|r| r.size).unwrap_or_else(|| world.to_scale_rotation_translation().0.abs())
}

/// A part's world transform as Roblox's CFrame numbers: x y z, then the rotation by rows.
fn cframe(world: Mat4) -> [f32; 12] {
    let (_, rotation, p) = world.to_scale_rotation_translation();
    let m = Mat3::from_quat(rotation);
    let r = |i: usize, j: usize| m.col(j)[i];
    [p.x, p.y, p.z, r(0, 0), r(0, 1), r(0, 2), r(1, 0), r(1, 1), r(1, 2), r(2, 0), r(2, 1), r(2, 2)]
}

/// Moves an entity to a world transform (keeping its size), whatever its parents are.
fn place(scene: &mut Scene, id: EntityId, rotation: Quat, position: Vec3) {
    let world = scene.world_matrix(id);
    let (scale, _, _) = world.to_scale_rotation_translation();
    let parent = scene.parent_matrix(id);
    if let Some(e) = scene.get_mut(id) {
        e.transform.set_from_matrix(parent.inverse() * Mat4::from_scale_rotation_translation(scale, rotation, position));
    }
}

fn resize(scene: &mut Scene, id: EntityId, size: Vec3) {
    let world = scene.world_matrix(id);
    let (_, rotation, position) = world.to_scale_rotation_translation();
    let parent = scene.parent_matrix(id);
    if let Some(e) = scene.get_mut(id) {
        e.transform.set_from_matrix(parent.inverse() * Mat4::from_scale_rotation_translation(size.max(Vec3::splat(0.001)), rotation, position));
        if let Some(r) = &mut e.roblox {
            r.size = Some(size);
        }
    }
}

/// When a script moves the character's root part, the character goes there.
fn moved(w: &mut World, id: EntityId) {
    w.changed.push(id);
    if let Some(p) = &mut w.player {
        if id == p.root_part || id == p.model {
            let at = w.scene.world_matrix(p.root_part).w_axis.truncate();
            p.teleport = Some(at - Vec3::Y * 0.5);
        }
    }
}

fn install(lua: &Lua, touch: Rc<RefCell<TouchState>>) -> mlua::Result<()> {
    let n = lua.create_table()?;
    let world = |f: &dyn Fn(&mut World) -> mlua::Result<MultiValue>| -> mlua::Result<MultiValue> {
        with_world(|w| f(w)).unwrap_or_else(|| Err(fail("Not playing")))
    };
    let _ = world;

    macro_rules! native {
        ($name:literal, $f:expr) => {
            n.set($name, lua.create_function($f)?)?;
        };
    }

    native!("log", |_, (level, text): (String, String)| {
        let level = match level.as_str() {
            "error" => Level::Error,
            "warn" => Level::Warning,
            _ => Level::Info,
        };
        super::log(level, text);
        Ok(())
    });

    // ---- the tree ----
    //move_parts(model, delta CFrame as 12 numbers): moves every part in a model by `delta` (in
    //the world) in one go, for PivotTo; far quicker than part by part from Luau
    native!("move_parts", |_, (id, c): (EntityId, Variadic<f32>)| {
        if c.len() < 12 {
            return Ok(());
        }
        let rotation = Mat3::from_cols(Vec3::new(c[3], c[6], c[9]), Vec3::new(c[4], c[7], c[10]), Vec3::new(c[5], c[8], c[11]));
        let delta = Mat4::from_rotation_translation(Quat::from_mat3(&rotation).normalize(), Vec3::new(c[0], c[1], c[2]));
        with_world(|w| {
            //the model's parts, parents before children
            let mut parts = Vec::new();
            let mut stack = vec![id];
            while let Some(at) = stack.pop() {
                let kids: Vec<EntityId> = with_tree(&w.scene, |t| t.children.get(&Some(at)).cloned().unwrap_or_default());
                for k in kids.into_iter().rev() {
                    if w.scene.get(k).is_some_and(|e| e.roblox.as_ref().is_some_and(|r| is_part_class(&r.class))) {
                        parts.push(k);
                    }
                    stack.push(k);
                }
            }
            //where each goes, worked out before any moves (a part under another moves with it)
            let targets: Vec<(EntityId, Mat4)> = parts.iter().map(|&p| (p, delta * w.scene.world_matrix(p))).collect();
            for (p, target) in targets {
                let (_, rotation, position) = target.to_scale_rotation_translation();
                place(&mut w.scene, p, rotation, position);
                moved(w, p);
            }
        });
        Ok(())
    });
    //the middle of a model's parts (x, y, z), or nothing if it has none
    native!("parts_middle", |_, id: EntityId| {
        Ok(with_world(|w| {
            let mut sum = Vec3::ZERO;
            let mut n = 0;
            let mut stack = vec![id];
            while let Some(at) = stack.pop() {
                let kids: Vec<EntityId> = with_tree(&w.scene, |t| t.children.get(&Some(at)).cloned().unwrap_or_default());
                for k in kids {
                    if w.scene.get(k).is_some_and(|e| e.roblox.as_ref().is_some_and(|r| is_part_class(&r.class))) {
                        sum += w.scene.world_matrix(k).w_axis.truncate();
                        n += 1;
                    }
                    stack.push(k);
                }
            }
            (n > 0).then(|| sum / n as f32).map(|m| vec![m.x, m.y, m.z]).unwrap_or_default()
        })
        .map(Variadic::from_iter)
        .unwrap_or_default())
    });
    native!("children", |lua, id: EntityId| {
        let ids: Vec<EntityId> = with_world(|w| {
            let holder = nil_holder(&w.scene);
            let parent = if id == GAME { None } else { Some(id) };
            let scene = &w.scene;
            with_tree(scene, |t| t.children.get(&parent).map(|c| c.iter().copied().filter(|&c| Some(c) != holder).collect()).unwrap_or_default())
        })
        .unwrap_or_default();
        lua.create_sequence_from(ids)
    });
    native!("parent", |_, id: EntityId| {
        Ok(with_world(|w| {
            let e = w.scene.get(id)?;
            match e.parent {
                None => (Some(e.id) != nil_holder(&w.scene)).then_some(GAME),
                Some(p) if Some(p) == nil_holder(&w.scene) => None,
                Some(p) => Some(p),
            }
        })
        .flatten())
    });
    native!("set_parent", |_, (id, parent): (EntityId, Option<EntityId>)| {
        with_world(|w| {
            let target = match parent {
                None => nil_holder(&w.scene),
                Some(GAME) => None,
                Some(p) => Some(p),
            };
            let old = w.scene.get(id).map(|e| e.parent);
            w.scene.set_parent(id, target);
            if let (Some(old), Some(now)) = (old, w.scene.get(id).map(|e| e.parent)) {
                tree_moved(id, old, now);
            }
            moved(w, id);
        });
        Ok(())
    });
    native!("exists", |_, id: EntityId| Ok(id == GAME || with_world(|w| w.scene.get(id).is_some()).unwrap_or(false)));
    native!("class", |_, id: EntityId| {
        if id == GAME {
            return Ok("DataModel".to_string());
        }
        Ok(with_world(|w| w.scene.get(id).map(|e| class_of(e).to_string())).flatten().unwrap_or_default())
    });
    native!("name", |_, id: EntityId| {
        if id == GAME {
            return Ok("Game".to_string());
        }
        Ok(with_world(|w| w.scene.get(id).map(|e| e.name.clone())).flatten().unwrap_or_default())
    });
    native!("set_name", |_, (id, name): (EntityId, String)| {
        with_world(|w| {
            if let Some(e) = w.scene.get_mut(id) {
                e.name = name;
            }
        });
        Ok(())
    });
    native!("service", |_, class: String| {
        Ok(with_world(|w| {
            let count = w.scene.entities.len();
            let id = service(&mut w.scene, &class);
            if w.scene.entities.len() != count {
                tree_changed();
            }
            id
        }))
    });
    native!("create", |_, class: String| {
        Ok(with_world(|w| {
            let holder = nil_holder(&w.scene);
            let mut e = Entity { name: class.clone(), parent: holder, roblox: Some(RobloxData { class: class.clone(), can_touch: true, ..Default::default() }), ..Default::default() };
            if is_part_class(&class) {
                let shape = match class.as_str() {
                    "WedgePart" => "wedge",
                    "CornerWedgePart" => "corner wedge",
                    _ => "cube",
                };
                e.shape = Shape::Primitive(shape.into());
                let size = Vec3::new(4.0, 1.0, 2.0);
                e.transform.scale = size;
                e.color = Vec4::new(163.0, 162.0, 165.0, 255.0) / 255.0;
                if let Some(r) = &mut e.roblox {
                    r.size = Some(size);
                    r.can_collide = true;
                    r.material = "Plastic".into();
                }
            }
            let id = w.scene.add(e);
            TREE.with(|t| if let Some(tree) = t.borrow_mut().as_mut() {
                tree.children.entry(holder).or_default().push(id); //the newest id goes last
                tree.fingerprint = tree.fingerprint.wrapping_add(link_hash(id, holder));
            });
            id
        }))
    });
    native!("destroy", |_, id: EntityId| {
        with_world(|w| {
            if id != GAME && Some(id) != nil_holder(&w.scene) {
                w.changed.push(id);
                w.scene.remove(id);
                tree_changed();
            }
        });
        Ok(())
    });
    native!("clone", |_, id: EntityId| {
        Ok(with_world(|w| {
            let copy = w.scene.duplicate(id)?;
            let name = w.scene.get(id)?.name.clone();
            w.scene.get_mut(copy)?.name = name;
            let holder = nil_holder(&w.scene);
            w.scene.set_parent(copy, holder);
            tree_changed();
            Some(copy)
        })
        .flatten())
    });
    //a property or attribute stored at import: (kind, values...), see RobloxData::props
    native!("prop", |lua, (id, name, attribute): (EntityId, String, bool)| {
        let value = with_world(|w| {
            let r = w.scene.get(id)?.roblox.as_ref()?;
            let value = if attribute { r.attributes.get(&name) } else { r.props.get(&name) }?.clone();
            //an instance it points at must still be there
            let gone = value.get("t").and_then(|t| t.as_str()) == Some("Ref")
                && value.get("v").and_then(|v| v.as_u64()).is_none_or(|v| w.scene.get(v as EntityId).is_none());
            (!gone).then_some(value)
        })
        .flatten();
        let Some(value) = value else { return Ok(MultiValue::new()) };
        let text = |s: &str| lua.create_string(s).map(Value::String);
        let mut out = Vec::new();
        match &value {
            serde_json::Value::Object(o) => {
                let kind = o.get("t").and_then(|t| t.as_str()).unwrap_or_default();
                out.push(text(if kind == "Ref" { "Instance" } else { kind })?);
                if kind == "Enum" {
                    out.push(text(o.get("e").and_then(|e| e.as_str()).unwrap_or_default())?);
                    out.push(text(o.get("v").and_then(|v| v.as_str()).unwrap_or_default())?);
                } else if kind == "Font" {
                    out.push(text(o.get("f").and_then(|f| f.as_str()).unwrap_or_default())?);
                    out.push(Value::Number(o.get("w").and_then(|w| w.as_f64()).unwrap_or(400.0)));
                    out.push(text(o.get("s").and_then(|s| s.as_str()).unwrap_or("Normal"))?);
                } else if let Some(list) = o.get("v").and_then(|v| v.as_array()) {
                    out.extend(list.iter().map(|n| Value::Number(n.as_f64().unwrap_or(0.0))));
                } else if let Some(n) = o.get("v").and_then(|v| v.as_f64()) {
                    out.push(Value::Number(n));
                }
            }
            serde_json::Value::String(s) => {
                out.push(text("value")?);
                out.push(text(s)?);
            }
            serde_json::Value::Bool(b) => {
                out.push(text("value")?);
                out.push(Value::Boolean(*b));
            }
            serde_json::Value::Number(n) => {
                out.push(text("value")?);
                out.push(Value::Number(n.as_f64().unwrap_or(0.0)));
            }
            _ => {}
        }
        Ok(MultiValue::from_vec(out))
    });
    native!("attribute_names", |lua, id: EntityId| {
        let names: Vec<String> = with_world(|w| w.scene.get(id).and_then(|e| e.roblox.as_ref()).map(|r| r.attributes.keys().cloned().collect()))
            .flatten()
            .unwrap_or_default();
        lua.create_sequence_from(names)
    });
    native!("tags", |lua, id: EntityId| {
        let tags = with_world(|w| w.scene.get(id).and_then(|e| e.roblox.as_ref()).map(|r| r.tags.clone())).flatten().unwrap_or_default();
        lua.create_sequence_from(tags)
    });
    native!("set_tag", |_, (id, tag, on): (EntityId, String, bool)| {
        with_world(|w| {
            if let Some(r) = w.scene.get_mut(id).and_then(|e| e.roblox.as_mut()) {
                r.tags.retain(|t| *t != tag);
                if on {
                    r.tags.push(tag);
                }
                TREE.with(|t| if let Some(tree) = t.borrow_mut().as_mut() {
                    tree.tagged = None;
                });
            }
        });
        Ok(())
    });
    native!("tagged", |lua, tag: String| {
        let ids: Vec<EntityId> = with_world(|w| {
            let scene = &w.scene;
            with_tags(scene, |t| t.get(&tag).cloned().unwrap_or_default())
        })
        .unwrap_or_default();
        lua.create_sequence_from(ids)
    });
    native!("source", |_, id: EntityId| {
        Ok(with_world(|w| {
            let e = w.scene.get(id)?;
            let path = e.roblox.as_ref()?.source.clone()?;
            let text = std::fs::read_to_string(w.project.join(&path)).ok()?;
            Some((text, e.name.clone()))
        })
        .flatten()
        .map_or((None, None), |(t, n)| (Some(t), Some(n))))
    });

    // ---- properties the scene holds ----
    native!("get", |lua, (id, prop): (EntityId, String)| {
        let values: Option<Vec<Value>> = with_world(|w| -> Option<Vec<Value>> {
            let e = w.scene.get(id)?;
            let world = w.scene.world_matrix(id);
            let r = e.roblox.as_ref();
            let num = |v: f32| Value::Number(v as f64);
            Some(match prop.as_str() {
                "Position" => world.w_axis.truncate().to_array().map(num).to_vec(),
                "Size" => part_size(e, world).to_array().map(num).to_vec(),
                "CFrame" => cframe(world).map(num).to_vec(),
                "Color" => e.color.truncate().to_array().map(num).to_vec(),
                "Transparency" => vec![num(r.map_or(0.0, |r| r.transparency))],
                "Anchored" => vec![Value::Boolean(r.is_some_and(|r| r.anchored))],
                "CanCollide" => vec![Value::Boolean(r.is_some_and(|r| r.can_collide))],
                "CanTouch" => vec![Value::Boolean(r.is_none_or(|r| r.can_touch))],
                "CastShadow" => vec![Value::Boolean(e.cast_shadows)],
                "Material" => vec![Value::String(lua.create_string(r.map_or("Plastic", |r| if r.material.is_empty() { "Plastic" } else { &r.material })).ok()?)],
                "Disabled" => vec![Value::Boolean(r.is_some_and(|r| r.disabled))],
                "Enabled" => match &e.light {
                    Some(_) => vec![Value::Boolean(e.active)],
                    None => vec![Value::Boolean(!r.is_some_and(|r| r.disabled))],
                },
                "Brightness" => vec![num(e.light.as_ref()?.intensity)],
                "Range" => vec![num(e.light.as_ref()?.range)],
                _ => return None,
            })
        })
        .flatten();
        Ok(MultiValue::from_vec(values.unwrap_or_default()))
    });
    native!("set", |_, (id, prop, args): (EntityId, String, Variadic<Value>)| {
        let n = |i: usize| -> f32 {
            match args.get(i) {
                Some(Value::Number(v)) => *v as f32,
                Some(Value::Integer(v)) => *v as f32,
                _ => 0.0,
            }
        };
        let b = |i: usize| -> bool { args.get(i).and_then(|v| v.as_boolean()).unwrap_or(false) };
        let text = |i: usize| -> String { args.get(i).and_then(|v| v.as_string().map(|s| s.to_string_lossy().to_string())).unwrap_or_default() };
        with_world(|w| {
            if w.scene.get(id).is_none() {
                return;
            }
            let project = w.project.clone();
            match prop.as_str() {
                "Position" => {
                    let (_, rotation, _) = w.scene.world_matrix(id).to_scale_rotation_translation();
                    place(&mut w.scene, id, rotation, Vec3::new(n(0), n(1), n(2)));
                    moved(w, id);
                }
                "CFrame" => {
                    let m = Mat3::from_cols(Vec3::new(n(3), n(6), n(9)), Vec3::new(n(4), n(7), n(10)), Vec3::new(n(5), n(8), n(11)));
                    place(&mut w.scene, id, Quat::from_mat3(&m).normalize(), Vec3::new(n(0), n(1), n(2)));
                    moved(w, id);
                }
                "Size" => {
                    resize(&mut w.scene, id, Vec3::new(n(0), n(1), n(2)));
                    moved(w, id);
                }
                _ => {
                    let Some(e) = w.scene.get_mut(id) else { return };
                    let mut solid_changed = false;
                    match prop.as_str() {
                        "Color" => e.color = Vec4::new(n(0), n(1), n(2), e.color.w),
                        "Transparency" => {
                            let t = n(0).clamp(0.0, 1.0);
                            if let Some(r) = &mut e.roblox {
                                r.transparency = t;
                            }
                            e.color.w = if t >= 0.95 { 0.0 } else { 1.0 - t };
                            e.cast_shadows = t < 0.5;
                        }
                        "Anchored" => {
                            if let Some(r) = &mut e.roblox {
                                r.anchored = b(0);
                            }
                        }
                        "CanCollide" => {
                            if let Some(r) = &mut e.roblox {
                                r.can_collide = b(0);
                                solid_changed = true;
                            }
                        }
                        "CanTouch" => {
                            if let Some(r) = &mut e.roblox {
                                r.can_touch = b(0);
                            }
                        }
                        "CastShadow" => e.cast_shadows = b(0),
                        "Material" => {
                            let material = text(0);
                            if let Some(r) = &mut e.roblox {
                                r.material = material.clone();
                            }
                            //the editor makes textures the place didn't use yet; exported games
                            //have the ones made at import
                            #[cfg(feature = "roblox-import")]
                            let _ = crate::roblox_materials::write(&project, &material);
                            crate::roblox_materials::apply(e, &material, &project);
                        }
                        "Disabled" => {
                            if let Some(r) = &mut e.roblox {
                                r.disabled = b(0);
                            }
                        }
                        "Enabled" => match &mut e.light {
                            Some(_) => e.active = b(0),
                            None => {
                                if let Some(r) = &mut e.roblox {
                                    r.disabled = !b(0);
                                }
                            }
                        },
                        "Brightness" => {
                            if let Some(l) = &mut e.light {
                                l.intensity = n(0);
                            }
                        }
                        "Range" => {
                            if let Some(l) = &mut e.light {
                                l.range = n(0);
                            }
                        }
                        _ => {}
                    }
                    if solid_changed {
                        w.changed.push(id);
                    }
                }
            }
        });
        Ok(())
    });

    // ---- the player ----
    native!("player", |_, ()| {
        Ok(with_world(|w| w.player.as_ref().map(|p| (p.player, p.model, p.humanoid, p.root_part))).flatten().map_or((None, None, None, None), |(a, b, c, d)| (a, Some(b), Some(c), Some(d))))
    });
    native!("humanoid_get", |_, prop: String| {
        Ok(with_world(|w| {
            let p = w.player.as_ref()?;
            Some(match prop.as_str() {
                "Health" => p.health,
                "MaxHealth" => p.max_health,
                "WalkSpeed" => p.walk_speed,
                "JumpPower" => p.jump_power,
                "RespawnTime" => p.respawn_time,
                _ => return None,
            })
        })
        .flatten())
    });
    native!("humanoid_set", |_, (prop, value): (String, f32)| {
        with_world(|w| {
            let Some(p) = &mut w.player else { return };
            match prop.as_str() {
                "Health" => {
                    if p.respawn_in.is_none() {
                        p.health = value.clamp(0.0, p.max_health);
                    }
                }
                "MaxHealth" => {
                    p.max_health = value.max(0.0);
                    p.health = p.health.min(p.max_health);
                }
                "WalkSpeed" => p.walk_speed = value,
                "JumpPower" => p.jump_power = value,
                "RespawnTime" => p.respawn_time = value.max(0.0),
                _ => {}
            }
        });
        Ok(())
    });
    native!("set_spawn", |_, id: EntityId| {
        with_world(|w| {
            let top = w.scene.world_matrix(id).transform_point3(Vec3::new(0.0, 0.5, 0.0));
            if let Some(p) = &mut w.player {
                p.spawn = Some(top + Vec3::Y * 2.6);
            }
        });
        Ok(())
    });
    native!("respawn", |_, ()| {
        with_world(|w| {
            if let Some(p) = &mut w.player {
                p.health = 0.0;
                p.respawn_in = Some(0.0);
            }
        });
        Ok(())
    });

    // ---- touches, rays, input, lighting ----
    let listened = touch.clone();
    native!("listen_touch", move |_, id: EntityId| {
        listened.borrow_mut().listened.insert(id);
        Ok(())
    });
    native!("raycast", |_, (ox, oy, oz, dx, dy, dz, list, include): (f32, f32, f32, f32, f32, f32, Option<Table>, bool)| {
        let filter: Vec<EntityId> = list.map(|t| t.sequence_values::<EntityId>().flatten().collect()).unwrap_or_default();
        Ok(with_world(|w| raycast(&w.scene, w.player.as_ref().map(|p| p.model), Vec3::new(ox, oy, oz), Vec3::new(dx, dy, dz), &filter, include)).flatten()
            .map_or((None, None, None, None, None, None, None), |(id, at, normal)| (Some(id), Some(at.x), Some(at.y), Some(at.z), Some(normal.x), Some(normal.y), Some(normal.z))))
    });
    native!("key", |_, name: String| {
        let Ok(key) = crate::names::key(&name) else { return Ok((false, false, false)) };
        Ok(with_world(|w| {
            let held = w.input.held.get(key.0 as usize).copied().unwrap_or(false);
            let pressed = w.input.pressed.get(key.0 as usize).copied().unwrap_or(false);
            (held, pressed, false)
        })
        .unwrap_or((false, false, false)))
    });
    native!("mouse", |_, ()| {
        Ok(with_world(|w| (w.input.mouse.x, w.input.mouse.y, w.input.mouse_held[0], w.input.mouse_pressed[0], w.input.mouse_held[2], w.input.mouse_pressed[2], w.input.wheel)).unwrap_or_default())
    });
    native!("viewport", |_, ()| Ok(with_world(|w| (w.input.view.x, w.input.view.y)).unwrap_or((1280.0, 720.0))));

    // ---- GUIs: the prelude lays them out each frame and leaves what to draw ----
    native!("camera", |_, ()| {
        Ok(with_world(|w| {
            let c = w.camera;
            (c.position.x, c.position.y, c.position.z, c.forward.x, c.forward.y, c.forward.z, c.up.x, c.up.y, c.up.z, c.fov, c.view.y)
        })
        .unwrap_or_default())
    });
    //the ScreenGuis, SurfaceGuis and BillboardGuis that can be seen: in the PlayerGui, or world
    //ones in the Workspace
    native!("gui_roots", |lua, ()| {
        let ids: Vec<EntityId> = with_world(|w| {
            let scene = &w.scene;
            let holder = nil_holder(scene);
            scene.entities.iter()
                .filter(|e| e.roblox.as_ref().is_some_and(|r| matches!(r.class.as_str(), "ScreenGui" | "SurfaceGui" | "BillboardGui")))
                .filter(|e| {
                    let screen = e.roblox.as_ref().is_some_and(|r| r.class == "ScreenGui");
                    let mut at = e.parent;
                    while let Some(p) = at {
                        if Some(p) == holder {
                            return false;
                        }
                        let Some(parent) = scene.get(p) else { return false };
                        match class_of(parent) {
                            "PlayerGui" => return true,
                            "Workspace" => return !screen,
                            "StarterGui" | "ReplicatedStorage" | "ServerStorage" | "Lighting" | "StarterPack" | "StarterPlayer" => return false,
                            _ => at = parent.parent,
                        }
                    }
                    false
                })
                .map(|e| e.id)
                .collect()
        })
        .unwrap_or_default();
        lua.create_sequence_from(ids)
    });
    native!("sound_play", |_, (id, content, volume, speed, looped, from, near, far): (EntityId, String, f32, f32, bool, f32, f32, f32)| {
        with_world(|w| w.sounds.push(super::SoundCmd::Play { entity: id, content, volume, speed, looped, from, rolloff: (near, far) }));
        Ok(())
    });
    native!("sound_stop", |_, id: EntityId| {
        with_world(|w| w.sounds.push(super::SoundCmd::Stop(id)));
        Ok(())
    });
    native!("sound_set", |_, (id, volume, speed): (EntityId, f32, f32)| {
        with_world(|w| w.sounds.push(super::SoundCmd::Set { entity: id, volume, speed }));
        Ok(())
    });
    native!("particle_emit", |_, (id, count): (EntityId, u32)| {
        with_world(|w| w.particle_bursts.push((id, count.min(1000))));
        Ok(())
    });
    native!("particle_set", |_, (id, key, value): (EntityId, String, Value)| {
        let json = match value {
            Value::Boolean(b) => serde_json::Value::Bool(b),
            Value::Integer(i) => serde_json::json!(i),
            Value::Number(n) => serde_json::json!(n),
            Value::Table(t) => {
                //NumberRange / NumberSequence come as flat lists of numbers
                let list: Vec<f64> = t.sequence_values::<f64>().filter_map(Result::ok).collect();
                serde_json::json!({ "v": list })
            }
            _ => return Ok(()),
        };
        with_world(|w| w.particle_changes.push((id, key, json)));
        Ok(())
    });
    native!("sound_ended", |lua, ()| {
        let ended = with_world(|w| std::mem::take(&mut w.sounds_ended)).unwrap_or_default();
        lua.create_sequence_from(ended)
    });
    native!("gui_mouse", |_, taken: bool| {
        with_world(|w| w.gui_mouse = taken);
        Ok(())
    });
    native!("gui", |_, args: Variadic<Value>| {
        use crate::gui::{Cmd, ImageStyle, Space, TextStyle};
        use wrath_game_engine::Rect;
        let n = |i: usize| -> f32 {
            match args.get(i) {
                Some(Value::Number(v)) => *v as f32,
                Some(Value::Integer(v)) => *v as f32,
                _ => 0.0,
            }
        };
        let b = |i: usize| args.get(i).and_then(|v| v.as_boolean()).unwrap_or(false);
        let s = |i: usize| -> String { args.get(i).and_then(|v| v.as_string().map(|s| s.to_string_lossy().to_string())).unwrap_or_default() };
        let v3 = |i: usize| Vec3::new(n(i), n(i + 1), n(i + 2));
        let v4 = |i: usize| Vec4::new(n(i), n(i + 1), n(i + 2), n(i + 3));
        let id = |i: usize| -> Option<EntityId> {
            match args.get(i) {
                Some(Value::Number(v)) => Some(*v as EntityId),
                Some(Value::Integer(v)) => Some(*v as EntityId),
                _ => None,
            }
        };
        let kind = s(0);
        let clip = matches!(args.get(1), Some(Value::Number(_) | Value::Integer(_))).then(|| Rect::new(n(1), n(2), n(3), n(4)));
        let rect = Rect::new(n(5), n(6), n(7), n(8));
        let cmd = match kind.as_str() {
            "begin" => {
                with_world(|w| w.gui.clear());
                return Ok(());
            }
            "screen" => Cmd::Space(Space::Screen),
            "plane" => Cmd::Space(Space::Plane { origin: v3(1), right: v3(4), down: v3(7), normal: v3(10), part: id(13), size: glam::Vec2::new(n(14), n(15)) }),
            "billboard" => Cmd::Space(Space::Billboard { anchor: v3(1), offset: glam::Vec2::new(n(4), n(5)), size: glam::Vec2::new(n(6), n(7)), on_top: b(8), part: id(9) }),
            "rect" => Cmd::Rect { rect, clip, color: v4(9), radius: n(13), corners: None },
            "grad" => Cmd::Rect { rect, clip, color: v4(10), radius: n(9), corners: Some([v4(10), v4(14), v4(18), v4(22)]) },
            "stroke" => Cmd::Stroke { rect, clip, color: v4(9), radius: n(13), thickness: n(14) },
            "image" => Cmd::Image {
                rect,
                clip,
                color: v4(9),
                image: s(13),
                style: ImageStyle {
                    scale_type: n(14) as u8,
                    slice: [n(15), n(16), n(17), n(18)],
                    slice_scale: n(19),
                    tile: glam::Vec2::new(n(20), n(21)),
                    rect_offset: glam::Vec2::new(n(22), n(23)),
                    rect_size: glam::Vec2::new(n(24), n(25)),
                },
            },
            "text" => Cmd::Text {
                rect,
                clip,
                color: v4(9),
                text: s(13),
                style: TextStyle {
                    family: s(14),
                    weight: n(15) as u16,
                    italic: b(16),
                    size: n(17),
                    align: (n(18) as u8, n(19) as u8),
                    wrapped: b(20),
                    scaled: b(21),
                    stroke: (n(26) > 0.0).then(|| (v4(22), n(26))),
                    line_height: if n(27) > 0.0 { n(27) } else { 1.0 },
                },
            },
            _ => return Err(fail(format!("unknown GUI command {kind}"))),
        };
        with_world(|w| w.gui.push(cmd));
        Ok(())
    });
    native!("lighting_get", |lua, prop: String| {
        Ok(with_world(|w| -> Option<Vec<Value>> {
            let s = &w.scene.settings;
            let num = |v: f32| Value::Number(v as f64);
            Some(match prop.as_str() {
                "ClockTime" => vec![num(s.time_of_day)],
                "GeographicLatitude" => vec![num(s.latitude)],
                "FogEnd" => vec![num(if s.fog_density > 0.0 { s.fog_start + 3.0 / s.fog_density } else { 100000.0 })],
                "FogStart" => vec![num(s.fog_start)],
                "FogColor" => s.fog_color.unwrap_or(s.background).to_array().map(num).to_vec(),
                "Ambient" | "OutdoorAmbient" => (s.ambient / 0.6).to_array().map(num).to_vec(),
                "GlobalShadows" => vec![Value::Boolean(s.shadows)],
                "ExposureCompensation" => vec![num(s.exposure.max(0.001).log2())],
                _ => return None,
            })
        })
        .flatten()
        .map(|v| MultiValue::from_vec(v))
        .unwrap_or_else(|| { let _ = lua; MultiValue::new() }))
    });
    native!("lighting_set", |_, (prop, args): (String, Variadic<f64>)| {
        let n = |i: usize| args.get(i).copied().unwrap_or(0.0) as f32;
        with_world(|w| {
            let s = &mut w.scene.settings;
            match prop.as_str() {
                "ClockTime" => {
                    s.time_of_day = n(0).rem_euclid(24.0);
                    s.sun_from_time = true;
                }
                "GeographicLatitude" => s.latitude = n(0),
                "FogEnd" => {
                    let end = n(0);
                    s.fog_density = if end >= 5000.0 { 0.0 } else { 3.0 / (end - s.fog_start).max(1.0) };
                }
                "FogStart" => s.fog_start = n(0).max(0.0),
                "FogColor" => s.fog_color = Some(Vec3::new(n(0), n(1), n(2))),
                "Ambient" | "OutdoorAmbient" => s.ambient = Vec3::new(n(0), n(1), n(2)) * 0.6,
                "GlobalShadows" => s.shadows = n(0) != 0.0,
                "ExposureCompensation" => s.exposure = 2f32.powf(n(0)),
                _ => {}
            }
        });
        Ok(())
    });
    native!("json_encode", |_, value: Value| {
        let json = to_json(&value, 0).map_err(fail)?;
        Ok(json.to_string())
    });
    native!("json_decode", |lua, text: String| {
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| fail(format!("Can't parse JSON: {e}")))?;
        from_json(lua, &json)
    });
    native!("guid", |_, ()| {
        use std::time::{SystemTime, UNIX_EPOCH};
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let a = (t as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let b = a.rotate_left(17) ^ (t >> 64) as u64 ^ 0x9e3779b97f4a7c15;
        Ok(format!("{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, (b >> 48) & 0x3fff | 0x8000, b & 0xffff_ffff_ffff))
    });

    lua.globals().set("__native", n)?;
    Ok(())
}

/// The first solid part a ray hits (within the direction's length): its id, where, and the
/// face's normal. The character never counts.
fn raycast(scene: &Scene, character: Option<EntityId>, origin: Vec3, direction: Vec3, filter: &[EntityId], include: bool) -> Option<(EntityId, Vec3, Vec3)> {
    let length = direction.length();
    if length <= 0.0 {
        return None;
    }
    let dir = direction / length;
    let filtered = |id: EntityId| filter.iter().any(|&f| f == id || scene.is_descendant(id, f));
    let mut best: Option<(f32, EntityId, Vec3)> = None;
    for e in &scene.entities {
        let Some(r) = &e.roblox else { continue };
        if e.shape == Shape::None || !r.can_collide && r.transparency >= 1.0 {
            continue;
        }
        if character.is_some_and(|c| scene.is_descendant(e.id, c)) || !scene.active_in_hierarchy(e.id) {
            continue;
        }
        if !filter.is_empty() && filtered(e.id) != include {
            continue;
        }
        let (scale, rotation, position) = scene.world_matrix(e.id).to_scale_rotation_translation();
        let half = scale.abs() * 0.5;
        let inv = rotation.inverse();
        let (o, d) = (inv * (origin - position), inv * dir);
        //slab test against the part's box
        let (mut near, mut far, mut axis) = (f32::NEG_INFINITY, f32::INFINITY, 0);
        let mut ok = true;
        for i in 0..3 {
            if d[i].abs() < 1e-8 {
                if o[i].abs() > half[i] {
                    ok = false;
                    break;
                }
                continue;
            }
            let (mut t1, mut t2) = ((-half[i] - o[i]) / d[i], (half[i] - o[i]) / d[i]);
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            if t1 > near {
                near = t1;
                axis = i;
            }
            far = far.min(t2);
        }
        if !ok || near > far || far < 0.0 || near > length {
            continue;
        }
        let t = near.max(0.0);
        if best.is_none_or(|(b, _, _)| t < b) {
            let mut normal = Vec3::ZERO;
            normal[axis] = -d[axis].signum();
            best = Some((t, e.id, rotation * normal));
        }
    }
    best.map(|(t, id, normal)| (id, origin + dir * t, normal))
}

fn to_json(value: &Value, depth: u32) -> Result<serde_json::Value, String> {
    use serde_json::Value as J;
    if depth > 64 {
        return Err("Can't encode: the table is nested too deep (or contains itself)".into());
    }
    Ok(match value {
        Value::Nil => J::Null,
        Value::Boolean(b) => J::Bool(*b),
        Value::Integer(i) => J::from(*i),
        Value::Number(n) => serde_json::Number::from_f64(*n).map(J::Number).unwrap_or(J::Null),
        Value::String(s) => J::String(s.to_string_lossy()),
        Value::Table(t) => {
            let len = t.raw_len();
            if len > 0 {
                J::Array(t.clone().sequence_values::<Value>().map(|v| v.map_err(|e| e.to_string()).and_then(|v| to_json(&v, depth + 1))).collect::<Result<_, _>>()?)
            } else {
                let mut map = serde_json::Map::new();
                for pair in t.clone().pairs::<Value, Value>() {
                    let (k, v) = pair.map_err(|e| e.to_string())?;
                    let key = match &k {
                        Value::String(s) => s.to_string_lossy(),
                        Value::Integer(i) => i.to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => return Err("Can't encode: keys must be strings or numbers".into()),
                    };
                    map.insert(key, to_json(&v, depth + 1)?);
                }
                J::Object(map)
            }
        }
        other => return Err(format!("Can't encode a {}", other.type_name())),
    })
}

fn from_json(lua: &Lua, value: &serde_json::Value) -> mlua::Result<Value> {
    use serde_json::Value as J;
    Ok(match value {
        J::Null => Value::Nil,
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        J::String(s) => Value::String(lua.create_string(s)?),
        J::Array(items) => {
            let t = lua.create_table()?;
            for (i, item) in items.iter().enumerate() {
                t.set(i + 1, from_json(lua, item)?)?;
            }
            Value::Table(t)
        }
        J::Object(map) => {
            let t = lua.create_table()?;
            for (k, v) in map {
                t.set(k.as_str(), from_json(lua, v)?)?;
            }
            Value::Table(t)
        }
    })
}
