//! Programs from Flathub, with the flatpak that's installed. Where there's none, or Flathub isn't set up in it, nothing of this ever shows.

use qingqi::lang::tr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::find::{self, Answer, Offer};
use crate::install::{Doing, News, Stop, Why};
use crate::pacman::{self, Trouble};
use crate::web::{self, Json};
use crate::{aur, formats, makers, spare, table};
use crate::formats::bare;

const ARCH: &str = std::env::consts::ARCH;
/// Flathub's own.
const ADDRESS: [&str; 2] = ["https://dl.flathub.org/repo", "https://flathub.org/repo"];
/// Its key, by its fingerprint.
const KEY: &str = "6e5c05d979c76daf93c081354184dd4d907a7cae";
/// What it calls all that's meant for everybody. This is signed with everything it gives out, wherever that's kept, and what's only for trying has another name.
const STABLE: &str = "org.flathub.Stable";
/// How long asking may take.
const LONG: Duration = Duration::from_secs(40);
/// So much of a part comes along if it's mostly there already: one of its many languages, or only what's different from its twin.
const LITTLE: u64 = 50;

/// A program's name there: at least three parts, and never something that could be an option or a path.
pub fn is_id(s: &str) -> bool {
    let part = |p: &str, last: bool| !p.is_empty() && !p.starts_with(|c: char| c.is_ascii_digit() || c == '-') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || last && b == b'-');
    let v: Vec<&str> = s.split('.').collect();
    s.len() <= 255 && v.len() >= 3 && v.iter().enumerate().all(|(i, p)| part(p, i + 1 == v.len()))
}
/// A remote's name, or a branch.
fn is_word(s: &str) -> bool { (1..=128).contains(&s.len()) && !s.starts_with(['-', '.']) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) }

/// What a .flatpakref names.
#[derive(Clone, PartialEq, Debug)]
pub struct Ref { pub id: String, branch: String }
/// None if it's no such file, and within it none if it isn't one of Flathub's.
pub fn read(f: &File) -> Option<Option<Ref>> {
    let mut b = vec![0; 1 << 16];
    let n = f.read_at(&mut b, 0).ok()?;
    let s = str::from_utf8(&b[..n]).ok()?.trim_start_matches('\u{feff}').trim_start();
    s.starts_with("[Flatpak Ref]").then(|| if n == b.len() { None } else { named(s) })
}
/// The link behind the button on Flathub's pages. Any page can open one, so only a program's name is taken from it. None if it's no such link, and within it none if it isn't one of Flathub's.
pub fn link(s: &str) -> Option<Option<Ref>> {
    let scheme = s.split_once(':')?.0.to_ascii_lowercase();
    if !scheme.starts_with("flatpak+") || scheme.contains('/') { return None; }
    let id = ADDRESS.iter().find_map(|a| s.strip_prefix("flatpak+")?.strip_prefix(a)?.strip_prefix("/appstream/")?.strip_suffix(".flatpakref")).filter(|i| is_id(i));
    Some(id.map(|i| Ref { id: i.into(), branch: "stable".into() }))
}
fn named(s: &str) -> Option<Ref> {
    let of = |k: &str| s.lines().skip(1).take_while(|l| !l.starts_with('[')).filter_map(|l| l.split_once('=')).find(|l| bare(l.0) == k).map(|l| bare(l.1));
    let r = Ref { id: of("Name")?.into(), branch: of("Branch").unwrap_or("stable").into() };
    (ADDRESS.contains(&of("Url")?.trim_end_matches('/')) && of("IsRuntime") != Some("true") && is_id(&r.id) && is_word(&r.branch) && is_key(&plain(of("GPGKey")?)?)).then_some(r)
}
/// Base64 undone.
fn plain(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut n, mut have) = (vec![], 0u32, 0);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=') {
        n = n << 6 | u32::from(match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None });
        have += 6;
        if have >= 8 { have -= 8; out.push((n >> have) as u8); n &= (1 << have) - 1; }
    }
    Some(out)
}
/// Whether that's Flathub's key and no other. What else is said about it in there may change, such as how long it's good for.
fn is_key(mut b: &[u8]) -> bool {
    let mut own = false;
    while let [tag, rest @ ..] = b {
        // What it is and how long, in the old way or in the new one.
        let (kind, long, from) = match (tag >> 6, tag & 3, rest) {
            (2, 0, [n, ..]) => (tag >> 2 & 15, usize::from(*n), 1),
            (2, 1, [m, n, ..]) => (tag >> 2 & 15, usize::from(u16::from_be_bytes([*m, *n])), 2),
            (2, 2, [k, l, m, n, ..]) | (3, _, [255, k, l, m, n, ..]) => (if tag >> 6 == 2 { tag >> 2 & 15 } else { tag & 63 }, u32::from_be_bytes([*k, *l, *m, *n]) as usize, if tag >> 6 == 2 { 4 } else { 5 }),
            (3, _, [n @ ..192, ..]) => (tag & 63, usize::from(*n), 1),
            (3, _, [m @ 192..224, n, ..]) => (tag & 63, (usize::from(*m) - 192) * 256 + usize::from(*n) + 192, 2),
            _ => return false,
        };
        let Some(body) = rest.get(from..).and_then(|r| r.get(..long)) else { return false };
        match kind {
            // Its fingerprint is the sum of just this.
            6 => { if body.first() != Some(&4) || body.len() > 0xffff || aur::sum_by("/usr/bin/sha1sum", &[&[0x99], &(body.len() as u16).to_be_bytes()[..], body].concat()).as_deref() != Some(KEY) { return false; } own = true; }
            // Whose it is, what else belongs to it, and what's signed of that.
            2 | 12 | 13 | 14 | 17 if own => {}
            _ => return false,
        }
        b = &rest[from + long..];
    }
    own
}

/// It's read in English here. The user's language stays in everything else, as that's what comes along with a program.
fn speak(c: &mut Command) -> &mut Command {
    let own = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()));
    if let Some(l) = own { c.env("LANG", l); }
    c.env_remove("LC_ALL").env_remove("LANGUAGE").env("LC_MESSAGES", "C.UTF-8").env("LC_NUMERIC", "C.UTF-8").stdin(Stdio::null())
}
pub struct Said { out: String, err: String, fine: bool }
/// It ends with the window.
fn ask(a: &[&str]) -> Said { let mut c = Command::new(program("flatpak")); c.args(a); hear(c, LONG) }
fn hear(c: Command, long: Duration) -> Said { listen(c, long, |_| {}) }
/// The same of any program, which may take so long. Each line is told once it's there.
pub fn listen(mut c: Command, long: Duration, mut tell: impl FnMut(&str) + Send + 'static) -> Said {
    qingqi::process::die_with_us(speak(c.stdout(Stdio::piped()).stderr(Stdio::piped())));
    let Ok(mut c) = c.spawn() else { return Said { out: String::new(), err: String::new(), fine: false } };
    let (to, from) = mpsc::channel();
    let (o, e, done) = (c.stdout.take(), c.stderr.take(), to.clone());
    let out = std::thread::spawn(move || {
        let (mut b, mut from) = (vec![], o.map(std::io::BufReader::new));
        while let Some(r) = &mut from {
            let n = b.len();
            if std::io::BufRead::read_until(r, b'\n', &mut b).unwrap_or(0) == 0 { break; }
            if b.ends_with(b"\n") { tell(&String::from_utf8_lossy(&b[n..b.len() - 1])); }
        }
        done.send(()).ok();
        String::from_utf8_lossy(&b).into_owned()
    });
    let err = std::thread::spawn(move || { let mut b = vec![]; if let Some(mut r) = e { r.read_to_end(&mut b).ok(); } to.send(()).ok(); String::from_utf8_lossy(&b).into_owned() });
    // It has said everything once it's over.
    let end = Instant::now() + long;
    if !(0..2).all(|_| from.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok()) { c.kill().ok(); }
    let fine = c.wait().is_ok_and(|s| s.success());
    Said { out: out.join().unwrap_or_default(), err: err.join().unwrap_or_default(), fine }
}
#[cfg(test)]
thread_local! { /** For a test: a folder with another flatpak in it, and all that one has. */ static STAND: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) }; }
fn stand() -> Option<PathBuf> { #[cfg(test)] return STAND.with_borrow(Clone::clone); #[cfg(not(test))] None }
fn program(n: &str) -> PathBuf { stand().unwrap_or("/usr/bin".into()).join(n) }
/// This program once more, for what only flatpak's library can do. Not by its path: an update may have put another version there.
pub fn us() -> Command { Command::new(stand().map_or("/proc/self/exe".into(), |d| d.join("simi"))) }
/// Whether there's a flatpak at all.
pub fn is_there() -> bool { program("flatpak").exists() }

/// Flathub as it's set up here.
#[derive(Clone, PartialEq, Debug)]
struct Remote { name: String, /** For this user only. */ user: bool, /** Whose copy of it that is. */ at: Option<String> }
impl Remote { fn shown(&self) -> String { self.at.as_ref().map_or("Flathub".into(), |h| format!("Flathub • {h}")) } }
pub fn side(user: bool) -> &'static str { if user { "--user" } else { "--system" } }
fn flathub() -> Vec<Remote> { if is_there() { remotes(&ask(&["remotes", "--columns=name,options"]).out, &places().map(|p| p.1)) } else { vec![] } }
/// By its key, as anybody can take the name. Its own address first, then for all users first, as flatpak has it.
fn remotes(s: &str, places: &[PathBuf; 2]) -> Vec<Remote> {
    let mut v: Vec<Remote> = s.lines().filter_map(|l| {
        let (name, how) = l.split_once('\t').map(|(n, h)| (bare(n), h))?;
        let has = |o: &str| how.split(',').any(|h| bare(h) == o);
        if !is_word(name) || has("disabled") || !has("user") && !has("system") { return None; }
        let user = has("user");
        let d = places[usize::from(user)].join("repo");
        let set = fs::read_to_string(d.join("config")).ok()?;
        let of = |k: &str| setting(&set, name, k);
        // All of what it says has to be signed, and with that key only.
        if of("gpg-verify") != Some("true") || of("gpg-verify-summary") != Some("true") || of("gpgkeypath").is_some() || !fs::read(d.join(format!("{name}.trustedkeys.gpg"))).is_ok_and(|k| is_key(&k)) { return None; }
        let url = of("url")?.trim_end_matches('/');
        Some(Remote { name: name.into(), user, at: if ADDRESS.contains(&url) { None } else { Some(makers::address(url)?.1) } })
    }).collect();
    v.sort_by_key(|r| (r.at.is_some(), r.user));
    v
}
/// What's set for a remote. The last one counts.
fn setting<'a>(s: &'a str, name: &str, key: &str) -> Option<&'a str> {
    let (mut on, mut v) = (false, None);
    for l in s.lines().map(bare) { if l.starts_with('[') { on = l == format!("[remote \"{name}\"]"); } else if on && let Some((k, x)) = l.split_once('=') && bare(k) == key { v = Some(bare(x)); } }
    v
}

/// Where flatpak keeps programs, and whether they're only this user's.
fn places() -> [(bool, PathBuf); 2] {
    if let Some(d) = stand() { return [(false, d.join("system")), (true, d.join("user"))]; }
    let of = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    [(false, of("FLATPAK_SYSTEM_DIR").unwrap_or_else(|| "/var/lib/flatpak".into())), (true, of("FLATPAK_USER_DIR").unwrap_or_else(|| of("XDG_DATA_HOME").unwrap_or_else(|| qingqi::home().join(".local/share")).join("flatpak")))]
}
fn place(id: &str) -> Option<(bool, PathBuf)> { places().into_iter().find(|p| is_id(id) && p.1.join("app").join(id).join("current/active").exists()) }
/// The version, if it's installed.
pub fn have(id: &str) -> Option<String> {
    let (user, _) = place(id).filter(|_| is_there())?;
    Some(value(&ask(&["info", side(user), id]).out, "Version").map(formats::clean).unwrap_or_default())
}
fn value<'a>(s: &'a str, k: &str) -> Option<&'a str> { s.lines().filter_map(|l| l.split_once(':')).find(|l| bare(l.0) == k).map(|l| bare(l.1)) }
/// Its menu entries. flatpak only lets it have some with its own name.
pub fn entries(id: &str) -> Vec<PathBuf> {
    let Some((_, d)) = place(id) else { return vec![] };
    let mut v: Vec<PathBuf> = fs::read_dir(d.join("exports/share/applications")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()?.strip_prefix(id)).is_some_and(|r| r.starts_with('.') && r.ends_with(".desktop"))).collect();
    v.sort();
    v
}

/// One of those that are installed together, and what it takes in bytes.
#[derive(Clone, PartialEq, Debug)]
struct Part { id: String, branch: String, load: u64, size: u64 }
impl Part { fn full(&self) -> String { format!("{}/{ARCH}/{}", self.id, self.branch) } }
/// What installing a program takes.
#[derive(Clone, Debug)]
pub struct Take { remote: Remote, what: String, /** What it runs on. */ base: String, /** That in full, if it isn't there yet. */ runs: Option<String>, parts: Vec<Part> }
impl Take {
    pub fn load(&self) -> u64 { loads(&self.parts).iter().sum() }
    pub fn size(&self) -> u64 { self.parts.iter().enumerate().map(|(i, p)| p.size / share(&self.parts, i)).sum() }
    /// What comes with it, first what it runs on.
    pub fn needs(&self, own: &str) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for p in &self.parts { if p.id != own && !p.id.ends_with(".Locale") && !v.contains(&p.id) { v.push(p.id.clone()); } }
        v.sort_by_key(|n| *n != self.base);
        v
    }
}
/// What part of it really comes.
fn share(v: &[Part], i: usize) -> u64 { if v[i].id.ends_with(".Locale") || v[..i].iter().any(|p| p.id == v[i].id) { LITTLE } else { 1 } }
fn loads(v: &[Part]) -> Vec<u64> { v.iter().enumerate().map(|(i, p)| p.load / share(v, i)).collect() }

/// `150.5 MB`, with whatever stands between.
fn bytes(s: &str) -> Option<u64> {
    let s = s.trim_start_matches(['<', '>', ' ', '~']);
    let n = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    let k = match s[n..].trim_start_matches(|c: char| !c.is_ascii_alphabetic()).split(|c: char| !c.is_ascii_alphabetic()).next()? { "byte" | "bytes" | "B" => 1.0, "kB" => 1e3, "MB" => 1e6, "GB" => 1e9, "TB" => 1e12, _ => return None };
    Some((s[..n].parse::<f64>().ok()? * k) as u64)
}
/// A line of what it's about to install: its number, the name, the branch, what's done with it, from where and how much that is.
fn part(l: &str) -> Option<Part> { op(l).map(|o| o.0) }
/// The same, and whether it isn't here yet.
fn op(l: &str) -> Option<(Part, bool)> {
    let v: Vec<&str> = l.split('\t').map(bare).filter(|w| !w.is_empty()).collect();
    v.first()?.strip_suffix('.')?.parse::<u32>().ok()?;
    let i = v.iter().position(|w| is_id(w))?;
    (matches!(*v.get(i + 2)?, "i" | "u") && is_word(v[i + 1])).then(|| (Part { id: v[i].into(), branch: v[i + 1].into(), load: v.last().and_then(|w| bytes(w)).unwrap_or(0), size: 0 }, v[i + 2] == "i"))
}

/// What Flathub says about a program.
#[derive(Clone, Default, Debug)]
pub struct Meta { pub name: String, pub about: String, pub version: String, icon: String }
impl Meta {
    /// What it calls the user's language. Some programs have theirs under one name and some under another.
    fn languages(l: &str) -> Vec<String> {
        let v: &[&str] = match l { "zh_CN" | "zh_SG" => &["zh-Hans-CN", "zh-Hans"], "zh_TW" => &["zh-Hant-TW", "zh-Hant"], "zh_HK" | "zh_MO" => &["zh-Hant-HK", "zh-Hant-TW", "zh-Hant"], "pt_BR" => &["pt-BR"], _ => return vec![l.split('_').next().filter(|l| l.len() > 1 && l.bytes().all(|b| b.is_ascii_lowercase())).unwrap_or("en").to_owned()] };
        v.iter().map(|l| (*l).to_owned()).collect()
    }
    fn one(id: &str, l: &str) -> Option<Meta> {
        let b = web::get(&format!("https://flathub.org/api/v2/appstream/{id}?locale={l}"), 4 << 20, 15).ok()?;
        let j = Json::read(str::from_utf8(&b).ok()?)?;
        let of = |k: &str| j.text(k).map(formats::clean).unwrap_or_default();
        Some(Meta { name: of("name"), about: of("summary"), icon: of("icon"), version: j.list("releases").first().and_then(|r| r.text("version")).map(formats::clean).unwrap_or_default() })
    }
    fn ask(id: &str) -> Meta { std::thread::scope(|s| Self::languages(&formats::lang()).into_iter().map(|l| s.spawn(move || Self::one(id, &l))).collect::<Vec<_>>().into_iter().filter_map(|t| t.join().ok()?).reduce(Self::or).unwrap_or_default()) }
    /// What isn't there in a language comes in English instead. More than one name is only asked for in Chinese.
    fn or(self, o: Meta) -> Meta {
        let han = |s: &str| s.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c));
        let of = |a: String, b: String| if !han(&a) && han(&b) { b } else { a };
        Meta { name: of(self.name, o.name), about: of(self.about, o.about), ..self }
    }
    pub fn picture(&self) -> Option<Vec<u8>> { if self.icon.starts_with("https://dl.flathub.org/") { web::get(&self.icon, formats::SMALL, 15).ok() } else { None } }
}

/// Why there's nothing to offer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum No { /** No flatpak, or no Flathub in it. */ Without, /** Not there, or not for this computer. */ Gone, /** Nobody looks after it any more. */ Old, /** It goes on under another one. */ Renamed, Offline, Server }
fn no(err: &str) -> No { match trouble(err) { Some(Trouble::Offline) => No::Offline, Some(Trouble::Gone) => No::Gone, _ => No::Server } }

/// What's on Flathub under that name. `early` gets what it says about the program, which may be here before the rest.
fn look(r: &Ref, title: Option<String>, early: impl FnOnce(Meta) + Send + 'static) -> Result<Offer, No> {
    let there = flathub();
    if there.is_empty() { return Err(No::Without); }
    let ((to, from), id) = (mpsc::channel(), r.id.clone());
    std::thread::spawn(move || { let m = Meta::ask(&id); to.send(m.clone()).ok(); early(m); });
    let take = first(r, there)?;
    // It can do without that.
    let m = from.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
    Ok(Offer { title, name: r.id.clone(), version: m.version, from: take.remote.shown(), flat: Some(take), ..Default::default() })
}
/// From the first that has it.
fn first(r: &Ref, there: Vec<Remote>) -> Result<Take, No> {
    let mut why = No::Gone;
    there.into_iter().find_map(|f| match plan(r, f) { Err(No::Gone) => None, Err(n @ (No::Offline | No::Server)) => { why = n; None } known => Some(known) }).unwrap_or(Err(why))
}
fn plan(r: &Ref, remote: Remote) -> Result<Take, No> {
    let (at, what) = (side(remote.user), format!("app/{}/{ARCH}/{}", r.id, r.branch));
    let all = ask(&["remote-ls", at, "--all", &format!("--arch={ARCH}"), "--columns=ref,runtime,download-size,installed-size", &remote.name]);
    if !all.fine { return Err(no(&all.err)); }
    let rows = || all.out.lines().map(|l| l.split('\t').map(bare).collect::<Vec<_>>());
    let base = rows().find(|w| w[0] == what).ok_or(No::Gone)?.get(1).map_or("", |b| *b).to_owned();
    let on = base.split_once('/').filter(|b| is_id(b.0) && b.1.split('/').all(is_word)).ok_or(No::Gone)?.0.to_owned();
    // A copy may be one of what's only for trying, which has the same key.
    if remote.at.is_some() { let i = ask(&["remote-info", at, &remote.name, &what]); if !i.fine { return Err(no(&i.err)); } if value(&i.out, "Collection") != Some(STABLE) { return Err(No::Gone); } }
    // It would have to be asked about before it says anything of the rest.
    // For all users only what all have will do.
    let there = ask(&["list", "--runtime", "--columns=ref", if remote.user { "--all" } else { at }]);
    let runs = (!there.out.lines().any(|l| bare(l) == base)).then(|| format!("runtime/{base}"));
    let a: Vec<&str> = ["install", at, &remote.name, &what].into_iter().chain(runs.as_deref()).collect();
    // Without a terminal it says what it would do, and does nothing.
    let said = ask(&a);
    if let Some(l) = said.out.lines().chain(said.err.lines()).find(|l| l.contains("is end-of-life") && l.contains(&format!(" {} ", r.id))) { return Err(if l.contains("in favor of") { No::Renamed } else { No::Old }); }
    let mut parts: Vec<Part> = said.out.lines().filter_map(part).collect();
    if !parts.iter().any(|p| p.id == r.id) { return Err(no(&said.err)); }
    for p in &mut parts {
        let (name, size) = (format!("{}/{ARCH}/{}", p.id, p.branch), |w: Option<&&str>| w.and_then(|w| bytes(w)).unwrap_or(0));
        let Some(w) = rows().find(|w| w[0].split_once('/').is_some_and(|x| x.1 == name)) else { continue };
        (p.load, p.size) = (p.load.max(size(w.get(2))), size(w.get(3)));
        // What it fetches from its makers isn't in there.
        if p.load > p.size { p.size += p.load; }
    }
    Ok(Take { remote, what, base: on, runs, parts })
}

/// For a program from the table, when nobody else has it. None if there's no trace of Flathub here, or of the program there.
pub fn instead(id: &str, title: &str) -> Option<Answer> {
    match look(&Ref { id: id.into(), branch: "stable".into() }, Some(title.into()), |_| {}) { Ok(o) => Some(Answer::Offer(Box::new(o))), Err(No::Offline) => Some(Answer::Offline), Err(No::Server) => Some(Answer::Server), Err(No::Without | No::Gone | No::Old | No::Renamed) => None }
}
/// What installing this one takes, for the list of all software.
pub fn take(id: &str) -> Result<Take, Why> {
    let there = flathub();
    let say = |s: &str| Err(Why::Say(s.into()));
    if there.is_empty() { return say(if is_there() { tr("Flathub isn't enabled", "未启用 Flathub") } else { tr("Flatpak isn't installed", "未安装 Flatpak") }); }
    first(&Ref { id: id.into(), branch: "stable".into() }, there).or_else(|n| match n { No::Without | No::Gone => say(tr("Not on Flathub", "Flathub 上没有此软件")), No::Old => say(tr("This software is no longer maintained", "此软件已停止维护")), No::Renamed => say(tr("This software has been renamed", "此软件已更名")), No::Offline => Err(Why::Pacman(Trouble::Offline)), No::Server => Err(Why::Pacman(Trouble::Server)) })
}
/// For a .flatpakref, or why it's of no use.
pub fn open(r: &Ref, early: impl FnOnce(Meta) + Send + 'static) -> Result<Answer, &'static str> {
    // It may be here in another way.
    if let Some(w) = table::by_flat(&r.id) && let Some(l) = find::installed(&w, &pacman::locals()) && pacman::is_whole(&l.name) { return Ok(Answer::Have { title: Some(w.title), name: l.name, version: l.version }); }
    if !is_there() { return Err(tr("Flatpak isn't installed", "未安装 Flatpak")); }
    if let Some(version) = have(&r.id) { return Ok(Answer::Have { title: None, name: r.id.clone(), version }); }
    match look(r, None, early) { Ok(o) => Ok(Answer::Offer(Box::new(o))), Err(No::Without) => Err(tr("Flathub isn't enabled", "未启用 Flathub")), Err(No::Gone) => Ok(Answer::None), Err(No::Old) => Err(tr("This software is no longer maintained", "此软件已停止维护")), Err(No::Renamed) => Err(tr("This software has been renamed", "此软件已更名")), Err(No::Offline) => Ok(Answer::Offline), Err(No::Server) => Ok(Answer::Server) }
}

/// What kept flatpak from it, as far as that's known.
fn trouble(s: &str) -> Option<Trouble> {
    let has = |v: &[&str]| v.iter().any(|w| s.contains(w));
    Some(if has(&["No space left", "Not enough disk space", "free space, but only", "min-free-space"]) { Trouble::Space }
        else if has(&["esolve host", "onnect to server", "ailed to connect", "is unreachable", "imed out", "imeout was reached", "onnection refused", "onnection reset", "onnection closed", "Recv failure", "transfer closed", "onnection was", "TLS", "SSL"]) { Trouble::Offline }
        else if has(&["Can't find ref", "No remote refs found", "Nothing matches", "No such ref", "status 404", "status: 404"]) { Trouble::Gone }
        else if has(&["status 5", "status: 5", "status 4", "status: 4", "GPG"]) { Trouble::Server } else { return None })
}
/// How far it is: with which of how many, how much of that, and how fast.
fn step(l: &str) -> Option<(usize, usize, Option<f32>, u64)> {
    let l = ["Installing", "Updating"].iter().find_map(|w| l.strip_prefix(w))?;
    let n = l.trim_start().find(|c: char| !c.is_ascii_digit() && c != '/').map(|n| &l.trim_start()[..n]).unwrap_or("");
    let (i, all) = match n.split_once('/') { Some((i, a)) => (i.parse().ok()?, a.parse().ok()?), None if n.is_empty() && !l.starts_with([' ', '\u{a0}']) => (1, 1), None => return None };
    let done = l.split_once('%');
    let of = done.and_then(|d| d.0.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse::<f32>().ok()).map(|p| p.min(100.0) / 100.0);
    (i >= 1 && i <= all).then(|| (i, all, of, done.and_then(|d| bytes(d.1.trim().split_once("/s")?.0)).unwrap_or(0)))
}

/// Everything that's installed in one of the two places.
fn refs(user: bool) -> Option<Vec<String>> { let s = ask(&["list", side(user), "--all", "--columns=ref"]); s.fine.then(|| s.out.lines().map(|l| bare(l).to_owned()).filter(|l| !l.is_empty()).collect()) }
/// Where several of these windows know of each other.
fn desk() -> PathBuf {
    let d = stand().or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)).filter(|p| p.is_dir()).unwrap_or_else(crate::install::logs);
    fs::create_dir_all(&d).ok();
    d
}
/// Only one at a time, or one that's cancelled could take away what another has just installed. As long as the file is there.
fn alone() -> Option<File> {
    let f = File::options().append(true).create(true).open(desk().join("simi-flatpak.lock")).ok()?;
    f.try_lock().ok()?;
    Some(f)
}
/// A page can open as many links as it likes, but only so many have a window at once.
const LINKS: usize = 5;
/// The same link again so soon is the same press.
const AGAIN: Duration = Duration::from_secs(2);
/// A link's place among them, as long as the file is there. None if it gets no window. Within it none if that can't be told.
pub fn place_for(link: &str) -> Option<Option<File>> {
    let (d, mut free) = (desk(), None);
    for i in 0..LINKS {
        let Ok(mut f) = File::options().read(true).append(true).create(true).open(d.join(format!("simi-link-{i}.lock"))) else { return Some(None) };
        // Closing it isn't enough: a program that's just being started has it open for a moment too.
        match f.try_lock() { Ok(()) => { if free.is_none() { free = Some(f); } else { f.unlock().ok(); } continue; } Err(fs::TryLockError::WouldBlock) => {} Err(fs::TryLockError::Error(_)) => return Some(None) }
        let mut s = String::new();
        if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t < AGAIN)) && f.read_to_string(&mut s).is_ok() && s == link { return None; }
    }
    let mut f = free?;
    f.set_len(0).and_then(|()| f.write_all(link.as_bytes())).ok();
    Some(Some(f))
}

/// What it may ask, with yes for an answer. Everything else is about something nobody has seen here, such as another program in this one's place.
const ASKS: [&str; 3] = ["Do you want to install it? [Y/n]: ", "Proceed with these changes to the user installation? [Y/n]: ", "Proceed with these changes to the system installation? [Y/n]: "];
/// A line that doesn't end for so long is a question.
const WAITS: Duration = Duration::from_secs(2);
/// The two ends of a terminal nobody sees, ours first.
fn terminal() -> Option<(File, File)> {
    let a = File::options().read(true).write(true).custom_flags(libc::O_NOCTTY).open("/dev/ptmx").ok()?;
    // SAFETY: these only fill in what's here, and the other end is nobody's but ours.
    unsafe {
        if libc::unlockpt(a.as_raw_fd()) != 0 { return None; }
        let b = libc::ioctl(a.as_raw_fd(), libc::TIOCGPTPEER, libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if b < 0 { return None; }
        let b = File::from_raw_fd(b);
        // All goes through as it is, and in lines as long as they are. Who reads gets one at a time, or the shell would take those that aren't for it.
        let (mut t, size) = (std::mem::zeroed::<libc::termios>(), libc::winsize { ws_row: 50, ws_col: 1000, ws_xpixel: 0, ws_ypixel: 0 });
        if libc::tcgetattr(b.as_raw_fd(), &mut t) != 0 { return None; }
        t.c_lflag &= !libc::ECHO;
        t.c_oflag &= !libc::OPOST;
        (libc::tcsetattr(b.as_raw_fd(), libc::TCSANOW, &t) == 0 && libc::ioctl(b.as_raw_fd(), libc::TIOCSWINSZ, &size) == 0).then_some((a, b))
    }
}

/// What came of having flatpak do something.
struct Went { fine: bool, parts: Vec<Part>, /** With which of them it was. */ at: usize, part: f32, /** That one had come by then. */ full: bool, err: String, /** It wasn't allowed to go on, or asked something nobody has an answer to. */ refused: bool, odd: bool }
/// Has flatpak do this, for this user or for all, which `may` allows, and tells how far it is. `known` is what each part takes, as far as that's known. `answer` has one to what it may ask.
#[allow(clippy::too_many_arguments)]
fn carry(args: &[&str], user: bool, may: &str, known: &[Part], answer: fn(&str) -> Option<&'static [u8]>, stop: &Stop, log: &(dyn Fn(&str, bool) + Sync), tell: &(dyn Fn(News) + Sync)) -> Result<Went, Option<Why>> {
    // It waits until it may, and it's this one that may then. That's over after some minutes, and it only has the password asked for again if it could ask itself, which takes a terminal.
    let (mut to_it, its) = terminal().ok_or(Some(Why::Flat))?;
    let mut c = {
        let mut c = waiting();
        c.args(args);
        qingqi::process::die_with_us(speak(&mut c).stdin(its.try_clone().map_err(|_| Some(Why::Flat))?).stdout(its).stderr(Stdio::piped()));
        c.spawn().map_err(|_| Some(Why::Flat))?
    };
    if !user && let Err(w) = allow(may, c.id(), stop, log) { c.kill().ok(); c.wait().ok(); return Err(w); }
    to_it.write_all(b"\n").ok();
    let (to, from) = mpsc::channel::<(String, bool, bool)>();
    // Each line, and what there is of one that hasn't ended. The answer to a question isn't there to see, and the next line goes on behind that.
    let hear = |mut r: Box<dyn Read + Send>, bad: bool| { let to = to.clone(); std::thread::spawn(move || {
        let (mut b, mut line) = ([0; 4096], vec![]);
        while let Ok(n @ 1..) = r.read(&mut b) {
            for c in b[..n].split_inclusive(|c| *c == b'\n') {
                line.extend_from_slice(c);
                if !line.ends_with(b"\n") { continue; }
                if to.send((String::from_utf8_lossy(&line).trim_end().to_owned(), bad, true)).is_err() { return; }
                line.clear();
            }
            if line.is_empty() { continue; }
            let l = String::from_utf8_lossy(&line).into_owned();
            if answer(&l).is_some() { line.clear(); }
            if to.send((l, bad, false)).is_err() { return; }
        }
    }); };
    hear(Box::new(to_it.try_clone().map_err(|_| Some(Why::Flat))?), false);
    hear(Box::new(c.stderr.take().unwrap()), true);
    drop(to);
    let (mut parts, mut err, mut at, mut now, mut full, mut part, mut asked, mut refused): (Vec<Part>, String, usize, Doing, Option<Instant>, f32, Option<Instant>, bool) = (vec![], String::new(), 0, Doing::Prepare, None, 0.0, None, false);
    let (mut open, mut odd, mut new): (Option<(String, Instant)>, bool, bool) = (None, false, false);
    loop {
        let heard = from.recv_timeout(Duration::from_millis(100));
        if let Ok((_, false, _)) = heard { open = None; }
        match heard {
            Ok((_, true, false)) => {}
            Ok((l, _, false)) => match answer(&l) {
                Some(a) => {
                    // An update may need something new to run on, which is more than was allowed so far.
                    if new && !user && may != INSTALL && let Err(w) = allow("runtime-install", c.id(), stop, log) { c.kill().ok(); c.wait().ok(); return Err(w); }
                    to_it.write_all(a).ok();
                }
                None => open = Some((l, Instant::now())),
            },
            Ok((l, bad, true)) => if let Some((i, n, of, speed)) = step(&l).filter(|_| !bad) {
                let v = if parts.len() == n { &parts } else { known };
                if i != at { at = i; if let Some(p) = v.get(i - 1) { log(&format!("{} {}", if l.starts_with("Up") { "Updating" } else { "Installing" }, p.full()), true); } }
                let l = loads(v);
                let (all, of) = (l.iter().sum::<u64>().max(1), of.unwrap_or(0.0));
                let have = l.iter().take(i - 1).sum::<u64>() + (l.get(i - 1).copied().unwrap_or(0) as f64 * f64::from(of)) as u64;
                full = if of >= 1.0 { full.or(Some(Instant::now())) } else { None };
                part = part.max(have as f32 / all as f32 * 0.98);
                if full.is_none() { now = Doing::Load(have, Some(all), speed); tell(News::Now(now.clone(), part, true)); }
            } else if !l.trim().is_empty() {
                // Its sizes are those of all languages.
                if let Some((mut p, i)) = op(&l) { new |= i; if let Some(o) = known.iter().find(|o| (&o.id, &o.branch) == (&p.id, &p.branch)) { p.load = o.load; } parts.push(p); }
                let l = formats::clean(&crate::tongue::bare(&l));
                log(&l, bad);
                // It would go on with the next part, and fetch all of them all the same.
                refused |= l.contains("not allowed for user");
                if bad { err += &l; err.push('\n'); }
            },
            // What it started may still have its output.
            Err(RecvTimeoutError::Timeout) => if c.try_wait().is_ok_and(|s| s.is_some()) { break; },
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // It takes a moment to put away what has come.
        if full.is_some_and(|f| f.elapsed() > Duration::from_millis(600)) && now != Doing::Install { now = Doing::Install; tell(News::Now(Doing::Install, part, true)); }
        if !odd && let Some((q, _)) = open.as_ref().filter(|o| o.1.elapsed() > WAITS) { log(&formats::clean(&crate::tongue::bare(q)), true); odd = true; }
        if stop.is_on() || refused || odd { match asked {
            // SAFETY: a child of ours that hasn't been collected.
            None => { asked = Some(Instant::now()); unsafe { libc::kill(c.id() as i32, libc::SIGTERM); } }
            Some(t) => if t.elapsed() > Duration::from_secs(5) { c.kill().ok(); },
        } }
    }
    let fine = c.wait().is_ok_and(|s| s.success());
    Ok(Went { fine, parts, at, part, full: full.is_some(), err, refused, odd })
}
const INSTALL: &str = "app-install";
/// Installs it, and gives its version. None as a reason if it was stopped, or the password wasn't given. `log` also learns whether the window shows it.
pub fn install(t: &Take, id: &str, stop: &Stop, log: &(dyn Fn(&str, bool) + Sync), tell: &(dyn Fn(News) + Sync)) -> Result<String, Option<Why>> {
    let _one = alone().ok_or(Some(Why::Pacman(Trouble::Locked)))?;
    tell(News::Begun);
    tell(News::Now(Doing::Prepare, 0.0, true));
    let before = refs(t.remote.user).ok_or(Some(Why::Flat))?;
    let args: Vec<&str> = ["install", side(t.remote.user), "--no-auto-pin", &t.remote.name, &t.what].into_iter().chain(t.runs.as_deref()).collect();
    let mut w = carry(&args, t.remote.user, INSTALL, &t.parts, |q| ASKS.contains(&q).then_some(b"y\n"), stop, log, tell)?;
    if w.fine && !stop.is_on() { return have(id).ok_or(Some(Why::Flat)); }
    if w.parts.is_empty() { w.parts = t.parts.clone(); }
    // The part that does it for all users finishes what it's at.
    let late = Some(()).filter(|()| w.full && !w.refused && !t.remote.user).and_then(|()| w.parts.get(w.at.max(1) - 1)).map(Part::full);
    // The program itself comes last.
    let own = |r: &str| matches!(r.split('/').next().and_then(|n| n.strip_prefix(id)), Some("" | ".Locale"));
    if w.parts.iter().take(w.at).any(|p| own(&p.full())) { tell(News::Now(Doing::Clean, w.part, false)); clean(t.remote.user, &own, &before, late.filter(|l| own(l))); }
    // Asked again, and closed.
    if stop.is_on() || w.refused { return Err(None); }
    Err(Some(trouble(&w.err).filter(|_| !w.odd).map_or(Why::Flat, Why::Pacman)))
}
/// Updates these, each by its full name, and what they run on along with them. Each part is either the old or the new one, so there's nothing to clear up if it doesn't get to all of them.
pub fn renew(v: &[String], user: bool, stop: &Stop, log: &(dyn Fn(&str, bool) + Sync), tell: &(dyn Fn(News) + Sync)) -> Result<(), Option<Why>> {
    let _one = alone().ok_or(Some(Why::Pacman(Trouble::Locked)))?;
    tell(News::Begun);
    tell(News::Now(Doing::Prepare, 0.0, true));
    let args: Vec<&str> = ["update", side(user)].into_iter().chain(v.iter().map(String::as_str)).collect();
    // One that goes on under another name stays what it is: that's for the user to decide.
    let answer = |q: &str| if ASKS.contains(&q) { Some(&b"y\n"[..]) } else if q.starts_with("Replace") && q.ends_with("? [Y/n]: ") { Some(&b"n\n"[..]) } else { None };
    let w = carry(&args, user, if v.iter().any(|r| r.starts_with("app/")) { "app-update" } else { "runtime-update" }, &[], answer, stop, log, tell)?;
    if stop.is_on() || w.refused { return Err(None); }
    if w.fine { Ok(()) } else { Err(Some(trouble(&w.err).filter(|_| !w.odd).map_or(Why::Flat, Why::Pacman))) }
}

/// How everything that's installed is called in full: whether it's a program, its name, for which computers and which branch.
pub fn is_full(s: &str) -> bool { matches!(s.split('/').collect::<Vec<_>>()[..], ["app" | "runtime", id, arch, branch] if is_id(id) && is_word(arch) && is_word(branch)) }
/// Whether it's this commit that's installed, of which only the beginning may be known.
pub fn is_at(full: &str, user: bool, commit: &str) -> bool { !commit.is_empty() && is_full(full) && fs::read_link(places()[usize::from(user)].1.join(full).join("active")).is_ok_and(|l| l.to_str().is_some_and(|l| l.starts_with(commit))) }
/// Where one is.
pub fn place_of(full: &str, user: bool) -> PathBuf { places()[usize::from(user)].1.join(full).join("active") }
/// What it says about itself.
pub fn says(full: &str, user: bool) -> String { fs::read_to_string(place_of(full, user).join("metadata")).unwrap_or_default() }
fn inside(p: PathBuf) -> Vec<String> { fs::read_dir(p).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect() }
/// All of a program that's installed there, by its full names. There may be more than one branch.
pub fn own(id: &str, user: bool) -> Vec<String> { if is_id(id) { all_of("app", id, user) } else { vec![] } }
fn all_of(kind: &str, id: &str, user: bool) -> Vec<String> {
    let d = places()[usize::from(user)].1.join(kind).join(id);
    inside(d.clone()).into_iter().filter(|a| a != "current").flat_map(|a| inside(d.join(&a)).into_iter().map(|b| format!("{kind}/{id}/{a}/{b}")).collect::<Vec<_>>()).filter(|f| is_full(f) && place_of(f, user).exists()).collect()
}
/// All that's installed there.
pub fn all(user: bool) -> Vec<String> { ["app", "runtime"].into_iter().flat_map(|k| inside(places()[usize::from(user)].1.join(k)).into_iter().flat_map(move |id| all_of(k, &id, user))).collect() }
/// What became of what a program ran on, once that's gone.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rest { /** All is as it should be. */ Fine, /** It stays, as one that waits can't say whether it needs it. */ Kept, /** It couldn't be removed. */ Failed }
/// What's still to be installed or updated, as it says itself what it needs. None if one of them can't be asked.
pub fn needs(ids: &[String], ups: &[(String, bool)]) -> Option<Vec<(String, String)>> {
    let says = |at: &str, remote: &str, full: &str| [&["--cached"][..], &[]].iter().find_map(|c| { let s = ask(&[&["remote-info", at, "--show-metadata"][..], c, &[remote, full]].concat()); (s.fine && s.out.contains('[')).then_some(s.out) });
    let there = if ids.is_empty() { vec![] } else { flathub() };
    let new = ids.iter().map(|id| { let full = format!("app/{id}/{ARCH}/stable"); there.iter().find_map(|r| says(side(r.user), &r.name, &full)).map(|s| (full.clone(), s)) });
    let up = ups.iter().map(|(full, user)| { let o = ask(&["info", side(*user), "--show-origin", full]); let o = bare(&o.out); if is_word(o) { says(side(*user), o, full).map(|s| (full.clone(), s)) } else { None } });
    new.chain(up).collect()
}
/// Something newer than what's installed: by its full name, which commit that is, and in which version if anybody says.
pub struct New { pub full: String, pub commit: String, pub version: String }
/// So many programs are asked for their version, and so many at once.
const VERSIONS: usize = 40;
const ONCE: usize = 8;
/// All there is, for all users and for this one. None where not every server could be reached. What the user has told flatpak to leave alone is left out.
pub fn newer() -> [Option<Vec<New>>; 2] {
    let there = if is_there() { flathub() } else { vec![] };
    places().map(|(user, d)| {
        if !is_there() || !d.join("repo").is_dir() { return Some(vec![]); }
        let s = ask(&["remote-ls", side(user), "--updates", "--all", "--columns=ref,commit,origin"]);
        if !s.fine { return None; }
        let masks: Vec<String> = ask(&["mask", side(user)]).out.lines().map(|l| bare(l).to_owned()).filter(|l| !l.is_empty()).collect();
        let is_hub = |o: &str| there.iter().any(|r| r.user == user && r.name == o);
        let v: Vec<(New, bool)> = s.out.lines().filter_map(|l| {
            let w: Vec<&str> = l.split('\t').map(bare).collect();
            let (full, commit) = (*w.first()?, *w.get(1)?);
            let known = full.strip_prefix("app/").and_then(|r| r.strip_suffix("/stable")).is_some() && w.get(2).is_some_and(|o| is_hub(o));
            (is_full(full) && commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit()) && !masks.iter().any(|m| is_masked(m, full))).then(|| (New { full: full.into(), commit: commit.into(), version: String::new() }, known))
        }).collect();
        // What the server lists has no versions. Flathub says them elsewhere.
        let ids: Vec<String> = v.iter().filter(|n| n.1).filter_map(|n| n.0.full.split('/').nth(1)).take(VERSIONS).map(str::to_owned).collect();
        let versions: Vec<(&str, String)> = ids.chunks(ONCE).flat_map(|c| std::thread::scope(|s| c.iter().map(|id| s.spawn(move || (&**id, Meta::one(id, "en").map_or(String::new(), |m| m.version)))).collect::<Vec<_>>().into_iter().filter_map(|t| t.join().ok()).collect::<Vec<_>>())).collect();
        let said = |full: &str| versions.iter().find(|x| full.split('/').nth(1) == Some(x.0)).map_or(String::new(), |x| x.1.clone());
        Some(v.into_iter().map(|(n, known)| if known { New { version: said(&n.full), ..n } } else { n }).collect())
    })
}
/// As flatpak has it: part of a full name, where nothing stands for anything, and so does a `*`.
fn is_masked(mask: &str, full: &str) -> bool {
    let f: Vec<&str> = full.split('/').collect();
    let (kind, rest) = match mask.split_once('/') { Some((k @ ("app" | "runtime"), r)) => (k, r), _ => ("", mask) };
    let c = |s: &str| std::ffi::CString::new(s).unwrap_or_default();
    // SAFETY: both are texts that end.
    let fits = |p: &str, s: &str| p.is_empty() || unsafe { libc::fnmatch(c(p).as_ptr(), c(s).as_ptr(), 0) == 0 };
    fits(kind, f[0]) && f[1..].iter().zip(rest.split('/').chain(std::iter::repeat(""))).all(|(s, p)| fits(p, s))
}
/// flatpak, but only once it's told to go on, so that it may be allowed something before.
fn waiting() -> Command { let mut c = Command::new("/bin/sh"); c.args(["-c", "read -r _ && exec \"$@\"", "sh"]).arg(program("flatpak")).env("FLATPAK_FANCY_OUTPUT", "0"); c }
/// Removes a program, for this user or for all. What it has written stays. `spare` is what may go with it once nobody needs that any more, if the user was asked about it, and `with` says what's still to come.
#[allow(clippy::too_many_arguments)]
pub fn remove(id: &str, user: bool, spare: Option<&[String]>, with: &dyn Fn() -> Option<Vec<(String, String)>>, stop: &Stop, log: &(dyn Fn(&str, bool) + Sync), tell: &(dyn Fn(News) + Sync)) -> Result<Rest, Option<Why>> {
    let _one = alone().ok_or(Some(Why::Pacman(Trouble::Locked)))?;
    tell(News::Begun);
    let own = |v: Vec<String>| v.into_iter().filter(|r| r.split('/').next() == Some(id)).map(|r| format!("app/{r}")).collect::<Vec<_>>();
    let all = own(refs(user).ok_or(Some(Why::Flat))?);
    // Somebody else was quicker.
    if all.is_empty() || !is_id(id) { return Ok(Rest::Fine); }
    let mut c = if spare.is_some() { let mut c = us(); c.args(["--drop", side(user)]); c } else { let mut c = waiting(); c.args(["uninstall", side(user), "-y", "--noninteractive"]); c };
    qingqi::process::die_with_us(speak(c.args(&all)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()));
    let mut c = c.spawn().map_err(|_| Some(Why::Flat))?;
    if !user && let Err(w) = allow("app-uninstall", c.id(), stop, log) { c.kill().ok(); c.wait().ok(); return Err(w); }
    if stop.is_on() { c.kill().ok(); c.wait().ok(); return Err(None); }
    tell(News::Now(Doing::Install, 0.3, false));
    let mut to = c.stdin.take();
    if let Some(t) = &mut to { t.write_all(b"\n").ok(); }
    if spare.is_none() { to = None; }
    let mut err = c.stderr.take().unwrap();
    let mut kept = false;
    let those = spare.unwrap_or_default();
    let e = std::thread::spawn(move || { let mut s = vec![]; err.read_to_end(&mut s).ok(); String::from_utf8_lossy(&s).into_owned() });
    for l in std::io::BufRead::split(std::io::BufReader::new(c.stdout.take().unwrap()), b'\n').map_while(Result::ok) {
        // Only now it's known what the others need that wait behind it. If one of them can't say, all of it stays.
        if l == spare::GONE.as_bytes() && let Some(mut t) = to.take() {
            tell(News::Now(Doing::Install, 0.6, false));
            if !those.is_empty() { match with() { Some(w) => { t.write_all(&spare::told(those, &w)).ok(); } None => kept = true } }
            continue;
        }
        let l = formats::clean(&crate::tongue::bare(&String::from_utf8_lossy(&l)));
        if !l.trim().is_empty() { log(&l, true); }
    }
    let e = e.join().unwrap_or_default();
    for l in e.lines().filter(|l| !l.trim().is_empty()) { log(&formats::clean(&crate::tongue::bare(l)), true); }
    let fine = c.wait().is_ok_and(|s| s.success());
    // Whatever became of the rest, it's the program that this is about.
    if (fine || spare.is_some()) && refs(user).is_some_and(|v| own(v).is_empty()) { Ok(if kept { Rest::Kept } else if fine || those.is_empty() { Rest::Fine } else { Rest::Failed }) } else { Err(Some(trouble(&e).map_or(Why::Flat, Why::Pacman))) }
}
/// Asks for the password, if it takes one to do that for all users. Flatpak itself never does if it's not to ask anything else either.
fn allow(what: &str, id: u32, stop: &Stop, log: &dyn Fn(&str, bool)) -> Result<(), Option<Why>> {
    let mut c = Command::new(program("pkcheck"));
    qingqi::process::die_with_us(speak(&mut c).args(["-u", "--action-id", &format!("org.freedesktop.Flatpak.{what}"), "--process", &id.to_string()]).stdout(Stdio::null()).stderr(Stdio::piped()));
    let mut c = c.spawn().map_err(|_| Some(Why::Flat))?;
    let e = stop.asks(&mut c);
    let s = c.wait().map_err(|_| Some(Why::Flat))?;
    if s.success() { return Ok(()); }
    for l in e.lines().filter(|l| !l.trim().is_empty()) { log(&formats::clean(l), false); }
    // Refused or closed. The one that asked has said so already.
    if stop.is_on() || s.code() == Some(3) || e.contains("Not authorized") { return Err(None); }
    Err(Some(if s.code() == Some(2) { Why::NoAgent } else { Why::Flat }))
}
/// Takes away the program itself, as far as it came, unless that would take a password. What it runs on stays: something else may need it by now, and nobody has to fetch it again.
fn clean(user: bool, own: &dyn Fn(&str) -> bool, before: &[String], late: Option<String>) {
    let mut late = late.filter(|l| !before.contains(l));
    for n in 0..50 {
        if n > 0 { std::thread::sleep(Duration::from_millis(400)); }
        let Some(here) = refs(user) else { return };
        let new: Vec<&str> = here.iter().filter(|r| own(r) && !before.contains(r)).map(String::as_str).collect();
        late = late.filter(|l| !new.contains(&l.as_str()));
        // Something may have been on its way still.
        if new.is_empty() { if n > 1 && late.is_none() { return; } continue; }
        if !ask(&[&["uninstall", side(user), "-y", "--noninteractive"][..], &new].concat()).fine && n > 2 { return; }
    }
}
#[cfg(test)]
pub mod tests {
    use super::*;
    /// As it stands in Flathub's own files in December 2026.
    const GPG: &str = include_str!("flathub.key");

    fn file(change: &[(&str, &str)]) -> String {
        let key = GPG.trim();
        let mut s = format!("[Flatpak Ref]\nName=org.example.App\nBranch=stable\nTitle=org.example.App from flathub\nIsRuntime=false\nUrl=https://dl.flathub.org/repo/\nSuggestRemoteName=flathub\nGPGKey={key}\nRuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo\n");
        for (a, b) in change { assert!(s.contains(a), "{a}"); s = s.replacen(a, b, 1); }
        s
    }
    #[test]
    fn only_flathubs_own() {
        let id = |c: &[(&str, &str)]| named(&file(c)).map(|r| r.id);
        assert_eq!(id(&[]).as_deref(), Some("org.example.App"));
        for c in [("dl.flathub.org/repo/\nS", "dl.flathub.org.evil.org/repo/\nS"), ("https://dl", "http://dl"), ("/repo/\nS", "/beta-repo/\nS"), ("GPGKey=m", "GPGKey=n"), ("GPGKey=", "Key="), ("IsRuntime=false", "IsRuntime=true"), ("Name=org.example.App", "Name=--user"), ("Name=org.example.App", "Name=../../x"), ("Name=org.example.App", "Name=org.example.App/x"), ("Branch=stable", "Branch=--reinstall"), ("Branch=stable", "Branch=a/b")] { assert_eq!(id(&[c]), None, "{c:?}"); }
        // Only what's in its own part counts.
        assert_eq!(id(&[("[Flatpak Ref]\n", "[Flatpak Ref]\n[Other]\n")]), None);
    }
    #[test]
    fn whose_key_it_is() {
        let key = plain(GPG).unwrap();
        assert!(is_key(&key));
        // The first one in there is the key itself, 525 bytes of it. What's signed of it is something else once it lasts longer.
        let own = 3 + 525;
        assert!(is_key(&key[..own]) && is_key(&[&key[..own], &[0x89, 0, 2, 4, 0x13]].concat()) && is_key(&[&key[..own], &[0xc2, 2, 4, 0x13], &[0xb0, 1, 9]].concat()));
        let mut other = key[..own].to_vec();
        other[100] ^= 1;
        for no in [&[][..], &other, &[&key[..], &other[..]].concat(), &[&other[..], &key[..]].concat(), &key[..own - 1], &key[own..], &key[..key.len() - 1], &[&key[..], &[0xa3, 1, 1]].concat(), &[&key[..], &[0xff]].concat(), b"KBXf", b"-----BEGIN PGP PUBLIC KEY BLOCK-----"] { assert!(!is_key(no), "{:?}", &no[..no.len().min(9)]); }
        assert_eq!((plain("aGk="), plain("aG\nk"), plain("a*")), (Some(b"hi".to_vec()), Some(b"hi".to_vec()), None));
    }
    #[test]
    fn what_a_file_is() {
        let of = |b: &[u8]| { let mut f = tempfile::tempfile().unwrap(); std::io::Write::write_all(&mut f, b).unwrap(); read(&f) };
        assert!(of(file(&[]).as_bytes()).is_some_and(|r| r.is_some()) && of(format!("\u{feff}\n{}", file(&[])).as_bytes()).is_some_and(|r| r.is_some()));
        assert_eq!((of(b"[Flatpak Ref]"), of(b""), of(b"!<arch>\n"), of(b"[Flatpak Ref]\xff"), of(b"[Flatpak Repo]\n")), (Some(None), None, None, None, None));
        // Longer than any of them.
        assert_eq!(of((file(&[]) + &"#".repeat(1 << 16)).as_bytes()), Some(None));
    }
    #[test]
    fn links() {
        let id = "org.localsend.localsend_app";
        let good = Ref { id: id.into(), branch: "stable".into() };
        for a in ["dl.flathub.org", "flathub.org"] { assert_eq!(link(&format!("flatpak+https://{a}/repo/appstream/{id}.flatpakref")), Some(Some(good.clone()))); }
        let of = |id: &str| link(&format!("flatpak+https://dl.flathub.org/repo/appstream/{id}.flatpakref"));
        assert_eq!(of("a.b.c-d").unwrap().unwrap().id, "a.b.c-d");
        for i in ["", ".", "..", "a.b", "--user", "-a.b.c", "a.b.c d", "a.b.c/d", "../a.b.c", "../../beta-repo/appstream/a.b.c", "a.b.%63", "a.b.c%00", "a.b.c%2f..", "a.b.c?", "a.b.c?x=1", "a.b.c#", "a.b.c;x", "a.b.c\n", "a.b.c\0", "\u{202e}a.b.c", "a.b.\u{441}", "a.b.c.", "a.b.c//x", "a.b.c\\d", "a.b.$(id)", "app/a.b.c/x86_64/stable", "a.b.c//stable", &"a.".repeat(200), &"x".repeat(1 << 17)] { assert_eq!(of(i), Some(None), "{i}"); }
        let end = format!("/repo/appstream/{id}.flatpakref");
        for h in ["", "dl.flathub.org:443", "dl.flathub.org:", "a@dl.flathub.org", "a:b@dl.flathub.org", "dl.flathub.org@evil.com", "evil.com", "dl.flathub.org.evil.com", "evil.com/dl.flathub.org", "evil.com/?dl.flathub.org", "evil.com#dl.flathub.org", "dl.flathub.org.", "DL.flathub.org", "beta.flathub.org", "xn--flathub.org", "dl.flathub.org\\@evil.com", "/dl.flathub.org", "dl.flathub.org/", " dl.flathub.org"] { assert_eq!(link(&format!("flatpak+https://{h}{end}")), Some(None), "{h}"); }
        let whole = format!("flatpak+https://dl.flathub.org{end}");
        for m in ["?", "#", "?a=b", "#a", "/", "/..", "%20", " ", "\n", "\0", ".sig", "x"] { assert_eq!(link(&format!("{whole}{m}")), Some(None), "{m:?}"); }
        for s in ["flatpak+https:", "flatpak+https://", "flatpak+https:dl.flathub.org", "FLATPAK+HTTPS://dl.flathub.org", "Flatpak+https://dl.flathub.org", "flatpak+http://dl.flathub.org", "flatpak+file:///", "flatpak+https:///dl.flathub.org", "flatpak+https:/dl.flathub.org", "flatpak+flatpak+https://dl.flathub.org", "flatpak+:"] { assert_eq!(link(&format!("{s}{end}")), Some(None), "{s}"); }
        for s in [&whole[..whole.len() - 1], "flatpak+https://dl.flathub.org/repo/flathub.flatpakrepo", &format!("flatpak+https://dl.flathub.org/repo/{id}.flatpakref"), &format!("flatpak+https://dl.flathub.org/repo/appstream/./{id}.flatpakref"), &format!("flatpak+https://dl.flathub.org/repo/../repo/appstream/{id}.flatpakref"), &format!("flatpak+https://dl.flathub.org/beta-repo/appstream/{id}.flatpakref"), &whole.replace("flatpakref", "FlatpakRef"), &whole.replace("appstream", "Appstream")] { assert_eq!(link(s), Some(None), "{s}"); }
        // Those are for files, whatever they're called.
        for s in ["", "x", "/a/flatpak+https:/x", "./flatpak+x:y", &format!(" {whole}"), &whole["flatpak+".len()..], &format!("file:///{whole}"), "flatpak:x", "appstream://a.b.c", "/a/b.flatpakref"] { assert_eq!(link(s), None, "{s}"); }
    }
    #[test]
    fn many_links() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        // Others start programs meanwhile, as the other tests do.
        static OVER: AtomicBool = AtomicBool::new(false);
        let busy: Vec<_> = (0..4).map(|_| std::thread::spawn(|| while !OVER.load(Relaxed) { Command::new("true").status().ok(); })).collect();
        let d = stand_in(&[]);
        let a = place_for("a").unwrap().unwrap();
        // The same press, and later on another one.
        assert!(place_for("a").is_none());
        let old = std::time::SystemTime::now() - AGAIN;
        a.set_modified(old).unwrap();
        let mut all = vec![a, place_for("a").unwrap().unwrap()];
        for l in ["", "b", "ab"] { all.push(place_for(l).unwrap().unwrap()); }
        assert!(all.len() == LINKS && place_for("c").is_none());
        // One that's closed makes room, and what it had doesn't count any more.
        let close = |f: File| f.unlock().unwrap();
        close(all.remove(3));
        assert!(place_for("ab").is_none());
        let b = place_for("b").unwrap().unwrap();
        assert!(place_for("c").is_none() && place_for("b").is_none());
        all.push(b);
        all.into_iter().for_each(close);
        assert!((0..LINKS).all(|i| { place_for(&i.to_string()).unwrap().map(close).is_some() }));
        // Where nothing can be kept, it goes on without.
        for i in 0..LINKS { fs::remove_file(d.path().join(format!("simi-link-{i}.lock"))).unwrap(); }
        fs::create_dir(d.path().join("simi-link-0.lock")).unwrap();
        assert!(place_for("a").unwrap().is_none());
        OVER.store(true, Relaxed);
        for b in busy { b.join().unwrap(); }
    }
    /// Links have an entry of their own, so files stay with one that never gets an address.
    #[test]
    fn the_entry_for_links() {
        let of = |s: &str, k: &str| s.lines().filter_map(|l| l.split_once('=')).filter(|l| l.0 == k).map(|l| l.1.to_owned()).collect::<Vec<_>>();
        let (link, file) = (include_str!("../data/simi-link.desktop"), include_str!("../data/simi.desktop"));
        assert_eq!((of(link, "MimeType"), of(link, "Exec"), of(link, "NoDisplay")), (vec!["x-scheme-handler/flatpak+https;".into()], vec!["simi %u".into()], vec!["true".into()]));
        for k in ["Name", "Name[zh_CN]", "Name[zh_TW]", "Icon"] { assert_eq!(of(link, k), of(file, k)); }
        assert_eq!((of(file, "Exec"), file.contains("x-scheme-handler")), (vec!["simi %f".into()], false));
    }
    #[test]
    fn in_which_language() {
        assert_eq!((Meta::languages("zh_CN"), Meta::languages("de_DE"), Meta::languages("pt_BR"), Meta::languages("C")), (vec!["zh-Hans-CN".into(), "zh-Hans".into()], vec!["de".into()], vec!["pt-BR".into()], vec!["en".into()]));
        let m = |n: &str, a: &str| Meta { name: n.into(), about: a.into(), ..Default::default() };
        for (a, b) in [(m("Calculator", "It counts — a lot"), m("计算器", "计算")), (m("计算器", "计算"), m("Calculator", "It counts")), (m("Calculator", "计算"), m("计算器", "It counts"))] { let o = a.or(b); assert_eq!((o.name.as_str(), o.about.as_str()), ("计算器", "计算")); }
    }
    #[test]
    fn names() {
        for s in ["org.gnome.Calculator", "com.github.IsmaelMartinez.teams_for_linux", "a.b.c-d", "_a.b_.C1"] { assert!(is_id(s), "{s}"); }
        for s in ["", "a.b", "a..b.c", ".a.b.c", "a.b.c.", "-a.b.c", "a-b.c.d", "a.1b.c", "a.b.c d", "a.b.c/d", "a.b.ü", "a.b.c\n", &format!("a.b.{}", "c".repeat(260))] { assert!(!is_id(s), "{s}"); }
    }
    /// Another flatpak, which has these files.
    pub fn stand_in(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for p in ["user/repo", "system/repo"] { fs::create_dir_all(d.path().join(p)).unwrap(); }
        for p in ["user/refs", "system/refs"] { fs::write(d.path().join(p), "").unwrap(); }
        for (n, t) in files { fs::write(d.path().join(n), t).unwrap(); }
        for n in ["flatpak", "pkcheck", "simi"] { std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/flatpak.sh"), d.path().join(n)).unwrap(); }
        STAND.set(Some(d.path().into()));
        d
    }
    const SAFE: &str = "gpg-verify=true\ngpg-verify-summary=true\n";
    /// A remote of all users.
    fn remote(name: &str, url: &str, more: &str) -> String { format!("[remote \"{name}\"]\nurl={url}\n{more}\n") }
    #[test]
    fn where_flathub_is() {
        let d = stand_in(&[]);
        let key = plain(GPG).unwrap();
        let on = |set: &str, says: &str| { fs::write(d.path().join("system/repo/config"), format!("[core]\nurl=x\n{set}")).unwrap(); fs::write(d.path().join("remotes"), says).unwrap(); flathub().into_iter().map(|r| (r.name.clone(), r.shown())).collect::<Vec<_>>() };
        for n in ["flathub", "x", "beta"] { fs::write(d.path().join(format!("system/repo/{n}.trustedkeys.gpg")), &key).unwrap(); }
        let one = |n: &str, s: &str| vec![(n.to_owned(), s.to_owned())];
        let (own, copy) = ("https://dl.flathub.org/repo/", "https://mirror.example.org/flathub");
        assert_eq!(on(&remote("flathub", own, SAFE), "flathub\tsystem\n"), one("flathub", "Flathub"));
        assert_eq!(on(&remote("x", copy, SAFE), "x\tsystem,filtered\n"), one("x", "Flathub • mirror.example.org"));
        // Its own comes before the others, however they're called.
        assert_eq!(on(&[remote("flathub", copy, SAFE), remote("x", own, SAFE)].concat(), "flathub\tsystem\nx\tsystem\n"), [one("x", "Flathub"), one("flathub", "Flathub • mirror.example.org")].concat());
        for (url, more) in [(own, ""), (own, "gpg-verify=true"), (own, "gpg-verify-summary=true"), (copy, "gpg-verify=true"), (copy, "gpg-verify=true\ngpg-verify-summary=true\ngpg-verify=false"), (copy, "gpg-verify=true\ngpg-verify-summary=true\ngpgkeypath=/x"), (own, "gpg-verify\u{a0}=true\ngpg-verify-summary=true"), (own, "gpg-verify=true\ngpg-verify-summary=true\u{3000}"), ("file:///x", SAFE), ("metalink=https://a.org/x", SAFE), ("", SAFE)] { assert_eq!(on(&remote("flathub", url, more), "flathub\tsystem\n"), [], "{url} {more}"); }
        for says in ["", "flathub", "flathub\tsystem,disabled", "flathub\tuser", "flathub\tother", "-y\tsystem", "error: Unknown column"] { assert_eq!(on(&[remote("flathub", own, SAFE), remote("-y", own, SAFE)].concat(), says), [], "{says}"); }
        // Somebody else's key, one more than Flathub's, or none.
        let set = remote("flathub", copy, SAFE);
        for k in [vec![], key[1..].to_vec(), [&key[..], &key[..500]].concat()] { fs::write(d.path().join("system/repo/flathub.trustedkeys.gpg"), k).unwrap(); assert_eq!(on(&set, "flathub\tsystem\n"), []); }
        fs::remove_file(d.path().join("system/repo/flathub.trustedkeys.gpg")).unwrap();
        assert_eq!(on(&set, "flathub\tsystem\n"), []);
    }
    /// What's only for trying has the same key.
    #[test]
    fn from_which_of_them() {
        let ls = format!("app/org.example.App/{ARCH}/stable\torg.freedesktop.Platform/{ARCH}/26.08\t23.4 MB\t60 MB\n");
        let other = ls.replace("example.App", "example.Other");
        let of = |at: Option<&str>, name: &str| Remote { name: name.into(), user: true, at: at.map(Into::into) };
        let r = Ref { id: "org.example.App".into(), branch: "stable".into() };
        let ask = |files: &[(&str, &str)]| { let _d = stand_in(&[files, &[("plan", PLAN)]].concat()); first(&r, vec![of(None, "own"), of(Some("a.org"), "copy")]).map(|t| t.remote.name) };
        let (stable, beta) = ("  Collection: org.flathub.Stable\n", "  Collection: org.flathub.Beta\n");
        assert_eq!(ask(&[("ls.own", &ls), ("ls.copy", &ls)]), Ok("own".into()));
        assert_eq!(ask(&[("ls.own", &other), ("ls.copy", &ls), ("info.copy", stable)]), Ok("copy".into()));
        assert_eq!(ask(&[("ls.copy", &ls), ("info.copy", stable)]), Ok("copy".into()));
        for i in [beta, "", "  Collection: org.flathub.StableNot\n"] { assert_eq!(ask(&[("ls.own", &other), ("ls.copy", &ls), ("info.copy", i)]), Err(No::Gone)); }
        // One that doesn't answer may have it.
        assert_eq!((ask(&[("ls.copy", &other)]), ask(&[("ls.own", &other), ("ls.copy", &other)]), ask(&[("ls.own", &other)])), (Err(No::Offline), Err(No::Gone), Err(No::Offline)));
        for (says, no) in [("Info: app org.example.App branch stable is end-of-life, with reason:\n   Gone.\n", No::Old), ("Info: app org.example.App branch stable is end-of-life, in favor of org.example.New branch stable\n", No::Renamed)] { let _d = stand_in(&[("ls.own", &ls), ("plan", &format!("{says}{PLAN}"))]); assert_eq!(first(&r, vec![of(None, "own")]).map(|t| t.remote.name), Err(no)); }
        // What it runs on comes from there as well, unless all who get the program have it.
        let base = format!("org.freedesktop.Platform/{ARCH}/26.08");
        for (user, at, has) in [(true, "none", false), (true, "user/refs", true), (true, "system/refs", true), (false, "user/refs", false), (false, "system/refs", true)] {
            let _d = stand_in(&[("ls.own", &ls), ("plan", PLAN), (at, &base)]);
            assert_eq!(first(&r, vec![Remote { user, ..of(None, "own") }]).unwrap().runs, (!has).then(|| format!("runtime/{base}")), "{user} {at}");
        }
    }
    /// The password, for all users.
    #[test]
    fn who_may() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let t = Take { remote: Remote { name: "flathub".into(), user: false, at: None }, ..take() };
        // `late`: it's stopped once it asks.
        let run = |asks: &str, stop: &Stop, late: bool| {
            let (d, over) = (stand_in(&[("does", "echo began >> asked; exit 1"), ("asks", asks)]), AtomicBool::new(false));
            let r = std::thread::scope(|s| {
                if late { s.spawn(|| { while !d.path().join("asking").exists() && !over.load(Relaxed) { std::thread::sleep(Duration::from_millis(5)); } stop.stop(); }); }
                let r = install(&t, "org.example.App", stop, &|_, _| {}, &|_| {});
                over.store(true, Relaxed);
                r
            });
            let asked = fs::read_to_string(d.path().join("asked")).unwrap();
            assert!(!asked.contains("nobody"), "{asked}");
            (r, asked.contains("app-install --process"), asked.contains("began"))
        };
        for (asks, r) in [("echo 'Not authorized.' >&2; exit 1", None), ("exit 1", Some(Why::Flat)), ("exit 2", Some(Why::NoAgent)), ("exit 3", None)] { assert_eq!(run(asks, &Stop::default(), false), (Err(r), true, false), "{asks}"); }
        assert_eq!(run("exit 0", &Stop::default(), false), (Err(Some(Why::Flat)), true, true));
        // Stopped before it asks, and while it does. It waits by itself, so nothing is left once it's gone, and it says so if nobody stops it.
        let waits = "mkfifo wait; exec 3<> wait; : > asking; read -r -t 300 -u 3; echo 'nobody stopped it' >> asked; exit 0";
        let stop = Stop::default();
        stop.stop();
        let r = run(waits, &stop, false);
        assert_eq!((r.0, r.2), (Err(None), false));
        assert_eq!(run(waits, &Stop::default(), true), (Err(None), true, false));
        STAND.set(None);
    }
    /// How it ends, and what's installed then.
    #[test]
    fn what_it_may_ask() {
        // It has to be able to ask. Without a yes it goes no further, and says what it got.
        let run = |asks: &[&str]| {
            let asks: String = asks.iter().map(|q| format!("printf '%s' '{q}'; read -r a; echo \"$a\" >> got; [ \"$a\" = y ] || exit 1; ")).collect();
            let d = stand_in(&[("does", &format!("[ -t 0 ] && [ -t 1 ] || exit 1; {asks}echo 'Installing 6/6…'; mkdir -p user/app/org.example.App/current/active")), ("got", "")]);
            let (log, t) = (std::sync::Mutex::new(vec![]), Instant::now());
            let r = install(&take(), "org.example.App", &Stop::default(), &|l, _| log.lock().unwrap().push(l.to_owned()), &|_| {});
            assert!(t.elapsed() < Duration::from_secs(10));
            let read = |f: &str| fs::read_to_string(d.path().join(f)).unwrap();
            assert!(read("asked").contains(&format!("install --user --no-auto-pin flathub app/org.example.App/x86_64/stable runtime/org.freedesktop.Platform/{ARCH}/26.08\n")), "{}", read("asked"));
            (r, read("got"), log.into_inner().unwrap())
        };
        assert_eq!(run(&ASKS), (Ok("1".into()), "y\n".repeat(3), vec![format!("Installing org.example.App/{ARCH}/stable")]));
        std::thread::scope(|s| for q in ["Replace? [Y/n]: ", "Replace it with org.example.New? [Y/n]: ", "Which do you want to use (0 to abort)? [0-2]: ", "Open browser? [Y/n]: ", "Username: ", "Password: ", "Proceed with these changes to the user installation? [y/n]: ", "x Do you want to install it? [Y/n]: ", "Do you want to install it? [Y/n]: Really? [Y/n]: ", "?"] {
            s.spawn(move || assert_eq!(run(&[ASKS[0], q]), (Err(Some(Why::Flat)), "y\n".into(), vec![q.trim_end().to_owned()]), "{q}"));
        });
    }
    /// It's about the program, whatever becomes of what it ran on.
    #[test]
    fn what_goes_with_a_program() {
        let app = format!("org.example.App/{ARCH}/stable");
        let base = format!("runtime/org.x.Base/{ARCH}/1");
        let run = |helps: &str, spare: Option<&[String]>, with: Option<Vec<(String, String)>>, user: bool| {
            let at = if user { "user/refs" } else { "system/refs" };
            let d = stand_in(&[("helps", helps), ("asks", "exit 0"), (at, &format!("{app}\n")), ("told", "")]);
            let r = remove("org.example.App", user, spare, &|| with.clone(), &Stop::default(), &|_, _| {}, &|_| {});
            let read = |f: &str| fs::read_to_string(d.path().join(f)).unwrap();
            (r, read("told"), read("asked").matches("--action-id").count(), read(at).is_empty())
        };
        let those = [base.clone()];
        let goes = "read -r _; : > user/refs; : > system/refs; echo gone; cat > told; ";
        let say = format!("take {base}\n");
        for user in [true, false] {
            // The password is asked for once, for all of it.
            let asked = usize::from(!user);
            assert_eq!(run(goes, Some(&those), Some(vec![]), user), (Ok(Rest::Fine), say.clone(), asked, true));
            assert_eq!(run(&format!("{goes}exit 1"), Some(&those), Some(vec![]), user), (Ok(Rest::Failed), say.clone(), asked, true));
            // One that waits can't say what it needs, or the user wants to keep it.
            assert_eq!(run(goes, Some(&those), None, user), (Ok(Rest::Kept), String::new(), asked, true));
            assert_eq!(run(goes, Some(&[]), Some(vec![]), user), (Ok(Rest::Fine), String::new(), asked, true));
            // There was nothing to remove, whatever else went wrong.
            assert_eq!(run(&format!("{goes}exit 1"), Some(&[]), Some(vec![]), user), (Ok(Rest::Fine), String::new(), asked, true));
            assert_eq!(run("echo 'error: No space left' >&2; exit 1", Some(&those), Some(vec![]), user), (Err(Some(Why::Pacman(Trouble::Space))), String::new(), asked, false));
        }
        assert_eq!(run(goes, Some(&those), Some(vec![("app/x".into(), "[A]".into())]), true).1, format!("{say}with 3 app/x\n[A]"));
        // Nobody was asked, so flatpak does it alone.
        assert_eq!(run("exit 1", None, None, true).0, Err(Some(Why::Flat)));
        STAND.set(None);
    }
    #[test]
    fn what_stays_if_it_fails() {
        let base = format!("org.freedesktop.Platform/{ARCH}/26.08");
        let (gl, app, own) = (base.replace("Platform", "Platform.GL.default"), format!("org.example.App/{ARCH}/stable"), format!("org.example.App.Locale/{ARCH}/stable"));
        let other = format!("org.example.Other/{ARCH}/stable");
        let run = |does: &str, had: &str, more: &[(&str, &str)], stops: bool| {
            let d = stand_in(&[&[("does", does), ("user/refs", had)][..], more].concat());
            let (stop, seen) = (Stop::default(), std::sync::Mutex::new(false));
            let r = install(&take(), "org.example.App", &stop, &|l, _| { assert!(!l.contains("[Y/n]") && l != "y", "{l}"); if stops && l == "stop" { stop.stop(); } }, &|n| if matches!(n, News::Now(Doing::Clean, ..)) { *seen.lock().unwrap() = true; });
            let mut left: Vec<String> = fs::read_to_string(d.path().join("user/refs")).unwrap().lines().map(str::to_owned).collect();
            left.sort();
            (r, left, seen.into_inner().unwrap())
        };
        let comes = |r: &str, n: usize| format!("grep -qxF '{r}' user/refs || echo '{r}' >> user/refs; echo 'Installing {n}/6…'; ");
        let none: Vec<String> = vec![];
        let slow = "echo stop; exec sleep 20";
        let t = Instant::now();
        assert_eq!(run(&format!("{}{}{slow}", comes(&own, 5), comes(&app, 6)), "", &[], true), (Err(None), none.clone(), true));
        assert!(t.elapsed() < Duration::from_secs(10));
        // Only what's its own goes, and only if it wasn't there before. All the rest may be of use to somebody.
        assert_eq!(run(&format!("{}{slow}", comes(&gl, 1)), "", &[], true), (Err(None), vec![gl.clone()], false));
        assert_eq!(run(&format!("{}{}{}{slow}", comes(&gl, 1), comes(&own, 5), comes(&app, 6)), "", &[], true).1, [gl.clone()]);
        assert_eq!(run(&format!("echo '{other}' >> user/refs; {}{}{slow}", comes(&gl, 1), comes(&app, 6)), &format!("{own}\n"), &[], true).1, [own.clone(), other.clone(), gl.clone()]);
        // It goes on with each part, though it may not.
        let t = Instant::now();
        assert_eq!(run("echo 'Warning: Flatpak system operation Deploy not allowed for user' >&2; exec sleep 20", "", &[], false), (Err(None), none.clone(), false));
        assert!(t.elapsed() < Duration::from_secs(10));
        for (says, why) in [("Could not resolve hostname", Why::Pacman(Trouble::Offline)), ("min-free-space-size 500MB would be exceeded", Why::Pacman(Trouble::Space)), ("something", Why::Flat)] {
            let plan: String = [&gl, &base, &own, &app].iter().enumerate().map(|(i, r)| { let v: Vec<&str> = r.split('/').collect(); format!(" {}.\t   \t{}\t{}\ti\tflathub\t< 1 MB\n", i + 1, v[0], v[2]) }).collect();
            let fails = format!("cat plan; {}{}{}echo 'error: {says}' >&2; exit 1", comes(&gl, 1), comes(&base, 2), comes(&own, 3));
            assert_eq!(run(&fails, &format!("{base}\n"), &[("plan", &plan)], false), (Err(Some(why)), vec![gl.clone(), base.clone()], true), "{says}");
        }
        // Nothing goes if all is well.
        let fine = format!("{}{}mkdir -p user/app/org.example.App/current/active", comes(&gl, 1), comes(&app, 6));
        assert_eq!(run(&fine, "", &[], false), (Ok("1".into()), vec![app.clone(), gl.clone()], false));
        STAND.set(None);
    }
    /// As flatpak 1.18 says it.
    const PLAN: &str = " 1.\t   \torg.freedesktop.Platform.GL.default\t26.08\ti\tflathub\t< 150.5\u{a0}MB\n 2.\t   \torg.freedesktop.Platform.GL.default\t26.08-extra\ti\tflathub\t< 150.6\u{a0}MB\n 3.\t   \torg.freedesktop.Platform.Locale\t26.08\ti\tflathub\t< 385.7\u{a0}MB (partial)\n 4.\t   \torg.freedesktop.Platform.VAAPI.nvidia\t26.08\ti\tflathub\t< 77.6\u{a0}kB\n 5.\t   \torg.freedesktop.Platform\t26.08\ti\tflathub\t< 282.8\u{a0}MB\n 6.\t   \torg.example.App\tstable\ti\tflathub\t< 23.4\u{a0}MB\n";
    pub fn take() -> Take { Take { remote: Remote { name: "flathub".into(), user: true, at: None }, what: "app/org.example.App/x86_64/stable".into(), base: "org.freedesktop.Platform".into(), runs: Some(format!("runtime/org.freedesktop.Platform/{ARCH}/26.08")), parts: PLAN.lines().filter_map(part).map(|p| Part { size: p.load * 3, ..p }).collect() } }
    #[test]
    fn what_comes() {
        let t = take();
        assert_eq!(t.parts.iter().map(|p| p.load).collect::<Vec<_>>(), [150_500_000, 150_600_000, 385_700_000, 77_600, 282_800_000, 23_400_000]);
        // Its twin and all those languages hardly count.
        assert_eq!((t.load(), t.size()), (467_503_600, 1_402_510_800));
        assert_eq!(t.needs("org.example.App"), ["org.freedesktop.Platform", "org.freedesktop.Platform.GL.default", "org.freedesktop.Platform.VAAPI.nvidia"]);
        for l in ["", "org.example.App permissions:", "    ipc\tnetwork\twayland", " 1.\t   \torg.example.App\tstable\tr", " 1.\t \t--user\tstable\ti\tflathub\t< 1 MB", "Proceed with these changes to the user installation? [Y/n]: n"] { assert_eq!(part(l), None, "{l}"); }
        assert_eq!(["0 bytes", "1.5?GB", "3 kB/s", "x", "", "5 apples"].map(bytes), [Some(0), Some(1_500_000_000), Some(3000), None, None, None]);
    }
    #[test]
    fn how_far_it_is() {
        assert_eq!(step("Installing 3/8… ██████▍               32%  52.8\u{a0}MB/s"), Some((3, 8, Some(0.32), 52_800_000)));
        assert_eq!(step("Installing 7/8… █████████▍            47%  25.3\u{a0}MB/s  00:04"), Some((7, 8, Some(0.47), 25_300_000)));
        assert_eq!(step("Installing 1/8…                        0%  0 bytes/s"), Some((1, 8, Some(0.0), 0)));
        assert_eq!((step("Installing 1/8…"), step("Installing… ████ 100%"), step("Updating 2/2? 7%")), (Some((1, 8, None, 0)), Some((1, 1, Some(1.0), 0)), Some((2, 2, Some(0.07), 0))));
        for l in ["Installing app/org.example.App/x86_64/stable", "Installation complete.", "Installing 9/8… 5%", "Installing 0/8…", "Looking for matches…", ""] { assert_eq!(step(l), None, "{l}"); }
    }
    /// What Flathub says of the rows that name it, right now: whether it's there for this computer, still looked after, and by whom.
    #[test]
    #[ignore = "asks Flathub"]
    fn what_is_left_alone() {
        let (one, base) = ("app/org.simi.One/x86_64/stable", "runtime/org.simi.Base/x86_64/1");
        let of = |m: &str| (is_masked(m, one), is_masked(m, base));
        assert_eq!((of("org.simi.One"), of("org.simi.*"), of("org.simi.Base//1"), of("org.simi.Base//2"), of("app/*"), of("org.simi"), of("runtime/org.simi.Base/x86_64/1")), ((true, false), (true, true), (false, true), (false, false), (true, false), (false, false), (false, true)));
        assert!(is_full(one) && is_full(base) && ["", "app/org.simi.One/x86_64", "app/../x86_64/stable", "x/org.simi.One/x86_64/stable", "app/org.simi.One/x86_64/-y", "app/org.simi.One/x86_64/stable/.."].iter().all(|s| !is_full(s)));
    }
    /// It only becomes the new version of what it is.
    #[test]
    fn updates_and_nothing_else() {
        let run = |does: &str, stop: bool| {
            let d = stand_in(&[("does", does), ("got", "")]);
            let (log, s) = (std::sync::Mutex::new(vec![]), Stop::default());
            s.now.cancel.store(stop, std::sync::atomic::Ordering::Relaxed);
            let r = renew(&["app/org.example.App/x86_64/stable".into()], true, &s, &|l, on| if on { log.lock().unwrap().push(l.to_owned()) }, &|_| {});
            let read = |f: &str| fs::read_to_string(d.path().join(f)).unwrap();
            assert!(read("asked").contains("update --user app/org.example.App/x86_64/stable\n"), "{}", read("asked"));
            (r, read("got"), log.into_inner().unwrap())
        };
        let ask = |q: &str| format!("printf '%s' '{q}'; read -r a; echo \"$a\" >> got; ");
        let table = "printf ' 1.\\t \\torg.example.App\\tstable\\tu\\tflathub\\t< 1 MB\\n'; ";
        assert_eq!(run(&format!("{}{table}{}echo 'Updating 1/1… 100%'", ask("Replace with org.example.New? [Y/n]: "), ask(ASKS[1])), false), (Ok(()), "n\ny\n".into(), vec![format!("Updating org.example.App/{ARCH}/stable")]));
        assert_eq!(run("echo 'Nothing to update.'", false).0, Ok(()));
        assert_eq!(run("echo 'error: Could not resolve host' >&2; exit 1", false).0, Err(Some(Why::Pacman(Trouble::Offline))));
        assert_eq!(run("exec sleep 30", true).0, Err(None));
        assert_eq!(run(&ask("Password: "), false).0, Err(Some(Why::Flat)));
    }
    #[test]
    fn rows() {
        for r in table::all() {
            let Some(id) = &r.flat else { continue };
            let ask = |what: &str| web::get(&format!("https://flathub.org/api/v2/{what}"), 4 << 20, 20).ok().and_then(|b| Json::read(str::from_utf8(&b).ok()?));
            let (app, sum, by) = (ask(&format!("appstream/{id}")), ask(&format!("summary/{id}")), ask(&format!("verification/{id}/status")));
            let old = app.as_ref().is_none_or(|a| a.get("is_eol") != Some(&Json::Bool(false)));
            let here = sum.as_ref().is_some_and(|s| s.list("arches").contains(&Json::Text(ARCH.into())));
            let own = by.as_ref().is_some_and(|b| b.get("verified") == Some(&Json::Bool(true)));
            println!("{} {}: {id} {} {}", if !old && here && (own || r.packages.is_empty()) { "好" } else { "坏" }, r.title, Meta::ask(id).version, if own { "已认证" } else { "非官方打包" });
        }
    }
    #[test]
    fn why_not() {
        assert_eq!(trouble("error: Unable to load summary from remote flathub: While fetching https://dl.flathub.org/repo/summary.idx: [6] Could not resolve hostname (Could not resolve host: dl.flathub.org)"), Some(Trouble::Offline));
        assert_eq!(trouble("error: Error searching remote flathub: Can't find ref com.not.There"), Some(Trouble::Gone));
        assert_eq!(trouble("error: Failed to install org.x.Y: While pulling: Writing content object: min-free-space-size 500MB would be exceeded, at least 1 kB requested"), Some(Trouble::Space));
        assert_eq!(trouble("error: something else"), None);
    }
}
