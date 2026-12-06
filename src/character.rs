//! A player character for imported Roblox places, so pressing Play feels like Roblox: walk with
//! WASD or the arrows, Space to jump, right-drag to turn the camera, the wheel (or I and O) to
//! zoom, all the way in for first person. Falling off the world puts you back at the spawn.
//!
//! The parts are solid (rapier colliders built from the scene when Play starts); the character
//! is a capsule moved by rapier's character controller, which handles slopes, steps and staying
//! on the ground. Its numbers are Roblox's defaults: walk speed 16, jump power 50, gravity 196.2.

use glam::{EulerRot, Mat4, Quat, Vec2, Vec3, Vec4};
use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::geometry::{Capsule, ColliderBuilder, Ray};
use rapier3d::math as rm;
use rapier3d::pipeline::{PhysicsWorld, QueryFilter};
use wrath_game_engine::{Engine, MouseButton};

use std::collections::{HashMap, HashSet};

use rapier3d::geometry::ColliderHandle;

use crate::scene::{Entity, EntityId, RobloxData, Scene, Shape};
use crate::scripting::{PlayerEvent, PlayerState};

const GRAVITY: f32 = 196.2;
/// Roblox's Workspace.FallenPartsDestroyHeight.
const FALL_LIMIT: f32 = -500.0;
/// The capsule: 5 studs tall, 2 across.
const RADIUS: f32 = 1.0;
const HALF_HEIGHT: f32 = 1.5;
const HEIGHT: f32 = 2.0 * (HALF_HEIGHT + RADIUS);
/// The camera looks at the head, this far above the capsule's middle.
const HEAD: f32 = 1.5;
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 128.0;
/// Zoomed in closer than this is first person.
const FIRST_PERSON: f32 = 1.0;

/// What the player is doing this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    /// x: right, y: forward, each -1 to 1.
    pub walk: Vec2,
    pub jump: bool,
    /// Mouse movement while turning the camera, in pixels.
    pub look: Vec2,
    /// Steps of zoom: positive is closer.
    pub zoom: f32,
}

impl Controls {
    /// Reads the keyboard and mouse. `turning`: the mouse turns the camera without a button
    /// (first person).
    pub fn read(engine: &Engine, turning: bool) -> Self {
        let held = |names: &[&str]| names.iter().filter_map(|n| crate::names::key(n).ok()).any(|k| engine.key_held(k));
        let axis = |plus: &[&str], minus: &[&str]| held(plus) as i32 as f32 - held(minus) as i32 as f32;
        let looking = turning || engine.mouse_held(MouseButton::Right);
        Self {
            walk: Vec2::new(axis(&["d", "right"], &["a", "left"]), axis(&["w", "up"], &["s", "down"])),
            jump: held(&["space"]),
            look: if looking { engine.mouse_delta() } else { Vec2::ZERO },
            zoom: engine.mouse_wheel().y + axis(&["i"], &["o"]) * 0.25,
        }
    }
}

/// The figure: an R6 Roblox character Model in the Workspace, so scripts find what they expect
/// (hit.Parent:FindFirstChild("Humanoid"), character.HumanoidRootPart...).
struct Body {
    model: EntityId,
    humanoid: EntityId,
    root_part: EntityId,
    /// Left arm, right arm, left leg, right leg: each part, the shoulder or hip it swings
    /// from (in the model), and how far below that its middle is.
    limbs: [(EntityId, Vec3, f32); 4],
}

pub struct Character {
    physics: PhysicsWorld,
    controller: KinematicCharacterController,
    /// The middle of the capsule.
    pub position: Vec3,
    spawn: Vec3,
    fall_speed: f32,
    pub grounded: bool,
    /// Camera angles in radians: yaw 0 looks along -Z, pitch below 0 looks down.
    yaw: f32,
    pitch: f32,
    zoom: f32,
    /// Which way the figure faces (yaw, radians).
    facing: f32,
    stride: f32,
    body: Body,
    camera: Option<EntityId>,
    /// Each solid part's collider, so parts scripts move or remove can be updated.
    colliders: HashMap<EntityId, ColliderHandle>,
    /// Seconds since dying (the figure topples over).
    dead_for: Option<f32>,
    /// For testing: used instead of the keyboard and mouse.
    pub forced: Option<Controls>,
}

impl Character {
    /// Whether a scene came from Roblox, and so gets a character when it plays.
    pub fn wanted(scene: &Scene) -> bool {
        scene.entities.iter().any(|e| e.roblox.as_ref().is_some_and(|r| r.class == "Workspace"))
    }

    /// Makes the world solid and puts a character on the spawn point.
    pub fn spawn(scene: &mut Scene) -> Self {
        let mut physics = PhysicsWorld::new();
        let mut colliders = HashMap::new();
        let mut spawn_point = None;
        for e in &scene.entities {
            let Some(data) = &e.roblox else { continue };
            if !scene.active_in_hierarchy(e.id) {
                continue; //ReplicatedStorage and friends aren't in the world
            }
            let world = scene.world_matrix(e.id);
            if data.class == "SpawnLocation" && spawn_point.is_none() {
                let top = world.transform_point3(Vec3::new(0.0, 0.5, 0.0));
                spawn_point = Some(top + Vec3::Y * (HEIGHT / 2.0 + 0.1));
            }
            if data.can_collide {
                if let Some(collider) = collider(&e.shape, world) {
                    colliders.insert(e.id, physics.insert_collider(collider, None));
                }
            }
        }
        physics.step(); //puts the colliders where queries can find them

        let spawn = spawn_point.unwrap_or_else(|| {
            //no spawn: drop in at the middle of the world, on whatever is there
            let ray = Ray::new(rv(Vec3::new(0.0, 1000.0, 0.0)), rv(Vec3::NEG_Y));
            let ground = physics.cast_ray(&ray, 2000.0, true, QueryFilter::default()).map_or(0.0, |(_, t)| 1000.0 - t);
            Vec3::new(0.0, ground + HEIGHT / 2.0 + 0.1, 0.0)
        });

        let controller = KinematicCharacterController {
            offset: CharacterLength::Absolute(0.05),
            autostep: Some(CharacterAutostep {
                max_height: CharacterLength::Absolute(1.1),
                min_width: CharacterLength::Absolute(0.4),
                include_dynamic_bodies: false,
            }),
            max_slope_climb_angle: 60f32.to_radians(),
            min_slope_slide_angle: 60f32.to_radians(),
            snap_to_ground: Some(CharacterLength::Absolute(0.5)),
            ..Default::default()
        };

        //the camera starts behind the spawn, the way it faces
        let camera = scene.entities.iter().find(|e| e.camera.is_some() && scene.active_in_hierarchy(e.id)).map(|e| e.id);
        let yaw = camera.map_or(0.0, |id| {
            let forward = scene.world_matrix(id).transform_vector3(Vec3::NEG_Z);
            (-forward.x).atan2(-forward.z)
        });
        let body = add_body(scene);
        let mut character = Self {
            physics,
            controller,
            position: spawn,
            spawn,
            fall_speed: 0.0,
            grounded: false,
            yaw,
            pitch: -20f32.to_radians(),
            zoom: 12.5,
            facing: yaw,
            stride: 0.0,
            body,
            camera,
            colliders,
            dead_for: None,
            forced: None,
        };
        character.pose(scene);
        character
    }

    /// What scripts see of this character: its Humanoid's numbers and the parts they need.
    pub fn player_state(&self) -> PlayerState {
        let mut state = PlayerState::new(self.body.model, self.body.humanoid, self.body.root_part, self.position);
        state.spawn = Some(self.spawn);
        state
    }

    /// Rebuilds the collisions of parts that scripts changed (and of everything under them).
    pub fn sync_colliders(&mut self, scene: &Scene, changed: &[EntityId]) {
        if changed.is_empty() {
            return;
        }
        let mut children: HashMap<EntityId, Vec<EntityId>> = HashMap::new();
        for e in &scene.entities {
            if let Some(p) = e.parent {
                children.entry(p).or_default().push(e.id);
            }
        }
        let mut todo: Vec<EntityId> = changed.to_vec();
        let mut seen = HashSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(kids) = children.get(&id) {
                todo.extend(kids);
            }
            if let Some(handle) = self.colliders.remove(&id) {
                self.physics.remove_collider(handle);
            }
            let Some(e) = scene.get(id) else { continue };
            let solid = e.roblox.as_ref().is_some_and(|r| r.can_collide);
            if solid && scene.active_in_hierarchy(id) && !scene.is_descendant(id, self.body.model) {
                if let Some(collider) = collider(&e.shape, scene.world_matrix(id)) {
                    self.colliders.insert(id, self.physics.insert_collider(collider, None));
                }
            }
        }
        self.physics.step();
    }

    pub fn first_person(&self) -> bool {
        self.zoom < FIRST_PERSON
    }

    /// Moves the character and the camera one frame.
    pub fn update(&mut self, scene: &mut Scene, controls: Controls, dt: f32, player: Option<&mut PlayerState>) {
        let mut controls = self.forced.unwrap_or(controls);
        let dt = dt.clamp(0.0, 0.1);
        let mut fallback = PlayerState::new(self.body.model, self.body.humanoid, self.body.root_part, self.position);
        let player = player.unwrap_or(&mut fallback);
        if let Some(spawn) = player.spawn {
            self.spawn = spawn;
        }

        //dying: topple over, then come back at the spawn after the respawn time
        if player.health <= 0.0 && player.respawn_in.is_none() {
            player.health = 0.0;
            player.respawn_in = Some(player.respawn_time);
            player.events.push(PlayerEvent::Died);
            self.dead_for = Some(0.0);
        }
        if let Some(left) = &mut player.respawn_in {
            *left -= dt;
            if *left <= 0.0 {
                player.respawn_in = None;
                player.health = player.max_health;
                player.teleport = Some(self.spawn);
                player.events.push(PlayerEvent::Spawned);
                self.dead_for = None;
            }
        }
        if let Some(t) = &mut self.dead_for {
            *t += dt;
            controls.walk = Vec2::ZERO;
            controls.jump = false;
        }
        if let Some(to) = player.teleport.take() {
            self.position = to;
            self.fall_speed = 0.0;
        }
        let (walk_speed, jump_power) = (player.walk_speed.max(0.0), player.jump_power.max(0.0));

        //camera: right-drag turns it, the wheel zooms
        self.yaw -= controls.look.x * 0.005;
        self.pitch = (self.pitch - controls.look.y * 0.005).clamp(-80f32.to_radians(), 80f32.to_radians());
        self.zoom = (self.zoom * 0.85f32.powf(controls.zoom)).clamp(MIN_ZOOM, MAX_ZOOM);

        //walking is relative to where the camera looks
        let forward = Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos());
        let right = Vec3::new(self.yaw.cos(), 0.0, -self.yaw.sin());
        let wish = (right * controls.walk.x + forward * controls.walk.y).normalize_or_zero();

        if self.grounded && controls.jump && jump_power > 0.0 {
            self.fall_speed = -jump_power;
        } else if self.grounded {
            //standing: snapping to the ground holds it down; pushing down too sinks it into
            //the floor, and then it can't step up onto things
            self.fall_speed = 0.0;
        } else {
            self.fall_speed += GRAVITY * dt;
        }
        let wanted = wish * walk_speed * dt + Vec3::NEG_Y * self.fall_speed * dt;

        let shape = Capsule::new_y(HALF_HEIGHT, RADIUS);
        let pose = rm::Pose::from_translation(rv(self.position));
        let queries = self.physics.query_pipeline_with_filter(QueryFilter::default());
        let moved = self.controller.move_shape(dt, &queries, &shape, &pose, rv(wanted), |_| {});
        let step = gv(moved.translation);
        self.position += step;
        self.grounded = moved.grounded;
        if self.grounded && self.fall_speed > 0.0 {
            self.fall_speed = 0.0;
        }
        if self.fall_speed < 0.0 && step.y < -self.fall_speed * dt * 0.5 {
            self.fall_speed = 0.0; //bumped its head
        }
        if self.position.y < FALL_LIMIT {
            //Roblox kills what falls out of the world
            self.fall_speed = 0.0;
            self.position.y = FALL_LIMIT;
            if player.health > 0.0 {
                player.health = 0.0;
            }
        }
        player.position = self.position;

        //face the way it's walking (or the camera's way in first person)
        let target = if self.first_person() {
            Some(self.yaw)
        } else {
            (wish != Vec3::ZERO).then(|| (-wish.x).atan2(-wish.z))
        };
        if let Some(target) = target {
            let turn = wrap_angle(target - self.facing);
            self.facing += turn * (dt * 14.0).min(1.0);
        }
        let walked = Vec2::new(step.x, step.z).length();
        self.stride = if walked > 1e-4 && self.grounded { self.stride + walked * 0.55 } else { self.stride * (1.0 - dt * 10.0).max(0.0) };
        self.pose(scene);
    }

    /// Puts the figure and the camera where the character is.
    fn pose(&mut self, scene: &mut Scene) {
        let feet = self.position - Vec3::Y * (HEIGHT / 2.0);
        let first_person = self.first_person();
        //dead: tipped over backwards
        let topple = self.dead_for.map_or(0.0, |t| (t * 4.0).min(1.0) * -90.0);
        let parent = scene.parent_matrix(self.body.model);
        if let Some(model) = scene.get_mut(self.body.model) {
            let world = Mat4::from_translation(feet) * Mat4::from_rotation_y(self.facing) * Mat4::from_rotation_x(topple.to_radians());
            model.transform.set_from_matrix(parent.inverse() * world);
            model.active = !first_person;
        }
        let swing = if self.grounded && self.dead_for.is_none() { self.stride.sin() * 45.0 } else { 0.0 };
        let arms_up = if self.grounded || self.dead_for.is_some() { 0.0 } else { 150.0 };
        for (i, (limb, pivot, reach)) in self.body.limbs.iter().enumerate() {
            let angle: f32 = match i {
                0 => swing - arms_up,
                1 => -swing - arms_up,
                2 => -swing,
                _ => swing,
            };
            if let Some(e) = scene.get_mut(*limb) {
                //swing about the shoulder or hip
                e.transform.position = *pivot + Quat::from_rotation_x(angle.to_radians()) * Vec3::new(0.0, *reach, 0.0);
                e.transform.rotation = Vec3::new(angle, 0.0, 0.0);
            }
        }

        //third person: back from the head, closer if something's in the way
        let head = self.position + Vec3::Y * HEAD;
        let rotation = Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0);
        let back = rotation * Vec3::Z;
        let mut distance = self.zoom;
        if !first_person {
            let ray = Ray::new(rv(head), rv(back));
            if let Some((_, t)) = self.physics.cast_ray(&ray, distance, true, QueryFilter::default()) {
                distance = (t - 0.3).max(0.3);
            }
        } else {
            distance = 0.0;
        }
        let eye = head + back * distance;
        if let Some(camera) = self.camera {
            let parent = scene.parent_matrix(camera);
            if let Some(c) = scene.get_mut(camera) {
                c.transform.set_from_matrix(parent.inverse() * Mat4::from_rotation_translation(rotation, eye));
            }
        }
    }
}

/// A solid copy of a part, where `world` puts it.
fn collider(shape: &Shape, world: Mat4) -> Option<ColliderBuilder> {
    let Shape::Primitive(name) = shape else { return None };
    let (scale, rotation, position) = world.to_scale_rotation_translation();
    if scale.min_element() <= 1e-4 {
        return None;
    }
    let (builder, turn) = match crate::shapes::corners(name) {
        Some(corners) if name != "cube" => {
            let points: Vec<rm::Vector> = corners.iter().map(|p| rv(*p * scale)).collect();
            (ColliderBuilder::convex_hull(&points)?, Quat::IDENTITY)
        }
        _ => match name.as_str() {
            "cube" => (ColliderBuilder::cuboid(scale.x / 2.0, scale.y / 2.0, scale.z / 2.0), Quat::IDENTITY),
            "sphere" => (ColliderBuilder::ball(scale.max_element() / 2.0), Quat::IDENTITY),
            //rapier's cylinders stand up along Y; the editor's lie along X
            "cylinder" => (ColliderBuilder::cylinder(scale.x / 2.0, scale.y.min(scale.z) / 2.0), Quat::from_rotation_z(90f32.to_radians())),
            _ => return None,
        },
    };
    let q = rotation * turn;
    Some(builder.position(rm::Pose::from_parts(rv(position), rm::Rotation::from_xyzw(q.x, q.y, q.z, q.w))))
}

/// Adds the figure: Roblox's R6 character, a Model named Player1 in the Workspace holding a
/// HumanoidRootPart, Torso, Head, arms and legs (all straight under the model, like Roblox) and
/// a Humanoid.
fn add_body(scene: &mut Scene) -> Body {
    let workspace = scene.entities.iter().find(|e| e.roblox.as_ref().is_some_and(|r| r.class == "Workspace")).map(|e| e.id);
    let class = |c: &str| Some(RobloxData { class: c.into(), can_touch: true, ..Default::default() });
    let model = scene.add(Entity { name: "Player1".into(), parent: workspace, roblox: class("Model"), ..Default::default() });
    let part = |scene: &mut Scene, name: &str, shape: &str, at: Vec3, size: Vec3, color: Vec4| {
        let mut e = Entity { name: name.into(), parent: Some(model), shape: Shape::Primitive(shape.into()), color, roblox: class("Part"), ..Default::default() };
        e.transform.position = at;
        e.transform.scale = size;
        if let Some(r) = &mut e.roblox {
            r.size = Some(size);
            r.transparency = if color.w <= 0.0 { 1.0 } else { 0.0 };
        }
        e.cast_shadows = color.w > 0.0;
        scene.add(e)
    };
    let shirt = Vec4::new(0.16, 0.55, 0.52, 1.0);
    let trousers = Vec4::new(0.2, 0.22, 0.28, 1.0);
    let skin = Vec4::new(0.95, 0.78, 0.6, 1.0);
    let root_part = part(scene, "HumanoidRootPart", "cube", Vec3::new(0.0, 3.0, 0.0), Vec3::new(2.0, 2.0, 1.0), Vec4::ZERO);
    part(scene, "Torso", "cube", Vec3::new(0.0, 3.0, 0.0), Vec3::new(2.0, 2.0, 1.0), shirt);
    part(scene, "Head", "sphere", Vec3::new(0.0, 4.65, 0.0), Vec3::splat(1.3), skin);
    let mut limbs = [(0, Vec3::ZERO, 0.0); 4];
    for (i, (name, pivot, color)) in [
        ("Left Arm", Vec3::new(-1.5, 3.9, 0.0), skin),
        ("Right Arm", Vec3::new(1.5, 3.9, 0.0), skin),
        ("Left Leg", Vec3::new(-0.5, 2.0, 0.0), trousers),
        ("Right Leg", Vec3::new(0.5, 2.0, 0.0), trousers),
    ]
    .into_iter()
    .enumerate()
    {
        let reach = if i < 2 { -0.9 } else { -1.0 };
        let id = part(scene, name, "cube", pivot + Vec3::new(0.0, reach, 0.0), Vec3::new(1.0, 2.0, 1.0), color);
        limbs[i] = (id, pivot, reach);
    }
    let humanoid = scene.add(Entity { name: "Humanoid".into(), parent: Some(model), roblox: class("Humanoid"), ..Default::default() });
    Body { model, humanoid, root_part, limbs }
}

fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

/// glam 0.34 (the editor's) to rapier's glam.
fn rv(v: Vec3) -> rm::Vector {
    rm::Vector::new(v.x, v.y, v.z)
}

fn gv(v: rm::Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::RobloxData;

    fn roblox(class: &str) -> Option<RobloxData> {
        Some(RobloxData { class: class.into(), can_collide: true, ..Default::default() })
    }

    /// Ground, a spawn on it, a 1-stud step, a 6-stud wall, and a wedge ramp up onto a ledge.
    fn world() -> Scene {
        let mut scene = Scene::default();
        let ws = scene.add(Entity { name: "Workspace".into(), roblox: roblox("Workspace"), ..Default::default() });
        let add = |scene: &mut Scene, name: &str, class: &str, shape: &str, at: Vec3, size: Vec3| {
            let mut e = Entity { name: name.into(), parent: Some(ws), shape: Shape::Primitive(shape.into()), roblox: roblox(class), ..Default::default() };
            e.transform.position = at;
            e.transform.scale = size;
            scene.add(e)
        };
        add(&mut scene, "Baseplate", "Part", "cube", Vec3::new(0.0, -0.5, 0.0), Vec3::new(200.0, 1.0, 200.0));
        add(&mut scene, "Spawn", "SpawnLocation", "cube", Vec3::new(0.0, 0.5, 0.0), Vec3::new(6.0, 1.0, 6.0));
        add(&mut scene, "Step", "Part", "cube", Vec3::new(0.0, 0.5, -10.0), Vec3::new(10.0, 1.0, 4.0));
        add(&mut scene, "Wall", "Part", "cube", Vec3::new(20.0, 3.0, 0.0), Vec3::new(1.0, 6.0, 20.0));
        //a wedge is tallest at +Z; turned so it's tallest at -X, against the ledge
        let ramp = add(&mut scene, "Ramp", "WedgePart", "wedge", Vec3::new(-15.0, 2.0, 0.0), Vec3::new(8.0, 4.0, 8.0));
        scene.get_mut(ramp).unwrap().transform.rotation.y = -90.0;
        add(&mut scene, "Ledge", "Part", "cube", Vec3::new(-25.0, 2.0, 0.0), Vec3::new(12.0, 4.0, 8.0));
        scene
    }

    fn run(c: &mut Character, scene: &mut Scene, controls: Controls, seconds: f32) {
        for _ in 0..(seconds * 60.0) as i32 {
            c.update(scene, controls, 1.0 / 60.0, None);
        }
    }

    fn walk(x: f32, y: f32) -> Controls {
        Controls { walk: Vec2::new(x, y), ..Default::default() }
    }

    #[test]
    fn stands_walks_jumps_and_collides() {
        let mut scene = world();
        let mut c = Character::spawn(&mut scene);
        c.yaw = 0.0; //looking along -Z
        run(&mut c, &mut scene, Controls::default(), 1.0);
        assert!(c.grounded, "landed on the spawn");
        let feet = c.position.y - HEIGHT / 2.0;
        assert!((feet - 1.0).abs() < 0.2, "standing on the spawn's top, feet at {feet}");

        //walk off the spawn and up the 1-stud step (Roblox walks up small steps)
        run(&mut c, &mut scene, walk(0.0, 1.0), 0.7);
        assert!(c.position.z < -8.0 && c.position.z > -12.0, "walked forward to the step: {}", c.position);
        assert!(c.position.y - HEIGHT / 2.0 > 0.8, "on top of the step: {}", c.position);

        //back down and jump: Roblox's jump reaches about 6.4 studs
        run(&mut c, &mut scene, walk(0.0, -1.0), 0.7);
        run(&mut c, &mut scene, Controls::default(), 0.5);
        let ground = c.position.y;
        let mut top = ground;
        c.update(&mut scene, Controls { jump: true, ..Default::default() }, 1.0 / 60.0, None);
        for _ in 0..60 {
            c.update(&mut scene, Controls::default(), 1.0 / 60.0, None);
            top = top.max(c.position.y);
        }
        assert!((top - ground - 6.4).abs() < 0.8, "jumped {} studs", top - ground);
        assert!(c.grounded);

        //the wall stops it
        run(&mut c, &mut scene, walk(1.0, 0.0), 3.0);
        assert!(c.position.x < 20.0 - 0.5 - RADIUS + 0.2, "went through the wall: {}", c.position);

        //up the ramp onto the 4-stud ledge
        run(&mut c, &mut scene, walk(-1.0, 0.0), 2.8);
        assert!(c.position.x < -20.0, "got to the ledge: {}", c.position);
        assert!(c.position.y - HEIGHT / 2.0 > 3.5, "climbed the ramp: {}", c.position);

        //falling off the world kills it, and it comes back on the spawn
        c.position = Vec3::new(500.0, 10.0, 500.0);
        let mut player = c.player_state();
        player.respawn_time = 1.0;
        for _ in 0..(4.0 * 60.0) as i32 {
            c.update(&mut scene, Controls::default(), 1.0 / 60.0, Some(&mut player));
        }
        assert!(player.health > 0.0, "came back to life");
        assert!(c.position.distance(Vec3::new(0.0, 1.0 + HEIGHT / 2.0, 0.0)) < 1.0, "respawned: {}", c.position);
    }
}
