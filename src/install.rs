//! Installing, on a thread of its own: the password, what has to be built, and the part that runs as root.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use bowu_core::ops::Progress;

use crate::aur;
use crate::check::{self, Item, Lock};
use crate::find::{self, Offer};
use crate::pacman::{self, Plan, Trouble, trouble};

const PKEXEC: &str = "/usr/bin/pkexec";
fn helper() -> String { std::env::var("SIMI_ROOT").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| "/usr/lib/simi/simi-root".into()) }

/// What a file was when it was read. Only to say early that it's another one: what's installed goes by its bytes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stamp(u64, u64, u64, i64, i64);
pub fn stamp(f: &File) -> Option<Stamp> { let m = f.metadata().ok()?; Some(Stamp(m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec())) }
pub fn sum(f: &File) -> Option<String> {
    // By its descriptor's own name, for a place in the file of its own.
    let o = Command::new("/usr/bin/sha256sum").arg("/proc/self/fd/0").stdin(f.try_clone().ok()?).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).get(..64).map(str::to_owned))?.filter(|s| crate::check::is_sum(s))
}

/// What was shown, to the last byte.
pub struct Shown { pub file: File, pub stamp: Stamp, pub sum: String, pub name: String, pub version: String }
pub enum Job { File(Shown, Plan), Offer(Box<Offer>) }

#[derive(Clone, PartialEq, Debug)]
pub enum Why { Pacman(Trouble), /** While downloading: the servers have newer versions by now. */ Late, /** Nobody asks for the password. */ NoAgent, /** The file isn't what was shown any more, or the repositories aren't. */ Changed, Build, /** Something flatpak says. */ Flat }
#[derive(Clone, PartialEq, Debug)]
pub enum Doing { Prepare, /** Somebody else is installing something. */ Wait, /** Done, of all if known, and bytes a second. */ Load(u64, Option<u64>, u64), Build, Install, /** Removes what was only needed for building. */ Clean }
#[derive(Clone, PartialEq, Debug)]
pub enum News {
    /** The password was right. */ Begun,
    /** What it's at, how much of everything is done, and whether it can still be stopped. */ Now(Doing, f32, bool),
    /** The version, and whether a script of its or of the system's failed. */ Done(String, bool), /** No password, or stopped: as if nothing had been asked. */ Back, Failed(Why),
}

/// How the window stops it.
#[derive(Default)]
pub struct Stop { pub now: Progress, to: Mutex<Option<ChildStdin>>, /** What asks for the password, while it does. */ asking: AtomicU32 }
impl Stop {
    pub fn stop(&self) {
        self.now.cancel.store(true, Relaxed);
        // SAFETY: a child of ours that isn't collected as long as its number stands here. After the password it's root's and doesn't mind.
        match self.asking.load(Relaxed) { 0 => {} pid => unsafe { libc::kill(pid as i32, libc::SIGTERM); } }
        // While a file is being handed over it's locked, and whoever does that looks for `now`.
        if let Ok(mut t) = self.to.try_lock() && let Some(t) = &mut *t { t.write_all(b"cancel\n").and_then(|()| t.flush()).ok(); }
    }
    /// Waits for this one to have asked, or to be stopped, and gives what it says about it.
    pub fn asks(&self, c: &mut Child) -> String {
        self.asking.store(c.id(), Relaxed);
        // Stopped before the number was there.
        if self.is_on() { self.stop(); }
        let mut e = String::new();
        if let Some(r) = &mut c.stderr { r.read_to_string(&mut e).ok(); }
        self.asking.store(0, Relaxed);
        e
    }
    pub fn is_on(&self) -> bool { self.now.cancel.load(Relaxed) }
}

pub fn logs() -> PathBuf { std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| bowu_core::home().join(".local/state")).join("simi") }
/// Of the last time only. It stays locked for as long as this window's there, and another one takes the next name.
static LOG: Mutex<Option<(File, PathBuf)>> = Mutex::new(None);
pub fn log_file() -> PathBuf { LOG.lock().ok().and_then(|l| l.as_ref().map(|l| l.1.clone())).unwrap_or_else(|| logs().join("install.log")) }
fn free_log(d: &std::path::Path) -> Option<(File, PathBuf)> {
    fs::create_dir_all(d).ok()?;
    let mut own = None;
    for n in 1..=9 {
        let p = d.join(if n == 1 { "install.log".into() } else { format!("install-{n}.log") });
        if own.is_some() && !p.exists() { continue; }
        let Ok(f) = File::options().append(true).create(true).open(&p) else { continue };
        if matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)) { continue; }
        if own.is_none() { own = Some((f, p)); } else { fs::remove_file(&p).ok(); }
    }
    own
}
/// What pacman and makepkg have said last, as it came, and how many lines it's been. That's all the window ever has of it.
static SAID: Mutex<(u64, VecDeque<String>)> = Mutex::new((0, VecDeque::new()));
static TONGUE: OnceLock<crate::tongue::Tongue> = OnceLock::new();
/// How many lines the window shows, and how long they are at most.
const LINES: usize = 3;
const LONG: usize = 200;
/// The last lines in the user's language, if there are others than after `seen`.
pub fn lines(seen: &mut u64) -> Option<Vec<String>> {
    let v: Vec<String> = { let s = SAID.lock().ok()?; if s.0 == *seen { return None; } *seen = s.0; s.1.iter().cloned().collect() };
    let mut v: Vec<String> = v.iter().map(|l| crate::tongue::bare(l)).filter(|l| !l.trim().is_empty()).map(|l| TONGUE.get().map_or(l.clone(), |t| t.say(&l)).chars().take(LONG).collect()).collect();
    v.drain(..v.len().saturating_sub(LINES));
    Some(v)
}

struct Log;
impl Log {
    fn new(flat: bool) -> Self {
        // It takes a moment, and the window hasn't got one.
        TONGUE.get_or_init(|| crate::tongue::Tongue::new(&crate::formats::lang(), flat));
        if let Ok(mut s) = SAID.lock() { s.0 += 1; s.1.clear(); }
        let mut l = LOG.lock().unwrap();
        if l.is_none() { *l = free_log(&logs()); }
        if let Some((f, _)) = &*l { f.set_len(0).ok(); }
        Log
    }
    /// Something pacman or makepkg says.
    fn add(&self, l: &str) {
        self.note(l);
        let Ok(mut s) = SAID.lock() else { return };
        // Questions are answered already, and nobody is to think it waits for them.
        for l in l.lines().filter(|l| !l.trim().is_empty() && !l.trim_end().ends_with("[Y/n]") && !l.trim_end().ends_with("[y/N]")) {
            s.0 += 1;
            // Some may turn out to be nothing but colours.
            if s.1.len() >= LINES * 2 { s.1.pop_front(); }
            s.1.push_back(l.chars().take(4096).collect());
        }
    }
    /// Only for the file.
    fn note(&self, l: &str) { if let Ok(mut f) = LOG.lock() && let Some((f, _)) = &mut *f { writeln!(f, "{l}").ok(); } }
}

/// `left`: the user wants to go on although the last time was cut off. What comes of it is also what the thread returns, for when the window's gone.
pub fn start(job: Job, left: bool, stop: Arc<Stop>, tell: impl Fn(News) + Send + Sync + 'static) -> std::thread::JoinHandle<News> {
    std::thread::spawn(move || {
        let log = Log::new(matches!(&job, Job::Offer(o) if o.flat.is_some()));
        let r = run(&job, left, &stop, &log, &tell);
        *stop.to.lock().unwrap() = None;
        let n = match r { Ok((v, bad)) => News::Done(v, bad), Err(End::Back) => News::Back, Err(End::Why(w)) => { log.note(&format!("==> {w:?}")); News::Failed(w) } };
        tell(n.clone());
        n
    })
}

enum End { Back, Why(Why) }
impl From<Trouble> for End { fn from(t: Trouble) -> Self { End::Why(Why::Pacman(t)) } }
type R<T> = Result<T, End>;
/// Part of the bar.
type Span = (f32, f32);
fn along((a, b): Span, k: f32) -> f32 { a + (b - a) * k.clamp(0.0, 1.0) }

fn run(job: &Job, left: bool, stop: &Stop, log: &Log, tell: &(dyn Fn(News) + Sync)) -> R<(String, bool)> {
    if let Job::Offer(o) = job && let Some(t) = &o.flat { return crate::flat::install(t, &o.name, stop, &|l, shown| if shown { log.add(l) } else { log.note(l) }, tell).map(|v| (v, false)).map_err(|w| w.map_or(End::Back, End::Why)); }
    match check::lock() { Lock::Busy => return Err(Trouble::Locked.into()), Lock::Left if !left => return Err(Trouble::Left.into()), _ => {} }
    let mut root = Root::new(left, stop, log, tell)?;
    tell(News::Begun);
    match job {
        Job::File(s, plan) => {
            if stamp(&s.file) != Some(s.stamp) { return Err(End::Why(Why::Changed)); }
            let far = plan.items.iter().any(|i| i.repo != "local");
            let bad = root.put(&[Sent { file: &s.file, size: s.stamp.2, sum: &s.sum, name: &s.name, version: &s.version }], &plan.items, &[], if far { FAR } else { [(0.0, 0.3), (0.3, 0.3), (0.3, 1.0)] })?;
            Ok((s.version.clone(), bad))
        }
        Job::Offer(o) if o.recipes.is_empty() => { let bad = root.get(o, false, [(0.0, 0.75), (0.75, 1.0)])?; Ok((o.version.clone(), bad)) }
        Job::Offer(o) => {
            // What was built already, but couldn't be installed.
            let mut built = o.built.lock().unwrap();
            let kept = built.len() == o.recipes.len() && o.near.is_empty();
            let mut at = 0.02;
            if !kept && !o.targets.is_empty() { root.get(o, true, [(0.02, 0.12), (0.12, 0.2)])?; at = 0.2; }
            let each = (0.85 - at) / o.recipes.len() as f32;
            for (i, r) in o.recipes.iter().enumerate().skip(built.len()) {
                let at = at + each * i as f32;
                let part = Mutex::new(at);
                let before: Vec<(&aur::Recipe, &aur::Room)> = o.recipes.iter().zip(built.iter()).collect();
                let b = aur::build(r, &r.allowed(&o.makers), &before, &stop.now, &|s| {
                    let mut p = part.lock().unwrap();
                    let d = match s { aur::Step::From(name, url) => { log.note(&format!("==> {url}")); return log.add(&format!("  -> Downloading {name}...")); } aur::Step::Load(n, all, v) => { *p = p.max(all.map_or(at, |a| along((at, at + each * 0.7), n as f32 / a.max(1) as f32))); Doing::Load(n, all, v) } aur::Step::Build => { *p = at + each * 0.75; Doing::Build } };
                    tell(News::Now(d, *p, true));
                }, &|l| log.add(l));
                built.push(b.map_err(|t| if stop.is_on() { End::Back } else { End::Why(match t { Trouble::Other(_) => Why::Build, t => Why::Pacman(t) }) })?);
            }
            let made: Vec<&aur::Built> = built.iter().flat_map(|b| &b.1).collect();
            let plan: Vec<Item> = if !kept { made.iter().map(|b| Item { repo: "local".into(), name: b.name.clone(), version: b.version.clone() }).collect() } else {
                // What it runs with was removed again.
                let l = pacman::locals();
                let p = pacman::plan_files(&made.iter().map(|b| &b.file).collect::<Vec<_>>(), &l)?;
                if let Some(t) = find::but(&p, &made.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), &l) { return Err(t.into()); }
                p.items
            };
            let bad = root.put(&made.iter().map(|b| Sent { file: &b.file, size: b.size, sum: &b.sum, name: &b.name, version: &b.version }).collect::<Vec<_>>(), &plan, &o.near, if kept { FAR } else { [(0.85, 0.9), (0.9, 0.9), (0.9, 1.0)] })?;
            let version = made.iter().find(|b| b.name == o.name).map_or(o.version.clone(), |b| b.version.clone());
            built.clear();
            Ok((version, bad))
        }
    }
}

/// Of the bar: handing it over, downloading, writing.
const FAR: [Span; 3] = [(0.0, 0.1), (0.1, 0.7), (0.7, 1.0)];
fn line(i: &Item) -> String { format!("{} {} {}", i.repo, i.name, i.version) }
struct Sent<'a> { file: &'a File, size: u64, sum: &'a str, name: &'a str, version: &'a str }
/// The part that runs as root, for as long as this one needs it.
struct Root<'a> { child: Child, from: BufReader<std::process::ChildStdout>, /** The old lock may go. */ left: bool, /** There'll be something to remove at the end. */ cleans: bool, stop: &'a Stop, log: &'a Log, tell: &'a (dyn Fn(News) + Sync) }

impl<'a> Root<'a> {
    fn new(left: bool, stop: &'a Stop, log: &'a Log, tell: &'a (dyn Fn(News) + Sync)) -> R<Self> {
        let other = |e: std::io::Error| End::Why(Why::Pacman(Trouble::Other(format!("pkexec：{e}"))));
        let mut c = Command::new(PKEXEC).args(["--disable-internal-agent", &helper()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(other)?;
        stop.asking.store(c.id(), Relaxed);
        // Stopped before the number was there.
        if stop.is_on() { stop.stop(); }
        let (to, mut from, mut err) = (c.stdin.take(), BufReader::new(c.stdout.take().unwrap()), c.stderr.take().unwrap());
        let mut l = String::new();
        from.read_line(&mut l).ok();
        if l.trim() != "ready" {
            let mut e = String::new();
            err.read_to_string(&mut e).ok();
            stop.asking.store(0, Relaxed);
            let code = c.wait().ok().and_then(|s| s.code());
            log.note(&e);
            return Err(if e.contains("No authentication agent") || e.contains("No session for") { End::Why(Why::NoAgent) }
                // Refused or closed. The one that asked has said so already.
                else if code == Some(126) || e.contains("Not authorized") || e.contains("dismissed") || stop.is_on() { End::Back }
                else { End::Why(Why::Pacman(Trouble::Other(crate::formats::clean(e.lines().next().unwrap_or("pkexec"))))) });
        }
        stop.asking.store(0, Relaxed);
        // Whatever it complains about later.
        std::thread::spawn(move || { let mut b = [0u8; 4096]; while err.read(&mut b).is_ok_and(|n| n > 0) {} });
        *stop.to.lock().unwrap() = to;
        Ok(Root { child: c, from, left, cleans: false, stop, log, tell })
    }

    fn head(&self, kind: &str) -> String { format!("{kind}\n{}", if self.left { "left\n" } else { "" }) }
    /// Whether a script failed.
    fn get(&mut self, o: &Offer, aside: bool, spans: [Span; 2]) -> R<bool> {
        self.cleans |= aside;
        let mut s = self.head(if aside { "get aside" } else { "get" });
        for i in o.plan.items.iter().filter(|i| o.targets.contains(&format!("{}/{}", i.repo, i.name))) { s += &format!("want {}\n", line(i)); }
        for i in &o.plan.items { s += &format!("plan {}\n", line(i)); }
        self.send(&(s + "go\n"), &[], (0.0, 0.0))?;
        self.wait([spans[0], spans[1]], o.plan.items.len())
    }
    /// `keep` was installed before for building, but stays.
    fn put(&mut self, files: &[Sent], plan: &[Item], keep: &[String], spans: [Span; 3]) -> R<bool> {
        let mut s = self.head("put");
        for k in keep { s += &format!("keep {k}\n"); }
        for f in files { s += &format!("file {} {} {} {}\n", f.size, f.sum, f.name, f.version); }
        for i in plan { s += &format!("plan {}\n", line(i)); }
        self.send(&(s + "go\n"), files, spans[0])?;
        self.wait([spans[1], spans[2]], plan.len())
    }
    fn send(&mut self, head: &str, files: &[Sent], span: Span) -> R<()> {
        self.log.note(head.trim_end());
        let mut lock = self.stop.to.lock().unwrap();
        let Some(to) = &mut *lock else { return Err(End::Back) };
        if self.stop.is_on() { return Err(End::Back); }
        // If it's gone, why shows in what it said last.
        if to.write_all(head.as_bytes()).is_err() { return Ok(()); }
        let all: u64 = files.iter().map(|f| f.size).sum();
        let (mut done, mut b, mut last) = (0u64, vec![0u8; 1 << 18], Instant::now());
        for f in files {
            let mut at = 0;
            while at < f.size {
                if self.stop.is_on() { *lock = None; return Err(End::Back); }
                let n = b.len().min((f.size - at) as usize);
                let n = f.file.read_at(&mut b[..n], at).unwrap_or(0);
                // It got shorter.
                if n == 0 { *lock = None; return Err(End::Why(Why::Changed)); }
                if to.write_all(&b[..n]).is_err() { return Ok(()); }
                at += n as u64;
                done += n as u64;
                if last.elapsed().as_millis() > 100 { last = Instant::now(); (self.tell)(News::Now(Doing::Prepare, along(span, done as f32 / all as f32), true)); }
            }
        }
        to.flush().ok();
        Ok(())
    }

    /// Until the job's over. `n` packages are installed. Whether a script failed.
    fn wait(&mut self, [load, write]: [Span; 2], n: usize) -> R<bool> {
        let (mut said, mut l, mut after) = (String::new(), String::new(), false);
        let (mut last, mut now, mut part, mut speed, mut safe, mut loads) = ((Instant::now(), 0u64), 0, load.0, 0u64, true, false);
        loop {
            l.clear();
            if self.from.read_line(&mut l).unwrap_or(0) == 0 { return Err(Trouble::Other("simi-root".into()).into()); }
            let (k, v) = l.trim_end().split_once(' ').unwrap_or((l.trim_end(), ""));
            match k {
                // pacman is content with either.
                "done" => return if gaps(&said).iter().all(|n| pacman::is_whole(n) && pacman::is_sound(n)) { Ok(said.contains("command failed to execute correctly")) } else { Err(Trouble::Write.into()) },
                "stopped" => return Err(End::Back),
                "fail" => return Err(match v.split(' ').next().unwrap_or("") {
                    "changed" | "sum" => End::Why(Why::Changed),
                    "space" => Trouble::Space.into(), "locked" => Trouble::Locked.into(), "left" => Trouble::Left.into(),
                    _ => match trouble(&said) { Trouble::Old if loads && safe => End::Why(Why::Late), Trouble::Other(s) if s.is_empty() => Trouble::Other(v.into()).into(), t => t.into() },
                }),
                "say" => {
                    let v = &crate::formats::clean(&v.replace("\u{1b}[?25h", ""));
                    self.log.add(v);
                    said += v;
                    said.push('\n');
                    if safe { continue; }
                    if ["installing ", "upgrading ", "reinstalling ", "downgrading "].iter().any(|w| v.starts_with(w)) && v.ends_with("...") { part = part.max(along(write, now as f32 / n.max(1) as f32 * 0.7)); now += 1; }
                    else if v.starts_with(":: Running post-transaction hooks") { after = true; part = part.max(along(write, 0.7)); }
                    // Those before it write nothing yet. Each says so when it begins.
                    else if after && let Some((i, all)) = v.strip_prefix('(').and_then(|v| v.split_once(')')).and_then(|v| v.0.split_once('/')).and_then(|(i, n)| Some((i.trim().parse::<f32>().ok()?, n.parse::<f32>().ok()?))) { part = part.max(along(write, 0.7 + 0.3 * (i - 1.0) / all.max(1.0))); }
                    else { continue; }
                    (self.tell)(News::Now(Doing::Install, part, false));
                }
                "load" => {
                    loads = true;
                    let Some((have, all)) = v.split_once(' ').and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))) else { continue };
                    let t = last.0.elapsed().as_secs_f64();
                    if t > 0.4 { let v = (have.saturating_sub(last.1) as f64 / t) as u64; speed = if speed == 0 { v } else { (speed * 3 + v) / 4 }; last = (Instant::now(), have); }
                    part = part.max(along(load, have as f32 / all.max(1) as f32));
                    (self.tell)(News::Now(Doing::Load(have, Some(all), speed), part, true));
                }
                // Then it starts all over, and what it said before is of no use.
                "wait" => { said.clear(); (now, after) = (0, false); safe = true; (self.tell)(News::Now(Doing::Wait, part, true)); }
                "write" => { safe = false; part = part.max(write.0); (self.tell)(News::Now(Doing::Install, part, false)); }
                _ => {}
            }
        }
    }
}
/// The packages pacman warned about while it wrote them, which can be nothing or a missing file.
fn gaps(said: &str) -> Vec<&str> {
    let (mut now, mut v) = ("", vec![]);
    for l in said.lines() {
        if let Some((_, n)) = l.strip_suffix("...").and_then(|l| l.split_once("ing ")).filter(|x| !x.1.contains(' ')) { now = n; }
        if l.contains("warning given when extracting") && !now.is_empty() && v.last() != Some(&now) { v.push(now); }
    }
    v
}
impl Drop for Root<'_> {
    fn drop(&mut self) {
        // It ends once its input does, and removes what was only there for building.
        *self.stop.to.lock().unwrap() = None;
        if self.cleans { (self.tell)(News::Now(Doing::Clean, 0.0, false)); }
        let mut l = String::new();
        while self.from.read_line(&mut l).is_ok_and(|n| n > 0) { if let Some(l) = l.strip_prefix("say ") { self.log.note(&crate::formats::clean(l)); } l.clear(); }
        self.child.wait().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_wasnt_written() {
        assert_eq!(gaps("installing a...\ninstalling b...\nwarning: warning given when extracting /usr/b (Can't create '/usr/b')\nwarning: warning given when extracting /usr/c (x)\nupgrading c...\n:: Running post-transaction hooks..."), ["b"]);
        assert!(gaps("loading package files...\ninstalling a...\n").is_empty());
    }
    #[test]
    fn the_last_lines() {
        // Nothing of it goes into a file, as there's none.
        let mut seen = 0;
        Log.add("resolving dependencies...\n\n:: Proceed with installation? [Y/n] \n");
        assert_eq!(lines(&mut seen).unwrap(), ["resolving dependencies..."]);
        assert!(lines(&mut seen).is_none());
        for i in 0..5000 { Log.add(&format!("\u{1b}[1m{i}\u{1b}[0m {}", "x".repeat(9000))); }
        Log.add("\u{1b}[0m");
        let v = lines(&mut seen).unwrap();
        assert!(v.len() == LINES && v[2].starts_with("4999 xx") && v.iter().all(|l| l.chars().count() == LONG) && SAID.lock().unwrap().1.len() <= LINES * 2, "{v:?}");
    }
    #[test]
    fn a_log_for_each_window() {
        let d = tempfile::tempdir().unwrap();
        let name = |l: &Option<(File, PathBuf)>| l.as_ref().unwrap().1.file_name().unwrap().to_string_lossy().into_owned();
        let a = free_log(d.path());
        (&a.as_ref().unwrap().0).write_all(b"one\n").unwrap();
        let b = free_log(d.path());
        assert_eq!((name(&a), name(&b)), ("install.log".into(), "install-2.log".into()));
        assert_eq!(fs::read_to_string(&a.as_ref().unwrap().1).unwrap(), "one\n");
        drop((a, b));
        // Only the last one's is kept.
        // A program that another test starts has it too for a moment.
        for _ in 0..100 { if name(&free_log(d.path())) == "install.log" { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        assert_eq!(name(&free_log(d.path())), "install.log");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }
}
