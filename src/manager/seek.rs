//! Finding programs by what's typed, among all there are, before the next letter comes.
//!
//! The name counts most: exactly that, then what begins with it, then one of its words, then anywhere in it. After that come
//! the words of the description, the category, the source, and what Chinese names sound like. Of several words each has to
//! fit. Only when there's nothing at all are loose letters looked for, as fzf does.

use crate::pinyin::{self, Fits};
use qingqi::{edit::TextEdit, lang};

use super::front::CATS;
use super::shelf::{Kind, PROGRAM, Rec, Shelf, UNSEEN};

const SAME: u8 = 100;
const BEGINS: u8 = 80;
const WORD: u8 = 60;
const INSIDE: u8 = 40;
const MORE: u8 = 20;
/// What a program with a face has before others that fit as well.
const KNOWN: u16 = 5;

/// How long what's typed may be, and each word, in characters, and how many words are looked for. All programs' names together aren't worth more, and each word means going through everything there is.
const LONGEST: usize = 256;
const LETTERS: usize = 64;
const WORDS: usize = 8;

/// What it's typed into.
pub fn field() -> TextEdit { TextEdit::upto(LONGEST) }
/// What's typed, as it's looked for: each word once.
pub fn words(s: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for w in s.split_whitespace() {
        let w: String = w.chars().flat_map(char::to_lowercase).take(LETTERS).collect();
        if !v.contains(&w) { v.push(w); }
        if v.len() == WORDS { break; }
    }
    v
}

fn low(b: u8) -> u8 { b.to_ascii_lowercase() }
/// Whether a word can begin after this.
fn edge(b: u8) -> bool { !b.is_ascii_alphanumeric() }

/// Every place in `text` where `word` is, whether that's in capitals or not. `word` is in small letters.
fn each(text: &[u8], word: &[u8], mut f: impl FnMut(usize)) {
    let Some(&first) = word.first() else { return };
    if text.len() < word.len() { return; }
    let last = text.len() - word.len();
    let mut test = |i: usize| if text[i..i + word.len()].iter().zip(word).all(|(a, b)| low(*a) == *b) { f(i); };
    let mut at = 0;
    #[cfg(target_arch = "x86_64")]
    if word.len() > 1 {
        use std::arch::x86_64::*;
        // Two letters at once are rare enough. Capitals differ from small ones in one bit, and so do some signs, which `test` sorts out.
        let bit = |b: u8| if b.is_ascii_lowercase() { 0x20 } else { 0 };
        // SAFETY: every x86-64 has SSE2, and all that's read is before `text.len()`.
        unsafe {
            let (a, b) = (_mm_set1_epi8(first as i8), _mm_set1_epi8(word[1] as i8));
            let (x, y) = (_mm_set1_epi8(bit(first)), _mm_set1_epi8(bit(word[1])));
            while at + 17 <= text.len() && at <= last {
                let p = text.as_ptr().add(at);
                let one = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(p.cast()), x), a);
                let two = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(p.add(1).cast()), y), b);
                let mut hits = _mm_movemask_epi8(_mm_and_si128(one, two)) as u32;
                while hits != 0 { let i = at + hits.trailing_zeros() as usize; if i <= last { test(i); } hits &= hits - 1; }
                at += 16;
            }
        }
    }
    while at <= last { if low(text[at]) == first { test(at); } at += 1; }
}

/// How well a word fits each package. 0 where it doesn't.
fn fits(s: &Shelf, word: &str) -> Vec<u8> {
    let (recs, w) = (s.recs(), word.as_bytes());
    let mut out = vec![0u8; recs.len()];
    let (names, texts) = (s.names(), s.texts());
    // The places come in order, and so do the lines.
    let mut at = 0;
    let line = |at: &mut usize, i: usize, start: fn(&Rec) -> u32| { while recs.get(*at + 1).is_some_and(|r| start(r) as usize <= i) { *at += 1; } *at };
    each(names, w, |i| {
        let n = line(&mut at, i, |r| r.name);
        let (before, after) = (if i == 0 { b'\n' } else { names[i - 1] }, names.get(i + w.len()).copied().unwrap_or(b'\n'));
        let begins = matches!(before, b'\n' | b'\t');
        let v = if begins && matches!(after, b'\n' | b'\t') { SAME } else if begins { BEGINS } else if edge(before) { WORD } else if word.chars().nth(1).is_some() { INSIDE } else { 0 };
        if let Some(o) = out.get_mut(n) { *o = (*o).max(v); }
    });
    let flats = recs.partition_point(|r| s.sources.get(r.source as usize).is_none_or(|k| k.kind != Kind::Flat));
    // What flatpak calls a program begins with somebody's address. Only its end is a name.
    for i in flats..recs.len() {
        let (name, title) = (s.name(i as u32), s.title(i as u32));
        // What belongs to other programs is only called what it says.
        let last = if recs[i].flags & PROGRAM != 0 { name.rsplit('.').next().unwrap_or(name) } else { "" };
        out[i] = [last, title, s.alias(i as u32)].iter().map(|t| how(&t.to_lowercase(), word)).max().unwrap_or(0);
    }
    let mut at = 0;
    each(texts, w, |i| {
        if i > 0 && !edge(texts[i - 1]) && w[0].is_ascii() { return; }
        let n = line(&mut at, i, |r| r.text);
        if let Some(o) = out.get_mut(n) { *o = (*o).max(MORE); }
    });
    // Categories and sources by their names, and what's written in Chinese by how it sounds.
    let cats: Vec<bool> = std::iter::once(false).chain(CATS.iter().map(|c| if lang::zh() { c.1.contains(word) || w.len() > 1 && pinyin::starts(c.1, word) == Some(Fits::Whole) } else { w.len() > 2 && c.0.to_lowercase().starts_with(word) })).collect();
    let from: Vec<bool> = s.sources.iter().map(|k| k.name.to_lowercase().starts_with(word)).collect();
    if cats.contains(&true) || from.contains(&true) {
        for (o, r) in out.iter_mut().zip(recs) { if *o == 0 && (cats.get(r.cat as usize) == Some(&true) || from.get(r.source as usize) == Some(&true)) { *o = MORE; } }
    }
    if w.len() > 2 && word.is_ascii() {
        for (i, (o, r)) in (0..).zip(out.iter_mut().zip(recs)) {
            if r.flags & PROGRAM != 0 && *o < BEGINS { *o = [s.title(i), s.alias(i)].iter().map(|t| short(t, w)).max().unwrap_or(0).max(*o); }
        }
    }
    if w.len() > 1 && word.is_ascii() {
        for &i in s.han() {
            let Some(o) = out.get_mut(i as usize).filter(|o| **o < BEGINS) else { continue };
            let title = s.title(i);
            let v = match (pinyin::starts(title, word), pinyin::find(title, word)) {
                (Some(Fits::Whole), _) => BEGINS, (Some(Fits::Short), _) | (_, Some(Fits::Whole)) => WORD, (_, Some(Fits::Short)) => INSIDE,
                _ => if w.len() > 2 && pinyin::find(s.about(i), word) == Some(Fits::Whole) { MORE } else { 0 },
            };
            *o = (*o).max(v);
        }
    }
    out
}
/// The same for one name, all in small letters.
fn how(t: &str, w: &str) -> u8 {
    if t == w { return SAME; }
    if t.starts_with(w) { return BEGINS; }
    let mut best = 0;
    each(t.as_bytes(), w.as_bytes(), |i| best = best.max(if i > 0 && edge(t.as_bytes()[i - 1]) { WORD } else if w.chars().nth(1).is_some() { INSIDE } else { 0 }));
    best
}

/// "vscode" for "Visual Studio Code": the first letter of each word or all of it, from the first one on. It's as good as the name itself if nothing is left.
fn short(t: &str, w: &[u8]) -> u8 {
    fn take(words: &[&[u8]], w: &[u8], n: usize) -> u8 {
        if w.is_empty() { return if n < 2 { 0 } else if words.is_empty() { BEGINS } else { WORD }; }
        let Some((first, rest)) = words.split_first() else { return 0 };
        let most = first.iter().zip(w).take_while(|(a, b)| low(**a) == **b).count();
        // The last one may still be being typed.
        if most == w.len() && most > 1 && most < first.len() { return if n > 0 { WORD } else { 0 }; }
        [most, 1].iter().filter(|m| **m > 0 && **m <= most && (**m == 1 || **m == first.len())).map(|m| take(rest, &w[*m..], n + 1)).max().unwrap_or(0)
    }
    if !t.is_ascii() { return 0; }
    let v: Vec<&[u8]> = t.as_bytes().split(|b| edge(*b)).filter(|x| !x.is_empty()).take(8).collect();
    take(&v, w, 0)
}

/// The letters of a word one after another, close together, and the first one where a word begins. Says where they are, in characters.
fn loose(t: &str, w: &str) -> Option<Vec<usize>> {
    if w.chars().count() < 3 { return None; }
    // Most don't even have the letters, which is quickly seen.
    if t.is_ascii() && { let mut t = t.bytes(); !w.bytes().all(|c| t.any(|b| low(b) == c)) } { return None; }
    let t: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
    let mut at = vec![];
    for c in w.chars() { let from = at.last().map_or(0, |i| i + 1); at.push(from + t[from..].iter().position(|x| *x == c)?); }
    let (first, last) = (at[0], *at.last()?);
    ((first == 0 || !t[first - 1].is_ascii_alphanumeric()) && (last - first) * 2 < w.chars().count() * 5).then_some(at)
}

/// What fits, the best first. Every package by itself, or with `together` each program once, as its first source.
pub fn find(s: &Shelf, words: &[String], together: bool, wanted: impl Fn(u32) -> bool) -> Vec<u32> {
    if words.is_empty() { return vec![]; }
    let recs = s.recs();
    let fit: Vec<Vec<u8>> = words.iter().map(|w| fits(s, w)).collect();
    // How well, how far in front, and which one: all in one number, the best being the smallest.
    let mut v: Vec<(u64, u32)> = vec![];
    let good = |i: usize, sum: u16| { let r = &recs[i]; let known = r.flags & PROGRAM != 0 && matches!(r.mark, 0 | UNSEEN); (u64::from(u16::MAX - sum - if known { KNOWN } else { 0 }) << 32 | u64::from(r.rank), i as u32) };
    for i in 0..recs.len() {
        let mut sum = 0;
        for f in &fit { let n = f[i]; if n == 0 { sum = 0; break; } sum += u16::from(n); }
        if sum > 0 && wanted(i as u32) { v.push(good(i, sum)); }
    }
    if v.is_empty() {
        for i in 0..recs.len() { if wanted(i as u32) && words.iter().all(|w| loose(shown(s, i as u32), w).is_some()) { v.push(good(i, 1)); } }
    }
    v.sort_unstable();
    if !together { return v.into_iter().map(|x| x.1).collect(); }
    let mut seen = vec![false; recs.len()];
    v.into_iter().map(|x| recs[x.1 as usize].lead).filter(|i| seen.get_mut(*i as usize).is_some_and(|s| !std::mem::replace(s, true))).collect()
}

/// What a package is called in the list.
pub fn shown(s: &Shelf, i: u32) -> &str { if matches!(s.kind(i), Kind::Flat | Kind::Image) { s.title(i) } else { s.name(i) } }

/// Which characters of a name are what's typed.
pub fn marks(name: &str, words: &[String]) -> Vec<bool> {
    let t: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let mut out = vec![false; t.len()];
    for w in words {
        let w: Vec<char> = w.chars().collect();
        // The place that counts most is shown.
        let at = (0..(t.len() + 1).saturating_sub(w.len())).filter(|i| t[*i..].starts_with(&w)).min_by_key(|i| (*i > 0 && t[i - 1].is_ascii_alphanumeric(), *i));
        match at { Some(i) => out[i..i + w.len()].fill(true), None => for i in loose(name, &w.iter().collect::<String>()).unwrap_or_default() { if let Some(o) = out.get_mut(i) { *o = true; } } }
    }
    out
}

/// Whether a name is what's typed or begins with it, so that it comes before everything that only has it somewhere.
pub fn is_like(title: &str, name: &str, words: &[String]) -> bool { words.first().is_some_and(|w| [title, name].iter().any(|t| t.to_lowercase().starts_with(w.as_str()))) }

#[cfg(test)]
mod tests {
    use super::super::shelf::{Draft, Orders, Source, tests::draft, write};
    use super::*;

    fn shelf() -> Shelf {
        let mut v = vec![draft("firefox", "Firefox", "开源浏览器", 0), draft("fire", "fire", "Something hot", 0), draft("libfirefly", "libfirefly", "A library", 0), draft("my-fire", "my-fire", "", 0), draft("vlc", "VLC", "Plays media", 0),
            draft("neovim-nightly-bin", "neovim-nightly-bin", "", 1), draft("wechat-bin", "微信", "腾讯聊天软件", 1), draft("org.fire.Other", "Other", "", 2), draft("org.mozilla.firefox", "Firefox", "Browser", 2)];
        for (i, d) in v.iter_mut().enumerate() { (d.rec.lead, d.rec.rank) = (i as u32, i as u32); }
        (v[0].rec.next, v[8].rec.lead, v[0].rec.flags, v[8].rec.flags, v[0].rec.cat, v[6].rec.cat) = (8, 0, PROGRAM, PROGRAM, 2, 1);
        let from = [(Kind::Repo, "extra"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        Shelf::of(&write(0, &from, &v, &Orders { han: vec![0, 6], ..Default::default() })).unwrap()
    }
    fn ask(s: &str, together: bool) -> Vec<String> { let l = shelf(); find(&l, &words(s), together, |_| true).into_iter().map(|i| l.name(i).to_owned()).collect() }

    #[test]
    fn the_better_it_fits_the_earlier_it_comes() {
        assert_eq!(ask("fire", false), ["fire", "firefox", "org.mozilla.firefox", "my-fire", "libfirefly"]);
        assert_eq!(ask("fire", true), ["fire", "firefox", "my-fire", "libfirefly"]);
        assert_eq!(ask("FireFox", true), ["firefox"]);
        // Not by whose address it has.
        assert!(!ask("fire", false).contains(&"org.fire.Other".into()) && ask("mozilla", false).is_empty());
        assert_eq!((ask("other", false), ask("f", false).len()), (vec!["org.fire.Other".to_owned()], 5));
    }
    #[test]
    fn it_looks_at_more_than_names() {
        assert_eq!((ask("浏览器", true), ask("聊天", false), ask("微", true)), (vec!["firefox".to_owned()], vec!["wechat-bin".to_owned()], vec!["wechat-bin".to_owned()]));
        for w in ["weixin", "wx", "liaotian", "tengxun", "lt"] { assert_eq!(ask(w, true) == ["wechat-bin"], w != "lt", "{w}"); }
        // Words of a text only from where they begin.
        assert_eq!((ask("media", true), ask("edia", true), ask("aur", false).len()), (vec!["vlc".to_owned()], vec![], 2));
        // Several of them in any order, and each of them somewhere.
        assert_eq!((ask("extra vlc", true), ask("media vlc", true), ask("media fire", true)), (vec!["vlc".to_owned()], vec!["vlc".to_owned()], vec![]));
    }
    #[test]
    fn categories_by_their_english_names() {
        if !lang::in_english("manager::seek::tests::categories_by_their_english_names") { return; }
        assert_eq!((ask("Browsers", false), ask("聊天", false), ask("ga", true)), (vec!["firefox".to_owned()], vec!["wechat-bin".to_owned()], vec![]));
    }
    #[test]
    fn loose_letters_only_when_theres_nothing_else() {
        assert_eq!((ask("nvm", true), ask("ffx", true), ask("vc", true), ask("zzz", true)), (vec!["neovim-nightly-bin".to_owned()], vec!["firefox".to_owned()], vec![], vec![]));
        assert_eq!(["vscode", "vsc", "vsco", "visualstudio", "vcode", "visual", "studioc", "visuals"].map(|w| short("Visual Studio Code", w.as_bytes())), [BEGINS, BEGINS, WORD, WORD, 0, 0, 0, WORD]);
        assert_eq!((short("File Renamer", b"fire"), short("GNU Image Manipulation Program", b"gimp"), short("Steam", b"steam")), (0, BEGINS, 0));
        assert!(ask("", true).is_empty() && ask("   ", false).is_empty());
        // Capitals, a sign that's a letter in small only, one that comes too early, and one that isn't there.
        assert_eq!([("NeoVim", "nvm"), ("Neo\u{212a}", "nek"), ("vim-neo", "nvm"), ("NeoVim", "nvx"), ("NeoVim", "nvé")].map(|(t, w)| loose(t, w)), [Some(vec![0, 3, 5]), Some(vec![0, 1, 3]), None, None, None]);
    }
    #[test]
    fn what_was_typed_is_marked() {
        let at = |n: &str, w: &str| marks(n, &words(w)).iter().map(|m| if *m { '^' } else { '.' }).collect::<String>();
        assert_eq!((at("firefox", "fox"), at("afire-fire", "fire"), at("neovim", "nvm"), at("微信 WeChat", "we"), at("vlc", "x")), ("....^^^".into(), "......^^^^".into(), "^..^.^".into(), "...^^....".into(), "...".into()));
        assert_eq!(at("firefox", "fire fox"), "^^^^^^^");
    }
    #[test]
    fn every_place_is_found() {
        let text = b"Abcabc xABC\naB";
        for len in 0..text.len() { let t = &text[..len]; let mut v = vec![]; each(t, b"abc", |i| v.push(i)); assert_eq!(v, (0..len.saturating_sub(2)).filter(|i| t[*i..].to_ascii_lowercase().starts_with(b"abc")).collect::<Vec<_>>(), "{len}"); }
        // Signs that look like letters but for one bit, and what's at the end of a long text.
        let mut v = vec![]; each(b"@{[`a", b"`", |i| v.push(i)); assert_eq!(v, [3]);
        let mut long = vec![b'.'; 99]; long.extend(b"end"); let mut v = vec![]; each(&long, b"end", |i| v.push(i)); assert_eq!(v, [99]);
        let _ = Draft::default();
    }

    /// SIMI_LIST=<file> SIMI_ASK="word, more words" cargo test --release -p simi -- --ignored --nocapture asks
    #[test]
    #[ignore = "needs a list"]
    fn asks() {
        let s = Shelf::open(std::path::Path::new(&std::env::var("SIMI_LIST").unwrap())).unwrap();
        for i in s.cards().iter().take(3) { println!("{} {}", s.name(*i), s.title(*i)); }
        println!("{} packages, {} programs, {} Chinese, {:?}", s.len(), s.cards().len(), s.han().len(), s.sources);
        // SIMI_LINKS=<file with "title|package package …">: what doesn't belong together, though it should.
        if let Ok(f) = std::env::var("SIMI_LINKS") {
            for (t, p) in std::fs::read_to_string(f).unwrap().lines().filter_map(|l| l.split_once('|')) {
                let of = |n: &str| (0..s.sources.len()).find_map(|k| s.find(k, n));
                let Some(first) = p.split(' ').find_map(of) else { println!("{t}: none of {p}"); continue };
                let have: Vec<&str> = s.same(first).map(|i| s.name(i)).collect();
                let away: Vec<&str> = p.split(' ').filter(|n| !have.contains(n)).collect();
                if !away.is_empty() { println!("{t}: {away:?} not with {have:?}"); }
            }
        }
        for a in std::env::var("SIMI_ASK").unwrap().split(',') {
            let w = words(a);
            let mut ms: Vec<f32> = (0..7).map(|_| { let t = std::time::Instant::now(); std::hint::black_box(find(&s, &w, true, |_| true)); t.elapsed().as_secs_f32() * 1000.0 }).collect();
            ms.sort_by(f32::total_cmp);
            let v = find(&s, &w, true, |_| true);
            println!("\n{a:?}: {} found, {:.1} ms (first {:.1})", v.len(), ms[3], ms[6]);
            for i in v.iter().take(12) { println!("  {:24} {:28} {:20} {}", s.name(*i), s.title(*i), s.same(*i).map(|x| s.source(x).unwrap().name.clone()).collect::<Vec<_>>().join("+"), s.about(*i).chars().take(40).collect::<String>()); }
        }
    }
}
