//! Keeps the engine's objects matching a `Scene`. The engine can't remove objects, so ones that
//! aren't needed any more are hidden and handed out again to the next entity with the same mesh.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Vec3};
use wrath_game_engine as w;

use crate::scene::{Entity, EntityId, LightKind, Mode, Scene, Shading, Shape};

#[derive(Default)]
pub struct Sync {
    objects: HashMap<EntityId, (String, w::ObjectId)>,
    free: HashMap<String, Vec<w::ObjectId>>,
    lights: HashMap<EntityId, w::ObjectId>,
    free_lights: Vec<w::ObjectId>,
    textures: HashMap<(String, bool), Option<w::TextureId>>,
    failed_meshes: HashMap<String, ()>,
    sky: Option<bool>,
    /// Problems to show in the console (a missing texture, a broken model...).
    pub errors: Vec<String>,
}

fn mesh_key(shape: &Shape) -> Option<String> {
    match shape {
        Shape::None => None,
        Shape::Primitive(p) => Some(format!("primitive:{p}")),
        Shape::Model(path) => Some(format!("model:{path}")),
    }
}

/// The direction an entity faces: its -Z axis, like cameras.
pub fn forward(world: Mat4) -> Vec3 {
    world.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z)
}

impl Sync {
    pub fn texture(&mut self, engine: &mut w::Engine, project: &Path, path: &str, pixel_art: bool) -> Option<w::TextureId> {
        let key = (path.to_string(), pixel_art);
        if let Some(t) = self.textures.get(&key) {
            return *t;
        }
        let full = project.join(path);
        let loaded = std::fs::read(&full)
            .map_err(|e| e.to_string())
            .and_then(|bytes| engine.add_texture_png(&bytes, path, pixel_art));
        let id = match loaded {
            Ok(id) => Some(id),
            Err(e) => {
                self.errors.push(format!("Couldn't load texture {path}: {e}"));
                None
            }
        };
        self.textures.insert(key, id);
        id
    }

    fn take_object(&mut self, engine: &mut w::Engine, project: &Path, key: &str, shape: &Shape) -> Option<w::ObjectId> {
        if let Some(id) = self.free.get_mut(key).and_then(Vec::pop) {
            return Some(id);
        }
        if self.failed_meshes.contains_key(key) {
            return None;
        }
        let white = engine.white_texture();
        let made = match shape {
            Shape::None => return None,
            Shape::Primitive(p) => match crate::names::primitive(p) {
                Some(primitive) => engine.add_object(primitive, white, None),
                None => Err(format!("Unknown shape {p:?}")),
            },
            Shape::Model(path) => {
                let full = project.join(path);
                engine.add_object(full.to_string_lossy().as_ref(), white, None)
            }
        };
        match made {
            Ok(id) => Some(id),
            Err(e) => {
                self.errors.push(e);
                self.failed_meshes.insert(key.to_string(), ());
                None
            }
        }
    }

    fn release(&mut self, engine: &mut w::Engine, entity: EntityId) {
        if let Some((key, id)) = self.objects.remove(&entity) {
            engine.object(id).visible = false;
            self.free.entry(key).or_default().push(id);
        }
    }

    fn release_light(&mut self, engine: &mut w::Engine, entity: EntityId) {
        if let Some(id) = self.lights.remove(&entity) {
            engine.object(id).visible = false;
            engine.object(id).light = false;
            self.free_lights.push(id);
        }
    }

    /// Makes the engine show `scene`.
    pub fn apply(&mut self, engine: &mut w::Engine, project: &Path, scene: &Scene) {
        self.apply_settings(engine, scene);

        //let go of objects whose entity is gone or changed mesh
        let stale: Vec<EntityId> = self.objects.iter()
            .filter(|(id, (key, _))| scene.get(**id).and_then(|e| mesh_key(&e.shape)).as_deref() != Some(key.as_str()))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.release(engine, id);
        }
        let stale_lights: Vec<EntityId> = self.lights.keys().filter(|id| scene.get(**id).is_none_or(|e| e.light.is_none())).copied().collect();
        for id in stale_lights {
            self.release_light(engine, id);
        }

        for entity in &scene.entities {
            let active = scene.active_in_hierarchy(entity.id);
            let world = scene.world_matrix(entity.id);
            self.apply_mesh(engine, project, entity, world, active);
            self.apply_light(engine, entity, world, active);
        }
    }

    fn apply_settings(&mut self, engine: &mut w::Engine, scene: &Scene) {
        let s = &scene.settings;
        engine.set_background_color(s.background.x, s.background.y, s.background.z);
        engine.ambient_color = s.ambient.extend(1.0);
        engine.fog_color = s.background;
        engine.fog_density = s.fog_density;
        engine.render.hdr = s.hdr;
        engine.render.gamma_correction = s.hdr;
        engine.render.bloom = s.bloom;
        engine.render.shadows = s.shadows;
        engine.render.ssao = s.ssao && s.mode == Mode::ThreeD;
        engine.render.tone_mapping = w::ToneMapping::Aces;
        let sky = s.sky && s.mode == Mode::ThreeD;
        if self.sky != Some(sky) {
            self.sky = Some(sky);
            if sky {
                let sun = scene.entities.iter()
                    .find(|e| e.light.as_ref().is_some_and(|l| l.kind == LightKind::Directional))
                    .map(|e| forward(scene.world_matrix(e.id)));
                let sky = w::Sky { sun_direction: sun.unwrap_or(w::Sky::default().sun_direction), ..Default::default() };
                if let Err(e) = engine.set_environment_sky(sky) {
                    self.errors.push(e);
                }
                engine.render.skybox = true;
            } else {
                engine.clear_environment();
            }
        }
    }

    fn apply_mesh(&mut self, engine: &mut w::Engine, project: &Path, entity: &Entity, world: Mat4, active: bool) {
        let Some(key) = mesh_key(&entity.shape) else { return };
        let id = match self.objects.get(&entity.id) {
            Some((_, id)) => *id,
            None => {
                let Some(id) = self.take_object(engine, project, &key, &entity.shape) else { return };
                self.objects.insert(entity.id, (key, id));
                id
            }
        };
        let texture = entity.texture.as_deref()
            .and_then(|path| self.texture(engine, project, path, entity.material.pixel_art))
            .unwrap_or(engine.white_texture());

        let object = engine.object(id);
        object.visible = active;
        object.light = false;
        let (scale, rotation, position) = world.to_scale_rotation_translation();
        object.transform.position = position;
        object.transform.rotation = rotation;
        object.transform.scale = scale;
        object.color = entity.color;
        object.texture = texture;
        object.cast_shadows = entity.cast_shadows;
        let m = &entity.material;
        object.material = match m.shading {
            Shading::Lit => w::Material { shading: w::Shading::Phong, shininess: m.shininess, specular: Vec3::splat(0.4), ..Default::default() },
            Shading::Pbr => w::Material::pbr(m.metallic, m.roughness),
            Shading::Unlit => w::Material { shading: w::Shading::Unlit, ..Default::default() },
        };
    }

    fn apply_light(&mut self, engine: &mut w::Engine, entity: &Entity, world: Mat4, active: bool) {
        let Some(light) = &entity.light else { return };
        let id = match self.lights.get(&entity.id) {
            Some(id) => *id,
            None => {
                let id = match self.free_lights.pop() {
                    Some(id) => id,
                    None => match engine.add_light(w::LightKind::Point, Vec3::ONE) {
                        Ok(id) => id,
                        Err(e) => {
                            self.errors.push(e);
                            return;
                        }
                    },
                };
                self.lights.insert(entity.id, id);
                id
            }
        };
        let direction = forward(world);
        let object = engine.object(id);
        object.visible = active;
        object.light = true;
        object.transform.position = world.w_axis.truncate();
        object.color = (light.color * light.intensity).extend(1.0);
        object.light_range = if light.kind == LightKind::Directional { f32::INFINITY } else { light.range.max(0.01) };
        object.light_shadows = light.shadows;
        object.light_kind = match light.kind {
            LightKind::Point => w::LightKind::Point,
            LightKind::Directional => w::LightKind::Directional { direction },
            LightKind::Spot => w::LightKind::Spot { direction, inner_angle: light.inner_angle, outer_angle: light.outer_angle.max(light.inner_angle) },
        };
    }
}

/// Points the engine's camera like a scene camera entity.
pub fn apply_camera(engine: &mut w::Engine, scene: &Scene, camera: &Entity) {
    let world = scene.world_matrix(camera.id);
    let settings = camera.camera.clone().unwrap_or_default();
    let front = forward(world);
    let cam = &mut engine.camera;
    cam.position = world.w_axis.truncate();
    cam.front = front;
    cam.up = world.transform_vector3(Vec3::Y).normalize_or(Vec3::Y);
    cam.fov = settings.fov;
    cam.orthographic = settings.orthographic.then_some(settings.size);
    cam.pitch = front.y.asin().to_degrees();
    cam.yaw = front.z.atan2(front.x).to_degrees();
}

