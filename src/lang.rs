//! What a script says, checked step by step and turned into a scene, its shots and a film.
//! Nothing here touches a model file: every mistake found here costs microseconds to report.

use crate::library::nearest;
use crate::math::Ease;
use crate::parser::{Call, Expr, Stmt};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Start,
    Scene,
    Shot,
}

pub struct Op {
    pub name: &'static str,
    pub input: Kind,
    pub pos: &'static [&'static str],
    pub kw: &'static [&'static str],
}

pub const OPS: &[Op] = &[
    Op { name: "scene", input: Kind::Start, pos: &[], kw: &["ground"] },
    Op { name: "add", input: Kind::Scene, pos: &["id", "model"], kw: &["at", "left_of", "right_of", "in_front_of", "behind", "on", "gap", "shift", "turn", "facing", "front", "scale", "playing", "file"] },
    Op { name: "shot", input: Kind::Start, pos: &["dur"], kw: &["name"] },
    Op { name: "cam", input: Kind::Shot, pos: &[], kw: &["on", "from", "az", "el", "height", "fill", "dist", "frame", "follow", "lag", "blend", "arc"] },
    Op { name: "orbit", input: Kind::Shot, pos: &["deg"], kw: &["at", "dur", "ease"] },
    Op { name: "push", input: Kind::Shot, pos: &["by"], kw: &["at", "dur", "ease"] },
    Op { name: "rise", input: Kind::Shot, pos: &["by"], kw: &["at", "dur", "ease"] },
    Op { name: "move", input: Kind::Shot, pos: &["id"], kw: &["to", "by", "left_of", "right_of", "in_front_of", "behind", "on", "gap", "shift", "via", "at", "dur", "ease"] },
    Op { name: "turn", input: Kind::Shot, pos: &["id"], kw: &["by", "to", "toward", "at", "dur", "ease"] },
    Op { name: "play", input: Kind::Shot, pos: &["id", "clip"], kw: &["at", "speed", "loop"] },
    Op { name: "film", input: Kind::Scene, pos: &["shots"], kw: &["fps", "lens", "aspect"] },
];

#[derive(Clone, Debug, Default)]
pub struct Rel {
    /// -1 left of, +1 right of.
    pub x: Option<(i8, String)>,
    /// -1 in front of, +1 behind.
    pub y: Option<(i8, String)>,
    pub on: Option<String>,
    pub gap: Option<f64>,
    pub shift: [f64; 3],
}

impl Rel {
    pub fn any(&self) -> bool {
        self.x.is_some() || self.y.is_some() || self.on.is_some()
    }
    pub fn names(&self) -> Vec<&str> {
        [self.x.as_ref().map(|x| x.1.as_str()), self.y.as_ref().map(|y| y.1.as_str()), self.on.as_deref()].into_iter().flatten().collect()
    }
}

#[derive(Clone, Debug)]
pub struct ActorDef {
    pub id: String,
    pub model: String,
    pub file: Option<String>,
    pub at: Option<Vec<f64>>,
    pub rel: Rel,
    pub turn: Option<f64>,
    pub facing: Option<String>,
    /// The direction the model's front points, as an angle in the ground plane (radians from +x).
    pub front: f64,
    pub scale: f64,
    pub playing: Option<String>,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct SceneDef {
    /// Side of the floor in metres; 0 for none, negative to size it from what stands on it.
    pub ground: f64,
    pub actors: Vec<ActorDef>,
}

#[derive(Clone, Debug)]
pub enum Subject {
    Actors(Vec<String>),
    Point([f64; 3]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Follow {
    Lock,
    Aim,
    Ride,
}

#[derive(Clone, Debug)]
pub struct CamDef {
    pub on: Subject,
    pub from_pos: Option<[f64; 3]>,
    pub from_word: Option<String>,
    pub az: f64,
    pub el: Option<f64>,
    pub height: Option<f64>,
    pub fill: Option<f64>,
    pub dist: Option<f64>,
    pub frame: (f64, f64),
    pub follow: Follow,
    pub lag: f64,
    pub blend: f64,
    /// How far the camera swings back in the middle of a glide, as a share of the way it travels.
    pub arc: f64,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct Timed {
    pub at: f64,
    pub dur: Option<f64>,
    pub ease: Ease,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CamKind {
    Orbit,
    Push,
    Rise,
}

#[derive(Clone, Debug)]
pub struct CamMove {
    pub kind: CamKind,
    pub amount: f64,
    pub t: Timed,
}

#[derive(Clone, Debug)]
pub struct MoveDef {
    pub id: String,
    pub to: Option<Vec<f64>>,
    pub by: Option<Vec<f64>>,
    pub rel: Rel,
    pub via: Vec<Vec<f64>>,
    pub t: Timed,
}

#[derive(Clone, Debug)]
pub struct TurnDef {
    pub id: String,
    pub by: Option<f64>,
    pub to: Option<f64>,
    pub toward: Option<String>,
    pub t: Timed,
}

#[derive(Clone, Debug)]
pub struct PlayDef {
    pub id: String,
    pub clip: String,
    pub at: f64,
    pub speed: f64,
    pub looped: bool,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct ShotDef {
    pub dur: f64,
    pub name: Option<String>,
    pub cam: Option<CamDef>,
    pub cam_moves: Vec<CamMove>,
    pub moves: Vec<MoveDef>,
    pub turns: Vec<TurnDef>,
    pub plays: Vec<PlayDef>,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct FilmDef {
    pub scene: SceneDef,
    pub shots: Vec<ShotDef>,
    pub fps: f64,
    pub lens: f64,
    pub aspect: f64,
    /// True when the script ends in a scene, not a film: a layout to look at, nothing moving.
    pub layout: bool,
}

#[derive(Clone, Debug)]
pub enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
    Vec(Vec<f64>),
    List(Vec<Val>),
    Scene(SceneDef),
    Shot(ShotDef),
    Film(FilmDef),
}

fn show(v: &Val) -> String {
    match v {
        Val::Num(n) => format!("{n}"),
        Val::Str(s) => format!("\"{s}\""),
        Val::Bool(b) => b.to_string(),
        Val::Vec(v) => format!("({})", v.iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(", ")),
        Val::List(l) => format!("a list of {}", l.len()),
        Val::Scene(_) => "a scene".into(),
        Val::Shot(_) => "a shot".into(),
        Val::Film(_) => "a film".into(),
    }
}

struct Args {
    op: &'static str,
    line: usize,
    v: Vec<(String, Val)>,
}

impl Args {
    fn get(&self, k: &str) -> Option<&Val> {
        self.v.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    fn bad<T>(&self, k: &str, want: &str) -> Result<T, String> {
        Err(format!("line {}: {}({k}=...) must be {want}; found {}", self.line, self.op, self.get(k).map(show).unwrap_or_default()))
    }
    fn err<T>(&self, msg: impl AsRef<str>) -> Result<T, String> {
        Err(format!("line {}: {}(): {}", self.line, self.op, msg.as_ref()))
    }
    fn num(&self, k: &str) -> Result<Option<f64>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Val::Num(n)) if n.is_finite() => Ok(Some(*n)),
            Some(_) => self.bad(k, "a number"),
        }
    }
    fn str(&self, k: &str) -> Result<Option<String>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Val::Str(s)) => Ok(Some(s.clone())),
            Some(_) => self.bad(k, "a name in quotes"),
        }
    }
    fn bool(&self, k: &str) -> Result<Option<bool>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Val::Bool(b)) => Ok(Some(*b)),
            Some(_) => self.bad(k, "true or false"),
        }
    }
    /// A point: (x, y) or (x, y, z).
    fn point(&self, k: &str, sizes: &[usize]) -> Result<Option<Vec<f64>>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Val::Vec(v)) if sizes.contains(&v.len()) && v.iter().all(|x| x.is_finite()) => Ok(Some(v.clone())),
            Some(_) => self.bad(k, if sizes == [3] { "a point (x, y, z)" } else if sizes == [2] { "a pair (a, b)" } else { "a point (x, y) or (x, y, z)" }),
        }
    }
    fn need_num(&self, k: &str) -> Result<f64, String> {
        self.num(k)?.ok_or_else(|| format!("line {}: {}() needs {k}", self.line, self.op))
    }
    fn need_str(&self, k: &str) -> Result<String, String> {
        self.str(k)?.ok_or_else(|| format!("line {}: {}() needs {k}", self.line, self.op))
    }
    fn rel(&self) -> Result<Rel, String> {
        let mut r = Rel::default();
        for (k, side) in [("left_of", -1i8), ("right_of", 1)] {
            if let Some(n) = self.str(k)? {
                if r.x.is_some() {
                    return self.err("left_of and right_of cannot both be given");
                }
                r.x = Some((side, n));
            }
        }
        for (k, side) in [("in_front_of", -1i8), ("behind", 1)] {
            if let Some(n) = self.str(k)? {
                if r.y.is_some() {
                    return self.err("in_front_of and behind cannot both be given");
                }
                r.y = Some((side, n));
            }
        }
        r.on = self.str("on")?;
        r.gap = self.num("gap")?;
        if r.gap.is_some_and(|g| g < 0.0) {
            return self.err("gap cannot be negative (things would overlap)");
        }
        if let Some(s) = self.point("shift", &[2, 3])? {
            r.shift = [s[0], s[1], *s.get(2).unwrap_or(&0.0)];
        }
        if !r.any() && (r.gap.is_some() || self.has("shift")) {
            return self.err("gap and shift go with left_of, right_of, in_front_of, behind or on");
        }
        Ok(r)
    }
    fn timed(&self) -> Result<Timed, String> {
        let at = self.num("at")?.unwrap_or(0.0);
        let dur = self.num("dur")?;
        if at < 0.0 {
            return self.err("at cannot be negative: it counts from the start of the shot");
        }
        if dur.is_some_and(|d| d <= 0.0) {
            return self.err("dur must be more than 0");
        }
        let ease = match self.str("ease")?.as_deref() {
            None | Some("smooth") => Ease::Smooth,
            Some("linear") => Ease::Linear,
            Some("in") => Ease::In,
            Some("out") => Ease::Out,
            Some(o) => return self.err(format!("ease=\"{o}\" is not an easing (smooth, linear, in, out)")),
        };
        Ok(Timed { at, dur, ease, line: self.line })
    }
}

/// What other tools call an option, mapped to Scena's name for it.
fn known_as(op: &str, k: &str) -> Option<&'static str> {
    Some(match (op, k.to_lowercase().as_str()) {
        ("cam", "target" | "look_at" | "lookat" | "subject" | "track" | "tracking" | "at") => "on",
        ("cam", "zoom" | "size" | "framing") => "fill",
        ("cam", "distance" | "radius") => "dist",
        ("cam", "angle" | "azimuth" | "yaw" | "side") => "az",
        ("cam", "elevation" | "pitch" | "tilt") => "el",
        ("cam", "mode" | "tracking_mode") => "follow",
        ("cam", "smooth" | "smoothing" | "damping" | "delay") => "lag",
        ("cam", "transition" | "ease" | "dur") => "blend",
        ("cam", "position" | "pos") => "from",
        ("cam", "offset") => "frame",
        ("add", "position" | "pos" | "location") => "at",
        ("add", "rotation" | "rot" | "yaw" | "angle") => "turn",
        ("add", "look_at" | "face" | "toward") => "facing",
        ("add", "size") => "scale",
        ("add", "anim" | "animation" | "clip" | "play") => "playing",
        ("add", "next_to" | "beside") => "right_of",
        ("add", "above" | "on_top_of") => "on",
        ("add", "distance" | "spacing" | "margin") => "gap",
        ("add", "offset") => "shift",
        ("move", "position" | "pos" | "target") => "to",
        ("move", "offset" | "delta") => "by",
        ("move", "path" | "through" | "waypoints") => "via",
        ("turn", "angle" | "deg" | "degrees") => "by",
        ("turn", "facing" | "look_at" | "face") => "toward",
        ("play", "animation" | "anim" | "name") => "clip",
        ("play", "repeat" | "looping") => "loop",
        ("play", "rate") => "speed",
        (_, "start" | "time" | "t" | "delay" | "when") => "at",
        (_, "duration" | "length" | "over" | "for") => "dur",
        (_, "easing" | "curve" | "interp") => "ease",
        ("shot", "seconds") => "dur",
        ("shot", "label" | "title") => "name",
        ("film", "focal" | "focal_length" | "fov") => "lens",
        ("film", "ratio" | "format") => "aspect",
        ("film", "framerate" | "frame_rate") => "fps",
        ("scene", "floor" | "size") => "ground",
        _ => return None,
    })
}

fn op_named(name: &str) -> Option<&'static Op> {
    OPS.iter().find(|o| o.name == name)
}

fn eval(e: &Expr, env: &HashMap<String, (Val, usize)>) -> Result<Val, String> {
    Ok(match e {
        Expr::Num(n) => Val::Num(*n),
        Expr::Str(s) => Val::Str(s.clone()),
        Expr::Bool(b) => Val::Bool(*b),
        Expr::Ident(s, line) => match env.get(s) {
            Some((v, _)) => v.clone(),
            None => {
                let near = nearest(s, env.keys().map(|k| k.as_str()), 2);
                return Err(format!(
                    "line {line}: '{s}' is not a line defined above{}. A name or option goes in quotes, as in \"{s}\"",
                    if near.is_empty() { String::new() } else { format!(" (did you mean {}?)", near.join(" or ")) }
                ));
            }
        },
        Expr::Tuple(items) => {
            let mut v = Vec::new();
            for i in items {
                match eval(i, env)? {
                    Val::Num(n) => v.push(n),
                    other => return Err(format!("a point such as (1, 2, 0) holds numbers only; found {}", show(&other))),
                }
            }
            Val::Vec(v)
        }
        Expr::List(items) => Val::List(items.iter().map(|i| eval(i, env)).collect::<Result<_, _>>()?),
        Expr::Call(c) => apply(c, None, env)?,
    })
}

fn apply(c: &Call, input: Option<Val>, env: &HashMap<String, (Val, usize)>) -> Result<Val, String> {
    let Some(op) = op_named(&c.name) else {
        let near = nearest(&c.name, OPS.iter().map(|o| o.name), 2);
        return Err(format!(
            "line {}: there is no step called {}(){}. The steps are: {}",
            c.line,
            c.name,
            if near.is_empty() { String::new() } else { format!(" (did you mean {}?)", near.iter().map(|n| format!("{n}()")).collect::<Vec<_>>().join(" or ")) },
            OPS.iter().map(|o| o.name).collect::<Vec<_>>().join(", ")
        ));
    };
    // Bind what was written to the step's own names; refuse anything it does not read.
    if c.pos.len() > op.pos.len() {
        return Err(format!("line {}: {}() takes {} plain value{} ({}) and the rest by name; {} were given", c.line, op.name, op.pos.len(), if op.pos.len() == 1 { "" } else { "s" }, op.pos.join(", "), c.pos.len()));
    }
    let mut a = Args { op: op.name, line: c.line, v: Vec::new() };
    for (i, e) in c.pos.iter().enumerate() {
        a.v.push((op.pos[i].to_string(), eval(e, env)?));
    }
    for (k, e) in &c.kw {
        if !op.kw.contains(&k.as_str()) && !op.pos.contains(&k.as_str()) {
            let all: Vec<&str> = op.pos.iter().chain(op.kw.iter()).copied().collect();
            let near = known_as(op.name, k).filter(|n| all.contains(n)).or_else(|| nearest(k, all.iter().copied(), 1).first().copied());
            return Err(format!("line {}: {}() does not read '{k}'{}. It reads: {}", c.line, op.name, near.map(|n| format!(" (did you mean '{n}'?)")).unwrap_or_default(), all.join(", ")));
        }
        if a.has(k) {
            return Err(format!("line {}: {}() is given '{k}' twice", c.line, op.name));
        }
        a.v.push((k.clone(), eval(e, env)?));
    }
    match (op.input, &input) {
        (Kind::Start, Some(_)) => return Err(format!("line {}: {}() starts a line; it cannot come after '|'", c.line, op.name)),
        (Kind::Scene, Some(Val::Scene(_))) | (Kind::Shot, Some(Val::Shot(_))) | (Kind::Start, None) => {}
        (Kind::Scene, other) => {
            return Err(format!("line {}: {}() goes after a scene, as in `scene() | {}(...)`{}", c.line, op.name, op.name, other.as_ref().map(|o| format!("; here it follows {}", show(o))).unwrap_or_default()))
        }
        (Kind::Shot, other) => {
            return Err(format!("line {}: {}() goes after a shot, as in `shot(3) | {}(...)`{}", c.line, op.name, op.name, other.as_ref().map(|o| format!("; here it follows {}", show(o))).unwrap_or_default()))
        }
    }

    match (op.name, input) {
        ("scene", _) => {
            let ground = match a.get("ground") {
                None => -1.0,
                Some(Val::Bool(false)) => 0.0,
                Some(Val::Bool(true)) => -1.0,
                Some(Val::Num(n)) if *n > 0.0 => *n,
                Some(_) => return a.bad("ground", "the floor's side in metres, or false for no floor"),
            };
            Ok(Val::Scene(SceneDef { ground, actors: Vec::new() }))
        }
        ("add", Some(Val::Scene(mut s))) => {
            let id = a.need_str("id")?;
            if id.is_empty() || !id.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
                return a.err(format!("the name \"{id}\" may hold letters, digits and _ only"));
            }
            if s.actors.iter().any(|x| x.id == id) {
                return a.err(format!("the scene already has something called \"{id}\"; give each thing its own name"));
            }
            let rel = a.rel()?;
            let at = a.point("at", &[2, 3])?;
            if at.is_some() && rel.any() {
                return a.err("give either at=(x, y) or a place beside something (left_of, right_of, in_front_of, behind, on), not both");
            }
            for n in rel.names() {
                if !s.actors.iter().any(|x| x.id == n) {
                    let near = nearest(n, s.actors.iter().map(|x| x.id.as_str()), 1);
                    return a.err(format!("\"{n}\" is not in the scene yet{}. Add it on an earlier step", near.first().map(|n| format!(" (did you mean \"{n}\"?)")).unwrap_or_default()));
                }
            }
            let facing = a.str("facing")?;
            if facing.is_some() && a.has("turn") {
                return a.err("give either turn (degrees) or facing (a thing to face), not both");
            }
            if let Some(f) = &facing {
                if !s.actors.iter().any(|x| x.id == *f) {
                    return a.err(format!("facing=\"{f}\": that is not in the scene yet"));
                }
            }
            let front = match a.str("front")?.as_deref() {
                None | Some("-y") => -std::f64::consts::FRAC_PI_2,
                Some("+y") | Some("y") => std::f64::consts::FRAC_PI_2,
                Some("+x") | Some("x") => 0.0,
                Some("-x") => std::f64::consts::PI,
                Some(o) => return a.err(format!("front=\"{o}\" must be \"-y\" (the default), \"+y\", \"+x\" or \"-x\": the way the model itself faces")),
            };
            let scale = a.num("scale")?.unwrap_or(1.0);
            if scale <= 0.0 {
                return a.err("scale must be more than 0");
            }
            s.actors.push(ActorDef { id, model: a.need_str("model")?, file: a.str("file")?, at, rel, turn: a.num("turn")?, facing, front, scale, playing: a.str("playing")?, line: c.line });
            Ok(Val::Scene(s))
        }
        ("shot", _) => {
            let dur = a.need_num("dur")?;
            if dur <= 0.0 || dur > 600.0 {
                return a.err("a shot lasts more than 0 and at most 600 seconds");
            }
            Ok(Val::Shot(ShotDef { dur, name: a.str("name")?, cam: None, cam_moves: Vec::new(), moves: Vec::new(), turns: Vec::new(), plays: Vec::new(), line: c.line }))
        }
        ("cam", Some(Val::Shot(mut s))) => {
            if s.cam.is_some() {
                return a.err("this shot already has a cam(). One shot, one camera set-up; start a new shot() for the next");
            }
            let on = match a.get("on") {
                Some(Val::Str(n)) => Subject::Actors(vec![n.clone()]),
                Some(Val::List(l)) if !l.is_empty() && l.iter().all(|x| matches!(x, Val::Str(_))) => Subject::Actors(l.iter().map(|x| if let Val::Str(n) = x { n.clone() } else { String::new() }).collect()),
                Some(Val::Vec(v)) if v.len() == 3 => Subject::Point([v[0], v[1], v[2]]),
                None => return a.err("needs on: what the camera looks at (a name, a list of names, or a point)"),
                Some(_) => return a.bad("on", "a name, a list of names such as [\"a\", \"b\"], or a point (x, y, z)"),
            };
            let (mut az, mut el_word, mut from_pos, mut from_word) = (None, None, None, None);
            match a.get("from") {
                None => {}
                Some(Val::Str(w)) => {
                    let d = match w.as_str() {
                        "front" => 0.0,
                        "front_right" => 45.0,
                        "right" => 90.0,
                        "back_right" => 135.0,
                        "back" => 180.0,
                        "back_left" => -135.0,
                        "left" => -90.0,
                        "front_left" => -45.0,
                        "top" => {
                            el_word = Some(89.0);
                            0.0
                        }
                        o => return a.err(format!("from=\"{o}\" is not a side (front, front_right, right, back_right, back, back_left, left, front_left, top). Or give a point: from=(x, y, z)")),
                    };
                    az = Some(d);
                    from_word = Some(w.clone());
                }
                Some(Val::Vec(v)) if v.len() == 3 => from_pos = Some([v[0], v[1], v[2]]),
                Some(_) => return a.bad("from", "a side such as \"front_left\" or a point (x, y, z)"),
            }
            if let Some(d) = a.num("az")? {
                if az.is_some() || from_pos.is_some() {
                    return a.err("give either from or az, not both");
                }
                az = Some(d);
            }
            let (el, height, fill, dist) = (a.num("el")?, a.num("height")?, a.num("fill")?, a.num("dist")?);
            if from_pos.is_some() && (el.is_some() || height.is_some() || fill.is_some() || dist.is_some()) {
                return a.err("from=(x, y, z) already says where the camera stands; drop el, height, fill and dist");
            }
            if el.is_some() && height.is_some() {
                return a.err("give either el (degrees above level) or height (metres), not both");
            }
            if fill.is_some() && dist.is_some() {
                return a.err("give either fill (share of the picture) or dist (metres), not both");
            }
            if fill.is_some_and(|f| !(0.02..=4.0).contains(&f)) {
                return a.err("fill is the share of the picture's height the subject takes: between 0.02 and 4 (0.6 is a full view, 1.5 a close-up)");
            }
            if dist.is_some_and(|d| d <= 0.0) {
                return a.err("dist must be more than 0");
            }
            if el.is_some_and(|e| !(-89.0..=89.0).contains(&e)) {
                return a.err("el is between -89 and 89 degrees");
            }
            let frame = match a.get("frame") {
                None => (0.5, 0.5),
                Some(Val::Str(w)) => match w.as_str() {
                    "center" | "centre" => (0.5, 0.5),
                    "left" => (1.0 / 3.0, 0.5),
                    "right" => (2.0 / 3.0, 0.5),
                    "high" => (0.5, 1.0 / 3.0),
                    "low" => (0.5, 2.0 / 3.0),
                    o => return a.err(format!("frame=\"{o}\" is not a place in the picture (center, left, right, high, low). Or give (u, v), each 0 to 1 from the top left")),
                },
                Some(Val::Vec(v)) if v.len() == 2 && v.iter().all(|x| (0.0..=1.0).contains(x)) => (v[0], v[1]),
                Some(_) => return a.bad("frame", "a place such as \"left\", or (u, v) with each from 0 to 1"),
            };
            let follow = match a.str("follow")?.as_deref() {
                None | Some("aim") => Follow::Aim,
                Some("lock") => Follow::Lock,
                Some("ride") => Follow::Ride,
                Some(o) => return a.err(format!("follow=\"{o}\" must be \"aim\" (stand still, turn to keep the subject framed), \"ride\" (travel with it) or \"lock\" (do not move at all)")),
            };
            let lag = a.num("lag")?.unwrap_or(0.25);
            let blend = a.num("blend")?.unwrap_or(0.0);
            let arc = a.num("arc")?.unwrap_or(0.0);
            if lag < 0.0 || blend < 0.0 || arc < 0.0 {
                return a.err("lag, blend and arc cannot be negative");
            }
            if arc > 0.0 && blend <= 0.0 {
                return a.err("arc= shapes a glide: give blend= (seconds) as well, or there is no glide to shape");
            }
            s.cam = Some(CamDef { on, from_pos, from_word, az: az.unwrap_or(30.0), el: el.or(el_word), height, fill, dist, frame, follow, lag, blend, arc, line: c.line });
            Ok(Val::Shot(s))
        }
        (name @ ("orbit" | "push" | "rise"), Some(Val::Shot(mut s))) => {
            let (kind, key) = match name {
                "orbit" => (CamKind::Orbit, "deg"),
                "push" => (CamKind::Push, "by"),
                _ => (CamKind::Rise, "by"),
            };
            let amount = a.need_num(key)?;
            if kind == CamKind::Push && amount >= 1.0 {
                return a.err("push(by) is the share of the distance to close: 0.5 halves it, -0.5 backs off by half. 1 or more would reach the subject");
            }
            if amount == 0.0 {
                return a.err("an amount of 0 moves nothing");
            }
            s.cam_moves.push(CamMove { kind, amount, t: a.timed()? });
            Ok(Val::Shot(s))
        }
        ("move", Some(Val::Shot(mut s))) => {
            let (to, by, rel) = (a.point("to", &[2, 3])?, a.point("by", &[2, 3])?, a.rel()?);
            if [to.is_some(), by.is_some(), rel.any()].iter().filter(|x| **x).count() != 1 {
                return a.err("say where it goes in exactly one way: to=(x, y), by=(dx, dy), or beside something (left_of, right_of, in_front_of, behind, on)");
            }
            let via = match a.get("via") {
                None => Vec::new(),
                Some(Val::List(l)) if l.iter().all(|p| matches!(p, Val::Vec(v) if v.len() == 2 || v.len() == 3)) => l.iter().map(|p| if let Val::Vec(v) = p { v.clone() } else { Vec::new() }).collect(),
                Some(_) => return a.bad("via", "a list of points to pass through, such as [(1, 0), (2, 1)]"),
            };
            s.moves.push(MoveDef { id: a.need_str("id")?, to, by, rel, via, t: a.timed()? });
            Ok(Val::Shot(s))
        }
        ("turn", Some(Val::Shot(mut s))) => {
            let (by, to, toward) = (a.num("by")?, a.num("to")?, a.str("toward")?);
            if [by.is_some(), to.is_some(), toward.is_some()].iter().filter(|x| **x).count() != 1 {
                return a.err("say how far in exactly one way: by=degrees, to=degrees, or toward=\"name\"");
            }
            s.turns.push(TurnDef { id: a.need_str("id")?, by, to, toward, t: a.timed()? });
            Ok(Val::Shot(s))
        }
        ("play", Some(Val::Shot(mut s))) => {
            let (at, speed) = (a.num("at")?.unwrap_or(0.0), a.num("speed")?.unwrap_or(1.0));
            if at < 0.0 {
                return a.err("at cannot be negative: it counts from the start of the shot");
            }
            if speed <= 0.0 {
                return a.err("speed must be more than 0 (1 is the clip as made, 2 is twice as fast)");
            }
            s.plays.push(PlayDef { id: a.need_str("id")?, clip: a.need_str("clip")?, at, speed, looped: a.bool("loop")?.unwrap_or(false), line: c.line });
            Ok(Val::Shot(s))
        }
        ("film", Some(Val::Scene(scene))) => {
            let shots: Vec<ShotDef> = match a.get("shots") {
                Some(Val::Shot(s)) => vec![s.clone()],
                Some(Val::List(l)) if !l.is_empty() && l.iter().all(|x| matches!(x, Val::Shot(_))) => l.iter().map(|x| if let Val::Shot(s) = x { s.clone() } else { unreachable!() }).collect(),
                None => return a.err("needs its shots: film([first, second])"),
                Some(_) => return a.bad("shots", "a list of shots, such as [wide, close]"),
            };
            let fps = a.num("fps")?.unwrap_or(30.0);
            if !(1.0..=120.0).contains(&fps) || fps.fract() != 0.0 {
                return a.err("fps is a whole number from 1 to 120");
            }
            let lens = a.num("lens")?.unwrap_or(35.0);
            if !(8.0..=400.0).contains(&lens) {
                return a.err("lens is the focal length in millimetres on a full-frame camera: 8 to 400 (24 is wide, 35 normal, 85 a portrait lens)");
            }
            let aspect = match a.get("aspect") {
                None => 16.0 / 9.0,
                Some(Val::Num(n)) if (0.3..=4.0).contains(n) => *n,
                Some(Val::Str(t)) => {
                    let parts: Vec<f64> = t.split(':').filter_map(|p| p.trim().parse().ok()).collect();
                    if parts.len() == 2 && parts[1] > 0.0 && (0.3..=4.0).contains(&(parts[0] / parts[1])) {
                        parts[0] / parts[1]
                    } else {
                        return a.bad("aspect", "a shape such as \"16:9\", \"9:16\" or \"1:1\"");
                    }
                }
                Some(_) => return a.bad("aspect", "a shape such as \"16:9\", \"9:16\" or \"1:1\""),
            };
            if scene.actors.is_empty() {
                return a.err("the scene is empty: add() something to film");
            }
            Ok(Val::Film(FilmDef { scene, shots, fps, lens, aspect, layout: false }))
        }
        _ => unreachable!(),
    }
}

/// Run a parsed script. The last line is what gets built: a film, or a scene on its own (a layout).
pub fn run(stmts: &[Stmt]) -> Result<FilmDef, String> {
    let mut env: HashMap<String, (Val, usize)> = HashMap::new();
    let mut last = None;
    for st in stmts {
        if let Some((_, line)) = env.get(&st.name) {
            return Err(format!("line {}: '{}' is already defined on line {line}; give this line another name", st.line, st.name));
        }
        if op_named(&st.name).is_some() {
            return Err(format!("line {}: '{}' is the name of a step; give this line another name", st.line, st.name));
        }
        let mut v = eval(&st.head, &env)?;
        for step in &st.steps {
            v = apply(step, Some(v), &env)?;
        }
        env.insert(st.name.clone(), (v.clone(), st.line));
        last = Some((v, st.line));
    }
    match last {
        Some((Val::Film(f), _)) => Ok(f),
        Some((Val::Scene(scene), line)) => {
            if scene.actors.is_empty() {
                return Err(format!("line {line}: the scene is empty: add() something to it"));
            }
            Ok(FilmDef { scene, shots: Vec::new(), fps: 30.0, lens: 35.0, aspect: 16.0 / 9.0, layout: true })
        }
        Some((v, line)) => Err(format!("line {line}: the last line is what gets built, and it must be a film (`set | film([shots])`) or a scene; this one is {}", show(&v))),
        None => Err("the script is empty".into()),
    }
}
