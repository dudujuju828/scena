//! Write the film as one .glb: every object with its own meshes, materials and textures, its clips
//! on the film's clock, the objects' travel, and one camera whose track holds every shot (a cut is
//! two keys a millisecond apart). Any engine or DCC that plays a glTF animation plays the cutscene.

use crate::gltf::{self, Glb};
use crate::json::Json;
use crate::math::*;
use crate::solve::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub struct Written {
    pub bytes: usize,
    pub channels: usize,
    pub materials: usize,
    pub textures: usize,
    pub meshes: usize,
}

fn arr(v: &[f64]) -> Json {
    Json::Arr(v.iter().map(|x| Json::Num(*x)).collect())
}

fn s(t: &str) -> Json {
    Json::Str(t.to_string())
}

fn list<'a>(j: &'a Json, key: &str) -> &'a [Json] {
    j.get(key).map(|a| a.arr()).unwrap_or(&[])
}

fn shift(j: &mut Json, key: &str, by: usize) {
    if let Some(Json::Num(n)) = j.get_mut(key) {
        *n += by as f64;
    }
}

/// Add `by` to every texture reference in a material (`{"index": n}` under a key ending in "Texture").
fn shift_textures(j: &mut Json, by: usize) {
    match j {
        Json::Obj(pairs) => {
            for (k, v) in pairs.iter_mut() {
                if k.ends_with("Texture") || k.ends_with("texture") {
                    shift(v, "index", by);
                }
                shift_textures(v, by);
            }
        }
        Json::Arr(a) => {
            for v in a {
                shift_textures(v, by);
            }
        }
        _ => {}
    }
}

struct Out {
    bin: Vec<u8>,
    views: Vec<Json>,
    accessors: Vec<Json>,
}

impl Out {
    fn floats(&mut self, data: &[f32], comps: usize, minmax: bool) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let off = self.bin.len();
        for v in data {
            self.bin.extend_from_slice(&v.to_le_bytes());
        }
        self.views.push(Json::obj(vec![("buffer", Json::Num(0.0)), ("byteOffset", Json::Num(off as f64)), ("byteLength", Json::Num((data.len() * 4) as f64))]));
        let mut a = vec![
            ("bufferView", Json::Num((self.views.len() - 1) as f64)),
            ("componentType", Json::Num(5126.0)),
            ("count", Json::Num((data.len() / comps) as f64)),
            ("type", s(match comps {
                1 => "SCALAR",
                3 => "VEC3",
                _ => "VEC4",
            })),
        ];
        if minmax {
            let (mut lo, mut hi) = (vec![f64::MAX; comps], vec![f64::MIN; comps]);
            for e in data.chunks_exact(comps) {
                for c in 0..comps {
                    lo[c] = lo[c].min(e[c] as f64);
                    hi[c] = hi[c].max(e[c] as f64);
                }
            }
            a.push(("min", arr(&lo)));
            a.push(("max", arr(&hi)));
        }
        self.accessors.push(Json::obj(a));
        self.accessors.len() - 1
    }
}

struct Base {
    acc: usize,
    mesh: usize,
}

/// The camera's rotation as glTF wants it: the camera looks down its own -Z with +Y up.
fn cam_q(c: &CamPose) -> Q {
    q_from_cols(to_gltf(c.r), to_gltf(c.u), to_gltf(mul(c.f, -1.0)))
}

pub fn write(sol: &Solved, path: &Path) -> Result<Written, String> {
    let mut o = Out { bin: Vec::new(), views: Vec::new(), accessors: Vec::new() };
    let (mut nodes, mut meshes, mut materials, mut textures, mut images, mut samplers, mut skins): (Vec<Json>, Vec<Json>, Vec<Json>, Vec<Json>, Vec<Json>, Vec<Json>, Vec<Json>) = Default::default();
    let (mut used, mut required): (Vec<String>, Vec<String>) = Default::default();
    let (mut anim_samplers, mut anim_channels): (Vec<Json>, Vec<Json>) = Default::default();
    let mut roots: Vec<Json> = Vec::new();
    let mut bases: HashMap<usize, Base> = HashMap::new();
    let total_frames = sol.frames;
    let times: Vec<f32> = (0..=total_frames).map(|i| (i as f64 / sol.fps) as f32).collect();

    let mut channel = |o: &mut Out, t: &[f32], vals: &[f32], comps: usize, node: usize, path: &str| {
        let (input, output) = (o.floats(t, 1, true), o.floats(vals, comps, false));
        anim_samplers.push(Json::obj(vec![("input", Json::Num(input as f64)), ("output", Json::Num(output as f64)), ("interpolation", s("LINEAR"))]));
        anim_channels.push(Json::obj(vec![("sampler", Json::Num((anim_samplers.len() - 1) as f64)), ("target", Json::obj(vec![("node", Json::Num(node as f64)), ("path", s(path))]))]));
    };

    for a in &sol.actors {
        let key = Arc::as_ptr(&a.asset) as usize;
        if !bases.contains_key(&key) {
            // The model's own data is copied once, however many times it stands in the scene.
            let j = &a.asset.glb.json;
            if list(j, "buffers").len() > 1 || list(j, "images").iter().any(|i| i.get("uri").is_some()) {
                return Err(format!("{} keeps data in files beside it; Scena reads self-contained .glb files only", a.asset.path.display()));
            }
            while o.bin.len() % 4 != 0 {
                o.bin.push(0);
            }
            let bin_off = o.bin.len();
            o.bin.extend_from_slice(&a.asset.glb.bin);
            let bv_base = o.views.len();
            for bv in list(j, "bufferViews") {
                let mut v = bv.clone();
                v.set("buffer", Json::Num(0.0));
                let off = bv.get("byteOffset").and_then(|x| x.num()).unwrap_or(0.0);
                v.set("byteOffset", Json::Num(off + bin_off as f64));
                o.views.push(v);
            }
            let acc_base = o.accessors.len();
            for acc in list(j, "accessors") {
                let mut v = acc.clone();
                shift(&mut v, "bufferView", bv_base);
                if let Some(sp) = v.get_mut("sparse") {
                    for part in ["indices", "values"] {
                        if let Some(p) = sp.get_mut(part) {
                            shift(p, "bufferView", bv_base);
                        }
                    }
                }
                o.accessors.push(v);
            }
            let samp_base = samplers.len();
            samplers.extend(list(j, "samplers").iter().cloned());
            let img_base = images.len();
            for im in list(j, "images") {
                let mut v = im.clone();
                shift(&mut v, "bufferView", bv_base);
                images.push(v);
            }
            let tex_base = textures.len();
            for t in list(j, "textures") {
                let mut v = t.clone();
                shift(&mut v, "source", img_base);
                shift(&mut v, "sampler", samp_base);
                if let Some(Json::Obj(exts)) = v.get_mut("extensions") {
                    for (_, e) in exts.iter_mut() {
                        shift(e, "source", img_base);
                    }
                }
                textures.push(v);
            }
            let mat_base = materials.len();
            for m in list(j, "materials") {
                let mut v = m.clone();
                shift_textures(&mut v, tex_base);
                materials.push(v);
            }
            let mesh_base = meshes.len();
            for m in list(j, "meshes") {
                let mut v = m.clone();
                if let Some(Json::Arr(prims)) = v.get_mut("primitives") {
                    for p in prims.iter_mut() {
                        shift(p, "indices", acc_base);
                        shift(p, "material", mat_base);
                        if let Some(Json::Obj(at)) = p.get_mut("attributes") {
                            for (_, x) in at.iter_mut() {
                                if let Json::Num(n) = x {
                                    *n += acc_base as f64;
                                }
                            }
                        }
                        if let Some(Json::Arr(targets)) = p.get_mut("targets") {
                            for t in targets.iter_mut() {
                                if let Json::Obj(at) = t {
                                    for (_, x) in at.iter_mut() {
                                        if let Json::Num(n) = x {
                                            *n += acc_base as f64;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                meshes.push(v);
            }
            for (key, into) in [("extensionsUsed", &mut used), ("extensionsRequired", &mut required)] {
                for e in list(j, key).iter().filter_map(|e| e.str()) {
                    if e != "KHR_lights_punctual" && !into.iter().any(|x| x == e) {
                        into.push(e.to_string());
                    }
                }
            }
            bases.insert(key, Base { acc: acc_base, mesh: mesh_base });
        }
        let base = &bases[&key];
        let j = &a.asset.glb.json;

        // Two nodes hold the object: the outer one is placed, turned and moved; the inner one brings
        // the model's base centre to that point.
        let outer = nodes.len();
        let node_base = outer + 2;
        let yaw_q = |y: f64| [0.0, (y / 2.0).sin(), 0.0, (y / 2.0).cos()];
        let mut on = vec![("name", s(&a.id)), ("translation", arr(&to_gltf(a.pos[0]))), ("rotation", arr(&yaw_q(a.yaw[0]))), ("children", arr(&[(outer + 1) as f64]))];
        if (a.scale - 1.0).abs() > 1e-9 {
            on.push(("scale", arr(&[a.scale; 3])));
        }
        nodes.push(Json::obj(on));
        nodes.push(Json::obj(vec![("name", s(&format!("{}_base", a.id))), ("translation", arr(&mul(to_gltf(a.anchor), -1.0))), ("children", Json::Arr(a.asset.roots.iter().map(|r| Json::Num((r + node_base) as f64)).collect()))]));
        let skin_base = skins.len();
        for n in list(j, "nodes") {
            let mut v = match n {
                // A model's own cameras and lights are not carried over: the film has one camera.
                Json::Obj(pairs) => Json::Obj(pairs.iter().filter(|(k, _)| k != "camera" && k != "extensions").cloned().collect()),
                other => other.clone(),
            };
            shift(&mut v, "mesh", base.mesh);
            shift(&mut v, "skin", skin_base);
            if let Some(Json::Arr(ch)) = v.get_mut("children") {
                for c in ch.iter_mut() {
                    if let Json::Num(x) = c {
                        *x += node_base as f64;
                    }
                }
            }
            nodes.push(v);
        }
        for sk in list(j, "skins") {
            let mut v = sk.clone();
            shift(&mut v, "inverseBindMatrices", base.acc);
            shift(&mut v, "skeleton", node_base);
            if let Some(Json::Arr(js)) = v.get_mut("joints") {
                for c in js.iter_mut() {
                    if let Json::Num(x) = c {
                        *x += node_base as f64;
                    }
                }
            }
            skins.push(v);
        }
        roots.push(Json::Num(outer as f64));

        if a.moved && total_frames > 0 {
            let vals: Vec<f32> = a.pos.iter().flat_map(|p| to_gltf(*p).map(|x| x as f32)).collect();
            channel(&mut o, &times, &vals, 3, outer, "translation");
        }
        if a.turned && total_frames > 0 {
            let vals: Vec<f32> = a.yaw.iter().flat_map(|y| yaw_q(*y).map(|x| x as f32)).collect();
            channel(&mut o, &times, &vals, 4, outer, "rotation");
        }
        for &ti in &a.tracks {
            let tr = &sol.tracks[ti];
            channel(&mut o, &tr.keys.times, &tr.keys.vals, tr.keys.n, node_base + tr.node, ["translation", "rotation", "scale"][tr.path as usize]);
        }
    }

    // ------------------------------------------------------------------ the camera
    let cam_node = nodes.len();
    let first = &sol.cam[0];
    nodes.push(Json::obj(vec![("name", s("FilmCamera")), ("camera", Json::Num(0.0)), ("translation", arr(&to_gltf(first.p))), ("rotation", arr(&cam_q(first)))]));
    roots.push(Json::Num(cam_node as f64));
    if total_frames > 0 {
        let (mut t, mut pos, mut rot): (Vec<f32>, Vec<f32>, Vec<f32>) = Default::default();
        let mut last_q: Option<Q> = None;
        let mut key = |time: f64, c: &CamPose, t: &mut Vec<f32>, pos: &mut Vec<f32>, rot: &mut Vec<f32>| {
            let mut q = cam_q(c);
            if let Some(l) = last_q {
                if l[0] * q[0] + l[1] * q[1] + l[2] * q[2] + l[3] * q[3] < 0.0 {
                    q = [-q[0], -q[1], -q[2], -q[3]];
                }
            }
            last_q = Some(q);
            t.push(time as f32);
            pos.extend(to_gltf(c.p).map(|x| x as f32));
            rot.extend(q.map(|x| x as f32));
        };
        for i in 0..=total_frames {
            let time = i as f64 / sol.fps;
            if let Some(sh) = sol.shots.iter().find(|sh| sh.f0 == i && sh.cut) {
                if let Some(pre) = &sh.pre {
                    key(time - HOLD, pre, &mut t, &mut pos, &mut rot);
                }
            }
            key(time, &sol.cam[i], &mut t, &mut pos, &mut rot);
        }
        channel(&mut o, &t, &pos, 3, cam_node, "translation");
        channel(&mut o, &t, &rot, 4, cam_node, "rotation");
    }

    // ------------------------------------------------------------------ put the file together
    let shots = Json::Arr(sol.shots.iter().map(|sh| Json::obj(vec![("name", s(&sh.name)), ("start", Json::Num(sh.f0 as f64)), ("end", Json::Num(sh.f1 as f64)), ("cut", Json::Bool(sh.cut))])).collect());
    let info = Json::obj(vec![("fps", Json::Num(sol.fps)), ("frames", Json::Num(sol.frames as f64)), ("lens", Json::Num(sol.lens)), ("aspect", Json::Num(sol.aspect)), ("ground", Json::Num(sol.ground)), ("camera", s("FilmCamera")), ("shots", shots)]);
    let mut j = Json::obj(vec![
        ("asset", Json::obj(vec![("version", s("2.0")), ("generator", s(&format!("scena {}", env!("CARGO_PKG_VERSION")))), ("extras", Json::obj(vec![("scena", info)]))])),
        ("scene", Json::Num(0.0)),
        ("scenes", Json::Arr(vec![Json::obj(vec![("name", s("film")), ("nodes", Json::Arr(roots))])])),
        ("cameras", Json::Arr(vec![Json::obj(vec![("name", s("FilmCamera")), ("type", s("perspective")), ("perspective", Json::obj(vec![("yfov", Json::Num(2.0 * sol.tv.atan())), ("aspectRatio", Json::Num(sol.aspect)), ("znear", Json::Num(0.05)), ("zfar", Json::Num(2000.0))]))])])),
    ]);
    let written = Written { bytes: 0, channels: anim_channels.len(), materials: materials.len(), textures: textures.len(), meshes: meshes.len() };
    if !anim_channels.is_empty() {
        j.set("animations", Json::Arr(vec![Json::obj(vec![("name", s("film")), ("samplers", Json::Arr(anim_samplers)), ("channels", Json::Arr(anim_channels))])]));
    }
    while o.bin.len() % 4 != 0 {
        o.bin.push(0);
    }
    j.set("buffers", Json::Arr(vec![Json::obj(vec![("byteLength", Json::Num(o.bin.len() as f64))])]));
    // glTF does not allow an empty list, so only the lists that hold something are written.
    for (key, v) in [("nodes", nodes), ("meshes", meshes), ("materials", materials), ("textures", textures), ("images", images), ("samplers", samplers), ("skins", skins), ("accessors", o.accessors), ("bufferViews", o.views)] {
        if !v.is_empty() {
            j.set(key, Json::Arr(v));
        }
    }
    for (key, v) in [("extensionsUsed", used), ("extensionsRequired", required)] {
        if !v.is_empty() {
            j.set(key, Json::Arr(v.iter().map(|e| s(e)).collect()));
        }
    }
    let glb = Glb { json: j, bin: o.bin };
    gltf::write(path, &glb)?;
    let bytes = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
    Ok(Written { bytes, ..written })
}
