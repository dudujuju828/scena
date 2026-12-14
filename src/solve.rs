//! Turn a film's definition into numbers: where every object is at every frame, where the camera
//! is and which way it looks. The camera is never keyed by hand: each shot gives it a rule (what to
//! look at, from where, how to follow) and the path falls out of the rule.

use crate::asset::{Asset, Interp, Trs};
use crate::lang::*;
use crate::library::{nearest, Store};
use crate::math::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sev {
    Error,
    Warn,
    Note,
}

pub struct Diag {
    pub sev: Sev,
    pub code: &'static str,
    pub msg: String,
}

#[derive(Default)]
pub struct Diags(pub Vec<Diag>);

impl Diags {
    pub fn err(&mut self, code: &'static str, msg: impl Into<String>) {
        self.0.push(Diag { sev: Sev::Error, code, msg: msg.into() });
    }
    pub fn warn(&mut self, code: &'static str, msg: impl Into<String>) {
        self.0.push(Diag { sev: Sev::Warn, code, msg: msg.into() });
    }
    pub fn note(&mut self, code: &'static str, msg: impl Into<String>) {
        self.0.push(Diag { sev: Sev::Note, code, msg: msg.into() });
    }
    pub fn errors(&self) -> usize {
        self.0.iter().filter(|d| d.sev == Sev::Error).count()
    }
}

/// A gap this long (seconds) separates the two keys of a jump: a camera cut, or a part snapping
/// to a clip's first pose.
pub const HOLD: f64 = 0.001;

pub struct Keys {
    pub times: Vec<f32>,
    pub vals: Vec<f32>,
    pub n: usize,
}

impl Keys {
    fn push(&mut self, t: f64, v: &[f32]) {
        if self.times.last().is_some_and(|l| t as f32 <= *l + 1e-5) {
            return;
        }
        self.times.push(t as f32);
        self.vals.extend_from_slice(&v[..self.n]);
    }
    fn last(&self) -> Option<&[f32]> {
        if self.times.is_empty() {
            None
        } else {
            Some(&self.vals[self.vals.len() - self.n..])
        }
    }
    pub fn sample(&self, t: f32) -> [f32; 4] {
        let n = self.n;
        let at = |i: usize| -> [f32; 4] {
            let mut o = [0.0; 4];
            o[..n].copy_from_slice(&self.vals[i * n..i * n + n]);
            o
        };
        let k = self.times.len();
        if k == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        if t <= self.times[0] {
            return at(0);
        }
        if t >= self.times[k - 1] {
            return at(k - 1);
        }
        let i = self.times.partition_point(|x| *x <= t).clamp(1, k - 1);
        let (t0, t1) = (self.times[i - 1], self.times[i]);
        let u = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
        let (a, mut b) = (at(i - 1), at(i));
        if n == 4 {
            if a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] < 0.0 {
                b = [-b[0], -b[1], -b[2], -b[3]];
            }
            let mut o = [0.0; 4];
            for c in 0..4 {
                o[c] = a[c] + (b[c] - a[c]) * u;
            }
            let l = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2] + o[3] * o[3]).sqrt().max(1e-12);
            [o[0] / l, o[1] / l, o[2] / l, o[3] / l]
        } else {
            let mut o = [0.0; 4];
            for c in 0..n {
                o[c] = a[c] + (b[c] - a[c]) * u;
            }
            o
        }
    }
}

/// One part of one object, moved by the clips played on it, on the film's own clock.
pub struct InstTrack {
    pub actor: usize,
    pub node: usize,
    pub path: u8,
    pub keys: Keys,
}

pub struct Actor {
    pub id: String,
    pub model: String,
    pub asset: Arc<Asset>,
    /// The point of the model (Z up) that `pos` places: the middle of its base.
    pub anchor: V3,
    /// Size as placed (scaled).
    pub size: V3,
    pub scale: f64,
    pub front: f64,
    pub pos: Vec<V3>,
    pub yaw: Vec<f64>,
    pub moved: bool,
    pub turned: bool,
    /// The box its parts reach when its clips play, relative to `pos`, before turning.
    pub reach: (V3, V3),
    pub tracks: Vec<usize>,
}

impl Actor {
    pub fn centre(&self, i: usize) -> V3 {
        add(self.pos[i], [0.0, 0.0, self.size[2] / 2.0])
    }
    pub fn local(&self, model: V3) -> V3 {
        mul(sub(model, self.anchor), self.scale)
    }
    pub fn world(&self, i: usize, local: V3) -> V3 {
        add(self.pos[i], yaw_rot(local, self.yaw[i]))
    }
    pub(crate) fn rest_box(&self) -> (V3, V3) {
        ([-self.size[0] / 2.0, -self.size[1] / 2.0, 0.0], [self.size[0] / 2.0, self.size[1] / 2.0, self.size[2]])
    }
    pub(crate) fn inside(&self, i: usize, w: V3, bx: &(V3, V3), margin: f64) -> bool {
        let l = yaw_rot(sub(w, self.pos[i]), -self.yaw[i]);
        (0..3).all(|k| l[k] >= bx.0[k] - margin && l[k] <= bx.1[k] + margin)
    }
}

#[derive(Clone, Copy)]
pub struct CamPose {
    pub p: V3,
    pub f: V3,
    pub r: V3,
    pub u: V3,
}

pub struct ShotInfo {
    pub name: String,
    pub f0: usize,
    pub f1: usize,
    /// The camera jumps at this shot's first frame.
    pub cut: bool,
    /// Where the camera of the shot before would have been at the cut.
    pub pre: Option<CamPose>,
    /// Frames at the start of the shot spent gliding from the last set-up (0 for a cut).
    pub glide: usize,
    pub subject: Vec<usize>,
    pub point: Option<V3>,
}

pub struct Solved {
    pub fps: f64,
    /// Frames in the film; there is one more pose than this (both ends).
    pub frames: usize,
    pub lens: f64,
    pub aspect: f64,
    /// Tangents of half the horizontal and vertical angles of view.
    pub th: f64,
    pub tv: f64,
    pub actors: Vec<Actor>,
    pub tracks: Vec<InstTrack>,
    pub shots: Vec<ShotInfo>,
    pub cam: Vec<CamPose>,
    pub ground: f64,
    pub layout: bool,
    pub report: Vec<String>,
}

impl Solved {
    pub fn time(&self, i: usize) -> f64 {
        i as f64 / self.fps
    }
    pub fn shot_of(&self, i: usize) -> usize {
        self.shots.iter().position(|s| i < s.f1).unwrap_or(self.shots.len().saturating_sub(1))
    }
    /// The pose of each part of an object at a time, where its clips move them.
    pub fn overrides(&self, actor: usize, t: f64) -> Vec<Option<Trs>> {
        let a = &self.actors[actor];
        let mut over: Vec<Option<Trs>> = vec![None; a.asset.nodes.len()];
        for &ti in &a.tracks {
            let tr = &self.tracks[ti];
            let v = tr.keys.sample(t as f32);
            let slot = over[tr.node].get_or_insert(a.asset.nodes[tr.node].trs);
            match tr.path {
                0 => slot.0 = [v[0], v[1], v[2]],
                1 => slot.1 = v,
                _ => slot.2 = [v[0], v[1], v[2]],
            }
        }
        over
    }
    pub fn project(&self, c: &CamPose, w: V3) -> Option<(f64, f64, f64)> {
        let d = sub(w, c.p);
        let z = dot(d, c.f);
        if z <= 0.02 {
            return None;
        }
        Some((0.5 + dot(d, c.r) / z / (2.0 * self.th), 0.5 - dot(d, c.u) / z / (2.0 * self.tv), z))
    }
}

pub(crate) fn half_xy(size: V3, yaw: f64) -> (f64, f64) {
    let (s, c) = (yaw.sin().abs(), yaw.cos().abs());
    (c * size[0] / 2.0 + s * size[1] / 2.0, s * size[0] / 2.0 + c * size[1] / 2.0)
}

#[derive(Clone, Copy)]
struct Placed {
    pos: V3,
    yaw: f64,
    size: V3,
}

/// Where the base centre goes to stand beside (or on) other things.
fn beside(rel: &Rel, size: V3, yaw: f64, base_z: f64, find: &dyn Fn(&str) -> Option<Placed>) -> Result<V3, String> {
    let gap = rel.gap.unwrap_or(0.1);
    let (hx, hy) = half_xy(size, yaw);
    let mut p = [f64::NAN, f64::NAN, f64::NAN];
    let get = |n: &str| find(n).ok_or_else(|| format!("\"{n}\" is not in the scene"));
    if let Some(n) = &rel.on {
        let t = get(n)?;
        p = [t.pos[0], t.pos[1], t.pos[2] + t.size[2]];
    }
    if let Some((side, n)) = &rel.x {
        let t = get(n)?;
        p[0] = t.pos[0] + *side as f64 * (half_xy(t.size, t.yaw).0 + gap + hx);
        if p[1].is_nan() {
            p[1] = t.pos[1];
        }
    }
    if let Some((side, n)) = &rel.y {
        let t = get(n)?;
        p[1] = t.pos[1] + *side as f64 * (half_xy(t.size, t.yaw).1 + gap + hy);
        if p[0].is_nan() {
            p[0] = t.pos[0];
        }
    }
    if p[2].is_nan() {
        p[2] = base_z;
    }
    Ok(add(p, rel.shift))
}

struct Seg {
    t0: f64,
    t1: f64,
    pts: Vec<V3>,
    ease: Ease,
}

struct YSeg {
    t0: f64,
    t1: f64,
    from: f64,
    to: f64,
    ease: Ease,
}

fn path_point(p: &[V3], s: f64) -> V3 {
    let n = p.len() - 1;
    if n == 1 {
        return lerp(p[0], p[1], s);
    }
    let x = (s * n as f64).clamp(0.0, n as f64 - 1e-9);
    let i = x.floor() as usize;
    let u = x - i as f64;
    let (p0, p1, p2, p3) = (p[i.saturating_sub(1)], p[i], p[i + 1], p[(i + 2).min(n)]);
    let mut o = [0.0; 3];
    for k in 0..3 {
        o[k] = 0.5 * (2.0 * p1[k] + (p2[k] - p0[k]) * u + (2.0 * p0[k] - 5.0 * p1[k] + 4.0 * p2[k] - p3[k]) * u * u + (3.0 * p1[k] - p0[k] - 3.0 * p2[k] + p3[k]) * u * u * u);
    }
    o
}

fn pos_at(pos0: V3, segs: &[Seg], t: f64) -> V3 {
    let mut p = pos0;
    for s in segs {
        if t >= s.t1 {
            p = *s.pts.last().unwrap();
        } else if t > s.t0 {
            return path_point(&s.pts, ease(s.ease, (t - s.t0) / (s.t1 - s.t0)));
        } else {
            break;
        }
    }
    p
}

fn yaw_at(yaw0: f64, segs: &[YSeg], t: f64) -> f64 {
    let mut y = yaw0;
    for s in segs {
        if t >= s.t1 {
            y = s.to;
        } else if t > s.t0 {
            return s.from + (s.to - s.from) * ease(s.ease, (t - s.t0) / (s.t1 - s.t0));
        } else {
            break;
        }
    }
    y
}

/// A camera set-up: what it looks at, where it stands relative to that, and how it follows.
struct Rule {
    subject: Vec<usize>,
    point: Option<V3>,
    s0: V3,
    az: f64,
    el: f64,
    dist: f64,
    zoff: f64,
    frame: (f64, f64),
    follow: Follow,
    lag: f64,
    f1: V3,
    f2: V3,
    moves: Vec<(CamKind, f64, f64, f64, Ease)>,
}

/// A camera at `p` looking at `aim`, level with the horizon. `side` is the camera's right when it
/// looks straight down or up, where the horizon gives no answer.
fn look(p: V3, aim: V3, frame: (f64, f64), th: f64, tv: f64, side: V3) -> CamPose {
    let mut f0 = norm(sub(aim, p));
    if len(f0) < 0.5 {
        f0 = [0.0, 1.0, 0.0];
    }
    let level = |f: V3| {
        let r = cross(f, [0.0, 0.0, 1.0]);
        if len(r) < 1e-4 { side } else { norm(r) }
    };
    let r0 = level(f0);
    let u0 = cross(r0, f0);
    // Turn the camera off the subject so that it sits at `frame` in the picture, not the middle.
    let (tx, ty) = ((0.5 - frame.0) * 2.0 * th, (0.5 - frame.1) * 2.0 * tv);
    let f = norm(add(add(f0, mul(r0, tx)), mul(u0, -ty)));
    let r = level(f);
    CamPose { p, f, r, u: cross(r, f) }
}

fn pose_q(c: &CamPose) -> Q {
    q_from_cols(c.r, c.u, mul(c.f, -1.0))
}

fn qrot(q: Q, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let t = mul(cross(u, v), 2.0);
    add(add(v, mul(t, q[3])), cross(u, t))
}

/// A glide from the last set-up into a new one.
struct Glide {
    old: Rule,
    t0: f64,
    dur: f64,
    /// How fast the camera was moving and turning at the join, per second.
    vel: V3,
    turn: V3,
    arc: f64,
    /// How far apart the two set-ups are, measured on the first frame of the glide.
    reach: Option<f64>,
}

fn mix(a: &CamPose, b: &CamPose, u: f64) -> CamPose {
    let q = qslerp(pose_q(a), pose_q(b), u);
    CamPose { p: lerp(a.p, b.p, u), r: qrot(q, [1.0, 0.0, 0.0]), u: qrot(q, [0.0, 1.0, 0.0]), f: qrot(q, [0.0, 0.0, -1.0]) }
}

impl Rule {
    fn pose(&mut self, t: f64, dt: f64, subj: V3, th: f64, tv: f64) -> CamPose {
        if self.follow != Follow::Lock {
            if self.lag <= 1e-9 || dt <= 0.0 {
                if self.lag <= 1e-9 {
                    self.f1 = subj;
                    self.f2 = subj;
                }
            } else {
                // Two smoothing stages in a row: the camera starts and stops gently behind its subject.
                let k = 1.0 - (-dt / (self.lag / 2.0)).exp();
                self.f1 = lerp(self.f1, subj, k);
                self.f2 = lerp(self.f2, self.f1, k);
            }
        }
        let (mut az, mut dist, mut z) = (self.az, self.dist, self.zoff);
        for (kind, amount, t0, t1, e) in &self.moves {
            let u = if t <= *t0 { 0.0 } else { ease(*e, (t - t0) / (t1 - t0)) };
            match kind {
                CamKind::Orbit => az += amount.to_radians() * u,
                CamKind::Push => dist *= 1.0 - amount * u,
                CamKind::Rise => z += amount * u,
            }
        }
        let off = [dist * self.el.cos() * az.sin(), -dist * self.el.cos() * az.cos(), dist * self.el.sin() + z];
        let (stand, aim) = match self.follow {
            Follow::Lock => (self.s0, self.s0),
            Follow::Aim => (self.s0, self.f2),
            Follow::Ride => (self.f2, self.f2),
        };
        look(add(stand, off), aim, self.frame, th, tv, [az.cos(), az.sin(), 0.0])
    }
    /// Fold the shot's finished camera moves into the set-up, ready for the next shot.
    fn end_shot(&mut self) {
        for (kind, amount, ..) in self.moves.drain(..) {
            match kind {
                CamKind::Orbit => self.az += amount.to_radians(),
                CamKind::Push => self.dist *= 1.0 - amount,
                CamKind::Rise => self.zoff += amount,
            }
        }
    }
}

/// How far back the camera stands so that these points take `fill` of the picture: of its height
/// or of its width, whichever is reached first.
fn fit_dist(pts: &[V3], centre: V3, az: f64, el: f64, fill: f64, th: f64, tv: f64) -> f64 {
    let back = [el.cos() * az.sin(), -el.cos() * az.cos(), el.sin()];
    let f = mul(back, -1.0);
    let r = [az.cos(), az.sin(), 0.0];
    let u = cross(r, f);
    let rel: Vec<V3> = pts.iter().map(|p| { let q = sub(*p, centre); [dot(q, r), dot(q, u), dot(q, f)] }).collect();
    let share = |dist: f64| -> f64 {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &rel {
            let z = (dist + p[2]).max(1e-6);
            let (x, y) = (p[0] / z / (2.0 * th), p[1] / z / (2.0 * tv));
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        }
        (hi[0] - lo[0]).max(hi[1] - lo[1])
    };
    let nearest = rel.iter().map(|p| -p[2]).fold(f64::MIN, f64::max);
    let (mut lo, mut hi) = (nearest.max(0.0) + 0.02, 1.0e5);
    for _ in 0..60 {
        let mid = (lo * hi).sqrt();
        if share(mid) > fill {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

fn subject_centre(actors: &[Actor], subject: &[usize], point: Option<V3>, i: usize) -> (V3, f64) {
    if let Some(p) = point {
        return (p, 0.5);
    }
    if subject.len() == 1 {
        let a = &actors[subject[0]];
        return (a.centre(i), len(a.size) / 2.0);
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for &s in subject {
        let a = &actors[s];
        let (hx, hy) = half_xy(a.size, a.yaw[i]);
        let (l, h) = ([a.pos[i][0] - hx, a.pos[i][1] - hy, a.pos[i][2]], [a.pos[i][0] + hx, a.pos[i][1] + hy, a.pos[i][2] + a.size[2]]);
        for k in 0..3 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(h[k]);
        }
    }
    (mul(add(lo, hi), 0.5), dist(lo, hi) / 2.0)
}

/// How far two turned boxes overlap (metres; zero or less when they are apart).
pub(crate) fn box_overlap(c1: V3, h1: V3, y1: f64, c2: V3, h2: V3, y2: f64) -> f64 {
    let mut depth = (h1[2] + h2[2]) - (c1[2] - c2[2]).abs();
    let d = [c2[0] - c1[0], c2[1] - c1[1]];
    let ax = [[y1.cos(), y1.sin()], [-y1.sin(), y1.cos()], [y2.cos(), y2.sin()], [-y2.sin(), y2.cos()]];
    for a in ax {
        let r1 = h1[0] * (a[0] * ax[0][0] + a[1] * ax[0][1]).abs() + h1[1] * (a[0] * ax[1][0] + a[1] * ax[1][1]).abs();
        let r2 = h2[0] * (a[0] * ax[2][0] + a[1] * ax[2][1]).abs() + h2[1] * (a[0] * ax[3][0] + a[1] * ax[3][1]).abs();
        depth = depth.min(r1 + r2 - (d[0] * a[0] + d[1] * a[1]).abs());
    }
    depth
}

pub(crate) fn secs(t: f64) -> String {
    format!("{t:.2} s")
}

pub(crate) fn p3(p: V3) -> String {
    format!("({:.2}, {:.2}, {:.2})", p[0], p[1], p[2])
}

pub(crate) fn names(v: &[String]) -> String {
    v.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ")
}

/// The absolute start and end of a timed step, or an error if it runs past its shot.
fn span(t: &Timed, what: &str, shot: usize, shot_t0: f64, shot_dur: f64, d: &mut Diags) -> Option<(f64, f64)> {
    let dur = t.dur.unwrap_or(shot_dur - t.at);
    if t.at >= shot_dur - 1e-9 || t.at + dur > shot_dur + 1e-6 {
        d.err(
            "past_shot_end",
            format!(
                "line {}: {what} runs from {} to {} of shot {}, which lasts {}. Nothing is cut short for you: shorten it, start it earlier, or lengthen the shot",
                t.line,
                secs(t.at),
                secs(t.at + dur.max(0.0)),
                shot + 1,
                secs(shot_dur)
            ),
        );
        return None;
    }
    Some((shot_t0 + t.at, shot_t0 + t.at + dur))
}

pub fn solve(film: &FilmDef, store: &mut Store, base: &Path, d: &mut Diags) -> Option<Solved> {
    let fps = film.fps;
    let th = 18.0 / film.lens * if film.aspect >= 1.0 { 1.0 } else { film.aspect };
    let tv = th / film.aspect;
    let mut report: Vec<String> = Vec::new();

    // ------------------------------------------------------------------ the cast, placed
    struct Cast {
        id: String,
        model: String,
        asset: Arc<Asset>,
        anchor: V3,
        size: V3,
        scale: f64,
        front: f64,
        pos: V3,
        yaw: f64,
        playing: Option<(String, usize)>,
    }
    let mut cast: Vec<Cast> = Vec::new();
    for a in &film.scene.actors {
        let path = match store.lib.resolve(&a.model, a.file.as_deref(), base) {
            Ok(p) => p,
            Err(e) => {
                d.err("unknown_model", format!("line {}: add(\"{}\"): {e}", a.line, a.id));
                continue;
            }
        };
        let asset = match store.asset(&path) {
            Ok(x) => x,
            Err(e) => {
                d.err("bad_model", format!("line {}: add(\"{}\"): {e}", a.line, a.id));
                continue;
            }
        };
        let size = mul(sub(asset.hi, asset.lo), a.scale);
        let anchor = [(asset.lo[0] + asset.hi[0]) / 2.0, (asset.lo[1] + asset.hi[1]) / 2.0, asset.lo[2]];
        let find = |n: &str| cast.iter().find(|c| c.id == n).map(|c| Placed { pos: c.pos, yaw: c.yaw, size: c.size });
        let mut yaw = a.turn.map(|t| t.to_radians()).unwrap_or(0.0);
        let mut pos = [0.0; 3];
        let mut ok = true;
        for _ in 0..3 {
            pos = if let Some(at) = &a.at {
                [at[0], at[1], at.get(2).copied().unwrap_or(0.0)]
            } else if a.rel.any() {
                match beside(&a.rel, size, yaw, 0.0, &find) {
                    Ok(p) => p,
                    Err(e) => {
                        d.err("unknown_name", format!("line {}: add(\"{}\"): {e}", a.line, a.id));
                        ok = false;
                        break;
                    }
                }
            } else if cast.is_empty() {
                [0.0; 3]
            } else {
                d.err("no_place", format!("line {}: add(\"{}\") does not say where it stands. The first thing sits at the centre; every other needs at=(x, y) or a place beside something, such as right_of=\"{}\"", a.line, a.id, cast[0].id));
                ok = false;
                break;
            };
            match a.facing.as_ref().and_then(|f| find(f)) {
                Some(t) => {
                    let dir = sub(t.pos, pos);
                    if dir[0].abs() + dir[1].abs() > 1e-9 {
                        yaw = dir[1].atan2(dir[0]) - a.front;
                    }
                }
                None => break,
            }
        }
        if !ok {
            continue;
        }
        for s in &asset.left_out {
            d.note("left_out", format!("'{}': {s}", a.id));
        }
        cast.push(Cast { id: a.id.clone(), model: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), asset, anchor, size, scale: a.scale, front: a.front, pos, yaw: wrap(yaw), playing: a.playing.clone().map(|c| (c, a.line)) });
        if a.model.to_lowercase().ends_with(".glb") {
            cast.last_mut().unwrap().model = a.model.clone();
        } else {
            let file = cast.last().unwrap().model.clone();
            cast.last_mut().unwrap().model = format!("{} ({file})", a.model);
        }
    }
    if d.errors() > 0 {
        return None;
    }
    let idx_of = |id: &str| cast.iter().position(|c| c.id == id);
    let unknown = |id: &str, what: &str, line: usize| -> String {
        let near = nearest(id, cast.iter().map(|c| c.id.as_str()), 1);
        format!("line {line}: {what}: nothing in the scene is called \"{id}\"{}. The scene has: {}", near.first().map(|n| format!(" (did you mean \"{n}\"?)")).unwrap_or_default(), cast.iter().map(|c| format!("\"{}\"", c.id)).collect::<Vec<_>>().join(", "))
    };

    // ------------------------------------------------------------------ the clock
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut f = 0usize;
    for (si, s) in film.shots.iter().enumerate() {
        let n = (s.dur * fps).round().max(1.0) as usize;
        if (n as f64 / fps - s.dur).abs() > 1e-6 {
            d.note("whole_frames", format!("shot {} was asked to last {}; at {fps} fps it lasts {} ({n} frames)", si + 1, secs(s.dur), secs(n as f64 / fps)));
        }
        ranges.push((f, f + n));
        f += n;
    }
    let frames = f;
    let total = frames as f64 / fps;
    let time = |i: usize| i as f64 / fps;

    // ------------------------------------------------------------------ moves and turns, in the order they happen
    enum Act<'a> {
        Move(&'a MoveDef),
        Turn(&'a TurnDef),
    }
    let mut acts: Vec<(f64, f64, usize, usize, Act)> = Vec::new();
    for (si, s) in film.shots.iter().enumerate() {
        let (t0, dur) = (time(ranges[si].0), (ranges[si].1 - ranges[si].0) as f64 / fps);
        for m in &s.moves {
            let Some(ai) = idx_of(&m.id) else {
                d.err("unknown_name", unknown(&m.id, "move()", m.t.line));
                continue;
            };
            if let Some((a, b)) = span(&m.t, &format!("move(\"{}\")", m.id), si, t0, dur, d) {
                acts.push((a, b, ai, si, Act::Move(m)));
            }
        }
        for m in &s.turns {
            let Some(ai) = idx_of(&m.id) else {
                d.err("unknown_name", unknown(&m.id, "turn()", m.t.line));
                continue;
            };
            if let Some((a, b)) = span(&m.t, &format!("turn(\"{}\")", m.id), si, t0, dur, d) {
                acts.push((a, b, ai, si, Act::Turn(m)));
            }
        }
    }
    acts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut segs: Vec<Vec<Seg>> = cast.iter().map(|_| Vec::new()).collect();
    let mut ysegs: Vec<Vec<YSeg>> = cast.iter().map(|_| Vec::new()).collect();
    let mut shot_actions: Vec<Vec<String>> = film.shots.iter().map(|_| Vec::new()).collect();
    for (t0, t1, ai, si, act) in &acts {
        let (t0, t1, ai) = (*t0, *t1, *ai);
        let placed = |k: usize| Placed { pos: pos_at(cast[k].pos, &segs[k], t0), yaw: yaw_at(cast[k].yaw, &ysegs[k], t0), size: cast[k].size };
        let me = placed(ai);
        match act {
            Act::Move(m) => {
                if segs[ai].last().is_some_and(|s| t0 < s.t1 - 1e-9) {
                    d.err("two_moves", format!("line {}: move(\"{}\") starts at {} while an earlier move of it is still running (until {}). One move at a time: start this one later, or join them with via=[...]", m.t.line, m.id, secs(t0), secs(segs[ai].last().unwrap().t1)));
                    continue;
                }
                let full = |v: &[f64], z: f64| [v[0], v[1], v.get(2).copied().unwrap_or(z)];
                let to = if let Some(v) = &m.to {
                    full(v, me.pos[2])
                } else if let Some(v) = &m.by {
                    add(me.pos, full(v, 0.0))
                } else {
                    if m.rel.names().iter().any(|n| *n == m.id) {
                        d.err("unknown_name", format!("line {}: move(\"{}\") cannot stand beside itself", m.t.line, m.id));
                        continue;
                    }
                    let find = |n: &str| idx_of(n).map(placed);
                    match beside(&m.rel, me.size, me.yaw, me.pos[2], &find) {
                        Ok(p) => p,
                        Err(e) => {
                            d.err("unknown_name", format!("line {}: move(\"{}\"): {e}", m.t.line, m.id));
                            continue;
                        }
                    }
                };
                let mut pts = vec![me.pos];
                pts.extend(m.via.iter().map(|v| full(v, me.pos[2])));
                pts.push(to);
                let mut length = 0.0;
                let mut prev = pts[0];
                for k in 1..=32 {
                    let p = path_point(&pts, k as f64 / 32.0);
                    length += dist(prev, p);
                    prev = p;
                }
                if length < 1e-6 {
                    d.warn("goes_nowhere", format!("line {}: move(\"{}\") ends where it starts, at {}", m.t.line, m.id, p3(to)));
                }
                shot_actions[*si].push(format!("'{}' moves {:.2} m to {} over {}-{}", m.id, length, p3(to), secs(t0), secs(t1)));
                segs[ai].push(Seg { t0, t1, pts, ease: m.t.ease });
            }
            Act::Turn(m) => {
                if ysegs[ai].last().is_some_and(|s| t0 < s.t1 - 1e-9) {
                    d.err("two_moves", format!("line {}: turn(\"{}\") starts at {} while an earlier turn of it is still running (until {})", m.t.line, m.id, secs(t0), secs(ysegs[ai].last().unwrap().t1)));
                    continue;
                }
                let to = if let Some(by) = m.by {
                    me.yaw + by.to_radians()
                } else if let Some(to) = m.to {
                    me.yaw + wrap(to.to_radians() - me.yaw)
                } else {
                    let n = m.toward.as_deref().unwrap_or("");
                    let Some(oi) = idx_of(n) else {
                        d.err("unknown_name", unknown(n, &format!("turn(\"{}\", toward=...)", m.id), m.t.line));
                        continue;
                    };
                    let dir = sub(placed(oi).pos, me.pos);
                    if oi == ai || dir[0].abs() + dir[1].abs() < 1e-9 {
                        d.err("unknown_name", format!("line {}: turn(\"{}\") cannot turn toward itself, or toward something on the same spot", m.t.line, m.id));
                        continue;
                    }
                    me.yaw + wrap(dir[1].atan2(dir[0]) - cast[ai].front - me.yaw)
                };
                shot_actions[*si].push(format!("'{}' turns {:.0} deg over {}-{}", m.id, (to - me.yaw).to_degrees(), secs(t0), secs(t1)));
                ysegs[ai].push(YSeg { t0, t1, from: me.yaw, to, ease: m.t.ease });
            }
        }
    }

    let mut actors: Vec<Actor> = cast
        .iter()
        .enumerate()
        .map(|(k, c)| Actor {
            id: c.id.clone(),
            model: c.model.clone(),
            asset: c.asset.clone(),
            anchor: c.anchor,
            size: c.size,
            scale: c.scale,
            front: c.front,
            pos: (0..=frames).map(|i| pos_at(c.pos, &segs[k], time(i))).collect(),
            yaw: (0..=frames).map(|i| yaw_at(c.yaw, &ysegs[k], time(i))).collect(),
            moved: !segs[k].is_empty(),
            turned: !ysegs[k].is_empty(),
            reach: ([0.0; 3], [0.0; 3]),
            tracks: Vec::new(),
        })
        .collect();

    // ------------------------------------------------------------------ clips, put on the film's clock
    struct PlayAbs {
        actor: usize,
        clip: usize,
        start: f64,
        speed: f64,
        looped: bool,
    }
    let mut plays: Vec<PlayAbs> = Vec::new();
    let find_clip = |ai: usize, clip: &str, what: &str, line: usize, d: &mut Diags| -> Option<usize> {
        let a = &cast[ai].asset;
        let found = a.clip(clip);
        if found.is_none() {
            let have = if a.clips.is_empty() { "It has no clips at all (animate it first)".to_string() } else { format!("It has: {}", a.clips.iter().map(|c| format!("{} ({})", c.name, secs(c.dur as f64))).collect::<Vec<_>>().join(", ")) };
            d.err("unknown_clip", format!("line {line}: {what}: '{}' has no clip called \"{clip}\". {have}", cast[ai].id));
        }
        found
    };
    for (ai, c) in cast.iter().enumerate() {
        if let Some((clip, line)) = &c.playing {
            if let Some(ci) = find_clip(ai, clip, &format!("add(\"{}\", playing=...)", c.id), *line, d) {
                plays.push(PlayAbs { actor: ai, clip: ci, start: 0.0, speed: 1.0, looped: true });
            }
        }
    }
    for (si, s) in film.shots.iter().enumerate() {
        let (t0, dur) = (time(ranges[si].0), (ranges[si].1 - ranges[si].0) as f64 / fps);
        for p in &s.plays {
            let Some(ai) = idx_of(&p.id) else {
                d.err("unknown_name", unknown(&p.id, "play()", p.line));
                continue;
            };
            if p.at >= dur - 1e-9 {
                d.err("past_shot_end", format!("line {}: play(\"{}\", \"{}\") starts at {} but shot {} lasts {}", p.line, p.id, p.clip, secs(p.at), si + 1, secs(dur)));
                continue;
            }
            let Some(ci) = find_clip(ai, &p.clip, &format!("play(\"{}\")", p.id), p.line, d) else { continue };
            let (start, len) = (t0 + p.at, cast[ai].asset.clips[ci].dur as f64 / p.speed);
            if !p.looped && start + len > total + 1e-6 {
                d.warn("clip_cut_short", format!("line {}: '{}' plays \"{}\" from {} and needs until {}, but the film ends at {}: the clip is cut off there", p.line, p.id, p.clip, secs(start), secs(start + len), secs(total)));
            }
            shot_actions[si].push(if p.looped { format!("'{}' plays \"{}\" on a loop from {}", p.id, p.clip, secs(start)) } else { format!("'{}' plays \"{}\" over {}-{}", p.id, p.clip, secs(start), secs((start + len).min(total))) });
            plays.push(PlayAbs { actor: ai, clip: ci, start, speed: p.speed, looped: p.looped });
        }
    }
    plays.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    let mut tracks: Vec<InstTrack> = Vec::new();
    let mut jumps: Vec<(usize, usize)> = Vec::new();
    for ai in 0..actors.len() {
        let asset = actors[ai].asset.clone();
        let mut by_part: BTreeMap<(usize, u8), Vec<(usize, usize)>> = BTreeMap::new(); // (node, path) -> (play, channel)
        for (pi, p) in plays.iter().enumerate().filter(|(_, p)| p.actor == ai) {
            for (chi, ch) in asset.clips[p.clip].channels.iter().enumerate() {
                by_part.entry((ch.node, ch.path)).or_default().push((pi, chi));
            }
        }
        for ((node, path), list) in by_part {
            let n = if path == 1 { 4 } else { 3 };
            let trs = asset.nodes[node].trs;
            let rest: [f32; 4] = match path {
                0 => [trs.0[0], trs.0[1], trs.0[2], 0.0],
                1 => trs.1,
                _ => [trs.2[0], trs.2[1], trs.2[2], 0.0],
            };
            let differs = |a: &[f32], b: &[f32]| if n == 4 { (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]).abs() < 0.99999 } else { (0..n).any(|k| (a[k] - b[k]).abs() > 1e-4) };
            let mut keys = Keys { times: Vec::new(), vals: Vec::new(), n };
            let mut busy_until = -1.0f64;
            for (pi, chi) in list {
                let p = &plays[pi];
                let clip = &asset.clips[p.clip];
                let ch = &clip.channels[chi];
                let cdur = (clip.dur as f64 / p.speed).max(1e-4);
                if p.start < busy_until - 1e-6 {
                    d.err("clips_overlap", format!("'{}': clip \"{}\" starts at {} while another clip is still moving its part '{}' (until {}). Start it later, or play one clip at a time on that part", actors[ai].id, clip.name, secs(p.start), asset.nodes[node].name, secs(busy_until.min(total))));
                    continue;
                }
                let first: Vec<f32> = ch.vals[..n].to_vec();
                let begin = p.start + ch.times[0] as f64 / p.speed;
                if keys.times.is_empty() && begin > 1e-6 {
                    keys.push(0.0, &rest);
                }
                let was: Vec<f32> = keys.last().map(|l| l.to_vec()).unwrap_or_else(|| rest[..n].to_vec());
                if differs(&was, &first) {
                    if begin > HOLD {
                        keys.push(begin - HOLD, &was);
                    }
                    // A film that opens in a clip's first pose has nothing to snap from: only a later jump is told.
                    if begin > HOLD && !jumps.contains(&(ai, p.clip)) {
                        jumps.push((ai, p.clip));
                        d.warn("pose_jump", format!("'{}': clip \"{}\" starts at {} from a different pose than its part '{}' is in, so the part snaps there in one frame. Usually clips are played out of order (shut before open)", actors[ai].id, clip.name, secs(begin), asset.nodes[node].name));
                    }
                }
                let mut cycle = 0usize;
                loop {
                    let cs = p.start + cycle as f64 * cdur;
                    if cycle > 0 && (!p.looped || cs >= total - 1e-9) {
                        break;
                    }
                    for (j, tk) in ch.times.iter().enumerate() {
                        let t = cs + *tk as f64 / p.speed;
                        if ch.interp == Interp::Step && j > 0 {
                            let prev: Vec<f32> = ch.vals[(j - 1) * n..j * n].to_vec();
                            keys.push(t - HOLD, &prev);
                        }
                        keys.push(t, &ch.vals[j * n..j * n + n]);
                    }
                    cycle += 1;
                    if cycle > 100_000 {
                        break;
                    }
                }
                busy_until = if p.looped { f64::MAX } else { p.start + cdur };
            }
            // Nothing runs past the end of the film: the last key sits on its last frame.
            if keys.times.last().is_some_and(|l| *l as f64 > total + 1e-6) {
                let end = keys.sample(total as f32);
                let keep = keys.times.partition_point(|x| (*x as f64) < total - 1e-6);
                keys.times.truncate(keep);
                keys.vals.truncate(keep * n);
                keys.push(total, &end);
            }
            if keys.times.len() >= 1 {
                actors[ai].tracks.push(tracks.len());
                tracks.push(InstTrack { actor: ai, node, path, keys });
            }
        }
    }
    if d.errors() > 0 {
        return None;
    }

    let mut sol = Solved { fps, frames, lens: film.lens, aspect: film.aspect, th, tv, actors, tracks, shots: Vec::new(), cam: Vec::new(), ground: 0.0, layout: film.layout, report: Vec::new() };

    // ------------------------------------------------------------------ how far each object's parts reach
    for ai in 0..sol.actors.len() {
        let mut reach = sol.actors[ai].rest_box();
        if !sol.actors[ai].tracks.is_empty() {
            // A model on bones is measured vertex by vertex, so fewer moments are sampled.
            let step = (frames / if sol.actors[ai].asset.skinned { 24 } else { 200 }).max(1);
            let mut i = 0;
            while i <= frames {
                let a = &sol.actors[ai];
                let mats = a.asset.world_mats(&sol.overrides(ai, time(i)));
                for (ni, n) in a.asset.nodes.iter().enumerate() {
                    let Some(mi) = n.mesh else { continue };
                    let m = &a.asset.meshes[mi];
                    let mut grow = |g: [f32; 3]| {
                        let l = a.local(from_gltf(g));
                        for k in 0..3 {
                            reach.0[k] = reach.0[k].min(l[k]);
                            reach.1[k] = reach.1[k].max(l[k]);
                        }
                    };
                    if n.skin.is_some() {
                        for p in &m.prims {
                            for v in a.asset.posed(ni, p, &mats) {
                                grow(v);
                            }
                        }
                    } else if !m.prims.is_empty() {
                        for c in 0..8 {
                            grow(crate::asset::xf(&mats[ni], [if c & 1 == 0 { m.lo[0] } else { m.hi[0] }, if c & 2 == 0 { m.lo[1] } else { m.hi[1] }, if c & 4 == 0 { m.lo[2] } else { m.hi[2] }]));
                        }
                    }
                }
                i += step;
            }
        }
        sol.actors[ai].reach = reach;
    }

    // ------------------------------------------------------------------ the floor
    sol.ground = if film.scene.ground < 0.0 {
        let mut far = 2.0f64;
        for a in &sol.actors {
            for p in &a.pos {
                far = far.max(p[0].abs() + a.size[0]).max(p[1].abs() + a.size[1]);
            }
        }
        (far * 4.0).ceil().max(8.0)
    } else {
        film.scene.ground
    };

    // ------------------------------------------------------------------ the camera
    let mut cam: Vec<CamPose> = Vec::with_capacity(frames + 1);
    let mut shot_desc: Vec<String> = Vec::new();
    if film.layout {
        let all: Vec<usize> = (0..sol.actors.len()).collect();
        let (c, r) = subject_centre(&sol.actors, &all, None, 0);
        let mut rule = Rule { subject: all.clone(), point: None, s0: c, az: 35f64.to_radians(), el: 22f64.to_radians(), dist: r / (0.9 * tv.min(th)), zoff: 0.0, frame: (0.5, 0.5), follow: Follow::Lock, lag: 0.0, f1: c, f2: c, moves: Vec::new() };
        cam.push(rule.pose(0.0, 0.0, c, th, tv));
        sol.shots.push(ShotInfo { name: "layout".into(), f0: 0, f1: 0, cut: false, pre: None, glide: 0, subject: all, point: None });
        shot_desc.push(String::new());
    }
    let mut rule: Option<Rule> = None;
    let mut blend: Option<Glide> = None;
    for (si, s) in film.shots.iter().enumerate() {
        let (f0, f1) = ranges[si];
        let (t0, dur) = (time(f0), (f1 - f0) as f64 / fps);
        let mut cut = false;
        let mut pre = None;
        let mut desc: String;
        if let Some(c) = &s.cam {
            let (subject, point) = match &c.on {
                Subject::Point(p) => (Vec::new(), Some(*p)),
                Subject::Actors(ns) => {
                    let mut v = Vec::new();
                    for n in ns {
                        match sol.actors.iter().position(|a| a.id == *n) {
                            Some(i) => v.push(i),
                            None => d.err("unknown_name", unknown(n, "cam(on=...)", c.line)),
                        }
                    }
                    (v, None)
                }
            };
            if subject.is_empty() && point.is_none() {
                continue;
            }
            let (s0, r) = subject_centre(&sol.actors, &subject, point, f0);
            let (az, el, dist_) = if let Some(fp) = c.from_pos {
                let off = sub(fp, s0);
                let dd = len(off);
                if dd < 1e-6 {
                    d.err("camera_on_subject", format!("line {}: cam(from=...) puts the camera at the very point it looks at", c.line));
                    continue;
                }
                (off[0].atan2(-off[1]), (off[2] / dd).clamp(-1.0, 1.0).asin(), dd)
            } else {
                // The shape to fit in the picture: each subject's box, with everything that swings out of it.
                let mut pts: Vec<V3> = Vec::new();
                for &k in &subject {
                    let a = &sol.actors[k];
                    for c8 in 0..8 {
                        let l = [if c8 & 1 == 0 { a.reach.0[0] } else { a.reach.1[0] }, if c8 & 2 == 0 { a.reach.0[1] } else { a.reach.1[1] }, if c8 & 4 == 0 { a.reach.0[2] } else { a.reach.1[2] }];
                        pts.push(a.world(f0, l));
                    }
                }
                if point.is_some() && c.dist.is_none() && c.fill.is_none() {
                    d.err("needs_dist", format!("line {}: cam(on=(x, y, z)) looks at a bare point, which has no size to fill the picture with: give dist= in metres", c.line));
                    continue;
                }
                let az = c.az.to_radians();
                let dist_for = |el: f64| match c.dist {
                    Some(x) => x,
                    None if pts.is_empty() => r / (c.fill.unwrap_or(0.6) * tv.min(th)),
                    None => fit_dist(&pts, s0, az, el, c.fill.unwrap_or(0.6), th, tv),
                };
                let (el, dd) = match (c.el, c.height) {
                    (Some(e), _) => (e.to_radians(), dist_for(e.to_radians())),
                    (None, None) => (12f64.to_radians(), dist_for(12f64.to_radians())),
                    (None, Some(h)) => {
                        // The height fixes the angle only once the distance is known, and the other way round.
                        let (mut el, mut dd) = (12f64.to_radians(), 0.0);
                        let mut reachable = true;
                        for _ in 0..8 {
                            dd = dist_for(el);
                            let sine = (h - s0[2]) / dd;
                            if sine.abs() > 0.999 {
                                reachable = false;
                                break;
                            }
                            el = sine.asin();
                        }
                        if !reachable {
                            d.err("height_out_of_reach", format!("line {}: cam(height={h}) cannot be reached {:.2} m from a subject whose middle is {:.2} m up. Use a larger dist (or smaller fill), or el= in degrees", c.line, dd, s0[2]));
                            continue;
                        }
                        (el, dd)
                    }
                };
                (az, el, dd)
            };
            let new = Rule { subject: subject.clone(), point, s0, az, el, dist: dist_, zoff: 0.0, frame: c.frame, follow: c.follow, lag: c.lag, f1: s0, f2: s0, moves: Vec::new() };
            if let Some(mut old) = rule.take() {
                old.end_shot();
                if c.blend > 0.0 {
                    // The camera is moving at the join: the glide carries that motion on and lets it die
                    // away, so the old shot's push or swing does not stop dead before the new one starts.
                    let n = cam.len();
                    let (vel, turn) = if n >= 2 { (mul(sub(cam[n - 1].p, cam[n - 2].p), fps), mul(sub(cam[n - 1].f, cam[n - 2].f), fps)) } else { ([0.0; 3], [0.0; 3]) };
                    blend = Some(Glide { old, t0, dur: c.blend.min(dur), vel, turn, arc: c.arc, reach: None });
                } else {
                    let (osub, _) = subject_centre(&sol.actors, &old.subject, old.point, f0);
                    pre = Some(old.pose(t0, 1.0 / fps, osub, th, tv));
                    cut = true;
                    blend = None;
                }
            }
            let who = match &c.on {
                Subject::Point(p) => format!("the point {}", p3(*p)),
                Subject::Actors(ns) => names(ns),
            };
            desc = format!(
                "camera on {who} from {}, {:.2} m away, {}{}",
                match (&c.from_word, c.from_pos) {
                    (Some(w), _) => w.clone(),
                    (None, Some(p)) => p3(p),
                    (None, None) => format!("az {:.0} deg", az.to_degrees()),
                },
                dist_,
                match c.follow {
                    Follow::Aim => format!("standing still and turning to follow (lag {})", secs(c.lag)),
                    Follow::Ride => format!("travelling with it (lag {})", secs(c.lag)),
                    Follow::Lock => "locked off".to_string(),
                },
                if c.blend > 0.0 && si > 0 {
                    format!("; it glides here from the last set-up over {}{}", secs(c.blend.min(dur)), if c.arc > 0.0 { format!(", swinging back {:.0}% of the way it travels", c.arc * 100.0) } else { String::new() })
                } else {
                    String::new()
                }
            );
            rule = Some(new);
        } else {
            match rule.as_mut() {
                Some(r) => {
                    r.end_shot();
                    desc = "camera carries on as in the shot before (no cut)".into();
                }
                None => {
                    d.err("no_camera", format!("line {}: the first shot has no cam(). Say what the camera looks at: `shot(3) | cam(on=\"{}\")`", s.line, sol.actors[0].id));
                    return None;
                }
            }
        }
        let Some(r) = rule.as_mut() else { continue };
        let mut busy: Vec<(CamKind, f64)> = Vec::new();
        for m in &s.cam_moves {
            let what = match m.kind {
                CamKind::Orbit => "orbit()",
                CamKind::Push => "push()",
                CamKind::Rise => "rise()",
            };
            let Some((a, b)) = span(&m.t, what, si, t0, dur, d) else { continue };
            if busy.iter().any(|(k, until)| *k == m.kind && a < *until - 1e-9) {
                d.err("two_moves", format!("line {}: {what} starts at {} while an earlier {what} of this shot is still running", m.t.line, secs(a)));
                continue;
            }
            busy.push((m.kind, b));
            desc.push_str(&match m.kind {
                CamKind::Orbit => format!("; swings {:.0} deg round it", m.amount),
                CamKind::Push => format!("; {} to {:.0}% of the distance", if m.amount > 0.0 { "pushes in" } else { "pulls back" }, (1.0 - m.amount) * 100.0),
                CamKind::Rise => format!("; {} {:.2} m", if m.amount > 0.0 { "rises" } else { "sinks" }, m.amount.abs()),
            });
            r.moves.push((m.kind, m.amount, a, b, m.t.ease));
        }
        let last = si + 1 == film.shots.len();
        for i in f0..(if last { f1 + 1 } else { f1 }) {
            let t = time(i);
            let dt = if i == f0 && (cut || si == 0) { 0.0 } else { 1.0 / fps };
            let (subj, _) = subject_centre(&sol.actors, &r.subject, r.point, i);
            let mut pose = r.pose(t, dt, subj, th, tv);
            if let Some(g) = blend.as_mut() {
                if t < g.t0 + g.dur {
                    let (osub, _) = subject_centre(&sol.actors, &g.old.subject, g.old.point, i);
                    let mut op = g.old.pose(t, 1.0 / fps, osub, th, tv);
                    // Where the old shot's camera would have drifted to, had it kept moving.
                    let k = t - g.t0;
                    op.p = add(op.p, mul(g.vel, k));
                    op = look(op.p, add(op.p, add(op.f, mul(g.turn, k))), (0.5, 0.5), th, tv, op.r);
                    let reach = *g.reach.get_or_insert_with(|| dist(op.p, pose.p));
                    let u = ease(Ease::Smoother, k / g.dur);
                    pose = mix(&op, &pose, u);
                    if g.arc > 0.0 {
                        pose.p = sub(pose.p, mul(pose.f, g.arc * reach * (std::f64::consts::PI * u).sin()));
                    }
                }
            }
            cam.push(pose);
        }
        let glide = match &blend {
            Some(g) if s.cam.is_some() && (g.t0 - t0).abs() < 1e-9 => ((g.dur * fps).round() as usize).min(f1 - f0),
            _ => 0,
        };
        sol.shots.push(ShotInfo { name: s.name.clone().unwrap_or_default(), f0, f1, cut, pre, glide, subject: r.subject.clone(), point: r.point });
        shot_desc.push(desc);
    }
    if d.errors() > 0 || cam.len() != frames + 1 {
        return None;
    }
    sol.cam = cam;

    // ------------------------------------------------------------------ report: the cast
    report.push(format!("- cast ({}), placed by the middle of the base, in metres, Z up:", sol.actors.len()));
    for a in &sol.actors {
        let clips = if a.asset.clips.is_empty() { "no clips".to_string() } else { format!("clips: {}", a.asset.clips.iter().map(|c| format!("{} {}", c.name, secs(c.dur as f64))).collect::<Vec<_>>().join(", ")) };
        report.push(format!("  - {} = {}: {:.2} x {:.2} x {:.2} m at {}{}; {clips}", a.id, a.model, a.size[0], a.size[1], a.size[2], p3(a.pos[0]), if a.yaw[0].abs() > 1e-6 { format!(", turned {:.0} deg", a.yaw[0].to_degrees()) } else { String::new() }));
    }
    crate::check::measure(&mut sol, &shot_desc, &shot_actions, d, &mut report);
    sol.report = report;
    Some(sol)
}
