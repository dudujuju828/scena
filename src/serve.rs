//! `scena serve`: a Model Context Protocol server on stdin/stdout (one JSON-RPC message per line).
//!
//! It stays running, so there is no start-up per call, and it keeps every model it has read: after
//! the first call a check costs only the solving and the drawing.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use crate::json::{self, Json};
use crate::library::{Library, Store};

const INSTRUCTIONS: &str = "Scena makes scenes and camera work from short scripts: objects from a library, placed \
relative to each other, and shots in which the camera follows what you name. Call scena_spec once for the language \
and scena_objects for the objects you may add. Iterate with scena_check: it writes nothing and returns the measured \
report (is the subject in the picture, how large, is anything in the way) with pictures from the film's own camera \
and a plan from above. When the report is OK, scena_build writes one .glb holding the objects, their motion and the \
camera. scena_render is the slow, finished look through Blender.";

fn tools() -> Json {
    let num = |d: &str| Json::Obj(vec![("type".into(), Json::Str("number".into())), ("description".into(), Json::Str(d.into()))]);
    let int = |d: &str| Json::Obj(vec![("type".into(), Json::Str("integer".into())), ("description".into(), Json::Str(d.into()))]);
    let st = |d: &str| Json::Obj(vec![("type".into(), Json::Str("string".into())), ("description".into(), Json::Str(d.into()))]);
    let bl = |d: &str| Json::Obj(vec![("type".into(), Json::Str("boolean".into())), ("description".into(), Json::Str(d.into()))]);
    let tool = |name: &str, desc: &str, props: Vec<(&str, Json)>, required: &[&str]| {
        Json::Obj(vec![
            ("name".into(), Json::Str(name.into())),
            ("description".into(), Json::Str(desc.into())),
            (
                "inputSchema".into(),
                Json::Obj(vec![
                    ("type".into(), Json::Str("object".into())),
                    ("properties".into(), Json::Obj(props.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
                    ("required".into(), Json::Arr(required.iter().map(|r| Json::Str(r.to_string())).collect())),
                ]),
            ),
        ])
    };
    let base = "Folder that .glb paths written in the script are relative to (default: the folder the server runs in). Library objects need none.";
    Json::Arr(vec![
        tool("scena_spec", "The whole Scena language on one screen. Read once before writing scripts.", vec![], &[]),
        tool(
            "scena_objects",
            "The objects a script may add by name: each with its size in metres (width x depth x height), triangle count and the clips it can play. Give words to narrow the list.",
            vec![("query", st("Words that must all appear in the name, category or tags, such as \"tree\" or \"props wood\". Leave out for the whole list."))],
            &[],
        ),
        tool(
            "scena_check",
            "Lay out and film a Scena script without writing anything. Returns the report (status OK, REFUSED or ERROR; where everything stands; per shot how large the subject is in the picture, whether all of it shows, whether anything hides it, how the camera travels; errors with the fix) and two pictures: a sheet of frames from the film's own camera, one row per shot, and a plan from above. Takes milliseconds once the models are loaded.",
            vec![
                ("script", st("Scena source. The last line is what gets built: a film, or a scene on its own for a layout.")),
                ("frames", int("Frames shown per shot, 1 to 12 (default 4), spread from the shot's first frame to its last.")),
                ("height", int("Height of each frame in the sheet in pixels, 60 to 720 (default 216).")),
                ("pictures", bl("Return the pictures (default true). false returns the report alone.")),
                ("base_dir", st(base)),
            ],
            &["script"],
        ),
        tool(
            "scena_frame",
            "One larger picture of one moment of the film, from its camera: for a closer look at what scena_check's sheet shows small.",
            vec![("script", st("Scena source.")), ("at", num("The moment, in seconds from the start of the film.")), ("height", int("Picture height in pixels, 120 to 1080 (default 540).")), ("base_dir", st(base))],
            &["script", "at"],
        ),
        tool(
            "scena_build",
            "Check a script and, if the report is OK, write the film as one .glb: every object with its meshes and textures, one animation \"film\" (the objects' travel, their clips on the film's clock, the camera's path with its cuts) and a camera \"FilmCamera\". Refuses (writes nothing) while the checks find errors.",
            vec![("script", st("Scena source.")), ("out", st("Path of the .glb to write.")), ("base_dir", st(base))],
            &["script", "out"],
        ),
        tool(
            "scena_render",
            "The finished look, drawn by Blender through the film's camera: a strip of frames (one row per shot, returned as a picture), a video, or both. Slow (seconds for a strip, minutes for a video): use scena_check while working and this at the end.",
            vec![
                ("script", st("Scena source. Give this or glb.")),
                ("glb", st("A film .glb written by scena_build. Give this or script.")),
                ("strip", st("Path of the strip picture (.png) to write.")),
                ("video", st("Path of the video (.mp4) to write.")),
                ("frames", int("Frames per shot in the strip, 1 to 12 (default 4).")),
                ("height", int("Frame height in pixels, 120 to 2160 (default 540 for a video, 270 for a strip alone).")),
                ("engine", st("\"eevee\" (fast, default) or \"cycles\" (ray traced, slow).")),
                ("base_dir", st(base)),
            ],
            &[],
        ),
    ])
}

fn text_content(s: String) -> Json {
    Json::Obj(vec![("type".into(), Json::Str("text".into())), ("text".into(), Json::Str(s))])
}

fn image_content(png: &[u8]) -> Json {
    Json::Obj(vec![("type".into(), Json::Str("image".into())), ("data".into(), Json::Str(json::base64(png))), ("mimeType".into(), Json::Str("image/png".into()))])
}

fn call(name: &str, args: &Json, store: &mut Store, cfg: &crate::library::Config) -> Result<(Vec<Json>, bool), String> {
    let s = |k: &str| args.get(k).and_then(|v| v.str()).map(String::from);
    let n = |k: &str, default: f64, lo: f64, hi: f64| -> Result<f64, String> {
        match args.get(k) {
            None | Some(Json::Null) => Ok(default),
            Some(v) => v.num().filter(|x| (lo..=hi).contains(x)).ok_or_else(|| format!("'{k}' must be a number from {lo} to {hi}")),
        }
    };
    let known: &[&str] = match name {
        "scena_spec" => &[],
        "scena_objects" => &["query"],
        "scena_check" => &["script", "frames", "height", "pictures", "base_dir"],
        "scena_frame" => &["script", "at", "height", "base_dir"],
        "scena_build" => &["script", "out", "base_dir"],
        "scena_render" => &["script", "glb", "strip", "video", "frames", "height", "engine", "base_dir"],
        _ => return Err(format!("unknown tool '{name}' (tools: scena_spec, scena_objects, scena_check, scena_frame, scena_build, scena_render)")),
    };
    if let Json::Obj(pairs) = args {
        if let Some((k, _)) = pairs.iter().find(|(k, _)| !known.contains(&k.as_str())) {
            return Err(format!("{name} does not read '{k}'. It reads: {}", if known.is_empty() { "nothing".to_string() } else { known.join(", ") }));
        }
    }
    let base = s("base_dir").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    // New models are picked up without a restart: the folders are listed again on every call.
    store.lib = Library::scan(&cfg.libraries);
    match name {
        "scena_spec" => Ok((vec![text_content(crate::SPEC.to_string())], false)),
        "scena_objects" => {
            let words: Vec<String> = s("query").unwrap_or_default().split_whitespace().map(String::from).collect();
            Ok((vec![text_content(crate::objects_text(&store.lib, &words))], false))
        }
        "scena_check" => {
            let src = s("script").ok_or("'script' is required")?;
            let (frames, height) = (n("frames", 4.0, 1.0, 12.0)? as usize, n("height", 216.0, 60.0, 720.0)? as usize);
            let o = crate::engine::run(&src, &base, store);
            let mut text = o.text();
            let mut content = Vec::new();
            if let (Some(sol), true) = (&o.sol, args.get("pictures").and_then(|v| v.bool()).unwrap_or(true)) {
                let t = std::time::Instant::now();
                let sheet = crate::preview::sheet(sol, frames, height, store.cache_dir.as_deref());
                let (plan, legend) = crate::preview::plan(sol, 560);
                text.push_str(&format!("- picture 1: what the film's camera sees; {}\n- picture 2: {legend}\n- pictures drawn in {:.0} ms\n", sheet.rows.join("; "), t.elapsed().as_secs_f64() * 1000.0));
                content.push(image_content(&sheet.img.png()));
                content.push(image_content(&plan.png()));
            }
            content.insert(0, text_content(text));
            Ok((content, o.status != "OK"))
        }
        "scena_frame" => {
            let src = s("script").ok_or("'script' is required")?;
            let height = n("height", 540.0, 120.0, 1080.0)? as usize;
            let o = crate::engine::run(&src, &base, store);
            let Some(sol) = &o.sol else { return Ok((vec![text_content(o.text())], true)) };
            let at = n("at", 0.0, 0.0, sol.frames as f64 / sol.fps)?;
            let i = ((at * sol.fps).round() as usize).min(sol.frames);
            let img = crate::preview::frame(sol, i, &sol.cam[i], (height as f64 * sol.aspect).round() as usize, height, store.cache_dir.as_deref());
            Ok((vec![text_content(format!("{}: frame {i} ({:.2} s, shot {}) from the film's camera, {} x {} px", o.status, sol.time(i), sol.shot_of(i) + 1, img.w, img.h)), image_content(&img.png())], false))
        }
        "scena_build" => {
            let src = s("script").ok_or("'script' is required")?;
            let out = PathBuf::from(s("out").ok_or("'out' is required: the path of the .glb to write")?);
            let o = crate::engine::run(&src, &base, store);
            let mut text = o.text();
            match (&o.sol, o.status) {
                (Some(sol), "OK") => {
                    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                        std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
                    }
                    let w = crate::export::write(sol, &out)?;
                    text.push_str(&format!("- wrote {}: {:.1} MB, {} meshes, {} materials, {} textures, {} animation tracks in one clip \"film\", camera \"FilmCamera\"\n", out.display(), w.bytes as f64 / 1e6, w.meshes, w.materials, w.textures, w.channels));
                }
                _ => text.push_str("- nothing was written: fix the errors above first\n"),
            }
            Ok((vec![text_content(text)], o.status != "OK"))
        }
        "scena_render" => {
            let (script, glb) = (s("script"), s("glb"));
            if script.is_some() == glb.is_some() {
                return Err("give exactly one of 'script' and 'glb'".into());
            }
            let (strip, video) = (s("strip").map(PathBuf::from), s("video").map(PathBuf::from));
            let job = crate::render::Job {
                frames: n("frames", 4.0, 1.0, 12.0)? as usize,
                height: n("height", if video.is_some() { 540.0 } else { 270.0 }, 120.0, 2160.0)? as usize,
                cycles: match s("engine").as_deref() {
                    None | Some("eevee") => false,
                    Some("cycles") => true,
                    Some(o) => return Err(format!("'engine' is \"eevee\" or \"cycles\"; found \"{o}\"")),
                },
                samples: 0,
                strip: strip.clone(),
                video,
            };
            let (text, code) = match (&script, &glb) {
                (Some(src), _) => crate::render::run_script(src, &base, &job, store, cfg)?,
                (None, Some(g)) => (crate::render::run_glb(std::path::Path::new(g), &job, cfg)?, 0),
                _ => unreachable!(),
            };
            let mut content = vec![text_content(text)];
            if let Some(png) = strip.filter(|p| code == 0 && p.is_file()).and_then(|p| std::fs::read(p).ok()) {
                content.push(image_content(&png));
            }
            Ok((content, code != 0))
        }
        _ => unreachable!(),
    }
}

pub fn serve() -> Result<ExitCode, String> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let (mut store, cfg) = crate::new_store();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = |id: &Json, body: (&str, Json)| Json::Obj(vec![("jsonrpc".into(), Json::Str("2.0".into())), ("id".into(), id.clone()), (body.0.into(), body.1)]);
        let err = |code: f64, msg: String| Json::Obj(vec![("code".into(), Json::Num(code)), ("message".into(), Json::Str(msg))]);
        let req = match json::parse(&line) {
            Ok(r) => r,
            Err(e) => {
                writeln!(stdout, "{}", reply(&Json::Null, ("error", err(-32700.0, format!("parse error: {e}")))).dump()).ok();
                stdout.flush().ok();
                continue;
            }
        };
        let Some(id) = req.get("id").cloned() else { continue }; // a notification: no reply
        let method = req.get("method").and_then(|m| m.str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Json::Obj(vec![]));
        let resp = match method {
            "initialize" => {
                let version = params.get("protocolVersion").and_then(|v| v.str()).unwrap_or("2025-06-18").to_string();
                reply(
                    &id,
                    (
                        "result",
                        Json::Obj(vec![
                            ("protocolVersion".into(), Json::Str(version)),
                            ("capabilities".into(), Json::Obj(vec![("tools".into(), Json::Obj(vec![]))])),
                            ("serverInfo".into(), Json::Obj(vec![("name".into(), Json::Str("scena".into())), ("version".into(), Json::Str(env!("CARGO_PKG_VERSION").into()))])),
                            ("instructions".into(), Json::Str(INSTRUCTIONS.into())),
                        ]),
                    ),
                )
            }
            "ping" => reply(&id, ("result", Json::Obj(vec![]))),
            "tools/list" => reply(&id, ("result", Json::Obj(vec![("tools".into(), tools())]))),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(Json::Obj(vec![]));
                let (content, is_error) = match call(name, &args, &mut store, &cfg) {
                    Ok(r) => r,
                    Err(e) => (vec![text_content(format!("ERROR: {e}"))], true),
                };
                reply(&id, ("result", Json::Obj(vec![("content".into(), Json::Arr(content)), ("isError".into(), Json::Bool(is_error))])))
            }
            _ => reply(&id, ("error", err(-32601.0, format!("method not found: {method}")))),
        };
        writeln!(stdout, "{}", resp.dump()).map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
    Ok(ExitCode::SUCCESS)
}
