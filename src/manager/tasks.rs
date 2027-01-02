//! The jobs as the window knows them: what's looked at and asked before one begins, how far it is, and what came of it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

use qingqi::{count, lang::tr, trf};
use qingqi::process::Progress;

use super::jobs::{self, News, Work};
use super::file::File;
use super::left::{self, Left};
use super::own::IMAGE;
use super::prefs::Review;
use super::recipe::{self, Known, Make, Recipe, Wish, is_same};
use super::review::{self, Level, Verdict};
use super::{ai, setup};
use super::state::{Dialog, Job, Manager, Msg};
use super::stock::{By, Tab, View};
use super::viewer::{self, Reading};
use super::work::Ask;
use crate::aur::Odd;
use crate::check::Item;
use crate::home;
use crate::install::{Doing, End, Log, MANY, Shown, Why};
use crate::pacman::{self, Trouble};
use crate::spare::{self, Spare};
use super::shelf::Kind;

/// So long a recipe that was read is the one that's built.
const FRESH: Duration = Duration::from_secs(30 * 60);
/// How often the last lines of a log are looked at while they can be seen.
pub const LINES: Duration = Duration::from_millis(200);

/// Whether it's flatpak's, and its name there or pacman's.
pub type Name = (bool, String);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What { Install, Renew, Remove }
impl What {
    pub fn verb(self) -> &'static str { match self { What::Install => tr("Install", "安装"), What::Renew => tr("Update", "更新"), What::Remove => tr("Uninstall", "卸载") } }
    pub fn done(self) -> &'static str { match self { What::Install => tr("Installed", "已安装"), What::Renew => tr("Updated", "已更新"), What::Remove => tr("Uninstalled", "已卸载") } }
    /// The same with a name.
    pub fn asked(self, n: &str) -> String { match self { What::Install => trf!("Install {n}?", "安装 {n}？"), What::Renew => trf!("Update {n}?", "更新 {n}？"), What::Remove => trf!("Uninstall {n}?", "卸载 {n}？") } }
    pub fn doing_with(self, n: &str) -> String { match self { What::Install => trf!("Installing {n}", "正在安装 {n}"), What::Renew => trf!("Updating {n}", "正在更新 {n}"), What::Remove => trf!("Uninstalling {n}", "正在卸载 {n}") } }
    pub fn done_with(self, n: &str) -> String { match self { What::Install => trf!("Installed {n}", "已安装 {n}"), What::Renew => trf!("Updated {n}", "已更新 {n}"), What::Remove => trf!("Uninstalled {n}", "已卸载 {n}") } }
    pub fn failed_with(self, n: &str) -> String { match self { What::Install => trf!("Couldn't install {n}", "{n} 安装失败"), What::Renew => trf!("Couldn't update {n}", "{n} 更新失败"), What::Remove => trf!("Couldn't uninstall {n}", "{n} 卸载失败") } }
    pub fn failed(self) -> &'static str { match self { What::Install => tr("Couldn't install", "安装失败"), What::Renew => tr("Couldn't update", "更新失败"), What::Remove => tr("Couldn't uninstall", "卸载失败") } }
}
/// Before the question is there at all it waits so long for what's asked, most of the time long enough. Otherwise it would grow at once.
const HOLD: Duration = Duration::from_millis(300);
/// What the job is called that updates all that the repositories have. No package can be called so.
const WHOLE: &str = "*";
/// So many from the AUR are looked up at once.
static LOOKS: Gate = Gate::new(4);
#[derive(Clone, PartialEq, Debug)]
pub enum At {
    /** It's being found out what it takes. */ Look, /** Nobody has looked at its recipe yet, and the user hasn't said who's to do that. */ Choose(Vec<Item>), /** That one is looking. */ Review(Vec<Item>), /** These have to go for it, if the user agrees. */ Ask(Vec<Item>), /** So does a recipe nobody has looked through, or a dangerous one. */ Decide(Decide), Wait, Password, Run(Doing),
    /** It's done, and the list doesn't know yet. What there's to say about it. */ Done(Option<String>), Failed(Why),
}
/// What's to be decided before a recipe from the AUR may do anything.
#[derive(Clone, PartialEq, Debug)]
pub struct Decide { /** What has to go for it. */ pub go: Vec<Item>, /** What's known about each package it takes: what it's called, whether that's the program itself, and what's said about it. */ pub said: Vec<(String, bool, Said)>, /** What only showed once it was built. */ pub odd: Vec<Odd> }
impl Decide {
    /// Nothing about it needs a second thought.
    pub fn is_calm(&self) -> bool { self.odd.is_empty() && self.said.iter().all(|s| matches!(&s.2, Said::Judged(v) if v.level == Level::Low)) }
    /// One that should have looked couldn't.
    pub fn has_failed(&self) -> bool { self.said.iter().any(|s| matches!(s.2, Said::Failed(_))) }
}
#[derive(Clone, PartialEq, Debug)]
pub enum Said { /** Nobody has looked at it. */ Nobody, /** The AI has. */ Judged(Verdict), /** It couldn't, for this reason. */ Failed(String), /** VAUR has, and takes it for so dangerous, for this reason. */ Unsafe(u8, String) }
pub struct Task {
    pub id: u64, pub name: Name, /** The packages it's for as well, or instead. */ pub more: Vec<String>, pub title: String, pub what: What, pub at: At, pub part: f32, /** It can still be stopped. */ pub free: bool, pub since: Instant, pub lines: Vec<String>,
    log: Option<Arc<Log>>, seen: u64, /** What to begin with once the user agrees. */ ready: Option<Work>, /** How it's tried once more. */ again: Again, /** Whoever finds something out for it stops once it's gone. */ quit: Option<Quit>, /** The user was told that it's dangerous. */ knew: bool, /** It only begins once this one went well. */ after: Option<u64>,
}
#[derive(Clone, Debug)]
enum Again { /** The one of that name in the list. */ Listed, File(PathBuf), /** What was decided about already, with what may go for it, and what the recipe hadn't said. */ Made(Arc<Make>, Vec<Item>, Vec<Odd>) }
impl Task {
    pub fn is_on(&self) -> bool { !matches!(self.at, At::Failed(_)) }
    /// Its button can be pressed. It's there all the time, so that nothing moves, but nothing stops pacman once it writes, nor what's being removed.
    pub fn can_stop(&self) -> bool { self.is_on() && self.free && (self.what != What::Remove || !self.has_begun()) }
    /// It's its turn.
    pub fn has_begun(&self) -> bool { matches!(self.at, At::Run(_) | At::Done(_)) }
    /// The last lines, if there are others.
    pub fn hear(&mut self) -> bool {
        let Some(v) = self.log.as_ref().and_then(|l| l.new_lines(&mut self.seen)) else { return false };
        self.lines.extend(v);
        self.lines.drain(..self.lines.len().saturating_sub(MANY));
        true
    }
    /// What will be built once the user agrees.
    pub fn make(&self) -> Option<&Arc<Make>> { if let Some(Work::Make { make, .. }) = &self.ready { Some(make) } else { None } }
    pub fn log_file(&self) -> Option<PathBuf> { self.log.as_ref()?.path() }
    /// What it's at. `alone` where nothing else says whether it's being removed.
    pub fn phase(&self, alone: bool) -> String {
        match &self.at {
            At::Look | At::Run(Doing::Prepare) => tr("Preparing", "准备中").into(), At::Wait => tr("Waiting", "等待中").into(), At::Ask(_) | At::Decide(_) | At::Choose(_) => tr("Needs confirmation", "等待确认").into(), At::Review(_) => tr("Reviewing", "正在审查").into(), At::Password => tr("Waiting for password", "等待输入密码").into(),
            At::Run(Doing::Install) | At::Done(_) if self.what == What::Remove => if alone { tr("Uninstalling", "正在卸载").into() } else { String::new() },
            At::Run(Doing::Install) | At::Done(_) => tr("Installing", "正在安装").into(),
            // How long it still takes isn't said here, there's no room for it.
            At::Run(Doing::Load(n, _, speed)) => crate::view::at_work(Some(&Doing::Load(*n, None, *speed)), self.since.elapsed()),
            At::Run(d) => crate::view::at_work(Some(d), self.since.elapsed()),
            At::Failed(_) => self.what.failed().into(),
        }
    }
}
/// One that's over, for as long as somebody may want to know.
pub struct Over { pub name: Name, pub title: String, pub say: String }

/// What's asked before a program is removed.
pub struct Leaving { pub name: Name, pub id: u64, since: Instant, /** Once that's known. */ pub found: Option<Found>, /** What nobody needs then, if that was known first. */ runs: Option<Option<Spare>>, /** All that goes along is named. */ pub all: bool, #[allow(dead_code)] quit: Quit }
/// Whoever is looking for something stops once this is gone.
pub struct Quit(Arc<Progress>);
impl Quit { pub fn new() -> (Self, Arc<Progress>) { let p = Arc::new(Progress::default()); (Quit(p.clone()), p) } }
impl Drop for Quit { fn drop(&mut self) { self.0.cancel.store(true, Relaxed); } }
/// What goes along, and what it leaves behind, each with whether that's to go too.
pub struct Found { pub plan: Result<Vec<Item>, Why>, pub left: Vec<(Left, bool)>, pub spare: Runs }
/// What nobody needs any more once it's gone, and whether that's to go too. Nobody misses it, and it can be fetched again, so it goes unless the user says otherwise.
#[derive(Clone, PartialEq, Debug)]
pub enum Runs { /** Flatpak hasn't said yet. */ Look, /** Nothing. */ None, Free(Spare, bool) }
impl Runs {
    fn new(s: Option<Spare>) -> Self { s.map_or(Runs::None, |s| Runs::Free(s, true)) }
    /// Flatpak has said something. It's true if there's something to read now. How much it frees may come later than what it is.
    fn hear(&mut self, s: Option<Spare>) -> bool {
        match (self, s) {
            (r @ Runs::Look, s) => { *r = Runs::new(s); *r != Runs::None }
            (Runs::Free(old, _), Some(s)) if old.refs == s.refs && s.size.is_some() => { old.size = s.size; false }
            _ => false,
        }
    }
    fn tick(&mut self) { if let Runs::Free(_, on) = self { *on ^= true; } }
    /// Those that may go, for all users or for this one. None if that wasn't asked.
    fn agreed(&self, user: bool) -> Option<Vec<String>> { if let Runs::Free(s, on) = self { Some(if *on { s.refs[usize::from(user)].clone() } else { vec![] }) } else { None } }
}
/// The question is there after so long, whatever flatpak still has to say.
const LATE: Duration = Duration::from_secs(2);
/// How long the size may take once it's known what goes. Mostly it's there at once, and then it doesn't come in later.
const SIZE: Duration = Duration::from_millis(150);
/// The first that's said until then, or what comes right after it.
fn first(from: &Receiver<Option<Spare>>, end: Instant) -> Option<Option<Spare>> { let s = from.recv_timeout(end.saturating_duration_since(Instant::now())).ok()?; Some(soon(from, end.min(Instant::now() + SIZE)).unwrap_or(s)) }
/// All that's said until then. None if that's nothing.
fn soon(from: &Receiver<Option<Spare>>, end: Instant) -> Option<Option<Spare>> { let mut last = None; while let Ok(s) = from.recv_timeout(end.saturating_duration_since(Instant::now())) { last = Some(s); } last }
impl Found {
    /// What goes with the one it's about.
    pub fn along(&self, name: &str) -> Vec<String> { self.plan.iter().flatten().filter(|i| i.name != name).map(|i| i.name.clone()).collect() }
}
/// Several that are to be removed, and take others along.
#[derive(Default)]
pub struct Many { /** Their jobs, in the order they have to go in. */ tasks: Vec<u64>, may: Vec<Item>, pub along: Vec<String>, /** Those of flatpak, each with its name there and whether it's only this user's. */ flats: Vec<(u64, String, bool)>, /** What nobody needs any more after all of those. */ pub spare: Option<(Spare, bool)>, /** AppImages, which only go along with the others. */ images: Vec<(u64, String)> }
impl Many {
    pub fn count(&self) -> usize { self.tasks.len() + self.flats.len() + self.images.len() }
    fn has(&self, id: u64) -> bool { self.tasks.contains(&id) || self.flats.iter().any(|f| f.0 == id) || self.images.iter().any(|f| f.0 == id) }
}

/// What somebody else has found out for a job.
pub enum Looked {
    /** What installing takes, and what would have to go. */ Get(u64, Result<(Work, Vec<Item>), Why>),
    /** The same for one that has to be built. */ Make(u64, Result<(Arc<Make>, Vec<Item>), Why>), /** The recipe somebody wants to read. */ Read(u64, Result<Arc<Recipe>, Why>),
    /** What the AI has made of these recipes. */ Judged(u64, Vec<(Arc<Recipe>, Result<Verdict, String>)>),
    /** What removing one takes. */ Leave(u64, Found), /** What nobody needs then, if that took longer. */ Spare(u64, Option<Spare>),
    /** What removing several takes: all of what goes, and which of them can't. */ Many(Many, Vec<(u64, Why)>),
}

impl Manager {
    pub fn name_of(&self, i: u32) -> Name { (self.stock.kind(i) == Kind::Flat, self.stock.name(i).to_owned()) }
    pub fn task_named(&self, n: &Name) -> Option<&Task> { self.tasks.iter().find(|t| t.name == *n) }
    pub fn task(&self, i: u32) -> Option<&Task> { if self.tasks.is_empty() { return None; } let (flat, name) = (self.stock.kind(i) == Kind::Flat, self.stock.name(i)); let own = |t: &&Task| t.name.0 == flat && t.name.1 == name; self.tasks.iter().find(own).or_else(|| self.tasks.iter().find(|t| t.name.0 == flat && t.more.iter().any(|m| m == name))) }
    pub fn task_mut(&mut self, id: u64) -> Option<&mut Task> { self.tasks.iter_mut().find(|t| t.id == id) }
    /// How many haven't come to an end.
    pub fn at_work(&self) -> usize { self.tasks.iter().filter(|t| t.is_on()).count() }
    /// The job the details are about: that of the program that's shown, or one that isn't in any list.
    pub fn shown_task(&self) -> Option<&Task> { self.loose.and_then(|id| self.tasks.iter().find(|t| t.id == id)).or_else(|| self.task(self.now()?)) }

    fn next_id(&mut self) -> u64 { self.count += 1; self.count }
    /// Notes a new one. None if there's one for it already that isn't over.
    fn note(&mut self, name: Name, title: String, what: What, again: Again) -> Option<u64> {
        if self.task_named(&name).is_some_and(Task::is_on) { return None; }
        let id = self.next_id();
        self.tasks.retain(|t| t.name != name);
        self.over.retain(|o| o.name != name);
        self.tasks.push(Task { id, name, more: vec![], title, what, at: At::Look, part: 0.0, free: true, since: Instant::now(), lines: vec![], log: None, seen: 0, ready: None, again, quit: None, knew: false, after: None });
        Some(id)
    }
    /// Finds something out on another thread. Without anybody who'd do it there's nothing to find out.
    fn look(&self, f: impl FnOnce() -> Looked + Send + 'static) { self.looks(|say| say(f())); }
    /// The same for what isn't all known at once.
    fn looks(&self, f: impl FnOnce(&dyn Fn(Looked)) + Send + 'static) { if self.lanes.is_none() { return; } let (t, w) = (self.to.clone(), self.waker.clone()); std::thread::spawn(move || f(&|l| { t.send(Msg::Looked(l)).ok(); w.wake(); })); }

    /// Begins with a job. Everything that changes something comes through here.
    pub fn start(&mut self, j: Job) {
        match j {
            Job::Install(v) => for i in v { self.get(i, false); },
            Job::Remove(v) => self.remove_many(v),
            Job::File(p) => self.get_file(p),
            Job::Renew(v) => for i in v { self.renew_one(i, None); },
            Job::All => {
                // Whatever is built should find the new system, so that's first.
                let whole = self.renew_whole(false).or_else(|| self.task_named(&(false, WHOLE.into())).filter(|t| t.is_on()).map(|t| t.id));
                for i in self.stock.updates().to_vec() { if !self.is_unsafe(i) { self.renew_one(i, whole); } }
            }
        }
    }
    /// All that the repositories have in a newer version, and what that is called.
    fn whole(&self) -> (Vec<String>, String) {
        let v: Vec<u32> = self.stock.updates().iter().copied().filter(|i| self.stock.new_one(*i).is_some_and(|n| n.by == By::Repo)).collect();
        (v.iter().map(|i| self.stock.name(*i).to_owned()).collect(), if let [one] = v[..] { self.stock.title(one).to_owned() } else { count!(v.len(), "{} package", "{} packages", "{} 个软件", v.len()) })
    }
    fn renew_whole(&mut self, anyway: bool) -> Option<u64> {
        let (more, title) = self.whole();
        if more.is_empty() { return None; }
        let id = self.note((false, WHOLE.into()), title, What::Renew, Again::Listed)?;
        if let Some(t) = self.task_mut(id) { t.more = more; }
        self.anyway(id, anyway);
        let cache = self.cache.clone();
        self.look(move || Looked::Get(id, takes_whole(cache)));
        Some(id)
    }
    /// It's only now known what there is, and nothing has been done about it.
    pub fn recount(&mut self) {
        let (more, title) = self.whole();
        if let Some(t) = self.tasks.iter_mut().find(|t| t.name.1 == WHOLE && matches!(t.at, At::Look | At::Ask(_) | At::Wait | At::Password)).filter(|_| !more.is_empty()) { (t.more, t.title) = (more, title); }
    }
    /// One that isn't from the repositories, `after` those.
    fn renew_one(&mut self, i: u32, after: Option<u64>) {
        let Some(new) = self.stock.new_one(i).filter(|n| n.by != By::Repo) else { return };
        if self.task(i).is_some_and(Task::is_on) { return; }
        let (by, refs, name, title) = (new.by, new.refs.clone(), self.name_of(i), self.stock.title(i).to_owned());
        // Whatever comes from the same recipe is built with it, and needs to be of the same version most of the time.
        let base = |i: u32| Some(self.stock.base(i)).filter(|b| !b.is_empty()).unwrap_or(self.stock.name(i)).to_owned();
        let more = if by == By::Flat { vec![] } else { let own = base(i); self.stock.updates().iter().copied().filter(|o| *o != i && self.stock.new_one(*o).is_some_and(|n| matches!(n.by, By::Aur | By::Git)) && base(*o) == own).map(|o| self.stock.name(o).to_owned()).collect() };
        let Some(id) = self.note(name, title, What::Renew, Again::Listed) else { return };
        if by == By::Flat { return self.queue(id, Work::Flats(refs), false); }
        let Some(t) = self.task_mut(id) else { return };
        // That it's dangerous isn't said where it's asked for, so there's a question once it's known what it takes.
        (t.more, t.after) = (more, after);
        if after.is_some() { t.at = At::Wait; } else { self.look_up(id); }
    }
    /// Finds out what building one that's from the AUR takes.
    fn look_up(&mut self, id: u64) {
        let (quit, p) = Quit::new();
        let Some(t) = self.task_mut(id) else { return };
        (t.quit, t.at, t.after) = (Some(quit), At::Look, None);
        let names = if t.what == What::Renew { std::iter::once(t.name.1.clone()).chain(t.more.iter().cloned()).collect() } else { super::front::together(&t.name.1) };
        let renew = t.what == What::Renew;
        let w = self.wish(names, renew);
        self.look(move || Looked::Make(id, { let _turn = LOOKS.enter(); if p.cancel.load(Relaxed) { Err(Why::Say(String::new())) } else { recipe::resolve(&w, &p).map(|(m, go)| (Arc::new(m), go)) } }));
    }
    fn get(&mut self, i: u32, anyway: bool) {
        let (name, title, kind) = (self.name_of(i), self.stock.title(i).to_owned(), self.stock.kind(i));
        let from = self.stock.from(i).to_owned();
        if kind == Kind::Aur { return self.get_made(i, name, title); }
        let Some(id) = self.note(name.clone(), title, What::Install, Again::Listed) else { return };
        // flatpak has to ask the network first, and does so when it's its turn.
        if kind == Kind::Flat { return self.queue(id, Work::Flat(name.1), false); }
        self.anyway(id, anyway);
        // Some belong together. What no repository has of them isn't missed.
        self.look(move || Looked::Get(id, { let more = pacman::there(&super::front::together(&name.1)[1..]); takes(std::iter::once(format!("{from}/{}", name.1)).chain(more.into_iter().map(|t| format!("{}/{}", t.repo, t.name))).collect()) }));
    }
    fn get_made(&mut self, i: u32, name: Name, title: String) {
        let Some(id) = self.note(name, title, What::Install, Again::Listed) else { return };
        let knew = self.danger(i).is_some();
        if let Some(t) = self.task_mut(id) { t.knew = knew; }
        self.look_up(id);
    }
    /// What's asked for with one of the AUR's, with the recipes that were read already.
    fn wish(&mut self, names: Vec<String>, renew: bool) -> Wish {
        self.seen.retain(|s| s.0.elapsed() < FRESH);
        Wish { names, from: self.prefs.aur, cache: self.cache.clone(), seen: self.seen.iter().map(|s| s.1.clone()).collect(), renew }
    }
    /// Shows the files that would be built.
    pub fn read(&mut self) {
        let (id, now) = (self.next_id(), self.now());
        self.ui.file.to(0.0);
        self.ui.names.to(0.0);
        let own = self.shown_task().filter(|t| matches!(t.at, At::Decide(_))).and_then(Task::make).and_then(|m| { let main = m.main()?.recipe.clone(); Some(std::iter::once(main.clone()).chain(m.parts.iter().map(|p| p.recipe.clone()).filter(|r| r.base != main.base)).collect::<Vec<_>>()) });
        let name = now.map(|i| self.stock.name(i).to_owned()).unwrap_or_default();
        self.seen.retain(|s| s.0.elapsed() < FRESH);
        let own = own.or_else(|| self.seen.iter().find(|s| s.1.info.packages().any(|n| n == name)).map(|s| vec![s.1.clone()]));
        // What a recipe has made itself is the news.
        let new = self.shown_task().and_then(|t| if let At::Decide(d) = &t.at { Some(viewer::scripts(&d.odd)) } else { None }).unwrap_or_default();
        if let Some(v) = own { self.reading = Some(Reading::new(id, Some(Ok(new.into_iter().chain(viewer::sheets(&v)).collect())), None)); }
        else if now.is_some_and(|i| self.stock.kind(i) == Kind::Aur) {
            let (quit, p) = Quit::new();
            let (from, cache) = (self.prefs.aur, self.cache.clone());
            self.reading = Some(Reading::new(id, None, Some(quit)));
            self.look(move || Looked::Read(id, recipe::read(&name, from, &cache, &p)));
        } else { return; }
        self.dialog = Some(Dialog::Files);
        self.menu = None;
    }
    fn anyway(&mut self, id: u64, on: bool) { self.anyway.retain(|i| *i != id); if on { self.anyway.push(id); } }
    fn get_file(&mut self, p: PathBuf) {
        let Some(f) = self.file.as_ref().filter(|f| f.path == p) else { return };
        let title = f.title.clone();
        if f.is_image() { return self.get_image(p, title); }
        if let Some(id) = f.flat() { if let Some(t) = self.note((true, id.clone()), title, What::Install, Again::File(p)) { self.loose = Some(t); self.queue(t, Work::Flat(id), false); } return; }
        if let Some(v) = f.targets() { let name = jobs::names(&v)[0].to_owned(); if let Some(t) = self.note((false, name), title, What::Install, Again::File(p)) { self.loose = Some(t); self.look(move || Looked::Get(t, takes(v))); } return; }
        let Some(shown) = f.shown() else { return };
        let Some(id) = self.note((false, shown.name.clone()), title, What::Install, Again::File(p)) else { return };
        self.loose = Some(id);
        self.look(move || Looked::Get(id, takes_file(shown)));
    }
    fn get_image(&mut self, p: PathBuf, title: String) {
        // Its name is only one among those that aren't in any list.
        let name = (false, format!("/{}", p.display()));
        if self.task_named(&name).is_some_and(Task::is_on) { return; }
        let Some((image, needs)) = self.file.as_mut().and_then(File::take_image) else { return };
        let Some(id) = self.note(name, title, What::Install, Again::File(p)) else { return };
        self.loose = Some(id);
        match needs { None => self.queue(id, Work::Image(image, vec![]), false), Some(n) => self.look(move || Looked::Get(id, takes_tool(n).map(|v| (Work::Image(image, v), vec![])))) }
    }
    fn queue(&mut self, id: u64, w: Work, anyway: bool) {
        let Some(t) = self.task_mut(id) else { return };
        (t.at, t.ready) = (At::Wait, None);
        if let Work::Make { make, gone, odd } = &w { t.again = Again::Made(make.clone(), gone.clone(), odd.clone()); }
        let (title, what) = (t.title.clone(), t.what);
        if let Some(l) = &self.lanes { l.add(id, title, what, w, anyway); }
    }

    /// Asks whether the program that's shown is to go.
    pub fn leave(&mut self, i: u32) {
        if self.stock.has(i).is_none() || !self.stock.is_sound(i) || self.task(i).is_some_and(Task::is_on) { return; }
        let name = self.name_of(i);
        let id = self.next_id();
        self.forget(&name);
        let (quit, p) = Quit::new();
        self.leaving = Some(Leaving { name: name.clone(), id, since: Instant::now(), found: None, runs: None, all: false, quit });
        self.panel(false, None);
        self.dialog = Some(Dialog::Leave);
        self.ui.leave.to(0.0);
        self.ui.leave.bar.turn();
        self.ui.card.put(0.0);
        if !name.0 { return self.look(move || Looked::Leave(id, found(&name, &p.cancel, Runs::None))); }
        let user = self.stock.has(i).is_some_and(|o| o.user);
        let (to, from) = channel();
        let (n, gone, end) = (name.1.clone(), self.going(), Instant::now() + LATE);
        self.looks(move |say| spare::without(&[(n, user)], &gone, &|s| { to.send(s.clone()).ok(); say(Looked::Spare(id, s)); }));
        self.look(move || Looked::Leave(id, { let mut f = found(&name, &p.cancel, Runs::Look); if let Some(s) = first(&from, end) { f.spare.hear(s); } f }));
    }
    /// Those of flatpak's that the user has already said are to go. If one stays after all, so does what it needs: that's looked at once more before it goes.
    fn going(&self) -> Vec<(String, bool)> { self.tasks.iter().filter(|t| t.name.0 && t.what == What::Remove && matches!(t.at, At::Wait | At::Password | At::Run(_))).filter_map(|t| Some((t.name.1.clone(), self.stock.has(self.stock.find(true, &t.name.1)?)?.user))).collect() }
    /// How long the question still waits before it's there.
    pub fn holds(&self) -> Option<Duration> { self.leaving.as_ref().filter(|l| l.found.is_none()).and_then(|l| HOLD.checked_sub(l.since.elapsed())).filter(|d| !d.is_zero()) }
    /// The question that's asked just now, once it says all that goes.
    pub fn question(&self) -> Option<u64> { match self.dialog? { Dialog::Leave => self.leaving.as_ref().filter(|l| l.found.is_some()).map(|l| l.id), Dialog::Many => self.many.first().and_then(|m| m.tasks.first().copied().or(m.flats.first().map(|f| f.0)).or(m.images.first().map(|f| f.0))), _ => None } }
    /// It isn't asked any more whether that one goes.
    pub fn stay(&mut self) { self.leaving = None; self.dialog.take_if(|d| *d == Dialog::Leave); }
    pub fn tick(&mut self, n: usize) { if let Some(l) = self.leaving.as_mut().and_then(|l| l.found.as_mut()?.left.get_mut(n)) { l.1 ^= true; } }
    pub fn tick_spare(&mut self) {
        match self.dialog { Some(Dialog::Leave) => if let Some(f) = self.leaving.as_mut().and_then(|l| l.found.as_mut()) { f.spare.tick(); }, Some(Dialog::Many) => if let Some((_, on)) = self.many.first_mut().and_then(|m| m.spare.as_mut()) { *on ^= true; }, _ => {} }
    }
    /// The user has said that it's to go, with what's shown.
    pub fn gone(&mut self) {
        let Some(Leaving { name, found: Some(Found { plan: Ok(may), left, spare }), .. }) = self.leaving.take_if(|l| l.found.as_ref().is_some_and(|f| f.plan.is_ok())) else { return };
        self.stay();
        let left: Vec<PathBuf> = left.into_iter().filter(|l| l.1).map(|l| l.0.path).collect();
        let i = self.stock.find(name.0, &name.1);
        let title = i.map_or_else(|| name.1.clone(), |i| self.stock.title(i).to_owned());
        let user = i.and_then(|i| self.stock.has(i)).is_some_and(|o| o.user);
        let Some(id) = self.note(name.clone(), title, What::Remove, Again::Listed) else { return };
        self.queue(id, if name.0 { Work::Out { id: name.1, user, left, spare: spare.agreed(user) } } else if let Some(i) = image(&name) { Work::Away { id: i.into(), left } } else { Work::Drop { name: name.1, may, left } }, false);
    }
    /// Several at once, without asking for each. Only if they take others along that's said first.
    fn remove_many(&mut self, v: Vec<u32>) {
        let (mut tasks, mut flats, mut images) = (vec![], vec![], vec![]);
        for i in v {
            let (name, title, user) = (self.name_of(i), self.stock.title(i).to_owned(), self.stock.has(i).is_some_and(|o| o.user));
            let Some(id) = self.note(name.clone(), title, What::Remove, Again::Listed) else { continue };
            if name.0 { flats.push((id, name.1, user)); } else if let Some(i) = image(&name) { images.push((id, i.to_owned())); } else { tasks.push((id, name.1)); }
        }
        // None of them goes before it's known whether there's something to ask.
        if !(tasks.is_empty() && flats.is_empty()) { self.look_many(tasks, flats, images); } else { self.go_all(Many { images, ..Default::default() }); }
    }
    fn look_many(&self, tasks: Vec<(u64, String)>, flats: Vec<(u64, String, bool)>, images: Vec<(u64, String)>) { let gone = self.going(); self.look(move || {
        let names: Vec<_> = flats.iter().map(|f| (f.1.clone(), f.2)).collect();
        let ((to, from), end) = (channel(), Instant::now() + LATE);
        std::thread::spawn(move || spare::without(&names, &gone, &|s| { to.send(s).ok(); }));
        let (m, bad) = many(tasks);
        // The others don't wait for a flatpak that says nothing.
        let free = soon(&from, end).flatten();
        Looked::Many(Many { flats, images, spare: free.map(|s| (s, true)), ..m }, bad)
    }); }
    /// Without those that were taken back meanwhile. None if nothing is left, or if it has to be found out once more what goes: that was for all of them together.
    fn still(&self, m: Many) -> Option<Many> {
        let name = |id: &u64| self.tasks.iter().find(|t| t.id == *id).map(|t| (*id, t.name.1.clone()));
        let (tasks, flats): (Vec<_>, Vec<_>) = (m.tasks.iter().filter_map(name).collect(), m.flats.iter().filter(|f| name(&f.0).is_some()).cloned().collect());
        let images: Vec<_> = m.images.iter().filter(|f| name(&f.0).is_some()).cloned().collect();
        if tasks.len() < m.tasks.len() && !tasks.is_empty() || flats.len() < m.flats.len() && !flats.is_empty() && m.spare.is_some() { self.look_many(tasks, flats, images); return None; }
        let spare = m.spare.filter(|_| !flats.is_empty());
        Some(Many { flats, spare, images, ..m }).filter(|m| !tasks.is_empty() || !m.flats.is_empty() || !m.images.is_empty())
    }
    fn go_all(&mut self, m: Many) {
        for id in m.tasks { if let Some(n) = self.task_mut(id).map(|t| t.name.1.clone()) { self.queue(id, Work::Drop { name: n, may: m.may.clone(), left: vec![] }, false); } }
        // Each may take all of it along. It's the last one that leaves nobody who needs it.
        let spare = m.spare.map_or(Runs::None, |(s, on)| Runs::Free(s, on));
        for (t, id, user) in m.flats { self.queue(t, Work::Out { id, user, left: vec![], spare: spare.agreed(user) }, false); }
        for (t, id) in m.images { self.queue(t, Work::Away { id, left: vec![] }, false); }
    }
    pub fn all_gone(&mut self) {
        if self.many.is_empty() || self.dialog.take_if(|d| *d == Dialog::Many).is_none() { return; }
        let m = self.many.remove(0);
        self.go_all(m);
    }
    /// Closing that dialog means no, and they're ticked as before.
    pub fn none_gone(&mut self) {
        if self.many.is_empty() { return; }
        let m = self.many.remove(0);
        let (gone, left): (Vec<Task>, Vec<Task>) = std::mem::take(&mut self.tasks).into_iter().partition(|t| m.has(t.id));
        self.tasks = left;
        if self.tab != Tab::Has || self.prefs.view != View::List { return; }
        let mut back: Vec<u32> = gone.iter().filter_map(|t| self.stock.find(t.name.0, &t.name.1)).filter(|i| self.can_mark(*i) && !self.chosen.contains(i)).collect();
        back.append(&mut self.chosen);
        self.chosen = back;
    }

    pub fn stop_task(&mut self, id: u64) {
        let Some(t) = self.task_mut(id) else { return };
        match t.at { At::Wait if t.after.is_some() => self.drop_task(id), At::Look | At::Choose(_) | At::Review(_) | At::Ask(_) | At::Decide(_) | At::Failed(_) => self.drop_task(id), At::Done(_) => {} _ => if let Some(l) = &self.lanes { l.stop(id); } }
    }
    /// What waits for it has nothing to wait for any more.
    fn drop_task(&mut self, id: u64) { self.tasks.retain(|t| t.id != id && t.after != Some(id)); if self.loose == Some(id) { self.loose = None; } }
    /// What the user has been asked is fine.
    pub fn agree_task(&mut self, id: u64) {
        let Some(t) = self.task_mut(id) else { return };
        let (At::Ask(go) | At::Decide(Decide { go, .. })) = &t.at else { return };
        let go = go.clone();
        let Some(mut w) = t.ready.take() else { return };
        if let Work::Get { gone, .. } | Work::File { gone, .. } | Work::Make { gone, .. } | Work::Renew { gone, .. } = &mut w { *gone = go; }
        let anyway = self.anyway.contains(&id);
        self.queue(id, w, anyway);
    }
    /// Tries one that failed once more. Whoever does so knows by then that the last time was cut off.
    pub fn again(&mut self, id: u64) {
        let Some(i) = self.tasks.iter().position(|t| t.id == id && matches!(t.at, At::Failed(_))) else { return };
        // It would only come to the same.
        if matches!(self.tasks[i].at, At::Failed(Why::Never(_))) { return self.drop_task(id); }
        let t = self.tasks.remove(i);
        let anyway = matches!(t.at, At::Failed(Why::Pacman(Trouble::Left)));
        match (t.what, t.again) {
            // What was built and decided about stays so. Only if it's not there any more, or the system has changed, all of that is looked at anew.
            (What::Install | What::Renew, Again::Made(make, gone, odd)) if matches!(&t.at, At::Failed(Why::Build | Why::NoAgent | Why::Pacman(Trouble::Offline | Trouble::Server | Trouble::Space | Trouble::Write | Trouble::Locked | Trouble::Left))) => if let Some(id) = self.note(t.name, t.title, t.what, Again::Listed) { if let Some(n) = self.task_mut(id) { n.more = t.more; } self.queue(id, Work::Make { make, gone, odd }, anyway); },
            (What::Install, Again::File(p)) => { self.dropped(p); }
            (What::Renew, _) if t.name.1 == WHOLE => { let id = self.renew_whole(anyway); if self.loose.is_some() { self.loose = id; } }
            (What::Renew, _) => if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.renew_one(i, None); },
            (What::Install, _) => if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.get(i, anyway); },
            (What::Remove, _) => if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.leave(i); },
        }
    }
    /// One that failed isn't kept any longer than somebody looks at it.
    fn forget(&mut self, n: &Name) { self.tasks.retain(|t| t.name != *n && !(t.name.0 == n.0 && t.more.contains(&n.1)) || t.is_on()); }
    pub fn forget_shown(&mut self) { if let Some(i) = self.now() { let n = self.name_of(i); self.forget(&n); } if let Some(id) = self.loose.take() { self.tasks.retain(|t| t.id != id || t.is_on()); } }

    /// Has the one the user has chosen look at the recipes of this one that nobody has looked at. If nobody is chosen it waits for that.
    pub fn look_through(&mut self, id: u64) {
        let who = setup::who(&self.prefs);
        if self.prefs.ai.is_none() || who.as_ref().is_some_and(|w| !w.is_whole() || !ai::is_there(w.review)) { return; }
        let Some(who) = who else { return self.decide(id, &[]) };
        self.judged.retain(|j| j.0.elapsed() < FRESH);
        let judged = &self.judged;
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else { return };
        let Some(make) = t.make().cloned() else { return };
        let (At::Choose(go) | At::Decide(Decide { go, .. })) = &t.at else { return };
        let new: Vec<(Arc<Recipe>, String)> = make.parts.iter().filter(|p| p.known == Known::New && !judged.iter().any(|j| is_same(&j.1, &p.recipe))).map(|p| (p.recipe.clone(), if p.names.contains(&make.name) { make.name.clone() } else { p.names[0].clone() })).collect();
        t.at = At::Review(go.clone());
        if new.is_empty() { return self.decide(id, &[]); }
        let (quit, p) = Quit::new();
        t.quit = Some(quit);
        self.look(move || Looked::Judged(id, { let r = review::all(&new, &who, &p); new.into_iter().map(|n| n.0).zip(r).collect() }));
    }
    /// All that can be known about it is known, and the user has to say whether it's fine.
    fn decide(&mut self, id: u64, now: &[(Arc<Recipe>, Result<Verdict, String>)]) {
        let judged = &self.judged;
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else { return };
        let (At::Choose(go) | At::Review(go)) = &t.at else { return };
        let (go, Some(make)) = (go.clone(), t.make()) else { return };
        let known: Vec<(Arc<Recipe>, Said)> = now.iter().map(|(r, v)| (r.clone(), match v { Ok(v) => Said::Judged(v.clone()), Err(e) => Said::Failed(e.clone()) })).chain(judged.iter().map(|j| (j.1.clone(), Said::Judged(j.2.clone())))).collect();
        let said = doubts(make, t.knew, &known);
        (t.at, t.quit) = (At::Decide(Decide { go, said, odd: vec![] }), None);
    }
    /// Somebody has been chosen for that, or nobody is to do it. All that have waited for it go on.
    pub fn chosen_ai(&mut self) {
        if !self.is_set() { return; }
        if self.prefs.ai.is_none() { self.prefs.ai = Some(Review::Off); self.prefs.save(); }
        self.dialog = None;
        for id in self.tasks.iter().filter(|t| matches!(t.at, At::Choose(_))).map(|t| t.id).collect::<Vec<_>>() { self.look_through(id); }
    }
    /// What's chosen can do it, or nobody is to.
    pub fn is_set(&self) -> bool { setup::who(&self.prefs).is_none_or(|w| w.is_whole()) }
    /// Nobody was chosen, so none of them is installed.
    pub fn none_chosen(&mut self) { for id in self.tasks.iter().filter(|t| matches!(t.at, At::Choose(_))).map(|t| t.id).collect::<Vec<_>>() { self.drop_task(id); } }
    /// As soon as nothing else is being asked: whether several may go, or who's to look at recipes.
    pub fn ask_next(&mut self) {
        if self.dialog.is_some() || self.menu.is_some() { return; }
        while !self.many.is_empty() {
            let m = self.many.remove(0);
            if let Some(m) = self.still(m) { self.many.insert(0, m); return self.dialog = Some(Dialog::Many); }
        }
        if self.tasks.iter().any(|t| matches!(t.at, At::Choose(_))) { self.set(Dialog::Review); }
    }
    pub fn looked(&mut self, l: Looked) {
        match l {
            Looked::Get(id, r) => {
                let anyway = self.anyway.contains(&id);
                let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && t.at == At::Look) else { return };
                match r {
                    Err(w) => self.fail(id, w),
                    Ok((w, go)) if go.is_empty() => self.queue(id, w, anyway),
                    Ok((w, go)) => {
                        let whole = t.name.1 == WHOLE;
                        (t.ready, t.at) = (Some(w), At::Ask(go));
                        // It's about all of them, so it's asked whatever is shown.
                        if whole { self.loose = Some(id); }
                    }
                }
            }
            Looked::Make(id, r) => {
                let anyway = self.anyway.contains(&id);
                let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && t.at == At::Look) else { return };
                let (make, go) = match r { Ok(r) => r, Err(w) => return t.at = At::Failed(w) };
                let said = doubts(&make, t.knew, &[]);
                let new = said.iter().any(|s| s.2 == Said::Nobody);
                let w = Work::Make { make, gone: vec![], odd: vec![] };
                if said.is_empty() && go.is_empty() { return self.queue(id, w, anyway); }
                (t.ready, t.at) = (Some(w), if new { At::Choose(go) } else if said.is_empty() { At::Ask(go) } else { At::Decide(Decide { go, said, odd: vec![] }) });
                if new { self.look_through(id); }
            }
            Looked::Judged(id, v) => {
                let now = Instant::now();
                for (r, v) in &v { if let Ok(v) = v { self.judged.push((now, r.clone(), v.clone())); } }
                self.decide(id, &v);
            }
            Looked::Read(id, r) => {
                if let Ok(r) = &r { self.seen.push((Instant::now(), r.clone())); }
                if let Some(o) = self.reading.as_mut().filter(|o| o.id == id) { o.sheets = Some(r.map(|r| viewer::sheets(&[r]))); }
            }
            Looked::Leave(id, f) => if let Some(l) = self.leaving.as_mut().filter(|l| l.id == id) { l.found = Some(f); if let (Some(f), Some(s)) = (&mut l.found, l.runs.take()) { f.spare.hear(s); } },
            // It wasn't there to be read until now.
            Looked::Spare(id, s) => if let Some(l) = self.leaving.as_mut().filter(|l| l.id == id) { match &mut l.found { Some(f) => if f.spare.hear(s) { self.ui.asked = None; }, None => l.runs = Some(s) } },
            Looked::Many(m, bad) => {
                for (id, w) in bad { if let Some(t) = self.task_mut(id) { t.at = At::Failed(w); } }
                let Some(m) = self.still(m) else { return };
                if (m.along.is_empty() || m.tasks.is_empty()) && m.spare.is_none() { self.go_all(m); } else { self.many.push(m); }
            }
        }
    }
    pub fn job_news(&mut self, id: u64, n: News) {
        let Some(t) = self.task_mut(id) else { return };
        match n {
            News::Began(l) => (t.log, t.seen, t.at, t.since) = (Some(l), 0, At::Run(Doing::Prepare), Instant::now()),
            News::Password => t.at = At::Password,
            News::Now(d, p, free) => {
                if !matches!(&t.at, At::Run(o) if crate::app::same(o, &d)) { t.since = Instant::now(); }
                (t.at, t.part, t.free) = (At::Run(d), t.part.max(p), free);
            }
            News::Named(i) => { let n = (false, format!("{IMAGE}{i}")); t.name.clone_from(&n); self.tasks.retain(|t| t.id == id || t.name != n || t.is_on()); }
            // The list has to know as well before it's over. Otherwise it would be installed and not installed for a moment.
            News::Over(Ok(say)) => { (t.at, t.part, t.free) = (At::Done(say), 1.0, false); self.ask(Ask::Over); }
            News::Over(Err(End::Back)) => self.drop_task(id),
            // It's built, and waits for the user to say whether it's fine like that.
            News::Over(Err(End::Why(Why::Odd(odd, go)))) if let Again::Made(make, ..) = &t.again => {
                (t.ready, t.free, t.part) = (Some(Work::Make { make: make.clone(), gone: vec![], odd: odd.clone() }), true, 0.0);
                t.at = At::Decide(Decide { go, said: vec![], odd });
            }
            News::Over(Err(End::Why(w))) => { t.hear(); t.free = false; self.fail(id, w); }
        }
    }
    fn fail(&mut self, id: u64, w: Why) { if let Some(t) = self.task_mut(id) { t.at = At::Failed(w); } self.tasks.retain(|t| t.after != Some(id)); }
    /// There's a new list: what was done is over now.
    pub fn settle_tasks(&mut self) {
        let (done, left): (Vec<Task>, Vec<Task>) = std::mem::take(&mut self.tasks).into_iter().partition(|t| matches!(t.at, At::Done(_)));
        self.tasks = left;
        for t in done {
            let At::Done(say) = t.at else { continue };
            for n in self.tasks.iter().filter(|n| n.after == Some(t.id)).map(|n| (n.id, n.name.clone())).collect::<Vec<_>>() {
                // It may be in a repository by now, or have come with something else.
                match self.stock.find(false, &n.1.1).and_then(|i| self.stock.new_one(i)).map(|n| n.by) { Some(By::Aur | By::Git) => self.look_up(n.0), _ => self.drop_task(n.0) }
            }
            // Not in any list until now.
            if self.loose == Some(t.id) { self.loose = None; if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.show(i); } }
            self.over.insert(0, Over { name: t.name, title: t.title, say: say.unwrap_or_else(|| t.what.done().into()) });
        }
    }

    /// The list of jobs, open or closed. What's over has been seen once it closes, but for the one that's gone to and the one that's shown.
    pub fn panel(&mut self, on: bool, to: Option<u64>) {
        if self.panel && !on { self.over.clear(); let keep = self.shown_task().map(|t| t.id); self.tasks.retain(|t| t.is_on() || [keep, to].contains(&Some(t.id))); }
        self.panel = on && (!self.tasks.is_empty() || !self.over.is_empty());
    }
    /// Goes to the program a job is for.
    pub fn show_task(&mut self, id: u64) {
        let Some(n) = self.task_mut(id).map(|t| t.name.clone()) else { return };
        self.panel(false, Some(id));
        if !self.go_to(&n) { self.loose = Some(id); }
    }
    pub fn show_over(&mut self, n: usize) { if let Some(n) = self.over.get(n).map(|o| o.name.clone()) { self.panel(false, None); self.go_to(&n); } }
    fn go_to(&mut self, n: &Name) -> bool {
        let Some(i) = self.stock.find(n.0, &n.1) else { return false };
        let a = if self.prefs.view == View::Cards { self.stock.main(i) } else { i };
        self.settle();
        self.close();
        if self.now() != Some(i) { if self.items.contains(&a) { self.forget_shown(); self.pick(a, i); } else { self.show(i); } }
        self.loose = None;
        true
    }
}

/// Lets only so many in at once.
struct Gate { most: usize, inside: std::sync::Mutex<usize>, left: std::sync::Condvar }
impl Gate {
    const fn new(most: usize) -> Self { Gate { most, inside: std::sync::Mutex::new(0), left: std::sync::Condvar::new() } }
    fn enter(&self) -> Inside<'_> { let mut n = self.inside.lock().unwrap(); while *n >= self.most { n = self.left.wait(n).unwrap(); } *n += 1; Inside(self) }
}
struct Inside<'a>(&'a Gate);
impl Drop for Inside<'_> { fn drop(&mut self) { *self.0.inside.lock().unwrap() -= 1; self.0.left.notify_one(); } }

/// What updating all of the repositories takes, by lists that are of right now, and what goes for something new. Without a network it's by those there are, and what's missing shows later.
fn takes_whole(cache: PathBuf) -> Result<(Work, Vec<Item>), Why> {
    super::fresh::refresh(&cache, SystemTime::now());
    let w = super::fresh::whole(&cache, &pacman::locals())?;
    Ok((Work::Renew { cache, gone: vec![] }, w.gone.into_iter().map(|g| g.0).collect()))
}
/// What there is to decide about these. `knew`: that the program itself is dangerous was said before. `judged`: what came of those that were looked at only now.
fn doubts(m: &Make, knew: bool, judged: &[(Arc<Recipe>, Said)]) -> Vec<(String, bool, Said)> {
    let main = m.main().map(|p| &p.recipe.base);
    let mut v: Vec<_> = m.parts.iter().filter_map(|p| {
        let own = Some(&p.recipe.base) == main;
        let said = match &p.known { Known::Fine => return None, Known::Unsafe(..) if own && knew => return None, Known::Unsafe(n, why) => Said::Unsafe(*n, why.clone()), Known::New => judged.iter().find(|j| is_same(&j.0, &p.recipe)).map_or(Said::Nobody, |j| j.1.clone()) };
        Some((if own { m.name.clone() } else { p.names[0].clone() }, own, said))
    }).collect();
    v.sort_by_key(|s| !s.1);
    v
}
/// What installing one from a repository takes, and what would have to go for it.
fn takes(targets: Vec<String>) -> Result<(Work, Vec<Item>), Why> {
    let l = pacman::locals();
    let p = pacman::plan(&targets, &l).map_err(Why::Pacman)?;
    let go = may_go(&p, &jobs::names(&targets), &l)?;
    Ok((Work::Get { targets, gone: vec![] }, go))
}
/// The package that something needs to start, from whichever repository has it.
fn takes_tool(name: &str) -> Result<Vec<String>, Why> {
    let v = pacman::there(&[name.to_owned()]);
    let t = v.iter().find(|t| t.name == name).map(|t| vec![format!("{}/{name}", t.repo)]).ok_or(Why::Pacman(Trouble::Needs(name.into())))?;
    match takes(t)? { (Work::Get { targets, .. }, go) if go.is_empty() => Ok(targets), (_, go) => Err(Why::Pacman(Trouble::Conflict(go.into_iter().map(|g| g.name).collect()))) }
}
fn takes_file(shown: Shown) -> Result<(Work, Vec<Item>), Why> {
    let l = pacman::locals();
    let p = pacman::plan_file(&shown.file, &l).map_err(Why::Pacman)?;
    let go = may_go(&p, &[&shown.name], &l)?;
    Ok((Work::File { shown, gone: vec![] }, go))
}
/// Installed ones may go for a new one if nothing else is in the way, and nothing that stays needs them.
pub fn may_go(p: &pacman::Plan, names: &[&str], l: &[pacman::Local]) -> Result<Vec<Item>, Why> {
    let go = jobs::conflicts(p, l);
    let rest = pacman::Plan { conflicts: vec![], ..p.clone() };
    if let Some(t) = crate::find::but(&rest, names, l) { return Err(Why::Pacman(t)); }
    if go.is_empty() { return Ok(go); }
    // pacman only says so once it's about to do it.
    let stay: Vec<&pacman::Local> = l.iter().filter(|o| !p.conflicts.contains(&o.name)).collect();
    let mut hurt: Vec<String> = stay.iter().filter(|o| o.depends.iter().any(|d| { let has = |v: &pacman::Local| crate::versions::fits(&v.name, &v.version, &v.provides, d); l.iter().any(has) && !stay.iter().any(|v| has(v)) && !p.new.iter().any(has) })).map(|o| o.name.clone()).collect();
    hurt.sort();
    if hurt.is_empty() { Ok(go) } else { Err(recipe::never(&p.conflicts, &hurt)) }
}

fn found(n: &Name, no: &AtomicBool, spare: Runs) -> Found {
    let home = qingqi::home();
    if let Some(i) = image(n) {
        let k = home::get(i);
        // It says so before anything is asked, as nothing could go then.
        if k.as_ref().is_some_and(|k| home::is_running(&k.file())) { return Found { plan: Err(Why::Say(crate::stage::reason(home::No::Running))), left: vec![], spare: Runs::None }; }
        return Found { plan: Ok(vec![]), left: k.map_or(vec![], |k| left::of_image(&home, &k, no)).into_iter().map(|l| { let on = l.sure; (l, on) }).collect(), spare: Runs::None };
    }
    if n.0 { return Found { plan: Ok(vec![]), left: left::of_flat(&home, &n.1, no).into_iter().map(|l| (l, true)).collect(), spare }; }
    let plan = pacman::removal(std::slice::from_ref(&n.1)).map_err(jobs::stays);
    let left = match &plan {
        Ok(p) => {
            let l = pacman::locals();
            let own = l.iter().find(|l| l.name == n.1).map(left::names).unwrap_or_default();
            let mut others = left::others(&l, &p.iter().map(|i| i.name.clone()).collect::<Vec<_>>());
            others.extend(left::images());
            left::find(&home, &own, &others, no).into_iter().map(|l| { let on = l.sure; (l, on) }).collect()
        }
        Err(_) => vec![],
    };
    Found { plan, left, spare }
}
/// Which AppImage that is, if it's one.
fn image(n: &Name) -> Option<&str> { n.1.strip_prefix(IMAGE).filter(|_| !n.0) }
/// Which of them can go, in which order, and what goes along.
fn many(v: Vec<(u64, String)>) -> (Many, Vec<(u64, Why)>) {
    if v.is_empty() { return Default::default(); }
    let mut names: Vec<String> = v.iter().map(|t| t.1.clone()).collect();
    let mut bad = vec![];
    let plan = pacman::removal(&names).or_else(|_| {
        // Each on its own then. Some can't go because another one of them hadn't, so only what still can't without those is left.
        let id = |n: &str| v.iter().find(|t| t.1 == n).map_or(0, |t| t.0);
        while !names.is_empty() {
            match pacman::removal(&names) {
                Ok(p) => return Ok(p),
                Err(pacman::Stays::Needed(_)) => {
                    let l = pacman::locals();
                    let Some((n, w)) = names.iter().find_map(|n| { let by = needed_by(n, &names, &l); (!by.is_empty()).then(|| (n.clone(), pacman::Stays::Needed(by))) }) else { break };
                    names.retain(|o| *o != n);
                    bad.push((id(&n), jobs::stays(w)));
                }
                Err(_) => {
                    let before = names.len();
                    names.retain(|n| match pacman::removal(std::slice::from_ref(n)) { Err(w @ (pacman::Stays::Held | pacman::Stays::Other(_))) => { bad.push((id(n), jobs::stays(w))); false } _ => true });
                    if names.len() == before { break; }
                }
            }
        }
        for n in names.drain(..) { bad.push((id(&n), Why::Pacman(Trouble::Other("pacman".into())))); }
        Ok::<_, ()>(vec![])
    }).unwrap_or_default();
    let along = plan.iter().filter(|i| !v.iter().any(|t| t.1 == i.name)).map(|i| i.name.clone()).collect();
    let tasks = jobs::in_order(names, &pacman::locals()).iter().filter_map(|n| v.iter().find(|t| t.1 == *n)).map(|t| t.0).collect();
    (Many { tasks, may: plan, along, ..Default::default() }, bad)
}
/// Who'd stay and needs this one, which nothing else has.
fn needed_by(n: &str, go: &[String], l: &[pacman::Local]) -> Vec<String> {
    let stays = |o: &&pacman::Local| !go.contains(&o.name);
    let Some(own) = l.iter().find(|o| o.name == n) else { return vec![] };
    let fits = |o: &pacman::Local, d: &str| crate::versions::fits(&o.name, &o.version, &o.provides, d);
    l.iter().filter(stays).filter(|o| o.depends.iter().any(|d| fits(own, d) && !l.iter().filter(stays).any(|x| fits(x, d)))).map(|o| o.name.clone()).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use super::super::input::tests::manager;
    use super::super::stock::tests::{outdated, stock};
    use super::super::work;

    fn over(s: &mut Manager, id: u64, r: Result<Option<String>, End>) { s.job_news(id, News::Over(r)); }
    fn make(name: &str, parts: &[(&str, Known)]) -> Arc<Make> {
        Arc::new(recipe::tests::make(name, parts.iter().map(|(n, k)| (recipe::tests::one(n, ""), k.clone())).collect(), false))
    }
    fn verdict(level: Level) -> Verdict { Verdict { level, says: "x".into(), found: vec![] } }
    fn list(s: &mut Manager) { s.take(Msg::News(work::News::Stock(Box::new(stock()), true))); s.settle(); }
    fn item(n: &str) -> Item { Item { repo: "local".into(), name: n.into(), version: "1-1".into() } }
    /// The last job takes another package along.
    pub fn takes_many(s: &mut Manager) { let t = s.tasks.last().unwrap(); let m = Many { tasks: vec![t.id], may: vec![item(&t.name.1), item("lib")], along: vec!["lib".into()], ..Default::default() }; s.looked(Looked::Many(m, vec![])); }
    /// It's known what goes: so many others.
    pub fn takes(s: &mut Manager, n: usize) { let l = s.leaving.as_ref().unwrap(); let f = Found { plan: Ok(std::iter::once(item(&l.name.1)).chain((0..n).map(|n| item(&format!("library-{n}")))).collect()), left: vec![], spare: Runs::None }; let id = l.id; s.looked(Looked::Leave(id, f)); }

    #[test]
    fn all_of_the_repositories_is_one_job() {
        let new = |mark: u8| { let mut s = manager(View::List); s.take(Msg::News(work::News::Stock(Box::new(outdated(mark)), true))); s.go(super::super::stock::Tab::Up); s.settle(); s };
        let mut s = new(0);
        let of = |s: &Manager| s.tasks.iter().map(|t| format!("{} {}", t.title, t.phase(true))).collect::<Vec<_>>().join(", ");
        for _ in 0..2 { s.work(Job::All); }
        // What's built comes after it. flatpak has nothing to do with that.
        assert_eq!(of(&s), "2 个软件 准备中, Delta 等待中, Gamma 等待中, Base 等待中");
        assert!(!s.can_renew_all());
        let (id, flat) = (s.tasks[0].id, s.tasks[2].id);
        let lib = s.stock.find(false, "lib").unwrap();
        assert!([0, lib].iter().all(|i| s.task(*i).map(|t| t.id) == Some(id)));
        let work = || Work::Renew { cache: "/x".into(), gone: vec![] };
        // It's asked about whatever is shown just then.
        s.pick(6, 6);
        s.looked(Looked::Get(id, Ok((work(), vec![item("ub")]))));
        assert_eq!((s.shown_task().map(|t| t.id), s.tasks[0].at.clone()), (Some(id), At::Ask(vec![item("ub")])));
        s.agree_task(id);
        assert_eq!(s.tasks[0].at, At::Wait);
        // Then the others go on, and only once the list knows.
        over(&mut s, id, Ok(None));
        assert_eq!(s.tasks[1].at, At::Wait);
        s.settle_tasks();
        assert_eq!((s.tasks.len(), &s.tasks[0].at, s.over[0].say.as_str(), s.over[0].title.as_str()), (3, &At::Look, "已更新", "2 个软件"));
        assert!(s.task_mut(flat).is_some());
        // If it doesn't come to it, neither do those.
        for r in [Err(End::Back), Err(End::Why(Why::Say("x".into())))] {
            let mut s = new(0);
            s.work(Job::All);
            let id = s.tasks[0].id;
            s.looked(Looked::Get(id, Ok((work(), vec![]))));
            let failed = !matches!(r, Err(End::Back));
            over(&mut s, id, r);
            assert_eq!(of(&s), if failed { "2 个软件 更新失败, Gamma 等待中, Base 等待中" } else { "Gamma 等待中, Base 等待中" });
            // Somebody has seen it, and it's tried again as a whole.
            if failed { s.pick(lib, lib); s.again(id); assert_eq!(s.tasks.iter().filter(|t| t.more == ["alpha", "lib"]).count(), 1); }
        }
        // One that waits can be taken back alone, and a dangerous one isn't even there.
        let mut s = new(0);
        s.work(Job::All);
        s.stop_task(s.tasks[1].id);
        assert_eq!(s.tasks.len(), 3);
        let mut s = new(8);
        s.work(Job::All);
        assert_eq!(of(&s), "2 个软件 准备中, Gamma 等待中, Base 等待中");
        s.work(Job::Renew(vec![3]));
        let id = s.task(3).filter(|t| t.what == What::Renew).unwrap().id;
        s.looked(Looked::Make(id, Ok((make("delta-bin", &[("delta-bin", Known::Unsafe(8, "y".into()))]), vec![]))));
        assert!(matches!(&s.task(3).unwrap().at, At::Decide(d) if !d.is_calm()));
    }
    fn with_images() -> Manager { let mut s = manager(View::List); s.take(Msg::News(work::News::Stock(Box::new(super::super::stock::tests::with_images()), true))); s.go(Tab::Has); s.settle(); s }
    /// One is asked about with what it leaves, and several go right away, unless others have something to ask.
    #[test]
    fn appimages_go_like_all_others() {
        let mut s = with_images();
        let (a, z, p) = (s.stock.find(false, "/alpha").unwrap(), s.stock.find(false, "/zed").unwrap(), s.stock.find(false, "alpha").unwrap());
        s.pick(a, a);
        s.leave(a);
        let id = s.leaving.as_ref().unwrap().id;
        s.looked(Looked::Leave(id, Found { plan: Ok(vec![]), left: vec![(Left { path: "/h/.config/alpha".into(), size: 1, sure: true }, true)], spare: Runs::None }));
        assert!(s.dialog == Some(Dialog::Leave) && s.question() == Some(id));
        s.gone();
        // The package of that name has nothing to do with it.
        assert!(s.task(a).is_some_and(|t| t.at == At::Wait && t.what == What::Remove) && s.task(p).is_none());
        let mut s = with_images();
        s.start(Job::Remove(vec![a, z]));
        assert!(s.dialog.is_none() && s.tasks.iter().all(|t| t.at == At::Wait) && s.tasks.len() == 2);
        let mut s = with_images();
        s.start(Job::Remove(vec![p, z]));
        let ids: Vec<u64> = s.tasks.iter().map(|t| t.id).collect();
        assert!(s.tasks.iter().all(|t| t.at == At::Look));
        let m = || Many { tasks: vec![ids[0]], along: vec!["lib".into()], images: vec![(ids[1], "zed".into())], ..Default::default() };
        s.looked(Looked::Many(m(), vec![]));
        s.ask_next();
        assert!(s.dialog == Some(Dialog::Many) && s.many[0].count() == 2);
        s.close();
        assert!(s.tasks.is_empty());
    }
    /// What's installed has another name than its file, and the list goes to it.
    #[test]
    fn one_that_was_installed_is_shown() {
        let mut s = with_images();
        let id = s.note((false, "/home/x/Down.AppImage".into()), "Zed".into(), What::Install, Again::File("/home/x/Down.AppImage".into())).unwrap();
        s.loose = Some(id);
        s.job_news(id, News::Named("zed".into()));
        over(&mut s, id, Ok(None));
        s.settle_tasks();
        s.settle();
        assert_eq!((s.now().map(|i| s.stock.name(i)), s.loose, s.over[0].name.1.as_str()), (Some("/zed"), None, "/zed"));
    }
    /// What was asked for outside is asked about as soon as there's a list, once.
    #[test]
    fn asked_about_from_outside() {
        let mut s = manager(View::Cards);
        s.first = Some("zed".into());
        let new = || Msg::News(work::News::Stock(Box::new(super::super::stock::tests::with_images()), false));
        s.take(new());
        s.settle();
        assert!(s.tab == Tab::Has && s.dialog == Some(Dialog::Leave) && s.leaving.as_ref().unwrap().name == (false, "/zed".into()) && s.now().map(|i| s.stock.name(i)) == Some("/zed"));
        s.close();
        s.take(new());
        assert!(s.dialog.is_none());
    }
    #[test]
    fn what_shows_once_it_is_built_is_asked_about() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "delta-bin").unwrap();
        s.pick(i, i);
        for odd in [vec![Odd::Provides("sudo".into()), Odd::Script("delta-bin".into(), b"id\n".to_vec())], vec![]] {
            s.tasks.clear();
            s.start(Job::Install(vec![i]));
            let id = s.tasks[0].id;
            s.looked(Looked::Make(id, Ok((make("delta-bin", &[("delta-bin", Known::Fine)]), vec![]))));
            s.job_news(id, News::Now(Doing::Install, 0.8, true));
            over(&mut s, id, Err(End::Why(Why::Odd(odd.clone(), vec![item("old")]))));
            // Something that goes for it is a plain question, the rest isn't.
            assert!(matches!(&s.tasks[0].at, At::Decide(d) if d.is_calm() == odd.is_empty() && d.go == [item("old")] && d.odd == odd), "{:?}", s.tasks[0].at);
            s.read();
            assert_eq!(s.reading.take().unwrap().sheets.unwrap().unwrap()[0].name, if odd.is_empty() { "PKGBUILD" } else { "delta-bin/.INSTALL" });
            s.agree_task(id);
            assert!(s.tasks[0].at == At::Wait && matches!(&s.tasks[0].again, Again::Made(_, g, o) if *g == [item("old")] && *o == odd));
        }
    }
    #[test]
    fn from_the_press_to_the_list() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "beta").unwrap();
        s.pick(i, i);
        // Whatever is pressed twice is only done once.
        for _ in 0..2 { s.start(Job::Install(vec![i])); }
        assert_eq!((s.tasks.len(), s.task(i).map(|t| t.phase(true)), s.at_work(), s.can_mark(i)), (1, Some("准备中".into()), 1, false));
        let id = s.tasks[0].id;
        let work = |gone| Work::Get { targets: vec!["extra/beta".into()], gone };
        // It takes the place of another one, so it asks first. Escape or 取消 is no.
        s.looked(Looked::Get(id, Ok((work(vec![]), vec![item("old")]))));
        assert_eq!(s.tasks[0].at, At::Ask(vec![item("old")]));
        s.stop_task(id);
        assert!(s.tasks.is_empty());
        // An answer to what's not asked any more changes nothing.
        s.looked(Looked::Get(id, Ok((work(vec![]), vec![]))));
        s.agree_task(id);
        s.job_news(id, News::Password);
        assert!(s.tasks.is_empty());
        s.start(Job::Install(vec![i]));
        let id = s.tasks[0].id;
        s.looked(Looked::Get(id, Ok((work(vec![]), vec![]))));
        assert_eq!((&s.tasks[0].at, s.tasks[0].has_begun()), (&At::Wait, false));
        s.job_news(id, News::Now(Doing::Load(5, Some(9), 1 << 20), 0.4, true));
        assert_eq!((s.tasks[0].phase(true).as_str(), s.tasks[0].free), ("正在下载\u{3000}1.0 MiB/s", true));
        // It never goes back.
        s.job_news(id, News::Now(Doing::Install, 0.3, false));
        assert_eq!((s.tasks[0].phase(true).as_str(), s.tasks[0].part, s.tasks[0].free), ("正在安装", 0.4, false));
        // It's only over once the list knows. A list from before doesn't.
        over(&mut s, id, Ok(None));
        list(&mut s);
        assert_eq!((s.at_work(), s.over.len()), (1, 0));
        s.take(Msg::News(work::News::Over));
        assert_eq!((s.tasks.len(), s.over.iter().map(|o| (o.title.as_str(), o.say.as_str())).collect::<Vec<_>>()), (0, vec![(s.stock.title(i), "已安装")]));
        // What was seen is gone.
        s.panel(true, None);
        assert!(s.panel);
        s.panel(false, None);
        s.panel(true, None);
        assert!(!s.panel && s.over.is_empty());
    }
    #[test]
    fn what_nobody_has_looked_at_waits_for_the_user() {
        use Known::*;
        let mut s = manager(View::List);
        let i = s.stock.find(false, "delta-bin").unwrap();
        s.pick(i, i);
        let begin = |s: &mut Manager, parts: &[(&str, Known)], go: Vec<Item>| {
            s.tasks.clear();
            s.start(Job::Install(vec![i]));
            let id = s.tasks[0].id;
            s.looked(Looked::Make(id, Ok((make("delta-bin", parts), go))));
            s.ask_next();
            id
        };
        let said = |s: &Manager| if let At::Decide(d) = &s.tasks[0].at { d.said.iter().map(|x| (x.1, x.2.clone())).collect::<Vec<_>>() } else { panic!("{:?}", s.tasks[0].at) };
        begin(&mut s, &[("delta-bin", Fine), ("lib", Fine)], vec![]);
        assert_eq!((&s.tasks[0].at, s.dialog), (&At::Wait, None));
        // What it needs may be dangerous too.
        let id = begin(&mut s, &[("lib", Unsafe(7, "y".into())), ("delta-bin", Fine)], vec![item("old")]);
        assert_eq!((said(&s), matches!(&s.tasks[0].at, At::Decide(d) if !d.is_calm() && d.go.len() == 1)), (vec![(false, Said::Unsafe(7, "y".into()))], true));
        s.agree_task(id);
        assert_eq!(s.tasks[0].at, At::Wait);
        // Nobody has been chosen yet. It doesn't ask while something else does.
        s.set(Dialog::Settings);
        begin(&mut s, &[("delta-bin", New)], vec![]);
        assert_eq!(s.dialog, Some(Dialog::Settings));
        s.close();
        s.ask_next();
        assert_eq!((s.dialog, s.tasks[0].phase(true)), (Some(Dialog::Review), "等待确认".into()));
        // No is no.
        s.close();
        assert!(s.tasks.is_empty() && s.dialog.is_none() && s.prefs.ai.is_none());
        // Nobody is to look at it: that's said, and it's still up to the user.
        begin(&mut s, &[("delta-bin", New)], vec![]);
        s.chosen_ai();
        assert_eq!((s.prefs.ai, said(&s), s.dialog), (Some(Review::Off), vec![(true, Said::Nobody)], None));
        assert!(matches!(&s.tasks[0].at, At::Decide(d) if !d.is_calm() && !d.has_failed()));
        // Something is missing, so it asks again, and doesn't go on without it.
        (s.prefs.ai, s.prefs.model) = (Some(Review::Own), "m".into());
        begin(&mut s, &[("delta-bin", New), ("lib", New)], vec![item("old")]);
        s.chosen_ai();
        assert_eq!(s.dialog, Some(Dialog::Review));
        s.prefs.place = "http://127.0.0.1:1".into();
        s.chosen_ai();
        let id = s.tasks[0].id;
        assert_eq!((&s.tasks[0].at, s.tasks[0].phase(true)), (&At::Review(vec![item("old")]), "正在审查".into()));
        // One of them couldn't be looked at. It's tried once more, for that one only.
        let of = |s: &Manager| s.tasks[0].make().unwrap().parts.iter().map(|p| p.recipe.clone()).collect::<Vec<_>>();
        let v = of(&s);
        s.looked(Looked::Judged(id, vec![(v[0].clone(), Ok(verdict(Level::Low))), (v[1].clone(), Err("no".into()))]));
        assert_eq!(said(&s), [(true, Said::Judged(verdict(Level::Low))), (false, Said::Failed("no".into()))]);
        assert!(matches!(&s.tasks[0].at, At::Decide(d) if !d.is_calm() && d.has_failed() && d.go.len() == 1));
        s.look_through(id);
        s.looked(Looked::Judged(id, vec![(v[1].clone(), Ok(verdict(Level::Low)))]));
        assert!(matches!(&s.tasks[0].at, At::Decide(d) if d.is_calm() && d.said.len() == 2));
        // Even then nothing begins by itself. An answer to what was stopped changes nothing.
        s.stop_task(id);
        s.looked(Looked::Judged(id, vec![(v[1].clone(), Ok(verdict(Level::Low)))]));
        assert!(s.tasks.is_empty());
        // The same files don't have to be looked at again, and others do.
        s.judged.retain(|j| j.1.base != "lib");
        begin(&mut s, &[("delta-bin", New)], vec![]);
        assert_eq!(said(&s).len(), 1);
        begin(&mut s, &[("delta-bin", New), ("lib", New)], vec![]);
        let id = s.tasks[0].id;
        let v = of(&s);
        s.looked(Looked::Judged(id, vec![(v[1].clone(), Ok(verdict(Level::Medium)))]));
        assert!(matches!(&s.tasks[0].at, At::Decide(d) if !d.is_calm()));
        // Nobody else's word is taken for it.
        let c = super::super::menu::Cmd::Review(Review::Off);
        assert!(super::super::menu::reviews(&s).iter().any(|i| matches!(i, super::super::menu::Item::Do { cmd, .. } if *cmd == c)) && !s.judged.is_empty());
    }
    #[test]
    fn what_went_wrong_stays_until_it_was_seen() {
        let mut s = manager(View::List);
        let (a, b) = (s.stock.find(false, "beta").unwrap(), s.stock.find(false, "alpha").unwrap());
        s.pick(a, a);
        s.start(Job::Install(vec![a]));
        let id = s.tasks[0].id;
        over(&mut s, id, Err(End::Why(Why::Pacman(Trouble::Offline))));
        assert_eq!((s.at_work(), s.shown_task().map(|t| t.id), s.tasks[0].phase(true)), (0, Some(id), "安装失败".into()));
        // A new list doesn't change that, and going elsewhere does.
        list(&mut s);
        s.settle_tasks();
        assert_eq!(s.tasks.len(), 1);
        s.aim(b);
        assert!(s.tasks.is_empty());
        // One that nobody looks at is still in the list of jobs, and there once more when it's chosen there.
        s.pick(b, b);
        s.start(Job::Install(vec![a]));
        let id = s.tasks[0].id;
        over(&mut s, id, Err(End::Why(Why::Build)));
        s.panel(true, None);
        s.show_task(id);
        assert_eq!((s.panel, s.shown_task().map(|t| t.id)), (false, Some(id)));
        // Again, and this time it's stopped, which nobody has to be told.
        s.again(id);
        assert_eq!((s.tasks.len(), s.at_work()), (1, 1));
        let id = s.tasks[0].id;
        over(&mut s, id, Err(End::Back));
        assert!(s.tasks.is_empty() && s.over.is_empty());
    }
    #[test]
    fn the_lock_somebody_left_is_only_taken_after_that_was_said() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "beta").unwrap();
        s.pick(i, i);
        s.start(Job::Install(vec![i]));
        assert!(s.anyway.is_empty());
        let id = s.tasks[0].id;
        over(&mut s, id, Err(End::Why(Why::Pacman(Trouble::Left))));
        s.again(id);
        assert_eq!(s.anyway, [s.tasks[0].id]);
        // Not for the next one.
        let id = s.tasks[0].id;
        over(&mut s, id, Err(End::Why(Why::Pacman(Trouble::Offline))));
        s.again(id);
        assert!(!s.anyway.contains(&s.tasks[0].id));
    }
    #[test]
    fn nothing_is_removed_that_was_not_shown() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "alpha").unwrap();
        s.pick(i, i);
        s.remove();
        // Not before it's known what goes.
        s.gone();
        assert!(s.leaving.as_ref().is_some_and(|l| l.found.is_none()) && s.tasks.is_empty());
        let id = s.leaving.as_ref().unwrap().id;
        let left = |n: &str, sure| (Left { path: format!("/h/{n}").into(), size: 1, sure }, sure);
        let all = || Found { plan: Ok(vec![Item { name: "alpha".into(), ..item("") }, item("lib")]), left: vec![left("a", true), left("b", false)], spare: Runs::None };
        s.looked(Looked::Leave(id + 9, all()));
        assert!(s.leaving.as_ref().unwrap().found.is_none());
        s.looked(Looked::Leave(id, all()));
        assert_eq!(s.leaving.as_ref().unwrap().found.as_ref().unwrap().along("alpha"), ["lib"]);
        s.tick(1);
        s.tick(9);
        assert!(s.leaving.as_ref().unwrap().found.as_ref().unwrap().left.iter().all(|l| l.1));
        // Another one, and it's not asked any more.
        let b = s.stock.find(false, "beta").unwrap();
        s.aim(b);
        assert!(s.leaving.is_none());
        s.pick(i, i);
        s.remove();
        let id = s.leaving.as_ref().unwrap().id;
        s.looked(Looked::Leave(id, Found { plan: Err(Why::Say("no".into())), left: vec![], spare: Runs::None }));
        s.gone();
        assert!(s.tasks.is_empty() && s.leaving.is_some());
        s.remove();
        let id = s.leaving.as_ref().unwrap().id;
        s.looked(Looked::Leave(id, all()));
        s.gone();
        assert_eq!((s.tasks.len(), s.tasks[0].what, s.tasks[0].phase(false), s.leaving.is_none()), (1, What::Remove, "等待中".into(), true));
        // While it goes it isn't asked for again.
        s.remove();
        assert!(s.leaving.is_none());
    }
    #[test]
    fn several_only_go_with_what_was_said() {
        let mut s = manager(View::List);
        let (a, m) = (s.stock.find(false, "alpha").unwrap(), s.stock.find(false, "mine").unwrap());
        let flat = s.stock.find(true, "org.g.Gamma").unwrap();
        let mut begin = |along: &[&str], bad: bool| {
            s.tasks.clear();
            s.start(Job::Remove(vec![a, m, flat]));
            let ids: Vec<u64> = s.tasks.iter().map(|t| t.id).collect();
            assert_eq!(ids.len(), 3);
            // One of flatpak needs nothing to be found out, but waits for the answer like the others.
            assert_eq!(s.tasks[2].at, At::Look);
            let go = if bad { vec![ids[1]] } else { ids[..2].to_vec() };
            s.looked(Looked::Many(Many { tasks: go, may: vec![], along: along.iter().map(|n| (*n).to_owned()).collect(), flats: vec![(ids[2], "org.g.Gamma".into(), true)], ..Default::default() }, if bad { vec![(ids[0], Why::Say("no".into()))] } else { vec![] }));
            s.ask_next();
            (s.dialog, s.tasks.iter().map(|t| t.phase(true)).collect::<Vec<_>>())
        };
        assert_eq!(begin(&[], false), (None, vec!["等待中".into(), "等待中".into(), "等待中".into()]));
        assert_eq!(begin(&[], true), (None, vec!["卸载失败".into(), "等待中".into(), "等待中".into()]));
        assert_eq!(begin(&["lib"], false), (Some(Dialog::Many), vec!["准备中".into(), "准备中".into(), "准备中".into()]));
        assert_eq!(s.many[0].count(), 3);
        // No is no for all of them.
        s.close();
        assert!(s.tasks.is_empty() && s.many.is_empty() && s.dialog.is_none());
        // Yes is yes for all, and without any package or runtime there's nothing to ask.
        let flats = |s: &mut Manager, spare| { s.tasks.clear(); s.start(Job::Remove(vec![flat])); let id = s.tasks[0].id; assert_eq!(s.tasks[0].at, At::Look); s.looked(Looked::Many(Many { flats: vec![(id, "org.g.Gamma".into(), true)], spare, ..Default::default() }, vec![])); s.ask_next(); };
        flats(&mut s, None);
        assert_eq!((s.tasks.len(), &s.tasks[0].at, s.dialog), (1, &At::Wait, None));
        flats(&mut s, Some((free(), true)));
        assert_eq!((&s.tasks[0].at, s.dialog, s.question()), (&At::Look, Some(Dialog::Many), Some(s.tasks[0].id)));
        s.tick_spare();
        assert!(s.many[0].spare.as_ref().is_some_and(|f| !f.1));
        s.all_gone();
        assert_eq!((&s.tasks[0].at, s.dialog), (&At::Wait, None));
        // Without one of them it's another question.
        flats(&mut s, None);
        let (a, b) = (s.tasks[0].id, s.tasks[0].id + 9);
        let two = |spare| Many { flats: vec![(a, "org.g.Gamma".into(), true), (b, "org.x.Gone".into(), true)], spare, ..Default::default() };
        assert!(s.still(two(Some((free(), true)))).is_none() && s.still(two(None)).is_some_and(|m| m.flats.len() == 1));
    }
    fn free() -> Spare { Spare { refs: [vec!["s".into()], vec!["u".into()]], title: "GNOME 51".into(), size: None } }
    #[test]
    fn what_nobody_needs_then() {
        let mut s = manager(View::List);
        let flat = s.stock.find(true, "org.g.Gamma").unwrap();
        s.pick(flat, flat);
        let mut ask = |spare: Runs| { s.close(); s.remove(); let id = s.leaving.as_ref().unwrap().id; s.looked(Looked::Leave(id, Found { plan: Ok(vec![]), left: vec![], spare })); (s.leaving.as_ref().unwrap().found.as_ref().unwrap().spare.clone(), id) };
        assert_eq!(ask(Runs::new(None)).0, Runs::None);
        let on = Runs::new(Some(free()));
        // It goes unless the user says otherwise, for all users or for this one. If nobody was asked, that's something else than no.
        assert_eq!((on.agreed(false), on.agreed(true), Runs::Free(free(), false).agreed(true), Runs::None.agreed(true), Runs::Look.agreed(true)), (Some(vec!["s".into()]), Some(vec!["u".into()]), Some(vec![]), None, None));
        let (_, id) = ask(Runs::Look);
        let spare = |s: &Manager| s.leaving.as_ref().unwrap().found.as_ref().unwrap().spare.clone();
        // It comes later, and then it has to be read. An answer that comes twice changes nothing.
        s.ui.asked = Some((id, Instant::now()));
        s.looked(Looked::Spare(id + 1, Some(free())));
        assert!(spare(&s) == Runs::Look && s.ui.asked.is_some());
        s.looked(Looked::Spare(id, Some(free())));
        assert!(spare(&s) == on && s.ui.asked.is_none());
        s.tick_spare();
        s.ui.asked = Some((id, Instant::now()));
        // The size comes last, and leaves alone what the user has said.
        let sized = Spare { size: Some(9), ..free() };
        for v in [Some(free()), Some(sized.clone()), Some(free()), None] { s.looked(Looked::Spare(id, v)); }
        assert!(spare(&s) == Runs::Free(sized.clone(), false) && s.ui.asked.is_some());
        s.gone();
        assert_eq!((s.tasks.len(), &s.tasks[0].at), (1, &At::Wait));
        // It's to go already, so the next one doesn't count it. Not if the user hasn't said so yet, or if it failed.
        let gamma = [("org.g.Gamma".to_owned(), s.stock.has(flat).unwrap().user)];
        for (at, n) in [(At::Wait, 1), (At::Password, 1), (At::Run(Doing::Install), 1), (At::Look, 0), (At::Failed(Why::Flat), 0), (At::Done(None), 0)] { s.tasks[0].at = at; assert_eq!(s.going(), gamma[..n]); }
        s.tasks[0].what = What::Install;
        s.tasks[0].at = At::Wait;
        assert!(s.going().is_empty());
        // It may be there before the leftovers are.
        s.tasks.clear();
        for (first, then) in [(vec![Some(free()), Some(sized.clone())], Runs::Free(sized.clone(), true)), (vec![None, None], Runs::None)] {
            s.close();
            s.remove();
            let id = s.leaving.as_ref().unwrap().id;
            for v in first { s.looked(Looked::Spare(id, v)); }
            s.looked(Looked::Leave(id, Found { plan: Ok(vec![]), left: vec![], spare: Runs::Look }));
            assert_eq!(spare(&s), then);
        }
    }
    /// Whoever says nothing isn't waited for.
    #[test]
    fn it_is_not_waited_for_long() {
        let (to, from) = channel();
        let (t, end) = (Instant::now(), || Instant::now() + Duration::from_millis(80));
        assert_eq!(soon(&from, end()), None);
        to.send(Some(free())).unwrap();
        assert_eq!(soon(&from, end()), Some(Some(free())));
        assert!(t.elapsed() < Duration::from_secs(2));
        // One question isn't held up by the size either, while that's still being counted.
        let (t, far) = (Instant::now(), Instant::now() + Duration::from_secs(30));
        to.send(Some(free())).unwrap();
        assert_eq!(first(&from, far), Some(Some(free())));
        for v in [Some(free()), Some(Spare { size: Some(9), ..free() })] { to.send(v).unwrap(); }
        assert_eq!(first(&from, far), Some(Some(Spare { size: Some(9), ..free() })));
        assert!(t.elapsed() < Duration::from_secs(5) && first(&from, Instant::now()).is_none());
        for v in [Some(free()), None] { to.send(v).unwrap(); }
        std::mem::drop(to);
        // It's over early once all is said, and what's there counts even if it's late already.
        assert_eq!(soon(&from, t), Some(None));
    }
    #[test]
    fn several_that_are_taken_back() {
        let mut s = manager(View::List);
        s.go(Tab::Has);
        s.settle();
        let of = |s: &Manager, n: &str| s.stock.find(false, n).unwrap();
        let (a, m) = (of(&s, "alpha"), of(&s, "mine"));
        let ids = |s: &Manager| s.tasks.iter().map(|t| t.id).collect::<Vec<_>>();
        let plan = |tasks: Vec<u64>, along: &[&str]| Looked::Many(Many { tasks, may: vec![item("alpha"), item("mine"), item("lib")], along: along.iter().map(|n| (*n).to_owned()).collect(), ..Default::default() }, vec![]);
        // No brings back what was ticked.
        s.chosen = vec![m, a];
        s.many();
        assert!(s.chosen.is_empty() && s.tasks.len() == 2);
        s.looked(plan(ids(&s), &["lib"]));
        s.ask_next();
        s.close();
        assert!(s.chosen == [m, a] && s.tasks.is_empty() && s.dialog.is_none());
        // One is taken back before it's known what goes with them. That was for both, so nothing goes and nothing is asked by it.
        s.many();
        let v = ids(&s);
        s.stop_task(v[0]);
        s.looked(plan(v.clone(), &["lib"]));
        s.ask_next();
        assert!(s.many.is_empty() && s.dialog.is_none() && s.tasks.len() == 1 && s.tasks[0].at == At::Look);
        s.looked(plan(v[1..].to_vec(), &[]));
        assert_eq!(s.tasks[0].at, At::Wait);
        // Neither what's being set nor a question goes away for others, and each gets its answer.
        s.tasks.clear();
        s.start(Job::Remove(vec![a]));
        s.start(Job::Remove(vec![m]));
        let v = ids(&s);
        s.set(Dialog::Settings);
        s.looked(plan(v[..1].to_vec(), &["lib"]));
        s.ask_next();
        assert_eq!(s.dialog, Some(Dialog::Settings));
        s.close();
        s.ask_next();
        assert_eq!(s.dialog, Some(Dialog::Many));
        s.looked(plan(v[1..].to_vec(), &["lib"]));
        assert_eq!((s.many.len(), s.tasks.len()), (2, 2));
        s.close();
        s.ask_next();
        assert_eq!((s.dialog, ids(&s)), (Some(Dialog::Many), v[1..].to_vec()));
        s.all_gone();
        assert!(s.dialog.is_none() && s.many.is_empty() && s.tasks[0].at == At::Wait);
        // What has nothing to ask doesn't close anything.
        s.tasks.clear();
        s.start(Job::Remove(vec![a]));
        s.set(Dialog::Settings);
        s.looked(plan(ids(&s), &[]));
        assert_eq!((s.dialog, &s.tasks[0].at), (Some(Dialog::Settings), &At::Wait));
    }
}
