//! Drawing a Roblox place's GUIs (ScreenGuis, SurfaceGuis, BillboardGuis) while it plays. The
//! Roblox scripts runtime lays them out each frame (see `step_gui` in the prelude) and leaves a
//! list of `Cmd`s in the World; this draws them over the game view with the engine's 2D overlay.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::{Mat3, Vec2, Vec3, Vec4};
use wrath_game_engine::{Engine, FontId, Rect, TextureId};

use crate::scene::{EntityId, Scene};

/// Where the commands after a `Cmd::Space` are drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Space {
    /// The game view, in pixels from its top left.
    Screen,
    /// A part's face (a SurfaceGui): canvas pixel (u, v) is at `origin + right * u + down * v`.
    Plane { origin: Vec3, right: Vec3, down: Vec3, normal: Vec3, part: Option<EntityId>, size: Vec2 },
    /// A BillboardGui: its canvas, `size` pixels, centred on where `anchor` is seen, moved by
    /// `offset` pixels. Hidden behind parts unless `on_top`.
    Billboard { anchor: Vec3, offset: Vec2, size: Vec2, on_top: bool, part: Option<EntityId> },
}

#[derive(Clone, Debug, Default)]
pub struct TextStyle {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub size: f32,
    /// 0 left/top, 1 centre, 2 right/bottom.
    pub align: (u8, u8),
    pub wrapped: bool,
    pub scaled: bool,
    pub stroke: Option<(Vec4, f32)>,
    pub line_height: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ImageStyle {
    /// 0 stretch, 1 slice, 2 tile, 3 fit, 4 crop.
    pub scale_type: u8,
    /// SliceCenter, in image pixels: left, top, right, bottom.
    pub slice: [f32; 4],
    pub slice_scale: f32,
    pub tile: Vec2,
    /// ImageRectOffset and ImageRectSize (zero size: the whole image).
    pub rect_offset: Vec2,
    pub rect_size: Vec2,
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Space(Space),
    /// A rectangle with rounded corners of `radius`; with `corners` it's shaded between the four
    /// colours (top left, top right, bottom right, bottom left).
    Rect { rect: Rect, clip: Option<Rect>, color: Vec4, radius: f32, corners: Option<[Vec4; 4]> },
    /// An outline `thickness` wide just inside `rect`.
    Stroke { rect: Rect, clip: Option<Rect>, color: Vec4, radius: f32, thickness: f32 },
    Image { rect: Rect, clip: Option<Rect>, color: Vec4, image: String, style: ImageStyle },
    Text { rect: Rect, clip: Option<Rect>, color: Vec4, text: String, style: TextStyle },
}

/// What the scripts need of the camera to lay out billboards.
#[derive(Clone, Copy, Debug)]
pub struct CameraInfo {
    pub position: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
    /// Vertical field of view, in degrees.
    pub fov: f32,
    pub view: Vec2,
    /// World to clip space (projection * view), for turning the mouse into a world point.
    pub view_proj: glam::Mat4,
}

impl Default for CameraInfo {
    fn default() -> Self {
        Self { position: Vec3::ZERO, forward: -Vec3::Z, up: Vec3::Y, fov: 70.0, view: Vec2::new(1280.0, 720.0), view_proj: glam::Mat4::IDENTITY }
    }
}

impl CameraInfo {
    pub fn of(engine: &Engine, view: Vec2) -> Self {
        let c = &engine.camera;
        let view_proj = c.projection_matrix(view.x / view.y.max(1.0)) * c.view_matrix();
        Self { position: c.position, forward: c.front.normalize_or_zero(), up: c.up, fov: c.fov, view, view_proj }
    }

    /// Where a point of the view (pixels from its top left) meets the z = 0 plane, the plane 2D
    /// games are on. None if the camera looks along that plane.
    pub fn on_ground_plane(&self, at: Vec2) -> Option<Vec3> {
        let ndc = Vec2::new(at.x / self.view.x.max(1.0) * 2.0 - 1.0, 1.0 - at.y / self.view.y.max(1.0) * 2.0);
        let inverse = self.view_proj.inverse();
        let near = inverse.project_point3(ndc.extend(-1.0));
        let far = inverse.project_point3(ndc.extend(1.0));
        let dir = far - near;
        if dir.z.abs() < 1e-6 {
            return None;
        }
        Some(near + dir * (-near.z / dir.z))
    }
}

/// The fonts and images GUIs use, loaded the first time they're drawn.
#[derive(Default)]
pub struct Gui {
    fonts: HashMap<(String, u16, bool), Option<FontId>>,
    images: HashMap<String, Option<(TextureId, Vec2)>>,
    /// The emoji font (once looked for), and each emoji's picture.
    emoji_font: Option<Option<crate::emoji::Font>>,
    emoji: HashMap<char, Option<TextureId>>,
}

/// Emoji pictures for one text: drawn in its place, a square as tall as the text size.
type Emoji = HashMap<char, TextureId>;

/// The size fonts are drawn into their atlas at; text is scaled from it.
const FONT_PIXELS: f32 = 48.0;

impl Gui {
    fn font(&mut self, engine: &mut Engine, project: &Path, style: &TextStyle, fallback: FontId) -> FontId {
        let key = (style.family.clone(), style.weight, style.italic);
        if let Some(font) = self.fonts.get(&key) {
            return font.unwrap_or(fallback);
        }
        let mut font = crate::roblox_fonts::resolve(project, &style.family, style.weight, style.italic)
            .and_then(|path| engine.load_font(&path.to_string_lossy(), FONT_PIXELS).ok());
        if font.is_none() && !style.family.contains("SourceSans") {
            //Roblox's own default, if Studio is here
            font = crate::roblox_fonts::resolve(project, "SourceSansPro", style.weight, false).and_then(|path| engine.load_font(&path.to_string_lossy(), FONT_PIXELS).ok());
        }
        self.fonts.insert(key, font);
        font.unwrap_or(fallback)
    }

    /// Pictures for the emoji in `text` (none for those the font hasn't got).
    fn emoji_in(&mut self, engine: &mut Engine, project: &Path, text: &str) -> Emoji {
        let mut found = Emoji::new();
        for c in text.chars().filter(|&c| crate::emoji::is_emoji(c)) {
            let texture = match self.emoji.get(&c) {
                Some(t) => *t,
                None => {
                    let font = self.emoji_font.get_or_insert_with(|| crate::emoji::Font::load(&crate::emoji::font_path(project)));
                    let size = crate::emoji::PIXELS;
                    let t = font.as_ref().and_then(|f| f.draw(c)).and_then(|px| engine.add_texture_rgba(size, size, &px, false).ok());
                    self.emoji.insert(c, t);
                    t
                }
            };
            if let Some(t) = texture {
                found.insert(c, t);
            }
        }
        found
    }

    fn image(&mut self, engine: &mut Engine, project: &Path, content: &str) -> Option<(TextureId, Vec2)> {
        if let Some(image) = self.images.get(content) {
            return *image;
        }
        let image = image_path(project, content).and_then(|path| {
            let size = png_size(&path)?;
            let texture = engine.load_texture(&path.to_string_lossy()).ok()?;
            Some((texture, size))
        });
        self.images.insert(content.to_string(), image);
        image
    }

    /// Draws a frame's GUI commands over the game view `view` (in window points).
    pub fn draw(&mut self, engine: &mut Engine, project: &Path, scene: &Scene, _character: Option<EntityId>, view: Rect, commands: &[Cmd], fallback: FontId) {
        if commands.is_empty() {
            return;
        }
        let origin = view.min();
        //Some(transform, offset): drawing; None: this space can't be seen
        let mut space: Option<(Option<Mat3>, Vec2)> = Some((None, origin));
        let camera = engine.camera.position;
        for cmd in commands {
            if let Cmd::Space(s) = cmd {
                space = match s {
                    Space::Screen => {
                        engine.ui_transform(None);
                        Some((None, origin))
                    }
                    Space::Plane { origin: o, right, down, normal, part: _, size } => {
                        let centre = *o + *right * size.x * 0.5 + *down * size.y * 0.5;
                        let facing = (camera - centre).dot(*normal) > 0.0;
                        let near = (camera - centre).length() < 400.0;
                        //the scene's depth hides it wherever something is in front, pixel by pixel
                        if facing && near {
                            engine.ui_world_plane(*o, *right, *down);
                            Some((Some(Mat3::IDENTITY), Vec2::ZERO))
                        } else {
                            engine.ui_transform(None);
                            None
                        }
                    }
                    Space::Billboard { anchor, offset, size, on_top, part } => {
                        engine.ui_transform(None);
                        let at = engine.world_to_screen(*anchor).map(|p| (None, p - *size * 0.5 + *offset));
                        if at.is_some() && !*on_top {
                            //measured from the near side of its part, so the part itself doesn't hide it
                            let radius = part.map_or(0.0, |p| scene.world_matrix(p).to_scale_rotation_translation().0.abs().length() * 0.5);
                            let to_camera = camera - *anchor;
                            let pull = radius.min(to_camera.length() * 0.9);
                            engine.ui_depth_at(Some(*anchor + to_camera.normalize_or_zero() * pull));
                        }
                        at
                    }
                };
                continue;
            }
            let Some((transform, offset)) = space else { continue };
            let at = |r: &Rect| Rect::new(r.x + offset.x, r.y + offset.y, r.w, r.h);
            let clip = |c: &Option<Rect>| -> Option<Rect> {
                let c = (*c)?;
                //clipping is in the window: only for flat GUIs
                if transform.is_some() {
                    return None;
                }
                let c = at(&c);
                Some(intersect(c, view))
            };
            match cmd {
                Cmd::Space(_) => {}
                Cmd::Rect { rect, clip: c, color, radius, corners } => {
                    engine.ui_clip(clip(c).or(transform.is_none().then_some(view)));
                    match corners {
                        Some(corners) => engine.ui_rounded_gradient_rect(at(rect), *radius, *corners),
                        None => engine.ui_rounded_rect(at(rect), *radius, *color),
                    }
                }
                Cmd::Stroke { rect, clip: c, color, radius, thickness } => {
                    engine.ui_clip(clip(c).or(transform.is_none().then_some(view)));
                    if *radius >= 0.5 {
                        engine.ui_rounded_rect_outline(at(rect), *radius, *thickness, *color);
                    } else {
                        engine.ui_rect_outline(at(rect), *thickness, *color);
                    }
                }
                Cmd::Image { rect, clip: c, color, image, style } => {
                    let Some((texture, size)) = self.image(engine, project, image) else { continue };
                    engine.ui_clip(clip(c).or(transform.is_none().then_some(view)));
                    draw_image(engine, texture, size, at(rect), *color, style);
                }
                Cmd::Text { rect, clip: c, color, text, style } => {
                    let font = self.font(engine, project, style, fallback);
                    let emoji = if text.chars().any(crate::emoji::is_emoji) { self.emoji_in(engine, project, text) } else { Emoji::new() };
                    engine.ui_clip(clip(c).or(transform.is_none().then_some(view)));
                    draw_text(engine, font, at(rect), *color, text, style, &emoji);
                }
            }
        }
        engine.ui_transform(None);
        engine.ui_clip(None);
    }
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// An image's file in the project: "rbxassetid://123" and the like were downloaded at import
/// into Roblox/Assets; "rbxasset://textures/x.png" came from Roblox Studio.
fn image_path(project: &Path, content: &str) -> Option<PathBuf> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    let path = if let Some(builtin) = content.strip_prefix("rbxasset://") {
        let name = Path::new(builtin).with_extension("").to_string_lossy().replace(['/', '\\'], "_");
        project.join("Roblox/Assets/builtin").join(format!("{name}.png"))
    } else {
        let rest = match content.strip_prefix("rbxassetid://") {
            Some(rest) => rest,
            None => content.find("id=").map(|at| &content[at + 3..]).unwrap_or(content),
        };
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        project.join("Roblox/Assets").join(format!("{digits}.png"))
    };
    path.is_file().then_some(path)
}

/// A PNG's size in pixels, from its header.
fn png_size(path: &Path) -> Option<Vec2> {
    use std::io::Read;
    let mut head = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    if &head[1..4] != b"PNG" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    Some(Vec2::new(w as f32, h as f32))
}

fn draw_image(engine: &mut Engine, texture: TextureId, size: Vec2, rect: Rect, color: Vec4, style: &ImageStyle) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    //the part of the image used, in pixels
    let (src_min, src_size) = if style.rect_size.x > 0.0 && style.rect_size.y > 0.0 {
        (style.rect_offset, style.rect_size)
    } else {
        (Vec2::ZERO, size)
    };
    let uv = |p: Vec2| (src_min + p) / size.max(Vec2::ONE);
    match style.scale_type {
        //Slice: the corners keep their size, the edges and middle stretch
        1 => {
            let [l, t, r, b] = style.slice;
            let (r, b) = (if r <= l { src_size.x - l } else { src_size.x - r }, if b <= t { src_size.y - t } else { src_size.y - b });
            let scale = if style.slice_scale > 0.0 { style.slice_scale } else { 1.0 };
            //corners shrink together when the rect is smaller than they are
            let fit = (rect.w / ((l + r) * scale).max(1e-3)).min(rect.h / ((t + b) * scale).max(1e-3)).min(1.0);
            let (pl, pt, pr, pb) = (l * scale * fit, t * scale * fit, r * scale * fit, b * scale * fit);
            let xs = [rect.x, rect.x + pl, rect.x + rect.w - pr, rect.x + rect.w];
            let ys = [rect.y, rect.y + pt, rect.y + rect.h - pb, rect.y + rect.h];
            let us = [0.0, l, src_size.x - r, src_size.x];
            let vs = [0.0, t, src_size.y - b, src_size.y];
            for j in 0..3 {
                for i in 0..3 {
                    let piece = Rect::new(xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]);
                    if piece.w <= 0.01 || piece.h <= 0.01 {
                        continue;
                    }
                    engine.ui_image_part(texture, piece, uv(Vec2::new(us[i], vs[j])), uv(Vec2::new(us[i + 1], vs[j + 1])), color);
                }
            }
        }
        //Tile: TileSize pieces from the top left
        2 => {
            let tile = Vec2::new(if style.tile.x > 0.5 { style.tile.x } else { rect.w }, if style.tile.y > 0.5 { style.tile.y } else { rect.h });
            let (nx, ny) = ((rect.w / tile.x).ceil() as i32, (rect.h / tile.y).ceil() as i32);
            if nx * ny > 4096 {
                return engine.ui_image_part(texture, rect, uv(Vec2::ZERO), uv(src_size), color);
            }
            for j in 0..ny {
                for i in 0..nx {
                    let x = rect.x + i as f32 * tile.x;
                    let y = rect.y + j as f32 * tile.y;
                    let w = tile.x.min(rect.x + rect.w - x);
                    let h = tile.y.min(rect.y + rect.h - y);
                    let part = Vec2::new(w / tile.x, h / tile.y) * src_size;
                    engine.ui_image_part(texture, Rect::new(x, y, w, h), uv(Vec2::ZERO), uv(part), color);
                }
            }
        }
        //Fit: as big as fits, centred
        3 => {
            let s = (rect.w / src_size.x).min(rect.h / src_size.y);
            let (w, h) = (src_size.x * s, src_size.y * s);
            let r = Rect::new(rect.x + (rect.w - w) / 2.0, rect.y + (rect.h - h) / 2.0, w, h);
            engine.ui_image_part(texture, r, uv(Vec2::ZERO), uv(src_size), color);
        }
        //Crop: fills the rect, cutting off what doesn't fit
        4 => {
            let s = (rect.w / src_size.x).max(rect.h / src_size.y);
            let shown = Vec2::new(rect.w, rect.h) / s;
            let start = (src_size - shown) / 2.0;
            engine.ui_image_part(texture, rect, uv(start), uv(start + shown), color);
        }
        _ => engine.ui_image_part(texture, rect, uv(Vec2::ZERO), uv(src_size), color),
    }
}

/// Breaks text into lines: at its line breaks and, when wrapped, between words that don't fit `width`.
/// A piece of a line: text in the font, or an emoji picture.
enum Piece<'a> {
    Text(&'a str),
    Emoji(TextureId),
}

fn pieces<'a>(line: &'a str, emoji: &Emoji) -> Vec<Piece<'a>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (at, c) in line.char_indices() {
        let picture = emoji.get(&c);
        if picture.is_some() || (!emoji.is_empty() && crate::emoji::is_invisible(c)) {
            if at > start {
                out.push(Piece::Text(&line[start..at]));
            }
            if let Some(t) = picture {
                out.push(Piece::Emoji(*t));
            }
            start = at + c.len_utf8();
        }
    }
    if start < line.len() {
        out.push(Piece::Text(&line[start..]));
    }
    out
}

/// How wide a line is, its emoji counted as squares.
fn line_width(engine: &Engine, font: FontId, size: f32, line: &str, emoji: &Emoji) -> f32 {
    if emoji.is_empty() {
        return engine.ui_text_width(font, size, line);
    }
    pieces(line, emoji).iter().map(|p| match p {
        Piece::Text(t) => engine.ui_text_width(font, size, t),
        Piece::Emoji(_) => size,
    }).sum()
}

fn lines(engine: &Engine, font: FontId, text: &str, size: f32, wrap: Option<f32>, emoji: &Emoji) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let Some(width) = wrap else {
            out.push(paragraph.to_string());
            continue;
        };
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && line_width(engine, font, size, &candidate, emoji) > width + 0.5 {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        out.push(line);
    }
    out
}

/// The largest whole text size (up to Roblox's 100) at which the text fits the rect.
fn scaled_size(engine: &Engine, font: FontId, text: &str, rect: Rect, style: &TextStyle, emoji: &Emoji) -> f32 {
    let fits = |size: f32| {
        let wrap = style.wrapped.then_some(rect.w);
        let lines = lines(engine, font, text, size, wrap, emoji);
        let height = lines.len() as f32 * size * style.line_height;
        height <= rect.h + 0.5 && lines.iter().all(|l| line_width(engine, font, size, l, emoji) <= rect.w + 0.5)
    };
    let (mut low, mut high) = (1.0f32, style.size.clamp(1.0, 100.0));
    if fits(high) {
        return high;
    }
    while high - low > 0.5 {
        let mid = ((low + high) / 2.0).floor().max(low + 0.5);
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

fn draw_text(engine: &mut Engine, font: FontId, rect: Rect, color: Vec4, text: &str, style: &TextStyle, emoji: &Emoji) {
    if text.trim().is_empty() || color.w <= 0.004 {
        return;
    }
    let size = if style.scaled { scaled_size(engine, font, text, rect, style, emoji) } else { style.size };
    if size < 1.0 {
        return;
    }
    let lines = lines(engine, font, text, size, style.wrapped.then_some(rect.w), emoji);
    let (_, line_height) = engine.ui_font_metrics(font);
    let advance = size * style.line_height.max(0.1);
    let block = lines.len() as f32 * advance;
    let top = match style.align.1 {
        0 => rect.y,
        2 => rect.y + rect.h - block,
        _ => rect.y + (rect.h - block) / 2.0,
    };
    //the font's lines are a little taller than the text size: centre them on each line
    let nudge = (advance - line_height * size) / 2.0;
    for (i, line) in lines.iter().enumerate() {
        let width = line_width(engine, font, size, line, emoji);
        let x = match style.align.0 {
            0 => rect.x,
            2 => rect.x + rect.w - width,
            _ => rect.x + (rect.w - width) / 2.0,
        };
        let line_top = top + i as f32 * advance;
        let at = Vec2::new(x, line_top + nudge);
        let parts = pieces(line, emoji);
        //the outline first (emoji have none), then the text over it
        if let Some((stroke, thickness)) = style.stroke {
            if stroke.w > 0.004 && thickness > 0.0 {
                let steps = if thickness > 2.0 { 16 } else { 8 };
                for k in 0..steps {
                    let angle = k as f32 / steps as f32 * std::f32::consts::TAU;
                    let offset = Vec2::new(angle.cos(), angle.sin()) * thickness;
                    let mut pen = at.x;
                    for p in &parts {
                        match p {
                            Piece::Text(t) => {
                                engine.ui_text(font, Vec2::new(pen, at.y) + offset, size, stroke, t);
                                pen += engine.ui_text_width(font, size, t);
                            }
                            Piece::Emoji(_) => pen += size,
                        }
                    }
                }
            }
        }
        let mut pen = at.x;
        for p in &parts {
            match p {
                Piece::Text(t) => {
                    engine.ui_text(font, Vec2::new(pen, at.y), size, color, t);
                    pen += engine.ui_text_width(font, size, t);
                }
                Piece::Emoji(texture) => {
                    let box_top = line_top + (advance - size) / 2.0;
                    engine.ui_image(*texture, Rect::new(pen, box_top, size, size), Vec4::new(1.0, 1.0, 1.0, color.w));
                    pen += size;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn image_paths() {
        let dir = std::env::temp_dir().join("wrath-gui-test");
        std::fs::create_dir_all(dir.join("Roblox/Assets")).unwrap();
        std::fs::write(dir.join("Roblox/Assets/123.png"), b"x").unwrap();
        assert!(super::image_path(&dir, "rbxassetid://123").is_some());
        assert!(super::image_path(&dir, "http://www.roblox.com/asset/?id=123").is_some());
        assert!(super::image_path(&dir, "rbxassetid://9").is_none());
        assert!(super::image_path(Path::new("/nonexistent"), "").is_none());
    }
}
