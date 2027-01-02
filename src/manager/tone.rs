//! The colours of 软件: the design's where the theme has none of its own, and otherwise what follows from the theme's.

use qingqi::theme::Theme;
use qingqi::el::Color;

use crate::look::{a, light, look, mix};

#[derive(Clone, PartialEq, Debug)]
pub struct Tone {
    /** The background at the top, which menus and dialogs have as well. */ pub top: Color, /** And at the bottom. */ pub end: Color, /** Text, and what's less important. */ pub ink: Color, pub mute: Color,
    pub accent: Color, /** What's written on that. */ pub on: Color, pub red: Color, /** What's written on that. */ pub over: Color, pub green: Color, pub amber: Color,
    /** Where packages are from. */ pub repo: Color, pub aur: Color, pub flat: Color, pub image: Color,
    /** What cards are on. */ pub card: Color, /** The search field. */ pub field: Color,
    /** Lines between things, and around what's on top. */ pub line: Color, pub edge: Color, /** What the pointer is on. */ pub hover: Color, /** Buttons, and under the pointer. */ pub fill: Color, pub full: Color, /** What's chosen. */ pub pick: Color, /** Text that's selected. */ pub select: Color,
}

/// What's red, green, amber, from a repository, from the AUR, from Flathub and an AppImage, on something light and on something dark.
const HUES: [[Color; 7]; 2] = [
    [[0xc0, 0x26, 0x2d, 255], [0x1d, 0x7a, 0x45, 255], [0x95, 0x57, 0x06, 255], [0x1a, 0x62, 0xb8, 255], [0x8a, 0x3f, 0xa8, 255], [0x15, 0x7a, 0x55, 255], [0x7a, 0x55, 0x3a, 255]],
    [[0xff, 0x9a, 0x94, 255], [0x86, 0xd6, 0xa4, 255], [0xf0, 0xb4, 0x5c, 255], [0x8c, 0xc4, 0xf2, 255], [0xdf, 0xa6, 0xf0, 255], [0x7f, 0xd6, 0xae, 255], [0xd9, 0xb8, 0x9c, 255]],
];
const BLACK: Color = [0, 0, 0, 255];

pub fn tone(t: &Theme) -> Tone {
    let l = look(t);
    let dark = light(l.ink) > light(l.a);
    let (top, end, ink, mute, accent, on) = if t.airy { ([0xfc, 0xfd, 0xff, 255], [0xdf, 0xe9, 0xf4, 255], [0x1c, 0x22, 0x28, 255], [0x5d, 0x68, 0x73, 255], [0x1a, 0x6f, 0xd6, 255], [255; 4]) } else { (l.a, l.b, l.ink, l.dim, l.accent, l.on) };
    let deep = mix(end, BLACK, 0.16);
    let (card, field) = if dark { (a(deep, 0.6), deep) } else { ([255, 255, 255, 0xb0], if t.airy { [0xe2, 0xe8, 0xf0, 255] } else { mix(top, ink, 0.11) }) };
    let [red, green, amber, repo, aur, flat, image] = HUES[dark as usize];
    Tone { top, end, ink, mute, accent, on, red, over: if dark { deep } else { [255; 4] }, green, amber, repo, aur, flat, image, card, field, line: a(ink, 0.09), edge: a(ink, 0.12), hover: a(ink, 0.1), fill: a(ink, 0.09), full: a(ink, 0.15), pick: a(accent, 0.26), select: a(accent, 0.35) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qingqi::theme::Rgba;
    #[test]
    fn as_in_the_design() {
        let hex = |s: &str| -> Rgba { std::array::from_fn(|i| if i == 3 { 1.0 } else { f32::from(u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()) / 255.0 }) };
        let of = |airy, s: &str| { let v: Vec<Rgba> = s.split(' ').map(hex).collect(); tone(&Theme { airy, chrome: v[0], view: v[1], text: v[2], accent: v[3], accent_text: v[4], menu: v[1], border: v[1], selected: v[3], icon_theme: String::new(), font: String::new(), font_size: 14.0 }) };
        // The design's own dark colours, roughly, come out of a theme that has them.
        let t = of(false, "2a3037 1a1c21 e4e8ed 95cdf7 00344e");
        let near = |a: Color, b: [u8; 3], by: u8| (0..3).all(|i| a[i].abs_diff(b[i]) <= by);
        assert!(near(t.top, [0x2a, 0x30, 0x37], 8) && near(t.end, [0x18, 0x1a, 0x1f], 3) && near(t.field, [0x14, 0x17, 0x1b], 3), "{t:?}");
        assert_eq!((t.accent, t.on, t.red), ([0x95, 0xcd, 0xf7, 255], [0, 0x34, 0x4e, 255], HUES[1][0]));
        let t = of(true, "ffffff ffffff 000000 000000 ffffff");
        assert!((t.ink, t.red) == ([0x1c, 0x22, 0x28, 255], HUES[0][0]) && near(t.field, [0xe2, 0xe8, 0xf0], 5), "{t:?}");
        // On light colours of a theme everything is dark enough to be read, as it is on the design's.
        assert_eq!(of(false, "f3e2d3 fff8f2 221a14 8c4f27 ffffff").red, HUES[0][0]);
    }
}
