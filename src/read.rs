//! Reading the file in a helper that can do nothing else.
//!
//! The helper is this program run with `--read`, with the file as its input. What it finds comes out in pieces: a letter, a length, and that many bytes.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::process::{Child, ChildStdout};
#[cfg(not(test))]
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::formats::{self, Entry, Facts, Kind, SMALL};
use crate::image::{self, Fuse, Image};
use qingqi::pictures::{Lib, Timed};
use crate::unpack::{self, Archive, Broken, Part, Sort};

#[derive(Clone, PartialEq, Debug)]
pub enum Said {
    Facts(Box<Facts>), /** An AppImage. */ Image(Box<Image>),
    /** What the menu will call it. */ Name(String),
    /** A PNG or an SVG. */ Icon(Vec<u8>),
    /** Read to its end, and all of it is there. With what more runs as root. */ Whole(String),
    /** What it was meant to be can't be read. */ Broken,
    /** Another kind of archive. */ Other,
}

/// The first facts have to come within this. All of a large file takes longer.
const FIRST: Duration = Duration::from_secs(20);
const REST: Duration = Duration::from_secs(1800);
const MOST: usize = 8 << 20;

/// What a file has in it is only looked at by another process, which can do nothing else. It ends with this.
struct Helper(Option<Child>, BufReader<Timed>);
impl Helper {
    fn new(args: &[&str], file: &File, first: Duration) -> Option<Self> { let (c, o) = start(args, file)?; let mut from = BufReader::new(Timed::new(o)); from.get_mut().start(first, None); Some(Helper(c, from)) }
}
impl Drop for Helper { fn drop(&mut self) { if let Some(c) = &mut self.0 { c.kill().ok(); c.wait().ok(); } } }
#[cfg(not(test))]
fn start(args: &[&str], file: &File) -> Option<(Option<Child>, ChildStdout)> { let mut c = Command::new("/proc/self/exe").args(args).stdin(file.try_clone().ok()?).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?; let o = c.stdout.take()?; Some((Some(c), o)) }
/// The tests' own program can't be one, and what's installed here is no business of theirs.
#[cfg(test)]
fn start(args: &[&str], file: &File) -> Option<(Option<Child>, ChildStdout)> {
    let (from, to) = std::io::pipe().ok()?;
    let (f, name) = (file.try_clone().ok()?, args.get(1).map(|n| (*n).to_owned()));
    let named = args == ["--settings"];
    std::thread::spawn(move || { let mut out = Out(Box::new(to)); match name { Some(n) => out.whole(&f, &n), None if named => out.settings(&f), None => out.list(&f) } });
    Some((None, std::os::fd::OwnedFd::from(from).into()))
}

/// All that's in a package or whatever else somebody has packed.
#[derive(Default, PartialEq, Debug)]
pub struct List { /** Of the file itself. */ pub sum: String, /** What a deb or an rpm has root run. */ pub script: String, /** For one of pacman's. */ pub name: String, pub version: String, pub parts: Vec<Part> }
/// Lists `file` in a helper. Without parts if it isn't an archive. None if some of it is missing, or it was stopped.
pub fn list(file: &File, stopped: &dyn Fn() -> bool) -> Option<List> {
    let mut h = Helper::new(&["--list"], file, REST)?;
    let (mut l, mut whole) = (List::default(), false);
    while let Some((tag, b)) = piece(&mut h.1).filter(|_| !stopped()) {
        match tag {
            b'h' => l.sum = String::from_utf8(b).ok()?, b'n' => l.name = String::from_utf8(b).ok()?, b'v' => l.version = String::from_utf8(b).ok()?, b's' => l.script = String::from_utf8_lossy(&b).into_owned(),
            b'f' => l.parts.push(unpacked(&b)?), b'=' => { whole = true; break; }
            _ => break,
        }
    }
    drop(h);
    if !whole { return None; }
    one_file(&mut l.parts)?;
    Some(l)
}
/// Several names for one file, of which only one comes with what's in it. None if a name leads nowhere.
fn one_file(parts: &mut [Part]) -> Option<()> {
    let mut first: HashMap<String, usize> = HashMap::new();
    for i in 0..parts.len() {
        if parts[i].kind != Sort::File { continue; }
        let at = if parts[i].to.is_empty() { i } else { *first.get(&parts[i].to)? };
        first.insert(parts[i].path.clone(), at);
        if at != i && !parts[i].sum.is_empty() { let (sum, text, cut) = (parts[i].sum.clone(), parts[i].text.clone(), parts[i].cut); (parts[at].sum, parts[at].text, parts[at].cut) = (sum, text, cut); }
    }
    for i in 0..parts.len() { if let Some(at) = first.get(&parts[i].path).copied().filter(|at| *at != i && parts[i].kind == Sort::File) { let p = parts[at].clone(); (parts[i].sum, parts[i].text, parts[i].cut) = (p.sum, p.text, p.cut); } }
    Some(())
}
/// How much is kept of a file, for those that start a program or stand in a menu.
const SHORT: usize = 1 << 16;
fn packed(p: &Part) -> Vec<u8> { [format!("{} {} {:o} {} {} {}\0{}\0{}\0", match p.kind { Sort::File => 'f', Sort::Folder => 'd', Sort::Link => 'l', Sort::Odd => 'x' }, u8::from(p.root), p.mode, u8::from(p.more), u8::from(p.cut), p.sum, p.path, p.to).as_bytes(), &p.text].concat() }
fn unpacked(b: &[u8]) -> Option<Part> {
    let mut s = b.splitn(4, |c| *c == 0);
    let mut text = || s.next().and_then(|t| String::from_utf8(t.to_vec()).ok());
    let (head, path, to) = (text()?, text()?, text()?);
    let h: Vec<&str> = head.split(' ').collect();
    let [kind, root, mode, more, cut, sum] = h[..] else { return None };
    Some(Part { path, to, kind: match kind { "f" => Sort::File, "d" => Sort::Folder, "l" => Sort::Link, _ => Sort::Odd }, root: root == "1", mode: u32::from_str_radix(mode, 8).ok()?, more: more == "1", cut: cut == "1", sum: sum.into(), text: s.next()?.to_vec() })
}
/// What a program made with Electron calls its folder of settings.
pub fn settings(file: &File) -> Option<String> {
    let mut h = Helper::new(&["--settings"], file, FIRST)?;
    piece(&mut h.1).filter(|p| p.0 == b'n').and_then(|p| String::from_utf8(p.1).ok())
}
pub fn serve_settings() {
    qingqi::pictures::confine();
    qingqi::shut::shut_in(qingqi::shut::Needs::Nothing);
    if let Some(f) = given() { Out(Box::new(std::io::stdout())).settings(&f); }
}
/// The helper's side of it.
pub fn serve_list() {
    qingqi::pictures::confine();
    qingqi::shut::shut_in(qingqi::shut::Needs::Nothing);
    if let Some(f) = given() { Out(Box::new(std::io::stdout())).list(&f); }
}
fn given() -> Option<File> { std::io::stdin().as_fd().try_clone_to_owned().ok().map(File::from) }
fn tell_all(file: &File, mut say: impl FnMut(u8, &[u8])) -> Option<()> {
    let len = file.metadata().ok()?.len();
    let lib = unpack::lib()?;
    say(b'h', unpack::sum(&lib, file)?.as_bytes());
    let mut head = [0u8; 8];
    let n = file.read_at(&mut head, 0).ok()?;
    if n < 8 { return Some(()); }
    if image::is_program(&head) {
        // Some are taken apart by what builds them.
        image::all(file, |path, b| say(b'f', &packed(&match b {
            Ok(b) => Part { path, kind: Sort::File, sum: unpack::sum_of(&lib, &b).unwrap_or_default(), cut: b.len() > SHORT, text: b[..b.len().min(SHORT)].to_vec(), ..Default::default() },
            Err(to) => Part { path, kind: Sort::Link, to, ..Default::default() },
        })));
        return Some(());
    }
    // What a deb and an rpm install, and otherwise everything.
    let (at, end) = if head == *b"!<arch>\n" {
        let v = formats::ar(file, len)?;
        let of = |what: &str| v.iter().find(|p| p.0.split_once(".tar").is_some_and(|(n, _)| n == what)).map(|p| (p.1, p.2));
        if let Some(mut a) = of("control").and_then(|(at, end)| Archive::open(&lib, file, at, end)) { while let Ok(Some((n, _))) = a.next() { if n == "postinst" { say(b's', &a.read(SMALL).ok()?); } } }
        of("data")?
    } else if head[..4] == [0xed, 0xab, 0xee, 0xdb] { let (_, script, at) = formats::rpm(file, len)?; say(b's', script.as_bytes()); (at, len) } else { (0, len) };
    let a = if head.starts_with(b"PK\x03\x04") { Archive::zip(&lib, file, end) } else { Archive::open(&lib, file, at, end) };
    let Some(mut a) = a.or_else(|| Archive::alone(&lib, file, len)) else { return Some(()) };
    let mut any = false;
    loop {
        // Not an archive at all, or one that ends too early.
        let (path, _) = match a.next() { Ok(Some(e)) => e, Ok(None) => return Some(()), Err(_) => return (!any).then_some(()) };
        any = true;
        let p = a.part(path, SHORT).ok()?;
        if p.path == ".PKGINFO" && let Some(f) = formats::pkginfo(&p.text) { say(b'n', f.name.as_bytes()); say(b'v', f.version.as_bytes()); }
        say(b'f', &packed(&p));
    }
}

/// Reads `file` in a helper, and says what it found as it comes. To be called on a thread of its own.
pub fn read(file: &File, name: &str, mut say: impl FnMut(Said)) {
    let Some(mut h) = Helper::new(&["--read", name], file, FIRST) else { return say(Said::Broken) };
    let (mut facts, mut image, mut ended) = (Facts::default(), Image::default(), false);
    while let Some((tag, b)) = piece(&mut h.1) {
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        match tag {
            b'.' => { h.1.get_mut().start(REST, None); say(Said::Facts(Box::new(std::mem::take(&mut facts)))); }
            b'E' => image.entry = text(b), b'S' => image.stem = text(b), b'V' => image.version = text(b), b'X' => image.foreign = true,
            b'F' => image.fuse = if b == b"2" { Fuse::Two } else { Fuse::Three },
            b'@' => say(Said::Image(Box::new(std::mem::take(&mut image)))),
            b'N' => say(Said::Name(text(b))), b'I' => say(Said::Icon(b)),
            b'=' => { ended = true; say(Said::Whole(text(b))); }
            b'!' => break, b'-' => { ended = true; say(Said::Other); }
            _ => put(&mut facts, tag, text(b)),
        }
    }
    if !ended { say(Said::Broken); }
}
fn piece(r: &mut impl Read) -> Option<(u8, Vec<u8>)> {
    let mut h = [0u8; 5];
    r.read_exact(&mut h).ok()?;
    let n = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if n > MOST { return None; }
    let mut b = vec![0; n];
    r.read_exact(&mut b).ok()?;
    Some((h[0], b))
}
fn put(f: &mut Facts, tag: u8, v: String) {
    match tag {
        b'k' => f.kind = match v.as_str() { "deb" => Kind::Deb, "rpm" => Kind::Rpm, _ => Kind::Arch },
        b'n' => f.name = v, b'v' => f.version = v, b'a' => f.arch = v, b't' => f.about = v, b'u' => f.url = v, b's' => f.script = v, b'z' => f.size = v.parse().unwrap_or(0),
        b'b' => f.by.push(v), b'd' => f.depends.push(v), b'c' => f.conflicts.push(v), b'p' => f.provides.push(v), b'm' => f.marks.push(v),
        _ => {}
    }
}

struct Out(Box<dyn Write>);
impl Out {
    fn whole(&mut self, f: &File, name: &str) { match tell(f, name, self) { Ok(Some(more)) => self.put(b'=', more.as_bytes()), Ok(None) => self.put(b'-', b""), Err(Broken) => self.put(b'!', b"") } }
    fn settings(&mut self, f: &File) { if let Some(n) = image::settings(f) { self.put(b'n', n.as_bytes()); } }
    fn list(&mut self, f: &File) { let r = tell_all(f, |t, b| self.put(t, b)); self.put(if r.is_some() { b'=' } else { b'!' }, b""); }
    fn put(&mut self, tag: u8, b: &[u8]) {
        let r = self.0.write_all(&[&[tag][..], &(b.len() as u32).to_le_bytes(), b].concat()).and_then(|()| self.0.flush());
        // Nobody listens any more.
        #[cfg(not(test))]
        if r.is_err() { std::process::exit(0); }
        #[cfg(test)]
        if r.is_err() { std::panic::resume_unwind(Box::new(())); }
    }
    fn facts(&mut self, f: &Facts) {
        let kind = match f.kind { Kind::Arch | Kind::Flat => "arch", Kind::Deb => "deb", Kind::Rpm => "rpm" };
        for (t, v) in [(b'k', kind), (b'n', &f.name), (b'v', &f.version), (b'a', &f.arch), (b't', &f.about), (b'u', &f.url), (b's', &f.script), (b'z', &f.size.to_string())] { self.put(t, v.as_bytes()); }
        for (t, v) in [(b'b', &f.by), (b'd', &f.depends), (b'c', &f.conflicts), (b'p', &f.provides), (b'm', &f.marks)] { for s in v { self.put(t, s.as_bytes()); } }
        self.put(b'.', b"");
    }
    fn image(&mut self, i: &Image) {
        for (t, v) in [(b'E', &i.entry), (b'S', &i.stem), (b'V', &i.version)] { self.put(t, v.as_bytes()); }
        if i.foreign { self.put(b'X', b""); }
        match i.fuse { Fuse::No => {} Fuse::Two => self.put(b'F', b"2"), Fuse::Three => self.put(b'F', b"3") }
        self.put(b'@', b"");
    }
}

/// The helper's side.
pub fn serve(name: &str) {
    qingqi::pictures::confine();
    let most = libc::rlimit { rlim_cur: 1200, rlim_max: 1200 };
    // SAFETY: only tells the kernel.
    unsafe { libc::setrlimit(libc::RLIMIT_CPU, &most); }
    qingqi::shut::shut_in(qingqi::shut::Needs::Nothing);
    if let Some(f) = given() { Out(Box::new(std::io::stdout())).whole(&f, name); }
}

/// The scripts it has besides its own, or None if it isn't a package.
fn tell(file: &File, name: &str, out: &mut Out) -> Result<Option<String>, Broken> {
    let len = file.metadata().map_err(|_| Broken)?.len();
    let mut head = [0u8; 8];
    let n = file.read_at(&mut head, 0).map_err(|_| Broken)?;
    if n == 0 { return Err(Broken); }
    let lib = unpack::lib().ok_or(Broken)?;
    if image::is_program(&head) { return Ok(image::tell(file, name, &lib, |s| match s { Ok(i) => out.image(i), Err(b) => out.put(b'I', b) })?.then(String::new)); }
    if head == *b"!<arch>\n" {
        let Some(parts) = formats::ar(file, len) else { return Ok(None) };
        let of = |what: &str| parts.iter().find(|p| p.0.split_once(".tar").is_some_and(|(n, _)| n == what));
        let (_, at, end) = of("control").ok_or(Broken)?;
        let facts = deb(&mut Archive::open(&lib, file, *at, *end).ok_or(Broken)?)?;
        out.facts(&facts);
        if let Some((_, at, end)) = of("data") { face(&lib, file, (*at, *end), &facts.name, out); }
        return Ok(Some(String::new()));
    }
    if head[..4] == [0xed, 0xab, 0xee, 0xdb] {
        let (mut facts, scripts, at) = formats::rpm(file, len).ok_or(Broken)?;
        facts.marks = marked(&facts.name, &scripts);
        out.facts(&facts);
        face(&lib, file, (at, len), &facts.name, out);
        return Ok(Some(String::new()));
    }
    let mut a = Archive::open(&lib, file, 0, len).ok_or(Broken)?;
    // Its own files come first.
    let (mut facts, mut script, mut made, mut n) = (None, String::new(), false, 0);
    while let Some(e) = a.next()?.filter(|e| e.0.starts_with('.') && !e.0.contains('/') && n < 16) {
        n += 1;
        match e.0.as_str() {
            ".PKGINFO" => facts = formats::pkginfo(&a.read(SMALL)?),
            ".INSTALL" => script = formats::clean_lines(&String::from_utf8_lossy(&a.read(SMALL)?)),
            ".MTREE" | ".BUILDINFO" => made = true,
            _ => {}
        }
    }
    let Some(mut facts) = facts.filter(|_| made) else { return Ok(None) };
    facts.script = script;
    out.facts(&facts);
    drop(a);
    // Once more from the start, to its end: pacman wouldn't notice that some of it is missing until it's half installed.
    let mut a = Archive::open(&lib, file, 0, len).ok_or(Broken)?;
    let (mut f, mut hooks) = (Face::new(), String::new());
    while let Some((path, size)) = a.next()? {
        if path.starts_with("usr/share/libalpm/hooks/") && path.ends_with(".hook") && hooks.len() < SMALL {
            hooks += &format!("{}# {path}\n{}\n", if hooks.is_empty() { "" } else { "\n" }, formats::clean_lines(&String::from_utf8_lossy(&a.read(1 << 16)?)));
        } else { f.look(&path, size, &mut a, &facts.name, out)?; }
    }
    drop(a);
    f.end(&lib, file, (0, len), &facts.name, out);
    Ok(Some(hooks))
}

/// What a deb says about itself.
fn deb(a: &mut Archive) -> Result<Facts, Broken> {
    let (mut facts, mut scripts): (Option<Facts>, _) = (None, String::new());
    // Its scripts are only of use if there are others with its name. They come in any order.
    while facts.as_ref().is_none_or(|f| !crate::table::marks(&f.name).is_empty()) {
        // Without them it's still a package.
        let next = match a.next() { Err(_) if facts.is_some() => None, r => r? };
        match next.as_ref().map(|n| n.0.as_str()) {
            None => break,
            Some("control") if facts.is_none() => facts = Some(formats::control(&a.read(SMALL)?).ok_or(Broken)?),
            Some("preinst" | "postinst" | "prerm" | "postrm") if scripts.len() < SMALL => match a.read(SMALL) { Ok(b) => { scripts += &String::from_utf8_lossy(&b); scripts.push('\n'); } Err(_) if facts.is_some() => break, Err(e) => return Err(e) },
            _ => {}
        }
    }
    let mut f = facts.ok_or(Broken)?;
    f.marks = marked(&f.name, &scripts);
    Ok(f)
}
fn marked(name: &str, scripts: &str) -> Vec<String> { crate::table::marks(name).into_iter().filter(|m| scripts.contains(m.as_str())).collect() }

/// Finds a program's name and icon in the files it brings. That there are none is no trouble.
fn face(lib: &Lib, file: &File, (at, end): (u64, u64), name: &str, out: &mut Out) {
    let mut f = Face::new();
    if let Some(mut a) = Archive::open(lib, file, at, end) { while let Ok(Some((path, size))) = a.next() { if f.look(&path, size, &mut a, name, out).is_err() || f.enough() { break; } } }
    f.end(lib, file, (at, end), name, out);
}

struct Face { lang: String, entries: Vec<(String, Entry)>, /** Which of them is the program itself. */ main: Option<usize>, icons: Vec<(u32, String, Vec<u8>)>, /** An icon went by before anything asked for it. */ missed: bool, told: String }
/// How well an icon suits, by its path. 128 to 256 is best for what we draw.
fn suits(path: &str) -> u32 {
    if path.ends_with(".svg") { return 430; }
    let n: u32 = path.split('/').find_map(|d| { let (a, b) = d.split_once('x')?; (a == b.split('@').next()?).then(|| a.parse().ok())? }).unwrap_or(100);
    match n { 128..=256 => 440 + n / 4, 257..=512 => 420, 513.. => 200, n => n }
}
fn bare(icon: &str) -> &str { [".png", ".svg"].iter().find_map(|e| icon.strip_suffix(e)).unwrap_or(icon) }

impl Face {
    fn new() -> Self { Face { lang: formats::lang(), entries: vec![], main: None, icons: vec![], missed: false, told: String::new() } }
    fn main(&self) -> Option<&Entry> { self.main.map(|i| &self.entries[i].1) }
    fn icon(&self, of: &Entry) -> Option<&(u32, String, Vec<u8>)> { self.icons.iter().filter(|i| i.1 == bare(&of.icon)).max_by_key(|i| i.0) }
    fn enough(&self) -> bool { self.main().is_some_and(|e| self.icon(e).is_some_and(|i| i.0 >= 440)) }
    fn look(&mut self, path: &str, size: u64, a: &mut Archive, name: &str, out: &mut Out) -> Result<(), Broken> {
        let file = path.rsplit('/').next().unwrap_or("");
        if let Some(stem) = path.split_once("applications/").and_then(|p| p.1.strip_suffix(".desktop")) && size <= 1 << 16 && self.entries.len() < 32 {
            if let Some(e) = formats::entry(&String::from_utf8_lossy(&a.read(1 << 16)?), &self.lang).filter(|e| !e.hidden) {
                self.entries.push((stem.into(), e));
                // They come in any order.
                self.entries.sort_by(|a, b| a.0.cmp(&b.0));
                let row = crate::table::find(name, &[]);
                self.main = crate::pick::main(self.entries.iter().map(|e| (e.0.as_str(), &e.1)), &[row.as_ref().map_or("", |r| &r.title), name], |_| 0);
            }
            if let Some(n) = self.main().map(|e| e.name.clone()).filter(|n| *n != self.told) { out.put(b'N', n.as_bytes()); self.told = n; }
        } else if (file.ends_with(".png") || file.ends_with(".svg")) && size <= 4 << 20 && !path.contains("/symbolic/") {
            let whole = format!("/{}", bare(path));
            let own = path.contains("icons/") || path.contains("pixmaps/");
            let Some(n) = self.entries.iter().map(|e| bare(&e.1.icon)).find(|i| own && *i == bare(file) || *i == whole).map(str::to_owned) else { self.missed = true; return Ok(()) };
            let s = suits(path);
            if self.icons.iter().any(|i| i.1 == n && i.0 >= s) { return Ok(()); }
            let b = a.read(4 << 20)?;
            self.icons.retain(|i| i.1 != n);
            self.icons.push((s, n, b));
        }
        Ok(())
    }
    fn end(mut self, lib: &Lib, file: &File, (at, end): (u64, u64), name: &str, out: &mut Out) {
        let Some(e) = self.main().cloned() else { return };
        if self.icon(&e).is_none() && self.missed && let Some(mut a) = Archive::open(lib, file, at, end) {
            while let Ok(Some((path, size))) = a.next() { if !path.ends_with(".desktop") && self.look(&path, size, &mut a, name, out).is_err() || self.enough() { break; } }
        }
        if let Some(i) = self.icon(&e) { out.put(b'I', &i.2); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    /// Whether what's in the package `SIMI_FILE` is what bsdtar finds in it.
    #[test]
    #[ignore = "needs a package"]
    fn as_others_unpack_it() {
        let f = std::env::var("SIMI_FILE").expect("SIMI_FILE");
        let d = tempfile::tempdir().unwrap();
        assert!(Command::new("bsdtar").arg("-xf").arg(&f).arg("-C").arg(d.path()).status().unwrap().success());
        let mut l = vec![];
        tell_all(&File::open(&f).unwrap(), |t, b| if t == b'f' { l.push(unpacked(b).unwrap()); }).unwrap();
        one_file(&mut l).unwrap();
        let (lib, mut n, mut hard) = (unpack::lib().unwrap(), 0, 0);
        for p in l.iter().filter(|p| p.kind == Sort::File) { (n, hard) = (n + 1, hard + usize::from(!p.to.is_empty())); assert_eq!(p.sum, unpack::sum(&lib, &File::open(d.path().join(&p.path)).unwrap()).unwrap(), "{}", p.path); }
        println!("{n} files, {hard} by another name");
        assert!(n > 0);
    }
    /// Everything there is to know of what's in one, by whatever name.
    #[test]
    fn lists_archives() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        let large: String = (0..40_000u64).map(|n| format!("{:x}", n.wrapping_mul(0x9e37_79b9_7f4a_7c15))).collect();
        std::fs::create_dir_all(p("t/usr/bin")).unwrap();
        for (n, t, m) in [(".PKGINFO", "pkgname = a\npkgver = 1-1\narch = any\n", 0o644), ("usr/bin/a", "abc", 0o4755), ("usr/bin/z z", large.as_str(), 0o644)] { std::fs::write(p("t").join(n), t).unwrap(); std::fs::set_permissions(p("t").join(n), std::fs::Permissions::from_mode(m)).unwrap(); }
        std::fs::hard_link(p("t/usr/bin/a"), p("t/usr/bin/b")).unwrap();
        symlink("a", p("t/usr/bin/c")).unwrap();
        assert!(Command::new("setfattr").args(["-n", "user.x", "-v", "1"]).arg(p("t/usr/bin/z z")).status().is_ok_and(|s| s.success()));
        let of = |f: &std::path::Path| { let (mut l, mut s) = (vec![], String::new()); let r = tell_all(&File::open(f).unwrap(), |t, b| match t { b'f' => l.push(unpacked(b).unwrap()), b'h' => s = String::from_utf8(b.to_vec()).unwrap(), _ => {} }); one_file(&mut l).unwrap(); (r.is_some(), s, l) };
        for own in [true, false] {
            let mut c = Command::new("bsdtar");
            if own { c.args(["--uid", "0", "--gid", "0"]); }
            assert!(c.args(["--zstd", "-cf"]).arg(p("a.pkg")).arg("-C").arg(p("t")).args([".PKGINFO", "usr"]).status().unwrap().success());
            let (ok, sum, l) = of(&p("a.pkg"));
            let get = |n: &str| l.iter().find(|p| p.path.trim_end_matches('/') == n).unwrap();
            assert!(ok && sum.len() == 64 && l.len() == 7);
            assert!(get("usr/bin/z z").cut && get("usr/bin/z z").text.len() == SHORT && !get("usr/bin/a").cut);
            // What a second name has to say comes from the first, whichever that is.
            let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
            assert!([get("usr/bin/a"), get("usr/bin/b")].iter().any(|p| p.sum == abc && p.text == b"abc" && p.to.is_empty()) && [get("usr/bin/a"), get("usr/bin/b")].iter().any(|p| p.to.starts_with("usr/bin/") && p.kind == Sort::File));
            assert_eq!((get("usr/bin/a").mode, get("usr/bin/a").root, get("usr/bin").kind, get("usr/bin/c").kind, get("usr/bin/c").to.as_str(), get("usr/bin/z z").more), (0o4755, own, Sort::Folder, Sort::Link, "a", false));
        }
        // The makers give out all kinds.
        for k in ["zip", "gnutar", "newc"] {
            assert!(Command::new("bsdtar").args(["--format", k, "-cf"]).arg(p(k)).arg("-C").arg(p("t")).args([".PKGINFO", "usr"]).status().unwrap().success());
            let (ok, _, l) = of(&p(k));
            let sums = |l: &[crate::unpack::Part]| { let mut v: Vec<String> = l.iter().map(|p| p.sum.clone()).filter(|s| !s.is_empty()).collect(); v.sort(); v.dedup(); v };
            assert!(ok && sums(&l).len() == 3 && sums(&l) == sums(&of(&p("a.pkg")).2), "{k}: {l:?}");
        }
        // As an rpm has it: what's in a file comes with the last of its names.
        let (_, _, l) = of(&p("newc"));
        let get = |n: &str| l.iter().find(|p| p.path == n).unwrap();
        assert!(get("usr/bin/a").sum == get("usr/bin/b").sum && get("usr/bin/a").text == b"abc" && get("usr/bin/b").text == b"abc", "{l:?}");
        // A program that's only made smaller.
        for (n, c) in [("gzip", "gz"), ("xz", "xz"), ("zstd", "zst"), ("bzip2", "bz2")] {
            std::fs::write(p("alone"), &large).unwrap();
            assert!(Command::new(n).args(["-kfq"]).arg(p("alone")).status().unwrap().success());
            let (ok, _, l) = of(&p(&format!("alone.{c}")));
            assert!(ok && l.len() == 1 && l[0].kind == Sort::File && l[0].sum == unpack::sum(&unpack::lib().unwrap(), &File::open(p("alone")).unwrap()).unwrap(), "{n} {ok} {}", l.len());
        }
        // One that ends too early, and what isn't an archive.
        let b = std::fs::read(p("a.pkg")).unwrap();
        std::fs::write(p("half"), &b[..b.len() / 2]).unwrap();
        assert!(!of(&p("half")).0);
        std::fs::write(p("text"), "just some text, and nothing that's packed").unwrap();
        let (ok, sum, l) = of(&p("text"));
        assert!(ok && l.len() == 1 && l[0].sum == sum && l[0].path == "data");
    }
}
