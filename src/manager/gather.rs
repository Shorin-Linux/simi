//! Makes the list of all programs, from what's on the disk already: pacman's databases, what AppStream says about
//! programs, and the last lists of the AUR. It's done by a process of its own that can only read, since most of it comes from
//! elsewhere and takes a lot of memory for a moment.

use std::collections::HashMap;
use std::ffi::CString;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use qingqi::xml;

use super::front::{self, FLAT};
use super::shelf::{self, ALONE, COMMON, Draft, Kind, NONE, OLD, Orders, PROGRAM, Rec, Source, UNSEEN, clean};
use crate::check::is_name;
use crate::table;
use crate::web::Json;

const SYNC: &str = "/var/lib/pacman/sync";
const CONF: &str = "/etc/pacman.conf";
/// Where AppStream's data on the repositories may be.
const CATALOGUES: [&str; 2] = ["/usr/share/swcatalog", "/var/lib/swcatalog"];
/// As many dependencies as are ever shown.
pub const NEEDS: usize = 14;
/// As many reasons as are given for what isn't safe.
const REASONS: usize = 8;
/// No list has more in it than that, unpacked, nor more packages.
pub const UNPACKED: u64 = if cfg!(test) { 8 << 20 } else { 512 << 20 };
const MANY: usize = 1 << 20;
/// The stamp of what was made from nothing.
pub const NEVER: u64 = 0;

/// Everything that's read, wherever it is.
#[derive(Clone, Debug)]
pub struct From { pub sync: PathBuf, pub catalogues: Vec<PathBuf>, /** Flathub's data, by where flatpak keeps it. */ pub flathub: Vec<PathBuf>, /** Our own folder, with the lists of the AUR. */ pub cache: PathBuf, /** Which of them. */ pub aur: Aur }
/// Which AUR.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Aur { #[default] Vaur, Official }
impl Aur {
    pub fn key(self) -> &'static str { match self { Aur::Vaur => "vaur", Aur::Official => "aur" } }
    pub fn of(s: &str) -> Self { if s == "aur" { Aur::Official } else { Aur::Vaur } }
    /// What's downloaded for it. The first is what most is in, and what isn't in that nobody has looked at, unless it says so itself.
    pub fn lists(self) -> &'static [&'static str] { match self { Aur::Vaur => &["vaur.json.gz", "vaur-unsafe.json", "vaur-others.json"], Aur::Official => &["aur.json.gz"] } }
}
impl From {
    pub fn here(aur: Aur) -> Self {
        From { sync: SYNC.into(), catalogues: CATALOGUES.map(PathBuf::from).into(), flathub: flatpaks().into_iter().filter(|_| crate::flat::is_there()).map(|d| d.join("appstream/flathub").join(std::env::consts::ARCH).join("active")).collect(), cache: cache(), aur }
    }
    /// The AUR's lists that are read. Without VAUR's own it's the AUR's, where nothing has been looked at.
    pub fn lists(&self) -> Vec<&'static str> {
        let own = self.aur.lists();
        if self.aur == Aur::Vaur && !self.cache.join(own[0]).is_file() { [&own[1..2], Aur::Official.lists()].concat() } else { own.to_vec() }
    }
    /// Changes with anything it's made from.
    pub fn stamp(&self) -> u64 {
        let mut h = Fnv::default();
        let mut file = |p: &Path| { p.hash(&mut h); if let Ok(m) = p.metadata() { (m.len(), m.mtime(), m.mtime_nsec()).hash(&mut h); } };
        file(Path::new(CONF));
        for d in std::iter::once(self.sync.clone()).chain(self.catalogues.iter().map(|c| c.join("xml"))) { for f in files(&d) { file(&f); } }
        for f in &self.flathub { file(&f.join("appstream.xml.gz")); }
        for l in self.lists() { file(&self.cache.join(l)); }
        // The programs we put first, the languages, and how it's all written down.
        file(Path::new("/proc/self/exe"));
        (self.aur.key(), languages()).hash(&mut h);
        h.finish()
    }
}
/// The files in a folder, in order.
fn files(d: &Path) -> Vec<PathBuf> { let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect(); v.sort(); v }
/// Where flatpak keeps things, for everybody and for this user.
pub fn flatpaks() -> [PathBuf; 2] {
    [std::env::var_os("FLATPAK_SYSTEM_DIR").map_or_else(|| "/var/lib/flatpak".into(), PathBuf::from), std::env::var_os("FLATPAK_USER_DIR").map_or_else(|| qingqi::data_dir().join("flatpak"), PathBuf::from)]
}
pub fn cache() -> PathBuf { qingqi::cache_dir().join("simi") }

/// The same from one start to the next, which the standard one doesn't promise.
pub(super) struct Fnv(u64);
impl Default for Fnv { fn default() -> Self { Fnv(0xcbf2_9ce4_8422_2325) } }
impl Hasher for Fnv {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for b in b { self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3); } }
}

/// What the user reads, the best first, as AppStream's data may call it: "zh_CN", "zh_Hans", "zh". Nothing for English.
pub fn languages() -> Vec<String> { qingqi::lang::tags().iter().flat_map(|l| names_of(l)).collect() }
fn names_of(l: &str) -> Vec<String> {
    let Some((short, land)) = l.split_once('_') else { return if l.len() == 2 && l != "en" { vec![l.into()] } else { vec![] } };
    if short == "en" { return vec![]; }
    let mut v = vec![l.to_owned()];
    if short == "zh" { let kind = if matches!(land, "TW" | "HK" | "MO") { "zh_Hant" } else { "zh_Hans" }; v.extend([format!("{kind}_{land}"), kind.into()]); }
    v.push(short.into());
    v
}
/// How good a language is. 0 is the best, and None if the user doesn't read it.
fn reads(langs: &[String], l: &str) -> Option<usize> { let l = l.replace('-', "_"); langs.iter().position(|x| x.eq_ignore_ascii_case(&l)) }

/// The output of a program that's there on every Arch system.
fn from(program: &str, args: &[&std::ffi::OsStr]) -> Option<(std::process::Child, std::process::ChildStdout)> {
    // Shut in, it can't open anything for writing, not even to throw it away. So they complain where we do.
    let mut c = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
    let o = c.stdout.take()?;
    Some((c, o))
}
fn said(program: &str, args: &[&std::ffi::OsStr]) -> Vec<u8> {
    let mut v = vec![];
    if let Some((mut c, o)) = from(program, args) { o.take(UNPACKED).read_to_end(&mut v).ok(); c.wait().ok(); }
    v
}
/// To be read to its end or let go before the program is waited for.
pub fn unpacked(p: &Path) -> Option<(std::process::Child, std::io::Take<std::process::ChildStdout>)> { p.is_file().then(|| from("/usr/bin/gzip", &["-dc".as_ref(), "--".as_ref(), p.as_os_str()]))?.map(|(c, o)| (c, o.take(UNPACKED))) }

/// Bytes in KiB, where one that's there is never nothing.
fn kib(n: u64) -> u32 { u32::try_from(n.div_ceil(1024)).unwrap_or(u32::MAX) }

/// All packages of one of pacman's databases, by name.
fn repository(db: &Path, source: u8) -> Vec<Draft> {
    packages(&String::from_utf8_lossy(&said("/usr/bin/bsdtar", &["-xOf".as_ref(), db.as_os_str()])), source)
}
fn packages(s: &str, source: u8) -> Vec<Draft> {
    let mut v: Vec<Draft> = vec![];
    let (mut part, mut needs, mut more) = ("", 0, false);
    for l in s.lines() {
        if l.is_empty() { continue; }
        if l.starts_with('%') && l.ends_with('%') {
            (part, needs, more) = (l, 0, false);
            if l == "%FILENAME%" { v.push(Draft { rec: Rec { source, next: NONE, ..Default::default() }, ..Default::default() }); }
            continue;
        }
        let Some(d) = v.last_mut() else { continue };
        match part {
            "%NAME%" => d.name = l.into(), "%VERSION%" => d.version = clean(l), "%DESC%" => d.own = clean(l), "%URL%" => d.url = clean(l), "%BASE%" => d.base = l.into(),
            "%CSIZE%" => d.rec.load = kib(l.parse().unwrap_or(0)), "%ISIZE%" => d.rec.size = kib(l.parse().unwrap_or(0)),
            "%LICENSE%" => { needs += 1; if needs <= NEEDS { join(&mut d.licence, &clean(l)); } }
            "%DEPENDS%" => { needs += 1; if needs <= NEEDS { join(&mut d.needs, &clean(l.split(['<', '>', '=']).next().unwrap_or(""))); } else if !std::mem::replace(&mut more, true) { d.needs += " …"; } }
            _ => {}
        }
    }
    v.retain(|d| is_name(&d.name) && (d.base.is_empty() || is_name(&d.base)));
    for d in &mut v { d.licence = clean(&d.licence); if d.base == d.name { d.base.clear(); } }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.dedup_by(|a, b| a.name == b.name);
    v
}
fn join(to: &mut String, s: &str) { if !to.is_empty() { to.push(' '); } to.push_str(s); }

/// Each object of a list in JSON, however large that is. `f` gets them one after another.
fn objects(mut from: impl Read, mut f: impl FnMut(&str)) {
    let (mut buf, mut at, mut deep, mut start, mut quoted, mut escaped) = (vec![], 0, 0i32, None, false, false);
    loop {
        let old = buf.len();
        buf.resize(old + (256 << 10), 0);
        let n = match from.read(&mut buf[old..]) { Ok(n) => n, Err(e) if e.kind() == std::io::ErrorKind::Interrupted => { buf.truncate(old); continue; } Err(_) => 0 };
        buf.truncate(old + n);
        if n == 0 { return; }
        while at < buf.len() {
            let b = buf[at];
            at += 1;
            if quoted { if escaped { escaped = false; } else if b == b'\\' { escaped = true; } else if b == b'"' { quoted = false; } continue; }
            match b {
                b'"' => quoted = true,
                b'{' => { if deep == 0 { start = Some(at - 1); } deep += 1; }
                b'}' => { deep -= 1; if deep == 0 && let Some(s) = start.take() { f(&String::from_utf8_lossy(&buf[s..at])); } deep = deep.max(0); }
                _ => {}
            }
        }
        // No package is that long.
        if start.is_some_and(|s| at - s > 8 << 20) { return; }
        let done = start.unwrap_or(at);
        buf.drain(..done);
        at -= done;
        start = start.map(|_| 0);
    }
}

/// Puts what `f` makes of each of them into `to`, in their order. That's most of the work there is, so several do it at once.
fn each<T: Send>(from: impl Read, to: &mut Vec<T>, f: impl Fn(&Json, &mut Vec<T>) + Sync) {
    use std::sync::Mutex;
    /// So many bytes at a time, and no more of them wait than there are hands.
    const PART: usize = 512 << 10;
    let n = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let (give, parts) = std::sync::mpsc::sync_channel::<(usize, String, Vec<usize>)>(n);
    // Which part is next, and those that were done before it was.
    let (parts, all) = (Mutex::new(parts), Mutex::new((0, HashMap::new(), to)));
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| loop {
                let next = parts.lock().map(|p| p.recv());
                let Ok(Ok((at, text, ends))) = next else { return };
                let (mut v, mut from) = (vec![], 0);
                for e in ends { if let Some(j) = Json::read(&text[from..e]) { f(&j, &mut v); } from = e; }
                let Ok(mut a) = all.lock() else { return };
                let (next, early, to) = &mut *a;
                early.insert(at, v);
                while let Some(v) = early.remove(next) { to.extend(v); *next += 1; }
            });
        }
        let (mut at, mut count, mut text, mut ends) = (0, 0, String::new(), vec![]);
        objects(from, |o| {
            if count == MANY { return; }
            count += 1;
            text += o;
            ends.push(text.len());
            if text.len() >= PART { give.send((at, std::mem::take(&mut text), std::mem::take(&mut ends))).ok(); at += 1; }
        });
        give.send((at, text, ends)).ok();
        drop(give);
    });
}
/// Only what they're called.
pub fn names(from: impl Read) -> Vec<String> { let mut v = vec![]; each(from, &mut v, |j, v| v.extend(j.text("Name").map(str::to_owned))); v }
/// Packages of the AUR in a list, however it's made: ours have what VAUR says about them.
fn aur(from: impl Read, to: &mut Vec<Draft>, source: u8, unseen: bool) {
    let most = to.len() + MANY;
    each(from, to, |j, v| {
        // The AUR's own interface has them in an envelope, and so has the list of the unsafe ones.
        let inner = ["results", "rows"].iter().find_map(|k| Some(j.list(k)).filter(|l| !l.is_empty()));
        for j in inner.unwrap_or(std::slice::from_ref(j)) { v.extend(package(j, source, unseen)); }
    });
    to.truncate(most);
}
/// How dangerous VAUR takes one for, and why.
pub fn judged(j: &Json) -> Option<(u8, String)> { (j.text("Status") == Some("unsafe")).then(|| ((j.number("Score").unwrap_or(0.0) as u8).clamp(1, 10), j.list("Findings").iter().filter_map(|f| if let Json::Text(t) = f { Some(clean(t)) } else { None }).take(REASONS).collect::<Vec<_>>().join(" "))) }
fn package(j: &Json, source: u8, unseen: bool) -> Option<Draft> {
    let t = |k: &str| clean(j.text(k).unwrap_or(""));
    // What can't be one is nobody's name, and it would be a dangerous word for pacman and for git.
    let name = j.text("Name").filter(|n| is_name(n))?.to_owned();
    let base = j.text("PackageBase").unwrap_or("").to_owned();
    if !base.is_empty() && !is_name(&base) { return None; }
    let (mark, why) = judged(j).unwrap_or((if unseen { UNSEEN } else { 0 }, String::new()));
    Some(Draft { why, base: if base == name { String::new() } else { base }, version: t("Version"), own: t("Description"), url: t("URL"), rec: Rec { source, mark, next: NONE, votes: j.number("NumVotes").unwrap_or(0.0) as u32, popular: j.number("Popularity").unwrap_or(0.0) as f32, flags: if j.number("OutOfDate").is_some() { OLD } else { 0 } | if j.text("Maintainer").is_none() { ALONE } else { 0 }, ..Default::default() }, name, ..Default::default() })
}
/// All of them, by name. Where one is in several lists, as they aren't all from the same moment, being unsafe counts more than being safe, and that more than that nobody has looked at it.
fn aur_all(f: &From, source: u8) -> Vec<Draft> {
    let mut v = vec![];
    for l in f.lists() {
        let p = f.cache.join(l);
        let unseen = l != Aur::Vaur.lists()[0];
        if l.ends_with(".gz") { if let Some((mut c, o)) = unpacked(&p) { aur(o, &mut v, source, unseen); c.wait().ok(); } }
        else if let Ok(o) = std::fs::File::open(&p) { aur(o, &mut v, source, unseen); }
    }
    let how = |d: &Draft| match d.rec.mark { UNSEEN => 2, 0 => 1, _ => 0 };
    v.sort_by(|a, b| a.name.cmp(&b.name).then(how(a).cmp(&how(b))));
    v.dedup_by(|a, b| a.name == b.name);
    v
}

/// What AppStream says about one program.
#[derive(Clone, Debug, Default, PartialEq)]
struct About { id: String, /** Whose it is: a package, or what flatpak calls it. */ whose: String, name: String, /** In English. */ plain: String, about: String, /** Whether that's in the user's language. */ read: bool, version: String, licence: String, icon: String, sites: Vec<String>, page: String, cat: u8, kind: String }
impl About { fn is_program(&self) -> bool { matches!(self.kind.as_str(), "desktop-application" | "desktop") } }

fn catalogue(from: impl Read, icons: &Path, langs: &[String]) -> Vec<About> {
    use xml::Event::*;
    let mut r = xml::Reader::new(from);
    let (mut out, mut origin) = (vec![], String::new());
    loop {
        match r.next() {
            Over => return out,
            Start if r.name == "components" => origin = r.attr("origin").unwrap_or("").into(),
            Start if r.name == "component" => { let kind = r.attr("type").unwrap_or("").to_owned(); out.extend(component(&mut r, kind, &origin, icons, langs)); }
            _ => {}
        }
    }
}
fn component(r: &mut xml::Reader, kind: String, origin: &str, icons: &Path, langs: &[String]) -> Option<About> {
    use xml::Event::*;
    let mut a = About { kind, ..Default::default() };
    // How good the language is of what's there, where a lower one is better.
    let (mut name, mut about, mut cats, mut deep) = (usize::MAX, usize::MAX, vec![], 1);
    while deep > 0 {
        match r.next() {
            Over => return None,
            End => deep -= 1,
            Text => {}
            Start => {
                let (n, lang) = (r.name.clone(), r.attr("lang").map(str::to_owned));
                let how = match &lang { Some(l) => reads(langs, l), None => Some(langs.len()) };
                let text = |r: &mut xml::Reader| { let mut s = String::new(); let mut d = 1; while d > 0 { match r.next() { Over => break, Start => d += 1, End => d -= 1, Text => s += &r.text } } clean(&s) };
                match n.as_str() {
                    "categories" | "releases" => deep += 1,
                    "name" => { let s = text(r); if lang.is_none() { a.plain = s.clone(); } if let Some(h) = how && h < name && !s.is_empty() { (name, a.name) = (h, s); } }
                    "summary" => { let s = text(r); if let Some(h) = how && h < about && !s.is_empty() { (about, a.about) = (h, s); } }
                    "id" => a.id = text(r), "project_license" => a.licence = text(r), "category" => cats.push(text(r)),
                    "pkgname" => a.whose = text(r),
                    // "app/org.gimp.GIMP/x86_64/stable"
                    "bundle" if r.attr("type") == Some("flatpak") => { let s = text(r); a.whose = s.split('/').nth(1).unwrap_or("").into(); }
                    "url" => { let main = r.attr("type") == Some("homepage"); let s = text(r); if main { a.page = s.clone(); } a.sites.extend(site(&s)); }
                    "icon" if r.attr("type") == Some("cached") => { let s = text(r); if !s.contains('/') && !s.is_empty() { a.icon = if origin.is_empty() || origin == "flatpak" { icons.join("icons/*").join(s) } else { icons.join("icons").join(origin).join("*").join(s) }.to_string_lossy().into_owned(); } }
                    // The newest comes first.
                    "release" => { if a.version.is_empty() { a.version = clean(r.attr("version").unwrap_or("")); } r.skip(); }
                    _ => r.skip(),
                }
            }
        }
    }
    // What isn't translated is in English.
    (a.read, a.cat) = (about < langs.len().max(1), category(&cats));
    (!a.whose.is_empty()).then_some(a)
}

/// Which of our eight it belongs to, from 1, by AppStream's categories. The more exact ones count more than those that say little. 0 if it's none of them.
pub fn category(v: &[String]) -> u8 {
    const RULES: [(u8, &[&str]); 9] = [
        (2, &["WebBrowser"]),
        (1, &["InstantMessaging", "Chat", "IRCClient", "VideoConference", "Email", "Telephony", "Feed", "News"]),
        (5, &["AudioVideoEditing", "Sequencer", "Midi", "Recorder", "2DGraphics", "3DGraphics", "VectorGraphics", "RasterGraphics", "Photography", "Publishing"]),
        (7, &["Game"]), (6, &["Development", "IDE"]),
        (3, &["Office", "WordProcessor", "Spreadsheet", "Presentation", "Calendar", "ProjectManagement", "Finance", "Dictionary"]),
        (4, &["AudioVideo", "Audio", "Video", "Player", "Music", "TV"]), (5, &["Graphics"]),
        // Much is on the network, but only some of it is for talking.
        (8, &["Utility", "System", "Settings", "Network"]),
    ];
    RULES.iter().find(|(_, names)| v.iter().any(|c| names.contains(&c.as_str()))).map_or(0, |r| r.0)
}

/// Whose site it is, to tell whether two things by the same name are the same: a project's address where many have theirs, otherwise the domain.
pub fn site(url: &str) -> Option<String> {
    let s = url.split_once("://")?.1.to_ascii_lowercase();
    let (host, path) = s.split_once('/').unwrap_or((&s, ""));
    let host = host.rsplit('@').next()?.split(':').next()?.trim_start_matches("www.");
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 { return None; }
    let own = |n: usize| { let v: Vec<&str> = path.split(['/', '?', '#']).filter(|p| !p.is_empty()).take(n).collect(); (v.len() == n).then(|| format!("{host}/{}", v.join("/").trim_end_matches(".git"))) };
    if ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org", "gitee.com", "git.sr.ht", "sr.ht", "gitlab.freedesktop.org", "gitlab.gnome.org", "invent.kde.org", "launchpad.net"].contains(&host) { return own(if host == "launchpad.net" { 1 } else { 2 }); }
    if ["sourceforge.net", "aur.archlinux.org", "archlinux.org", "flathub.org", "pypi.org", "npmjs.com", "crates.io", "example.com", "google.com", "sites.google.com"].contains(&host) { return if host == "sourceforge.net" { own(2) } else { None }; }
    // "somebody.github.io" is that somebody's, and "co.uk" is nobody's.
    let n = if parts.len() > 2 && (parts[parts.len() - 2].len() <= 3 && parts[parts.len() - 1].len() == 2 || matches!(host.split_once('.').map(|h| h.1), Some("github.io" | "gitlab.io" | "sourceforge.io" | "sourceforge.net" | "readthedocs.io" | "itch.io" | "codeberg.page" | "pages.dev" | "gitlab.com"))) { 3 } else { 2 };
    Some(parts[parts.len().saturating_sub(n)..].join("."))
}

/// Whether a program from Flathub is named after whoever has this site, as "no.mifi.losslesscut" is after github.com/mifi. Flathub only lets them do so.
pub fn owns(site: &str, id: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().replace(['_', '-'], "");
    let mut p = id.split('.');
    let (Some(land), Some(name)) = (p.next(), p.next()) else { return false };
    let who = if matches!(name, "github" | "gitlab" | "codeberg" | "sourceforge") { p.next().unwrap_or("") } else { name };
    match site.split_once('/') {
        Some((_, path)) => plain(path.split('/').next().unwrap_or("")) == plain(who),
        None => plain(site) == plain(&format!("{name}.{land}")) || site.split_once('.').is_some_and(|(s, on)| matches!(on, "github.io" | "gitlab.io" | "codeberg.page") && plain(s) == plain(who)),
    }
}

/// "Visual Studio Code" as a package would be called.
pub fn slug(s: &str) -> String { s.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-") }
/// What packages put behind a program's name when it's still the same program.
const ENDINGS: [&str; 9] = ["-bin", "-appimage", "-desktop", "-desktop-bin", "-browser", "-browser-bin", "-stable-bin", "-fresh", "-qt"];

/// What packages of a program from Flathub may be called.
pub fn variants(title: &str, id: &str) -> Vec<String> {
    let (full, last) = (slug(title), id.rsplit('.').next().unwrap_or("").to_lowercase());
    // "LM Studio" may be "lm-studio" or "lmstudio".
    let mut v = vec![full.clone(), full.replace('-', ""), slug(&last), last];
    let mut seen = std::collections::HashSet::new();
    v.retain(|n| n.len() > 1 && seen.insert(n.clone()));
    v.iter().flat_map(|n| std::iter::once("").chain(ENDINGS).map(move |e| format!("{n}{e}"))).collect()
}

/// How a package ends that isn't built from its sources, and one with the window of what's a server or for the terminal without it.
const PACKED: [&str; 2] = ["-bin", "-appimage"];
const WINDOWS: [&str; 3] = ["-client", "-desktop", "-gui"];
/// With as many votes a package of the AUR is what it says it is.
pub const KNOWN: u32 = 30;

/// Which packages are the same program.
struct Groups(Vec<u32>);
impl Groups {
    fn new(n: usize) -> Self { Groups((0..n as u32).collect()) }
    fn of(&mut self, mut i: u32) -> u32 { while self.0[i as usize] != i { self.0[i as usize] = self.0[self.0[i as usize] as usize]; i = self.0[i as usize]; } i }
    fn join(&mut self, a: u32, b: u32) { let (a, b) = (self.of(a), self.of(b)); if a != b { self.0[a.max(b) as usize] = a.min(b); } }
}

/// Everything, with the common ones and what belongs together found out.
fn all(f: &From) -> (Vec<Source>, Vec<Draft>, Orders) {
    let langs = languages();
    let conf = String::from_utf8_lossy(&said("/usr/bin/pacman-conf", &["--repo-list".as_ref()])).into_owned();
    let names: Vec<String> = conf.lines().map(clean).filter(|n| !n.is_empty() && !n.contains('/')).collect();
    let mut sources: Vec<Source> = names.iter().map(|n| Source { kind: Kind::Repo, name: n.clone() }).collect();
    let (at_aur, at_flat) = (sources.len(), sources.len() + 1);
    sources.extend([Source { kind: Kind::Aur, name: "AUR".into() }, Source { kind: Kind::Flat, name: "Flathub".into() }]);
    let (mut repos, others, known, flats) = std::thread::scope(|s| {
        let repos: Vec<_> = names.iter().enumerate().map(|(i, n)| { let db = f.sync.join(format!("{n}.db")); s.spawn(move || repository(&db, i as u8)) }).collect();
        let others = s.spawn(|| aur_all(f, at_aur as u8));
        let known = s.spawn(|| f.catalogues.iter().flat_map(|c| files(&c.join("xml")).into_iter().map(move |x| (c, x))).filter(|x| x.1.extension().is_some_and(|e| e == "gz")).flat_map(|(c, x)| { let Some((mut p, o)) = unpacked(&x) else { return vec![] }; let v = catalogue(o, c, &langs); p.wait().ok(); v }).collect::<Vec<_>>());
        let flats = s.spawn(|| f.flathub.iter().find_map(|d| { let (mut p, o) = unpacked(&d.join("appstream.xml.gz"))?; let v = catalogue(o, d, &langs); p.wait().ok(); (!v.is_empty()).then_some(v) }).unwrap_or_default());
        (repos.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect::<Vec<_>>(), others.join().unwrap_or_default(), known.join().unwrap_or_default(), flats.join().unwrap_or_default())
    });
    describe(&mut repos, &known);
    let mut flats = flathub(flats, at_flat as u8);
    let mut v = repos;
    v.extend(others);
    let flat_from = v.len() as u32;
    let sites: Vec<Vec<String>> = flats.iter_mut().map(|f| std::mem::take(&mut f.1)).collect();
    v.extend(flats.into_iter().map(|f| f.0));
    let o = arrange(&sources, &mut v, flat_from, &sites);
    (sources, v, o)
}

/// Puts what AppStream says about programs to their packages. One may have several: then it's the one that's called like it.
fn describe(repos: &mut [Draft], known: &[About]) {
    let mut by: HashMap<&str, Vec<&About>> = HashMap::new();
    for a in known { by.entry(&a.whose).or_default().push(a); }
    for d in repos {
        let Some(v) = by.get(d.name.as_str()) else { continue };
        let good = |a: &&&About| {
            let id = a.id.trim_end_matches(".desktop").to_ascii_lowercase();
            let own = slug(&a.plain);
            // Of a suite it's the one that's called like all of it: `LibreOffice` in `libreoffice-fresh`, and not one of its parts.
            let like = if id == d.name || id.rsplit('.').next() == Some(d.name.as_str()) || own == d.name { 0 } else if d.name.strip_prefix(own.as_str()).is_some_and(|r| r.starts_with('-')) { 1 } else { 2 };
            (!a.is_program(), like, a.id.len())
        };
        let Some(a) = v.iter().min_by_key(good) else { continue };
        (d.id, d.icon, d.rec.cat) = (a.id.trim_end_matches(".desktop").into(), a.icon.clone(), a.cat);
        // Several programs in one package aren't called like the first of them.
        if a.is_program() { (d.title, d.alias) = (a.name.clone(), a.plain.clone()); d.rec.flags |= PROGRAM; }
        if a.read && a.is_program() { d.about = a.about.clone(); }
    }
}

/// Flathub's programs and what else it has, by what flatpak calls them, with all their sites.
fn flathub(v: Vec<About>, source: u8) -> Vec<(Draft, Vec<String>)> {
    let mut v: Vec<_> = v.into_iter().filter(|a| a.kind != "runtime" && crate::flat::is_id(&a.whose)).map(|a| {
        let d = Draft { rec: Rec { source, cat: a.cat, next: NONE, flags: if a.is_program() { PROGRAM } else { 0 }, ..Default::default() }, title: a.name, alias: a.plain, about: if a.read { a.about.clone() } else { String::new() }, own: a.about, version: a.version, url: a.page, licence: a.licence, icon: a.icon, id: a.id.trim_end_matches(".desktop").into(), name: a.whose, ..Default::default() };
        (d, a.sites)
    }).collect();
    v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    v.dedup_by(|a, b| a.0.name == b.0.name);
    v
}

/// Finds what belongs together, what it's called, and every order there is. Those from Flathub begin at `flat`, with their sites.
fn arrange(sources: &[Source], v: &mut [Draft], flat: u32, sites: &[Vec<String>]) -> Orders {
    let mut g = Groups::new(v.len());
    let (front, rows) = (front::all(), table::all());
    // Of the common ones: where in the list, and which of its sources.
    let mut place: HashMap<u32, (usize, usize)> = HashMap::new();
    // All that our own lists name.
    let mut listed = std::collections::HashSet::new();
    {
        let mut by: HashMap<&str, Vec<u32>> = HashMap::with_capacity(v.len());
        for (i, d) in v.iter().enumerate() { let l = by.entry(&d.name).or_default(); if let Some(&f) = l.first() { g.join(f, i as u32); } l.push(i as u32); }
        let ids: HashMap<String, u32> = v[flat as usize..].iter().enumerate().flat_map(|(i, d)| [d.name.to_ascii_lowercase(), d.id.to_ascii_lowercase()].map(|k| (k, flat + i as u32))).collect();
        let find = |n: &str| match n.strip_prefix(FLAT) { Some(id) => by.get(id).and_then(|l| l.iter().find(|i| **i >= flat)).into_iter().copied().collect::<Vec<_>>(), None => by.get(n).map(|l| l.iter().copied().filter(|i| *i < flat).collect()).unwrap_or_default() };
        let mut called: HashMap<String, Vec<u32>> = HashMap::new();
        for (i, d) in (flat..).zip(&v[flat as usize..]).filter(|d| d.1.rec.flags & PROGRAM != 0) { called.entry(slug(&d.alias)).or_default().push(i); }
        for (n, r) in front.iter().enumerate() {
            let mut first = None;
            for (k, a) in r.from.iter().enumerate() { for i in find(&a[0]) { g.join(*first.get_or_insert(i), i); place.entry(i).or_insert((n, k)); listed.insert(i); } }
            // Everybody means the same program by these names, so what's called just like it on Flathub is it.
            if let (Some(f), Some([i])) = (first, called.get(&slug(&r.title)).map(Vec::as_slice)) { g.join(f, *i); }
        }
        for r in &rows {
            let all: Vec<u32> = r.packages.iter().flat_map(|p| find(&p[0])).chain(r.flat.iter().flat_map(|f| find(&format!("{FLAT}{f}")))).collect();
            for w in all.windows(2) { g.join(w[0], w[1]); }
            listed.extend(all);
        }
        for (i, d) in v[..flat as usize].iter().enumerate() {
            if !d.id.is_empty() && d.rec.flags & PROGRAM != 0 && let Some(f) = ids.get(&d.id.to_ascii_lowercase()) { g.join(i as u32, *f); }
        }
        let homes = |i: u32| -> Option<String> { site(&v[i as usize].url) };
        let packed = |n: &str| PACKED.iter().find_map(|e| n.strip_suffix(e)).map(str::to_owned);
        let repo = |i: u32| i < flat && sources[v[i as usize].rec.source as usize].kind == Kind::Repo;
        // What a repository has the window of in another package is the server, or for the terminal.
        let window = |n: &str| -> Option<&Vec<u32>> {
            let n = packed(n).unwrap_or_else(|| n.to_owned());
            if by.get(n.as_str()).is_some_and(|l| l.iter().any(|i| *i < flat && v[*i as usize].rec.flags & PROGRAM != 0)) { return None; }
            WINDOWS.iter().find_map(|e| by.get(format!("{n}{e}").as_str())).filter(|l| l.iter().any(|i| repo(*i)))
        };
        // The same name and the same site.
        for (k, f) in v[flat as usize..].iter().enumerate().filter(|f| f.1.rec.flags & PROGRAM != 0) {
            let full = slug(&f.alias);
            // Two programs may share one word, but hardly a longer name, unless somebody means to. So many people have to know the one from the AUR.
            let is_it = |n: &str, i: u32| {
                let d = &v[i as usize];
                d.rec.flags & PROGRAM != 0 && d.alias.eq_ignore_ascii_case(&f.alias) && d.rec.cat == f.rec.cat || full.contains('-') && n.starts_with(&full) && (repo(i) || d.rec.votes >= KNOWN) || homes(i).is_some_and(|h| sites[k].contains(&h) || owns(&h, &f.name))
            };
            for n in variants(&f.alias, &f.name) {
                let fits = |l: Option<&Vec<u32>>| l.into_iter().flatten().copied().filter(|i| *i < flat && is_it(&n, *i)).collect::<Vec<_>>();
                // Something else entirely may be called like that.
                let l = Some(fits(window(&n))).filter(|l| !l.is_empty()).unwrap_or_else(|| fits(by.get(n.as_str())));
                for i in l { g.join(i, flat + k as u32); }
            }
        }
        // What's built and what's only packed.
        for (i, d) in v[..flat as usize].iter().enumerate() {
            let Some(n) = packed(&d.name) else { continue };
            for o in by.get(n.as_str()).into_iter().flatten().filter(|o| **o < flat) { if homes(i as u32).is_some_and(|h| homes(*o) == Some(h)) { g.join(i as u32, *o); } }
        }
    }

    // Whose word is good that it's the program it says it is. Anybody can write any site into a package of the AUR.
    let is_aur = |d: &Draft| sources[d.rec.source as usize].kind == Kind::Aur;
    let first = |d: &Draft| !is_aur(d) || d.rec.mark == 0 && d.rec.votes >= KNOWN;
    let same = |i: u32, d: &Draft| !is_aur(d) || listed.contains(&i) || d.rec.mark == 0 || d.rec.mark == UNSEEN && d.rec.votes >= KNOWN;
    let mut groups: HashMap<u32, Vec<u32>> = HashMap::new();
    let intro: HashMap<&str, (&str, Option<&str>)> = front::intro().collect();
    for i in 0..v.len() as u32 { let r = g.of(i); if r != i || place.contains_key(&i) || i >= flat || intro.contains_key(v[i as usize].name.as_str()) { let l = groups.entry(r).or_insert_with(|| vec![r]); if r != i { l.push(i); } } }
    for (i, d) in v.iter_mut().enumerate() { d.rec.lead = i as u32; }
    let mut common = vec![];
    for l in groups.values_mut() {
        // What isn't safe comes last. The others are as our list has them, and what isn't in it only comes before Flathub if somebody has looked at it and many know it.
        l.sort_by_key(|i| { let d = &v[*i as usize]; let k = match sources[d.rec.source as usize].kind { Kind::Repo => 0, Kind::Aur if first(d) => 1, Kind::Flat | Kind::Image => 2, Kind::Aur => 3 }; (!matches!(d.rec.mark, 0 | UNSEEN), place.get(i).map_or(usize::MAX, |p| p.1), k, d.rec.mark == UNSEEN, if k % 2 == 1 { u32::MAX - d.rec.votes } else { 0 }, *i) });
        let row = l.iter().find_map(|i| place.get(i)).map(|p| p.0);
        if let Some(n) = row { common.push((n, l[0])); }
        // What one of them knows is true of all. What comes first counts more, and what we say ourselves most.
        let get = |f: fn(&Draft) -> bool| l.iter().map(|i| &v[*i as usize]).find(|d| f(d)).cloned().unwrap_or_default();
        let (known, icon, cat) = (get(|d| d.rec.flags & PROGRAM != 0), get(|d| !d.icon.is_empty()).icon, get(|d| d.rec.cat > 0).rec.cat);
        let told = l.iter().find_map(|i| intro.get(v[*i as usize].name.as_str()));
        // In their own words, if they have any for this user, and otherwise in ours.
        let about = Some(get(|d| !d.about.is_empty()).about).filter(|a| !a.is_empty()).or_else(|| told.map(|t| t.0.to_owned())).unwrap_or_default();
        for (n, i) in l.iter().enumerate() {
            let d = &mut v[*i as usize];
            (d.rec.lead, d.rec.next) = (l[0], l.get(n + 1).copied().unwrap_or(NONE));
            // It's offered, but by its own name and without the other's face.
            if !same(*i, d) { continue; }
            d.rec.flags |= known.rec.flags & PROGRAM;
            if d.icon.is_empty() { d.icon = icon.clone(); }
            if d.rec.cat == 0 { d.rec.cat = cat; }
            if d.title.is_empty() { (d.title, d.alias) = (known.title.clone(), known.alias.clone()); }
            if d.about.is_empty() { d.about = about.clone(); }
            // The whole name still finds it, and so does its translation.
            if let Some(short) = told.and_then(|t| t.1) { let long = std::mem::replace(&mut d.title, short.into()); if d.alias.is_empty() { d.alias = long; } else if d.alias != long { d.alias = format!("{} {long}", d.alias); } }
            if let Some(r) = row.map(|n| &front[n]) {
                if d.alias.is_empty() { d.alias = known.alias.clone(); }
                if let Some(zh) = &r.zh { d.alias = format!("{} {zh}", d.alias).trim_start().to_owned(); }
                d.title = r.title.clone(); d.about = r.about.clone(); d.rec.cat = r.cat; d.rec.flags |= PROGRAM | COMMON;
            }
        }
    }
    for d in v.iter_mut() { if d.title.is_empty() { d.title = d.name.clone(); } if d.about.is_empty() { d.about = std::mem::take(&mut d.own); } }

    common.sort_unstable();
    // The list says what packages are called, and cards what programs are.
    let by_name = |of: Vec<u32>, name: &dyn Fn(&Draft) -> &str| {
        let keys = keys(of.iter().map(|i| name(&v[*i as usize])));
        let mut n: Vec<u32> = (0..of.len() as u32).collect();
        n.sort_by(|a, b| keys.of(*a).cmp(keys.of(*b)));
        n.into_iter().map(|n| of[n as usize]).collect::<Vec<u32>>()
    };
    let all = by_name((0..v.len() as u32).collect(), &|d| if sources[d.rec.source as usize].kind == Kind::Flat { &d.title } else { &d.name });
    let programs = (0..v.len() as u32).filter(|i| { let r = &v[*i as usize].rec; r.lead == *i && r.flags & PROGRAM != 0 }).collect();
    let mut o = Orders { named: by_name(programs, &|d| &d.title), ..Default::default() };
    o.cards = common.iter().map(|c| c.1).chain(o.named.iter().copied().filter(|i| v[*i as usize].rec.flags & COMMON == 0)).collect();
    // Programs first, then the repositories, then what most people use.
    let (mut order, mut seen) = (Vec::with_capacity(v.len()), vec![false; v.len()]);
    for c in &o.cards { let mut i = *c; while i != NONE && !std::mem::replace(&mut seen[i as usize], true) { order.push(i); i = v[i as usize].rec.next; } }
    let mut rest: Vec<u32> = (0..v.len() as u32).filter(|i| !seen[*i as usize]).collect();
    rest.sort_by_key(|i| { let r = &v[*i as usize].rec; (sources[r.source as usize].kind != Kind::Repo, u32::MAX - r.votes, *i) });
    for (n, i) in order.into_iter().chain(rest).enumerate() { v[i as usize].rec.rank = n as u32; }
    o.han = (0..v.len() as u32).filter(|i| { let d = &v[*i as usize]; [&d.title, &d.about].iter().any(|s| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))) }).collect();
    o.all = all;
    o
}

/// What texts are sorted by, as the user's language does it.
struct Keys { all: Vec<u8>, ends: Vec<usize> }
impl Keys { fn of(&self, i: u32) -> &[u8] { let i = i as usize; &self.all[if i == 0 { 0 } else { self.ends[i - 1] }..self.ends[i]] } }
fn keys<'a>(v: impl Iterator<Item = &'a str>) -> Keys {
    collate();
    let (mut k, mut buf) = (Keys { all: vec![], ends: vec![] }, vec![0u8; 512]);
    for s in v {
        k.all.extend(key(s, &mut buf));
        k.ends.push(k.all.len());
    }
    k
}
/// Has the C library sort as the user's language does.
pub fn collate() { static ONCE: std::sync::Once = std::sync::Once::new(); ONCE.call_once(|| unsafe { libc::setlocale(libc::LC_COLLATE, c"".as_ptr()); }); }
/// What a text is sorted by, once `collate` was called.
pub fn key<'a>(s: &str, buf: &'a mut Vec<u8>) -> &'a [u8] {
    // Whether it's in capitals matters least, and where the language has no order of its own it would come first.
    let Ok(c) = CString::new(s.to_lowercase()) else { return &[] };
    loop {
        // SAFETY: the buffer is as long as it says, and the text ends with a zero.
        let n = unsafe { strxfrm(buf.as_mut_ptr().cast(), c.as_ptr(), buf.len()) };
        if n < buf.len() { return &buf[..n]; }
        buf.resize(n + 1, 0);
    }
}
unsafe extern "C" { fn strxfrm(to: *mut libc::c_char, from: *const libc::c_char, n: usize) -> usize; }

/// The helper's side: writes all of it to what it's given as its output.
pub fn serve(aur: &str) {
    qingqi::pictures::confine();
    qingqi::shut::shut_in(qingqi::shut::Needs::Reader);
    let f = From::here(Aur::of(aur));
    // Whatever changes while it's read makes it too old, and not the other way round.
    let stamp = f.stamp();
    let (sources, v, o) = all(&f);
    let (mut out, b) = (std::io::stdout().lock(), shelf::write(stamp, &sources, &v, &o));
    if b.len() as u64 > UNPACKED || out.write_all(&b).and_then(|()| out.flush()).is_err() { std::process::exit(1); }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DB: &str = "%FILENAME%\nvlc-3-1-x86_64.pkg.tar.zst\n\n%NAME%\nvlc\n\n%BASE%\nvlc\n\n%VERSION%\n3-1\n\n%DESC%\nPlays\tmedia\n\n%CSIZE%\n1025\n\n%ISIZE%\n2048\n\n%URL%\nhttps://www.videolan.org/vlc/\n\n%LICENSE%\nGPL\nLGPL\n\n%DEPENDS%\nglibc>=2\nqt5-base\n\n%FILENAME%\na\n\n%NAME%\nabc\n\n%BASE%\nbig\n\n%DEPENDS%\n";
    #[test]
    fn a_database_is_read() {
        let many: String = (0..20).map(|n| format!("d{n}=1\n")).collect();
        let v = packages(&format!("{DB}{many}\n%NAME%\n"), 2);
        assert_eq!((v.len(), v[0].name.as_str(), v[0].base.as_str(), v[1].base.as_str()), (2, "abc", "big", ""));
        assert_eq!((v[1].own.as_str(), v[1].rec.load, v[1].rec.size, v[1].licence.as_str(), v[1].needs.as_str(), v[1].rec.source), ("Plays media", 2, 2, "GPL LGPL", "glibc qt5-base", 2));
        assert!(v[0].needs.ends_with("d13 …") && packages("rubbish\n%NAME%\nx\n", 0).is_empty());
    }
    fn aur(from: impl Read, source: u8, unseen: bool) -> Vec<Draft> { let mut v = vec![]; super::aur(from, &mut v, source, unseen); v }
    /// Several read them at once, and that can't be seen afterwards.
    #[test]
    fn a_long_list_stays_in_order() {
        let n = |i: usize| format!("p{i}{}", "x".repeat(i * 7 % 200));
        let long: String = (0..20_000).map(|i| format!("{{\"Name\":\"{}\"}},\n", n(i))).collect();
        assert!(long.len() > 4 * (512 << 10));
        assert!(names(long.as_bytes()).into_iter().eq((0..20_000).map(n)));
    }
    /// The lists come one after another, so they may be from different days. Nothing looks safer than any of them says.
    #[test]
    fn lists_of_different_days_never_make_it_safer() {
        let d = tempfile::tempdir().unwrap();
        let f = From { sync: d.path().into(), catalogues: vec![], flathub: vec![], cache: d.path().into(), aur: Aur::Vaur };
        let put = |n: &str, s: &str| if n.ends_with(".gz") { let p = d.path().join(n.trim_end_matches(".gz")); std::fs::write(&p, s).unwrap(); assert!(Command::new("gzip").arg("-f").arg(p).status().unwrap().success()); } else { std::fs::write(d.path().join(n), s).unwrap() };
        let marks = || aur_all(&f, 0).into_iter().map(|d| (d.name, d.rec.mark)).collect::<Vec<_>>();
        let is = |v: &[(&str, u8)]| v.iter().map(|(n, m)| (n.to_string(), *m)).collect::<Vec<_>>();
        assert_eq!(marks(), []);
        // VAUR can't be had: the AUR's own, and nobody has looked at any of it.
        let before = f.stamp();
        put("aur.json.gz", r#"[{"Name":"a"},{"Name":"b"},{"Name":"c"},{"Name":"d"}]"#);
        assert_eq!((marks(), f.stamp() != before), (is(&[("a", UNSEEN), ("b", UNSEEN), ("c", UNSEEN), ("d", UNSEEN)]), true));
        // Its first list is there. Of the others nothing is known, so they aren't shown.
        put("vaur.json.gz", r#"[{"Name":"a"},{"Name":"b"}]"#);
        assert_eq!(marks(), is(&[("a", 0), ("b", 0)]));
        // By now `b` isn't safe any more.
        put("vaur-unsafe.json", r#"{"rows":[{"Name":"b","Status":"unsafe","Score":7},{"Name":"c","Status":"unsafe","Score":3}]}"#);
        assert_eq!(marks(), is(&[("a", 0), ("b", 7), ("c", 3)]));
        // These are from before somebody has looked at them.
        put("vaur-others.json", r#"{"results":[{"Name":"a"},{"Name":"c"},{"Name":"d"}]}"#);
        assert_eq!(marks(), is(&[("a", 0), ("b", 7), ("c", 3), ("d", UNSEEN)]));
    }
    #[test]
    fn the_aur_is_read_however_it_comes() {
        // Bit by bit, as from a pipe.
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { let n = self.0.len().min(7).min(b.len()); b[..n].copy_from_slice(&self.0[..n]); self.0 = &self.0[n..]; Ok(n) } }
        let plain = r#"[{"Name":"a","PackageBase":"b","Version":"1","Description":"with } and \" {","NumVotes":31,"Popularity":1.5,"Maintainer":"x","OutOfDate":null},{"Name":"c","NumVotes":0,"Maintainer":null,"OutOfDate":5},{"no":1},7,{"Name":"cut"#;
        let v = aur(Slow(plain.as_bytes()), 5, false);
        assert_eq!((v.len(), v[0].base.as_str(), v[0].own.as_str(), v[0].rec.votes, v[0].rec.popular, v[0].rec.flags, v[0].rec.mark), (2, "b", "with } and \" {", 31, 1.5, 0, 0));
        assert_eq!((v[1].rec.flags, v[1].rec.source), (OLD | ALONE, 5));
        let some = "{\"pages\":2,\"rows\":[{\"Name\":\"bad\",\"Status\":\"unsafe\",\"Score\":8,\"Findings\":[\"Deletes\\nfiles.\",7,\"More.\"]},{\"Name\":\"worse\",\"Status\":\"unsafe\"}]}\n{\"rows\":[{\"Name\":\"new\"}]}";
        assert_eq!(aur(some.as_bytes(), 0, true).iter().map(|d| d.rec.mark).collect::<Vec<_>>(), [8, 1, UNSEEN]);
        assert_eq!(aur(some.as_bytes(), 0, true)[0].why, "Deletes files. More.");
        assert!(aur(&b""[..], 0, true).is_empty() && aur(&b"<html>{oops}"[..], 0, true).is_empty());
    }
    #[test]
    fn what_appstream_says_is_read() {
        let x = r#"<components origin="archlinux-arch-extra"><component type="desktop-application"><id>org.x.App.desktop</id><pkgname>app</pkgname><name>App</name><name xml:lang="zh-Hans-CN">应用</name><name xml:lang="de">Anwendung</name>
            <summary>An app</summary><summary xml:lang="zh">一个应用</summary><description><p>name</p></description><categories><category>Qt</category><category>Game</category></categories><icon type="cached">a.png</icon><icon type="remote">http://x</icon>
            <url type="homepage">https://x.org/app</url><url type="bugtracker">https://github.com/x/app/issues</url><releases><release version="2.0"><description><p>x</p></description></release><release version="1.0"/></releases></component>
            <component type="addon"><id>no.package</id></component><component type="font"><id>f</id><bundle type="flatpak">app/org.f.F/x86_64/stable</bundle><name>F</name></component><component><id>cut"#;
        let v = catalogue(x.as_bytes(), Path::new("/s"), &["zh_CN".into(), "zh_Hans_CN".into(), "zh".into()]);
        assert_eq!((v.len(), v[1].whose.as_str(), v[1].read, v[1].is_program()), (2, "org.f.F", false, false));
        let a = &v[0];
        assert_eq!((a.name.as_str(), a.plain.as_str(), a.about.as_str(), a.read, a.cat, a.version.as_str()), ("应用", "App", "一个应用", true, 7, "2.0"));
        // Without a language it's in English, and nothing is missing.
        let e = catalogue(x.as_bytes(), Path::new("/s"), &[]);
        assert_eq!([(&*e[0].name, &*e[0].about, e[0].read), (&*e[1].name, &*e[1].about, e[1].read)], [("App", "An app", true), ("F", "", false)]);
        assert_eq!((a.icon.as_str(), a.page.as_str(), a.sites.clone(), a.is_program()), ("/s/icons/archlinux-arch-extra/*/a.png", "https://x.org/app", vec!["x.org".to_owned(), "github.com/x/app".to_owned()], true));
    }
    #[test]
    fn sites_tell_programs_apart() {
        let s = |u: &str| site(u).unwrap_or_default();
        assert_eq!((s("https://www.mozilla.org/firefox/"), s("https://github.com/A/B.git"), s("https://github.com/A"), s("https://x.github.io/y"), s("http://a.b.co.uk/"), s("nothing")), ("mozilla.org".into(), "github.com/a/b".into(), String::new(), "x.github.io".into(), "b.co.uk".into(), String::new()));
        let o = |u: &str, id: &str| owns(&s(u), id);
        assert!(o("https://github.com/mifi/lossless-cut", "no.mifi.losslesscut") && o("https://www.stremio.com/", "com.stremio.Stremio") && o("https://sharkwouter.github.io/minigalaxy", "io.github.sharkwouter.Minigalaxy") && o("https://github.com/86Box/86Box", "net._86box._86Box"));
        assert!(!o("https://www.passwordstore.org/", "me.proton.Pass") && !o("https://github.com/kushview/element", "im.riot.Riot") && !o("https://notionwm.net", "com.notion.app.desktop.notion"));
    }
    #[test]
    fn what_belongs_together_is_found() {
        let from = [(Kind::Repo, "extra"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        let d = |source: u8, name: &str, title: &str, url: &str, votes: u32| Draft { name: name.into(), title: title.into(), alias: title.into(), url: url.into(), rec: Rec { source, votes, next: NONE, flags: if title.is_empty() { 0 } else { PROGRAM }, ..Default::default() }, ..Default::default() };
        let mut v = vec![d(0, "firefox", "", "https://www.firefox.com", 0), d(0, "pass", "", "https://www.passwordstore.org", 0), d(0, "zathura", "Zathura", "https://pwmt.org", 0),
            d(1, "firefox-bin", "", "https://www.firefox.com/new", 9), d(1, "foo-bar", "", "https://a.org", 3), d(1, "lm-studio", "", "https://b.org", 99), d(1, "pass-bin", "", "https://evil.example", 99),
            d(2, "ai.lm.Studio", "LM Studio", "", 0), d(2, "me.example.Pass", "Pass", "", 0), d(2, "org.foo.Bar", "Foo Bar", "", 0), d(2, "org.mozilla.firefox", "Firefox", "", 0)];
        v[5].rec.mark = 7;
        let sites = [vec![], vec!["example.me".into()], vec![], vec!["firefox.com".into()]];
        let o = arrange(&from, &mut v, 7, &sites);
        let with = |n: &str| { let mut i = v.iter().find(|d| d.name == n).unwrap().rec.lead; let mut l = vec![]; while i != NONE { l.push(v[i as usize].name.as_str()); i = v[i as usize].rec.next; } l };
        assert_eq!((with("org.mozilla.firefox"), with("pass"), with("me.example.Pass"), with("foo-bar")), (vec!["firefox", "org.mozilla.firefox", "firefox-bin"], vec!["pass"], vec!["me.example.Pass"], vec!["foo-bar"]));
        // What isn't safe comes last.
        assert_eq!(with("lm-studio"), ["ai.lm.Studio", "lm-studio"]);
        // The common ones first, and then all others by name. What's no program isn't there.
        let names: Vec<&str> = o.cards.iter().map(|i| v[*i as usize].title.as_str()).collect();
        assert_eq!(names, ["Firefox", "Foo Bar", "LM Studio", "Pass", "Zathura"]);
        assert_eq!((v[0].about.as_str(), v[0].rec.cat, v[0].rec.rank, v[10].title.as_str(), o.all.len(), o.han.len()), ("开源浏览器", 2, 0, "Firefox", 11, 3));
    }
    /// By name: all sources of the program, as a card offers them.
    fn sources<'a>(v: &'a [Draft], n: &str) -> Vec<&'a str> { let mut i = v.iter().find(|d| d.name == n).unwrap().rec.lead; let mut l = vec![]; while i != NONE { l.push(v[i as usize].name.as_str()); i = v[i as usize].rec.next; } l }
    /// What it's called in another language can still be searched for.
    #[test]
    fn it_has_the_name_everybody_uses() {
        let from = [(Kind::Repo, "extra"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        let d = |name: &str, title: &str, alias: &str, source: u8| Draft { name: name.into(), title: title.into(), alias: alias.into(), rec: Rec { source, next: NONE, flags: PROGRAM, ..Default::default() }, ..Default::default() };
        let mut v = vec![d("gimp", "GNU 图像处理程序", "GNU Image Manipulation Program", 0), d("konsole", "Konsole 命令行终端", "Konsole", 0), d("org.onlyoffice.desktopeditors", "ONLYOFFICE Desktop Editors", "ONLYOFFICE Desktop Editors", 1)];
        arrange(&from, &mut v, 2, &[vec![]]);
        assert_eq!(v.iter().map(|d| (d.title.as_str(), d.alias.as_str())).collect::<Vec<_>>(), [("GIMP", "GNU Image Manipulation Program GNU 图像处理程序"), ("Konsole", "Konsole Konsole 命令行终端"), ("ONLYOFFICE", "ONLYOFFICE Desktop Editors")]);
    }
    /// nextcloud is the server, whether or not anything says which one is the program.
    #[test]
    fn a_server_isnt_its_program() {
        let from = [(Kind::Repo, "extra"), (Kind::Repo, "other"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        let d = |source: u8, name: &str, id: &str| Draft { name: name.into(), id: id.into(), title: if id.is_empty() { String::new() } else { "Nextcloud".into() }, alias: if id.is_empty() { String::new() } else { "Nextcloud".into() }, url: "https://nextcloud.com".into(), rec: Rec { source, next: NONE, flags: if id.is_empty() { 0 } else { PROGRAM }, ..Default::default() }, ..Default::default() };
        let id = "com.nextcloud.desktopclient.nextcloud";
        let with = |v: Vec<Draft>| { let mut v = v; let n = v.len() as u32 - 1; arrange(&from, &mut v, n, &[vec!["nextcloud.com".into()]]); sources(&v, id).join(" ") };
        assert_eq!(with(vec![d(0, "nextcloud", ""), d(0, "nextcloud-client", id), d(1, "nextcloud", ""), d(1, "nextcloud-client", ""), d(2, "nextcloud-client", ""), d(3, id, id)]), format!("nextcloud-client nextcloud-client {id} nextcloud-client"));
        assert_eq!(with(vec![d(0, "nextcloud", ""), d(0, "nextcloud-client", ""), d(2, "nextcloud-bin", ""), d(3, id, id)]), format!("nextcloud-client {id}"));
        assert_eq!(with(vec![d(0, "nextcloud", ""), d(3, id, id)]), format!("nextcloud {id}"));
        // It's the program itself, with something else beside it.
        assert_eq!(with(vec![d(0, "nextcloud", "x"), d(0, "nextcloud-gui", ""), d(3, id, id)]), format!("nextcloud {id}"));
    }
    #[test]
    fn nobody_pushes_in_before_flathub() {
        let from = [(Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        // As many votes and how it was judged, beside a program from Flathub whose site it says is its own.
        let with = |name: &str, votes: u32, mark: u8, flat: (&str, &str)| {
            let mut v = vec![Draft { name: name.into(), url: "https://damask.app/x".into(), own: "words".into(), rec: Rec { source: 0, votes, mark, next: NONE, ..Default::default() }, ..Default::default() },
                Draft { name: flat.0.into(), title: flat.1.into(), alias: flat.1.into(), icon: "/icon".into(), about: "Wallpapers".into(), rec: Rec { source: 1, cat: 8, next: NONE, flags: PROGRAM, ..Default::default() }, ..Default::default() }];
            arrange(&from, &mut v, 1, &[vec!["damask.app".into()]]);
            v
        };
        let damask = ("app.drey.Damask", "Damask");
        let first = |votes, mark| { let v = with("damask-bin", votes, mark, damask); sources(&v, "damask-bin")[0] == "damask-bin" };
        // Unknown, not reviewed however many votes there are, and unsafe: Flathub's own comes first.
        assert_eq!([first(0, 0), first(KNOWN - 1, 0), first(0, UNSEEN), first(9999, UNSEEN), first(9999, 5), first(KNOWN, 0)], [false, false, false, false, false, true]);
        assert_eq!(sources(&with("damask-bin", 0, UNSEEN, damask), "damask-bin"), ["app.drey.Damask", "damask-bin"]);
        // One that nobody knows or has looked at only says it's the same. It goes by its own name, and has no icon but its own.
        let face = |votes, mark| { let v = with("damask-bin", votes, mark, damask); (v[0].title.clone(), v[0].icon.clone(), v[0].about.clone(), v[0].rec.flags & PROGRAM) };
        for (votes, mark) in [(0, UNSEEN), (KNOWN - 1, UNSEEN), (9999, 5)] { assert_eq!(face(votes, mark), ("damask-bin".into(), String::new(), "words".into(), 0)); }
        for (votes, mark) in [(0, 0), (KNOWN, UNSEEN)] { assert_eq!(face(votes, mark), ("Damask".into(), "/icon".into(), "Wallpapers".into(), PROGRAM)); }
        // Those everybody means are in our own list, and that says what comes first, with the official AUR too. Unless it's unsafe.
        let own = |mark| { let v = with("google-chrome", 0, mark, ("com.google.Chrome", "Google Chrome")); (sources(&v, "google-chrome")[0].to_owned(), v[0].title.clone()) };
        assert_eq!(own(UNSEEN), ("google-chrome".into(), "Google Chrome".into()));
        assert_eq!(own(6).0, "com.google.Chrome");
    }
    #[test]
    fn only_what_can_be_a_name_is_one() {
        let j = |n: &str, b: &str| format!(r#"{{"Name":"{n}","PackageBase":"{b}","Version":"1"}}"#);
        let bad = ["-Rdd", "../../x", "a b", "a/b", ".", "..", "a;b", "--root=/x", "ä", "a\\nb"];
        let all = bad.iter().flat_map(|b| [j(b, "x"), j("x", b)]).chain([j("good", "good-base"), j("c++@1.0_x", "")]).collect::<Vec<_>>().join(",");
        assert_eq!(aur(format!("[{all}]").as_bytes(), 0, false).iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["good", "c++@1.0_x"]);
        let db: String = bad.iter().flat_map(|b| [(*b, "x"), ("x", *b)]).chain([("good", "good")]).map(|(n, b)| format!("%FILENAME%\nf\n\n%NAME%\n{n}\n\n%BASE%\n{b}\n\n")).collect();
        assert_eq!(packages(&db.replace("\\n", "\t"), 0).iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["good"]);
        let app = |id: &str| format!("<component type='desktop-application'><id>x</id><name>X</name><bundle type='flatpak'>app/{id}/x86_64/stable</bundle></component>");
        let x = format!("<components>{}</components>", ["-y", "a", "..", "a..b", "org.a.b;c", "org.good.App"].map(app).concat());
        assert_eq!(flathub(catalogue(x.as_bytes(), Path::new("/"), &[]), 0).iter().map(|f| f.0.name.as_str()).collect::<Vec<_>>(), ["org.good.App"]);
    }
    #[test]
    fn texts_from_elsewhere_are_short_and_plain() {
        let long = "word ".repeat(100_000);
        let j = format!(r#"[{{"Name":"a","Version":"1","Status":"unsafe","Score":3,"Description":"safe\u202Eexe.txt\u200b {long}","Findings":["one\n\u2066two","{long}","{long}","{long}","{long}","{long}","{long}","{long}","{long}","{long}","{long}"]}}]"#);
        let v = aur(j.as_bytes(), 0, false);
        assert!(v[0].own.starts_with("safeexe.txt word word") && v[0].own.chars().count() <= 512 && v[0].why.starts_with("one two word") && v[0].why.chars().count() <= 4096, "{} {}", v[0].own.len(), v[0].why.len());
        let many = "GPL\n".repeat(100_000);
        let v = packages(&format!("%FILENAME%\nf\n\n%NAME%\na\n\n%DESC%\nx\u{202e}y\n\n%LICENSE%\n{many}\n%DEPENDS%\na\tb\u{202e}>=1\n"), 0);
        assert!(v[0].own == "xy" && v[0].licence.len() <= 512 && v[0].needs == "a b", "{:?} {} {:?}", v[0].own, v[0].licence.len(), v[0].needs);
    }
    #[test]
    fn categories_fit() {
        let c = |v: &[&str]| category(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!((c(&["Network", "WebBrowser"]), c(&["Network", "InstantMessaging"]), c(&["AudioVideo", "AudioVideoEditing"]), c(&["AudioVideo", "Player"]), c(&["Network"]), c(&["Education"]), c(&[])), (2, 1, 5, 4, 8, 0, 0));
    }
}
