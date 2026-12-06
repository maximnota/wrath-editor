//! Reads the DDS images Roblox Studio keeps its built-in textures in (particles' especially):
//! DXT1, DXT3 and DXT5 compressed, or plain 32-bit. Only the full-size image is read.

/// Width, height and RGBA pixels, top row first.
pub fn decode(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if bytes.len() < 128 || &bytes[..4] != b"DDS " {
        return Err("isn't a DDS image".into());
    }
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (height, width) = (u32_at(12), u32_at(16));
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err("DDS image of an odd size".into());
    }
    let fourcc = &bytes[84..88];
    let data = &bytes[128..];
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];
    let block_size = match fourcc {
        b"DXT1" => 8,
        b"DXT3" | b"DXT5" => 16,
        _ => {
            //uncompressed: 32 bits a pixel, BGRA (as DDS files usually are)
            if u32_at(88) != 32 || data.len() < w * h * 4 {
                return Err(format!("DDS format {:?} isn't known", String::from_utf8_lossy(fourcc)));
            }
            let (r, g, b, a) = (u32_at(92), u32_at(96), u32_at(100), u32_at(104));
            let channel = |p: u32, mask: u32| if mask == 0 { 255 } else { ((p & mask) >> mask.trailing_zeros()) as u8 };
            for (i, px) in data[..w * h * 4].chunks_exact(4).enumerate() {
                let p = u32::from_le_bytes(px.try_into().unwrap());
                out[i * 4..i * 4 + 4].copy_from_slice(&[channel(p, r), channel(p, g), channel(p, b), channel(p, a)]);
            }
            return Ok((width, height, out));
        }
    };
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    if data.len() < bw * bh * block_size {
        return Err("the DDS image is cut short".into());
    }
    for by in 0..bh {
        for bx in 0..bw {
            let block = &data[(by * bw + bx) * block_size..][..block_size];
            let (alpha, colour) = if block_size == 16 { (Some(&block[..8]), &block[8..]) } else { (None, block) };
            let mut pixels = colours(colour, alpha.is_none());
            match (fourcc, alpha) {
                (b"DXT3", Some(a)) => {
                    for (i, p) in pixels.iter_mut().enumerate() {
                        let nibble = (a[i / 2] >> ((i % 2) * 4)) & 15;
                        p[3] = nibble * 17;
                    }
                }
                (b"DXT5", Some(a)) => {
                    let levels = alpha_levels(a[0], a[1]);
                    let bits = a[2..8].iter().enumerate().fold(0u64, |acc, (i, &b)| acc | (b as u64) << (8 * i));
                    for (i, p) in pixels.iter_mut().enumerate() {
                        p[3] = levels[((bits >> (3 * i)) & 7) as usize];
                    }
                }
                _ => {}
            }
            for (i, p) in pixels.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * 4..][..4].copy_from_slice(p);
                }
            }
        }
    }
    Ok((width, height, out))
}

fn colours(block: &[u8], dxt1: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let rgb = |c: u16| [((c >> 11) & 31) as u32 * 255 / 31, ((c >> 5) & 63) as u32 * 255 / 63, (c & 31) as u32 * 255 / 31];
    let (a, b) = (rgb(c0), rgb(c1));
    let mix = |wa: u32, wb: u32, d: u32| [0, 1, 2].map(|k| ((a[k] * wa + b[k] * wb) / d) as u8);
    let opaque = |c: [u32; 3]| [c[0] as u8, c[1] as u8, c[2] as u8, 255];
    let palette: [[u8; 4]; 4] = if c0 > c1 || !dxt1 {
        let (m1, m2) = (mix(2, 1, 3), mix(1, 2, 3));
        [opaque(a), opaque(b), [m1[0], m1[1], m1[2], 255], [m2[0], m2[1], m2[2], 255]]
    } else {
        let m = mix(1, 1, 2);
        [opaque(a), opaque(b), [m[0], m[1], m[2], 255], [0, 0, 0, 0]]
    };
    let bits = u32::from_le_bytes(block[4..8].try_into().unwrap());
    std::array::from_fn(|i| palette[((bits >> (2 * i)) & 3) as usize])
}

fn alpha_levels(a0: u8, a1: u8) -> [u8; 8] {
    let (a, b) = (a0 as u32, a1 as u32);
    if a0 > a1 {
        std::array::from_fn(|i| match i {
            0 => a0,
            1 => a1,
            i => ((a * (8 - i as u32) + b * (i as u32 - 1)) / 7) as u8,
        })
    } else {
        std::array::from_fn(|i| match i {
            0 => a0,
            1 => a1,
            6 => 0,
            7 => 255,
            i => ((a * (6 - i as u32) + b * (i as u32 - 1)) / 5) as u8,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dxt5_block() {
        let mut file = vec![0u8; 128];
        file[..4].copy_from_slice(b"DDS ");
        file[12..16].copy_from_slice(&4u32.to_le_bytes());
        file[16..20].copy_from_slice(&4u32.to_le_bytes());
        file[84..88].copy_from_slice(b"DXT5");
        //alpha all 200; colour all white
        file.extend([200, 100, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
        let (w, h, px) = super::decode(&file).unwrap();
        assert_eq!((w, h), (4, 4));
        assert_eq!(&px[..4], &[255, 255, 255, 200]);
    }
}
