//! The Project panel, like Unity's: folders on the left, the open folder's files as tiles on the
//! right. Double-click to open, right-click for more, drag files onto objects or the view.

use std::path::Path;

use glam::{Vec2, Vec4};
use wrath_game_engine::{MouseButton, Rect};

use crate::editor::Editor;
use crate::scripting::Language;
use crate::ui::{id, theme, Ui, ROW};

#[derive(Default)]
pub struct Browser {
    /// The open folder, relative to the project ("" for the top).
    pub folder: String,
    pub search: String,
    /// A file being renamed: (its path, the new name being typed).
    renaming: Option<(String, String)>,
    /// A file or folder waiting for "Move to Trash?".
    pub deleting: Option<String>,
    /// A file being dragged: (path, where the drag started, has it moved far enough).
    pub drag: Option<(String, Vec2, bool)>,
    /// What the menu that's open is about: a file, or None for the folder itself.
    menu_target: Option<String>,
    selected: Option<String>,
    tile: f32,
}

impl Browser {
    pub fn selected_path(&self) -> Option<String> {
        self.selected.clone()
    }

    pub fn selected_set(&mut self, path: &str) {
        self.selected = Some(path.to_string());
    }
}

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

pub fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, n)| n).unwrap_or(path)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") }
}

/// What kind of file: (tag, colour).
pub fn kind(file: &str) -> (&'static str, Vec4) {
    let lower = file.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "py" => ("PY", Vec4::new(0.35, 0.6, 0.95, 1.0)),
        "luau" | "lua" => ("LUAU", Vec4::new(0.3, 0.75, 0.95, 1.0)),
        "rs" => ("RS", Vec4::new(0.95, 0.5, 0.25, 1.0)),
        "png" => ("PNG", Vec4::new(0.6, 0.85, 0.4, 1.0)),
        "obj" => ("OBJ", Vec4::new(0.85, 0.7, 0.4, 1.0)),
        "wscene" => ("SCENE", Vec4::new(0.85, 0.5, 0.9, 1.0)),
        "wav" | "ogg" | "mp3" => ("AUDIO", Vec4::new(0.95, 0.75, 0.3, 1.0)),
        "json" | "txt" | "md" | "toml" => ("TEXT", theme::TEXT_DIM),
        _ => ("FILE", theme::TEXT_DIM),
    }
}

pub fn draw(ed: &mut Editor, ui: &mut Ui, header: Rect, body: Rect) {
    if ed.browser.tile == 0.0 {
        ed.browser.tile = 84.0;
    }
    if !ed.browser.folder.is_empty() && !ed.folders.contains(&ed.browser.folder) {
        ed.browser.folder.clear();
    }

    // search, top right of the panel
    let search = Rect::new(header.x + header.w - 210.0, header.y + 4.0, 200.0, header.h - 8.0);
    let mut text = ed.browser.search.clone();
    ui.text_field(id("browser-search"), search, &mut text);
    if text.is_empty() && !ui.s.typing() {
        ui.label(Rect::new(search.x + 6.0, search.y, search.w, search.h), theme::TEXT_DIM, "Search");
    }
    ed.browser.search = text;

    let (tree, files) = body.cut_left(180.0);
    folder_tree(ed, ui, tree);
    ui.rect(Rect::new(files.x, files.y + 4.0, 1.0, files.h - 8.0), theme::BORDER);
    file_tiles(ed, ui, Rect::new(files.x + 1.0, files.y, files.w - 1.0, files.h));
    menus(ed, ui);
    drag_ghost(ed, ui);
}

fn folder_tree(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    let scroll = id("browser-tree");
    let offset = ui.begin_scroll(scroll, r);
    let mut y = r.y + 4.0 - offset;
    let mut rows: Vec<(String, usize)> = vec![(String::new(), 0)];
    rows.extend(ed.folders.iter().map(|f| (f.clone(), f.matches('/').count() + 1)));
    for (folder, depth) in &rows {
        let row = Rect::new(r.x + 4.0, y, r.w - 8.0, ROW);
        y += ROW;
        let name = if folder.is_empty() { ed.settings.name.clone() } else { file_name(folder).to_string() };
        let selected = ed.browser.folder == *folder;
        if ui.selectable(id(("folder", folder)), row, "", selected, 0.0) {
            ed.browser.folder = folder.clone();
            ed.browser.search.clear();
        }
        let x = row.x + 6.0 + *depth as f32 * 12.0;
        folder_icon(ui, Rect::new(x, row.y + 5.0, 14.0, 11.0));
        ui.label(Rect::new(x + 20.0, row.y, row.w - (x - row.x) - 20.0, row.h), theme::TEXT, &name);
        if ui.right_clicked(row) {
            ed.browser.folder = folder.clone();
            ed.browser.menu_target = None;
            open_folder_menu(ui);
        }
        drop_target(ed, ui, row, folder);
    }
    ui.end_scroll(scroll, r, rows.len() as f32 * ROW + 8.0);
}

fn folder_icon(ui: &mut Ui, r: Rect) {
    let color = Vec4::new(0.9, 0.75, 0.35, 1.0);
    ui.e.ui_rounded_rect(Rect::new(r.x, r.y, r.w * 0.45, r.h * 0.4), 1.5, color);
    ui.e.ui_rounded_rect(Rect::new(r.x, r.y + r.h * 0.2, r.w, r.h * 0.8), 2.0, color);
}

/// Dropping a dragged file on a folder moves it there.
fn drop_target(ed: &mut Editor, ui: &mut Ui, r: Rect, folder: &str) {
    let Some((dragged, _, true)) = ed.browser.drag.clone() else { return };
    if !r.contains(ui.mouse) || parent(&dragged) == folder || dragged == folder || folder.starts_with(&format!("{dragged}/")) {
        return;
    }
    ui.round_outline(r, theme::YELLOW);
    if ui.e.mouse_released(MouseButton::Left) {
        let to = join(folder, file_name(&dragged));
        ed.rename_path(&dragged, &to);
        ed.browser.drag = None;
    }
}

fn file_tiles(ed: &mut Editor, ui: &mut Ui, r: Rect) {
    // where we are
    let (crumbs, area) = r.cut_top(ROW + 4.0);
    let mut x = crumbs.x + 8.0;
    let mut path = String::new();
    let mut parts: Vec<(String, String)> = vec![(String::new(), ed.settings.name.clone())];
    for part in ed.browser.folder.split('/').filter(|p| !p.is_empty()) {
        path = join(&path, part);
        parts.push((path.clone(), part.to_string()));
    }
    for (i, (folder, name)) in parts.iter().enumerate() {
        if i > 0 {
            x += ui.text(Vec2::new(x, crumbs.y + 5.0), theme::TEXT_DIM, ">") + 6.0;
        }
        let w = ui.text_width(name) + 10.0;
        let b = Rect::new(x - 5.0, crumbs.y + 2.0, w, ROW - 2.0);
        if ui.hover(b) {
            ui.round(b, theme::HEADER);
        }
        if ui.pressed(b) {
            ed.browser.folder = folder.clone();
        }
        ui.text(Vec2::new(x, crumbs.y + 5.0), if i + 1 == parts.len() { theme::TEXT } else { theme::TEXT_DIM }, name);
        x += w + 4.0;
    }

    // what's in it: folders first, then files; a search looks everywhere
    let search = ed.browser.search.to_lowercase();
    let mut items: Vec<(String, bool)> = Vec::new();
    if search.is_empty() {
        let here = ed.browser.folder.clone();
        items.extend(ed.folders.iter().filter(|f| parent(f) == here).map(|f| (f.clone(), true)));
        items.extend(ed.files.iter().filter(|f| parent(f) == here).map(|f| (f.clone(), false)));
    } else {
        items.extend(ed.files.iter().filter(|f| file_name(f).to_lowercase().contains(&search)).map(|f| (f.clone(), false)));
    }

    let tile = ed.browser.tile;
    let cell = Vec2::new(tile + 12.0, tile + 34.0);
    let columns = ((area.w - 12.0) / cell.x).floor().max(1.0) as usize;
    let scroll = id("browser-files");
    let offset = ui.begin_scroll(scroll, area);
    let mut hovered_any = false;
    for (i, (path, is_folder)) in items.iter().enumerate() {
        let (col, row) = (i % columns, i / columns);
        let t = Rect::new(area.x + 8.0 + col as f32 * cell.x, area.y + 6.0 + row as f32 * cell.y - offset, cell.x - 4.0, cell.y - 4.0);
        if t.y + t.h < area.y || t.y > area.y + area.h {
            continue;
        }
        let hovered = ui.hover(t) && area.contains(ui.mouse);
        hovered_any |= hovered;
        let selected = ed.browser.selected.as_deref() == Some(path.as_str());
        if selected {
            ui.round(t, theme::ACCENT_DIM);
        } else if hovered {
            ui.round(t, theme::HEADER);
        }
        let icon = Rect::new(t.x + (t.w - tile) / 2.0 + 8.0, t.y + 6.0, tile - 16.0, tile - 16.0);
        if *is_folder {
            folder_icon(ui, icon.shrink(4.0));
        } else if path.to_lowercase().ends_with(".png") {
            match ed.sync.texture(ui.e, &ed.project, path, false) {
                Some(texture) => ui.e.ui_image(texture, icon, Vec4::ONE),
                None => file_icon(ui, icon, path),
            }
        } else {
            file_icon(ui, icon, path);
        }
        // the name, or the box to rename it
        let name_r = Rect::new(t.x + 2.0, icon.y + icon.h + 4.0, t.w - 4.0, ROW);
        let renaming = ed.browser.renaming.as_ref().is_some_and(|(p, _)| p == path);
        if renaming {
            let mut name = ed.browser.renaming.as_ref().unwrap().1.clone();
            let field = id(("rename", path));
            ui.text_field(field, name_r, &mut name);
            if !ui.s.typing() {
                // committed (Return / click away) or cancelled (Escape gives back the old name)
                let to = join(parent(path), name.trim());
                if !name.trim().is_empty() && to != *path {
                    ed.rename_path(path, &to);
                }
                ed.browser.renaming = None;
            } else if let Some(r) = &mut ed.browser.renaming {
                r.1 = name;
            }
        } else {
            ui.label_centered(name_r, theme::TEXT, file_name(path));
        }
        ui.tooltip(t, path);

        if ui.pressed(t) && area.contains(ui.mouse) {
            ed.browser.selected = Some(path.clone());
            ed.browser.drag = Some((path.clone(), ui.mouse, false));
            if ui.e.mouse_double_clicked() {
                ed.browser.drag = None;
                if *is_folder {
                    ed.browser.folder = path.clone();
                    ed.browser.search.clear();
                } else {
                    open_or_assign(ed, path);
                }
            }
        }
        if ui.right_clicked(t) {
            ed.browser.selected = Some(path.clone());
            ed.browser.menu_target = Some(path.clone());
            let items = ["Open", "Rename", "Duplicate", "Move to Trash", "Show in Finder"];
            ui.open_menu(id("file-menu-item"), Rect::new(ui.mouse.x, ui.mouse.y, 0.0, 0.0), items.map(String::from).to_vec(), 150.0);
        }
        if *is_folder {
            drop_target(ed, ui, t, path);
        }
    }
    let rows = items.len().div_ceil(columns);
    ui.end_scroll(scroll, area, rows as f32 * cell.y + 12.0);
    if items.is_empty() {
        let msg = if search.is_empty() { "This folder is empty. Right-click to make something." } else { "Nothing matches." };
        ui.label_centered(Rect::new(area.x, area.y + 20.0, area.w, ROW), theme::TEXT_DIM, msg);
    }

    // the empty space: right-click to make things, click to deselect
    if ui.right_clicked(area) && !hovered_any {
        ed.browser.menu_target = None;
        open_folder_menu(ui);
    }
    if ui.pressed(area) && !hovered_any {
        ed.browser.selected = None;
    }
    // F2 / Return renames the selected file, Delete trashes it
    if !ui.s.typing() && ed.browser.renaming.is_none() && area.contains(ui.mouse) {
        if let Some(sel) = ed.browser.selected.clone() {
            if ui.e.key_pressed(wrath_game_engine::Key::F2) {
                start_rename(ed, ui, &sel);
            }
        }
    }
}

fn file_icon(ui: &mut Ui, r: Rect, path: &str) {
    let (tag, color) = kind(path);
    let page = Rect::new(r.x + r.w * 0.12, r.y, r.w * 0.76, r.h);
    ui.e.ui_rounded_rect(page, 6.0, color.with_w(0.18));
    ui.e.ui_rounded_rect_outline(page, 6.0, 1.5, color.with_w(0.7));
    ui.label_centered(page, color, tag);
}

fn open_folder_menu(ui: &mut Ui) {
    let items = ["New Folder", "New Scene", "New Luau Script", "New Python Script", "New Rust Script", "Show in Finder", "Refresh"];
    ui.open_menu(id("folder-menu"), Rect::new(ui.mouse.x, ui.mouse.y, 0.0, 0.0), items.map(String::from).to_vec(), 170.0);
}

fn start_rename(ed: &mut Editor, ui: &mut Ui, path: &str) {
    ed.browser.renaming = Some((path.to_string(), file_name(path).to_string()));
    // start typing straight away, with the name selected
    ui.begin_typing(id(("rename", path)), file_name(path));
}

fn menus(ed: &mut Editor, ui: &mut Ui) {
    if let Some(i) = ui.menu_result(id("folder-menu")) {
        let folder = ed.browser.folder.clone();
        match i {
            0 => {
                let mut n = 1;
                let name = loop {
                    let name = if n == 1 { "New Folder".to_string() } else { format!("New Folder {n}") };
                    if !ed.project.join(join(&folder, &name)).exists() {
                        break name;
                    }
                    n += 1;
                };
                let rel = join(&folder, &name);
                match std::fs::create_dir_all(ed.project.join(&rel)) {
                    Ok(()) => {
                        ed.refresh_files();
                        ed.browser.selected = Some(rel.clone());
                        start_rename(ed, ui, &rel);
                    }
                    Err(e) => ed.log(crate::scripting::Level::Error, format!("Couldn't make the folder: {e}")),
                }
            }
            1 => {
                if let Some(rel) = ed.new_scene_in(&folder) {
                    ed.browser.selected = Some(rel.clone());
                    start_rename(ed, ui, &rel);
                }
            }
            2..=4 => {
                let language = [Language::Luau, Language::Python, Language::Rust][i - 2];
                if let Some(rel) = ed.new_script_in(language, "script", &folder) {
                    ed.browser.selected = Some(rel.clone());
                    start_rename(ed, ui, &rel);
                }
            }
            5 => {
                if let Err(e) = crate::editor::open_with_system(&ed.project.join(&folder)) {
                    ed.log(crate::scripting::Level::Error, e);
                }
            }
            _ => ed.refresh_files(),
        }
    }
    if let Some(i) = ui.menu_result(id("file-menu-item")) {
        let Some(path) = ed.browser.menu_target.clone() else { return };
        match i {
            0 => {
                if ed.folders.contains(&path) {
                    ed.browser.folder = path;
                } else {
                    open_or_assign(ed, &path);
                }
            }
            1 => start_rename(ed, ui, &path),
            2 => ed.duplicate_path(&path),
            3 => ed.browser.deleting = Some(path),
            _ => reveal(&ed.project.join(&path)),
        }
    }
    if ed.browser.renaming.as_ref().is_some_and(|(p, _)| !ui.s.typing() && !ed.files.contains(p) && !ed.folders.contains(p)) {
        ed.browser.renaming = None;
    }
}

/// Shows a file in Finder / Explorer.
pub fn reveal(path: &Path) {
    let _ = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn()
    };
}

/// Double-click: a scene opens, a script opens in VS Code, a texture or model goes on the
/// selected object.
pub fn open_or_assign(ed: &mut Editor, file: &str) {
    let lower = file.to_lowercase();
    if lower.ends_with(".png") || lower.ends_with(".obj") {
        let Some(e) = ed.selected.and_then(|s| ed.scene.get_mut(s)) else {
            ed.log(crate::scripting::Level::Warning, format!("Select an object first to give it {file}, or drag it into the view"));
            return;
        };
        if lower.ends_with(".png") {
            e.texture = Some(file.to_string());
        } else {
            e.shape = crate::scene::Shape::Model(file.to_string());
        }
        return;
    }
    ed.open_file(file);
}

fn drag_ghost(ed: &mut Editor, ui: &mut Ui) {
    let Some((path, start, moving)) = ed.browser.drag.clone() else { return };
    let moving = moving || (ui.mouse - start).length() > 6.0;
    ed.browser.drag = Some((path.clone(), start, moving));
    if moving {
        let name = file_name(&path);
        let w = ui.text_width(name) + 16.0;
        let r = Rect::new(ui.mouse.x + 12.0, ui.mouse.y + 6.0, w, ROW);
        ui.round(r, theme::ACCENT);
        ui.label_centered(r, theme::TEXT, name);
    }
}

/// "Move to Trash?" for the file or folder waiting in `deleting`.
pub fn confirm_delete(ed: &mut Editor, ui: &mut Ui, window: Rect) {
    let Some(path) = ed.browser.deleting.clone() else { return };
    ui.rect(window, Vec4::new(0.0, 0.0, 0.0, 0.5));
    let r = Rect::new(window.x + (window.w - 440.0) / 2.0, window.y + (window.h - 140.0) / 2.0, 440.0, 140.0);
    ui.e.ui_rounded_rect(r, 8.0, theme::PANEL);
    ui.label(Rect::new(r.x + 20.0, r.y + 18.0, r.w - 40.0, ROW), theme::TEXT, &format!("Move {} to the Trash?", file_name(&path)));
    ui.label(Rect::new(r.x + 20.0, r.y + 42.0, r.w - 40.0, ROW), theme::TEXT_DIM, "You can get it back from the Trash.");
    let y = r.y + r.h - 46.0;
    let w = (r.w - 52.0) / 2.0;
    if ui.button_colored(id("trash-yes"), Rect::new(r.x + 20.0, y, w, 30.0), "Move to Trash", Some(theme::RED.with_w(1.0) * 0.8)) {
        ed.trash_path(&path);
        ed.browser.deleting = None;
    }
    if ui.button(id("trash-no"), Rect::new(r.x + 32.0 + w, y, w, 30.0), "Cancel") || ui.e.key_pressed(wrath_game_engine::Key::ESCAPE) {
        ed.browser.deleting = None;
    }
}
