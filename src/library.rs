//! The objects a script may put in a scene: every .glb found under the library folders.
//!
//! A folder with a `model.json` (the model library's layout) is one object, named by that file, with
//! its .glb files under `model/`. Any other .glb is an object named by its file name.

use crate::asset::Asset;
use crate::json::{self, Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Entry {
    pub name: String,
    pub category: String,
    pub files: Vec<PathBuf>,
    pub tags: Vec<String>,
}

#[derive(Default)]
pub struct Library {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<Entry>,
}

pub struct Config {
    pub libraries: Vec<PathBuf>,
    pub blender: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub file: Option<PathBuf>,
}

/// `scena.json` beside the program, then the SCENA_LIBRARY (folders, `;` between them) and
/// SCENA_BLENDER environment variables.
pub fn config() -> Config {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let mut c = Config { libraries: Vec::new(), blender: None, cache: exe_dir.as_ref().map(|d| d.join("cache")), file: None };
    if let Some(f) = exe_dir.map(|d| d.join("scena.json")).filter(|f| f.is_file()) {
        if let Some(j) = std::fs::read_to_string(&f).ok().and_then(|t| json::parse(t.trim_start_matches('\u{feff}')).ok()) {
            c.libraries = j.get("libraries").map(|l| l.arr().iter().filter_map(|x| x.str()).map(PathBuf::from).collect()).unwrap_or_default();
            c.blender = j.get("blender").and_then(|b| b.str()).map(PathBuf::from);
            if let Some(dir) = j.get("cache").and_then(|b| b.str()) {
                c.cache = Some(PathBuf::from(dir));
            }
        }
        c.file = Some(f);
    }
    if let Ok(v) = std::env::var("SCENA_LIBRARY") {
        c.libraries.extend(v.split(';').filter(|s| !s.trim().is_empty()).map(|s| PathBuf::from(s.trim())));
    }
    if let Ok(v) = std::env::var("SCENA_BLENDER") {
        c.blender = Some(PathBuf::from(v));
    }
    c
}

fn is_glb(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb"))
}

fn glbs_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file() && is_glb(p)).collect()).unwrap_or_default();
    v.sort();
    v
}

fn walk(dir: &Path, root: &Path, depth: usize, out: &mut Vec<Entry>) {
    if depth > 7 {
        return;
    }
    let rel = |p: &Path| p.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let meta = dir.join("model.json");
    if meta.is_file() {
        let j = std::fs::read_to_string(&meta).ok().and_then(|t| json::parse(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(Json::Obj(vec![]));
        let mut files = glbs_in(&dir.join("model"));
        files.extend(glbs_in(dir));
        if !files.is_empty() {
            out.push(Entry {
                name: j.get("name").and_then(|n| n.str()).map(String::from).unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                category: j.get("category").and_then(|n| n.str()).map(String::from).unwrap_or_else(|| rel(dir.parent().unwrap_or(dir))),
                files,
                tags: j.get("tags").map(|t| t.arr().iter().filter_map(|x| x.str()).map(String::from).collect()).unwrap_or_default(),
            });
        }
        return;
    }
    for f in glbs_in(dir) {
        out.push(Entry { name: f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), category: rel(dir), files: vec![f], tags: Vec::new() });
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    subs.sort();
    for s in subs {
        let name = s.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !name.starts_with('.') && name != "target" && name != "node_modules" {
            walk(&s, root, depth + 1, out);
        }
    }
}

/// How alike two names are: the fewest single-letter edits to turn one into the other.
pub fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for k in 1..=b.len() {
            let cur = row[k];
            row[k] = (prev + usize::from(a[i - 1] != b[k - 1])).min(row[k] + 1).min(row[k - 1] + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The names from `have` closest to `want`, for "did you mean".
pub fn nearest<'a>(want: &str, have: impl Iterator<Item = &'a str>, n: usize) -> Vec<&'a str> {
    let w = want.to_lowercase();
    let mut scored: Vec<(usize, &str)> = have
        .map(|h| {
            let hl = h.to_lowercase();
            let d = edits(&w, &hl);
            // a name that contains the word asked for is a good guess whatever its length
            (if hl.contains(&w) || w.contains(&hl) { d.min(2) } else { d }, h)
        })
        .collect();
    scored.sort();
    scored.into_iter().filter(|(d, h)| *d <= (want.chars().count().max(h.chars().count()) / 3).max(1) || (*d <= 2 && (h.to_lowercase().contains(&w) || w.contains(&h.to_lowercase())))).take(n).map(|(_, h)| h).collect()
}

impl Library {
    pub fn scan(roots: &[PathBuf]) -> Library {
        let mut entries = Vec::new();
        for r in roots {
            walk(r, r, 0, &mut entries);
        }
        entries.sort_by(|a, b| (a.category.as_str(), a.name.as_str()).cmp(&(b.category.as_str(), b.name.as_str())));
        Library { roots: roots.to_vec(), entries }
    }

    /// The file used when a script names an object without `file=`: the animated one, else the
    /// textured one, else the first.
    pub fn default_file(e: &Entry) -> &PathBuf {
        let rank = |p: &PathBuf| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if n.contains("animated") {
                0
            } else if n.contains("textured") || n.contains("_tex") || n.contains("patina") {
                1
            } else {
                2
            }
        };
        e.files.iter().min_by_key(|p| (rank(p), p.file_name().map(|n| n.len()).unwrap_or(0))).unwrap()
    }

    /// Turn what a script wrote (an object's name, or a path to a .glb) into a file.
    pub fn resolve(&self, model: &str, file: Option<&str>, base: &Path) -> Result<PathBuf, String> {
        if model.to_lowercase().ends_with(".glb") {
            let p = PathBuf::from(model);
            let p = if p.is_absolute() { p } else { base.join(p) };
            return if p.is_file() { Ok(p) } else { Err(format!("there is no file {}", p.display())) };
        }
        let e = self.entries.iter().find(|e| e.name == model).or_else(|| self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(model)));
        let Some(e) = e else {
            let near = nearest(model, self.entries.iter().map(|e| e.name.as_str()), 4);
            return Err(if self.entries.is_empty() {
                format!("no object is called '{model}': the object list is empty (give a path to a .glb, or set a library folder in scena.json)")
            } else if near.is_empty() {
                format!("no object is called '{model}'. `scena objects` lists the {} there are", self.entries.len())
            } else {
                format!("no object is called '{model}'. Did you mean {}?", near.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", "))
            });
        };
        match file {
            None => Ok(Self::default_file(e).clone()),
            Some(f) => e.files.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(f))).cloned().ok_or_else(|| {
                format!("'{model}' has no file '{f}'. It has: {}", e.files.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect::<Vec<_>>().join(", "))
            }),
        }
    }
}

/// The library and the models loaded so far. `scena serve` keeps one between calls, so a model is
/// read from disk once.
pub struct Store {
    pub lib: Library,
    pub cache_dir: Option<PathBuf>,
    assets: HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Arc<Asset>)>,
}

impl Store {
    pub fn new(lib: Library, cache_dir: Option<PathBuf>) -> Store {
        Store { lib, cache_dir, assets: HashMap::new() }
    }

    pub fn asset(&mut self, path: &Path) -> Result<Arc<Asset>, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
        let stamp = (meta.len(), meta.modified().ok());
        if let Some((len, time, a)) = self.assets.get(path) {
            if (*len, *time) == stamp {
                return Ok(a.clone());
            }
        }
        let a = Arc::new(Asset::load(path)?);
        self.assets.insert(path.to_path_buf(), (stamp.0, stamp.1, a.clone()));
        Ok(a)
    }
}
