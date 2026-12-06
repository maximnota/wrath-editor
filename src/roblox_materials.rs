#![cfg_attr(not(feature = "roblox-import"), allow(dead_code))]
//! Textures for Roblox's part materials (Wood, Brick, Grass...), made here from noise rather than
//! copied from Roblox. Each is a tileable grey detail texture that the part's own colour tints
//! (as in Roblox), and a normal map for its bumps. They're written into the project once, at import.
use std::f32::consts::TAU;
use std::path::Path;

use crate::scene::{Entity, Material, Shading};

/// Pixels on a side.
const SIZE: usize = 256;

/// How a material looks: its texture repeats every `tile` studs.
pub struct Look {
    pub tile: f32,
    /// How bumpy the normal map is.
    bump: f32,
}

/// The materials that get a texture (plain ones like SmoothPlastic, Neon and Glass don't).
pub fn look(material: &str) -> Option<Look> {
    let (tile, bump) = match material {
        "Wood" => (6.0, 1.5),
        "WoodPlanks" => (8.0, 3.0),
        "Brick" => (4.0, 4.0),
        "Cobblestone" => (8.0, 5.0),
        "Pebble" => (4.0, 4.0),
        "Concrete" => (8.0, 2.0),
        "Slate" => (8.0, 3.0),
        "Granite" => (6.0, 1.5),
        "Marble" => (8.0, 0.5),
        "Grass" => (6.0, 2.5),
        "Sand" => (8.0, 2.0),
        "Fabric" => (2.0, 3.0),
        "Metal" => (4.0, 0.8),
        "DiamondPlate" => (4.0, 4.0),
        "CorrodedMetal" => (8.0, 2.5),
        "Foil" => (4.0, 2.5),
        "Ice" => (8.0, 1.0),
        //these have only a photo texture (see `photo`), no made-up one
        "Rock" => (8.0, 3.0),
        "Pavement" => (8.0, 2.0),
        "CrackedLava" => (8.0, 3.0),
        "Snow" => (8.0, 1.0),
        "LeafyGrass" => (6.0, 2.5),
        _ => return None,
    };
    Some(Look { tile, bump })
}

/// How shiny or metal each material is.
fn surface(material: &str) -> Material {
    let pbr = |metallic: f32, roughness: f32| Material { shading: Shading::Pbr, metallic, roughness, ..Default::default() };
    match material {
        "Neon" => Material { shading: Shading::Unlit, ..Default::default() },
        "Metal" | "DiamondPlate" => pbr(1.0, 0.35),
        "Foil" => pbr(1.0, 0.2),
        "CorrodedMetal" => pbr(0.8, 0.7),
        "Glass" => pbr(0.0, 0.05),
        "Ice" => pbr(0.0, 0.15),
        "SmoothPlastic" | "Marble" => pbr(0.0, 0.3),
        "Plastic" => pbr(0.0, 0.55),
        _ => pbr(0.0, 0.85),
    }
}

/// Gives a part a material's look, with its textures when the project has them.
pub fn apply(e: &mut Entity, material: &str, project: &Path) {
    e.material = surface(material);
    e.texture = None;
    if let Some(look) = look(material) {
        let (texture, normal) = paths(material);
        if project.join(&texture).exists() {
            e.texture = Some(texture);
            e.material.normal_map = Some(normal);
            e.material.tile = look.tile;
        }
    }
}

/// Where a material's textures go in the project, relative to it.
pub fn paths(material: &str) -> (String, String) {
    (format!("Roblox/Materials/{material}.png"), format!("Roblox/Materials/{material}_normal.png"))
}

/// Writes the material's two textures into the project, if they aren't there already.
pub fn write(project: &Path, material: &str) -> Result<(), String> {
    let Some(look) = look(material) else { return Ok(()) };
    let (color_path, normal_path) = paths(material);
    let (color_path, normal_path) = (project.join(color_path), project.join(normal_path));
    if color_path.exists() && normal_path.exists() {
        return Ok(());
    }
    if let Some(dir) = color_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if let Some((color, normal)) = photo(material) {
        let (w, h, grey) = grey_detail(color)?;
        save_png_sized(&color_path, &grey, w, h)?;
        let (w, h, normal) = decode_rgba(normal)?;
        return save_png_sized(&normal_path, &normal, w, h);
    }
    if matches!(material, "Rock" | "Pavement" | "CrackedLava" | "Snow" | "LeafyGrass") {
        return Ok(()); //photo-only materials, in a build without the photos
    }
    let (shade, height) = generate(material);
    let grey: Vec<u8> = shade.iter().flat_map(|&v| {
        let v = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [v, v, v, 255]
    }).collect();
    save_png(&color_path, &grey)?;
    save_png(&normal_path, &normal_map(&height, look.bump))?;
    Ok(())
}

/// Real photo textures (CC0, from ambientCG; see assets/materials/LICENSE.txt) for the materials
/// that have one: the colour picture and its normal map, as PNG bytes.
#[cfg(feature = "roblox-import")]
fn photo(material: &str) -> Option<(&'static [u8], &'static [u8])> {
    macro_rules! pair {
        ($name:literal) => {
            (
                include_bytes!(concat!("../assets/materials/", $name, "_color.png")).as_slice(),
                include_bytes!(concat!("../assets/materials/", $name, "_normal.png")).as_slice(),
            )
        };
    }
    Some(match material {
        "Wood" => pair!("WoodFloor064"),
        "WoodPlanks" => pair!("Planks040"),
        "Brick" => pair!("Bricks105"),
        "Concrete" => pair!("Concrete034"),
        "Grass" | "LeafyGrass" => pair!("Grass004"),
        "Sand" => pair!("Ground054"),
        "Snow" => pair!("Snow014"),
        "Marble" => pair!("Marble012"),
        "Slate" | "Rock" => pair!("Rock063"),
        "Metal" => pair!("Metal063"),
        "Fabric" => pair!("Fabric086"),
        "Pavement" => pair!("Asphalt033"),
        "CrackedLava" => pair!("Lava004"),
        "Foil" => pair!("Foil002"),
        _ => return None,
    })
}

#[cfg(not(feature = "roblox-import"))]
fn photo(_material: &str) -> Option<(&'static [u8], &'static [u8])> {
    None
}

/// A PNG as RGBA bytes: (width, height, pixels).
fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("image too big")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let pixels = &buffer[..info.buffer_size()];
    let channels = info.color_type.samples();
    let rgba = pixels.chunks_exact(channels).flat_map(|p| match channels {
        1 => [p[0], p[0], p[0], 255],
        2 => [p[0], p[0], p[0], p[1]],
        3 => [p[0], p[1], p[2], 255],
        _ => [p[0], p[1], p[2], p[3]],
    }).collect();
    Ok((info.width, info.height, rgba))
}

/// A photo turned into a grey detail texture for the part's colour to tint, as Roblox does:
/// bright on average, with its light and dark kept but evened out a little.
fn grey_detail(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, rgba) = decode_rgba(bytes)?;
    let light: Vec<f32> = rgba.chunks_exact(4).map(|p| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0).collect();
    let n = light.len().max(1) as f32;
    let mean = light.iter().sum::<f32>() / n;
    let spread = (light.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / n).sqrt().max(1e-3);
    let gain = (0.14 / spread).min(1.5);
    let grey = light.iter().flat_map(|l| {
        let v = ((0.8 + (l - mean) * gain).clamp(0.0, 1.0) * 255.0).round() as u8;
        [v, v, v, 255]
    }).collect();
    Ok((w, h, grey))
}

fn save_png(path: &Path, rgba: &[u8]) -> Result<(), String> {
    save_png_sized(path, rgba, SIZE as u32, SIZE as u32)
}

fn save_png_sized(path: &Path, rgba: &[u8], width: u32, height: u32) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

/// Tangent-space normals from a height map (both wrap around at the edges).
fn normal_map(height: &[f32], bump: f32) -> Vec<u8> {
    let at = |x: isize, y: isize| height[(y.rem_euclid(SIZE as isize) as usize) * SIZE + x.rem_euclid(SIZE as isize) as usize];
    let strength = bump * SIZE as f32 / 64.0;
    let mut out = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE as isize {
        for x in 0..SIZE as isize {
            let du = (at(x + 1, y) - at(x - 1, y)) * 0.5 * strength;
            //image rows go down, the texture's v goes up
            let dv = -(at(x, y + 1) - at(x, y - 1)) * 0.5 * strength;
            let n = glam::Vec3::new(-du, -dv, 1.0).normalize();
            out.extend([(n.x * 0.5 + 0.5) * 255.0, (n.y * 0.5 + 0.5) * 255.0, (n.z * 0.5 + 0.5) * 255.0, 255.0].map(|v| v.round() as u8));
        }
    }
    out
}

// ---------- tileable noise ----------

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841) ^ seed.wrapping_mul(0xcb1ab31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1e995);
    h ^= h >> 15;
    (h & 0xffffff) as f32 / 0xffffff as f32
}

/// Smooth value noise on a `period`-cell grid that repeats across the texture. u, v in 0..1.
fn value(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let (x, y) = (u * period as f32, v * period as f32);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let corner = |dx: i32, dy: i32| hash((x0 + dx).rem_euclid(period), (y0 + dy).rem_euclid(period), seed);
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * s(fx);
    let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * s(fx);
    top + (bottom - top) * s(fy)
}

/// Layers of value noise, each twice as fine: 0..1.
fn fbm(u: f32, v: f32, period: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut total, mut p) = (0.0, 0.5, 0.0, period);
    for o in 0..octaves {
        sum += value(u, v, p, seed + o * 17) * amp;
        total += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / total
}

/// Cells around scattered points (Worley noise), repeating across the texture: the distance to
/// the nearest point, to the second nearest, and the nearest one's random id.
fn cells(u: f32, v: f32, period: i32, seed: u32) -> (f32, f32, f32) {
    let (x, y) = (u * period as f32, v * period as f32);
    let (cx, cy) = (x.floor() as i32, y.floor() as i32);
    let (mut d1, mut d2, mut id) = (f32::MAX, f32::MAX, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (gx, gy) = (cx + dx, cy + dy);
            let (wx, wy) = (gx.rem_euclid(period), gy.rem_euclid(period));
            let px = gx as f32 + 0.15 + hash(wx, wy, seed) * 0.7;
            let py = gy as f32 + 0.15 + hash(wx, wy, seed + 1) * 0.7;
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
                id = hash(wx, wy, seed + 2);
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1, d2, id)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A material's shade (how light each texel is, around 0.85) and height (0..1).
fn generate(material: &str) -> (Vec<f32>, Vec<f32>) {
    let mut shade = vec![0.0; SIZE * SIZE];
    let mut height = vec![0.0; SIZE * SIZE];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (u, v) = (x as f32 / SIZE as f32, y as f32 / SIZE as f32);
            let (s, h) = texel(material, u, v);
            shade[y * SIZE + x] = s;
            height[y * SIZE + x] = h;
        }
    }
    (shade, height)
}

/// Bricks or planks: rows of `per_row` blocks, every other row shifted by half a block. Returns
/// how far inside the block the point is (0 at the gap) and the block's random id.
fn blocks(u: f32, v: f32, rows: i32, per_row: i32, gap: f32, stagger: bool, seed: u32) -> (f32, f32) {
    let row = (v * rows as f32).floor() as i32;
    let shift = if stagger && row % 2 == 1 { 0.5 } else { hash(row, 0, seed + 9) * if stagger { 0.0 } else { 1.0 } };
    let bx = u * per_row as f32 + shift;
    let col = bx.floor() as i32;
    let (fx, fy) = (bx - col as f32, v * rows as f32 - row as f32);
    let w = per_row as f32 / rows as f32; //block width in rows' units, so the gap is even
    let edge = (fx.min(1.0 - fx) * w).min(fy.min(1.0 - fy));
    (smoothstep(0.0, gap, edge), hash(col.rem_euclid(per_row), row.rem_euclid(rows), seed))
}

fn texel(material: &str, u: f32, v: f32) -> (f32, f32) {
    match material {
        "Wood" => {
            let warp = fbm(u, v, 2, 3, 1) * 3.0;
            let rings = ((v * 14.0 + warp) * TAU).sin() * 0.5 + 0.5;
            let grain = fbm(u, v, 64, 2, 2);
            let s = 0.72 + rings * 0.18 + grain * 0.1;
            (s, rings * 0.6 + grain * 0.4)
        }
        "WoodPlanks" => {
            let (inside, id) = blocks(u, v, 4, 1, 0.04, false, 3);
            let grain = ((v * 40.0 + fbm(u, v, 4, 3, 4) * 6.0 + id * 10.0) * TAU).sin() * 0.5 + 0.5;
            let s = (0.68 + id * 0.2 + grain * 0.08) * (0.5 + 0.5 * inside);
            (s, inside * (0.8 + grain * 0.2))
        }
        "Brick" => {
            let (inside, id) = blocks(u, v, 4, 2, 0.06, true, 5);
            let rough = fbm(u, v, 16, 3, 6);
            let brick = 0.7 + id * 0.18 + rough * 0.1;
            let mortar = 0.9 + rough * 0.06;
            (mortar + (brick - mortar) * inside, inside * (0.85 + rough * 0.15))
        }
        "Cobblestone" | "Pebble" => {
            let (period, seed) = if material == "Pebble" { (6, 7) } else { (4, 8) };
            let (d1, d2, id) = cells(u, v, period, seed);
            let edge = smoothstep(0.0, 0.18, d2 - d1);
            let dome = (1.0 - d1 * 1.2).max(0.0).sqrt();
            let rough = fbm(u, v, 32, 2, seed + 3);
            let s = (0.66 + id * 0.24 + rough * 0.08) * (0.55 + 0.45 * edge);
            (s, edge * (0.6 * dome + 0.4) + rough * 0.05)
        }
        "Concrete" => {
            let n = fbm(u, v, 8, 5, 10);
            let pits = smoothstep(0.78, 0.9, value(u, v, 64, 11));
            (0.8 + n * 0.14 - pits * 0.12, n * 0.6 - pits * 0.4)
        }
        "Slate" => {
            let layers = fbm(u, v, 3, 4, 12);
            let steps = (layers * 6.0).fract();
            let crack = 1.0 - smoothstep(0.0, 0.05, steps.min(1.0 - steps));
            (0.7 + layers * 0.2 - crack * 0.1, layers * 0.8 - crack * 0.2)
        }
        "Granite" => {
            let n = fbm(u, v, 32, 3, 13);
            let flecks = smoothstep(0.62, 0.7, value(u, v, 96, 14));
            let light = smoothstep(0.7, 0.75, value(u, v, 80, 15));
            (0.78 + n * 0.12 - flecks * 0.25 + light * 0.12, n)
        }
        "Marble" => {
            let t = fbm(u, v, 3, 5, 16) * 7.0;
            let vein = 1.0 - smoothstep(0.0, 0.12, ((u + v) * TAU + t).sin().abs());
            (0.95 - vein * 0.22, 0.5 - vein * 0.1)
        }
        "Grass" => {
            let blades = fbm(u * 1.0, v, 48, 3, 17);
            let patches = fbm(u, v, 4, 3, 18);
            (0.72 + blades * 0.2 + patches * 0.1, blades)
        }
        "Sand" => {
            let ripple = ((v * 6.0 + fbm(u, v, 3, 3, 19) * 2.0) * TAU).sin() * 0.5 + 0.5;
            let grain = value(u, v, 128, 20);
            (0.82 + grain * 0.1 + ripple * 0.05, ripple * 0.5 + grain * 0.3)
        }
        "Fabric" => {
            let threads = 32.0;
            let wx = ((u * threads) * TAU).sin() * 0.5 + 0.5;
            let wy = ((v * threads) * TAU).sin() * 0.5 + 0.5;
            let over = if ((u * threads).floor() as i32 + (v * threads).floor() as i32) % 2 == 0 { wx } else { wy };
            let fuzz = value(u, v, 128, 21);
            (0.76 + over * 0.16 + fuzz * 0.06, over)
        }
        "Metal" => {
            let brushed = fbm(u, v * 0.02 + u * 0.0, 64, 2, 22) * 0.6 + value(u * 0.05, v, 128, 23) * 0.4;
            (0.85 + brushed * 0.1, brushed)
        }
        "DiamondPlate" => {
            //raised diamonds in a grid, alternating direction like tread plate
            let n = 8.0;
            let (cx, cy) = ((u * n).floor() as i32, (v * n).floor() as i32);
            let (fx, fy) = ((u * n).fract() - 0.5, (v * n).fract() - 0.5);
            let (a, b) = if (cx + cy) % 2 == 0 { (fx + fy, fx - fy) } else { (fx - fy, fx + fy) };
            let ridge = smoothstep(0.42, 0.3, a.abs()) * smoothstep(0.1, 0.04, b.abs());
            (0.84 + ridge * 0.1, ridge)
        }
        "CorrodedMetal" => {
            let rust = smoothstep(0.45, 0.65, fbm(u, v, 4, 5, 24));
            let pits = fbm(u, v, 32, 3, 25);
            (0.86 - rust * 0.28 + pits * 0.06, rust * 0.5 + pits * 0.5)
        }
        "Foil" => {
            let (d1, d2, _) = cells(u, v, 10, 26);
            let crease = smoothstep(0.0, 0.1, d2 - d1);
            (0.85 + crease * 0.12, crease + d1 * 0.3)
        }
        "Ice" => {
            let (d1, d2, _) = cells(u, v, 3, 27);
            let crack = 1.0 - smoothstep(0.0, 0.03, d2 - d1);
            let frost = fbm(u, v, 16, 3, 28);
            (0.94 + frost * 0.05 - crack * 0.06, 0.5 - crack * 0.3 + frost * 0.1)
        }
        _ => (1.0, 0.5),
    }
}
