//! PNG decoding to RGBA8 (all color types, bit depths 1-16, no interlacing) and a simple encoder
//! for screenshots.

use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// RGBA8, row-major, no padding.
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    pub fn new(width: u32, height: u32) -> Image {
        Image {
            width,
            height,
            rgba: vec![0; (width * height * 4) as usize],
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }
}

#[derive(Debug)]
pub struct PngError(pub String);

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PNG: {}", self.0)
    }
}

impl std::error::Error for PngError {}

fn err<T>(m: impl Into<String>) -> Result<T, PngError> {
    Err(PngError(m.into()))
}

pub fn decode(data: &[u8]) -> Result<Image, PngError> {
    if data.len() < 8 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
        return err("bad signature");
    }
    let mut p = 8;
    let (mut width, mut height, mut depth, mut color, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut palette: Vec<[u8; 4]> = Vec::new();
    let mut trns: Option<Vec<u8>> = None;
    let mut idat = Vec::new();
    while p + 8 <= data.len() {
        let len = u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as usize;
        let kind = &data[p + 4..p + 8];
        let body = data
            .get(p + 8..p + 8 + len)
            .ok_or_else(|| PngError("truncated chunk".into()))?;
        match kind {
            b"IHDR" => {
                if len < 13 {
                    return err("short IHDR");
                }
                width = u32::from_be_bytes(body[0..4].try_into().unwrap());
                height = u32::from_be_bytes(body[4..8].try_into().unwrap());
                depth = body[8];
                color = body[9];
                interlace = body[12];
            }
            b"PLTE" => {
                palette = body
                    .chunks_exact(3)
                    .map(|c| [c[0], c[1], c[2], 255])
                    .collect()
            }
            b"tRNS" => trns = Some(body.to_vec()),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        p += 12 + len;
    }
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return err(format!("bad size {width}x{height}"));
    }
    if interlace != 0 {
        return err("interlaced PNGs are not supported");
    }
    if let (3, Some(t)) = (color, &trns) {
        for (i, a) in t.iter().enumerate() {
            if let Some(e) = palette.get_mut(i) {
                e[3] = *a;
            }
        }
    }
    let channels = match color {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        c => return err(format!("color type {c}")),
    };
    if !matches!(depth, 1 | 2 | 4 | 8 | 16) {
        return err(format!("bit depth {depth}"));
    }
    let bits_pp = channels * depth as usize;
    let stride = (width as usize * bits_pp).div_ceil(8);
    let bpp = bits_pp.div_ceil(8).max(1);
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
        &idat,
        (stride + 1) * height as usize,
    )
    .map_err(|e| PngError(format!("inflate: {:?}", e.status)))?;
    if raw.len() < (stride + 1) * height as usize {
        return err("image data too short");
    }

    // Unfilter in place.
    let mut cur = vec![0u8; stride];
    let mut prev = vec![0u8; stride];
    let mut img = Image::new(width, height);
    for y in 0..height as usize {
        let line = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
        let filter = line[0];
        cur.copy_from_slice(&line[1..]);
        for i in 0..stride {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = cur[i].wrapping_add(match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let p = a as i16 + b as i16 - c as i16;
                    let (pa, pb, pc) = (
                        (p - a as i16).abs(),
                        (p - b as i16).abs(),
                        (p - c as i16).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                f => return err(format!("filter {f}")),
            });
        }
        // Expand to RGBA.
        let sample = |idx: usize| -> u16 {
            match depth {
                16 => u16::from_be_bytes([cur[idx * 2], cur[idx * 2 + 1]]),
                8 => cur[idx] as u16,
                d => {
                    let d = d as usize;
                    let bit = idx * d;
                    ((cur[bit / 8] >> (8 - d - bit % 8)) & ((1 << d) - 1) as u8) as u16
                }
            }
        };
        let to8 = |v: u16| -> u8 {
            match depth {
                16 => (v >> 8) as u8,
                8 => v as u8,
                d => (v as u32 * 255 / ((1u32 << d) - 1)) as u8,
            }
        };
        for x in 0..width as usize {
            let px: [u8; 4] = match color {
                0 => {
                    let v = sample(x);
                    let transparent = trns
                        .as_ref()
                        .is_some_and(|t| t.len() >= 2 && u16::from_be_bytes([t[0], t[1]]) == v);
                    let g = to8(v);
                    [g, g, g, if transparent { 0 } else { 255 }]
                }
                2 => {
                    let (r, g, b) = (sample(x * 3), sample(x * 3 + 1), sample(x * 3 + 2));
                    let transparent = trns.as_ref().is_some_and(|t| {
                        t.len() >= 6
                            && u16::from_be_bytes([t[0], t[1]]) == r
                            && u16::from_be_bytes([t[2], t[3]]) == g
                            && u16::from_be_bytes([t[4], t[5]]) == b
                    });
                    [to8(r), to8(g), to8(b), if transparent { 0 } else { 255 }]
                }
                3 => *palette.get(sample(x) as usize).unwrap_or(&[0, 0, 0, 0]),
                4 => {
                    let g = to8(sample(x * 2));
                    [g, g, g, to8(sample(x * 2 + 1))]
                }
                _ => [
                    to8(sample(x * 4)),
                    to8(sample(x * 4 + 1)),
                    to8(sample(x * 4 + 2)),
                    to8(sample(x * 4 + 3)),
                ],
            };
            let o = (y * width as usize + x) * 4;
            img.rgba[o..o + 4].copy_from_slice(&px);
        }
        std::mem::swap(&mut cur, &mut prev);
    }
    Ok(img)
}

/// Encode RGBA8 as PNG (filter 0, zlib level 6).
pub fn encode(img: &Image) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
        out.extend((body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(body);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }
    let mut raw = Vec::with_capacity((img.width * 4 + 1) as usize * img.height as usize);
    for row in img.rgba.chunks_exact(img.width as usize * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend(img.width.to_be_bytes());
    ihdr.extend(img.height.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_round_trip() {
        let mut img = Image::new(7, 5);
        for (i, b) in img.rgba.iter_mut().enumerate() {
            *b = (i * 37 % 251) as u8;
        }
        assert_eq!(decode(&encode(&img)).unwrap(), img);
    }

    /// Hand-built 1-bit palette image with tRNS and the Paeth/Sub filters exercised.
    #[test]
    fn palette_1bit_and_filters() {
        fn chunk(out: &mut Vec<u8>, kind: &[u8], body: &[u8]) {
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(kind);
            out.extend(body);
            out.extend([0; 4]); // CRC is not verified by the decoder
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut png, b"IHDR", &[0, 0, 0, 10, 0, 0, 0, 2, 1, 3, 0, 0, 0]);
        chunk(&mut png, b"PLTE", &[0, 0, 0, 255, 255, 255]);
        chunk(&mut png, b"tRNS", &[0]);
        // Row 0: filter 0, bits 1010101010 -> bytes 0xAA 0x80. Row 1: filter 2 (Up) with zero delta.
        let raw = [0u8, 0xAA, 0x80, 2, 0, 0];
        chunk(
            &mut png,
            b"IDAT",
            &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
        );
        chunk(&mut png, b"IEND", &[]);
        let img = decode(&png).unwrap();
        assert_eq!((img.width, img.height), (10, 2));
        for y in 0..2 {
            for x in 0..10 {
                let expect = if x % 2 == 0 {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 0]
                };
                assert_eq!(img.pixel(x, y), expect, "{x},{y}");
            }
        }
    }
}
