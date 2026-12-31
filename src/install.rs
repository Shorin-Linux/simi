//! Installing, on a thread of its own: the password, what has to be built, and the part that runs as root.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use qingqi::process::Progress;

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
pub enum Why { Pacman(Trouble), /** While downloading: the servers have newer versions by now. */ Late, /** Nobody asks for the password. */ NoAgent, /** The file isn't what was shown any more, or the repositories aren't. */ Changed, Build, /** Something flatpak says. */ Flat, /** What there is to say about it, as it's shown. */ Say(String), /** The same, and trying once more wouldn't help. */ Never(String), /** What was built isn't quite as its recipe says, and the user has to know: how, and what would have to go for it. */ Odd(Vec<aur::Odd>, Vec<Item>) }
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

pub fn logs() -> PathBuf { std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| qingqi::home().join(".local/state")).join("simi") }
/// Under which name there's one for somebody, and how many of them there may be at once.
struct Shelf { name: &'static str, most: u32 }
const OWN: Shelf = Shelf { name: "install", most: 9 };
const JOBS: Shelf = Shelf { name: "job", most: 99 };
/// A file for a log that nobody else has. What others have left behind goes.
fn free_log(d: &std::path::Path, s: &Shelf) -> Option<(File, PathBuf)> {
    fs::create_dir_all(d).ok()?;
    let mut own = None;
    for n in 1..=s.most {
        let p = d.join(if n == 1 { format!("{}.log", s.name) } else { format!("{}-{n}.log", s.name) });
        if own.is_some() && !p.exists() { continue; }
        let Ok(f) = File::options().append(true).create(true).open(&p) else { continue };
        if matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)) { continue; }
        if own.is_none() { own = Some((f, p)); } else { fs::remove_file(&p).ok(); }
    }
    own
}
/// How much of a log is kept at most.
const LARGEST: u64 = if cfg!(test) { 4 << 10 } else { 16 << 20 };
/// How many lines the window shows, how many 软件管理 has for its own, which may be high, and how long they are at most.
const LINES: usize = 3;
pub const MANY: usize = 120;
const LONG: usize = 200;
/// What's said in the user's language, by pacman and makepkg and by flatpak. It takes a moment, and the window hasn't got one.
fn tongue(flat: bool) -> &'static crate::tongue::Tongue {
    static T: [OnceLock<crate::tongue::Tongue>; 2] = [OnceLock::new(), OnceLock::new()];
    T[usize::from(flat)].get_or_init(|| crate::tongue::Tongue::new(&crate::formats::lang(), flat))
}

/// What pacman, makepkg and flatpak have said about one job. All of it is in a file, which stays locked for as long as this is there. The window only ever has the last lines.
#[derive(Default)]
pub struct Log { /** More of it than the installer shows. */ long: bool, file: Mutex<Option<(File, PathBuf)>>, /** How much is in it. */ size: AtomicU64, /** As it came, and how many lines it's been. */ said: Mutex<(u64, VecDeque<String>)>, tongue: Mutex<Option<&'static crate::tongue::Tongue>> }
/// The installer's, of the last time only.
static LOG: OnceLock<Log> = OnceLock::new();
pub fn log_file() -> PathBuf { LOG.get().and_then(Log::path).unwrap_or_else(|| logs().join("install.log")) }
pub fn lines(seen: &mut u64) -> Option<Vec<String>> { LOG.get()?.lines(seen) }

impl Log {
    /// For one job of several.
    pub fn new(flat: bool) -> Self { let l = Log { long: true, ..Log::default() }; l.begin(flat, &JOBS); l }
    fn begin(&self, flat: bool, s: &Shelf) {
        *self.tongue.lock().unwrap() = Some(tongue(flat));
        if let Ok(mut s) = self.said.lock() { s.0 += 1; s.1.clear(); }
        let mut l = self.file.lock().unwrap();
        if l.is_none() { *l = free_log(&logs(), s); }
        if let Some((f, _)) = &*l { f.set_len(0).ok(); }
        self.size.store(0, Relaxed);
    }
    pub fn path(&self) -> Option<PathBuf> { self.file.lock().ok()?.as_ref().map(|l| l.1.clone()) }
    /// The last lines in the user's language, if there are others than after `seen`.
    pub fn lines(&self, seen: &mut u64) -> Option<Vec<String>> {
        let mut v = self.since(seen, true)?;
        v.drain(..v.len().saturating_sub(LINES));
        Some(v)
    }
    /// Only those that have come after `seen`, if there are any.
    pub fn new_lines(&self, seen: &mut u64) -> Option<Vec<String>> { self.since(seen, false).filter(|v| !v.is_empty()) }
    fn since(&self, seen: &mut u64, all: bool) -> Option<Vec<String>> {
        let v: Vec<String> = { let s = self.said.lock().ok()?; if s.0 == *seen { return None; } let new = usize::try_from(s.0 - *seen).unwrap_or(usize::MAX); *seen = s.0; s.1.iter().skip(if all { 0 } else { s.1.len().saturating_sub(new) }).cloned().collect() };
        let tongue = *self.tongue.lock().ok()?;
        Some(v.iter().map(|l| crate::tongue::bare(l)).filter(|l| !l.trim().is_empty()).map(|l| tongue.map_or(l.clone(), |t| t.say(&l)).chars().take(LONG).collect()).collect())
    }
    /// Something pacman or makepkg says.
    pub fn add(&self, l: &str) {
        self.note(l);
        let Ok(mut s) = self.said.lock() else { return };
        // Questions are answered already, and nobody is to think it waits for them.
        // What comes after one may be in the same line.
        for l in l.lines().map(|l| ["[Y/n]", "[y/N]"].iter().filter_map(|q| Some(l.rsplit_once(q)?.1.trim_start())).min_by_key(|l| l.len()).unwrap_or(l)).filter(|l| !l.trim().is_empty()) {
            s.0 += 1;
            // Some may turn out to be nothing but colours.
            if s.1.len() >= if self.long { MANY } else { LINES * 2 } { s.1.pop_front(); }
            s.1.push_back(l.chars().take(4096).collect());
        }
    }
    /// Only for the file.
    pub fn note(&self, l: &str) {
        let Ok(mut f) = self.file.lock() else { return };
        let Some((f, p)) = &mut *f else { return };
        writeln!(f, "{l}").ok();
        // How something ended says more than how it began, and some never end.
        if self.size.fetch_add(l.len() as u64 + 1, Relaxed) <= LARGEST { return; }
        let mut b = vec![];
        let end = File::open(p).and_then(|mut f| { f.seek(io::SeekFrom::End(-(LARGEST as i64) / 2))?; f.read_to_end(&mut b) });
        let from = end.map_or(b.len(), |_| b.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1));
        f.set_len(0).and_then(|()| f.write_all(&b[from..])).ok();
        self.size.store((b.len() - from) as u64, Relaxed);
    }
}

/// `left`: the user wants to go on although the last time was cut off. What comes of it is also what the thread returns, for when the window's gone.
pub fn start(job: Job, left: bool, stop: Arc<Stop>, tell: impl Fn(News) + Send + Sync + 'static) -> std::thread::JoinHandle<News> {
    std::thread::spawn(move || {
        let log = LOG.get_or_init(Log::default);
        log.begin(matches!(&job, Job::Offer(o) if o.flat.is_some()), &OWN);
        let r = run(&job, left, &Way { stop: &stop, log, tell: &tell });
        let n = match r { Ok((v, bad)) => News::Done(v, bad), Err(End::Back) => News::Back, Err(End::Why(w)) => { log.note(&format!("==> {w:?}")); News::Failed(w) } };
        tell(n.clone());
        n
    })
}

/// What comes of a job that isn't done: nothing, as it was stopped or not allowed, or a reason.
#[derive(Debug)]
pub enum End { Back, Why(Why) }
impl From<Trouble> for End { fn from(t: Trouble) -> Self { End::Why(Why::Pacman(t)) } }
pub type R<T> = Result<T, End>;
/// Part of the bar.
pub type Span = (f32, f32);
pub fn along((a, b): Span, k: f32) -> f32 { a + (b - a) * k.clamp(0.0, 1.0) }

/// Whom one job is for: who may stop it, where it's written down, and who's told.
pub struct Way<'a> { pub stop: &'a Stop, pub log: &'a Log, pub tell: &'a (dyn Fn(News) + Sync) }

fn run(job: &Job, left: bool, w: &Way) -> R<(String, bool)> {
    let Way { stop, log, tell } = *w;
    if let Job::Offer(o) = job && let Some(t) = &o.flat { return crate::flat::install(t, &o.name, stop, &|l, shown| if shown { log.add(l) } else { log.note(l) }, tell).map(|v| (v, false)).map_err(|w| w.map_or(End::Back, End::Why)); }
    match check::lock() { Lock::Busy => return Err(Trouble::Locked.into()), Lock::Left if !left => return Err(Trouble::Left.into()), _ => {} }
    let mut root = Root::new("install", left, w)?;
    tell(News::Begun);
    let r = with(&mut root, job, w);
    root.end(w);
    r
}
fn with(root: &mut Root, job: &Job, w: &Way) -> R<(String, bool)> {
    let Way { stop, log, tell } = *w;
    match job {
        Job::File(s, plan) => {
            if stamp(&s.file) != Some(s.stamp) { return Err(End::Why(Why::Changed)); }
            let far = plan.items.iter().any(|i| i.repo != "local");
            let bad = root.put(w, &[Sent { file: &s.file, size: s.stamp.2, sum: &s.sum, name: &s.name, version: &s.version }], &Put { plan: &plan.items, ..Default::default() }, if far { FAR } else { [(0.0, 0.3), (0.3, 0.3), (0.3, 1.0)] })?;
            Ok((s.version.clone(), bad))
        }
        Job::Offer(o) if o.recipes.is_empty() => { let bad = root.get(w, &o.wanted(), &o.plan.items, &[], false, [(0.0, 0.75), (0.75, 1.0)])?; Ok((o.version.clone(), bad)) }
        Job::Offer(o) => {
            // What was built already, but couldn't be installed.
            let mut built = o.built.lock().unwrap();
            let kept = built.len() == o.recipes.len() && o.near.is_empty();
            let mut at = 0.02;
            if !kept {
                // Another window may have removed its tools since this was looked up.
                let v = o.lacks(&pacman::locals())?;
                if !v.is_empty() { root.get(w, &v, &v, &[], true, [(0.02, 0.12), (0.12, 0.2)])?; at = 0.2; }
            }
            let each = (0.85 - at) / o.recipes.len() as f32;
            for (i, r) in o.recipes.iter().enumerate().skip(built.len()) {
                let at = at + each * i as f32;
                let part = Mutex::new(at);
                let before = aur::before(&o.recipes, &built);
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
            let bad = root.put(w, &made.iter().map(|b| Sent::of(b)).collect::<Vec<_>>(), &Put { plan: &plan, keep: &o.near, ..Default::default() }, if kept { FAR } else { [(0.85, 0.9), (0.9, 0.9), (0.9, 1.0)] })?;
            let version = made.iter().find(|b| b.name == o.name).map_or(o.version.clone(), |b| b.version.clone());
            built.clear();
            Ok((version, bad))
        }
    }
}

/// Of the bar: handing it over, downloading, writing.
pub const FAR: [Span; 3] = [(0.0, 0.1), (0.1, 0.7), (0.7, 1.0)];
fn lines_of(what: &str, v: &[Item]) -> String { v.iter().map(|i| format!("{what} {} {} {}\n", i.repo, i.name, i.version)).collect() }
pub struct Sent<'a> { pub file: &'a File, pub size: u64, pub sum: &'a str, pub name: &'a str, pub version: &'a str }
impl<'a> Sent<'a> { pub fn of(b: &'a aur::Built) -> Self { Sent { file: &b.file, size: b.size, sum: &b.sum, name: &b.name, version: &b.version } } }
/// What there is to say about packages that are handed over.
#[derive(Default)]
pub struct Put<'a> { /** All that will be installed. */ pub plan: &'a [Item], /** Installed before for building, but these stay. */ pub keep: &'a [String], /** Installed ones that go for it, as the user has agreed to. */ pub gone: &'a [Item], /** Those that are only there for others. */ pub deps: &'a [String] }
/// The part that runs as root, for as long as it's needed: for one job, or for one after another without another password.
pub struct Root { child: Child, from: BufReader<std::process::ChildStdout>, /** While no job has it. */ to: Option<ChildStdin>, /** The old lock may go. */ pub left: bool, /** All that pacman has said during the last job. */ pub said: String }

impl Root {
    /// `what` it may do: "install", or "manage" for everything.
    pub fn new(what: &str, left: bool, w: &Way) -> R<Self> {
        let Way { stop, log, tell } = *w;
        let other = |e: std::io::Error| End::Why(Why::Pacman(Trouble::Other(qingqi::lang::about("pkexec", e))));
        let mut c = Command::new(PKEXEC).args(["--disable-internal-agent", &helper(), what]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(other)?;
        *stop.to.lock().unwrap() = c.stdin.take();
        stop.asking.store(c.id(), Relaxed);
        // Stopped before the number was there.
        if stop.is_on() { stop.stop(); }
        let (mut from, mut err) = (BufReader::new(c.stdout.take().unwrap()), c.stderr.take().unwrap());
        let mut l = String::new();
        from.read_line(&mut l).ok();
        // Another one is just removing what it had only installed for building.
        if l.trim() == "wait" { tell(News::Begun); tell(News::Now(Doing::Wait, 0.0, true)); l.clear(); from.read_line(&mut l).ok(); }
        let to = stop.to.lock().unwrap().take();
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
        Ok(Root { child: c, from, to, left, said: String::new() })
    }
    /// Whether it could take another job.
    pub fn is_there(&mut self) -> bool { self.to.is_some() && matches!(self.child.try_wait(), Ok(None)) }
    /// Lets it go: it ends once its input does, and removes what was only there for building, unless somebody else is still building something.
    pub fn end(mut self, w: &Way) { self.over(&|l| if l == "clean" { (w.tell)(News::Now(Doing::Clean, 0.0, false)); } else if let Some(l) = l.strip_prefix("say ") { w.log.note(&crate::formats::clean(l)); }); }
    fn over(&mut self, heard: &dyn Fn(&str)) {
        self.to = None;
        let mut l = String::new();
        while self.from.read_line(&mut l).is_ok_and(|n| n > 0) { heard(l.trim_end()); l.clear(); }
        self.child.wait().ok();
    }

    fn head(&self, kind: &str) -> String { format!("{kind}\n{}", if self.left { "left\n" } else { "" }) }
    /// Whether a script failed.
    pub fn get(&mut self, w: &Way, want: &[Item], plan: &[Item], gone: &[Item], aside: bool, [load, write]: [Span; 2]) -> R<bool> {
        let s = self.head(if aside { "get aside" } else { "get" }) + &lines_of("want", want) + &lines_of("gone", gone) + &lines_of("plan", plan);
        self.job(w, &s, &[], [(0.0, 0.0), load, write], plan.len())
    }
    pub fn put(&mut self, w: &Way, files: &[Sent], p: &Put, spans: [Span; 3]) -> R<bool> {
        let mut s = self.head("put");
        for k in p.keep { s += &format!("keep {k}\n"); }
        for f in files { s += &format!("file {} {} {} {}\n", f.size, f.sum, f.name, f.version); }
        for d in p.deps { s += &format!("dep {d}\n"); }
        self.job(w, &(s + &lines_of("gone", p.gone) + &lines_of("plan", p.plan)), files, spans, p.plan.len())
    }
    /// Removes these, and with them all of `plan`.
    pub fn drop(&mut self, w: &Way, want: &[Item], plan: &[Item]) -> R<bool> {
        let s = self.head("drop") + &lines_of("want", want) + &lines_of("plan", plan);
        self.job(w, &s, &[], [(0.0, 0.0), (0.0, 0.0), (0.0, 1.0)], plan.len())
    }
    /// Updates all that the repositories have, which is to be exactly this, with those that go for it. The first span is for fetching the lists.
    pub fn renew(&mut self, w: &Way, plan: &[Item], gone: &[Item], spans: [Span; 2]) -> R<bool> {
        let s = self.head("renew") + &lines_of("gone", gone) + &lines_of("plan", plan);
        self.job(w, &s, &[], [(0.0, 0.0), spans[0], spans[1]], plan.len())
    }
    /// While it's at it, whoever may stop the job can talk to it.
    fn job(&mut self, w: &Way, head: &str, files: &[Sent], [sent, load, write]: [Span; 3], n: usize) -> R<bool> {
        *w.stop.to.lock().unwrap() = self.to.take();
        let mut said = String::new();
        let r = self.send(w, &format!("{head}go\n"), files, sent).and_then(|()| self.wait(w, [load, write], n, &mut said));
        self.said = said;
        self.to = w.stop.to.lock().unwrap().take();
        r
    }
    fn send(&mut self, w: &Way, head: &str, files: &[Sent], span: Span) -> R<()> {
        w.log.note(head.trim_end());
        let mut lock = w.stop.to.lock().unwrap();
        let Some(to) = &mut *lock else { return Err(End::Back) };
        if w.stop.is_on() { return Err(End::Back); }
        // If it's gone, why shows in what it said last.
        if to.write_all(head.as_bytes()).is_err() { return Ok(()); }
        let all: u64 = files.iter().map(|f| f.size).sum();
        let (mut done, mut b, mut last, mut short) = (0u64, vec![0u8; 1 << 18], Instant::now(), false);
        for f in files {
            let mut at = 0;
            while at < f.size {
                let n = b.len().min((f.size - at) as usize);
                // Stopped, or it got shorter. The rest is nothing but zeros then, which can't have the right sum: so nothing comes of it, and the next job is still told apart from this one.
                let n = if short || w.stop.is_on() { 0 } else { f.file.read_at(&mut b[..n], at).unwrap_or(0) };
                let n = if n > 0 { n } else { if !short { b.fill(0); } short = true; b.len().min((f.size - at) as usize) };
                if to.write_all(&b[..n]).is_err() { return Ok(()); }
                at += n as u64;
                done += n as u64;
                if last.elapsed().as_millis() > 100 { last = Instant::now(); (w.tell)(News::Now(Doing::Prepare, along(span, done as f32 / all as f32), true)); }
            }
        }
        to.flush().ok();
        Ok(())
    }

    /// Until the job's over. `n` packages are installed. Whether a script failed.
    fn wait(&mut self, w: &Way, [load, write]: [Span; 2], n: usize, said: &mut String) -> R<bool> {
        let (mut l, mut after) = (String::new(), false);
        let (mut last, mut now, mut part, mut speed, mut safe, mut loads) = ((Instant::now(), 0u64), 0, load.0, 0u64, true, false);
        loop {
            l.clear();
            if self.from.read_line(&mut l).unwrap_or(0) == 0 { return Err(Trouble::Other("simi-root".into()).into()); }
            let (k, v) = l.trim_end().split_once(' ').unwrap_or((l.trim_end(), ""));
            match k {
                // pacman is content with either.
                "done" => return if gaps(said).iter().all(|n| pacman::is_whole(n) && pacman::is_sound(n)) { Ok(said.contains("command failed to execute correctly")) } else { Err(Trouble::Write.into()) },
                "stopped" => return Err(End::Back),
                // Whatever it is, it was wanted.
                "fail" if w.stop.is_on() && safe => return Err(End::Back),
                "fail" => return Err(match v.split(' ').next().unwrap_or("") {
                    "changed" | "sum" => End::Why(Why::Changed),
                    "space" => Trouble::Space.into(), "locked" => Trouble::Locked.into(), "left" => Trouble::Left.into(),
                    _ => match trouble(said) { Trouble::Old if loads && safe => End::Why(Why::Late), Trouble::Other(s) if s.is_empty() => Trouble::Other(v.into()).into(), t => t.into() },
                }),
                "say" => {
                    let v = &crate::formats::clean(&v.replace("\u{1b}[?25h", ""));
                    w.log.add(v);
                    *said += v;
                    said.push('\n');
                    if safe { continue; }
                    if ["installing ", "upgrading ", "reinstalling ", "downgrading ", "removing "].iter().any(|w| v.starts_with(w)) && v.ends_with("...") { part = part.max(along(write, now as f32 / n.max(1) as f32 * 0.7)); now += 1; }
                    else if v.starts_with(":: Running post-transaction hooks") { after = true; part = part.max(along(write, 0.7)); }
                    // Those before it write nothing yet. Each says so when it begins.
                    else if after && let Some((i, all)) = v.strip_prefix('(').and_then(|v| v.split_once(')')).and_then(|v| v.0.split_once('/')).and_then(|(i, n)| Some((i.trim().parse::<f32>().ok()?, n.parse::<f32>().ok()?))) { part = part.max(along(write, 0.7 + 0.3 * (i - 1.0) / all.max(1.0))); }
                    else { continue; }
                    (w.tell)(News::Now(Doing::Install, part, false));
                }
                "load" => {
                    loads = true;
                    let Some((have, all)) = v.split_once(' ').and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))) else { continue };
                    let t = last.0.elapsed().as_secs_f64();
                    if t > 0.4 { let v = (have.saturating_sub(last.1) as f64 / t) as u64; speed = if speed == 0 { v } else { (speed * 3 + v) / 4 }; last = (Instant::now(), have); }
                    part = part.max(along(load, have as f32 / all.max(1) as f32));
                    (w.tell)(News::Now(Doing::Load(have, Some(all), speed), part, true));
                }
                // Then it starts all over, and what it said before is of no use.
                "wait" => { said.clear(); (now, after) = (0, false); safe = true; (w.tell)(News::Now(Doing::Wait, part, true)); }
                "write" => { safe = false; part = part.max(write.0); (w.tell)(News::Now(Doing::Install, part, false)); }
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
impl Drop for Root { fn drop(&mut self) { if self.to.is_some() { self.over(&|_| {}); } else { self.child.wait().ok(); } } }

/// Tests that install something take turns, as only the last simi-root to end removes what was there for building.
#[cfg(test)]
pub fn turn() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    assert!(std::env::var_os("SIMI_BOX").is_some(), "only in a system made for that");
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_wasnt_written() {
        assert_eq!(gaps("installing a...\ninstalling b...\nwarning: warning given when extracting /usr/b (Can't create '/usr/b')\nwarning: warning given when extracting /usr/c (x)\nupgrading c...\n:: Running post-transaction hooks..."), ["b"]);
        assert!(gaps("loading package files...\ninstalling a...\n").is_empty());
    }
    /// The page was open for a while: what building takes is what isn't there now, also if another window has seen the same. None of it stays.
    #[test]
    #[ignore = "builds and installs packages: only in a system made for that"]
    fn it_builds_with_what_is_there_now() {
        let _turn = turn();
        let there = |n: &str| pacman::locals().iter().any(|l| l.name == n);
        let begin = |n: &'static str| {
            let info = aur::Info::read(&format!("pkgbase = {n}\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tmakedepends = figlet\n\npkgname = {n}\n")).unwrap();
            let made = format!("pkgname={n}\npkgver=1\npkgrel=1\narch=(any)\nmakedepends=(figlet)\npackage() {{\n  figlet x\n  sleep 2\n  install -Dm644 /dev/null \"$pkgdir/usr/share/doc/{n}/x\"\n}}\n");
            // When it was looked up nothing was missing.
            let o = Offer { title: None, name: n.into(), version: "1-1".into(), from: "AUR".into(), targets: vec![], plan: Plan::default(), recipes: vec![aur::Recipe { place: aur::Place::Aur, names: vec![n.into()], info, files: vec![("PKGBUILD".into(), made.into())], row: None }], makers: vec![], near: vec![], but: None, again: false, built: Arc::default(), flat: None };
            start(Job::Offer(Box::new(o)), false, Arc::default(), |_| {})
        };
        for v in [&["one"][..], &["two", "three"]] {
            assert!(!there("figlet"));
            for t in v.iter().map(|n| begin(n)).collect::<Vec<_>>() { assert_eq!(t.join().unwrap(), News::Done("1-1".into(), false)); }
            assert!(v.iter().all(|n| there(n)) && !there("figlet"), "{v:?}");
        }
    }
    #[test]
    fn the_last_lines() {
        // Nothing of it goes into a file, as there's none.
        let (log, mut seen) = (Log::default(), 0);
        log.add("resolving dependencies...\n\n:: Proceed with installation? [Y/n] \n");
        assert_eq!(log.lines(&mut seen).unwrap(), ["resolving dependencies..."]);
        log.add(":: Proceed with download? [Y/n] error: no\n");
        assert_eq!(log.lines(&mut seen).unwrap(), ["resolving dependencies...", "error: no"]);
        assert!(log.lines(&mut seen).is_none());
        for i in 0..5000 { log.add(&format!("\u{1b}[1m{i}\u{1b}[0m {}", "x".repeat(9000))); }
        log.add("\u{1b}[0m");
        let v = log.lines(&mut seen).unwrap();
        assert!(v.len() == LINES && v[2].starts_with("4999 xx") && v.iter().all(|l| l.chars().count() == LONG) && log.said.lock().unwrap().1.len() <= LINES * 2, "{v:?}");
    }
    #[test]
    fn more_of_the_last_lines() {
        let (log, mut seen) = (Log { long: true, ..Log::default() }, 0);
        assert!(log.new_lines(&mut seen).is_none());
        log.add("a\n\nb");
        assert_eq!(log.new_lines(&mut seen).unwrap(), ["a", "b"]);
        assert!(log.new_lines(&mut seen).is_none());
        log.add("c\n\u{1b}[0m");
        assert_eq!(log.new_lines(&mut seen).unwrap(), ["c"]);
        log.add("\u{1b}[0m");
        assert!(log.new_lines(&mut seen).is_none());
        for i in 0..5000 { log.add(&i.to_string()); }
        let v = log.new_lines(&mut seen).unwrap();
        assert!(v.len() == MANY && v[MANY - 1] == "4999" && log.said.lock().unwrap().1.len() == MANY);
    }
    #[test]
    fn a_log_has_an_end() {
        let d = tempfile::tempdir().unwrap();
        let log = Log { file: Mutex::new(free_log(d.path(), &JOBS)), ..Default::default() };
        let f = log.path().unwrap();
        for i in 0..5000 { log.note(&format!("line {i}")); assert!(i % 97 != 0 || f.metadata().unwrap().len() <= LARGEST); }
        let s = fs::read_to_string(&f).unwrap();
        let v: Vec<&str> = s.lines().collect();
        assert!(v.len() > 100 && v.iter().enumerate().all(|(n, l)| *l == format!("line {}", 5000 - v.len() + n)), "{s}");
        // One line that's longer than all of it.
        log.note(&"x".repeat(LARGEST as usize * 3));
        log.note("the end");
        assert!(f.metadata().unwrap().len() <= LARGEST && fs::read_to_string(&f).unwrap().ends_with("the end\n"));
    }
    #[test]
    fn a_log_for_each_window() {
        let d = tempfile::tempdir().unwrap();
        let name = |l: &Option<(File, PathBuf)>| l.as_ref().unwrap().1.file_name().unwrap().to_string_lossy().into_owned();
        let a = free_log(d.path(), &OWN);
        (&a.as_ref().unwrap().0).write_all(b"one\n").unwrap();
        let b = free_log(d.path(), &OWN);
        assert_eq!((name(&a), name(&b)), ("install.log".into(), "install-2.log".into()));
        assert_eq!(fs::read_to_string(&a.as_ref().unwrap().1).unwrap(), "one\n");
        drop((a, b));
        // Only the last one's is kept.
        // A program that another test starts has it too for a moment.
        for _ in 0..100 { if name(&free_log(d.path(), &OWN)) == "install.log" { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        assert_eq!(name(&free_log(d.path(), &OWN)), "install.log");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }
}
