//! The editor: what it remembers between frames, and one frame of it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use glam::{Vec2, Vec3, Vec4};
use wrath_game_engine::{self as w, Engine, FontId, Key, MouseButton, Rect};

use crate::hub::Hub;
use crate::project::{self, ProjectSettings};
use crate::scene::{Entity, EntityId, Mode, Scene};
use crate::scripting::{self, Input, Language, Level, Log, Scripts, World};
use crate::sync::{self, Sync};
use crate::ui::{theme, Ui, UiState};
use crate::viewport::{self, EditorCamera, GizmoDrag, Tool};

pub const TOOLBAR: f32 = 40.0;
/// Space between panels.
pub const GAP: f32 = 4.0;
/// Height of the Scene / Game tabs over the view.
pub const TABS: f32 = 28.0;

/// Panel sizes, which can be dragged; kept in ~/.wrath/layout.json.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Layout {
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self { left: 260.0, right: 340.0, bottom: 250.0 }
    }
}

impl Layout {
    fn file() -> PathBuf {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
        home.join(".wrath").join("layout.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(dir) = Self::file().parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::file(), text);
        }
    }

    /// Where everything goes in a window this size.
    pub fn regions(&self, window: Vec2) -> Regions {
        let w = window.x;
        let h = window.y;
        let right = self.right.clamp(220.0, (w * 0.45).max(220.0));
        let bottom = self.bottom.clamp(120.0, ((h - TOOLBAR) * 0.7).max(120.0));
        let left = self.left.clamp(160.0, ((w - right) * 0.45).max(160.0));
        let top = TOOLBAR + GAP;
        let toolbar = Rect::new(0.0, 0.0, w, TOOLBAR);
        let inspector = Rect::new(w - right, top, right - GAP, h - top - GAP);
        let project = Rect::new(GAP, h - bottom, w - right - 2.0 * GAP, bottom - GAP);
        let hierarchy = Rect::new(GAP, top, left - 2.0 * GAP, project.y - GAP - top);
        let center = Rect::new(left, top, w - right - left - GAP, project.y - GAP - top);
        let (tabs, view) = center.cut_top(TABS);
        Regions { toolbar, hierarchy, inspector, project, tabs, view }
    }
}

pub struct Regions {
    pub toolbar: Rect,
    pub hierarchy: Rect,
    pub inspector: Rect,
    pub project: Rect,
    pub tabs: Rect,
    pub view: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewTab {
    /// The editor's own camera, with the grid and gizmos.
    Scene,
    /// What the scene's camera sees: the game as players will.
    Game,
}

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
    /// Imported Roblox places get a player character.
    pub character: Option<crate::character::Character>,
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
    pub hierarchy_drag: Option<(EntityId, Vec2, bool)>,
    pub status: Option<(String, f32)>,
    fps: (f32, u32, f32),
    pub player: bool,
    clicked_on_viewport: bool,
    /// The editor hid the mouse for a right/middle-drag in the scene view.
    mouse_look: bool,
    /// The 3D/2D view was clicked last, so the keyboard moves the camera.
    pub viewport_focused: bool,
    pub settings: ProjectSettings,
    /// The start screen, while no project is open.
    pub hub: Option<Hub>,
    /// Asking whether to save before leaving the project.
    pub confirm_close: bool,
    /// The Settings window is showing.
    pub settings_open: bool,
    /// See `dirty`.
    dirty: bool,
    /// Frames left to look for an edit to make an undo step of (see `track_undo`).
    undo_check: u8,
    /// The user's Roblox Open Cloud API key (kept in ~/.wrath, not in the project), and what its
    /// field in Settings shows.
    pub roblox_key: Option<String>,
    pub roblox_key_field: String,
    /// The Lighting row at the top of the Hierarchy is selected (when no object is).
    pub lighting_selected: bool,
    pub export: crate::export::ExportWindow,
    pub layout: Layout,
    /// Which panel edge is being dragged: 1 hierarchy, 2 inspector, 3 project.
    splitter: u8,
    pub view_tab: ViewTab,
    /// Every folder in the project (relative paths), for the Project panel.
    pub folders: Vec<String>,
    pub browser: crate::browser::Browser,
    /// The Hierarchy row under the mouse this frame, for dropping files on.
    pub hierarchy_hover: Option<EntityId>,
    /// The mouse is over the Project panel, so Delete means files there.
    pub browser_hovered: bool,
    /// Hierarchy rows whose children are hidden.
    pub collapsed: std::collections::HashSet<EntityId>,
    /// File → Import Roblox Place is waiting for the system's file window.
    pub importing: Option<Receiver<Option<PathBuf>>>,
    /// The game's character has the mouse hidden for turning the camera.
    game_mouse_locked: bool,
    /// Fonts and images for Roblox GUIs, kept between plays.
    gui: crate::gui::Gui,
}

impl Editor {
    /// Opens `project`, or shows the start screen when there's none.
    pub fn new(engine: &mut Engine, project: Option<PathBuf>, player: bool) -> Result<Self, String> {
        let font = crate::ui::load_font(engine)?;
        let scene = Scene::default();
        let mut editor = Self {
            project: PathBuf::new(),
            scene_path: PathBuf::new(),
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
            importing: None,
            game_mouse_locked: false,
            gui: Default::default(),
            files: Vec::new(),
            files_checked: -10.0,
            bounds: HashMap::new(),
            hierarchy_drag: None,
            status: None,
            fps: (0.0, 0, 0.0),
            player,
            clicked_on_viewport: false,
            mouse_look: false,
            viewport_focused: false,
            settings: ProjectSettings::default(),
            hub: None,
            confirm_close: false,
            settings_open: false,
            dirty: false,
            undo_check: 0,
            #[cfg(feature = "roblox-import")]
            roblox_key: crate::roblox_assets::api_key(),
            #[cfg(not(feature = "roblox-import"))]
            roblox_key: None,
            roblox_key_field: String::new(),
            lighting_selected: false,
            export: Default::default(),
            layout: Layout::load(),
            splitter: 0,
            view_tab: ViewTab::Scene,
            folders: Vec::new(),
            browser: Default::default(),
            hierarchy_hover: None,
            browser_hovered: false,
            collapsed: Default::default(),
        };
        match project {
            Some(path) => {
                if let Err(e) = editor.open_project(path) {
                    if player {
                        return Err(e);
                    }
                    let mut hub = Hub::new();
                    hub.error = Some(e);
                    editor.hub = Some(hub);
                }
            }
            None => editor.hub = Some(Hub::new()),
        }
        Ok(editor)
    }

    /// Opens a project folder. An empty or missing folder becomes a new 3D project.
    pub fn open_project(&mut self, path: PathBuf) -> Result<(), String> {
        let path = std::path::absolute(&path).unwrap_or(path);
        if !project::is_project(&path) {
            let empty = !path.exists() || std::fs::read_dir(&path).map(|mut d| d.next().is_none()).unwrap_or(false);
            if !empty {
                return Err(format!("{} isn't a Wrath project", path.display()));
            }
            project::fill(&path, &project::folder_name(&path), Mode::ThreeD)?;
        }
        self.stop_play();
        self.settings = ProjectSettings::load(&path);
        if !path.join(project::SETTINGS_FILE).exists() {
            let _ = self.settings.save(&path);
        }
        self.project = path;
        let start = self.project.join(&self.settings.start_scene);
        let start = if start.exists() { start } else { self.project.join("scenes").join("main.wscene") };
        self.scene_path = PathBuf::new();
        self.open_scene(start);
        self.camera = EditorCamera::default();
        self.camera_2d = EditorCamera::default();
        self.camera_2d.pivot = Vec3::ZERO;
        self.console.clear();
        self.refresh_files();
        if !self.player {
            self.write_editor_support();
        }
        self.hub = None;
        if !self.player {
            project::remember(&self.project);
            self.log(Level::Info, format!("Opened {}", self.project.display()));
        }
        Ok(())
    }

    /// Back to the start screen, asking about unsaved changes first.
    pub fn close_project(&mut self) {
        if self.has_unsaved_changes() && !self.confirm_close {
            self.confirm_close = true;
            return;
        }
        self.confirm_close = false;
        self.stop_play();
        self.compiling = None;
        self.scene = Scene::default();
        self.saved = self.scene.clone();
        self.last = self.scene.clone();
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.selected = None;
        self.hub = Some(Hub::new());
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.project) {
            self.log(Level::Error, e);
        }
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

    /// Whether the scene has unsaved changes, as of the last edit: for showing. Comparing the
    /// whole scene is slow in big ones, so it's only redone when something might have changed.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Whether the scene has unsaved changes, checked properly: before throwing a scene away.
    pub fn has_unsaved_changes(&self) -> bool {
        self.scene != self.saved
    }

    // ---- one frame ----

    pub fn frame(&mut self, engine: &mut Engine, dt: f32) {
        self.count_fps(dt);
        if self.player {
            self.play_frame(engine, dt, Some(Rect::new(0.0, 0.0, 0.0, 0.0)));
            if let Some(play) = &self.play {
                let scene = play.world.scene.clone();
                self.sync.apply(engine, &self.project, &scene);
                self.flush_sync_errors();
                let window = engine.window_size();
                self.draw_gui(engine, Rect::new(0.0, 0.0, window.x, window.y));
            }
            return;
        }
        if self.hub.is_some() {
            self.hub_frame(engine);
            return;
        }
        if engine.time() - self.files_checked > 2.0 {
            self.refresh_files();
            self.files_checked = engine.time();
        }
        self.poll_compile(engine);
        self.poll_import(engine);

        let window = engine.window_size();
        let full = Rect::new(0.0, 0.0, window.x, window.y);
        self.drag_splitters(engine);
        let regions = self.layout.regions(window);
        let view = regions.view;
        engine.set_view_rect(Some(view));
        let modal = self.settings_open || self.export.open || self.confirm_close || self.browser.deleting.is_some();

        let mouse = engine.mouse_position();
        let hovering = view.contains(mouse) && !modal && self.splitter == 0;
        if engine.mouse_pressed(MouseButton::Right) || engine.mouse_pressed(MouseButton::Middle) || engine.mouse_pressed(MouseButton::Left) {
            self.clicked_on_viewport = hovering && !self.ui.typing();
            self.viewport_focused = hovering && self.ui.popup.is_none();
        }
        if self.play.is_some() {
            //Escape gives the mouse back (first person keeps it hidden); click the game to carry on
            if self.view_tab == ViewTab::Game && self.game_mouse_locked && engine.key_pressed(Key::ESCAPE) {
                self.viewport_focused = false;
            }
            //the game only gets the keyboard and mouse while its view is the one being used
            let input = self.view_tab == ViewTab::Game && self.viewport_focused && !modal;
            self.play_frame(engine, dt, input.then_some(view));
        } else if self.game_mouse_locked {
            engine.set_mouse_locked(false);
            self.game_mouse_locked = false;
        }

        //move the camera before drawing the overlay, which projects with it
        let mode = self.mode();
        if self.view_tab == ViewTab::Scene {
            let modifier = [Key::LEFT_GUI, Key::RIGHT_GUI, Key::LEFT_CTRL, Key::RIGHT_CTRL].iter().any(|&k| engine.key_held(k));
            let keys = self.viewport_focused && !self.ui.typing() && !modifier && !modal;
            let any_held = engine.mouse_held(MouseButton::Right) || engine.mouse_held(MouseButton::Middle) || engine.mouse_held(MouseButton::Left);
            if !any_held && !hovering {
                self.clicked_on_viewport = false;
            }
            let drive = self.clicked_on_viewport || hovering || keys;
            let driving = drive && self.ui.popup.is_none() && !modal;
            if driving {
                self.cam().control(engine, mode, hovering, keys, dt);
            }
            //looking or panning with the mouse hides it and keeps it where it was
            let looking = driving && self.clicked_on_viewport && (engine.mouse_held(MouseButton::Right) || engine.mouse_held(MouseButton::Middle));
            if looking != self.mouse_look {
                engine.set_mouse_locked(looking);
                self.mouse_look = looking;
            }
        } else if self.mouse_look {
            engine.set_mouse_locked(false);
            self.mouse_look = false;
        }

        //make the engine show the right scene, from the right camera
        let shown = match &self.play {
            Some(play) => &play.world.scene,
            None => &self.scene,
        };
        self.sync.apply(engine, &self.project, shown);
        let game_camera = shown.entities.iter().find(|e| e.camera.is_some() && shown.active_in_hierarchy(e.id));
        match (self.view_tab, game_camera) {
            (ViewTab::Game, Some(camera)) => sync::apply_camera(engine, shown, camera),
            _ => {
                let cam = match mode {
                    Mode::ThreeD => &self.camera,
                    Mode::TwoD => &self.camera_2d,
                };
                cam.apply(engine, mode);
            }
        }
        let no_camera = self.view_tab == ViewTab::Game && game_camera.is_none();
        if self.view_tab == ViewTab::Game {
            self.draw_gui(engine, view);
        }
        self.flush_sync_errors();
        self.show_grid(engine);

        //while playing, the panels show and change the running game, like Unity; it's thrown
        //away on Stop
        let editing_scene = match &mut self.play {
            Some(play) => Some(std::mem::replace(&mut self.scene, std::mem::take(&mut play.world.scene))),
            None => None,
        };

        let font = self.font;
        let mut ui_state = std::mem::take(&mut self.ui);
        {
            let mut ui = Ui::new(engine, &mut ui_state, font);
            //the editor's background shows between the panels; the view is left clear
            for r in [
                Rect::new(0.0, 0.0, window.x, view.y),
                Rect::new(0.0, view.y + view.h, window.x, window.y - view.y - view.h),
                Rect::new(0.0, view.y, view.x, view.h),
                Rect::new(view.x + view.w, view.y, window.x - view.x - view.w, view.h),
            ] {
                ui.rect(r, theme::BG);
            }
            crate::panels::view_tabs(self, &mut ui, regions.tabs, no_camera);
            if self.view_tab == ViewTab::Scene && !modal {
                self.viewport_ui(&mut ui, view);
            }
            crate::panels::left(self, &mut ui, regions.hierarchy);
            crate::panels::right(self, &mut ui, regions.inspector);
            crate::panels::bottom(self, &mut ui, regions.project);
            self.draw_splitters(&mut ui, &regions);
            crate::panels::toolbar(self, &mut ui, regions.toolbar);
            if self.confirm_close {
                crate::panels::confirm_close(self, &mut ui, full);
            } else if self.browser.deleting.is_some() {
                crate::browser::confirm_delete(self, &mut ui, full);
            } else if self.settings_open {
                crate::panels::settings_window(self, &mut ui, full);
            } else if self.export.open {
                crate::export::window(self, &mut ui, full);
            } else {
                self.shortcuts(&mut ui);
            }
            ui.finish();
        }
        self.ui = ui_state;

        if editing_scene.is_none() {
            self.drop_file(engine, &regions);
        } else if !engine.mouse_held(MouseButton::Left) {
            self.browser.drag = None;
        }
        if let Some(scene) = editing_scene {
            let world = std::mem::replace(&mut self.scene, scene);
            if let Some(play) = &mut self.play {
                play.world.scene = world;
            }
        }
        let current = match &self.play {
            Some(play) => &play.world.scene,
            None => &self.scene,
        };
        if self.selected.is_some_and(|id| current.get(id).is_none()) {
            self.selected = None;
        }

        if engine.had_input() {
            self.undo_check = 4;
        }
        self.track_undo();
        let title = format!(
            "Wrath Editor - {} - {}{}",
            self.project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            self.scene_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            if self.dirty() { " *" } else { "" }
        );
        engine.set_window_title(&title);
    }

    /// Dragging the edges between panels resizes them.
    fn drag_splitters(&mut self, engine: &Engine) {
        let window = engine.window_size();
        let r = self.layout.regions(window);
        let m = engine.mouse_position();
        if engine.mouse_pressed(MouseButton::Left) && self.ui.popup.is_none() && !self.settings_open && !self.export.open && !self.confirm_close {
            let near = |a: f32, b: f32| (a - b).abs() <= GAP + 2.0;
            self.splitter = if near(m.x, r.hierarchy.x + r.hierarchy.w + GAP / 2.0) && m.y > r.hierarchy.y && m.y < r.hierarchy.y + r.hierarchy.h {
                1
            } else if near(m.x, r.inspector.x - GAP / 2.0) && m.y > r.inspector.y {
                2
            } else if near(m.y, r.project.y - GAP / 2.0) && m.x < r.project.x + r.project.w {
                3
            } else {
                0
            };
        }
        if self.splitter != 0 {
            match self.splitter {
                1 => self.layout.left = m.x + GAP / 2.0,
                2 => self.layout.right = window.x - m.x + GAP / 2.0,
                _ => self.layout.bottom = window.y - m.y + GAP / 2.0,
            }
            if !engine.mouse_held(MouseButton::Left) {
                self.splitter = 0;
                let r = self.layout.regions(window);
                //keep what was actually used, not what the mouse asked for
                self.layout.left = r.hierarchy.w + 2.0 * GAP;
                self.layout.right = r.inspector.w + GAP;
                self.layout.bottom = r.project.h + GAP;
                self.layout.save();
            }
        }
    }

    fn draw_splitters(&self, ui: &mut Ui, r: &Regions) {
        let m = ui.mouse;
        let lines = [
            (1, Rect::new(r.hierarchy.x + r.hierarchy.w + 1.0, r.hierarchy.y + 6.0, 2.0, r.hierarchy.h - 12.0)),
            (2, Rect::new(r.inspector.x - 3.0, r.inspector.y + 6.0, 2.0, r.inspector.h - 12.0)),
            (3, Rect::new(r.project.x + 6.0, r.project.y - 3.0, r.project.w - 12.0, 2.0)),
        ];
        for (which, line) in lines {
            let hot = self.splitter == which || (self.splitter == 0 && line.shrink(-4.0).contains(m));
            if hot {
                ui.round(line, theme::ACCENT);
            }
        }
    }

    fn hub_frame(&mut self, engine: &mut Engine) {
        engine.set_view_rect(None);
        self.sync.apply(engine, &self.project, &Scene::default());
        engine.grid.visible = false;
        let window = engine.window_size();
        let font = self.font;
        let mut ui_state = std::mem::take(&mut self.ui);
        let chosen = {
            let mut ui = Ui::new(engine, &mut ui_state, font);
            let chosen = self.hub.as_mut().and_then(|hub| hub.draw(&mut ui, Rect::new(0.0, 0.0, window.x, window.y)));
            ui.finish();
            chosen
        };
        self.ui = ui_state;
        engine.set_window_title("Wrath");
        if let Some(path) = chosen {
            if let Err(e) = self.open_project(path) {
                if let Some(hub) = &mut self.hub {
                    hub.error = Some(e);
                }
            }
        }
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
        let grid = &mut engine.grid;
        grid.visible = self.view_tab == ViewTab::Scene && !self.player;
        match self.mode() {
            Mode::ThreeD => {
                let height = self.camera.position(Mode::ThreeD).y.abs();
                grid.plane = w::GridPlane::XZ;
                grid.behind = false;
                grid.color = Vec4::new(0.2, 0.21, 0.24, 0.6);
                grid.x_axis = Vec4::new(0.9, 0.3, 0.3, 0.9);
                grid.other_axis = Vec4::new(0.3, 0.5, 1.0, 0.9);
                grid.fade_distance = (height * 40.0).max(80.0);
            }
            Mode::TwoD => {
                grid.plane = w::GridPlane::XY;
                grid.behind = true;
                grid.color = Vec4::new(1.0, 1.0, 1.0, 0.18);
                grid.x_axis = Vec4::new(0.95, 0.35, 0.35, 0.8);
                grid.other_axis = Vec4::new(0.4, 0.9, 0.4, 0.8);
                grid.fade_distance = 0.0;
            }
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
            Mode::ThreeD => "Click the view, then WASD/arrows move, Q/E down/up, Shift faster   Right-drag: look   Middle-drag: pan   Wheel: zoom   F: frame selected",
            Mode::TwoD => "Click the view, then WASD/arrows pan, Q/E zoom   Right/middle-drag: pan   Wheel: zoom   F: frame selected",
        };
        let at = Vec2::new(viewport_rect.x + 8.0, viewport_rect.y + viewport_rect.h - 20.0);
        let width = ui.e.ui_text_width(ui.font, crate::ui::TEXT_SIZE, help);
        ui.e.ui_rect(Rect::new(at.x - 4.0, at.y - 3.0, width + 8.0, 20.0), Vec4::new(0.0, 0.0, 0.0, 0.45));
        ui.text(at, theme::TEXT.with_w(0.85), help);
        if self.viewport_focused {
            ui.outline(viewport_rect, theme::ACCENT.with_w(0.7));
        }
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
        if m && ui.e.key_pressed(Key::COMMA) {
            //Cmd+, (Ctrl+, elsewhere): the usual shortcut for an app's settings
            self.settings_open = !self.settings_open;
        } else if m && s {
            self.save(ui.e);
        } else if m && z && ui.shift() || m && y {
            self.redo();
        } else if m && z {
            self.undo();
        } else if m && d {
            self.duplicate_selected();
        } else if !m && !flying {
            let e = &*ui.e;
            if e.key_pressed(Key::NUM_1) {
                self.tool = Tool::View;
            } else if e.key_pressed(Key::NUM_2) {
                self.tool = Tool::Move;
            } else if e.key_pressed(Key::NUM_3) {
                self.tool = Tool::Rotate;
            } else if e.key_pressed(Key::NUM_4) {
                self.tool = Tool::Scale;
            } else if f {
                self.frame_selected();
            } else if delete && self.browser_hovered {
                if let Some(file) = self.browser.selected_path() {
                    self.browser.deleting = Some(file);
                }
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
        //scenes only change from input, so they're compared only for a few frames after some
        if self.undo_check == 0 {
            return;
        }
        self.undo_check -= 1;
        if self.scene != self.last {
            self.dirty = true;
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
            self.dirty = self.has_unsaved_changes();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.scene, next));
            self.last = self.scene.clone();
            self.dirty = self.has_unsaved_changes();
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
                self.dirty = false;
                let name = self.relative(&self.scene_path);
                self.flash(engine, format!("Saved {name}"));
            }
            Err(e) => self.log(Level::Error, e),
        }
    }

    pub fn open_scene(&mut self, path: PathBuf) {
        match load_scene(&path) {
            Ok(mut scene) => {
                //every scene in a project is 2D or 3D, as the project settings say
                scene.settings.mode = self.settings.mode;
                self.scene = scene;
                self.saved = self.scene.clone();
                self.last = self.scene.clone();
                self.dirty = false;
                self.undo.clear();
                self.redo.clear();
                self.selected = None;
                self.scene_path = path;
            }
            Err(e) => self.log(Level::Error, e),
        }
    }

    /// A new scene file next to the others, made from a starting scene.
    pub fn new_scene(&mut self, engine: &Engine) {
        let two_d = self.settings.mode == Mode::TwoD;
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
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>, folders: &mut Vec<String>, depth: usize) {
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
                    if let Ok(rel) = path.strip_prefix(root) {
                        folders.push(rel.to_string_lossy().replace('\\', "/"));
                    }
                    if depth < 6 {
                        walk(&path, root, out, folders, depth + 1);
                    }
                } else if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut files = Vec::new();
        let mut folders = Vec::new();
        walk(&self.project, &self.project, &mut files, &mut folders, 0);
        self.files = files;
        self.folders = folders;
    }

    /// A new scene in `folder`, from the project's 2D or 3D starting scene; gives back its path.
    pub fn new_scene_in(&mut self, folder: &str) -> Option<String> {
        let dir = self.project.join(folder);
        let mut n = 1;
        let path = loop {
            let p = dir.join(if n == 1 { "New Scene.wscene".to_string() } else { format!("New Scene {n}.wscene") });
            if !p.exists() {
                break p;
            }
            n += 1;
        };
        let scene = if self.settings.mode == Mode::TwoD { Scene::new_2d() } else { Scene::new_3d() };
        match save_scene(&path, &scene) {
            Ok(()) => {
                self.refresh_files();
                Some(self.relative(&path))
            }
            Err(e) => {
                self.log(Level::Error, e);
                None
            }
        }
    }

    /// Renames or moves a file or folder, and fixes every scene that uses it.
    pub fn rename_path(&mut self, from: &str, to: &str) {
        if self.project.join(to).exists() {
            self.log(Level::Error, format!("Can't rename {from}: {to} already exists"));
            return;
        }
        if let Err(e) = std::fs::rename(self.project.join(from), self.project.join(to)) {
            self.log(Level::Error, format!("Couldn't rename {from}: {e}"));
            return;
        }
        let moved = |path: &str| -> Option<String> {
            if path == from {
                Some(to.to_string())
            } else {
                path.strip_prefix(&format!("{from}/")).map(|rest| format!("{to}/{rest}"))
            }
        };
        let fix = |scene: &mut Scene| {
            let mut changed = false;
            for e in &mut scene.entities {
                for slot in [&mut e.script, &mut e.texture] {
                    if let Some(new) = slot.as_deref().and_then(moved) {
                        *slot = Some(new);
                        changed = true;
                    }
                }
                if let crate::scene::Shape::Model(m) = &mut e.shape {
                    if let Some(new) = moved(m) {
                        *m = new;
                        changed = true;
                    }
                }
            }
            changed
        };
        //other scene files on disk
        let open = self.relative(&self.scene_path);
        for file in self.files_with(&["wscene"]) {
            let file = moved(&file).unwrap_or(file);
            if file == moved(&open).unwrap_or(open.clone()) {
                continue;
            }
            let path = self.project.join(&file);
            if let Ok(mut scene) = load_scene(&path) {
                if fix(&mut scene) {
                    let _ = save_scene(&path, &scene);
                }
            }
        }
        //the open scene: fix it in memory and in what's saved, so it isn't marked changed
        fix(&mut self.scene);
        fix(&mut self.saved);
        fix(&mut self.last);
        if let Some(new) = moved(&open) {
            self.scene_path = self.project.join(new);
        }
        if let Some(new) = moved(&self.settings.start_scene.clone()) {
            self.settings.start_scene = new;
            self.save_settings();
        }
        if self.browser.folder == from || self.browser.folder.starts_with(&format!("{from}/")) {
            self.browser.folder = moved(&self.browser.folder.clone()).unwrap_or_default();
        }
        self.browser.selected_set(to);
        self.refresh_files();
    }

    /// A copy next to the original: "name copy.ext".
    pub fn duplicate_path(&mut self, path: &str) {
        let src = self.project.join(path);
        let (stem, ext) = match crate::browser::file_name(path).rsplit_once('.') {
            Some((s, e)) if !src.is_dir() => (s.to_string(), format!(".{e}")),
            _ => (crate::browser::file_name(path).to_string(), String::new()),
        };
        let folder = crate::browser::parent(path);
        let mut n = 1;
        let to = loop {
            let name = if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") };
            let rel = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            if !self.project.join(&rel).exists() {
                break rel;
            }
            n += 1;
        };
        let result = if src.is_dir() { copy_dir(&src, &self.project.join(&to), &[]) } else { std::fs::copy(&src, self.project.join(&to)).map(drop).map_err(|e| e.to_string()) };
        if let Err(e) = result {
            self.log(Level::Error, format!("Couldn't copy {path}: {e}"));
        }
        self.refresh_files();
    }

    /// Moves a file or folder to the system's Trash / Recycle Bin.
    pub fn trash_path(&mut self, path: &str) {
        let full = self.project.join(path);
        let ok = if cfg!(target_os = "macos") {
            let script = format!("tell application \"Finder\" to delete POSIX file {:?}", full.to_string_lossy());
            std::process::Command::new("osascript").args(["-e", &script]).output().is_ok_and(|o| o.status.success())
        } else if cfg!(windows) {
            let method = if full.is_dir() { "DeleteDirectory" } else { "DeleteFile" };
            let command = format!("Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::{method}('{}', 'OnlyErrorDialogs', 'SendToRecycleBin')", full.display());
            std::process::Command::new("powershell").args(["-NoProfile", "-Command", &command]).status().is_ok_and(|s| s.success())
        } else {
            std::process::Command::new("gio").arg("trash").arg(&full).status().is_ok_and(|s| s.success())
        };
        if ok {
            self.log(Level::Info, format!("Moved {path} to the Trash"));
        } else {
            self.log(Level::Error, format!("Couldn't move {path} to the Trash"));
        }
        self.refresh_files();
    }

    /// A file dragged from the Project panel was let go: put it where it landed.
    fn drop_file(&mut self, engine: &Engine, regions: &Regions) {
        let Some((path, _, moving)) = self.browser.drag.clone() else { return };
        if engine.mouse_held(MouseButton::Left) {
            return;
        }
        self.browser.drag = None;
        if !moving {
            return;
        }
        let mouse = engine.mouse_position();
        let lower = path.to_lowercase();
        let in_view = regions.view.contains(mouse) && self.view_tab == ViewTab::Scene;
        let target = if regions.hierarchy.contains(mouse) {
            self.hierarchy_hover
        } else if in_view {
            viewport::pick(engine, &self.scene, &self.project, &mut self.bounds, mouse, None)
        } else {
            return;
        };
        if lower.ends_with(".wscene") {
            self.open_file(&path);
            return;
        }
        let is_script = Language::of(&path).is_some();
        let (is_texture, is_model) = (lower.ends_with(".png"), lower.ends_with(".obj"));
        match target.and_then(|id| self.scene.get_mut(id)) {
            Some(e) if is_script => e.script = Some(path.clone()),
            Some(e) if is_texture => e.texture = Some(path.clone()),
            Some(e) if is_model => e.shape = crate::scene::Shape::Model(path.clone()),
            _ if is_texture || is_model => {
                //a new object where it was dropped: on the ground in 3D, on the plane in 2D
                let (origin, dir) = engine.screen_ray(mouse);
                let plane = if self.mode() == Mode::TwoD { dir.z } else { dir.y };
                let height = if self.mode() == Mode::TwoD { origin.z } else { origin.y };
                let t = if plane.abs() > 1e-5 { (-height / plane).max(0.0) } else { 5.0 };
                let at = if in_view { origin + dir * t.min(200.0) } else { Vec3::ZERO };
                let name = crate::browser::file_name(&path).rsplit_once('.').map(|(n, _)| n).unwrap_or("Object").to_string();
                let mut e = Entity { name, ..Default::default() };
                if is_texture {
                    e.shape = crate::scene::Shape::Primitive(if self.mode() == Mode::TwoD { "quad" } else { "cube" }.into());
                    e.texture = Some(path.clone());
                    if self.mode() == Mode::TwoD {
                        e.material.shading = crate::scene::Shading::Unlit;
                    }
                } else {
                    e.shape = crate::scene::Shape::Model(path.clone());
                }
                e.transform.position = at;
                let id = self.add_entity(e);
                self.selected = Some(id);
            }
            _ if is_script => self.log(Level::Warning, format!("Drop {path} on an object to give it the script")),
            _ => {}
        }
    }

    pub fn files_with(&self, extensions: &[&str]) -> Vec<String> {
        self.files.iter()
            .filter(|f| extensions.iter().any(|ext| f.to_lowercase().ends_with(&format!(".{ext}"))))
            .cloned()
            .collect()
    }

    /// Writes a starter script in scripts/ and returns its project path.
    pub fn new_script(&mut self, language: Language, name: &str) -> Option<String> {
        self.new_script_in(language, name, "scripts")
    }

    /// Writes a starter script in `folder` (relative to the project) and returns its path.
    pub fn new_script_in(&mut self, language: Language, name: &str, folder: &str) -> Option<String> {
        let dir = self.project.join(folder);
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

    /// Asks for a Roblox place file to import (the answer comes in `poll_import`).
    pub fn choose_roblox_place(&mut self) {
        if self.importing.is_none() {
            self.importing = Some(crate::project::pick_roblox_place("Choose a Roblox place (.rbxl or .rbxlx) to import"));
        }
    }

    fn poll_import(&mut self, engine: &Engine) {
        let Some(answer) = self.importing.as_ref().and_then(|r| r.try_recv().ok()) else { return };
        self.importing = None;
        if let Some(place) = answer {
            if self.import_roblox(&place) {
                self.flash(engine, "Imported the Roblox place; see the console for what didn't come across");
            } else {
                self.flash(engine, "Import failed; see the console");
            }
        }
    }

    /// Turns a Roblox place into a new scene in the project's Roblox folder and opens it.
    #[cfg(not(feature = "roblox-import"))]
    pub fn import_roblox(&mut self, place: &Path) -> bool {
        self.log(Level::Error, format!("This build of Wrath can't import Roblox places ({})", place.display()));
        false
    }

    /// Whether the game would start in a scene nobody has worked on: it's missing, or holds
    /// just what a new project's template put there.
    #[cfg(feature = "roblox-import")]
    fn start_scene_is_template(&self) -> bool {
        let Ok(scene) = load_scene(&self.project.join(&self.settings.start_scene)) else { return true };
        let template = match scene.settings.mode {
            crate::scene::Mode::ThreeD => Scene::new_3d(),
            crate::scene::Mode::TwoD => Scene::new_2d(),
        };
        let outline = |s: &Scene| {
            let mut v: Vec<(String, String)> = s.entities.iter().map(|e| (e.name.clone(), format!("{:?}", e.shape))).collect();
            v.sort();
            v
        };
        outline(&scene) == outline(&template)
    }

    #[cfg(feature = "roblox-import")]
    pub fn import_roblox(&mut self, place: &Path) -> bool {
        let name = place.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match crate::roblox::import(place, &self.project) {
            Ok(imported) => {
                self.log(Level::Info, format!("Imported {name} as {}", imported.scene));
                for note in imported.notes {
                    self.log(Level::Warning, note);
                }
                self.refresh_files();
                if self.start_scene_is_template() {
                    self.settings.start_scene = imported.scene.clone();
                    self.save_settings();
                    self.log(Level::Info, format!("{} is now the scene the exported game starts with (change it in Settings)", imported.scene));
                }
                if self.has_unsaved_changes() {
                    self.log(Level::Warning, "The scene you left had unsaved changes (they're gone now; Cmd/Ctrl+Z won't bring them back)");
                }
                self.open_scene(self.project.join(&imported.scene));
                true
            }
            Err(e) => {
                self.log(Level::Error, format!("Couldn't import {name}: {e}"));
                false
            }
        }
    }

    pub fn open_file(&mut self, rel: &str) {
        let path = self.project.join(rel);
        let lower = rel.to_lowercase();
        if lower.ends_with(".rbxl") || lower.ends_with(".rbxlx") {
            self.import_roblox(&path);
            return;
        }
        if rel.ends_with(".wscene") {
            if self.has_unsaved_changes() {
                self.log(Level::Warning, "The scene you left had unsaved changes (they're gone now; Cmd/Ctrl+Z won't bring them back)");
            }
            self.open_scene(path);
            return;
        }
        let code = ["py", "luau", "lua", "rs", "txt", "md", "json", "toml"];
        let is_code = path.extension().is_some_and(|x| code.contains(&x.to_string_lossy().to_lowercase().as_str()));
        if is_code {
            self.write_editor_support();
            match open_in_vscode(&self.project, &path) {
                Ok(()) => return,
                Err(e) => self.log(Level::Warning, e),
            }
        }
        if let Err(e) = open_with_system(&path) {
            self.log(Level::Error, e);
        }
    }

    /// Type definitions and VS Code settings, so scripts get completion and no warnings about
    /// the `wrath` API. The type files are refreshed each time; settings are only made once.
    pub fn write_editor_support(&mut self) {
        let types = self.project.join(".wrath").join("types");
        let vscode = self.project.join(".vscode");
        let _ = std::fs::create_dir_all(&types);
        let _ = std::fs::create_dir_all(&vscode);
        let _ = std::fs::write(types.join("wrath.d.luau"), include_str!("scripting/templates/types/wrath.d.luau"));
        let _ = std::fs::write(types.join("wrath.pyi"), include_str!("scripting/templates/types/wrath.pyi"));
        let settings = vscode.join("settings.json");
        if !settings.exists() {
            let _ = std::fs::write(settings, r#"{
    "luau-lsp.types.definitionFiles": [".wrath/types/wrath.d.luau"],
    "luau-lsp.platform.type": "standard",
    "luau-lsp.sourcemap.enabled": false,
    "python.analysis.stubPath": ".wrath/types",
    "files.exclude": { "build": true, ".wrath/rust_scripts/target": true }
}
"#);
        }
        let extensions = vscode.join("extensions.json");
        if !extensions.exists() {
            let _ = std::fs::write(extensions, r#"{
    "recommendations": ["JohnnyMorganz.luau-lsp", "ms-python.python", "rust-lang.rust-analyzer"]
}
"#);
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
        let mut world = World {
            scene: self.scene.clone(),
            input: Input::empty(),
            time: 0.0,
            logs: Vec::new(),
            project: self.project.clone(),
            player: None,
            changed: Vec::new(),
            gui: Vec::new(),
            camera: Default::default(),
            gui_mouse: false,
        };
        self.gizmo = None;
        self.view_tab = ViewTab::Game;
        self.viewport_focused = true;
        let character = crate::character::Character::wanted(&world.scene).then(|| crate::character::Character::spawn(&mut world.scene));
        world.player = character.as_ref().map(|c| c.player_state());
        self.play = Some(Play { world, scripts: Scripts::new(rust), paused: false, step: false, character });
        if !self.player {
            self.log(Level::Info, "Playing");
        }
    }

    /// The playing Roblox place's GUIs, over the game view.
    fn draw_gui(&mut self, engine: &mut Engine, view: Rect) {
        let Some(play) = &self.play else { return };
        let character = play.world.player.as_ref().map(|p| p.model);
        self.gui.draw(engine, &self.project, &play.world.scene, character, view, &play.world.gui, self.font);
    }

    pub fn stop_play(&mut self) {
        self.compiling = None;
        if self.play.take().is_some() {
            self.view_tab = ViewTab::Scene;
            self.log(Level::Info, "Stopped");
        }
    }

    /// Runs the game one frame. `input`: the part of the window the game is shown in, when it
    /// should get the keyboard and mouse (None: it gets nothing).
    fn play_frame(&mut self, engine: &mut Engine, dt: f32, input: Option<Rect>) {
        let Some(play) = &mut self.play else { return };
        if !play.paused || play.step {
            play.step = false;
            play.world.input = match input {
                Some(view) => Input::read(engine, view.min(), glam::Vec2::new(view.w, view.h)),
                None => Input::empty(),
            };
            play.world.time += dt;
            let view = engine.view_rect().map_or(engine.window_size(), |r| glam::Vec2::new(r.w, r.h));
            play.world.camera = crate::gui::CameraInfo::of(engine, view);
            play.scripts.update(&mut play.world, dt.min(0.1));
            if let Some(character) = &mut play.character {
                let mut controls = match input {
                    Some(_) => crate::character::Controls::read(engine, character.first_person()),
                    None => crate::character::Controls::default(),
                };
                if play.world.gui_mouse {
                    controls.zoom = 0.0;
                }
                let changed = std::mem::take(&mut play.world.changed);
                character.sync_colliders(&play.world.scene, &changed);
                character.update(&mut play.world.scene, controls, dt, play.world.player.as_mut());
            }
        }
        //the character's camera hides the mouse while it turns (always, in first person)
        let turning = input.is_some()
            && play.character.as_ref().is_some_and(|c| c.first_person() || engine.mouse_held(MouseButton::Right))
            && !play.paused;
        if turning != self.game_mouse_locked {
            engine.set_mouse_locked(turning);
            self.game_mouse_locked = turning;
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

    pub fn open_export(&mut self) {
        self.settings_open = false;
        self.export.show(&self.project, &self.settings);
    }

    /// Exports for this computer into the project's build folder (the `build` test command).
    pub fn build_game(&mut self, engine: &Engine) {
        let Some(platform) = crate::export::Platform::host() else { return };
        let job = self.export_job(platform, self.project.join("build"));
        match crate::export::run_blocking(job) {
            Ok(path) => {
                self.log(Level::Info, format!("Built {}", path.display()));
                self.flash(engine, "Built the game into the build folder");
            }
            Err(e) => {
                self.log(Level::Error, format!("Build failed: {e}"));
                self.flash(engine, "Build failed; see the console");
            }
        }
    }

    /// Saves the scene and gathers what an export needs.
    pub fn export_job(&mut self, platform: crate::export::Platform, folder: PathBuf) -> crate::export::Job {
        if save_scene(&self.scene_path, &self.scene).is_ok() {
            self.saved = self.scene.clone();
            self.dirty = false;
        }
        //scripts from every scene, since the game can load any of them
        let scenes: Vec<Scene> = self.files_with(&["wscene"]).iter().filter_map(|f| load_scene(&self.project.join(f)).ok()).collect();
        let mut scripts: Vec<String> = scenes.iter().chain([&self.scene]).flat_map(|s| s.entities.iter()).filter_map(|e| e.script.clone()).collect();
        scripts.sort();
        scripts.dedup();
        let start_scene = if self.project.join(&self.settings.start_scene).exists() { self.settings.start_scene.clone() } else { self.relative(&self.scene_path) };
        let folder = if folder.is_relative() { self.project.join(folder) } else { folder };
        crate::export::Job {
            platform,
            folder,
            project: self.project.clone(),
            name: crate::export::game_name(&self.settings.name, &self.project),
            start_scene,
            uses_python: scripts.iter().any(|s| Language::of(s) == Some(Language::Python)),
            rust_scripts: scripts.into_iter().filter(|s| Language::of(s) == Some(Language::Rust)).collect(),
        }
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

pub fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> Result<(), String> {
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

/// Opens `file` in VS Code with the project as its workspace (so settings and types apply).
pub fn open_in_vscode(project: &Path, file: &Path) -> Result<(), String> {
    //an app started from the Dock or Finder doesn't get the shell's PATH, so look in the usual places too
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    let mut candidates: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join(if cfg!(windows) { "code.cmd" } else { "code" })).collect())
        .unwrap_or_default();
    candidates.extend([
        PathBuf::from("/opt/homebrew/bin/code"),
        PathBuf::from("/usr/local/bin/code"),
        PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
        home.join("Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
        PathBuf::from("/usr/bin/code"),
        PathBuf::from("/snap/bin/code"),
        home.join("AppData/Local/Programs/Microsoft VS Code/bin/code.cmd"),
    ]);
    if let Some(code) = candidates.into_iter().find(|c| c.is_file()) {
        let mut command = if cfg!(windows) {
            let mut c = std::process::Command::new("cmd");
            c.arg("/C").arg(code);
            c
        } else {
            std::process::Command::new(code)
        };
        return command.arg(project).arg("-g").arg(file).spawn().map(drop).map_err(|e| format!("Couldn't start VS Code: {e}"));
    }
    if cfg!(target_os = "macos") {
        let ok = std::process::Command::new("open").args(["-a", "Visual Studio Code"]).arg(project).arg(file).status().is_ok_and(|s| s.success());
        if ok {
            return Ok(());
        }
    }
    Err("VS Code isn't installed (or its `code` command isn't set up), so the file opens in the system's default app".into())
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

