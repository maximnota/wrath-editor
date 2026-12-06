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
}

impl Default for Material {
    fn default() -> Self {
        Self { shading: Shading::Lit, metallic: 0.0, roughness: 0.5, shininess: 32.0, pixel_art: false }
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
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub settings: Settings,
    pub entities: Vec<Entity>,
    pub next_id: EntityId,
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
        self.next_id += 1;
        entity.id = self.next_id;
        self.entities.push(entity);
        self.next_id
    }

    pub fn get(&self, id: EntityId) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.id == id)
    }

    pub fn children(&self, id: Option<EntityId>) -> impl Iterator<Item = &Entity> {
        self.entities.iter().filter(move |e| e.parent == id)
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
        let doomed: Vec<EntityId> = self.entities.iter().filter(|e| self.is_descendant(e.id, id)).map(|e| e.id).collect();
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
        fn walk(scene: &Scene, parent: Option<EntityId>, depth: usize, out: &mut Vec<(EntityId, usize)>) {
            for e in scene.children(parent) {
                out.push((e.id, depth));
                if depth < 64 {
                    walk(scene, Some(e.id), depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, None, 0, &mut out);
        out
    }

    pub fn find_by_name(&self, name: &str) -> Option<EntityId> {
        self.entities.iter().find(|e| e.name == name).map(|e| e.id)
    }
}
