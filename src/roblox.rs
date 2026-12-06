//! Imports a Roblox place (.rbxl or .rbxlx) as a Wrath scene: parts become shapes, models and
//! folders become empty parents, lights and the camera come across, Lighting sets the scene's
//! sky and ambient, and every script is written out as a .luau file (they don't run yet).
//!
//! Roblox and Wrath agree on the basics (Y up, -Z forward, 1 stud = 1 unit), so a part is just
//! its CFrame and Size. But Roblox parts don't move with their parents, and in Wrath children
//! do: so each entity's transform is worked out relative to the entity it's put under.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use glam::{EulerRot, Mat3, Mat4, Quat, Vec3, Vec4};
use rbx_dom_weak::types::{ContentType, Variant};
use rbx_dom_weak::{ustr, Instance, WeakDom};

use crate::scene::{CameraComponent, Entity, EntityId, Light, LightKind, Material, RobloxData, Scene, Shading, Shape};

/// What an import made.
pub struct Imported {
    /// The new scene, relative to the project.
    pub scene: String,
    /// Things that didn't come across (or not fully), one line each.
    pub notes: Vec<String>,
}

/// Reads a place file into Roblox's instance tree.
pub fn read_place(path: &Path) -> Result<WeakDom, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    //binary files start with "<roblox!", XML ones with "<roblox " or "<roblox xmlns..."
    let dom = if bytes.starts_with(b"<roblox!") {
        rbx_binary::from_reader(bytes.as_slice()).map_err(|e| e.to_string())
    } else {
        rbx_xml::from_reader_default(bytes.as_slice()).map_err(|e| e.to_string())
    };
    dom.map_err(|e| format!("{} isn't a Roblox place Wrath can read: {e}", path.display()))
}

/// Imports `place` into the project: writes `Roblox/<name>/<name>.wscene` and its scripts.
/// How far an import has got, shared with the editor while it runs on another thread.
#[derive(Default)]
pub struct Progress {
    /// 0..1, as f32 bits.
    fraction: std::sync::atomic::AtomicU32,
    stage: std::sync::Mutex<String>,
}

impl Progress {
    pub fn set(&self, fraction: f32, stage: impl Into<String>) {
        self.fraction.store(fraction.clamp(0.0, 1.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut s) = self.stage.lock() {
            *s = stage.into();
        }
    }

    /// Says what's happening now without moving the bar.
    pub fn say(&self, stage: impl Into<String>) {
        if let Ok(mut s) = self.stage.lock() {
            *s = stage.into();
        }
    }

    pub fn get(&self) -> (f32, String) {
        let fraction = f32::from_bits(self.fraction.load(std::sync::atomic::Ordering::Relaxed));
        (fraction, self.stage.lock().map(|s| s.clone()).unwrap_or_default())
    }
}

#[allow(dead_code)]
pub fn import(place: &Path, project: &Path) -> Result<Imported, String> {
    import_with(place, project, std::sync::Arc::new(Progress::default()))
}

/// `import`, telling `progress` how far it's got.
pub fn import_with(place: &Path, project: &Path, progress: std::sync::Arc<Progress>) -> Result<Imported, String> {
    progress.set(0.0, "Reading the place file");
    let dom = read_place(place)?;
    let stem = place.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Place".into());
    let name = file_safe(&stem);

    //a fresh folder each time, so importing again never writes over a scene that's been worked on
    let roblox_dir = project.join("Roblox");
    let mut folder = roblox_dir.join(&name);
    let mut n = 2;
    while folder.exists() {
        folder = roblox_dir.join(format!("{name} {n}"));
        n += 1;
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make {}: {e}", folder.display()))?;

    let mut convert = Converter::new(&dom, project, folder.join("Scripts"));
    convert.total = dom.descendants().count().max(1);
    convert.assets.progress = Some(progress.clone());
    convert.progress = progress.clone();
    let scene = convert.run()?;
    progress.set(0.97, "Saving the scene");
    let scene_path = folder.join(format!("{}.wscene", folder.file_name().unwrap_or_default().to_string_lossy()));
    crate::editor::save_scene(&scene_path, &scene)?;
    progress.set(1.0, "Done");
    Ok(Imported { scene: relative(project, &scene_path), notes: convert.notes() })
}

fn relative(project: &Path, path: &Path) -> String {
    path.strip_prefix(project).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// Enum.Material's values.
fn material_name(value: u32) -> Option<&'static str> {
    Some(match value {
        256 => "Plastic",
        272 => "SmoothPlastic",
        288 => "Neon",
        512 => "Wood",
        528 => "WoodPlanks",
        784 => "Marble",
        800 => "Slate",
        816 => "Concrete",
        832 => "Granite",
        848 => "Brick",
        864 => "Pebble",
        880 => "Cobblestone",
        1040 => "CorrodedMetal",
        1056 => "DiamondPlate",
        1072 => "Foil",
        1088 => "Metal",
        1280 => "Grass",
        1296 => "Sand",
        1312 => "Fabric",
        1536 => "Ice",
        1568 => "Glass",
        1584 => "ForceField",
        _ => return None,
    })
}

const PART_CLASSES: [&str; 12] = [
    "Part", "WedgePart", "CornerWedgePart", "TrussPart", "SpawnLocation", "Seat", "VehicleSeat", "SkateboardPlatform",
    "MeshPart", "UnionOperation", "IntersectOperation", "PartOperation",
];

/// Parts whose real shape lives on Roblox's servers: shown as boxes for now.
const PLACEHOLDER_CLASSES: [&str; 4] = ["MeshPart", "UnionOperation", "IntersectOperation", "PartOperation"];

/// Things Wrath can't show yet: kept in the hierarchy, counted, and listed after the import.
const NOT_YET: [&str; 11] = [
    "SpecialMesh", "ParticleEmitter", "Beam", "Trail",
    "Fire", "Smoke", "Sparkles", "Sound", "Highlight", "SurfaceAppearance", "NegateOperation",
];

/// Top-level services that don't become folders (Workspace and Lighting are handled on their own).
const SKIPPED_SERVICES: [&str; 3] = ["Workspace", "Lighting", "Players"];

struct Converter<'a> {
    dom: &'a WeakDom,
    project: &'a Path,
    scripts_dir: PathBuf,
    scene: Scene,
    used_paths: HashSet<PathBuf>,
    not_yet: BTreeMap<String, usize>,
    /// SpecialMeshes whose shape their part shows.
    shown_meshes: std::collections::HashSet<rbx_dom_weak::types::Ref>,
    unknown_materials: BTreeMap<String, usize>,
    /// Materials whose textures are written into the project already.
    material_textures: HashSet<String>,
    /// Things that went wrong without stopping the import.
    errors: Vec<String>,
    /// The place's images, downloaded into the project.
    assets: crate::roblox_assets::Assets<'a>,
    decals: usize,
    /// Each instance's referent -> its entity, for properties that point at instances.
    refs: HashMap<String, EntityId>,
    placeholders: usize,
    scripts: usize,
    lights: usize,
    moved_up: usize,
    terrain: bool,
    camera: bool,
    spawn: Option<Vec3>,
    /// Images that scripts name ("rbxassetid://123" in their source): fetched too, since
    /// scripts make GUIs and decals at run time.
    script_images: BTreeSet<String>,
    scripts_have_emoji: bool,
    /// The Sky's six skybox images (Ft, Bk, Lf, Rt, Up, Dn), baked after the download.
    sky_faces: Option<Vec<String>>,
    progress: std::sync::Arc<Progress>,
    /// Instances in the place, and how many are done (for the progress bar).
    total: usize,
    done: usize,
}

/// Where an instance goes, worked out from its parent.
#[derive(Clone, Copy)]
struct Place {
    /// The entity it goes under.
    parent: Option<EntityId>,
    /// What Roblox measures its CFrame from: the parent part's CFrame (without its size), an
    /// attachment's world position, or the world for everything else.
    frame: Mat4,
    /// The nearest entity above that isn't stretched, to go under when `parent` can't hold it.
    anchor: Option<EntityId>,
}

impl<'a> Converter<'a> {
    fn new(dom: &'a WeakDom, project: &'a Path, scripts_dir: PathBuf) -> Self {
        Self {
            dom,
            project,
            scripts_dir,
            scene: Scene::default(),
            used_paths: HashSet::new(),
            not_yet: BTreeMap::new(),
            shown_meshes: Default::default(),
            unknown_materials: BTreeMap::new(),
            material_textures: HashSet::new(),
            errors: Vec::new(),
            assets: crate::roblox_assets::Assets::new(project),
            decals: 0,
            refs: HashMap::new(),
            placeholders: 0,
            scripts: 0,
            lights: 0,
            moved_up: 0,
            terrain: false,
            camera: false,
            spawn: None,
            script_images: BTreeSet::new(),
            scripts_have_emoji: false,
            sky_faces: None,
            progress: Default::default(),
            total: 1,
            done: 0,
        }
    }

    fn run(&mut self) -> Result<Scene, String> {
        let dom = self.dom;
        let services: Vec<&Instance> = dom.root().children().iter().filter_map(|r| dom.get_by_ref(*r)).collect();
        if !services.iter().any(|s| s.class == "Workspace") {
            return Err("There's no Workspace in this file: is it a model (.rbxm) rather than a place?".into());
        }
        if let Some(lighting) = services.iter().find(|s| s.class == "Lighting") {
            self.lighting(lighting);
        }
        for service in services {
            let class = service.class.as_str();
            if class != "Workspace" && (SKIPPED_SERVICES.contains(&class) || service.children().is_empty()) {
                continue;
            }
            let mut e = self.entity(service, None);
            self.extra_properties(service, &mut e);
            //storage and starter services aren't in the world, so they're hidden
            e.active = class == "Workspace";
            let id = self.scene.add(e);
            self.refs.insert(service.referent().to_string(), id);
            let place = Place { parent: Some(id), frame: Mat4::IDENTITY, anchor: Some(id) };
            self.children(service, place, &PathBuf::from(file_safe(&service.name)))?;
        }
        if !self.camera {
            self.default_camera();
        }
        self.progress.set(0.75, "Linking objects together");
        self.resolve_refs();
        self.gui_assets();
        self.sky();
        Ok(std::mem::take(&mut self.scene))
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = self.errors.clone();
        if self.scripts > 0 {
            notes.push(format!("{} scripts saved in {}; they run when you press Play", self.scripts, relative(self.project, &self.scripts_dir)));
        }
        if self.placeholders > 0 {
            notes.push(format!("{} MeshParts and unions are boxes (unions' shapes can't be downloaded; MeshParts need the API key)", self.placeholders));
        }
        if self.terrain {
            notes.push("Terrain isn't imported yet".into());
        }
        if self.moved_up > 0 {
            notes.push(format!("{} parts were moved up the hierarchy: in Wrath a stretched part can't hold a turned one", self.moved_up));
        }
        if self.lights > wrath_game_engine::MAX_LIGHTS {
            notes.push(format!("The place has {} lights; the engine shows at most {}", self.lights, wrath_game_engine::MAX_LIGHTS));
        }
        if self.assets.downloaded > 0 {
            notes.push(format!("Downloaded {} images from Roblox into Roblox/Assets", self.assets.downloaded));
        }
        if self.assets.meshes > 0 {
            notes.push(format!("Downloaded {} meshes from Roblox into Roblox/Meshes", self.assets.meshes));
        }
        if self.assets.sounds > 0 {
            notes.push(format!("Downloaded {} sounds from Roblox into Roblox/Sounds", self.assets.sounds));
        }
        if self.assets.need_key > 0 {
            notes.push(format!(
                "{} images (decals and textures) are on Roblox's servers: to download them, add a Roblox API key in \
                 Settings (Roblox section) and import again",
                self.assets.need_key,
            ));
        }
        if let Some(why) = &self.assets.refused {
            notes.push(format!("{why}. Then import again to get the place's images ({} weren't downloaded).", self.assets.skipped + 1));
        }
        for failed in self.assets.failed.iter().take(5) {
            notes.push(format!("Couldn't get image {failed}"));
        }
        if self.assets.failed.len() > 5 {
            notes.push(format!("...and {} more images", self.assets.failed.len() - 5));
        }
        for (material, count) in &self.unknown_materials {
            notes.push(format!("{count} parts use an unknown material ({material})"));
        }
        if !self.not_yet.is_empty() {
            let list: Vec<String> = self.not_yet.iter().map(|(class, n)| format!("{n} {class}")).collect();
            notes.push(format!("Not shown yet: {}", list.join(", ")));
        }
        notes
    }

    fn children(&mut self, instance: &Instance, place: Place, path: &Path) -> Result<(), String> {
        let dom = self.dom;
        for &child in instance.children() {
            if let Some(child) = dom.get_by_ref(child) {
                self.instance(child, place, path)?;
            }
        }
        Ok(())
    }

    /// A new entity for an instance, with its name and class.
    fn entity(&self, instance: &Instance, parent: Option<EntityId>) -> Entity {
        let tags = match instance.properties.get(&ustr("Tags")) {
            Some(Variant::Tags(tags)) => tags.iter().map(String::from).collect(),
            _ => Vec::new(),
        };
        Entity {
            name: instance.name.clone(),
            parent,
            roblox: Some(RobloxData { class: instance.class.to_string(), tags, ..Default::default() }),
            ..Default::default()
        }
    }

    /// Adds one instance and everything under it.
    fn instance(&mut self, instance: &Instance, place: Place, path: &Path) -> Result<(), String> {
        let class = instance.class.as_str();
        self.done += 1;
        if self.done % 64 == 0 {
            //converting is most of the work: 5% to 75% of the bar
            let f = self.done as f32 / self.total as f32;
            self.progress.set(0.05 + 0.7 * f, format!("Converting objects ({} of {})", self.done, self.total));
        }
        let mut e = self.entity(instance, place.parent);
        //its CFrame without size (what its children's CFrames are measured from), if it has one
        let mut frame = None;
        //where its mesh, camera or light sits in the world
        let mut world = None;

        if PART_CLASSES.contains(&class) {
            let cf = cframe(instance).unwrap_or(Mat4::IDENTITY);
            let scale = self.part(instance, &mut e);
            if class == "SpawnLocation" && self.spawn.is_none() {
                self.spawn = Some(cf.w_axis.truncate());
            }
            frame = Some(cf);
            world = Some(cf * Mat4::from_scale(scale));
        } else if class == "Attachment" || class == "Bone" {
            let cf = place.frame * cframe(instance).unwrap_or(Mat4::IDENTITY);
            frame = Some(cf);
            world = Some(cf);
        } else if class == "Camera" {
            if self.camera {
                return Ok(()); //only the first camera (Workspace.CurrentCamera, the Studio view)
            }
            self.camera = true;
            world = Some(cframe(instance).unwrap_or(Mat4::IDENTITY));
            e.name = "Main Camera".into();
            e.camera = Some(CameraComponent { fov: float(instance, "FieldOfView").unwrap_or(70.0), ..Default::default() });
        } else if let Some(light) = self.light(instance) {
            //spot and surface lights shine out of one face of their part (Front by default)
            let face = enum_value(instance, "Face").unwrap_or(5);
            world = Some(place.frame * Mat4::from_quat(face_rotation(face)));
            e.active = boolean(instance, "Enabled").unwrap_or(true);
            e.light = Some(light);
        } else if matches!(class, "Decal" | "Texture") {
            world = self.decal(instance, &mut e, place);
        } else if matches!(class, "Script" | "LocalScript" | "ModuleScript") {
            self.script(instance, &mut e, path)?;
        } else if class == "Terrain" {
            self.terrain |= terrain_has_voxels(instance);
        } else if class == "ParticleEmitter" {
            //drawn while the game runs, with its picture from the project
            let texture = content(instance, "Texture").or_else(|| content(instance, "TextureContent"));
            e.texture = texture.and_then(|t| self.assets.image(&t));
        } else if class == "Sound"
            && ["SoundId", "AudioContent", "SoundContent"].iter().find_map(|p| content(instance, p)).and_then(|c| self.assets.sound(&c)).is_some()
        {
            //played when scripts (or Playing) say, from the project's copy
        } else if NOT_YET.contains(&class) && !self.shown_meshes.contains(&instance.referent()) {
            *self.not_yet.entry(class.to_string()).or_default() += 1;
            if let Some(data) = e.roblox.as_mut() {
                data.asset = ["Texture", "TextureID", "MeshId", "SoundId", "ColorMap"].iter().find_map(|p| content(instance, p));
            }
        }

        self.extra_properties(instance, &mut e);
        let id = self.add(e, world, place);
        self.refs.insert(instance.referent().to_string(), id);
        let dom = self.dom;
        if !instance.children().is_empty() {
            let placed = self.scene.world_matrix(id);
            let next = Place {
                parent: Some(id),
                frame: frame.unwrap_or(place.frame),
                anchor: if is_rigid(placed) { Some(id) } else { place.anchor },
            };
            let mut child_path = path.to_path_buf();
            child_path.push(file_safe(&instance.name));
            for &child in instance.children() {
                if let Some(child) = dom.get_by_ref(child) {
                    self.instance(child, next, &child_path)?;
                }
            }
        }
        Ok(())
    }

    /// Keeps the properties and attributes scripts might read that Wrath has no field for.
    /// Parts get only their attributes: they have dozens of properties scripts rarely read.
    fn extra_properties(&self, instance: &Instance, e: &mut Entity) {
        let Some(data) = e.roblox.as_mut() else { return };
        let class = instance.class.as_str();
        let part = PART_CLASSES.contains(&class);
        for (name, value) in &instance.properties {
            let name = name.as_str();
            if name == "Attributes" {
                if let Variant::Attributes(attributes) = value {
                    for (key, value) in attributes.iter() {
                        if let Some(json) = variant_json(class, key, value) {
                            data.attributes.insert(key.clone(), json);
                        }
                    }
                }
                continue;
            }
            if part && !PART_PROPERTIES.contains(&name) || SKIPPED_PROPERTIES.contains(&name) || kept_in_entity(class, name) {
                continue;
            }
            if let Some(json) = variant_json(class, name, value) {
                //Roblox's newer Content properties stand in for the classic ones scripts use
                if let Some(classic) = CLASSIC_NAMES.iter().find(|(new, _)| *new == name).map(|(_, old)| *old) {
                    data.props.entry(classic.to_string()).or_insert_with(|| json.clone());
                }
                data.props.insert(name.to_string(), json);
            }
        }
    }

    /// Downloads the images GUIs show (and those scripts name) into the project, and copies the
    /// fonts GUIs use from Roblox Studio's install, so the game has them without Roblox.
    /// The Sky's images, downloaded and baked into one picture of the sky all round.
    fn sky(&mut self) {
        let Some(faces) = self.sky_faces.take() else { return };
        self.progress.set(0.94, "Making the sky");
        let paths: Vec<Option<String>> = faces.iter().map(|f| self.assets.image(f)).collect();
        let Some(paths) = paths.into_iter().collect::<Option<Vec<String>>>() else {
            *self.not_yet.entry("Sky".into()).or_default() += 1;
            return;
        };
        let full: Vec<PathBuf> = paths.iter().map(|p| self.project.join(p)).collect();
        let faces: [&Path; 6] = std::array::from_fn(|i| full[i].as_path());
        let out = "Roblox/Sky.hdr";
        match crate::roblox_sky::bake(&faces, &self.project.join(out)) {
            Ok(()) => {
                self.scene.settings.sky_image = Some(out.into());
                //a photographed sky is much brighter all round than the made-up one: halved,
                //shade looks as it does in Roblox
                self.scene.settings.environment_intensity *= 0.5;
            }
            Err(e) => self.errors.push(format!("The Sky's images couldn't be used: {e}")),
        }
    }

    fn gui_assets(&mut self) {
        let mut images = BTreeSet::new();
        let mut fonts = BTreeSet::new();
        for e in &self.scene.entities {
            let Some(r) = &e.roblox else { continue };
            if matches!(r.class.as_str(), "Decal" | "Texture") {
                continue; //done with their part
            }
            for (key, value) in &r.props {
                match (key.as_str(), value) {
                    ("Image" | "HoverImage" | "PressedImage", serde_json::Value::String(uri)) if !uri.is_empty() => {
                        images.insert(uri.clone());
                    }
                    ("FontFace", serde_json::Value::Object(o)) => {
                        if let Some(family) = o.get("f").and_then(|f| f.as_str()) {
                            fonts.insert((family.to_string(), o.get("w").and_then(|w| w.as_u64()).unwrap_or(400) as u16));
                        }
                    }
                    _ => {}
                }
            }
        }
        let script_images = std::mem::take(&mut self.script_images);
        let count = (images.len() + script_images.len()).max(1);
        for (i, uri) in images.iter().enumerate() {
            self.progress.set(0.75 + 0.18 * i as f32 / count as f32, format!("Getting GUI images ({} of {count})", i + 1));
            self.assets.image(uri);
        }
        for (i, uri) in script_images.iter().filter(|u| !images.contains(*u)).enumerate() {
            let n = images.len() + i;
            self.progress.set(0.75 + 0.18 * n as f32 / count as f32, format!("Getting what scripts use ({} of {count})", n + 1));
            self.assets.image_if_any(uri);
        }
        self.progress.set(0.93, "Copying fonts");
        //the usual ones too, for text scripts make
        for family in ["SourceSansPro", "FredokaOne", "GothamSSm", "Arimo"] {
            fonts.insert((format!("rbxasset://fonts/families/{family}.json"), 400));
        }
        for (family, weight) in fonts {
            crate::roblox_fonts::copy_into(self.project, &family, weight);
        }
        //emoji in GUI text, or in text scripts write
        let has_emoji = |t: &str| t.chars().any(crate::emoji::is_emoji);
        let in_gui = self.scene.entities.iter().any(|e| e.roblox.as_ref().is_some_and(|r| r.props.get("Text").and_then(|t| t.as_str()).is_some_and(has_emoji)));
        if in_gui || self.scripts_have_emoji {
            crate::roblox_fonts::copy_emoji_font(self.project);
        }
    }

    /// Properties that point at an instance (an ObjectValue's Value, a Model's PrimaryPart...)
    /// were stored with the instance's referent: now that everything's imported, its entity.
    fn resolve_refs(&mut self) {
        for e in &mut self.scene.entities {
            let Some(data) = e.roblox.as_mut() else { continue };
            for value in data.props.values_mut().chain(data.attributes.values_mut()) {
                if value.get("t").and_then(|t| t.as_str()) == Some("Ref") {
                    let target = value.get("r").and_then(|r| r.as_str()).and_then(|r| self.refs.get(r)).copied();
                    *value = match target {
                        Some(id) => serde_json::json!({ "t": "Ref", "v": id }),
                        None => serde_json::Value::Null,
                    };
                }
            }
            data.props.retain(|_, v| !v.is_null());
        }
    }

    /// A Decal or Texture: a picture on one face of its part, as a quad just off that face.
    /// Returns where the quad goes, or None when it isn't on a part.
    fn decal(&mut self, instance: &Instance, e: &mut Entity, place: Place) -> Option<Mat4> {
        let content = content(instance, "Texture").or_else(|| content(instance, "TextureContent"));
        if let Some(data) = e.roblox.as_mut() {
            data.asset = content.clone();
        }
        let part = self.dom.get_by_ref(instance.parent())?;
        if !PART_CLASSES.contains(&part.class.as_str()) {
            return None;
        }
        let size = vector3(part, "Size").unwrap_or(Vec3::new(4.0, 1.0, 2.0));
        //Enum.NormalId: which face, and which way is up on it
        let (normal, up) = match enum_value(instance, "Face").unwrap_or(5) {
            0 => (Vec3::X, Vec3::Y),
            1 => (Vec3::Y, Vec3::NEG_Z),
            2 => (Vec3::Z, Vec3::Y),
            3 => (Vec3::NEG_X, Vec3::Y),
            4 => (Vec3::NEG_Y, Vec3::Z),
            _ => (Vec3::NEG_Z, Vec3::Y),
        };
        let right = up.cross(normal);
        let along = |axis: Vec3| (axis * size).abs().max_element();
        let local = Mat4::from_cols(
            (right * along(right)).extend(0.0),
            (up * along(up)).extend(0.0),
            normal.extend(0.0),
            (normal * (along(normal) / 2.0 + 0.01)).extend(1.0),
        );

        self.decals += 1;
        e.shape = Shape::Primitive("quad".into());
        e.cast_shadows = false;
        e.material = Material { shading: Shading::Pbr, roughness: 0.8, ..Default::default() };
        if instance.class.as_str() == "Texture" {
            e.material.tile = float(instance, "StudsPerTileU").unwrap_or(2.0).max(0.05);
        }
        let transparency = float(instance, "Transparency").unwrap_or(0.0).clamp(0.0, 1.0);
        let rgb = color(instance, "Color3").unwrap_or(Vec3::ONE);
        let image = content.and_then(|c| self.assets.image(&c));
        //without its picture a decal would be a blank white sheet: hide it instead
        let alpha = if image.is_none() || transparency >= 0.95 { 0.0 } else { 1.0 - transparency };
        e.color = Vec4::new(rgb.x, rgb.y, rgb.z, alpha);
        e.texture = image;
        Some(place.frame * local)
    }

    /// Adds an entity whose mesh, light or camera should end up at `world` (None: just follow
    /// its parent). Under a stretched part a turned child would come out skewed, so then it
    /// goes under the anchor instead.
    fn add(&mut self, mut e: Entity, world: Option<Mat4>, place: Place) -> EntityId {
        if let Some(world) = world {
            let parent_world = place.parent.map_or(Mat4::IDENTITY, |p| self.scene.world_matrix(p));
            e.transform.set_from_matrix(parent_world.inverse() * world);
            if !close(parent_world * e.transform.matrix(), world) {
                let anchor_world = place.anchor.map_or(Mat4::IDENTITY, |a| self.scene.world_matrix(a));
                e.parent = place.anchor;
                e.transform.set_from_matrix(anchor_world.inverse() * world);
                self.moved_up += 1;
            }
        }
        self.scene.add(e)
    }

    /// Fills in a part's shape, colour and Roblox properties; returns the scale for its mesh.
    fn part(&mut self, instance: &Instance, e: &mut Entity) -> Vec3 {
        let class = instance.class.as_str();
        let size = vector3(instance, "Size").unwrap_or(Vec3::new(4.0, 1.0, 2.0));
        //Enum.PartType: Ball, Block, Cylinder, Wedge, CornerWedge
        let part_type = if class == "Part" { enum_value(instance, "Shape").unwrap_or(1) } else { 1 };
        let (shape, scale) = match (class, part_type) {
            ("WedgePart", _) | (_, 3) => ("wedge", size),
            ("CornerWedgePart", _) | (_, 4) => ("corner wedge", size),
            (_, 0) => ("sphere", Vec3::splat(size.min_element())),
            (_, 2) => {
                let across = size.y.min(size.z);
                ("cylinder", Vec3::new(size.x, across, across))
            }
            _ => ("cube", size),
        };
        e.shape = Shape::Primitive(shape.into());
        let mut scale = scale;
        let mut real_shape = false;
        let mut mesh_texture = None;
        if class == "MeshPart" {
            let mesh = content(instance, "MeshId").or_else(|| content(instance, "MeshContent"));
            if let Some((obj, _)) = mesh.and_then(|m| self.assets.mesh(&m)) {
                //the mesh is stretched to fill the part, as Roblox does
                e.shape = Shape::Model(obj);
                scale = size;
                real_shape = true;
                let texture = content(instance, "TextureID").or_else(|| content(instance, "TextureContent"));
                mesh_texture = texture.and_then(|t| self.assets.image(&t));
            }
        } else if let Some(special) = self.special_mesh(instance) {
            let mesh_scale = vector3(special, "Scale").unwrap_or(Vec3::ONE);
            //Enum.MeshType: FileMesh 5, Sphere 3, Cylinder 4, Brick 6
            match enum_value(special, "MeshType").unwrap_or(5) {
                5 => {
                    let file = content(special, "MeshId").or_else(|| content(special, "MeshContent"));
                    if let Some((obj, real)) = file.and_then(|m| self.assets.mesh(&m)) {
                        //a SpecialMesh keeps the mesh's own size, times its Scale
                        e.shape = Shape::Model(obj);
                        scale = real * mesh_scale;
                        real_shape = true;
                    }
                }
                3 => {
                    e.shape = Shape::Primitive("sphere".into());
                    scale = size * mesh_scale;
                    real_shape = true;
                }
                4 => {
                    e.shape = Shape::Primitive("cylinder".into());
                    scale = size * mesh_scale;
                    real_shape = true;
                }
                6 => {
                    scale = size * mesh_scale;
                    real_shape = true;
                }
                _ => {}
            }
            if real_shape {
                self.shown_meshes.insert(special.referent());
                let texture = content(special, "TextureId").or_else(|| content(special, "TextureContent"));
                mesh_texture = texture.and_then(|t| self.assets.image(&t));
            }
        }

        let material = match enum_value(instance, "Material") {
            None => "Plastic".to_string(),
            Some(v) => match material_name(v) {
                Some(m) => m.to_string(),
                None => {
                    let name = format!("Enum.Material value {v}");
                    *self.unknown_materials.entry(name.clone()).or_default() += 1;
                    name
                }
            },
        };
        if crate::roblox_materials::look(&material).is_some() && !self.material_textures.contains(&material) {
            if let Err(err) = crate::roblox_materials::write(self.project, &material) {
                self.errors.push(format!("Couldn't make the {material} texture: {err}"));
            }
            self.material_textures.insert(material.clone());
        }
        crate::roblox_materials::apply(e, &material, self.project);

        let transparency = float(instance, "Transparency").unwrap_or(0.0).clamp(0.0, 1.0);
        let rgb = color(instance, "Color").unwrap_or(Vec3::new(163.0, 162.0, 165.0) / 255.0);
        //see-through parts are blended; nearly invisible ones are simply hidden
        let alpha = if transparency >= 0.95 { 0.0 } else { 1.0 - transparency };
        e.color = Vec4::new(rgb.x, rgb.y, rgb.z, alpha);
        e.cast_shadows = transparency < 0.5 && boolean(instance, "CastShadow").unwrap_or(true);
        if let Some(texture) = mesh_texture {
            //a mesh's own picture shows over the part's colour, untouched by its material
            let texture = crate::roblox_assets::over_color(self.project, &texture, rgb).unwrap_or(texture);
            e.texture = Some(texture);
            e.material.normal_map = None;
            e.material.tile = Default::default();
            e.color = Vec4::new(1.0, 1.0, 1.0, alpha);
        }

        let placeholder = PLACEHOLDER_CLASSES.contains(&class) && !real_shape;
        if placeholder {
            self.placeholders += 1;
        }
        let data = e.roblox.get_or_insert_with(Default::default);
        data.size = Some(size);
        data.anchored = boolean(instance, "Anchored").unwrap_or(false);
        data.can_collide = boolean(instance, "CanCollide").unwrap_or(true);
        data.can_touch = boolean(instance, "CanTouch").unwrap_or(true);
        data.transparency = transparency;
        data.material = material;
        if placeholder {
            data.asset = content(instance, "MeshId").or_else(|| content(instance, "MeshContent")).or_else(|| content(instance, "AssetId"));
        }
        scale
    }

    /// A part's SpecialMesh child, which changes the shape it shows.
    fn special_mesh(&self, instance: &Instance) -> Option<&'a Instance> {
        let dom = self.dom;
        instance.children().iter().filter_map(|&c| dom.get_by_ref(c)).find(|c| c.class == "SpecialMesh")
    }

    fn light(&mut self, instance: &Instance) -> Option<Light> {
        let kind = match instance.class.as_str() {
            "PointLight" => LightKind::Point,
            "SpotLight" | "SurfaceLight" => LightKind::Spot,
            _ => return None,
        };
        self.lights += 1;
        let half = float(instance, "Angle").unwrap_or(90.0).clamp(1.0, 179.0) / 2.0;
        Some(Light {
            kind,
            color: color(instance, "Color").unwrap_or(Vec3::ONE),
            intensity: float(instance, "Brightness").unwrap_or(1.0),
            range: float(instance, "Range").unwrap_or(8.0),
            shadows: boolean(instance, "Shadows").unwrap_or(false),
            inner_angle: half * 0.8,
            outer_angle: half,
        })
    }

    /// Writes a script's source next to the scene, named the way Rojo names them.
    fn script(&mut self, instance: &Instance, e: &mut Entity, path: &Path) -> Result<(), String> {
        let source = match instance.properties.get(&ustr("Source")) {
            Some(Variant::String(s)) => s.clone(),
            Some(Variant::BinaryString(b)) => String::from_utf8_lossy(AsRef::<[u8]>::as_ref(b)).to_string(),
            _ => String::new(),
        };
        let suffix = match instance.class.as_str() {
            "LocalScript" => ".client.luau",
            "Script" if enum_value(instance, "RunContext") == Some(2) => ".client.luau",
            "Script" => ".server.luau",
            _ => ".luau",
        };
        let dir = self.scripts_dir.join(path);
        let base = file_safe(&instance.name);
        let mut file = dir.join(format!("{base}{suffix}"));
        let mut n = 2;
        while self.used_paths.contains(&file) {
            file = dir.join(format!("{base} {n}{suffix}"));
            n += 1;
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
        self.script_images.extend(asset_uris(&source));
        self.scripts_have_emoji |= source.chars().any(crate::emoji::is_emoji);
        std::fs::write(&file, source).map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
        self.used_paths.insert(file.clone());
        self.scripts += 1;
        let disabled = boolean(instance, "Disabled").unwrap_or(false) || boolean(instance, "Enabled") == Some(false);
        let data = e.roblox.get_or_insert_with(Default::default);
        data.source = Some(relative(self.project, &file));
        data.disabled = disabled;
        Ok(())
    }

    /// Lighting's time of day, brightness, ambient, fog and post effects become the scene's sun
    /// and Lighting settings.
    fn lighting(&mut self, lighting: &Instance) {
        let s = &mut self.scene.settings;
        s.sky = true;
        s.shadows = boolean(lighting, "GlobalShadows").unwrap_or(true);
        let ambient = color(lighting, "Ambient").unwrap_or(Vec3::ZERO);
        let outdoor = color(lighting, "OutdoorAmbient").unwrap_or(Vec3::splat(0.5));
        s.ambient = ambient.max(outdoor) * 0.6;
        let fog_end = float(lighting, "FogEnd").unwrap_or(100_000.0);
        if fog_end < 5_000.0 {
            let fog_start = float(lighting, "FogStart").unwrap_or(0.0).clamp(0.0, fog_end);
            s.fog_start = fog_start;
            s.fog_density = 3.0 / (fog_end - fog_start).max(1.0);
            s.fog_color = Some(color(lighting, "FogColor").unwrap_or(Vec3::splat(0.75)));
        }
        s.exposure = 2f32.powf(float(lighting, "ExposureCompensation").unwrap_or(0.0).clamp(-3.0, 3.0));
        let diffuse = float(lighting, "EnvironmentDiffuseScale").unwrap_or(0.0);
        let specular = float(lighting, "EnvironmentSpecularScale").unwrap_or(0.0);
        s.environment_intensity = (0.4 + diffuse.max(specular) * 0.6).clamp(0.0, 1.5);
        //Roblox's 0-1 softness (0.2 by default) as shadow-map texels of blur
        s.shadow_softness = 0.5 + float(lighting, "ShadowSoftness").unwrap_or(0.2).clamp(0.0, 1.0) * 4.0;

        let clock = float(lighting, "ClockTime")
            .or_else(|| match lighting.properties.get(&ustr("TimeOfDay")) {
                Some(Variant::String(t)) => parse_time(t),
                _ => None,
            })
            .unwrap_or(14.0);
        let latitude = float(lighting, "GeographicLatitude").unwrap_or(41.73);
        s.sun_from_time = true;
        s.time_of_day = clock.rem_euclid(24.0);
        s.latitude = latitude;

        //the sun light itself; while "Time of day" is on, the clock aims it
        let (direction, height) = crate::scene::sun_at(clock, latitude);
        let direction = if height < 0.05 { -direction } else { direction };
        let intensity = (float(lighting, "Brightness").unwrap_or(2.0) * 1.2).clamp(0.3, 5.0);
        let rotation = Quat::from_rotation_arc(Vec3::NEG_Z, direction);
        let mut sun = Entity {
            name: "Sun".into(),
            light: Some(Light { kind: LightKind::Directional, intensity, shadows: true, ..Default::default() }),
            ..Default::default()
        };
        sun.transform.set_from_matrix(Mat4::from_quat(rotation));
        self.scene.add(sun);

        //post effects and Atmosphere live inside Lighting
        let dom = self.dom;
        for child in lighting.children().iter().filter_map(|r| dom.get_by_ref(*r)) {
            if boolean(child, "Enabled") == Some(false) {
                continue;
            }
            let s = &mut self.scene.settings;
            match child.class.as_str() {
                "BloomEffect" => {
                    s.bloom = true;
                    s.bloom_intensity = (float(child, "Intensity").unwrap_or(1.0) * 0.5).clamp(0.0, 2.0);
                    s.bloom_threshold = (float(child, "Threshold").unwrap_or(2.0) * 0.5).clamp(0.2, 4.0);
                    s.bloom_size = ((float(child, "Size").unwrap_or(24.0) / 4.0).round() as u32 / 2 * 2).clamp(2, 16);
                }
                "ColorCorrectionEffect" => {
                    s.brightness = float(child, "Brightness").unwrap_or(0.0).clamp(-0.5, 0.5);
                    s.contrast = (1.0 + float(child, "Contrast").unwrap_or(0.0)).clamp(0.0, 2.0);
                    s.saturation = (1.0 + float(child, "Saturation").unwrap_or(0.0)).clamp(0.0, 2.0);
                    s.tint = color(child, "TintColor").unwrap_or(Vec3::ONE);
                }
                "Atmosphere" => {
                    //Roblox's haze: thicker with Density, coloured, glowing round the sun with Glare
                    let density = float(child, "Density").unwrap_or(0.395).clamp(0.0, 1.0);
                    let haze = float(child, "Haze").unwrap_or(0.0).clamp(0.0, 10.0);
                    s.fog_density = s.fog_density.max(density * (0.0012 + haze * 0.0004));
                    s.fog_color = Some(color(child, "Color").unwrap_or(Vec3::new(0.78, 0.67, 0.67)));
                    s.fog_start = s.fog_start.min(float(child, "Offset").unwrap_or(0.0).max(0.0) * 100.0);
                    s.fog_sun_scatter = (0.2 + float(child, "Glare").unwrap_or(0.0).clamp(0.0, 10.0) * 0.15).min(2.0);
                    s.fog_height_falloff = 0.002;
                }
                "Sky" => {
                    //newer places name them SkyboxFrontContent and so on
                    let faces: Vec<String> = crate::roblox_sky::FACES.iter().zip(crate::roblox_sky::FACES_NOW)
                        .filter_map(|(old, now)| content(child, now).filter(|c| !c.is_empty()).or_else(|| content(child, old)))
                        .filter(|c| !c.is_empty())
                        .collect();
                    if faces.len() == 6 {
                        self.sky_faces = Some(faces);
                    } else {
                        *self.not_yet.entry("Sky".into()).or_default() += 1;
                    }
                }
                "SunRaysEffect" => {
                    s.sun_rays = (float(child, "Intensity").unwrap_or(0.25) * 1.5).clamp(0.0, 2.0);
                    s.sun_rays_spread = float(child, "Spread").unwrap_or(1.0).clamp(0.0, 1.0);
                }
                "DepthOfFieldEffect" => {
                    s.depth_of_field = true;
                    s.focus_distance = float(child, "FocusDistance").unwrap_or(0.05).max(0.0);
                    s.in_focus_radius = float(child, "InFocusRadius").unwrap_or(10.0).max(0.0);
                    s.far_blur = float(child, "FarIntensity").unwrap_or(0.75).clamp(0.0, 1.0);
                    s.near_blur = float(child, "NearIntensity").unwrap_or(0.75).clamp(0.0, 1.0);
                }
                "BlurEffect" | "Clouds" => {
                    *self.not_yet.entry(child.class.to_string()).or_default() += 1;
                }
                _ => {}
            }
        }
    }

    /// No camera in the file: look at the spawn point (or the middle of the world) from above.
    fn default_camera(&mut self) {
        let target = self.spawn.unwrap_or(Vec3::ZERO);
        let eye = target + Vec3::new(0.0, 12.0, 24.0);
        let mut camera = Entity { name: "Main Camera".into(), camera: Some(CameraComponent { fov: 70.0, ..Default::default() }), ..Default::default() };
        let forward = (target - eye).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let rotation = Mat3::from_cols(right, up, -forward);
        camera.transform.set_from_matrix(Mat4::from_rotation_translation(Quat::from_mat3(&rotation), eye));
        self.scene.add(camera);
    }
}

fn get<'i>(instance: &'i Instance, name: &str) -> Option<&'i Variant> {
    instance.properties.get(&ustr(name))
}

fn cframe(instance: &Instance) -> Option<Mat4> {
    match get(instance, "CFrame")? {
        Variant::CFrame(cf) => {
            let o = &cf.orientation;
            //Roblox stores the rotation by rows
            let rows = Mat3::from_cols(vec3(o.x), vec3(o.y), vec3(o.z));
            let rotation = rows.transpose();
            let mut m = Mat4::from_mat3(rotation);
            m.w_axis = vec3(cf.position).extend(1.0);
            Some(m)
        }
        _ => None,
    }
}

fn vec3(v: rbx_dom_weak::types::Vector3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn vector3(instance: &Instance, name: &str) -> Option<Vec3> {
    match get(instance, name)? {
        Variant::Vector3(v) => Some(vec3(*v)),
        _ => None,
    }
}

fn float(instance: &Instance, name: &str) -> Option<f32> {
    match get(instance, name)? {
        Variant::Float32(f) => Some(*f),
        Variant::Float64(f) => Some(*f as f32),
        Variant::Int32(i) => Some(*i as f32),
        _ => None,
    }
}

fn boolean(instance: &Instance, name: &str) -> Option<bool> {
    match get(instance, name)? {
        Variant::Bool(b) => Some(*b),
        _ => None,
    }
}

fn enum_value(instance: &Instance, name: &str) -> Option<u32> {
    match get(instance, name)? {
        Variant::Enum(e) => Some(e.to_u32()),
        _ => None,
    }
}

/// A colour, 0 to 1 (Roblox colours are sRGB, like Wrath's).
fn color(instance: &Instance, name: &str) -> Option<Vec3> {
    match get(instance, name)? {
        Variant::Color3(c) => Some(Vec3::new(c.r, c.g, c.b)),
        Variant::Color3uint8(c) => Some(Vec3::new(c.r as f32, c.g as f32, c.b as f32) / 255.0),
        Variant::BrickColor(b) => {
            let c = b.to_color3uint8();
            Some(Vec3::new(c.r as f32, c.g as f32, c.b as f32) / 255.0)
        }
        _ => None,
    }
}

/// Roblox's newer Content properties and the classic names scripts still use for them.
const CLASSIC_NAMES: [(&str, &str); 10] = [
    ("AnimationContent", "AnimationId"),
    ("MeshContent", "MeshId"),
    ("TextureContent", "Texture"),
    ("ImageContent", "Image"),
    ("HoverImageContent", "HoverImage"),
    ("PressedImageContent", "PressedImage"),
    ("ColorMapContent", "ColorMap"),
    ("NormalMapContent", "NormalMap"),
    ("SoundContent", "SoundId"),
    ("AudioContent", "SoundId"),
];

/// The few part properties (besides those Wrath has fields for) kept for the inspector and scripts.
const PART_PROPERTIES: [&str; 6] = ["Reflectance", "CanQuery", "Massless", "Locked", "CollisionGroup", "RootPriority"];

/// Properties scripts can't read, or that every entity already has.
const SKIPPED_PROPERTIES: [&str; 12] = [
    "Name", "Parent", "Archivable", "Tags", "AttributesSerialize", "Source", "LinkedSource", "ScriptGuid", "UniqueId",
    "HistoryId", "SourceAssetId", "Capabilities",
];

/// Properties of a class that Wrath keeps in the entity itself (a light's Color is the light's).
fn kept_in_entity(class: &str, name: &str) -> bool {
    match class {
        "PointLight" | "SpotLight" | "SurfaceLight" => matches!(name, "Color" | "Brightness" | "Range" | "Enabled" | "Face"),
        "Attachment" | "Bone" | "Camera" => name == "CFrame",
        "Script" | "LocalScript" | "ModuleScript" => matches!(name, "Disabled" | "Enabled" | "DefinesCapabilities"),
        "Decal" | "Texture" => matches!(name, "Color3" | "Transparency" | "Face"),
        _ => false,
    }
}

/// A property's value as JSON for `RobloxData::props`: plain values as they are, the rest as
/// {"t": type, "v": numbers}. None for types scripts don't get yet.
fn variant_json(class: &str, name: &str, value: &Variant) -> Option<serde_json::Value> {
    use serde_json::json;
    Some(match value {
        Variant::String(s) if s.len() <= 100_000 => json!(s),
        Variant::Bool(b) => json!(b),
        Variant::Float32(f) => json!(f),
        Variant::Float64(f) => json!(f),
        Variant::Int32(i) => json!(i),
        Variant::Int64(i) => json!(i),
        Variant::ContentId(c) => json!(c.as_str()),
        Variant::Content(c) => match c.value() {
            ContentType::Uri(uri) => json!(uri),
            _ => return None,
        },
        Variant::Vector3(v) => json!({ "t": "Vector3", "v": [v.x, v.y, v.z] }),
        Variant::Vector2(v) => json!({ "t": "Vector2", "v": [v.x, v.y] }),
        Variant::Color3(c) => json!({ "t": "Color3", "v": [c.r, c.g, c.b] }),
        Variant::Color3uint8(c) => json!({ "t": "Color3", "v": [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0] }),
        Variant::BrickColor(b) => {
            let c = b.to_color3uint8();
            json!({ "t": "BrickColor", "v": [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0] })
        }
        Variant::CFrame(cf) => {
            let (p, m) = (cf.position, cf.orientation);
            json!({ "t": "CFrame", "v": [p.x, p.y, p.z, m.x.x, m.x.y, m.x.z, m.y.x, m.y.y, m.y.z, m.z.x, m.z.y, m.z.z] })
        }
        Variant::UDim(u) => json!({ "t": "UDim", "v": [u.scale, u.offset] }),
        Variant::UDim2(u) => json!({ "t": "UDim2", "v": [u.x.scale, u.x.offset, u.y.scale, u.y.offset] }),
        Variant::NumberRange(r) => json!({ "t": "NumberRange", "v": [r.min, r.max] }),
        Variant::Enum(e) => {
            let (enum_name, item) = enum_item(class, name, e.to_u32())?;
            json!({ "t": "Enum", "e": enum_name, "v": item })
        }
        Variant::Ref(r) if r.is_some() => json!({ "t": "Ref", "r": r.to_string() }),
        Variant::Font(f) => json!({
            "t": "Font",
            "f": f.family,
            "w": f.weight.as_u16(),
            "s": if matches!(f.style, rbx_dom_weak::types::FontStyle::Italic) { "Italic" } else { "Normal" },
        }),
        //flattened: time, r, g, b for each keypoint
        Variant::ColorSequence(c) => json!({
            "t": "ColorSequence",
            "v": c.keypoints.iter().flat_map(|k| [k.time, k.color.r, k.color.g, k.color.b]).collect::<Vec<f32>>(),
        }),
        //time, value, envelope for each keypoint
        Variant::NumberSequence(n) => json!({
            "t": "NumberSequence",
            "v": n.keypoints.iter().flat_map(|k| [k.time, k.value, k.envelope]).collect::<Vec<f32>>(),
        }),
        Variant::Rect(r) => json!({ "t": "Rect", "v": [r.min.x, r.min.y, r.max.x, r.max.y] }),
        _ => return None,
    })
}

/// An enum property's type and item names (Material, "Plastic"), from Roblox's API description.
fn enum_item(class: &str, property: &str, value: u32) -> Option<(&'static str, &'static str)> {
    let database = rbx_reflection_database::get().ok()?;
    let mut class = database.classes.get(class)?;
    loop {
        if let Some(descriptor) = class.properties.get(property) {
            let rbx_reflection::DataType::Enum(enum_name) = descriptor.data_type else { return None };
            let descriptor = database.enums.get(enum_name)?;
            let item = descriptor.items.iter().find(|(_, v)| **v == value).map(|(k, _)| *k)?;
            return Some((descriptor.name, item));
        }
        class = database.classes.get(class.superclass?)?;
    }
}

/// The "rbxassetid://123" (and "rbxasset://textures/...") references in a script's source.
fn asset_uris(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (prefix, digits) in [("rbxassetid://", true), ("rbxasset://", false)] {
        let mut rest = source;
        while let Some(at) = rest.find(prefix) {
            let tail = &rest[at + prefix.len()..];
            let len = tail.find(|c: char| if digits { !c.is_ascii_digit() } else { matches!(c, '"' | '\'' | ']' | ' ' | '\n' | ')') }).unwrap_or(tail.len());
            if len > 0 && (digits || tail[..len].ends_with(".png") || tail[..len].ends_with(".jpg")) {
                out.push(format!("{prefix}{}", &tail[..len]));
            }
            rest = &tail[len..];
        }
    }
    //bare numbers kept to build ids from later ("rbxassetid://" .. Config.Music.id): `id = 123...`
    let bytes = source.as_bytes();
    let mut at = 0;
    while let Some(found) = source[at..].find(|c: char| c == '=' || c == ':') {
        let sign = at + found;
        at = sign + 1;
        let before = source[..sign].trim_end();
        let name: String = before.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
        if !name.to_ascii_lowercase().ends_with("id") {
            continue;
        }
        let after = source[at..].trim_start();
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        let next = after[digits.len()..].chars().next();
        if digits.len() >= 6 && !matches!(next, Some('.' | 'x' | 'e')) && bytes.get(sign + 1) != Some(&b'=') {
            out.push(format!("rbxassetid://{digits}"));
        }
    }
    out
}

/// An asset reference ("rbxassetid://123"), if it's set.
fn content(instance: &Instance, name: &str) -> Option<String> {
    let s = match get(instance, name)? {
        Variant::ContentId(c) => c.as_str().to_string(),
        Variant::Content(c) => match c.value() {
            ContentType::Uri(uri) => uri.clone(),
            _ => return None,
        },
        Variant::String(s) => s.clone(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// The turn that points -Z (a light's forward) out of a part's face (Enum.NormalId).
fn face_rotation(face: u32) -> Quat {
    let (x, y) = match face {
        0 => (0.0, -90.0), // Right: +X
        1 => (90.0, 0.0),  // Top: +Y
        2 => (0.0, 180.0), // Back: +Z
        3 => (0.0, 90.0),  // Left: -X
        4 => (-90.0, 0.0), // Bottom: -Y
        _ => (0.0, 0.0),   // Front: -Z
    };
    Quat::from_euler(EulerRot::XYZ, f32::to_radians(x), f32::to_radians(y), 0.0)
}

/// Empty terrain still has a small grid; a few bytes more means there's land.
fn terrain_has_voxels(terrain: &Instance) -> bool {
    match get(terrain, "SmoothGrid") {
        Some(Variant::BinaryString(b)) => AsRef::<[u8]>::as_ref(b).len() > 16,
        _ => false,
    }
}

/// "14:30:00" -> 14.5
fn parse_time(text: &str) -> Option<f32> {
    let mut parts = text.split(':').map(|p| p.trim().parse::<f32>());
    let h = parts.next()?.ok()?;
    let m = parts.next().and_then(Result::ok).unwrap_or(0.0);
    let s = parts.next().and_then(Result::ok).unwrap_or(0.0);
    Some(h + m / 60.0 + s / 3600.0)
}

/// A name that's safe as a file or folder name everywhere.
pub fn file_safe(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .take(100)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() { "_".into() } else { cleaned }
}

fn close(a: Mat4, b: Mat4) -> bool {
    let size = b.to_cols_array().iter().fold(1.0f32, |m, v| m.max(v.abs()));
    a.to_cols_array().iter().zip(b.to_cols_array()).all(|(x, y)| (x - y).abs() <= 1e-3 * size)
}

/// No stretch: children placed under it keep their shape.
fn is_rigid(m: Mat4) -> bool {
    let (scale, _, _) = m.to_scale_rotation_translation();
    (scale - Vec3::ONE).abs().max_element() < 1e-3
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::{CFrame, Color3uint8, Enum, Matrix3, Vector3};
    use rbx_dom_weak::InstanceBuilder;

    fn part(name: &str, position: Vec3, size: Vec3) -> InstanceBuilder {
        InstanceBuilder::new("Part")
            .with_name(name)
            .with_property("CFrame", CFrame::new(Vector3::new(position.x, position.y, position.z), Matrix3::identity()))
            .with_property("Size", Vector3::new(size.x, size.y, size.z))
            .with_property("Color", Color3uint8::new(255, 0, 0))
            .with_property("Anchored", true)
    }

    /// A small place written with rbx_binary, the way Studio would save it.
    fn place() -> Vec<u8> {
        let turned = CFrame::new(Vector3::new(0.0, 5.0, 0.0), Matrix3::from_angles_ish(0.0, 45.0));
        let workspace = InstanceBuilder::new("Workspace")
            .with_name("Workspace")
            .with_child(part("Baseplate", Vec3::new(0.0, -0.5, 0.0), Vec3::new(64.0, 1.0, 64.0)))
            .with_child(
                InstanceBuilder::new("Model").with_name("House").with_child(
                    part("Wall", Vec3::new(10.0, 3.0, 0.0), Vec3::new(1.0, 6.0, 8.0))
                        .with_child(part("Turned", Vec3::ZERO, Vec3::ONE).with_property("CFrame", turned))
                        .with_child(InstanceBuilder::new("PointLight").with_name("Lamp")),
                ),
            )
            .with_child(part("Ball", Vec3::new(0.0, 2.0, 0.0), Vec3::splat(3.0)).with_property("Shape", Enum::from_u32(0)))
            .with_child(InstanceBuilder::new("WedgePart").with_name("Ramp"));
        let script = InstanceBuilder::new("Script").with_name("Main").with_property("Source", "print('hi')");
        let storage = InstanceBuilder::new("ServerScriptService").with_name("ServerScriptService").with_child(script);
        let lighting = InstanceBuilder::new("Lighting").with_name("Lighting").with_property("ClockTime", 14.0f32);
        let dom = WeakDom::new(InstanceBuilder::new("DataModel").with_children([workspace, storage, lighting]));
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &dom, dom.root().children()).unwrap();
        bytes
    }

    trait AnglesIsh {
        fn from_angles_ish(x: f32, y: f32) -> Matrix3;
    }
    impl AnglesIsh for Matrix3 {
        fn from_angles_ish(x: f32, y: f32) -> Matrix3 {
            let m = Mat3::from_euler(EulerRot::XYZ, x.to_radians(), y.to_radians(), 0.0).transpose();
            let v = |c: Vec3| Vector3::new(c.x, c.y, c.z);
            Matrix3::new(v(m.x_axis), v(m.y_axis), v(m.z_axis))
        }
    }

    #[test]
    fn imports_a_place() {
        let dir = std::env::temp_dir().join(format!("wrath-rbx-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Test Place.rbxl");
        std::fs::write(&file, place()).unwrap();

        let imported = import(&file, &dir).unwrap();
        assert_eq!(imported.scene, "Roblox/Test Place/Test Place.wscene");
        let scene = crate::editor::load_scene(&dir.join(&imported.scene)).unwrap();
        let find = |name: &str| scene.entities.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("no {name}"));

        let wall = find("Wall");
        assert_eq!(wall.shape, Shape::Primitive("cube".into()));
        assert!((wall.color.x - 1.0).abs() < 1e-3);
        assert!(wall.roblox.as_ref().unwrap().anchored);
        let world = scene.world_matrix(wall.id);
        assert!(close(world, Mat4::from_scale_rotation_translation(Vec3::new(1.0, 6.0, 8.0), Quat::IDENTITY, Vec3::new(10.0, 3.0, 0.0))));

        //a turned part under a stretched one can't stay under it, but must land in the same place
        let turned = find("Turned");
        assert_eq!(turned.parent, Some(find("House").id));
        let want = Mat4::from_rotation_translation(Quat::from_rotation_y(45f32.to_radians()), Vec3::new(0.0, 5.0, 0.0));
        assert!(close(scene.world_matrix(turned.id), want));

        //the lamp sits on the wall, not stretched with it in a way that moves it
        let lamp = find("Lamp");
        assert!(lamp.light.is_some());
        assert!(scene.world_matrix(lamp.id).w_axis.truncate().distance(Vec3::new(10.0, 3.0, 0.0)) < 1e-3);

        assert_eq!(find("Ball").shape, Shape::Primitive("sphere".into()));
        assert_eq!(find("Ramp").shape, Shape::Primitive("wedge".into()));
        assert!(!find("ServerScriptService").active);
        let main = find("Main").roblox.clone().unwrap();
        let source = main.source.unwrap();
        assert_eq!(source, "Roblox/Test Place/Scripts/ServerScriptService/Main.server.luau");
        assert_eq!(std::fs::read_to_string(dir.join(source)).unwrap(), "print('hi')");
        assert!(scene.entities.iter().any(|e| e.camera.is_some()));
        assert!(scene.entities.iter().any(|e| e.light.as_ref().is_some_and(|l| l.kind == LightKind::Directional)));

        //importing again makes a new folder rather than writing over the first
        assert_eq!(import(&file, &dir).unwrap().scene, "Roblox/Test Place 2/Test Place 2.wscene");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
