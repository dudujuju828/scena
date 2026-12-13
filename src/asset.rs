//! A model file (.glb) as Scena needs it: its parts and their rest pose, its clips, its size, and
//! small copies of its colour textures for the preview.

use crate::gltf::{self, Glb, Mat4};
use crate::json::Json;
use crate::math::{from_gltf, V3};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub type Trs = ([f32; 3], [f32; 4], [f32; 3]);

pub struct NodeInfo {
    pub name: String,
    pub children: Vec<usize>,
    pub trs: Trs,
    pub matrix: Option<Mat4>,
    pub mesh: Option<usize>,
    pub skinned: bool,
    pub skin: Option<usize>,
}

pub struct Prim {
    pub pos: Vec<[f32; 3]>,
    /// Empty when the part has no UVs.
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
    pub material: Option<usize>,
    /// For a part that bends on bones: four bones per vertex and how much each pulls. Empty otherwise.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

pub struct MeshData {
    pub prims: Vec<Prim>,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

pub struct Skin {
    pub joints: Vec<usize>,
    /// Per joint: from the part's own space to the joint's space, in the pose the skin was bound in.
    pub ibm: Vec<Mat4>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Interp {
    Linear,
    Step,
    Cubic,
}

pub struct Channel {
    pub node: usize,
    /// 0 translation, 1 rotation, 2 scale.
    pub path: u8,
    pub times: Vec<f32>,
    /// Values only (a cubic channel's tangents are dropped), 3 or 4 per key.
    pub vals: Vec<f32>,
    pub interp: Interp,
}

pub struct Clip {
    pub name: String,
    pub dur: f32,
    pub channels: Vec<Channel>,
}

pub struct Thumb {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[f32; 3]>,
}

pub struct Look {
    pub rgb: [f32; 3],
    pub tex: Option<Thumb>,
}

pub struct Asset {
    pub path: PathBuf,
    pub glb: Glb,
    pub nodes: Vec<NodeInfo>,
    pub roots: Vec<usize>,
    pub meshes: Vec<MeshData>,
    pub clips: Vec<Clip>,
    pub skins: Vec<Skin>,
    /// Rest-pose bounds in metres, Z up.
    pub lo: V3,
    pub hi: V3,
    pub tris: usize,
    pub skinned: bool,
    /// Things in the file Scena leaves out, said once in the report.
    pub left_out: Vec<String>,
    looks: OnceLock<Vec<Look>>,
    bvh: OnceLock<crate::bvh::Bvh>,
}

pub fn trs_matrix(trs: &Trs) -> Mat4 {
    let (t, q, s) = trs;
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let mut m = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        0.0,
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        0.0,
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ];
    for c in 0..3 {
        for k in 0..3 {
            m[c * 4 + k] *= s[c];
        }
    }
    m
}

pub fn xf(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    [m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12], m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13], m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]]
}

fn nums(j: Option<&Json>, n: usize, default: &[f32]) -> Vec<f32> {
    j.map(|a| a.arr().iter().filter_map(|x| x.num()).map(|x| x as f32).collect()).filter(|v: &Vec<f32>| v.len() == n).unwrap_or_else(|| default.to_vec())
}

fn index(j: Option<&Json>) -> Option<usize> {
    j.and_then(|v| v.num()).filter(|n| *n >= 0.0).map(|n| n as usize)
}

impl Asset {
    pub fn load(path: &Path) -> Result<Asset, String> {
        let glb = gltf::read(path)?;
        let j = &glb.json;
        let empty: Vec<Json> = Vec::new();
        let jn = j.get("nodes").map(|n| n.arr()).unwrap_or(&empty);
        let mut nodes = Vec::with_capacity(jn.len());
        for (i, n) in jn.iter().enumerate() {
            let t = nums(n.get("translation"), 3, &[0.0, 0.0, 0.0]);
            let r = nums(n.get("rotation"), 4, &[0.0, 0.0, 0.0, 1.0]);
            let s = nums(n.get("scale"), 3, &[1.0, 1.0, 1.0]);
            nodes.push(NodeInfo {
                name: n.get("name").and_then(|s| s.str()).map(String::from).unwrap_or_else(|| format!("node{i}")),
                children: n.get("children").map(|c| c.arr().iter().filter_map(|x| x.num()).map(|x| x as usize).filter(|c| *c < jn.len()).collect()).unwrap_or_default(),
                trs: ([t[0], t[1], t[2]], [r[0], r[1], r[2], r[3]], [s[0], s[1], s[2]]),
                matrix: n.get("matrix").map(|_| gltf::local_matrix(n)),
                mesh: index(n.get("mesh")),
                skinned: n.get("skin").is_some(),
                skin: index(n.get("skin")),
            });
        }
        let scene_i = index(j.get("scene")).unwrap_or(0);
        let mut roots: Vec<usize> = match j.get("scenes").and_then(|s| s.arr().get(scene_i)).and_then(|s| s.get("nodes")) {
            Some(r) => r.arr().iter().filter_map(|x| x.num()).map(|x| x as usize).filter(|r| *r < nodes.len()).collect(),
            None => Vec::new(),
        };
        if roots.is_empty() {
            let mut child = vec![false; nodes.len()];
            for n in &nodes {
                for &c in &n.children {
                    child[c] = true;
                }
            }
            roots = (0..nodes.len()).filter(|i| !child[*i]).collect();
        }

        let mut left_out = Vec::new();
        let mut meshes = Vec::new();
        let mut tris = 0;
        for m in j.get("meshes").map(|m| m.arr()).unwrap_or(&empty) {
            let mut prims = Vec::new();
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in m.get("primitives").map(|p| p.arr()).unwrap_or(&empty) {
                if index(p.get("mode")).unwrap_or(4) != 4 {
                    continue; // points and lines are not drawn or measured
                }
                let Some(pa) = index(p.get("attributes").and_then(|a| a.get("POSITION"))) else { continue };
                let flat = glb.floats(pa, 3).map_err(|e| format!("{}: {e}", path.display()))?;
                let pos: Vec<[f32; 3]> = flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
                let idx = match index(p.get("indices")) {
                    Some(ia) => glb.indices(ia).map_err(|e| format!("{}: {e}", path.display()))?,
                    None => (0..pos.len() as u32).collect(),
                };
                if idx.iter().any(|i| *i as usize >= pos.len()) {
                    return Err(format!("{}: a part's triangles point past its vertices", path.display()));
                }
                let uv = index(p.get("attributes").and_then(|a| a.get("TEXCOORD_0"))).and_then(|a| glb.floats(a, 2).ok()).map(|f| f.chunks_exact(2).map(|c| [c[0], c[1]]).collect::<Vec<_>>()).filter(|u| u.len() == pos.len()).unwrap_or_default();
                for v in &pos {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
                tris += idx.len() / 3;
                let at = |name: &str| index(p.get("attributes").and_then(|a| a.get(name)));
                let joints: Vec<[u16; 4]> = at("JOINTS_0").and_then(|a| glb.numbers(a, 4).ok()).map(|f| f.chunks_exact(4).map(|c| [c[0] as u16, c[1] as u16, c[2] as u16, c[3] as u16]).collect::<Vec<_>>()).filter(|v| v.len() == pos.len()).unwrap_or_default();
                let weights: Vec<[f32; 4]> = at("WEIGHTS_0").and_then(|a| glb.numbers(a, 4).ok()).map(|f| f.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect::<Vec<_>>()).filter(|v| v.len() == joints.len()).unwrap_or_default();
                let joints = if weights.is_empty() { Vec::new() } else { joints };
                prims.push(Prim { pos, uv, idx, material: index(p.get("material")), joints, weights });
            }
            meshes.push(MeshData { prims, lo, hi });
        }

        let mut clips = Vec::new();
        for (ci, a) in j.get("animations").map(|a| a.arr()).unwrap_or(&empty).iter().enumerate() {
            let name = a.get("name").and_then(|s| s.str()).map(String::from).unwrap_or_else(|| format!("clip{ci}"));
            let samplers = a.get("samplers").map(|s| s.arr()).unwrap_or(&empty);
            let mut channels = Vec::new();
            let mut dur = 0f32;
            for ch in a.get("channels").map(|c| c.arr()).unwrap_or(&empty) {
                let target = ch.get("target");
                let (Some(node), Some(path)) = (index(target.and_then(|t| t.get("node"))), target.and_then(|t| t.get("path")).and_then(|p| p.str())) else { continue };
                let (path, n) = match path {
                    "translation" => (0u8, 3),
                    "rotation" => (1, 4),
                    "scale" => (2, 3),
                    other => {
                        left_out.push(format!("clip '{name}' animates '{other}', which Scena does not carry over"));
                        continue;
                    }
                };
                let Some(s) = index(ch.get("sampler")).and_then(|s| samplers.get(s)) else { continue };
                let interp = match s.get("interpolation").and_then(|i| i.str()).unwrap_or("LINEAR") {
                    "STEP" => Interp::Step,
                    "CUBICSPLINE" => Interp::Cubic,
                    _ => Interp::Linear,
                };
                let (Some(ia), Some(oa)) = (index(s.get("input")), index(s.get("output"))) else { continue };
                let (times, raw) = match (glb.floats(ia, 1), glb.floats(oa, n)) {
                    (Ok(t), Ok(v)) => (t, v),
                    _ => {
                        left_out.push(format!("clip '{name}' stores a track in a packed number format Scena does not read; that track is left out"));
                        continue;
                    }
                };
                let vals: Vec<f32> = if interp == Interp::Cubic {
                    // in-tangent, value, out-tangent per key: keep the values
                    raw.chunks_exact(3 * n).flat_map(|k| k[n..2 * n].to_vec()).collect()
                } else {
                    raw
                };
                if times.is_empty() || vals.len() != times.len() * n || node >= nodes.len() {
                    continue;
                }
                dur = dur.max(*times.last().unwrap());
                channels.push(Channel { node, path, times, vals, interp });
            }
            clips.push(Clip { name, dur, channels });
        }

        let mut skins = Vec::new();
        for sk in j.get("skins").map(|s| s.arr()).unwrap_or(&empty) {
            let joints: Vec<usize> = sk.get("joints").map(|c| c.arr().iter().filter_map(|x| x.num()).map(|x| x as usize).filter(|c| *c < nodes.len()).collect()).unwrap_or_default();
            let ibm: Vec<Mat4> = index(sk.get("inverseBindMatrices")).and_then(|a| glb.floats(a, 16).ok()).map(|f| f.chunks_exact(16).map(|c| { let mut m = [0f32; 16]; m.copy_from_slice(c); m }).collect()).unwrap_or_else(|| vec![gltf::IDENTITY; joints.len()]);
            skins.push(if ibm.len() == joints.len() { Skin { joints, ibm } } else { Skin { joints: Vec::new(), ibm: Vec::new() } });
        }
        let skinned = nodes.iter().any(|n| n.skinned);
        let mut a = Asset { path: path.to_path_buf(), glb, nodes, roots, meshes, clips, skins, lo: [0.0; 3], hi: [0.0; 3], tris, skinned, left_out, looks: OnceLock::new(), bvh: OnceLock::new() };
        let mats = a.world_mats(&[]);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for (ni, n) in a.nodes.iter().enumerate() {
            let Some(mi) = n.mesh else { continue };
            for p in &a.meshes[mi].prims {
                for v in &a.posed(ni, p, &mats) {
                    let w = from_gltf(*v);
                    for k in 0..3 {
                        lo[k] = lo[k].min(w[k]);
                        hi[k] = hi[k].max(w[k]);
                    }
                }
            }
        }
        if lo[0] > hi[0] {
            return Err(format!("{} has no triangles to show", path.display()));
        }
        a.lo = lo;
        a.hi = hi;
        Ok(a)
    }

    /// Each node's matrix in the model's own space (Y up), with `over` replacing the rest pose of
    /// the nodes a clip moves.
    pub fn world_mats(&self, over: &[Option<Trs>]) -> Vec<Mat4> {
        let mut out = vec![gltf::IDENTITY; self.nodes.len()];
        let mut stack: Vec<(usize, Mat4, usize)> = self.roots.iter().map(|r| (*r, gltf::IDENTITY, 0)).collect();
        while let Some((i, parent, depth)) = stack.pop() {
            if depth > 128 {
                continue;
            }
            let n = &self.nodes[i];
            let local = match (over.get(i).and_then(|o| o.as_ref()), &n.matrix) {
                (Some(trs), _) => trs_matrix(trs),
                (None, Some(m)) => *m,
                (None, None) => trs_matrix(&n.trs),
            };
            let world = gltf::mul(&parent, &local);
            out[i] = world;
            for &c in &n.children {
                stack.push((c, world, depth + 1));
            }
        }
        out
    }

    /// A part's vertices in the model's own space (Y up) under these node matrices: carried by its
    /// node, or bent by its bones when it has a skin.
    pub fn posed(&self, node: usize, p: &Prim, mats: &[Mat4]) -> Vec<[f32; 3]> {
        let skin = self.nodes[node].skin.and_then(|s| self.skins.get(s)).filter(|s| !s.joints.is_empty() && !p.joints.is_empty());
        let Some(skin) = skin else { return p.pos.iter().map(|v| xf(&mats[node], *v)).collect() };
        let jm: Vec<Mat4> = skin.joints.iter().zip(&skin.ibm).map(|(j, ibm)| gltf::mul(&mats[*j], ibm)).collect();
        p.pos
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let (mut o, mut total) = ([0f32; 3], 0f32);
                for k in 0..4 {
                    let w = p.weights[i][k];
                    if w > 0.0 {
                        if let Some(m) = jm.get(p.joints[i][k] as usize) {
                            let q = xf(m, *v);
                            o = [o[0] + q[0] * w, o[1] + q[1] * w, o[2] + q[2] * w];
                            total += w;
                        }
                    }
                }
                if total > 1e-6 { [o[0] / total, o[1] / total, o[2] / total] } else { xf(&mats[node], *v) }
            })
            .collect()
    }

    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// The rest pose's triangles, Z up, for sight-line tests.
    pub fn bvh(&self) -> &crate::bvh::Bvh {
        self.bvh.get_or_init(|| {
            let mats = self.world_mats(&[]);
            let mut tris = Vec::with_capacity(self.tris);
            for (ni, n) in self.nodes.iter().enumerate() {
                let Some(mi) = n.mesh else { continue };
                for p in &self.meshes[mi].prims {
                    let w: Vec<[f32; 3]> = self
                        .posed(ni, p, &mats)
                        .iter()
                        .map(|v| {
                            let z = from_gltf(*v);
                            [z[0] as f32, z[1] as f32, z[2] as f32]
                        })
                        .collect();
                    for t in p.idx.chunks_exact(3) {
                        tris.push([w[t[0] as usize], w[t[1] as usize], w[t[2] as usize]]);
                    }
                }
            }
            crate::bvh::Bvh::new(tris)
        })
    }

    /// Each material's colour: its base colour, and a small copy of its colour texture if it has one.
    pub fn looks(&self, cache: Option<&Path>) -> &[Look] {
        self.looks.get_or_init(|| {
            let j = &self.glb.json;
            let empty: Vec<Json> = Vec::new();
            let meta = std::fs::metadata(&self.path).ok();
            let stamp = format!("{}|{}|{:?}", self.path.display(), meta.as_ref().map(|m| m.len()).unwrap_or(0), meta.and_then(|m| m.modified().ok()));
            j.get("materials")
                .map(|m| m.arr())
                .unwrap_or(&empty)
                .iter()
                .map(|m| {
                    let pbr = m.get("pbrMetallicRoughness");
                    let f = nums(pbr.and_then(|p| p.get("baseColorFactor")), 4, &[1.0, 1.0, 1.0, 1.0]);
                    let image = index(pbr.and_then(|p| p.get("baseColorTexture")).and_then(|t| t.get("index"))).and_then(|t| j.get("textures").and_then(|a| a.arr().get(t))).and_then(|t| index(t.get("source")));
                    // glTF colour factors are linear light; the preview works in display values.
                    let to_srgb = |v: f32| v.clamp(0.0, 1.0).powf(1.0 / 2.2);
                    Look { rgb: [to_srgb(f[0]), to_srgb(f[1]), to_srgb(f[2])], tex: image.and_then(|i| self.thumb(i, &stamp, cache)) }
                })
                .collect()
        })
    }

    fn thumb(&self, image: usize, stamp: &str, cache: Option<&Path>) -> Option<Thumb> {
        const SIDE: usize = 128;
        let file = cache.map(|c| c.join(format!("{:016x}.thumb", fnv(&format!("{stamp}|{image}")))));
        if let Some(b) = file.as_ref().and_then(|f| std::fs::read(f).ok()) {
            if b.len() > 8 && &b[0..4] == b"SCTH" {
                let (w, h) = (u16::from_le_bytes([b[4], b[5]]) as usize, u16::from_le_bytes([b[6], b[7]]) as usize);
                if w > 0 && h > 0 && b.len() == 8 + w * h * 3 {
                    return Some(Thumb { w, h, rgb: b[8..].chunks_exact(3).map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]).collect() });
                }
            }
        }
        let j = &self.glb.json;
        let img = j.get("images").and_then(|a| a.arr().get(image))?;
        let bv = index(img.get("bufferView")).and_then(|b| j.get("bufferViews").and_then(|a| a.arr().get(b)))?;
        let start = index(bv.get("byteOffset")).unwrap_or(0);
        let bytes = self.glb.bin.get(start..start.checked_add(index(bv.get("byteLength"))?)?)?;
        let im = crate::image::decode(bytes).ok()?;
        let scale = (im.w.max(im.h) as f32 / SIDE as f32).max(1.0);
        let (w, h) = (((im.w as f32 / scale) as usize).max(1), ((im.h as f32 / scale) as usize).max(1));
        let mut rgb = vec![[0f32; 3]; w * h];
        for y in 0..h {
            let (y0, y1) = (y * im.h / h, ((y + 1) * im.h / h).max(y * im.h / h + 1).min(im.h));
            for x in 0..w {
                let (x0, x1) = (x * im.w / w, ((x + 1) * im.w / w).max(x * im.w / w + 1).min(im.w));
                let mut s = [0f32; 3];
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let p = im.rgb[yy * im.w + xx];
                        s = [s[0] + p[0], s[1] + p[1], s[2] + p[2]];
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as f32;
                rgb[y * w + x] = [s[0] / n, s[1] / n, s[2] / n];
            }
        }
        if let Some(f) = &file {
            let mut b = Vec::with_capacity(8 + w * h * 3);
            b.extend_from_slice(b"SCTH");
            b.extend_from_slice(&(w as u16).to_le_bytes());
            b.extend_from_slice(&(h as u16).to_le_bytes());
            for p in &rgb {
                b.extend(p.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
            }
            if let Some(dir) = f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(f, b);
        }
        Some(Thumb { w, h, rgb })
    }
}

fn fnv(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// What the object list shows for a model, read from the file's description alone (not its data).
pub struct Head {
    pub size: V3,
    pub tris: usize,
    pub parts: usize,
    pub clips: Vec<(String, f32)>,
    pub skinned: bool,
    pub textured: bool,
}

pub fn head(path: &Path) -> Result<Head, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    let mut h = [0u8; 20];
    f.read_exact(&mut h).map_err(|_| format!("{} is not a .glb file", path.display()))?;
    if &h[0..4] != b"glTF" || u32::from_le_bytes([h[16], h[17], h[18], h[19]]) != 0x4E4F_534A {
        return Err(format!("{} is not a .glb file", path.display()));
    }
    let jlen = u32::from_le_bytes([h[12], h[13], h[14], h[15]]) as usize;
    if jlen > 64 << 20 {
        return Err(format!("{}: its description is too large", path.display()));
    }
    let mut text = vec![0u8; jlen];
    f.read_exact(&mut text).map_err(|_| format!("{} is cut short", path.display()))?;
    let j = crate::json::parse(std::str::from_utf8(&text).map_err(|_| "not UTF-8")?.trim_end_matches(['\0', ' '])).map_err(|e| format!("{}: {e}", path.display()))?;
    let empty: Vec<Json> = Vec::new();
    let acc = j.get("accessors").map(|a| a.arr()).unwrap_or(&empty);
    let meshes = j.get("meshes").map(|a| a.arr()).unwrap_or(&empty);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut tris = 0usize;
    let inst = gltf::mesh_instances(&j);
    for (_, mi, world) in &inst {
        for p in meshes.get(*mi).and_then(|m| m.get("primitives")).map(|p| p.arr()).unwrap_or(&empty) {
            let Some(a) = index(p.get("attributes").and_then(|a| a.get("POSITION"))).and_then(|a| acc.get(a)) else { continue };
            let (mn, mx) = (nums(a.get("min"), 3, &[]), nums(a.get("max"), 3, &[]));
            if mn.len() == 3 && mx.len() == 3 {
                for c in 0..8 {
                    let w = from_gltf(xf(world, [if c & 1 == 0 { mn[0] } else { mx[0] }, if c & 2 == 0 { mn[1] } else { mx[1] }, if c & 4 == 0 { mn[2] } else { mx[2] }]));
                    for k in 0..3 {
                        lo[k] = lo[k].min(w[k]);
                        hi[k] = hi[k].max(w[k]);
                    }
                }
            }
            let n = match index(p.get("indices")).and_then(|i| acc.get(i)) {
                Some(ia) => index(ia.get("count")).unwrap_or(0),
                None => index(a.get("count")).unwrap_or(0),
            };
            tris += n / 3;
        }
    }
    let clips = j
        .get("animations")
        .map(|a| a.arr())
        .unwrap_or(&empty)
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let dur = a.get("samplers").map(|s| s.arr()).unwrap_or(&empty).iter().filter_map(|s| index(s.get("input")).and_then(|i| acc.get(i))).filter_map(|a| a.get("max").and_then(|m| m.arr().first()).and_then(|v| v.num())).fold(0.0f64, f64::max);
            (a.get("name").and_then(|n| n.str()).map(String::from).unwrap_or_else(|| format!("clip{i}")), dur as f32)
        })
        .collect();
    let size = if lo[0] > hi[0] { [0.0; 3] } else { [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]] };
    Ok(Head { size, tris, parts: inst.len(), clips, skinned: j.get("skins").is_some_and(|s| !s.arr().is_empty()), textured: j.get("textures").is_some_and(|s| !s.arr().is_empty()) })
}
