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

    /// Frame with `text` centered above it, nearest-neighbor scaled into `out`.
    /// Only the frame is mirrored, never the text. Returns the size in screen pixels;
    /// the frame's bottom row stays the bottom row.
    pub fn render(&self, frame: usize, scale: u32, flip: bool, text: &str, out: &mut Vec<u32>) -> (u32, u32) {
        let (lw, label) = label(text);
        let (w, h) = (self.w.max(lw), self.h + LABEL_H);
        let (lx, fx) = ((w - lw) / 2, (w - self.w) / 2);
        let (sw, sh) = (w * scale, h * scale);
        out.clear();
        out.resize((sw * sh) as usize, 0);
        let src = &self.frames[frame].pixels;
        for y in 0..sh {
            let ay = y / scale;
            for x in 0..sw {
                let ax = x / scale;
                out[(y * sw + x) as usize] = if ay < LABEL_H {
                    if (lx..lx + lw).contains(&ax) { label[(ay * lw + ax - lx) as usize] } else { 0 }
                } else if (fx..fx + self.w).contains(&ax) {
                    let sx = if flip { self.w - 1 - (ax - fx) } else { ax - fx };
                    src[((ay - LABEL_H) * self.w + sx) as usize]
                } else {
                    0
                };
            }
        }
        (sw, sh)
    }
}

/// Art rows above the sprite for the label: 7 px glyphs plus a 1 px outline each side.
pub const LABEL_H: u32 = 9;
const LABEL_INK: u32 = 0xFFFF_FFFF;
const LABEL_EDGE: u32 = 0xFF48_2F66; // the sprite's outline purple

/// 5x7 pixel font, only the characters the label uses. Glyphs are trimmed to their ink.
const FONT: &[(char, [&str; 7])] = &[
    ('l', [".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."]),
    ('v', [".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#.."]),
    (':', [".....", ".....", "..#..", ".....", ".....", "..#..", "....."]),
    ('0', [".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."]),
    ('1', ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."]),
    ('2', [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"]),
    ('3', ["#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###."]),
    ('4', ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."]),
    ('5', ["#####", "#....", "####.", "....#", "....#", "#...#", ".###."]),
    ('6', ["..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###."]),
    ('7', ["#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#..."]),
    ('8', [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."]),
    ('9', [".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##.."]),
];

/// White pixel text with a purple outline, readable on light and dark backgrounds.
/// Returns (width, premultiplied pixels) at art resolution, LABEL_H rows tall.
fn label(text: &str) -> (u32, Vec<u32>) {
    let mut cols: Vec<[bool; 7]> = Vec::new();
    for ch in text.chars() {
        if ch == ' ' {
            cols.extend([[false; 7]; 3]);
            continue;
        }
        let Some((_, rows)) = FONT.iter().find(|g| g.0 == ch) else { continue };
        let ink = |x: usize, y: usize| rows[y].as_bytes()[x] == b'#';
        let used: Vec<usize> = (0..5).filter(|&x| (0..7).any(|y| ink(x, y))).collect();
        if !cols.is_empty() {
            cols.push([false; 7]);
        }
        for x in used[0]..=used[used.len() - 1] {
            cols.push(std::array::from_fn(|y| ink(x, y)));
        }
    }
    let w = cols.len() as u32 + 2;
    let ink = |x: i32, y: i32| (1..=cols.len() as i32).contains(&x) && (1..=7).contains(&y) && cols[x as usize - 1][y as usize - 1];
    let mut px = vec![0; (w * LABEL_H) as usize];
    for y in 0..LABEL_H as i32 {
        for x in 0..w as i32 {
            let edge = (-1..=1).any(|dy| (-1..=1).any(|dx| ink(x + dx, y + dy)));
            px[(y * w as i32 + x) as usize] = if ink(x, y) { LABEL_INK } else if edge { LABEL_EDGE } else { 0 };
        }
    }
    (w, px)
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
        assert_eq!((s.w, s.h), (64, 64));
        for t in crate::pet::TAGS {
            assert!(s.tags.contains_key(*t), "missing tag {t}");
        }
        let mut out = Vec::new();
        let (w, h) = s.render(0, 2, true, "lvl: 100", &mut out);
        assert_eq!((w, h), (128, 2 * (64 + LABEL_H)));
        assert_eq!(out.len(), (w * h) as usize);
        // feet convention: some opaque pixel on the bottom row of the walk frame
        assert!(out[((h - 1) * w) as usize..].iter().any(|p| p >> 24 == 255));
        // the label is drawn, in white, inside its rows
        assert!(out[..(2 * LABEL_H * w) as usize].contains(&LABEL_INK));
    }

    #[test]
    fn label_text_is_compact_and_outlined() {
        let (w, px) = label("lvl: 7");
        // ink l(3) v(5) l(3) :(1) 7(5), four 1 px gaps, space(3), 1 px outline each side
        assert_eq!(w, (3 + 5 + 3 + 1 + 5) + 4 + 3 + 2);
        assert_eq!(px.len(), (w * LABEL_H) as usize);
        assert!(px[..w as usize].iter().all(|&p| p == 0 || p == LABEL_EDGE), "top row is outline only");
    }
}
