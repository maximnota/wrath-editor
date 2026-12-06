//! The API Rust scripts use, compiled into the scripts' library by the Wrath editor.
//! (Generated: changes here are overwritten every time you press Play.)
#![allow(dead_code)]

use std::ffi::c_void;
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// The functions the editor hands the library. Must match the editor's `rust.rs`.
#[repr(C)]
pub struct Api {
    pub ctx: *mut c_void,
    pub me: u64,
    pub dt: f32,
    pub time: f32,
    pub get: extern "C" fn(id: u64, field: u32, out: *mut f32) -> bool,
    pub set: extern "C" fn(id: u64, field: u32, value: *const f32) -> bool,
    pub find: extern "C" fn(name: *const u8, len: usize) -> u64,
    pub name: extern "C" fn(id: u64, out: *mut u8, capacity: usize) -> usize,
    pub key: extern "C" fn(name: *const u8, len: usize, pressed: bool) -> bool,
    pub mouse: extern "C" fn(button: u32, pressed: bool) -> bool,
    pub mouse_position: extern "C" fn(out: *mut f32),
    pub log: extern "C" fn(text: *const u8, len: usize, error: bool),
    pub spawn: extern "C" fn(shape: *const u8, len: usize) -> u64,
    pub instantiate: extern "C" fn(id: u64) -> u64,
    pub destroy: extern "C" fn(id: u64),
    pub overlaps: extern "C" fn(a: u64, b: u64) -> bool,
    pub play_sound: extern "C" fn(path: *const u8, len: usize, volume: f32),
    pub save_text: extern "C" fn(key: *const u8, len: usize, value: *const u8, value_len: usize) -> bool,
    pub save_number: extern "C" fn(key: *const u8, len: usize, value: f64) -> bool,
    pub load: extern "C" fn(key: *const u8, len: usize, out: *mut u8, capacity: usize) -> usize,
    pub mouse_world: extern "C" fn(out: *mut f32),
}

/// A colour, each part from 0 to 255 (more makes lights and emission glow).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const BLACK: Color = Color::rgb(0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color::rgba(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r: r as f32, g: g as f32, b: b as f32, a: a as f32 }
    }

    /// "#ff8000", "ff8000cc" or "#f80"; white if it isn't a colour code.
    pub fn hex(code: &str) -> Color {
        let code = code.trim().trim_start_matches('#');
        let digits: Option<Vec<u8>> = code.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
        let bytes: Vec<u8> = match digits {
            Some(d) if d.len() == 3 || d.len() == 4 => d.iter().map(|x| x * 17).collect(),
            Some(d) if d.len() == 6 || d.len() == 8 => d.chunks(2).map(|p| p[0] * 16 + p[1]).collect(),
            _ => return Color::WHITE,
        };
        Color::rgba(bytes[0], bytes[1], bytes[2], bytes.get(3).copied().unwrap_or(255))
    }
}

/// A 3D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Vec3 = vec3(0.0, 0.0, 0.0);
    pub const ONE: Vec3 = vec3(1.0, 1.0, 1.0);

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }

    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        vec3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        vec3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f32) -> Vec3 {
        vec3(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        vec3(-self.x, -self.y, -self.z)
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
    }
}

impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Vec3) {
        *self = *self - o;
    }
}

/// An object in the running scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Object(pub u64);

/// Everything a script can do. `me()` is the object the script is on.
pub struct Ctx<'a> {
    pub(crate) api: &'a Api,
}

const POSITION: u32 = 0;
const ROTATION: u32 = 1;
const SCALE: u32 = 2;
const COLOR: u32 = 3;
const ACTIVE: u32 = 4;

impl Ctx<'_> {
    pub fn me(&self) -> Object {
        Object(self.api.me)
    }

    /// Seconds since the last frame.
    pub fn dt(&self) -> f32 {
        self.api.dt
    }

    /// Seconds since Play was pressed.
    pub fn time(&self) -> f32 {
        self.api.time
    }

    fn get(&self, o: Object, field: u32) -> [f32; 4] {
        let mut out = [0.0; 4];
        (self.api.get)(o.0, field, out.as_mut_ptr());
        out
    }

    fn set(&self, o: Object, field: u32, v: [f32; 4]) {
        (self.api.set)(o.0, field, v.as_ptr());
    }

    pub fn position(&self, o: Object) -> Vec3 {
        let v = self.get(o, POSITION);
        vec3(v[0], v[1], v[2])
    }

    pub fn set_position(&mut self, o: Object, p: Vec3) {
        self.set(o, POSITION, [p.x, p.y, p.z, 0.0]);
    }

    /// Euler angles in degrees.
    pub fn rotation(&self, o: Object) -> Vec3 {
        let v = self.get(o, ROTATION);
        vec3(v[0], v[1], v[2])
    }

    pub fn set_rotation(&mut self, o: Object, r: Vec3) {
        self.set(o, ROTATION, [r.x, r.y, r.z, 0.0]);
    }

    pub fn scale(&self, o: Object) -> Vec3 {
        let v = self.get(o, SCALE);
        vec3(v[0], v[1], v[2])
    }

    pub fn set_scale(&mut self, o: Object, s: Vec3) {
        self.set(o, SCALE, [s.x, s.y, s.z, 0.0]);
    }

    /// From 0 to 255, like the inspector.
    pub fn color(&self, o: Object) -> Color {
        let [r, g, b, a] = self.get(o, COLOR).map(|v| v * 255.0);
        Color { r, g, b, a }
    }

    /// `ctx.set_color(me, Color::rgb(255, 128, 0))` or `ctx.set_color(me, Color::hex("#ff8000"))`.
    pub fn set_color(&mut self, o: Object, c: Color) {
        self.set(o, COLOR, [c.r, c.g, c.b, c.a].map(|v| v / 255.0));
    }

    pub fn active(&self, o: Object) -> bool {
        self.get(o, ACTIVE)[0] != 0.0
    }

    pub fn set_active(&mut self, o: Object, active: bool) {
        self.set(o, ACTIVE, [if active { 1.0 } else { 0.0 }; 4]);
    }

    pub fn exists(&self, o: Object) -> bool {
        let mut out = [0.0; 4];
        (self.api.get)(o.0, ACTIVE, out.as_mut_ptr())
    }

    pub fn name(&self, o: Object) -> String {
        let mut buffer = vec![0u8; 256];
        let len = (self.api.name)(o.0, buffer.as_mut_ptr(), buffer.len());
        buffer.truncate(len.min(256));
        String::from_utf8_lossy(&buffer).into_owned()
    }

    pub fn find(&self, name: &str) -> Option<Object> {
        let id = (self.api.find)(name.as_ptr(), name.len());
        (id != 0).then_some(Object(id))
    }

    /// A new object with a built-in shape: "cube", "sphere", "quad"... ("" for an empty one).
    pub fn spawn(&mut self, shape: &str) -> Option<Object> {
        let id = (self.api.spawn)(shape.as_ptr(), shape.len());
        (id != 0).then_some(Object(id))
    }

    /// A copy of an object and what's under it; its script runs too.
    pub fn instantiate(&mut self, o: Object) -> Option<Object> {
        let id = (self.api.instantiate)(o.0);
        (id != 0).then_some(Object(id))
    }

    pub fn destroy(&mut self, o: Object) {
        (self.api.destroy)(o.0);
    }

    /// Whether the two objects' boxes overlap.
    pub fn overlaps(&self, a: Object, b: Object) -> bool {
        (self.api.overlaps)(a.0, b.0)
    }

    /// "a", "space", "left", "left_shift", "f5"...
    pub fn key_held(&self, key: &str) -> bool {
        (self.api.key)(key.as_ptr(), key.len(), false)
    }

    /// Only on the frame the key went down.
    pub fn key_pressed(&self, key: &str) -> bool {
        (self.api.key)(key.as_ptr(), key.len(), true)
    }

    /// 0 left, 1 middle, 2 right.
    pub fn mouse_held(&self, button: u32) -> bool {
        (self.api.mouse)(button, false)
    }

    pub fn mouse_pressed(&self, button: u32) -> bool {
        (self.api.mouse)(button, true)
    }

    /// In window points from the top left.
    pub fn mouse_position(&self) -> (f32, f32) {
        let mut out = [0.0f32; 2];
        (self.api.mouse_position)(out.as_mut_ptr());
        (out[0], out[1])
    }

    /// Plays a sound file of the project once: `ctx.play_sound("sounds/jump.wav", 1.0)`.
    pub fn play_sound(&mut self, path: &str, volume: f32) {
        (self.api.play_sound)(path.as_ptr(), path.len(), volume);
    }

    /// Keeps text between runs of the game (in ~/.wrath/saves).
    pub fn save(&mut self, key: &str, value: &str) {
        (self.api.save_text)(key.as_ptr(), key.len(), value.as_ptr(), value.len());
    }

    /// Keeps a number between runs of the game.
    pub fn save_number(&mut self, key: &str, value: f64) {
        (self.api.save_number)(key.as_ptr(), key.len(), value);
    }

    /// Forgets a saved value.
    pub fn forget(&mut self, key: &str) {
        (self.api.save_text)(key.as_ptr(), key.len(), std::ptr::null(), 0);
    }

    /// A value kept with `save` or `save_number`, as text; None if there isn't one.
    pub fn load(&self, key: &str) -> Option<String> {
        let mut buffer = vec![0u8; 256];
        loop {
            let len = (self.api.load)(key.as_ptr(), key.len(), buffer.as_mut_ptr(), buffer.len());
            if len == usize::MAX {
                return None;
            }
            if len <= buffer.len() {
                buffer.truncate(len);
                return Some(String::from_utf8_lossy(&buffer).into_owned());
            }
            buffer = vec![0u8; len];
        }
    }

    /// A number kept with `save_number`; None if there isn't one.
    pub fn load_number(&self, key: &str) -> Option<f64> {
        self.load(key)?.parse().ok()
    }

    /// The point of the game world under the mouse, on the z = 0 plane (where a 2D game is).
    pub fn mouse_world(&self) -> Vec3 {
        let mut out = [0.0f32; 3];
        (self.api.mouse_world)(out.as_mut_ptr());
        vec3(out[0], out[1], out[2])
    }

    /// Writes a line to the editor's console.
    pub fn log(&self, text: impl std::fmt::Display) {
        let text = text.to_string();
        (self.api.log)(text.as_ptr(), text.len(), false);
    }
}

/// Runs a script function, turning a panic into an error line in the console.
pub fn guard(api: *const Api, f: impl FnOnce(&mut Ctx)) -> bool {
    // Safety: the editor passes a valid Api for the duration of the call.
    let api = unsafe { &*api };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut Ctx { api })));
    match result {
        Ok(()) => true,
        Err(payload) => {
            let message = payload.downcast_ref::<&str>().map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".into());
            let text = format!("Rust script panicked: {message}");
            (api.log)(text.as_ptr(), text.len(), true);
            false
        }
    }
}
