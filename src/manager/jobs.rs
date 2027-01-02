//! What's done to the system: pacman's jobs one after the other, and flatpak's beside them. Each of the two has a thread for as long as there's something to do. They don't need the window, so what was begun is also finished once that's closed.

use qingqi::{count, lang::{Tr, tr}, trf};
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use simaur::{Built, For};

use super::file::Program;
use super::fresh;
use super::left;
use super::recipe::{self, Make, Part};
use super::tasks::{What, may_go};
use crate::check::{self, Item, Lock};
use crate::aur::{self, Before, Odd, Step};
use crate::find;
use crate::flat::{self, Rest};
use crate::home::{self, Kept, New};
use crate::install::{self, Doing, End, Log, Put, R, Root, Sent, Shown, Stop, Way, Why};
use crate::pacman::{self, Stays, Trouble};
use crate::view::{ahead, some};

/// How often it's looked whether somebody else is done.
const AGAIN: Duration = Duration::from_millis(500);
/// So often it's begun anew if the repositories change meanwhile.
const TRIES: usize = 3;
/// How much of an update is done once everything is fetched.
const FETCHED: f32 = 0.7;

/// What a job does.
#[derive(Debug)]
pub enum Work {
    /** From a repository: what, each as `repo/name`, and those that go for it, as the user has agreed to. */ Get { targets: Vec<String>, gone: Vec<Item> },
    /** Updates all that the repositories have, by the lists in our own folder. These may go for something new, as the user has agreed to. */ Renew { cache: PathBuf, gone: Vec<Item> },
    /** From Flathub. */ Flat(String), /** Updates these of flatpak's, each by its full name and whether it's only this user's. */ Flats(Vec<(String, bool)>),
    /** From the AUR, as it was decided: builds all of it. What only shows then and is fine as well. */ Make { make: Arc<Make>, gone: Vec<Item>, odd: Vec<Odd> },
    /** A package file, as it was shown. */ File { shown: Shown, gone: Vec<Item> },
    /** An AppImage, which only this user has then, and what has to be installed for it to start. */ Image(Box<Program>, Vec<String>),
    /** Removes a package. What may go with it is what was shown, and these are put into the trash then. */ Drop { name: String, may: Vec<Item>, left: Vec<PathBuf> },
    /** The same for a program of flatpak's, of this user only or of all. What it ran on may go too if nobody needs it then: none if the user wasn't asked about that. */ Out { id: String, user: bool, left: Vec<PathBuf>, spare: Option<Vec<String>> },
    /** And for an AppImage, which goes into the trash itself. */ Away { id: String, left: Vec<PathBuf> },
}
impl std::fmt::Debug for Shown { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{} {}", self.name, self.version) } }
/// pacman's, flatpak's, and what needs neither.
const LANES: usize = 3;
impl Work { fn lane(&self) -> usize { match self { Work::Flat(_) | Work::Flats(_) | Work::Out { .. } => 1, Work::Image(_, v) if v.is_empty() => 2, Work::Away { .. } => 2, _ => 0 } } }

pub enum News {
    /** It's its turn, and this is its log. */ Began(Arc<Log>),
    /** Somebody has to type the password. */ Password,
    Now(Doing, f32, bool),
    /** What an AppImage is called from now on, as it's installed. */ Named(String),
    /** What's left to say if it went well, or why it didn't. */ Over(Result<Option<String>, End>),
}

struct Order { id: u64, title: String, what: What, work: Work, /** Although the last time was cut off. */ anyway: bool, stop: Arc<Stop> }
#[derive(Default)]
struct Lane { queue: VecDeque<Order>, now: Option<(u64, Arc<Stop>)>, /** The password is being asked for. */ asks: bool, /** There's a thread. */ on: bool }
#[derive(Default)]
struct All { lanes: [Lane; LANES], closed: bool, /** What came of those that were done without a window. */ after: Vec<After> }
type After = (String, What, Result<Option<String>, End>);
pub struct Lanes { all: Mutex<All>, calm: Condvar, tell: Box<dyn Fn(u64, News) + Send + Sync> }

impl Lanes {
    pub fn new(tell: impl Fn(u64, News) + Send + Sync + 'static) -> Arc<Self> { Arc::new(Lanes { all: Mutex::default(), calm: Condvar::new(), tell: Box::new(tell) }) }
    pub fn add(self: &Arc<Self>, id: u64, title: String, what: What, work: Work, anyway: bool) {
        let n = work.lane();
        let mut a = self.all.lock().unwrap();
        a.lanes[n].queue.push_back(Order { id, title, what, work, anyway, stop: Arc::default() });
        if !std::mem::replace(&mut a.lanes[n].on, true) { let s = self.clone(); std::thread::spawn(move || s.run(n)); }
    }
    /// It's told when it has stopped.
    pub fn stop(&self, id: u64) {
        let mut a = self.all.lock().unwrap();
        for l in &mut a.lanes {
            if let Some(i) = l.queue.iter().position(|o| o.id == id) { if let Some(o) = l.queue.remove(i) { stays_after_all(&o, &mut l.queue); } drop(a); return (self.tell)(id, News::Over(Err(End::Back))); }
            if let Some((_, s)) = l.now.as_ref().filter(|n| n.0 == id) { let s = s.clone(); drop(a); return s.stop(); }
        }
    }
    /// There's no window any more: waits for all that was begun, and says what came of it. Nobody would know what a password is for now.
    pub fn finish(&self) -> Vec<After> {
        let mut a = self.all.lock().unwrap();
        a.closed = true;
        for l in a.lanes.iter().filter(|l| l.asks) { if let Some((_, s)) = &l.now { s.stop(); } }
        while a.lanes.iter().any(|l| l.on) { a = self.calm.wait(a).unwrap(); }
        std::mem::take(&mut a.after)
    }

    fn run(self: Arc<Self>, n: usize) {
        let mut root: Option<Root> = None;
        loop {
            let mut a = self.all.lock().unwrap();
            let Some(o) = a.lanes[n].queue.pop_front() else {
                // It takes a moment to end, and what's asked for meanwhile is still this one's.
                if let Some(r) = root.take() { drop(a); r.end(&Way { stop: &Stop::default(), log: &Log::default(), tell: &|_| {} }); continue; }
                a.lanes[n].on = false;
                self.calm.notify_all();
                return;
            };
            a.lanes[n].now = Some((o.id, o.stop.clone()));
            drop(a);
            let log = Arc::new(Log::new(n == 1));
            (self.tell)(o.id, News::Began(log.clone()));
            let r = self.one(n, &o, &log, &mut root);
            let mut a = self.all.lock().unwrap();
            (a.lanes[n].now, a.lanes[n].asks) = (None, false);
            // What isn't as the recipe says is in there already, line by line.
            if let Err(e) = &r && !matches!(e, End::Why(Why::Odd(..))) { log.note(&format!("{e:?}")); }
            if let Err(End::Back) = &r { stays_after_all(&o, &mut a.lanes[n].queue); }
            if a.closed && !matches!(r, Err(End::Back)) { a.after.push((o.title, o.what, r)); continue; }
            drop(a);
            (self.tell)(o.id, News::Over(r));
        }
    }
    /// Asks for the password. Whoever doesn't give it doesn't want to be asked for the next one at once.
    fn ask<T>(&self, n: usize, id: u64, how: impl FnOnce() -> R<T>) -> R<T> {
        { let mut a = self.all.lock().unwrap(); if a.closed { return Err(End::Back); } a.lanes[n].asks = true; }
        (self.tell)(id, News::Password);
        let r = how();
        let mut a = self.all.lock().unwrap();
        a.lanes[n].asks = false;
        if r.is_ok() { (self.tell)(id, News::Now(Doing::Prepare, 0.0, true)); }
        if r.is_err() { let rest: Vec<Order> = a.lanes[n].queue.drain(..).collect(); drop(a); for o in rest { (self.tell)(o.id, News::Over(Err(match &r { Err(End::Why(w)) => End::Why(w.clone()), _ => End::Back }))); } }
        r
    }
    fn one(&self, n: usize, o: &Order, log: &Log, root: &mut Option<Root>) -> R<Option<String>> {
        let tell = |x: install::News| if let install::News::Now(d, p, safe) = x { (self.tell)(o.id, News::Now(d, p, safe)); };
        let way = Way { stop: &o.stop, log, tell: &tell };
        let shown = |l: &str, on: bool| if on { log.add(l) } else { log.note(l) };
        let none = |w: Option<Why>| w.map_or(End::Back, End::Why);
        match &o.work {
            Work::Flat(id) => { self.flat(&way, || { let t = flat::take(id)?; flat::install(&t, id, &o.stop, &shown, &tell).map_err(none) })?; return Ok(None); }
            Work::Flats(v) => {
                for user in [false, true] {
                    let v: Vec<String> = v.iter().filter(|f| f.1 == user).map(|f| f.0.clone()).collect();
                    if !v.is_empty() { self.flat(&way, || flat::renew(&v, user, &o.stop, &shown, &tell).map_err(none))?; }
                }
                return Ok(None);
            }
            Work::Image(i, v) if v.is_empty() => return self.image(o.id, i, &way, 0.0),
            Work::Away { id, left } => {
                tell(install::News::Now(Doing::Install, 0.0, false));
                // Another window has done that meanwhile, and there it was said what else goes.
                let Some(k) = home::get(id) else { return Ok(None) };
                home::remove(&k, &o.stop.now.cancel).map_err(no)?;
                return Ok(self.away(left, Some(&k.file()), log).then(|| but(o.what, &[LEFT.get()])));
            }
            Work::Out { id, user, left, spare } => {
                let rest = self.flat(&way, || flat::remove(id, *user, spare.as_deref(), &|| self.needs(n), &o.stop, &shown, &tell).map_err(none))?;
                let v: Vec<&str> = [match rest { Rest::Fine => None, Rest::Kept => Some(tr("Runtime kept, may be needed", "运行环境可能仍需使用，已保留")), Rest::Failed => Some(tr("Couldn't uninstall the runtime", "运行环境未能卸载")) }, self.away(left, None, log).then(|| LEFT.get())].into_iter().flatten().collect();
                return Ok((!v.is_empty()).then(|| but(o.what, &v)));
            }
            _ => {}
        }
        // Somebody else's turn: another window, or a terminal.
        loop {
            match check::lock() { Lock::Busy => {} Lock::Left if !o.anyway => return Err(Trouble::Left.into()), _ => break }
            if o.stop.is_on() { return Err(End::Back); }
            tell(install::News::Now(Doing::Wait, 0.0, true));
            std::thread::sleep(AGAIN);
        }
        let left = check::lock() == Lock::Left;
        let session = |root: &mut Option<Root>| -> R<()> {
            if root.as_mut().is_some_and(|r| !r.is_there()) { *root = None; }
            if root.is_none() { *root = Some(self.ask(n, o.id, || Root::new("manage", left, &way))?); }
            root.as_mut().unwrap().left = left;
            Ok(())
        };
        match &o.work {
            Work::Get { .. } | Work::Image(..) => {
                let (targets, gone, to) = match &o.work { Work::Get { targets, gone } => (targets, &gone[..], 1.0), Work::Image(_, v) => (v, &[][..], TOOL), _ => unreachable!("one of these") };
                let l = pacman::locals();
                let p = pacman::plan(targets, &l)?;
                agreed(&p, &names(targets), gone, &l)?;
                let want: Vec<Item> = p.items.iter().filter(|i| targets.contains(&format!("{}/{}", i.repo, i.name))).cloned().collect();
                session(root)?;
                let bad = root.as_mut().unwrap().get(&way, &want, &p.items, &going(gone, &p.conflicts, &l), false, [(0.0, to * 0.75), (to * 0.75, to)])?;
                if let Work::Image(i, _) = &o.work { return self.image(o.id, i, &way, to); }
                Ok(bad.then(|| script(o.what)))
            }
            Work::Renew { cache, gone } => {
                let kernel = has_kernel();
                for n in 1.. {
                    let whole = fresh::whole(cache, &pacman::locals())?;
                    if whole.items.is_empty() { break; }
                    if !whole.gone.iter().all(|g| gone.iter().any(|o| o.name == g.0.name)) { return Err(End::Why(Why::Say(tr("What it replaces has changed, please retry", "需要替换的软件有变化，请重试").into()))); }
                    session(root)?;
                    let r = root.as_mut().unwrap();
                    match r.renew(&way, &whole.items, &whole.gone.into_iter().map(|g| g.0).collect::<Vec<_>>(), [(0.0, FETCHED), (FETCHED, 1.0)]) {
                        Ok(bad) => return Ok(left_to_say(bad, kernel && !has_kernel(), r.said.lines().filter(|l| l.ends_with(NEW)).count())),
                        Err(End::Why(_)) if let Some(w) = fresh::unread(cache, &r.said) => return Err(End::Why(w)),
                        // The servers have something else by now than what was looked up.
                        Err(End::Why(Why::Changed | Why::Late)) if n < TRIES => { tell(install::News::Now(Doing::Prepare, 0.0, true)); let c = cache.clone(); unless(&o.stop, move || fresh::refresh(&c, SystemTime::now()))?; }
                        Err(End::Why(Why::Changed | Why::Late)) => return Err(End::Why(Why::Say(tr("Repositories are being updated, retry later", "软件仓库正在更新，请稍后重试").into()))),
                        Err(End::Why(Why::Pacman(Trouble::Old | Trouble::Needs(_)))) => return Err(End::Why(fresh::why(&r.said))),
                        Err(End::Why(Why::Pacman(Trouble::Breaks(v)))) => return Err(End::Why(Why::Say(trf!("Updating would break {}", "更新后 {} 将无法使用", some(&v))))),
                        Err(e) => return Err(e),
                    }
                }
                Ok(None)
            }
            Work::Make { make, gone, odd } => { if make.is_there(&pacman::locals()) { return Ok(None); } session(root)?; made(root.as_mut().unwrap(), make, gone, odd, &way).map(|bad| bad.then(|| script(o.what))) }
            Work::File { shown, gone } => {
                if install::stamp(&shown.file) != Some(shown.stamp) { return Err(End::Why(Why::Say(tr("The package has changed", "安装包已有变化").into()))); }
                let l = pacman::locals();
                let p = pacman::plan_file(&shown.file, &l)?;
                agreed(&p, &[&shown.name], gone, &l)?;
                session(root)?;
                let far = p.items.iter().any(|i| i.repo != "local");
                let bad = root.as_mut().unwrap().put(&way, &[Sent { file: &shown.file, size: shown.file.metadata().map_or(0, |m| m.len()), sum: &shown.sum, name: &shown.name, version: &shown.version }], &Put { plan: &p.items, gone: &going(gone, &p.conflicts, &l), ..Default::default() }, if far { install::FAR } else { [(0.0, 0.3), (0.3, 0.3), (0.3, 1.0)] })?;
                Ok(bad.then(|| script(o.what)))
            }
            Work::Drop { name, may, left } => {
                // One that has gone with another is just as gone.
                if pacman::locals().iter().any(|l| l.name == *name) {
                    let plan = pacman::removal(std::slice::from_ref(name)).map_err(stays)?;
                    if !plan.iter().all(|i| may.contains(i)) { return Err(End::Why(Why::Say(tr("What's installed has changed, please retry", "已安装的软件有变化，请重试").into()))); }
                    let want: Vec<Item> = plan.iter().filter(|i| i.name == *name).cloned().collect();
                    session(root)?;
                    root.as_mut().unwrap().drop(&way, &want, &plan)?;
                }
                Ok(self.away(left, None, log).then(|| but(o.what, &[LEFT.get()])))
            }
            Work::Flat(_) | Work::Flats(_) | Work::Out { .. } | Work::Away { .. } => unreachable!("done above"),
        }
    }
    /// Waits for another window's flatpak.
    fn flat<T>(&self, w: &Way, mut how: impl FnMut() -> R<T>) -> R<T> {
        loop {
            (w.tell)(install::News::Now(Doing::Prepare, 0.0, true));
            match how() { Err(End::Why(Why::Pacman(Trouble::Locked))) if !w.stop.is_on() => {} r => return r }
            (w.tell)(install::News::Now(Doing::Wait, 0.0, true));
            std::thread::sleep(AGAIN);
        }
    }
    /// True if some of it stays.
    fn away(&self, v: &[PathBuf], image: Option<&Path>, log: &Log) -> bool { !v.is_empty() && left::away(&qingqi::home(), v, image, &|l| log.note(l)) > 0 }
    fn image(&self, id: u64, i: &Program, w: &Way, from: f32) -> R<Option<String>> {
        let k = image(i, w, from)?;
        (self.tell)(id, News::Named(k.id().into()));
        Ok(None)
    }
    /// What those that wait behind this one say they need.
    fn needs(&self, n: usize) -> Option<Vec<(String, String)>> {
        let (mut new, mut ups) = (vec![], vec![]);
        for o in &self.all.lock().unwrap().lanes[n].queue { match &o.work { Work::Flat(id) => new.push(id.clone()), Work::Flats(v) => ups.extend(v.iter().cloned()), _ => {} } }
        flat::needs(&new, &ups)
    }
}
const LEFT: Tr = Tr("Some leftover files remain", "部分残留文件无法移入回收站");
/// It's done, but there's more to know.
fn but(w: What, more: &[&str]) -> String { std::iter::once(w.done()).chain(more.iter().copied()).collect::<Vec<_>>().join(tr(" · ", "，")) }
/// How much of all of it is done once what's needed for building is there, and once it's built. Of what one recipe takes, how much that is once its sources are there.
const NEEDS: (f32, f32) = (0.02, 0.2);
const BUILT: f32 = 0.85;
const SOURCES: f32 = 0.7;
/// Builds what the user has decided about, and installs it. What was only needed for building goes once nothing is left to do.
fn made(root: &mut Root, m: &Make, gone: &[Item], odd: &[Odd], w: &Way) -> R<bool> {
    let Way { stop, log, tell } = *w;
    let mut built = m.built.lock().unwrap();
    let mut at = NEEDS.0;
    let first = (0..m.parts.len()).find(|n| !m.is_built(*n, &built)).unwrap_or(m.parts.len());
    let keep = m.keep();
    if first < m.parts.len() || !keep.is_empty() {
        let l = pacman::locals();
        let (near, name) = (m.near(true), |t: &str| t.rsplit('/').next().unwrap_or("").to_owned());
        // Another window may have removed its tools since this was looked up.
        let gone: Vec<String> = m.plan.lacks().into_iter().filter(|d| !near.iter().any(|n| name(n) == simaur::wish(d).0)).collect();
        let near: BTreeSet<String> = near.into_iter().chain(pacman::serve(&gone)?.0).filter(|t| !l.iter().any(|l| l.name == name(t))).collect();
        let near: Vec<String> = near.into_iter().collect();
        if !near.is_empty() {
            let p = pacman::plan(&near, &l)?;
            agreed(&p, &names(&near), &[], &l)?;
            let want: Vec<Item> = p.items.iter().filter(|i| near.contains(&format!("{}/{}", i.repo, i.name))).cloned().collect();
            root.get(w, &want, &p.items, &[], true, [(NEEDS.0, (NEEDS.0 * 2.0 + NEEDS.1) / 3.0), ((NEEDS.0 * 2.0 + NEEDS.1) / 3.0, NEEDS.1)])?;
            at = NEEDS.1;
        }
    }
    let each = (BUILT - at) / m.parts.len() as f32;
    for n in first..m.parts.len() {
        let at = at + each * n as f32;
        tell(install::News::Now(Doing::Prepare, at, true));
        let part = Mutex::new(at);
        let say = |s: Step| {
            let mut p = part.lock().unwrap();
            let d = match s {
                Step::From(name, url) => { log.note(&format!("==> {}", crate::formats::clean(&url))); return log.add(&format!("  -> Downloading {name}...")); }
                Step::Load(n, all, v) => { *p = p.max(all.map_or(at, |a| install::along((at, at + each * SOURCES), n as f32 / a.max(1) as f32))); Doing::Load(n, all, v) }
                Step::Build => { *p = at + each * SOURCES; Doing::Build }
            };
            tell(install::News::Now(d, *p, true));
        };
        let line = |l: &str| log.add(l);
        let r: Result<(), Why> = match &m.parts[n] {
            Part { recipe, strict: Some(r), .. } => {
                let before: Vec<Before> = built.iter().map(|b| Before { name: &b.local.name, version: &b.local.version, provides: b.local.provides.clone(), depends: b.local.depends.clone(), file: &b.file }).collect();
                aur::build(r, &r.allowed(&[]), &before, &stop.now, &say, &line).map(|(_, v)| built.extend(v.into_iter().map(|b| recipe::as_built(recipe, b)))).map_err(|t| match t { Trouble::Other(_) => Why::Build, t => Why::Pacman(t) })
            }
            _ => {
                // Where all of it comes from, for whoever reads the log.
                for s in m.parts[n].recipe.info.sources().iter().filter(|s| s.contains("://")) { log.note(&format!("==> {}", crate::formats::clean(s.split_once("::").map_or(s, |s| s.1)))); }
                let (mut rest, was) = (Lines::default(), built.len());
                m.plan.build(n, &mut built, &m.with, &stop.now.cancel, &mut |s| match s {
                    simaur::Step::Says(b) => rest.hear(b, &line),
                    simaur::Step::Loads { have, all, speed } => say(Step::Load(have, all, speed)),
                    simaur::Step::Builds => say(Step::Build),
                    // Otherwise it would look like something newer again.
                    simaur::Step::Made(n) => { n.keep(&m.with).ok(); }
                }).map_err(recipe::why).inspect(|_| for b in &built[was..] {
                    for o in b.odd.iter().filter_map(|o| Odd::new(&b.local.name, o)) { log.add(&format!("==> {}: {}", b.local.name, match o { Odd::Replaces(n) => format!("replaces {n}"), Odd::Provides(n) => format!("provides {n}"), Odd::Script(..) => ".INSTALL".into() })); }
                })
            }
        };
        r.map_err(|e| if stop.is_on() { End::Back } else { End::Why(e) })?;
    }
    let stays: Vec<&Built> = built.iter().filter(|b| m.plan.why(b) != For::Build).collect();
    let new: Vec<Odd> = stays.iter().flat_map(|b| b.odd.iter().filter_map(|o| Odd::new(&b.local.name, o))).collect();
    let l = pacman::locals();
    let p = pacman::plan_files(&stays.iter().map(|b| &b.file).collect::<Vec<_>>(), &l)?;
    let names: Vec<&str> = stays.iter().map(|b| b.local.name.as_str()).collect();
    // What it can't be together with may only show now as well.
    let go = may_go(&p, &names, &l)?;
    if !(new.iter().all(|o| odd.contains(o)) && go.iter().all(|g| gone.contains(g))) { return Err(End::Why(Why::Odd(new, go))); }
    agreed(&p, &names, gone, &l)?;
    let far = p.items.iter().any(|i| i.repo != "local");
    let deps: Vec<String> = stays.iter().filter(|b| m.plan.why(b) != For::Asked && !l.iter().any(|l| l.name == b.local.name)).map(|b| b.local.name.clone()).collect();
    let bad = root.put(w, &stays.iter().map(|b| Sent { file: &b.file, size: b.size, sum: &b.sum, name: &b.local.name, version: &b.local.version }).collect::<Vec<_>>(), &Put { plan: &p.items, keep: &keep, gone: &going(gone, &p.conflicts, &l), deps: &deps }, if far { [(BUILT, 0.87), (0.87, 0.93), (0.93, 1.0)] } else { [(BUILT, 0.9), (0.9, 0.9), (0.9, 1.0)] })?;
    built.clear();
    Ok(bad)
}
/// Puts together the lines of what comes piece by piece. How far curl is, which it writes over again and again, is shown in another place.
#[derive(Default)]
struct Lines(Vec<u8>);
impl Lines {
    fn hear(&mut self, b: &[u8], line: &dyn Fn(&str)) {
        self.0.extend_from_slice(b);
        while let Some(i) = self.0.iter().position(|b| *b == b'\n') {
            let l: Vec<u8> = self.0.drain(..=i).collect();
            let l = String::from_utf8_lossy(&l[..i]);
            let l = l.trim_end_matches('\r');
            let l = l.rsplit('\r').next().unwrap_or(l);
            if !is_meter(l) { line(l); }
        }
        // Nobody writes a longer one that's to be read.
        if self.0.len() > LONG { self.0.clear(); }
    }
}
const LONG: usize = 64 << 10;
/// Its two lines of titles, and then nothing but numbers: how much, how fast and for how long.
fn is_meter(l: &str) -> bool {
    let l = l.trim_start();
    let is_number = |w: &str| w.bytes().all(|b| b.is_ascii_digit() || b".:-kMGTP".contains(&b));
    l.starts_with("% Total ") || l.starts_with("Dload ") || l.starts_with(|c: char| c.is_ascii_digit()) && l.split_ascii_whitespace().count() >= 8 && l.split_ascii_whitespace().all(is_number)
}
/// How much of all of it is done once an AppImage has what it needs.
const TOOL: f32 = 0.6;
fn image(i: &Program, w: &Way, from: f32) -> R<Kept> {
    (w.tell)(install::News::Now(Doing::Install, from, true));
    let n = New { file: &i.file, path: &i.path, stamp: i.stamp, image: &i.image, icon: i.icon.as_deref() };
    home::put(&n, &w.stop.now.cancel, &|p| (w.tell)(install::News::Now(Doing::Install, from + (1.0 - from) * p, true))).map_err(no)
}
fn no(e: home::No) -> End { if e == home::No::Stopped { End::Back } else { End::Why(Why::Say(crate::stage::reason(e))) } }
/// The user has taken back that this one is to go, so it doesn't go along with another one either.
fn stays_after_all(o: &Order, queue: &mut VecDeque<Order>) { let Work::Drop { name, .. } = &o.work else { return }; for q in queue { if let Work::Drop { may, .. } = &mut q.work { may.retain(|m| m.name != *name); } } }
/// Without the repository.
pub fn names(targets: &[String]) -> Vec<&str> { targets.iter().map(|t| t.rsplit('/').next().unwrap_or(t)).collect() }
const SCRIPT: Tr = Tr("Install script failed", "但安装脚本出错");
fn script(w: What) -> String { but(w, &[SCRIPT.get()]) }
/// What there's to know after everything was updated: that a script failed, that what runs now is gone from the disk, and how many files of settings pacman has put beside those the user has changed.
fn left_to_say(bad: bool, kernel: bool, files: usize) -> Option<String> {
    let files = (files > 0).then(|| count!(files, "{files} config file to merge by hand", "{files} config files to merge by hand", "{files} 个配置文件需要手动合并"));
    let v: Vec<&str> = [bad.then(|| SCRIPT.get()), kernel.then(|| tr("Restart needed", "需要重启")), files.as_deref()].into_iter().flatten().collect();
    (!v.is_empty()).then(|| but(What::Renew, &v))
}
const NEW: &str = ".pacnew";
/// Whether what the kernel that runs may still have to load is there.
fn has_kernel() -> bool { std::fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|v| std::path::Path::new("/usr/lib/modules").join(v.trim()).exists()) }
/// What takes a while and can't be stopped goes on for itself if nobody waits for it any more.
fn unless<T: Send + 'static>(stop: &Stop, f: impl FnOnce() -> T + Send + 'static) -> R<T> {
    let (to, from) = std::sync::mpsc::channel();
    std::thread::spawn(move || to.send(f()).ok());
    loop {
        match from.recv_timeout(AGAIN / 5) { Ok(v) => return Ok(v), Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !stop.is_on() => {} Err(_) => return Err(End::Back) }
    }
}
impl From<Why> for End { fn from(w: Why) -> Self { End::Why(w) } }

/// What's in the way of a plan now, other than what the user has agreed to.
fn agreed(p: &pacman::Plan, asked: &[&str], gone: &[Item], l: &[pacman::Local]) -> R<()> {
    let mut q = p.clone();
    q.conflicts.retain(|c| !gone.iter().any(|g| g.name == *c && l.iter().any(|l| l.name == g.name && l.version == g.version)));
    find::but(&q, asked, l).map_or(Ok(()), |t| Err(t.into()))
}
/// Of those, what's still there to go.
fn going(gone: &[Item], hit: &[String], l: &[pacman::Local]) -> Vec<Item> { gone.iter().filter(|g| hit.contains(&g.name) && l.iter().any(|l| l.name == g.name)).cloned().collect() }
pub fn stays(s: Stays) -> Why { Why::Never(match s { Stays::Needed(v) => { let (v, n) = (some(&v), ahead(&some(&v))); trf!("Needed by {v}", "{n}需要它") } Stays::Held => tr("The system needs it", "系统需要它").into(), Stays::Other(e) => return Why::Pacman(Trouble::Other(e)) }) }

/// Those that others among them need come after these.
pub fn in_order(names: Vec<String>, l: &[pacman::Local]) -> Vec<String> {
    let (mut left, mut out) = (names, vec![]);
    let needs = |a: &str, b: &str| { let of = |n: &str| l.iter().find(|l| l.name == n); matches!((of(a), of(b)), (Some(a), Some(b)) if a.depends.iter().any(|d| crate::versions::fits(&b.name, &b.version, &b.provides, d))) };
    while !left.is_empty() {
        // In a circle it doesn't matter.
        let i = (0..left.len()).find(|i| !left.iter().enumerate().any(|(n, o)| n != *i && needs(o, &left[*i]))).unwrap_or(0);
        out.push(left.remove(i));
    }
    out
}

/// Before it's queued: what an installed package would have to go for this one.
pub fn conflicts(p: &pacman::Plan, l: &[pacman::Local]) -> Vec<Item> { l.iter().filter(|l| p.conflicts.contains(&l.name)).map(|l| Item { repo: "local".into(), name: l.name.clone(), version: l.version.clone() }).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::recipe::{Known, tests::one};
    use crate::pacman::Local;
    fn local(name: &str, needs: &[&str]) -> Local { Local { name: name.into(), version: "1-1".into(), depends: needs.iter().map(|n| (*n).to_owned()).collect(), ..Default::default() } }
    fn item(n: &str) -> Item { Item { repo: "local".into(), name: n.into(), version: "1-1".into() } }
    /// Two windows, each with what it's allowed to do, both with the same tool. The second one still builds when the first is done, and it's gone after both, whoever brought it.
    #[test]
    #[ignore = "builds and installs packages: only in a system made for that"]
    fn it_leaves_tools_to_the_last() {
        let _turn = crate::install::turn();
        const TOOL: &str = "figlet";
        let there = |n: &str| pacman::locals().iter().any(|l| l.name == n);
        let make = |name: &str, body: &str, near: &[&str]| {
            let mut r = one(name, &format!("\tmakedepends = {TOOL}"));
            r.files[1].bytes = format!("pkgname={name}\npkgver=1\npkgrel=1\narch=(any)\nmakedepends=({TOOL})\npackage() {{\n  {body}\n  {TOOL} x\n}}\n").into();
            let mut m = recipe::tests::make(name, vec![(r, Known::Fine)], false);
            m.plan.repository = near.iter().map(|n| simaur::Package { item: simaur::Item { repo: "extra".into(), name: (*n).into(), version: String::new() }, size: 0, why: For::Build }).collect();
            Work::Make { make: Arc::new(m), gone: vec![], odd: vec![] }
        };
        let (over, builds) = (Arc::new((Mutex::new(vec![]), Condvar::new())), Arc::new(Mutex::new(std::collections::HashSet::new())));
        let window = |name: &str, w: Work| {
            let (o, b, n) = (over.clone(), builds.clone(), name.to_owned());
            let l = Lanes::new(move |_, x| match x { News::Over(r) => { o.0.lock().unwrap().push((n.clone(), format!("{r:?}"))); o.1.notify_all(); } News::Now(Doing::Build, ..) => { b.lock().unwrap().insert(n.clone()); } _ => {} });
            l.add(1, name.into(), What::Install, w, false);
            l
        };
        let near = [TOOL];
        // The one that's killed below.
        if std::env::var_os("SIMI_KILLED").is_some() { let _w = window("k", make("k", "sleep 100", &near)); once(|| false); }
        let until = |n: usize| { let mut v = over.0.lock().unwrap(); while v.len() < n { v = over.1.wait(v).unwrap(); } v.clone() };
        assert!(!there(TOOL));
        let first = window("a", make("a", "sleep 3", &near));
        once(|| there(TOOL));
        // It was there when this was looked up.
        let second = window("b", make("b", "sleep 12", &[]));
        until(1);
        first.finish();
        assert!(there("a") && there(TOOL) && !there("b"));
        let all = until(2);
        second.finish();
        assert!(all.iter().all(|o| o.1 == "Ok(None)") && there("b"), "{all:?}");
        assert!(!there(TOOL), "it's still there");
        // It was there when this was looked up, and isn't any more.
        let third = window("c", make("c", ":", &[]));
        assert_eq!(until(3)[2].1, "Ok(None)");
        third.finish();
        assert!(there("c") && !there(TOOL));
        // Both have seen that it's missing.
        let both = [window("d", make("d", "sleep 4", &near)), window("e", make("e", "sleep 1", &near))];
        assert!(until(5)[3..].iter().all(|o| o.1 == "Ok(None)"));
        for w in both { w.finish(); }
        assert!(there("d") && there("e") && !there(TOOL), "it's still there");
        // One that's killed doesn't take it from the others.
        let mut first = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "manager::jobs::tests::it_leaves_tools_to_the_last", "--ignored"]).env("SIMI_KILLED", "1").spawn().unwrap();
        once(|| there(TOOL));
        let last = window("f", make("f", "sleep 6", &[]));
        once(|| builds.lock().unwrap().contains("f"));
        first.kill().unwrap();
        first.wait().unwrap();
        std::thread::sleep(AGAIN * 8);
        assert!(there(TOOL) && !there("f"));
        assert_eq!(until(6)[5].1, "Ok(None)");
        last.finish();
        assert!(there("f") && !there("k") && !there(TOOL));
    }
    fn once(f: impl Fn() -> bool) { while !f() { std::thread::sleep(AGAIN); } }
    /// What its recipe hadn't said, as makepkg makes no list of what's only in a function: nothing goes for it before the user has said so, and nothing is built twice.
    #[test]
    #[ignore = "builds and installs packages: only in a system made for that"]
    fn it_asks_about_what_only_shows_then() {
        let _turn = crate::install::turn();
        let there = |n: &str| pacman::locals().iter().any(|l| l.name == n);
        let make = |name: &str, more: &str, renew: bool| {
            // Its recipe says it's newer than what's there, but it isn't.
            let (v, own) = if renew { (2, "pkgver() { echo 0.9; }\n") } else { (1, "") };
            let r = recipe::tests::recipe(&format!("pkgbase = {name}\n\tpkgver = {v}\n\tpkgrel = 1\n\tarch = any\n\npkgname = {name}\n"), &format!("pkgname={name}\npkgver={v}\npkgrel=1\narch=(any)\n{own}package() {{\n  {more}\n  install -Dm644 /dev/null \"$pkgdir/usr/share/{name}\"\n}}\n"));
            Arc::new(recipe::tests::make(name, vec![(r, Known::Fine)], renew))
        };
        let run = |make: &Arc<Make>, gone: Vec<Item>, odd: Vec<Odd>| {
            let (to, from) = std::sync::mpsc::channel();
            let to = Mutex::new(to);
            let l = Lanes::new(move |_, x| if let News::Over(r) = x { to.lock().unwrap().send(r).unwrap(); });
            l.add(1, "x".into(), What::Install, Work::Make { make: make.clone(), gone, odd }, false);
            let r = from.recv().unwrap();
            l.finish();
            r
        };
        assert!(run(&make("old", "", false), vec![], vec![]).is_ok());
        let m = make("new", "conflicts=(old); replaces=(old); provides=(sudo)", false);
        let (odd, go) = (vec![Odd::Replaces("old".into()), Odd::Provides("sudo".into())], vec![item("old")]);
        for (gone, some) in [(vec![], vec![]), (go.clone(), vec![]), (vec![], odd.clone()), (go.clone(), odd[..1].to_vec()), (vec![Item { version: "2-1".into(), ..item("old") }], odd.clone())] {
            let r = run(&m, gone, some);
            assert!(matches!(&r, Err(End::Why(Why::Odd(o, g))) if o.iter().all(|x| odd.contains(x)) && o.len() == 2 && *g == go), "{r:?}");
            assert!(there("old") && !there("new") && m.built.lock().unwrap().len() == 1);
        }
        assert!(run(&m, go, odd).is_ok());
        assert!(!there("old") && there("new"));
        // Nor does an update go back to an older version.
        let (m, before) = (make("new", "", true), pacman::locals());
        let r = run(&m, vec![], vec![]);
        assert!(matches!(&r, Err(End::Why(Why::Say(s))) if s == "构建的版本 0.9-1 低于已安装的版本"), "{r:?}");
        assert!(pacman::locals().iter().any(|l| l.name == "new" && l.version == "1-1") && before.len() == pacman::locals().len() && m.built.lock().unwrap().is_empty());
    }
    #[test]
    fn what_is_taken_back_does_not_go_along() {
        let of = |id, name: &str| Order { id, title: name.into(), what: What::Remove, work: Work::Drop { name: name.into(), may: vec![item("a"), item("b"), item("x")], left: vec![] }, anyway: false, stop: Arc::default() };
        let l = Lanes::new(|_, _| {});
        { let mut a = l.all.lock().unwrap(); a.lanes[0].on = true; a.lanes[0].queue.extend([of(1, "a"), of(2, "b")]); }
        l.stop(2);
        let a = l.all.lock().unwrap();
        assert!(a.lanes[0].queue.len() == 1 && matches!(&a.lanes[0].queue[0].work, Work::Drop { may, .. } if *may == [item("a"), item("x")]));
    }
    #[test]
    fn what_programs_say_piece_by_piece() {
        let of = |s: &[u8], step: usize| { let (v, mut l) = (std::cell::RefCell::new(vec![]), Lines::default()); for p in s.chunks(step) { l.hear(p, &|l| v.borrow_mut().push(l.to_owned())); } v.into_inner() };
        let s = "a 中\r\n\n  % Total    % Received % Xferd  Average Speed\n                                 Dload  Upload   Total\n  0      0   0      0   0      0      0      0                              0\r 50   10k  50    5k   0      0   9.6k      0  0:00:01 --:--:--  0:00:01  9.6k\r100   10k 100   10k   0      0  9.6k      0                              0\n[ 5%] x\r[10%] y\n1 2 3\nnot ended".as_bytes();
        for step in [1, 7, 8192] { assert_eq!(of(s, step), ["a 中", "", "[10%] y", "1 2 3"]); }
        assert_eq!(of(&[&vec![b'x'; LONG * 3][..], b"\nafter\n"].concat(), 8192).last().map(String::as_str), Some("after"));
    }
    #[test]
    fn who_goes_first() {
        let l = [local("a", &[]), local("b", &["a"]), local("c", &["b>=1"]), local("x", &["y"]), local("y", &["x"])];
        let of = |v: &[&str]| in_order(v.iter().map(|n| (*n).to_owned()).collect(), &l).join(" ");
        assert_eq!((of(&["a", "b", "c"]), of(&["a", "c"]), of(&["x", "y"]), of(&[]), of(&["gone", "a"])), ("c b a".into(), "a c".into(), "x y".into(), String::new(), "gone a".into()));
    }
    #[test]
    fn only_what_was_agreed_to_goes() {
        let l = [local("a", &[]), local("b", &[])];
        let p = pacman::Plan { items: vec![Item { repo: "extra".into(), name: "n".into(), version: "1".into() }], conflicts: vec!["a".into()], ..Default::default() };
        assert!(agreed(&p, &["n"], &[item("a")], &l).is_ok() && agreed(&p, &["n"], &[item("b")], &l).is_err() && agreed(&p, &["n"], &[], &l).is_err());
        assert!(agreed(&p, &["n"], &[Item { version: "2-1".into(), ..item("a") }], &l).is_err());
        assert_eq!(going(&[item("a"), item("b"), item("c")], &p.conflicts, &l), [item("a")]);
        assert_eq!(conflicts(&p, &l), [item("a")]);
        assert_eq!((some(&["a".into(), "b".into()]), some(&["a", "b", "c", "d"].map(String::from))), ("a、b".into(), "a、b 等 4 个".into()));
    }
}
