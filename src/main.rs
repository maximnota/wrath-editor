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
mod editor;
mod export;
mod hub;
mod names;
mod panels;
mod project;
mod scene;
mod scripting;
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
        editor.frame(engine, dt);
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

/// One line of a WRATH_TEST script; gives back how many frames to wait after it.
fn test_step(editor: &mut editor::Editor, engine: &mut Engine, line: &str) -> u32 {
    let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
    if line != "wait_play" {
        println!("[test] {line}");
    }
    match command {
        "open" => editor.open_scene(editor.project.join(rest)),
        "select" => editor.selected = editor.scene.find_by_name(rest),
        "script" => {
            let (name, script) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Some(id) = editor.scene.find_by_name(name) {
                editor.scene.get_mut(id).unwrap().script = Some(script.to_string());
            }
        }
        "play" => editor.start_play(),
        "stop" => editor.stop_play(),
        "wait" => return rest.parse().unwrap_or(1),
        "wait_play" => return if editor.play.is_none() && editor.compiling.is_some() { u32::MAX } else { 0 },
        "shot" => engine.save_screenshot(rest),
        "undo" => editor.undo(),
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
        "move" => {
            if let Some(e) = editor.selected.and_then(|id| editor.scene.get_mut(id)) {
                e.transform.position.x += rest.parse::<f32>().unwrap_or(1.0);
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
