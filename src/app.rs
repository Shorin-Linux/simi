//! The window: what it's showing, and what the rest of the program has to say to it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use qingqi::lang::tr;
use qingqi::apps::{Focus, Started};
use qingqi::icons::Icons;
use qingqi::theme::{self, Theme};
use qingqi::watch::Watcher;
use qingqi::keys::Key;
use qingqi::paint::{Apart, Kind, Painter, Pixels, Quad};
use qingqi::window::{Button, Cursor, Event, Program, Waker, Window};

use crate::brush::{Ring, Strip, ease, slope};
use crate::find::{self, Answer, Case, Offer};
use crate::flat;
use crate::formats::{self, Facts};
use crate::home::{self, Kept, No};
use crate::install::{self, Doing, Job, News, Shown, Stop, Why};
use crate::look::{Look, look};
use crate::pacman::{self, Local, Plan, Trouble};
use qingqi::pictures::{Got, Pictures, Want};
use crate::read::{self, Said};
use crate::stage::{self, Now, Stage};
use crate::starts;
use crate::turn::{Press, Turn, mix, press, spots};
use crate::versions;
use crate::view::{self, FACE, LARGE};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act { /** The coloured button. */ Main, /** 取消 or 关闭. */ Leave, /** What's there already, although it isn't whole. */ Open, Again, Log, /** Takes an AppImage's icon to the folder. */ Carry, /** Starts it where it is. */ Run, Remove, /** Opens a row, or closes it. */ Row(usize) }

/// How well the file's signature holds, and whose it is.
#[derive(Clone, PartialEq, Debug)]
pub enum Sign { /** The same file is in this repository. */ Repo(String), By(String), /** Nobody known. */ Strange, /** The file isn't what was signed. */ Wrong, None }

pub enum Msg {
    Said(Said), Locals(Vec<Local>),
    /** It can't be read at all: why. */ Bad(&'static str),
    /** The file's sum, and when it was read. */ Sum(Option<String>), Plan(Result<Plan, Trouble>), Sign(Sign),
    /** What's known without asking anybody, and the answer if that's enough. */ Case(Case, Option<Answer>), Found(Answer), News(News), Picture(Got), Interface,
    /** Whether another program has the file now. */ Passed(bool), /** Whether the program that was to be started is. */ Away(Result<(), String>),
    /** What's installed of an AppImage already. */ Now(Now), /** How much of it is copied. */ Part(f32), Put(Result<Kept, No>), /** What it needs to run. */ Tool(Answer),
}

/// What's in the window.
pub enum Page {
    Reading, /** An Arch package. */ Ask, Search, Match(Box<Offer>), Nothing, /** Nobody could be asked: why. */ Offline(Trouble),
    /** Can't be used: why. */ Bad(String),
    Work { doing: Option<Doing>, part: f32, safe: bool },
    Done { version: String, open: Option<PathBuf>, /** A script failed. */ bad: bool },
    Failed(Why), /** The last time was cut off. Whether to go on. */ Left,
}

pub struct App {
    pub theme: Theme, pub icons: Icons, pics: Pictures, /** For the package's own icon, which a stranger made: it's drawn by one that can do nothing else, in a folder where it finds nothing else. */ own: Pictures, room: Option<crate::thumb::Room>, shown: RefCell<HashMap<(PathBuf, u32), Option<Rc<Pixels>>>>, asked: RefCell<Vec<(PathBuf, u32)>>, pub scale: Cell<f32>,
    /** Pictures that have come. */ came: usize, /** Those that can't be drawn. */ bad: HashSet<PathBuf>, began: Instant, pub waker: Waker, pub to: mpsc::Sender<Msg>, from: mpsc::Receiver<Msg>, /** What lets a program come to the front that the last press or key starts. */ focus: Focus, /** One is being started, and then the window goes. */ going: bool, /** What the window itself may come to the front with. */ token: Option<String>,
    pub path: PathBuf, pub file_name: String, pub file: Option<(File, install::Stamp)>, /** What a link leads to, which has no file. */ link: Option<flat::Ref>, /** For that: when its 安装 could first be pressed. */ offered: Option<Instant>,
    /** For an AppImage, instead of a page. */ pub stage: Option<Stage>, /** Where that begins in the window. */ pub origin: [f32; 2], /** To go on although the last time was cut off. */ pub left: bool,
    pub page: Page, pub facts: Option<Facts>, /** What the menu calls it. */ pub called: Option<String>, pub face: Option<PathBuf>, /** Its icon's name, once it's installed. */ mark: Option<String>, /** All of the file has been read. */ pub whole: bool, /** Whether to go on waiting for the package's own icon. */ patient: bool,
    pub locals: Option<Vec<Local>>, sum: Option<Option<String>>, pub plan: Option<Result<Plan, Trouble>>, pub sign: Option<Sign>,
    case: Option<Arc<Case>>, /** What was offered, for trying again. */ offer: Option<Box<Offer>>, /** The menu entry of what's installed, but not whole. It may be so on purpose. */ pub old: Option<PathBuf>, /** Why the package itself can't be installed. */ hurdle: Option<Trouble>, /** For a .flatpakref: what it takes, once that's known. */ pub flat: Option<Box<Offer>>, /** What comes with it. */ pub needs: Vec<String>, /** The password is being asked for. */ pub asking: bool, job: Running,
    /** When it began with what it does. */ pub since: Instant, made: Made, motion: Option<Motion>, /** The picture of that, for this frame. */ pub moving: Option<Rc<Pixels>>, /** What pacman or makepkg said last. */ pub lines: Vec<String>, /** How many there were by then. */ heard: u64, /** When the last ones came, and whether the newest is still on its way up. */ came_up: (Instant, bool),
    /** The text under the head, and how many lines it takes. */ pub measured: Option<(String, f32)>, /** Something else is there than before. */ turn: bool, /** The page before, while it's giving way. */ last: Option<Turn>, /** The row that's open. */ pub open: Option<usize>, pub scroll: f32, /** What the keys are on. */ pub at: Option<Act>, pub hot: String, pub down: Option<Press>, /** When that was. */ pressed: Instant, /** The press that has just started something, and when. */ first: Option<(Press, Instant)>, tree: Option<view::El>, mouse: Option<(f32, f32)>, family: String,
}

/// What's being installed, and what people call it. It goes on when the window doesn't.
pub type Running = Arc<Mutex<Option<(Arc<Stop>, std::thread::JoinHandle<News>, String)>>>;

/// So long an icon may take before another one stands in for it.
const PATIENCE: Duration = Duration::from_millis(600);
/// So long after the start the window opens, whatever is still missing. For icons alone it doesn't wait as long.
pub const LATEST: Duration = Duration::from_millis(400);
/// The second press of a double click comes within that.
const TWICE: Duration = Duration::from_millis(500);
/// A page can open its link while somebody is typing or clicking. For so long 安装 can be seen before it takes anything.
const CALM: Duration = Duration::from_secs(1);
const ICONS: Duration = Duration::from_millis(200);
/// A line's way up into its place.
const RISE: Duration = Duration::from_millis(250);
/// How often what others say is looked at.
const OFTEN: Duration = Duration::from_millis(100);
/// About sixty pictures a second, however many the screen could show.
const TICK: Duration = Duration::from_millis(14);
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];

/// Something in the window that moves for as long as it takes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Moves { /** Packages passing by. */ Strip, /** What's being installed, and how much of that is done. */ Ring(What, f32) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What { Package, /** What an AppImage can't start without. */ Tool, Image }
struct Motion { what: Option<What>, since: Instant, /** How far the ring is filled, and when that was. */ part: f32, at: Instant }
/// Pictures made here, by what they are and their size. They're kept until the colours change.
#[derive(Default)]
struct Made { kept: RefCell<HashMap<(u8, u32), (Rc<Pixels>, u32)>>, count: Cell<u32>, ring: Option<Ring>, strip: Option<Strip> }
/// Their numbers begin here. Those of files begin at 0.
pub const OWN: u32 = 1 << 24;
impl Made { fn next(&self) -> u32 { self.count.set((self.count.get() + 1) % OWN); OWN + self.count.get() } }

impl App {
    pub fn new(theme: Theme, (pics, own): (Pictures, Pictures), waker: Waker, path: PathBuf, (from, to): (mpsc::Receiver<Msg>, mpsc::Sender<Msg>), (file, link): (Option<(File, install::Stamp)>, Option<Option<flat::Ref>>), job: Running, began: Instant) -> Self {
        // What was sent before there was one.
        waker.wake();
        let file_name = crate::formats::clean(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
        // Whatever a link ends in.
        let stage = (link.is_none() && stage::is_for(&file_name, file.as_ref().map(|f| &f.0))).then(Stage::new);
        App {
            stage, origin: [0.0; 2], left: false, icons: Icons::new(&theme.icon_theme), theme, pics, own, room: None, shown: RefCell::default(), asked: RefCell::default(), scale: Cell::new(1.0), came: 0, bad: HashSet::new(), began, waker, to, from, focus: Focus::default(), going: false, token: None, path, file_name, file, link: link.flatten(), offered: None, page: Page::Reading, facts: None, called: None, face: None, mark: None, whole: false, patient: true,
            locals: None, sum: None, plan: None, sign: None, case: None, offer: None, old: None, hurdle: None, flat: None, needs: vec![], asking: false, job, since: began, made: Made::default(), motion: None, moving: None, lines: vec![], heard: 0, came_up: (began, false), measured: None, turn: false, last: None, open: None, scroll: 0.0, at: None, hot: String::new(), down: None, pressed: began, first: None, tree: None, mouse: None, family: String::new(),
        }
    }
    /// With the token it was started with, which whoever gets the file first has a use for: its own window, or the program it's passed on to.
    pub fn with(mut self, token: Option<String>) -> Self { self.token = token; self }
    /// Does something on another thread, and has what comes of it sent here.
    pub fn spawn(&self, f: impl FnOnce() -> Msg + Send + 'static) { let (t, w) = (self.to.clone(), self.waker.clone()); std::thread::spawn(move || { t.send(f()).ok(); w.wake(); }); }

    fn take(&mut self, m: Msg, w: &mut Window) {
        let new = matches!(m, Msg::Locals(_) | Msg::Plan(_) | Msg::Said(Said::Facts(_)));
        // How far something is changes all the time.
        self.turn |= !matches!((&m, &self.page), (Msg::News(News::Now(d, _, s)), Page::Work { doing: Some(o), safe, .. }) if same(d, o) && s == safe);
        match m {
            Msg::Bad(s) if self.stage.is_some() => self.stage_bad(s),
            Msg::Bad(s) => self.page = Page::Bad(s.into()),
            Msg::Locals(l) => { self.locals = Some(l); self.go_on(); }
            Msg::Said(Said::Facts(f)) if self.stage.is_some() => { self.stage = None; self.spawn(|| Msg::Locals(pacman::locals())); self.facts = Some(*f); }
            Msg::Said(Said::Facts(f)) => { self.facts = Some(*f); self.go_on(); }
            Msg::Said(Said::Image(i)) => if self.stage.is_some() { self.stage_image(*i); },
            Msg::Now(n) => self.stage_now(n), Msg::Part(p) => self.stage_part(p), Msg::Put(r) => self.stage_put(r), Msg::Tool(a) => self.stage_tool(a),
            Msg::News(n) if self.stage.is_some() => { let over = is_last(&n); self.stage_news(n); if over { self.joined(); } }
            Msg::Said(Said::Broken) if self.stage.is_some() => self.stage_broken(),
            // By its name it should have been one.
            Msg::Said(Said::Other) if self.stage.is_some() && crate::image::bare(&self.file_name) != self.file_name => self.stage_bad(tr("The file is damaged", "文件已损坏")),
            Msg::Said(Said::Name(n)) => self.called = Some(n),
            Msg::Said(Said::Icon(b)) => self.set_face(&b),
            Msg::Said(Said::Whole(more)) => {
                self.whole = true;
                if let Some(f) = &mut self.facts && !more.is_empty() { if !f.script.is_empty() { f.script += "\n\n"; } f.script += &more; }
            }
            Msg::Said(Said::Broken) => {
                // One that only its icon can't be read from is still good enough to search for.
                if self.facts.as_ref().is_none_or(|f| f.kind == formats::Kind::Arch) { self.stop(); self.page = Page::Bad(tr("The package is damaged", "安装包已损坏").into()); }
            }
            Msg::Said(Said::Other) if [".deb", ".rpm"].iter().any(|e| self.file_name.to_ascii_lowercase().ends_with(e)) => { self.stage = None; self.page = Page::Bad(tr("The package is damaged", "安装包已损坏").into()); }
            Msg::Said(Said::Other) => { self.stage = None; let (p, t) = (self.path.clone(), self.token.take()); self.spawn(move || Msg::Passed(pass_on(&p, t))); }
            Msg::Passed(true) => w.close(),
            Msg::Away(r) => { self.going = false; match r { Err(e) if self.stage.is_some() => self.stage_stays(e), _ => w.close() } }
            Msg::Passed(false) => self.page = Page::Bad(tr("Not a package", "不是安装包").into()),
            Msg::Sum(s) => { if s.is_none() { self.page = Page::Bad(tr("Couldn't read the file", "无法读取文件").into()); } self.sum = Some(s); }
            Msg::Plan(p) => { if p == Err(Trouble::Broken) { self.page = Page::Bad(tr("The package is damaged", "安装包已损坏").into()); } self.plan = Some(p); }
            Msg::Sign(s) => { if s == Sign::Wrong { self.page = Page::Bad(tr("Wrong signature, the package may be damaged", "安装包与签名不符，可能已损坏").into()); } self.sign = Some(s); }
            Msg::Case(c, a) => {
                if let Some((p, e)) = c.local.as_ref().and_then(|l| entry(&l.name, &l.version, &self.title())) { (self.old, self.mark) = (Some(p), Some(e.icon).filter(|i| !i.is_empty())); }
                self.case = Some(Arc::new(c));
                match a { Some(a) => self.found(a), None => self.search() }
            }
            Msg::Found(a) => self.found(a),
            Msg::News(n) => self.news(n),
            // One is only the helper saying it's ready.
            Msg::Picture(g) => if let Some(k) = self.asked.borrow().get(g.id as usize).cloned() { self.came += 1; if g.data.is_empty() { self.bad.insert(k.0.clone()); } self.shown.borrow_mut().insert(k, (!g.data.is_empty()).then(|| Rc::new(Pixels { id: g.id, w: g.w, h: g.h, mask: g.mask, data: g.data.into(), /* It moves, and changes its size. */ apart: (self.stage.is_some() && !g.mask).then_some(Apart { row: g.w, solid: false }) }))); },
            Msg::Interface => {
                let t = theme::load();
                qingqi::design::set_motion(theme::motion());
                if t == self.theme { return; }
                if t.icon_theme != self.theme.icon_theme { self.icons = Icons::new(&t.icon_theme); self.shown.borrow_mut().clear(); }
                (self.theme, self.measured) = (t, None);
                self.made.kept.borrow_mut().clear();
            }
        }
        if new { self.learn(); }
        self.at = self.at.filter(|a| view::stops(self).contains(a));
    }

    fn set_face(&mut self, b: &[u8]) { if self.room.is_none() { self.room = crate::thumb::Room::make(); } self.face = self.room.as_ref().and_then(|r| keep(b, &r.0)); }

    /// Once it's known what the file is and what's installed.
    fn go_on(&mut self) {
        if self.is_flat() && matches!(self.page, Page::Reading) { self.page = Page::Ask; }
        let (Some(f), Some(l)) = (&self.facts, &self.locals) else { return };
        if !matches!(self.page, Page::Reading) { return; }
        if f.kind != formats::Kind::Arch { let (f, l) = (f.clone(), l.clone()); return self.spawn(move || { let (c, a) = find::begin(&f, &l); Msg::Case(c, a) }); }
        if !pacman::runs_here(&f.arch) { self.page = Page::Bad(tr("Doesn't work on this computer", "不适用于这台电脑").into()); return; }
        self.page = Page::Ask;
        let Some((file, _)) = &self.file else { return };
        let (Ok(a), Ok(b), Ok(c)) = (file.try_clone(), file.try_clone(), file.try_clone()) else { return };
        let l = l.clone();
        self.spawn(move || Msg::Plan(pacman::plan_file(&a, &l)));
        let (t, w, name, version, path) = (self.to.clone(), self.waker.clone(), f.name.clone(), f.version.clone(), self.path.clone());
        std::thread::spawn(move || {
            let s = install::sum(&b);
            t.send(Msg::Sum(s.clone())).ok();
            w.wake();
            let Some(s) = s else { return };
            t.send(Msg::Sign(sign(&c, &path, &s, &name, &version))).ok();
            w.wake();
        });
    }
    fn is_flat(&self) -> bool { self.facts.as_ref().is_some_and(|f| f.kind == formats::Kind::Flat) }
    fn search(&mut self) {
        if self.is_flat() { self.page = Page::Ask; if let Some(r) = self.link.clone().or_else(|| flat::read(&self.file.as_ref()?.0)?) { let w = self.waker.clone(); ask_flathub(r, self.to.clone(), move || w.wake()); } return; }
        self.page = Page::Search;
        if let (Some(c), Some(l)) = (self.case.clone(), self.locals.clone()) { self.spawn(move || Msg::Found(c.find(&l))); }
    }
    fn found(&mut self, a: Answer) {
        match a {
            Answer::Offer(o) if self.is_flat() => self.flat = Some(o),
            Answer::Offer(o) => self.page = Page::Match(o),
            Answer::Have { title, name, version } => { if title.is_some() { self.called = title; } self.done(&name, version, false); }
            Answer::None => self.page = Page::Nothing,
            Answer::Offline => self.page = Page::Offline(Trouble::Offline),
            Answer::Server => self.page = Page::Offline(Trouble::Server),
        }
    }

    /// The version that's there already.
    pub fn have(&self) -> Option<&str> { let n = if let Page::Match(o) = &self.page { &o.name } else { &self.facts.as_ref()?.name }; self.locals.as_ref()?.iter().find(|l| l.name == *n).map(|l| l.version.as_str()) }
    /// Why the package can't be installed.
    pub fn but(&self) -> Option<Trouble> {
        if let Page::Match(o) = &self.page { o.but.clone() } else { self.hurdle.clone() }
    }
    /// What follows for a package from it and what's installed. That's asked for in every frame, and takes far too long for one.
    fn learn(&mut self) {
        if self.facts.as_ref().is_none_or(|f| f.kind != formats::Kind::Arch) || self.locals.is_none() { return; }
        (self.hurdle, self.needs) = (self.trouble(), view::needs(self));
    }
    fn trouble(&self) -> Option<Trouble> {
        let f = self.facts.as_ref()?;
        let own = Local { name: f.name.clone(), version: f.version.clone(), conflicts: f.conflicts.clone(), provides: f.provides.clone(), ..Default::default() };
        let hit = pacman::conflicts(&[own], self.locals.as_deref().unwrap_or(&[]));
        if !hit.is_empty() { return Some(find::against(hit, self.locals.as_deref().unwrap_or(&[]))); }
        match self.plan.as_ref()? { Err(t) => Some(t.clone()), Ok(p) => find::but(p, &[&f.name], self.locals.as_deref().unwrap_or(&[])) }
    }
    /// Whether the button can be pressed: everything it takes is known.
    pub fn ready(&self) -> bool { !self.asking && match &self.page { Page::Ask if self.is_flat() => self.flat.is_some(), Page::Ask => self.whole && self.sign.is_some() && matches!(self.sum, Some(Some(_))) && matches!(self.plan, Some(Ok(_))) && self.but().is_none(), Page::Match(o) => o.but.is_none(), Page::Done { open, .. } => open.is_some(), _ => false } }
    pub fn verb(&self) -> &'static str {
        match (self.have(), &self.facts, &self.page) {
            (_, _, Page::Match(o)) if o.again => tr("Reinstall", "重新安装"),
            (Some(old), Some(f), Page::Ask) => match versions::compare(&f.version, old) { std::cmp::Ordering::Greater => tr("Update", "更新"), std::cmp::Ordering::Equal => tr("Reinstall", "重新安装"), _ => tr("Downgrade", "降级") },
            _ => tr("Install", "安装"),
        }
    }
    /// What people call it.
    pub fn title(&self) -> String {
        if let Page::Match(o) = &self.page { return self.title_of(o); }
        if let Some(o) = &self.offer { return self.title_of(o); }
        self.called.clone().or_else(|| self.facts.as_ref().map(|f| f.name.clone())).unwrap_or_else(|| self.file_name.clone())
    }
    fn title_of(&self, o: &Offer) -> String { o.title.clone().or_else(|| self.called.clone()).unwrap_or_else(|| o.name.clone()) }

    /// `left`: although the last time was cut off.
    fn install(&mut self, left: bool) {
        let job = match std::mem::replace(&mut self.page, Page::Reading) {
            p if self.is_flat() => { self.page = p; let Some(o) = &self.flat else { return }; Job::Offer(o.clone()) }
            Page::Match(o) => { self.offer = Some(o.clone()); self.page = Page::Match(o.clone()); Job::Offer(o) }
            p => {
                self.page = p;
                let (Some((f, stamp)), Some(Some(sum)), Some(Ok(plan)), Some(facts)) = (&self.file, &self.sum, &self.plan, &self.facts) else { return };
                let Ok(file) = f.try_clone() else { return };
                Job::File(Shown { file, stamp: *stamp, sum: sum.clone(), name: facts.name.clone(), version: facts.version.clone() }, plan.clone())
            }
        };
        self.begin_job(job, left, self.title());
    }
    pub fn begin_job(&mut self, job: Job, left: bool, title: String) {
        let (stop, t, w) = (Arc::new(Stop::default()), self.to.clone(), self.waker.clone());
        // Only ever one.
        if self.has_job() { return; }
        self.asking = true;
        let h = install::start(job, left, stop.clone(), move |n| { t.send(Msg::News(n)).ok(); w.wake(); });
        *self.job.lock().unwrap() = Some((stop, h, title));
    }
    pub fn has_job(&self) -> bool { self.job.lock().unwrap().is_some() }
    /// The job is over, so its thread is.
    fn joined(&self) { if let Some((_, h, _)) = self.job.lock().unwrap().take() { h.join().ok(); } }
    fn news(&mut self, n: News) {
        let over = is_last(&n);
        match n {
            News::Begun => { self.asking = false; self.open = None; self.begun(); self.page = Page::Work { doing: None, part: 0.0, safe: true }; }
            News::Now(d, p, s) => if let Page::Work { doing, part, safe } = &mut self.page { if !doing.as_ref().is_some_and(|o| same(o, &d)) { self.since = Instant::now(); } *doing = Some(d); *part = part.max(p); *safe = s; },
            News::Done(v, bad) => { let n = self.offer.as_ref().map(|o| o.name.clone()).or(self.facts.as_ref().map(|f| f.name.clone())).unwrap_or_default(); self.done(&n, v, bad); }
            News::Back => self.ask_again(),
            News::Failed(y) => { self.asking = false; self.hear(); self.page = if y == Why::Pacman(Trouble::Left) { Page::Left } else { Page::Failed(y) }; }
        }
        if over { self.joined(); }
    }
    /// The job goes on after the password.
    pub fn begun(&mut self) { self.lines.clear(); self.since = Instant::now(); }
    /// The last lines, if there are new ones. One that nothing came before for a while moves up into its place.
    pub fn hear(&mut self) {
        let Some(v) = install::lines(&mut self.heard) else { return };
        if v != self.lines { self.came_up = (Instant::now(), self.came_up.0.elapsed() > RISE); self.lines = v; }
    }
    /// How far below its place the newest line still is, and how much of it shows.
    pub fn rise(&self) -> (f32, f32) {
        let t = if self.came_up.1 && self.motion.is_some() { ease(EASE, self.came_up.0.elapsed().as_secs_f32() / RISE.as_secs_f32()) } else { 1.0 };
        (8.0 * (1.0 - t), t)
    }
    fn ask_again(&mut self) { self.asking = false; self.page = match &self.offer { Some(o) => Page::Match(o.clone()), None => Page::Ask }; }
    fn done(&mut self, name: &str, version: String, bad: bool) {
        let open = entry(name, &version, &self.title());
        if self.called.is_none() { self.called = open.as_ref().map(|e| e.1.name.clone()); }
        // By now the icon theme has it.
        if let Some(i) = open.as_ref().map(|e| e.1.icon.clone()).filter(|i| !i.is_empty()) { self.icons = Icons::new(&self.theme.icon_theme); self.mark = Some(i); }
        self.asking = false;
        self.page = Page::Done { version, open: open.map(|e| e.0), bad };
    }
    pub fn stop(&self) { if let Some((s, ..)) = &*self.job.lock().unwrap() { s.stop(); } }

    /// Whether that can be done now. 取消 always can.
    pub fn allows(&self, a: Act) -> bool { a == Act::Leave || !self.going && view::stops(self).contains(&a) && !(a == Act::Open && self.stage.as_ref().is_some_and(Stage::is_busy)) }
    /// Starts a program, and closes the window once that's on its way: only the one that was pressed can have another come to the front.
    pub fn leave_for(&mut self, f: impl FnOnce(&Focus) -> Result<Started, String> + Send + 'static) {
        if std::mem::replace(&mut self.going, true) { return; }
        let (t, w) = (self.to.clone(), self.waker.clone());
        starts::start(&self.focus, f, move |r| { t.send(Msg::Away(r.map(drop))).ok(); w.wake(); });
    }
    pub fn show_log(&self) { starts::log(install::log_file(), &self.focus); }
    pub fn act(&mut self, a: Act, w: &mut Window) {
        if !self.allows(a) { return; }
        self.turn = true;
        if self.stage.is_some() { return self.stage_act(a, w); }
        match a {
            Act::Main => if let Page::Done { open: Some(p), .. } = &self.page { let p = p.clone(); self.leave_for(move |f| starts::program(&p, f)); } else { self.install(false); },
            Act::Open => if let Some(p) = self.old.clone() { self.leave_for(move |f| starts::program(&p, f)); },
            Act::Leave => if let Page::Work { safe, .. } = &self.page { if *safe { self.stop(); } } else { self.stop(); w.close(); },
            Act::Again => match &self.page { Page::Offline(_) => self.search(), p => { let left = matches!(p, Page::Left); self.ask_again(); self.locals = Some(pacman::locals()); self.learn(); self.install(left); } },
            Act::Log => self.show_log(),
            Act::Row(i) => { self.open = if self.open == Some(i) { None } else { Some(i) }; self.scroll = 0.0; }
            Act::Carry | Act::Run | Act::Remove => {}
        }
    }
    fn key(&mut self, k: Key, w: &mut Window) {
        let stops = view::stops(self);
        match k {
            // Nothing else while it's in somebody's hand.
            _ if self.stage_is_held() => if k == Key::Escape { self.stage_up(false); },
            Key::Tab => {
                let (n, back) = (stops.len(), w.key_mods().shift);
                let i = self.at.and_then(|a| stops.iter().position(|s| *s == a));
                // The first one after the button that's meant anyway.
                self.at = if n == 0 { None } else { Some(stops[match i { None => if back { n - 1 } else { 0 }, Some(i) => (i + if back { n - 1 } else { 1 }) % n }]) };
            }
            Key::Enter | Key::Text(_) if w.is_repeat() => {}
            Key::Enter => if let Some(a) = self.enter() { self.act(a, w); },
            Key::Text(t) if t == " " => if self.at.is_some() && let Some(a) = self.enter() { self.act(a, w); },
            Key::Escape if w.is_repeat() => {}
            Key::Escape => if let Some(i) = self.open { self.act(Act::Row(i), w); } else { self.act(Act::Leave, w); },
            Key::Up | Key::Down if self.open.is_some() => self.scroll += if k == Key::Down { 40.0 } else { -40.0 },
            Key::PageUp | Key::PageDown if self.open.is_some() => self.scroll += if k == Key::PageDown { 160.0 } else { -160.0 },
            Key::Left | Key::Right => { let b: Vec<Act> = stops.iter().filter(|a| !matches!(a, Act::Row(_))).copied().collect(); if let Some(i) = b.iter().position(|a| Some(*a) == self.at) { self.at = b.get(if k == Key::Right { i + 1 } else { i.wrapping_sub(1) }).copied().or(self.at); } else { self.at = b.last().copied(); } }
            _ => {}
        }
    }
    /// What Enter does: what the keys are on, or else what the page is for. It has to be there to be seen, and as long as pages change on both of them.
    fn enter(&self) -> Option<Act> {
        let stops = view::stops(self);
        let on = self.at.filter(|a| stops.contains(a));
        let a = on.unwrap_or_else(|| match &self.page {
            _ if self.stage.is_some() => self.stage_main(),
            Page::Reading | Page::Search | Page::Ask | Page::Match(_) | Page::Work { .. } => Act::Main,
            _ if self.ready() => Act::Main,
            _ if stops.contains(&Act::Again) => Act::Again,
            _ => Act::Leave,
        });
        let seen = |t: &view::El| t.find(&|e| e.action == Some(a) || a == Act::Carry && e.key == stage::CARRY).map(|e| e.key.clone());
        let now = seen(self.tree.as_ref()?)?;
        let last = self.last.as_ref().filter(|l| !l.is_over());
        // It doesn't close a page that nobody has seen.
        let calm = !self.turn && last.is_none() || on.is_some() || a != Act::Leave;
        (calm && self.allows(a) && !self.is_sudden(a) && last.is_none_or(|l| seen(&l.page).as_ref() == Some(&now))).then_some(a)
    }
    /// Whether a press can only be meant for something else, as nobody has read yet what a link has brought.
    fn is_sudden(&self, a: Act) -> bool { a == Act::Main && self.link.is_some() && matches!(self.page, Page::Ask) && self.offered.is_none_or(|t| t.elapsed() < CALM) }
    /// That time begins with the first frame it can be pressed in.
    fn offers(&mut self, t: &view::El) { if self.link.is_some() && self.offered.is_none() && matches!(self.page, Page::Ask) && t.find(&|e| e.action == Some(Act::Main)).is_some() { self.offered = Some(Instant::now()); } }
    /// What can be pressed may be somewhere else at once, while nobody is that quick.
    fn keep(&mut self, new: &view::El) {
        if self.last.as_ref().is_some_and(|l| !l.has_come()) || self.tree.as_ref().is_none_or(|o| spots(o) == spots(new)) { return; }
        self.last = self.tree.take().map(|page| Turn { page, since: Instant::now(), found: false, hot: String::new() });
    }
    /// The button that's meant by a press there.
    fn under(&self, x: f32, y: f32) -> Option<Press> { let t = self.tree.as_ref()?; self.last.as_ref().filter(|l| !l.is_over()).map_or_else(|| press(t, x, y), |l| l.press(t, x, y)).filter(|p| self.is_there(p)) }
    fn press(&mut self, x: f32, y: f32) {
        // Clicked twice, what has just been started isn't cancelled by it. That's only for the very next press.
        let again = self.first.take().is_some_and(|(p, at)| at.elapsed() < TWICE && p.is_on(x, y));
        self.down = self.under(x, y).filter(|p| !again && !self.is_sudden(p.act));
        (self.pressed, self.at) = (Instant::now(), None);
    }
    /// What's to be done once the button is let go there.
    fn release(&mut self, x: f32, y: f32) -> Option<Act> {
        let p = self.down.take().filter(|p| p.is_on(x, y) && self.is_there(p))?;
        let a = p.act;
        if matches!(a, Act::Main | Act::Again) { self.first = Some((p, self.pressed)); }
        Some(a)
    }
    /// Whether there's still such a button, wherever it is by now.
    fn is_there(&self, p: &Press) -> bool {
        if let Act::Row(_) = p.act { return view::stops(self).contains(&p.act); }
        // 取消 while the file was still being read. It closes what comes then, too.
        if p.act == Act::Leave && self.stage.as_ref().is_some_and(Stage::is_fresh) { return true; }
        if self.stage.is_some() { self.stage_buttons() } else { view::buttons(self) }.iter().any(|b| (b.0, b.2, b.3) == (&p.key, p.act, true))
    }
    fn fit(&mut self, p: &mut Painter, w: &mut Window) {
        self.measured = view::measure(self, p, self.scale.get());
        let (wide, high) = view::size(self);
        w.resize(wide.round() as i32, high.round() as i32);
    }
    /// One of our own pictures, made if it isn't there. `f` gets its number, and may give something back that goes with it.
    pub fn made(&self, kind: u8, px: u32, f: impl FnOnce(u32) -> (Rc<Pixels>, u32)) -> (Rc<Pixels>, u32) { self.made.kept.borrow_mut().entry((kind, px)).or_insert_with(|| f(self.made.next())).clone() }
    fn moves(&self) -> Option<Moves> {
        match (&self.stage, &self.page) { (Some(s), _) => s.moves(), (_, Page::Work { part, .. }) => Some(Moves::Ring(What::Package, *part)), (_, Page::Search) => Some(Moves::Strip), _ => None }
    }
    /// Makes the picture that moves as it is now, and sees to it that the next one comes.
    fn move_on(&mut self, l: &Look, w: &mut Window) {
        // What's fading away goes on for so long.
        let Some(m) = self.moves().or(self.last.as_ref().filter(|l| l.found).map(|_| Moves::Strip)) else { (self.motion, self.moving) = (None, None); return };
        let (now, what) = (Instant::now(), match m { Moves::Strip => None, Moves::Ring(w, _) => Some(w) });
        let o = self.motion.take().filter(|o| o.what == what).unwrap_or(Motion { what, since: now, part: 0.0, at: now });
        let (t, q) = (now.duration_since(o.since).as_secs_f32(), self.scale.get() * view::grown(self));
        let mut part = o.part;
        let (p, next) = match m {
            Moves::Strip => {
                let s = self.made.strip.take().filter(|s| s.is_for(q)).unwrap_or_else(|| Strip::new(q, view::SIZE.0));
                let draw = |id| s.draw(id, t, l.faint, l.ring, l.glass);
                let r = match Strip::rests(t) { Some(r) => (self.made(4, q.to_bits(), |id| (draw(id), 0)).0, Duration::from_secs_f32(r + 0.002)), None => (draw(self.made.next()), TICK) };
                self.made.strip = Some(s);
                r
            }
            Moves::Ring(w, to) => {
                if w != What::Image && now.duration_since(self.came_up.0) >= OFTEN { self.hear(); }
                // Never quite empty, for the light to have a place, and never full, as then it would be done. It gets there bit by bit, and never back.
                part += (to.clamp(0.04, 0.98) - part).max(0.0) * (1.0 - (-now.duration_since(o.at).as_secs_f32() / 0.15).exp());
                let side = (view::RING * q).round() as u32;
                let r = self.made.ring.take().filter(|r| r.is_for(side)).unwrap_or_else(|| Ring::new(side));
                let p = r.draw(self.made.next(), part, Some(t), l.ring, l.soft);
                self.made.ring = Some(r);
                (p, TICK)
            }
        };
        (self.motion, self.moving) = (Some(Motion { part, at: now, ..o }), Some(p));
        w.redraw_briefly_in(next);
    }

    /// An icon `size` points wide, once it's there.
    pub fn picture(&self, f: PathBuf, size: f32) -> Option<Rc<Pixels>> {
        let k = (f, (size * self.scale.get()).round() as u32);
        if let Some(p) = self.shown.borrow().get(&k) { return p.clone(); }
        let mut a = self.asked.borrow_mut();
        // Whether it can be drawn at all is known after the first.
        if self.is_good(&k.0) && a.iter().any(|o| o.0 == k.0 && matches!(self.shown.borrow().get(o), Some(None))) { return None; }
        self.shown.borrow_mut().insert(k.clone(), None);
        let mask = k.0.file_stem().is_some_and(|n| n.to_string_lossy().ends_with("-symbolic"));
        let from = if self.face.as_ref() == Some(&k.0) { &self.own } else { &self.pics };
        from.ask(Want { id: a.len() as u32, file: k.0.clone(), px: k.1, high: k.1, mask, stop: None });
        a.push(k);
        None
    }
    pub fn is_good(&self, f: &PathBuf) -> bool { !self.bad.contains(f) }
    /// Something has been drawn already.
    pub fn is_seen(&self) -> bool { self.tree.is_some() }
    /// The icon of whatever the window is for.
    pub fn own_face(&self, size: f32) -> Option<Rc<Pixels>> { if self.stage.is_some() { self.stage_icon(size) } else { self.face(size) } }
    pub fn icon(&self, names: &[&str], size: f32) -> Option<Rc<Pixels>> { self.picture(self.icons.find(names, size, (size * self.scale.get()).round() as u32)?, size) }
    /// The program's own icon. The theme's version of it looks like everything else, so that comes first.
    pub fn face(&self, size: f32) -> Option<Rc<Pixels>> {
        let own = self.offer.as_deref().or(if let Page::Match(o) = &self.page { Some(o) } else { None }).map(|o| o.name.as_str());
        let mut names: Vec<&str> = self.mark.as_deref().into_iter().chain(own).chain(self.facts.as_ref().map(|f| f.name.as_str())).collect();
        for n in names.clone() { for e in ["-bin", "-stable", "-desktop"] { if let Some(n) = n.strip_suffix(e) { names.push(n); } } }
        let px = (size * self.scale.get()).round() as u32;
        if let Some(f) = [self.icons.find(&names, size, px), self.face.clone()].into_iter().flatten().find(|f| self.is_good(f)) { return self.picture(f, size); }
        if self.patient && !self.whole { return None; }
        self.icon(&["package-x-generic", "application-x-executable"], size)
    }
}
// Whoever still installs the icon needs its file.
impl Drop for App { fn drop(&mut self) { self.stage = None; } }

/// Asks what the desktop looks like by now, and tells whenever that changes.
pub fn follow_theme(tell: impl Fn() + Send + Clone + 'static) {
    let t = tell.clone();
    std::thread::spawn(move || { theme::refresh_interface(); t(); });
    // Every program's settings are in there, and asking for ours takes a process.
    let asks = Arc::new(AtomicBool::new(false));
    let on = Watcher::new(move |_| {
        tell();
        if asks.swap(true, Relaxed) { return; }
        let (asks, tell) = (asks.clone(), tell.clone());
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(250)); asks.store(false, Relaxed); if theme::refresh_interface() { tell(); } });
    });
    for d in ["gtk-3.0", "dconf"] { on.add(&qingqi::config_dir().join(d)); }
}

/// The menu entry of an installed package that's most likely the program itself.
fn entry(name: &str, version: &str, title: &str) -> Option<(PathBuf, crate::formats::Entry)> {
    let lang = crate::formats::lang();
    let mut files = pacman::entries(name, version);
    if files.is_empty() { files = flat::entries(name); }
    let mut v: Vec<(PathBuf, String, crate::formats::Entry)> = files.into_iter().filter_map(|p| Some((p.clone(), p.to_str()?.split_once("applications/")?.1.strip_suffix(".desktop")?.to_owned(), crate::formats::entry(&std::fs::read_to_string(&p).ok()?, &lang)?))).collect();
    let i = crate::pick::main(v.iter().map(|e| (e.1.as_str(), &e.2)), &[title, name], |_| 0)?;
    let (p, _, e) = v.swap_remove(i);
    Some((p, e))
}

/// The package's icon in a file, where the helper that draws it can read it.
pub fn keep(b: &[u8], d: &std::path::Path) -> Option<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let end = if b.starts_with(b"\x89PNG") { "png" } else { "svg" };
    let f = d.join(format!("simi-{}.{end}", std::process::id()));
    std::fs::remove_file(&f).ok();
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&f).and_then(|mut o| o.write_all(b)).ok()?;
    Some(f)
}

/// Where a package is from, if anything vouches for that.
pub fn sign(f: &File, path: &std::path::Path, sum: &str, name: &str, version: &str) -> Sign {
    if let Some((r, _)) = pacman::known_sum(name, version).into_iter().find(|k| k.1 == sum) { return Sign::Repo(r); }
    let mut s = path.as_os_str().to_owned();
    s.push(".sig");
    if !std::fs::metadata(&s).is_ok_and(|m| m.is_file() && m.len() < 1 << 16) { return Sign::None; }
    let Ok(f) = f.try_clone() else { return Sign::Strange };
    // With pacman's keys, which everybody can read. The file by its descriptor, as something else could be at its path by now.
    let o = std::process::Command::new("/usr/bin/gpg").args(["--homedir", "/etc/pacman.d/gnupg", "--no-permission-warning", "--no-autostart", "--batch", "--no-tty", "--status-fd", "1", "--verify", "--"]).arg(&s).arg("/proc/self/fd/0").env("LC_ALL", "C").stdin(f).output();
    o.map_or(Sign::Strange, |o| signed(&String::from_utf8_lossy(&o.stdout)))
}
/// From what gpg reports.
fn signed(s: &str) -> Sign {
    let of = |k: &str| s.lines().find_map(|l| l.strip_prefix("[GNUPG:] ")?.strip_prefix(k));
    if of("BADSIG ").is_some() { return Sign::Wrong; }
    match of("GOODSIG ") { Some(who) if of("TRUST_FULLY").is_some() || of("TRUST_ULTIMATE").is_some() => Sign::By(crate::formats::clean(who.split_once(' ').map_or("", |x| x.1).split(" <").next().unwrap_or(""))), _ => Sign::Strange }
}

/// Gives a file that isn't a package to the program that would have had it.
fn pass_on(path: &std::path::Path, token: Option<String>) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().replace(".pkg.tar", ".tar");
    let apps = qingqi::apps::installed();
    let mime = qingqi::mime::of_name(&name);
    qingqi::apps::for_mime(&apps, mime).into_iter().find(|a| a.id != "simi.desktop" && a.id != "simi-link.desktop").is_some_and(|a| starts::pass_on(a, path, token))
}
/// Everything about the file, on threads of its own, started before there's a window.
pub fn begin(path: &std::path::Path, to: &mpsc::Sender<Msg>, wake: impl Fn() + Send + Clone + 'static) -> Option<(File, install::Stamp)> {
    use std::os::unix::fs::OpenOptionsExt;
    let bad = |s| { to.send(Msg::Bad(s)).ok(); None };
    // Something else than a file may never answer.
    let f = match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path) {
        Ok(f) => f,
        Err(e) => return bad(match e.kind() { std::io::ErrorKind::NotFound => tr("File not found", "文件不存在"), std::io::ErrorKind::PermissionDenied => tr("No permission to read the file", "没有读取权限"), _ => tr("Couldn't read the file", "无法读取文件") }),
    };
    if !f.metadata().is_ok_and(|m| m.is_file()) { return bad(tr("Not a package", "不是安装包")); }
    let stamp = install::stamp(&f)?;
    let single = stage::is_for(&path.file_name().unwrap_or_default().to_string_lossy(), Some(&f));
    match flat::read(&f) {
        Some(Some(r)) => { ask_flathub(r, to.clone(), wake); return Some((f, stamp)); }
        Some(None) => return bad(tr("This package isn't supported", "不支持此安装包")),
        None => {}
    }
    let (g, t, w, name) = (f.try_clone().ok()?, to.clone(), wake.clone(), path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    std::thread::spawn(move || read::read(&g, &name, |s| { t.send(Msg::Said(s)).ok(); w(); }));
    let t = to.clone();
    // Those don't matter to one that brings everything.
    if !single { std::thread::spawn(move || { t.send(Msg::Locals(pacman::locals())).ok(); wake(); }); }
    Some((f, stamp))
}

/// The same for a link: what it leads to, if that's anything.
pub fn follow(r: Option<flat::Ref>, to: &mpsc::Sender<Msg>, wake: impl Fn() + Send + Clone + 'static) { match r { Some(r) => ask_flathub(r, to.clone(), wake), None => { to.send(Msg::Bad(tr("This package isn't supported", "不支持此安装包"))).ok(); } } }

/// What's known of a .flatpakref's program right away, and the rest as it comes.
fn ask_flathub(r: flat::Ref, to: mpsc::Sender<Msg>, wake: impl Fn() + Send + Clone + 'static) {
    let facts = |id: &str, m: &flat::Meta| Msg::Said(Said::Facts(Box::new(Facts { kind: formats::Kind::Flat, name: id.into(), version: m.version.clone(), about: m.about.clone(), ..Default::default() })));
    to.send(facts(&r.id, &flat::Meta::default())).ok();
    wake();
    std::thread::spawn(move || {
        let (t, w, id) = (to.clone(), wake.clone(), r.id.clone());
        let a = flat::open(&r, move |m| {
            t.send(facts(&id, &m)).ok();
            if !m.name.is_empty() { t.send(Msg::Said(Said::Name(m.name.clone()))).ok(); }
            w();
            if let Some(b) = m.picture() { t.send(Msg::Said(Said::Icon(b))).ok(); }
            t.send(Msg::Said(Said::Whole(String::new()))).ok();
            w();
        });
        to.send(match a { Ok(a) => Msg::Found(a), Err(s) => Msg::Bad(s) }).ok();
        wake();
    });
}

impl Program for App {
    fn event(&mut self, e: Event, w: &mut Window) {
        // What was pressed twice may still come after the first has closed the window.
        if matches!(e, Event::Key(_) | Event::Down { .. } | Event::Up { .. }) { if w.is_closed() { return; } self.focus = w.focus(); }
        match e {
            Event::Wake => while let Ok(m) = self.from.try_recv() { self.take(m, w); },
            Event::Timer => { let t = self.began.elapsed(); if t >= PATIENCE { self.turn |= std::mem::take(&mut self.patient); } else if !w.is_early() { w.wake_after(PATIENCE - t); } }
            Event::Close => { self.stop(); w.close(); }
            Event::Key(k) => self.key(k, w),
            Event::Motion(x, y) => {
                self.mouse = Some((x, y));
                if self.stage_is_held() { self.stage_move((x, y)); return w.redraw_briefly(); }
                if self.stage_holds((x, y)) { w.set_cursor(Cursor::Grab); if self.hot.is_empty() { return; } self.hot.clear(); return w.redraw(); }
                let hot = self.tree.as_ref().and_then(|t| t.hit(x, y, &|e| e.action.is_some()));
                let (key, on) = (hot.map_or(String::new(), |e| e.key.clone()), hot.is_some());
                w.set_cursor(if on { Cursor::Pointer } else { Cursor::Default });
                if key == self.hot { return; }
                self.hot = key;
            }
            Event::Leave => { if self.stage_is_held() { self.stage_up(false); } self.mouse = None; self.hot.clear(); self.down = None; }
            Event::Down { button: Button::Left, x, y, .. } if self.stage.is_some() && self.stage_down((x, y)) => { self.at = None; w.set_cursor(Cursor::Grabbing); }
            Event::Up { button: Button::Left, .. } if self.stage_is_held() => { self.stage_up(true); w.set_cursor(Cursor::Default); }
            Event::Down { button: Button::Left, x, y, .. } => self.press(x, y),
            Event::Up { button: Button::Left, x, y } => if let Some(a) = self.release(x, y) { self.act(a, w); },
            Event::Scroll { dy, .. } if self.open.is_some() => self.scroll += dy,
            _ => return,
        }
        w.redraw();
    }
    fn opens(&mut self, p: &mut Painter, w: &mut Window) -> bool {
        let (t, unknown) = (self.began.elapsed(), self.stage.as_ref().map_or(matches!(self.page, Page::Reading), Stage::is_reading));
        if unknown && t < LATEST { return false; }
        self.scale.set(w.scale());
        self.fit(p, w);
        // Asks for the pictures.
        if self.stage.is_some() { self.stage_ask(); } else { view::view(self, &look(&self.theme)); }
        let face = view::grown(self) * if matches!(self.page, Page::Done { .. }) { LARGE } else { FACE };
        let bare = self.came < self.asked.borrow().len() || self.stage.is_some() && !self.stage_has_icon() || matches!(self.page, Page::Ask | Page::Done { .. }) && !self.whole && self.face(face).is_none();
        if bare && t < ICONS { w.wake_after(ICONS - t); return false; }
        w.wake_after(PATIENCE.saturating_sub(t));
        let (t, k) = (self.to.clone(), self.waker.clone());
        follow_theme(move || { t.send(Msg::Interface).ok(); k.wake(); });
        // The other window did that when it had a look at what's installed.
        if self.stage.is_none() { std::thread::spawn(home::tidy); }
        if let Some(t) = self.token.take() { w.activate(Some(&t)); }
        true
    }
    fn draw(&mut self, p: &mut Painter, w: &mut Window, size: (f32, f32), k: f32) {
        self.scale.set(k);
        if self.family != self.theme.font { if !self.family.is_empty() { p.fonts = qingqi::font::Fonts::new(&self.theme.font); p.forget(); } self.family = self.theme.font.clone(); }
        self.fit(p, w);
        if self.stage.is_some() { self.stage_step(); }
        let l = look(&self.theme);
        self.move_on(&l, w);
        // It stays in the middle of a window that somebody else made larger.
        let (wide, high) = view::size(self);
        self.origin = [((size.0 / k - wide) / 2.0).max(0.0).round(), ((size.1 / k - high) / 2.0).max(0.0).round()];
        put(p, &self.made(0, 0, |id| (slope(id, l.a, l.b), 0)).0, [0.0, 0.0, size.0, size.1], 1.0);
        if self.stage.is_some() {
            self.last.take_if(|l| l.is_over());
            let t = self.stage_draw(p, w, &l, k);
            self.keep(&t);
            self.turn = false;
            if let Some((x, y)) = self.mouse && !self.stage_is_held() { self.hot = t.hit(x, y, &|e| e.action.is_some()).map_or(String::new(), |e| e.key.clone()); }
            self.tree = Some(t);
            return;
        }
        let place = [self.origin[0], self.origin[1], wide, high];
        let strip = |t: &view::El| t.find(&|e| e.key == "strip").is_some();
        self.last.take_if(|l| l.is_over());
        // A page that has begun to come is let in before the next one takes its place. In a window of another size nothing comes any more.
        let held = if self.turn && self.last.as_ref().is_some_and(|l| l.has_come() && l.page.rect == place) { self.tree.take().filter(|o| o.rect == place) } else { None };
        let t = match held {
            Some(mut t) => { if let Some(m) = &self.moving { renew(&mut t, m); } t }
            None => {
                let mut t = view::view(self, &l);
                t.layout(p, k, place);
                if let Some(e) = t.find(&|e| e.key == "open") { self.scroll = e.scroll.unwrap_or(0.0); }
                if std::mem::take(&mut self.turn) && self.last.is_none() { self.last = self.tree.take().map(|page| { let found = strip(&page) && !strip(&t); Turn { page, since: Instant::now(), found, hot: self.hot.clone() } }); }
                t
            }
        };
        let ground = std::mem::take(&mut p.quads);
        // In a window of another size it's gone at once.
        if let Some(o) = self.last.as_mut().filter(|l| l.page.rect == place) {
            if let Some(m) = &self.moving { renew(&mut o.page, m); }
            // The log doesn't change with the page.
            if let Some(n) = t.find(&|e| e.key == "log") { take_over(&mut o.page, n); }
            o.page.paint(p, k, &o.hot, false);
        }
        let old = std::mem::take(&mut p.quads);
        t.paint(p, k, &self.hot, self.down.is_some());
        if let Some(l) = self.last.as_ref().filter(|l| l.page.rect == place) {
            if old == p.quads { self.last = None; } else { p.quads = mix(&old, &p.quads, l.at(), l.pace()); w.redraw_briefly(); }
        }
        p.quads.splice(0..0, ground);
        self.offers(&t);
        // Something else may be under the pointer now.
        if let Some((x, y)) = self.mouse { self.hot = t.hit(x, y, &|e| e.action.is_some()).map_or(String::new(), |e| e.key.clone()); }
        self.tree = Some(t);
    }
}

fn is_last(n: &News) -> bool { matches!(n, News::Done(..) | News::Back | News::Failed(_)) }

/// Whether it's the same it's doing, only further.
pub fn same(a: &Doing, b: &Doing) -> bool { std::mem::discriminant(a) == std::mem::discriminant(b) }

/// What moves goes on on a page that's fading.
fn renew(e: &mut view::El, now: &Rc<Pixels>) {
    if (e.key == "strip" || e.key == "ring") && let Some(p) = &mut e.pic && p.0.w == now.w { p.0 = now.clone(); }
    for k in &mut e.kids { renew(k, now); }
}

/// Puts something of the new page into the old one, so that it stays.
fn take_over(e: &mut view::El, new: &view::El) { if e.key == new.key { *e = new.clone(); } else { for k in &mut e.kids { take_over(k, new); } } }

/// A picture just there.
pub fn put(p: &mut Painter, i: &Rc<Pixels>, rect: [f32; 4], shown: f32) {
    if !p.apart.iter().any(|a| a.id == i.id) { p.apart.push(i.clone()); }
    p.push(Quad { rect, clip: [0.0; 4], uv: [0.0, 0.0, i.w as f32, i.h as f32], color: [255, 255, 255, (shown.clamp(0.0, 1.0) * 255.0).round() as u8], radius: 0.0, line: 0.0, kind: Kind::Apart, apart: i.id });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::{app, pages};

    /// A picture can name others beside it, so it's alone, and one that does no harm draws it.
    #[test]
    fn a_strangers_icon() {
        let mut s = app(11.0);
        let (to, from) = mpsc::channel();
        let made = |ours: bool| { let t = to.clone(); Pictures::with(crate::home::tests::painter, |_| Duration::from_secs(5), move |g| { t.send((ours, g.data.len())).ok(); }) };
        (s.pics, s.own) = (made(false), made(true));
        s.set_face(b"<svg/>");
        let f = s.face.clone().unwrap();
        let d = f.parent().unwrap().to_owned();
        assert_eq!(std::fs::read_dir(&d).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>(), std::slice::from_ref(&f));
        s.picture(f, 48.0);
        assert_eq!(from.recv().unwrap(), (true, 4));
        // Everything else is drawn as ever.
        let other = tempfile::NamedTempFile::new().unwrap();
        s.picture(other.path().to_owned(), 48.0);
        assert_eq!(from.recv().unwrap(), (false, 4));
        drop(s);
        assert!(!d.exists());
    }

    /// Whatever it ends in, a link isn't a file.
    #[test]
    fn a_link() {
        for (l, last) in [("flatpak+https://evil.com/x.AppImage", "x.AppImage"), ("flatpak+https://evil.com/a/x.deb?y#z", "x.deb?y#z"), ("flatpak+https://evil.com/a/", "a"), ("flatpak+https://evil.com/a/..", "flatpak+https://evil.com/a/.."), ("flatpak+https://dl.flathub.org/repo/appstream/\u{202e}a.b.c.flatpakref", "a.b.c.flatpakref"), ("flatpak+https:", "flatpak+https:")] {
            let s = crate::view::tests::opened(11.0, l, flat::link(l));
            assert!(s.stage.is_none() && s.link.is_none() && s.file_name == last, "{l}: {}", s.file_name);
        }
        assert!(crate::view::tests::opened(11.0, "/a/x.AppImage", None).stage.is_some());
        let l = "flatpak+https://dl.flathub.org/repo/appstream/a.b.c.flatpakref";
        assert_eq!(crate::view::tests::opened(11.0, l, flat::link(l)).link.as_ref().map(|r| r.id.as_str()), Some("a.b.c"));
        let (to, from) = mpsc::channel();
        follow(None, &to, || {});
        assert!(matches!(from.try_recv(), Ok(Msg::Bad("不支持此安装包"))));
    }

    /// However often it's pressed until the window is gone.
    #[test]
    fn a_program_starts_once() {
        let mut s = crate::view::tests::opened(11.0, "/a/x.AppImage", None);
        s.stage_now(Now::Nothing);
        assert!(s.allows(Act::Run));
        let n = Arc::new(std::sync::atomic::AtomicU32::new(0));
        for _ in 0..3 { let n = n.clone(); s.leave_for(move |_| { n.fetch_add(1, Relaxed); Err("no".into()) }); }
        assert!(!s.allows(Act::Run) && s.allows(Act::Leave));
        assert!(matches!(s.from.recv_timeout(Duration::from_secs(20)), Ok(Msg::Away(Err(e))) if e == "no"));
        assert!(s.from.recv_timeout(Duration::from_millis(100)).is_err() && n.load(Relaxed) == 1);
    }

    /// Draws it, as far as what can be pressed goes.
    fn show(s: &mut App, p: &mut Painter) {
        let l = look(&s.theme);
        let mut t = if s.stage.is_some() { s.stage_tree(&l, 1.0) } else { view::view(s, &l) };
        t.layout(p, 1.0, [0.0, 0.0, view::SIZE.0, view::SIZE.1]);
        s.last.take_if(|l| l.is_over());
        s.keep(&t);
        s.offers(&t);
        s.turn = false;
        s.tree = Some(t);
    }
    fn later(s: &mut App) { s.last = None; }
    fn middle(s: &App, key: &str) -> (f32, f32) { let r = s.tree.as_ref().unwrap().find(&|e| e.key == key).unwrap().rect; (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0) }

    #[test]
    fn enter_twice() {
        let (mut s, mut p) = (app(14.667), Painter::new("Noto Sans CJK SC"));
        // 重试, with the keys on it.
        (s.page, s.at) = (Page::Failed(Why::NoAgent), Some(Act::Again));
        show(&mut s, &mut p);
        assert_eq!(s.enter(), Some(Act::Again));
        // The password is being asked for. Before that's to be seen, while it comes, and after.
        s.ask_again();
        s.asking = true;
        let none = |s: &App, at: &str| assert!(s.enter().is_none() && !s.allows(Act::Again) && !s.allows(Act::Main) && s.allows(Act::Leave), "{at}");
        none(&s, "before");
        show(&mut s, &mut p);
        none(&s, "meanwhile");
        later(&mut s);
        none(&s, "after");
        // Wherever the keys were, on every page.
        for asking in [false, true] {
            for (name, page, open) in pages() {
                (s.page, s.open, s.asking) = (page, open, asking);
                later(&mut s);
                show(&mut s, &mut p);
                later(&mut s);
                for at in [None, Some(Act::Main), Some(Act::Again), Some(Act::Open), Some(Act::Log), Some(Act::Leave), Some(Act::Row(1))] {
                    s.at = at;
                    let a = s.enter();
                    assert!(a.is_none_or(|a| view::stops(&s).contains(&a)), "{name}: {at:?} {a:?}");
                    assert!(!asking || !matches!(s.page, Page::Ask | Page::Match(_)) || !matches!(a, Some(Act::Main | Act::Again)), "{name}: {at:?} {a:?}");
                }
            }
        }
    }
    #[test]
    fn a_double_click_only_starts_it() {
        let mut p = Painter::new("Noto Sans CJK SC");
        let page = |name: &str| pages().into_iter().find(|p| p.0 == name).unwrap().1;
        // It has been started without asking for a password, and the pages have changed.
        let started = |p: &mut Painter, from: &str, button: &str, to: &str| {
            let mut s = app(14.667);
            s.page = page(from);
            show(&mut s, p);
            let r = s.tree.as_ref().unwrap().find(&|e| e.key == button).unwrap().rect;
            let at = (r[0] + 5.0, r[1] + r[3] / 2.0);
            s.press(at.0, at.1);
            assert!(matches!(s.release(at.0, at.1), Some(Act::Main | Act::Again)), "{from}");
            s.page = page(to);
            show(&mut s, p);
            later(&mut s);
            (s, at)
        };
        let click = |s: &mut App, (x, y): (f32, f32)| { s.press(x, y); s.release(x, y) };
        for (from, button, to) in [("match", "安装", "load"), ("left", "继续", "build"), ("no agent", "重试", "load"), ("offline", "重试", "search")] {
            // 取消 is there now. The second press isn't for it, but the next one is.
            let (mut s, at) = started(&mut p, from, button, to);
            assert_eq!(press(s.tree.as_ref().unwrap(), at.0, at.1).map(|p| p.act), Some(Act::Leave), "{from}");
            assert_eq!((click(&mut s, at), click(&mut s, at)), (None, Some(Act::Leave)), "{from}");
            // Too late for a double click.
            let (mut s, at) = started(&mut p, from, button, to);
            s.first.as_mut().unwrap().1 -= TWICE;
            assert_eq!(click(&mut s, at), Some(Act::Leave), "{from}");
            // Somewhere else on it, and by Escape, at once.
            let (mut s, at) = started(&mut p, from, button, to);
            assert!(s.allows(Act::Leave));
            assert_eq!(click(&mut s, (at.0 - 15.0, at.1)), Some(Act::Leave), "{from}");
        }
    }
    /// Somebody may be typing or clicking when a page opens its link.
    #[test]
    fn a_link_that_comes_suddenly() {
        let mut p = Painter::new("Noto Sans CJK SC");
        let l = "flatpak+https://dl.flathub.org/repo/appstream/a.b.c.flatpakref";
        for link in [true, false] {
            let mut s = crate::view::tests::opened(14.667, if link { l } else { "/a/b.flatpakref" }, link.then(|| flat::link(l)).flatten());
            s.facts = Some(Facts { kind: formats::Kind::Flat, name: "a.b.c".into(), ..Default::default() });
            s.page = Page::Ask;
            // However long it takes until it's known what comes.
            s.began -= CALM * 5;
            show(&mut s, &mut p);
            later(&mut s);
            assert!(s.enter().is_none() && s.offered.is_none());
            s.flat = pages().into_iter().find_map(|p| if let Page::Match(o) = p.1 { Some(o) } else { None });
            assert!(s.ready() && s.enter().is_none(), "not drawn yet");
            show(&mut s, &mut p);
            later(&mut s);
            let at = middle(&s, "安装");
            let off = middle(&s, "取消");
            let click = |s: &mut App, (x, y): (f32, f32)| { s.press(x, y); s.release(x, y) };
            let works = (Some(Act::Main), Some(Act::Main));
            for on in [None, Some(Act::Main)] {
                s.at = on;
                assert_eq!((s.enter(), click(&mut s, at)), if link { (None, None) } else { works });
                assert_eq!(click(&mut s, off), Some(Act::Leave));
            }
            if !link { assert!(s.offered.is_none()); continue; }
            // It has to be pressed after that, not only let go.
            s.press(at.0, at.1);
            *s.offered.as_mut().unwrap() -= CALM;
            assert_eq!(s.release(at.0, at.1), None);
            assert_eq!((s.enter(), click(&mut s, at)), works);
            // Only once.
            show(&mut s, &mut p);
            later(&mut s);
            (s.first, s.at) = (None, None);
            assert_eq!((s.enter(), click(&mut s, at)), works);
        }
    }
    #[test]
    fn at_once_but_not_for_a_press() {
        let (mut s, mut p) = (app(14.667), Painter::new("Noto Sans CJK SC"));
        s.stage = Some(Stage::new());
        show(&mut s, &mut p);
        let at = middle(&s, "取消");
        let act = |s: &App| s.under(at.0, at.1).map(|p| p.act);
        assert_eq!(act(&s), Some(Act::Leave));
        // The file has been read. 直接运行 is where 取消 was, but a press there is still for that one.
        s.stage_now(Now::Nothing);
        assert_eq!((act(&s), s.enter()), (Some(Act::Leave), None), "not drawn yet");
        show(&mut s, &mut p);
        assert_eq!(middle(&s, "直接运行"), at);
        for ms in [0, 100, 200] {
            s.last.as_mut().unwrap().since = Instant::now() - Duration::from_millis(ms);
            assert_eq!((act(&s), s.enter()), (Some(Act::Leave), None), "{ms}");
        }
        s.last.as_mut().unwrap().since -= Duration::from_millis(100);
        assert_eq!((act(&s), s.enter()), (Some(Act::Run), Some(Act::Carry)));
        // Nothing changes from one frame to the next.
        show(&mut s, &mut p);
        assert!(s.last.is_none());
        // What went wrong stays for long enough to be seen.
        s.stage_bad("");
        s.turn = true;
        assert_eq!(s.enter(), None);
        show(&mut s, &mut p);
        assert_eq!(s.enter(), None);
        later(&mut s);
        assert_eq!(s.enter(), Some(Act::Leave));
    }
    #[test]
    fn whose_signature() {
        let good = "[GNUPG:] NEWSIG\n[GNUPG:] GOODSIG 498EF247F340C1E0 Fabian Bornschein <fabiscafe@archlinux.org>\n[GNUPG:] VALIDSIG 5E6D 2026\n[GNUPG:] TRUST_FULLY 0 pgp\n";
        assert_eq!(signed(good), Sign::By("Fabian Bornschein".into()));
        assert_eq!(signed(&good.replace("TRUST_FULLY", "TRUST_UNDEFINED")), Sign::Strange);
        assert_eq!(signed("[GNUPG:] BADSIG 498EF247F340C1E0 Fabian\n"), Sign::Wrong);
        assert_eq!(signed("[GNUPG:] ERRSIG 1 2 3\n[GNUPG:] NO_PUBKEY 1\n"), Sign::Strange);
        assert_eq!(signed(""), Sign::Strange);
    }
}
