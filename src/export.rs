//! File → Export Game: packs the project with a player for macOS, Windows or Linux into a folder
//! you choose.
//!
//! The editor itself is the player (it runs a game when it finds one next to it). For this
//! computer that's just a copy of the running editor. For the other systems the player is
//! compiled from the editor's source: with rustup's stable toolchain for an Intel Mac, plus MinGW
//! for Windows, and inside Docker for Linux. Python isn't in those players, since each would need
//! that system's Python to build against.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use wrath_game_engine::Rect;

use crate::editor::Editor;
use crate::scripting::Level;
use crate::ui::{id, theme, Ui, ROW};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    MacArm,
    MacIntel,
    Windows,
    Linux,
    Web,
}

impl Platform {
    pub const ALL: [Platform; 5] = [Platform::MacArm, Platform::MacIntel, Platform::Windows, Platform::Linux, Platform::Web];

    pub fn label(self) -> &'static str {
        match self {
            Platform::MacArm => "macOS (Apple Silicon)",
            Platform::MacIntel => "macOS (Intel)",
            Platform::Windows => "Windows",
            Platform::Linux => "Linux",
            Platform::Web => "Web (WebGL)",
        }
    }

    /// The short name the `export` test command takes.
    pub fn key(self) -> &'static str {
        match self {
            Platform::MacArm => "mac",
            Platform::MacIntel => "mac-intel",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
            Platform::Web => "web",
        }
    }

    pub fn from_key(key: &str) -> Option<Platform> {
        Platform::ALL.into_iter().find(|p| p.key() == key)
    }

    fn target(self) -> &'static str {
        match self {
            Platform::MacArm => "aarch64-apple-darwin",
            Platform::MacIntel => "x86_64-apple-darwin",
            Platform::Windows => "x86_64-pc-windows-gnu",
            Platform::Linux => "x86_64-unknown-linux-gnu",
            Platform::Web => "wasm32-unknown-emscripten",
        }
    }

    /// The system the editor is running on, if it's one of these.
    pub fn host() -> Option<Platform> {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Platform::MacArm)
        } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            Some(Platform::MacIntel)
        } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(Platform::Windows)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Platform::Linux)
        } else {
            None
        }
    }

    fn is_mac(self) -> bool {
        matches!(self, Platform::MacArm | Platform::MacIntel)
    }

    fn library_name(self) -> &'static str {
        match self {
            Platform::Windows => "wrath_scripts.dll",
            Platform::Linux | Platform::Web => "libwrath_scripts.so",
            _ => "libwrath_scripts.dylib",
        }
    }

    /// What exporting for this system needs, and whether it's here.
    fn check(self) -> Result<String, String> {
        if Platform::host() == Some(self) {
            return Ok("This computer".into());
        }
        if source_dir().is_none() {
            return Err("Needs the editor's source code on this computer".into());
        }
        if find_tool("rustup").is_none() {
            return Err("Needs Rust from rustup.rs".into());
        }
        match self {
            Platform::MacArm | Platform::MacIntel if !cfg!(target_os = "macos") => Err("Can only be made on a Mac".into()),
            Platform::MacArm | Platform::MacIntel => Ok("Compiled here with Rust".into()),
            Platform::Windows if find_tool("x86_64-w64-mingw32-gcc").is_none() => Err("Needs MinGW (brew install mingw-w64)".into()),
            Platform::Windows => Ok("Compiled here with Rust and MinGW".into()),
            Platform::Linux if find_tool("docker").is_none() => Err("Needs Docker Desktop".into()),
            Platform::Linux => Ok("Compiled in Docker (Docker must be running)".into()),
            Platform::Web if emscripten_dir().is_none() => Err("Needs Emscripten (brew install emscripten)".into()),
            Platform::Web => Ok("Compiled here with Emscripten; Luau scripts only".into()),
        }
    }
}

// ---- the window ----

pub struct ExportWindow {
    pub open: bool,
    platform: Platform,
    folder: String,
    checks: Vec<Result<String, String>>,
    job: Option<Receiver<Message>>,
    started: Instant,
    lines: Vec<String>,
    result: Option<Result<PathBuf, String>>,
    picking: Option<Receiver<Option<PathBuf>>>,
}

impl Default for ExportWindow {
    fn default() -> Self {
        Self {
            open: false,
            platform: Platform::host().unwrap_or(Platform::Windows),
            folder: String::new(),
            checks: Vec::new(),
            job: None,
            started: Instant::now(),
            lines: Vec::new(),
            result: None,
            picking: None,
        }
    }
}

impl ExportWindow {
    pub fn show(&mut self, ed_project: &Path, settings: &crate::project::ProjectSettings) {
        self.open = true;
        if self.job.is_none() {
            self.result = None;
            self.lines.clear();
        }
        self.platform = settings.export_platform.or(Platform::host()).unwrap_or(Platform::Windows);
        self.folder = if settings.export_folder.trim().is_empty() {
            ed_project.join("build").to_string_lossy().into_owned()
        } else {
            settings.export_folder.clone()
        };
        self.checks = Platform::ALL.iter().map(|p| p.check()).collect();
    }

    /// Picks up messages from an export running in the background.
    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        let job = self.job.as_ref()?;
        let mut finished = None;
        while let Ok(message) = job.try_recv() {
            match message {
                Message::Line(line) => self.lines.push(line),
                Message::Done(result) => finished = Some(result),
            }
        }
        if let Some(result) = &finished {
            self.job = None;
            self.result = Some(result.clone());
        }
        finished
    }
}

pub enum Message {
    Line(String),
    Done(Result<PathBuf, String>),
}

/// Everything an export needs, gathered on the main thread.
pub struct Job {
    pub platform: Platform,
    pub folder: PathBuf,
    pub project: PathBuf,
    pub name: String,
    pub start_scene: String,
    pub rust_scripts: Vec<String>,
    pub uses_python: bool,
}

pub fn start(job: Job) -> Receiver<Message> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let result = run(&job, &send);
        let _ = send.send(Message::Done(result));
    });
    receive
}

pub fn window(ed: &mut Editor, ui: &mut Ui, window: Rect) {
    if let Some(result) = ed.export.poll() {
        match result {
            Ok(path) => ed.log(Level::Info, format!("Exported {}", path.display())),
            Err(e) => ed.log(Level::Error, format!("Export failed: {e}")),
        }
    }
    let x = &mut ed.export;
    if let Some(picking) = &x.picking {
        if let Ok(answer) = picking.try_recv() {
            if let Some(path) = answer {
                x.folder = path.to_string_lossy().into_owned();
            }
            x.picking = None;
        }
    }

    ui.rect(Rect::new(window.x, window.y + crate::editor::TOOLBAR, window.w, window.h - crate::editor::TOOLBAR), glam::Vec4::new(0.0, 0.0, 0.0, 0.45));
    let w = 560.0f32.min(window.w - 40.0);
    let h = 620.0f32.min(window.h - crate::editor::TOOLBAR - 40.0);
    let r = Rect::new(window.x + (window.w - w) / 2.0, window.y + crate::editor::TOOLBAR + 20.0, w, h);
    let body = crate::panels::panel(ui, r, "Export Game");
    ui.outline(r, theme::BORDER);
    let close = Rect::new(r.x + r.w - 28.0, r.y + 3.0, 24.0, 20.0);
    if ui.button(id("export-close"), close, "x") || (ui.e.key_pressed(wrath_game_engine::Key::ESCAPE) && !ui.s.typing()) {
        x.open = false;
    }

    let cx = body.x + 14.0;
    let cw = body.w - 28.0;
    let mut y = body.y + 10.0;
    let busy = x.job.is_some();

    ui.label(Rect::new(cx, y, cw, ROW), theme::TEXT_DIM, "Platform");
    y += ROW + 2.0;
    let half = (cw - 8.0) / 2.0;
    for (i, platform) in Platform::ALL.into_iter().enumerate() {
        let b = Rect::new(cx + (i % 2) as f32 * (half + 8.0), y + (i / 2) as f32 * 58.0, half, 50.0);
        let check = x.checks.get(i).cloned().unwrap_or(Err(String::new()));
        let on = x.platform == platform;
        if ui.toggle(id(("export-platform", i)), Rect::new(b.x, b.y, b.w, 28.0), platform.label(), on) && !busy {
            x.platform = platform;
        }
        let (color, text) = match &check {
            Ok(t) => (theme::TEXT_DIM, t.as_str()),
            Err(t) => (theme::RED, t.as_str()),
        };
        ui.label(Rect::new(b.x + 4.0, b.y + 30.0, b.w - 8.0, 20.0), color, text);
    }
    y += Platform::ALL.len().div_ceil(2) as f32 * 58.0 + 8.0;

    ui.label(Rect::new(cx, y, cw, ROW), theme::TEXT_DIM, "Put it in");
    y += ROW + 2.0;
    let (field, choose) = Rect::new(cx, y, cw, ROW + 4.0).cut_left(cw - 100.0);
    ui.text_field(id("export-folder"), field, &mut x.folder);
    if ui.button(id("export-choose"), Rect::new(choose.x + 6.0, choose.y, choose.w - 6.0, choose.h), "Choose...") && x.picking.is_none() {
        x.picking = Some(crate::project::pick_folder("Where should the exported game go?"));
    }
    y += ROW + 10.0;
    let name = game_name(&ed.settings.name, &ed.project);
    let made = if x.platform.is_mac() {
        format!("{name}.app")
    } else if x.platform == Platform::Web {
        format!("{name}{}index.html (put the folder on any web host)", std::path::MAIN_SEPARATOR)
    } else {
        format!("{name}{}", std::path::MAIN_SEPARATOR)
    };
    ui.label(Rect::new(cx, y, cw, ROW), theme::TEXT_DIM, &format!("Makes {made} in that folder."));
    y += ROW + 10.0;

    let ready = x.checks.get(Platform::ALL.iter().position(|p| *p == x.platform).unwrap_or(0)).is_some_and(|c| c.is_ok());
    let export = Rect::new(cx, y, cw, ROW + 12.0);
    let label = if busy { format!("Exporting... {}s", x.started.elapsed().as_secs()) } else { format!("Export for {}", x.platform.label()) };
    let clicked = ui.button_colored(id("export-go"), export, &label, Some(if ready && !busy { theme::ACCENT } else { theme::BUTTON }));
    y += ROW + 22.0;

    //what's happening, newest at the bottom
    let log = Rect::new(cx, y, cw, body.y + body.h - y - 48.0);
    ui.round(log, theme::BG);
    let fit = ((log.h - 8.0) / 20.0).max(0.0) as usize;
    let mut lines: Vec<(glam::Vec4, String)> = x.lines.iter().map(|l| (theme::TEXT_DIM, l.clone())).collect();
    match &x.result {
        Some(Ok(path)) => lines.push((theme::GREEN, format!("Done: {}", path.display()))),
        Some(Err(e)) => lines.extend(e.lines().map(|l| (theme::RED, l.to_string()))),
        None => {}
    }
    ui.clip(Some(log));
    for (i, (color, line)) in lines.iter().skip(lines.len().saturating_sub(fit)).enumerate() {
        ui.label(Rect::new(log.x + 8.0, log.y + 4.0 + i as f32 * 20.0, log.w - 16.0, 20.0), *color, line);
    }
    ui.clip(None);
    let bottom = Rect::new(cx, body.y + body.h - 38.0, 170.0, ROW + 4.0);
    if let Some(Ok(path)) = &x.result {
        if ui.button(id("export-reveal"), bottom, "Show in Finder") {
            crate::browser::reveal(path);
        }
        //a web game has to come from a web server (browsers won't load .wasm from a file)
        if path.join("index.html").is_file() {
            let play = Rect::new(bottom.x + bottom.w + 8.0, bottom.y, 170.0, bottom.h);
            if ui.button(id("export-play-web"), play, "Play in Browser") {
                match serve(path) {
                    Ok(url) => {
                        let _ = crate::editor::open_with_system(Path::new(&url));
                    }
                    Err(e) => x.lines.push(format!("Couldn't start the web server: {e}")),
                }
            }
        }
    }

    if clicked && ready && !busy {
        let (platform, folder) = (x.platform, x.folder.trim().to_string());
        ed.settings.export_folder = folder.clone();
        ed.settings.export_platform = Some(platform);
        ed.save_settings();
        let job = ed.export_job(platform, PathBuf::from(folder));
        let x = &mut ed.export;
        x.lines.clear();
        x.result = None;
        x.started = Instant::now();
        x.job = Some(start(job));
    }
}

/// The project's name, made safe to use as a file name.
pub fn game_name(name: &str, project: &Path) -> String {
    let name: String = name.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    if name.trim().is_empty() { crate::project::folder_name(project) } else { name.trim().to_string() }
}

// ---- doing it ----

fn run(job: &Job, send: &Sender<Message>) -> Result<PathBuf, String> {
    let say = |s: String| {
        let _ = send.send(Message::Line(s));
    };
    //before any building: the game mustn't land on top of the project
    safe_output(&output_path(job), &job.project)?;
    let host = Platform::host() == Some(job.platform);
    if job.platform == Platform::Web && job.uses_python {
        return Err("This game uses Python scripts, which can't run in a browser. Use Luau for web games.".into());
    }
    if !host && job.uses_python {
        return Err(format!(
            "This game uses Python scripts, which can only be exported for this computer ({}).\nUse Luau or Rust scripts to export for other systems.",
            Platform::host().map(Platform::label).unwrap_or("this system")
        ));
    }
    job.platform.check()?;
    if job.platform == Platform::Web {
        if !job.rust_scripts.is_empty() {
            return Err("This game uses Rust scripts, which can't run in a browser yet. Use Luau for web games.".into());
        }
        std::fs::create_dir_all(&job.folder).map_err(|e| format!("Couldn't make {}: {e}", job.folder.display()))?;
        let (js, wasm) = build_web_player(&say)?;
        say("Putting the game together...".into());
        return package_web(job, &js, &wasm);
    }
    std::fs::create_dir_all(&job.folder).map_err(|e| format!("Couldn't make {}: {e}", job.folder.display()))?;

    //the player: built small and fast with no editor extras, unless the game needs this
    //editor's Python (or the editor's source isn't here to build from)
    let (player, extras) = if host && (job.uses_python || source_dir().is_none()) {
        if cfg!(debug_assertions) {
            say("This editor is a debug build, so the game will be big and slow; export from a release build (cargo run --release) for a proper one.".into());
        }
        (std::env::current_exe().map_err(|e| e.to_string())?, Vec::new())
    } else {
        build_player(job.platform, &say)?
    };

    //Rust scripts, compiled for that system
    let scripts = if job.rust_scripts.is_empty() {
        None
    } else {
        say("Compiling the Rust scripts...".into());
        Some(build_scripts(job, host)?)
    };

    say("Putting the game together...".into());
    let out = package(job, &player, &extras, scripts.as_deref())?;
    if host && job.uses_python {
        say("This game uses Python, so the computer that runs it needs Python installed.".into());
    }
    Ok(out)
}

/// The folder the editor was compiled from, if it's still here (the players are built from it).
fn source_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dir.join("Cargo.toml").is_file().then_some(dir)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Where tools usually are; an app started from Finder doesn't get the shell's PATH.
fn search_path() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/Applications/Docker.app/Contents/Resources/bin"] {
        dirs.push(PathBuf::from(extra));
    }
    dirs.push(home().join("emsdk").join("upstream").join("emscripten"));
    dirs.push(home().join(".cargo").join("bin"));
    dirs
}

fn find_tool(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    search_path().into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

fn path_env() -> std::ffi::OsString {
    std::env::join_paths(search_path()).unwrap_or_default()
}

/// Runs a command; gives back its output, or the end of its errors.
fn run_command(command: &mut Command) -> Result<String, String> {
    let output = command.env("PATH", path_env()).output().map_err(|e| format!("Couldn't run {:?}: {e}", command.get_program()))?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        Ok(text)
    } else {
        let errors: Vec<&str> = text.lines().filter(|l| l.contains("error") || l.contains("Error")).collect();
        let shown = if errors.is_empty() { text.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>() } else { errors.into_iter().take(12).collect() };
        Err(shown.join("\n"))
    }
}

/// rustup's stable toolchain with `target` added; gives back its cargo and rustc.
fn toolchain(target: &str, say: &dyn Fn(String)) -> Result<(PathBuf, PathBuf), String> {
    let rustup = find_tool("rustup").ok_or("Exporting for other systems needs Rust from https://rustup.rs")?;
    let sysroot = match run_command(Command::new(&rustup).args(["run", "stable", "rustc", "--print", "sysroot"])) {
        Ok(s) => s,
        Err(_) => {
            say("Installing Rust's stable toolchain (once)...".into());
            run_command(Command::new(&rustup).args(["toolchain", "install", "stable", "--profile", "minimal"]))?;
            run_command(Command::new(&rustup).args(["run", "stable", "rustc", "--print", "sysroot"]))?
        }
    };
    let sysroot = PathBuf::from(sysroot.trim());
    let installed = run_command(Command::new(&rustup).args(["target", "list", "--installed", "--toolchain", "stable"])).unwrap_or_default();
    if !installed.lines().any(|l| l.trim() == target) {
        say(format!("Adding Rust's {target} target (once)..."));
        run_command(Command::new(&rustup).args(["target", "add", "--toolchain", "stable", target]))?;
    }
    let exe = |n: &str| sysroot.join("bin").join(if cfg!(windows) { format!("{n}.exe") } else { n.to_string() });
    Ok((exe("cargo"), exe("rustc")))
}

/// A cargo command for `platform`, set up to cross-compile from here.
fn cross_cargo(platform: Platform, dir: &Path, say: &dyn Fn(String)) -> Result<Command, String> {
    let (cargo, rustc) = toolchain(platform.target(), say)?;
    let mut command = Command::new(cargo);
    command.current_dir(dir).env("RUSTC", rustc);
    if platform == Platform::Windows {
        let gcc = find_tool("x86_64-w64-mingw32-gcc").ok_or("Exporting for Windows needs MinGW: brew install mingw-w64")?;
        command.env("CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER", gcc);
        //fermium links SDL by its MSVC name; sdl_alias holds MinGW's build under that name
        command.env("RUSTFLAGS", format!("-L {}", sdl_alias().display()));
    }
    Ok(command)
}

fn players_dir() -> PathBuf {
    home().join(".wrath").join("players")
}

fn sdl_alias() -> PathBuf {
    players_dir().join("sdl-alias")
}

/// Compiles the editor for `platform` (without Python); gives back the player and any files
/// that must sit next to it.
fn build_player(platform: Platform, say: &dyn Fn(String)) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let source = source_dir().ok_or("Exporting for other systems needs the editor's source code on this computer")?;
    if platform == Platform::Linux {
        return Ok((build_in_docker(&source, say)?, Vec::new()));
    }
    say(format!("Compiling the {} player (the first time takes a few minutes)...", platform.label()));
    let target_dir = players_dir().join("target");
    let build = |say: &dyn Fn(String)| -> Result<String, String> {
        run_command(
            cross_cargo(platform, &source, say)?
                .args(["build", "--profile", PROFILE, "--no-default-features", "--target", platform.target(), "--target-dir"])
                .arg(&target_dir),
        )
    };
    if let Err(e) = build(say) {
        if !(platform == Platform::Windows && e.contains("SDL2-static")) {
            return Err(e);
        }
        //first Windows build: SDL is built now, so give it the name fermium looks for and go again
        let built = std::fs::read_dir(target_dir.join(platform.target()).join(PROFILE).join("build"))
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|d| d.path().join("out").join("lib").join("libSDL2.a"))
            .find(|p| p.is_file() && p.to_string_lossy().contains("fermium"))
            .ok_or_else(|| format!("SDL didn't build for Windows:\n{e}"))?;
        std::fs::create_dir_all(sdl_alias()).map_err(|e| e.to_string())?;
        std::fs::copy(built, sdl_alias().join("libSDL2-static.a")).map_err(|e| e.to_string())?;
        build(say)?;
    }
    let exe = if platform == Platform::Windows { "wrath-editor.exe" } else { "wrath-editor" };
    let player = target_dir.join(platform.target()).join(PROFILE).join(exe);
    let extras = if platform == Platform::Windows { mingw_dlls()? } else { Vec::new() };
    Ok((player, extras))
}

/// The MinGW runtime the Windows player needs (Luau is C++).
fn mingw_dlls() -> Result<Vec<PathBuf>, String> {
    let gcc = find_tool("x86_64-w64-mingw32-gcc").ok_or("MinGW isn't installed")?;
    let lib = run_command(Command::new(&gcc).arg("-print-file-name=libstdc++-6.dll"))?;
    let lib = PathBuf::from(lib.trim());
    let dirs = [lib.parent().map(Path::to_path_buf).unwrap_or_default(), lib.parent().and_then(Path::parent).map(|p| p.join("bin")).unwrap_or_default()];
    ["libstdc++-6.dll", "libgcc_s_seh-1.dll", "libwinpthread-1.dll"]
        .iter()
        .map(|name| dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()).ok_or_else(|| format!("Couldn't find MinGW's {name}")))
        .collect()
}

const LINUX_IMAGE: &str = "wrath-linux-builder";
const LINUX_DOCKERFILE: &str = "FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends cmake libx11-dev libxext-dev libxrandr-dev \
    libxcursor-dev libxi-dev libxss-dev libxfixes-dev libxinerama-dev libwayland-dev libxkbcommon-dev \
    libegl1-mesa-dev libgl1-mesa-dev libasound2-dev libpulse-dev libdbus-1-dev libudev-dev && rm -rf /var/lib/apt/lists/*
";

/// The Linux build image, made once: Rust plus the headers SDL and audio need.
fn linux_image(docker: &Path, say: &dyn Fn(String)) -> Result<(), String> {
    run_command(Command::new(docker).arg("info")).map_err(|_| "Docker isn't running: open Docker Desktop and try again".to_string())?;
    if run_command(Command::new(docker).args(["image", "inspect", LINUX_IMAGE])).is_ok() {
        return Ok(());
    }
    say("Setting up Docker for Linux builds (once, a few minutes)...".into());
    let dir = players_dir().join("docker");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("Dockerfile"), LINUX_DOCKERFILE).map_err(|e| e.to_string())?;
    run_command(Command::new(docker).args(["build", "--platform", "linux/amd64", "-t", LINUX_IMAGE]).arg(&dir))?;
    Ok(())
}

fn docker_run(docker: &Path, mounts: &[(PathBuf, &str)], script: &str) -> Result<String, String> {
    let mut command = Command::new(docker);
    command.args(["run", "--rm", "--platform", "linux/amd64", "-v", "wrath-cargo-registry:/usr/local/cargo/registry"]);
    for (host, inside) in mounts {
        command.arg("-v").arg(format!("{}:{inside}", host.display()));
    }
    command.args([LINUX_IMAGE, "bash", "-c", script]);
    run_command(&mut command)
}

fn build_in_docker(source: &Path, say: &dyn Fn(String)) -> Result<PathBuf, String> {
    let docker = find_tool("docker").ok_or("Exporting for Linux needs Docker Desktop")?;
    linux_image(&docker, say)?;
    say("Compiling the Linux player in Docker (the first time takes a while)...".into());
    //the editor's folder and its neighbours, so a local engine checkout next to it is found too
    let parent = source.parent().ok_or("The editor's source has no parent folder")?;
    let name = source.file_name().ok_or("Odd source folder")?.to_string_lossy();
    let out = players_dir().join("linux");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    docker_run(
        &docker,
        &[(parent.to_path_buf(), "/src"), (out.clone(), "/out")],
        &format!("set -e; cd '/src/{name}'; CARGO_TARGET_DIR=/out/target cargo build --profile player --no-default-features; cp /out/target/player/wrath-editor /out/wrath-player"),
    )?;
    Ok(out.join("wrath-player"))
}

// ---- the web ----

/// Emscripten's own folder (emcc and tools/file_packager.py are in it), from Homebrew or emsdk.
fn emscripten_dir() -> Option<PathBuf> {
    let emcc = find_tool("emcc")?;
    //Homebrew's emcc is a small script in bin/ that runs the real one from libexec/
    let real = std::fs::canonicalize(&emcc).unwrap_or(emcc);
    let dir = real.parent()?.to_path_buf();
    if dir.join("tools").join("file_packager.py").is_file() {
        return Some(dir);
    }
    let libexec = dir.parent()?.join("libexec");
    libexec.join("tools").join("file_packager.py").is_file().then_some(libexec)
}

/// Compiles the player for the browser; gives back its .js and .wasm.
fn build_web_player(say: &dyn Fn(String)) -> Result<(PathBuf, PathBuf), String> {
    let source = source_dir().ok_or("Exporting for the web needs the editor's source code on this computer")?;
    emscripten_dir().ok_or("Exporting for the web needs Emscripten: brew install emscripten")?;
    say("Compiling the web player (the first time takes a few minutes)...".into());
    //fermium asks sdl2-config how to link SDL2; Emscripten's port is just -lSDL2
    let fake = players_dir().join("web-bin");
    std::fs::create_dir_all(&fake).map_err(|e| e.to_string())?;
    std::fs::write(fake.join("sdl2-config"), "#!/bin/sh\necho -lSDL2\n").map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(fake.join("sdl2-config"), std::fs::Permissions::from_mode(0o755));
    }
    let target_dir = players_dir().join("target");
    let mut command = cross_cargo(Platform::Web, &source, say)?;
    command.args(["build", "--profile", PROFILE, "--no-default-features", "--target", Platform::Web.target(), "--target-dir"]).arg(&target_dir);
    let path = std::env::join_paths(std::iter::once(fake).chain(search_path())).unwrap_or_default();
    let output = command.env("PATH", path).output().map_err(|e| format!("Couldn't run cargo: {e}"))?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let errors: Vec<&str> = text.lines().filter(|l| l.contains("error")).take(12).collect();
        return Err(if errors.is_empty() { text.lines().rev().take(12).collect::<Vec<_>>().join("\n") } else { errors.join("\n") });
    }
    let out = target_dir.join(Platform::Web.target()).join(PROFILE);
    //newer Emscripten names the .wasm after the crate (wrath_editor), older after the binary
    let wasm = ["wrath_editor.wasm", "wrath-editor.wasm"].iter().map(|n| out.join(n)).find(|p| p.is_file())
        .ok_or_else(|| format!("The web build made no .wasm file in {}", out.display()))?;
    Ok((out.join("wrath-editor.js"), wasm))
}

const WEB_PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{name}</title>
<style>
  html, body { margin: 0; height: 100%; background: #111; overflow: hidden; }
  canvas { display: block; width: 100vw; height: 100vh; outline: none; }
  #status { position: fixed; inset: 0; display: flex; align-items: center; justify-content: center;
            color: #ccc; font: 16px system-ui, sans-serif; pointer-events: none; }
</style>
</head>
<body>
<canvas id="canvas" tabindex="0" oncontextmenu="event.preventDefault()"></canvas>
<div id="status">Loading {name}...</div>
<script>
  //not "status": that's the browser's own window.status, which is always text
  var status_box = document.getElementById("status");
  var canvas = document.getElementById("canvas");
  canvas.addEventListener("click", function () { canvas.focus(); });
  var Module = {
    canvas: canvas,
    print: function (text) { console.log(text); },
    printErr: function (text) { console.error(text); },
    setStatus: function (text) { if (Module.stuck) return; status_box.textContent = text; status_box.style.display = text ? "flex" : "none"; },
    monitorRunDependencies: function (left) { if (left === 0) Module.setStatus(""); },
  };
  window.onerror = function () { Module.setStatus("Something went wrong; see the browser's console."); };
  //browsers won't load a game's files from a page opened straight from the disk
  if (location.protocol === "file:") {
    Module.setStatus("Browsers can't run a web game opened as a file. In Wrath's Export window press "
      + "Play in Browser, or upload this folder to a website (itch.io, GitHub Pages...).");
    status_box.style.padding = "0 15%";
    status_box.style.textAlign = "center";
    Module.stuck = true; //keep this message up when loading then fails
  }
</script>
<script src="game.data.js"></script>
<script src="game.js"></script>
</body>
</html>
"#;

/// Where the exported game goes: a .app on a Mac, otherwise a folder named after the game.
fn output_path(job: &Job) -> PathBuf {
    if job.platform.is_mac() {
        job.folder.join(format!("{}.app", job.name))
    } else {
        job.folder.join(&job.name)
    }
}

/// An export replaces what's at `out`: that mustn't be the project, a folder holding it, or
/// anything that isn't a game exported before (another project, say).
fn safe_output(out: &Path, project: &Path) -> Result<(), String> {
    let full = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (out_full, project_full) = (full(out), full(project));
    if project_full.starts_with(&out_full) {
        return Err(format!(
            "The game would replace the project itself ({}). Export into another folder, or give the game another name.",
            out.display()
        ));
    }
    if out.join("project.json").is_file() || out.join("scenes").is_dir() {
        return Err(format!(
            "{} is a Wrath project, not an exported game, so it won't be replaced. Export into another folder, or give the game another name.",
            out.display()
        ));
    }
    Ok(())
}

/// Clears the folder an earlier export left, after checking it is one (see `safe_output`).
fn replace_output(out: &Path, project: &Path) -> Result<(), String> {
    safe_output(out, project)?;
    if out.exists() {
        std::fs::remove_dir_all(out).map_err(|e| format!("Couldn't replace {}: {e}", out.display()))?;
    }
    Ok(())
}

/// A web game: the page, the player, and the project packed into game.data.
fn package_web(job: &Job, js: &Path, wasm: &Path) -> Result<PathBuf, String> {
    let out = job.folder.join(&job.name);
    replace_output(&out, &job.project)?;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    //the loader looks for the .wasm by the name the .js was built with
    let script = std::fs::read_to_string(js).map_err(|e| format!("Couldn't read {}: {e}", js.display()))?
        .replace("wrath-editor.wasm", "game.wasm")
        .replace("wrath_editor.wasm", "game.wasm");
    std::fs::write(out.join("game.js"), script).map_err(|e| e.to_string())?;
    std::fs::copy(wasm, out.join("game.wasm")).map_err(|e| format!("Couldn't copy {}: {e}", wasm.display()))?;
    std::fs::write(out.join("index.html"), WEB_PAGE.replace("{name}", &job.name)).map_err(|e| e.to_string())?;

    //what goes in the game's file system: the project, without editor files
    let stage = players_dir().join("web-stage");
    let _ = std::fs::remove_dir_all(&stage);
    let mut skip = vec!["build".to_string(), ".wrath".into(), ".vscode".into(), "target".into()];
    if let Ok(inside) = job.folder.strip_prefix(&job.project) {
        if let Some(first) = inside.components().next() {
            skip.push(first.as_os_str().to_string_lossy().into_owned());
        }
    }
    let skip: Vec<&str> = skip.iter().map(String::as_str).collect();
    crate::editor::copy_dir(&job.project, &stage, &skip)?;
    slim(&stage)?;
    std::fs::write(stage.join("game.json"), format!("{{\"scene\": {:?}}}", job.start_scene)).map_err(|e| e.to_string())?;
    let emscripten = emscripten_dir().ok_or("Emscripten isn't installed")?;
    let python = find_tool("python3").ok_or("Packing the web game needs python3")?;
    run_command(
        Command::new(python)
            .arg(emscripten.join("tools").join("file_packager.py"))
            .arg(out.join("game.data"))
            .arg("--preload")
            .arg(format!("{}@/project", stage.display()))
            .arg(format!("--js-output={}", out.join("game.data.js").display())),
    )?;
    let _ = std::fs::remove_dir_all(&stage);
    Ok(out)
}

/// Serves `folder` on this computer so a browser can play the web game; gives back its address.
/// The server stays up while the editor runs.
fn serve(folder: &Path) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let root = folder.to_path_buf();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let root = root.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut request = String::new();
                if BufReader::new(&stream).read_line(&mut request).is_err() {
                    return;
                }
                let path = request.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
                let path = if path == "/" { "/index.html".to_string() } else { path };
                //only files inside the folder
                let file = root.join(path.trim_start_matches('/'));
                let inside = std::fs::canonicalize(&file).map(|f| f.starts_with(std::fs::canonicalize(&root).unwrap_or_default())).unwrap_or(false);
                let (status, body) = match std::fs::read(&file) {
                    Ok(body) if inside => ("200 OK", body),
                    _ => ("404 Not Found", b"Not found".to_vec()),
                };
                let kind = match file.extension().and_then(|e| e.to_str()) {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript",
                    Some("wasm") => "application/wasm",
                    _ => "application/octet-stream",
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
            });
        }
    });
    Ok(format!("http://127.0.0.1:{port}/"))
}

/// Compiles the project's Rust scripts for the export's system; gives back the library.
fn build_scripts(job: &Job, host: bool) -> Result<PathBuf, String> {
    let dir = crate::scripting::rust::write_crate(&job.project, &job.rust_scripts)?;
    let name = job.platform.library_name();
    if host {
        run_command(Command::new(find_tool("cargo").ok_or("Rust scripts need Rust installed")?).current_dir(&dir).args(["build", "--release"]))
            .map_err(|e| format!("Rust scripts didn't compile:\n{e}"))?;
        return Ok(dir.join("target").join("release").join(name));
    }
    if job.platform == Platform::Linux {
        let docker = find_tool("docker").ok_or("Needs Docker")?;
        linux_image(&docker, &|_| {})?;
        docker_run(
            &docker,
            &[(job.project.clone(), "/project")],
            "set -e; cd /project/.wrath/rust_scripts; CARGO_TARGET_DIR=target/linux cargo build --release",
        )
        .map_err(|e| format!("Rust scripts didn't compile:\n{e}"))?;
        return Ok(dir.join("target").join("linux").join("release").join(name));
    }
    run_command(cross_cargo(job.platform, &dir, &|_| {})?.args(["build", "--release", "--target", job.platform.target()]))
        .map_err(|e| format!("Rust scripts didn't compile:\n{e}"))?;
    Ok(dir.join("target").join(job.platform.target()).join("release").join(name))
}

/// Lays the game out in the chosen folder: a .app on a Mac, otherwise a folder with the
/// program, anything it needs, and the project.
fn package(job: &Job, player: &Path, extras: &[PathBuf], scripts: Option<&Path>) -> Result<PathBuf, String> {
    let name = &job.name;
    let (out, bin_dir, data_dir) = if job.platform.is_mac() {
        let app = job.folder.join(format!("{name}.app"));
        (app.clone(), app.join("Contents").join("MacOS"), app.join("Contents").join("Resources").join("project"))
    } else {
        let dir = job.folder.join(name);
        (dir.clone(), dir.clone(), dir.join("project"))
    };
    replace_output(&out, &job.project)?;
    std::fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let exe = if job.platform == Platform::Windows { format!("{name}.exe") } else { name.clone() };
    std::fs::copy(player, bin_dir.join(&exe)).map_err(|e| format!("Couldn't copy the player: {e}"))?;
    for extra in extras {
        let copy = bin_dir.join(extra.file_name().unwrap_or_default());
        std::fs::copy(extra, &copy).map_err(|e| e.to_string())?;
        //MinGW's DLLs come with their debug info (libstdc++ is 26 MB of it)
        if let Some(strip) = find_tool("x86_64-w64-mingw32-strip") {
            let _ = run_command(Command::new(strip).arg("--strip-unneeded").arg(&copy));
        }
    }
    //don't copy the export into itself when it's going inside the project
    let mut skip = vec!["build".to_string(), ".wrath".into(), ".vscode".into(), "target".into()];
    if let Ok(inside) = job.folder.strip_prefix(&job.project) {
        if let Some(first) = inside.components().next() {
            skip.push(first.as_os_str().to_string_lossy().into_owned());
        }
    }
    let skip: Vec<&str> = skip.iter().map(String::as_str).collect();
    crate::editor::copy_dir(&job.project, &data_dir, &skip)?;
    slim(&data_dir)?;
    std::fs::write(data_dir.join("game.json"), format!("{{\"scene\": {:?}}}", job.start_scene)).map_err(|e| e.to_string())?;
    if let Some(lib) = scripts {
        let prebuilt = data_dir.join(".wrath").join("prebuilt");
        std::fs::create_dir_all(&prebuilt).map_err(|e| e.to_string())?;
        std::fs::copy(lib, prebuilt.join(job.platform.library_name())).map_err(|e| format!("Couldn't copy the Rust scripts: {e}"))?;
    }
    if job.platform.is_mac() {
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n<key>CFBundleExecutable</key><string>{name}</string>\n<key>CFBundleIdentifier</key><string>com.wrath.{id}</string>\n<key>CFBundleName</key><string>{name}</string>\n<key>CFBundlePackageType</key><string>APPL</string>\n<key>CFBundleVersion</key><string>1.0</string>\n<key>NSHighResolutionCapable</key><true/>\n</dict>\n</plist>\n",
            id = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
        );
        std::fs::write(out.join("Contents").join("Info.plist"), plist).map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(bin_dir.join(&exe), std::fs::Permissions::from_mode(0o755));
    }
    Ok(out)
}

/// The cargo profile players are built with (see Cargo.toml).
const PROFILE: &str = "player";

/// Takes out what a game doesn't need from its copy of the project: imported Roblox place files,
/// and the spacing in scenes (they're written out readably for the editor; JSON doesn't need it).
fn slim(dir: &Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if path.is_dir() {
            slim(&path)?;
        } else if ext == "rbxl" || ext == "rbxlx" {
            std::fs::remove_file(&path).map_err(|e| format!("Couldn't leave out {}: {e}", path.display()))?;
        } else if ext == "wscene" {
            let compact = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| serde_json::to_string(&v).ok());
            if let Some(text) = compact {
                std::fs::write(&path, text).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
            }
        }
    }
    Ok(())
}

/// Runs an export to the end, for the `export` test command.
pub fn run_blocking(job: Job) -> Result<PathBuf, String> {
    let receive = start(job);
    loop {
        match receive.recv().map_err(|e| e.to_string())? {
            Message::Line(line) => println!("[export] {line}"),
            Message::Done(result) => return result,
        }
    }
}

#[cfg(test)]
mod output_tests {
    #[test]
    fn never_over_the_project() {
        let dir = std::env::temp_dir().join("wrath-export-guard");
        let project = dir.join("Game");
        let other = dir.join("Other");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("project.json"), "{}").unwrap();
        //exporting "Game" into the projects folder would be the project itself
        assert!(super::safe_output(&dir.join("Game"), &project).is_err());
        assert!(super::safe_output(&dir, &project).is_err());
        //another project of the same name
        assert!(super::safe_output(&other, &project).is_err());
        //a fresh folder, or one inside the project, is fine
        assert!(super::safe_output(&dir.join("Game Export"), &project).is_ok());
        assert!(super::safe_output(&project.join("build").join("Game"), &project).is_ok());
    }
}
