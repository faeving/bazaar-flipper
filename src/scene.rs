//! Background pictures and pixel sprites, all drawn in code.

use eframe::egui::{Color32, ColorImage};

fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

// ======================= Pixel market =======================

/// Colours of the market scene, in day and night versions.
struct Paint {
    sky1: u32, sky2: u32, orb: u32, cloud: u32, tree1: u32, tree2: u32, fence: u32, post: u32,
    g1: u32, g2: u32, awn: u32, awn2: u32, wood: u32, wood2: u32, cloak: u32, cloak2: u32,
}

const DAY: Paint = Paint {
    sky1: 0x4fb3ae, sky2: 0x8fd0c4, orb: 0xfff1b0, cloud: 0xe9dccb, tree1: 0x2f6b45, tree2: 0x1f4f37, fence: 0x6b6a93, post: 0x8a4038,
    g1: 0x7a4527, g2: 0x5e331c, awn: 0xd9443a, awn2: 0xfbeede, wood: 0x9b5a34, wood2: 0x6f3c22, cloak: 0xf0b41c, cloak2: 0xc27f10,
};
const NIGHT: Paint = Paint {
    sky1: 0x141a3a, sky2: 0x28305c, orb: 0xeef0ff, cloud: 0x3b4474, tree1: 0x1d3a3c, tree2: 0x132a2f, fence: 0x34365c, post: 0x4c2b3a,
    g1: 0x3b2830, g2: 0x291b23, awn: 0x7d3a8f, awn2: 0xc9c4dd, wood: 0x5d3d3a, wood2: 0x402827, cloak: 0xd79a2a, cloak2: 0x9c6618,
};

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<Color32>,
    /// Everything is drawn shifted by this much.
    at: (i32, i32),
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self { w, h, px: vec![Color32::TRANSPARENT; (w * h) as usize], at: (0, 0) }
    }

    fn r(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let (x, y) = (x + self.at.0, y + self.at.1);
        for yy in y.max(0)..(y + h).min(self.h) {
            for xx in x.max(0)..(x + w).min(self.w) {
                self.px[(yy * self.w + xx) as usize] = hex(c);
            }
        }
    }

    fn tree(&mut self, x: i32, y: i32, c: u32) {
        for i in 0..6 {
            self.r(x - 2 - i * 3 / 2, y + i * 5, 5 + i * 3, 6, c);
        }
    }

    fn fence(&mut self, y: i32, p: &Paint) {
        for row in 0..7 {
            for x in ((row % 2) * 2..self.w).step_by(4) {
                self.r(x, y + row * 2, 2, 2, p.fence);
            }
        }
    }

    fn stall(&mut self, p: &Paint) {
        self.r(10, 74, 2, 44, p.wood2);
        self.r(52, 74, 2, 44, p.wood2);
        self.r(12, 80, 40, 22, p.wood2);
        for i in 0..8 {
            let (x0, x1) = (6 + i * 13 / 2, 6 + (i + 1) * 13 / 2);
            let c = if i % 2 == 1 { p.awn2 } else { p.awn };
            self.r(x0, 64, x1 - x0, 10, c);
            self.r(x0 + 1, 74, x1 - x0 - 2, 3, c);
        }
        self.r(8, 61, 48, 3, p.wood);
        // Trader
        self.r(25, 80, 13, 4, p.cloak);
        self.r(23, 84, 17, 18, p.cloak);
        self.r(23, 94, 3, 8, p.cloak2);
        self.r(37, 88, 3, 14, p.cloak2);
        self.r(27, 83, 9, 7, 0x1a1210);
        self.r(29, 85, 2, 2, 0xffe98a);
        self.r(33, 85, 2, 2, 0xffe98a);
        // Little TV on the counter
        self.r(43, 92, 9, 8, 0x2a2422);
        self.r(44, 93, 7, 5, 0x7be0d0);
        for (x, y) in [(45, 96), (46, 95), (47, 96), (48, 94)] {
            self.r(x, y, 1, 1, 0xd9443a);
        }
        self.r(45, 89, 1, 3, 0xcfc8c0);
        self.r(49, 89, 1, 3, 0xcfc8c0);
        // Ingots and coins
        self.r(13, 97, 6, 3, 0xd9783a);
        self.r(14, 94, 6, 3, 0xd9783a);
        self.r(14, 94, 6, 1, 0xffb27a);
        self.r(20, 97, 4, 3, 0xf2c230);
        self.r(20, 95, 4, 1, 0xf2c230);
        self.r(20, 93, 4, 1, 0xf2c230);
        // Counter
        self.r(8, 100, 48, 5, p.wood);
        self.r(10, 105, 44, 15, p.wood2);
        for x in (10..54).step_by(9) {
            self.r(x, 105, 1, 15, p.wood);
        }
        self.r(26, 108, 12, 8, p.awn2);
        self.r(28, 110, 8, 1, p.wood2);
        self.r(28, 113, 5, 1, p.wood2);
    }

    fn customer(&mut self, p: &Paint) {
        self.r(8, 118, 12, 5, 0xe0b48c);
        self.r(7, 115, 14, 4, p.awn);
        self.r(10, 112, 8, 3, p.awn);
        self.r(6, 123, 16, 14, p.fence);
        self.r(6, 123, 3, 14, p.post);
        self.r(22, 125, 5, 3, p.fence);
        self.r(26, 122, 4, 4, 0xf2c230);
        for x in [8, 15] {
            self.r(x, 137, 5, 7, p.g2);
        }
        self.r(7, 143, 6, 2, 0x1a1210);
        self.r(15, 143, 6, 2, 0x1a1210);
    }

    fn cat(&mut self, p: &Paint) {
        self.r(42, 126, 15, 13, p.wood);
        self.r(42, 126, 15, 2, p.wood2);
        self.r(42, 131, 15, 1, p.wood2);
        self.r(42, 137, 15, 2, p.wood2);
        for (x, y, w, h) in [(45, 118, 8, 8), (44, 114, 7, 6), (44, 112, 2, 2), (49, 112, 2, 2), (53, 121, 3, 2), (55, 117, 2, 4)] {
            self.r(x, y, w, h, 0x1a1210);
        }
        self.r(45, 116, 1, 1, 0xffe98a);
        self.r(48, 116, 1, 1, 0xffe98a);
    }

    fn image(self) -> ColorImage {
        ColorImage { size: [self.w as usize, self.h as usize], pixels: self.px }
    }
}

/// Wide market scene that fills the window behind the glass panels.
pub fn market(dark: bool) -> ColorImage {
    let p = if dark { &NIGHT } else { &DAY };
    let (w, h) = (176, 100);
    let mut c = Canvas::new(w, h);
    c.r(0, 0, w, h, p.sky1);
    c.r(0, 30, w, 40, p.sky2);
    for x in (0..w).step_by(4) {
        c.r(x, 28, 2, 2, p.sky2);
    }
    c.r(146, 8, 12, 12, p.orb);
    c.r(148, 6, 8, 16, p.orb);
    c.r(144, 10, 16, 8, p.orb);
    for (x, y, k) in [(12, 12, 22), (60, 7, 26), (104, 18, 20), (-6, 26, 18), (128, 33, 24)] {
        c.r(x, y, k, 3, p.cloud);
        c.r(x + 5, y - 3, k - 11, 3, p.cloud);
    }
    for k in 0..17 {
        c.tree(k * 11 - 2, 32 + (k * 7) % 13, if k % 2 == 1 { p.tree2 } else { p.tree1 });
    }
    c.r(0, 62, w, 12, p.tree2);
    c.r(0, 61, w, 2, p.fence);
    c.fence(63, p);
    for x in (8..w).step_by(32) {
        c.r(x, 57, 2, 24, p.post);
    }
    c.r(0, 77, w, 23, p.g1);
    for k in 0..60 {
        c.r((k * 37) % w, 80 + (k * 11) % 19, 3 + (k % 3) * 2, 1, p.g2);
    }
    // String of lights
    let sag = |x: i32| 24 + (5.0 * ((x % 44) as f32 / 44.0 * std::f32::consts::PI).sin()).round() as i32;
    for x in (0..w).step_by(2) {
        c.r(x, sag(x), 2, 1, p.wood2);
    }
    for (i, x) in (6..w).step_by(11).enumerate() {
        c.r(x, sag(x) + 1, 3, 3, [p.awn, p.orb, p.cloak][i % 3]);
    }
    c.at = (9, -24);
    c.stall(p);
    c.at = (112, -48);
    c.customer(p);
    c.at = (101, -43);
    c.cat(p);
    c.image()
}

/// Tall version for the side of the Retro main menu.
pub fn market_side(dark: bool) -> ColorImage {
    let p = if dark { &NIGHT } else { &DAY };
    let (w, h) = (64, 152);
    let mut c = Canvas::new(w, h);
    c.r(0, 0, w, h, p.sky1);
    c.r(0, 34, w, 30, p.sky2);
    for x in (0..w).step_by(4) {
        c.r(x, 32, 2, 2, p.sky2);
    }
    c.r(43, 10, 10, 10, p.orb);
    c.r(45, 8, 6, 14, p.orb);
    c.r(41, 12, 14, 6, p.orb);
    for (x, y, k) in [(6, 20, 16), (10, 17, 8), (34, 30, 20), (40, 27, 9), (-2, 42, 12)] {
        c.r(x, y, k, 3, p.cloud);
    }
    for (x, y, t) in [(8, 44, p.tree1), (28, 50, p.tree2), (50, 42, p.tree1), (64, 52, p.tree2), (-1, 54, p.tree2)] {
        c.tree(x, y, t);
    }
    c.r(0, 74, w, 8, p.tree2);
    c.r(0, 72, w, 2, p.fence);
    c.fence(74, p);
    c.r(4, 68, 2, 24, p.post);
    c.r(58, 68, 2, 24, p.post);
    c.r(0, 88, w, 64, p.g1);
    for i in 0..34 {
        c.r((i * 23) % 62, 92 + (i * 17) % 58, 3 + (i % 3) * 2, 1, p.g2);
    }
    c.stall(p);
    c.customer(p);
    c.cat(p);
    c.image()
}

// ======================= Smooth lake view =======================

/// Mountains, hills and a lake for the Apple look.
pub fn lake(dark: bool) -> ColorImage {
    let [s1, s2, sun, cl, h1, h2, h3, h4, wat] = if dark {
        [0x0a1330, 0x2b3f78, 0xeef1ff, 0x5b6ca3, 0x2c3d6b, 0x1f3f58, 0x173445, 0x0f2532, 0x31508f]
    } else {
        [0x5fb2f2, 0xcfeaf8, 0xfff3c2, 0xffffff, 0xa9cfe0, 0x7dbfae, 0x5da978, 0x3f8c58, 0x9ad4ee]
    }
    .map(hex);
    let (w, h) = (1120usize, 720usize);
    let k = 1400.0 / w as f32;
    let peaks = [(0.0, 520.0), (170.0, 360.0), (300.0, 470.0), (490.0, 280.0), (700.0, 490.0), (850.0, 370.0), (1050.0, 540.0), (1180.0, 450.0), (1400.0, 600.0)];
    let ridge = |x: f32| {
        let i = peaks.windows(2).position(|p| x <= p[1].0).unwrap_or(peaks.len() - 2);
        let (a, b): ((f32, f32), (f32, f32)) = (peaks[i], peaks[i + 1]);
        a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
    };
    // Round blobs that make up the clouds: x, y, radius.
    let puffs = [(175.0, 145.0, 28.0), (217.0, 136.0, 36.0), (140.0, 160.0, 18.0), (262.0, 160.0, 18.0), (740.0, 88.0, 21.0), (770.0, 82.0, 26.0), (714.0, 98.0, 14.0), (806.0, 98.0, 14.0), (1235.0, 290.0, 23.0), (1269.0, 283.0, 30.0), (1205.0, 302.0, 15.0), (1310.0, 302.0, 15.0)];
    let cover = |edge: f32| (edge / k + 0.5).clamp(0.0, 1.0); // soft one-pixel edge
    let mut px = Vec::with_capacity(w * h);
    for j in 0..h {
        let y = j as f32 * k;
        for i in 0..w {
            let x = i as f32 * k;
            let mut c = mix(s1, s2, y / 630.0);
            let d = ((x - 1130.0).powi(2) + (y - 170.0).powi(2)).sqrt();
            c = mix(c, sun, 0.25 * cover(150.0 - d));
            c = mix(c, sun, cover(78.0 - d));
            if y < 340.0 {
                let mut m: f32 = 0.0;
                for (px, py, r) in puffs {
                    m = m.max(cover(r - ((x - px).powi(2) + (y - py).powi(2)).sqrt()));
                }
                for (x0, x1, y0, y1) in [(140.0, 262.0, 142.0, 178.0), (714.0, 806.0, 84.0, 112.0), (1205.0, 1310.0, 287.0, 317.0)] {
                    m = m.max(cover((x - x0).min(x1 - x)).min(cover((y - y0).min(y1 - y))));
                }
                c = mix(c, cl, 0.8 * m);
            }
            c = mix(c, h1, cover(y - ridge(x)));
            c = mix(c, h2, cover(y - (590.0 + 42.0 * (x / 210.0 + 2.6).sin())));
            c = mix(c, wat, cover(y - 660.0));
            let left = 662.0 + (x - 180.0).max(0.0).powf(1.25) * 0.055 - 26.0 * (-((x - 150.0) / 150.0).powi(2)).exp();
            let right = 640.0 + (1400.0 - x).max(0.0).powf(1.22) * 0.075;
            c = mix(c, h3, cover(y - left.min(right)) * cover(772.0 - y));
            c = mix(c, h4, cover(y - (752.0 + 18.0 * (x / 230.0 + 0.4).sin())));
            px.push(c);
        }
    }
    ColorImage { size: [w, h], pixels: px }
}

/// Blurred copy of a picture, used behind the glass panels.
pub fn soften(img: &ColorImage, up: usize, radius: usize) -> ColorImage {
    let [w0, h0] = img.size;
    let (w, h) = (w0 * up, h0 * up);
    let mut buf: Vec<[u32; 3]> = (0..w * h)
        .map(|i| {
            let c = img.pixels[(i / w / up) * w0 + (i % w) / up];
            [c.r() as u32, c.g() as u32, c.b() as u32]
        })
        .collect();
    // Two box blurs each way look close to a real lens blur.
    for _ in 0..2 {
        for (lines, len, step, jump) in [(h, w, 1, w), (w, h, w, 1)] {
            for l in 0..lines {
                let line: Vec<[u32; 3]> = (0..len).map(|i| buf[l * jump + i * step]).collect();
                let at = |i: isize| line[i.clamp(0, len as isize - 1) as usize];
                let r = radius as isize;
                let mut sum = [0u32; 3];
                for i in -r..=r {
                    let c = at(i);
                    for n in 0..3 {
                        sum[n] += c[n];
                    }
                }
                for i in 0..len {
                    buf[l * jump + i * step] = sum.map(|v| v / (2 * radius as u32 + 1));
                    let (add, sub) = (at(i as isize + r + 1), at(i as isize - r));
                    for n in 0..3 {
                        sum[n] = sum[n] + add[n] - sub[n];
                    }
                }
            }
        }
    }
    ColorImage { size: [w, h], pixels: buf.into_iter().map(|c| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8)).collect() }
}

// ======================= Golemforge sprites =======================

const ENGINE: &[&str] = &["...kk....kk...", "..kLLk..kLLk..", "..kMMk..kMMk..", ".kkkkkkkkkkkk.", ".kLLLLLLLLLLk.", "kkMMMMMMMrrMkk", "kDkMMMMMMrrkDk", "kkkDDDDDDDDkkk", ".kkkkkkkkkkkk.", "..kk......kk.."];
const HEART: &[&str] = &["..kkk...kkk..", ".kLLMk.kMMMk.", "kLLMMMkMMMMDk", "kLMMMMMMMMMDk", "kMMMMMMMMMMDk", ".kMMMMMMMMDk.", "..kMMMMMMDk..", "...kMMMMDk...", "....kMMDk....", ".....kDk.....", "......k......"];
const LANTERN: &[&str] = &["....kkk....", "...k...k...", "..kkkkkkk..", ".kDDDDDDDk.", "..kLLLLLk..", "..kLwwLLk..", "..kLwwMLk..", "..kLLMMLk..", "..kLLLLLk..", ".kDDDDDDDk.", ".kkkkkkkkk."];
const HAT: &[&str] = &["....kkkkk....", "...kLLLLMk...", "..kLLMMMMMk..", "..kLMMMMMDk..", "..krrrrrrrk..", ".kkkkkkkkkkk.", "kLLMMMMMMMDDk", ".kkkkkkkkkkk."];
const GOLEM: &[&str] = &["...kkkkkk...", "...kLLMMk...", "...kbMMbk...", "...kMDDMk...", ".kkkkkkkkkk.", "kLMkLMMMkMDk", "kLMkMMMMkMDk", "kMMkMrrMkMDk", "kMDkMMMMkDDk", ".kkkMDDMkkk.", "...kMkkMk...", "...kDkkDk...", "...kkkkkk..."];

pub fn sprite(id: &str, color: u32) -> ColorImage {
    let rows = match id {
        "GOLEMHEART" => HEART,
        "LANTERN" => LANTERN,
        "GOLEM_HAT" => HAT,
        _ if id.starts_with("PET_") => GOLEM,
        _ => ENGINE,
    };
    let base = hex(color);
    let scale = |f: f32| {
        let s = |v: u8| (v as f32 * f).min(255.0) as u8;
        Color32::from_rgb(s(base.r()), s(base.g()), s(base.b()))
    };
    let pixels = rows
        .iter()
        .flat_map(|r| r.chars())
        .map(|c| match c {
            'k' | 'b' => hex(0x05082e),
            'L' => scale(1.25),
            'M' => base,
            'D' => scale(0.68),
            'r' => hex(0xff4a3d),
            'w' => Color32::WHITE,
            _ => Color32::TRANSPARENT,
        })
        .collect();
    ColorImage { size: [rows[0].len(), rows.len()], pixels }
}

/// Window icon: a gold coin with an anvil on it.
pub fn icon() -> eframe::egui::IconData {
    let art = [
        "....kkkkkkkk....", "..kkLLLLLLLLkk..", ".kLLMMMMMMMMMMk.", ".kLMMMMMMMMMMDk.", "kLMMMMMMMMMMMMDk", "kLMkkkkkkkkkkMDk", "kLMMkkkkkkkkMMDk", "kLMMMMkkkkMMMMDk",
        "kLMMMMkkkkMMMMDk", "kLMMMkkkkkkMMMDk", "kLMMkkkkkkkkMMDk", "kLMMMMMMMMMMMMDk", ".kLMMMMMMMMMMDk.", ".kMMMMMMMMMMDDk.", "..kkDDDDDDDDkk..", "....kkkkkkkk....",
    ];
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let c = match art[y / 4].as_bytes()[x / 4] {
                b'k' => hex(0x3a2408),
                b'L' => hex(0xffe58a),
                b'M' => hex(0xf2c230),
                b'D' => hex(0xb9861a),
                _ => Color32::TRANSPARENT,
            };
            rgba.extend_from_slice(&c.to_array());
        }
    }
    eframe::egui::IconData { rgba, width: 64, height: 64 }
}
