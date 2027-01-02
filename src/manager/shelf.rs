//! Every program there is, in one file that's mapped and not read. So the window opens at once, and what nobody looks at
//! costs no memory. It's made by `gather`, and can be thrown away at any time.
//!
//! Nothing in it is trusted: it may be cut off or damaged, and then things are empty or missing, and no more than that.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

/// Changes with anything in here.
const MAGIC: u32 = 0x5130_0004;
/// Nobody, or nothing.
pub const NONE: u32 = u32::MAX;
/// Nobody has reviewed it.
pub const UNSEEN: u8 = 255;
/// A program with a window, by what AppStream says or because it's one of the common ones.
pub const PROGRAM: u8 = 1;
/// One of the common ones.
pub const COMMON: u8 = 2;
/// Somebody has said that it's out of date.
pub const OLD: u8 = 4;
/// Nobody looks after it.
pub const ALONE: u8 = 8;

/// A package of one source. The texts are elsewhere: `name` leads to its line in the names, and so on.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rec {
    pub(super) name: u32, pub(super) text: u32, pub(super) rest: u32,
    /** Installed, and to download, in KiB. 0 if it isn't known. */ pub size: u32, pub load: u32, pub votes: u32, /** How many voted lately, as the AUR counts it. */ pub popular: f32,
    /** Where it comes among those that fit a search equally well. */ pub rank: u32,
    /** The first source of the same program, and the next one after this. */ pub lead: u32, pub next: u32,
    pub source: u8, /** From 1. 0 if it's in none. */ pub cat: u8, /** How dangerous it is, `UNSEEN`, or 0. */ pub mark: u8, pub flags: u8,
}

/// Where a package is from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Repo, Aur, Flat, /** An AppImage, which is only ever installed and in no list. */ Image }
#[derive(Clone, PartialEq, Debug)]
pub struct Source { pub kind: Kind, pub name: String }

/// What's written into the file. Texts are in one line, without tabs.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /** What its source calls it. */ pub name: String, /** What people call it. */ pub title: String, /** And in English, if that's something else. */ pub alias: String,
    pub about: String, /** In its own words, if that's something else. */ pub own: String,
    pub version: String, pub url: String, pub licence: String, pub needs: String, /** Where its icon is, with a * for the size. */ pub icon: String, /** What AppStream calls it. */ pub id: String, /** What it's built from, if that's called something else. */ pub base: String, /** What makes it unsafe. */ pub why: String,
    pub rec: Rec,
}

/// In which order things are there. The packages themselves are by source and name.
#[derive(Default)]
pub struct Orders { /** Programs: the common ones, then all others by name. */ pub cards: Vec<u32>, /** The same, all by name. */ pub named: Vec<u32>, /** All packages by name. */ pub all: Vec<u32>, /** Those with something Chinese about them. */ pub han: Vec<u32> }

/// What's in the file, in this order, after the number and the stamp.
const PARTS: usize = 9;
const HEAD: usize = 16 + PARTS * 8;

/// How every text gets into it.
pub use crate::formats::tidy as clean;
/// No field is longer, in bytes, whoever wrote the file.
const LONGEST: usize = 16 << 10;

/// The whole file. `stamp` says what it was made from.
pub fn write(stamp: u64, sources: &[Source], drafts: &[Draft], o: &Orders) -> Vec<u8> {
    let (mut recs, mut names, mut texts, mut rests) = (Vec::with_capacity(drafts.len() * size_of::<Rec>()), vec![], vec![], vec![]);
    let line = |to: &mut Vec<u8>, v: &[&str]| {
        let at = to.len() as u32;
        // What's empty at the end isn't there.
        let n = v.iter().rposition(|s| !s.is_empty()).map_or(0, |n| n + 1);
        for (i, s) in v[..n].iter().enumerate() { if i > 0 { to.push(b'\t'); } to.extend(s.as_bytes()); }
        to.push(b'\n');
        at
    };
    for d in drafts {
        let r = Rec {
            name: line(&mut names, &[&d.name, if d.title == d.name { "" } else { &d.title }, if d.alias == d.title { "" } else { &d.alias }]),
            text: line(&mut texts, &[&d.about, if d.own == d.about { "" } else { &d.own }]),
            rest: line(&mut rests, &[&d.version, &d.url, &d.licence, &d.needs, &d.icon, &d.id, &d.base, &d.why]),
            ..d.rec
        };
        // SAFETY: plain numbers without gaps: ten of four bytes and four of one.
        recs.extend_from_slice(unsafe { std::slice::from_raw_parts((&raw const r).cast::<u8>(), size_of::<Rec>()) });
    }
    let list = |v: &[u32]| v.iter().flat_map(|n| n.to_ne_bytes()).collect::<Vec<u8>>();
    let from: String = sources.iter().map(|s| format!("{}\t{}\n", match s.kind { Kind::Repo => "repo", Kind::Aur => "aur", Kind::Flat => "flat", Kind::Image => "image" }, clean(&s.name))).collect();
    let parts: [Vec<u8>; PARTS] = [recs, names, texts, rests, from.into_bytes(), list(&o.cards), list(&o.named), list(&o.all), list(&o.han)];
    let mut out = [MAGIC.to_ne_bytes(), (drafts.len() as u32).to_ne_bytes()].concat();
    out.extend(stamp.to_ne_bytes());
    let mut at = HEAD;
    for p in &parts { out.extend((at as u32).to_ne_bytes()); out.extend((p.len() as u32).to_ne_bytes()); at = (at + p.len()).next_multiple_of(8); }
    for p in parts { out.extend(&p); out.resize(out.len().next_multiple_of(8), 0); }
    out
}

/// Memory that's a file's, or our own.
struct Bytes { at: *const u8, len: usize, /** Kept in eights, so that numbers are where they have to be. */ own: Vec<u64> }
// SAFETY: it's only ever read.
unsafe impl Send for Bytes {}
unsafe impl Sync for Bytes {}
impl Drop for Bytes { fn drop(&mut self) { if self.own.is_empty() && self.len > 0 { unsafe { libc::munmap(self.at.cast_mut().cast(), self.len); } } } }

pub struct Shelf { bytes: Bytes, parts: [(usize, usize); PARTS], pub stamp: u64, pub sources: Vec<Source> }

impl Shelf {
    pub fn open(p: &Path) -> Option<Self> {
        let f = File::open(p).ok()?;
        let len = usize::try_from(f.metadata().ok()?.len()).ok().filter(|n| *n >= HEAD)?;
        // SAFETY: a new mapping. The file is never written to again: a newer one takes its place under the same name.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0) };
        if at == libc::MAP_FAILED { return None; }
        Self::new(Bytes { at: at.cast(), len, own: vec![] })
    }
    pub fn of(v: &[u8]) -> Option<Self> {
        let mut own = vec![0u64; v.len().div_ceil(8)];
        // SAFETY: as long as what's copied.
        unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), own.as_mut_ptr().cast(), v.len()); }
        if own.is_empty() { return None; }
        Self::new(Bytes { at: own.as_ptr().cast(), len: v.len(), own })
    }
    fn new(bytes: Bytes) -> Option<Self> {
        let mut s = Shelf { bytes, parts: [(0, 0); PARTS], stamp: 0, sources: vec![] };
        let all = s.all();
        let n = |i: usize| all.get(i..i + 4).map(|b| u32::from_ne_bytes(b.try_into().unwrap()));
        if n(0)? != MAGIC { return None; }
        let stamp = u64::from_ne_bytes(all.get(8..16)?.try_into().ok()?);
        let mut parts = [(0, 0); PARTS];
        for (i, p) in parts.iter_mut().enumerate() {
            let (at, len) = (n(16 + i * 8)? as usize, n(20 + i * 8)? as usize);
            if at % 8 != 0 || at.checked_add(len)? > all.len() { return None; }
            *p = (at, at + len);
        }
        if (parts[0].1 - parts[0].0) / size_of::<Rec>() != n(4)? as usize { return None; }
        (s.parts, s.stamp) = (parts, stamp);
        s.sources = String::from_utf8_lossy(s.part(4)).lines().filter_map(|l| { let (k, n) = l.split_once('\t')?; Some(Source { kind: match k { "repo" => Kind::Repo, "aur" => Kind::Aur, "image" => Kind::Image, _ => Kind::Flat }, name: n.into() }) }).collect();
        Some(s)
    }
    fn all(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.bytes.at, self.bytes.len) } }
    fn part(&self, i: usize) -> &[u8] { &self.all()[self.parts[i].0..self.parts[i].1] }
    /// Numbers, or records of them.
    fn many<T: Copy>(&self, i: usize) -> &[T] {
        let p = self.part(i);
        // SAFETY: every part begins at a multiple of eight, and any bytes are a number.
        unsafe { std::slice::from_raw_parts(p.as_ptr().cast(), p.len() / size_of::<T>()) }
    }

    pub fn recs(&self) -> &[Rec] { self.many(0) }
    pub fn len(&self) -> u32 { self.recs().len() as u32 }
    pub fn rec(&self, i: u32) -> Rec { self.recs().get(i as usize).copied().unwrap_or(Rec { lead: i, next: NONE, ..Default::default() }) }
    pub fn cards(&self) -> &[u32] { self.many(5) }
    pub fn named_cards(&self) -> &[u32] { self.many(6) }
    pub fn named(&self) -> &[u32] { self.many(7) }
    pub fn han(&self) -> &[u32] { self.many(8) }
    /// All names, one line for each package, and what they say about themselves. For searching.
    pub fn names(&self) -> &[u8] { self.part(1) }
    pub fn texts(&self) -> &[u8] { self.part(2) }
    /// Where a line of the names or the texts begins.
    fn line(&self, part: usize, at: u32) -> &str {
        let p = self.part(part).get(at as usize..).unwrap_or(&[]);
        // All fields together. Whoever goes through every line shouldn't look for its end for long either.
        let p = &p[..p.len().min(LONGEST)];
        std::str::from_utf8(&p[..p.iter().position(|b| *b == b'\n').unwrap_or(0)]).unwrap_or("")
    }
    fn field(&self, part: usize, at: u32, n: usize) -> &str { self.line(part, at).split('\t').nth(n).unwrap_or("") }
    pub fn name(&self, i: u32) -> &str { self.field(1, self.rec(i).name, 0) }
    pub fn title(&self, i: u32) -> &str { let mut v = self.line(1, self.rec(i).name).split('\t'); let n = v.next().unwrap_or(""); v.next().filter(|t| !t.is_empty()).unwrap_or(n) }
    pub fn alias(&self, i: u32) -> &str { self.field(1, self.rec(i).name, 2) }
    pub fn about(&self, i: u32) -> &str { self.field(2, self.rec(i).text, 0) }
    pub fn own_words(&self, i: u32) -> &str { self.field(2, self.rec(i).text, 1) }
    pub fn version(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 0) }
    pub fn url(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 1) }
    pub fn licence(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 2) }
    pub fn needs(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 3) }
    pub fn icon(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 4) }
    pub fn id(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 5) }
    pub fn base(&self, i: u32) -> &str { let b = self.field(3, self.rec(i).rest, 6); if b.is_empty() { self.name(i) } else { b } }
    pub fn why(&self, i: u32) -> &str { self.field(3, self.rec(i).rest, 7) }
    pub fn source(&self, i: u32) -> Option<&Source> { self.sources.get(self.rec(i).source as usize) }
    pub fn kind(&self, i: u32) -> Kind { self.source(i).map_or(Kind::Repo, |s| s.kind) }

    /// All sources of the same program, the first one first.
    pub fn same(&self, i: u32) -> impl Iterator<Item = u32> {
        let mut at = self.rec(i).lead;
        // A damaged chain may go round and round.
        std::iter::from_fn(move || { let i = at; if i >= self.len() { return None; } at = self.rec(i).next; Some(i) }).take(self.sources.len() * 4)
    }
    /// The package a source has under this name.
    pub fn find(&self, source: usize, name: &str) -> Option<u32> {
        let v = self.recs();
        let from = v.partition_point(|r| (r.source as usize) < source);
        let to = from + v[from..].partition_point(|r| r.source as usize == source);
        let i = from + v[from..to].partition_point(|r| self.field(1, r.name, 0) < name);
        (i < to && self.name(i as u32) == name).then_some(i as u32)
    }
    /// The first source that has it, but for those of another kind.
    pub fn look(&self, flat: bool, name: &str) -> impl Iterator<Item = u32> { (0..self.sources.len()).filter(move |s| (self.sources[*s].kind == Kind::Flat) == flat).filter_map(move |s| self.find(s, name)) }

    /// Gives back what was read of the file. It's still there when it's needed again.
    pub fn rest(&self) { if self.bytes.own.is_empty() { unsafe { libc::madvise(self.bytes.at.cast_mut().cast(), self.bytes.len, libc::MADV_DONTNEED); } } }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn draft(name: &str, title: &str, about: &str, source: u8) -> Draft { Draft { name: name.into(), title: title.into(), about: about.into(), rec: Rec { source, lead: 0, next: NONE, ..Default::default() }, ..Default::default() } }
    fn some() -> Vec<u8> {
        let mut v = vec![draft("firefox", "Firefox", "开源浏览器", 0), draft("vlc", "vlc", "", 0), draft("wechat-bin", "微信", "腾讯聊天软件", 1), draft("org.mozilla.firefox", "Firefox", "Browser", 2)];
        for (i, d) in v.iter_mut().enumerate() { d.rec.lead = i as u32; }
        (v[0].rec.next, v[3].rec.lead, v[2].base, v[2].version) = (3, 0, "wechat".into(), "4.1-1".into());
        let from = [(Kind::Repo, "extra"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        write(7, &from, &v, &Orders { cards: vec![2, 0], ..Default::default() })
    }
    #[test]
    fn what_goes_in_comes_out() {
        let s = Shelf::of(&some()).unwrap();
        assert_eq!((s.len(), s.stamp, s.sources.len(), s.cards(), s.named().len()), (4, 7, 3, &[2, 0][..], 0));
        assert_eq!((s.name(0), s.title(0), s.about(0), s.own_words(0), s.version(0)), ("firefox", "Firefox", "开源浏览器", "", ""));
        assert_eq!((s.title(1), s.about(1), s.base(1), s.base(2), s.version(2), s.kind(2)), ("vlc", "", "vlc", "wechat", "4.1-1", Kind::Aur));
        assert_eq!((s.same(3).collect::<Vec<_>>(), s.same(1).collect::<Vec<_>>()), (vec![0, 3], vec![1]));
        assert_eq!((s.find(0, "vlc"), s.find(0, "wechat-bin"), s.find(1, "wechat-bin"), s.find(9, "vlc"), s.find(0, "")), (Some(1), None, Some(2), None, None));
        assert_eq!((s.look(false, "vlc").next(), s.look(true, "vlc").next(), s.look(true, "org.mozilla.firefox").next()), (Some(1), None, Some(3)));
    }
    #[test]
    fn a_damaged_one_does_no_harm() {
        let v = some();
        assert!(Shelf::of(&[]).is_none() && Shelf::of(b"not one of ours, but long enough to be read as if it were one of them, and then some more of it").is_none());
        for n in (0..v.len()).step_by(3) { assert!(Shelf::of(&v[..n]).is_none_or(|s| s.len() == 4), "{n}"); }
        let use_all = |s: Shelf| for i in 0..s.len() + 2 { let _ = (s.name(i), s.title(i), s.about(i), s.needs(i), s.icon(i), s.source(i), s.kind(i), s.same(i).count(), s.find(i as usize, "vlc")); };
        // Every byte wrong once, and then much of it at a time.
        for i in 0..v.len() { for x in [0xff, 0x80, 1] { let mut b = v.clone(); b[i] ^= x; if let Some(s) = Shelf::of(&b) { use_all(s); } } }
        let mut seed = 1u32;
        for _ in 0..300 { let mut b = v.clone(); for c in b.iter_mut().skip(HEAD) { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); if seed >> 28 == 0 { *c = (seed >> 8) as u8; } } if let Some(s) = Shelf::of(&b) { use_all(s); } }
    }
    #[test]
    fn texts_stay_in_their_line() {
        assert_eq!(clean(" a\tb\n c\u{0}d  e "), "a b c d e");
        // Nothing turns it around or hides in it, and it ends.
        assert_eq!((clean("a\u{202e}b\u{200b} \u{feff} c\u{2028}d").as_str(), clean(&"ab ".repeat(1 << 20)).len(), clean(&"好".repeat(600)).chars().count()), ("ab c d", 512, 512));
    }
}
