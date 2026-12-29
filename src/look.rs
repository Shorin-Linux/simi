//! The window's colours: the theme's, or our own where it has none.

use bowu_core::theme::{Rgba, Theme};
use bowu_ui::el::Color;

pub struct Look {
    /** The background at the top. */ pub a: Color, /** And at the bottom. */ pub b: Color, pub ink: Color, pub dim: Color, /** What something stands on. */ pub card: Color, pub warn: Color,
    /** The focus, the folder's glow and how far something is. */ pub ring: Color, pub accent: Color, /** What's written on that. */ pub on: Color, pub soft: Color, pub over: Color, pub arrow: Color,
    /** The packages that pass by. */ pub faint: Color, /** What's behind the magnifier. */ pub glass: Color,
}
/// For those without colours of their own.
const LIGHT: Look = Look { a: [0xfb, 0xfd, 0xff, 255], b: [0xdf, 0xea, 0xf4, 255], ink: [0x1c, 0x24, 0x2c, 255], dim: [0x65, 0x71, 0x7d, 255], card: [255, 255, 255, 0xb0], warn: DARK_WARN, ring: [0x1c, 0x71, 0xd8, 255], accent: [0x1c, 0x71, 0xd8, 255], on: WHITE, soft: [0x1c, 0x24, 0x2c, 0x14], over: [0x1c, 0x24, 0x2c, 0x0e], arrow: [0x1c, 0x24, 0x2c, 0x8c], faint: [0xb3, 0xc0, 0xcc, 255], glass: [0xf3, 0xf8, 0xfd, 255] };
const WHITE: Color = [255; 4];
const DARK_WARN: Color = [0xb0, 0x68, 0x08, 255];
const LIGHT_WARN: Color = [0xf0, 0xb4, 0x5c, 255];

fn c(v: Rgba) -> Color { v.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8) }
pub fn a(c: Color, k: f32) -> Color { [c[0], c[1], c[2], (f32::from(c[3]) * k).round() as u8] }
pub fn mix(a: Color, b: Color, t: f32) -> Color { std::array::from_fn(|i| if i == 3 { 255 } else { (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8 }) }
/// How much light comes from it.
pub fn light(c: Color) -> f32 { let f = |i: usize| { let v = f32::from(c[i]) / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(0) + 0.7152 * f(1) + 0.0722 * f(2) }
/// How well one can be told from the other, from 1 to 21.
fn apart(a: Color, b: Color) -> f32 { let (x, y) = (light(a), light(b)); (x.max(y) + 0.05) / (x.min(y) + 0.05) }
pub fn look(t: &Theme) -> Look {
    if t.airy { return LIGHT; }
    let (view, chrome, ink, accent, on) = (c(t.view), c(t.chrome), c(t.text), c(t.accent), c(t.accent_text));
    // Some have a dark bar over light windows, and the texts are for those.
    let far = (0..3).map(|i| view[i].abs_diff(chrome[i])).max().unwrap_or(0);
    let bar = mix(view, chrome, (36.0 / f32::from(far.max(1))).min(1.0));
    let (upper, lower) = if light(view) > light(bar) { (view, bar) } else { (bar, view) };
    let (upper, lower) = (mix(upper, WHITE, 0.03), mix(lower, [0; 4], 0.06));
    // Nobody has checked whether they go together. Then there's as much of the text's colour in it as it takes.
    let seen = |least: f32| (0..=10).map(|i| mix(accent, ink, i as f32 / 10.0)).find(|&c| apart(c, upper).min(apart(c, lower)) >= least).unwrap_or(ink);
    let accent = seen(1.4);
    let on = if apart(on, accent) >= 3.0 { on } else { [ink, upper, lower].into_iter().max_by(|a, b| apart(*a, accent).total_cmp(&apart(*b, accent))).unwrap_or(ink) };
    // A card takes its colour away from the text's, so that can only be read better there.
    let (card, warn) = if light(ink) > light(upper) { ([0, 0, 0, 0x2e], LIGHT_WARN) } else { ([255, 255, 255, 0xb0], DARK_WARN) };
    let dim = [0.6, 0.7, 0.8].into_iter().find(|&k| [upper, lower].iter().all(|&g| apart(mix(g, ink, k), g) >= 3.5)).unwrap_or(0.9);
    let glass = mix(upper, lower, 0.44);
    Look { a: upper, b: lower, ink, dim: a(ink, dim), card, warn, ring: seen(2.5), accent, on, soft: a(ink, 0.1), over: a(ink, 0.07), arrow: a(ink, 0.5), faint: mix(glass, ink, 0.23), glass }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whatever_the_colours_it_can_be_read() {
        let hex = |s: &str| -> Rgba { std::array::from_fn(|i| if i == 3 { 1.0 } else { f32::from(u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()) / 255.0 }) };
        // The bar, the windows, the text, the accent and what's written on it.
        let of = |s: &str| { let v: Vec<Rgba> = s.split(' ').map(hex).collect(); look(&Theme { airy: false, chrome: v[0], view: v[1], text: v[2], accent: v[3], accent_text: v[4], menu: v[1], border: v[1], selected: v[3], icon_theme: String::new(), font: String::new(), font_size: 14.0 }) };
        let over = |ink: Color, on: Color| apart(mix(on, ink, f32::from(ink[3]) / 255.0), on);
        for (name, colours) in [
            ("dark", "30353b 1e1e1e ffffff 3584e4 ffffff"), ("light", "e0e5eb fffffe 323232 3584e4 ffffff"), ("matugen", "232a31 181c20 e0e3e8 98ccf9 003350"), ("warm", "f3e2d3 fff8f2 221a14 8c4f27 ffffff"),
            ("a light accent on white", "fafafa ffffff 1a1a1a e8f4ff 001d33"), ("and white on that", "fafafa ffffff 1a1a1a e8f4ff ffffff"), ("a dark accent on black", "000000 000000 e6e6e6 14203a ffffff"), ("and black on that", "101014 0b0b0d e6e6e6 14203a 000000"),
            ("all the same", "505050 505050 ffffff 505050 505050"), ("a dark bar", "2f343f ffffff 3b3e45 5294e2 ffffff"), ("a white bar", "ffffff 202020 eeeeee 5294e2 ffffff"),
        ] {
            let l = of(colours);
            for g in [l.a, l.b, mix(l.a, l.b, 0.5)] { for (what, c, least) in [("text", l.ink, 4.5), ("small text", l.dim, 3.4), ("arrows", l.arrow, 2.0), ("focus", l.ring, 2.4), ("button", l.accent, 1.35)] { let k = over(c, g); assert!(k >= least, "{name}: {what} {k:.2}"); } assert!(over(l.ink, mix(g, l.ink, 0.17)) >= 3.0, "{name}"); let k = mix(g, l.card, f32::from(l.card[3]) / 255.0); assert!(over(l.ink, k) >= 4.5 && over(l.dim, k) >= 3.4 && over(l.warn, k) >= 2.6, "{name}: on a card {:.2} {:.2} {:.2}", over(l.ink, k), over(l.dim, k), over(l.warn, k)); }
            assert!(apart(l.on, l.accent) >= 3.0, "{name}: {:.2}", apart(l.on, l.accent));
            assert!(apart(l.faint, l.glass) >= 1.25 && apart(l.ring, l.glass) >= 2.4, "{name}: {:.2}", apart(l.faint, l.glass));
            assert!(light(l.a) > light(l.b) && (0..3).all(|i| l.a[i].abs_diff(l.b[i]) < 60), "{name}: {:?} {:?}", l.a, l.b);
        }
        // Theirs, wherever that's good enough.
        let l = of("232a31 181c20 e0e3e8 98ccf9 003350");
        assert_eq!((l.accent, l.ring, l.on, l.dim), ([0x98, 0xcc, 0xf9, 255], [0x98, 0xcc, 0xf9, 255], [0, 0x33, 0x50, 255], [0xe0, 0xe3, 0xe8, 153]));
        assert_eq!(of("30353b 1e1e1e ffffff 3584e4 ffffff").ring, [0x35, 0x84, 0xe4, 255]);
    }
}
