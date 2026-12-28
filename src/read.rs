//! Reading the file in a helper that can do nothing else.
//!
//! The helper is this program run with `--read`, with the file as its input. What it finds comes out in pieces: a letter, a length, and that many bytes.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::formats::{self, Entry, Facts, Kind, SMALL};
use crate::image::{self, Fuse, Image};
use crate::pictures::{Lib, Timed};
use crate::unpack::{self, Archive, Broken};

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

/// Reads `file` in a helper, and says what it found as it comes. To be called on a thread of its own.
pub fn read(file: &File, name: &str, mut say: impl FnMut(Said)) {
    let Ok(f) = file.try_clone() else { return say(Said::Broken) };
    let Ok(mut c) = Command::new(if cfg!(test) { "/usr/bin/simi" } else { "/proc/self/exe" }).args(["--read", name]).stdin(f).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return say(Said::Broken) };
    let mut from = BufReader::new(Timed::new(c.stdout.take().unwrap()));
    from.get_mut().start(FIRST, None);
    let (mut facts, mut image, mut ended) = (Facts::default(), Image::default(), false);
    while let Some((tag, b)) = piece(&mut from) {
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        match tag {
            b'.' => { from.get_mut().start(REST, None); say(Said::Facts(Box::new(std::mem::take(&mut facts)))); }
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
    c.kill().ok();
    c.wait().ok();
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

struct Out(std::io::Stdout);
impl Out {
    fn put(&mut self, tag: u8, b: &[u8]) {
        let r = self.0.write_all(&[&[tag][..], &(b.len() as u32).to_le_bytes(), b].concat()).and_then(|()| self.0.flush());
        // Nobody listens any more.
        if r.is_err() { std::process::exit(0); }
    }
    fn facts(&mut self, f: &Facts) {
        let kind = match f.kind { Kind::Arch => "arch", Kind::Deb => "deb", Kind::Rpm => "rpm" };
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
    crate::pictures::confine();
    let most = libc::rlimit { rlim_cur: 1200, rlim_max: 1200 };
    // SAFETY: only tells the kernel.
    unsafe { libc::setrlimit(libc::RLIMIT_CPU, &most); }
    crate::shut::shut_in(crate::shut::Needs::Nothing);
    let mut out = Out(std::io::stdout());
    match tell(name, &mut out) { Ok(Some(more)) => out.put(b'=', more.as_bytes()), Ok(None) => out.put(b'-', b""), Err(Broken) => out.put(b'!', b"") }
}

/// The scripts it has besides its own, or None if it isn't a package.
fn tell(name: &str, out: &mut Out) -> Result<Option<String>, Broken> {
    let file = File::from(std::io::stdin().as_fd().try_clone_to_owned().map_err(|_| Broken)?);
    let len = file.metadata().map_err(|_| Broken)?.len();
    let mut head = [0u8; 8];
    let n = file.read_at(&mut head, 0).map_err(|_| Broken)?;
    if n == 0 { return Err(Broken); }
    let lib = unpack::lib().ok_or(Broken)?;
    if image::is_program(&head) { return Ok(image::tell(&file, name, &lib, |s| match s { Ok(i) => out.image(i), Err(b) => out.put(b'I', b) })?.then(String::new)); }
    if head == *b"!<arch>\n" {
        let Some(parts) = formats::ar(&file, len) else { return Ok(None) };
        let of = |what: &str| parts.iter().find(|p| p.0.split_once(".tar").is_some_and(|(n, _)| n == what));
        let (_, at, end) = of("control").ok_or(Broken)?;
        let facts = about(&mut Archive::open(&lib, &file, *at, *end).ok_or(Broken)?)?;
        out.facts(&facts);
        if let Some((_, at, end)) = of("data") { face(&lib, &file, (*at, *end), &facts.name, out); }
        return Ok(Some(String::new()));
    }
    if head[..4] == [0xed, 0xab, 0xee, 0xdb] {
        let (mut facts, scripts, at) = formats::rpm(&file, len).ok_or(Broken)?;
        facts.marks = marked(&facts.name, &scripts);
        out.facts(&facts);
        face(&lib, &file, (at, len), &facts.name, out);
        return Ok(Some(String::new()));
    }
    let mut a = Archive::open(&lib, &file, 0, len).ok_or(Broken)?;
    // Its own files come first.
    let (mut facts, mut script, mut made, mut n) = (None, String::new(), false, 0);
    loop {
        let Some(e) = a.next()?.filter(|e| e.0.starts_with('.') && !e.0.contains('/') && n < 16) else { break };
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
    let mut a = Archive::open(&lib, &file, 0, len).ok_or(Broken)?;
    let (mut f, mut hooks) = (Face::new(), String::new());
    while let Some((path, size)) = a.next()? {
        if path.starts_with("usr/share/libalpm/hooks/") && path.ends_with(".hook") && hooks.len() < SMALL {
            hooks += &format!("{}# {path}\n{}\n", if hooks.is_empty() { "" } else { "\n" }, formats::clean_lines(&String::from_utf8_lossy(&a.read(1 << 16)?)));
        } else { f.look(&path, size, &mut a, &facts.name, out)?; }
    }
    drop(a);
    f.end(&lib, &file, (0, len), &facts.name, out);
    Ok(Some(hooks))
}

/// What a deb says about itself.
fn about(a: &mut Archive) -> Result<Facts, Broken> {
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
