//! Level-up fireworks: pixel-art bursts popping around the screen for 3 seconds.
//! Pure logic. Each burst is drawn into its own small square that the caller shows
//! in a click-through window, so nothing covers the whole screen.

use crate::pet::Rect;
use std::f32::consts::TAU;

/// The whole show, in seconds.
pub const DURATION: f32 = 3.0;
/// One burst, from flash to fade.
pub const LIFE: f32 = 1.2;
/// Art pixels per side of a burst's square; scaled like the pet.
pub const CANVAS: u32 = 128;

const STARTS: [f32; 7] = [0.0, 0.25, 0.55, 0.85, 1.15, 1.45, 1.8];
const SPARKS: usize = 40; // outer ring
const INNER: usize = 14; // slower, paler inner ring
const DRAG: f32 = 2.4; // per second
const GRAVITY: f32 = 25.0; // art px per second^2
const COLORS: [[u8; 3]; 5] = [[255, 214, 92], [255, 120, 200], [110, 220, 255], [190, 150, 255], [140, 255, 170]];

pub struct Burst {
    /// Center on screen, physical px.
    pub x: i32,
    pub y: i32,
    /// Seconds after the show starts.
    pub start: f32,
    color: [u8; 3],
    /// Launch velocity of each spark, art px per second, and whether it's in the inner ring.
    sparks: Vec<(f32, f32, bool)>,
}

pub struct Show {
    pub bursts: Vec<Burst>,
}

impl Show {
    /// Bursts at random spots in the upper two thirds of `area`, fully on screen.
    pub fn new(area: Rect, scale: u32, seed: u64) -> Show {
        let mut rng = seed | 1;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % 10_000) as f32 / 10_000.0
        };
        let half = (CANVAS * scale / 2) as i32;
        let span = |lo: i32, hi: i32, r: f32| lo + ((hi - lo).max(0) as f32 * r) as i32;
        let lowest = area.top + (area.bottom - area.top) * 2 / 3;
        let bursts = STARTS
            .iter()
            .enumerate()
            .map(|(i, &start)| Burst {
                x: span(area.left + half, area.right - half, next()),
                y: span(area.top + half, lowest.max(area.top + half), next()),
                start,
                color: COLORS[(seed as usize + i) % COLORS.len()],
                sparks: (0..SPARKS + INNER)
                    .map(|s| {
                        let inner = s >= SPARKS;
                        let (n, k) = if inner { (INNER, s - SPARKS) } else { (SPARKS, s) };
                        let angle = k as f32 / n as f32 * TAU + next() * 0.15;
                        let speed = if inner { 50.0 + next() * 20.0 } else { 105.0 + next() * 35.0 };
                        (angle.cos() * speed, angle.sin() * speed, inner)
                    })
                    .collect(),
            })
            .collect();
        Show { bursts }
    }
}

impl Burst {
    /// Draws the burst `age` seconds after it popped into `out`, a square of
    /// CANVAS * scale pixels, premultiplied 0xAARRGGBB.
    pub fn draw(&self, age: f32, scale: u32, out: &mut Vec<u32>) {
        let side = CANVAS * scale;
        out.clear();
        out.resize((side * side) as usize, 0);
        let c = CANVAS as f32 / 2.0;
        if age < 0.1 {
            // a star-shaped flash where the shell bursts
            for r in -4i32..=4 {
                let a = 1.0 - r.abs() as f32 * 0.15;
                put(out, side, scale, c + r as f32, c, [255, 255, 255], a);
                put(out, side, scale, c, c + r as f32, [255, 255, 255], a);
            }
            for d in [(-1, -1), (1, -1), (-1, 1), (1, 1), (-2, -2), (2, -2), (-2, 2), (2, 2)] {
                put(out, side, scale, c + d.0 as f32, c + d.1 as f32, [255, 255, 255], 0.7);
            }
        }
        let fade = (1.0 - (age - LIFE * 0.55) / (LIFE * 0.45)).clamp(0.0, 1.0);
        let tick = (age * 20.0) as usize;
        let pale = self.color.map(|v| ((v as u32 + 255) / 2) as u8);
        for (i, &(vx, vy, inner)) in self.sparks.iter().enumerate() {
            // Late in the burst, sparks twinkle out at random.
            if age > LIFE * 0.6 && (i * 7 + tick * 13) % 3 == 0 {
                continue;
            }
            for (lag, strength) in [(0.0, 1.0), (0.035, 0.7), (0.07, 0.45), (0.105, 0.25)] {
                let t = (age - lag).max(0.0);
                let d = (1.0 - (-DRAG * t).exp()) / DRAG;
                let (x, y) = (c + vx * d, c + vy * d + 0.5 * GRAVITY * t * t);
                let rgb = if lag == 0.0 && age < 0.25 { [255, 255, 255] } else if inner { pale } else { self.color };
                put(out, side, scale, x, y, rgb, fade * strength);
                if lag == 0.0 && !inner {
                    // 2x2 heads so sparks read at high DPI
                    for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        put(out, side, scale, x + dx, y + dy, rgb, fade);
                    }
                }
            }
        }
    }
}

fn put(out: &mut [u32], side: u32, scale: u32, x: f32, y: f32, rgb: [u8; 3], alpha: f32) {
    let a = (alpha * 255.0) as u32;
    if a == 0 || x < 0.0 || y < 0.0 || x >= CANVAS as f32 || y >= CANVAS as f32 {
        return;
    }
    let pm = |v: u8| v as u32 * a / 255;
    let px = a << 24 | pm(rgb[0]) << 16 | pm(rgb[1]) << 8 | pm(rgb[2]);
    let (ax, ay) = (x as u32 * scale, y as u32 * scale);
    for row in ay..ay + scale {
        let i = (row * side + ax) as usize;
        for p in &mut out[i..i + scale as usize] {
            if px >> 24 > *p >> 24 {
                *p = px; // brightest wins where sparks overlap
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_lasts_three_seconds_and_stays_on_screen() {
        let area = Rect { left: -1920, top: 0, right: 0, bottom: 1032 };
        let show = Show::new(area, 2, 99);
        let half = (CANVAS * 2 / 2) as i32;
        for b in &show.bursts {
            assert!(b.start + LIFE <= DURATION + 1e-3, "a burst outlives the show");
            assert!(b.x - half >= area.left && b.x + half <= area.right);
            assert!(b.y - half >= area.top && b.y <= area.top + 1032 * 2 / 3);
        }
        let mut out = Vec::new();
        let lit = |out: &Vec<u32>| out.iter().filter(|&&p| p != 0).count();
        show.bursts[0].draw(0.0, 2, &mut out);
        assert!(lit(&out) > 0, "flash at the start");
        show.bursts[0].draw(0.5, 2, &mut out);
        assert!(lit(&out) > SPARKS, "sparks spread out");
        show.bursts[0].draw(LIFE, 2, &mut out);
        assert_eq!(lit(&out), 0, "gone at the end of its life");
    }
}
