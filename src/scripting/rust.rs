//! Rust scripts. On Play, every .rs script in the scene is compiled (with cargo) into one small
//! library in `<project>/.wrath/rust_scripts`, which the editor loads. Scripts reach the scene
//! through a table of functions (`Api`), so the library needs no dependencies and builds fast.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

use glam::Vec4;
use libloading::Library;

use super::{Field, Level};
use crate::scene::EntityId;

/// Must match `templates/wrath_api.rs`.
#[repr(C)]
pub struct Api {
    ctx: *mut std::ffi::c_void,
    me: u64,
    dt: f32,
    time: f32,
    get: extern "C" fn(u64, u32, *mut f32) -> bool,
    set: extern "C" fn(u64, u32, *const f32) -> bool,
    find: extern "C" fn(*const u8, usize) -> u64,
    name: extern "C" fn(u64, *mut u8, usize) -> usize,
    key: extern "C" fn(*const u8, usize, bool) -> bool,
    mouse: extern "C" fn(u32, bool) -> bool,
    mouse_position: extern "C" fn(*mut f32),
    log: extern "C" fn(*const u8, usize, bool),
    spawn: extern "C" fn(*const u8, usize) -> u64,
    instantiate: extern "C" fn(u64) -> u64,
    destroy: extern "C" fn(u64),
    overlaps: extern "C" fn(u64, u64) -> bool,
    play_sound: extern "C" fn(*const u8, usize, f32),
    save_text: extern "C" fn(*const u8, usize, *const u8, usize) -> bool,
    save_number: extern "C" fn(*const u8, usize, f64) -> bool,
    load: extern "C" fn(*const u8, usize, *mut u8, usize) -> usize,
    mouse_world: extern "C" fn(*mut f32),
}

/// Safety for all of these: the script library passes pointers to its own live buffers.
unsafe fn text<'a>(ptr: *const u8, len: usize) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).unwrap_or("") }
}

extern "C" fn api_get(id: u64, field: u32, out: *mut f32) -> bool {
    let Some(v) = Field::from_index(field).and_then(|f| super::get(id, f)) else { return false };
    unsafe { std::ptr::copy_nonoverlapping(v.to_array().as_ptr(), out, 4) };
    true
}

extern "C" fn api_set(id: u64, field: u32, value: *const f32) -> bool {
    let Some(field) = Field::from_index(field) else { return false };
    let mut v = [0.0f32; 4];
    unsafe { std::ptr::copy_nonoverlapping(value, v.as_mut_ptr(), 4) };
    super::set(id, field, Vec4::from_array(v))
}

extern "C" fn api_find(name: *const u8, len: usize) -> u64 {
    super::find(unsafe { text(name, len) }).unwrap_or(0)
}

extern "C" fn api_name(id: u64, out: *mut u8, capacity: usize) -> usize {
    let name = super::name(id).unwrap_or_default();
    let n = name.len().min(capacity);
    unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), out, n) };
    n
}

extern "C" fn api_key(name: *const u8, len: usize, pressed: bool) -> bool {
    match super::key(unsafe { text(name, len) }, pressed) {
        Ok(v) => v,
        Err(e) => {
            super::log(Level::Error, e);
            false
        }
    }
}

extern "C" fn api_mouse(button: u32, pressed: bool) -> bool {
    button < 3 && super::mouse(button as usize, pressed)
}

extern "C" fn api_mouse_position(out: *mut f32) {
    let p = super::mouse_position();
    unsafe {
        *out = p.x;
        *out.add(1) = p.y;
    }
}

extern "C" fn api_log(ptr: *const u8, len: usize, error: bool) {
    super::log(if error { Level::Error } else { Level::Info }, unsafe { text(ptr, len) });
}

extern "C" fn api_spawn(shape: *const u8, len: usize) -> u64 {
    match super::spawn(unsafe { text(shape, len) }) {
        Ok(id) => id,
        Err(e) => {
            super::log(Level::Error, e);
            0
        }
    }
}

extern "C" fn api_instantiate(id: u64) -> u64 {
    super::instantiate(id).unwrap_or(0)
}

extern "C" fn api_destroy(id: u64) {
    super::destroy(id);
}

extern "C" fn api_overlaps(a: u64, b: u64) -> bool {
    super::overlaps(a, b)
}

extern "C" fn api_mouse_world(out: *mut f32) {
    let p = super::mouse_world();
    unsafe { std::ptr::copy_nonoverlapping(p.to_array().as_ptr(), out, 3) };
}

extern "C" fn api_play_sound(path: *const u8, len: usize, volume: f32) {
    super::play_sound(unsafe { text(path, len) }, volume);
}

fn saved(key: &str, value: serde_json::Value) -> bool {
    match super::save(key, value) {
        Ok(()) => true,
        Err(e) => {
            super::log(Level::Error, e);
            false
        }
    }
}

extern "C" fn api_save_text(key: *const u8, len: usize, value: *const u8, value_len: usize) -> bool {
    let key = unsafe { text(key, len) };
    if value.is_null() {
        return saved(key, serde_json::Value::Null);
    }
    saved(key, unsafe { text(value, value_len) }.into())
}

extern "C" fn api_save_number(key: *const u8, len: usize, value: f64) -> bool {
    saved(unsafe { text(key, len) }, serde_json::Number::from_f64(value).map_or(serde_json::Value::Null, serde_json::Value::Number))
}

/// Writes the value as text (a number as its digits) and gives its length, which may be more
/// than `capacity` (then ask again with room for it); usize::MAX if nothing was saved.
extern "C" fn api_load(key: *const u8, len: usize, out: *mut u8, capacity: usize) -> usize {
    let value = match super::load(unsafe { text(key, len) }) {
        Some(serde_json::Value::String(t)) => t,
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::Bool(b)) => b.to_string(),
        _ => return usize::MAX,
    };
    let n = value.len().min(capacity);
    unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), out, n) };
    value.len()
}

type ScriptFn = unsafe extern "C" fn(*const Api) -> bool;

pub struct RustScripts {
    /// Function pointers from `library`; it must outlive them, so it's dropped last.
    scripts: HashMap<String, (Option<ScriptFn>, Option<ScriptFn>)>,
    instances: Vec<String>,
    _library: Library,
}

impl RustScripts {
    pub fn open(path: &Path, scripts: &[String]) -> Result<Self, String> {
        // Safety: the library was just built from the generated crate, whose exports match ScriptFn.
        let library = unsafe { Library::new(path) }.map_err(|e| format!("Couldn't load the Rust scripts: {e}"))?;
        let mut table = HashMap::new();
        unsafe {
            if let Ok(init) = library.get::<unsafe extern "C" fn()>(b"wrath_init") {
                init();
            }
            for (i, script) in scripts.iter().enumerate() {
                let start = library.get::<ScriptFn>(format!("wrath_start_{i}").as_bytes()).ok().map(|s| *s);
                let update = library.get::<ScriptFn>(format!("wrath_update_{i}").as_bytes()).ok().map(|s| *s);
                table.insert(script.clone(), (start, update));
            }
        }
        Ok(Self { scripts: table, instances: Vec::new(), _library: library })
    }

    pub fn load(&mut self, script: &str, _entity: EntityId) -> Result<usize, String> {
        if !self.scripts.contains_key(script) {
            return Err(format!("{script} wasn't compiled (press Stop and Play again)"));
        }
        self.instances.push(script.to_string());
        Ok(self.instances.len() - 1)
    }

    pub fn call(&mut self, handle: usize, entity: EntityId, dt: Option<f32>) -> Result<(), String> {
        let script = &self.instances[handle];
        let (start, update) = self.scripts[script];
        let Some(f) = (if dt.is_some() { update } else { start }) else { return Ok(()) };
        let api = Api {
            ctx: std::ptr::null_mut(),
            me: entity,
            dt: dt.unwrap_or(0.0),
            time: super::time(),
            get: api_get,
            set: api_set,
            find: api_find,
            name: api_name,
            key: api_key,
            mouse: api_mouse,
            mouse_position: api_mouse_position,
            log: api_log,
            spawn: api_spawn,
            instantiate: api_instantiate,
            destroy: api_destroy,
            overlaps: api_overlaps,
            play_sound: api_play_sound,
            save_text: api_save_text,
            save_number: api_save_number,
            load: api_load,
            mouse_world: api_mouse_world,
        };
        // Safety: `f` comes from the loaded library, which is still open.
        if unsafe { f(&api) } { Ok(()) } else { Err(format!("{script} stopped after an error")) }
    }
}

/// Writes the crate that wraps the scripts and runs cargo on it, off the main thread.
/// Gets back the built library's path, or the compiler's errors.
pub fn build(project: &Path, scripts: Vec<String>) -> Receiver<Result<PathBuf, String>> {
    let (send, receive) = mpsc::channel();
    let project = project.to_path_buf();
    std::thread::spawn(move || {
        let _ = send.send(build_now(&project, &scripts));
    });
    receive
}

/// Writes the crate that wraps the scripts, in `.wrath/rust_scripts`; gives back its folder.
pub fn write_crate(project: &Path, scripts: &[String]) -> Result<PathBuf, String> {
    let dir = project.join(".wrath").join("rust_scripts");
    let src = dir.join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let write = |path: PathBuf, text: &str| std::fs::write(&path, text).map_err(|e| format!("Couldn't write {}: {e}", path.display()));
    write(dir.join("Cargo.toml"), "[package]\nname = \"wrath_scripts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\npath = \"src/lib.rs\"\n\n[profile.dev]\nopt-level = 1\n\n[workspace]\n")?;
    write(src.join("wrath.rs"), include_str!("templates/wrath_api.rs"))?;

    let mut lib = String::from("//! Generated by the Wrath editor from your Rust scripts; changes are overwritten.\n#![allow(unused)]\npub mod wrath;\n\n#[no_mangle]\npub extern \"C\" fn wrath_init() {\n    std::panic::set_hook(Box::new(|_| {}));\n}\n");
    for (i, script) in scripts.iter().enumerate() {
        let path = project.join(script);
        let source = std::fs::read_to_string(&path).map_err(|e| format!("Couldn't read {script}: {e}"))?;
        //relative to src/, so the crate builds wherever the project is (Docker too)
        lib.push_str(&format!("\n#[path = {:?}]\nmod script_{i};\n", format!("../../../{script}")));
        for (export, function) in [("start", "start"), ("update", "update")] {
            if source.contains(&format!("fn {function}(")) {
                lib.push_str(&format!(
                    "#[no_mangle]\npub extern \"C\" fn wrath_{export}_{i}(api: *const wrath::Api) -> bool {{\n    wrath::guard(api, |ctx| script_{i}::{function}(ctx))\n}}\n"
                ));
            }
        }
    }
    write(src.join("lib.rs"), &lib)?;
    Ok(dir)
}

fn build_now(project: &Path, scripts: &[String]) -> Result<PathBuf, String> {
    let dir = write_crate(project, scripts)?;
    let output = Command::new("cargo")
        .args(["build", "--message-format", "short", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .output()
        .map_err(|e| format!("Couldn't run cargo (is Rust installed?): {e}"))?;
    if !output.status.success() {
        let errors: Vec<String> = String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter(|l| l.contains("error") || l.contains("-->") || l.starts_with("  "))
            .map(String::from)
            .collect();
        return Err(format!("Rust scripts didn't compile:\n{}", errors.join("\n")));
    }

    let name = if cfg!(target_os = "windows") {
        "wrath_scripts.dll"
    } else if cfg!(target_os = "macos") {
        "libwrath_scripts.dylib"
    } else {
        "libwrath_scripts.so"
    };
    let built = dir.join("target").join("debug").join(name);
    //load a fresh copy each time: the OS keeps handing back an already-loaded library by path
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let copy = dir.join("target").join(format!("loaded-{stamp}-{name}"));
    for old in std::fs::read_dir(dir.join("target")).into_iter().flatten().flatten() {
        if old.file_name().to_string_lossy().starts_with("loaded-") {
            let _ = std::fs::remove_file(old.path());
        }
    }
    std::fs::copy(&built, &copy).map_err(|e| format!("Couldn't copy the built scripts: {e}"))?;
    Ok(copy)
}
