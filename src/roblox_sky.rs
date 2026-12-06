//! A Roblox Sky's six skybox images, baked at import into one equirectangular Radiance .hdr
//! in the project: the scene's background, and the light the sky casts on everything (like
//! Roblox, whose ambient light and reflections come from its skybox).
use std::path::Path;

use glam::Vec3;

/// The faces in the order Roblox names them: Ft, Bk, Lf, Rt, Up, Dn.
pub const FACES: [&str; 6] = ["SkyboxFt", "SkyboxBk", "SkyboxLf", "SkyboxRt", "SkyboxUp", "SkyboxDn"];
/// The same, as newer places save them.
pub const FACES_NOW: [&str; 6] = ["SkyboxFrontContent", "SkyboxBackContent", "SkyboxLeftContent", "SkyboxRightContent", "SkyboxUpContent", "SkyboxDownContent"];

struct Image {
    width: usize,
    height: usize,
    /// Linear RGB, top row first.
    pixels: Vec<Vec3>,
}

fn load(path: &Path) -> Result<Image, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("image too big")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| format!("{}: {e}", path.display()))?;
    let channels = info.color_type.samples();
    let to_linear = |c: u8| (c as f32 / 255.0).powf(2.2);
    let pixels = buffer[..info.buffer_size()]
        .chunks_exact(channels)
        .map(|p| match channels {
            1 | 2 => Vec3::splat(to_linear(p[0])),
            _ => Vec3::new(to_linear(p[0]), to_linear(p[1]), to_linear(p[2])),
        })
        .collect();
    Ok(Image { width: info.width as usize, height: info.height as usize, pixels })
}

impl Image {
    /// Bilinear sample at (u, v) in 0..1 from the top left.
    fn sample(&self, u: f32, v: f32) -> Vec3 {
        let x = (u * self.width as f32 - 0.5).clamp(0.0, self.width as f32 - 1.0);
        let y = (v * self.height as f32 - 0.5).clamp(0.0, self.height as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let p = |x: usize, y: usize| self.pixels[y * self.width + x];
        p(x0, y0).lerp(p(x1, y0), fx).lerp(p(x0, y1).lerp(p(x1, y1), fx), fy)
    }
}

/// Which face a direction looks at, and where on it (u right, v down, 0..1). Roblox's front is
/// -Z; each side face is upright as seen from inside the box.
fn face_at(d: Vec3) -> (usize, f32, f32) {
    let a = d.abs();
    let (face, s, t) = if a.z >= a.x && a.z >= a.y {
        if d.z < 0.0 { (0, d.x / a.z, -d.y / a.z) } else { (1, -d.x / a.z, -d.y / a.z) }
    } else if a.x >= a.y {
        if d.x < 0.0 { (2, -d.z / a.x, -d.y / a.x) } else { (3, d.z / a.x, -d.y / a.x) }
    } else if d.y > 0.0 {
        (4, d.x / a.y, d.z / a.y)
    } else {
        (5, d.x / a.y, -d.z / a.y)
    };
    (face, (s + 1.0) / 2.0, (t + 1.0) / 2.0)
}

/// Bakes the six faces (in `FACES` order) into an equirectangular .hdr at `out`.
pub fn bake(faces: &[&Path; 6], out: &Path) -> Result<(), String> {
    let images: Vec<Image> = faces.iter().map(|p| load(p)).collect::<Result<_, _>>()?;
    let size = images.iter().map(|i| i.width).max().unwrap_or(256).clamp(128, 1024);
    let (width, height) = (size * 2, size);
    //top row first, as .hdr files are; the engine's equirect lookup has u = atan(z, x)
    let mut data = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let latitude = (0.5 - (row as f32 + 0.5) / height as f32) * std::f32::consts::PI;
        for column in 0..width {
            let longitude = ((column as f32 + 0.5) / width as f32 - 0.5) * std::f32::consts::TAU;
            let d = Vec3::new(latitude.cos() * longitude.cos(), latitude.sin(), latitude.cos() * longitude.sin());
            let (face, u, v) = face_at(d);
            data.extend(rgbe(images[face].sample(u, v)));
        }
    }
    let mut file = format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n").into_bytes();
    file.extend(data);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(out, file).map_err(|e| format!("Couldn't write {}: {e}", out.display()))
}

/// One pixel as Radiance's shared-exponent bytes.
fn rgbe(c: Vec3) -> [u8; 4] {
    let biggest = c.max_element();
    if biggest < 1e-32 {
        return [0; 4];
    }
    let exponent = biggest.log2().floor() as i32 + 1;
    let scale = 256.0 / 2f32.powi(exponent);
    let byte = |v: f32| (v * scale).clamp(0.0, 255.0) as u8;
    [byte(c.x), byte(c.y), byte(c.z), (exponent + 128) as u8]
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    #[test]
    fn faces() {
        assert_eq!(super::face_at(Vec3::NEG_Z).0, 0);
        assert_eq!(super::face_at(Vec3::Z).0, 1);
        assert_eq!(super::face_at(Vec3::NEG_X).0, 2);
        assert_eq!(super::face_at(Vec3::X).0, 3);
        assert_eq!(super::face_at(Vec3::Y).0, 4);
        assert_eq!(super::face_at(Vec3::NEG_Y).0, 5);
        let (_, u, v) = super::face_at(Vec3::new(0.0, 0.0, -1.0));
        assert!((u - 0.5).abs() < 1e-6 && (v - 0.5).abs() < 1e-6);
    }

    #[test]
    fn rgbe_round_trip() {
        let [r, _, _, e] = super::rgbe(Vec3::new(0.5, 0.25, 0.125));
        let back = (r as f32 + 0.5) * 2f32.powi(e as i32 - 136);
        assert!((back - 0.5).abs() < 0.01);
    }
}
