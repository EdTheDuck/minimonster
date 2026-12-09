//! Sprite sheet in Aseprite's json-array export format.

use serde::Deserialize;
use std::collections::HashMap;

pub struct Sheet {
    pub w: u32,
    pub h: u32,
    frames: Vec<Frame>,
    tags: HashMap<String, (usize, usize)>,
}

struct Frame {
    /// Premultiplied 0xAARRGGBB, `w * h` pixels.
    pixels: Vec<u32>,
    duration_ms: u32,
}

#[derive(Deserialize)]
struct Json {
    frames: Vec<JsonFrame>,
    meta: Meta,
}

#[derive(Deserialize)]
struct JsonFrame {
    frame: JsonRect,
    duration: u32,
}

#[derive(Deserialize)]
struct JsonRect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct Meta {
    #[serde(rename = "frameTags")]
    frame_tags: Vec<JsonTag>,
}

#[derive(Deserialize)]
struct JsonTag {
    name: String,
    from: usize,
    to: usize,
}

impl Sheet {
    pub fn load(png_bytes: &[u8], json: &str) -> Result<Sheet, String> {
        let json: Json = serde_json::from_str(json).map_err(|e| format!("sprite json: {e}"))?;
        let (sheet_w, rgba) = decode_rgba(png_bytes)?;
        let first = json.frames.first().ok_or("sprite json has no frames")?;
        let (w, h) = (first.frame.w, first.frame.h);

        let mut frames = Vec::with_capacity(json.frames.len());
        for f in &json.frames {
            if (f.frame.w, f.frame.h) != (w, h) {
                return Err("all frames must be the same size (export without --trim)".into());
            }
            let mut pixels = Vec::with_capacity((w * h) as usize);
            for y in f.frame.y..f.frame.y + h {
                for x in f.frame.x..f.frame.x + w {
                    let i = ((y * sheet_w + x) * 4) as usize;
                    let p = rgba.get(i..i + 4).ok_or("frame rect outside the png")?;
                    let a = p[3] as u32;
                    let pm = |c: u8| (c as u32 * a + 127) / 255;
                    pixels.push(a << 24 | pm(p[0]) << 16 | pm(p[1]) << 8 | pm(p[2]));
                }
            }
            frames.push(Frame { pixels, duration_ms: f.duration.max(1) });
        }

        let tags = json
            .meta
            .frame_tags
            .into_iter()
            .filter(|t| t.from <= t.to && t.to < frames.len())
            .map(|t| (t.name, (t.from, t.to)))
            .collect();
        Ok(Sheet { w, h, frames, tags })
    }

    /// First and last frame index of a tag. Unknown tags fall back to frame 0.
    pub fn tag(&self, name: &str) -> (usize, usize) {
        self.tags.get(name).copied().unwrap_or((0, 0))
    }

    pub fn duration_ms(&self, frame: usize) -> u32 {
        self.frames[frame].duration_ms
    }

    /// Straight (non-premultiplied) RGBA of one frame, for the tray icon.
    pub fn rgba(&self, frame: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.frames[frame].pixels.len() * 4);
        for &p in &self.frames[frame].pixels {
            let a = p >> 24;
            let un = |c: u32| if a == 0 { 0 } else { ((c * 255 + a / 2) / a).min(255) as u8 };
            out.extend([un(p >> 16 & 0xff), un(p >> 8 & 0xff), un(p & 0xff), a as u8]);
        }
        out
    }

    /// Nearest-neighbor scale, optional horizontal mirror, into `out` (resized to fit).
    pub fn render(&self, frame: usize, scale: u32, flip: bool, out: &mut Vec<u32>) {
        let (sw, sh) = (self.w * scale, self.h * scale);
        out.resize((sw * sh) as usize, 0);
        let src = &self.frames[frame].pixels;
        for y in 0..sh {
            let row = &src[((y / scale) * self.w) as usize..][..self.w as usize];
            for x in 0..sw {
                let sx = if flip { self.w - 1 - x / scale } else { x / scale };
                out[(y * sw + x) as usize] = row[sx as usize];
            }
        }
    }
}

fn decode_rgba(bytes: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().map_err(|e| format!("png: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("png too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("png: {e}"))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(format!("png must be 8-bit RGBA, got {:?} {:?}", info.color_type, info.bit_depth));
    }
    buf.truncate(info.buffer_size());
    Ok((info.width, buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sheet_loads_with_every_tag_the_pet_uses() {
        let s = Sheet::load(include_bytes!("../assets/imp.png"), include_str!("../assets/imp.json")).unwrap();
        assert_eq!((s.w, s.h), (32, 32));
        for t in crate::pet::TAGS {
            assert!(s.tags.contains_key(*t), "missing tag {t}");
        }
        let mut out = Vec::new();
        s.render(0, 2, true, &mut out);
        assert_eq!(out.len(), 64 * 64);
        // feet convention: some opaque pixel on the bottom row of the walk frame
        assert!(out[63 * 64..].iter().any(|p| p >> 24 == 255));
    }
}
