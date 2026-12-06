//! Emoji in GUI text, as Roblox shows them: drawn from the Twemoji colour font Roblox Studio has
//! (copied into the project's Roblox/Fonts at import). Each emoji is a stack of glyphs, each in
//! one colour of the font's palette (OpenType COLR/CPAL), drawn into a picture once.
use std::path::{Path, PathBuf};

/// The size emoji pictures are made at, in pixels.
pub const PIXELS: u32 = 64;

/// Whether a character is an emoji (drawn as a picture rather than with the text's font).
pub fn is_emoji(c: char) -> bool {
    let c = c as u32;
    (0x1F000..=0x1FAFF).contains(&c) || (0x2600..=0x27BF).contains(&c) || (0x2B00..=0x2BFF).contains(&c) || c == 0x2122 || c == 0x2139 || (0x2190..=0x21FF).contains(&c) || (0x2300..=0x23FF).contains(&c)
}

/// Characters that join or style emoji and take no room themselves.
pub fn is_invisible(c: char) -> bool {
    matches!(c as u32, 0xFE0E | 0xFE0F | 0x200D | 0x20E3) || (0x1F3FB..=0x1F3FF).contains(&(c as u32))
}

/// The project's copy of the emoji font.
pub fn font_path(project: &Path) -> PathBuf {
    project.join("Roblox/Fonts/TwemojiMozilla.ttf")
}

pub struct Font {
    data: Vec<u8>,
}

impl Font {
    pub fn load(path: &Path) -> Option<Font> {
        let data = std::fs::read(path).ok()?;
        ttf_parser::Face::parse(&data, 0).ok()?;
        Some(Font { data })
    }

    /// The emoji as RGBA pixels, PIXELS square (None: the font hasn't got it).
    pub fn draw(&self, c: char) -> Option<Vec<u8>> {
        let face = ttf_parser::Face::parse(&self.data, 0).ok()?;
        let glyph = face.glyph_index(c)?;
        let layers = layers(&face, glyph.0).unwrap_or_else(|| vec![(glyph.0, [0, 0, 0, 255])]);
        let size = PIXELS as usize;
        let mut out = vec![0f32; size * size * 4];
        //the em square fills the picture, its descent at the bottom
        let scale = PIXELS as f32 / face.units_per_em() as f32;
        let descent = -(face.descender() as f32) * scale;
        let height = (face.ascender() - face.descender()) as f32 * scale;
        let lift = descent + (PIXELS as f32 - height) / 2.0;
        for (layer, rgba) in layers {
            let mut path = Lines { lines: Vec::new(), start: (0.0, 0.0), at: (0.0, 0.0), scale, lift, size: PIXELS as f32 };
            if face.outline_glyph(ttf_parser::GlyphId(layer), &mut path).is_none() {
                continue;
            }
            let coverage = fill(&path.lines, size);
            for (i, &cov) in coverage.iter().enumerate() {
                let a = cov * rgba[3] as f32 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let at = i * 4;
                for k in 0..3 {
                    out[at + k] = out[at + k] * (1.0 - a) + rgba[k] as f32 / 255.0 * a;
                }
                out[at + 3] = out[at + 3] * (1.0 - a) + a;
            }
        }
        //out is premultiplied: back to straight colour
        Some(
            out.chunks_exact(4)
                .flat_map(|p| {
                    let a = p[3];
                    let un = |v: f32| if a > 0.0 { (v / a * 255.0).min(255.0) as u8 } else { 0 };
                    [un(p[0]), un(p[1]), un(p[2]), (a * 255.0) as u8]
                })
                .collect(),
        )
    }
}

/// A glyph's outline as straight lines, in pixels (y down).
struct Lines {
    lines: Vec<[f32; 4]>,
    start: (f32, f32),
    at: (f32, f32),
    scale: f32,
    lift: f32,
    size: f32,
}

impl Lines {
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale, self.size - (y * self.scale + self.lift))
    }
    fn line(&mut self, to: (f32, f32)) {
        self.lines.push([self.at.0, self.at.1, to.0, to.1]);
        self.at = to;
    }
}

impl ttf_parser::OutlineBuilder for Lines {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = self.point(x, y);
        self.start = self.at;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.line(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at, self.point(x1, y1), self.point(x, y));
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            self.line((u * u * a.0 + 2.0 * u * t * b.0 + t * t * c.0, u * u * a.1 + 2.0 * u * t * b.1 + t * t * c.1));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.at, self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
            self.line((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
        }
    }
    fn close(&mut self) {
        let start = self.start;
        if self.at != start {
            self.line(start);
        }
    }
}

/// How much of each pixel the outline covers (nonzero winding), 4 x 4 samples a pixel.
fn fill(lines: &[[f32; 4]], size: usize) -> Vec<f32> {
    const N: usize = 4;
    let mut coverage = vec![0f32; size * size];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..size * N {
        let y = (row as f32 + 0.5) / N as f32;
        crossings.clear();
        for l in lines {
            let (x0, y0, x1, y1) = (l[0], l[1], l[2], l[3]);
            if (y0 <= y) != (y1 <= y) {
                let x = x0 + (y - y0) / (y1 - y0) * (x1 - x0);
                crossings.push((x, if y1 > y0 { 1 } else { -1 }));
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        for i in 0..crossings.len() {
            winding += crossings[i].1;
            if winding != 0 && i + 1 < crossings.len() {
                let (from, to) = (crossings[i].0, crossings[i + 1].0);
                //each sample column inside the span
                let first = ((from * N as f32 - 0.5).ceil().max(0.0)) as usize;
                let last = ((to * N as f32 - 0.5).floor()).min((size * N) as f32 - 1.0);
                if last < 0.0 {
                    continue;
                }
                for sx in first..=(last as usize) {
                    coverage[(row / N) * size + sx / N] += 1.0 / (N * N) as f32;
                }
            }
        }
    }
    coverage
}

/// A colour glyph's layers, bottom first: glyph and RGBA (from palette 0).
fn layers(face: &ttf_parser::Face, glyph: u16) -> Option<Vec<(u16, [u8; 4])>> {
    let colr = face.raw_face().table(ttf_parser::Tag::from_bytes(b"COLR"))?;
    let cpal = face.raw_face().table(ttf_parser::Tag::from_bytes(b"CPAL"))?;
    let u16_at = |t: &[u8], at: usize| t.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let u32_at = |t: &[u8], at: usize| t.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let bases = u16_at(colr, 2)? as usize;
    let base_at = u32_at(colr, 4)? as usize;
    let layer_at = u32_at(colr, 8)? as usize;
    //base glyph records are sorted by glyph: binary search
    let (mut low, mut high) = (0, bases);
    let mut found = None;
    while low < high {
        let mid = (low + high) / 2;
        let g = u16_at(colr, base_at + mid * 6)?;
        if g == glyph {
            found = Some(mid);
            break;
        } else if g < glyph {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    let record = base_at + found? * 6;
    let (first, count) = (u16_at(colr, record + 2)? as usize, u16_at(colr, record + 4)? as usize);
    let colours_at = u32_at(cpal, 8)? as usize;
    let palette_start = u16_at(cpal, 12)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in first..first + count {
        let g = u16_at(colr, layer_at + i * 4)?;
        let index = u16_at(colr, layer_at + i * 4 + 2)?;
        let rgba = if index == 0xFFFF {
            [0, 0, 0, 255]
        } else {
            let c = colours_at + (palette_start + index as usize) * 4;
            let bgra = cpal.get(c..c + 4)?;
            [bgra[2], bgra[1], bgra[0], bgra[3]]
        };
        out.push((g, rgba));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn spots_emoji() {
        assert!(super::is_emoji('🛒'));
        assert!(super::is_emoji('✨'));
        assert!(!super::is_emoji('S'));
        assert!(super::is_invisible('\u{FE0F}'));
    }

    #[test]
    fn draws_twemoji() {
        let path = std::path::Path::new("/Applications/RobloxStudio.app/Contents/Resources/content/fonts/TwemojiMozilla.ttf");
        let Some(font) = super::Font::load(path) else { return }; //no Studio here
        let pixels = font.draw('🛒').unwrap();
        std::fs::write(std::env::temp_dir().join("emoji-test.rgba"), &pixels).ok();
        assert!(pixels.chunks_exact(4).filter(|p| p[3] > 128).count() > 500);
    }
}
