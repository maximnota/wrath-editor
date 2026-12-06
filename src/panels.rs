//! The editor's panels: toolbar, hierarchy, inspector, project files and console.

use glam::{Vec2, Vec3};
use wrath_game_engine::{MouseButton, Rect};

use crate::editor::{BottomTab, Editor};
use std::collections::HashSet;

use crate::scene::{capitalise, CameraComponent, Entity, EntityId, Light, LightKind, Mode, Shading, Shape};
use crate::scripting::{Language, Level};
use crate::ui::{id, theme, Ui, ROW};
use crate::viewport::Tool;

const PRIMITIVES: [&str; 11] = ["cube", "sphere", "plane", "pyramid", "quad", "circle", "triangle", "mobius", "wedge", "corner wedge", "cylinder"];

/// How round panel corners are.
pub const PANEL_RADIUS: f32 = 7.0;

/// A rounded panel with a title bar; gives back the area under the title.
pub fn panel(ui: &mut Ui, r: Rect, title: &str) -> Rect {
    let (header, body) = panel_frame(ui, r);
    ui.label(Rect::new(header.x + 10.0, header.y, header.w - 20.0, header.h), theme::TEXT, title);
    body
}

/// A rounded panel with an empty title bar: (title bar, body).
fn panel_frame(ui: &mut Ui, r: Rect) -> (Rect, Rect) {
    ui.e.ui_rounded_rect(r, PANEL_RADIUS, theme::PANEL);
    let (header, body) = r.cut_top(28.0);
    ui.e.ui_rounded_rect(header, PANEL_RADIUS, theme::HEADER);
    //square off the title bar's bottom corners
    ui.rect(Rect::new(header.x, header.y + header.h - PANEL_RADIUS, header.w, PANEL_RADIUS), theme::HEADER);
    (header, body)
}

/// The Scene / Game tabs over the view.
pub fn view_tabs(ed: &mut Editor, ui: &mut Ui, r: Rect, no_camera: bool) {
    use crate::editor::ViewTab;
    ui.e.ui_rounded_rect(r, PANEL_RADIUS, theme::HEADER);
    ui.rect(Rect::new(r.x, r.y + r.h - PANEL_RADIUS, r.w, PANEL_RADIUS), theme::HEADER);
    let scene = Rect::new(r.x + 4.0, r.y + 4.0, 76.0, r.h - 6.0);
    let game = Rect::new(scene.x + scene.w + 4.0, scene.y, 76.0, scene.h);
    if ui.toggle(id("tab-scene"), scene, "Scene", ed.view_tab == ViewTab::Scene) {
        ed.view_tab = ViewTab::Scene;
    }
    ui.tooltip(scene, "Edit the scene with the editor's camera");
    if ui.toggle(id("tab-game"), game, "Game", ed.view_tab == ViewTab::Game) {
        ed.view_tab = ViewTab::Game;
    }
    ui.tooltip(game, "See the game through the scene's camera; while playing, click it to give the game the keyboard and mouse");
    if no_camera {
        let msg = "No active camera in the scene: showing the editor's view";
        ui.label(Rect::new(game.x + game.w + 12.0, r.y, r.w - 200.0, r.h), theme::YELLOW, msg);
    } else if ed.play.is_some() && ed.view_tab == ViewTab::Game && !ed.viewport_focused {
        ui.label(Rect::new(game.x + game.w + 12.0, r.y, r.w - 200.0, r.h), theme::TEXT_DIM, "Click the game to control it");
    }
}

// ---------------------------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------------------------

pub fn toolbar(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    ui.rect(r, theme::BG);
    ui.rect(Rect::new(r.x, r.y + r.h - 1.0, r.w, 1.0), theme::BORDER);
    let y = r.y + 7.0;
    let h = r.h - 14.0;
    let mut x = r.x + 8.0;
    let mut next = |w: f32| {
        let rect = Rect::new(x, y, w, h);
        x += w + 4.0;
        rect
    };

    // file menu
    let file = next(52.0);
    if ui.button(id("file"), file, "File") {
        let items = ["New / Open Project...", "New Scene", "Save   (Cmd/Ctrl+S)", "Import Roblox Place...", "Project Settings", "Export Game...", "Show Project Folder"];
        ui.open_menu(id("file-menu"), file, items.map(String::from).to_vec(), 210.0);
    }
    if let Some(i) = ui.menu_result(id("file-menu")) {
        match i {
            0 => ed.close_project(),
            1 => ed.new_scene(ui.e),
            2 => ed.save(ui.e),
            3 => ed.choose_roblox_place(),
            4 => ed.settings_open = true,
            5 => ed.open_export(),
            _ => {
                if let Err(e) = crate::editor::open_with_system(&ed.project) {
                    ed.log(Level::Error, e);
                }
            }
        }
    }
    let _ = next(6.0);

    let playing = ed.play.is_some();
    {
        for (tool, label, key) in [(Tool::View, "View", "1"), (Tool::Move, "Move", "2"), (Tool::Rotate, "Rotate", "3"), (Tool::Scale, "Scale", "4")] {
            let b = next(58.0);
            if ui.toggle(id(("tool", label)), b, label, ed.tool == tool) {
                ed.tool = tool;
            }
            ui.tooltip(b, &format!("{label} tool ({key})"));
        }
        let _ = next(6.0);
        let b = next(76.0);
        if !playing && ui.toggle(id("settings"), b, "Settings", ed.settings_open) {
            ed.settings_open = !ed.settings_open;
        }
        ui.tooltip(b, "Project and scene settings: 2D or 3D, the start scene, background, lighting...");
        let b = next(70.0);
        if !playing && ui.toggle(id("export"), b, "Export", ed.export.open) {
            if ed.export.open { ed.export.open = false } else { ed.open_export() }
        }
        ui.tooltip(b, "Export the game for macOS, Windows or Linux");
    }

    // play controls in the middle
    let center = r.x + r.w / 2.0;
    let play_rect = Rect::new(center - 64.0, y, 62.0, h);
    let pause_rect = Rect::new(center + 2.0, y, 62.0, h);
    let compiling = ed.compiling.is_some();
    let label = if playing { "Stop" } else if compiling { "..." } else { "Play" };
    if ui.button_colored(id("play"), play_rect, label, Some(if playing { theme::ACCENT } else { theme::BUTTON })) {
        ed.toggle_play(ui.e);
    }
    ui.tooltip(play_rect, "Play / Stop (Cmd/Ctrl+P)");
    if let Some(play) = &mut ed.play {
        if ui.toggle(id("pause"), pause_rect, "Pause", play.paused) {
            play.paused = !play.paused;
        }
        if play.paused && ui.button(id("step"), Rect::new(center + 68.0, y, 50.0, h), "Step") {
            play.step = true;
        }
    }

    // right side
    let mut rx = r.x + r.w - 8.0;
    let mut prev = |w: f32| {
        rx -= w;
        let rect = Rect::new(rx, y, w, h);
        rx -= 4.0;
        rect
    };
    let fps = format!("{:.0} fps", ed.fps());
    let f = prev(60.0);
    ui.label(f, theme::TEXT_DIM, &fps);
    if !playing {
        let b = prev(56.0);
        if ui.button(id("save"), b, if ed.dirty() { "Save*" } else { "Save" }) {
            ed.save(ui.e);
        }
        let b = prev(50.0);
        if ui.button_colored(id("redo"), b, "Redo", Some(if ed.can_redo() { theme::BUTTON } else { theme::FIELD })) {
            ed.redo();
        }
        let b = prev(50.0);
        if ui.button_colored(id("undo"), b, "Undo", Some(if ed.can_undo() { theme::BUTTON } else { theme::FIELD })) {
            ed.undo();
        }
    }
    if let Some((text, until)) = ed.status.clone() {
        if ui.e.time() < until {
            let w = ui.text_width(&text) + 20.0;
            let r = Rect::new(rx - w, y, w, h);
            ui.label(r, theme::YELLOW, &text);
        } else {
            ed.status = None;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Hierarchy
// ---------------------------------------------------------------------------------------------

fn add_menu_items() -> Vec<String> {
    let mut items: Vec<String> = vec!["Empty".into()];
    items.extend(PRIMITIVES.iter().map(|p| capitalise(p)));
    items.extend(["Sprite", "Point Light", "Directional Light", "Spot Light", "Camera"].map(String::from));
    items
}

fn make_from_menu(index: usize, mode: Mode) -> Entity {
    let items = add_menu_items();
    let name = items[index].clone();
    let mut e = Entity { name: name.clone(), ..Default::default() };
    match name.as_str() {
        "Empty" => {}
        "Sprite" => {
            e.shape = Shape::Primitive("quad".into());
            e.material.shading = Shading::Unlit;
        }
        "Point Light" => e.light = Some(Light { kind: LightKind::Point, ..Default::default() }),
        "Directional Light" => {
            e.light = Some(Light { kind: LightKind::Directional, intensity: 2.0, ..Default::default() });
            e.transform.rotation = Vec3::new(-50.0, 30.0, 0.0);
        }
        "Spot Light" => {
            e.light = Some(Light { kind: LightKind::Spot, intensity: 3.0, ..Default::default() });
            e.transform.rotation = Vec3::new(-90.0, 0.0, 0.0);
            e.transform.position.y = 3.0;
        }
        "Camera" => {
            e.camera = Some(CameraComponent { orthographic: mode == Mode::TwoD, ..Default::default() });
            e.transform.position.z = if mode == Mode::TwoD { 10.0 } else { 5.0 };
        }
        _ => {
            e.shape = Shape::Primitive(name.to_lowercase());
            if mode == Mode::ThreeD && name != "Plane" {
                e.transform.position.y = 0.5;
            }
        }
    }
    e
}

/// The hierarchy's rows: (entity, depth, has children), rows under a collapsed one left out.
/// Worked out again only when the tree's shape or the folding changes, not every frame: a
/// Roblox place has thousands of instances.
fn hierarchy_rows(ed: &Editor) -> std::rc::Rc<Vec<(EntityId, usize, bool)>> {
    type Rows = std::rc::Rc<Vec<(EntityId, usize, bool)>>;
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, Rows)>> = const { std::cell::RefCell::new(None) };
    }
    let mix = |h: u64, v: u64| (h ^ v).wrapping_mul(0x100000001b3).rotate_left(17);
    let mut key = ed.scene.entities.len() as u64;
    for e in &ed.scene.entities {
        key = mix(key, e.id.wrapping_mul(31) ^ e.parent.map_or(0, |p| p.wrapping_add(1) << 1));
    }
    //the folded set in any order
    key ^= ed.collapsed.iter().fold(0u64, |acc, &c| acc.wrapping_add(mix(0x9e3779b97f4a7c15, c)));
    if let Some(rows) = CACHE.with(|c| c.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, rows)| rows.clone())) {
        return rows;
    }
    let parents: HashSet<EntityId> = ed.scene.entities.iter().filter_map(|e| e.parent).collect();
    let mut rows = Vec::new();
    let mut hide_below: Option<usize> = None;
    for (entity_id, depth) in ed.scene.tree() {
        if hide_below.is_some_and(|d| depth > d) {
            continue;
        }
        hide_below = ed.collapsed.contains(&entity_id).then_some(depth);
        rows.push((entity_id, depth + 1, parents.contains(&entity_id)));
    }
    let rows = std::rc::Rc::new(rows);
    CACHE.with(|c| *c.borrow_mut() = Some((key, rows.clone())));
    rows
}

pub fn left(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    let body = panel(ui, r, "Hierarchy");
    let add = Rect::new(r.x + r.w - 58.0, r.y + 3.0, 52.0, 20.0);
    if ui.button(id("add"), add, "+ Add") {
        ui.open_menu(id("add-menu"), add, add_menu_items(), 160.0);
    }
    if let Some(i) = ui.menu_result(id("add-menu")) {
        let e = make_from_menu(i, ed.mode());
        ed.add_entity(e);
    }

    let tree = hierarchy_rows(ed);
    let scroll_id = id("hierarchy");
    let offset = ui.begin_scroll(scroll_id, body);
    //the scene itself, at the top like Unity
    let scene_row = Rect::new(body.x + 2.0, body.y + 4.0 - offset, body.w - 4.0, ROW);
    let scene_name = ed.scene_path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or("Scene".into());
    ui.round(scene_row, theme::HEADER);
    ui.label(Rect::new(scene_row.x + 8.0, scene_row.y, scene_row.w - 16.0, ROW), theme::TEXT, &format!("{scene_name}{}", if ed.dirty() { " *" } else { "" }));
    //the scene's Lighting, always just under it (like Roblox's Lighting service)
    let lighting_row = Rect::new(body.x + 2.0, body.y + 4.0 + ROW - offset, body.w - 4.0, ROW);
    let lighting_selected = ed.lighting_selected && ed.selected.is_none();
    if ui.selectable(id("lighting-row"), lighting_row, "Lighting  [sky, sun, fog, effects]", lighting_selected, 14.0) {
        ed.selected = None;
        ed.lighting_selected = true;
    }
    let mut row_y = body.y + 4.0 + ROW * 2.0 - offset;
    let mut hovered_row = None;
    for &(entity_id, depth, has_children) in tree.iter() {
        let (entity_id, depth) = (&entity_id, &depth);
        let row = Rect::new(body.x + 2.0, row_y, body.w - 4.0, ROW);
        row_y += ROW;
        if row.y + row.h < body.y || row.y > body.y + body.h {
            continue;
        }
        let Some(e) = ed.scene.get(*entity_id) else { continue };
        let active = ed.scene.active_in_hierarchy(e.id);
        let kind = if e.light.is_some() { "  [light]" } else if e.camera.is_some() { "  [camera]" } else if e.script.is_some() { "  [script]" } else { "" };
        let label = format!("{}{kind}", e.name);
        let selected = ed.is_selected(e.id);
        let indent = *depth as f32 * 14.0;
        //the fold arrow, for rows with children
        let arrow = Rect::new(row.x + indent - 10.0, row.y, 16.0, ROW);
        let mut toggled = false;
        if has_children && ui.pressed(arrow) {
            let id = e.id;
            if !ed.collapsed.remove(&id) {
                ed.collapsed.insert(id);
            }
            toggled = true;
        }
        let Some(e) = ed.scene.get(*entity_id) else { continue };
        if !toggled && ui.selectable(id(("row", e.id)), row, &label, selected, indent) {
            let (id, shift) = (e.id, ui.shift());
            ed.click_select(Some(id), shift);
        }
        if has_children {
            let c = Vec2::new(arrow.x + 7.0, arrow.y + ROW / 2.0);
            let color = if ui.hover(arrow) { theme::TEXT } else { theme::TEXT_DIM };
            if ed.collapsed.contains(entity_id) {
                ui.line(c + Vec2::new(-2.0, -4.0), c + Vec2::new(2.0, 0.0), 1.5, color);
                ui.line(c + Vec2::new(2.0, 0.0), c + Vec2::new(-2.0, 4.0), 1.5, color);
            } else {
                ui.line(c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.0), 1.5, color);
                ui.line(c + Vec2::new(0.0, 2.0), c + Vec2::new(4.0, -2.0), 1.5, color);
            }
        }
        if !active {
            ui.rect(row, theme::PANEL.with_w(0.45));
        }
        if ui.hover(row) {
            hovered_row = Some(*entity_id);
        }
        if ui.right_clicked(row) {
            //right-clicking something already selected keeps the whole selection for the menu
            if !ed.is_selected(*entity_id) {
                let id = *entity_id;
                ed.click_select(Some(id), false);
            }
            ui.open_menu(id("row-menu"), Rect::new(ui.mouse.x, ui.mouse.y, 0.0, 0.0), ["Copy", "Cut", "Paste", "Paste Into", "Duplicate", "Delete", "Add Child", "Unparent"].map(String::from).to_vec(), 140.0);
        }
        if ui.pressed(row) && !toggled {
            ed.hierarchy_drag = Some((*entity_id, ui.mouse, false));
        }
    }
    let content = (tree.len() + 2) as f32 * ROW + 8.0;
    ui.end_scroll(scroll_id, body, content);

    if let Some(i) = ui.menu_result(id("row-menu")) {
        match i {
            0 | 1 => {
                if let Some(text) = ed.copy_selected() {
                    ui.e.set_clipboard_text(&text);
                    if i == 1 {
                        ed.delete_selected();
                    }
                }
            }
            2 | 3 => {
                let text = ui.e.clipboard_text();
                if let Err(e) = ed.paste(&text, i == 3) {
                    ed.log(Level::Warning, e);
                }
            }
            4 => ed.duplicate_selected(),
            5 => ed.delete_selected(),
            6 => {
                if let Some(parent) = ed.selected {
                    let child = ed.scene.add(Entity { name: "Child".into(), parent: Some(parent), ..Default::default() });
                    ed.selected = Some(child);
                }
            }
            _ => {
                if let Some(s) = ed.selected {
                    ed.scene.set_parent(s, None);
                }
            }
        }
    }

    // drag one row onto another to parent it, or onto empty space to unparent it
    if let Some((dragged, start, moving)) = ed.hierarchy_drag {
        let moving = moving || (ui.mouse - start).length() > 5.0;
        ed.hierarchy_drag = Some((dragged, start, moving));
        if moving {
            let name = ed.scene.get(dragged).map(|e| e.name.clone()).unwrap_or_default();
            ui.label(Rect::new(ui.mouse.x + 12.0, ui.mouse.y, 200.0, 18.0), theme::YELLOW, &name);
            if let Some(target) = hovered_row.filter(|t| *t != dragged) {
                let row = tree.iter().position(|(i, _, _)| *i == target).unwrap_or(0);
                let ry = body.y + 4.0 + ROW * 2.0 - offset + row as f32 * ROW;
                ui.round_outline(Rect::new(body.x + 2.0, ry, body.w - 4.0, ROW), theme::YELLOW);
            }
        }
        if !ui.e.mouse_held(MouseButton::Left) {
            if moving {
                if let Some(target) = hovered_row {
                    if target != dragged {
                        ed.scene.set_parent(dragged, Some(target));
                    }
                } else if body.contains(ui.mouse) {
                    ed.scene.set_parent(dragged, None);
                }
            }
            ed.hierarchy_drag = None;
        }
    }

    ed.hierarchy_hover = hovered_row;
    if let Some((_, _, true)) = &ed.browser.drag {
        if let Some(target) = hovered_row {
            let row = tree.iter().position(|(i, _, _)| *i == target).unwrap_or(0);
            let ry = body.y + 4.0 + ROW * 2.0 - offset + row as f32 * ROW;
            ui.round_outline(Rect::new(body.x + 2.0, ry, body.w - 4.0, ROW), theme::YELLOW);
        }
    }

    // clicking empty space clears the selection
    if ui.pressed(body) && hovered_row.is_none() && !lighting_row.contains(ui.mouse) {
        ed.selected = None;
        ed.lighting_selected = false;
    }
}

// ---------------------------------------------------------------------------------------------
// Inspector
// ---------------------------------------------------------------------------------------------

/// Lays inspector rows out top to bottom.
struct Rows {
    x: f32,
    y: f32,
    w: f32,
}

impl Rows {
    fn row(&mut self) -> (Rect, Rect) {
        let r = Rect::new(self.x, self.y, self.w, ROW);
        self.y += ROW + 4.0;
        r.cut_left(96.0)
    }

    fn full(&mut self, h: f32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, h);
        self.y += h + 4.0;
        r
    }

    fn section(&mut self, ui: &mut Ui, title: &str) {
        self.y += 6.0;
        let r = Rect::new(self.x - 8.0, self.y, self.w + 16.0, 22.0);
        ui.rect(r, theme::HEADER);
        ui.label(Rect::new(r.x + 8.0, r.y, r.w, r.h), theme::TEXT, title);
        self.y += 28.0;
    }
}

fn row_label(ui: &mut Ui, r: Rect, text: &str) {
    ui.label(r, theme::TEXT_DIM, text);
}

pub fn right(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    let title = "Inspector";
    let body = panel(ui, r, title);
    let scroll_id = id("inspector");
    let offset = ui.begin_scroll(scroll_id, body);
    let mut rows = Rows { x: body.x + 10.0, y: body.y + 6.0 - offset, w: body.w - 20.0 };
    match ed.selected {
        Some(selected) => {
            ed.lighting_selected = false;
            entity_inspector(ed, ui, &mut rows, selected)
        }
        None if ed.lighting_selected => lighting_inspector(ed, ui, &mut rows),
        None => {
            let r = rows.full(ROW);
            ui.label(r, theme::TEXT_DIM, "Select an object to see its properties.");
        }
    }
    let content = rows.y + offset - body.y + 10.0;
    ui.end_scroll(scroll_id, body, content);
}

/// The Roblox API key that imports use to download a place's images. It's the user's, so it's
/// kept in their home folder rather than in the project.
#[cfg(feature = "roblox-import")]
fn roblox_settings(ed: &mut Editor, ui: &mut Ui, rows: &mut Rows) {
    use crate::roblox_assets as assets;
    rows.section(ui, "Roblox");
    let (l, f) = rows.row();
    row_label(ui, l, "API key");
    ui.tooltip(l, "A Roblox Open Cloud API key, for downloading a place's decals and textures when you import it");
    let field_id = id("roblox-api-key");
    //the saved key never shows in full: just its last few letters
    let hidden = ed.roblox_key.as_ref().map(|k| {
        let end: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        format!("**** {end}")
    });
    let has_key = hidden.is_some();
    let field = if has_key { Rect::new(f.x, f.y, f.w - 74.0, f.h) } else { f };
    if !ui.is_editing(field_id) {
        ed.roblox_key_field = hidden.clone().unwrap_or_default();
    }
    if ui.text_field(field_id, field, &mut ed.roblox_key_field) && Some(&ed.roblox_key_field) != hidden.as_ref() {
        let key = ed.roblox_key_field.trim().to_string();
        match assets::save_api_key(&key) {
            Ok(()) => ed.roblox_key = assets::api_key(),
            Err(e) => ed.log(crate::scripting::Level::Error, format!("Couldn't save the Roblox API key: {e}")),
        }
    }
    if !has_key && !ui.is_editing(field_id) {
        ui.label(Rect::new(field.x + 6.0, field.y, field.w - 8.0, field.h), theme::TEXT_DIM, "Paste a key here");
    }
    if has_key && ui.button(id("roblox-api-key-remove"), Rect::new(f.x + f.w - 70.0, f.y, 70.0, f.h), "Remove") {
        match assets::save_api_key("") {
            Ok(()) => ed.roblox_key = assets::api_key(),
            Err(e) => ed.log(crate::scripting::Level::Error, format!("Couldn't remove the Roblox API key: {e}")),
        }
    }
    let lines: &[&str] = if assets::key_from_environment() {
        &["Using the key in the ROBLOX_API_KEY", "environment variable."]
    } else if has_key {
        &["Imports download the place's decals and", "textures with it; it needs the legacy-asset", "API system's \"manage\" operation. It's kept", "on this computer, not in the project."]
    } else {
        &["Imports need one to download decals and", "textures uploaded to Roblox. Make one on the", "Creator Dashboard (Open Cloud API keys) with", "the legacy-asset API system, operation", "\"manage\" (legacy-asset:manage)."]
    };
    for line in lines {
        let r = rows.full(16.0);
        ui.label(r, theme::TEXT_DIM, line);
    }
}

fn scene_settings(ed: &mut Editor, ui: &mut Ui, rows: &mut Rows) {
    rows.section(ui, "Project");
    let (l, f) = rows.row();
    row_label(ui, l, "Name");
    let mut name = ed.settings.name.clone();
    if ui.text_field(id("project-name"), f, &mut name) {
        ed.settings.name = name;
        ed.save_settings();
    }
    let (l, f) = rows.row();
    row_label(ui, l, "Mode");
    let modes = ["3D".to_string(), "2D".to_string()];
    let current = if ed.settings.mode == Mode::ThreeD { "3D" } else { "2D" };
    if let Some(i) = ui.dropdown(id("mode"), f, current, &modes) {
        let mode = if i == 0 { Mode::ThreeD } else { Mode::TwoD };
        if mode != ed.settings.mode {
            ed.settings.mode = mode;
            ed.scene.settings.mode = mode;
            ed.save_settings();
        }
    }
    ui.tooltip(l, "Every scene in the project is 2D (an orthographic view of the XY plane) or 3D");
    let (l, f) = rows.row();
    row_label(ui, l, "Start scene");
    let scenes = ed.files_with(&["wscene"]);
    if let Some(i) = ui.dropdown(id("start-scene"), f, &ed.settings.start_scene.clone(), &scenes) {
        ed.settings.start_scene = scenes[i].clone();
        ed.save_settings();
    }
    ui.tooltip(l, "The scene a built game starts with");

    rows.section(ui, "Lighting");
    let r = rows.full(16.0);
    ui.label(r, theme::TEXT_DIM, "Sky, sun, shadows, fog and effects: select");
    let r = rows.full(16.0);
    ui.label(r, theme::TEXT_DIM, "Lighting at the top of the Hierarchy.");

    #[cfg(feature = "roblox-import")]
    roblox_settings(ed, ui, rows);

    rows.section(ui, "Help");
    let lines = [
        "Click an object to select it; drag the",
        "arrows/rings/boxes to move, rotate or scale.",
        "Hold Cmd/Ctrl while dragging to snap.",
        "Drag rows in the Hierarchy onto each",
        "other to parent them.",
        "Click the view, then WASD/arrows to move",
        "the camera; Q/E down/up. 1-4 pick tools.",
        "Cmd/Ctrl: Z undo, Shift+Z redo, D duplicate,",
        "S save, P play. Delete removes.",
    ];
    for line in lines {
        let r = rows.full(16.0);
        ui.label(r, theme::TEXT_DIM, line);
    }
}

/// The scene's Lighting: everything about how the world looks that isn't one object.
fn lighting_inspector(ed: &mut Editor, ui: &mut Ui, rows: &mut Rows) {
    use crate::scene::ToneMapping;
    let three_d = ed.mode() == Mode::ThreeD;
    let s = &mut ed.scene.settings;
    let r = rows.full(ROW);
    ui.label(r, theme::TEXT, "Lighting");

    fn slider(ui: &mut Ui, rows: &mut Rows, label: &str, tip: &str, value: &mut f32, min: f32, max: f32) {
        let (l, f) = rows.row();
        row_label(ui, l, label);
        ui.slider(id(("lighting", label)), f, value, min, max);
        ui.tooltip(l, tip);
    }
    fn check(ui: &mut Ui, rows: &mut Rows, label: &str, tip: &str, value: &mut bool) {
        let (l, f) = rows.row();
        row_label(ui, l, label);
        ui.checkbox(id(("lighting", label)), f, value);
        ui.tooltip(l, tip);
    }
    fn colour(ui: &mut Ui, rows: &mut Rows, label: &str, tip: &str, value: &mut Vec3) -> bool {
        let (l, f) = rows.row();
        row_label(ui, l, label);
        let mut c = value.extend(1.0);
        let changed = ui.color(id(("lighting", label)), f, &mut c, false);
        if changed {
            *value = c.truncate();
        }
        ui.tooltip(l, tip);
        changed
    }
    fn choose(ui: &mut Ui, rows: &mut Rows, label: &str, tip: &str, current: &str, options: &[String]) -> Option<usize> {
        let (l, f) = rows.row();
        row_label(ui, l, label);
        ui.tooltip(l, tip);
        ui.dropdown(id(("lighting", label)), f, current, options)
    }

    rows.section(ui, "Sky and sun");
    colour(ui, rows, "Background", "Behind everything when there's no sky (and the fog's colour unless it has its own)", &mut s.background);
    colour(ui, rows, "Ambient", "Light that reaches everywhere, even in shadow", &mut s.ambient);
    if three_d {
        check(ui, rows, "Sky", "A sky that also lights shiny and metal (PBR) materials", &mut s.sky);
        slider(ui, rows, "Sky light", "How strongly the sky lights PBR materials", &mut s.environment_intensity, 0.0, 3.0);
        check(ui, rows, "Time of day", "The sun follows the clock below instead of the sun light's rotation, like Roblox's ClockTime", &mut s.sun_from_time);
        if s.sun_from_time {
            slider(ui, rows, "Clock", "Hours: 6 sunrise, 12 noon, 18 sunset", &mut s.time_of_day, 0.0, 24.0);
            slider(ui, rows, "Latitude", "Degrees north: how high the sun gets at noon", &mut s.latitude, -90.0, 90.0);
        }
    }

    rows.section(ui, "Camera");
    check(ui, rows, "HDR", "Light can be brighter than white, then is toned down like a camera (needed for bloom and nice sunsets)", &mut s.hdr);
    slider(ui, rows, "Exposure", "Overall brightness", &mut s.exposure, 0.0, 4.0);
    let names: Vec<String> = ToneMapping::ALL.iter().map(|t| t.name().to_string()).collect();
    if let Some(i) = choose(ui, rows, "Tone mapping", "How bright light is squeezed into the screen's range", s.tone_mapping.name(), &names) {
        s.tone_mapping = ToneMapping::ALL[i];
    }
    check(ui, rows, "Antialiasing", "Smooths jagged edges (FXAA)", &mut s.antialiasing);

    if three_d {
        rows.section(ui, "Shadows");
        check(ui, rows, "Shadows", "Lights with Shadows on cast them", &mut s.shadows);
        slider(ui, rows, "Distance", "How far from the camera the sun's shadows reach", &mut s.shadow_distance, 10.0, 2000.0);
        slider(ui, rows, "Softness", "Blur of shadow edges, 0 = hard", &mut s.shadow_softness, 0.0, 4.0);
        let sizes = [1024u32, 2048, 4096];
        let names: Vec<String> = ["Low (1024)", "Medium (2048)", "High (4096)"].map(String::from).to_vec();
        let current = sizes.iter().position(|&x| x == s.shadow_resolution).map(|i| names[i].clone()).unwrap_or_else(|| s.shadow_resolution.to_string());
        if let Some(i) = choose(ui, rows, "Quality", "Shadow map size: higher is sharper but slower", &current, &names) {
            s.shadow_resolution = sizes[i];
        }
        let mut cascades = s.shadow_cascades as f32;
        slider(ui, rows, "Cascades", "The sun's shadow is split into this many maps; more keeps nearby shadows sharp over long distances", &mut cascades, 1.0, 4.0);
        s.shadow_cascades = cascades.round().clamp(1.0, 4.0) as u32;
    }

    rows.section(ui, "Fog and atmosphere");
    slider(ui, rows, "Density", "0 = no fog", &mut s.fog_density, 0.0, 0.05);
    let mut fog = s.fog_color.unwrap_or(s.background);
    if colour(ui, rows, "Colour", "The fog's colour (the background's until you change it)", &mut fog) {
        s.fog_color = Some(fog);
    }
    slider(ui, rows, "Start", "No fog closer than this", &mut s.fog_start, 0.0, 500.0);
    if three_d {
        slider(ui, rows, "Height falloff", "0: fog is the same everywhere. More: it thins out going up and pools low down", &mut s.fog_height_falloff, 0.0, 0.5);
        slider(ui, rows, "Sun glow", "How much the sun lights up the fog looking towards it", &mut s.fog_sun_scatter, 0.0, 2.0);
    }

    rows.section(ui, "Bloom");
    check(ui, rows, "Bloom", "Glow around bright things (works best with HDR)", &mut s.bloom);
    if s.bloom {
        slider(ui, rows, "Intensity", "How strong the glow is", &mut s.bloom_intensity, 0.0, 2.0);
        slider(ui, rows, "Threshold", "Only things brighter than this glow", &mut s.bloom_threshold, 0.0, 4.0);
        let mut size = s.bloom_size as f32;
        slider(ui, rows, "Size", "How far the glow spreads", &mut size, 2.0, 16.0);
        s.bloom_size = (size.round() as u32 / 2 * 2).max(2);
    }

    if three_d {
        rows.section(ui, "Ambient occlusion");
        check(ui, rows, "SSAO", "Darkens creases and corners where ambient light can't reach", &mut s.ssao);
        if s.ssao {
            slider(ui, rows, "Radius", "How far around a point to look for things blocking light", &mut s.ssao_radius, 0.05, 3.0);
            slider(ui, rows, "Intensity", "How dark the corners get", &mut s.ssao_intensity, 0.0, 4.0);
        }
    }

    if three_d {
        rows.section(ui, "Sun rays");
        slider(ui, rows, "Intensity", "Light streaming from the sun past what's in front of it, 0 = none", &mut s.sun_rays, 0.0, 2.0);
        if s.sun_rays > 0.0 {
            slider(ui, rows, "Spread", "How far across the screen the rays reach", &mut s.sun_rays_spread, 0.0, 1.0);
        }

        rows.section(ui, "Depth of field");
        check(ui, rows, "Depth of field", "Blurs what's out of focus, as a camera lens does", &mut s.depth_of_field);
        if s.depth_of_field {
            slider(ui, rows, "Focus distance", "How far away things are sharpest", &mut s.focus_distance, 0.0, 500.0);
            slider(ui, rows, "In focus", "How far either side of that stays sharp", &mut s.in_focus_radius, 0.0, 200.0);
            slider(ui, rows, "Far blur", "How blurred what's further is", &mut s.far_blur, 0.0, 1.0);
            slider(ui, rows, "Near blur", "How blurred what's nearer is", &mut s.near_blur, 0.0, 1.0);
        }
    }

    rows.section(ui, "Performance");
    slider(ui, rows, "Resolution", "How many of the screen's pixels the 3D view is drawn with (1 = all). Lower is faster but softer; on a Retina screen 0.75 looks nearly the same", &mut s.resolution_scale, 0.25, 1.0);

    rows.section(ui, "Colour grading");
    slider(ui, rows, "Contrast", "1 = unchanged", &mut s.contrast, 0.0, 2.0);
    slider(ui, rows, "Saturation", "0 = black and white, 1 = unchanged", &mut s.saturation, 0.0, 2.0);
    slider(ui, rows, "Brightness", "Added to every colour, 0 = unchanged", &mut s.brightness, -0.5, 0.5);
    colour(ui, rows, "Tint", "Multiplies every colour, white = unchanged", &mut s.tint);
    slider(ui, rows, "Vignette", "Darkens the corners of the screen", &mut s.vignette, 0.0, 1.0);

    let r = rows.full(ROW);
    if ui.button(id("lighting-reset"), r, "Reset effects to defaults") {
        let d = crate::scene::Settings::default();
        (s.contrast, s.saturation, s.brightness, s.tint, s.vignette) = (d.contrast, d.saturation, d.brightness, d.tint, d.vignette);
        (s.exposure, s.tone_mapping) = (d.exposure, d.tone_mapping);
    }
}

fn entity_inspector(ed: &mut Editor, ui: &mut Ui, rows: &mut Rows, selected: u64) {
    //drawing the fields hands out the entity to change every frame; it only counts as a change
    //to the scene (for undo and the renderer) when something really did
    let before = ed.scene.get(selected).cloned();
    entity_fields(ed, ui, rows, selected);
    if ed.scene.get(selected).cloned() != before {
        ed.scene.touch();
    }
}

fn entity_fields(ed: &mut Editor, ui: &mut Ui, rows: &mut Rows, selected: u64) {
    let mode = ed.mode();
    let models = ed.files_with(&["obj"]);
    let textures = ed.files_with(&["png"]);
    let scripts = ed.files_with(&["py", "luau", "lua", "rs"]);
    let mut new_script: Option<Language> = None;
    let mut open_script: Option<String> = None;
    let ed_project = ed.project.clone();
    //with several things selected, the first is shown; Roblox property changes go to all of them
    let others = ed.also_selected.clone();
    let before = ed.scene.get(selected).and_then(|e| e.roblox.clone()).map(|r| (r, ed.scene.get(selected).map(|e| e.cast_shadows)));
    if !others.is_empty() {
        let r = rows.full(18.0);
        ui.label(r, theme::ACCENT, &format!("{} selected: showing the first", others.len() + 1));
    }
    let Some(e) = ed.scene.get_mut_quietly(selected) else { return };

    // name and active
    let r = rows.full(ROW);
    let (check, name) = r.cut_left(24.0);
    ui.checkbox(id("active"), check, &mut e.active);
    ui.tooltip(check, "Active: inactive objects (and their children) are hidden and their scripts don't run");
    ui.text_field(id(("name", selected)), name, &mut e.name);

    rows.section(ui, "Transform");
    let speed = if mode == Mode::TwoD { 0.02 } else { 0.01 };
    for (label, value, s) in [
        ("Position", &mut e.transform.position, speed),
        ("Rotation", &mut e.transform.rotation, 0.5),
        ("Scale", &mut e.transform.scale, 0.01),
    ] {
        let (l, f) = rows.row();
        row_label(ui, l, label);
        ui.vec3(id((label, selected)), f, value, s);
    }
    let (l, f) = rows.row();
    row_label(ui, l, "");
    if ui.button(id("reset-transform"), Rect::new(f.x, f.y, 110.0, f.h), "Reset") {
        e.transform = Default::default();
    }

    // shape and look
    rows.section(ui, "Shape");
    let (l, f) = rows.row();
    row_label(ui, l, "Mesh");
    let mut options: Vec<String> = vec!["None".into()];
    options.extend(PRIMITIVES.iter().map(|p| capitalise(p)));
    options.extend(models.iter().cloned());
    if let Some(i) = ui.dropdown(id("shape"), f, &e.shape.label(), &options) {
        e.shape = match i {
            0 => Shape::None,
            i if i <= PRIMITIVES.len() => Shape::Primitive(PRIMITIVES[i - 1].into()),
            i => Shape::Model(models[i - 1 - PRIMITIVES.len()].clone()),
        };
    }
    if e.shape != Shape::None {
        let (l, f) = rows.row();
        row_label(ui, l, "Color");
        ui.color(id("color"), f, &mut e.color, true);
        let (l, f) = rows.row();
        row_label(ui, l, "Texture");
        let mut options: Vec<String> = vec!["None".into()];
        options.extend(textures.iter().cloned());
        let current = e.texture.clone().unwrap_or("None".into());
        if let Some(i) = ui.dropdown(id("texture"), f, &current, &options) {
            e.texture = if i == 0 { None } else { Some(textures[i - 1].clone()) };
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Shading");
        let shadings = ["Lit".to_string(), "PBR".to_string(), "Unlit".to_string()];
        let current = match e.material.shading {
            Shading::Lit => "Lit",
            Shading::Pbr => "PBR",
            Shading::Unlit => "Unlit",
        };
        if let Some(i) = ui.dropdown(id("shading"), f, current, &shadings) {
            e.material.shading = [Shading::Lit, Shading::Pbr, Shading::Unlit][i];
        }
        match e.material.shading {
            Shading::Pbr => {
                let (l, f) = rows.row();
                row_label(ui, l, "Metallic");
                ui.slider(id("metallic"), f, &mut e.material.metallic, 0.0, 1.0);
                let (l, f) = rows.row();
                row_label(ui, l, "Roughness");
                ui.slider(id("roughness"), f, &mut e.material.roughness, 0.03, 1.0);
            }
            Shading::Lit => {
                let (l, f) = rows.row();
                row_label(ui, l, "Shininess");
                ui.slider(id("shininess"), f, &mut e.material.shininess, 1.0, 256.0);
            }
            Shading::Unlit => {}
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Pixel art");
        ui.checkbox(id("pixel"), f, &mut e.material.pixel_art);
        ui.tooltip(f, "Keep the texture blocky instead of smoothing it");
        let (l, f) = rows.row();
        row_label(ui, l, "Shadows");
        ui.checkbox(id("cast"), f, &mut e.cast_shadows);
    }

    // Roblox's own properties, for things that came from a Roblox place
    if e.roblox.is_some() {
        roblox_properties(ui, rows, e, selected, &ed_project);
    }

    // light
    let mut remove_light = false;
    if let Some(light) = &mut e.light {
        rows.section(ui, "Light");
        let (l, f) = rows.row();
        row_label(ui, l, "Type");
        let kinds = ["Point".to_string(), "Directional".to_string(), "Spot".to_string()];
        let current = match light.kind {
            LightKind::Point => "Point",
            LightKind::Directional => "Directional",
            LightKind::Spot => "Spot",
        };
        if let Some(i) = ui.dropdown(id("light-kind"), f, current, &kinds) {
            light.kind = [LightKind::Point, LightKind::Directional, LightKind::Spot][i];
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Color");
        let mut c = light.color.extend(1.0);
        if ui.color(id("light-color"), f, &mut c, false) {
            light.color = c.truncate();
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Intensity");
        ui.number(id("intensity"), f, &mut light.intensity, 0.02, None);
        light.intensity = light.intensity.max(0.0);
        if light.kind != LightKind::Directional {
            let (l, f) = rows.row();
            row_label(ui, l, "Range");
            ui.number(id("range"), f, &mut light.range, 0.05, None);
            light.range = light.range.max(0.0);
        }
        if light.kind == LightKind::Spot {
            let (l, f) = rows.row();
            row_label(ui, l, "Inner angle");
            ui.slider(id("inner"), f, &mut light.inner_angle, 1.0, 89.0);
            let (l, f) = rows.row();
            row_label(ui, l, "Outer angle");
            ui.slider(id("outer"), f, &mut light.outer_angle, 1.0, 89.0);
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Shadows");
        ui.checkbox(id("light-shadows"), f, &mut light.shadows);
        let r = rows.full(ROW);
        remove_light = ui.button(id("remove-light"), Rect::new(r.x, r.y, 120.0, r.h), "Remove Light");
    }
    if remove_light {
        e.light = None;
    }

    // camera
    let mut remove_camera = false;
    if let Some(camera) = &mut e.camera {
        rows.section(ui, "Camera");
        let (l, f) = rows.row();
        row_label(ui, l, "Orthographic");
        ui.checkbox(id("ortho"), f, &mut camera.orthographic);
        let (l, f) = rows.row();
        if camera.orthographic {
            row_label(ui, l, "Size");
            ui.number(id("ortho-size"), f, &mut camera.size, 0.05, None);
            camera.size = camera.size.max(0.1);
        } else {
            row_label(ui, l, "Field of view");
            ui.slider(id("fov"), f, &mut camera.fov, 10.0, 120.0);
        }
        let r = rows.full(16.0);
        ui.label(r, theme::TEXT_DIM, "The first active camera is used when playing.");
        let r = rows.full(ROW);
        remove_camera = ui.button(id("remove-camera"), Rect::new(r.x, r.y, 130.0, r.h), "Remove Camera");
    }
    if remove_camera {
        e.camera = None;
    }

    // script
    rows.section(ui, "Script");
    let (l, f) = rows.row();
    row_label(ui, l, "File");
    let mut options: Vec<String> = vec!["None".into()];
    options.extend(scripts.iter().cloned());
    let current = e.script.clone().unwrap_or("None".into());
    if let Some(i) = ui.dropdown(id("script"), f, &current, &options) {
        e.script = if i == 0 { None } else { Some(scripts[i - 1].clone()) };
    }
    let r = rows.full(ROW);
    let third = (r.w - 8.0) / 3.0;
    if ui.button(id("new-py"), Rect::new(r.x, r.y, third, r.h), "New .py") {
        new_script = Some(Language::Python);
    }
    if ui.button(id("new-luau"), Rect::new(r.x + third + 4.0, r.y, third, r.h), "New .luau") {
        new_script = Some(Language::Luau);
    }
    if ui.button(id("new-rs"), Rect::new(r.x + 2.0 * (third + 4.0), r.y, third, r.h), "New .rs") {
        new_script = Some(Language::Rust);
    }
    if let Some(script) = &e.script {
        let r = rows.full(ROW);
        if ui.button(id("open-script"), Rect::new(r.x, r.y, 140.0, r.h), "Open in Editor") {
            open_script = Some(script.clone());
        }
    }

    // add components
    rows.y += 8.0;
    let r = rows.full(ROW + 4.0);
    let has_light = e.light.is_some();
    let has_camera = e.camera.is_some();
    if ui.button(id("add-component"), r, "Add Component") {
        let mut items = Vec::new();
        if !has_light {
            items.push("Light".to_string());
        }
        if !has_camera {
            items.push("Camera".to_string());
        }
        items.push("Python Script".to_string());
        items.push("Luau Script".to_string());
        items.push("Rust Script".to_string());
        ui.open_menu(id("component-menu"), r, items, r.w);
    }
    if let Some(i) = ui.menu_result(id("component-menu")) {
        let mut items = Vec::new();
        if !has_light {
            items.push("Light");
        }
        if !has_camera {
            items.push("Camera");
        }
        items.extend(["Python Script", "Luau Script", "Rust Script"]);
        match items[i] {
            "Light" => e.light = Some(Light::default()),
            "Camera" => e.camera = Some(CameraComponent { orthographic: mode == Mode::TwoD, ..Default::default() }),
            "Python Script" => new_script = Some(Language::Python),
            "Luau Script" => new_script = Some(Language::Luau),
            _ => new_script = Some(Language::Rust),
        }
    }

    let after = e.roblox.clone().map(|r| (r, Some(e.cast_shadows)));
    if let (Some(before), Some(after)) = (before, after) {
        if before != after && !others.is_empty() {
            copy_roblox_changes(&mut ed.scene, &before, &after, &others, &ed_project);
        }
    }
    let Some(e) = ed.scene.get_mut_quietly(selected) else { return };
    let name = e.name.clone();
    if let Some(language) = new_script {
        if let Some(path) = ed.new_script(language, &name) {
            if let Some(e) = ed.scene.get_mut_quietly(selected) {
                e.script = Some(path.clone());
            }
            ed.open_file(&path);
        }
    }
    if let Some(path) = open_script {
        ed.open_file(&path);
    }
}

/// Roblox's materials, for the Material dropdown.
const ROBLOX_MATERIALS: [&str; 30] = [
    "Plastic", "SmoothPlastic", "Neon", "Wood", "WoodPlanks", "Marble", "Slate", "Concrete", "Granite", "Brick", "Pebble", "Cobblestone", "Rock", "Sandstone", "Basalt",
    "CrackedLava", "Limestone", "Pavement", "CorrodedMetal", "DiamondPlate", "Foil", "Metal", "Grass", "LeafyGrass", "Sand", "Fabric", "Snow", "Mud", "Ice", "Glass",
];

/// Parts' Roblox properties: Transparency, Anchored, CanCollide, Material and the like, then
/// the instance's other kept properties and its attributes.
fn roblox_properties(ui: &mut Ui, rows: &mut Rows, e: &mut Entity, selected: u64, project: &std::path::Path) {
    let Some(r) = e.roblox.as_ref() else { return };
    let class = r.class.clone();
    let is_part = r.size.is_some();
    rows.section(ui, &format!("Roblox  [{class}]"));
    if is_part {
        //Transparency also changes how the part is drawn, as a script setting it does
        let mut t = r.transparency;
        let (l, f) = rows.row();
        row_label(ui, l, "Transparency");
        if ui.slider(id(("rbx-transparency", selected)), f, &mut t, 0.0, 1.0) {
            set_transparency(e, t);
        }
        ui.tooltip(f, "0 is solid, 1 is invisible");
        let r = e.roblox.as_mut().unwrap();
        let reflectance = r.props.get("Reflectance").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let mut value = reflectance;
        let (l, f) = rows.row();
        row_label(ui, l, "Reflectance");
        if ui.slider(id(("rbx-reflectance", selected)), f, &mut value, 0.0, 1.0) {
            r.props.insert("Reflectance".into(), serde_json::json!(value));
        }
        let (l, f) = rows.row();
        row_label(ui, l, "Material");
        let options: Vec<String> = ROBLOX_MATERIALS.iter().map(|m| m.to_string()).collect();
        let current = if r.material.is_empty() { "Plastic".to_string() } else { r.material.clone() };
        if let Some(i) = ui.dropdown(id(("rbx-material", selected)), f, &current, &options) {
            let material = ROBLOX_MATERIALS[i].to_string();
            set_material(e, &material, project);
        }
        let r = e.roblox.as_mut().unwrap();
        if let Some(mut size) = r.size {
            let (l, f) = rows.row();
            row_label(ui, l, "Size");
            if ui.vec3(id(("rbx-size", selected)), f, &mut size, 0.05) {
                //the part's scale follows its size, as in Roblox
                let old = r.size.unwrap_or(Vec3::ONE).max(Vec3::splat(0.001));
                let ratio = size.max(Vec3::splat(0.05)) / old;
                r.size = Some(size.max(Vec3::splat(0.05)));
                e.transform.scale *= ratio;
            }
        }
        let r = e.roblox.as_mut().unwrap();
        for (label, value, tip) in [
            ("Anchored", &mut r.anchored, "Stays where it is instead of falling"),
            ("CanCollide", &mut r.can_collide, "Other things bump into it"),
            ("CanTouch", &mut r.can_touch, "Fires Touched when something touches it"),
        ] {
            let (l, f) = rows.row();
            row_label(ui, l, label);
            ui.checkbox(id(("rbx", label, selected)), f, value);
            ui.tooltip(f, tip);
        }
        for (label, default, tip) in [
            ("CanQuery", true, "Raycasts and spatial queries find it"),
            ("Massless", false, "Adds no weight to what it's welded to"),
            ("Locked", false, "Can't be clicked in Roblox Studio"),
        ] {
            let mut value = r.props.get(label).and_then(|v| v.as_bool()).unwrap_or(default);
            let (l, f) = rows.row();
            row_label(ui, l, label);
            if ui.checkbox(id(("rbx", label, selected)), f, &mut value) {
                r.props.insert(label.into(), serde_json::json!(value));
            }
            ui.tooltip(f, tip);
        }
    }
    let r = e.roblox.as_mut().unwrap();
    if !r.tags.is_empty() || is_part {
        let mut tags = r.tags.join(", ");
        let (l, f) = rows.row();
        row_label(ui, l, "Tags");
        if ui.text_field(id(("rbx-tags", selected)), f, &mut tags) {
            r.tags = tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
        }
        ui.tooltip(f, "CollectionService tags, separated by commas");
    }
    //the rest: the instance's own kept properties, then its attributes
    let skip = ["Reflectance", "CanQuery", "Massless", "Locked"];
    let props: Vec<String> = r.props.keys().filter(|k| !skip.contains(&k.as_str())).cloned().collect();
    if !props.is_empty() {
        rows.section(ui, "Properties");
        for key in props {
            let r = e.roblox.as_mut().unwrap();
            if let Some(value) = r.props.get_mut(&key) {
                json_row(ui, rows, ("prop", key.as_str(), selected), &key, value);
            }
        }
    }
    let r = e.roblox.as_mut().unwrap();
    let attributes: Vec<String> = r.attributes.keys().cloned().collect();
    if !attributes.is_empty() {
        rows.section(ui, "Attributes");
        for key in attributes {
            let r = e.roblox.as_mut().unwrap();
            if let Some(value) = r.attributes.get_mut(&key) {
                json_row(ui, rows, ("attr", key.as_str(), selected), &key, value);
            }
        }
    }
}

/// One stored Roblox value: numbers, true/false and text can be changed; others are shown.
fn json_row(ui: &mut Ui, rows: &mut Rows, key: (&str, &str, u64), label: &str, value: &mut serde_json::Value) {
    let (l, f) = rows.row();
    row_label(ui, l, label);
    ui.tooltip(l, label);
    match value {
        serde_json::Value::Bool(b) => {
            ui.checkbox(id(key), f, b);
        }
        serde_json::Value::Number(n) => {
            let mut v = n.as_f64().unwrap_or(0.0) as f32;
            if ui.number(id(key), f, &mut v, 0.05, None) {
                *value = serde_json::json!(v);
            }
        }
        serde_json::Value::String(s) => {
            ui.text_field(id(key), f, s);
        }
        other => {
            let t = other.get("t").and_then(|t| t.as_str()).unwrap_or("value").to_string();
            let v = other.get("v").map(|v| v.to_string()).unwrap_or_default();
            let shown: String = format!("{t} {v}").chars().take(60).collect();
            ui.label(f, theme::TEXT_DIM, &shown);
        }
    }
}

fn set_transparency(e: &mut Entity, t: f32) {
    let t = t.clamp(0.0, 1.0);
    if let Some(r) = &mut e.roblox {
        r.transparency = t;
    }
    //as at import: see-through parts are blended, nearly invisible ones hidden
    e.color.w = if t >= 0.95 { 0.0 } else { 1.0 - t };
}

fn set_material(e: &mut Entity, material: &str, project: &std::path::Path) {
    if let Some(r) = &mut e.roblox {
        r.material = material.to_string();
    }
    #[cfg(feature = "roblox-import")]
    let _ = crate::roblox_materials::write(project, material);
    //a mesh's own picture stays: materials only change plain parts' textures
    let keep = e.texture.clone().filter(|t| !t.contains("Materials"));
    crate::roblox_materials::apply(e, material, project);
    if keep.is_some() {
        e.texture = keep;
    }
}

/// With several things selected, the Roblox properties changed on the first go to the rest.
fn copy_roblox_changes(
    scene: &mut crate::scene::Scene,
    before: &(crate::scene::RobloxData, Option<bool>),
    after: &(crate::scene::RobloxData, Option<bool>),
    others: &[u64],
    project: &std::path::Path,
) {
    let (b, a) = (&before.0, &after.0);
    for &id in others {
        let Some(e) = scene.get_mut(id) else { continue };
        if e.roblox.is_none() {
            continue;
        }
        if a.transparency != b.transparency {
            set_transparency(e, a.transparency);
        }
        if a.material != b.material {
            set_material(e, &a.material, project);
        }
        if after.1 != before.1 {
            e.cast_shadows = after.1.unwrap_or(true);
        }
        let r = e.roblox.as_mut().unwrap();
        if a.anchored != b.anchored {
            r.anchored = a.anchored;
        }
        if a.can_collide != b.can_collide {
            r.can_collide = a.can_collide;
        }
        if a.can_touch != b.can_touch {
            r.can_touch = a.can_touch;
        }
        if a.tags != b.tags {
            r.tags = a.tags.clone();
        }
        for (key, value) in &a.props {
            if b.props.get(key) != Some(value) {
                r.props.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in &a.attributes {
            if b.attributes.get(key) != Some(value) {
                r.attributes.insert(key.clone(), value.clone());
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Project files and console
// ---------------------------------------------------------------------------------------------

pub fn bottom(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    let (header, body) = panel_frame(ui, r);
    let errors = ed.console.iter().filter(|l| l.level == Level::Error).count();
    let console_label = if errors > 0 { format!("Console ({errors})") } else { "Console".to_string() };
    if ui.toggle(id("tab-project"), Rect::new(header.x + 4.0, header.y + 3.0, 80.0, 20.0), "Project", ed.tab == BottomTab::Project) {
        ed.tab = BottomTab::Project;
    }
    if ui.toggle(id("tab-console"), Rect::new(header.x + 88.0, header.y + 3.0, 100.0, 20.0), &console_label, ed.tab == BottomTab::Console) {
        ed.tab = BottomTab::Console;
    }
    ed.browser_hovered = ed.tab == BottomTab::Project && r.contains(ui.mouse);
    match ed.tab {
        BottomTab::Project => crate::browser::draw(ed, ui, header, body),
        BottomTab::Console => console(ed, ui, header, body),
    }
}

fn console(ed: &mut Editor, ui: &mut Ui, header: Rect, body: Rect) {
    if ui.button(id("clear"), Rect::new(header.x + header.w - 64.0, header.y + 3.0, 60.0, 20.0), "Clear") {
        ed.console.clear();
    }
    let lines: Vec<(Level, String)> = ed.console.iter()
        .flat_map(|l| l.text.lines().map(move |line| (l.level, line.to_string())).collect::<Vec<_>>())
        .collect();
    let scroll_id = id("console");
    let line_h = 17.0;
    let content = lines.len() as f32 * line_h + 8.0;
    //stay at the bottom as lines arrive
    let max = (content - body.h).max(0.0);
    let at_bottom = ui.s.scroll_at(scroll_id) >= max - line_h * 3.0;
    if at_bottom {
        ui.set_scroll(scroll_id, max);
    }
    let offset = ui.begin_scroll(scroll_id, body);
    let first = ((offset - 4.0) / line_h).floor().max(0.0) as usize;
    let visible = (body.h / line_h).ceil() as usize + 2;
    for (i, (level, text)) in lines.iter().enumerate().skip(first).take(visible) {
        let color = match level {
            Level::Info => theme::TEXT,
            Level::Warning => theme::YELLOW,
            Level::Error => theme::RED,
        };
        ui.text(Vec2::new(body.x + 8.0, body.y + 4.0 + i as f32 * line_h - offset), color, text);
    }
    ui.end_scroll(scroll_id, body, content);
}

// ---------------------------------------------------------------------------------------------
// While playing
// ---------------------------------------------------------------------------------------------

/// "Save changes?" before leaving the project.
pub fn confirm_close(ed: &mut Editor, ui: &mut Ui, window: Rect) {
    ui.rect(window, glam::Vec4::new(0.0, 0.0, 0.0, 0.5));
    let r = Rect::new(window.x + (window.w - 420.0) / 2.0, window.y + (window.h - 150.0) / 2.0, 420.0, 150.0);
    ui.rect(r, theme::PANEL);
    ui.outline(r, theme::BORDER);
    let name = ed.relative(&ed.scene_path);
    ui.label(Rect::new(r.x + 20.0, r.y + 20.0, r.w - 40.0, ROW), theme::TEXT, &format!("Save changes to {name}?"));
    ui.label(Rect::new(r.x + 20.0, r.y + 44.0, r.w - 40.0, ROW), theme::TEXT_DIM, "If you don't, they're lost.");
    let y = r.y + r.h - 20.0 - 30.0;
    let w = (r.w - 40.0 - 16.0) / 3.0;
    if ui.button_colored(id("confirm-save"), Rect::new(r.x + 20.0, y, w, 30.0), "Save", Some(theme::ACCENT)) {
        ed.save(ui.e);
        ed.close_project();
    }
    if ui.button(id("confirm-discard"), Rect::new(r.x + 28.0 + w, y, w, 30.0), "Don't Save") {
        ed.saved = ed.scene.clone();
        ed.close_project();
    }
    if ui.button(id("confirm-cancel"), Rect::new(r.x + 36.0 + 2.0 * w, y, w, 30.0), "Cancel") || ui.e.key_pressed(wrath_game_engine::Key::ESCAPE) {
        ed.confirm_close = false;
    }
}

/// The Settings window: project and scene settings, over the editor.
pub fn settings_window(ed: &mut Editor, ui: &mut Ui, window: Rect) {
    ui.rect(Rect::new(window.x, window.y + crate::editor::TOOLBAR, window.w, window.h - crate::editor::TOOLBAR), glam::Vec4::new(0.0, 0.0, 0.0, 0.45));
    let w = 460.0f32.min(window.w - 40.0);
    let h = 640.0f32.min(window.h - crate::editor::TOOLBAR - 40.0);
    let r = Rect::new(window.x + (window.w - w) / 2.0, window.y + crate::editor::TOOLBAR + 20.0, w, h);
    let body = panel(ui, r, "Settings");
    ui.outline(r, theme::BORDER);
    let close = Rect::new(r.x + r.w - 28.0, r.y + 3.0, 24.0, 20.0);
    if ui.button(id("settings-close"), close, "x") || (ui.e.key_pressed(wrath_game_engine::Key::ESCAPE) && !ui.s.typing() && ui.s.popup.is_none()) {
        ed.settings_open = false;
    }
    let scroll_id = id("settings-scroll");
    let offset = ui.begin_scroll(scroll_id, body);
    let mut rows = Rows { x: body.x + 12.0, y: body.y + 6.0 - offset, w: body.w - 24.0 };
    let top = rows.y;
    scene_settings(ed, ui, &mut rows);
    let content = rows.y - top + 12.0;
    ui.end_scroll(scroll_id, body, content);
}
