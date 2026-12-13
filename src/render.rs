//! `scena render`: the finished look. Blender opens the film's .glb, looks through its camera and
//! writes a video, a strip of frames (one row per shot), or both. The fast loop never needs this:
//! `check` draws its own pictures. This is for the last look and for the file to keep.

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::process::Command;

const FILM_PY: &str = include_str!("film.py");

pub struct Job {
    pub video: Option<PathBuf>,
    pub strip: Option<PathBuf>,
    pub frames: usize,
    pub height: usize,
    pub cycles: bool,
    pub samples: usize,
}

struct Info {
    fps: f64,
    frames: usize,
    aspect: f64,
    ground: f64,
    shots: Vec<(usize, usize, String)>,
}

fn info(glb: &Path) -> Result<Info, String> {
    let g = crate::gltf::read(glb)?;
    let s = g.json.get("asset").and_then(|a| a.get("extras")).and_then(|e| e.get("scena")).ok_or_else(|| format!("{} was not written by `scena build` (it has no film data); render a .scena script or a film .glb", glb.display()))?;
    let n = |j: &Json, k: &str| j.get(k).and_then(|v| v.num()).unwrap_or(0.0);
    Ok(Info {
        fps: n(s, "fps"),
        frames: n(s, "frames") as usize,
        aspect: n(s, "aspect"),
        ground: n(s, "ground"),
        shots: s.get("shots").map(|a| a.arr()).unwrap_or(&[]).iter().map(|sh| (n(sh, "start") as usize, n(sh, "end") as usize, sh.get("name").and_then(|v| v.str()).unwrap_or("").to_string())).collect(),
    })
}

fn find_blender(cfg: &crate::library::Config) -> Result<PathBuf, String> {
    if let Some(b) = &cfg.blender {
        return if b.is_file() { Ok(b.clone()) } else { Err(format!("scena.json names Blender at {}, but there is no such file", b.display())) };
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for root in ["C:/Program Files/Blender Foundation", "/Applications/Blender.app/Contents/MacOS", "/usr/bin", "/usr/local/bin"] {
        let root = Path::new(root);
        for name in ["blender.exe", "Blender", "blender"] {
            if root.join(name).is_file() {
                found.push(root.join(name));
            }
        }
        if let Ok(rd) = std::fs::read_dir(root) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path().join("blender.exe");
                if p.is_file() {
                    found.push(p);
                }
            }
        }
    }
    found.sort();
    found.pop().ok_or_else(|| "Blender was not found. `render` needs it (check, build and frame do not): put {\"blender\": \"C:/path/to/blender.exe\"} in scena.json beside the program, or set SCENA_BLENDER".to_string())
}

/// Render a script file or a film .glb. Returns what to print and the exit code.
pub fn run(input: &str, job: &Job) -> Result<(String, u8), String> {
    if input.to_lowercase().ends_with(".glb") {
        let (_, cfg) = crate::new_store();
        return Ok((run_glb(Path::new(input), job, &cfg)?, 0));
    }
    let (src, base) = crate::read_script(input)?;
    let (mut store, cfg) = crate::new_store();
    run_script(&src, &base, job, &mut store, &cfg)
}

fn ready(job: &Job, cfg: &crate::library::Config) -> Result<(PathBuf, PathBuf), String> {
    if job.video.is_none() && job.strip.is_none() {
        return Err("render needs something to write: a video (.mp4), a strip (.png), or both".into());
    }
    if let Some(v) = &job.video {
        if !v.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
            return Err(format!("the video is written as .mp4; found {}", v.display()));
        }
    }
    let blender = find_blender(cfg)?;
    let work = cfg.cache.clone().unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&work).map_err(|e| format!("can't make {}: {e}", work.display()))?;
    Ok((blender, work))
}

pub fn run_glb(glb: &Path, job: &Job, cfg: &crate::library::Config) -> Result<String, String> {
    let (blender, work) = ready(job, cfg)?;
    blender_run(&blender, glb, job, &work)
}

/// Check a script, and if it is fine build it into a temporary .glb and render that.
pub fn run_script(src: &str, base: &Path, job: &Job, store: &mut crate::library::Store, cfg: &crate::library::Config) -> Result<(String, u8), String> {
    let (blender, work) = ready(job, cfg)?;
    let o = crate::engine::run(src, base, store);
    let mut text = o.text();
    let Some(sol) = o.sol.as_ref().filter(|_| o.status == "OK") else {
        text.push_str("- nothing was rendered: fix the errors above first\n");
        return Ok((text, o.exit()));
    };
    if sol.layout {
        return Err("this script ends in a scene, not a film, so there is nothing to render. `scena check --pictures` shows a layout".into());
    }
    let glb = work.join(format!("render_{}.glb", std::process::id()));
    crate::export::write(sol, &glb)?;
    let result = blender_run(&blender, &glb, job, &work);
    std::fs::remove_file(&glb).ok();
    text.push_str(&result?);
    Ok((text, 0))
}

fn blender_run(blender: &Path, glb: &Path, job: &Job, work: &Path) -> Result<String, String> {
    let inf = info(glb)?;
    if inf.frames == 0 || inf.shots.is_empty() {
        return Err("this file holds a layout, not a film: there is nothing to render".into());
    }
    let script = work.join("film.py");
    std::fs::write(&script, FILM_PY).map_err(|e| format!("can't write {}: {e}", script.display()))?;
    // The frames of the strip: the same ones `check` draws, so the two can be laid side by side.
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut legend = Vec::new();
    for (si, (f0, f1, name)) in inf.shots.iter().enumerate() {
        let fend = if si + 1 == inf.shots.len() { *f1 } else { f1.saturating_sub(1).max(*f0) };
        let mut picks: Vec<usize> = (0..job.frames).map(|k| if job.frames <= 1 { *f0 } else { f0 + ((fend - f0) as f64 * k as f64 / (job.frames - 1) as f64).round() as usize }).collect();
        picks.dedup();
        legend.push(format!("row {}: shot {}{} at {} s", si + 1, si + 1, if name.is_empty() { String::new() } else { format!(" '{name}'") }, picks.iter().map(|f| format!("{:.2}", *f as f64 / inf.fps)).collect::<Vec<_>>().join(", ")));
        rows.push(picks);
    }
    let rows_arg = rows.iter().map(|r| r.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join(";");
    let path_arg = |p: &Option<PathBuf>| -> Result<String, String> {
        match p {
            None => Ok("-".into()),
            Some(p) => {
                let abs = if p.is_absolute() { p.clone() } else { std::env::current_dir().map_err(|e| e.to_string())?.join(p) };
                if let Some(dir) = abs.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
                }
                Ok(abs.to_string_lossy().to_string())
            }
        }
    };
    let t = std::time::Instant::now();
    let out = Command::new(blender)
        .args(["-b", "--factory-startup", "-P"])
        .arg(&script)
        .arg("--")
        .arg(glb)
        .args([
            format!("{}", inf.fps),
            format!("{}", inf.frames),
            format!("{}", inf.aspect),
            format!("{}", inf.ground),
            format!("{}", job.height),
            format!("{}", job.samples),
            if job.cycles { "cycles".to_string() } else { "eevee".to_string() },
            path_arg(&job.video)?,
            path_arg(&job.strip)?,
            rows_arg,
        ])
        .output()
        .map_err(|e| format!("can't start Blender at {}: {e}", blender.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let said: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FILM ")).map(|l| &l[5..]).collect();
    let missing: Vec<String> = [&job.video, &job.strip].into_iter().flatten().filter(|p| !p.is_file()).map(|p| p.display().to_string()).collect();
    if !out.status.success() || !missing.is_empty() {
        let tail: Vec<&str> = stdout.lines().rev().filter(|l| !l.trim().is_empty()).take(12).collect::<Vec<_>>().into_iter().rev().collect();
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Blender did not finish the render{}. The end of what it said:\n{}\n{}", if missing.is_empty() { String::new() } else { format!(" ({} not written)", missing.join(", ")) }, tail.join("\n"), err.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")));
    }
    let mut text = String::new();
    for l in said {
        text.push_str(&format!("- {l}\n"));
    }
    if job.strip.is_some() {
        text.push_str(&format!("- strip rows: {}\n", legend.join("; ")));
    }
    text.push_str(&format!("- rendered by Blender in {:.1} s\n", t.elapsed().as_secs_f64()));
    Ok(text)
}
