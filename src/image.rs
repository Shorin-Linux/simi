//! What an AppImage says about itself. In the helper only, and without ever running it: it's a program for Linux with a whole
//! folder behind it, and in there are a menu entry and an icon.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::formats::{self, clean};
use crate::web::Json;
use qingqi::pictures::Lib;
use crate::squash::{self, Limit, Squash, Tree};
use crate::unpack::{Archive, Broken};

/// What it takes to open its folder while it runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fuse { #[default] No, /** The old library. */ Two, /** Only the program that mounts. */ Three }

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Image {
    /** Its menu entry, as it is in there. */ pub entry: String, /** That file's name, without the end. */ pub stem: String,
    pub version: String, pub fuse: Fuse, /** It's for another processor. */ pub foreign: bool,
}

/// The first bytes of something that may be one.
pub fn is_program(b: &[u8]) -> bool { b.starts_with(b"\x7fELF") }

fn num(b: &[u8], at: usize, n: usize) -> Option<u64> { Some(b.get(at..at + n)?.iter().rev().fold(0, |a, v| a << 8 | u64::from(*v))) }
/// What the program in front says: the processor it's for, what has to load it, and where it ends.
struct Front { machine: u64, loader: Option<String>, end: u64 }
fn front(f: &File) -> Option<Front> {
    let mut h = [0u8; 64];
    f.read_exact_at(&mut h, 0).ok()?;
    // Only those that count from the small end, like everything that has AppImages.
    if !is_program(&h) || h[5] != 1 { return None; }
    let w = h[4] == 2;
    let n = |a: (usize, usize), b: (usize, usize)| { let (at, n) = if w { a } else { b }; num(&h, at, n) };
    let (parts, size, count) = (n((32, 8), (28, 4))?, n((54, 2), (42, 2))?, n((56, 2), (44, 2))?);
    let end = n((40, 8), (32, 4))?.checked_add(n((58, 2), (46, 2))? * n((60, 2), (48, 2))?)?;
    let mut loader = None;
    for i in 0..count.min(64) {
        let mut p = [0u8; 56];
        if f.read_exact_at(&mut p, parts.checked_add(i * size)?).is_err() { break; }
        if num(&p, 0, 4) != Some(3) { continue; }
        let (at, len) = if w { (num(&p, 8, 8)?, num(&p, 32, 8)?) } else { (num(&p, 4, 4)?, num(&p, 16, 4)?) };
        let mut b = vec![0; len.min(256) as usize];
        f.read_exact_at(&mut b, at).ok()?;
        loader = Some(String::from_utf8_lossy(&b).trim_end_matches('\0').to_owned());
    }
    Some(Front { machine: num(&h, 18, 2)?, loader, end })
}
fn is_foreign(f: &Front) -> bool {
    let own = match std::env::consts::ARCH { "x86_64" => 62, "aarch64" => 183, _ => return false };
    // The older kind still runs with its loader, or if it brings everything.
    f.machine != own && !(own == 62 && f.machine == 3 && f.loader.as_ref().is_none_or(|l| std::path::Path::new(l).exists()))
}

const DISC: u64 = 0x8000;
fn has(b: &[u8], what: &[u8]) -> bool { b.windows(what.len()).any(|w| w == what) }

/// Where the folder begins, and how it's packed. What's in a DwarFS isn't read: those are rare, and bring what they need to open it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Disc, Squash, Dwarf }
/// Where a DwarFS ends, by the lengths of its parts. None if there's none that is whole.
fn dwarf(f: &File, mut at: u64, len: u64) -> Option<u64> {
    let mut listed = false;
    for _ in 0..100_000 {
        let mut b = [0u8; 64];
        if at == len || f.read_exact_at(&mut b, at).is_err() || &b[..6] != b"DWARFS" { break; }
        at = at.checked_add(64)?.checked_add(num(&b, 0x38, 8)?).filter(|e| *e <= len)?;
        listed |= num(&b, 0x34, 2) == Some(8);
    }
    listed.then_some(at)
}
fn folder(f: &File, end: u64, len: u64) -> Option<(Kind, u64)> {
    let mut b = [0u8; 96];
    let mut at = |at: u64| -> Option<Kind> {
        b.fill(0);
        let n = f.read_at(&mut b, at).ok()?;
        if b.starts_with(b"DWARFS") { Some(Kind::Dwarf) } else { squash::head(&b[..n]).map(|_| Kind::Squash) }
    };
    if let Some(k) = at(end) { return Some((k, end)); }
    let mut d = [0u8; 6];
    if f.read_exact_at(&mut d, DISC).is_ok() && &d[1..] == b"CD001" { return Some((Kind::Disc, 0)); }
    // Something may be in between.
    let mut all = vec![0u8; len.min(8 << 20) as usize];
    let n = f.read_at(&mut all, 0).ok()?;
    let mut from = 0;
    while let Some(i) = all[from..n].windows(4).position(|w| w == b"hsqs") {
        from += i;
        if let Some(k) = at(from as u64) { return Some((k, from as u64)); }
        from += 1;
    }
    None
}

/// A CD. Everything there is, with where it leads, and then whatever is asked for.
struct Disc<'a> { limit: Limit, lib: &'a Lib, file: &'a File, len: u64, all: Vec<(String, Option<String>)> }
impl<'a> Disc<'a> {
    fn open(lib: &'a Lib, file: &'a File, len: u64) -> Option<Self> {
        let (mut a, mut all) = (Archive::disc(lib, file, len)?, vec![]);
        while let Ok(Some((path, _))) = a.next() && all.len() < 200_000 { all.push((path.trim_end_matches('/').to_owned(), a.link())); }
        (!all.is_empty()).then_some(Disc { limit: Limit::new(), lib, file, len, all })
    }
}
impl Tree for Disc<'_> {
    fn names(&mut self, path: &str) -> Option<Vec<String>> {
        if self.is_over() { return None; }
        let own = |p: &str| { let p = if path.is_empty() { p } else { p.strip_prefix(path)?.strip_prefix('/')? }; (!p.is_empty() && !p.contains('/')).then(|| p.to_owned()) };
        Some(self.all.iter().filter_map(|a| own(&a.0)).collect())
    }
    fn link(&mut self, path: &str) -> Option<String> { if self.is_over() { return None; } self.all.iter().find(|a| a.0 == path)?.1.clone() }
    fn file(&mut self, path: &str, most: usize) -> Option<Vec<u8>> {
        self.all.iter().find(|a| a.0 == path && a.1.is_none()).filter(|_| !self.is_over())?;
        let mut a = Archive::disc(self.lib, self.file, self.len)?;
        while let Ok(Some((p, _))) = a.next() { if p == path { return a.read(most).ok(); } }
        None
    }
    fn is_over(&self) -> bool { self.limit.is_over() }
}

/// The place a path leads to in the end. It can't leave the folder.
fn follow(t: &mut dyn Tree, path: &str) -> Option<String> {
    let (mut todo, mut done, mut left) = (path.split('/').rev().map(str::to_owned).collect::<Vec<_>>(), String::new(), 16);
    while let Some(p) = todo.pop() {
        match p.as_str() { "" | "." => continue, ".." => { done.truncate(done.rfind('/').unwrap_or(0)); continue } _ => {} }
        let next = if done.is_empty() { p } else { format!("{done}/{p}") };
        if let Some(to) = t.link(&next) {
            left -= 1;
            if left == 0 || to.len() > 4096 { return None; }
            if to.starts_with('/') { done.clear(); }
            todo.extend(to.split('/').rev().map(str::to_owned));
        } else { done = next; }
    }
    Some(done)
}
fn read(t: &mut dyn Tree, path: &str, most: usize) -> Option<Vec<u8>> { let p = follow(t, path)?; t.file(&p, most) }
fn last(path: &str) -> &str { path.rsplit('/').next().unwrap_or(path) }

/// The largest a picture may be, and a menu entry.
const PICTURE: usize = 4 << 20;
const ENTRY: usize = 1 << 17;

pub fn is_png(b: &[u8]) -> bool { b.starts_with(b"\x89PNG\r\n\x1a\n") }
/// How wide a picture is and how high, if it's a PNG.
pub fn png(b: &[u8]) -> Option<(u32, u32)> { let n = |i: usize| Some(u32::from_be_bytes(*b.get(i..)?.first_chunk()?)); (is_png(b) && b.get(12..16)? == b"IHDR").then(|| Some((n(16)?, n(20)?)))? }
fn is_svg(b: &[u8]) -> bool { std::str::from_utf8(b).is_ok_and(|s| s.trim_start_matches('\u{feff}').trim_start().starts_with('<') && s.contains("<svg")) }
/// How well a picture suits, or 0 if it's none. We draw them up to 320 pixels wide.
fn suits(b: &[u8]) -> u32 { match png(b) { Some((w, h)) if w > 0 && h > 0 && w.max(h) <= 4096 => match w.min(h) { 256..=512 => 1000, 513.. => 800, n => n }, None if is_svg(b) => 900, _ => 0 } }

fn icon(t: &mut dyn Tree, name: &str) -> Option<Vec<u8>> {
    let n = last(name).to_owned();
    let n = [".png", ".svg", ".xpm"].iter().find_map(|e| n.strip_suffix(e)).unwrap_or(&n).to_owned();
    let mut best: (u32, Vec<u8>) = (0, vec![]);
    let mut look = |t: &mut dyn Tree, p: &str| -> bool {
        let Some(mut b) = read(t, p, PICTURE) else { return false };
        // Some say only where it is.
        if b.len() < 512 && !is_png(&b) && let Some(l) = std::str::from_utf8(&b).ok().map(str::trim).filter(|l| !l.is_empty() && !l.contains(['<', '\n'])) { b = read(t, l, PICTURE).unwrap_or_default(); }
        let s = suits(&b);
        // One that isn't complete can't be drawn.
        if s > best.0 && b.len() < PICTURE { best = (s, b); }
        best.0 >= 900
    };
    let mut near: Vec<String> = vec![".DirIcon".into()];
    if !n.is_empty() { near = [format!("{n}.png"), format!("{n}.svg")].into_iter().chain(near).collect(); }
    for p in &near { if look(t, p) { return Some(best.1); } }
    if !n.is_empty() {
        let size = |d: &str| d.split_once('x').and_then(|d| d.0.parse::<u32>().ok()).unwrap_or(if d == "scalable" { 513 } else { 0 });
        for theme in ["usr/share/icons/hicolor", "share/icons/hicolor"] {
            let mut v: Vec<String> = t.names(theme).unwrap_or_default().into_iter().filter(|d| size(d) >= 48).take(32).collect();
            v.sort_by_key(|d| std::cmp::Reverse(match size(d) { 257..=512 => 1000, n @ 513.. => 900 - n.min(899), n => n + 600 }));
            for d in v { for e in ["png", "svg"] { if look(t, &format!("{theme}/{d}/apps/{n}.{e}")) { return Some(best.1); } } }
        }
        for e in ["svg", "png"] { if look(t, &format!("usr/share/pixmaps/{n}.{e}")) { break; } }
    }
    (best.0 > 0).then_some(best.1)
}

/// The entry of the program itself. Some bring one for every tool.
fn entry(t: &mut dyn Tree, file: &str) -> Option<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for d in ["", "usr/share/applications"] {
        for n in t.names(d).unwrap_or_default().into_iter().filter(|n| n.ends_with(".desktop") && !n.starts_with('.')).take(32) {
            let Some(b) = read(t, &if d.is_empty() { n.clone() } else { format!("{d}/{n}") }, ENTRY) else { continue };
            let s = String::from_utf8_lossy(&b).into_owned();
            if s.contains("[Desktop Entry]") { v.push((n.trim_end_matches(".desktop").to_owned(), s)); }
        }
        if !v.is_empty() { break; }
    }
    if v.len() < 2 { return v.pop(); }
    let icon = t.link(".DirIcon").map(|l| last(&l).rsplit_once('.').map_or(l.clone(), |l| l.0.to_owned())).unwrap_or_default();
    let start = t.link("AppRun").or_else(|| read(t, "AppRun", 1 << 16).filter(|b| b.starts_with(b"#!")).map(|b| String::from_utf8_lossy(&b).into_owned())).unwrap_or_default();
    let mut all: Vec<(usize, formats::Entry)> = v.iter().enumerate().filter_map(|(i, e)| Some((i, formats::any_entry(&e.1, "")?.0))).collect();
    // Some only hide what they bring because they put it into the menu themselves.
    if all.iter().all(|e| e.1.hidden) { for e in &mut all { e.1.hidden = false; } }
    let more = |i: usize| {
        let (e, mut n) = (&all[i].1, 0);
        let run = e.starts().0;
        if !run.is_empty() && start.split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c))).any(|w| w == run) { n += 50; }
        if !icon.is_empty() && e.icon == icon { n += 25; }
        n
    };
    let i = crate::pick::main(all.iter().map(|e| (v[e.0].0.as_str(), &e.1)), &[&crate::home::called(Path::new(file))], more).map_or(0, |i| all[i].0);
    Some(v.swap_remove(i))
}

/// A version as people write them, somewhere in a file's name.
pub fn version_in(name: &str) -> Option<String> {
    let name = bare(name);
    name.split(['-', '_', ' ']).map(|p| p.trim_start_matches(['v', 'V'])).find(|p| p.split('.').take_while(|n| n.starts_with(|c: char| c.is_ascii_digit())).count() > 1 && p.len() <= 32 && crate::check::is_version(p)).map(str::to_owned)
}
/// A file's name without its end.
pub fn bare(name: &str) -> &str { let n = name.len().wrapping_sub(9); if name.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(".appimage")) { &name[..n] } else { name } }

/// The folder in `~/.config` that a program made with Electron has: what it calls itself, where it says so. None for all others.
pub fn settings(f: &File) -> Option<String> {
    let (Kind::Squash, at) = folder(f, front(f)?.end, f.metadata().ok()?.len())? else { return None };
    let t = &mut Squash::open(f, at)?;
    let mut all = vec!["resources".to_owned(), "usr/bin/resources".into()];
    for d in ["usr/lib", "usr/share", "opt"] { all.extend(t.names(d).unwrap_or_default().into_iter().take(64).map(|n| format!("{d}/{n}/resources"))); }
    let said = all.iter().find_map(|d| packed(t, &format!("{d}/app.asar")).or_else(|| t.file(&format!("{d}/app/package.json"), ENTRY)))?;
    let j = Json::read(std::str::from_utf8(&said).ok()?)?;
    j.text("productName").filter(|n| !n.is_empty()).or_else(|| j.text("name")).map(str::to_owned)
}
/// The same file in an archive of Electron's: a list of all that's in there comes first, and how long that is before it.
fn packed(t: &mut dyn Tree, path: &str) -> Option<Vec<u8>> {
    const LIST: u64 = 16 << 20;
    let h = t.piece(path, 0, 16)?;
    let (after, n) = (num(&h, 4, 4)?, num(&h, 12, 4).filter(|n| *n <= LIST)?);
    let list = Json::read(std::str::from_utf8(&t.piece(path, 16, n as usize)?).ok()?)?;
    let e = list.get("files")?.get("package.json")?;
    let n = e.number("size").filter(|n| *n <= ENTRY as f64)?;
    t.piece(path, e.text("offset")?.parse::<u64>().ok()?.checked_add(after)?.checked_add(8)?, n as usize)
}
/// Everything in one that can be read whole.
pub fn all(f: &File, each: impl FnMut(String, Result<Vec<u8>, String>)) {
    let at = f.metadata().ok().and_then(|m| folder(f, front(f)?.end, m.len()));
    if let Some(mut s) = at.filter(|a| a.0 == Kind::Squash).and_then(|a| Squash::open(f, a.1)) { s.all(each); }
}
/// Reads one, or says that it's something else. `say` gets what it is and then its icon, if there is one.
pub fn tell(f: &File, name: &str, lib: &Lib, mut say: impl FnMut(Result<&Image, &[u8]>)) -> Result<bool, Broken> {
    let len = f.metadata().map_err(|_| Broken)?.len();
    let mut mark = [0u8; 3];
    f.read_exact_at(&mut mark, 8).map_err(|_| Broken)?;
    let marked = matches!(mark, [b'A', b'I', 1 | 2]);
    let Some((h, (kind, at))) = front(f).and_then(|h| { let end = h.end; Some((h, folder(f, end, len)?)) }) else { return if marked { Err(Broken) } else { Ok(false) } };
    // How much there should be stands at the start of the folder. Not all of it may have been downloaded.
    let mut b = [0u8; 96];
    f.read_at(&mut b, if let Kind::Disc = kind { DISC } else { at }).map_err(|_| Broken)?;
    let whole = match kind { Kind::Disc => num(&b, 80, 4).unwrap_or(0) * 2048, Kind::Squash => squash::head(&b).unwrap_or(0), Kind::Dwarf => dwarf(f, at, len).ok_or(Broken)? - at };
    if at.checked_add(whole).is_none_or(|e| e > len) { return Err(Broken); }
    let mut run = vec![0u8; if at == 0 { 1 << 19 } else { at.min(4 << 20) } as usize];
    let n = f.read_at(&mut run, 0).map_err(|_| Broken)?;
    let run = &run[..n];
    let fuse = if kind == Kind::Dwarf { Fuse::No } else if h.loader.is_some() && has(run, b"libfuse.so.2") { Fuse::Two } else if has(run, b"please check your FUSE setup") { Fuse::Three } else { Fuse::No };
    let mut i = Image { fuse, foreign: is_foreign(&h), ..Default::default() };
    let mut tree: Option<Box<dyn Tree>> = match kind { Kind::Disc => Disc::open(lib, f, len).map(|d| Box::new(d) as _), Kind::Squash => Squash::open(f, at).map(|s| Box::new(s) as _), Kind::Dwarf => None };
    if let Some(t) = &mut tree { if let Some((stem, s)) = entry(&mut **t, name) { (i.stem, i.entry) = (stem, s); } else if t.is_over() { return Err(Broken); } }
    let of = |k: &str| i.entry.lines().find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('=')).map(clean).unwrap_or_default();
    let (own, icon_name) = (of("X-AppImage-Version"), of("Icon"));
    // Some only have a number nobody knows.
    let v = if own.contains('.') { own } else { version_in(name).unwrap_or(own) };
    i.version = v.strip_prefix(['v', 'V']).filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(&v).chars().take(40).collect();
    say(Ok(&i));
    if !i.foreign && let Some(b) = tree.as_mut().and_then(|t| icon(&mut **t, &icon_name)) { say(Err(&b)); }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    #[test]
    fn versions_in_names() {
        for (n, v) in [("Obsidian-1.16.2.AppImage", Some("1.16.2")), ("QQ_3.2.20_260101_x86_64_01.AppImage", Some("3.2.20")), ("nvim-linux-x86_64.appimage", None), ("foo-v2.0-beta.AppImage", Some("2.0")), ("Foo 1.AppImage", None), ("a.b.AppImage", None)] { assert_eq!(version_in(n).as_deref(), v, "{n}"); }
        assert_eq!((bare("微.APPIMAGE"), bare("é.appimag"), bare("AppImage"), bare(".appimage")), ("微", "é.appimag", "AppImage", ""));
    }

    /// A program with nothing in it but a front of 64 bytes.
    fn front_of(kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; 64];
        h[..11].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1, 1, 0, b'A', b'I', kind]);
        h[18] = if cfg!(target_arch = "aarch64") { 183 } else { 62 };
        h[32] = 64; h[40] = 64; h[52] = 64; h[54] = 56; h[58] = 64;
        h
    }
    /// All that's said about these bytes: the image and its icon.
    fn told(b: &[u8], name: &str) -> Result<Option<(Image, Vec<u8>)>, Broken> {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(b).unwrap();
        let (mut i, mut p) = (None, vec![]);
        let r = tell(&f, name, &crate::unpack::lib().unwrap(), |s| match s { Ok(s) => i = Some(s.clone()), Err(b) => p = b.to_vec() })?;
        assert_eq!(r, i.is_some());
        Ok(i.map(|i| (i, p)))
    }
    /// Packs a folder, if there's a program for it here.
    fn packed(d: &Path, how: &[&str]) -> Option<Vec<u8>> {
        let to = d.with_extension("out");
        std::fs::remove_file(&to).ok();
        let ok = |mut c: std::process::Command| c.output().is_ok_and(|o| o.status.success());
        let mut c = std::process::Command::new(if how[0] == "disc" { "xorriso" } else { "mksquashfs" });
        if how[0] == "disc" { c.args(["-as", "mkisofs", "-R", "-o"]).arg(&to).arg(d); } else { c.arg(d).arg(&to).args(["-noappend", "-quiet", "-no-progress", "-comp"]).args(how); }
        if !ok(c) { eprintln!("not tried: {how:?}"); return None; }
        let b = std::fs::read(&to).unwrap();
        if how[0] != "disc" { return Some([front_of(2), b].concat()); }
        let mut b = b;
        b[..64].copy_from_slice(&front_of(1));
        Some(b)
    }
    const ICON: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg'/>";

    #[test]
    fn reads_every_kind() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("AppDir");
        std::fs::create_dir_all(d.join("usr/share/icons/hicolor/scalable/apps")).unwrap();
        std::fs::create_dir_all(d.join("usr/share/applications")).unwrap();
        std::fs::write(d.join("usr/share/icons/hicolor/scalable/apps/foo.svg"), ICON).unwrap();
        std::fs::write(d.join("usr/share/applications/org.foo.desktop"), format!("[Desktop Entry]\nName=Foo\nIcon=foo\nX-AppImage-Version=v2.5\nComment={}\n", "long ".repeat(9000))).unwrap();
        for i in 0..700 { std::fs::write(d.join(format!("usr/{i:04}-{}", "x".repeat(60))), i.to_string()).unwrap(); }
        for (to, at) in [("usr/share/applications/org.foo.desktop", "org.foo.desktop"), ("usr/share/icons/hicolor/scalable/apps/foo.svg", "foo.svg"), ("foo.svg", ".DirIcon"), ("usr/bin/foo", "AppRun")] { std::os::unix::fs::symlink(to, d.join(at)).unwrap(); }
        for how in [&["disc"][..], &["gzip"], &["xz"], &["zstd"], &["lz4"], &["lzo"], &["gzip", "-noI", "-noD", "-noF", "-b", "4096"], &["zstd", "-no-fragments"]] {
            let Some(b) = packed(&d, how) else { continue };
            let (i, icon) = told(&b, "x.AppImage").unwrap().unwrap();
            assert_eq!((i.stem.as_str(), i.version.as_str(), i.fuse, i.foreign, i.entry.len() > 45_000, icon == ICON), ("org.foo", "2.5", Fuse::No, false, true, true), "{how:?}");
            // Cut off anywhere, it's damaged, and never takes long or falls over.
            for n in [65, b.len() / 3, b.len() - 5000] { assert!(told(&b[..n], "x.AppImage").is_err(), "{how:?} {n}"); }
            // Neither does it with nonsense in it.
            let mut x = 12345u32;
            for _ in 0..if how[0] == "disc" { 20 } else { 150 } {
                let mut b = b.clone();
                for _ in 0..40 { x = x.wrapping_mul(1_103_515_245).wrapping_add(12345); let i = 64 + (x >> 4) as usize % (b.len() - 64); b[i] = (x >> 20) as u8; }
                told(&b, "x.AppImage").ok();
            }
        }
    }
    #[test]
    fn stays_inside() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("AppDir");
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::write(d.join("etc"), "").unwrap();
        for (to, at) in [("/etc/passwd", "one.desktop"), ("../../../../../../etc/passwd", "two.desktop"), ("round.desktop", "round.desktop"), ("b/x", "a/b"), ("../a/b/c", "b"), ("/proc/self/environ", ".DirIcon"), ("/", "foo.png")] { std::os::unix::fs::symlink(to, d.join(at)).unwrap(); }
        let Some(b) = packed(&d, &["gzip"]) else { return };
        assert_eq!(told(&b, "Foo-1.2.AppImage"), Ok(Some((Image { version: "1.2".into(), ..Default::default() }, vec![]))));
    }
    /// Links that go through each other, each after thousands of steps up and down.
    #[test]
    fn a_maze_comes_to_an_end() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("AppDir");
        std::fs::create_dir_all(d.join("a")).unwrap();
        for i in 0..60 { std::fs::write(d.join(format!("a/{}{i}", "x".repeat(200))), "").unwrap(); }
        let link = |to: &str, at: &str| std::os::unix::fs::symlink("a/../".repeat(780) + to, d.join(at)).unwrap();
        for k in 0..33 { for i in 0..15 { link(&if i < 14 { format!("{k}-{}", i + 1) } else { "end".into() }, &format!("{k}-{i}")); } link(&format!("{k}-0"), &format!("{k}.desktop")); }
        for i in 0..2 {
            let Some(b) = packed(&d, &["gzip"]) else { return };
            let t = crate::squash::Limit::spent();
            let r = told(&b, "x.AppImage");
            let t = crate::squash::Limit::spent() - t;
            assert!(t < std::time::Duration::from_secs(6), "{t:?}");
            if i == 0 { assert_eq!(r, Err(Broken)); } else { assert_eq!(r.unwrap().map(|r| (r.0.stem, r.1)), Some(("0".into(), vec![]))); }
            // Only the icon is behind them.
            for k in 0..33 { std::fs::remove_file(d.join(format!("{k}.desktop"))).ok(); }
            std::fs::write(d.join("0.desktop"), "[Desktop Entry]\nName=Foo\nIcon=foo\n").unwrap();
            for (k, n) in ["foo.png", "foo.svg", ".DirIcon"].into_iter().enumerate() { if i == 0 { link(&format!("{k}-0"), n); } }
        }
    }
    /// Its list names everything in there, and what it says itself may be far behind that.
    #[test]
    fn what_electron_calls_its_folder() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("AppDir");
        let asar = |list: &str, rest: &[u8]| { let n = list.len() as u32; let room = n.next_multiple_of(4); [&4u32.to_le_bytes()[..], &(room + 8).to_le_bytes(), &(room + 4).to_le_bytes(), &n.to_le_bytes(), list.as_bytes(), &vec![0; (room - n) as usize], rest].concat() };
        let own = br#"{"name":"@foo/pad-desktop","version":"1"}"#;
        let far = 400_001;
        let list = format!(r#"{{"files":{{"node_modules":{{"files":{{"package.json":{{"size":3,"offset":"0"}}}}}},"package.json":{{"size":{},"offset":"{far}"}}}}}}"#, own.len());
        let data = [&(0..far).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>()[..], own, b"more"].concat();
        for (at, body, want) in [("resources/app.asar", asar(&list, &data), Some("@foo/pad-desktop")), ("usr/lib/foo/resources/app.asar", asar(&list, &data), Some("@foo/pad-desktop")), ("resources/app/package.json", br#"{"name":"a","productName":"A b"}"#.to_vec(), Some("A b")), ("resources/app.asar", asar(&list, &data[..far]), None), ("resources/app.asar", b"no".to_vec(), None), ("resources/app.asar", asar("{}", b""), None), ("x", vec![], None)] {
            std::fs::remove_dir_all(&d).ok();
            std::fs::create_dir_all(d.join(at).parent().unwrap()).unwrap();
            std::fs::write(d.join(at), body).unwrap();
            for how in [&["zstd"][..], &["gzip", "-b", "4096"], &["gzip", "-no-fragments"]] {
                let Some(b) = packed(&d, how) else { continue };
                let mut f = tempfile::tempfile().unwrap();
                f.write_all(&b).unwrap();
                assert_eq!((settings(&f).as_deref(), crate::read::settings(&f).as_deref()), (want, want), "{at} {how:?}");
            }
        }
    }
    #[test]
    fn the_right_one_of_many() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("AppDir");
        std::fs::create_dir_all(&d).unwrap();
        for (n, e) in [("a-tool", "tool"), ("krita", "krita"), ("krita_exr", "krita")] { std::fs::write(d.join(format!("{n}.desktop")), format!("[Desktop Entry]\nName={n}\nExec={e} %F\n{}", if n == "krita_exr" { "NoDisplay=true\n" } else { "" })).unwrap(); }
        std::fs::write(d.join("AppRun"), "#!/bin/sh\nexec \"$HERE/usr/bin/krita\" \"$@\"\n").unwrap();
        let Some(b) = packed(&d, &["gzip"]) else { return };
        assert_eq!(told(&b, "something.AppImage").unwrap().unwrap().0.stem, "krita");
    }
    #[test]
    fn dwarfs_by_its_parts() {
        let part = |n: u32, kind: u16, len: usize| { let mut b = b"DWARFS\x02\x05".to_vec(); b.resize(0x30, 0); b.extend(n.to_le_bytes()); b.extend(kind.to_le_bytes()); b.extend([0, 0]); b.extend((len as u64).to_le_bytes()); b.resize(64 + len, 7); b };
        let b = [front_of(2), part(0, 0, 3000), part(1, 7, 20), part(2, 8, 500), part(3, 9, 32)].concat();
        assert_eq!(told(&b, "Ghostty-1.4.0-x86_64.AppImage").unwrap().unwrap().0, Image { version: "1.4.0".into(), ..Default::default() });
        for n in [100, 3000, 3200, b.len() - 1] { assert!(told(&b[..n], "x").is_err(), "{n}"); }
        let mut far = b.clone();
        far[64 + 0x38..][..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(told(&far, "x").is_err());
    }
    #[test]
    fn other_programs() {
        let mut b = std::fs::read("/usr/bin/true").unwrap();
        assert_eq!(told(&b, "true"), Ok(None));
        b[8..11].copy_from_slice(b"AI\x02");
        assert_eq!(told(&b, "true"), Err(Broken));
        assert_eq!(told(b"\x7fELF", "x.AppImage"), Err(Broken));
        let mut h = front_of(2);
        h[32..64].fill(0xff);
        assert_eq!(told(&h, "x"), Err(Broken));
    }
}
