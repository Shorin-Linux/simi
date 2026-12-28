//! The window for an AppImage: its icon, and a folder to drag it into.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use bowu_core::theme::{Rgba, Theme};
use bowu_ui::el::{Color, Cut, col, el, picture, row, text};
use bowu_ui::paint::{Kind as Part, Painter, Pixels, Quad};
use bowu_ui::window::Window;

use crate::app::{Act, App, Msg, launch};
use crate::brush::{arrow, ease, halo, slope};
use crate::find::{self, Answer};
use crate::home::{self, Kept, New, No};
use crate::image::{Fuse, Image};
use crate::install::{Doing, Job, News, Why};
use crate::pacman::Trouble;
use crate::view::{El, at_work, join, why, words};
use crate::{entry, formats, warn};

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
    pub image: Image, pub name: String, now: Now, /** The package it can't start without. */ tool: &'static str, scene: Scene, aim: Aim, /** The scene's first frame. */ since: Option<Instant>, /** Whether it fades in. */ soft: bool, /** What the last frame drew. */ last: Vec<Quad>, /** The last one of the scene before: whatever is in both stays as it is. */ old: Vec<Quad>,
    /** Where the pointer took hold of the icon, and where it is now. */ grab: Option<[(f32, f32); 2]>, /** It goes back from there. */ back: Option<(Instant, (f32, f32))>, /** It goes into the folder from there. */ drop: Option<(Instant, (f32, f32))>,
    /** Whether the icon is over the folder, since when, and how large the folder was then. */ hot: (bool, Instant, f32),
    job: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>, Instant)>, part: f32, /** Not even what's missing is to be installed: it goes back to the start once that has stopped. */ away: bool, /** What came of it while the icon was still on its way. */ came: Option<Result<Kept, No>>,
    made: RefCell<HashMap<(u8, u32), (Rc<Pixels>, u32)>>, next: RefCell<u32>,
}

/// The mock-up's size.
pub const SIZE: (f32, f32) = (500.0, 340.0);
const ICON: [f32; 4] = [68.0, 68.0, 120.0, 120.0];
const FOLDER: [f32; 4] = [308.0, 64.0, 128.0, 128.0];
const AREA: [f32; 4] = [290.0, 52.0, 164.0, 200.0];
const LARGE: f32 = 140.0;
/// The arrows go round this often, then they rest as they are in the third.
const ROUND: f32 = 1.8;
const REST: f32 = ROUND * 2.0 + 0.5;
const FLY: f32 = 0.3;
const BACK: f32 = 0.25;
const GROW: f32 = 0.2;
const FADE: f32 = 0.25;
/// How long it may take before the window says that it's still at it.
const SLOW: f32 = 0.7;

struct Look { /** The background at the top. */ a: Color, /** And at the bottom. */ b: Color, ink: Color, dim: Color, /** The focus, the folder's glow and how far something is. */ ring: Color, accent: Color, /** What's written on that. */ on: Color, soft: Color, over: Color, arrow: Color }
/// For those without colours of their own.
const LIGHT: Look = Look { a: [0xfb, 0xfd, 0xff, 255], b: [0xdf, 0xea, 0xf4, 255], ink: [0x1c, 0x24, 0x2c, 255], dim: [0x6b, 0x77, 0x83, 255], ring: [0x1c, 0x71, 0xd8, 255], accent: [0x1c, 0x71, 0xd8, 255], on: WHITE, soft: [0x1c, 0x24, 0x2c, 0x12], over: [0x1c, 0x24, 0x2c, 0x0e], arrow: [0x7f, 0x97, 0xab, 255] };
const WHITE: Color = [255; 4];
fn a(c: Color, k: f32) -> Color { [c[0], c[1], c[2], (f32::from(c[3]) * k).round() as u8] }
fn mix(a: Color, b: Color, t: f32) -> Color { std::array::from_fn(|i| if i == 3 { 255 } else { (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8 }) }
/// How much light comes from it.
fn light(c: Color) -> f32 { let f = |i: usize| { let v = f32::from(c[i]) / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(0) + 0.7152 * f(1) + 0.0722 * f(2) }
/// How well one can be told from the other, from 1 to 21.
fn apart(a: Color, b: Color) -> f32 { let (x, y) = (light(a), light(b)); (x.max(y) + 0.05) / (x.min(y) + 0.05) }
fn look(t: &Theme) -> Look {
    if t.airy { return LIGHT; }
    let (view, chrome, ink, accent, on) = (c(t.view), c(t.chrome), c(t.text), c(t.accent), c(t.accent_text));
    // Some have a dark bar over light windows, and the texts are for those.
    let far = (0..3).map(|i| view[i].abs_diff(chrome[i])).max().unwrap_or(0);
    let bar = mix(view, chrome, (36.0 / f32::from(far.max(1))).min(1.0));
    let (upper, lower) = if light(view) > light(bar) { (view, bar) } else { (bar, view) };
    let (upper, lower) = (mix(upper, WHITE, 0.03), mix(lower, [0; 4], 0.06));
    // Nobody has checked whether they go together. Then there's as much of the text's colour in it as it takes.
    let seen = |least: f32| (0..=10).map(|i| mix(accent, ink, i as f32 / 10.0)).find(|&c| apart(c, upper).min(apart(c, lower)) >= least).unwrap_or(ink);
    let accent = seen(1.4);
    let on = if apart(on, accent) >= 3.0 { on } else { [ink, upper, lower].into_iter().max_by(|a, b| apart(*a, accent).total_cmp(&apart(*b, accent))).unwrap_or(ink) };
    let dim = [0.6, 0.7, 0.8].into_iter().find(|&k| [upper, lower].iter().all(|&g| apart(mix(g, ink, k), g) >= 3.5)).unwrap_or(0.9);
    Look { a: upper, b: lower, ink, dim: a(ink, dim), ring: seen(2.5), accent, on, soft: a(ink, 0.1), over: a(ink, 0.07), arrow: a(ink, 0.5) }
}

/// Whether this window is for such a file: by its first bytes, or by its name if it's nothing at all.
pub fn is_for(name: &str, f: Option<&File>) -> bool {
    let mut b = [0u8; 4];
    crate::image::bare(name) != name || f.is_some_and(|f| f.read_exact_at(&mut b, 0).is_ok() && crate::image::is_program(&b))
}

/// What has to be installed for it to start, by its package.
fn lacks(f: Fuse) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let helper = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("fusermount") && e.metadata().is_ok_and(|m| m.uid() == 0 && m.mode() & 0o4000 != 0));
    match f {
        Fuse::Two if !["/usr/lib", "/usr/lib64", "/usr/lib32", "/usr/local/lib"].iter().any(|d| Path::new(d).join("libfuse.so.2").exists()) => Some("fuse2"),
        Fuse::Three if !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(helper) => Some("fuse3"),
        _ => None,
    }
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
    pub fn new() -> Self { Stage { image: Image::default(), name: String::new(), now: Now::Nothing, tool: "", scene: Scene::Reading, aim: Aim::Put, since: None, soft: false, last: vec![], old: vec![], grab: None, back: None, drop: None, hot: (false, Instant::now(), 0.0), job: None, part: 0.0, away: false, came: None, made: RefCell::default(), next: RefCell::new(1 << 24) } }
    pub fn is_reading(&self) -> bool { self.scene == Scene::Reading }
    fn go(&mut self, s: Scene) { let new = std::mem::discriminant(&s) != std::mem::discriminant(&self.scene); self.scene = s; if new { self.old = std::mem::take(&mut self.last); (self.since, self.soft, self.grab, self.back, self.drop, self.hot) = (None, true, None, None, None, (false, Instant::now(), 0.0)); } }
    fn heat(&mut self, on: bool) { if self.hot.0 != on { self.hot = (on, Instant::now(), self.warmth()); } }
    /// How long until the window says that it's installing, if it's doing that and doesn't say so yet.
    fn busy_in(&self) -> Option<f32> { self.job.as_ref().filter(|_| self.aim == Aim::Put && self.scene != Scene::Busy).map(|j| (SLOW - j.2.elapsed().as_secs_f32()).max(0.0)) }
    /// How far the folder has grown.
    fn warmth(&self) -> f32 { let (on, at, from) = self.hot; from + (f32::from(u8::from(on)) - from) * ease([0.3, 1.6, 0.5, 1.0], at.elapsed().as_secs_f32() / GROW) }
    fn made(&self, kind: u8, px: u32, f: impl FnOnce(u32) -> (Rc<Pixels>, u32)) -> (Rc<Pixels>, u32) { self.made.borrow_mut().entry((kind, px)).or_insert_with(|| { let mut n = self.next.borrow_mut(); *n += 1; f(*n) }).clone() }
    /// Drawings that depended on what has changed.
    pub fn forget(&mut self) { self.made.borrow_mut().clear(); }
    /// Its icon's name, if that says anything.
    pub fn mark(&self) -> Option<String> { entry::get(&self.image.entry, "Icon").filter(|i| !i.is_empty() && !i.contains('/')) }
}
impl Drop for Stage { fn drop(&mut self) { if let Some((s, h, _)) = self.job.take() { s.store(true, Relaxed); h.join().ok(); } } }

impl App {
    fn on(&mut self) -> &mut Stage { self.stage.as_mut().expect("only called with one") }
    fn show(&mut self, s: Scene) { self.on().go(s); self.at = None; }
    pub fn stage_bad(&mut self, why: &'static str) { self.whole = true; self.show(Scene::Bad(why)); }
    /// Its helper gave up. If that was only over the icon, it does without one.
    pub fn stage_broken(&mut self) { if self.on().name.is_empty() { self.stage_bad("文件已损坏"); } else { self.whole = true; } }
    /// What it is. Whether it's installed is still to be found out.
    pub fn stage_image(&mut self, i: Image) {
        if i.foreign { return self.stage_bad("不适用于这台电脑"); }
        let path = self.path.clone();
        let s = self.on();
        s.name = formats::entry(&i.entry, &formats::lang()).map_or_else(|| home::name(&i, &path), |e| e.name);
        s.image = i.clone();
        if let Some(f) = self.file.as_ref().and_then(|f| f.0.try_clone().ok()) { self.spawn(move || Msg::Now(now(&i, &f, &path))); }
    }
    pub fn stage_now(&mut self, n: Now) { let here = matches!(n, Now::This(_)); self.on().now = n; if self.on().is_reading() { self.show(if here { Scene::Here(false) } else { Scene::Ask }); self.on().soft = false; } }

    /// The coloured button, if there is one, or what Enter does.
    pub fn stage_main(&self) -> Act {
        match self.stage.as_ref().map(|s| &s.scene) { Some(Scene::Ask) => Act::Carry, Some(Scene::Here(_)) => Act::Open, Some(Scene::Fuse | Scene::Left | Scene::Quit | Scene::Failed(.., true)) => Act::Again, _ => Act::Leave }
    }
    pub fn stage_act(&mut self, a: Act, w: &mut Window) {
        let asking = self.asking;
        let s = self.on();
        match (a, &s.scene) {
            (Act::Carry, Scene::Ask) => if s.drop.is_none() { s.heat(true); s.drop = Some((Instant::now(), (0.0, 0.0))); s.back = None; self.aim(Aim::Put, w); },
            (Act::Run, Scene::Ask) => if s.drop.is_none() { self.aim(Aim::Run, w); },
            (Act::Open, Scene::Here(_)) => self.aim(Aim::Open, w),
            (Act::Remove, Scene::Here(_)) => self.aim(Aim::Remove, w),
            (Act::Again, Scene::Fuse | Scene::Left) => if !asking { self.left = matches!(s.scene, Scene::Left); self.fetch(w); },
            (Act::Again, Scene::Quit | Scene::Failed(.., true)) => { let a = s.aim; self.aim(a, w); if self.on().scene == Scene::Fuse { self.fetch(w); } }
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
    fn fetch(&mut self, w: &mut Window) {
        let s = self.on();
        let (a, missing) = (s.aim, lacks(s.image.fuse));
        let Some(n) = missing else { return self.aim(a, w) };
        s.tool = n;
        (self.asking, self.on().away) = (true, false);
        self.spawn(move || Msg::Tool(find::tool(n)));
    }
    /// Goes for it, if nothing's missing.
    fn aim(&mut self, a: Aim, w: &mut Window) {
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
                if entry::get(&s.image.entry, "Terminal").as_deref() == Some("true") { self.run(&k.file(), w); } else { launch(&k.menu()); w.close(); }
            }
            Aim::Run => {
                let (Some((f, _)), path) = (&self.file, self.path.clone()) else { return };
                if let Ok(m) = f.metadata() && m.permissions().mode() & 0o100 == 0 { f.set_permissions(std::fs::Permissions::from_mode(m.permissions().mode() & 0o777 | 0o700)).ok(); }
                self.run(&path, w);
            }
        }
    }
    fn run(&mut self, file: &Path, w: &mut Window) {
        let s = self.on();
        let start = entry::start(&entry::get(&s.image.entry, "Exec").unwrap_or_default());
        let (name, terminal) = (s.name.clone(), entry::get(&s.image.entry, "Terminal").as_deref() == Some("true"));
        let r = if !bowu_core::is_executable(file) { Err(if file.exists() { "此位置的文件不能运行" } else { "文件不存在" }.to_owned()) } else {
            let mut p = if terminal { bowu_core::actions::in_terminal(&start.words(file, &name)) } else { Some(start.command(file, &name)) };
            p.as_mut().map_or(Err("没有找到终端程序".into()), |p| bowu_core::apps::spawn(p.current_dir(bowu_core::home())).map_err(|_| "系统无法启动此文件".into()))
        };
        match r { Ok(()) => w.close(), Err(e) => self.show(Scene::Failed(join("无法运行", &name), e, true)) }
    }
    /// Does something of our own on a thread, which the window's end waits for.
    fn start(&mut self, stop: Arc<AtomicBool>, f: impl FnOnce(&dyn Fn(f32)) -> Msg + Send + 'static) {
        if self.on().job.is_some() { return; }
        let (t, w) = (self.to.clone(), self.waker.clone());
        let h = std::thread::spawn(move || { let m = f(&|p| { t.send(Msg::Part(p)).ok(); w.wake(); }); t.send(m).ok(); w.wake(); });
        let s = self.on();
        (s.job, s.part) = (Some((stop, h, Instant::now())), 0.0);
    }
    fn put(&mut self) {
        // For the page after it.
        self.stage_icon(128.0 * self.stage_k());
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
            Ok(k) => { s.now = Now::This(k); self.icons = bowu_core::icons::Icons::new(&self.theme.icon_theme); self.show(Scene::Here(true)); }
            Err(No::Running) => self.show(Scene::Quit),
            Err(No::Stopped) => self.show(Scene::Ask),
            Err(n) => {
                let folder = || home::place().file_name().unwrap_or_default().to_string_lossy().into_owned();
                let (why, again) = match n { No::Space => (words(&Trouble::Space), true), No::Changed => ("文件已有变化，请重新打开".into(), false), No::Place => (format!("“{}”不是文件夹", folder()), true), No::Still => (format!("“{}”中的文件不能运行", folder()), true), No::Trash => ("无法移到回收站".into(), true), _ => (words(&Trouble::Write), true) };
                self.show(Scene::Failed(join(&name, if aim == Aim::Remove { "卸载失败" } else { "安装失败" }), why, again));
            }
        }
    }
    /// The package that was missing, as the repositories have it.
    pub fn stage_tool(&mut self, a: Answer) {
        if !self.asking || !matches!(self.on().scene, Scene::Fuse | Scene::Left) { return; }
        let n = self.on().tool;
        let bad = |s: &mut Self, why: String| { s.asking = false; s.show(Scene::Failed(join(n, "安装失败"), why, true)); };
        match a {
            Answer::Offer(o) => if let Some(t) = &o.but { let t = words(t); bad(self, t); } else { let left = std::mem::take(&mut self.left); self.begin_job(Job::Offer(o), left, n.into()); },
            Answer::Offline => bad(self, words(&Trouble::Offline)),
            Answer::Server => bad(self, words(&Trouble::Server)),
            _ => bad(self, words(&Trouble::Old)),
        }
    }
    pub fn stage_news(&mut self, n: News, w: &mut Window) {
        match n {
            News::Begun => { self.asking = false; self.show(Scene::Getting(None, 0.0, true)); }
            News::Now(d, p, safe) => if let Scene::Getting(doing, part, s) = &mut self.on().scene { (*doing, *part, *s) = (Some(d), part.max(p), safe); },
            News::Done(..) => { self.asking = false; let a = self.on().aim; if let Scene::Getting(_, n, safe) = &mut self.on().scene { (*n, *safe) = (1.0, false); } self.aim(a, w); }
            News::Back => { self.asking = false; if std::mem::take(&mut self.on().away) { self.go_back(); } else { self.show(Scene::Fuse); } }
            News::Failed(y) => { self.asking = false; self.show(if y == Why::Pacman(Trouble::Left) { Scene::Left } else { Scene::Failed(join(self.stage.as_ref().map_or("", |s| s.tool), "安装失败"), why(&y), true) }); }
        }
    }

    /// Whether the icon is under that point and can be taken.
    pub fn stage_holds(&self, (x, y): (f32, f32)) -> bool { let (k, [ox, oy]) = (self.stage_k(), self.origin); self.stage.as_ref().is_some_and(|s| s.scene == Scene::Ask && s.drop.is_none()) && inside([ox + ICON[0] * k, oy + ICON[1] * k, ICON[2] * k, ICON[3] * k], (x, y)) }
    pub fn stage_down(&mut self, at: (f32, f32)) -> bool { if !self.stage_holds(at) { return false; } let s = self.on(); (s.grab, s.back) = (Some([at; 2]), None); true }
    pub fn stage_move(&mut self, at: (f32, f32)) -> bool {
        let k = self.stage_k();
        let s = self.on();
        let Some(g) = &mut s.grab else { return false };
        g[1] = at;
        let (x, y) = ((at.0 - g[0].0) / k, (at.1 - g[0].1) / k);
        s.heat(inside(AREA, (ICON[0] + ICON[2] / 2.0 + x, ICON[1] + ICON[3] / 2.0 + y)));
        true
    }
    /// Let go of, over the folder or not. With `on` false it goes back in any case.
    pub fn stage_up(&mut self, w: &mut Window, on: bool) -> bool {
        let k = self.stage_k();
        let s = self.on();
        let Some([a, b]) = s.grab.take() else { return false };
        let off = ((b.0 - a.0) / k, (b.1 - a.1) / k);
        if s.hot.0 && on { s.drop = Some((Instant::now(), off)); self.aim(Aim::Put, w); } else { s.heat(false); if off != (0.0, 0.0) { s.back = Some((Instant::now(), off)); } }
        true
    }
    pub fn stage_is_held(&self) -> bool { self.stage.as_ref().is_some_and(|s| s.grab.is_some()) }
    fn stage_k(&self) -> f32 { (self.theme.font_size / 14.667).max(1.0) }
    pub fn stage_size(&self) -> (f32, f32) { let k = self.stage_k(); (SIZE.0 * k, SIZE.1 * k) }

    /// What can be reached with the keys.
    pub fn stage_stops(&self) -> Vec<Act> { (self.stage.as_ref().is_some_and(|s| s.scene == Scene::Ask)).then_some(Act::Carry).into_iter().chain(self.stage_buttons().into_iter().filter(|b| b.3).map(|b| b.2)).collect() }
    fn stage_buttons(&self) -> Vec<(&'static str, bool, Act, bool)> {
        let Some(s) = &self.stage else { return vec![] };
        let (leave, close, again) = (("取消", false, Act::Leave, true), ("关闭", false, Act::Leave, true), |t| (t, true, Act::Again, !self.asking));
        match &s.scene {
            Scene::Reading | Scene::Busy | Scene::Getting(_, _, true) => vec![leave],
            Scene::Getting(..) => vec![],
            Scene::Ask => vec![("直接运行", false, Act::Run, true)],
            Scene::Here(new) => (!new).then_some(("卸载", false, Act::Remove, s.job.is_none())).into_iter().chain([close, ("打开", true, Act::Open, true)]).collect(),
            Scene::Gone | Scene::Bad(_) | Scene::Failed(.., false) => vec![close],
            Scene::Fuse => vec![leave, again("安装")], Scene::Left => vec![leave, again("继续")],
            Scene::Quit | Scene::Failed(.., true) => vec![leave, again("重试")],
        }
    }

    /// The icon `size` points wide. The theme's looks like everything else does, so that comes first.
    fn stage_icon(&self, size: f32) -> Option<Rc<Pixels>> {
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
        let k = self.stage_k();
        let (ask, reading) = self.stage.as_ref().map_or((false, false), |s| (s.scene == Scene::Ask, s.is_reading()));
        if ask || reading { self.folder(128.0 * k); }
        self.stage_icon(if ask { ICON[2] } else { 128.0 } * k);
    }
    pub fn stage_has_icon(&self) -> bool { self.whole || self.face.is_some() }

    /// Everything in it. The tree is what can be pressed, and the texts.
    pub fn stage_draw(&mut self, p: &mut Painter, w: &mut Window, (wide, high): (f32, f32), scale: f32) -> El {
        let l = &look(&self.theme);
        let k = self.stage_k();
        // It stays in the middle of a window that somebody else made larger.
        let origin = [((wide / scale - SIZE.0 * k) / 2.0).max(0.0).round(), ((high / scale - SIZE.1 * k) / 2.0).max(0.0).round()];
        self.origin = origin;
        self.stage_step();
        let s = self.stage.as_ref().expect("only called with one");
        let q = scale * k;
        let at = |r: [f32; 4]| [(origin[0] * scale + r[0] * q).round(), (origin[1] * scale + r[1] * q).round(), r[2] * q, r[3] * q];
        let (back, _) = s.made(0, 0, |id| (slope(id, l.a, l.b), 0));
        put(p, &back, [0.0, 0.0, wide, high], 1.0);
        let from = p.quads.len();
        let mut moves = false;
        let shown = Instant::now();
        let since = s.since.map_or(0.0, |t| shown.duration_since(t).as_secs_f32());

        let mut icon = None;
        if s.scene == Scene::Ask {
            // The arrows, one after the other.
            let (shape, _) = s.made(1, (q * 64.0) as u32, |id| (arrow(id, q), 0));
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
            let side = 128.0 + (LARGE - 128.0) * warm;
            let r = at([FOLDER[0] + (FOLDER[2] - side) / 2.0, FOLDER[1] + (FOLDER[3] - side) / 2.0, side, side]);
            let (small, large) = (self.folder(128.0 * k), self.folder(LARGE * k));
            if warm > 0.01 && let Some(f) = &large {
                let (glow, room) = s.made(2, f.w, |id| halo(id, f, 18.0 * q, [l.ring[0], l.ring[1], l.ring[2]], 0.55));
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

        let mut t = self.stage_tree(l, k, scale);
        t.layout(p, scale, [origin[0], origin[1], SIZE.0 * k, SIZE.1 * k]);
        t.paint(p, scale, &self.hot, self.down.is_some());

        if let Some((off, z, seen)) = icon && let Some(i) = self.stage_icon(ICON[2] * k) {
            let r = at([ICON[0] + off.0 + ICON[2] * (1.0 - z) / 2.0, ICON[1] + off.1 + ICON[3] * (1.0 - z) / 2.0, ICON[2] * z, ICON[3] * z]);
            let (w, h) = own(&i, r);
            let r = [r[0] + ((r[2] - w) / 2.0).round(), r[1] + ((r[3] - h) / 2.0).round(), w, h];
            if s.grab.is_some() {
                let (dark, room) = s.made(3, i.w, |id| halo(id, &i, 16.0 * q, [0; 3], 1.0 / 3.0));
                let room = room as f32 * r[2] / i.w as f32;
                put(p, &dark, [r[0] - room, r[1] - room + (14.0 * q).round(), r[2] + room * 2.0, r[3] + room * 2.0], 1.0);
            }
            put(p, &i, r, seen);
        }
        if s.soft && since < FADE {
            let part = ease([0.25, 0.1, 0.25, 1.0], (since + 0.016) / FADE);
            for q in &mut p.quads[from..] {
                let a = |o: &Quad| f32::from(o.color[3]);
                let was = s.old.iter().find(|o| Quad { color: [o.color[0], o.color[1], o.color[2], q.color[3]], ..**o } == *q).map_or(0.0, a);
                q.color[3] = (was + (a(q) - was) * part).round() as u8;
            }
            moves = true;
        }
        if let Some(t) = s.busy_in() { w.wake_after(Duration::from_secs_f32(t + 0.01)); }
        if moves { w.redraw_briefly(); }
        if let Some(s) = &mut self.stage { s.since.get_or_insert(shown); s.last = p.quads[from..].to_vec(); }
        t
    }
    /// What time alone brings about.
    fn stage_step(&mut self) {
        let s = self.on();
        s.back.take_if(|b| b.0.elapsed().as_secs_f32() >= BACK);
        // The window says that it's still at it.
        if s.busy_in() == Some(0.0) { return self.show(Scene::Busy); }
        if s.drop.is_none_or(|d| d.0.elapsed().as_secs_f32() < FLY) { return; }
        if s.job.is_none() && s.came.is_none() { return self.show(Scene::Fuse); }
        if let Some(r) = s.came.take() { self.stage_put(r); }
    }
    fn stage_tree(&self, l: &Look, k: f32, scale: f32) -> El {
        let s = self.stage.as_ref().expect("only called with one");
        let big = |t: String| text(t, 17.0 * k, l.ink).bold().line(23.0 * k).w_full().cut(Cut::End).text_center();
        let small = |t: String| text(t, 13.0 * k, l.dim).line(19.5 * k).w_full().cut(Cut::Middle).text_center();
        let on = |e: El, x: f32, y: f32, w: f32| e.w(w * k).pin(Some(x * k), Some(y * k), None, None);
        let ring = |r: f32, off: f32| el().pin(Some(-off * k), Some(-off * k), Some(-off * k), Some(-off * k)).radius((r + off) * k).ring(l.ring, 2.0 * k);
        let mut v = col().w_full().h_full();
        let face = |v: El| { v.child(picture(self.stage_icon(128.0 * k), 128.0 * k, l.ink).pin(Some(186.0 * k), Some(46.0 * k), None, None)) };
        let (mut title, mut note, mut part) = (String::new(), String::new(), None);
        match &s.scene {
            Scene::Ask => {
                let v1 = &s.image.version;
                let version = match &s.now { Now::Other(o) if !o.is_empty() && !v1.is_empty() && o != v1 => format!("{o} → {v1}"), Now::Other(..) => "替换已安装的版本".into(), _ => v1.clone() };
                v = v.child(on(col().child(big(s.name.clone())).child(small(version)), 28.0, 202.0, 200.0)).child(on(col().child(big("应用".into())), 272.0, 202.0, 200.0));
                if self.at == Some(Act::Carry) && s.grab.is_none() && s.drop.is_none() { v = v.child(el().size(ICON[2] * k, ICON[3] * k).pin(Some(ICON[0] * k), Some(ICON[1] * k), None, None).child(ring(24.0, 6.0))); }
            }
            Scene::Reading => title = self.file_name.clone(),
            Scene::Here(_) => title = join(&s.name, "已安装"), Scene::Gone => title = join(&s.name, "已卸载"),
            Scene::Fuse => title = format!("需要安装 {} 才能运行", s.tool),
            Scene::Left => (title, note) = (words(&Trouble::Left), "是否仍要安装？".into()),
            Scene::Quit => title = join("请先退出", &s.name),
            Scene::Getting(d, n, _) => (title, note, part) = (join("正在安装", s.tool), at_work(d.as_ref()), Some(*n)),
            Scene::Busy => (title, part) = (join("正在安装", &s.name), Some(s.part)),
            Scene::Bad(t) => (title, note) = ((*t).into(), self.file_name.clone()), Scene::Failed(t, n, _) => (title, note) = (t.clone(), n.clone()),
        }
        if !title.is_empty() {
            v = if let Scene::Bad(_) = s.scene { v.child(picture(warn::sign(scale, 104.0 * k), 104.0 * k, l.ink).pin(Some(198.0 * k), Some(58.0 * k), None, None)) } else { face(v) };
            v = v.child(on(big(title).cut(if s.is_reading() { Cut::Middle } else { Cut::End }), 24.0, 192.0, 452.0));
            if !note.is_empty() { v = v.child(on(small(note), 24.0, 217.0, 452.0)); }
        }
        if let Some(n) = part { v = v.child(row().size(240.0 * k, 6.0 * k).pin(Some(130.0 * k), Some(250.0 * k), None, None).radius(3.0 * k).fill(l.soft).child(el().size((240.0 * n.clamp(0.0, 1.0)).max(6.0) * k, 6.0 * k).radius(3.0 * k).fill(l.ring))); }
        let push = |(label, main, act, on): (&'static str, bool, Act, bool)| {
            let e = row().key(label).label(label).h(34.0 * k).px(20.0 * k).center().radius(17.0 * k).fill(if main { l.accent } else { l.soft }).child(text(label, 14.0 * k, if main { l.on } else { l.ink }));
            let e = if on { e.hover(if main { a(l.on, 0.11) } else { l.over }).on_press(act) } else { e.shown(0.45) };
            if self.at == Some(act) { e.child(ring(17.0, 3.0)) } else { e }
        };
        v.child(row().h(34.0 * k).gap(10.0 * k).center_x().pin(Some(0.0), None, Some(0.0), Some(26.0 * k)).children(self.stage_buttons().into_iter().map(push)))
    }
}
fn c(v: Rgba) -> Color { v.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8) }
fn inside(r: [f32; 4], (x, y): (f32, f32)) -> bool { x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3] }
/// How large a picture is in that place. One made for it keeps its own size, which leaves it sharp.
fn own(p: &Pixels, r: [f32; 4]) -> (f32, f32) {
    let (w, h) = (p.w as f32, p.h as f32);
    let k = (r[2] / w).min(r[3] / h);
    if (w * k - w).abs() < 1.0 && (h * k - h).abs() < 1.0 { (w, h) } else { (w * k, h * k) }
}
/// A picture just there.
fn put(p: &mut Painter, i: &Rc<Pixels>, rect: [f32; 4], shown: f32) {
    if !p.apart.iter().any(|a| a.id == i.id) { p.apart.push(i.clone()); }
    p.push(Quad { rect, clip: [0.0; 4], uv: [0.0, 0.0, i.w as f32, i.h as f32], color: [255, 255, 255, (shown.clamp(0.0, 1.0) * 255.0).round() as u8], radius: 0.0, line: 0.0, kind: Part::Apart, apart: i.id });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn file(b: &[u8]) -> File { let mut f = tempfile::tempfile().unwrap(); f.write_all(b).unwrap(); f }

    #[test]
    fn whatever_the_colours_it_can_be_read() {
        let hex = |s: &str| -> Rgba { std::array::from_fn(|i| if i == 3 { 1.0 } else { f32::from(u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()) / 255.0 }) };
        // The bar, the windows, the text, the accent and what's written on it.
        let of = |s: &str| { let v: Vec<Rgba> = s.split(' ').map(hex).collect(); look(&Theme { airy: false, chrome: v[0], view: v[1], text: v[2], accent: v[3], accent_text: v[4], menu: v[1], border: v[1], selected: v[3], icon_theme: String::new(), font: String::new(), font_size: 14.0 }) };
        let over = |ink: Color, on: Color| apart(mix(on, ink, f32::from(ink[3]) / 255.0), on);
        for (name, colours) in [
            ("dark", "30353b 1e1e1e ffffff 3584e4 ffffff"), ("light", "e0e5eb fffffe 323232 3584e4 ffffff"), ("matugen", "232a31 181c20 e0e3e8 98ccf9 003350"), ("warm", "f3e2d3 fff8f2 221a14 8c4f27 ffffff"),
            ("a light accent on white", "fafafa ffffff 1a1a1a e8f4ff 001d33"), ("and white on that", "fafafa ffffff 1a1a1a e8f4ff ffffff"), ("a dark accent on black", "000000 000000 e6e6e6 14203a ffffff"), ("and black on that", "101014 0b0b0d e6e6e6 14203a 000000"),
            ("all the same", "505050 505050 ffffff 505050 505050"), ("a dark bar", "2f343f ffffff 3b3e45 5294e2 ffffff"), ("a white bar", "ffffff 202020 eeeeee 5294e2 ffffff"),
        ] {
            let l = of(colours);
            for g in [l.a, l.b, mix(l.a, l.b, 0.5)] { for (what, c, least) in [("text", l.ink, 4.5), ("small text", l.dim, 3.4), ("arrows", l.arrow, 2.0), ("focus", l.ring, 2.4), ("button", l.accent, 1.35)] { let k = over(c, g); assert!(k >= least, "{name}: {what} {k:.2}"); } assert!(over(l.ink, mix(g, l.ink, 0.17)) >= 3.0, "{name}"); }
            assert!(apart(l.on, l.accent) >= 3.0, "{name}: {:.2}", apart(l.on, l.accent));
            assert!(light(l.a) > light(l.b) && (0..3).all(|i| l.a[i].abs_diff(l.b[i]) < 60), "{name}: {:?} {:?}", l.a, l.b);
        }
        // Theirs, wherever that's good enough.
        let l = of("232a31 181c20 e0e3e8 98ccf9 003350");
        assert_eq!((l.accent, l.ring, l.on, l.dim), ([0x98, 0xcc, 0xf9, 255], [0x98, 0xcc, 0xf9, 255], [0, 0x33, 0x50, 255], [0xe0, 0xe3, 0xe8, 153]));
        assert_eq!(of("30353b 1e1e1e ffffff 3584e4 ffffff").ring, [0x35, 0x84, 0xe4, 255]);
    }
    #[test]
    fn which_window() {
        let (elf, zip, none) = (file(b"\x7fELF\x02"), file(b"PK\x03\x04"), file(b""));
        for (n, f, want) in [("a.AppImage", Some(&zip), true), ("a.appimage", None, true), ("a", Some(&elf), true), ("a.deb", Some(&elf), true), ("a.deb", Some(&zip), false), ("a", Some(&none), false), ("a", None, false)] { assert_eq!(is_for(n, f), want, "{n}"); }
    }
    #[test]
    fn the_very_same() {
        let long: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let but = |at: usize| { let mut v = long.clone(); v[at] ^= 1; v };
        assert!(alike(&file(&long), &file(&long)) && alike(&file(b""), &file(b"")) && alike(&file(b"a"), &file(b"a")));
        for other in [but(0), but(699_999), long[1..].to_vec(), vec![]] { assert!(!alike(&file(&long), &file(&other))); }
    }
}
