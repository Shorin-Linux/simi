//! The window for an AppImage: its icon, and a folder to drag it into.

use std::fs::File;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use qingqi::{lang::tr, trf};
use qingqi::apps::{Focus, Started};
use qingqi::el::{Cut, col, el};
use qingqi::paint::{Painter, Pixels, Quad};
use qingqi::window::Window;

use crate::app::{Act, App, Moves, Msg, What, put, same};
use crate::brush::{arrow, ease, halo};
use crate::find::{self, Answer};
use crate::home::{self, Kept, New, No};
use crate::image::{Fuse, Image};
use crate::install::{Doing, Job, News, Why};
use crate::pacman::Trouble;
use crate::look::Look;
use crate::view::{self, El, Face, LARGE, Pen, Plain, SIZE, SMALL, ahead, at_work, behind, failed, installed, installing, why, words};
use crate::{entry, formats, starts, turn};

/// What's installed of the same program.
#[derive(Clone, Debug)]
pub enum Now { Nothing, /** The very same. */ This(Kept), /** Another version, if it says which. */ Other(String) }
/// What was asked for, and goes on once nothing stands in its way.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Aim { Put, Run, Open, Remove }
#[derive(Clone, PartialEq, Debug)]
enum Scene {
    Reading, /** It can be dragged. */ Ask, /** It's installed: since just now, or since before. */ Here(bool), Gone,
    /** What's missing. */ Fuse, /** That's being installed. */ Getting(Option<Doing>, f32, bool), /** An installation before was cut off. */ Left,
    /** It's running. */ Quit, /** It takes longer than usual, mostly since it's copied. */ Busy,
    /** It can't be used at all. */ Bad(&'static str), /** Why, and whether it may work another time. */ Failed(String, String, bool),
}

pub struct Stage {
    pub image: Image, pub name: String, now: Now, /** The package it can't start without. */ tool: &'static str, scene: Scene, aim: Aim, /** The scene's first frame. */ since: Option<Instant>, /** Whether it fades in. */ soft: bool, /** What the last frame drew. */ last: Drawn, /** The last one of the scene before. */ old: Drawn,
    /** Where the pointer took hold of the icon, and where it is now. */ grab: Option<[(f32, f32); 2]>, /** It goes back from there. */ back: Option<(Instant, (f32, f32))>, /** It goes into the folder from there. */ drop: Option<(Instant, (f32, f32))>,
    /** Whether the icon is over the folder, since when, and how large the folder was then. */ hot: (bool, Instant, f32),
    job: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>, Instant)>, part: f32, /** Not even what's missing is to be installed: it goes back to the start once that has stopped. */ away: bool, /** What came of it while the icon was still on its way. */ came: Option<Result<Kept, No>>,
}

/// A frame, and what it takes to show it again.
#[derive(Default)]
struct Drawn { quads: Vec<Quad>, pictures: Vec<Rc<Pixels>>, place: (u32, f32, [f32; 2]) }

/// Where everything is on the first page.
const ICON: [f32; 4] = [68.0, 68.0, 120.0, 120.0];
const FOLDER: [f32; 4] = [308.0, 64.0, 128.0, 128.0];
const AREA: [f32; 4] = [290.0, 52.0, 164.0, 200.0];
const WARM: f32 = 140.0;
/// The arrows go round this often, then they rest as they are in the third.
const ROUND: f32 = 1.5;
const REST: f32 = ROUND * 2.0 + 0.5;
const FLY: f32 = 0.3;
const BACK: f32 = 0.25;
const GROW: f32 = 0.2;
/// What stands for the icon among what can be pressed.
pub const CARRY: &str = "carry";
/// How long it may take before the window says that it's still at it.
const SLOW: f32 = 0.7;

/// Whether this window is for such a file: by its first bytes, or by its name if it's nothing at all.
pub fn is_for(name: &str, f: Option<&File>) -> bool {
    let mut b = [0u8; 4];
    crate::image::bare(name) != name || f.is_some_and(|f| f.read_exact_at(&mut b, 0).is_ok() && crate::image::is_program(&b))
}

/// What has to be installed for it to start, by its package.
pub fn lacks(f: Fuse) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let helper = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("fusermount") && e.metadata().is_ok_and(|m| m.uid() == 0 && m.mode() & 0o4000 != 0));
    match f {
        Fuse::Two if !["/usr/lib", "/usr/lib64", "/usr/lib32", "/usr/local/lib"].iter().any(|d| Path::new(d).join("libfuse.so.2").exists()) => Some("fuse2"),
        Fuse::Three if !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(helper) => Some("fuse3"),
        _ => None,
    }
}

/// The user may start it from now on.
pub fn allow(f: &File) { if let Ok(m) = f.metadata() && m.permissions().mode() & 0o100 == 0 { f.set_permissions(std::fs::Permissions::from_mode(m.permissions().mode() & 0o777 | 0o700)).ok(); } }
/// Starts it as its menu entry says. Why it can't be started, if it can't.
pub fn run(file: &Path, i: &Image, name: &str, focus: &Focus) -> Result<Started, String> {
    let start = entry::start(&entry::get(&i.entry, "Exec").unwrap_or_default());
    if !qingqi::is_executable(file) { return Err(if file.exists() { tr("Files in this location can't be run", "此位置的文件不能运行") } else { tr("File not found", "文件不存在") }.into()); }
    let mut p = if is_in_terminal(i) { qingqi::apps::in_terminal(&start.words(file, name)).ok_or(tr("No terminal found", "没有找到终端程序"))? } else { start.command(file, name) };
    focus.spawn(p.current_dir(qingqi::home()), "").map_err(|_| tr("The system couldn't start this file", "系统无法启动此文件").into())
}
fn is_in_terminal(i: &Image) -> bool { entry::get(&i.entry, "Terminal").as_deref() == Some("true") }
/// Why it couldn't be put into its place, or taken away.
pub fn reason(n: No) -> String {
    let folder = || home::place().file_name().unwrap_or_default().to_string_lossy().into_owned();
    match n { No::Space => words(&Trouble::Space), No::Changed => tr("The file has changed, open it again", "文件已有变化，请重新打开").into(), No::Place => trf!("“{}” isn't a folder", "“{}”不是文件夹", folder()), No::Still => trf!("Files in “{}” can't be run", "“{}”中的文件不能运行", folder()), No::Trash => tr("Couldn't move it to Trash", "无法移到回收站").into(), No::Running => tr("Please quit the running program first", "请先退出正在运行的程序").into(), No::Write | No::Stopped => words(&Trouble::Write) }
}

/// Whether two files are the same, by their sizes and both ends. What a folder in a file has inside is listed at its end.
fn alike(a: &File, b: &File) -> bool {
    const N: u64 = 1 << 18;
    let len = |f: &File| f.metadata().map_or(0, |m| m.len());
    let n = len(a);
    let same = |at: u64| { let (mut x, mut y) = (vec![0u8; N.min(n - at) as usize], vec![0u8; N.min(n - at) as usize]); a.read_exact_at(&mut x, at).is_ok() && b.read_exact_at(&mut y, at).is_ok() && x == y };
    n == len(b) && same(0) && same(n.saturating_sub(N))
}
/// What there is of the program already.
fn now(i: &Image, f: &File, path: &Path) -> Now {
    home::tidy();
    // One without its menu entry has to be installed again, right where it is.
    if let Some(k) = home::of(i, path) { return if k.is_whole() { Now::This(k) } else { Now::Nothing }; }
    let Some(mut k) = home::find(i, path).filter(Kept::is_whole) else { return Now::Nothing };
    if File::open(k.file()).is_ok_and(|own| alike(f, &own)) { return Now::This(k); }
    if !k.know() { return Now::Nothing; }
    // Only what looks like one says anything. Some are always called the same.
    let v = k.version().to_owned();
    if v.contains('.') && v == i.version { Now::This(k) } else { Now::Other(v) }
}

impl Stage {
    pub fn new() -> Self { Stage { image: Image::default(), name: String::new(), now: Now::Nothing, tool: "", scene: Scene::Reading, aim: Aim::Put, since: None, soft: false, last: Drawn::default(), old: Drawn::default(), grab: None, back: None, drop: None, hot: (false, Instant::now(), 0.0), job: None, part: 0.0, away: false, came: None } }
    pub fn is_reading(&self) -> bool { self.scene == Scene::Reading }
    /// The first thing that's asked, right after the file has been read.
    pub fn is_fresh(&self) -> bool { !self.soft && matches!(self.scene, Scene::Ask | Scene::Here(false)) }
    /// It's just being installed or removed.
    pub fn is_busy(&self) -> bool { self.job.is_some() }
    fn go(&mut self, s: Scene) { let new = std::mem::discriminant(&s) != std::mem::discriminant(&self.scene); self.scene = s; if new { self.old = std::mem::take(&mut self.last); (self.since, self.soft, self.grab, self.back, self.drop, self.hot) = (None, true, None, None, None, (false, Instant::now(), 0.0)); } }
    fn heat(&mut self, on: bool) { if self.hot.0 != on { self.hot = (on, Instant::now(), self.warmth()); } }
    /// How long until the window says that it's installing, if it's doing that and doesn't say so yet.
    fn busy_in(&self) -> Option<f32> { self.job.as_ref().filter(|_| self.aim == Aim::Put && self.scene != Scene::Busy).map(|j| (SLOW - j.2.elapsed().as_secs_f32()).max(0.0)) }
    /// How far the folder has grown.
    fn warmth(&self) -> f32 { let (on, at, from) = self.hot; from + (f32::from(u8::from(on)) - from) * ease([0.3, 1.6, 0.5, 1.0], at.elapsed().as_secs_f32() / GROW) }
    /// What takes a while.
    pub fn moves(&self) -> Option<Moves> { match &self.scene { Scene::Getting(_, p, _) => Some(Moves::Ring(What::Tool, *p)), Scene::Busy => Some(Moves::Ring(What::Image, self.part)), _ => None } }
    /// Its icon's name, if that says anything.
    pub fn mark(&self) -> Option<String> { entry::get(&self.image.entry, "Icon").filter(|i| !i.is_empty() && !i.contains('/')) }
}
impl Drop for Stage { fn drop(&mut self) { if let Some((s, h, _)) = self.job.take() { s.store(true, Relaxed); h.join().ok(); } } }

impl App {
    fn on(&mut self) -> &mut Stage { self.stage.as_mut().expect("only called with one") }
    fn show(&mut self, s: Scene) { self.on().go(s); self.at = None; }
    /// Something that pacman has nothing to say about.
    fn fail(&mut self, title: String, why: String, again: bool) { self.lines.clear(); self.show(Scene::Failed(title, why, again)); }
    pub fn stage_bad(&mut self, why: &'static str) { self.whole = true; self.show(Scene::Bad(why)); }
    /// Its helper gave up. If that was only over the icon, it does without one.
    pub fn stage_broken(&mut self) { if self.on().name.is_empty() { self.stage_bad(tr("The file is damaged", "文件已损坏")); } else { self.whole = true; } }
    /// What it is. Whether it's installed is still to be found out.
    pub fn stage_image(&mut self, i: Image) {
        if i.foreign { return self.stage_bad(tr("Doesn't work on this computer", "不适用于这台电脑")); }
        let path = self.path.clone();
        let s = self.on();
        s.name = formats::entry(&i.entry, &formats::lang()).map_or_else(|| home::name(&i, &path), |e| e.name);
        s.image = i.clone();
        if let Some(f) = self.file.as_ref().and_then(|f| f.0.try_clone().ok()) { self.spawn(move || Msg::Now(now(&i, &f, &path))); }
    }
    pub fn stage_now(&mut self, n: Now) { let here = matches!(n, Now::This(_)); self.on().now = n; if self.on().is_reading() { self.show(if here { Scene::Here(false) } else { Scene::Ask }); self.on().soft = false; } }

    /// The coloured button, if there is one, or what Enter does.
    pub fn stage_main(&self) -> Act {
        match self.stage.as_ref().map(|s| &s.scene) { Some(Scene::Ask) => Act::Carry, Some(Scene::Here(_)) => Act::Open, Some(Scene::Fuse | Scene::Left | Scene::Quit | Scene::Failed(.., true)) => Act::Again,
            // It's at work, and Enter isn't for stopping that.
            Some(Scene::Reading | Scene::Getting(..) | Scene::Busy) => Act::Main, _ => Act::Leave }
    }
    pub fn stage_act(&mut self, a: Act, w: &mut Window) {
        let asking = self.asking;
        let s = self.on();
        match (a, &s.scene) {
            (Act::Carry, Scene::Ask) => if s.drop.is_none() { s.heat(true); s.drop = Some((Instant::now(), (0.0, 0.0))); s.back = None; self.aim(Aim::Put); },
            (Act::Run, Scene::Ask) => if s.drop.is_none() { self.aim(Aim::Run); },
            (Act::Open, Scene::Here(_)) => self.aim(Aim::Open),
            (Act::Remove, Scene::Here(_)) => self.aim(Aim::Remove),
            (Act::Again, Scene::Fuse | Scene::Left) => if !asking { self.left = matches!(s.scene, Scene::Left); self.fetch(); },
            (Act::Again, Scene::Quit | Scene::Failed(.., true)) => { let a = s.aim; self.aim(a); if self.on().scene == Scene::Fuse { self.fetch(); } }
            (Act::Log, _) => self.show_log(),
            (Act::Leave, Scene::Getting(_, _, true)) => self.stop(),
            (Act::Leave, Scene::Getting(..)) => {}
            // One step back, to where it can still be done in another way.
            (Act::Leave, Scene::Fuse | Scene::Left | Scene::Quit | Scene::Failed(.., true)) => {
                if let Some((s, ..)) = &s.job { s.store(true, Relaxed); }
                if self.has_job() { self.on().away = true; self.stop(); } else { self.asking = false; self.go_back(); }
            }
            (Act::Leave, Scene::Busy) => if let Some((s, ..)) = &s.job { s.store(true, Relaxed); },
            (Act::Leave, _) => { if let Some((s, ..)) = &s.job { s.store(true, Relaxed); } self.stop(); w.close(); }
            _ => {}
        }
    }
    fn go_back(&mut self) { let here = matches!(self.on().now, Now::This(_)); self.show(if here { Scene::Here(false) } else { Scene::Ask }); }
    /// Has what's missing installed. That may have happened elsewhere by now.
    fn fetch(&mut self) {
        let s = self.on();
        let (a, missing) = (s.aim, lacks(s.image.fuse));
        let Some(n) = missing else { return self.aim(a) };
        s.tool = n;
        (self.asking, self.on().away) = (true, false);
        self.spawn(move || Msg::Tool(find::tool(n)));
    }
    /// Goes for it, if nothing's missing.
    fn aim(&mut self, a: Aim) {
        let s = self.on();
        s.aim = a;
        if a != Aim::Remove && let Some(n) = lacks(s.image.fuse) { s.tool = n; if s.drop.is_none() { self.show(Scene::Fuse); } return; }
        match a {
            Aim::Put => self.put(),
            Aim::Remove => {
                let Now::This(k) = s.now.clone() else { return };
                let stop = Arc::new(AtomicBool::new(false));
                self.start(stop.clone(), move |_| Msg::Put(home::remove(&k, &stop).map(|()| k)));
            }
            Aim::Open => {
                let Now::This(k) = s.now.clone() else { return };
                if is_in_terminal(&s.image) { self.run(k.file()); } else { self.leave_for(move |f| starts::program(&k.menu(), f)); }
            }
            Aim::Run => {
                let (Some((f, _)), path) = (&self.file, self.path.clone()) else { return };
                allow(f);
                self.run(path);
            }
        }
    }
    fn run(&mut self, file: PathBuf) {
        let s = self.on();
        let (image, name) = (s.image.clone(), s.name.clone());
        self.leave_for(move |f| run(&file, &image, &name, f));
    }
    /// It couldn't be started.
    pub fn stage_stays(&mut self, why: String) { let name = self.on().name.clone(); let n = behind(&name); self.fail(trf!("Couldn't run {name}", "无法运行{n}"), why, true); }
    /// Does something of our own on a thread, which the window's end waits for.
    fn start(&mut self, stop: Arc<AtomicBool>, f: impl FnOnce(&dyn Fn(f32)) -> Msg + Send + 'static) {
        if self.on().job.is_some() { return; }
        let (t, w) = (self.to.clone(), self.waker.clone());
        let h = std::thread::spawn(move || { let m = f(&|p| { t.send(Msg::Part(p)).ok(); w.wake(); }); t.send(m).ok(); w.wake(); });
        let s = self.on();
        (s.job, s.part) = (Some((stop, h, Instant::now())), 0.0);
    }
    fn put(&mut self) {
        // For the pages after it.
        for size in [SMALL, LARGE] { self.stage_icon(size * view::grown(self)); }
        let Some((file, stamp)) = self.file.as_ref().and_then(|(f, s)| Some((f.try_clone().ok()?, *s))) else { return self.stage_put(Err(No::Write)) };
        let (path, image, icon, stop) = (self.path.clone(), self.on().image.clone(), self.face.clone().filter(|f| self.is_good(f)), Arc::new(AtomicBool::new(false)));
        self.start(stop.clone(), move |tell| Msg::Put(home::put(&New { file: &file, path: &path, stamp, image: &image, icon: icon.as_deref() }, &stop, tell)));
    }
    pub fn stage_part(&mut self, p: f32) { self.on().part = p; }
    /// What came of installing it or of taking it away.
    pub fn stage_put(&mut self, r: Result<Kept, No>) {
        let s = self.on();
        if let Some((_, h, _)) = s.job.take() { h.join().ok(); }
        // First it has to arrive.
        if s.drop.is_some_and(|d| d.0.elapsed().as_secs_f32() < FLY) { s.came = Some(r); return; }
        let (aim, name) = (s.aim, s.name.clone());
        match r {
            Ok(_) if aim == Aim::Remove => self.show(Scene::Gone),
            Ok(k) => { s.now = Now::This(k); self.icons = qingqi::icons::Icons::new(&self.theme.icon_theme); self.show(Scene::Here(true)); }
            Err(No::Running) => self.show(Scene::Quit),
            Err(No::Stopped) => self.show(Scene::Ask),
            Err(n) => {
                let again = n != No::Changed;
                let title = if aim == Aim::Remove { let n = ahead(&name); trf!("Couldn't uninstall {name}", "{n}卸载失败") } else { failed(&name) };
                self.fail(title, reason(n), again);
            }
        }
    }
    /// The package that was missing, as the repositories have it.
    pub fn stage_tool(&mut self, a: Answer) {
        // Asked for twice, it's answered twice.
        if !self.asking || self.has_job() || !matches!(self.on().scene, Scene::Fuse | Scene::Left) { return; }
        let n = self.on().tool;
        let bad = |s: &mut Self, why: String| { s.asking = false; s.fail(failed(n), why, true); };
        match a {
            Answer::Offer(o) => if let Some(t) = &o.but { let t = words(t); bad(self, t); } else { let left = std::mem::take(&mut self.left); self.begin_job(Job::Offer(o), left, n.into()); },
            Answer::Offline => bad(self, words(&Trouble::Offline)),
            Answer::Server => bad(self, words(&Trouble::Server)),
            _ => bad(self, words(&Trouble::Old)),
        }
    }
    pub fn stage_news(&mut self, n: News) {
        match n {
            News::Begun => { self.asking = false; self.begun(); self.show(Scene::Getting(None, 0.0, true)); }
            News::Now(d, p, safe) => {
                let new = if let Scene::Getting(doing, part, s) = &mut self.on().scene { let new = !doing.as_ref().is_some_and(|o| same(o, &d)); (*doing, *part, *s) = (Some(d), part.max(p), safe); new } else { false };
                if new { self.since = Instant::now(); }
            }
            News::Done(..) => { self.asking = false; let a = self.on().aim; if let Scene::Getting(.., safe) = &mut self.on().scene { *safe = false; } self.aim(a); }
            News::Back => { self.asking = false; if std::mem::take(&mut self.on().away) { self.go_back(); } else { self.show(Scene::Fuse); } }
            News::Failed(y) => { self.asking = false; self.hear(); self.show(if y == Why::Pacman(Trouble::Left) { Scene::Left } else { Scene::Failed(failed(self.stage.as_ref().map_or("", |s| s.tool)), why(&y), true) }); }
        }
    }

    /// Whether the icon is under that point and can be taken.
    pub fn stage_holds(&self, (x, y): (f32, f32)) -> bool { let (k, [ox, oy]) = (view::grown(self), self.origin); self.stage.as_ref().is_some_and(|s| s.scene == Scene::Ask && s.drop.is_none()) && inside([ox + ICON[0] * k, oy + ICON[1] * k, ICON[2] * k, ICON[3] * k], (x, y)) }
    pub fn stage_down(&mut self, at: (f32, f32)) -> bool { if !self.stage_holds(at) { return false; } let s = self.on(); (s.grab, s.back) = (Some([at; 2]), None); true }
    pub fn stage_move(&mut self, at: (f32, f32)) -> bool {
        let k = view::grown(self);
        let s = self.on();
        let Some(g) = &mut s.grab else { return false };
        g[1] = at;
        let (x, y) = ((at.0 - g[0].0) / k, (at.1 - g[0].1) / k);
        s.heat(inside(AREA, (ICON[0] + ICON[2] / 2.0 + x, ICON[1] + ICON[3] / 2.0 + y)));
        true
    }
    /// Let go of, over the folder or not. With `on` false it goes back in any case.
    pub fn stage_up(&mut self, on: bool) -> bool {
        let k = view::grown(self);
        let s = self.on();
        let Some([a, b]) = s.grab.take() else { return false };
        let off = ((b.0 - a.0) / k, (b.1 - a.1) / k);
        if s.hot.0 && on { s.drop = Some((Instant::now(), off)); self.aim(Aim::Put); } else { s.heat(false); if off != (0.0, 0.0) { s.back = Some((Instant::now(), off)); } }
        true
    }
    pub fn stage_is_held(&self) -> bool { self.stage.as_ref().is_some_and(|s| s.grab.is_some()) }

    /// What can be reached with the keys.
    pub fn stage_stops(&self) -> Vec<Act> { (self.stage.as_ref().is_some_and(|s| s.scene == Scene::Ask)).then_some(Act::Carry).into_iter().chain(self.stage_buttons().into_iter().filter(|b| b.3).map(|b| b.2)).collect() }
    pub fn stage_buttons(&self) -> Vec<(&'static str, bool, Act, bool)> {
        let Some(s) = &self.stage else { return vec![] };
        let (leave, close, again) = ((tr("Cancel", "取消"), false, Act::Leave, true), (tr("Close", "关闭"), false, Act::Leave, true), |t| (t, true, Act::Again, !self.asking));
        match &s.scene {
            Scene::Reading | Scene::Busy | Scene::Getting(_, _, true) => vec![leave],
            Scene::Getting(..) => vec![],
            Scene::Ask => vec![(tr("Run", "直接运行"), false, Act::Run, true)],
            Scene::Here(new) => (!new).then_some((tr("Uninstall", "卸载"), false, Act::Remove, s.job.is_none())).into_iter().chain([close, (tr("Open", "打开"), true, Act::Open, true)]).collect(),
            Scene::Gone | Scene::Bad(_) | Scene::Failed(.., false) => vec![close],
            Scene::Fuse => vec![leave, again(tr("Install", "安装"))], Scene::Left => vec![leave, again(tr("Continue", "继续"))],
            Scene::Failed(.., true) if !self.lines.is_empty() => vec![(tr("View log", "查看日志"), false, Act::Log, true), leave, again(tr("Retry", "重试"))],
            Scene::Quit | Scene::Failed(.., true) => vec![leave, again(tr("Retry", "重试"))],
        }
    }

    /// The icon `size` points wide. The theme's looks like everything else does, so that comes first.
    pub fn stage_icon(&self, size: f32) -> Option<Rc<Pixels>> {
        let px = (size * self.scale.get()).round() as u32;
        let own = self.stage.as_ref()?.mark().and_then(|m| self.icons.find(&[&m], size, px)).filter(|f| !f.components().any(|c| c.as_os_str() == "hicolor"));
        if let Some(f) = [own, self.face.clone()].into_iter().flatten().find(|f| self.is_good(f)) { return self.picture(f, size); }
        if self.whole { self.icon(&["application-x-executable", "package-x-generic"], size) } else { None }
    }
    fn folder(&self, size: f32) -> Option<Rc<Pixels>> {
        let own = [PathBuf::from("/usr/share/simi/apps.png")].into_iter().chain(std::env::var_os("SIMI_FOLDER").filter(|_| cfg!(debug_assertions)).map(PathBuf::from)).find(|p| p.exists());
        match own { Some(f) => self.picture(f, size), None => self.icon(&["folder-applications", "folder"], size) }
    }

    /// Has the pictures for the first page fetched. The larger folder has time until the first drag. The icon comes after the folder, as nobody knows how long that takes to draw.
    pub fn stage_ask(&self) {
        let k = view::grown(self);
        let (ask, reading) = self.stage.as_ref().map_or((false, false), |s| (s.scene == Scene::Ask, s.is_reading()));
        if ask || reading { self.folder(128.0 * k); }
        self.stage_icon(if ask { ICON[2] } else { LARGE } * k);
    }
    pub fn stage_has_icon(&self) -> bool { self.whole || self.face.is_some() }

    /// Everything in it. The tree is what can be pressed, and the texts.
    pub fn stage_draw(&mut self, p: &mut Painter, w: &mut Window, l: &Look, scale: f32) -> El {
        let (k, origin) = (view::grown(self), self.origin);
        let s = self.stage.as_ref().expect("only called with one");
        let q = scale * k;
        let at = |r: [f32; 4]| [(origin[0] * scale + r[0] * q).round(), (origin[1] * scale + r[1] * q).round(), r[2] * q, r[3] * q];
        let from = p.quads.len();
        let mut moves = false;
        let shown = Instant::now();
        let since = s.since.map_or(0.0, |t| shown.duration_since(t).as_secs_f32());

        let mut icon = None;
        if s.scene == Scene::Ask {
            // The arrows, one after the other.
            let (shape, _) = self.made(1, (q * 64.0) as u32, |id| (arrow(id, q), 0));
            let t = since.min(REST);
            moves |= since < REST;
            for i in 0..3 {
                let t = t - 0.2 * i as f32;
                let part = if t < 0.0 { 0.0 } else { (t % ROUND) / ROUND };
                const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];
                let lit = if part < 0.3 { ease(EASE, part / 0.3) } else if part < 0.7 { 1.0 - ease(EASE, (part - 0.3) / 0.4) } else { 0.0 };
                let mut tint = l.arrow;
                tint[3] = ((0.28 + 0.72 * lit) * f32::from(l.arrow[3])).round() as u8;
                let r = at([221.0 + 22.0 * i as f32, 113.0, 15.0, 30.0]);
                p.picture(&shape, [r[0], r[1], shape.w as f32, shape.h as f32], tint);
            }
            // The folder, larger and lit while the icon is over it.
            let warm = s.warmth();
            moves |= s.hot.1.elapsed().as_secs_f32() < GROW;
            let side = 128.0 + (WARM - 128.0) * warm;
            let r = at([FOLDER[0] + (FOLDER[2] - side) / 2.0, FOLDER[1] + (FOLDER[3] - side) / 2.0, side, side]);
            let (small, large) = (self.folder(128.0 * k), self.folder(WARM * k));
            if warm > 0.01 && let Some(f) = &large {
                let (glow, room) = self.made(2, f.w, |id| halo(id, f, 18.0 * q, [l.ring[0], l.ring[1], l.ring[2]], 0.55));
                let (z, room) = (r[2] / f.w as f32, room as f32);
                put(p, &glow, [r[0] - room * z, r[1] - room * z, glow.w as f32 * z, glow.h as f32 * z], warm.min(1.0));
            }
            if let Some(f) = if warm == 0.0 { small.or(large) } else { large.or(small) } { let (w, h) = own(&f, r); put(p, &f, [r[0] + (r[2] - w) / 2.0, r[1] + (r[3] - h) / 2.0, w, h], 1.0); }
            // The icon, where the pointer has it, on its way back or into the folder.
            let (mut off, mut z, mut seen) = ((0.0, 0.0), 1.0, 1.0);
            if let Some([a, b]) = s.grab { off = ((b.0 - a.0) / k, (b.1 - a.1) / k); }
            if let Some((t, o)) = s.back { let t = t.elapsed().as_secs_f32() / BACK; let e = 1.0 - ease([0.3, 1.3, 0.5, 1.0], t); off = (o.0 * e, o.1 * e); moves |= t < 1.0; }
            if let Some((t, o)) = s.drop {
                let t = t.elapsed().as_secs_f32() / FLY;
                let e = ease([0.4, 0.0, 0.2, 1.0], t);
                let to = (FOLDER[0] + FOLDER[2] / 2.0 - ICON[0] - ICON[2] / 2.0, FOLDER[1] + FOLDER[3] / 2.0 - ICON[1] - ICON[3] / 2.0);
                (off, z, seen) = ((o.0 + (to.0 - o.0) * e, o.1 + (to.1 - o.1) * e), 1.0 - 0.75 * e, 1.0 - ease([0.25, 0.1, 0.25, 1.0], t));
                moves |= t < 1.0 || s.came.is_some();
            }
            if seen > 0.0 { icon = Some((off, z, seen)); }
        }

        let mut t = self.stage_tree(l, k);
        t.layout(p, scale, [origin[0], origin[1], SIZE.0 * k, SIZE.1 * k]);
        t.paint(p, scale, &self.hot, self.down.is_some());

        if let Some((off, z, seen)) = icon && let Some(i) = self.stage_icon(ICON[2] * k) {
            let r = at([ICON[0] + off.0 + ICON[2] * (1.0 - z) / 2.0, ICON[1] + off.1 + ICON[3] * (1.0 - z) / 2.0, ICON[2] * z, ICON[3] * z]);
            let (w, h) = own(&i, r);
            let r = [r[0] + ((r[2] - w) / 2.0).round(), r[1] + ((r[3] - h) / 2.0).round(), w, h];
            if s.grab.is_some() {
                let (dark, room) = self.made(3, i.w, |id| halo(id, &i, 16.0 * q, [0; 3], 1.0 / 3.0));
                let room = room as f32 * r[2] / i.w as f32;
                put(p, &dark, [r[0] - room, r[1] - room + (14.0 * q).round(), r[2] + room * 2.0, r[3] + room * 2.0], 1.0);
            }
            put(p, &i, r, seen);
        }
        // Where it was, and whether the letters are still where they were in the painter's memory.
        let place = (p.epoch, q, origin);
        if s.soft && s.old.place == place && !turn::is_over(since + 0.016, turn::PACE) {
            let v = turn::mix(&s.old.quads, &p.quads[from..], since + 0.016, turn::PACE);
            p.quads.truncate(from);
            p.quads.extend(v);
            for i in &s.old.pictures { if !p.apart.iter().any(|a| a.id == i.id) { p.apart.push(i.clone()); } }
            moves = true;
        }
        if let Some(t) = s.busy_in() { w.wake_after(Duration::from_secs_f32(t + 0.01)); }
        if moves { w.redraw_briefly(); }
        if let Some(s) = &mut self.stage { s.since.get_or_insert(shown); s.last = Drawn { quads: p.quads[from..].to_vec(), pictures: p.apart.clone(), place }; }
        t
    }
    /// What time alone brings about.
    pub fn stage_step(&mut self) {
        let s = self.on();
        s.back.take_if(|b| b.0.elapsed().as_secs_f32() >= BACK);
        // The window says that it's still at it.
        if s.busy_in() == Some(0.0) { return self.show(Scene::Busy); }
        if s.drop.is_none_or(|d| d.0.elapsed().as_secs_f32() < FLY) { return; }
        if s.job.is_none() && s.came.is_none() { return self.show(Scene::Fuse); }
        if let Some(r) = s.came.take() { self.stage_put(r); }
    }
    pub fn stage_tree(&self, l: &Look, k: f32) -> El {
        let s = self.stage.as_ref().expect("only called with one");
        let p = Pen::new(self, l);
        let v = col().w_full().h_full();
        let of = |face, title: String, note: String| Plain { face, title, note, file: false };
        let page = match &s.scene {
            Scene::Ask => {
                let v1 = &s.image.version;
                let version = match &s.now { Now::Other(o) if !o.is_empty() && !v1.is_empty() && o != v1 => format!("{o} → {v1}"), Now::Other(..) => tr("Replaces the installed version", "替换已安装的版本").into(), _ => v1.clone() };
                let v = v.child(p.on(col().child(p.big(s.name.clone()).text_center()).child(p.small(version).line(20.0 * k).cut(Cut::Middle).text_center()), 28.0, 202.0, 200.0)).child(p.on(col().child(p.big(tr("Applications", "应用")).text_center()), 272.0, 202.0, 200.0));
                let v = if self.at == Some(Act::Carry) && s.grab.is_none() && s.drop.is_none() { v.child(p.on(el().h(ICON[3] * k).child(p.focus(24.0, 6.0)), ICON[0], ICON[1], ICON[2])) } else { v };
                // For the keys, as the icon itself isn't in here.
                return v.child(el().key(CARRY)).child(p.buttons(self.stage_buttons()));
            }
            Scene::Reading => Plain { face: Face::Large, title: self.file_name.clone(), note: String::new(), file: true },
            Scene::Here(_) => of(Face::Large, installed(&s.name), s.image.version.clone()), Scene::Gone => of(Face::Large, { let (name, n) = (&s.name, ahead(&s.name)); trf!("{name} was uninstalled", "{n}已卸载") }, String::new()),
            Scene::Fuse => of(Face::Large, trf!("This needs {} to run", "需要安装 {} 才能运行", s.tool), String::new()),
            Scene::Left => of(Face::Sign, words(&Trouble::Left), tr("Install it anyway?", "是否仍要安装？").into()),
            Scene::Quit => of(Face::Large, { let (name, n) = (&s.name, behind(&s.name)); trf!("Please quit {name} first", "请先退出{n}") }, String::new()),
            Scene::Getting(d, ..) => of(Face::Ring, installing(s.tool), at_work(d.as_ref(), self.since.elapsed())),
            Scene::Busy => of(Face::Low, installing(&s.name), String::new()),
            Scene::Bad(t) => Plain { face: Face::Sign, title: (*t).into(), note: self.file_name.clone(), file: true },
            Scene::Failed(t, n, _) => of(if self.lines.is_empty() { Face::Large } else { Face::Lines }, t.clone(), n.clone()),
        };
        p.middle(v, page).child(p.buttons(self.stage_buttons()))
    }
}
fn inside(r: [f32; 4], (x, y): (f32, f32)) -> bool { x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3] }
/// How large a picture is in that place. One made for it keeps its own size, which leaves it sharp.
fn own(p: &Pixels, r: [f32; 4]) -> (f32, f32) {
    let (w, h) = (p.w as f32, p.h as f32);
    let k = (r[2] / w).min(r[3] / h);
    if (w * k - w).abs() < 1.0 && (h * k - h).abs() < 1.0 { (w, h) } else { (w * k, h * k) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn file(b: &[u8]) -> File { let mut f = tempfile::tempfile().unwrap(); f.write_all(b).unwrap(); f }

    #[test]
    fn which_window() {
        let (elf, zip, none) = (file(b"\x7fELF\x02"), file(b"PK\x03\x04"), file(b""));
        for (n, f, want) in [("a.AppImage", Some(&zip), true), ("a.appimage", None, true), ("a", Some(&elf), true), ("a.deb", Some(&elf), true), ("a.deb", Some(&zip), false), ("a", Some(&none), false), ("a", None, false)] { assert_eq!(is_for(n, f), want, "{n}"); }
    }
    #[test]
    fn nothing_else_while_it_goes() {
        let mut s = crate::view::tests::app(14.667);
        s.stage = Some(Stage::new());
        assert!(!s.on().is_fresh());
        s.stage_now(Now::Nothing);
        assert!(s.on().is_fresh());
        // A second click on 取消 there doesn't close what the first one led back to.
        s.show(Scene::Fuse);
        s.go_back();
        assert!(s.on().scene == Scene::Ask && !s.on().is_fresh());
        s.on().scene = Scene::Here(false);
        let all = [Act::Open, Act::Remove, Act::Run, Act::Carry, Act::Again, Act::Main];
        let can = |s: &App| all.into_iter().filter(|a| s.allows(*a)).collect::<Vec<_>>();
        assert_eq!(can(&s), [Act::Open, Act::Remove]);
        s.on().job = Some((Arc::default(), std::thread::spawn(|| ()), Instant::now()));
        assert!(can(&s).is_empty() && s.allows(Act::Leave));
        // Enter doesn't stop what's at work.
        for (scene, main) in [(Scene::Reading, false), (Scene::Busy, false), (Scene::Getting(None, 0.0, true), false), (Scene::Gone, true)] {
            s.on().scene = scene;
            let a = s.stage_main();
            assert_eq!(s.allows(a), main);
        }
        // What the program needs is asked for once, however often it's answered.
        s.stage = Some(Stage::new());
        s.on().scene = Scene::Fuse;
        assert_eq!(can(&s), [Act::Again]);
        s.asking = true;
        assert!(can(&s).is_empty() && s.allows(Act::Leave));
    }
    #[test]
    fn the_very_same() {
        let long: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let but = |at: usize| { let mut v = long.clone(); v[at] ^= 1; v };
        assert!(alike(&file(&long), &file(&long)) && alike(&file(b""), &file(b"")) && alike(&file(b"a"), &file(b"a")));
        for other in [but(0), but(699_999), long[1..].to_vec(), vec![]] { assert!(!alike(&file(&long), &file(&other))); }
    }
}
