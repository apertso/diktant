//! Colours, vector marks and illustrations of the original desktop design, drawn with Direct2D.
//! Coordinates are logical pixels.
use crate::draw::Painter;
use std::f32::consts::PI;

pub type Pt = (f32, f32);

pub const INK: u32 = 0x162f28;
pub const MUTED: u32 = 0x63726c;
pub const GREEN: u32 = 0x105b48;
pub const MINT: u32 = 0xc5f8d5;
pub const PAPER: u32 = 0xfdfefd;
pub const RAIL: u32 = 0xf3f6f2;
pub const HERO: u32 = 0xe6f1e7;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Icon {
    None = 0, Home, Book, Gear, Sync, Mic, Stop, Copy, Trash, Plus, Shield, Cloud, Wave,
    Check, Arrow, Close, Min, Max, Restore, Dots, Down, Up, Keyboard, Pen, External, Power, Play, Save,
}

/// The desktop's 24-unit marks (desktop/art.py), stroked with round caps and joins.
fn marks(icon: Icon) -> &'static [&'static str] {
    match icon {
        Icon::None => &[],
        Icon::Mic => &["R8.5 2 7 13 3.5", "M5 11a7 7 0 0 0 14 0m-7 7v4"],
        Icon::Home => &["M3 10 12 3l9 7v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z"],
        Icon::Book => &["M5 18V5q0-2 2-2h12v14H7a2 2 0 0 0 0 4h12M9 3v7l2-1.6L13 10V3M18 17v4"],
        Icon::Gear => &["C12 12 3.4", "M10 2h4l.6 2.4 2 .9 2.3-1.1 2.4 3.5-1.8 1.8.2 2.4 2 1.4-1.4 4-2.6-.2-1.7 1.5-.3 2.5-4.1.8-1.2-2.1-2.2-.7-2.3 1.1-2.8-3 1.3-2.3-.6-2.3-2-1.3.8-4 2.6-.1 1.4-1.8-.2-2.1Z"],
        Icon::Sync => &["M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5"],
        Icon::Shield => &["M12 2 4 5v6q0 7 8 11 8-4 8-11V5Z M8.7 11.6l2.4 2.4 4.5-4.6"],
        Icon::Cloud => &["M6.5 18a4.5 4.5 0 0 1-.7-8.95 6.5 6.5 0 0 1 12.63 1.03A4 4 0 0 1 18 18Z"],
        Icon::Copy => &["R8 8 13 13 2.5", "M5 16q-2 0-2-2V5q0-2 2-2h9q2 0 2 2"],
        Icon::Trash => &["M3 6h18M6 6l1 14q0 1 1 1h8q1 0 1-1l1-14M9 6V3h6v3m-5 4v7m4-7v7"],
        Icon::Close => &["m6 6 12 12M6 18 18 6"],
        Icon::Min => &["M5 12h14"],
        Icon::Max => &["R5 5 14 14 1"],
        Icon::Restore => &["M8 8V5h11v11h-3", "R5 8 11 11 1"],
        Icon::Plus => &["M12 5v14M5 12h14"],
        Icon::Arrow => &["M4 12h15m-6-6 6 6-6 6"],
        Icon::Check => &["m4 12 5 5L20 6"],
        Icon::Stop => &["F6 6 12 12 2"],
        Icon::Dots => &["W3", "M5 12h.1m6.8 0h.1m6.8 0h.1"],
        Icon::Wave => &["M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4"],
        Icon::Down => &["m6 9 6 6 6-6"],
        Icon::Up => &["m6 15 6-6 6 6"],
        Icon::Keyboard => &["R2 5 20 14 2.5", "M6 9h.1M10 9h.1M14 9h.1M18 9h.1M6 12h.1M10 12h.1M14 12h.1M18 12h.1M8 15h8"],
        Icon::Pen => &["M4 16 16.5 3.5q1.5-1.5 3 0l1 1q1.5 1.5 0 3L8 20l-5 1ZM14 6l4 4"],
        Icon::External => &["M14 4h6v6M20 4l-9 9M10 5H6q-2 0-2 2v11q0 2 2 2h11q2 0 2-2v-4"],
        Icon::Power => &["M12 2v10M6.5 5.5a9 9 0 1 0 11 0"],
        Icon::Play => &["M7 4v16l13-8Z"],
        Icon::Save => &["M12 3v12M7 10l5 5 5-5M4 20h16"],
    }
}

/// Polylines in 24-unit space, a filled rounded rectangle if any, and a stroke weight override.
pub struct Mark { pub lines: Vec<Vec<Pt>>, pub fill: Option<(f32, f32, f32, f32, f32)>, pub weight: Option<f32> }

fn numbers(s: &str) -> Vec<f32> { s.split_whitespace().filter_map(|t| t.parse().ok()).collect() }

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
    let mut pts = Vec::new();
    for (cx, cy, a0) in [(x + w - r, y + r, -PI / 2.0), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, PI / 2.0), (x + r, y + r, PI)] {
        for k in 0..=6 { let a = a0 + k as f32 / 6.0 * PI / 2.0; pts.push((cx + r * a.cos(), cy + r * a.sin())); }
    }
    pts.push(pts[0]);
    pts
}

/// Flattens the subset of SVG path data the marks use: M L H V Q A Z, absolute and relative.
fn flatten(d: &str, out: &mut Vec<Vec<(f32, f32)>>) {
    let mut toks: Vec<Result<char, f32>> = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() { toks.push(Ok(c)); i += 1; continue; }
        if c == ' ' || c == ',' { i += 1; continue; }
        let start = i;
        let mut dot = false;
        if c == '-' || c == '+' { i += 1; }
        while i < b.len() {
            let ch = b[i] as char;
            if ch.is_ascii_digit() { i += 1; } else if ch == '.' && !dot { dot = true; i += 1; } else { break; }
        }
        toks.push(Err(d[start..i].parse().unwrap_or(0.0)));
    }
    let (mut cur, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let mut line: Vec<(f32, f32)> = Vec::new();
    let mut cmd = 'M';
    let mut k = 0;
    let num = |k: &mut usize| -> f32 { let v = match toks.get(*k) { Some(Err(v)) => *v, _ => 0.0 }; *k += 1; v };
    while k < toks.len() {
        if let Ok(c) = toks[k] { cmd = c; k += 1; if c == 'Z' || c == 'z' { line.push(start); cur = start; out.push(std::mem::take(&mut line)); continue; } }
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { cur } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            'M' => {
                if line.len() > 1 { out.push(std::mem::take(&mut line)); } else { line.clear(); }
                cur = (base.0 + num(&mut k), base.1 + num(&mut k));
                start = cur;
                line.push(cur);
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => { cur = (base.0 + num(&mut k), base.1 + num(&mut k)); line.push(cur); }
            'H' => { cur.0 = if rel { cur.0 } else { 0.0 } + num(&mut k); line.push(cur); }
            'V' => { cur.1 = if rel { cur.1 } else { 0.0 } + num(&mut k); line.push(cur); }
            'Q' => {
                let c1 = (base.0 + num(&mut k), base.1 + num(&mut k));
                let p = (base.0 + num(&mut k), base.1 + num(&mut k));
                for n in 1..=8 {
                    let t = n as f32 / 8.0;
                    let u = 1.0 - t;
                    line.push((u * u * cur.0 + 2.0 * u * t * c1.0 + t * t * p.0, u * u * cur.1 + 2.0 * u * t * c1.1 + t * t * p.1));
                }
                cur = p;
            }
            'A' => {
                let (mut rx, mut ry) = (num(&mut k).abs(), num(&mut k).abs());
                let _rot = num(&mut k);
                let (large, sweep) = (num(&mut k) != 0.0, num(&mut k) != 0.0);
                let p = (base.0 + num(&mut k), base.1 + num(&mut k));
                let (dx, dy) = ((cur.0 - p.0) / 2.0, (cur.1 - p.1) / 2.0);
                let lam = (dx * dx) / (rx * rx) + (dy * dy) / (ry * ry);
                if lam > 1.0 { rx *= lam.sqrt(); ry *= lam.sqrt(); }
                let num_ = (rx * rx * ry * ry - rx * rx * dy * dy - ry * ry * dx * dx).max(0.0);
                let den = rx * rx * dy * dy + ry * ry * dx * dx;
                let mut co = if den > 0.0 { (num_ / den).sqrt() } else { 0.0 };
                if large == sweep { co = -co; }
                let (cxp, cyp) = (co * rx * dy / ry, -co * ry * dx / rx);
                let (cx, cy) = (cxp + (cur.0 + p.0) / 2.0, cyp + (cur.1 + p.1) / 2.0);
                let ang = |ux: f32, uy: f32| uy.atan2(ux);
                let a0 = ang((dx - cxp) / rx, (dy - cyp) / ry);
                let mut da = ang((-dx - cxp) / rx, (-dy - cyp) / ry) - a0;
                if sweep && da < 0.0 { da += 2.0 * PI; }
                if !sweep && da > 0.0 { da -= 2.0 * PI; }
                let n = ((da.abs() / (PI / 16.0)).ceil() as usize).max(2);
                for s in 1..=n { let a = a0 + da * s as f32 / n as f32; line.push((cx + rx * a.cos(), cy + ry * a.sin())); }
                cur = p;
            }
            _ => { k += 1; }
        }
    }
    if line.len() > 1 { out.push(line); }
}

fn mark(icon: Icon) -> Mark {
    let mut m = Mark { lines: Vec::new(), fill: None, weight: None };
    for part in marks(icon) {
        let (tag, rest) = part.split_at(1);
        match tag {
            "R" => { let v = numbers(rest); m.lines.push(rounded(v[0], v[1], v[2], v[3], v[4])); }
            "C" => { let v = numbers(rest); m.lines.push((0..=40).map(|k| { let a = k as f32 / 40.0 * 2.0 * PI; (v[0] + v[2] * a.cos(), v[1] + v[2] * a.sin()) }).collect()); }
            "F" => { let v = numbers(rest); m.fill = Some((v[0], v[1], v[2], v[3], v[4])); m.lines.push(rounded(v[0], v[1], v[2], v[3], v[4])); }
            "W" => m.weight = rest.trim().parse().ok(),
            _ => flatten(part, &mut m.lines),
        }
    }
    m
}

pub fn mark_of(icon: Icon) -> &'static Mark {
    use std::sync::OnceLock;
    const COUNT: usize = u8::MAX as usize + 1; // Icon is a u8, so every mark fits.
    static MARKS: [OnceLock<Mark>; COUNT] = [const { OnceLock::new() }; COUNT];
    MARKS[icon as usize].get_or_init(|| mark(icon))
}

/// Python's random.Random (MT19937), so the illustration has the original's exact trees and ridges.
struct Rng { mt: [u32; 624], i: usize, spare: Option<f64> }

impl Rng {
    fn new(seed: u32) -> Rng {
        let mut mt = [0u32; 624];
        mt[0] = 19650218;
        for i in 1..624 { mt[i] = (mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1812433253).wrapping_add(i as u32); }
        let mut i = 1;
        for _ in 0..624 {
            mt[i] = (mt[i] ^ (mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1664525)).wrapping_add(seed);
            i += 1;
            if i == 624 { mt[0] = mt[623]; i = 1; }
        }
        for _ in 0..623 {
            mt[i] = (mt[i] ^ (mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_mul(1566083941)).wrapping_sub(i as u32);
            i += 1;
            if i == 624 { mt[0] = mt[623]; i = 1; }
        }
        mt[0] = 0x8000_0000;
        Rng { mt, i: 624, spare: None }
    }

    fn word(&mut self) -> u32 {
        if self.i == 624 {
            for k in 0..624 {
                let y = (self.mt[k] & 0x8000_0000) | (self.mt[(k + 1) % 624] & 0x7fff_ffff);
                self.mt[k] = self.mt[(k + 397) % 624] ^ (y >> 1) ^ if y & 1 != 0 { 0x9908_b0df } else { 0 };
            }
            self.i = 0;
        }
        let mut y = self.mt[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    fn next(&mut self) -> f64 {
        let (a, b) = ((self.word() >> 5) as f64, (self.word() >> 6) as f64);
        (a * 67108864.0 + b) / 9007199254740992.0
    }

    fn uniform(&mut self, a: f32, b: f32) -> f32 { (a as f64 + (b as f64 - a as f64) * self.next()) as f32 }

    fn gauss(&mut self, mean: f32, sd: f32) -> f32 {
        let z = self.spare.take().unwrap_or_else(|| {
            let turn = self.next() * std::f64::consts::TAU;
            let r = (-2.0 * (1.0 - self.next()).ln()).sqrt();
            self.spare = Some(turn.sin() * r);
            turn.cos() * r
        });
        (mean as f64 + z * sd as f64) as f32
    }
}

fn ridge(rng: &mut Rng, line: &[(f32, f32)], detail: f32) -> Vec<(f32, f32)> {
    fn add(rng: &mut Rng, out: &mut Vec<(f32, f32)>, a: (f32, f32), b: (f32, f32), d: f32) {
        if b.0 - a.0 < 2.0 { out.push(a); return; }
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0 + rng.uniform(-d, d));
        add(rng, out, a, mid, d * 0.62);
        add(rng, out, mid, b, d * 0.62);
    }
    let mut out = Vec::new();
    for w in line.windows(2) { add(rng, &mut out, w[0], w[1], detail); }
    out.push(*line.last().unwrap());
    out
}

/// The misty mountain lake from the desktop banner, anchored to the trailing edge
/// and clipped to the card's rounded corners.
pub fn landscape(c: &Painter, w: f32, h: f32) {
    c.clear(HERO);
    let (sx, sy) = ((w / 665.0).min(1.16), h / 200.0);
    let t = move |(x, y): (f32, f32)| (w + (x - 720.0) * sx, y * sy);
    let mut rng = Rng::new(107);
    let (gx, _) = t((220.0, 0.0));
    c.linear((gx, 0.0, 510.0 * sx, 200.0 * sy), (0.0, 0.0), (0.0, 150.0 * sy), &[(0.0, 0xc1ded8, 1.0), (1.0, 0xfff5d5, 1.0)]);
    let sun = t((579.0, 68.0));
    c.radial(sun.0, sun.1, 110.0 * sx, 110.0 * sy, &[(0.0, 0xfff8cf, 1.0), (1.0, 0xfff9dc, 0.0)]);
    c.ellipse(0xfffce1, 1.0, sun.0, sun.1, 29.0 * sx, 29.0 * sy);
    for (x, y, k) in [(485.0, 60.0, 0.75), (505.0, 47.0, 1.1), (526.0, 56.0, 0.56)] {
        let quad = |p0: (f32, f32), q: (f32, f32), p1: (f32, f32)| -> Vec<(f32, f32)> {
            (0..=8).map(|i| { let u = i as f32 / 8.0; let m = 1.0 - u;
                t((m * m * p0.0 + 2.0 * m * u * q.0 + u * u * p1.0, m * m * p0.1 + 2.0 * m * u * q.1 + u * u * p1.1)) }).collect()
        };
        let mut pts = quad((x - 6.0 * k, y - 2.0 * k), (x - 2.0 * k, y - 2.0 * k), (x, y + 2.0 * k));
        pts.extend(quad((x, y + 2.0 * k), (x + 2.0 * k, y - 2.0 * k), (x + 7.0 * k, y - 4.0 * k)));
        c.stroke(0x45695e, 1.0, &[&pts], 1.4 * sx);
    }
    let tree = |c: &Painter, rng: &mut Rng, x: f32, y: f32, h: f32, color: u32| {
        let mut sides = [Vec::new(), Vec::new()];
        for (n, side) in [-1.0f32, 1.0].into_iter().enumerate() {
            for i in 1..10 {
                let dy = h * i as f32 / 10.0;
                let width = (dy * 0.15 + h * 0.021) * rng.uniform(0.72, 1.2);
                sides[n].push((x + width * side, y - h + dy));
                sides[n].push((x + width * side * 0.53, y - h + dy - h * 0.015));
            }
        }
        let mut pts = vec![t((x, y - h))];
        pts.extend(sides[0].iter().map(|&p| t(p)));
        pts.push(t((x, y)));
        pts.extend(sides[1].iter().rev().map(|&p| t(p)));
        c.polygon(color, 1.0, &pts);
    };
    let mountain = |c: &Painter, rng: &mut Rng, line: &[(f32, f32)], color: u32, noise: f32, trees: f32| {
        let ridge = ridge(rng, line, noise);
        let mut pts: Vec<(f32, f32)> = ridge.iter().map(|&p| t(p)).collect();
        pts.push(t((ridge.last().unwrap().0, 208.0)));
        pts.push(t((ridge[0].0, 208.0)));
        c.polygon(color, 1.0, &pts);
        if trees > 0.0 {
            for &(x, y) in &ridge { let h = trees * rng.uniform(0.25, 1.35); tree(c, rng, x, y + 2.0, h, color); }
        }
    };
    mountain(c, &mut rng, &[(260.0, 124.0), (370.0, 93.0), (417.0, 109.0), (469.0, 81.0), (511.0, 97.0), (532.0, 89.0), (575.0, 114.0), (634.0, 70.0), (664.0, 84.0), (727.0, 42.0)], 0xbad4bd, 5.5, 0.0);
    mountain(c, &mut rng, &[(240.0, 130.0), (358.0, 115.0), (438.0, 94.0), (508.0, 129.0), (567.0, 113.0), (585.0, 118.0), (653.0, 90.0), (695.0, 69.0), (725.0, 77.0)], 0x93bdae, 4.0, 0.0);
    mountain(c, &mut rng, &[(250.0, 138.0), (360.0, 119.0), (405.0, 110.0), (485.0, 140.0), (568.0, 132.0), (618.0, 112.0), (666.0, 108.0), (725.0, 82.0)], 0x74a79a, 2.0, 4.0);
    let (lx, ly) = t((240.0, 139.0));
    c.linear((lx, ly, 490.0 * sx, 70.0 * sy), (0.0, ly), (0.0, 205.0 * sy), &[(0.0, 0xeaf1ce, 1.0), (1.0, 0x80b4a1, 1.0)]);
    for _ in 0..85 {
        let x = rng.gauss(559.0, 40.0);
        let y = rng.uniform(139.0, 200.0);
        let len = rng.uniform(3.0, 27.0);
        let (px, py) = t((x, y));
        c.rect(0xffffea, 0x95 as f32 / 255.0, (px, py, len * sx, 0.85 * sy));
    }
    mountain(c, &mut rng, &[(240.0, 147.0), (379.0, 113.0), (425.0, 129.0), (474.0, 138.0), (493.0, 149.0), (520.0, 151.0), (546.0, 157.0), (400.0, 164.0)], 0x649983, 1.0, 5.0);
    mountain(c, &mut rng, &[(506.0, 202.0), (605.0, 173.0), (553.0, 159.0), (599.0, 149.0), (621.0, 136.0), (655.0, 135.0), (723.0, 101.0)], 0x518c7a, 1.3, 10.0);
    mountain(c, &mut rng, &[(330.0, 162.0), (378.0, 130.0), (435.0, 148.0), (460.0, 161.0), (508.0, 174.0), (570.0, 195.0), (600.0, 204.0)], 0x3a7b65, 1.2, 12.0);
    mountain(c, &mut rng, &[(514.0, 210.0), (584.0, 182.0), (612.0, 173.0), (669.0, 157.0), (724.0, 130.0)], 0x326d5d, 2.0, 15.0);
    mountain(c, &mut rng, &[(425.0, 205.0), (493.0, 190.0), (523.0, 193.0), (578.0, 205.0), (637.0, 179.0), (730.0, 148.0)], 0x1d594c, 2.0, 9.0);
    for (x, y, h) in [(629.0, 187.0, 45.0), (642.0, 187.0, 32.0), (660.0, 184.0, 81.0), (679.0, 179.0, 56.0), (698.0, 172.0, 99.0), (719.0, 187.0, 113.0), (478.0, 194.0, 44.0), (458.0, 191.0, 73.0), (439.0, 181.0, 54.0)] {
        tree(c, &mut rng, x, y, h, 0x1d594c);
    }
    mountain(c, &mut rng, &[(528.0, 210.0), (628.0, 197.0), (725.0, 169.0)], 0x104839, 2.0, 9.0);
    for (x, y, h) in [(639.0, 209.0, 46.0), (680.0, 192.0, 50.0), (709.0, 190.0, 75.0), (723.0, 181.0, 85.0)] {
        tree(c, &mut rng, x, y, h, 0x104839);
    }
    let (f0, _) = t((305.0, 0.0));
    let (f1, _) = t((518.0, 0.0));
    let (fx, _) = t((218.0, 0.0));
    c.linear((fx, 0.0, 308.0 * sx, h), (f0, 0.0), (f1, 0.0), &[(0.0, HERO, 1.0), (0.46, HERO, 0xbe as f32 / 255.0), (1.0, HERO, 0.0)]);
    // The card's corners show the page behind it.
    for (cx, cy, a0) in [(0.0, 0.0, PI), (w, 0.0, 1.5 * PI), (w, h, 0.0), (0.0, h, 0.5 * PI)] {
        let (ox, oy) = (if cx == 0.0 { 17.0 } else { w - 17.0 }, if cy == 0.0 { 17.0 } else { h - 17.0 });
        let mut pts = vec![(cx, cy)];
        pts.extend((0..=16).map(|k| { let a = a0 + k as f32 / 16.0 * PI / 2.0; (ox + 17.0 * a.cos(), oy + 17.0 * a.sin()) }));
        c.polygon(PAPER, 1.0, &pts);
    }
}

/// Two transcript sheets and a level badge for an empty history, centred at (cx, cy).
pub fn empty_art(c: &Painter, cx: f32, cy: f32) {
    for (deg, fill, dx) in [(-12.0f32, 0xe1eee5, -7.0f32), (9.0, 0xfbfdf8, 5.0)] {
        let (sn, cs) = (deg.to_radians().sin(), deg.to_radians().cos());
        // Sheets are rotated about the centre, then shifted along their own axis.
        let place = |x: f32, y: f32| { let (u, v) = (x + dx, y); (cx + u * cs - v * sn, cy + u * sn + v * cs) };
        let sheet: Vec<Pt> = rounded(-21.0, -27.0, 42.0, 54.0, 6.0).into_iter().map(|(x, y)| place(x, y)).collect();
        c.polygon(fill, 1.0, &sheet);
        c.stroke(0xaac7b7, 1.0, &[&sheet], 1.3);
        for (i, len) in [25.0f32, 22.0, 17.0].into_iter().enumerate() {
            let y = -14.0 + i as f32 * 7.0;
            c.stroke(0x82ad99, 1.0, &[&[place(-12.0, y), place(len - 12.0, y)]], 2.0);
        }
    }
    c.circle(GREEN, 1.0, cx + 19.0, cy + 15.0, 15.0);
    c.icon(Icon::Wave, cx + 9.0, cy + 5.0, 20.0, MINT, 2.1);
    for (x, y, r) in [(-42.0f32, -9.0f32, 4.0f32), (35.0, -25.0, 5.0), (43.0, -16.0, 2.0)] {
        let star: Vec<(f32, f32)> = [(0.0, -1.3), (0.25, -0.25), (1.0, 0.0), (0.25, 0.25), (0.0, 1.3), (-0.25, 0.25), (-1.0, 0.0), (-0.25, -0.25)]
            .iter().map(|&(a, b)| (cx + x + a * r, cy + y + b * r)).collect();
        c.polygon(0x75a38c, 1.0, &star);
    }
}

/// The Diktant mark: a green tile with five level bars.
pub fn logo(c: &Painter, x: f32, y: f32, size: f32) {
    let k = size / 32.0;
    c.rrect(GREEN, 1.0, (x, y, size, size), 9.0 * k);
    for (i, h) in [6.0, 14.0, 21.0, 12.0, 6.0].into_iter().enumerate() {
        c.rrect(if i < 3 { 0xc7ffbd } else { 0xeeffdd }, 1.0, (x + (6.1 + 4.25 * i as f32) * k, y + (16.0 - h / 2.0) * k, 2.8 * k, h * k), 1.4 * k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_matches_python() {
        let mut r = Rng::new(107);
        for want in [0.24648195966935815, 0.5812899303907797, 0.9722810069256511] { assert_eq!(r.next(), want); }
        for want in [533.8626552886168, 520.57832063544, 551.1104496825178f32] { assert!((r.gauss(559.0, 40.0) - want).abs() < 1e-3); }
    }
}
