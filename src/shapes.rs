//! Built-in shapes: the engine's primitives plus a few the editor makes itself (wedge, corner
//! wedge, cylinder), which Roblox places use a lot, and rounded boxes ("roundbox", and the
//! rounder "softbox") for the default character. All of them fit the -0.5..0.5 box.

use glam::{Vec2, Vec3};
use wrath_game_engine::{MeshSource, Vertex};

fn normalise(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, ' ' | '_' | '-')).flat_map(char::to_lowercase).collect()
}

/// Whether `name` is a built-in shape of either kind.
pub fn known(name: &str) -> bool {
    mesh(name).is_some()
}

/// The mesh for a built-in shape name ("cube", "Wedge", "corner_wedge"...).
pub fn mesh(name: &str) -> Option<MeshSource<'static>> {
    if let Some(primitive) = crate::names::primitive(name) {
        return Some(MeshSource::Primitive(primitive));
    }
    let (vertices, indices) = match normalise(name).as_str() {
        "wedge" => wedge(),
        "cornerwedge" => corner_wedge(),
        "cylinder" => cylinder(32),
        "roundbox" => rounded_box(0.14),
        "softbox" => rounded_box(0.3),
        _ => return None,
    };
    Some(MeshSource::Custom(vertices, indices))
}

/// Collects triangles, turning each one so it faces the way its normals point.
#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Builder {
    fn triangle(&mut self, points: [Vec3; 3], normals: [Vec3; 3]) {
        let facing = (points[1] - points[0]).cross(points[2] - points[0]);
        let order = if facing.dot(normals[0] + normals[1] + normals[2]) < 0.0 { [0, 2, 1] } else { [0, 1, 2] };
        let n = (normals[0] + normals[1] + normals[2]).normalize_or(Vec3::Y);
        for i in order {
            let uv = planar_uv(points[i], n);
            self.indices.push(self.vertices.len() as u32);
            self.vertices.push(Vertex::new(points[i].into(), normals[i].into(), uv.into()));
        }
    }

    /// A flat polygon (corners in order around it) facing away from `inside`.
    fn face(&mut self, corners: &[Vec3], inside: Vec3) {
        let centre = corners.iter().copied().sum::<Vec3>() / corners.len() as f32;
        let mut normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3::Y);
        if normal.dot(centre - inside) < 0.0 {
            normal = -normal;
        }
        for i in 1..corners.len() - 1 {
            self.triangle([corners[0], corners[i], corners[i + 1]], [normal; 3]);
        }
    }

    fn finish(self) -> (Vec<Vertex>, Vec<u32>) {
        (self.vertices, self.indices)
    }
}

/// Texture coordinates from the two axes the face lies mostly along.
fn planar_uv(p: Vec3, normal: Vec3) -> Vec2 {
    let a = normal.abs();
    let uv = if a.x >= a.y && a.x >= a.z {
        Vec2::new(p.z, p.y)
    } else if a.y >= a.z {
        Vec2::new(p.x, p.z)
    } else {
        Vec2::new(p.x, p.y)
    };
    uv + Vec2::splat(0.5)
}

/// Roblox's wedge: a full bottom and back (+Z), sloping down to the front (-Z).
fn wedge() -> (Vec<Vertex>, Vec<u32>) {
    let h = 0.5;
    let (a, b, c, d) = (Vec3::new(-h, -h, -h), Vec3::new(h, -h, -h), Vec3::new(h, -h, h), Vec3::new(-h, -h, h));
    let (e, f) = (Vec3::new(-h, h, h), Vec3::new(h, h, h));
    let inside = Vec3::new(0.0, -0.2, 0.2);
    let mut m = Builder::default();
    m.face(&[a, b, c, d], inside); // bottom
    m.face(&[d, c, f, e], inside); // back
    m.face(&[a, b, f, e], inside); // slope
    m.face(&[a, d, e], inside); // left
    m.face(&[b, c, f], inside); // right
    m.finish()
}

/// Roblox's corner wedge: a square bottom rising to a point above its right front corner.
fn corner_wedge() -> (Vec<Vertex>, Vec<u32>) {
    let h = 0.5;
    let (a, b, c, d) = (Vec3::new(-h, -h, -h), Vec3::new(h, -h, -h), Vec3::new(h, -h, h), Vec3::new(-h, -h, h));
    let top = Vec3::new(h, h, -h);
    let inside = Vec3::new(0.2, -0.3, -0.2);
    let mut m = Builder::default();
    m.face(&[a, b, c, d], inside); // bottom
    m.face(&[b, c, top], inside); // right
    m.face(&[a, b, top], inside); // front
    m.face(&[a, d, top], inside); // left slope
    m.face(&[d, c, top], inside); // back slope
    m.finish()
}

/// A cylinder lying along X, like Roblox's: length 1, diameter 1.
fn cylinder(segments: u32) -> (Vec<Vertex>, Vec<u32>) {
    use std::f32::consts::TAU;
    let ring = |i: u32| {
        let t = i as f32 / segments as f32 * TAU;
        Vec3::new(0.0, t.cos(), t.sin())
    };
    let mut m = Builder::default();
    for i in 0..segments {
        let (n0, n1) = (ring(i), ring(i + 1));
        let (p0, p1) = (n0 * 0.5, n1 * 0.5);
        let (l, r) = (Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0));
        m.triangle([p0 + l, p0 + r, p1 + r], [n0, n0, n1]);
        m.triangle([p0 + l, p1 + r, p1 + l], [n0, n1, n1]);
        m.triangle([r, p0 + r, p1 + r], [Vec3::X; 3]);
        m.triangle([l, p1 + l, p0 + l], [Vec3::NEG_X; 3]);
    }
    m.finish()
}

/// A box with its edges and corners rounded off by `radius`: each face is a grid, flat in
/// the middle, whose outer rows bend round onto the next face.
fn rounded_box(radius: f32) -> (Vec<Vertex>, Vec<u32>) {
    use std::f32::consts::FRAC_PI_2;
    let inner = 0.5 - radius;
    //the grid lines along each face: evenly spaced round the bend, then straight across
    let bend = 4;
    let mut lines: Vec<f32> = (0..=bend).map(|k| -inner - radius * (k as f32 / bend as f32 * FRAC_PI_2).cos()).collect();
    lines.extend(lines.clone().iter().rev().map(|t| -t));
    let mut m = Builder::default();
    let round = |p: Vec3, face: Vec3| {
        let core = p.clamp(Vec3::splat(-inner), Vec3::splat(inner));
        let normal = (p - core).normalize_or(face);
        (core + normal * radius, normal)
    };
    for axis in 0..3 {
        for sign in [-1.0f32, 1.0] {
            let mut face = Vec3::ZERO;
            face[axis] = sign;
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let at = |a: f32, b: f32| {
                let mut p = face * 0.5;
                p[u] = a;
                p[v] = b;
                round(p, face)
            };
            for i in 0..lines.len() - 1 {
                for j in 0..lines.len() - 1 {
                    let c = [at(lines[i], lines[j]), at(lines[i + 1], lines[j]), at(lines[i + 1], lines[j + 1]), at(lines[i], lines[j + 1])];
                    if (c[0].0 - c[2].0).length_squared() < 1e-10 {
                        continue;
                    }
                    m.triangle([c[0].0, c[1].0, c[2].0], [c[0].1, c[1].1, c[2].1]);
                    m.triangle([c[0].0, c[2].0, c[3].0], [c[0].1, c[2].1, c[3].1]);
                }
            }
        }
    }
    m.finish()
}

/// The corners of a built-in shape that's a convex polyhedron, for collisions (None for the
/// round ones, which physics has exact shapes for).
pub fn corners(name: &str) -> Option<Vec<Vec3>> {
    let h = 0.5;
    let bottom = [Vec3::new(-h, -h, -h), Vec3::new(h, -h, -h), Vec3::new(h, -h, h), Vec3::new(-h, -h, h)];
    let mut points = bottom.to_vec();
    match normalise(name).as_str() {
        "cube" | "roundbox" | "softbox" => points.extend(bottom.map(|p| p + Vec3::Y)),
        "wedge" => points.extend([Vec3::new(-h, h, h), Vec3::new(h, h, h)]),
        "cornerwedge" => points.push(Vec3::new(h, h, -h)),
        "pyramid" => points.push(Vec3::new(0.0, h, 0.0)),
        _ => return None,
    }
    Some(points)
}
