//! The Wrath editor: a scene editor for the Wrath engine, drawn with the engine itself.
//!
//!   wrath-editor [project folder]     edit a project (made if it doesn't exist)
//!   wrath-editor --play <project>     run a project's game without the editor
//!
//! A game made with Build is this same program next to a copy of the project; it notices the
//! project and plays it.

mod editor;
mod names;
mod panels;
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
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("../Resources/project"), dir.join("project")]
        .into_iter()
        .find(|p| p.join("game.json").exists())
}

fn default_project() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents").join("Wrath Projects").join("My Game")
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
        (args.first().map(PathBuf::from).unwrap_or_else(default_project), false)
    };
    let project = std::path::absolute(&project).unwrap_or(project);

    let title = if player {
        project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("Wrath".into())
    } else {
        "Wrath Editor".into()
    };
    let mut engine = Engine::new(&title, 1600, 960, Vec4::splat(0.25))?;
    engine.show_fps = false;
    engine.show_splash = player;

    let mut editor = editor::Editor::new(&mut engine, project.clone(), player)?;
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
