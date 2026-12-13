//! Scena: a small language for scenes and camera work, made to be written by an AI.
//!
//! A script names objects from a library, says where they stand relative to each other, and
//! describes shots: what the camera follows, from where, and what moves. The tool works out the
//! camera path, measures the result (is the subject in the picture, is anything in the way) and
//! writes one .glb that any engine can play.
#![allow(dead_code)]
#![allow(clippy::too_many_arguments, clippy::type_complexity, clippy::needless_range_loop)]

mod asset;
mod bvh;
mod check;
mod engine;
mod export;
mod gltf;
mod image;
mod json;
mod lang;
mod library;
mod math;
mod par;
mod parser;
mod png;
mod preview;
mod render;
mod serve;
mod solve;
#[cfg(test)]
mod tests;

use library::{Library, Store};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Print to stdout; a reader that stops early (`| head`) is not an error.
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}
macro_rules! say_raw {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = write!(std::io::stdout(), $($arg)*);
    }};
}

pub const SPEC: &str = include_str!("spec.txt");

const HELP: &str = "scena: scenes and camera work from a short script

  scena spec                              the whole language, one screen
  scena objects [words]                   the objects a script may add (name, size, clips)
  scena check  film.scena [--pictures DIR] [--frames N] [--height PX]
                                          numbers in milliseconds; writes nothing unless --pictures
  scena build  film.scena -o film.glb [--pictures DIR]
                                          one .glb holding the objects, their motion and the camera
  scena frame  film.scena --at SECONDS -o frame.png [--height PX]
                                          one larger picture of one moment, from the film's camera
  scena render film.scena|film.glb [-o film.mp4] [--strip strip.png] [--frames N] [--height PX]
               [--engine eevee|cycles] [--samples N]
                                          the finished look, drawn by Blender
  scena serve                             MCP server on stdin/stdout

A script given as - is read from stdin. Exit codes: 0 fine, 2 the script is wrong, 3 the checks
refused the film (the script is well formed, the shot is not).";

pub fn new_store() -> (Store, library::Config) {
    let cfg = library::config();
    (Store::new(Library::scan(&cfg.libraries), cfg.cache.clone()), cfg)
}

struct Cli {
    pos: Vec<String>,
    opts: Vec<(String, String)>,
}

impl Cli {
    fn parse(args: &[String], flags: &[&str], valued: &[&str]) -> Result<Cli, String> {
        let mut c = Cli { pos: Vec::new(), opts: Vec::new() };
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if a.len() > 1 && a.starts_with('-') && a.parse::<f64>().is_err() {
                if flags.contains(&a.as_str()) {
                    c.opts.push((a.clone(), String::new()));
                } else if valued.contains(&a.as_str()) {
                    let v = args.get(i + 1).ok_or_else(|| format!("{a} needs a value"))?;
                    c.opts.push((a.clone(), v.clone()));
                    i += 1;
                } else {
                    let all: Vec<&str> = flags.iter().chain(valued.iter()).copied().collect();
                    let near = library::nearest(a, all.iter().copied(), 1);
                    return Err(format!("there is no option {a}{}. Options here: {}", near.first().map(|n| format!(" (did you mean {n}?)")).unwrap_or_default(), if all.is_empty() { "none".to_string() } else { all.join(", ") }));
                }
            } else {
                c.pos.push(a.clone());
            }
            i += 1;
        }
        Ok(c)
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.opts.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    fn num(&self, k: &str, default: f64, lo: f64, hi: f64) -> Result<f64, String> {
        match self.get(k) {
            None => Ok(default),
            Some(v) => match v.parse::<f64>() {
                Ok(x) if (lo..=hi).contains(&x) => Ok(x),
                _ => Err(format!("{k} must be a number from {lo} to {hi}; found '{v}'")),
            },
        }
    }
}

/// The script's text and the folder its relative paths are read from.
pub fn read_script(path: &str) -> Result<(String, PathBuf), String> {
    if path == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| e.to_string())?;
        return Ok((s, std::env::current_dir().unwrap_or_default()));
    }
    let p = Path::new(path);
    let text = std::fs::read_to_string(p).map_err(|e| format!("can't read {path}: {e}"))?;
    let base = p.parent().filter(|d| !d.as_os_str().is_empty()).map(|d| d.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    Ok((text.trim_start_matches('\u{feff}').to_string(), base))
}

/// Write the sheet and the plan of a solved film into `dir`; the lines say what each picture shows.
pub fn write_pictures(sol: &solve::Solved, dir: &Path, stem: &str, frames: usize, height: usize, cache: Option<&Path>) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
    let mut lines = Vec::new();
    let sheet = preview::sheet(sol, frames, height, cache);
    let p = dir.join(format!("{stem}_sheet.png"));
    std::fs::write(&p, sheet.img.png()).map_err(|e| format!("can't write {}: {e}", p.display()))?;
    lines.push(format!("- picture {}: what the film's camera sees, {} x {} px; {}", p.display(), sheet.img.w, sheet.img.h, sheet.rows.join("; ")));
    let (plan, legend) = preview::plan(sol, 720);
    let p = dir.join(format!("{stem}_plan.png"));
    std::fs::write(&p, plan.png()).map_err(|e| format!("can't write {}: {e}", p.display()))?;
    lines.push(format!("- picture {}: {legend}", p.display()));
    Ok(lines)
}

pub fn objects_text(lib: &Library, words: &[String]) -> String {
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let mut out = String::new();
    let mut shown = 0;
    let mut category = String::new();
    for e in &lib.entries {
        let hay = format!("{} {} {}", e.name, e.category, e.tags.join(" ")).to_lowercase();
        if !words.iter().all(|w| hay.contains(w)) {
            continue;
        }
        shown += 1;
        if e.category != category {
            category = e.category.clone();
            out.push_str(&format!("{category}\n"));
        }
        let file = Library::default_file(e);
        let fname = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let facts = match asset::head(file) {
            Ok(h) => format!(
                "{:.2} x {:.2} x {:.2} m, {} tris{}{}{}",
                h.size[0],
                h.size[1],
                h.size[2],
                h.tris,
                if h.textured { "" } else { ", untextured" },
                if h.skinned { ", on bones" } else { "" },
                if h.clips.is_empty() { String::new() } else { format!("; clips: {}", h.clips.iter().map(|(n, d)| format!("{n} {d:.2} s")).collect::<Vec<_>>().join(", ")) }
            ),
            Err(err) => format!("unreadable ({err})"),
        };
        let others: Vec<String> = e.files.iter().filter(|p| *p != file).map(fname).collect();
        out.push_str(&format!("  {}: {facts}{}\n", e.name, if others.is_empty() { String::new() } else { format!("; file {} (also: {})", fname(file), others.join(", ")) }));
    }
    if lib.roots.is_empty() {
        return "The object list is empty: no library folder is set. Put {\"libraries\": [\"D:/path/to/models\"]} in scena.json beside the program, or set SCENA_LIBRARY. A script can still add any .glb by its path.\n".into();
    }
    let head = if words.is_empty() {
        format!("{} objects in {}. Sizes are width x depth x height. Add one by name: add(\"box\", \"Crate_Wooden_Lidded\").\n", lib.entries.len(), lib.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", "))
    } else {
        format!("{shown} of {} objects match '{}'.\n", lib.entries.len(), words.join(" "))
    };
    head + &out
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    let rest = &args[args.len().min(1)..];
    match cmd {
        "help" | "--help" | "-h" => {
            say!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        "--version" | "-V" | "version" => {
            say!("scena {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        "spec" => {
            say_raw!("{SPEC}");
            Ok(ExitCode::SUCCESS)
        }
        "objects" => {
            let c = Cli::parse(rest, &[], &[])?;
            let (store, _) = new_store();
            say_raw!("{}", objects_text(&store.lib, &c.pos));
            Ok(ExitCode::SUCCESS)
        }
        "check" | "build" => {
            let build = cmd == "build";
            let c = Cli::parse(rest, &[], if build { &["-o", "--pictures", "--frames", "--height"] } else { &["--pictures", "--frames", "--height"] })?;
            let [script] = c.pos.as_slice() else { return Err(format!("usage: scena {cmd} film.scena{}", if build { " -o film.glb" } else { "" })) };
            let out = if build { Some(PathBuf::from(c.get("-o").ok_or("build needs -o film.glb: where to write the film")?)) } else { None };
            let (frames, height) = (c.num("--frames", 4.0, 1.0, 12.0)? as usize, c.num("--height", 216.0, 60.0, 1080.0)? as usize);
            let (src, base) = read_script(script)?;
            let (mut store, _) = new_store();
            let o = engine::run(&src, &base, &mut store);
            say_raw!("{}", o.text());
            if let (Some(sol), Some(dir)) = (&o.sol, c.get("--pictures")) {
                let stem = Path::new(script).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| s != "-").unwrap_or_else(|| "film".into());
                for l in write_pictures(sol, Path::new(dir), &stem, frames, height, store.cache_dir.as_deref())? {
                    say!("{l}");
                }
            }
            if let (Some(out), Some(sol)) = (&out, &o.sol) {
                if o.status == "OK" {
                    let t = std::time::Instant::now();
                    let w = export::write(sol, out)?;
                    say!("- wrote {}: {:.1} MB, {} meshes, {} materials, {} textures, {} animation tracks in one clip \"film\", camera \"FilmCamera\" ({:.0} ms)", out.display(), w.bytes as f64 / 1e6, w.meshes, w.materials, w.textures, w.channels, t.elapsed().as_secs_f64() * 1000.0);
                } else {
                    say!("- nothing was written: fix the errors above first");
                }
            }
            Ok(ExitCode::from(o.exit()))
        }
        "frame" => {
            let c = Cli::parse(rest, &[], &["--at", "-o", "--height"])?;
            let [script] = c.pos.as_slice() else { return Err("usage: scena frame film.scena --at SECONDS -o frame.png".into()) };
            let out = PathBuf::from(c.get("-o").ok_or("frame needs -o frame.png")?);
            let height = c.num("--height", 540.0, 60.0, 2160.0)? as usize;
            let (src, base) = read_script(script)?;
            let (mut store, _) = new_store();
            let o = engine::run(&src, &base, &mut store);
            let Some(sol) = &o.sol else {
                say_raw!("{}", o.text());
                return Ok(ExitCode::from(o.exit()));
            };
            let at = c.num("--at", 0.0, 0.0, sol.frames as f64 / sol.fps)?;
            let i = ((at * sol.fps).round() as usize).min(sol.frames);
            let img = preview::frame(sol, i, &sol.cam[i], (height as f64 * sol.aspect).round() as usize, height, store.cache_dir.as_deref());
            std::fs::write(&out, img.png()).map_err(|e| format!("can't write {}: {e}", out.display()))?;
            say!("{}: frame {i} ({:.2} s, shot {}) from the film's camera, {} x {} px, written to {}", o.status, sol.time(i), sol.shot_of(i) + 1, img.w, img.h, out.display());
            Ok(ExitCode::from(o.exit()))
        }
        "render" => {
            let c = Cli::parse(rest, &[], &["-o", "--strip", "--frames", "--height", "--engine", "--samples"])?;
            let [input] = c.pos.as_slice() else { return Err("usage: scena render film.scena|film.glb [-o film.mp4] [--strip strip.png]".into()) };
            let job = render::Job {
                video: c.get("-o").map(PathBuf::from),
                strip: c.get("--strip").map(PathBuf::from),
                frames: c.num("--frames", 4.0, 1.0, 12.0)? as usize,
                height: c.num("--height", 540.0, 120.0, 2160.0)? as usize,
                cycles: match c.get("--engine") {
                    None | Some("eevee") => false,
                    Some("cycles") => true,
                    Some(o) => return Err(format!("--engine is eevee (fast, the default) or cycles (ray traced, slow); found '{o}'")),
                },
                samples: c.num("--samples", 0.0, 0.0, 4096.0)? as usize,
            };
            let (text, code) = render::run(input, &job)?;
            say_raw!("{text}");
            Ok(ExitCode::from(code))
        }
        "serve" => serve::serve(),
        other => {
            let cmds = ["spec", "objects", "check", "build", "frame", "render", "serve", "help"];
            let near = library::nearest(other, cmds.iter().copied(), 1);
            Err(format!("there is no command '{other}'{}. Commands: {}", near.first().map(|n| format!(" (did you mean '{n}'?)")).unwrap_or_default(), cmds.join(", ")))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ERROR: {e}");
            ExitCode::from(1)
        }
    }
}
