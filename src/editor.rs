//! The editor: what it remembers between frames, and one frame of it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use glam::{Vec2, Vec3, Vec4};
use wrath_game_engine::{self as w, Engine, FontId, Key, MouseButton, Rect};

use crate::scene::{Entity, EntityId, Mode, Scene};
use crate::scripting::{self, Input, Language, Level, Log, Scripts, World};
use crate::sync::{self, Sync};
use crate::ui::{theme, Ui, UiState};
use crate::viewport::{self, EditorCamera, GizmoDrag, Tool};

pub const TOOLBAR: f32 = 40.0;
pub const LEFT: f32 = 240.0;
pub const RIGHT: f32 = 330.0;
pub const BOTTOM: f32 = 200.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BottomTab {
    Project,
    Console,
}

pub struct Play {
    pub world: World,
    pub scripts: Scripts,
    pub paused: bool,
    pub step: bool,
}

pub struct Editor {
    pub project: PathBuf,
    pub scene_path: PathBuf,
    pub scene: Scene,
    pub saved: Scene,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    last: Scene,
    pub selected: Option<EntityId>,
    pub tool: Tool,
    pub sync: Sync,
    pub ui: UiState,
    pub font: FontId,
    pub camera: EditorCamera,
    camera_2d: EditorCamera,
    pub gizmo: Option<GizmoDrag>,
    pub console: Vec<Log>,
    pub tab: BottomTab,
    pub play: Option<Play>,
    pub compiling: Option<(Receiver<Result<PathBuf, String>>, Vec<String>)>,
    pub files: Vec<String>,
    files_checked: f32,
    pub bounds: HashMap<String, (Vec3, Vec3)>,
    grid_3d: Option<w::ObjectId>,
    grid_2d: Option<w::ObjectId>,
    pub hierarchy_drag: Option<(EntityId, Vec2, bool)>,
    pub selected_file: Option<String>,
    pub status: Option<(String, f32)>,
    fps: (f32, u32, f32),
    pub player: bool,
    clicked_on_viewport: bool,
}

impl Editor {
    pub fn new(engine: &mut Engine, project: PathBuf, player: bool) -> Result<Self, String> {
        let font = crate::ui::load_font(engine)?;
        ensure_project(&project)?;
        let scene_path = project.join("scenes").join("main.wscene");
        let scene = load_scene(&scene_path).unwrap_or_else(|e| {
            eprintln!("{e}");
            Scene::new_3d()
        });
        let grid_3d = (!player).then(|| viewport::make_grid(engine, false).ok()).flatten();
        let grid_2d = (!player).then(|| viewport::make_grid(engine, true).ok()).flatten();
        let mut editor = Self {
            project,
            scene_path,
            saved: scene.clone(),
            last: scene.clone(),
            scene,
            undo: Vec::new(),
            redo: Vec::new(),
            selected: None,
            tool: Tool::Move,
            sync: Sync::default(),
            ui: UiState::default(),
            font,
            camera: EditorCamera::default(),
            camera_2d: EditorCamera::default(),
            gizmo: None,
            console: Vec::new(),
            tab: BottomTab::Project,
            play: None,
            compiling: None,
            files: Vec::new(),
            files_checked: -10.0,
            bounds: HashMap::new(),
            grid_3d,
            grid_2d,
            hierarchy_drag: None,
            selected_file: None,
            status: None,
            fps: (0.0, 0, 0.0),
            player,
            clicked_on_viewport: false,
        };
        editor.camera_2d.pivot = Vec3::ZERO;
        editor.log(Level::Info, format!("Opened {}", editor.project.display()));
        Ok(editor)
    }

    pub fn log(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        if level == Level::Error {
            self.tab = BottomTab::Console;
        }
        if self.player {
            eprintln!("{text}");
        }
        self.console.push(Log { level, text });
        if self.console.len() > 2000 {
            self.console.drain(..500);
        }
    }

    pub fn flash(&mut self, engine: &Engine, text: impl Into<String>) {
        self.status = Some((text.into(), engine.time() + 3.0));
    }

    pub fn mode(&self) -> Mode {
        self.scene.settings.mode
    }

    pub fn cam(&mut self) -> &mut EditorCamera {
        match self.scene.settings.mode {
            Mode::ThreeD => &mut self.camera,
            Mode::TwoD => &mut self.camera_2d,
        }
    }

    pub fn dirty(&self) -> bool {
        self.scene != self.saved
    }

    // ---- one frame ----

    pub fn frame(&mut self, engine: &mut Engine, dt: f32) {
        self.count_fps(dt);
        if self.player {
            self.play_frame(engine, dt);
            if let Some(play) = &self.play {
                let scene = play.world.scene.clone();
                self.sync.apply(engine, &self.project, &scene);
                self.flush_sync_errors();
            }
            return;
        }
        if engine.time() - self.files_checked > 2.0 {
            self.refresh_files();
            self.files_checked = engine.time();
        }
        self.poll_compile(engine);

        let window = engine.window_size();
        let full = Rect::new(0.0, 0.0, window.x, window.y);
        let (toolbar, rest) = full.cut_top(TOOLBAR);
        let viewport_rect = if self.play.is_some() {
            rest
        } else {
            let (left, rest) = rest.cut_left(LEFT);
            let (middle, _right) = rest.cut_left((rest.w - RIGHT).max(0.0));
            let (view, _bottom) = middle.cut_top((middle.h - BOTTOM).max(0.0));
            let _ = left;
            view
        };

        //move the scene's camera before drawing the overlay, which projects with it
        if self.play.is_some() {
            self.play_frame(engine, dt);
        } else {
            let mode = self.mode();
            let mouse = engine.mouse_position();
            let hovering = viewport_rect.contains(mouse);
            if engine.mouse_pressed(MouseButton::Right) || engine.mouse_pressed(MouseButton::Middle) || engine.mouse_pressed(MouseButton::Left) {
                self.clicked_on_viewport = hovering && !self.ui.typing();
            }
            let any_held = engine.mouse_held(MouseButton::Right) || engine.mouse_held(MouseButton::Middle) || engine.mouse_held(MouseButton::Left);
            if !any_held && !hovering {
                self.clicked_on_viewport = false;
            }
            let drive = self.clicked_on_viewport || hovering;
            if drive && self.ui.popup.is_none() {
                self.cam().control(engine, mode, hovering, dt);
            }
            let cam = match mode {
                Mode::ThreeD => &self.camera,
                Mode::TwoD => &self.camera_2d,
            };
            cam.apply(engine, mode);
        }

        //make the engine show the right scene
        let shown = match &self.play {
            Some(play) => play.world.scene.clone(),
            None => self.scene.clone(),
        };
        self.sync.apply(engine, &self.project, &shown);
        self.flush_sync_errors();
        self.show_grid(engine);
        if let Some(play) = &self.play {
            match play.world.scene.entities.iter().find(|e| e.camera.is_some() && play.world.scene.active_in_hierarchy(e.id)) {
                Some(camera) => sync::apply_camera(engine, &play.world.scene, camera),
                None => self.camera.apply(engine, play.world.scene.settings.mode),
            }
        }

        let font = self.font;
        let mut ui_state = std::mem::take(&mut self.ui);
        {
            let mut ui = Ui::new(engine, &mut ui_state, font);
            if self.play.is_none() {
                self.viewport_ui(&mut ui, viewport_rect);
                crate::panels::left(self, &mut ui, Rect::new(0.0, TOOLBAR, LEFT, window.y - TOOLBAR));
                crate::panels::right(self, &mut ui, Rect::new(window.x - RIGHT, TOOLBAR, RIGHT, window.y - TOOLBAR));
                crate::panels::bottom(self, &mut ui, Rect::new(LEFT, window.y - BOTTOM, window.x - LEFT - RIGHT, BOTTOM));
            } else {
                crate::panels::play_overlay(self, &mut ui, viewport_rect);
            }
            crate::panels::toolbar(self, &mut ui, toolbar);
            self.shortcuts(&mut ui);
            ui.finish();
        }
        self.ui = ui_state;

        self.track_undo();
        if self.selected.is_some_and(|id| self.scene.get(id).is_none()) {
            self.selected = None;
        }
        let title = format!(
            "Wrath Editor - {} - {}{}",
            self.project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            self.scene_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            if self.dirty() { " *" } else { "" }
        );
        engine.set_window_title(&title);
    }

    fn count_fps(&mut self, dt: f32) {
        self.fps.1 += 1;
        self.fps.2 += dt;
        if self.fps.2 >= 0.5 {
            self.fps.0 = self.fps.1 as f32 / self.fps.2;
            self.fps = (self.fps.0, 0, 0.0);
        }
    }

    pub fn fps(&self) -> f32 {
        self.fps.0
    }

    fn flush_sync_errors(&mut self) {
        for e in std::mem::take(&mut self.sync.errors) {
            self.log(Level::Error, e);
        }
    }

    fn show_grid(&mut self, engine: &mut Engine) {
        let editing = self.play.is_none();
        let mode = self.mode();
        if let Some(g) = self.grid_3d {
            engine.object(g).visible = editing && mode == Mode::ThreeD;
        }
        if let Some(g) = self.grid_2d {
            engine.object(g).visible = editing && mode == Mode::TwoD;
        }
    }

    fn viewport_ui(&mut self, ui: &mut Ui, viewport_rect: Rect) {
        viewport::draw_icons(ui, &self.scene, self.selected);
        if let Some(id) = self.selected {
            viewport::draw_selection(ui, &self.scene, &self.project, &mut self.bounds, id);
        }
        let on_gizmo = match self.selected {
            Some(id) => viewport::gizmo(ui, &mut self.scene, id, self.tool, &mut self.gizmo, viewport_rect),
            None => false,
        };
        let alt = ui.e.key_held(Key::LEFT_ALT) || ui.e.key_held(Key::RIGHT_ALT);
        if !on_gizmo && !alt && ui.pressed(viewport_rect) && self.ui_free(ui) {
            self.selected = viewport::pick(ui.e, &self.scene, &self.project, &mut self.bounds, ui.mouse, self.selected);
        }
        //drag a file from the project panel into the view
        let help = match self.mode() {
            Mode::ThreeD => "Right-drag: look + WASD/QE fly   Middle-drag: pan   Wheel: zoom   F: frame selected",
            Mode::TwoD => "Right/middle-drag: pan   Wheel: zoom   F: frame selected",
        };
        let at = Vec2::new(viewport_rect.x + 8.0, viewport_rect.y + viewport_rect.h - 20.0);
        let width = ui.e.ui_text_width(ui.font, crate::ui::TEXT_SIZE, help);
        ui.e.ui_rect(Rect::new(at.x - 4.0, at.y - 3.0, width + 8.0, 20.0), Vec4::new(0.0, 0.0, 0.0, 0.45));
        ui.text(at, theme::TEXT.with_w(0.85), help);
    }

    fn ui_free(&self, ui: &Ui) -> bool {
        !ui.mouse_over_ui() && ui.s.popup.is_none()
    }

    fn shortcuts(&mut self, ui: &mut Ui) {
        if ui.s.typing() {
            return;
        }
        let m = ui.modifier();
        let e = &*ui.e;
        let (s, z, y, d, p, f) = (e.key_pressed(Key::S), e.key_pressed(Key::Z), e.key_pressed(Key::Y), e.key_pressed(Key::D), e.key_pressed(Key::P), e.key_pressed(Key::F));
        let delete = e.key_pressed(Key::DELETE) || e.key_pressed(Key::BACKSPACE);
        let flying = e.mouse_held(MouseButton::Right);
        if m && p {
            self.toggle_play(ui.e);
            return;
        }
        if self.play.is_some() {
            return;
        }
        if m && s {
            self.save(ui.e);
        } else if m && z && ui.shift() || m && y {
            self.redo();
        } else if m && z {
            self.undo();
        } else if m && d {
            self.duplicate_selected();
        } else if !m && !flying {
            let e = &*ui.e;
            if e.key_pressed(Key::Q) {
                self.tool = Tool::View;
            } else if e.key_pressed(Key::W) {
                self.tool = Tool::Move;
            } else if e.key_pressed(Key::E) {
                self.tool = Tool::Rotate;
            } else if e.key_pressed(Key::R) {
                self.tool = Tool::Scale;
            } else if f {
                self.frame_selected();
            } else if delete {
                self.delete_selected();
            } else if e.key_pressed(Key::ESCAPE) && ui.s.popup.is_none() {
                self.selected = None;
            }
        }
    }

    // ---- editing ----

    /// Every change to the scene becomes one undo step once the mouse/keyboard is let go,
    /// so a whole drag or a typed value undoes in one go.
    fn track_undo(&mut self) {
        if self.play.is_some() || self.ui.busy() || self.gizmo.is_some() || self.hierarchy_drag.is_some() {
            return;
        }
        if self.scene != self.last {
            self.undo.push(std::mem::replace(&mut self.last, self.scene.clone()));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.scene, previous));
            self.last = self.scene.clone();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.scene, next));
            self.last = self.scene.clone();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Adds an entity in front of the camera (or at the centre of the 2D view) and selects it.
    pub fn add_entity(&mut self, mut entity: Entity) -> EntityId {
        let mode = self.mode();
        let cam = self.cam();
        let at = match mode {
            Mode::ThreeD => {
                let p = cam.pivot;
                Vec3::new(p.x.round(), p.y.max(0.0).round(), p.z.round())
            }
            Mode::TwoD => Vec3::new(cam.pivot.x.round(), cam.pivot.y.round(), 0.0),
        };
        if entity.light.is_none() || entity.light.as_ref().is_some_and(|l| l.kind != crate::scene::LightKind::Directional) {
            entity.transform.position += at;
        }
        if mode == Mode::TwoD && entity.shape != crate::scene::Shape::None {
            entity.material.shading = crate::scene::Shading::Unlit;
        }
        let id = self.scene.add(entity);
        self.selected = Some(id);
        id
    }

    pub fn duplicate_selected(&mut self) {
        if let Some(id) = self.selected {
            if let Some(copy) = self.scene.duplicate(id) {
                if let Some(e) = self.scene.get_mut(copy) {
                    let name = e.name.trim_end_matches(" (copy)").to_string();
                    e.name = name;
                }
                self.selected = Some(copy);
            }
        }
    }

    pub fn delete_selected(&mut self) {
        if let Some(id) = self.selected.take() {
            self.scene.remove(id);
        }
    }

    pub fn frame_selected(&mut self) {
        let Some(id) = self.selected else { return };
        let world = self.scene.world_matrix(id);
        let (scale, _, position) = world.to_scale_rotation_translation();
        let radius = scale.abs().max_element().max(0.5);
        self.cam().frame(position, radius);
    }

    // ---- files ----

    pub fn save(&mut self, engine: &Engine) {
        match save_scene(&self.scene_path, &self.scene) {
            Ok(()) => {
                self.saved = self.scene.clone();
                let name = self.relative(&self.scene_path);
                self.flash(engine, format!("Saved {name}"));
            }
            Err(e) => self.log(Level::Error, e),
        }
    }

    pub fn open_scene(&mut self, path: PathBuf) {
        match load_scene(&path) {
            Ok(scene) => {
                self.scene = scene;
                self.saved = self.scene.clone();
                self.last = self.scene.clone();
                self.undo.clear();
                self.redo.clear();
                self.selected = None;
                self.scene_path = path;
            }
            Err(e) => self.log(Level::Error, e),
        }
    }

    /// A new scene file next to the others, made from a starting scene.
    pub fn new_scene(&mut self, engine: &Engine, two_d: bool) {
        let dir = self.project.join("scenes");
        let mut n = 1;
        let path = loop {
            let p = dir.join(format!("scene{n}.wscene"));
            if !p.exists() {
                break p;
            }
            n += 1;
        };
        let scene = if two_d { Scene::new_2d() } else { Scene::new_3d() };
        match save_scene(&path, &scene) {
            Ok(()) => {
                self.open_scene(path);
                self.refresh_files();
                let name = self.relative(&self.scene_path);
                self.flash(engine, format!("Made {name}"));
            }
            Err(e) => self.log(Level::Error, e),
        }
    }

    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.project).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    pub fn refresh_files(&mut self) {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>, depth: usize) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "build" || name == "target" {
                    continue;
                }
                let path = entry.path();
                if path.is_dir() {
                    if depth < 6 {
                        walk(&path, root, out, depth + 1);
                    }
                } else if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.project, &self.project, &mut files, 0);
        self.files = files;
    }

    pub fn files_with(&self, extensions: &[&str]) -> Vec<String> {
        self.files.iter()
            .filter(|f| extensions.iter().any(|ext| f.to_lowercase().ends_with(&format!(".{ext}"))))
            .cloned()
            .collect()
    }

    /// Writes a starter script and returns its project path.
    pub fn new_script(&mut self, language: Language, name: &str) -> Option<String> {
        let dir = self.project.join("scripts");
        let _ = std::fs::create_dir_all(&dir);
        let base: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_lowercase();
        let base = if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) { format!("script_{base}") } else { base };
        let mut n = 0;
        let path = loop {
            let file = if n == 0 { format!("{base}.{}", language.extension()) } else { format!("{base}{n}.{}", language.extension()) };
            let p = dir.join(file);
            if !p.exists() {
                break p;
            }
            n += 1;
        };
        match std::fs::write(&path, language.template()) {
            Ok(()) => {
                self.refresh_files();
                let rel = self.relative(&path);
                self.log(Level::Info, format!("Made {rel}"));
                Some(rel)
            }
            Err(e) => {
                self.log(Level::Error, format!("Couldn't write {}: {e}", path.display()));
                None
            }
        }
    }

    pub fn open_file(&mut self, rel: &str) {
        let path = self.project.join(rel);
        if rel.ends_with(".wscene") {
            if self.dirty() {
                self.log(Level::Warning, "The scene you left had unsaved changes (they're gone now; Cmd/Ctrl+Z won't bring them back)");
            }
            self.open_scene(path);
            return;
        }
        if let Err(e) = open_with_system(&path) {
            self.log(Level::Error, e);
        }
    }

    // ---- play mode ----

    pub fn toggle_play(&mut self, engine: &Engine) {
        if self.play.is_some() || self.compiling.is_some() {
            self.stop_play();
        } else {
            let _ = engine;
            self.start_play();
        }
    }

    pub fn start_play(&mut self) {
        self.ui.popup = None;
        let rust: Vec<String> = {
            let mut v: Vec<String> = self.scene.entities.iter()
                .filter_map(|e| e.script.clone())
                .filter(|s| Language::of(s) == Some(Language::Rust))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        if rust.is_empty() {
            self.begin(None);
        } else if self.player {
            //a built game ships its scripts already compiled
            let prebuilt = self.project.join(".wrath").join("prebuilt").join(library_name());
            match scripting::rust::RustScripts::open(&prebuilt, &rust) {
                Ok(r) => self.begin(Some(r)),
                Err(e) => {
                    self.log(Level::Error, e);
                    self.begin(None);
                }
            }
        } else {
            self.log(Level::Info, "Compiling Rust scripts...");
            self.compiling = Some((scripting::rust::build(&self.project, rust.clone()), rust));
        }
    }

    fn poll_compile(&mut self, engine: &Engine) {
        let Some((receiver, scripts)) = &self.compiling else { return };
        let Ok(result) = receiver.try_recv() else { return };
        let scripts = scripts.clone();
        self.compiling = None;
        match result.and_then(|path| scripting::rust::RustScripts::open(&path, &scripts)) {
            Ok(rust) => {
                self.log(Level::Info, "Rust scripts compiled");
                self.begin(Some(rust));
            }
            Err(e) => {
                self.log(Level::Error, e);
                self.flash(engine, "Rust scripts didn't compile; see the console");
            }
        }
    }

    fn begin(&mut self, rust: Option<scripting::rust::RustScripts>) {
        let world = World {
            scene: self.scene.clone(),
            input: Input::empty(),
            time: 0.0,
            logs: Vec::new(),
            project: self.project.clone(),
        };
        self.gizmo = None;
        self.play = Some(Play { world, scripts: Scripts::new(rust), paused: false, step: false });
        if !self.player {
            self.log(Level::Info, "Playing");
        }
    }

    pub fn stop_play(&mut self) {
        self.compiling = None;
        if self.play.take().is_some() {
            self.log(Level::Info, "Stopped");
        }
    }

    fn play_frame(&mut self, engine: &mut Engine, dt: f32) {
        let Some(play) = &mut self.play else { return };
        if !play.paused || play.step {
            play.step = false;
            play.world.input = Input::read(engine);
            play.world.time += dt;
            play.scripts.update(&mut play.world, dt.min(0.1));
        }
        let logs = std::mem::take(&mut play.world.logs);
        for l in logs {
            self.log(l.level, l.text);
        }
        if self.player {
            let world = &self.play.as_ref().unwrap().world;
            match world.scene.entities.iter().find(|e| e.camera.is_some() && world.scene.active_in_hierarchy(e.id)) {
                Some(camera) => sync::apply_camera(engine, &world.scene, camera),
                None => self.camera.apply(engine, world.scene.settings.mode),
            }
        }
    }

    // ---- building a standalone game ----

    pub fn build_game(&mut self, engine: &Engine) {
        if let Err(e) = self.build_now() {
            self.log(Level::Error, format!("Build failed: {e}"));
            self.flash(engine, "Build failed; see the console");
        } else {
            self.flash(engine, "Built the game into the build folder");
        }
    }

    fn build_now(&mut self) -> Result<(), String> {
        let _ = save_scene(&self.scene_path, &self.scene).map(|()| self.saved = self.scene.clone());
        let name = self.project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("Game".into());
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let build = self.project.join("build");
        let (bin_dir, data_dir) = if cfg!(target_os = "macos") {
            let app = build.join(format!("{name}.app"));
            let _ = std::fs::remove_dir_all(&app);
            (app.join("Contents").join("MacOS"), app.join("Contents").join("Resources").join("project"))
        } else {
            let dir = build.join(&name);
            let _ = std::fs::remove_dir_all(&dir);
            (dir.clone(), dir.join("project"))
        };
        std::fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
        let exe_name = if cfg!(windows) { format!("{name}.exe") } else { name.clone() };
        std::fs::copy(&exe, bin_dir.join(&exe_name)).map_err(|e| format!("Couldn't copy the player: {e}"))?;
        copy_dir(&self.project, &data_dir, &["build", ".wrath", "target"])?;
        //the scene this build starts with
        let start = self.relative(&self.scene_path);
        std::fs::write(data_dir.join("game.json"), format!("{{\"scene\": {start:?}}}")).map_err(|e| e.to_string())?;

        //Rust scripts: compile now and ship the library
        let rust: Vec<String> = {
            let mut v: Vec<String> = self.scene.entities.iter().filter_map(|e| e.script.clone()).filter(|s| Language::of(s) == Some(Language::Rust)).collect();
            v.sort();
            v.dedup();
            v
        };
        if !rust.is_empty() {
            self.log(Level::Info, "Compiling Rust scripts for the build...");
            let built = scripting::rust::build(&self.project, rust).recv().map_err(|e| e.to_string())??;
            let prebuilt = data_dir.join(".wrath").join("prebuilt");
            std::fs::create_dir_all(&prebuilt).map_err(|e| e.to_string())?;
            std::fs::copy(built, prebuilt.join(library_name())).map_err(|e| e.to_string())?;
        }
        if cfg!(target_os = "macos") {
            let contents = bin_dir.parent().unwrap();
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n<key>CFBundleExecutable</key><string>{name}</string>\n<key>CFBundleIdentifier</key><string>com.wrath.{id}</string>\n<key>CFBundleName</key><string>{name}</string>\n<key>CFBundlePackageType</key><string>APPL</string>\n<key>CFBundleVersion</key><string>1.0</string>\n<key>NSHighResolutionCapable</key><true/>\n</dict>\n</plist>\n",
                id = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
            );
            std::fs::write(contents.join("Info.plist"), plist).map_err(|e| e.to_string())?;
        }
        let uses_python = self.scene.entities.iter().any(|e| e.script.as_deref().and_then(Language::of) == Some(Language::Python));
        self.log(Level::Info, format!("Built {}", self.relative(&self.project.join("build"))));
        if uses_python {
            self.log(Level::Warning, "This game uses Python scripts, so it needs Python installed on the computer that runs it");
        }
        Ok(())
    }
}

pub fn library_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "wrath_scripts.dll"
    } else if cfg!(target_os = "macos") {
        "libwrath_scripts.dylib"
    } else {
        "libwrath_scripts.so"
    }
}

fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skip.contains(&name.as_str()) || name == ".DS_Store" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(&name), skip)?;
        } else {
            std::fs::copy(&path, to.join(&name)).map_err(|e| format!("Couldn't copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

pub fn open_with_system(path: &Path) -> Result<(), String> {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(path).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path).spawn()
    };
    result.map(drop).map_err(|e| format!("Couldn't open {}: {e}", path.display()))
}

pub fn load_scene(path: &Path) -> Result<Scene, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    let mut scene: Scene = serde_json::from_str(&text).map_err(|e| format!("{} isn't a scene file: {e}", path.display()))?;
    //repair: parents that don't exist, ids that clash
    let ids: Vec<EntityId> = scene.entities.iter().map(|e| e.id).collect();
    for e in &mut scene.entities {
        if e.parent.is_some_and(|p| !ids.contains(&p) || p == e.id) {
            e.parent = None;
        }
    }
    scene.next_id = scene.next_id.max(ids.iter().copied().max().unwrap_or(0));
    Ok(scene)
}

pub fn save_scene(path: &Path, scene: &Scene) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(scene).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("Couldn't save {}: {e}", path.display()))
}

/// Makes a new project folder with a starter scene and one script of each kind.
fn ensure_project(project: &Path) -> Result<(), String> {
    let scene = project.join("scenes").join("main.wscene");
    if scene.exists() {
        return Ok(());
    }
    for dir in ["scenes", "scripts", "assets"] {
        std::fs::create_dir_all(project.join(dir)).map_err(|e| format!("Couldn't make {}: {e}", project.join(dir).display()))?;
    }
    let mut demo = Scene::new_3d();
    if let Some(cube) = demo.entities.iter_mut().find(|e| e.name == "Cube") {
        cube.script = Some("scripts/spin.luau".into());
    }
    std::fs::write(project.join("scripts").join("spin.luau"), include_str!("scripting/templates/spin.luau")).map_err(|e| e.to_string())?;
    save_scene(&scene, &demo)?;
    let mut platformer = Scene::new_2d();
    if let Some(player) = platformer.entities.iter_mut().find(|e| e.name == "Player") {
        player.script = Some("scripts/platformer.luau".into());
    }
    std::fs::write(project.join("scripts").join("platformer.luau"), include_str!("scripting/templates/platformer.luau")).map_err(|e| e.to_string())?;
    save_scene(&project.join("scenes").join("platformer_2d.wscene"), &platformer)?;
    std::fs::write(project.join("README.txt"), include_str!("scripting/templates/project_readme.txt")).map_err(|e| e.to_string())?;
    Ok(())
}
