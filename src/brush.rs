//! Pictures that are made here rather than read: the soft background, the arrows, glows and shadows. And how things move.

use std::rc::Rc;

use bowu_ui::paint::Pixels;

/// A CSS `cubic-bezier`, from 0 to 1.
pub fn ease([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 { return t.clamp(0.0, 1.0); }
    let at = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 { let m = (lo + hi) / 2.0; if at(x1, x2, m) < t { lo = m; } else { hi = m; } }
    at(y1, y2, lo)
}

/// One pixel wide, from one colour at the top to another.
pub fn slope(id: u32, a: [u8; 4], b: [u8; 4]) -> Rc<Pixels> {
    const N: u32 = 256;
    let data = (0..N).flat_map(|i| { let v = |c: usize| (f32::from(a[c]) + (f32::from(b[c]) - f32::from(a[c])) * i as f32 / (N - 1) as f32).round() as u8; [v(2), v(1), v(0), 255] }).collect();
    Rc::new(Pixels::apart(id, 1, N, data))
}

/// An arrow's shape, `k` pixels to the point: 15 by 30.
pub fn arrow(id: u32, k: f32) -> Rc<Pixels> {
    let off = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
        let t = ((e.0 * d.0 + e.1 * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0.0, 1.0);
        (e.0 - d.0 * t).hypot(e.1 - d.1 * t)
    };
    let (w, h) = ((15.0 * k).round().max(1.0) as u32, (30.0 * k).round().max(1.0) as u32);
    let data: Vec<u8> = (0..w * h).map(|i| {
        let p = (((i % w) as f32 + 0.5) / k, ((i / w) as f32 + 0.5) / k);
        let d = off(p, (3.0, 4.0), (12.0, 15.0)).min(off(p, (12.0, 15.0), (3.0, 26.0)));
        ((0.5 - (d - 2.0) * k).clamp(0.0, 1.0) * 255.0).round() as u8
    }).collect();
    Rc::new(Pixels { id, w, h, mask: true, data: data.into(), apart: None })
}

/// What a picture's shape leaves around it in one colour, `soft` pixels being the blur's standard deviation. It has `room` more on every side.
pub fn halo(id: u32, of: &Pixels, soft: f32, color: [u8; 3], alpha: f32) -> (Rc<Pixels>, u32) {
    // Three boxes are as good as the real thing.
    let r = ((soft * 1.88 / 2.0).round() as usize).max(1);
    let room = r * 3;
    let (w, h) = (of.w as usize + room * 2, of.h as usize + room * 2);
    let mut a = vec![0u32; w * h];
    for y in 0..of.h as usize { for (x, p) in of.row(y).chunks_exact(4).enumerate() { a[(y + room) * w + x + room] = u32::from(p[3]) << 8; } }
    let mut line = vec![];
    let mut run = |a: &mut [u32], start: usize, step: usize, n: usize| {
        line.clear();
        line.extend((0..n).map(|i| a[start + i * step]));
        let mut sum: u32 = line[..r.min(n)].iter().sum();
        for i in 0..n {
            if i + r < n { sum += line[i + r]; }
            a[start + i * step] = sum / (2 * r as u32 + 1);
            if i >= r { sum -= line[i - r]; }
        }
    };
    for _ in 0..3 { for y in 0..h { run(&mut a, y * w, 1, w); } for x in 0..w { run(&mut a, x, w, h); } }
    let data = a.into_iter().flat_map(|v| { let k = v as f32 / 256.0 / 255.0 * alpha; let c = |i: usize| (f32::from(color[i]) * k).round() as u8; [c(2), c(1), c(0), (k * 255.0).round() as u8] }).collect();
    (Rc::new(Pixels::apart(id, w as u32, h as u32, data)), room as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moves_like_a_browser() {
        // From one.
        for (c, t, want) in [([0.25, 0.1, 0.25, 1.0], 0.5, 0.802), ([0.4, 0.0, 0.2, 1.0], 0.5, 0.776), ([0.3, 1.6, 0.5, 1.0], 0.0, 0.0), ([0.3, 1.6, 0.5, 1.0], 1.0, 1.0)] { assert!((ease(c, t) - want).abs() < 0.01, "{c:?} {t}: {}", ease(c, t)); }
        // Past its aim and back.
        assert!((1..10).any(|i| ease([0.3, 1.6, 0.5, 1.0], i as f32 / 10.0) > 1.02));
    }
    #[test]
    fn a_halo_is_all_there_and_even() {
        let square = Pixels::apart(1, 40, 40, [9, 9, 9, 255].repeat(1600));
        let (h, room) = halo(2, &square, 4.0, [0, 0, 0], 1.0);
        let at = |x: u32, y: u32| h.row(y as usize)[x as usize * 4 + 3];
        assert_eq!((h.w, h.h), (40 + room * 2, 40 + room * 2));
        // Whole in the middle, half at the edge, nothing at the end.
        assert!(at(h.w / 2, h.h / 2) >= 253 && at(0, h.h / 2) <= 1 && at(room, h.h / 2).abs_diff(at(room - 1, h.h / 2)) < 30 && at(room, h.h / 2).abs_diff(127) < 25);
        for i in 0..h.w / 2 { assert!(at(i, h.h / 2).abs_diff(at(h.w - 1 - i, h.h / 2)) <= 1 && at(i, h.h / 2).abs_diff(at(h.w / 2, i)) <= 1); }
    }
    #[test]
    fn an_arrow_points_right() {
        let a = arrow(1, 2.0);
        let at = |x: u32, y: u32| a.data[(y * a.w + x) as usize];
        assert_eq!((a.w, a.h, at(23, 30), at(1, 30), at(6, 8), at(6, 51)), (30, 60, 255, 0, 255, 255));
    }
}
