#![allow(dead_code)]
use serde_json::{json, Value};

pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    A,
    B,
    Child,
}

pub fn classify(b: u8, g: u8, r: u8) -> Option<Mark> {
    let (b, g, r) = (b as i32, g as i32, r as i32);
    if r > 140 && b > 140 && g < 90 && (r - b).abs() < 60 {
        Some(Mark::A)
    } else if g > 140 && b > 140 && r < 90 && (g - b).abs() < 60 {
        Some(Mark::B)
    } else if g > 140 && r < 80 && b < 60 {
        Some(Mark::Child)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub rect: [f64; 4],
    pub pixels: usize,
}

pub fn find(fr: &Frame, m: Mark) -> Option<Found> {
    let mut cols = vec![0usize; fr.w];
    let mut rows = vec![0usize; fr.h];
    let mut n = 0;
    for y in 0..fr.h {
        for x in 0..fr.w {
            let i = y * fr.stride + x * 4;
            if classify(fr.bgra[i], fr.bgra[i + 1], fr.bgra[i + 2]) == Some(m) {
                cols[x] += 1;
                rows[y] += 1;
                n += 1;
            }
        }
    }
    if n < 64 {
        return None;
    }
    let span = |v: &[usize]| -> (usize, usize) {
        let peak = *v.iter().max().unwrap_or(&0);
        let hit = |c: &usize| *c * 2 >= peak && *c > 0;
        (
            v.iter().position(hit).unwrap_or(0),
            v.iter().rposition(hit).unwrap_or(0),
        )
    };
    let (x0, x1) = span(&cols);
    let (y0, y1) = span(&rows);
    Some(Found {
        rect: [
            x0 as f64,
            y0 as f64,
            (x1 - x0 + 1) as f64,
            (y1 - y0 + 1) as f64,
        ],
        pixels: n,
    })
}

fn luma(fr: &Frame, x: f64, y: f64) -> Option<bool> {
    if x < 0.0 || y < 0.0 || x as usize >= fr.w || y as usize >= fr.h {
        return None;
    }
    let i = y as usize * fr.stride + x as usize * 4;
    let sum = fr.bgra[i] as u32 + fr.bgra[i + 1] as u32 + fr.bgra[i + 2] as u32;
    Some(sum > 384)
}

pub const CELL: f64 = 12.0;
pub const CELL_GAP: f64 = 8.0;
pub const CELL_STEP: f64 = 14.0;

pub fn read_tick(fr: &Frame, a: &Found, scale: f64) -> Option<u8> {
    let mut v = 0u8;
    for bit in 0..8 {
        let x = a.rect[0] + a.rect[2] + (CELL_GAP + bit as f64 * CELL_STEP + CELL / 2.0) * scale;
        let y = a.rect[1] + CELL / 2.0 * scale;
        if luma(fr, x, y)? {
            v |= 1 << bit;
        }
    }
    Some(v)
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Expect {
    pub window: Option<[f64; 4]>,
    pub a: Option<[f64; 4]>,
    pub b: Option<[f64; 4]>,
    pub child: Option<[f64; 4]>,
    pub nominal_scale: f64,
}

fn r1(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn edge_error(found: &[f64; 4], want: &[f64; 4], origin: [f64; 2], scale: f64) -> f64 {
    let px = [
        (want[0] - origin[0]) * scale,
        (want[1] - origin[1]) * scale,
        want[2] * scale,
        want[3] * scale,
    ];
    let e = [
        found[0] - px[0],
        found[1] - px[1],
        found[0] + found[2] - px[0] - px[2],
        found[1] + found[3] - px[1] - px[3],
    ];
    e.iter().fold(0.0f64, |m, v| m.max(v.abs())) / scale
}

pub fn analyse(fr: &Frame, e: &Expect) -> Value {
    let (a, b, c) = (find(fr, Mark::A), find(fr, Mark::B), find(fr, Mark::Child));
    let mut out = json!({
        "size": [fr.w, fr.h],
        "mark_a": a.is_some(), "mark_b": b.is_some(), "child": c.is_some(),
    });
    let o = out.as_object_mut().unwrap();

    let mut scale = e.nominal_scale;
    let mut origin = e.window.map(|w| [w[0], w[1]]);
    if let (Some(a), Some(b), Some(ea), Some(eb)) = (a, b, e.a, e.b) {
        let dx = eb[0] - ea[0];
        if dx > 1.0 {
            scale = (b.rect[0] - a.rect[0]) / dx;
            if scale > 0.0 {
                let real = [ea[0] - a.rect[0] / scale, ea[1] - a.rect[1] / scale];
                if let Some(w) = e.window {
                    o.insert(
                        "content_offset_pt".into(),
                        json!([r1(w[0] - real[0]), r1(w[1] - real[1])]),
                    );
                }
                origin = Some(real);
            }
        }
        o.insert("measured_scale".into(), json!(r1(scale)));
    }
    if let Some(a) = a {
        if let Some(t) = read_tick(fr, &a, scale) {
            o.insert("tick".into(), json!(t));
        }
    }
    if let (Some(c), Some(ec)) = (c, e.child) {
        let area = ec[2] * ec[3] * scale * scale;
        if area > 0.0 {
            o.insert(
                "child_visible".into(),
                json!(r1((c.pixels as f64 / area).min(1.0))),
            );
        }
    }
    if let Some(w) = e.window {
        let naive = [w[0], w[1]];
        let mut m = serde_json::Map::new();
        for (name, f, want) in [("a", a, e.a), ("b", b, e.b), ("child", c, e.child)] {
            if let (Some(f), Some(want)) = (f, want) {
                m.insert(
                    name.into(),
                    json!(r1(edge_error(&f.rect, &want, naive, e.nominal_scale))),
                );
            }
        }
        o.insert("overlay_error_pt".into(), Value::Object(m));
    }
    if let (Some(c), Some(ec), Some(org)) = (c, e.child, origin) {
        o.insert(
            "child_error_corrected_pt".into(),
            json!(r1(edge_error(&c.rect, &ec, org, scale))),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(w: usize, h: usize) -> Frame {
        Frame {
            w,
            h,
            stride: w * 4 + 16,
            bgra: vec![230; (w * 4 + 16) * h],
        }
    }
    fn fill(fr: &mut Frame, r: [f64; 4], s: f64, off: [f64; 2], bgr: [u8; 3]) {
        let (x0, y0) = (((r[0] - off[0]) * s) as i64, ((r[1] - off[1]) * s) as i64);
        for y in y0..y0 + (r[3] * s) as i64 {
            for x in x0..x0 + (r[2] * s) as i64 {
                if x >= 0 && y >= 0 && (x as usize) < fr.w && (y as usize) < fr.h {
                    let i = y as usize * fr.stride + x as usize * 4;
                    fr.bgra[i..i + 3].copy_from_slice(&bgr);
                }
            }
        }
    }
    const WIN: [f64; 4] = [60.0, 80.0, 500.0, 300.0];
    const A: [f64; 4] = [76.0, 124.0, 60.0, 40.0];
    const B: [f64; 4] = [480.0, 330.0, 60.0, 40.0];
    const C: [f64; 4] = [250.0, 200.0, 120.0, 60.0];
    fn expect() -> Expect {
        Expect {
            window: Some(WIN),
            a: Some(A),
            b: Some(B),
            child: Some(C),
            nominal_scale: 2.0,
        }
    }
    fn scene(scale: f64, off: [f64; 2], w: usize, h: usize, child: bool, tick: u8) -> Frame {
        let mut fr = blank(w, h);
        fill(&mut fr, A, scale, off, [255, 0, 255]);
        fill(&mut fr, B, scale, off, [255, 255, 0]);
        for bit in 0..8 {
            let c = [
                A[0] + A[2] + CELL_GAP + bit as f64 * CELL_STEP,
                A[1],
                CELL,
                CELL,
            ];
            let v = if tick >> bit & 1 == 1 { 255 } else { 0 };
            fill(&mut fr, c, scale, off, [v, v, v]);
        }
        if child {
            fill(&mut fr, C, scale, off, [0, 255, 0]);
        }
        fr
    }

    #[test]
    fn aligned_retina_frame() {
        let v = analyse(
            &scene(2.0, [WIN[0], WIN[1]], 1000, 600, true, 0xA5),
            &expect(),
        );
        assert_eq!(v["measured_scale"], 2.0);
        assert_eq!(v["tick"], 0xA5);
        assert_eq!(v["child_visible"], 1.0);
        assert_eq!(v["overlay_error_pt"]["a"], 0.0);
        assert_eq!(v["overlay_error_pt"]["child"], 0.0);
        assert_eq!(v["content_offset_pt"], json!([0.0, 0.0]));
    }
    #[test]
    fn child_missing() {
        let v = analyse(
            &scene(2.0, [WIN[0], WIN[1]], 1000, 600, false, 1),
            &expect(),
        );
        assert_eq!(v["child"], false);
        assert!(v.get("child_visible").is_none());
    }
    #[test]
    fn shrunk_frame_is_reported_and_corrected() {
        let v = analyse(&scene(1.0, [40.0, 60.0], 600, 400, true, 7), &expect());
        assert_eq!(v["measured_scale"], 1.0);
        assert_eq!(v["content_offset_pt"], json!([20.0, 20.0]));
        assert!(v["overlay_error_pt"]["child"].as_f64().unwrap() > 20.0);
        assert_eq!(v["child_error_corrected_pt"], 0.0);
        assert_eq!(v["tick"], 7);
    }
    #[test]
    fn dimmed_parent_and_traffic_lights() {
        assert_eq!(classify(200, 10, 200), Some(Mark::A));
        assert_eq!(classify(64, 201, 40), None);
        assert_eq!(classify(255, 255, 255), None);
        assert_eq!(classify(10, 10, 10), None);
    }
    #[test]
    fn stray_pixels_do_not_stretch_the_box() {
        let mut fr = scene(2.0, [WIN[0], WIN[1]], 1000, 600, true, 0);
        fill(
            &mut fr,
            [62.0, 82.0, 4.0, 4.0],
            2.0,
            [60.0, 80.0],
            [0, 255, 0],
        );
        let c = find(&fr, Mark::Child).unwrap();
        assert_eq!(c.rect, [380.0, 240.0, 240.0, 120.0]);
    }
}
