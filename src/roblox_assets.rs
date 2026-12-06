//! A Roblox place's images (decals and textures) as PNGs in the project, so the imported game
//! has them without Roblox. Uploaded images ("rbxassetid://123") are downloaded with Roblox's
//! Open Cloud asset delivery API, which needs an API key of the user's (the ROBLOX_API_KEY
//! environment variable, or ~/.wrath/roblox-api-key); built-in ones ("rbxasset://textures/...")
//! are read from Roblox Studio's install, if it's on this computer.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const ASSETS_DIR: &str = "Roblox/Assets";

pub struct Assets<'a> {
    project: &'a Path,
    key: Option<String>,
    /// Content id -> the PNG's project path, or why there isn't one.
    done: HashMap<String, Result<String, String>>,
    agent: Option<ureq::Agent>,
    pub downloaded: usize,
    /// Images that needed the API key, when there isn't one.
    pub need_key: usize,
    pub failed: Vec<String>,
    /// Why Roblox refused the key, once it has: no more images are asked for then.
    pub refused: Option<String>,
    /// Images not asked for, after the key was refused.
    pub skipped: usize,
    pub meshes: usize,
    pub sounds: usize,
    /// Told what's being downloaded, for the import's progress bar.
    pub progress: Option<std::sync::Arc<crate::roblox::Progress>>,
    /// Fetching for `image_if_any`: give up early on anything that isn't an image.
    probe: bool,
}

/// The user's Roblox Open Cloud API key, if they've given one.
pub fn api_key() -> Option<String> {
    if let Ok(key) = std::env::var("ROBLOX_API_KEY") {
        if !key.trim().is_empty() {
            return Some(key.trim().to_string());
        }
    }
    let key = std::fs::read_to_string(key_file()).ok()?;
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// Whether the key comes from the ROBLOX_API_KEY environment variable (which wins over the file).
pub fn key_from_environment() -> bool {
    std::env::var("ROBLOX_API_KEY").is_ok_and(|k| !k.trim().is_empty())
}

/// Saves the API key for later imports; an empty one removes it. Only the user can read the file.
pub fn save_api_key(key: &str) -> Result<(), String> {
    let path = key_file();
    let key = key.trim();
    if key.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, key).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Where the API key is kept: in the user's home, never in a project (projects get shared).
pub fn key_file() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    home.join(".wrath").join("roblox-api-key")
}

impl<'a> Assets<'a> {
    pub fn new(project: &'a Path) -> Self {
        Self { project, key: api_key(), done: HashMap::new(), agent: None, downloaded: 0, need_key: 0, failed: Vec::new(), refused: None, skipped: 0, meshes: 0, sounds: 0, progress: None, probe: false }
    }

    /// The project path of the PNG for a content id ("rbxassetid://123", an asset URL, or
    /// "rbxasset://..."), downloading or copying it the first time.
    pub fn image(&mut self, content: &str) -> Option<String> {
        if let Some(done) = self.done.get(content) {
            return done.as_ref().ok().cloned();
        }
        let result = self.fetch_image(content);
        if let Err(e) = &result {
            if !e.is_empty() {
                self.failed.push(format!("{content}: {e}"));
            }
        }
        self.done.insert(content.to_string(), result.clone());
        result.ok()
    }

    /// `image` for an id that may not be an image at all (a sound, an animation, a mesh: scripts
    /// name all sorts): only its first bytes are looked at before it's fetched, and a miss
    /// isn't reported.
    pub fn image_if_any(&mut self, content: &str) -> Option<String> {
        if let Some(done) = self.done.get(content) {
            return done.as_ref().ok().cloned();
        }
        self.probe = true;
        let result = self.fetch_image(content);
        self.probe = false;
        self.done.insert(content.to_string(), result.clone());
        //scripts name sounds the same way: those are kept too
        if result.as_ref().is_err_and(|e| e == IS_SOUND) {
            self.sound(content);
        }
        result.ok()
    }

    /// A mesh, as an .obj in the project scaled to a 1 x 1 x 1 box, and the mesh's real size.
    pub fn mesh(&mut self, content: &str) -> Option<(String, glam::Vec3)> {
        let key = format!("mesh {content}");
        if let Some(done) = self.done.get(&key) {
            return done.as_ref().ok().and_then(|p| Some((p.clone(), obj_size(&self.project.join(p))?)));
        }
        let result = self.fetch_mesh(content);
        if let Err(e) = &result {
            if !e.is_empty() {
                self.failed.push(format!("{content}: {e}"));
            }
        }
        self.done.insert(key, result.clone().map(|(p, _)| p));
        result.ok()
    }

    fn fetch_mesh(&mut self, content: &str) -> Result<(String, glam::Vec3), String> {
        let id = asset_id(content).ok_or("not a Roblox asset id")?;
        let name = format!("Roblox/Meshes/{id}.obj");
        if let Some(size) = obj_size(&self.project.join(&name)) {
            return Ok((name, size));
        }
        self.may_download()?;
        let bytes = self.download(id)?;
        let mesh = crate::roblox_mesh::parse(&bytes)?;
        let (obj, size) = mesh.to_unit_obj();
        self.write(&name, obj.as_bytes())?;
        self.meshes += 1;
        Ok((name, size))
    }

    /// A sound, as the .ogg or .mp3 file Roblox has, in the project.
    pub fn sound(&mut self, content: &str) -> Option<String> {
        let key = format!("sound {content}");
        if let Some(done) = self.done.get(&key) {
            return done.as_ref().ok().cloned();
        }
        let result = self.fetch_sound(content);
        if let Err(e) = &result {
            if !e.is_empty() {
                self.failed.push(format!("{content}: {e}"));
            }
        }
        self.done.insert(key, result.clone());
        result.ok()
    }

    fn fetch_sound(&mut self, content: &str) -> Result<String, String> {
        if let Some(builtin) = content.strip_prefix("rbxasset://") {
            let name = format!("Roblox/Sounds/builtin/{}", builtin.replace(['/', '\\'], "_"));
            if self.project.join(&name).exists() {
                return Ok(name);
            }
            let file = studio_content().into_iter().map(|dir| dir.join(builtin)).find(|p| p.exists())
                .ok_or("not found in a Roblox Studio install on this computer")?;
            let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
            self.write(&name, &bytes)?;
            return Ok(name);
        }
        let id = asset_id(content).ok_or("not a Roblox asset id")?;
        for ext in ["ogg", "mp3", "wav"] {
            let name = format!("Roblox/Sounds/{id}.{ext}");
            if self.project.join(&name).exists() {
                return Ok(name);
            }
        }
        self.may_download()?;
        let bytes = self.download(id)?;
        if !is_sound(&bytes) {
            return Err("isn't a sound Wrath can play".into());
        }
        let ext = if bytes.starts_with(b"OggS") {
            "ogg"
        } else if bytes.starts_with(b"RIFF") {
            "wav"
        } else if bytes.starts_with(b"ID3") || (bytes.len() > 1 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0) {
            "mp3"
        } else {
            return Err("isn't a sound Wrath can play".into());
        };
        let name = format!("Roblox/Sounds/{id}.{ext}");
        self.write(&name, &bytes)?;
        self.sounds += 1;
        Ok(name)
    }

    /// Whether asking Roblox is worth it: an empty error (counted, reported once) if not.
    fn may_download(&mut self) -> Result<(), String> {
        if self.key.is_none() {
            self.need_key += 1;
            return Err(String::new());
        }
        if self.refused.is_some() {
            self.skipped += 1;
            return Err(String::new());
        }
        Ok(())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.project.join(name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())
    }

    fn fetch_image(&mut self, content: &str) -> Result<String, String> {
        if let Some(builtin) = content.strip_prefix("rbxasset://") {
            let name = format!("{ASSETS_DIR}/builtin/{}.png", Path::new(builtin).with_extension("").to_string_lossy().replace(['/', '\\'], "_"));
            if self.project.join(&name).exists() {
                return Ok(name);
            }
            let file = studio_content().into_iter().map(|dir| dir.join(builtin)).find(|p| p.exists())
                .ok_or("not found in a Roblox Studio install on this computer")?;
            let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
            if bytes.starts_with(b"DDS ") {
                let (width, height, pixels) = crate::dds::decode(&bytes)?;
                write_png(&self.project.join(&name), width, height, &pixels)?;
            } else {
                self.save(&name, &bytes)?;
            }
            return Ok(name);
        }
        let id = asset_id(content).ok_or("not a Roblox asset id")?;
        let name = format!("{ASSETS_DIR}/{id}.png");
        if self.project.join(&name).exists() {
            return Ok(name);
        }
        if self.key.is_none() {
            if !self.probe {
                self.need_key += 1;
            }
            return Err(String::new());
        }
        if self.refused.is_some() {
            if !self.probe {
                self.skipped += 1;
            }
            return Err(String::new());
        }
        let mut bytes = self.download(id)?;
        //a Decal asset is a little file naming its image: follow it once
        if !is_png(&bytes) && !is_jpeg(&bytes) {
            let text = String::from_utf8_lossy(&bytes);
            let inner = text.find("<url>").and_then(|start| asset_id(&text[start + 5..]))
                .or_else(|| text.find("rbxassetid://").and_then(|start| asset_id(&text[start..])))
                .ok_or("isn't an image")?;
            bytes = self.download(inner)?;
        }
        self.save(&name, &bytes)?;
        self.downloaded += 1;
        Ok(name)
    }

    fn download(&mut self, id: u64) -> Result<Vec<u8>, String> {
        if let Some(p) = &self.progress {
            let got = self.downloaded + self.meshes + self.sounds;
            p.say(format!("Downloading asset {id} from Roblox ({got} downloaded so far)"));
        }
        let key = self.key.clone().unwrap_or_default();
        let agent = self.agent.get_or_insert_with(|| {
            ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into()
        });
        let url = format!("https://apis.roblox.com/asset-delivery-api/v1/assetId/{id}");
        let reply = agent.get(&url).header("x-api-key", &key).config().http_status_as_error(false).build().call().map_err(|e| e.to_string())?;
        let status = reply.status().as_u16();
        if status != 200 {
            //Roblox says why in {"errors": [{"message": ...}]}
            let body = reply.into_body().read_to_string().unwrap_or_default();
            let message = serde_json::from_str::<serde_json::Value>(&body).ok()
                .and_then(|j| j.pointer("/errors/0/message").and_then(|m| m.as_str()).map(str::to_string))
                .unwrap_or(body);
            return Err(match status {
                401 => {
                    self.refused = Some("Roblox didn't accept the API key: check it was copied whole and hasn't expired or been deleted".into());
                    String::new()
                }
                403 if message.contains("Scope") => {
                    self.refused = Some(
                        "The Roblox API key doesn't have the permission to download assets: on the Creator Dashboard, edit the key \
                         and add the \"legacy-asset\" API system with the \"manage\" operation (legacy-asset:manage)"
                            .into(),
                    );
                    String::new()
                }
                403 => format!("Roblox won't share it with this key ({message})"),
                404 => "Roblox has no such asset".into(),
                429 => "Roblox says too many downloads at once; import again in a minute".into(),
                _ => format!("Roblox answered {status}: {message}"),
            });
        }
        let text = reply.into_body().read_to_string().map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let location = json.get("location").and_then(|l| l.as_str()).ok_or("Roblox didn't say where the file is")?.to_string();
        if self.probe {
            //the first bytes say what it is: images and decals (a little XML file) go on
            //(some files come gzipped: a bigger piece, of which what unzips is enough)
            let mut head = agent.get(&location).header("Range", "bytes=0-4095").call().map_err(|e| e.to_string())?;
            let whole = head.headers().get("content-range").and_then(|r| r.to_str().ok()).and_then(|r| r.rsplit('/').next()?.parse::<u64>().ok()).is_some_and(|n| n <= 4096);
            let mut start = Vec::new();
            {
                use std::io::Read;
                let mut reader = head.body_mut().with_config().limit(64 * 1024).reader();
                let mut chunk = [0u8; 1024];
                while start.len() < 64 {
                    match reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => start.extend_from_slice(&chunk[..n]),
                    }
                }
            }
            let text = String::from_utf8_lossy(&start[..start.len().min(64)]).to_lowercase();
            if is_sound(&start) {
                return Err(IS_SOUND.into());
            }
            if !(is_png(&start) || is_jpeg(&start) || text.contains("<roblox")) {
                return Err("not an image".into());
            }
            if whole && start.len() < 64 {
                return Ok(start); //that was all of it
            }
        }
        let mut reply = agent.get(&location).call().map_err(|e| e.to_string())?;
        reply.body_mut().with_config().limit(32 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())
    }

    /// Writes an image into the project as PNG (converting a JPEG).
    fn save(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.project.join(name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        if is_png(bytes) {
            return std::fs::write(&path, bytes).map_err(|e| e.to_string());
        }
        if !is_jpeg(bytes) {
            return Err("isn't a PNG or JPEG image".into());
        }
        let options = zune_jpeg::zune_core::options::DecoderOptions::default()
            .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA);
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(bytes, options);
        let pixels = decoder.decode().map_err(|e| format!("{e:?}"))?;
        let (width, height) = decoder.dimensions().ok_or("JPEG without a size")?;
        let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&pixels).map_err(|e| e.to_string())
    }
}

/// A mesh's picture laid over the part's colour, as Roblox shows it (the colour fills where the
/// picture is see-through): a new PNG next to it, or the picture itself if it's solid.
pub fn over_color(project: &Path, image: &str, color: glam::Vec3) -> Result<String, String> {
    let to_byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    let rgb = [to_byte(color.x), to_byte(color.y), to_byte(color.z)];
    let stem = image.strip_suffix(".png").unwrap_or(image);
    let name = format!("{stem}_{:02x}{:02x}{:02x}.png", rgb[0], rgb[1], rgb[2]);
    if project.join(&name).exists() {
        return Ok(name);
    }
    let file = std::fs::File::open(project.join(image)).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("image too big")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let channels = info.color_type.samples();
    if channels != 2 && channels != 4 {
        return Ok(image.to_string());
    }
    let pixels = &buffer[..info.buffer_size()];
    if pixels.chunks_exact(channels).all(|p| p[channels - 1] == 255) {
        return Ok(image.to_string());
    }
    let mut out = Vec::with_capacity(pixels.len() / channels * 3);
    for p in pixels.chunks_exact(channels) {
        let a = p[channels - 1] as u32;
        let source = if channels == 2 { [p[0]; 3] } else { [p[0], p[1], p[2]] };
        for k in 0..3 {
            out.push(((source[k] as u32 * a + rgb[k] as u32 * (255 - a) + 127) / 255) as u8);
        }
    }
    let file = std::fs::File::create(project.join(&name)).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), info.width, info.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&out).map_err(|e| e.to_string())?;
    Ok(name)
}

/// The real size a mesh .obj written by `mesh` records on its first line.
fn obj_size(path: &Path) -> Option<glam::Vec3> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(file).read_line(&mut line).ok()?;
    let numbers: Vec<f32> = line.trim().strip_prefix("# from a Roblox mesh, size ")?.split(' ').filter_map(|n| n.parse().ok()).collect();
    (numbers.len() == 3).then(|| glam::Vec3::new(numbers[0], numbers[1], numbers[2]))
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

/// What `fetch_image` says, probing, of a sound.
const IS_SOUND: &str = "a sound";

fn is_sound(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OggS") || bytes.starts_with(b"ID3") || bytes.starts_with(b"RIFF") || (bytes.len() > 1 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
}

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xD8])
}

/// The number in "rbxassetid://123", "http://www.roblox.com/asset/?id=123" and the like.
fn asset_id(content: &str) -> Option<u64> {
    let content = content.trim();
    let rest = if let Some(rest) = content.strip_prefix("rbxassetid://") {
        rest
    } else if let Some(at) = content.find("id=") {
        &content[at + 3..]
    } else {
        content
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Roblox Studio's built-in content folders on this computer.
fn studio_content() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    for app in [PathBuf::from("/Applications/RobloxStudio.app"), home.join("Applications/RobloxStudio.app")] {
        dirs.push(app.join("Contents/Resources/content"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if let Ok(versions) = std::fs::read_dir(Path::new(&local).join("Roblox").join("Versions")) {
            dirs.extend(versions.flatten().map(|v| v.path().join("content")));
        }
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn asset_ids() {
        assert_eq!(super::asset_id("rbxassetid://123"), Some(123));
        assert_eq!(super::asset_id("http://www.roblox.com/asset/?id=456"), Some(456));
        assert_eq!(super::asset_id("https://www.roblox.com/asset/?id=789&x=1"), Some(789));
        assert_eq!(super::asset_id("rbxasset://textures/a.png"), None);
    }
}
