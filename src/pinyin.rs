//! What Chinese characters sound like, so that they're found by what's typed on a Latin keyboard.
//!
//! `pinyin.txt` has the characters of GB 2312 by syllable, without tones, from the readings in Unicode's Unihan database.
//! That comes under the Unicode License, © 1991-2026 Unicode, Inc., https://www.unicode.org/license.txt.

use std::sync::OnceLock;

/// Every character with each of its readings, in order.
fn all() -> &'static [(char, &'static str)] {
    static ALL: OnceLock<Vec<(char, &str)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<_> = include_str!("pinyin.txt").lines().filter_map(|l| l.split_once(' ')).flat_map(|(s, l)| l.chars().map(move |c| (c, s))).collect();
        v.sort_unstable();
        v
    })
}
/// How a character may be read.
pub fn of(c: char) -> impl Iterator<Item = &'static str> {
    let all = all();
    let from = all.partition_point(|a| a.0 < c);
    all[from..].iter().take_while(move |a| a.0 == c).map(|a| a.1)
}

/// How well something typed fits: every syllable written out up to the last one, or only what they begin with.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Fits { Short, Whole }

/// Whether `typed`, in small letters, is what a part of `s` sounds like, from the beginning of any of its characters. What isn't Chinese has to be there as it is.
pub fn find(s: &str, typed: &str) -> Option<Fits> {
    if typed.is_empty() || !typed.is_ascii() { return None; }
    s.char_indices().filter(|(_, c)| !c.is_ascii()).filter_map(|(i, _)| from(&s[i..], typed)).max()
}
/// The same, but only from the beginning of all of it.
pub fn starts(s: &str, typed: &str) -> Option<Fits> { if typed.is_empty() || s.is_ascii() { None } else { from(s, typed) } }

fn from(s: &str, typed: &str) -> Option<Fits> {
    let Some(c) = s.chars().next() else { return typed.is_empty().then_some(Fits::Whole) };
    let rest = &s[c.len_utf8()..];
    if c.is_ascii() {
        if c == ' ' { return from(rest, typed); }
        let t = typed.strip_prefix(c.to_ascii_lowercase())?;
        return if t.is_empty() { Some(Fits::Whole) } else { from(rest, t) };
    }
    of(c).filter_map(|r| {
        let same = r.bytes().zip(typed.bytes()).take_while(|(a, b)| a == b).count();
        // The last one may still be being typed.
        if same == typed.len() { return Some(Fits::Whole); }
        let whole = if same == r.len() { from(rest, &typed[same..]) } else { None };
        whole.or_else(|| (1..same + (same < r.len()) as usize).rev().find_map(|n| from(rest, &typed[n..])).map(|_| Fits::Short))
    }).max()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn found_by_its_sound() {
        for (s, t, how) in [
            ("微信", "weixin", Some(Fits::Whole)), ("微信", "weix", Some(Fits::Whole)), ("微信", "wx", Some(Fits::Short)), ("微信", "xin", Some(Fits::Whole)), ("微信", "wxin", Some(Fits::Short)), ("微信", "wa", None),
            ("腾讯聊天软件", "liaotian", Some(Fits::Whole)), ("腾讯聊天软件", "ltrj", Some(Fits::Short)), ("QQ音乐", "qqyinyue", None), ("QQ音乐", "yinyue", Some(Fits::Whole)), ("QQ音乐", "yinle", Some(Fits::Whole)),
            ("Firefox", "fire", None), ("", "a", None), ("微信", "", None), ("西安", "xian", Some(Fits::Whole)), ("微信", "微", None),
        ] { assert_eq!(find(s, t), how, "{s} {t}"); }
        assert_eq!((starts("QQ音乐", "qqyin"), starts("网易云音乐", "yin"), starts("firefox", "fi")), (Some(Fits::Whole), None, None));
    }
    #[test]
    fn characters_have_all_their_readings() {
        assert_eq!(of('乐').collect::<Vec<_>>(), ["le", "yue"]);
        assert!(of('a').next().is_none() && of('绿').any(|r| r == "lv") && all().len() > 6700);
    }
}
