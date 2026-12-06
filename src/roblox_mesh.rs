//! Roblox's mesh files (what a MeshPart's MeshId or a SpecialMesh's file names), read into
//! triangles and written into the project as .obj files the engine loads.
//!
//! Every version Roblox has used is read: 1.0x (text), 2.00, 3.0x, 4.0x, 5.00, and the chunked
//! 6.00 and 7.00, whose geometry may be Draco-compressed. Only the most detailed level of
//! detail is kept; bones, skinning and facial animation are left out.
use glam::{Vec2, Vec3};

#[derive(Default, Debug)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// As Roblox has them: (0, 0) is the image's top left.
    pub uvs: Vec<Vec2>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// The smallest and largest corner of what the triangles use.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut low = Vec3::splat(f32::MAX);
        let mut high = Vec3::splat(f32::MIN);
        for &i in &self.indices {
            let p = self.positions[i as usize];
            low = low.min(p);
            high = high.max(p);
        }
        if low.x > high.x { (Vec3::ZERO, Vec3::ZERO) } else { (low, high) }
    }

    /// The mesh as .obj text, moved and scaled so its box is 1 x 1 x 1 around the middle (as a
    /// MeshPart fills its Size). Gives back the box's size before that.
    pub fn to_unit_obj(&self) -> (String, Vec3) {
        let (low, high) = self.bounds();
        let size = high - low;
        let middle = (low + high) / 2.0;
        let scale = Vec3::new(1.0 / size.x.max(1e-6), 1.0 / size.y.max(1e-6), 1.0 / size.z.max(1e-6));
        let mut out = String::with_capacity(self.positions.len() * 80 + self.indices.len() * 12);
        use std::fmt::Write;
        let _ = writeln!(out, "# from a Roblox mesh, size {} {} {}", size.x, size.y, size.z);
        for p in &self.positions {
            let p = (*p - middle) * scale;
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        for n in &self.normals {
            //normals squash the opposite way to positions
            let n = (*n / scale).normalize_or_zero();
            let _ = writeln!(out, "vn {} {} {}", n.x, n.y, n.z);
        }
        for t in &self.uvs {
            //.obj counts v up from the bottom
            let _ = writeln!(out, "vt {} {}", t.x, 1.0 - t.y);
        }
        let has_normals = self.normals.len() == self.positions.len();
        let has_uvs = self.uvs.len() == self.positions.len();
        for face in self.indices.chunks_exact(3) {
            out.push('f');
            for &i in face {
                let i = i + 1;
                let _ = match (has_uvs, has_normals) {
                    (true, true) => write!(out, " {i}/{i}/{i}"),
                    (true, false) => write!(out, " {i}/{i}"),
                    (false, true) => write!(out, " {i}//{i}"),
                    (false, false) => write!(out, " {i}"),
                };
            }
            out.push('\n');
        }
        (out, size)
    }

    fn check(self) -> Result<Mesh, String> {
        let count = self.positions.len() as u32;
        if self.indices.is_empty() {
            return Err("the mesh has no triangles".into());
        }
        if self.indices.iter().any(|&i| i >= count) {
            return Err("the mesh's triangles name vertices it doesn't have".into());
        }
        Ok(self)
    }
}

/// Reads a mesh file.
pub fn parse(bytes: &[u8]) -> Result<Mesh, String> {
    let line_end = bytes.iter().take(32).position(|&b| b == b'\n').ok_or("isn't a Roblox mesh")?;
    let first = String::from_utf8_lossy(&bytes[..line_end]).trim().to_string();
    let version = first.strip_prefix("version ").ok_or("isn't a Roblox mesh")?;
    let body = &bytes[line_end + 1..];
    let mesh = match version {
        "1.00" | "1.01" => text(body, version == "1.00")?,
        "2.00" => v2(body)?,
        v if v.starts_with("3.") => v3(body)?,
        v if v.starts_with("4.") || v.starts_with("5.") => v4(body)?,
        v if v.starts_with("6.") || v.starts_with("7.") => chunked(body)?,
        other => return Err(format!("Roblox mesh version {other} isn't known")),
    };
    mesh.check()
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len()).ok_or("the mesh file is cut short")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn vec3(&mut self) -> Result<Vec3, String> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
}

/// Version 1: "[x,y,z][nx,ny,nz][u,v,w]" for every corner of every triangle.
fn text(body: &[u8], halved: bool) -> Result<Mesh, String> {
    let text = String::from_utf8_lossy(body);
    let mut lines = text.lines();
    let faces: usize = lines.next().unwrap_or("").trim().parse().map_err(|_| "the mesh file has no triangle count")?;
    let numbers: Vec<f32> = lines
        .flat_map(|l| l.split(|c: char| c == '[' || c == ']' || c == ','))
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let corners = (numbers.len() / 9).min(faces * 3);
    let mut mesh = Mesh::default();
    let scale = if halved { 0.5 } else { 1.0 };
    for c in numbers.chunks_exact(9).take(corners) {
        mesh.positions.push(Vec3::new(c[0], c[1], c[2]) * scale);
        mesh.normals.push(Vec3::new(c[3], c[4], c[5]));
        //version 1 counts v up from the bottom
        mesh.uvs.push(Vec2::new(c[6], 1.0 - c[7]));
    }
    mesh.indices = (0..corners as u32 - corners as u32 % 3).collect();
    Ok(mesh)
}

/// Vertices of `size` bytes: position, normal, uv (two or three floats), maybe colour after.
fn vertices(r: &mut Reader, count: usize, size: usize, mesh: &mut Mesh) -> Result<(), String> {
    if size < 32 {
        return Err(format!("mesh vertices of {size} bytes aren't known"));
    }
    for _ in 0..count {
        let start = r.at;
        mesh.positions.push(r.vec3()?);
        mesh.normals.push(r.vec3()?);
        mesh.uvs.push(Vec2::new(r.f32()?, r.f32()?));
        r.at = start;
        r.skip(size)?;
    }
    Ok(())
}

fn faces(r: &mut Reader, count: usize, mesh: &mut Mesh) -> Result<(), String> {
    mesh.indices.reserve(count * 3);
    for _ in 0..count * 3 {
        mesh.indices.push(r.u32()?);
    }
    Ok(())
}

/// Keeps only the triangles of the first (most detailed) level of detail.
fn first_lod(mesh: &mut Mesh, lods: &[u32]) {
    if lods.len() >= 2 {
        let (start, end) = (lods[0] as usize, lods[1] as usize);
        if start < end && end * 3 <= mesh.indices.len() {
            mesh.indices = mesh.indices[start * 3..end * 3].to_vec();
        }
    }
}

fn v2(body: &[u8]) -> Result<Mesh, String> {
    let mut r = Reader::new(body);
    let header = r.u16()? as usize;
    let vertex = r.u8()? as usize;
    let _face = r.u8()?;
    let (nv, nf) = (r.u32()? as usize, r.u32()? as usize);
    r.at = header;
    let mut mesh = Mesh::default();
    vertices(&mut r, nv, vertex, &mut mesh)?;
    faces(&mut r, nf, &mut mesh)?;
    Ok(mesh)
}

fn v3(body: &[u8]) -> Result<Mesh, String> {
    let mut r = Reader::new(body);
    let header = r.u16()? as usize;
    let vertex = r.u8()? as usize;
    let _face = r.u8()?;
    let _lod_size = r.u16()?;
    let lod_count = r.u16()? as usize;
    let (nv, nf) = (r.u32()? as usize, r.u32()? as usize);
    r.at = header;
    let mut mesh = Mesh::default();
    vertices(&mut r, nv, vertex, &mut mesh)?;
    faces(&mut r, nf, &mut mesh)?;
    let lods = (0..lod_count).map(|_| r.u32()).collect::<Result<Vec<_>, _>>()?;
    first_lod(&mut mesh, &lods);
    Ok(mesh)
}

/// Versions 4 and 5, which add bones (and 5, facial animation) after the geometry.
fn v4(body: &[u8]) -> Result<Mesh, String> {
    let mut r = Reader::new(body);
    let header = r.u16()? as usize;
    let _lod_type = r.u16()?;
    let (nv, nf) = (r.u32()? as usize, r.u32()? as usize);
    let lod_count = r.u16()? as usize;
    let bones = r.u16()? as usize;
    r.at = header;
    let mut mesh = Mesh::default();
    vertices(&mut r, nv, 40, &mut mesh)?;
    if bones > 0 {
        r.skip(nv * 8)?; //which bones move each vertex
    }
    faces(&mut r, nf, &mut mesh)?;
    let lods = (0..lod_count).map(|_| r.u32()).collect::<Result<Vec<_>, _>>()?;
    first_lod(&mut mesh, &lods);
    Ok(mesh)
}

/// Versions 6 and 7: named chunks, of which COREMESH has the geometry and LODS the levels.
fn chunked(body: &[u8]) -> Result<Mesh, String> {
    let mut r = Reader::new(body);
    let mut mesh = None;
    let mut lods = Vec::new();
    while r.at + 16 <= body.len() {
        let name = r.take(8)?;
        let version = r.u32()?;
        let size = r.u32()? as usize;
        let chunk = r.take(size)?;
        match (name, version) {
            (b"COREMESH", 1) => {
                let mut c = Reader::new(chunk);
                let nv = c.u32()? as usize;
                let mut m = Mesh::default();
                vertices(&mut c, nv, 40, &mut m)?;
                let nf = c.u32()? as usize;
                faces(&mut c, nf, &mut m)?;
                mesh = Some(m);
            }
            (b"COREMESH", 2) => {
                let mut c = Reader::new(chunk);
                let n = c.u32()? as usize;
                mesh = Some(draco(c.take(n)?)?);
            }
            (b"COREMESH", v) => return Err(format!("Roblox mesh geometry version {v} isn't known")),
            (lods_chunk, _) if lods_chunk.starts_with(b"LODS") => {
                let mut c = Reader::new(chunk);
                let _lod_type = c.u16()?;
                let _high_quality = c.u8()?;
                let count = c.u32()? as usize;
                lods = (0..count).map(|_| c.u32()).collect::<Result<Vec<_>, _>>()?;
            }
            _ => {}
        }
    }
    let mut mesh = mesh.ok_or("the mesh file has no geometry")?;
    first_lod(&mut mesh, &lods);
    Ok(mesh)
}

/// Draco-compressed geometry (as version 7 files usually have).
fn draco(bytes: &[u8]) -> Result<Mesh, String> {
    use draco_core::{DecoderBuffer, GeometryAttributeType as Kind, MeshDecoder};
    let mut buffer = DecoderBuffer::new(bytes);
    let mut decoded = draco_core::Mesh::new();
    let status = MeshDecoder::new().decode(&mut buffer, &mut decoded);
    if !status.is_ok() {
        return Err("the mesh's compressed geometry couldn't be read".into());
    }
    let points = decoded.num_points();
    let read = |kind: Kind, components: usize| decoded.named_attribute(kind).map(|a| a.read_f32s(points, components));
    let positions = read(Kind::Position, 3).ok_or("the mesh has no positions")?;
    //Roblox keeps normals as a plain three-float attribute
    let normals = read(Kind::Normal, 3).or_else(|| {
        (0..decoded.num_attributes())
            .map(|i| decoded.attribute(i))
            .find(|a| a.attribute_type() == Kind::Generic && a.num_components() == 3 && a.data_type() == draco_core::DataType::Float32)
            .map(|a| a.read_f32s(points, 3))
    });
    let uvs = read(Kind::TexCoord, 2);
    let mut mesh = Mesh {
        positions: positions.chunks_exact(3).map(Vec3::from_slice).collect(),
        normals: normals.map(|n| n.chunks_exact(3).map(Vec3::from_slice).collect()).unwrap_or_default(),
        uvs: uvs.map(|t| t.chunks_exact(2).map(Vec2::from_slice).collect()).unwrap_or_default(),
        indices: Vec::with_capacity(decoded.num_faces() * 3),
    };
    for face in decoded.faces() {
        mesh.indices.extend(face.iter().map(|p| p.0));
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_1() {
        let file = b"version 1.00\n1\n[0,0,0][0,1,0][0,0,0][2,0,0][0,1,0][1,0,0][0,0,2][0,1,0][0,1,0]";
        let mesh = super::parse(file).unwrap();
        assert_eq!(mesh.indices, [0, 1, 2]);
        assert_eq!(mesh.positions[1].x, 1.0);
        let (_, size) = mesh.to_unit_obj();
        assert_eq!(size.x, 1.0);
    }

    #[test]
    fn version_2() {
        let mut file = b"version 2.00\n".to_vec();
        file.extend(12u16.to_le_bytes());
        file.extend([36u8, 12]);
        file.extend(3u32.to_le_bytes());
        file.extend(1u32.to_le_bytes());
        for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for f in v.into_iter().chain([0.0, 0.0, 1.0, 0.5, 0.5, 0.0]) {
                file.extend(f.to_le_bytes());
            }
        }
        for i in [0u32, 1, 2] {
            file.extend(i.to_le_bytes());
        }
        let mesh = super::parse(&file).unwrap();
        assert_eq!(mesh.indices, [0, 1, 2]);
        assert_eq!(mesh.uvs[2].x, 0.5);
        assert!(super::parse(b"version 9.00\n").is_err());
        assert!(super::parse(b"not a mesh").is_err());
    }
}
