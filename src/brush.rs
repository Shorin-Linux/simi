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
    let (w, h) = ((15.0 * k).round().max(1.0) as u32, (30.0 * k).round().max(1.0) as u32);
    let data: Vec<u8> = (0..w * h).map(|i| {
        let p = (((i % w) as f32 + 0.5) / k, ((i / w) as f32 + 0.5) / k);
        let d = off(p, (3.0, 4.0), (12.0, 15.0)).min(off(p, (12.0, 15.0), (3.0, 26.0)));
        ((0.5 - (d - 2.0) * k).clamp(0.0, 1.0) * 255.0).round() as u8
    }).collect();
    Rc::new(Pixels { id, w, h, mask: true, data: data.into(), apart: None })
}

/// Colours over one another, neither multiplied by its alpha yet, but what comes out is.
fn over(under: [f32; 4], c: [u8; 4], k: f32) -> [f32; 4] { let a = f32::from(c[3]) / 255.0 * k; let v = |i: usize| f32::from(c[i]) * a + under[i] * (1.0 - a); [v(0), v(1), v(2), a * 255.0 + under[3] * (1.0 - a)] }
fn bgra(c: [f32; 4]) -> [u8; 4] { [c[2], c[1], c[0], c[3]].map(|v| v.round().clamp(0.0, 255.0) as u8) }
fn byte(v: f32) -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 }
/// How far from a line between two points.
fn off(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let t = ((e.0 * d.0 + e.1 * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0.0, 1.0);
    (e.0 - d.0 * t).hypot(e.1 - d.1 * t)
}

/// A ring that fills up from the top, with a light that keeps travelling along what's filled. Where its dots are is found out only once.
pub struct Ring { side: u32, /** How far around it's in the middle of the line, and half of the line, in pixels. */ far: f32, half: f32, /** Which one, how far along, and how much of it is on the line. */ dots: Vec<(u32, f32, f32)> }
impl Ring {
    pub fn is_for(&self, side: u32) -> bool { self.side == side }
    /// So long the light takes once around, in seconds.
    pub const ROUND: f32 = 2.2;
    /// `side` pixels wide and high.
    pub fn new(side: u32) -> Self { let n = side as f32; Self::with(side, n * 62.0 / 132.0, n * 3.0 / 132.0) }
    /// The same with a line so many pixels wide, right at the edge.
    pub fn at_edge(side: u32, line: f32) -> Self { Self::with(side, (side as f32 - line) / 2.0, line / 2.0) }
    fn with(side: u32, far: f32, half: f32) -> Self {
        let n = side as f32;
        let dots = (0..side * side).filter_map(|i| {
            let (x, y) = ((i % side) as f32 + 0.5 - n / 2.0, (i / side) as f32 + 0.5 - n / 2.0);
            let on = (0.5 + half - (x.hypot(y) - far).abs()).clamp(0.0, 1.0);
            (on > 0.0).then(|| (i, (x.atan2(-y) / std::f32::consts::TAU).rem_euclid(1.0), on))
        }).collect();
        Ring { side, far, half, dots }
    }
    /// `part` of it is filled, and it's been there for `t` seconds, or stands still.
    pub fn draw(&self, id: u32, part: f32, t: Option<f32>, full: [u8; 4], rest: [u8; 4]) -> Rc<Pixels> {
        let (part, n) = (part.clamp(0.0, 1.0), self.side as f32);
        let long = self.far * std::f32::consts::TAU;
        // Both ends are round.
        let end = |f: f32| { let a = f * std::f32::consts::TAU; (n / 2.0 + self.far * a.sin(), n / 2.0 - self.far * a.cos()) };
        let ends = [end(0.0), end(part)];
        // Two pieces, one within the other. They come from before the top and leave behind it.
        let head = t.map(|t| (t / Self::ROUND).fract() * 410.0 / 390.0 - 46.0 / 390.0);
        let lit = |f: f32, from: f32, to: f32| (((f - from).min(to - f)) * long + 0.5).clamp(0.0, 1.0);
        // White wouldn't be seen on a ring that's almost white itself.
        let shine = if (u32::from(full[0]) * 213 + u32::from(full[1]) * 715 + u32::from(full[2]) * 72) / 1000 < 215 { [255; 4] } else { [0, 0, 0, 255] };
        let mut data = vec![0u8; (self.side * self.side * 4) as usize];
        for &(i, f, on) in &self.dots {
            let p = ((i % self.side) as f32 + 0.5, (i / self.side) as f32 + 0.5);
            let k = if part >= 1.0 || part > 0.0 && f <= part { on } else if part > 0.0 { ends.iter().map(|e| (0.5 + self.half - (p.0 - e.0).hypot(p.1 - e.1)).clamp(0.0, 1.0)).fold(0.0, f32::max) } else { 0.0 };
            let mut c = over(over([0.0; 4], rest, on), full, k);
            // The round start is before the top.
            let f = if f > part && f > 0.5 { f - 1.0 } else { f };
            if let Some(h) = head && k > 0.0 { for (from, to, a) in [(h, h + 46.0 / 390.0, 0.28), (h + 12.0 / 390.0, h + 34.0 / 390.0, 0.5)] { let a = lit(f, from, to) * a * k; if a > 0.0 { c = over(c, shine, a); } } }
            data[i as usize * 4..][..4].copy_from_slice(&bgra(c));
        }
        Rc::new(Pixels::apart(id, self.side, self.side, data))
    }
}

/// Packages that pass under a magnifier, one after the other.
pub struct Strip { k: f32, w: usize, h: usize, /** How much of each dot of a package is on its lines, of 255. */ small: Vec<u8>, large: Vec<u8>, /** How much of each dot is glass, and how much its frame, in the part of the picture `around` says. */ glass: Vec<[u8; 2]> }
impl Strip {
    pub const HIGH: f32 = 104.0;
    /// From one to the next, and how long that takes. First they rest for a while.
    const STEP: f32 = 72.0;
    const EVERY: f32 = 1.2;
    const REST: f32 = 0.672;
    /// How far down the middle of all of it is.
    const MID: f32 = 48.0;
    /// One of them, `size` points wide.
    fn shape(k: f32, size: f32) -> Vec<u8> {
        const EDGES: [[f32; 4]; 10] = [[20.0, 4.0, 34.0, 11.5], [34.0, 11.5, 34.0, 28.5], [34.0, 28.5, 20.0, 36.0], [20.0, 36.0, 6.0, 28.5], [6.0, 28.5, 6.0, 11.5], [6.0, 11.5, 20.0, 4.0], [6.0, 11.5, 20.0, 19.0], [20.0, 19.0, 34.0, 11.5], [20.0, 19.0, 20.0, 36.0], [13.0, 7.7, 27.0, 15.2]];
        let (n, k) = (Self::side(k, size), k * size / 40.0);
        (0..n * n).map(|i| { let p = (((i % n) as f32 + 0.5) / k, ((i / n) as f32 + 0.5) / k); byte(0.5 + (1.3 - EDGES.iter().map(|e| off(p, (e[0], e[1]), (e[2], e[3]))).fold(99.0, f32::min)) * k) }).collect()
    }
    fn side(k: f32, size: f32) -> usize { (k * size).round().max(1.0) as usize }
    /// Where the magnifier is: from where, how wide, and how high from the top.
    fn around(&self) -> (i32, usize, usize) { ((self.w as f32 / 2.0 - 40.0 * self.k).floor() as i32, (86.0 * self.k).ceil() as usize + 1, ((94.0 * self.k).ceil() as usize).min(self.h)) }
    /// `wide` points of it at `k` pixels to the point.
    pub fn new(k: f32, wide: f32) -> Self {
        let mut s = Strip { k, w: Self::side(k, wide), h: Self::side(k, Self::HIGH), small: Self::shape(k, 40.0), large: Self::shape(k, 48.0), glass: vec![] };
        let (left, n, high) = s.around();
        let mid = (s.w as f32 / 2.0 - left as f32, Self::MID * k);
        let hold = |n: f32| (mid.0 + n * k, mid.1 + n * k);
        s.glass = (0..n * high).map(|i| {
            let p = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
            let far = (p.0 - mid.0).hypot(p.1 - mid.1);
            [byte(0.5 + 33.0 * k - far), byte((0.5 + 2.5 * k - (far - 35.5 * k).abs()).max(0.5 + 4.0 * k - off(p, hold(26.83), hold(39.56))))]
        }).collect();
        s
    }
    pub fn is_for(&self, k: f32) -> bool { self.k == k }
    /// How far they have come after so many seconds, and when they go on if they rest.
    fn at(t: f32) -> (f32, Option<f32>) { let u = t.rem_euclid(Self::EVERY); if u < Self::REST { (0.0, Some(Self::REST - u)) } else { (Self::STEP * ease([0.25, 0.1, 0.25, 1.0], (u - Self::REST) / (Self::EVERY - Self::REST)), None) } }
    /// Nothing moves for so long.
    pub fn rests(t: f32) -> Option<f32> { Self::at(t).1 }
    /// `dim` is what the packages have, `mark` the magnifier and what's under it, and `back` is behind that.
    pub fn draw(&self, id: u32, t: f32, dim: [u8; 4], mark: [u8; 4], back: [u8; 4]) -> Rc<Pixels> {
        let (k, w, gone) = (self.k, self.w, Self::at(t).0);
        let mut out = vec![0u8; w * self.h * 4];
        let ((left, wide, high), dark) = (self.around(), |c: [u8; 4]| [c[2], c[1], c[0], 255].map(u32::from));
        // `on` of 255 parts of a colour.
        let put = |o: &mut [u8], c: [u32; 4], on: u32| for (o, c) in o.iter_mut().zip(c) { *o = ((c * on + u32::from(*o) * (255 - on) + 127) / 255) as u8; };
        // One of them, its middle `x` points from the glass. Between two dots there's a bit of both, or it would tremble when it's slow.
        let one = |out: &mut [u8], shape: &[u8], size: f32, x: f32, c: [u8; 4], under: bool| {
            let (n, all, c) = (Self::side(k, size), u32::from(c[3]), dark(c));
            let (from, top) = (w as f32 / 2.0 + x * k - n as f32 / 2.0, (Self::MID * k - n as f32 / 2.0).round() as usize);
            let part = ((from - from.floor()) * 256.0) as u32;
            for x in 0..=n {
                let Some(at) = usize::try_from(from.floor() as i32 + x as i32).ok().filter(|at| *at < w) else { continue };
                // They fade towards both sides.
                let far = (at as f32 + 0.5) / w as f32;
                let fade = ((far.min(1.0 - far) / 0.28).min(1.0) * 255.0) as u32 * all / 255;
                let glass = usize::try_from(at as i32 - left).ok().filter(|x| *x < wide);
                if under && glass.is_none() { continue; }
                for y in 0..n.min(self.h.saturating_sub(top)) {
                    let on = (if x < n { u32::from(shape[y * n + x]) * (256 - part) } else { 0 } + if x > 0 { u32::from(shape[y * n + x - 1]) * part } else { 0 }) >> 8;
                    if on == 0 { continue; }
                    let on = on * if under { glass.filter(|_| top + y < high).map_or(0, |x| u32::from(self.glass[(top + y) * wide + x][0])) * all / 255 } else { fade } / 255;
                    if on > 0 { put(&mut out[((top + y) * w + at) * 4..][..4], c, on); }
                }
            }
        };
        let all = |out: &mut [u8], c: [u8; 4], which: usize| for y in 0..high { for x in 0..wide {
            let on = u32::from(self.glass[y * wide + x][which]);
            if on > 0 && let Some(x) = usize::try_from(left + x as i32).ok().filter(|x| *x < w) { put(&mut out[(y * w + x) * 4..][..4], dark(c), on * u32::from(c[3]) / 255); }
        } };
        let many = (w as f32 / k / Self::STEP / 2.0) as i32 + 1;
        for i in -many..=many + 1 { one(&mut out, &self.small, 40.0, i as f32 * Self::STEP - gone, dim, false); }
        all(&mut out, back, 0);
        for i in 0..2 { one(&mut out, &self.large, 48.0, i as f32 * Self::STEP - gone, mark, true); }
        all(&mut out, mark, 1);
        Rc::new(Pixels::apart(id, w as u32, self.h as u32, out))
    }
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
    #[test]
    fn a_ring_fills_up() {
        let r = Ring::new(208);
        let at = |p: &Pixels, f: f32| { let a = f * std::f32::consts::TAU; let d = 208.0 * 62.0 / 132.0; let (x, y) = ((104.0 + d * a.sin()) as usize, (104.0 - d * a.cos()) as usize); let i = x * 4; let mut v = [0; 4]; v.copy_from_slice(&p.row(y)[i..i + 4]); v };
        let (full, rest) = ([200, 0, 0, 255], [0, 0, 0, 20]);
        let p = r.draw(1, 0.25, None, full, rest);
        assert_eq!([at(&p, 0.01), at(&p, 0.2), at(&p, 0.24)], [[0, 0, 200, 255]; 3]);
        assert_eq!([at(&p, 0.3), at(&p, 0.6), at(&p, 0.95)], [[0, 0, 0, 20]; 3]);
        assert_eq!((at(&r.draw(1, 0.0, Some(0.5), full, rest), 0.1), at(&r.draw(1, 1.0, None, full, rest), 0.999)), ([0, 0, 0, 20], [0, 0, 200, 255]));
        // The light moves on, and never leaves what's filled.
        let when = |t: f32| (0..100).filter(|i| at(&r.draw(1, 0.5, Some(t), full, rest), *i as f32 / 100.0)[0] > 20).collect::<Vec<_>>();
        let (a, b) = (when(0.6), when(1.0));
        assert!(!a.is_empty() && a[0] < b[0] && b.iter().all(|i| *i <= 50) && when(1.9).is_empty(), "{a:?} {b:?} {:?}", when(1.9));
        assert!(p.data.iter().skip(3).step_by(4).filter(|a| **a > 0).count() < 9000);
        // Whatever the colour, it shows.
        for c in [[255, 255, 255, 255], [232, 244, 255, 255], [152, 204, 249, 255], [246, 211, 45, 255], [0, 0, 0, 255]] { let p = r.draw(1, 1.0, Some(1.0), c, rest); assert!((0..100).any(|i| { let v = at(&p, i as f32 / 100.0); (0..3).any(|k| v[k].abs_diff(c[2 - k]) > 60) }), "{c:?}"); }
    }
    #[test]
    fn packages_pass_by() {
        let s = Strip::new(2.0, 500.0);
        assert!(Strip::rests(0.1).is_some_and(|r| (r - 0.572).abs() < 0.001) && Strip::rests(0.9).is_none() && Strip::rests(1.3).is_some());
        let (dim, mark, back) = ([90, 90, 90, 255], [0, 0, 250, 255], [255, 255, 255, 255]);
        let p = |t: f32| s.draw(1, t, dim, mark, back);
        let a = p(0.0);
        assert_eq!((a.w, a.h, a.row(96)[0..4].to_vec()), (1000, 208, vec![0, 0, 0, 0]));
        // It ends where it began, one further, and is somewhere else in between.
        let same = |a: &Pixels, b: &Pixels| a.data.iter().zip(b.data.iter()).filter(|(a, b)| a.abs_diff(**b) > 3).count();
        assert!(same(&a, &p(1.2)) == 0 && same(&a, &p(1.199)) < 2000 && same(&a, &p(0.8)) > 9000, "{} {} {}", same(&a, &p(1.2)), same(&a, &p(1.199)), same(&a, &p(0.8)));
        // Any size there may be.
        for k in [1.0, 1.25, 1.5, 3.0] { for w in [100.0, 500.0, 777.0] { Strip::new(k, w).draw(1, 0.8, dim, mark, back); } }
        for n in [1, 2, 7, 104] { Ring::new(n).draw(1, 0.3, Some(0.3), dim, mark); }
    }
    /// How long one takes, and what they look like: `SIMI_OUT` is a folder.
    #[test]
    #[ignore = "to look at"]
    fn looks() {
        let d = std::path::PathBuf::from(std::env::var_os("SIMI_OUT").unwrap());
        let save = |n: &str, p: &Pixels| { let mut b = format!("P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", p.w, p.h).into_bytes(); for y in 0..p.h as usize { for c in p.row(y).chunks_exact(4) { let a = u32::from(c[3]).max(1); b.extend([c[2], c[1], c[0]].map(|v| (u32::from(v) * 255 / a).min(255) as u8)); b.push(c[3]); } } std::fs::write(d.join(format!("{n}.pam")), b).unwrap(); };
        for k in [1.0f32, 2.0] {
            let (s, r) = (Strip::new(k, 500.0), Ring::new((104.0 * k) as u32));
            let t = std::time::Instant::now();
            for i in 0..100 { std::hint::black_box(s.draw(1, 0.7 + i as f32 / 200.0, [0xb3, 0xc0, 0xcc, 255], [0x1c, 0x71, 0xd8, 255], [0xf3, 0xf8, 0xfd, 255])); }
            let a = t.elapsed() / 100;
            let t = std::time::Instant::now();
            for i in 0..100 { std::hint::black_box(r.draw(1, 0.6, Some(i as f32 / 50.0), [0x1c, 0x71, 0xd8, 255], [0x1c, 0x24, 0x2c, 0x14])); }
            let b = t.elapsed() / 100;
            let t = std::time::Instant::now();
            for _ in 0..20 { std::hint::black_box((Strip::new(k, 500.0), Ring::new((104.0 * k) as u32))); }
            println!("{k}: strip {a:?}, ring {b:?}, both to begin with {:?}", t.elapsed() / 20);
        }
        for (i, t) in [0.0, 0.74, 0.8, 0.9, 1.0, 1.15].into_iter().enumerate() { save(&format!("s{i}"), &Strip::new(2.0, 500.0).draw(1, t, [0xb3, 0xc0, 0xcc, 255], [0x1c, 0x71, 0xd8, 255], [0xf3, 0xf8, 0xfd, 255])); }
        for (i, t) in [0.0, 0.3, 0.7, 1.1, 1.5, 1.9].into_iter().enumerate() { save(&format!("r{i}"), &Ring::new(208).draw(1, 0.62, Some(t), [0x1c, 0x71, 0xd8, 255], [0x1c, 0x24, 0x2c, 0x14])); }
    }
}
