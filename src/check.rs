//! Measure the solved film and say what was found, in numbers: is the subject in the picture, how
//! large, is anything in the way, does the camera pass through something, do objects overlap or
//! hang in the air. A wrong shot is refused here, before anything is written or rendered.

use crate::math::*;
use crate::solve::*;

fn corners(b: &(V3, V3)) -> [V3; 8] {
    let mut o = [[0.0; 3]; 8];
    for (c, p) in o.iter_mut().enumerate() {
        *p = [if c & 1 == 0 { b.0[0] } else { b.1[0] }, if c & 2 == 0 { b.0[1] } else { b.1[1] }, if c & 4 == 0 { b.0[2] } else { b.1[2] }];
    }
    o
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

/// Is the straight line from the camera to `target` blocked by this object's (rest-pose) surface?
fn blocks(a: &Actor, i: usize, from: V3, target: V3) -> bool {
    let d = sub(target, from);
    let l = len(d);
    if l < 0.05 {
        return false;
    }
    let o = add(a.anchor, mul(yaw_rot(sub(from, a.pos[i]), -a.yaw[i]), 1.0 / a.scale));
    let dir = yaw_rot(mul(d, 1.0 / l), -a.yaw[i]);
    a.asset.bvh().hit([o[0] as f32, o[1] as f32, o[2] as f32], [dir[0] as f32, dir[1] as f32, dir[2] as f32], ((l - 0.02) / a.scale) as f32).is_some()
}

pub fn measure(sol: &mut Solved, shot_desc: &[String], shot_actions: &[Vec<String>], d: &mut Diags, report: &mut Vec<String>) {
    let n = sol.actors.len();
    let frames = sol.frames;
    let time = |i: usize| i as f64 / sol.fps;
    let half = |s: V3| [s[0] / 2.0, s[1] / 2.0, s[2] / 2.0];

    // ------------------------------------------------------------------ objects against each other
    let step = (frames / 300).max(1);
    let sample: Vec<usize> = (0..=frames).step_by(step).chain(std::iter::once(frames)).collect();
    for a in 0..n {
        for b in a + 1..n {
            let (x, y) = (&sol.actors[a], &sol.actors[b]);
            let still = !x.moved && !x.turned && !y.moved && !y.turned;
            let (mut worst, mut when, mut rworst, mut rwhen) = (0.0f64, 0usize, 0.0f64, 0usize);
            for &i in if still { &sample[..1] } else { &sample[..] } {
                let dep = box_overlap(x.centre(i), half(x.size), x.yaw[i], y.centre(i), half(y.size), y.yaw[i]);
                if dep > worst {
                    (worst, when) = (dep, i);
                }
                if !x.tracks.is_empty() || !y.tracks.is_empty() {
                    let mid = |q: &Actor| q.world(i, mul(add(q.reach.0, q.reach.1), 0.5));
                    let rdep = box_overlap(mid(x), half(sub(x.reach.1, x.reach.0)), x.yaw[i], mid(y), half(sub(y.reach.1, y.reach.0)), y.yaw[i]);
                    if rdep > rworst {
                        (rworst, rwhen) = (rdep, i);
                    }
                }
            }
            if worst > 0.002 {
                d.err("overlap", format!("'{}' and '{}' stand in the same space: their boxes overlap by {:.2} m at {}. Move one of them or widen the gap", x.id, y.id, worst, secs(time(when))));
            } else if rworst > 0.005 {
                d.warn("reach_overlap", format!("the moving parts of '{}' or '{}' reach {:.2} m into the other's space (at {}). Their clips may swing one into the other: look at the picture, or widen the gap", x.id, y.id, rworst, secs(time(rwhen))));
            }
        }
    }
    if sol.ground > 0.0 {
        for a in &sol.actors {
            for (i, word) in [(0usize, "at the start"), (frames, "at the end")] {
                if i == frames && (frames == 0 || !a.moved) {
                    continue;
                }
                let z = a.pos[i][2];
                if z < -0.002 {
                    d.warn("sunk", format!("'{}' sits {:.2} m below the floor {word}. Set its height to 0", a.id, -z));
                } else if z > 0.002 {
                    let held = sol.actors.iter().any(|b| b.id != a.id && (z - (b.pos[i][2] + b.size[2])).abs() < 0.005 && b.inside(i, [a.pos[i][0], a.pos[i][1], b.pos[i][2]], &b.rest_box(), 0.0));
                    if !held {
                        d.warn("floating", format!("'{}' hangs {:.2} m above the floor {word} with nothing under it. Stand it on=\"something\", or leave its height at 0", a.id, z));
                    }
                }
            }
        }
    }

    if sol.layout {
        report.push("- layout only: nothing moves and there is no film. The picture shows it from the front right, and the plan from above".into());
        return;
    }

    // ------------------------------------------------------------------ the film, shot by shot
    let cuts = sol.shots.iter().filter(|s| s.cut).count();
    report.push(format!(
        "- film: {} at {} fps ({} frames), lens {} mm (sees {:.0} x {:.0} deg), {} shot{}, {} cut{}",
        secs(time(frames)),
        sol.fps,
        frames,
        sol.lens,
        2.0 * sol.th.atan().to_degrees(),
        2.0 * sol.tv.atan().to_degrees(),
        sol.shots.len(),
        if sol.shots.len() == 1 { "" } else { "s" },
        cuts,
        if cuts == 1 { "" } else { "s" }
    ));
    let mut sizes: Vec<(f64, f64)> = Vec::new(); // per shot: subject's share of the height at its start and end
    for si in 0..sol.shots.len() {
        let sh = &sol.shots[si];
        let last = si + 1 == sol.shots.len();
        let (f0, fend) = (sh.f0, if last { sh.f1 } else { sh.f1 - 1 });
        let who = if sh.point.is_some() { "the point".to_string() } else { names(&sh.subject.iter().map(|s| sol.actors[*s].id.clone()).collect::<Vec<_>>()) };

        // A glide travels from the last subject to this one: the new subject is judged once it has arrived,
        // and on the way the picture must keep hold of one or the other.
        let fa = (f0 + sh.glide).min(fend);
        if sh.glide > 0 && si > 0 {
            let before = &sol.shots[si - 1];
            let (mut worst, mut worst_at) = (1.0f64, f0);
            for i in f0..fa {
                let share = in_picture(sol, &sh.subject, sh.point, i).max(in_picture(sol, &before.subject, before.point, i));
                if share < worst {
                    (worst, worst_at) = (share, i);
                }
            }
            if worst < 0.3 {
                let shot_name = if sh.name.is_empty() { format!("shot {}", si + 1) } else { format!("shot {} '{}'", si + 1, sh.name) };
                d.warn("glide_lost", format!("in {shot_name} the glide shows neither subject at {} (at best {} of one is in the picture): the move will look like it is lost. Put the two closer together, give the glide an arc=, or cut", secs(time(worst_at)), pct(worst)));
            }
        }
        let (mut min_in, mut min_in_at) = (1.0f64, fa);
        let (mut hmin, mut hmax) = (f64::MAX, 0.0f64);
        let (mut wmin, mut wmax) = (f64::MAX, 0.0f64);
        let (mut h_first, mut h_last) = (0.0, 0.0);
        let mut centre_uv: Vec<Option<(f64, f64)>> = Vec::new();
        for i in fa..=fend {
            let c = &sol.cam[i];
            let mut pts: Vec<V3> = Vec::new();
            match sh.point {
                Some(p) => pts.push(p),
                None => {
                    for &s in &sh.subject {
                        let a = &sol.actors[s];
                        pts.extend(corners(&a.reach).iter().map(|l| a.world(i, *l)));
                    }
                }
            }
            let (mut lo, mut hi, mut seen) = ([f64::MAX; 2], [f64::MIN; 2], 0usize);
            for p in &pts {
                if let Some((u, v, _)) = sol.project(c, *p) {
                    seen += 1;
                    lo = [lo[0].min(u), lo[1].min(v)];
                    hi = [hi[0].max(u), hi[1].max(v)];
                }
            }
            let share = if seen == 0 {
                0.0
            } else {
                let area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
                let inside = (hi[0].min(1.0) - lo[0].max(0.0)).max(0.0) * (hi[1].min(1.0) - lo[1].max(0.0)).max(0.0);
                let part = if area > 1e-9 { inside / area } else if (0.0..=1.0).contains(&lo[0]) && (0.0..=1.0).contains(&lo[1]) { 1.0 } else { 0.0 };
                part * seen as f64 / pts.len() as f64
            };
            if share < min_in - 1e-9 {
                (min_in, min_in_at) = (share, i);
            }
            let h = if seen == pts.len() { hi[1] - lo[1] } else { 9.0 };
            hmin = hmin.min(h);
            hmax = hmax.max(h);
            let wd = if seen == pts.len() { hi[0] - lo[0] } else { 9.0 };
            wmin = wmin.min(wd);
            wmax = wmax.max(wd);
            if i == fa {
                h_first = h;
            }
            h_last = h;
            let mid = match sh.point {
                Some(p) => p,
                None => {
                    let mut m = [0.0; 3];
                    for p in &pts {
                        m = add(m, *p);
                    }
                    mul(m, 1.0 / pts.len() as f64)
                }
            };
            centre_uv.push(sol.project(c, mid).map(|(u, v, _)| (u, v)));
        }
        sizes.push((h_first, h_last));

        // Is anything between the camera and its subject?
        let (mut hid, mut hid_at, mut hid_by) = (0.0f64, f0, String::new());
        let ostep = ((fend - f0) / 48).max(1);
        for i in (f0..=fend).step_by(ostep) {
            let c = &sol.cam[i];
            let mut targets: Vec<V3> = Vec::new();
            match sh.point {
                Some(p) => targets.push(p),
                None => {
                    for &s in &sh.subject {
                        let a = &sol.actors[s];
                        let mid = mul(add(a.rest_box().0, a.rest_box().1), 0.5);
                        targets.push(a.world(i, mid));
                        targets.extend(corners(&a.rest_box()).iter().map(|l| a.world(i, lerp(mid, *l, 0.6))));
                    }
                }
            }
            let mut blocked = 0usize;
            let mut by = String::new();
            for t in &targets {
                for (oi, o) in sol.actors.iter().enumerate() {
                    if sh.subject.contains(&oi) {
                        continue;
                    }
                    if blocks(o, i, c.p, *t) {
                        blocked += 1;
                        if !by.contains(&format!("'{}'", o.id)) {
                            by.push_str(&format!("{}'{}'", if by.is_empty() { "" } else { " and " }, o.id));
                        }
                        break;
                    }
                }
            }
            let share = blocked as f64 / targets.len().max(1) as f64;
            if share > hid {
                (hid, hid_at, hid_by) = (share, i, by);
            }
        }

        // Where the camera goes.
        let (mut travel, mut peak, mut pan) = (0.0f64, 0.0f64, 0.0f64);
        let mut trouble: Option<(String, usize)> = None;
        let mut under: Option<usize> = None;
        for i in f0..=fend {
            let p = sol.cam[i].p;
            if sol.ground > 0.0 && p[2] < 0.03 && under.is_none() {
                under = Some(i);
            }
            let mut probe = vec![p];
            if i > f0 {
                let q = sol.cam[i - 1].p;
                let step = dist(p, q);
                travel += step;
                peak = peak.max(step * sol.fps);
                // The whole turn between two frames, a roll about the view line included.
                let (a, b) = (&sol.cam[i - 1], &sol.cam[i]);
                let trace = dot(a.r, b.r) + dot(a.u, b.u) + dot(a.f, b.f);
                pan = pan.max(((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees() * sol.fps);
                probe.extend([0.25, 0.5, 0.75].iter().map(|u| lerp(q, p, *u)));
            }
            if trouble.is_none() {
                for a in &sol.actors {
                    if probe.iter().any(|w| a.inside(i, *w, &a.reach, 0.03)) {
                        trouble = Some((a.id.clone(), i));
                        break;
                    }
                }
            }
        }

        let shot_name = if sh.name.is_empty() { format!("shot {}", si + 1) } else { format!("shot {} '{}'", si + 1, sh.name) };
        if let Some((id, i)) = &trouble {
            d.err("camera_inside", format!("in {shot_name} the camera is inside '{id}' at {} (it stands at {}). Move it out: a smaller fill or larger dist, another side, or rise()", secs(time(*i)), p3(sol.cam[*i].p)));
        }
        if let Some(i) = under {
            d.err("camera_underground", format!("in {shot_name} the camera is at or under the floor at {} (height {:.2} m). Raise it: a larger el or height, or rise()", secs(time(i)), sol.cam[i].p[2]));
        }
        if min_in < 0.5 {
            d.err("out_of_frame", format!("in {shot_name} only {} of {who} is in the picture at {}. Follow it (follow=\"aim\" or \"ride\"), use a smaller fill, or frame it elsewhere", pct(min_in), secs(time(min_in_at))));
        } else if min_in < 0.97 {
            d.warn("cropped", format!("in {shot_name} {who} is cut off by the edge of the picture: {} of it shows at {}. A smaller fill (or larger dist) leaves room for parts that swing out", pct(min_in), secs(time(min_in_at))));
        }
        if sh.point.is_none() && hmax < 0.08 && wmax < 0.08 {
            d.warn("too_small", format!("in {shot_name} {who} takes at most {} of the picture: it will read as a speck. Use a larger fill or a smaller dist", pct(hmax.max(wmax))));
        }
        if hid >= 0.6 {
            d.err("hidden", format!("in {shot_name} {hid_by} stands between the camera and {who}: {} of it is hidden at {}. Film from another side, or move {hid_by}", pct(hid), secs(time(hid_at))));
        } else if hid >= 0.2 {
            d.warn("partly_hidden", format!("in {shot_name} {hid_by} hides {} of {who} at {}", pct(hid), secs(time(hid_at))));
        }
        if pan > 240.0 {
            d.warn("whip", format!("in {shot_name} the camera swings at up to {pan:.0} deg/s, which smears on screen. Give the move more time, or raise lag"));
        }

        report.push(format!("- {shot_name} {}-{} (frames {}-{}): {}", secs(time(sh.f0)), secs(time(sh.f1)), sh.f0, sh.f1, shot_desc.get(si + usize::from(false)).cloned().unwrap_or_default()));
        let uv = |o: &Option<(f64, f64)>| o.map(|(u, v)| format!("({u:.2}, {v:.2})")).unwrap_or_else(|| "behind the camera".into());
        let (first, lastuv) = (centre_uv.first().cloned().flatten(), centre_uv.last().cloned().flatten());
        let place = if first.zip(lastuv).is_some_and(|(a, b)| (a.0 - b.0).abs() < 0.005 && (a.1 - b.1).abs() < 0.005) { format!("stays at {}", uv(&first)) } else { format!("goes from {} to {}", uv(&first), uv(&lastuv)) };
        let range = |lo: f64, hi: f64| if hi > 8.0 { "more than all".to_string() } else if (hi - lo) < 0.01 { pct(hi) } else { format!("{}-{}", pct(lo), pct(hi)) };
        let takes = if sh.point.is_some() { String::new() } else { format!(" takes {} of the height and {} of the width,", range(hmin, hmax), range(wmin, wmax)) };
        report.push(format!(
            "    in the picture: {who}{takes} {place} (0,0 is the top left, 1,1 the bottom right); {}; {}",
            if min_in >= 0.97 { if sh.point.is_some() { "it is in the picture throughout".to_string() } else { "all of it shows".to_string() } } else { format!("at worst {} of it shows (at {})", pct(min_in), secs(time(min_in_at))) },
            if hid < 0.05 { "nothing is in the way".to_string() } else { format!("{hid_by} hides up to {} of it (at {})", pct(hid), secs(time(hid_at))) }
        ));
        report.push(if travel < 0.005 && pan < 0.05 {
            format!("    camera: stands still at {}", p3(sol.cam[f0].p))
        } else if travel < 0.005 {
            format!("    camera: stands at {} and turns at up to {pan:.0} deg/s", p3(sol.cam[f0].p))
        } else {
            format!("    camera: goes from {} to {}, {:.2} m in all (peak {:.2} m/s), {}", p3(sol.cam[f0].p), p3(sol.cam[fend].p), travel, peak, if pan < 0.5 { "without turning".to_string() } else { format!("turning at up to {pan:.0} deg/s") })
        });
        match shot_actions.get(si) {
            Some(a) if !a.is_empty() => {
                for line in a {
                    report.push(format!("    action: {line}"));
                }
            }
            _ => report.push("    action: none".into()),
        }
    }

    // ------------------------------------------------------------------ cuts
    for si in 1..sol.shots.len() {
        let (a, b) = (&sol.shots[si - 1], &sol.shots[si]);
        if !b.cut || a.subject != b.subject || a.point != b.point || b.subject.is_empty() {
            continue;
        }
        let (i0, i1) = (b.f0 - 1, b.f0);
        let mid = |i: usize| {
            let mut m = [0.0; 3];
            for &s in &b.subject {
                m = add(m, sol.actors[s].centre(i));
            }
            mul(m, 1.0 / b.subject.len() as f64)
        };
        let (v0, v1) = (sub(sol.cam[i0].p, mid(i0)), sub(sol.cam[i1].p, mid(i1)));
        let angle = dot(norm(v0), norm(v1)).clamp(-1.0, 1.0).acos().to_degrees();
        let ratio = sizes[si].0 / sizes[si - 1].1.max(1e-9);
        if angle < 30.0 && (0.75..=1.33).contains(&ratio) {
            d.warn("jump_cut", format!("shots {} and {} show the same subject from nearly the same place ({angle:.0} deg apart, {} the size): the cut will look like a glitch. Change the side by 30 deg or more, change the size clearly, or drop the cut with blend=", si, si + 1, pct(ratio)));
        }
    }
}

/// The share of a subject (its reach box, corner by corner) that is inside the picture on frame `i`.
fn in_picture(sol: &Solved, subject: &[usize], point: Option<V3>, i: usize) -> f64 {
    let c = &sol.cam[i];
    let pts: Vec<V3> = match point {
        Some(p) => vec![p],
        None => subject.iter().flat_map(|&s| { let a = &sol.actors[s]; corners(&a.reach).into_iter().map(move |l| a.world(i, l)) }).collect(),
    };
    let (mut lo, mut hi, mut seen) = ([f64::MAX; 2], [f64::MIN; 2], 0usize);
    for p in &pts {
        if let Some((u, v, _)) = sol.project(c, *p) {
            seen += 1;
            lo = [lo[0].min(u), lo[1].min(v)];
            hi = [hi[0].max(u), hi[1].max(v)];
        }
    }
    if seen == 0 {
        return 0.0;
    }
    let area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
    let inside = (hi[0].min(1.0) - lo[0].max(0.0)).max(0.0) * (hi[1].min(1.0) - lo[1].max(0.0)).max(0.0);
    let part = if area > 1e-9 { inside / area } else if (0.0..=1.0).contains(&lo[0]) && (0.0..=1.0).contains(&lo[1]) { 1.0 } else { 0.0 };
    part * seen as f64 / pts.len().max(1) as f64
}
