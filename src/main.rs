//! The Wrath editor: a scene editor for the Wrath engine, drawn with the engine itself.
//!
//!   wrath-editor                      the project screen: make or open a project
//!   wrath-editor [project folder]     edit a project (made if the folder is empty or missing)
//!   wrath-editor --play <project>     run a project's game without the editor
//!
//! A game made with Build is this same program next to a copy of the project; it notices the
//! project and plays it.

//on Windows, open as a window program, not a console one (the editor has its own console)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod browser;
mod character;
mod editor;
mod export;
mod dds;
mod emoji;
mod gui;
mod particles;
mod sounds;
mod hub;
mod names;
mod panels;
mod project;
#[cfg(feature = "roblox-import")]
mod roblox;
mod roblox_fonts;
mod roblox_materials;
#[cfg(feature = "roblox-import")]
mod roblox_sky;
#[cfg(feature = "roblox-import")]
mod roblox_mesh;
#[cfg(feature = "roblox-import")]
mod roblox_assets;
mod scene;
mod scripting;
mod shapes;
mod sync;
mod ui;
mod viewport;

use std::path::{Path, PathBuf};

use glam::Vec4;
use wrath_game_engine::Engine;

/// A built game keeps its project next to the program: in Resources/ for a Mac .app.
fn built_game() -> Option<PathBuf> {
    //in a browser the exported project is packed into the page's file system at /project
    if cfg!(target_os = "emscripten") {
        return Some(PathBuf::from("/project")).filter(|p| p.join("game.json").exists());
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("../Resources/project"), dir.join("project")]
        .into_iter()
        .find(|p| p.join("game.json").exists())
}

fn start_scene(project: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(project.join("game.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(project.join(value.get("scene")?.as_str()?))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (project, player) = if let Some(project) = built_game() {
        (project, true)
    } else if args.first().map(String::as_str) == Some("--play") {
        (PathBuf::from(args.get(1).ok_or("usage: wrath-editor --play <project folder>")?), true)
    } else {
        (args.first().map(PathBuf::from).unwrap_or_default(), false)
    };
    let project = std::path::absolute(&project).unwrap_or(project);
    let title = if player { project::ProjectSettings::load(&project).name } else { "Wrath".into() };
    let mut engine = Engine::new(&title, 1600, 960, Vec4::splat(0.25))?;
    engine.show_fps = false;
    engine.show_splash = player;

    //no project given: the editor starts on its project screen
    let given = (!project.as_os_str().is_empty() && project != std::path::absolute("").unwrap_or_default()).then(|| project.clone());
    let mut editor = editor::Editor::new(&mut engine, given, player)?;
    if player {
        if let Some(scene) = start_scene(&project) {
            editor.open_scene(scene);
        }
        editor.start_play();
    }
    //for testing: WRATH_SCREENSHOT=path.png:frames saves one frame and quits
    let shot = std::env::var("WRATH_SCREENSHOT").ok().and_then(|v| {
        let (path, frames) = v.rsplit_once(':')?;
        Some((path.to_string(), frames.parse::<u32>().ok()?))
    });
    if shot.is_some() {
        engine.set_vsync(false);
    }
    //for testing: WRATH_TEST=commands.txt runs editor commands, one per line (see `test_step`)
    let mut test: Vec<String> = std::env::var("WRATH_TEST").ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).rev().map(String::from).collect())
        .unwrap_or_default();
    if !test.is_empty() {
        engine.set_vsync(false);
    }
    let mut wait = 0u32;
    let mut frame = 0;
    engine.run(move |engine, dt| {
        FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let started = std::time::Instant::now();
        editor.frame(engine, dt);
        WORST.fetch_max(started.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        if wait > 0 {
            wait -= 1;
        } else if let Some(line) = test.pop() {
            wait = test_step(&mut editor, engine, &line);
            if wait == u32::MAX {
                test.push(line);
                wait = 0;
            }
        }
        frame += 1;
        if let Some((path, at)) = &shot {
            if frame == *at {
                engine.save_screenshot(path);
            } else if frame > *at {
                engine.quit();
            }
        }
    });
    Ok(())
}

/// Frames drawn so far, for the `mark` test command.
static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The slowest editor frame since the last `mark`, in microseconds (the editor's own work, not
/// waiting for the screen).
static WORST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static MARK: std::cell::Cell<Option<(std::time::Instant, u64)>> = const { std::cell::Cell::new(None) };
}

/// One line of a WRATH_TEST script; gives back how many frames to wait after it.
fn test_step(editor: &mut editor::Editor, engine: &mut Engine, line: &str) -> u32 {
    let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
    if line != "wait_play" && line != "wait_import" {
        println!("[test] {line}");
    }
    match command {
        "open" => editor.open_scene(editor.project.join(rest)),
        "select" => {
            let id = editor.scene.find_by_name(rest);
            editor.click_select(id, false);
        }
        "script" => {
            let (name, script) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Some(id) = editor.scene.find_by_name(name) {
                editor.scene.get_mut(id).unwrap().script = Some(script.to_string());
            }
        }
        "play" => editor.start_play(),
        "mark" => {
            //mark [label]: the average frame time since the last mark
            let frames = FRAMES.load(std::sync::atomic::Ordering::Relaxed);
            let now = std::time::Instant::now();
            if let Some((then, before)) = MARK.with(|m| m.replace(Some((now, frames)))) {
                let n = (frames - before).max(1);
                let ms = (now - then).as_secs_f64() * 1000.0 / n as f64;
                let worst = WORST.swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0;
                println!(
                    "[test] {rest}: {ms:.2} ms a frame over {n} frames, slowest {worst:.1} ms, {} scene copies",
                    editor.sync.full_updates
                );
            }
        }
        "drive" => {
            //drive <right> <forward> <jump 0/1> <turn x> <zoom steps>, or "drive" alone to let go
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            let at = |i: usize| n.get(i).copied().unwrap_or(0.0);
            if let Some(c) = editor.play.as_mut().and_then(|p| p.character.as_mut()) {
                c.forced = (!n.is_empty()).then(|| character::Controls {
                    walk: glam::Vec2::new(at(0), at(1)),
                    jump: at(2) > 0.0,
                    look: glam::Vec2::new(at(3), 0.0),
                    zoom: at(4),
                });
                println!("[test] character at {}", c.position);
            }
        }
        "tp" => {
            //tp x y z: put the play character there
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            if let (Some(p), [x, y, z]) = (editor.play.as_mut().and_then(|p| p.world.player.as_mut()), n.as_slice()) {
                p.teleport = Some(glam::Vec3::new(*x, *y, *z));
            }
        }
        "click" => {
            //click x y: the left mouse button at that point of the game view
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            if let [x, y] = n.as_slice() {
                crate::scripting::test_click(glam::Vec2::new(*x, *y));
            }
        }
        "wheel" => {
            //wheel x y turn: the mouse wheel, with the mouse at that point of the game view
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            if let [x, y, turn] = n.as_slice() {
                crate::scripting::test_wheel(glam::Vec2::new(*x, *y), *turn);
            }
        }
        "player" => {
            if let Some(p) = editor.play.as_ref().and_then(|p| p.world.player.as_ref()) {
                println!("[test] player at {} health {} walk {} respawn_in {:?} spawn {:?} time {}", p.position, p.health, p.walk_speed, p.respawn_in, p.spawn, editor.play.as_ref().unwrap().world.time);
            }
        }
        "import" => {
            editor.import_roblox(std::path::Path::new(rest));
        }
        "copy_paste" => {
            //copy_paste [into]: copies the selection and pastes it straight back (without the
            //system clipboard), as Cmd+C then Cmd+V (or Cmd+Shift+V) would
            let before = editor.scene.entities.len();
            let Some(text) = editor.copy_selected() else { println!("[test] nothing selected to copy"); return 1 };
            let from = editor.selected;
            let result = editor.paste(&text, rest == "into");
            let pasted = editor.selected.and_then(|id| editor.scene.get(id));
            println!(
                "[test] copied {} bytes, pasted {} objects ({result:?}); new main {:?} named {:?} under {:?} (copied from {from:?}), {} more selected",
                text.len(),
                editor.scene.entities.len() - before,
                editor.selected,
                pasted.map(|e| e.name.clone()),
                pasted.and_then(|e| e.parent),
                editor.also_selected.len()
            );
        }
        "box_select" => {
            //box_select x0 y0 x1 y1: what a drag-to-select box over that part of the window picks
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            if let [x0, y0, x1, y1] = n.as_slice() {
                editor.test_box_select(engine, wrath_game_engine::Rect::new(*x0, *y0, x1 - x0, y1 - y0));
            }
        }
        "light" => {
            //light <setting> <json value>: changes one of the scene's Lighting settings
            let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
            let mut settings = serde_json::to_value(&editor.scene.settings).unwrap_or_default();
            match serde_json::from_str::<serde_json::Value>(value) {
                Ok(v) if settings.get(key).is_some() => {
                    settings[key] = v;
                    match serde_json::from_value(settings) {
                        Ok(s) => editor.scene.settings = s,
                        Err(e) => println!("[test] {e}"),
                    }
                }
                _ => println!("[test] no setting {key} or bad value"),
            }
        }
        "lighting" => {
            editor.selected = None;
            editor.lighting_selected = true;
        }
        "stop" => editor.stop_play(),
        "wait" => return rest.parse().unwrap_or(1),
        "wait_import" => return if editor.import_job.is_some() { u32::MAX } else { 0 },
        "wait_play" => return if editor.play.is_none() && editor.compiling.is_some() { u32::MAX } else { 0 },
        "shot" => engine.save_screenshot(rest),
        "undo" | "redo" => {
            let before = (editor.scene.entities.len(), editor.can_undo(), editor.can_redo());
            if rest.is_empty() && line.starts_with("undo") { editor.undo() } else { editor.redo() }
            println!("[test] {line}: {} -> {} objects (could undo {}, redo {})", before.0, editor.scene.entities.len(), before.1, before.2);
        }
        "build" => editor.build_game(engine),
        "export" => {
            //export <mac|mac-intel|windows|linux> <folder>
            let (key, folder) = rest.split_once(' ').unwrap_or((rest, ""));
            match export::Platform::from_key(key) {
                Some(platform) => match export::run_blocking(editor.export_job(platform, folder.into())) {
                    Ok(path) => println!("[test] exported {}", path.display()),
                    Err(e) => println!("[test] export failed: {e}"),
                },
                None => println!("[test] unknown platform {key}"),
            }
        }
        "close" => editor.close_project(),
        "settings" => editor.settings_open = !editor.settings_open,
        "export_window" => editor.open_export(),
        "new_project" => {
            let (path, mode) = rest.rsplit_once(' ').unwrap_or((rest, "3d"));
            let path = std::path::Path::new(path);
            let mode = if mode == "2d" { scene::Mode::TwoD } else { scene::Mode::ThreeD };
            match project::create(path.parent().unwrap(), &project::folder_name(path), mode).and_then(|p| editor.open_project(p)) {
                Ok(()) => {}
                Err(e) => println!("[test] {e}"),
            }
        }
        "open_project" => {
            if let Err(e) = editor.open_project(std::path::PathBuf::from(rest)) {
                println!("[test] {e}");
            }
        }
        "move" => {
            if let Some(e) = editor.selected.and_then(|id| editor.scene.get_mut(id)) {
                e.transform.position.x += rest.parse::<f32>().unwrap_or(1.0);
            }
        }
        "camera" => {
            //camera <eye x y z> <target x y z>: the editor's view, looking from eye at target
            let n: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            if n.len() == 6 {
                let (eye, target) = (glam::Vec3::new(n[0], n[1], n[2]), glam::Vec3::new(n[3], n[4], n[5]));
                let d = target - eye;
                let c = &mut editor.camera;
                c.pivot = target;
                c.distance = d.length();
                c.yaw = d.z.atan2(d.x).to_degrees();
                c.pitch = (d.y / d.length().max(1e-3)).asin().to_degrees();
            }
        }
        "save" => editor.save(engine),
        "console" => {
            for l in &editor.console {
                println!("[console] {:?} {}", l.level, l.text);
            }
        }
        "quit" => engine.quit(),
        _ => println!("[test] unknown command"),
    }
    0
}
