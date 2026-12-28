//! The warning sign, drawn here as no theme's looks like it should.

use std::cell::RefCell;
use std::rc::Rc;

use bowu_ui::paint::Pixels;

const ORANGE: [f32; 3] = [242.0, 163.0, 27.0];

/// `size` points wide. A new one only when the scale has changed.
pub fn sign(scale: f32, size: f32) -> Option<Rc<Pixels>> {
    thread_local! { static LAST: RefCell<Option<Rc<Pixels>>> = const { RefCell::new(None) }; }
    let px = (size * scale).round().clamp(1.0, 1024.0) as u32;
    LAST.with_borrow_mut(|l| { if l.as_ref().is_none_or(|p| p.w != px) { *l = Some(Rc::new(Pixels { id: u32::MAX - px, w: px, h: px, mask: false, data: draw(px).into(), apart: None })); } l.clone() })
}

/// How far a point is from a line between two others.
fn off(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (d, e) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
    let t = ((e.0 * d.0 + e.1 * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-6)).clamp(0.0, 1.0);
    ((e.0 - d.0 * t).powi(2) + (e.1 - d.1 * t).powi(2)).sqrt()
}
/// Premultiplied BGRA: a triangle with round corners, with a bar and a dot on it, on a grid of 24.
fn draw(px: u32) -> Vec<u8> {
    let k = px as f32 / 24.0;
    let (a, b, c, round) = ((12.0, 4.7), (21.3, 19.0), (2.7, 19.0), 2.1);
    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for y in 0..px { for x in 0..px {
        let p = ((x as f32 + 0.5) / k, (y as f32 + 0.5) / k);
        let side = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        let edge = off(p, a, b).min(off(p, b, c)).min(off(p, c, a));
        let edge = if side(a, b) >= 0.0 && side(b, c) >= 0.0 && side(c, a) >= 0.0 { -edge } else { edge };
        let over = |d: f32| (0.5 - d * k).clamp(0.0, 1.0);
        let (all, mark) = (over(edge - round), over(off(p, (12.0, 8.8), (12.0, 13.6)) - 1.15).max(over(off(p, (12.0, 17.4), (12.0, 17.4)) - 1.35)));
        let v = |c: f32| ((c + (255.0 - c) * mark) * all).round() as u8;
        out.extend([v(ORANGE[2]), v(ORANGE[1]), v(ORANGE[0]), (all * 255.0).round() as u8]);
    } }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_triangle_with_a_mark() {
        let v = super::draw(96);
        let at = |x: usize, y: usize| { let i = (y * 96 + x) * 4; [v[i + 2], v[i + 1], v[i], v[i + 3]] };
        assert_eq!([at(2, 2), at(48, 40), at(48, 70), at(30, 74), at(48, 60)], [[0; 4], [255; 4], [255; 4], [242, 163, 27, 255], [242, 163, 27, 255]]);
    }
}
