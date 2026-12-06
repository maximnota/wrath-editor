//! Keeps the engine's objects matching a `Scene`. The engine can't remove objects, so ones that
//! aren't needed any more are hidden and handed out again to the next entity with the same mesh.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Vec3};
use wrath_game_engine as w;

use crate::scene::{sun_at, Entity, EntityId, LightKind, Mode, Scene, Shading, Shape, ToneMapping};

#[derive(Default)]
pub struct Sync {
    objects: HashMap<EntityId, (String, w::ObjectId)>,
    free: HashMap<String, Vec<w::ObjectId>>,
    lights: HashMap<EntityId, w::ObjectId>,
    free_lights: Vec<w::ObjectId>,
    /// Path -> the texture loaded smooth and pixel-art (looked up by &str: no string made per frame).
    textures: HashMap<String, [Option<Option<w::TextureId>>; 2]>,
    failed_meshes: HashMap<String, ()>,
    /// One mesh per shape or model, shared by every object using it (so they draw together).
    meshes: HashMap<String, w::MeshId>,
    /// The sky last made: whether there is one, and where its sun was (rounded).
    sky: Option<(bool, [i32; 3], Option<std::path::PathBuf>)>,
    /// Problems to show in the console (a missing texture, a broken model...).
    pub errors: Vec<String>,
    /// The scene revision last copied to the engine: when it hasn't changed, neither has
    /// anything to copy, and the frame skips the work.
    shown: Option<u64>,
    /// How many times the objects were copied over (for the test harness).
    pub full_updates: u64,
}

fn mesh_key(shape: &Shape) -> Option<String> {
    match shape {
        Shape::None => None,
        Shape::Primitive(p) => Some(format!("primitive:{p}")),
        Shape::Model(path) => Some(format!("model:{path}")),
    }
}

/// Whether `shape` is the mesh `mesh_key` called `key` (without making a new string every frame).
fn same_mesh(shape: &Shape, key: &str) -> bool {
    match shape {
        Shape::None => false,
        Shape::Primitive(p) => key.strip_prefix("primitive:") == Some(p.as_str()),
        Shape::Model(path) => key.strip_prefix("model:") == Some(path.as_str()),
    }
}

/// The direction an entity faces: its -Z axis, like cameras.
pub fn forward(world: Mat4) -> Vec3 {
    world.transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z)
}

/// Where the time of day puts the sun, if the scene's Lighting drives it.
fn sun(scene: &Scene) -> Option<(Vec3, f32)> {
    let s = &scene.settings;
    (s.sun_from_time && s.mode == Mode::ThreeD).then(|| sun_at(s.time_of_day, s.latitude))
}

/// A sky for the sun going this way: blue by day, orange around sunrise and sunset, dark at night.
fn sky_for(sun_direction: Vec3) -> w::Sky {
    let day = w::Sky { sun_direction, ..Default::default() };
    let height = -sun_direction.y;
    let dusk = (1.0 - (height - 0.02).abs() / 0.25).clamp(0.0, 1.0);
    let light = ((height + 0.12) / 0.3).clamp(0.0, 1.0);
    let mix = |a: Vec3, b: Vec3, t: f32| a.lerp(b, t);
    let night = |c: Vec3| c * 0.04 + Vec3::new(0.005, 0.008, 0.02);
    w::Sky {
        zenith: mix(night(day.zenith), mix(day.zenith, Vec3::new(0.25, 0.3, 0.6), dusk * 0.6), light),
        horizon: mix(night(day.horizon), mix(day.horizon, Vec3::new(1.0, 0.5, 0.25), dusk), light),
        ground: mix(night(day.ground), day.ground, light),
        sun_color: if height > -0.02 { mix(day.sun_color, Vec3::new(40.0, 20.0, 8.0), dusk) } else { Vec3::ZERO },
        ..day
    }
}

impl Sync {
    pub fn texture(&mut self, engine: &mut w::Engine, project: &Path, path: &str, pixel_art: bool) -> Option<w::TextureId> {
        if let Some(Some(t)) = self.textures.get(path).map(|t| t[pixel_art as usize]) {
            return t;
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
        self.textures.entry(path.to_string()).or_default()[pixel_art as usize] = Some(id);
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
        let mesh = match self.meshes.get(key) {
            Some(mesh) => Ok(*mesh),
            None => {
                let made = match shape {
                    Shape::None => return None,
                    Shape::Primitive(p) => match crate::shapes::mesh(p) {
                        Some(mesh) => engine.add_mesh(mesh),
                        None => Err(format!("Unknown shape {p:?}")),
                    },
                    Shape::Model(path) => {
                        let full = project.join(path);
                        engine.add_mesh(full.to_string_lossy().as_ref())
                    }
                };
                if let Ok(mesh) = made {
                    self.meshes.insert(key.to_string(), mesh);
                }
                made
            }
        };
        let made = mesh.and_then(|mesh| engine.add_object(mesh, white, None));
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
        self.apply_settings(engine, project, scene);
        if self.shown == Some(scene.revision.0) {
            self.apply_time_of_day(engine, scene);
            return;
        }
        self.shown = Some(scene.revision.0);
        self.full_updates += 1;

        //let go of objects whose entity is gone or changed mesh
        let stale: Vec<EntityId> = self.objects.iter()
            .filter(|(id, (key, _))| !scene.get(**id).is_some_and(|e| same_mesh(&e.shape, key)))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.release(engine, id);
        }
        let stale_lights: Vec<EntityId> = self.lights.keys().filter(|id| scene.get(**id).is_none_or(|e| e.light.is_none())).copied().collect();
        for id in stale_lights {
            self.release_light(engine, id);
        }

        //only what's drawn or lights needs its place worked out (not a place's thousands of
        //folders, keyframes and values)
        let resolved = scene.resolve_where(|e| e.shape != Shape::None || e.light.is_some());
        for (i, entity) in scene.entities.iter().enumerate() {
            let (world, active) = (resolved.world[i], resolved.active[i]);
            self.apply_mesh(engine, project, entity, world, active);
            self.apply_light(engine, entity, world, active);
        }
        self.apply_time_of_day(engine, scene);
    }

    /// The first sun, where the time of day puts it (when the Lighting says so): warmer near the
    /// horizon, and a dim blue moon at night.
    fn apply_time_of_day(&mut self, engine: &mut w::Engine, scene: &Scene) {
        let Some((direction, height)) = sun(scene) else { return };
        let Some(entity) = scene.entities.iter().find(|e| e.light.as_ref().is_some_and(|l| l.kind == LightKind::Directional)) else { return };
        let (Some(light), Some(&id)) = (&entity.light, self.lights.get(&entity.id)) else { return };
        let smooth = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        //light skimming along the ground would leave every surface flat and every shadow endless,
        //so it always comes from at least a little above the horizon
        let lifted = |d: Vec3| {
            let toward = -d;
            Vec3::new(toward.x, toward.y.max(0.2), toward.z).normalize() * -1.0
        };
        const DUSK: f32 = -0.1; //the sun's light lasts through twilight, until it's this far down
        let (direction, tint) = if height > DUSK {
            let low = (1.0 - height.max(0.0) / 0.35).clamp(0.0, 1.0);
            (lifted(direction), Vec3::ONE.lerp(Vec3::new(1.0, 0.62, 0.35), low * low) * smooth(DUSK, 0.05, height))
        } else {
            //then the moon, opposite the sun
            (lifted(-direction), Vec3::new(0.55, 0.65, 1.0) * 0.25 * smooth(DUSK, DUSK - 0.1, height))
        };
        let object = engine.object(id);
        object.color = (light.color * light.intensity * tint).extend(1.0);
        object.light_kind = w::LightKind::Directional { direction };
    }

    fn apply_settings(&mut self, engine: &mut w::Engine, project: &Path, scene: &Scene) {
        let s = &scene.settings;
        let three_d = s.mode == Mode::ThreeD;
        engine.set_background_color(s.background.x, s.background.y, s.background.z);
        engine.ambient_color = s.ambient.extend(1.0);
        engine.fog_color = s.fog_color.unwrap_or(s.background);
        engine.fog_density = s.fog_density;
        let r = &mut engine.render;
        r.hdr = s.hdr;
        r.gamma_correction = s.hdr;
        r.exposure = s.exposure.max(0.0);
        r.tone_mapping = match s.tone_mapping {
            ToneMapping::Aces => w::ToneMapping::Aces,
            ToneMapping::Reinhard => w::ToneMapping::Reinhard,
            ToneMapping::Exposure => w::ToneMapping::Exposure,
        };
        r.environment_intensity = s.environment_intensity.max(0.0);
        r.fog_start = s.fog_start.max(0.0);
        r.fog_height_falloff = s.fog_height_falloff.max(0.0);
        r.fog_sun_scatter = s.fog_sun_scatter.max(0.0);
        r.shadows = s.shadows;
        r.shadow_distance = s.shadow_distance.max(1.0);
        r.shadow_softness = s.shadow_softness.max(0.0);
        r.shadow_map_size = s.shadow_resolution.clamp(256, 8192);
        r.shadow_cascades = s.shadow_cascades.clamp(1, 4);
        r.bloom = s.bloom;
        r.bloom_threshold = s.bloom_threshold.max(0.0);
        r.bloom_strength = s.bloom_intensity.max(0.0);
        r.bloom_blur_passes = s.bloom_size.clamp(2, 20);
        r.ssao = s.ssao && three_d;
        r.ssao_radius = s.ssao_radius.max(0.01);
        r.ssao_power = s.ssao_intensity.max(0.0);
        r.antialiasing = s.antialiasing;
        r.contrast = s.contrast.max(0.0);
        r.saturation = s.saturation.max(0.0);
        r.brightness = s.brightness;
        r.tint = s.tint;
        r.vignette = s.vignette.clamp(0.0, 1.0);
        r.sun_rays = if three_d { s.sun_rays.clamp(0.0, 2.0) } else { 0.0 };
        r.sun_rays_spread = s.sun_rays_spread.clamp(0.0, 1.0);
        r.depth_of_field = s.depth_of_field && three_d;
        r.focus_distance = s.focus_distance.max(0.0);
        r.in_focus_radius = s.in_focus_radius.max(0.0);
        r.far_blur = s.far_blur.clamp(0.0, 1.0);
        r.near_blur = s.near_blur.clamp(0.0, 1.0);
        r.resolution_scale = s.resolution_scale.clamp(0.25, 1.0);
        //3D worlds can be big (Roblox maps are thousands of studs across); 2D needs no more
        //than the engine's own range
        let (near, far) = if three_d { (0.2, 5000.0) } else { (0.1, 1000.0) };
        engine.camera.near = near;
        engine.camera.far = far;

        //the sky, remade when the sun moves noticeably
        let sky = s.sky && three_d;
        let sun_direction = sun(scene).map(|(d, _)| d).or_else(|| {
            scene.entities.iter()
                .find(|e| e.light.as_ref().is_some_and(|l| l.kind == LightKind::Directional))
                .map(|e| forward(scene.world_matrix(e.id)))
        });
        let sun_direction = sun_direction.unwrap_or(w::Sky::default().sun_direction).normalize_or(Vec3::NEG_Y);
        engine.render.sun_rays_direction = -sun_direction;
        let image = s.sky_image.as_ref().filter(|_| sky).map(|p| project.join(p)).filter(|p| p.is_file());
        let key = (sky, (sun_direction * 60.0).round().as_ivec3().to_array(), image.clone());
        if self.sky != Some(key.clone()) {
            self.sky = Some(key);
            if let Some(image) = image {
                if let Err(e) = engine.load_environment_hdr(&image.to_string_lossy()) {
                    self.errors.push(e);
                }
                engine.render.skybox = true;
            } else if sky {
                if let Err(e) = engine.set_environment_sky(sky_for(sun_direction)) {
                    self.errors.push(e);
                }
                engine.render.skybox = true;
            } else {
                engine.clear_environment();
            }
        }
    }

    fn apply_mesh(&mut self, engine: &mut w::Engine, project: &Path, entity: &Entity, world: Mat4, active: bool) {
        if entity.shape == Shape::None {
            return;
        }
        let id = match self.objects.get(&entity.id) {
            Some((_, id)) => *id,
            None => {
                let Some(key) = mesh_key(&entity.shape) else { return };
                let Some(id) = self.take_object(engine, project, &key, &entity.shape) else { return };
                self.objects.insert(entity.id, (key, id));
                id
            }
        };
        let texture = entity.texture.as_deref()
            .and_then(|path| self.texture(engine, project, path, entity.material.pixel_art))
            .unwrap_or(engine.white_texture());

        let object = engine.object(id);
        //fully see-through (alpha 0) hides it; anything between is blended
        object.visible = active && entity.color.w > 0.0;
        object.light = false;
        let (scale, rotation, position) = world.to_scale_rotation_translation();
        object.transform.position = position;
        object.transform.rotation = rotation;
        object.transform.scale = scale;
        object.color = entity.color;
        object.texture = texture;
        object.cast_shadows = entity.cast_shadows;
        let m = &entity.material;
        let normal_map = m.normal_map.as_deref().and_then(|path| self.texture(engine, project, path, false));
        let object = engine.object(id);
        object.material = match m.shading {
            Shading::Lit => w::Material { shading: w::Shading::Phong, shininess: m.shininess, specular: Vec3::splat(0.4), ..Default::default() },
            Shading::Pbr => w::Material::pbr(m.metallic, m.roughness),
            Shading::Unlit => w::Material { shading: w::Shading::Unlit, ..Default::default() },
        };
        object.material.normal_map = normal_map;
        object.material.uv_tile = m.tile.max(0.0);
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

