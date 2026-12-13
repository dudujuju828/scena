//! One call from script text to a checked film: what the command line and the MCP server both run.

use crate::library::Store;
use crate::solve::{self, Diags, Sev, Solved};
use std::path::Path;

/// Errors that come from measuring the film, not from reading the script: the script is well formed
/// but the shot it describes is wrong (exit code 3, not 2).
const MEASURED: &[&str] = &["overlap", "out_of_frame", "hidden", "camera_inside", "camera_underground"];

pub struct Outcome {
    /// "OK", "REFUSED" (the checks found a wrong shot) or "ERROR" (the script itself is wrong).
    pub status: &'static str,
    pub diags: Diags,
    /// The film, whenever the script got far enough to place a camera. It is there for a REFUSED
    /// film too, so its picture can show what is wrong.
    pub sol: Option<Solved>,
    pub ms: f64,
}

impl Outcome {
    pub fn exit(&self) -> u8 {
        match self.status {
            "OK" => 0,
            "REFUSED" => 3,
            _ => 2,
        }
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let (e, w) = (self.diags.errors(), self.diags.0.iter().filter(|d| d.sev == Sev::Warn).count());
        let what = match &self.sol {
            Some(s) if s.layout => format!("layout of {} object{}", s.actors.len(), if s.actors.len() == 1 { "" } else { "s" }),
            Some(s) => format!("film of {:.2} s, {} shot{}, {} object{}", s.frames as f64 / s.fps, s.shots.len(), if s.shots.len() == 1 { "" } else { "s" }, s.actors.len(), if s.actors.len() == 1 { "" } else { "s" }),
            None => "the script was not laid out".to_string(),
        };
        let tail = match (e, w) {
            (0, 0) => String::new(),
            (0, w) => format!(", {w} warning{}", if w == 1 { "" } else { "s" }),
            (e, 0) => format!(", {e} error{}", if e == 1 { "" } else { "s" }),
            (e, w) => format!(", {e} error{}, {w} warning{}", if e == 1 { "" } else { "s" }, if w == 1 { "" } else { "s" }),
        };
        out.push_str(&format!("{}: {what}{tail} (checked in {:.0} ms)\n", self.status, self.ms));
        for sev in [Sev::Error, Sev::Warn] {
            for d in self.diags.0.iter().filter(|d| d.sev == sev) {
                out.push_str(&format!("{} {}: {}\n", if sev == Sev::Error { "ERROR" } else { "WARN" }, d.code, d.msg));
            }
        }
        if let Some(s) = &self.sol {
            for l in &s.report {
                out.push_str(l);
                out.push('\n');
            }
        }
        for d in self.diags.0.iter().filter(|d| d.sev == Sev::Note) {
            out.push_str(&format!("NOTE {}: {}\n", d.code, d.msg));
        }
        out
    }
}

pub fn run(src: &str, base: &Path, store: &mut Store) -> Outcome {
    let t = std::time::Instant::now();
    let mut diags = Diags::default();
    let sol = match crate::parser::parse(src).and_then(|s| crate::lang::run(&s)) {
        Err(e) => {
            diags.err("script", e);
            None
        }
        Ok(film) => solve::solve(&film, store, base, &mut diags),
    };
    let status = if diags.errors() == 0 {
        "OK"
    } else if sol.is_some() && diags.0.iter().filter(|d| d.sev == Sev::Error).all(|d| MEASURED.contains(&d.code)) {
        "REFUSED"
    } else {
        "ERROR"
    };
    Outcome { status, diags, sol, ms: t.elapsed().as_secs_f64() * 1000.0 }
}
