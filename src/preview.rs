//! What the camera sees, drawn in milliseconds by a small software renderer, so a script can be
//! looked at before anything slow runs: a sheet of frames (one row per shot) and a plan from above.

use crate::math::*;
use crate::solve::*;
use std::path::Path;

pub const PALETTE: [([f32; 3], &str); 8] = [
    ([0.90, 0.55, 0.20], "orange"),
    ([0.25, 0.55, 0.85], "blue"),
    ([0.35, 0.70, 0.40], "green"),
    ([0.80, 0.30, 0.35], "red"),
    ([0.60, 0.45, 0.80], "purple"),
    ([0.85, 0.75, 0.25], "yellow"),
    ([0.30, 0.70, 0.70], "teal"),
    ([0.75, 0.50, 0.60], "pink"),
];

const SHOT_INK: [([f32; 3], &str); 6] = [([0.08, 0.08, 0.10], "black"), ([0.70, 0.10, 0.10], "dark red"), ([0.10, 0.25, 0.70], "dark blue"), ([0.05, 0.45, 0.20], "dark green"), ([0.50, 0.15, 0.60], "violet"), ([0.55, 0.35, 0.05], "brown")];

pub struct Img {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Img {
    pub fn new(w: usize, h: usize, c: [f32; 3]) -> Img {
        let mut px = Vec::with_capacity(w * h * 3);
        for _ in 0..w * h {
            px.extend_from_slice(&c);
        }
        Img { w, h, px }
    }
    pub fn png(&self) -> Vec<u8> {
        crate::png::encode(self.w, self.h, 3, false, &self.px, true)
    }
    fn blit(&mut self, src: &Img, x0: usize, y0: usize) {
        for y in 0..src.h.min(self.h.saturating_sub(y0)) {
            let n = src.w.min(self.w.saturating_sub(x0)) * 3;
            self.px[((y0 + y) * self.w + x0) * 3..((y0 + y) * self.w + x0) * 3 + n].copy_from_slice(&src.px[y * src.w * 3..y * src.w * 3 + n]);
        }
    }
    fn dot(&mut self, x: f64, y: f64, r: f64, c: [f32; 3], alpha: f32) {
        let (x0, x1) = ((x - r).floor().max(0.0) as usize, ((x + r).ceil() as isize).clamp(0, self.w as isize - 1) as usize);
        let (y0, y1) = ((y - r).floor().max(0.0) as usize, ((y + r).ceil() as isize).clamp(0, self.h as isize - 1) as usize);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = ((px as f64 + 0.5 - x).powi(2) + (py as f64 + 0.5 - y).powi(2)).sqrt();
                let a = ((r + 0.5 - d).clamp(0.0, 1.0) as f32) * alpha;
                if a > 0.0 && px < self.w && py < self.h {
                    let o = (py * self.w + px) * 3;
                    for k in 0..3 {
                        self.px[o + k] += (c[k] - self.px[o + k]) * a;
                    }
                }
            }
        }
    }
    fn line(&mut self, a: (f64, f64), b: (f64, f64), r: f64, c: [f32; 3]) {
        let n = (((b.0 - a.0).abs().max((b.1 - a.1).abs())) / 0.7).ceil().max(1.0) as usize;
        if n > 20_000 {
            return;
        }
        for i in 0..=n {
            let u = i as f64 / n as f64;
            self.dot(a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u, r, c, 1.0);
        }
    }
    fn fill(&mut self, poly: &[(f64, f64)], c: [f32; 3], alpha: f32) {
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in poly {
            x0 = x0.min(p.0);
            x1 = x1.max(p.0);
            y0 = y0.min(p.1);
            y1 = y1.max(p.1);
        }
        for py in (y0.floor().max(0.0) as usize)..=(y1.ceil().clamp(0.0, self.h as f64 - 1.0) as usize) {
            for px in (x0.floor().max(0.0) as usize)..=(x1.ceil().clamp(0.0, self.w as f64 - 1.0) as usize) {
                let (x, y) = (px as f64 + 0.5, py as f64 + 0.5);
                let mut inside = false;
                let mut j = poly.len() - 1;
                for i in 0..poly.len() {
                    if (poly[i].1 > y) != (poly[j].1 > y) && x < (poly[j].0 - poly[i].0) * (y - poly[i].1) / (poly[j].1 - poly[i].1) + poly[i].0 {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    let o = (py * self.w + px) * 3;
                    for k in 0..3 {
                        self.px[o + k] += (c[k] - self.px[o + k]) * alpha;
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Vtx {
    p: [f32; 3],
    uv: [f32; 2],
}

/// One part of one object, placed in the world for one frame.
struct Draw<'a> {
    world: Vec<[f32; 3]>,
    prim: &'a crate::asset::Prim,
    base: [f32; 3],
    tex: Option<&'a crate::asset::Thumb>,
}

/// Where the light comes from (the direction towards it): the front left, above.
const LIGHT: V3 = [-0.45, -0.60, 0.70];

/// What stands between the floor and the light: the height of the highest surface along each ray
/// of light, on a grid seen from the light.
struct Shade {
    x: V3,
    y: V3,
    z: V3,
    lo: [f64; 2],
    cell: f64,
    n: usize,
    top: Vec<f32>,
}

impl Shade {
    fn new(draws: &[Draw]) -> Shade {
        let z = norm(LIGHT);
        let x = norm(cross([0.0, 0.0, 1.0], z));
        let y = cross(z, x);
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for d in draws {
            for w in &d.world {
                let p = [w[0] as f64, w[1] as f64, w[2] as f64];
                let (u, v) = (dot(p, x), dot(p, y));
                lo = [lo[0].min(u), lo[1].min(v)];
                hi = [hi[0].max(u), hi[1].max(v)];
            }
        }
        let n = 720usize;
        let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(0.01) * 1.02) / n as f64;
        let mut s = Shade { x, y, z, lo: [lo[0] - cell, lo[1] - cell], cell, n, top: vec![f32::NEG_INFINITY; n * n] };
        for d in draws {
            let l: Vec<[f32; 3]> = d.world.iter().map(|w| { let p = [w[0] as f64, w[1] as f64, w[2] as f64]; [((dot(p, x) - s.lo[0]) / cell) as f32, ((dot(p, y) - s.lo[1]) / cell) as f32, dot(p, z) as f32] }).collect();
            for t in d.prim.idx.chunks_exact(3) {
                let v = [l[t[0] as usize], l[t[1] as usize], l[t[2] as usize]];
                let area = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = v.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let x1 = (v.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as usize).min(n - 1);
                let y0 = v.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let y1 = (v.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as usize).min(n - 1);
                for py in y0..=y1 {
                    for px in x0..=x1 {
                        let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                        let w0 = ((v[1][0] - fx) * (v[2][1] - fy) - (v[2][0] - fx) * (v[1][1] - fy)) / area;
                        let w1 = ((v[2][0] - fx) * (v[0][1] - fy) - (v[0][0] - fx) * (v[2][1] - fy)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < -0.01 || w1 < -0.01 || w2 < -0.01 {
                            continue;
                        }
                        let h = w0 * v[0][2] + w1 * v[1][2] + w2 * v[2][2];
                        let o = py * n + px;
                        if h > s.top[o] {
                            s.top[o] = h;
                        }
                    }
                }
            }
        }
        s
    }

    /// How much of the light a point is cut off from, 0 to 1.
    fn at(&self, p: V3) -> f32 {
        let (u, v, h) = ((dot(p, self.x) - self.lo[0]) / self.cell - 0.5, (dot(p, self.y) - self.lo[1]) / self.cell - 0.5, dot(p, self.z) as f32 + 0.015);
        if u < 0.0 || v < 0.0 || u >= (self.n - 1) as f64 || v >= (self.n - 1) as f64 {
            return 0.0;
        }
        let (iu, iv) = (u as usize, v as usize);
        let (fu, fv) = ((u - iu as f64) as f32, (v - iv as f64) as f32);
        let s = |x: usize, y: usize| if self.top[y * self.n + x] > h { 1.0f32 } else { 0.0 };
        (s(iu, iv) * (1.0 - fu) + s(iu + 1, iv) * fu) * (1.0 - fv) + (s(iu, iv + 1) * (1.0 - fu) + s(iu + 1, iv + 1) * fu) * fv
    }
}

/// One frame from the film's camera: `w` x `h` pixels, drawn at twice that and averaged down.
pub fn frame(sol: &Solved, i: usize, cam: &CamPose, w: usize, h: usize, cache: Option<&Path>) -> Img {
    let (sw, sh) = (w * 2, h * 2);
    let mut depth = vec![f32::INFINITY; sw * sh];
    let mut col = vec![[0f32; 3]; sw * sh];
    let t = sol.time(i);
    let (th, tv) = (sol.th as f32, sol.tv as f32);
    let lw = norm(LIGHT);
    let light = [dot(lw, cam.r) as f32, dot(lw, cam.u) as f32, dot(lw, cam.f) as f32];
    const NEAR: f32 = 0.05;

    // Every part of every object, where it is at this moment.
    let mut draws: Vec<Draw> = Vec::new();
    for (ai, a) in sol.actors.iter().enumerate() {
        let looks = a.asset.looks(cache);
        let mats = a.asset.world_mats(&sol.overrides(ai, t));
        let (ys, yc) = a.yaw[i].sin_cos();
        for (ni, n) in a.asset.nodes.iter().enumerate() {
            let Some(mi) = n.mesh else { continue };
            for prim in &a.asset.meshes[mi].prims {
                let world: Vec<[f32; 3]> = a
                    .asset
                    .posed(ni, prim, &mats)
                    .iter()
                    .map(|v| {
                        let l = a.local(from_gltf(*v));
                        [(a.pos[i][0] + yc * l[0] - ys * l[1]) as f32, (a.pos[i][1] + ys * l[0] + yc * l[1]) as f32, (a.pos[i][2] + l[2]) as f32]
                    })
                    .collect();
                let look = prim.material.and_then(|m| looks.get(m));
                draws.push(Draw { world, prim, base: look.map(|l| l.rgb).unwrap_or(PALETTE[ai % PALETTE.len()].0), tex: look.and_then(|l| l.tex.as_ref()).filter(|_| !prim.uv.is_empty()) });
            }
        }
    }
    let shade = Shade::new(&draws);

    for d in &draws {
        let prim = d.prim;
        let cs: Vec<[f32; 3]> = d
            .world
            .iter()
            .map(|wp| {
                let q = sub([wp[0] as f64, wp[1] as f64, wp[2] as f64], cam.p);
                [dot(q, cam.r) as f32, dot(q, cam.u) as f32, dot(q, cam.f) as f32]
            })
            .collect();
        let (base, tex) = (d.base, d.tex);
        for tri in prim.idx.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            let v = [cs[i0], cs[i1], cs[i2]];
            if v[0][2] < NEAR && v[1][2] < NEAR && v[2][2] < NEAR {
                continue;
            }
            let uv = if prim.uv.is_empty() { [[0.0; 2]; 3] } else { [prim.uv[i0], prim.uv[i1], prim.uv[i2]] };
            // Flat shading from the triangle's own direction.
            let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
            let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
            let mut nrm = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let l = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
            if l < 1e-12 {
                continue;
            }
            nrm = [nrm[0] / l, nrm[1] / l, nrm[2] / l];
            if nrm[0] * v[0][0] + nrm[1] * v[0][1] + nrm[2] * v[0][2] > 0.0 {
                nrm = [-nrm[0], -nrm[1], -nrm[2]];
            }
            let shade_k = 0.42 + 0.62 * (nrm[0] * light[0] + nrm[1] * light[1] + nrm[2] * light[2]).max(0.0) + 0.08 * nrm[2].abs();

            // Cut the triangle at the near plane, then draw what is left as a fan.
            let mut poly: Vec<Vtx> = Vec::with_capacity(4);
            for k in 0..3 {
                let (p, q) = (Vtx { p: v[k], uv: uv[k] }, Vtx { p: v[(k + 1) % 3], uv: uv[(k + 1) % 3] });
                if p.p[2] >= NEAR {
                    poly.push(p);
                }
                if (p.p[2] >= NEAR) != (q.p[2] >= NEAR) {
                    let u = (NEAR - p.p[2]) / (q.p[2] - p.p[2]);
                    poly.push(Vtx { p: [p.p[0] + (q.p[0] - p.p[0]) * u, p.p[1] + (q.p[1] - p.p[1]) * u, NEAR], uv: [p.uv[0] + (q.uv[0] - p.uv[0]) * u, p.uv[1] + (q.uv[1] - p.uv[1]) * u] });
                }
            }
            for k in 1..poly.len().saturating_sub(1) {
                let t3 = [poly[0], poly[k], poly[k + 1]];
                let s: Vec<(f32, f32, f32)> = t3.iter().map(|q| ((0.5 + q.p[0] / q.p[2] / (2.0 * th)) * sw as f32, (0.5 - q.p[1] / q.p[2] / (2.0 * tv)) * sh as f32, 1.0 / q.p[2])).collect();
                let area = (s[1].0 - s[0].0) * (s[2].1 - s[0].1) - (s[2].0 - s[0].0) * (s[1].1 - s[0].1);
                if area.abs() < 1e-9 {
                    continue;
                }
                let x0 = s.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let x1 = (s.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as isize).min(sw as isize - 1);
                let y0 = s.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
                let y1 = (s.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as isize).min(sh as isize - 1);
                if x1 < 0 || y1 < 0 {
                    continue;
                }
                for py in y0..=(y1 as usize) {
                    for px in x0..=(x1 as usize) {
                        let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                        let w0 = ((s[1].0 - x) * (s[2].1 - y) - (s[2].0 - x) * (s[1].1 - y)) / area;
                        let w1 = ((s[2].0 - x) * (s[0].1 - y) - (s[0].0 - x) * (s[2].1 - y)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let iz = w0 * s[0].2 + w1 * s[1].2 + w2 * s[2].2;
                        let z = 1.0 / iz;
                        let o = py * sw + px;
                        if z >= depth[o] {
                            continue;
                        }
                        depth[o] = z;
                        let mut c = base;
                        if let Some(tx) = tex {
                            let u = (w0 * t3[0].uv[0] * s[0].2 + w1 * t3[1].uv[0] * s[1].2 + w2 * t3[2].uv[0] * s[2].2) / iz;
                            let vv = (w0 * t3[0].uv[1] * s[0].2 + w1 * t3[1].uv[1] * s[1].2 + w2 * t3[2].uv[1] * s[2].2) / iz;
                            // The small copy of the texture, read between its four nearest pixels.
                            let (fu, fv) = ((u - u.floor()) * tx.w as f32 - 0.5, (vv - vv.floor()) * tx.h as f32 - 0.5);
                            let (bx, by) = (fu.floor(), fv.floor());
                            let (ax, ay) = (fu - bx, fv - by);
                            let px_at = |x: f32, y: f32| tx.rgb[(y as isize).rem_euclid(tx.h as isize) as usize * tx.w + (x as isize).rem_euclid(tx.w as isize) as usize];
                            let (p00, p10, p01, p11) = (px_at(bx, by), px_at(bx + 1.0, by), px_at(bx, by + 1.0), px_at(bx + 1.0, by + 1.0));
                            for k in 0..3 {
                                c[k] *= (p00[k] * (1.0 - ax) + p10[k] * ax) * (1.0 - ay) + (p01[k] * (1.0 - ax) + p11[k] * ax) * ay;
                            }
                        }
                        col[o] = [c[0] * shade_k, c[1] * shade_k, c[2] * shade_k];
                    }
                }
            }
        }
    }

    // Floor and sky wherever nothing was drawn. The floor carries the objects' shadows.
    let half = sol.ground / 2.0;
    for py in 0..sh {
        for px in 0..sw {
            let o = py * sw + px;
            if depth[o].is_finite() {
                continue;
            }
            let (dx, dy) = (((px as f64 + 0.5) / sw as f64 - 0.5) * 2.0 * sol.th, (0.5 - (py as f64 + 0.5) / sh as f64) * 2.0 * sol.tv);
            let dir = add(add(mul(cam.r, dx), mul(cam.u, dy)), cam.f);
            let up = dir[2] / len(dir);
            let sky = {
                let k = (up * 2.2).clamp(0.0, 1.0) as f32;
                [0.86 - 0.26 * k, 0.89 - 0.19 * k, 0.93 - 0.07 * k]
            };
            let mut c = if up < 0.0 { [0.80, 0.82, 0.84] } else { sky };
            if sol.ground > 0.0 && dir[2] < -1e-9 && cam.p[2] > 0.0 {
                let tt = -cam.p[2] / dir[2];
                let hit = add(cam.p, mul(dir, tt));
                if hit[0].abs() <= half && hit[1].abs() <= half {
                    let far = tt * len(dir);
                    let fx = ((hit[0] + 0.5).rem_euclid(1.0) - 0.5).abs();
                    let fy = ((hit[1] + 0.5).rem_euclid(1.0) - 0.5).abs();
                    let wline = 0.012 + far * 0.0012;
                    let mut g: f32 = if fx < wline || fy < wline { 0.60 } else { 0.72 };
                    g *= 1.0 - 0.30 * shade.at(hit);
                    let fog = (1.0 - (-far / (sol.ground * 0.9)).exp()) as f32;
                    c = [g + (0.83 - g) * fog, g + (0.85 - g) * fog, g * 1.01 + (0.87 - g) * fog];
                }
            }
            col[o] = c;
        }
    }
    let mut img = Img::new(w, h, [0.0; 3]);
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let c = col[(y * 2 + dy) * sw + x * 2 + dx];
                s = [s[0] + c[0], s[1] + c[1], s[2] + c[2]];
            }
            img.px[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[s[0] / 4.0, s[1] / 4.0, s[2] / 4.0]);
        }
    }
    img
}

pub struct Sheet {
    pub img: Img,
    /// One line per row, saying which shot and which times it shows.
    pub rows: Vec<String>,
}

/// The film as a sheet: one row per shot, `per_shot` frames each, spread from its first frame to its last.
pub fn sheet(sol: &Solved, per_shot: usize, cell_h: usize, cache: Option<&Path>) -> Sheet {
    let cell_w = ((cell_h as f64 * sol.aspect).round() as usize).max(8);
    let gap = 6;
    let mut cells: Vec<(usize, usize, usize)> = Vec::new(); // (row, column, frame)
    let mut rows = Vec::new();
    for (si, sh) in sol.shots.iter().enumerate() {
        let last = si + 1 == sol.shots.len();
        let (f0, fend) = (sh.f0, if last || sol.layout { sh.f1 } else { sh.f1 - 1 });
        let mut picks: Vec<usize> = (0..per_shot.max(1)).map(|k| if per_shot <= 1 { f0 } else { f0 + ((fend - f0) as f64 * k as f64 / (per_shot - 1) as f64).round() as usize }).collect();
        picks.dedup();
        rows.push(format!("row {}: shot {}{} at {}", si + 1, si + 1, if sh.name.is_empty() { String::new() } else { format!(" '{}'", sh.name) }, picks.iter().map(|f| format!("{:.2}", sol.time(*f))).collect::<Vec<_>>().join(", ") + " s"));
        for (k, f) in picks.iter().enumerate() {
            cells.push((si, k, *f));
        }
    }
    // Warm the texture copies once, before the frames are drawn side by side.
    for a in &sol.actors {
        a.asset.looks(cache);
    }
    let threads = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4).clamp(1, 16);
    let mut done: Vec<Option<Img>> = cells.iter().map(|_| None).collect();
    std::thread::scope(|scope| {
        for (chunk_cells, chunk_out) in cells.chunks(cells.len().div_ceil(threads).max(1)).zip(done.chunks_mut(cells.len().div_ceil(threads).max(1))) {
            scope.spawn(move || {
                for (c, out) in chunk_cells.iter().zip(chunk_out.iter_mut()) {
                    *out = Some(frame(sol, c.2, &sol.cam[c.2], cell_w, cell_h, cache));
                }
            });
        }
    });
    let cols = cells.iter().map(|c| c.1 + 1).max().unwrap_or(1);
    let mut img = Img::new(cols * (cell_w + gap) + gap, sol.shots.len().max(1) * (cell_h + gap) + gap, [0.13, 0.13, 0.15]);
    for (c, cell) in cells.iter().zip(done) {
        if let Some(cell) = cell {
            img.blit(&cell, gap + c.1 * (cell_w + gap), gap + c.0 * (cell_h + gap));
        }
    }
    Sheet { img, rows }
}

/// The scene from straight above: where each thing stands and goes, and where the camera stands and
/// travels in each shot. The front of the scene (-y) is at the bottom.
pub fn plan(sol: &Solved, size: usize) -> (Img, String) {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut grow = |p: V3| {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    };
    let foot = |a: &Actor, i: usize| -> Vec<V3> { [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|(x, y)| a.world(i, [x * a.size[0] / 2.0, y * a.size[1] / 2.0, 0.0])).collect() };
    for a in &sol.actors {
        for i in [0, sol.frames] {
            for p in foot(a, i) {
                grow(p);
            }
        }
        for p in &a.pos {
            grow(*p);
        }
    }
    for c in &sol.cam {
        grow(c.p);
    }
    let span = ((hi[0] - lo[0]).max(hi[1] - lo[1]) * 1.16).max(1.0);
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let s = size as f64;
    let to = |p: V3| ((p[0] - mid[0]) / span * s + s / 2.0, s / 2.0 - (p[1] - mid[1]) / span * s);
    let mut img = Img::new(size, size, [0.96, 0.96, 0.95]);
    let (g0, g1) = ((mid[0] - span / 2.0).floor() as i64, (mid[0] + span / 2.0).ceil() as i64);
    for g in g0..=g1 {
        let c = if g == 0 { [0.62, 0.62, 0.62] } else { [0.86, 0.86, 0.86] };
        img.line(to([g as f64, mid[1] - span, 0.0]), to([g as f64, mid[1] + span, 0.0]), 0.3, c);
    }
    let (g0, g1) = ((mid[1] - span / 2.0).floor() as i64, (mid[1] + span / 2.0).ceil() as i64);
    for g in g0..=g1 {
        let c = if g == 0 { [0.62, 0.62, 0.62] } else { [0.86, 0.86, 0.86] };
        img.line(to([mid[0] - span, g as f64, 0.0]), to([mid[0] + span, g as f64, 0.0]), 0.3, c);
    }
    let mut legend = Vec::new();
    for (ai, a) in sol.actors.iter().enumerate() {
        let (c, name) = PALETTE[ai % PALETTE.len()];
        legend.push(format!("{} {name}", a.id));
        let poly: Vec<(f64, f64)> = foot(a, 0).into_iter().map(to).collect();
        img.fill(&poly, c, 0.85);
        // A tick from the middle to the front edge shows which way it faces.
        let dir = [(a.yaw[0] + a.front).cos(), (a.yaw[0] + a.front).sin(), 0.0];
        img.line(to(a.pos[0]), to(add(a.pos[0], mul(dir, a.size[0].min(a.size[1]) / 2.0))), 0.9, [c[0] * 0.45, c[1] * 0.45, c[2] * 0.45]);
        if a.moved || a.turned {
            for i in 1..a.pos.len() {
                img.line(to(a.pos[i - 1]), to(a.pos[i]), 0.8, c);
            }
            let end: Vec<(f64, f64)> = foot(a, sol.frames).into_iter().map(to).collect();
            for k in 0..4 {
                img.line(end[k], end[(k + 1) % 4], 0.8, [c[0] * 0.6, c[1] * 0.6, c[2] * 0.6]);
            }
        }
    }
    let mut cams = Vec::new();
    for (si, sh) in sol.shots.iter().enumerate() {
        let (c, name) = SHOT_INK[si % SHOT_INK.len()];
        cams.push(format!("shot {} {name}", si + 1));
        let fend = if si + 1 == sol.shots.len() || sol.layout { sh.f1 } else { sh.f1 - 1 };
        for i in sh.f0 + 1..=fend {
            img.line(to(sol.cam[i - 1].p), to(sol.cam[i].p), 1.0, c);
        }
        // A wedge at the start shows where the camera stands and how much it sees.
        let cp = sol.cam[sh.f0];
        let flat = norm([cp.f[0], cp.f[1], 0.0]);
        let ang = sol.th.atan();
        for sgn in [-1.0, 1.0] {
            let d = yaw_rot(flat, sgn * ang);
            img.line(to(cp.p), to(add(cp.p, mul(d, span * 0.10))), 0.8, c);
        }
        let at = to(cp.p);
        img.dot(at.0, at.1, 4.0, c, 1.0);
        let e = to(sol.cam[fend].p);
        img.dot(e.0, e.1, 2.2, c, 1.0);
    }
    (img, format!("plan from above (the front, -y, is at the bottom; grid lines are 1 m apart): {}; camera: {} (big dot and wedge where each shot starts, small dot where it ends)", legend.join(", "), cams.join(", ")))
}
