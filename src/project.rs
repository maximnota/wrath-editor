//! Projects: their settings file, making new ones from a template, the recent list, and asking
//! the system for a folder.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use serde::{Deserialize, Serialize};

use crate::editor::{load_scene, save_scene};
use crate::scene::{Mode, Scene};

pub const SETTINGS_FILE: &str = "project.json";

/// `project.json` in the project folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSettings {
    pub name: String,
    /// Every scene in the project is 2D or 3D.
    pub mode: Mode,
    /// The scene a built game starts with.
    pub start_scene: String,
    /// Where Export Game put it last, and for which system.
    pub export_folder: String,
    pub export_platform: Option<crate::export::Platform>,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self { name: "My Game".into(), mode: Mode::ThreeD, start_scene: "scenes/main.wscene".into(), export_folder: String::new(), export_platform: None }
    }
}

impl ProjectSettings {
    /// Reads the settings, or works them out for a project made before there was a settings file.
    pub fn load(project: &Path) -> Self {
        if let Some(settings) = std::fs::read_to_string(project.join(SETTINGS_FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            return settings;
        }
        let mut settings = Self { name: folder_name(project), ..Self::default() };
        if let Ok(scene) = load_scene(&project.join(&settings.start_scene)) {
            settings.mode = scene.settings.mode;
        }
        settings
    }

    pub fn save(&self, project: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(project.join(SETTINGS_FILE), text).map_err(|e| format!("Couldn't save the project settings: {e}"))
    }
}

pub fn folder_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Game".into())
}

/// A project folder has a settings file or a scenes folder.
pub fn is_project(path: &Path) -> bool {
    path.join(SETTINGS_FILE).is_file() || path.join("scenes").is_dir()
}

pub fn default_location() -> PathBuf {
    home().join("Documents").join("Wrath Projects")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Makes a new project folder from the 2D or 3D template; gives back its path.
pub fn create(location: &Path, name: &str, mode: Mode) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the project a name".into());
    }
    if name.contains(['/', '\\', ':']) {
        return Err("A project name can't have / \\ or : in it".into());
    }
    let path = location.join(name);
    if path.exists() && std::fs::read_dir(&path).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(format!("{} already exists and isn't empty", path.display()));
    }
    fill(&path, name, mode)?;
    Ok(path)
}

/// Writes the template files into `path`.
pub fn fill(path: &Path, name: &str, mode: Mode) -> Result<(), String> {
    for dir in ["scenes", "scripts", "assets"] {
        std::fs::create_dir_all(path.join(dir)).map_err(|e| format!("Couldn't make {}: {e}", path.join(dir).display()))?;
    }
    let write = |rel: &str, text: &str| std::fs::write(path.join(rel), text).map_err(|e| format!("Couldn't write {rel}: {e}"));
    let mut scene = match mode {
        Mode::ThreeD => Scene::new_3d(),
        Mode::TwoD => Scene::new_2d(),
    };
    match mode {
        Mode::ThreeD => {
            write("scripts/spin.luau", include_str!("scripting/templates/spin.luau"))?;
            if let Some(cube) = scene.entities.iter_mut().find(|e| e.name == "Cube") {
                cube.script = Some("scripts/spin.luau".into());
            }
        }
        Mode::TwoD => {
            write("scripts/platformer.luau", include_str!("scripting/templates/platformer.luau"))?;
            if let Some(player) = scene.entities.iter_mut().find(|e| e.name == "Player") {
                player.script = Some("scripts/platformer.luau".into());
            }
        }
    }
    save_scene(&path.join("scenes").join("main.wscene"), &scene)?;
    write("README.txt", include_str!("scripting/templates/project_readme.txt"))?;
    ProjectSettings { name: name.to_string(), mode, ..Default::default() }.save(path)
}

// ---- recently opened projects, in ~/.wrath/recent.json ----

fn recent_file() -> PathBuf {
    home().join(".wrath").join("recent.json")
}

/// Projects opened before, newest first, then any others in the default folder.
pub fn recent() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_to_string(recent_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<PathBuf>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| is_project(p))
        .collect();
    if let Ok(entries) = std::fs::read_dir(default_location()) {
        let mut others: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_project(p) && !list.contains(p)).collect();
        others.sort();
        list.extend(others);
    }
    list
}

pub fn remember(project: &Path) {
    let mut list: Vec<PathBuf> = std::fs::read_to_string(recent_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    list.retain(|p| p != project);
    list.insert(0, project.to_path_buf());
    list.truncate(12);
    if let Some(dir) = recent_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(recent_file(), text);
    }
}

pub fn forget(project: &Path) {
    let mut list: Vec<PathBuf> = std::fs::read_to_string(recent_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.retain(|p| p != project);
    if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(recent_file(), text);
    }
}

/// Shows the system's "choose a folder" window without stopping the editor; the answer comes
/// back later (None if it was cancelled or there's no such window on this system).
pub fn pick_folder(prompt: &str) -> Receiver<Option<PathBuf>> {
    pick(prompt, None)
}

/// Like `pick_folder`, for a Roblox place file (.rbxl or .rbxlx).
pub fn pick_roblox_place(prompt: &str) -> Receiver<Option<PathBuf>> {
    pick(prompt, Some(&["rbxl", "rbxlx"]))
}

/// The system's "choose a folder" window, or "choose a file" with these extensions.
fn pick(prompt: &str, extensions: Option<&'static [&'static str]>) -> Receiver<Option<PathBuf>> {
    let (send, receive) = mpsc::channel();
    let prompt = prompt.replace('"', "'");
    std::thread::spawn(move || {
        let output = if cfg!(target_os = "macos") {
            let choose = match extensions {
                Some(ext) => {
                    let types: Vec<String> = ext.iter().map(|e| format!("\"{e}\"")).collect();
                    format!("choose file with prompt \"{prompt}\" of type {{{}}}", types.join(", "))
                }
                None => format!("choose folder with prompt \"{prompt}\""),
            };
            std::process::Command::new("osascript").args(["-e", &format!("POSIX path of ({choose})")]).output()
        } else if cfg!(target_os = "windows") {
            let dialog = match extensions {
                Some(ext) => {
                    let filter: Vec<String> = ext.iter().map(|e| format!("*.{e}")).collect();
                    format!(
                        "$d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = \"{prompt}\"; $d.Filter = 'Roblox places|{}'; if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}",
                        filter.join(";")
                    )
                }
                None => format!("$d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = \"{prompt}\"; if ($d.ShowDialog() -eq 'OK') {{ $d.SelectedPath }}"),
            };
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &format!("Add-Type -AssemblyName System.Windows.Forms; {dialog}")])
                .output()
        } else {
            let mut args = vec!["--file-selection".to_string(), "--title".into(), prompt.clone()];
            match extensions {
                Some(ext) => {
                    let filter: Vec<String> = ext.iter().map(|e| format!("*.{e}")).collect();
                    args.push(format!("--file-filter=Roblox places | {}", filter.join(" ")));
                }
                None => args.push("--directory".into()),
            }
            std::process::Command::new("zenity").args(&args).output()
        };
        let path = output
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| PathBuf::from(s.trim_end_matches('/')));
        let _ = send.send(path);
    });
    receive
}
