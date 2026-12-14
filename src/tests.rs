//! End-to-end tests on a box model made here, so they need no library and no Blender.

use crate::gltf::Glb;
use crate::json::Json;
use crate::library::{Library, Store};
use crate::solve::Sev;
use std::path::{Path, PathBuf};

fn nums(v: &[f64]) -> Json {
    Json::Arr(v.iter().map(|x| Json::Num(*x)).collect())
}

/// A box standing on the floor (glTF: Y up), with one clip, "lift", that raises it half a metre.
fn box_glb(path: &Path, w: f32, d: f32, h: f32) {
    let mut g = Glb { json: Json::obj(vec![("asset", Json::obj(vec![("version", Json::Str("2.0".into()))]))]), bin: Vec::new() };
    let mut pos: Vec<f32> = Vec::new();
    for c in 0..8 {
        pos.extend([if c & 1 == 0 { -w / 2.0 } else { w / 2.0 }, if c & 2 == 0 { 0.0 } else { h }, if c & 4 == 0 { -d / 2.0 } else { d / 2.0 }]);
    }
    let idx: [u32; 36] = [0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
    let bytes = |f: &[f32]| f.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let v_pos = g.add_view(&bytes(&pos));
    let v_idx = g.add_view(&idx.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
    let v_t = g.add_view(&bytes(&[0.0, 1.0]));
    let v_v = g.add_view(&bytes(&[0.0, 0.0, 0.0, 0.0, 0.5, 0.0]));
    let acc = |view: usize, ctype: f64, count: f64, kind: &str| Json::obj(vec![("bufferView", Json::Num(view as f64)), ("componentType", Json::Num(ctype)), ("count", Json::Num(count)), ("type", Json::Str(kind.into()))]);
    let mut a_pos = acc(v_pos, 5126.0, 8.0, "VEC3");
    a_pos.set("min", nums(&[-w as f64 / 2.0, 0.0, -d as f64 / 2.0]));
    a_pos.set("max", nums(&[w as f64 / 2.0, h as f64, d as f64 / 2.0]));
    g.json.set("accessors", Json::Arr(vec![a_pos, acc(v_idx, 5125.0, 36.0, "SCALAR"), acc(v_t, 5126.0, 2.0, "SCALAR"), acc(v_v, 5126.0, 2.0, "VEC3")]));
    g.json.set("meshes", Json::Arr(vec![Json::obj(vec![("primitives", Json::Arr(vec![Json::obj(vec![("attributes", Json::obj(vec![("POSITION", Json::Num(0.0))])), ("indices", Json::Num(1.0))])]))])]));
    g.json.set("nodes", Json::Arr(vec![Json::obj(vec![("name", Json::Str("Box".into())), ("mesh", Json::Num(0.0))])]));
    g.json.set("scenes", Json::Arr(vec![Json::obj(vec![("nodes", nums(&[0.0]))])]));
    g.json.set("scene", Json::Num(0.0));
    g.json.set(
        "animations",
        Json::Arr(vec![Json::obj(vec![
            ("name", Json::Str("lift".into())),
            ("samplers", Json::Arr(vec![Json::obj(vec![("input", Json::Num(2.0)), ("output", Json::Num(3.0)), ("interpolation", Json::Str("LINEAR".into()))])])),
            ("channels", Json::Arr(vec![Json::obj(vec![("sampler", Json::Num(0.0)), ("target", Json::obj(vec![("node", Json::Num(0.0)), ("path", Json::Str("translation".into()))]))])])),
        ])]),
    );
    crate::gltf::write(path, &g).unwrap();
}

/// A folder of its own for one test, holding box.glb (1 x 0.6 x 0.8 m).
fn stage(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("scena_test_{}_{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    box_glb(&dir.join("box.glb"), 1.0, 0.6, 0.8);
    dir
}

fn run(dir: &Path, src: &str) -> crate::engine::Outcome {
    crate::engine::run(src, dir, &mut Store::new(Library::default(), None))
}

fn codes(o: &crate::engine::Outcome, sev: Sev) -> Vec<&'static str> {
    o.diags.0.iter().filter(|d| d.sev == sev).map(|d| d.code).collect()
}

const SET: &str = "set = scene() | add(\"a\", \"box.glb\")\n";

#[test]
fn the_camera_keeps_a_moving_subject_in_the_picture() {
    let dir = stage("track");
    for follow in ["aim", "ride"] {
        let o = run(&dir, &format!("{SET}s = shot(4) | cam(on=\"a\", from=\"front\", follow=\"{follow}\") | move(\"a\", by=(8, 3))\nout = set | film([s])"));
        assert_eq!(o.status, "OK", "{}", o.text());
        let sol = o.sol.unwrap();
        // The subject's middle stays inside the picture on every frame.
        for i in 0..=sol.frames {
            let (u, v, _) = sol.project(&sol.cam[i], sol.actors[0].centre(i)).expect("in front of the camera");
            assert!((0.2..=0.8).contains(&u) && (0.2..=0.8).contains(&v), "{follow}: frame {i} at ({u:.2}, {v:.2})");
        }
        assert!((sol.actors[0].pos[sol.frames][0] - 8.0).abs() < 1e-9);
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_locked_camera_that_loses_its_subject_is_refused() {
    let dir = stage("lock");
    let o = run(&dir, &format!("{SET}s = shot(4) | cam(on=\"a\", from=\"front\", follow=\"lock\") | move(\"a\", by=(8, 0))\nout = set | film([s])"));
    assert_eq!(o.status, "REFUSED", "{}", o.text());
    assert_eq!(o.exit(), 3);
    assert!(codes(&o, Sev::Error).contains(&"out_of_frame"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn fill_is_the_share_of_the_picture_that_is_measured() {
    let dir = stage("fill");
    for (fill, aspect) in [(0.5, "16:9"), (0.3, "16:9"), (0.6, "9:16")] {
        let o = run(&dir, &format!("{SET}s = shot(1) | cam(on=\"a\", from=\"front_left\", fill={fill})\nout = set | film([s], aspect=\"{aspect}\")"));
        assert_eq!(o.status, "OK", "{}", o.text());
        let sol = o.sol.unwrap();
        let a = &sol.actors[0];
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for c in 0..8 {
            let l = [if c & 1 == 0 { -0.5 } else { 0.5 }, if c & 2 == 0 { -0.3 } else { 0.3 }, if c & 4 == 0 { 0.0 } else { 0.8 }];
            let (u, v, _) = sol.project(&sol.cam[0], a.world(0, l)).unwrap();
            lo = [lo[0].min(u), lo[1].min(v)];
            hi = [hi[0].max(u), hi[1].max(v)];
        }
        let share = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        assert!((share - fill).abs() < 0.005, "asked {fill}, measured {share:.3} at {aspect}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn things_are_placed_beside_each_other_by_their_sizes() {
    let dir = stage("place");
    let o = run(&dir, "set = scene() | add(\"a\", \"box.glb\") | add(\"b\", \"box.glb\", right_of=\"a\", gap=0.25) | add(\"c\", \"box.glb\", behind=\"a\", turn=90) | add(\"d\", \"box.glb\", on=\"b\")");
    assert_eq!(o.status, "OK", "{}", o.text());
    let sol = o.sol.unwrap();
    let p = |i: usize| sol.actors[i].pos[0];
    assert!((p(1)[0] - 1.25).abs() < 1e-6 && p(1)[1].abs() < 1e-6, "b at {:?}", p(1));
    // c is turned a quarter, so its 1 m side lies along y: 0.3 + 0.1 + 0.5.
    assert!((p(2)[1] - 0.9).abs() < 1e-6, "c at {:?}", p(2));
    assert!((p(3)[2] - 0.8).abs() < 1e-6 && (p(3)[0] - 1.25).abs() < 1e-6, "d at {:?}", p(3));
    // Standing in the same place is refused.
    let o = run(&dir, "set = scene() | add(\"a\", \"box.glb\") | add(\"b\", \"box.glb\", at=(0.4, 0))");
    assert!(codes(&o, Sev::Error).contains(&"overlap"), "{}", o.text());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn nothing_unknown_is_let_through() {
    let dir = stage("unknown");
    let cases = [
        ("s = shot(2) | cam(on=\"a\", zoom=2)\nout = set | film([s])", "did you mean 'fill'"),
        ("s = shot(2) | camera(on=\"a\")\nout = set | film([s])", "did you mean cam()"),
        ("s = shot(2) | cam(on=\"b\")\nout = set | film([s])", "nothing in the scene is called \"b\""),
        ("s = shot(2) | cam(on=\"a\") | play(\"a\", \"lft\")\nout = set | film([s])", "It has: lift"),
        ("s = shot(2) | cam(on=\"a\") | move(\"a\", by=(1, 0), at=1, dur=2)\nout = set | film([s])", "runs from 1.00 s to 3.00 s"),
        ("s = shot(2) | cam(on=\"a\", follow=\"chase\")\nout = set | film([s])", "must be \"aim\""),
        ("s = shot(2) | move(\"a\", by=(1, 0))\nout = set | film([s])", "the first shot has no cam()"),
    ];
    for (src, want) in cases {
        let o = run(&dir, &format!("{SET}{src}"));
        assert_eq!(o.status, "ERROR", "{src}\n{}", o.text());
        assert_eq!(o.exit(), 2);
        assert!(o.text().contains(want), "wanted \"{want}\" in:\n{}", o.text());
    }
    let o = run(&dir, "set = scene() | add(\"a\", \"missing.glb\")");
    assert!(o.text().contains("there is no file"), "{}", o.text());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_clip_is_put_on_the_films_clock_and_the_film_reads_back() {
    let dir = stage("build");
    let o = run(&dir, &format!("{SET}one = shot(2) | cam(on=\"a\", from=\"front\") | play(\"a\", \"lift\", at=1)\ntwo = shot(2) | cam(on=\"a\", from=\"right\", fill=0.3) | move(\"a\", by=(0, 2))\nout = set | film([one, two], fps=24)"));
    assert_eq!(o.status, "OK", "{}", o.text());
    let sol = o.sol.unwrap();
    assert_eq!((sol.frames, sol.shots.len(), sol.shots[1].cut), (96, 2, true));
    // The lift waits at rest until 1 s, runs for 1 s and then holds.
    let track = &sol.tracks[sol.actors[0].tracks[0]];
    for (t, y) in [(0.0, 0.0), (0.9, 0.0), (1.5, 0.25), (2.0, 0.5), (3.7, 0.5)] {
        assert!((track.keys.sample(t)[1] - y).abs() < 1e-4, "at {t} s the box is lifted {}", track.keys.sample(t)[1]);
    }
    let out = dir.join("film.glb");
    let w = crate::export::write(&sol, &out).unwrap();
    assert_eq!(w.channels, 4); // the clip, the travel, and the camera's place and turn
    let g = crate::gltf::read(&out).unwrap();
    let names: Vec<&str> = g.json.get("nodes").unwrap().arr().iter().filter_map(|n| n.get("name").and_then(|s| s.str())).collect();
    assert!(names.contains(&"a") && names.contains(&"FilmCamera"), "{names:?}");
    assert_eq!(g.json.get("animations").unwrap().arr()[0].get("name").unwrap().str(), Some("film"));
    // The camera's track holds the cut as two keys a millisecond apart.
    let cam_times = g.floats(g.json.get("animations").unwrap().arr()[0].get("samplers").unwrap().arr().last().unwrap().get("input").unwrap().num().unwrap() as usize, 1).unwrap();
    assert!(cam_times.windows(2).any(|p| (p[1] - 2.0).abs() < 1e-6 && (p[1] - p[0] - 0.001).abs() < 1e-5), "no cut key before 2 s");
    // And the film can be laid out again from the file it wrote, as a model of its own.
    let again = run(&dir, "set = scene() | add(\"f\", \"film.glb\")");
    assert_eq!(again.status, "OK", "{}", again.text());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_glide_travels_from_one_subject_to_the_next_without_a_jump() {
    let dir = stage("glide");
    let two = "set = scene() | add(\"a\", \"box.glb\") | add(\"b\", \"box.glb\", right_of=\"a\", gap=5)\n";
    let src = format!("{two}s1 = shot(2) | cam(on=\"a\", az=-20, fill=0.5) | orbit(20, ease=\"linear\")\ns2 = shot(2) | cam(on=\"b\", az=15, fill=0.5, blend=1, arc=0.2)\nout = set | film([s1, s2])");
    let o = run(&dir, &src);
    assert_eq!(o.status, "OK", "{}", o.text());
    assert!(!codes(&o, Sev::Error).contains(&"out_of_frame"), "{}", o.text());
    let sol = o.sol.unwrap();
    let s2 = &sol.shots[1];
    assert!(!s2.cut && s2.glide == 30, "glide of {} frames", s2.glide);
    // The camera never jumps: no step between frames is more than a fifth of a metre at 30 fps over a
    // 6 m glide, and at the join it is still moving at about the speed it had before it.
    let step = |i: usize| crate::math::dist(sol.cam[i].p, sol.cam[i - 1].p);
    let worst = (1..=sol.frames).map(step).fold(0.0, f64::max);
    assert!(worst < 0.45, "largest step {worst:.3} m");
    let (before, after) = (step(s2.f0 - 1), step(s2.f0 + 1));
    assert!(after > 0.4 * before && after < 2.5 * before.max(0.01), "{before:.4} then {after:.4}");
    // The same film with a cut instead is a cut.
    let cut = run(&dir, &src.replace(", blend=1, arc=0.2", ""));
    assert!(cut.sol.unwrap().shots[1].cut);
    // arc= only shapes a glide.
    let bad = run(&dir, &src.replace("blend=1, ", ""));
    assert_eq!(bad.status, "ERROR", "{}", bad.text());
    std::fs::remove_dir_all(dir).ok();
}
