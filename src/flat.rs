//! Programs from Flathub, with the flatpak that's installed. Where there's none, or Flathub isn't set up in it, nothing of this ever shows.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::find::{self, Answer, Offer};
use crate::install::{Doing, News, Stop, Why};
use crate::pacman::{self, Trouble};
use crate::web::{self, Json};
use crate::{formats, table};

const FLATPAK: &str = "/usr/bin/flatpak";
const ARCH: &str = std::env::consts::ARCH;
/// Flathub's own, and its key as it stands in its files.
const ADDRESS: [&str; 2] = ["https://dl.flathub.org/repo", "https://flathub.org/repo"];
const KEY: &str = include_str!("flathub.key");
/// How long asking may take, in seconds.
const LONG: &str = "40";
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
fn named(s: &str) -> Option<Ref> {
    let of = |k: &str| s.lines().skip(1).take_while(|l| !l.starts_with('[')).filter_map(|l| l.split_once('=')).find(|l| l.0.trim() == k).map(|l| l.1.trim());
    let key: String = of("GPGKey")?.split_whitespace().collect();
    let r = Ref { id: of("Name")?.into(), branch: of("Branch").unwrap_or("stable").into() };
    (ADDRESS.contains(&of("Url")?.trim_end_matches('/')) && of("IsRuntime") != Some("true") && is_id(&r.id) && is_word(&r.branch) && key == KEY.trim()).then_some(r)
}

/// It's read in English here. The user's language stays in everything else, as that's what comes along with a program.
fn speak(c: &mut Command) -> &mut Command {
    let own = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()));
    if let Some(l) = own { c.env("LANG", l); }
    c.env_remove("LC_ALL").env_remove("LANGUAGE").env("LC_MESSAGES", "C.UTF-8").env("LC_NUMERIC", "C.UTF-8").stdin(Stdio::null())
}
struct Said { out: String, err: String, fine: bool }
fn ask(a: &[&str]) -> Said {
    let o = speak(Command::new("/usr/bin/timeout").args(["-k", "2", LONG, FLATPAK]).args(a)).output();
    o.map_or(Said { out: String::new(), err: String::new(), fine: false }, |o| Said { out: String::from_utf8_lossy(&o.stdout).into_owned(), err: String::from_utf8_lossy(&o.stderr).into_owned(), fine: o.status.success() })
}
/// Whether there's a flatpak at all.
pub fn is_there() -> bool { Path::new(FLATPAK).exists() }

/// Flathub as it's set up here.
#[derive(Clone, PartialEq, Debug)]
struct Remote { name: String, /** For this user only. */ user: bool }
fn side(user: bool) -> &'static str { if user { "--user" } else { "--system" } }
fn flathub() -> Option<Remote> { is_there().then(|| remotes(&ask(&["remotes", "--columns=name,url,options"]).out))? }
/// By its address, as anybody can take the name. For all users first, as flatpak has it.
fn remotes(s: &str) -> Option<Remote> {
    let mut v: Vec<Remote> = s.lines().filter_map(|l| {
        let mut w = l.split('\t').map(str::trim);
        let (name, url, how) = (w.next()?, w.next()?, w.next()?);
        let has = |o: &str| how.split(',').any(|h| h.trim() == o);
        (is_word(name) && ADDRESS.contains(&url.trim_end_matches('/')) && !has("disabled") && !has("no-gpg-verify") && (has("user") || has("system"))).then(|| Remote { name: name.into(), user: has("user") })
    }).collect();
    v.sort_by_key(|r| r.user);
    v.into_iter().next()
}

/// Where flatpak keeps programs, and whether they're only this user's.
fn places() -> [(bool, PathBuf); 2] {
    let of = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    [(false, of("FLATPAK_SYSTEM_DIR").unwrap_or_else(|| "/var/lib/flatpak".into())), (true, of("FLATPAK_USER_DIR").unwrap_or_else(|| of("XDG_DATA_HOME").unwrap_or_else(|| bowu_core::home().join(".local/share")).join("flatpak")))]
}
fn place(id: &str) -> Option<(bool, PathBuf)> { places().into_iter().find(|p| is_id(id) && p.1.join("app").join(id).join("current/active").exists()) }
/// The version, if it's installed.
pub fn have(id: &str) -> Option<String> {
    let (user, _) = place(id).filter(|_| is_there())?;
    Some(value(&ask(&["info", side(user), id]).out, "Version").map(formats::clean).unwrap_or_default())
}
fn value<'a>(s: &'a str, k: &str) -> Option<&'a str> { s.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.trim() == k).map(|l| l.1.trim()) }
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
/// What installing a program takes.
#[derive(Clone, Debug)]
pub struct Take { remote: Remote, what: String, /** What it runs on. */ base: String, parts: Vec<Part> }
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
fn part(l: &str) -> Option<Part> {
    let v: Vec<&str> = l.split('\t').map(str::trim).filter(|w| !w.is_empty()).collect();
    v.first()?.strip_suffix('.')?.parse::<u32>().ok()?;
    let i = v.iter().position(|w| is_id(w))?;
    (matches!(*v.get(i + 2)?, "i" | "u") && is_word(v[i + 1])).then(|| Part { id: v[i].into(), branch: v[i + 1].into(), load: v.last().and_then(|w| bytes(w)).unwrap_or(0), size: 0 })
}

/// What Flathub says about a program.
#[derive(Clone, Default, Debug)]
pub struct Meta { pub name: String, pub about: String, pub version: String, icon: String }
impl Meta {
    fn ask(id: &str) -> Meta {
        let l = formats::lang();
        // Its names for them.
        let l = match l.as_str() { "zh_CN" | "zh_SG" => "zh-Hans".into(), "zh_TW" | "zh_HK" | "zh_MO" => "zh-Hant".into(), "pt_BR" => "pt-BR".into(), _ => l.split('_').next().filter(|l| l.len() > 1 && l.bytes().all(|b| b.is_ascii_lowercase())).unwrap_or("en").to_owned() };
        web::get(&format!("https://flathub.org/api/v2/appstream/{id}?locale={l}"), 4 << 20, 15).ok().and_then(|b| Json::read(str::from_utf8(&b).ok()?)).map_or(Meta::default(), |j| {
            let of = |k: &str| j.text(k).map(formats::clean).unwrap_or_default();
            Meta { name: of("name"), about: of("summary"), icon: of("icon"), version: j.list("releases").first().and_then(|r| r.text("version")).map(formats::clean).unwrap_or_default() }
        })
    }
    pub fn picture(&self) -> Option<Vec<u8>> { if self.icon.starts_with("https://dl.flathub.org/") { web::get(&self.icon, formats::SMALL, 15).ok() } else { None } }
}

/// Why there's nothing to offer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum No { /** No flatpak, or no Flathub in it. */ Without, /** Not there, or not for this computer. */ Gone, /** Nobody looks after it any more. */ Old, Offline, Server }
fn no(err: &str) -> No { match trouble(err) { Some(Trouble::Offline) => No::Offline, Some(Trouble::Gone) => No::Gone, _ => No::Server } }

/// What's on Flathub under that name. `early` gets what it says about the program, which may be here before the rest.
fn look(r: &Ref, title: Option<String>, early: impl FnOnce(Meta) + Send + 'static) -> Result<Offer, No> {
    let remote = flathub().ok_or(No::Without)?;
    let ((to, from), id) = (mpsc::channel(), r.id.clone());
    std::thread::spawn(move || { let m = Meta::ask(&id); to.send(m.clone()).ok(); early(m); });
    let take = plan(r, remote)?;
    // It can do without that.
    let m = from.recv_timeout(Duration::from_secs(3)).unwrap_or_default();
    Ok(Offer { title, name: r.id.clone(), version: m.version, from: "Flathub".into(), flat: Some(take), ..Default::default() })
}
fn plan(r: &Ref, remote: Remote) -> Result<Take, No> {
    let (at, what) = (side(remote.user), format!("app/{}/{ARCH}/{}", r.id, r.branch));
    let all = ask(&["remote-ls", at, "--all", &format!("--arch={ARCH}"), "--columns=ref,runtime,download-size,installed-size", &remote.name]);
    if !all.fine { return Err(no(&all.err)); }
    let rows = || all.out.lines().map(|l| l.split('\t').map(str::trim).collect::<Vec<_>>());
    let base = rows().find(|w| w[0] == what).ok_or(No::Gone)?.get(1).map_or("", |b| *b).to_owned();
    let on = base.split_once('/').filter(|b| is_id(b.0) && b.1.split('/').all(is_word)).ok_or(No::Gone)?.0.to_owned();
    // It would have to be asked about before it says anything of the rest.
    let runs = format!("runtime/{base}");
    let mut a = vec!["install", at, &remote.name, &what];
    if !ask(&["list", "--runtime", "--columns=ref"]).out.lines().any(|l| l.trim() == base) { a.push(&runs); }
    // Without a terminal it says what it would do, and does nothing.
    let said = ask(&a);
    if said.out.lines().chain(said.err.lines()).any(|l| l.contains("is end-of-life") && l.contains(&format!(" {} ", r.id))) { return Err(No::Old); }
    let mut parts: Vec<Part> = said.out.lines().filter_map(part).collect();
    if !parts.iter().any(|p| p.id == r.id) { return Err(no(&said.err)); }
    for p in &mut parts {
        let (name, size) = (format!("{}/{ARCH}/{}", p.id, p.branch), |w: Option<&&str>| w.and_then(|w| bytes(w)).unwrap_or(0));
        let Some(w) = rows().find(|w| w[0].split_once('/').is_some_and(|x| x.1 == name)) else { continue };
        (p.load, p.size) = (p.load.max(size(w.get(2))), size(w.get(3)));
        // What it fetches from its makers isn't in there.
        if p.load > p.size { p.size += p.load; }
    }
    Ok(Take { remote, what, base: on, parts })
}

/// For a program from the table, when nobody else has it. None if there's no trace of Flathub here, or of the program there.
pub fn instead(id: &str, title: &str) -> Option<Answer> {
    match look(&Ref { id: id.into(), branch: "stable".into() }, Some(title.into()), |_| {}) { Ok(o) => Some(Answer::Offer(Box::new(o))), Err(No::Offline) => Some(Answer::Offline), Err(No::Server) => Some(Answer::Server), Err(No::Without | No::Gone | No::Old) => None }
}
/// For a .flatpakref, or why it's of no use.
pub fn open(r: &Ref, early: impl FnOnce(Meta) + Send + 'static) -> Result<Answer, &'static str> {
    // It may be here in another way.
    if let Some(w) = table::by_flat(&r.id) && let Some(l) = find::installed(&w, &pacman::locals()) && pacman::is_whole(&l.name) { return Ok(Answer::Have { title: Some(w.title), name: l.name, version: l.version }); }
    if !is_there() { return Err("未安装 Flatpak"); }
    if let Some(version) = have(&r.id) { return Ok(Answer::Have { title: None, name: r.id.clone(), version }); }
    match look(r, None, early) { Ok(o) => Ok(Answer::Offer(Box::new(o))), Err(No::Without) => Err("未启用 Flathub"), Err(No::Gone) => Ok(Answer::None), Err(No::Old) => Err("此软件包版本过旧"), Err(No::Offline) => Ok(Answer::Offline), Err(No::Server) => Ok(Answer::Server) }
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

/// Everything that's installed in the same place.
fn refs(user: bool) -> Option<Vec<String>> { let s = ask(&["list", side(user), "--all", "--columns=ref"]); s.fine.then(|| s.out.lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect()) }
/// Only one at a time, or one that's cancelled could take away what another has just begun to use. As long as the file is there.
fn alone() -> Option<File> {
    let d = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(crate::install::logs);
    fs::create_dir_all(&d).ok();
    let f = File::options().append(true).create(true).open(d.join("simi-flatpak.lock")).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

/// Installs it, and gives its version. None as a reason if it was stopped, or the password wasn't given. `log` also learns whether the window shows it.
pub fn install(t: &Take, id: &str, stop: &Stop, log: &(dyn Fn(&str, bool) + Sync), tell: &(dyn Fn(News) + Sync)) -> Result<String, Option<Why>> {
    let _one = alone().ok_or(Some(Why::Pacman(Trouble::Locked)))?;
    tell(News::Begun);
    tell(News::Now(Doing::Prepare, 0.0, true));
    let before = refs(t.remote.user).ok_or(Some(Why::Flat))?;
    let mut c = Command::new(FLATPAK);
    c.args(["install", side(t.remote.user), "-y", &t.remote.name, &t.what]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut c = speak(&mut c).spawn().map_err(|_| Some(Why::Flat))?;
    let (to, from) = mpsc::channel::<(String, bool)>();
    let hear = |r: Box<dyn Read + Send>, bad: bool| { let to = to.clone(); std::thread::spawn(move || { let (mut r, mut b) = (BufReader::new(r), vec![]); while r.read_until(b'\n', &mut b).is_ok_and(|n| n > 0) { if to.send((String::from_utf8_lossy(&b).trim_end().to_owned(), bad)).is_err() { break; } b.clear(); } }); };
    hear(Box::new(c.stdout.take().unwrap()), false);
    hear(Box::new(c.stderr.take().unwrap()), true);
    drop(to);
    let (mut parts, mut err, mut at, mut now, mut full, mut part, mut asked, mut refused): (Vec<Part>, String, usize, Doing, Option<Instant>, f32, Option<Instant>, bool) = (vec![], String::new(), 0, Doing::Prepare, None, 0.0, None, false);
    loop {
        match from.recv_timeout(Duration::from_millis(100)) {
            Ok((l, bad)) => if let Some((i, n, of, speed)) = step(&l).filter(|_| !bad) {
                let v = if parts.len() == n { &parts } else { &t.parts };
                if i != at { at = i; if let Some(p) = v.get(i - 1) { log(&format!("Installing {}/{ARCH}/{}", p.id, p.branch), true); } }
                let l = loads(v);
                let (all, of) = (l.iter().sum::<u64>().max(1), of.unwrap_or(0.0));
                let have = l.iter().take(i - 1).sum::<u64>() + (l.get(i - 1).copied().unwrap_or(0) as f64 * f64::from(of)) as u64;
                full = if of >= 1.0 { full.or(Some(Instant::now())) } else { None };
                part = part.max(have as f32 / all as f32 * 0.98);
                if full.is_none() { now = Doing::Load(have, Some(all), speed); tell(News::Now(now.clone(), part, true)); }
            } else if !l.trim().is_empty() {
                // Its sizes are those of all languages.
                if let Some(mut p) = self::part(&l) { if let Some(o) = t.parts.iter().find(|o| (&o.id, &o.branch) == (&p.id, &p.branch)) { p.load = o.load; } parts.push(p); }
                let l = formats::clean(&crate::tongue::bare(&l));
                log(&l, bad);
                // It would ask again for each part, and fetch all of them all the same.
                refused |= l.contains("not allowed for user");
                if bad { err += &l; err.push('\n'); }
            },
            // What it started may still have its output.
            Err(RecvTimeoutError::Timeout) => if c.try_wait().is_ok_and(|s| s.is_some()) { break; },
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // It takes a moment to put away what has come.
        if full.is_some_and(|f| f.elapsed() > Duration::from_millis(600)) && now != Doing::Install { now = Doing::Install; tell(News::Now(Doing::Install, part, true)); }
        if stop.is_on() || refused { match asked {
            // SAFETY: a child of ours that hasn't been collected.
            None => { asked = Some(Instant::now()); unsafe { libc::kill(c.id() as i32, libc::SIGTERM); } }
            Some(t) => if t.elapsed() > Duration::from_secs(5) { c.kill().ok(); },
        } }
    }
    let fine = c.wait().is_ok_and(|s| s.success());
    if parts.is_empty() { parts = t.parts.clone(); }
    // The part that does it for all users finishes what it's at.
    let late = full.filter(|_| !refused && !t.remote.user).and_then(|_| parts.get(at.max(1) - 1)).map(|p| format!("{}/{ARCH}/{}", p.id, p.branch));
    let clean = || { tell(News::Now(Doing::Clean, part, false)); clean(t, id, &parts, &before, late.as_deref()); };
    // No password: that's as if nothing had been asked.
    if stop.is_on() || refused { clean(); return Err(None); }
    if fine && let Some(v) = have(id) { return Ok(v); }
    Err(match trouble(&err) {
        Some(Trouble::Space) => { clean(); Some(Why::Pacman(Trouble::Space)) }
        Some(t) => Some(Why::Pacman(t)),
        None => Some(Why::Flat),
    })
}
/// Takes away what came for it, unless something else uses it by now. Where that would take a password it stays.
fn clean(t: &Take, id: &str, parts: &[Part], before: &[String], late: Option<&str>) {
    let (user, mut late) = (t.remote.user, late.filter(|l| !before.iter().any(|b| b == l)));
    for n in 0..50 {
        if n > 0 { std::thread::sleep(Duration::from_millis(400)); }
        let own = |r: &str| r.split('/').next() == Some(id);
        let taken = ask(&["list", "--app", "--columns=ref,runtime"]).out.lines().filter_map(|l| l.split_once('\t')).any(|l| !own(l.0) && l.1.split('/').next() == Some(&t.base) && !before.iter().any(|b| b == l.1.trim()));
        let new: Vec<String> = refs(user).unwrap_or_default().into_iter().filter(|r| !before.contains(r) && (own(r) || !taken && parts.iter().any(|p| *r == format!("{}/{ARCH}/{}", p.id, p.branch)))).collect();
        late = late.filter(|l| !new.iter().any(|r| r == l));
        // Something may have been on its way still.
        if new.is_empty() { if n > 1 && late.is_none() { return; } continue; }
        ask(&[&["uninstall", side(user), "-y", "--noninteractive"][..], &new.iter().map(String::as_str).collect::<Vec<_>>()].concat());
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// One of theirs, but for its key, which is long.
    fn file(change: &[(&str, &str)]) -> String {
        let key = KEY.trim();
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
    fn what_a_file_is() {
        let of = |b: &[u8]| { let mut f = tempfile::tempfile().unwrap(); std::io::Write::write_all(&mut f, b).unwrap(); read(&f) };
        assert!(of(file(&[]).as_bytes()).is_some_and(|r| r.is_some()) && of(format!("\u{feff}\n{}", file(&[])).as_bytes()).is_some_and(|r| r.is_some()));
        assert_eq!((of(b"[Flatpak Ref]"), of(b""), of(b"!<arch>\n"), of(b"[Flatpak Ref]\xff"), of(b"[Flatpak Repo]\n")), (Some(None), None, None, None, None));
        // Longer than any of them.
        assert_eq!(of((file(&[]) + &"#".repeat(1 << 16)).as_bytes()), Some(None));
    }
    #[test]
    fn names() {
        for s in ["org.gnome.Calculator", "com.github.IsmaelMartinez.teams_for_linux", "a.b.c-d", "_a.b_.C1"] { assert!(is_id(s), "{s}"); }
        for s in ["", "a.b", "a..b.c", ".a.b.c", "a.b.c.", "-a.b.c", "a-b.c.d", "a.1b.c", "a.b.c d", "a.b.c/d", "a.b.ü", "a.b.c\n", &format!("a.b.{}", "c".repeat(260))] { assert!(!is_id(s), "{s}"); }
    }
    #[test]
    fn where_flathub_is() {
        let on = |s: &str| remotes(s).map(|r| (r.name, r.user));
        assert_eq!(on("flathub\thttps://dl.flathub.org/repo/\tsystem\n"), Some(("flathub".into(), false)));
        assert_eq!(on("fh\thttps://dl.flathub.org/repo\tuser\nx\thttps://dl.flathub.org/repo/\tsystem,filtered\n"), Some(("x".into(), false)));
        for s in ["", "flathub\n", "flathub\thttps://example.org/repo/\tsystem", "flathub\thttps://dl.flathub.org/beta-repo/\tsystem", "flathub\thttps://dl.flathub.org/repo/\tsystem,disabled", "flathub\thttps://dl.flathub.org/repo/\tuser,no-gpg-verify", "-y\thttps://dl.flathub.org/repo/\tuser", "error: Unknown column"] { assert_eq!(on(s), None, "{s}"); }
    }
    /// As flatpak 1.18 says it.
    const PLAN: &str = " 1.\t   \torg.freedesktop.Platform.GL.default\t26.08\ti\tflathub\t< 150.5\u{a0}MB\n 2.\t   \torg.freedesktop.Platform.GL.default\t26.08-extra\ti\tflathub\t< 150.6\u{a0}MB\n 3.\t   \torg.freedesktop.Platform.Locale\t26.08\ti\tflathub\t< 385.7\u{a0}MB (partial)\n 4.\t   \torg.freedesktop.Platform.VAAPI.nvidia\t26.08\ti\tflathub\t< 77.6\u{a0}kB\n 5.\t   \torg.freedesktop.Platform\t26.08\ti\tflathub\t< 282.8\u{a0}MB\n 6.\t   \torg.example.App\tstable\ti\tflathub\t< 23.4\u{a0}MB\n";
    pub fn take() -> Take { Take { remote: Remote { name: "flathub".into(), user: true }, what: "app/org.example.App/x86_64/stable".into(), base: "org.freedesktop.Platform".into(), parts: PLAN.lines().filter_map(part).map(|p| Part { size: p.load * 3, ..p }).collect() } }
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
