//! Roblox ParticleEmitters, drawn as little camera-facing pictures: each emitter's Rate, Lifetime,
//! Speed, SpreadAngle, Acceleration, Drag, Size, Color, Transparency, Rotation and RotSpeed,
//! emitted from its part (over its box, or from its attachment's point) toward EmissionDirection.
//! Scripts turn them on and off (Enabled) and burst them (Emit).
use std::collections::HashMap;
use std::path::Path;

use glam::{Mat3, Mat4, Quat, Vec3, Vec4};
use serde_json::Value;
use wrath_game_engine as w;

use crate::scene::{EntityId, Scene, Shape};

/// At most this many particles at once, across every emitter.
const MAX_PARTICLES: usize = 3000;

struct Particle {
    position: Vec3,
    velocity: Vec3,
    age: f32,
    life: f32,
    rotation: f32,
    spin: f32,
    object: w::ObjectId,
}

/// An emitter's settings, read from its Roblox properties.
#[derive(Clone)]
struct Settings {
    enabled: bool,
    rate: f32,
    lifetime: (f32, f32),
    speed: (f32, f32),
    spread: (f32, f32),
    acceleration: Vec3,
    drag: f32,
    size: Vec<(f32, f32)>,
    transparency: Vec<(f32, f32)>,
    color: Vec<(f32, Vec3)>,
    rotation: (f32, f32),
    spin: (f32, f32),
    brightness: f32,
    light_emission: f32,
    /// Enum.NormalId: Right 0, Top 1, Back 2, Left 3, Bottom 4, Front 5.
    direction: u32,
    /// Emitted over the part's surface or inside it; false: from its middle.
    from_box: bool,
    locked: bool,
    time_scale: f32,
    texture: Option<String>,
}

struct Emitter {
    settings: Settings,
    /// Particles owed (fractions carry over between frames).
    due: f32,
    particles: Vec<Particle>,
    /// Where the part was last frame (for LockedToPart).
    last: Mat4,
    seen: bool,
}

#[derive(Default)]
pub struct Particles {
    emitters: HashMap<EntityId, Emitter>,
    /// Hidden quads waiting for a particle, by texture.
    free: HashMap<Option<w::TextureId>, Vec<w::ObjectId>>,
    quad: Option<w::MeshId>,
    textures: HashMap<String, Option<w::TextureId>>,
    /// Bursts scripts asked for: emitter, how many.
    pub bursts: Vec<(EntityId, u32)>,
    /// What scripts changed: emitter -> (property, value).
    pub changes: HashMap<EntityId, Vec<(String, Value)>>,
    list: Vec<EntityId>,
    list_checked: Option<(usize, f32)>,
    count: usize,
}

impl Particles {
    /// Moves and draws every emitter's particles. `camera` is where the view looks from.
    pub fn update(&mut self, engine: &mut w::Engine, project: &Path, scene: &Scene, camera: (Vec3, Vec3, Vec3), dt: f32, time: f32) {
        //which entities are emitters: looked for again when the scene's size changes, or now and then
        let stale = match self.list_checked {
            Some((n, at)) => n != scene.entities.len() || time - at > 2.0 || time < at,
            None => true,
        };
        if stale {
            self.list = scene.entities.iter().filter(|e| e.roblox.as_ref().is_some_and(|r| r.class == "ParticleEmitter")).map(|e| e.id).collect();
            self.list_checked = Some((scene.entities.len(), time));
        }
        for e in self.emitters.values_mut() {
            e.seen = false;
        }
        let (eye, forward, up) = camera;
        let right = forward.cross(up).normalize_or(Vec3::X);
        let up = right.cross(forward).normalize_or(Vec3::Y);
        let facing = Quat::from_mat3(&Mat3::from_cols(right, up, -forward));

        let list = std::mem::take(&mut self.list);
        for &id in &list {
            let Some(entity) = scene.get(id) else { continue };
            let Some(source) = entity.parent.and_then(|p| scene.get(p)) else { continue };
            let in_world = scene.active_in_hierarchy(id) && in_workspace(scene, id);
            let is_part = source.shape != Shape::None;
            let is_attachment = source.roblox.as_ref().is_some_and(|r| r.class == "Attachment");
            if !(is_part || is_attachment) {
                continue;
            }
            let frame = scene.world_matrix(source.id);
            let size = if is_part { source.roblox.as_ref().and_then(|r| r.size).unwrap_or(Vec3::ONE) } else { Vec3::ZERO };
            if !self.emitters.contains_key(&id) {
                let settings = Settings::read(entity.roblox.as_ref().map(|r| &r.props), entity.texture.clone());
                self.emitters.insert(id, Emitter { settings, due: 0.0, particles: Vec::new(), last: frame, seen: true });
            }
            let mut emitter = self.emitters.remove(&id).unwrap();
            emitter.seen = true;
            if let Some(changes) = self.changes.remove(&id) {
                emitter.settings.apply(&changes);
            }
            let texture = emitter.settings.texture.clone().and_then(|t| self.texture(engine, project, &t));
            let step = dt * emitter.settings.time_scale;

            //new particles
            let mut new = 0;
            if in_world && emitter.settings.enabled {
                emitter.due += emitter.settings.rate * step;
                new = emitter.due.floor() as u32;
                emitter.due -= new as f32;
            }
            new += self.bursts.iter().filter(|(e, _)| *e == id).map(|(_, n)| *n).sum::<u32>();
            for _ in 0..new {
                if self.count >= MAX_PARTICLES {
                    break;
                }
                let Some(object) = self.take(engine, texture) else { break };
                emitter.particles.push(spawn(&emitter.settings, frame, size, object));
                self.count += 1;
            }

            //the part moved: locked particles go with it
            let moved = frame * emitter.last.inverse();
            emitter.last = frame;
            let settings = &emitter.settings;
            let mut i = 0;
            while i < emitter.particles.len() {
                let p = &mut emitter.particles[i];
                p.age += step;
                if p.age >= p.life || !in_world {
                    let dead = emitter.particles.swap_remove(i);
                    engine.object(dead.object).visible = false;
                    self.free.entry(texture).or_default().push(dead.object);
                    self.count -= 1;
                    continue;
                }
                if settings.locked {
                    p.position = moved.transform_point3(p.position);
                }
                p.velocity += settings.acceleration * step;
                if settings.drag != 0.0 {
                    p.velocity *= (-settings.drag * step).exp2();
                }
                p.position += p.velocity * step;
                p.rotation += p.spin * step;
                let t = p.age / p.life;
                //Roblox's Size is the particle's half-width (its picture is twice that across)
                let size = sample(&settings.size, t).max(0.0) * 2.0;
                let alpha = (1.0 - sample(&settings.transparency, t)).clamp(0.0, 1.0);
                let colour = sample_colour(&settings.color, t) * settings.brightness.max(0.0);
                //LightEmission adds light in Roblox: a brighter picture comes closest here
                let colour = colour * (1.0 + settings.light_emission.clamp(0.0, 1.0) * 0.6);
                let object = engine.object(p.object);
                object.visible = alpha > 0.002 && size > 0.0;
                object.transform.position = p.position;
                object.transform.rotation = facing * Quat::from_rotation_z(-p.rotation.to_radians());
                object.transform.scale = Vec3::new(size, size, 1.0);
                //below 1, so it's blended with what's behind it
                object.color = Vec4::new(colour.x, colour.y, colour.z, alpha.min(0.999));
                i += 1;
            }
            let _ = eye;
            self.emitters.insert(id, emitter);
        }
        self.list = list;
        self.bursts.clear();

        //emitters gone from the scene take their particles with them
        let gone: Vec<EntityId> = self.emitters.iter().filter(|(_, e)| !e.seen).map(|(id, _)| *id).collect();
        for id in gone {
            if let Some(e) = self.emitters.remove(&id) {
                let texture = e.settings.texture.clone().and_then(|t| self.textures.get(&t).copied().flatten());
                for p in e.particles {
                    engine.object(p.object).visible = false;
                    self.free.entry(texture).or_default().push(p.object);
                    self.count -= 1;
                }
            }
        }
    }

    /// Hides everything (leaving Play): emitters start afresh next time.
    pub fn clear(&mut self, engine: &mut w::Engine) {
        for (_, e) in self.emitters.drain() {
            let texture = e.settings.texture.as_ref().and_then(|t| self.textures.get(t).copied().flatten());
            for p in e.particles {
                engine.object(p.object).visible = false;
                self.free.entry(texture).or_default().push(p.object);
            }
        }
        self.count = 0;
        self.bursts.clear();
        self.changes.clear();
    }

    fn texture(&mut self, engine: &mut w::Engine, project: &Path, path: &str) -> Option<w::TextureId> {
        if let Some(t) = self.textures.get(path) {
            return *t;
        }
        let loaded = std::fs::read(project.join(path)).ok().and_then(|bytes| engine.add_texture_png(&bytes, path, false).ok());
        self.textures.insert(path.to_string(), loaded);
        loaded
    }

    fn take(&mut self, engine: &mut w::Engine, texture: Option<w::TextureId>) -> Option<w::ObjectId> {
        if let Some(id) = self.free.get_mut(&texture).and_then(Vec::pop) {
            return Some(id);
        }
        let quad = match self.quad {
            Some(q) => q,
            None => {
                let q = engine.add_mesh(w::Primitive::Quad).ok()?;
                self.quad = Some(q);
                q
            }
        };
        let texture = texture.unwrap_or_else(|| engine.white_texture());
        let id = engine.add_object(quad, texture, None).ok()?;
        let object = engine.object(id);
        object.material.shading = w::Shading::Unlit;
        object.cast_shadows = false;
        object.visible = false;
        Some(id)
    }
}

fn in_workspace(scene: &Scene, id: EntityId) -> bool {
    let mut at = scene.get(id).and_then(|e| e.parent);
    while let Some(p) = at {
        let Some(e) = scene.get(p) else { return false };
        match e.roblox.as_ref().map(|r| r.class.as_str()) {
            Some("Workspace") => return true,
            Some("ReplicatedStorage" | "ServerStorage" | "StarterGui" | "StarterPack" | "StarterPlayer" | "Lighting") => return false,
            _ => {}
        }
        if e.parent.is_none() {
            //imported places keep the world's parts under a "Workspace" folder
            return e.name == "Workspace";
        }
        at = e.parent;
    }
    false
}

/// A quick random number in 0..1 (looks random; nothing depends on it being good).
fn unit() -> f32 {
    use std::cell::Cell;
    thread_local!(static STATE: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) });
    STATE.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.set(x);
        (x >> 40) as f32 / (1u64 << 24) as f32
    })
}

fn random(range: (f32, f32)) -> f32 {
    range.0 + (range.1 - range.0) * unit()
}

fn spawn(s: &Settings, frame: Mat4, size: Vec3, object: w::ObjectId) -> Particle {
    let (scale, rotation, middle) = frame.to_scale_rotation_translation();
    let _ = scale;
    //the face it comes out of
    let (normal, a, b) = match s.direction {
        0 => (Vec3::X, Vec3::Y, Vec3::Z),
        1 => (Vec3::Y, Vec3::X, Vec3::Z),
        2 => (Vec3::Z, Vec3::X, Vec3::Y),
        3 => (Vec3::NEG_X, Vec3::Y, Vec3::Z),
        4 => (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        _ => (Vec3::NEG_Z, Vec3::X, Vec3::Y),
    };
    let local = if s.from_box {
        Vec3::new(unit() - 0.5, unit() - 0.5, unit() - 0.5) * size
    } else {
        Vec3::ZERO
    };
    //spread: turned off the normal by up to SpreadAngle (x and y) degrees
    let tilt_a = random((-s.spread.0, s.spread.0)).to_radians();
    let tilt_b = random((-s.spread.1, s.spread.1)).to_radians();
    let direction = (Quat::from_axis_angle(b, tilt_a) * Quat::from_axis_angle(a, tilt_b)) * normal;
    Particle {
        position: middle + rotation * local,
        velocity: rotation * direction * random(s.speed),
        age: 0.0,
        life: random(s.lifetime).max(0.01),
        rotation: random(s.rotation),
        spin: random(s.spin),
        object,
    }
}

/// A NumberSequence at `t` (0..1).
fn sample(keys: &[(f32, f32)], t: f32) -> f32 {
    match keys {
        [] => 0.0,
        [only] => only.1,
        _ => {
            for pair in keys.windows(2) {
                let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
                if t <= t1 {
                    let f = if t1 > t0 { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
                    return v0 + (v1 - v0) * f;
                }
            }
            keys[keys.len() - 1].1
        }
    }
}

fn sample_colour(keys: &[(f32, Vec3)], t: f32) -> Vec3 {
    match keys {
        [] => Vec3::ONE,
        [only] => only.1,
        _ => {
            for pair in keys.windows(2) {
                let ((t0, v0), (t1, v1)) = (pair[0], pair[1]);
                if t <= t1 {
                    let f = if t1 > t0 { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 1.0 };
                    return v0.lerp(v1, f);
                }
            }
            keys[keys.len() - 1].1
        }
    }
}

/// The numbers in an imported property ({"t": ..., "v": [...]}, or a plain number).
fn numbers(v: Option<&Value>) -> Vec<f32> {
    match v {
        Some(Value::Number(n)) => vec![n.as_f64().unwrap_or(0.0) as f32],
        Some(Value::Object(o)) => o.get("v").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect(),
        _ => Vec::new(),
    }
}

fn range(v: Option<&Value>, default: (f32, f32)) -> (f32, f32) {
    match numbers(v).as_slice() {
        [one] => (*one, *one),
        [a, b, ..] => (*a, *b),
        _ => default,
    }
}

fn sequence(v: Option<&Value>, default: f32) -> Vec<(f32, f32)> {
    let n = numbers(v);
    match n.len() {
        0 => vec![(0.0, default)],
        1 => vec![(0.0, n[0])],
        _ => n.chunks_exact(3).map(|k| (k[0], k[1])).collect(),
    }
}

impl Settings {
    fn read(props: Option<&std::collections::BTreeMap<String, Value>>, texture: Option<String>) -> Self {
        let empty = std::collections::BTreeMap::new();
        let p = props.unwrap_or(&empty);
        let get = |k: &str| p.get(k);
        let one = |k: &str, d: f32| numbers(get(k)).first().copied().unwrap_or(d);
        let colour = {
            let n = numbers(get("Color"));
            let keys: Vec<(f32, Vec3)> = if n.len() == 3 {
                vec![(0.0, Vec3::new(n[0], n[1], n[2]))]
            } else {
                n.chunks_exact(4).map(|k| (k[0], Vec3::new(k[1], k[2], k[3]))).collect()
            };
            if keys.is_empty() { vec![(0.0, Vec3::ONE)] } else { keys }
        };
        let accel = numbers(get("Acceleration"));
        let spread = numbers(get("SpreadAngle"));
        let enum_name = |k: &str| get(k).and_then(|v| v.get("v")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let direction = match enum_name("EmissionDirection").as_str() {
            "Right" => 0,
            "Back" => 2,
            "Left" => 3,
            "Bottom" => 4,
            "Front" => 5,
            _ => 1,
        };
        Settings {
            enabled: get("Enabled").and_then(|v| v.as_bool()).unwrap_or(true),
            rate: one("Rate", 20.0),
            lifetime: range(get("Lifetime"), (5.0, 10.0)),
            speed: range(get("Speed"), (5.0, 5.0)),
            spread: (spread.first().copied().unwrap_or(0.0), spread.get(1).copied().unwrap_or(0.0)),
            acceleration: if accel.len() == 3 { Vec3::new(accel[0], accel[1], accel[2]) } else { Vec3::ZERO },
            drag: one("Drag", 0.0),
            size: sequence(get("Size"), 1.0),
            transparency: sequence(get("Transparency"), 0.0),
            color: colour,
            rotation: range(get("Rotation"), (0.0, 0.0)),
            spin: range(get("RotSpeed"), (0.0, 0.0)),
            brightness: one("Brightness", 1.0),
            light_emission: one("LightEmission", 0.0),
            direction,
            from_box: enum_name("Shape") != "Point" && enum_name("Shape") != "",
            locked: get("LockedToPart").and_then(|v| v.as_bool()).unwrap_or(false),
            time_scale: one("TimeScale", 1.0),
            texture,
        }
    }

    /// What a script set.
    fn apply(&mut self, changes: &[(String, Value)]) {
        let mut props = std::collections::BTreeMap::new();
        for (k, v) in changes {
            props.insert(k.clone(), v.clone());
        }
        let get = |k: &str| props.get(k);
        if let Some(v) = get("Enabled").and_then(|v| v.as_bool()) {
            self.enabled = v;
        }
        if let Some(v) = numbers(get("Rate")).first() {
            self.rate = *v;
        }
        if let Some(v) = numbers(get("TimeScale")).first() {
            self.time_scale = *v;
        }
        if get("Lifetime").is_some() {
            self.lifetime = range(get("Lifetime"), self.lifetime);
        }
        if get("Speed").is_some() {
            self.speed = range(get("Speed"), self.speed);
        }
        if get("Size").is_some() {
            self.size = sequence(get("Size"), 1.0);
        }
        if get("Transparency").is_some() {
            self.transparency = sequence(get("Transparency"), 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sequences() {
        let keys = [(0.0, 1.0), (1.0, 3.0)];
        assert_eq!(super::sample(&keys, 0.5), 2.0);
        assert_eq!(super::sample(&keys, 2.0), 3.0);
        let v = serde_json::json!({"t": "NumberSequence", "v": [0.0, 0.25, 0.0, 1.0, 0.0, 0.0]});
        assert_eq!(super::sequence(Some(&v), 1.0), vec![(0.0, 0.25), (1.0, 0.0)]);
        let r = serde_json::json!({"t": "NumberRange", "v": [0.5, 0.9]});
        assert_eq!(super::range(Some(&r), (0.0, 0.0)), (0.5, 0.9));
    }
}
