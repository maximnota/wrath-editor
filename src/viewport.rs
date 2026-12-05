//! The scene view: the editor's camera, clicking to select, the move/rotate/scale gizmos,
//! the grid and the icons for lights and cameras.

use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use wrath_game_engine::{self as w, Engine, Key, MouseButton, Rect};

use crate::scene::{EntityId, Mode, Scene, Shape};
use crate::ui::{theme, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    View,
    Move,
    Rotate,
    Scale,
}

/// The editor's own camera (not one in the scene).
pub struct EditorCamera {
    pub pivot: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// 2D: how many units the view shows top to bottom.
    pub size: f32,
}

impl Default for EditorCamera {
    fn default() -> Self {
        Self { pivot: Vec3::new(0.0, 0.5, 0.0), yaw: -90.0, pitch: -20.0, distance: 10.0, size: 12.0 }
    }
}

impl EditorCamera {
    pub fn forward(&self) -> Vec3 {
        let (yaw, pitch) = (self.yaw.to_radians(), self.pitch.to_radians());
        Vec3::new(yaw.cos() * pitch.cos(), pitch.sin(), yaw.sin() * pitch.cos()).normalize()
    }

    pub fn position(&self, mode: Mode) -> Vec3 {
        match mode {
            Mode::ThreeD => self.pivot - self.forward() * self.distance,
            Mode::TwoD => Vec3::new(self.pivot.x, self.pivot.y, 50.0),
        }
    }

    pub fn apply(&self, engine: &mut Engine, mode: Mode) {
        let cam = &mut engine.camera;
        cam.position = self.position(mode);
        cam.up = Vec3::Y;
        match mode {
            Mode::ThreeD => {
                cam.front = self.forward();
                cam.fov = 60.0;
                cam.orthographic = None;
            }
            Mode::TwoD => {
                cam.front = Vec3::NEG_Z;
                cam.orthographic = Some(self.size);
            }
        }
    }

    /// Right-drag looks around (WASD/QE fly while it's held), middle-drag or Alt+right pans,
    /// Alt+left-drag orbits, the wheel zooms. In 2D any drag but the left one pans.
    pub fn control(&mut self, engine: &Engine, mode: Mode, hovering: bool, dt: f32) {
        let delta = engine.mouse_delta();
        let wheel = if hovering { engine.mouse_wheel().y } else { 0.0 };
        let alt = engine.key_held(Key::LEFT_ALT) || engine.key_held(Key::RIGHT_ALT);
        let right = engine.mouse_held(MouseButton::Right);
        let middle = engine.mouse_held(MouseButton::Middle);
        let left = engine.mouse_held(MouseButton::Left);
        let window_h = engine.window_size().y;
        match mode {
            Mode::TwoD => {
                if right || middle {
                    let units = self.size / window_h;
                    self.pivot += Vec3::new(-delta.x * units, delta.y * units, 0.0);
                }
                if wheel != 0.0 {
                    self.size = (self.size * (1.0 - wheel * 0.1)).clamp(0.5, 500.0);
                }
            }
            Mode::ThreeD => {
                let fwd = self.forward();
                let side = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
                let up = side.cross(fwd);
                if middle || (right && alt) {
                    let units = self.distance * 0.0018;
                    self.pivot += (-side * delta.x + up * delta.y) * units;
                } else if left && alt {
                    self.yaw += delta.x * 0.3;
                    self.pitch = (self.pitch - delta.y * 0.3).clamp(-89.0, 89.0);
                } else if right {
                    //look around from where the camera is
                    let position = self.position(mode);
                    self.yaw += delta.x * 0.25;
                    self.pitch = (self.pitch - delta.y * 0.25).clamp(-89.0, 89.0);
                    self.pivot = position + self.forward() * self.distance;
                    let mut fly = Vec3::ZERO;
                    let fwd = self.forward();
                    let side = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
                    if engine.key_held(Key::W) { fly += fwd; }
                    if engine.key_held(Key::S) { fly -= fwd; }
                    if engine.key_held(Key::D) { fly += side; }
                    if engine.key_held(Key::A) { fly -= side; }
                    if engine.key_held(Key::E) { fly += Vec3::Y; }
                    if engine.key_held(Key::Q) { fly -= Vec3::Y; }
                    let fast = if engine.key_held(Key::LEFT_SHIFT) { 3.0 } else { 1.0 };
                    self.pivot += fly.normalize_or_zero() * (4.0 + self.distance) * fast * dt;
                }
                if wheel != 0.0 {
                    self.distance = (self.distance * (1.0 - wheel * 0.1)).clamp(0.2, 1000.0);
                }
            }
        }
    }

    /// Moves the view to look at a spot from a sensible distance.
    pub fn frame(&mut self, center: Vec3, radius: f32) {
        self.pivot = center;
        self.distance = (radius * 3.0).max(2.0);
        self.size = (radius * 4.0).max(4.0);
    }
}

/// The box a shape fills before its transform: (min, max).
pub fn local_bounds(shape: &Shape, project: &Path, cache: &mut HashMap<String, (Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
    let flat = 0.01;
    Some(match shape {
        Shape::None => return None,
        Shape::Primitive(p) => match p.as_str() {
            "plane" => (Vec3::new(-0.5, -flat, -0.5), Vec3::new(0.5, flat, 0.5)),
            "quad" | "circle" | "triangle" => (Vec3::new(-0.5, -0.5, -flat), Vec3::new(0.5, 0.5, flat)),
            "mobius" => (Vec3::new(-0.65, -0.2, -0.65), Vec3::new(0.65, 0.2, 0.65)),
            _ => (Vec3::splat(-0.5), Vec3::splat(0.5)),
        },
        Shape::Model(path) => *cache.entry(path.clone()).or_insert_with(|| obj_bounds(&project.join(path))),
    })
}

fn obj_bounds(path: &Path) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("v") {
            continue;
        }
        let v: Vec<f32> = parts.take(3).filter_map(|p| p.parse().ok()).collect();
        if v.len() == 3 {
            let p = Vec3::new(v[0], v[1], v[2]);
            min = min.min(p);
            max = max.max(p);
        }
    }
    if min.x > max.x { (Vec3::splat(-0.5), Vec3::splat(0.5)) } else { (min, max) }
}

/// Where a ray hits a box, as the distance along the ray.
fn ray_box(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inv = dir.recip();
    let t1 = (min - origin) * inv;
    let t2 = (max - origin) * inv;
    let near = t1.min(t2).max_element();
    let far = t1.max(t2).min_element();
    (far >= near.max(0.0)).then_some(near.max(0.0))
}

/// The entity under a point of the window, nearest first: icons, then shapes.
/// What's under `point`: an object's mesh, or the icon of a light or camera. Clicking the same
/// spot again cycles through what's there, so an icon in front of an object doesn't hide it.
pub fn pick(engine: &Engine, scene: &Scene, project: &Path, cache: &mut HashMap<String, (Vec3, Vec3)>, point: Vec2, selected: Option<EntityId>) -> Option<EntityId> {
    let mut hits: Vec<EntityId> = Vec::new();
    let (origin, dir) = engine.screen_ray(point);
    let mut meshes: Vec<(f32, EntityId)> = Vec::new();
    for e in &scene.entities {
        if !scene.active_in_hierarchy(e.id) {
            continue;
        }
        let Some((min, max)) = local_bounds(&e.shape, project, cache) else { continue };
        let inverse = scene.world_matrix(e.id).inverse();
        if !inverse.is_finite() {
            continue;
        }
        let local_origin = inverse.transform_point3(origin);
        let local_dir = inverse.transform_vector3(dir);
        if let Some(t) = ray_box(local_origin, local_dir, min, max) {
            //compare in world space
            let world_hit = scene.world_matrix(e.id).transform_point3(local_origin + local_dir * t);
            meshes.push(((world_hit - origin).length(), e.id));
        }
    }
    meshes.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits.extend(meshes.first().map(|m| m.1));
    for e in &scene.entities {
        if e.shape == Shape::None {
            let at = scene.world_matrix(e.id).w_axis.truncate();
            if engine.world_to_screen(at).is_some_and(|screen| (screen - point).length() < 12.0) {
                hits.push(e.id);
            }
        }
    }
    hits.extend(meshes.iter().skip(1).map(|m| m.1));
    match selected.and_then(|s| hits.iter().position(|&h| h == s)) {
        Some(i) => Some(hits[(i + 1) % hits.len()]),
        None => hits.first().copied(),
    }
}

fn axis_color(i: usize) -> Vec4 {
    [theme::RED, theme::GREEN, theme::BLUE, theme::TEXT][i]
}

/// A drag in progress on a gizmo handle.
pub struct GizmoDrag {
    entity: EntityId,
    /// 0-2 x/y/z, 3 the centre handle.
    axis: usize,
    start_mouse: Vec2,
    start_world: Mat4,
    start_scale: Vec3,
    /// Points the mouse travels per world unit along the axis, and which way on screen.
    screen_dir: Vec2,
    pixels_per_unit: f32,
    plane_start: Option<Vec3>,
}

struct Handle {
    axis: usize,
    hit: f32,
}

/// The world size that shows up about `pixels` tall at `at`.
fn world_size(engine: &Engine, at: Vec3, pixels: f32) -> f32 {
    let cam = &engine.camera;
    let window_h = engine.window_size().y;
    match cam.orthographic {
        Some(size) => size * pixels / window_h,
        None => {
            let distance = (at - cam.position).dot(cam.front).max(0.1);
            2.0 * distance * (cam.fov.to_radians() / 2.0).tan() * pixels / window_h
        }
    }
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

fn ring_points(engine: &Engine, center: Vec3, axis: Vec3, radius: f32) -> Vec<Option<Vec2>> {
    let a = axis.any_orthonormal_vector();
    let b = axis.cross(a);
    (0..=48)
        .map(|i| {
            let t = i as f32 / 48.0 * std::f32::consts::TAU;
            engine.world_to_screen(center + (a * t.cos() + b * t.sin()) * radius)
        })
        .collect()
}

/// Draws the gizmo for the selected entity and lets it be dragged.
/// Returns true while the mouse is on or dragging the gizmo (so clicks don't select).
pub fn gizmo(ui: &mut Ui, scene: &mut Scene, selected: EntityId, tool: Tool, drag: &mut Option<GizmoDrag>, viewport: Rect) -> bool {
    if tool == Tool::View || scene.get(selected).is_none() {
        *drag = None;
        return false;
    }
    let two_d = scene.settings.mode == Mode::TwoD;
    let world = scene.world_matrix(selected);
    let origin = world.w_axis.truncate();
    let Some(center) = ui.e.world_to_screen(origin) else { return false };
    let length = world_size(ui.e, origin, 90.0);
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let usable: Vec<usize> = if two_d { vec![0, 1] } else { vec![0, 1, 2] };
    let mouse = ui.mouse;

    //what's under the mouse
    let mut hover: Option<Handle> = None;
    let mut consider = |axis: usize, hit: f32| {
        if hit < 9.0 && hover.as_ref().is_none_or(|h| hit < h.hit) {
            hover = Some(Handle { axis, hit });
        }
    };
    match tool {
        Tool::Move | Tool::Scale => {
            for &i in &usable {
                if let Some(end) = ui.e.world_to_screen(origin + axes[i] * length) {
                    consider(i, segment_distance(mouse, center + (end - center) * 0.2, end));
                }
            }
            if (mouse - center).abs().max_element() < 8.0 {
                consider(3, 0.0);
            }
        }
        Tool::Rotate => {
            let rings: Vec<usize> = if two_d { vec![2] } else { vec![0, 1, 2] };
            for i in rings {
                let pts = ring_points(ui.e, origin, axes[i], length * 0.8);
                let d = pts.windows(2).filter_map(|w| Some(segment_distance(mouse, w[0]?, w[1]?))).fold(f32::MAX, f32::min);
                consider(i, d);
            }
        }
        Tool::View => {}
    }
    let hover = hover.filter(|_| viewport.contains(mouse) && !ui.mouse_over_ui());

    //start dragging
    if drag.is_none() && ui.e.mouse_pressed(MouseButton::Left) {
        if let Some(h) = &hover {
            let (screen_dir, pixels_per_unit) = if h.axis < 3 {
                let end = ui.e.world_to_screen(origin + axes[h.axis] * length).unwrap_or(center + Vec2::X);
                let v = end - center;
                (v.normalize_or(Vec2::X), v.length().max(1.0) / length)
            } else {
                (Vec2::X, 90.0 / length)
            };
            let plane_start = (h.axis == 3 && tool == Tool::Move).then(|| plane_hit(ui.e, mouse, origin)).flatten();
            *drag = Some(GizmoDrag {
                entity: selected,
                axis: h.axis,
                start_mouse: mouse,
                start_world: world,
                start_scale: scene.get(selected).map(|e| e.transform.scale).unwrap_or(Vec3::ONE),
                screen_dir,
                pixels_per_unit,
                plane_start,
            });
        }
    }

    //keep dragging
    let snap = ui.modifier();
    if let Some(d) = drag.as_ref().filter(|d| d.entity == selected) {
        if !ui.e.mouse_held(MouseButton::Left) {
            *drag = None;
        } else {
            apply_drag(ui.e, scene, d, tool, mouse, snap, two_d);
        }
    } else if drag.is_some() {
        *drag = None;
    }

    //draw it (after any change, from the new position)
    let world = scene.world_matrix(selected);
    let origin = world.w_axis.truncate();
    let Some(center) = ui.e.world_to_screen(origin) else { return hover.is_some() || drag.is_some() };
    let active_axis = drag.as_ref().map(|d| d.axis).or(hover.as_ref().map(|h| h.axis));
    let color = |i: usize| if active_axis == Some(i) { theme::YELLOW } else { axis_color(i) };
    match tool {
        Tool::Move | Tool::Scale => {
            for &i in &usable {
                let Some(end) = ui.e.world_to_screen(origin + axes[i] * length) else { continue };
                ui.line(center, end, 3.0, color(i));
                let size = if tool == Tool::Scale { 9.0 } else { 11.0 };
                ui.rect(Rect::new(end.x - size / 2.0, end.y - size / 2.0, size, size), color(i));
            }
            ui.rect(Rect::new(center.x - 6.0, center.y - 6.0, 12.0, 12.0), color(3).with_w(0.85));
        }
        Tool::Rotate => {
            let rings: Vec<usize> = if two_d { vec![2] } else { vec![0, 1, 2] };
            for i in rings {
                let pts = ring_points(ui.e, origin, axes[i], length * 0.8);
                for w in pts.windows(2) {
                    if let (Some(a), Some(b)) = (w[0], w[1]) {
                        ui.line(a, b, 2.5, color(i));
                    }
                }
            }
            if let Some(d) = drag.as_ref() {
                ui.line(center, mouse, 1.0, theme::YELLOW);
                let _ = d;
            }
        }
        Tool::View => {}
    }
    hover.is_some() || drag.is_some()
}

/// Where the mouse ray meets the plane through `point` facing the camera.
fn plane_hit(engine: &Engine, mouse: Vec2, point: Vec3) -> Option<Vec3> {
    let (origin, dir) = engine.screen_ray(mouse);
    let normal = engine.camera.front;
    let denom = dir.dot(normal);
    if denom.abs() < 1e-5 {
        return None;
    }
    let t = (point - origin).dot(normal) / denom;
    (t > 0.0).then(|| origin + dir * t)
}

fn apply_drag(engine: &Engine, scene: &mut Scene, d: &GizmoDrag, tool: Tool, mouse: Vec2, snap: bool, two_d: bool) {
    let parent = scene.parent_matrix(d.entity);
    let (start_scale_w, start_rot_w, start_pos_w) = d.start_world.to_scale_rotation_translation();
    let _ = start_scale_w;
    let moved = mouse - d.start_mouse;
    let Some(entity) = scene.get_mut(d.entity) else { return };
    match tool {
        Tool::Move => {
            let mut target = if d.axis < 3 {
                let along = moved.dot(d.screen_dir) / d.pixels_per_unit;
                let mut axis = Vec3::ZERO;
                axis[d.axis] = 1.0;
                start_pos_w + axis * along
            } else {
                match (d.plane_start, plane_hit(engine, mouse, start_pos_w)) {
                    (Some(a), Some(b)) => start_pos_w + (b - a),
                    _ => start_pos_w,
                }
            };
            if two_d {
                target.z = start_pos_w.z;
            }
            if snap {
                let step = 0.5;
                target = (target / step).round() * step;
                if two_d {
                    target.z = start_pos_w.z;
                }
            }
            entity.transform.position = parent.inverse().transform_point3(target);
        }
        Tool::Rotate => {
            let center = engine.world_to_screen(start_pos_w).unwrap_or(Vec2::ZERO);
            let a = d.start_mouse - center;
            let b = mouse - center;
            let mut angle = (a.x * b.y - a.y * b.x).atan2(a.dot(b)).to_degrees();
            let mut axis = Vec3::ZERO;
            axis[d.axis] = 1.0;
            //screen y points down, so turning clockwise on screen is positive here;
            //flip when the axis points at the camera
            if axis.dot(engine.camera.front) > 0.0 {
                angle = -angle;
            }
            if snap {
                angle = (angle / 15.0).round() * 15.0;
            }
            let world_rot = Quat::from_axis_angle(axis, -angle.to_radians()) * start_rot_w;
            let (_, parent_rot, _) = parent.to_scale_rotation_translation();
            let local = parent_rot.inverse() * world_rot;
            let (x, y, z) = local.to_euler(glam::EulerRot::XYZ);
            entity.transform.rotation = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
        }
        Tool::Scale => {
            let amount = if d.axis < 3 { moved.dot(d.screen_dir) } else { moved.x - moved.y };
            let mut factor = (1.0 + amount / 100.0).max(0.01);
            if snap {
                factor = ((factor * 10.0).round() / 10.0).max(0.1);
            }
            let mut scale = d.start_scale;
            if d.axis < 3 {
                scale[d.axis] *= factor;
            } else {
                scale *= factor;
            }
            entity.transform.scale = scale;
        }
        Tool::View => {}
    }
}

/// An outline around the selected entity's box.
pub fn draw_selection(ui: &mut Ui, scene: &Scene, project: &Path, cache: &mut HashMap<String, (Vec3, Vec3)>, id: EntityId) {
    let Some(e) = scene.get(id) else { return };
    let world = scene.world_matrix(id);
    let Some((min, max)) = local_bounds(&e.shape, project, cache) else { return };
    let corner = |i: usize| {
        let p = Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z });
        ui.e.world_to_screen(world.transform_point3(p))
    };
    let corners: Vec<Option<Vec2>> = (0..8).map(corner).collect();
    let edges = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
    for (a, b) in edges {
        if let (Some(a), Some(b)) = (corners[a], corners[b]) {
            ui.line(a, b, 1.5, Vec4::new(1.0, 0.6, 0.15, 1.0));
        }
    }
}

/// Little markers for lights and cameras (and empty objects), which have nothing to see otherwise.
pub fn draw_icons(ui: &mut Ui, scene: &Scene, selected: Option<EntityId>) {
    for e in &scene.entities {
        if e.shape != Shape::None {
            continue;
        }
        let world = scene.world_matrix(e.id);
        let at = world.w_axis.truncate();
        let Some(p) = ui.e.world_to_screen(at) else { continue };
        let (letter, color) = if let Some(l) = &e.light {
            ("L", l.color.min(Vec3::ONE).extend(1.0))
        } else if e.camera.is_some() {
            ("C", Vec4::new(0.8, 0.85, 0.95, 1.0))
        } else {
            ("+", theme::TEXT_DIM)
        };
        let r = Rect::new(p.x - 10.0, p.y - 10.0, 20.0, 20.0);
        let selected = selected == Some(e.id);
        ui.rect(r, if selected { Vec4::new(1.0, 0.6, 0.15, 0.95) } else { Vec4::new(0.1, 0.1, 0.12, 0.8) });
        ui.outline(r, color);
        ui.label_centered(r, theme::TEXT, letter);
        //show which way lights and cameras point
        if e.light.as_ref().is_some_and(|l| l.kind != crate::scene::LightKind::Point) || e.camera.is_some() {
            let tip = at + crate::sync::forward(world) * world_size(ui.e, at, 40.0);
            if let Some(t) = ui.e.world_to_screen(tip) {
                ui.line(p, t, 1.5, color);
            }
        }
    }
}

/// A grid of thin lines as one engine object, for 3D (on the ground) or 2D (facing the camera).
pub fn make_grid(engine: &mut Engine, two_d: bool) -> Result<w::ObjectId, String> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let half = 50;
    let up = if two_d { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let mut line = |a: Vec3, b: Vec3, width: f32| {
        let along = (b - a).normalize();
        let side = if two_d { along.cross(Vec3::Z) } else { along.cross(Vec3::Y) } * width / 2.0;
        let base = vertices.len() as u32;
        for p in [a - side, b - side, b + side, a + side] {
            vertices.push(w::Vertex::new(p.to_array(), up, [0.0, 0.0]));
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3, base, base + 2, base + 1, base, base + 3, base + 2]);
    };
    for i in -half..=half {
        let f = i as f32;
        let width = if i == 0 { 0.04 } else if i % 10 == 0 { 0.03 } else { 0.015 };
        let h = half as f32;
        if two_d {
            line(Vec3::new(f, -h, 0.0), Vec3::new(f, h, 0.0), width);
            line(Vec3::new(-h, f, 0.0), Vec3::new(h, f, 0.0), width);
        } else {
            line(Vec3::new(f, 0.0, -h), Vec3::new(f, 0.0, h), width);
            line(Vec3::new(-h, 0.0, f), Vec3::new(h, 0.0, f), width);
        }
    }
    let white = engine.white_texture();
    let id = engine.add_object((vertices, indices), white, Some(Vec4::new(0.42, 0.44, 0.48, 1.0)))?;
    let o = engine.object(id);
    o.material.shading = w::Shading::Unlit;
    o.cast_shadows = false;
    o.transform.position = if two_d { Vec3::new(0.0, 0.0, -5.0) } else { Vec3::new(0.0, 0.003, 0.0) };
    Ok(id)
}
