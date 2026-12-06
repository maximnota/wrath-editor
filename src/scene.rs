//! What the editor edits: a scene of entities, saved as JSON. The engine only ever sees a copy
//! of this (see `sync.rs`), so undo, play mode and saving are all just copies of a `Scene`.

use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
use serde::{Deserialize, Serialize};

pub type EntityId = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    pub position: Vec3,
    /// Euler angles in degrees, applied X then Y then Z.
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self { position: Vec3::ZERO, rotation: Vec3::ZERO, scale: Vec3::ONE }
    }
}

impl Transform {
    pub fn quat(&self) -> Quat {
        let r = self.rotation;
        Quat::from_euler(EulerRot::XYZ, r.x.to_radians(), r.y.to_radians(), r.z.to_radians())
    }

    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.quat(), self.position)
    }

    pub fn set_from_matrix(&mut self, matrix: Mat4) {
        let (scale, rotation, position) = matrix.to_scale_rotation_translation();
        let (x, y, z) = rotation.to_euler(EulerRot::XYZ);
        self.position = position;
        self.scale = scale;
        self.rotation = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
    }
}

/// What an entity looks like.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    #[default]
    None,
    /// "cube", "sphere", "plane", "pyramid", "circle", "triangle", "quad", "mobius"
    Primitive(String),
    /// A .obj file in the project.
    Model(String),
}

impl Shape {
    pub fn label(&self) -> String {
        match self {
            Shape::None => "None".into(),
            Shape::Primitive(p) => capitalise(p),
            Shape::Model(path) => path.clone(),
        }
    }
}

pub fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shading {
    #[default]
    Lit,
    Pbr,
    Unlit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Material {
    pub shading: Shading,
    pub metallic: f32,
    pub roughness: f32,
    pub shininess: f32,
    /// Keeps the texture blocky (for pixel art) instead of smoothing it.
    pub pixel_art: bool,
    /// A normal map (project-relative path) for bumps.
    pub normal_map: Option<String>,
    /// Studs per repeat of the texture, laid onto each face so it tiles instead of stretching
    /// (Roblox's materials); 0 stretches it over each face.
    pub tile: f32,
}

impl Default for Material {
    fn default() -> Self {
        Self { shading: Shading::Lit, metallic: 0.0, roughness: 0.5, shininess: 32.0, pixel_art: false, normal_map: None, tile: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightKind {
    #[default]
    Point,
    Directional,
    Spot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub kind: LightKind,
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
    pub shadows: bool,
    /// Spot lights: the full-brightness and fade-out cone angles, in degrees.
    pub inner_angle: f32,
    pub outer_angle: f32,
}

impl Default for Light {
    fn default() -> Self {
        Self { kind: LightKind::Point, color: Vec3::ONE, intensity: 1.0, range: 10.0, shadows: false, inner_angle: 15.0, outer_angle: 22.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraComponent {
    pub fov: f32,
    /// Orthographic (2D) cameras show this many units top to bottom.
    pub orthographic: bool,
    pub size: f32,
}

impl Default for CameraComponent {
    fn default() -> Self {
        Self { fov: 60.0, orthographic: false, size: 10.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entity {
    pub id: EntityId,
    pub name: String,
    pub parent: Option<EntityId>,
    pub active: bool,
    pub transform: Transform,
    pub shape: Shape,
    pub color: Vec4,
    /// A PNG in the project.
    pub texture: Option<String>,
    pub material: Material,
    pub cast_shadows: bool,
    pub light: Option<Light>,
    pub camera: Option<CameraComponent>,
    /// A .py, .luau or .rs file in the project.
    pub script: Option<String>,
    /// What this was in an imported Roblox place, kept for running its scripts later.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roblox: Option<RobloxData>,
}

/// The Roblox side of an imported instance: the things a Wrath entity has no field for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RobloxData {
    /// "Part", "Model", "Script", "SpawnLocation"...
    pub class: String,
    #[serde(skip_serializing_if = "is_false")]
    pub anchored: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub can_collide: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub can_touch: bool,
    /// 0 (solid) to 1 (invisible).
    #[serde(skip_serializing_if = "is_zero")]
    pub transparency: f32,
    /// "Plastic", "Wood", "Neon"...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub material: String,
    /// The part's real size in studs (a ball or cylinder's scale can differ from it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec3>,
    /// MeshPart, SpecialMesh and Decal asset ids ("rbxassetid://...").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// Scripts: their source, written out as a .luau file in the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub disabled: bool,
    /// CollectionService tags.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Properties scripts can read that Wrath has no field for (a StringValue's Value, an
    /// Animation's AnimationId...). Plain values as they are; others as {"t": type, "v": ...}.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub props: std::collections::BTreeMap<String, serde_json::Value>,
    /// Instance attributes (GetAttribute), stored the same way.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub attributes: std::collections::BTreeMap<String, serde_json::Value>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(f: &f32) -> bool {
    *f == 0.0
}

impl Default for Entity {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Entity".into(),
            parent: None,
            active: true,
            transform: Transform::default(),
            shape: Shape::None,
            color: Vec4::ONE,
            texture: None,
            material: Material::default(),
            cast_shadows: true,
            light: None,
            camera: None,
            script: None,
            roblox: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    #[serde(rename = "3D", alias = "ThreeD")]
    ThreeD,
    #[serde(rename = "2D", alias = "TwoD")]
    TwoD,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub background: Vec3,
    pub ambient: Vec3,
    pub sky: bool,
    pub fog_density: f32,
    pub hdr: bool,
    pub bloom: bool,
    pub shadows: bool,
    pub ssao: bool,

    // ---- the rest of the Lighting object ----
    /// The sun follows `time_of_day` (hours, 0-24) instead of the sun light's own rotation, like
    /// Roblox's ClockTime. At night it becomes a dim moon.
    pub sun_from_time: bool,
    pub time_of_day: f32,
    /// Degrees north: how high the sun gets at noon.
    pub latitude: f32,
    /// Brightness before tone mapping, as a factor (Roblox's ExposureCompensation n is 2^n).
    pub exposure: f32,
    pub tone_mapping: ToneMapping,
    /// How much the sky lights PBR materials (Roblox's EnvironmentDiffuse/SpecularScale).
    pub environment_intensity: f32,
    /// A picture of the sky all round (an equirectangular .hdr in the project), shown instead
    /// of the made-up sky and lighting the scene: an imported Roblox Sky's skybox.
    pub sky_image: Option<String>,

    /// None: the fog is the background colour.
    pub fog_color: Option<Vec3>,
    pub fog_start: f32,
    pub fog_height_falloff: f32,
    pub fog_sun_scatter: f32,

    /// How far from the camera the sun's shadows reach.
    pub shadow_distance: f32,
    /// Edge blur, 0 = hard.
    pub shadow_softness: f32,
    /// Shadow map size in pixels (1024, 2048, 4096): bigger is sharper.
    pub shadow_resolution: u32,
    /// 1-4: more cascades keep near shadows sharp over a long distance.
    pub shadow_cascades: u32,

    pub bloom_threshold: f32,
    pub bloom_intensity: f32,
    /// Blur passes: bigger glow.
    pub bloom_size: u32,
    pub ssao_radius: f32,
    pub ssao_intensity: f32,

    pub antialiasing: bool,
    pub contrast: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub tint: Vec3,
    pub vignette: f32,
    /// Light streaming from the sun past what's in front of it (Roblox's SunRaysEffect), 0 = none.
    pub sun_rays: f32,
    pub sun_rays_spread: f32,
    /// Blurring what's out of focus (Roblox's DepthOfFieldEffect).
    pub depth_of_field: bool,
    pub focus_distance: f32,
    pub in_focus_radius: f32,
    pub far_blur: f32,
    pub near_blur: f32,

    /// The 3D view's resolution as a fraction of the screen's pixels (0.25-1): lower is faster
    /// but blurrier. High-DPI (Retina) screens have pixels to spare, so 0.75 there looks nearly the same.
    pub resolution_scale: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToneMapping {
    /// Filmic, with contrast.
    #[default]
    Aces,
    /// Soft and flat.
    Reinhard,
    Exposure,
}

impl ToneMapping {
    pub const ALL: [ToneMapping; 3] = [ToneMapping::Aces, ToneMapping::Reinhard, ToneMapping::Exposure];
    pub fn name(self) -> &'static str {
        match self {
            ToneMapping::Aces => "Filmic (ACES)",
            ToneMapping::Reinhard => "Reinhard",
            ToneMapping::Exposure => "Exposure",
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::ThreeD,
            background: Vec3::new(0.18, 0.2, 0.24),
            ambient: Vec3::splat(0.25),
            sky: true,
            fog_density: 0.0,
            hdr: true,
            bloom: false,
            shadows: true,
            ssao: false,
            sun_from_time: false,
            time_of_day: 14.0,
            latitude: 41.7,
            exposure: 1.0,
            tone_mapping: ToneMapping::Aces,
            environment_intensity: 1.0,
            sky_image: None,
            fog_color: None,
            fog_start: 0.0,
            fog_height_falloff: 0.0,
            fog_sun_scatter: 0.0,
            shadow_distance: 250.0,
            shadow_softness: 1.0,
            shadow_resolution: 2048,
            shadow_cascades: 4,
            bloom_threshold: 1.0,
            bloom_intensity: 0.5,
            bloom_size: 6,
            ssao_radius: 0.5,
            ssao_intensity: 1.5,
            antialiasing: true,
            contrast: 1.0,
            saturation: 1.0,
            brightness: 0.0,
            tint: Vec3::ONE,
            vignette: 0.0,
            sun_rays: 0.0,
            sun_rays_spread: 0.5,
            depth_of_field: false,
            focus_distance: 50.0,
            in_focus_radius: 25.0,
            far_blur: 0.5,
            near_blur: 0.0,
            resolution_scale: 1.0,
        }
    }
}

/// Where the sun is at `hours` (0-24) at `latitude` degrees: the way its light travels, and
/// how high it is (1 straight up, below 0 under the horizon).
pub fn sun_at(hours: f32, latitude: f32) -> (Vec3, f32) {
    let hour = (hours - 12.0) / 24.0 * std::f32::consts::TAU;
    let latitude = latitude.to_radians();
    //it rises in the east (+X), passes south (-Z... well, tilted by latitude) and sets in the west
    let toward_sun = Vec3::new(-hour.sin(), hour.cos() * latitude.cos(), hour.cos() * latitude.sin()).normalize_or(Vec3::Y);
    (-toward_sun, toward_sun.y)
}

/// `Scene::resolve`'s answer: by position in `entities`.
pub struct Resolved {
    pub world: Vec<Mat4>,
    pub active: Vec<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub settings: Settings,
    pub entities: Vec<Entity>,
    pub next_id: EntityId,
    /// Changes whenever the scene may have (see `touch`), so work that only depends on the
    /// scene (like copying it to the renderer) can be skipped on frames where nothing changed.
    #[serde(skip)]
    pub revision: Revision,
}

/// A number no other scene state has had: a new one is taken from a counter shared by every
/// scene, so a scene put back by undo never looks like the one it replaced. It never makes two
/// scenes unequal.
#[derive(Clone, Copy, Debug)]
pub struct Revision(pub u64);

impl Default for Revision {
    /// A fresh number, so two scenes made or loaded separately never share one.
    fn default() -> Self {
        Revision(REVISIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl PartialEq for Revision {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

static REVISIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Undoing one step: what to put back for each entity that changed (None: it didn't exist),
/// and the settings and id counter from before. Only what changed is kept, not the whole scene.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub entities: Vec<(EntityId, Option<Entity>)>,
    pub settings: Option<Settings>,
    pub next_id: EntityId,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty() && self.settings.is_none()
    }
}

impl Scene {
    pub fn new_3d() -> Self {
        let mut scene = Scene::default();
        let mut camera = Entity { name: "Main Camera".into(), camera: Some(CameraComponent::default()), ..Default::default() };
        camera.transform.position = Vec3::new(0.0, 2.0, 8.0);
        camera.transform.rotation = Vec3::new(-10.0, 0.0, 0.0);
        scene.add(camera);
        let mut sun = Entity { name: "Sun".into(), light: Some(Light { kind: LightKind::Directional, intensity: 2.5, shadows: true, ..Default::default() }), ..Default::default() };
        sun.transform.rotation = Vec3::new(-50.0, 30.0, 0.0);
        scene.add(sun);
        let mut ground = Entity { name: "Ground".into(), shape: Shape::Primitive("plane".into()), color: Vec4::new(0.55, 0.57, 0.6, 1.0), ..Default::default() };
        ground.transform.scale = Vec3::new(20.0, 1.0, 20.0);
        scene.add(ground);
        let mut cube = Entity { name: "Cube".into(), shape: Shape::Primitive("cube".into()), color: Vec4::new(0.9, 0.5, 0.2, 1.0), ..Default::default() };
        cube.transform.position.y = 0.5;
        scene.add(cube);
        scene
    }

    pub fn new_2d() -> Self {
        let mut scene = Scene::default();
        scene.settings.mode = Mode::TwoD;
        scene.settings.sky = false;
        scene.settings.shadows = false;
        scene.settings.ambient = Vec3::ONE;
        scene.settings.background = Vec3::new(0.25, 0.4, 0.6);
        let mut camera = Entity {
            name: "Main Camera".into(),
            camera: Some(CameraComponent { orthographic: true, size: 10.0, ..Default::default() }),
            ..Default::default()
        };
        camera.transform.position = Vec3::new(0.0, 0.0, 10.0);
        scene.add(camera);
        let mut ground = Entity { name: "Ground".into(), shape: Shape::Primitive("quad".into()), color: Vec4::new(0.3, 0.7, 0.3, 1.0), ..Default::default() };
        ground.material.shading = Shading::Unlit;
        ground.transform.position.y = -3.0;
        ground.transform.scale = Vec3::new(16.0, 1.0, 1.0);
        scene.add(ground);
        let mut player = Entity { name: "Player".into(), shape: Shape::Primitive("quad".into()), color: Vec4::new(1.0, 0.8, 0.2, 1.0), ..Default::default() };
        player.material.shading = Shading::Unlit;
        scene.add(player);
        scene
    }

    /// Adds an entity with a fresh id and returns that id.
    pub fn add(&mut self, mut entity: Entity) -> EntityId {
        self.touch();
        self.next_id += 1;
        entity.id = self.next_id;
        self.entities.push(entity);
        self.next_id
    }

    /// Where an entity is in `entities`. Ids are handed out in order, so they're normally sorted
    /// and a binary search finds them; a file edited by hand might not be, so fall back to looking.
    pub fn position(&self, id: EntityId) -> Option<usize> {
        match self.entities.binary_search_by_key(&id, |e| e.id) {
            Ok(i) => Some(i),
            Err(_) => self.entities.iter().position(|e| e.id == id),
        }
    }

    pub fn get(&self, id: EntityId) -> Option<&Entity> {
        self.position(id).map(|i| &self.entities[i])
    }

    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.touch();
        self.position(id).map(|i| &mut self.entities[i])
    }

    /// `get_mut` without counting as a change: for code that may not change anything (an
    /// inspector drawing its fields) and calls `touch` itself if it did.
    pub fn get_mut_quietly(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.position(id).map(|i| &mut self.entities[i])
    }

    /// Notes that the scene changed (or may have).
    pub fn touch(&mut self) {
        self.revision = Revision(REVISIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    }

    /// All the entities, to change: counts as a change.
    pub fn entities_mut(&mut self) -> &mut Vec<Entity> {
        self.touch();
        &mut self.entities
    }

    /// What it takes to turn `self` back into `before`: only the entities that differ.
    pub fn diff_back_to(&self, before: &Scene) -> Change {
        let mut change = Change { next_id: before.next_id, ..Default::default() };
        for e in &before.entities {
            if self.get(e.id) != Some(e) {
                change.entities.push((e.id, Some(e.clone())));
            }
        }
        for e in &self.entities {
            if before.get(e.id).is_none() {
                change.entities.push((e.id, None));
            }
        }
        if self.settings != before.settings {
            change.settings = Some(before.settings.clone());
        }
        change
    }

    /// Applies a `Change` and returns the one that undoes it.
    pub fn apply_change(&mut self, change: Change) -> Change {
        self.touch();
        let mut back = Change { next_id: self.next_id, ..Default::default() };
        for (id, state) in change.entities {
            let now = self.position(id);
            back.entities.push((id, now.map(|i| self.entities[i].clone())));
            match (now, state) {
                (Some(i), Some(e)) => self.entities[i] = e,
                (Some(i), None) => {
                    self.entities.remove(i);
                }
                (None, Some(e)) => {
                    //back where its id puts it (entities are kept in id order)
                    let at = self.entities.partition_point(|x| x.id < id);
                    self.entities.insert(at, e);
                }
                (None, None) => {}
            }
        }
        if let Some(settings) = change.settings {
            back.settings = Some(std::mem::replace(&mut self.settings, settings));
        }
        self.next_id = change.next_id;
        back
    }

    pub fn children(&self, id: Option<EntityId>) -> impl Iterator<Item = &Entity> {
        self.entities.iter().filter(move |e| e.parent == id)
    }

    /// Every wanted entity's world matrix and whether it's active (and their parents'), worked
    /// out in one go, each parent once, rather than walking up the hierarchy for every entity.
    /// Same order as `entities`; the ones not wanted are left at the identity and inactive.
    pub fn resolve_where(&self, wanted: impl Fn(&Entity) -> bool) -> Resolved {
        let n = self.entities.len();
        let mut world: Vec<Option<(Mat4, bool)>> = vec![None; n];
        let mut chain = Vec::new();
        for start in (0..n).filter(|&i| wanted(&self.entities[i])) {
            //walk up to the first entity that's already worked out (or the top), then back down
            let mut at = Some(start);
            while let Some(i) = at {
                if world[i].is_some() || chain.len() > n {
                    break;
                }
                chain.push(i);
                at = self.entities[i].parent.and_then(|p| self.position(p));
            }
            let mut above = at.and_then(|i| world[i]).unwrap_or((Mat4::IDENTITY, true));
            while let Some(i) = chain.pop() {
                let e = &self.entities[i];
                above = (above.0 * e.transform.matrix(), above.1 && e.active);
                world[i] = Some(above);
            }
        }
        let (world, active) = world.into_iter().map(|w| w.unwrap_or((Mat4::IDENTITY, false))).unzip();
        Resolved { world, active }
    }

    /// True if `id` is `ancestor` or sits somewhere under it.
    pub fn is_descendant(&self, id: EntityId, ancestor: EntityId) -> bool {
        let mut current = Some(id);
        let mut guard = 0;
        while let Some(c) = current {
            if c == ancestor {
                return true;
            }
            current = self.get(c).and_then(|e| e.parent);
            guard += 1;
            if guard > 10_000 {
                return false;
            }
        }
        false
    }

    /// The parent's world matrix (identity for top-level entities).
    pub fn parent_matrix(&self, id: EntityId) -> Mat4 {
        match self.get(id).and_then(|e| e.parent) {
            Some(parent) => self.world_matrix(parent),
            None => Mat4::IDENTITY,
        }
    }

    pub fn world_matrix(&self, id: EntityId) -> Mat4 {
        let mut matrix = Mat4::IDENTITY;
        let mut current = self.get(id);
        let mut guard = 0;
        while let Some(e) = current {
            matrix = e.transform.matrix() * matrix;
            current = e.parent.and_then(|p| self.get(p));
            guard += 1;
            if guard > 10_000 {
                break;
            }
        }
        matrix
    }

    /// Whether the entity and all its parents are active.
    pub fn active_in_hierarchy(&self, id: EntityId) -> bool {
        let mut current = self.get(id);
        while let Some(e) = current {
            if !e.active {
                return false;
            }
            current = e.parent.and_then(|p| self.get(p));
        }
        true
    }

    /// Removes an entity and everything under it.
    pub fn remove(&mut self, id: EntityId) {
        let doomed: std::collections::HashSet<EntityId> = self.entities.iter().filter(|e| self.is_descendant(e.id, id)).map(|e| e.id).collect();
        self.touch();
        self.entities.retain(|e| !doomed.contains(&e.id));
    }

    /// Copies an entity and everything under it, next to the original. Returns the copy's id.
    pub fn duplicate(&mut self, id: EntityId) -> Option<EntityId> {
        let source = self.get(id)?.clone();
        let mut copy = source.clone();
        copy.name = format!("{} (copy)", source.name);
        let new_id = self.add(copy);
        let children: Vec<EntityId> = self.children(Some(id)).map(|e| e.id).collect();
        for child in children {
            if let Some(child_copy) = self.duplicate(child) {
                let name = self.get(child).map(|c| c.name.clone()).unwrap_or_default();
                let e = self.get_mut(child_copy).unwrap();
                e.parent = Some(new_id);
                e.name = name;
            }
        }
        Some(new_id)
    }

    /// Moves an entity under a new parent (or to the top) without moving it in the world.
    pub fn set_parent(&mut self, id: EntityId, parent: Option<EntityId>) {
        if let Some(p) = parent {
            if self.is_descendant(p, id) {
                return; //can't go under itself
            }
        }
        let world = self.world_matrix(id);
        let parent_world = parent.map_or(Mat4::IDENTITY, |p| self.world_matrix(p));
        if let Some(e) = self.get_mut(id) {
            e.parent = parent;
            e.transform.set_from_matrix(parent_world.inverse() * world);
        }
    }

    /// Entities in hierarchy order (parents before children), with their depth.
    pub fn tree(&self) -> Vec<(EntityId, usize)> {
        //each entity's children, in scene order, found in one pass
        let mut children: std::collections::HashMap<Option<EntityId>, Vec<EntityId>> = std::collections::HashMap::new();
        for e in &self.entities {
            children.entry(e.parent).or_default().push(e.id);
        }
        let mut out = Vec::with_capacity(self.entities.len());
        let mut stack: Vec<(EntityId, usize)> = children.get(&None).map(|c| c.iter().rev().map(|&id| (id, 0)).collect()).unwrap_or_default();
        while let Some((id, depth)) = stack.pop() {
            out.push((id, depth));
            if depth < 64 {
                if let Some(c) = children.get(&Some(id)) {
                    stack.extend(c.iter().rev().map(|&child| (child, depth + 1)));
                }
            }
        }
        out
    }

    pub fn find_by_name(&self, name: &str) -> Option<EntityId> {
        self.entities.iter().find(|e| e.name == name).map(|e| e.id)
    }
}
