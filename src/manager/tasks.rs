//! The jobs as the window knows them: what's looked at and asked before one begins, how far it is, and what came of it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::jobs::{self, News, Work};
use super::file::File;
use super::left::{self, Left};
use super::state::{Dialog, Job, Manager, Msg};
use super::stock::View;
use super::work::Ask;
use crate::check::Item;
use crate::install::{Doing, End, Log, Shown, Why};
use crate::pacman::{self, Trouble};
use super::shelf::Kind;

/// How often the last lines of a log are looked at while they can be seen.
pub const LINES: Duration = Duration::from_millis(200);

/// Whether it's flatpak's, and its name there or pacman's.
pub type Name = (bool, String);
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What { Install, Remove }
impl What {
    pub fn doing(self) -> &'static str { match self { What::Install => "正在安装", What::Remove => "正在卸载" } }
    pub fn done(self) -> &'static str { match self { What::Install => "已安装", What::Remove => "已卸载" } }
    pub fn failed(self) -> &'static str { match self { What::Install => "安装失败", What::Remove => "卸载失败" } }
}
#[derive(Clone, PartialEq, Debug)]
pub enum At {
    /** It's being found out what it takes. */ Look, /** These have to go for it, if the user agrees. */ Ask(Vec<Item>), Wait, Password, Run(Doing),
    /** It's done, and the list doesn't know yet. What there's to say about it. */ Done(Option<String>), Failed(Why),
}
pub struct Task {
    pub id: u64, pub name: Name, pub title: String, pub what: What, pub at: At, pub part: f32, /** It can still be stopped. */ pub free: bool, pub since: Instant, pub lines: Vec<String>,
    log: Option<Arc<Log>>, seen: u64, /** What to begin with once the user agrees. */ ready: Option<Work>, /** How it's tried once more. */ again: Again,
}
#[derive(Clone, Debug)]
enum Again { /** The one of that name in the list. */ Listed, File(PathBuf) }
impl Task {
    pub fn is_on(&self) -> bool { !matches!(self.at, At::Failed(_)) }
    /// It's its turn.
    pub fn has_begun(&self) -> bool { matches!(self.at, At::Run(_) | At::Done(_)) }
    /// The last lines, if there are others.
    pub fn hear(&mut self) -> bool { if let Some(l) = &self.log && let Some(v) = l.lines(&mut self.seen) { self.lines = v; true } else { false } }
    pub fn log_file(&self) -> Option<PathBuf> { self.log.as_ref()?.path() }
    /// What it's at. `alone` where nothing else says whether it's being removed.
    pub fn phase(&self, alone: bool) -> String {
        match &self.at {
            At::Look | At::Run(Doing::Prepare) => "准备中".into(), At::Wait => "等待中".into(), At::Ask(_) => "等待确认".into(), At::Password => "等待输入密码".into(),
            At::Run(Doing::Install) | At::Done(_) if self.what == What::Remove => if alone { "正在卸载".into() } else { String::new() },
            At::Run(Doing::Install) | At::Done(_) => "正在安装".into(),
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
pub struct Leaving { pub name: Name, id: u64, /** Once that's known. */ pub found: Option<Found>, /** All that goes along is named. */ pub all: bool, #[allow(dead_code)] off: Off }
/// Whoever is looking for it stops once this is gone.
struct Off(Arc<AtomicBool>);
impl Drop for Off { fn drop(&mut self) { self.0.store(true, Relaxed); } }
/// What goes along, and what it leaves behind, each with whether that's to go too.
pub struct Found { pub plan: Result<Vec<Item>, Why>, pub left: Vec<(Left, bool)> }
impl Found {
    /// What goes with the one it's about.
    pub fn along(&self, name: &str) -> Vec<String> { self.plan.iter().flatten().filter(|i| i.name != name).map(|i| i.name.clone()).collect() }
}
/// Several that are to be removed, and take others along.
pub struct Many { /** Their jobs, in the order they have to go in. */ tasks: Vec<u64>, may: Vec<Item>, pub along: Vec<String>, pub flats: usize }
impl Many { pub fn count(&self) -> usize { self.tasks.len() + self.flats } }

/// What somebody else has found out for a job.
pub enum Looked {
    /** What installing takes, and what would have to go. */ Get(u64, Result<(Work, Vec<Item>), Why>),
    /** What removing one takes. */ Leave(u64, Found),
    /** What removing several takes: all of what goes, and which of them can't. */ Many(Many, Vec<(u64, Why)>),
}

impl Manager {
    pub fn name_of(&self, i: u32) -> Name { (self.stock.kind(i) == Kind::Flat, self.stock.name(i).to_owned()) }
    pub fn task_named(&self, n: &Name) -> Option<&Task> { self.tasks.iter().find(|t| t.name == *n) }
    pub fn task(&self, i: u32) -> Option<&Task> { if self.tasks.is_empty() { return None; } let (flat, name) = (self.stock.kind(i) == Kind::Flat, self.stock.name(i)); self.tasks.iter().find(|t| t.name.0 == flat && t.name.1 == name) }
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
        self.tasks.push(Task { id, name, title, what, at: At::Look, part: 0.0, free: true, since: Instant::now(), lines: vec![], log: None, seen: 0, ready: None, again });
        Some(id)
    }
    /// Finds something out on another thread. Without anybody who'd do it there's nothing to find out.
    fn look(&self, f: impl FnOnce() -> Looked + Send + 'static) { if self.lanes.is_none() { return; } let (t, w) = (self.to.clone(), self.waker.clone()); std::thread::spawn(move || { t.send(Msg::Looked(f())).ok(); w.wake(); }); }

    /// Begins with a job. Everything that changes something comes through here.
    pub fn start(&mut self, j: Job) {
        match j {
            Job::Install(v) => for i in v { self.get(i, false); },
            Job::Remove(v) => self.remove_many(v),
            Job::File(p) => self.get_file(p),
            // That's for the next stage.
            Job::Renew(_) => {}
        }
    }
    fn get(&mut self, i: u32, anyway: bool) {
        let (name, title, kind) = (self.name_of(i), self.stock.title(i).to_owned(), self.stock.kind(i));
        let targets = vec![format!("{}/{}", self.stock.from(i), name.1)];
        if kind == Kind::Aur { return; }
        let Some(id) = self.note(name.clone(), title, What::Install, Again::Listed) else { return };
        // flatpak has to ask the network first, and does so when it's its turn.
        if kind == Kind::Flat { return self.queue(id, Work::Flat(name.1), false); }
        self.anyway(id, anyway);
        self.look(move || Looked::Get(id, takes(targets)));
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
        let title = t.title.clone();
        if let Some(l) = &self.lanes { l.add(id, title, w, anyway); }
    }

    /// Asks whether the program that's shown is to go.
    pub fn leave(&mut self, i: u32) {
        if self.stock.has(i).is_none() || !self.stock.is_sound(i) || self.task(i).is_some_and(Task::is_on) { return; }
        let name = self.name_of(i);
        let id = self.next_id();
        self.forget(&name);
        let off = Arc::new(AtomicBool::new(false));
        self.leaving = Some(Leaving { name: name.clone(), id, found: None, all: false, off: Off(off.clone()) });
        self.look(move || Looked::Leave(id, found(&name, &off)));
    }
    pub fn tick(&mut self, n: usize) { if let Some(l) = self.leaving.as_mut().and_then(|l| l.found.as_mut()?.left.get_mut(n)) { l.1 ^= true; } }
    /// The user has said that it's to go, with what's shown.
    pub fn gone(&mut self) {
        let Some(Leaving { name, found: Some(Found { plan: Ok(may), left }), .. }) = self.leaving.take_if(|l| l.found.as_ref().is_some_and(|f| f.plan.is_ok())) else { return };
        let left: Vec<PathBuf> = left.into_iter().filter(|l| l.1).map(|l| l.0.path).collect();
        let i = self.stock.find(name.0, &name.1);
        let title = i.map_or_else(|| name.1.clone(), |i| self.stock.title(i).to_owned());
        let user = i.and_then(|i| self.stock.has(i)).is_some_and(|o| o.user);
        let Some(id) = self.note(name.clone(), title, What::Remove, Again::Listed) else { return };
        self.queue(id, if name.0 { Work::Out { id: name.1, user, left } } else { Work::Drop { name: name.1, may, left } }, false);
    }
    /// Several at once, without asking for each. Only if they take others along that's said first.
    fn remove_many(&mut self, v: Vec<u32>) {
        let (mut tasks, mut flats) = (vec![], vec![]);
        for i in v {
            let (name, title, user) = (self.name_of(i), self.stock.title(i).to_owned(), self.stock.has(i).is_some_and(|o| o.user));
            let Some(id) = self.note(name.clone(), title, What::Remove, Again::Listed) else { continue };
            if name.0 { flats.push((id, name.1, user)); } else { tasks.push((id, name.1)); }
        }
        let n = flats.len();
        for (t, id, user) in flats { self.queue(t, Work::Out { id, user, left: vec![] }, false); }
        if !tasks.is_empty() { self.look(move || { let (m, bad) = many(tasks); Looked::Many(Many { flats: n, ..m }, bad) }); }
    }
    pub fn all_gone(&mut self) {
        let Some(m) = self.many.take() else { return };
        self.dialog = None;
        for id in m.tasks { if let Some(n) = self.task_mut(id).map(|t| t.name.1.clone()) { self.queue(id, Work::Drop { name: n, may: m.may.clone(), left: vec![] }, false); } }
    }
    /// Closing that dialog means no.
    pub fn none_gone(&mut self) { if let Some(m) = self.many.take() { self.tasks.retain(|t| !m.tasks.contains(&t.id)); } }

    pub fn stop_task(&mut self, id: u64) {
        let Some(t) = self.task_mut(id) else { return };
        match t.at { At::Look | At::Ask(_) | At::Failed(_) => self.drop_task(id), At::Done(_) => {} _ => if let Some(l) = &self.lanes { l.stop(id); } }
    }
    fn drop_task(&mut self, id: u64) { self.tasks.retain(|t| t.id != id); if self.loose == Some(id) { self.loose = None; } }
    /// What the user has been asked is fine.
    pub fn agree_task(&mut self, id: u64) {
        let Some(t) = self.task_mut(id) else { return };
        let At::Ask(go) = &t.at else { return };
        let go = go.clone();
        let Some(mut w) = t.ready.take() else { return };
        if let Work::Get { gone, .. } | Work::File { gone, .. } = &mut w { *gone = go; }
        let anyway = self.anyway.contains(&id);
        self.queue(id, w, anyway);
    }
    /// Tries one that failed once more. Whoever does so knows by then that the last time was cut off.
    pub fn again(&mut self, id: u64) {
        let Some(i) = self.tasks.iter().position(|t| t.id == id && matches!(t.at, At::Failed(_))) else { return };
        let t = self.tasks.remove(i);
        let anyway = matches!(t.at, At::Failed(Why::Pacman(Trouble::Left)));
        match (t.what, t.again) {
            (What::Install, Again::File(p)) => { self.dropped(p); }
            (What::Install, Again::Listed) => if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.get(i, anyway); },
            (What::Remove, _) => if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.leave(i); },
        }
    }
    /// One that failed isn't kept any longer than somebody looks at it.
    fn forget(&mut self, n: &Name) { self.tasks.retain(|t| t.name != *n || t.is_on()); }
    pub fn forget_shown(&mut self) { if let Some(i) = self.now() { let n = self.name_of(i); self.forget(&n); } if let Some(id) = self.loose.take() { self.tasks.retain(|t| t.id != id || t.is_on()); } }

    pub fn looked(&mut self, l: Looked) {
        match l {
            Looked::Get(id, r) => {
                let anyway = self.anyway.contains(&id);
                let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && t.at == At::Look) else { return };
                match r { Err(w) => t.at = At::Failed(w), Ok((w, go)) if go.is_empty() => self.queue(id, w, anyway), Ok((w, go)) => (t.ready, t.at) = (Some(w), At::Ask(go)) }
            }
            Looked::Leave(id, f) => if let Some(l) = self.leaving.as_mut().filter(|l| l.id == id) { l.found = Some(f); },
            Looked::Many(m, bad) => {
                for (id, w) in bad { if let Some(t) = self.task_mut(id) { t.at = At::Failed(w); } }
                // Those that were taken back meanwhile.
                let m = Many { tasks: m.tasks.into_iter().filter(|id| self.tasks.iter().any(|t| t.id == *id)).collect(), ..m };
                if m.tasks.is_empty() { return; }
                let quiet = m.along.is_empty();
                self.none_gone();
                self.many = Some(m);
                if quiet { self.all_gone(); } else { self.dialog = Some(Dialog::Many); self.menu = None; }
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
            // The list has to know as well before it's over. Otherwise it would be installed and not installed for a moment.
            News::Over(Ok(say)) => { (t.at, t.part, t.free) = (At::Done(say), 1.0, false); self.ask(Ask::Over); }
            News::Over(Err(End::Back)) => self.drop_task(id),
            News::Over(Err(End::Why(w))) => { t.hear(); (t.at, t.free) = (At::Failed(w), false); }
        }
    }
    /// There's a new list: what was done is over now.
    pub fn settle_tasks(&mut self) {
        let (done, left): (Vec<Task>, Vec<Task>) = std::mem::take(&mut self.tasks).into_iter().partition(|t| matches!(t.at, At::Done(_)));
        self.tasks = left;
        for t in done {
            let At::Done(say) = t.at else { continue };
            // Not in any list until now.
            if self.loose == Some(t.id) { self.loose = None; if let Some(i) = self.stock.find(t.name.0, &t.name.1) { self.show(i); } }
            self.over.insert(0, Over { name: t.name, title: t.title, say: say.unwrap_or_else(|| t.what.done().into()) });
        }
        if self.leaving.as_ref().is_some_and(|l| self.stock.find(l.name.0, &l.name.1).is_none_or(|i| self.stock.has(i).is_none())) { self.leaving = None; }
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
        self.shut();
        if self.now() != Some(i) { if self.items.contains(&a) { self.forget_shown(); self.pick(a, i); } else { self.show(i); } }
        self.loose = None;
        true
    }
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
fn may_go(p: &pacman::Plan, names: &[&str], l: &[pacman::Local]) -> Result<Vec<Item>, Why> {
    let go = jobs::conflicts(p, l);
    let rest = pacman::Plan { conflicts: vec![], ..p.clone() };
    if let Some(t) = crate::find::but(&rest, names, l) { return Err(Why::Pacman(t)); }
    if go.is_empty() { return Ok(go); }
    // pacman only says so once it's about to do it.
    let stay: Vec<&pacman::Local> = l.iter().filter(|o| !p.conflicts.contains(&o.name)).collect();
    let mut hurt: Vec<String> = stay.iter().filter(|o| o.depends.iter().any(|d| { let has = |v: &pacman::Local| crate::versions::fits(&v.name, &v.version, &v.provides, d); l.iter().any(has) && !stay.iter().any(|v| has(v)) && !p.new.iter().any(has) })).map(|o| o.name.clone()).collect();
    hurt.sort();
    if hurt.is_empty() { Ok(go) } else { Err(Why::Say(format!("与 {} 冲突，而 {} 需要它", jobs::some(&p.conflicts), jobs::some(&hurt)))) }
}

fn found(n: &Name, no: &AtomicBool) -> Found {
    let home = bowu_core::home();
    if n.0 { return Found { plan: Ok(vec![]), left: left::of_flat(&home, &n.1, no).into_iter().map(|l| (l, true)).collect() }; }
    let plan = pacman::removal(std::slice::from_ref(&n.1)).map_err(jobs::stays);
    let left = match &plan {
        Ok(p) => {
            let l = pacman::locals();
            let own = l.iter().find(|l| l.name == n.1).map(left::names).unwrap_or_default();
            left::find(&home, &own, &left::others(&l, &p.iter().map(|i| i.name.clone()).collect::<Vec<_>>()), no).into_iter().map(|l| { let on = l.sure; (l, on) }).collect()
        }
        Err(_) => vec![],
    };
    Found { plan, left }
}
/// Which of them can go, in which order, and what goes along.
fn many(v: Vec<(u64, String)>) -> (Many, Vec<(u64, Why)>) {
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
    (Many { tasks, may: plan, along, flats: 0 }, bad)
}
/// Who'd stay and needs this one, which nothing else has.
fn needed_by(n: &str, go: &[String], l: &[pacman::Local]) -> Vec<String> {
    let stays = |o: &&pacman::Local| !go.contains(&o.name);
    let Some(own) = l.iter().find(|o| o.name == n) else { return vec![] };
    let fits = |o: &pacman::Local, d: &str| crate::versions::fits(&o.name, &o.version, &o.provides, d);
    l.iter().filter(stays).filter(|o| o.depends.iter().any(|d| fits(own, d) && !l.iter().filter(stays).any(|x| fits(x, d)))).map(|o| o.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::input::tests::manager;
    use super::super::stock::tests::stock;
    use super::super::work;

    fn over(s: &mut Manager, id: u64, r: Result<Option<String>, End>) { s.job_news(id, News::Over(r)); }
    fn list(s: &mut Manager) { s.take(Msg::News(work::News::Stock(Box::new(stock()), true))); s.settle(); }
    fn item(n: &str) -> Item { Item { repo: "local".into(), name: n.into(), version: "1-1".into() } }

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
        let all = || Found { plan: Ok(vec![Item { name: "alpha".into(), ..item("") }, item("lib")]), left: vec![left("a", true), left("b", false)] };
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
        s.looked(Looked::Leave(id, Found { plan: Err(Why::Say("no".into())), left: vec![] }));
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
        let mut begin = |along: &[&str], bad: bool| {
            s.tasks.clear();
            s.start(Job::Remove(vec![a, m]));
            let ids: Vec<u64> = s.tasks.iter().map(|t| t.id).collect();
            assert_eq!(ids.len(), 2);
            let go = if bad { vec![ids[1]] } else { ids.clone() };
            s.looked(Looked::Many(Many { tasks: go, may: vec![], along: along.iter().map(|n| (*n).to_owned()).collect(), flats: 0 }, if bad { vec![(ids[0], Why::Say("no".into()))] } else { vec![] }));
            (s.dialog, s.tasks.iter().map(|t| t.phase(true)).collect::<Vec<_>>())
        };
        assert_eq!(begin(&[], false), (None, vec!["等待中".into(), "等待中".into()]));
        assert_eq!(begin(&[], true), (None, vec!["卸载失败".into(), "等待中".into()]));
        assert_eq!(begin(&["lib"], false), (Some(Dialog::Many), vec!["准备中".into(), "准备中".into()]));
        // No is no for all of them.
        s.shut();
        assert!(s.tasks.is_empty() && s.many.is_none() && s.dialog.is_none());
    }
}
