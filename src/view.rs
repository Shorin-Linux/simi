//! What each page looks like. They're all of one size, and what they have in common is made here.

use std::time::Duration;

use qingqi::human_size;
use qingqi::{lang::{Tr, about, tr}, trf};
use qingqi::el::{Color, Cut, col, el, picture, row, text};
use qingqi::paint::Painter;

use crate::app::{Act, App, Page, Sign};
use crate::brush::Strip;
use crate::install::{Doing, Why};
use crate::look::{Look, a};
use crate::pacman::Trouble;
use crate::warn;

pub type El = qingqi::el::El<Act>;

/// The mock-up's size, and what's where in it.
pub const SIZE: (f32, f32) = (500.0, 340.0);
const PAD: f32 = 24.0;
const WIDE: f32 = SIZE.0 - PAD * 2.0;
/// What's under the head is between these.
const UNDER: f32 = 96.0;
const END: f32 = 270.0;
const LINE: f32 = 21.0;
const BUTTON: f32 = 36.0;
/// The icon in the head, in the ring, alone, and on the card of what was found.
pub const FACE: f32 = 60.0;
pub const SMALL: f32 = 62.0;
pub const LARGE: f32 = 128.0;
const CARD: f32 = 40.0;
pub const RING: f32 = 104.0;

/// How much larger all of it is with the user's font.
pub fn grown(s: &App) -> f32 { (s.theme.font_size / 14.667).max(1.0) }
/// The same for every page, or the window would have to change while somebody's looking at it.
pub fn size(s: &App) -> (f32, f32) { let k = grown(s); (SIZE.0 * k, SIZE.1 * k) }

/// A row of the card.
struct Fact { label: &'static str, value: String, warn: bool, /** All of it, if it doesn't fit. */ more: Option<String> }
fn facts(s: &App) -> Vec<Fact> {
    let mut v = vec![];
    let mut add = |label, value: String, warn, more| v.push(Fact { label, value, warn, more });
    // Also what's only needed for building it.
    if let Page::Match(o) = &s.page && o.but.is_none() {
        let needs = o.brings();
        if !needs.is_empty() { let (t, all) = list(&needs); add(tr("Dependencies", "依赖"), t, false, all); }
    }
    let (Page::Ask, Some(f)) = (&s.page, &s.facts) else { return v };
    if f.kind == crate::formats::Kind::Flat {
        let of = |f: fn(&crate::flat::Take) -> u64| s.flat.as_ref().and_then(|o| o.flat.as_ref()).map_or(String::new(), |t| human_size(f(t)));
        add(tr("Installed size", "占用空间"), of(crate::flat::Take::size), false, None);
        add(tr("Download size", "下载"), of(crate::flat::Take::load), false, None);
        add(tr("Source", "来源"), s.flat.as_ref().map_or("Flathub".into(), |o| o.from.clone()), false, None);
        return v;
    }
    if f.size > 0 { add(tr("Installed size", "占用空间"), human_size(f.size), false, None); }
    // Not what's said above the card already.
    let needs = if let Some(Trouble::Needs(_) | Trouble::Old | Trouble::Aged) = s.but() { &[][..] } else { &s.needs };
    if !needs.is_empty() { let (t, all) = list(needs); add(tr("Dependencies", "依赖"), t, false, all); }
    if !f.script.is_empty() { add(tr("Install script", "安装脚本"), tr("Runs as administrator", "以管理员身份运行").into(), false, Some(f.script.clone())); }
    let (value, warn) = match &s.sign { None => (String::new(), false), Some(Sign::Repo(r)) => (r.clone(), false), Some(Sign::By(n)) => (n.clone(), false), Some(Sign::Strange) => (tr("Unknown signature", "未知签名").into(), true), Some(Sign::Wrong | Sign::None) => (tr("Not signed", "没有签名").into(), true) };
    add(tr("Source", "来源"), value, warn, None);
    v
}
/// Names in one line, and all of them if that takes more.
fn list(v: &[String]) -> (String, Option<String>) {
    let long = |n: usize| v.iter().take(n).map(|s| s.chars().count() + 1).sum::<usize>() > if n < v.len() { 26 } else { 34 };
    if v.len() == 1 || v.len() <= 3 && !long(3) { return (joined(v), None); }
    (first(v, if long(2) { 1 } else { 2 }), Some(v.join("\n")))
}
pub fn joined(v: &[String]) -> String { v.join(tr(", ", "、")) }
/// The first `n` names, and how many there are.
fn first(v: &[String], n: usize) -> String { let (some, all, more) = (joined(&v[..n]), v.len(), v.len() - n); trf!("{some} and {more} more", "{some} 等 {all} 个") }
/// A few names, and how many there are.
pub fn some(v: &[String]) -> String { if v.len() <= 3 { joined(v) } else { first(v, 2) } }
/// What would be installed with it: those it names itself first, then what these need.
pub fn needs(s: &App) -> Vec<String> {
    let (Some(f), Some(l)) = (&s.facts, &s.locals) else { return vec![] };
    let mut v: Vec<String> = crate::pacman::missing(&f.depends, l).iter().map(|d| crate::versions::wish(d).0.to_owned()).collect();
    if let Some(Ok(p)) = &s.plan {
        let all: Vec<&str> = p.items.iter().filter(|i| i.repo != "local").map(|i| i.name.as_str()).collect();
        // One that's only provided under that name shows as what it is.
        v.retain(|n| all.contains(&n.as_str()));
        for n in all.into_iter().rev() { if !v.iter().any(|o| o == n) { v.push(n.into()); } }
    }
    v
}

pub fn words(t: &Trouble) -> String {
    match t {
        Trouble::Old => tr("Please update the system first", "请先更新系统").into(), Trouble::Aged => tr("This package is too old", "此软件包版本过旧").into(), Trouble::Breaks(v) => trf!("Installing this would break {}", "安装后 {} 将无法使用", joined(v)), Trouble::Broken => tr("The package is damaged", "安装包已损坏").into(), Trouble::Needs(n) => trf!("Missing dependency: {}", "缺少依赖 {}", crate::versions::wish(n).0), Trouble::Conflict(v) if v.is_empty() => tr("Conflicts with installed software", "与已安装的软件冲突").into(), Trouble::Conflict(v) => trf!("Conflicts with {}, please uninstall it first", "与 {} 冲突，请先卸载", joined(v)),
        Trouble::Offline => tr("Network connection failed", "网络连接失败").into(), Trouble::Server => tr("Couldn't reach the package server", "无法连接软件包服务器").into(), Trouble::Gone => tr("Download failed, the package may be outdated", "下载失败，软件包可能已过期").into(), Trouble::Locked => tr("Another installation is running, try again later", "正在进行另一项安装，请稍后再试").into(), Trouble::Left => tr("The last installation was interrupted", "上次安装意外中断").into(), Trouble::Space => tr("Not enough disk space", "磁盘空间不足").into(), Trouble::Files(None) => tr("Conflicts with files of other software", "与其他软件的文件冲突").into(), Trouble::Files(Some(p)) => trf!("File already exists: {p}", "文件已存在：{p}"), Trouble::Write => tr("Couldn't write the files", "写入文件失败").into(), Trouble::Other(s) => about("pacman", s),
    }
}
pub const ODD: Tr = Tr("The built package doesn't match its build files", "构建出的软件包与构建文件不符");
pub fn why(w: &Why) -> String {
    match w {
        Why::Late => tr("Download failed, update the system first", "下载失败，请先更新系统").into(), Why::NoAgent => tr("Couldn't show the password prompt", "无法显示密码窗口").into(), Why::Changed => tr("The package has changed, open it again", "软件包已有变化，请重新打开").into(), Why::Build => tr("Build failed", "构建失败").into(), Why::Flat => tr("Flatpak failed", "Flatpak 出错").into(), Why::Say(s) | Why::Never(s) => s.clone(), Why::Odd(..) => ODD.to_string(),
        // The log says it all.
        Why::Pacman(Trouble::Other(_)) => tr("pacman failed", "pacman 出错").into(), Why::Pacman(t) => words(t),
    }
}
pub fn failed(title: &str) -> String { let n = ahead(title); trf!("Couldn't install {title}", "{n}安装失败") }
pub fn installing(title: &str) -> String { let n = behind(title); trf!("Installing {title}", "正在安装{n}") }
pub fn installed(title: &str) -> String { let n = ahead(title); trf!("{title} is installed", "{n}已安装") }
fn is_latin(c: Option<char>) -> bool { c.is_some_and(|c| c.is_ascii_graphic()) }
/// A name that Chinese follows. A Latin one keeps a little distance.
pub fn ahead(n: &str) -> String { if is_latin(n.chars().last()) { format!("{n} ") } else { n.into() } }
/// The same if it comes after that.
pub fn behind(n: &str) -> String { if is_latin(n.chars().next()) { format!(" {n}") } else { n.into() } }

/// The text between the head and the card.
fn note(s: &App) -> Option<String> {
    Some(match &s.page {
        Page::Ask => match (s.but(), &s.facts) { (Some(t), _) => words(&t), (None, Some(f)) if !f.about.is_empty() => f.about.clone(), _ => return None },
        Page::Match(o) => match &o.but { Some(t) => words(t), None if o.again => { let t = s.title(); let n = ahead(&t); trf!("{t} isn't installed completely. Reinstall it?", "{n}安装不完整，是否重新安装？") } None => tr("A matching package was found. Install it?", "已自动为您找到适配的软件包，是否安装？").into() },
        _ => return None,
    })
}
/// How many lines that takes.
fn lines(s: &App, t: &str) -> f32 { s.measured.as_ref().filter(|m| m.0 == t).map_or(1.0, |m| m.1) }

pub fn measure(s: &App, p: &mut Painter, scale: f32) -> Option<(String, f32)> {
    if s.stage.is_some() { return None; }
    let t = note(s)?;
    if s.measured.as_ref().is_some_and(|m| m.0 == t) { return s.measured.clone(); }
    let k = grown(s);
    let mut e: El = col().child(text(t.clone(), 14.5 * k, [255; 4]).line(LINE * k).w_full().cut(Cut::Wrap(2)));
    e.layout(p, scale, [0.0, 0.0, WIDE * k, 999.0]);
    let n = (e.kids[0].rect[3] / (LINE * k)).round();
    Some((t, n))
}

/// Everything that takes keys, in order.
pub fn stops(s: &App) -> Vec<Act> {
    if s.stage.is_some() { return s.stage_stops(); }
    let mut v: Vec<Act> = facts(s).iter().enumerate().filter(|f| f.1.more.is_some()).map(|f| Act::Row(f.0)).filter(|r| s.open.is_none_or(|o| *r == Act::Row(o))).collect();
    v.extend(buttons(s).iter().filter(|b| b.3).map(|b| b.2));
    v
}
/// Label, whether it's the coloured one, what it does, and whether it can be pressed.
pub fn buttons(s: &App) -> Vec<(&'static str, bool, Act, bool)> {
    let leave = |t| (t, false, Act::Leave, true);
    let old = s.old.is_some() && matches!(s.page, Page::Match(_) | Page::Offline(_));
    old.then_some((tr("Open", "打开"), false, Act::Open, true)).into_iter().chain(match &s.page {
        Page::Ask | Page::Match(_) => if s.but().is_some() { vec![leave(tr("Close", "关闭"))] } else { vec![leave(tr("Cancel", "取消")), (s.verb(), true, Act::Main, s.ready())] },
        Page::Reading | Page::Search => vec![leave(tr("Cancel", "取消"))],
        Page::Nothing | Page::Bad(_) => vec![leave(tr("Close", "关闭"))],
        Page::Offline(_) => vec![leave(tr("Close", "关闭")), (tr("Retry", "重试"), true, Act::Again, true)],
        Page::Left => vec![leave(tr("Cancel", "取消")), (tr("Continue", "继续"), true, Act::Again, true)],
        Page::Work { safe, .. } => if *safe { vec![leave(tr("Cancel", "取消"))] } else { vec![] },
        Page::Done { open, bad, .. } => bad.then_some((tr("View log", "查看日志"), false, Act::Log, true)).into_iter().chain([leave(tr("Close", "关闭"))]).chain(open.is_some().then_some((tr("Open", "打开"), true, Act::Main, true))).collect(),
        Page::Failed(Why::NoAgent | Why::Pacman(Trouble::Locked)) => vec![leave(tr("Close", "关闭")), (tr("Retry", "重试"), true, Act::Again, true)],
        Page::Failed(Why::Changed) => vec![leave(tr("Close", "关闭"))],
        Page::Failed(Why::Pacman(Trouble::Offline | Trouble::Server)) => vec![(tr("View log", "查看日志"), false, Act::Log, true), leave(tr("Close", "关闭")), (tr("Retry", "重试"), true, Act::Again, true)],
        Page::Failed(_) => vec![(tr("View log", "查看日志"), false, Act::Log, true), leave(tr("Close", "关闭"))],
    }).collect()
}

pub fn at_work(d: Option<&Doing>, since: Duration) -> String {
    let long = |t: u64| if t < 60 { trf!("{t} s", "{t} 秒") } else if t < 3600 { trf!("{} min {} s", "{} 分 {} 秒", t / 60, t % 60) } else { trf!("{} h {} min", "{} 小时 {} 分", t / 3600, t / 60 % 60) };
    match d {
        None | Some(Doing::Prepare) => tr("Preparing", "准备中").into(),
        Some(Doing::Wait) => tr("Waiting for another installation", "等待其他安装完成").into(),
        Some(Doing::Clean) => tr("Cleaning up", "正在清理").into(),
        Some(Doing::Build) => trf!("Building · {}", "正在构建\u{3000}已用 {}", long(since.as_secs())),
        Some(Doing::Install) => tr("Writing files", "正在写入").into(),
        Some(Doing::Load(have, all, speed)) => {
            let mut v = vec![tr("Downloading", "正在下载").to_owned()];
            if *speed > 0 {
                v.push(format!("{}/s", human_size(*speed)));
                // Only once it's worth knowing.
                if let Some(n) = all { let t = n.saturating_sub(*have) / speed; if t >= 5 { v.push(if t < 60 { trf!("{t} s left", "剩余 {t} 秒") } else if t < 3600 { trf!("{} min left", "剩余 {} 分钟", t.div_ceil(60)) } else { trf!("{} h left", "剩余 {} 小时", t / 3600) }); } }
            }
            v.join(tr(" · ", "\u{3000}"))
        }
    }
}

/// What a page has in its middle, if that's all there is.
pub struct Plain { pub face: Face, pub title: String, pub note: String, /** One of them is a file's name. */ pub file: bool }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Face { /** The icon alone. */ Large, /** With the last lines of the log under it. */ Lines, /** The same, and how far it is around it. */ Ring, /** That without the lines. */ Low, Sign }

/// What pages are made of.
pub struct Pen<'a> { pub s: &'a App, pub l: &'a Look, pub k: f32 }
impl<'a> Pen<'a> {
    pub fn new(s: &'a App, l: &'a Look) -> Self { Pen { s, l, k: grown(s) } }
    /// `w` points wide, just there.
    pub fn on(&self, e: El, x: f32, y: f32, w: f32) -> El { e.w(w * self.k).pin(Some(x * self.k), Some(y * self.k), None, None) }
    fn text(&self, t: impl Into<String>, size: f32, c: Color) -> El { text(t, size * self.k, c).line(LINE * self.k) }
    pub fn big(&self, t: impl Into<String>) -> El { self.text(t, 17.0, self.l.ink).bold().line(25.0 * self.k).w_full().cut(Cut::End) }
    fn plain(&self, t: impl Into<String>) -> El { self.text(t, 14.5, self.l.ink) }
    pub fn small(&self, t: impl Into<String>) -> El { self.text(t, 14.0, self.l.dim).w_full().cut(Cut::End) }
    fn icon(&self, x: f32, y: f32, size: f32) -> El { let k = self.k; picture(self.s.own_face(size * k), size * k, self.l.ink).pin(Some(x * k), Some(y * k), None, None) }
    fn sign(&self, x: f32, y: f32, size: f32) -> El { let k = self.k; picture(warn::sign(self.s.scale.get(), size * k), size * k, self.l.ink).h(size * warn::HIGH * k).pin(Some(x * k), Some(y * k), None, None) }
    /// Around what the keys are on.
    pub fn focus(&self, r: f32, off: f32) -> El { let k = self.k; el().pin(Some(-off * k), Some(-off * k), Some(-off * k), Some(-off * k)).radius((r + off) * k).ring(self.l.ring, 2.0 * k) }
    fn focused(&self, e: El, act: Act, r: f32) -> El { if self.s.at == Some(act) { e.child(self.focus(r, 3.0)) } else { e } }

    /// Everything of a page like that but its buttons.
    pub fn middle(&self, v: El, p: Plain) -> El {
        let k = self.k;
        let mid = |w: f32| (SIZE.0 - w) / 2.0;
        let down = if p.face == Face::Low { 30.0 } else { 0.0 };
        let (v, y) = match p.face {
            Face::Large => (v.child(self.icon(mid(LARGE), 40.0, LARGE)), 184.0),
            Face::Sign => (v.child(self.sign(mid(92.0), 66.0, 92.0)), 168.0),
            _ => (v.child(self.icon(mid(SMALL), 43.0 + down, SMALL)), 134.0 + down),
        };
        let v = if let Face::Ring | Face::Low = p.face { v.child(picture(self.s.moving.clone(), RING * k, self.l.ink).key("ring").pin(Some(mid(RING) * k), Some((22.0 + down) * k), None, None)) } else { v };
        let v = if let Face::Ring | Face::Lines = p.face { v.child(self.log()) } else { v };
        let v = v.child(self.on(self.big(p.title).text_center().cut(if p.file && p.note.is_empty() { Cut::Middle } else { Cut::End }), PAD, y, WIDE));
        if p.note.is_empty() { v } else { v.child(self.on(self.small(p.note).text_center().cut(if p.file { Cut::Middle } else { Cut::Wrap(2) }), PAD, y + 25.0, WIDE)) }
    }
    /// What pacman or makepkg said last, the newest at the bottom.
    fn log(&self) -> El {
        let (k, n) = (self.k, self.s.lines.len());
        let c = el().key("log").h(68.0 * k).radius(12.0 * k).fill(self.l.card);
        let (off, shown) = self.s.rise();
        self.on(c.children(self.s.lines.iter().enumerate().map(|(i, t)| {
            let last = i + 1 == n;
            let e = text(t.clone(), 12.0 * k, if last { self.l.ink } else { self.l.dim }).mono().line(18.0 * k).cut(Cut::End);
            let e = self.on(e, 14.0, 7.0 + 18.0 * (3 + i).saturating_sub(n) as f32 + if last { off } else { 0.0 }, WIDE - 28.0);
            if last { e.shown(shown) } else { e }
        })), PAD, 200.0, WIDE)
    }
    /// The label, whether it's the coloured one, what it does, and whether it can be pressed.
    pub fn buttons(&self, v: Vec<(&'static str, bool, Act, bool)>) -> El {
        let (l, k) = (self.l, self.k);
        row().h(BUTTON * k).gap(10.0 * k).center_x().pin(Some(0.0), None, Some(0.0), Some(PAD * k)).children(v.into_iter().map(|(label, main, act, on)| {
            let e = row().key(label).label(label).h(BUTTON * k).px(22.0 * k).center().radius(BUTTON / 2.0 * k).fill(if main { l.accent } else { l.soft }).child(self.text(label, 14.5, if main { l.on } else { l.ink }));
            self.focused(if on { e.hover(if main { a(l.on, 0.11) } else { l.over }).on_press(act) } else { e.shown(0.45) }, act, BUTTON / 2.0)
        }))
    }

    fn head(&self, v: El, sign: bool, title: String, note: String, cut: Cut) -> El {
        let v = if sign { v.child(self.sign(PAD, 31.0, 52.0)) } else { v.child(self.icon(PAD, PAD, FACE)) };
        let x = if sign { 92.0 } else { 100.0 };
        let y = if note.is_empty() { 41.5 } else { 31.0 };
        v.child(self.on(col().child(self.big(title)).children((!note.is_empty()).then(|| self.small(note).cut(cut))), x, y, SIZE.0 - PAD - x))
    }
    /// The text under it. Where what follows begins.
    fn note(&self, v: El, y: f32) -> (El, f32) {
        let Some(t) = note(self.s) else { return (v, y) };
        let n = lines(self.s, &t);
        (v.child(self.on(self.plain(t).h(n * LINE * self.k).cut(Cut::Wrap(2)), PAD, y, WIDE)), y + n * LINE + 10.0)
    }
    fn card(&self, y: f32) -> El { self.on(col().radius(12.0 * self.k).fill(self.l.card), PAD, y, WIDE) }
    fn rule(&self) -> El { row().w_full().px(14.0 * self.k).child(el().w_full().h(1.0).fill(self.l.soft)) }
    fn fact(&self, i: usize, f: &Fact, open: bool, h: f32) -> El {
        let (l, k) = (self.l, self.k);
        let mut r = row().w_full().h(h * k).px(14.0 * k).center_y().child(self.text(f.label, 14.5, l.dim)).child(el().grow(1.0)).child(self.text(f.value.clone(), 14.5, if f.warn { l.warn } else { l.ink }).pl(16.0 * k).cut(Cut::End));
        if f.more.is_some() { r = r.key(format!("row{i}")).label(f.label).radius(8.0 * k).hover(l.over).on_press(Act::Row(i)).child(self.text(if open { "⌄" } else { "›" }, 14.5, l.dim).pl(8.0 * k)); }
        self.focused(r, Act::Row(i), 8.0)
    }
    /// How high a row can be for `n` of them to fit in there.
    fn high(n: usize, y: f32) -> f32 { 29.0f32.min((END - y - n.saturating_sub(1) as f32) / n.max(1) as f32) }
}

fn plain(s: &App) -> Option<Plain> {
    let title = s.title();
    let file = || s.file_name.clone();
    let of = |face, title: String, note: String| Some(Plain { face, title, note, file: false });
    match &s.page {
        Page::Reading => Some(Plain { face: Face::Large, title: file(), note: String::new(), file: true }),
        Page::Bad(why) => Some(Plain { face: Face::Sign, title: why.clone(), note: file(), file: true }),
        Page::Nothing => Some(Plain { face: Face::Sign, title: tr("No matching package found", "没有找到适配的软件包").into(), note: file(), file: true }),
        Page::Offline(t) => of(Face::Sign, words(t), tr("Couldn't look for a matching package", "无法查找适配的软件包").into()),
        Page::Left => of(Face::Sign, words(&Trouble::Left), { let n = behind(&title); trf!("Install {title} anyway?", "是否仍要安装{n}？") }),
        Page::Work { doing, .. } => of(Face::Ring, installing(&title), at_work(doing.as_ref(), s.since.elapsed())),
        Page::Done { version, bad, .. } => of(Face::Large, installed(&title), if *bad { tr("Its install script failed", "安装后的脚本运行失败").into() } else { version.clone() }),
        Page::Failed(w) => of(if s.lines.is_empty() { Face::Large } else { Face::Lines }, failed(&title), why(w)),
        Page::Ask | Page::Search | Page::Match(_) => None,
    }
}

pub fn view(s: &App, l: &Look) -> El {
    let (p, k) = (Pen::new(s, l), grown(s));
    let mut v = col().w_full().h_full();
    // They're at hand once they're needed. Looking for one mustn't hold up the first frame.
    match &s.page { Page::Ask | Page::Match(_) => { s.face(SMALL * k); } Page::Work { .. } => { s.face(LARGE * k); } Page::Search if s.is_seen() => { s.face(CARD * k); } _ => {} }
    if let Some(m) = plain(s) { return p.middle(v, m).child(p.buttons(buttons(s))); }
    let facts = facts(s);
    v = match (&s.page, &s.facts) {
        (Page::Ask, f) => {
            let (title, name, new) = (s.title(), f.as_ref().map_or("", |f| &f.name), f.as_ref().map_or("", |f| &f.version));
            let n = match s.have() { Some(old) if old != new => format!("{old} → {new}"), _ => new.to_owned() };
            let n = if name == title { n } else { format!("{name} {n}").trim_end().to_owned() };
            p.head(v, false, title, n, Cut::End)
        }
        _ => p.head(v, true, tr("This package isn't supported", "不支持此安装包").into(), s.file_name.clone(), Cut::Middle),
    };
    if let Some(i) = s.open && let Some(f) = facts.get(i) {
        // All of the room there is, under the row it belongs to.
        let mono = f.label == tr("Install script", "安装脚本");
        let all = f.more.as_deref().unwrap_or("").lines().map(|t| if mono { text(t, 12.0 * k, l.ink).mono().line(18.0 * k) } else { p.plain(t) }.w_full().cut(Cut::Wrap(20)));
        let list = col().key("open").w_full().grow(1.0).px(14.0 * k).py(8.0 * k).scroll(s.scroll).children(all);
        v = v.child(p.card(UNDER).h((END - UNDER) * k).pt(5.0 * k).child(p.fact(i, f, true, 29.0)).child(p.rule()).child(list));
    } else {
        v = match &s.page {
            Page::Ask => {
                let (v, y) = p.note(v, UNDER);
                let mut c = p.card(y).py(5.0 * k);
                for (i, f) in facts.iter().enumerate() { if i > 0 { c = c.child(p.rule()); } c = c.child(p.fact(i, f, false, Pen::high(facts.len(), y + 10.0))); }
                v.child(c)
            }
            Page::Match(o) => {
                let (v, y) = p.note(v, UNDER + 4.0);
                let t = col().grow(1.0).child(p.plain(s.title()).bold().w_full().cut(Cut::End)).child(p.small([&o.name, &o.version].map(String::as_str).join(" ").trim_end().to_owned() + " • " + &o.from));
                let mut c = p.card(y).child(row().w_full().h(66.0 * k).px(14.0 * k).gap(14.0 * k).center_y().child(picture(s.face(CARD * k), CARD * k, l.ink)).child(t)).pb(if facts.is_empty() { 0.0 } else { 5.0 * k });
                for (i, f) in facts.iter().enumerate() { c = c.child(p.rule()).child(p.fact(i, f, false, 29.0)); }
                v.child(c)
            }
            _ => v.child(picture(s.moving.clone(), SIZE.0 * k, l.ink).key("strip").h(Strip::HIGH * k).pin(Some(0.0), Some(100.0 * k), None, None)).child(p.on(p.plain(tr("Looking for a matching package…", "正在查找适配的软件包…")).text_center(), PAD, 214.0, WIDE)),
        };
    }
    v.child(p.buttons(buttons(s)))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::find::Offer;
    use crate::formats::{Facts, Kind};
    use qingqi::theme::Theme;
    use std::sync::{Arc, Mutex, mpsc};

    pub fn theme(font: f32) -> Theme {
        let v = [0.5, 0.5, 0.5, 1.0];
        Theme { airy: true, chrome: v, view: v, text: v, accent: v, accent_text: v, menu: v, border: v, selected: v, icon_theme: "none".into(), font: "Noto Sans CJK SC".into(), font_size: font }
    }
    pub fn opened(font: f32, path: &str, link: Option<Option<crate::flat::Ref>>) -> App {
        App::new(theme(font), (crate::drawing("--pictures", |_| {}), crate::drawing("--icon", |_| {})), qingqi::window::Waker::idle(), path.into(), { let (a, b) = mpsc::channel(); (b, a) }, (None, link), Arc::default(), std::time::Instant::now())
    }
    pub fn app(font: f32) -> App {
        let mut s = opened(font, &format!("/x/{}.rpm", "a-very-long-name-".repeat(9)), None);
        s.facts = Some(Facts { kind: Kind::Arch, name: "a-very-long-name-".repeat(6), marks: vec![], version: "1:2.3.4-5".into(), arch: "x86_64".into(), about: "说明很长".repeat(30), url: String::new(), by: vec![], size: 5 << 30, depends: vec![], conflicts: vec![], provides: vec![], script: "post_install() {\n  true\n}\n".repeat(40) });
        s.needs = (0..40).map(|i| format!("lib-number-{i}")).collect();
        s.sign = Some(Sign::By("Somebody With A Very Long Name Indeed, Who Signs Everything There Is".into()));
        s
    }
    pub fn pages() -> Vec<(&'static str, Page, Option<usize>)> {
        let offer = |but: Option<Trouble>, needs: usize| Page::Match(Box::new(Offer { title: Some("很长的名字".repeat(12)), name: "a-very-long-name-".repeat(6), version: "1.2.3-4".into(), from: "extra".into(), targets: vec![], plan: crate::pacman::Plan { items: (0..needs).map(|i| crate::check::Item { repo: "extra".into(), name: format!("lib-number-{i}"), version: "1".into() }).collect(), ..Default::default() }, recipes: vec![], makers: vec![], near: vec![], but, again: false, built: Arc::new(Mutex::new(vec![])), flat: None }));
        let work = |doing, safe| Page::Work { doing: Some(doing), part: 0.5, safe };
        vec![
            ("reading", Page::Reading, None), ("ask", Page::Ask, None), ("from Flathub", Page::Ask, None), ("from Flathub, not known yet", Page::Ask, None), ("a script", Page::Ask, Some(2)), ("needs", Page::Ask, Some(1)), ("search", Page::Search, None), ("match", offer(None, 0), None), ("match with more", offer(None, 30), None), ("but", offer(Some(Trouble::Breaks((0..9).map(|i| format!("program-{i}")).collect())), 0), None),
            ("nothing", Page::Nothing, None), ("offline", Page::Offline(Trouble::Offline), None), ("server", Page::Offline(Trouble::Server), None), ("bad", Page::Bad("安装包与签名不符，可能已损坏".into()), None), ("left", Page::Left, None),
            ("load", work(Doing::Load(1, Some(9 << 40), 1 << 20), true), None), ("build", work(Doing::Build, true), None), ("write", work(Doing::Install, false), None), ("done", Page::Done { version: "1.2.3-4".into(), open: Some("/x".into()), bad: false }, None), ("done, but", Page::Done { version: "1".into(), open: None, bad: true }, None),
            ("failed", Page::Failed(Why::Pacman(Trouble::Files(Some(format!("/usr/{}", "share/".repeat(40)))))), None), ("no agent", Page::Failed(Why::NoAgent), None),
        ]
    }
    /// What can be seen, but for the ring, which has the icon in it, and what a list has further down.
    fn leaves<'a>(e: &'a El, v: &mut Vec<&'a El>) { if e.key == "open" { return; } if e.text.is_some() || e.pic.as_ref().is_some_and(|_| e.rect[2] < 400.0) { v.push(e); } e.kids.iter().for_each(|k| leaves(k, v)); }
    #[test]
    fn every_page_has_the_same_size_and_room() {
        let mut p = Painter::new("Noto Sans CJK SC");
        for font in [10.0, 14.667, 22.0, 30.0] {
            let mut s = app(font);
            let k = (font / 14.667f32).max(1.0);
            let dot = std::rc::Rc::new(qingqi::paint::Pixels::apart(1, 1, 1, vec![9; 4]));
            for (name, page, open) in pages() { for scale in [1.0, 1.5] { for log in [0, 1, 3] {
                (s.open, s.lines) = (open, (0..log).map(|i| format!("  -> 第 {i} 行 {}", "long ".repeat(60))).collect());
                s.page = match &page { Page::Work { doing, part, safe } => Page::Work { doing: doing.clone(), part: *part, safe: *safe }, Page::Match(o) => Page::Match(o.clone()), Page::Done { version, open, bad } => Page::Done { version: version.clone(), open: open.clone(), bad: *bad }, Page::Failed(w) => Page::Failed(w.clone()), Page::Offline(t) => Page::Offline(t.clone()), Page::Bad(t) => Page::Bad(t.clone()), Page::Reading => Page::Reading, Page::Ask => Page::Ask, Page::Search => Page::Search, Page::Nothing => Page::Nothing, Page::Left => Page::Left };
                s.moving = Some(dot.clone());
                let flat = name.starts_with("from Flathub");
                s.facts.as_mut().unwrap().kind = if flat { Kind::Flat } else { Kind::Arch };
                s.flat = (name == "from Flathub").then(|| if let Page::Match(mut o) = pages().into_iter().find(|p| p.0 == "match").unwrap().1 { (o.flat, o.from) = (Some(crate::flat::tests::take()), "Flathub • mirrors.with-a-long-name.example.edu.cn".into()); o } else { unreachable!() });
                assert_eq!(size(&s), (500.0 * k, 340.0 * k), "{name}");
                p.begin(900.0, 900.0);
                s.measured = measure(&s, &mut p, scale);
                let mut t = view(&s, &crate::look::look(&s.theme));
                t.layout(&mut p, scale, [0.0, 0.0, 500.0 * k, 340.0 * k]);
                let mut v = vec![];
                leaves(&t, &mut v);
                let bar = t.kids.last().unwrap();
                // Cards and what scrolls in them end above the buttons.
                for e in &t.kids[..t.kids.len() - 1] { assert!(e.rect[1] + e.rect[3] <= 274.1 * k, "{name}: {:?}", e.rect); }
                assert!((bar.rect[1] / k - 280.0).abs() < 0.01 && (bar.rect[3] / k - 36.0).abs() < 0.01, "{name}: {:?}", bar.rect);
                let what = |e: &El| e.text.as_ref().map_or("a picture".to_owned(), |t| t.text.chars().take(20).collect());
                for (i, a) in v.iter().enumerate() {
                    let r = a.rect;
                    assert!(r[0] >= 0.0 && r[1] >= 20.0 * k && r[0] + r[2] <= 500.1 * k && r[1] + r[3] <= 316.1 * k, "{name}: {} {r:?}", what(a));
                    for b in &v[i + 1..] {
                        // The icon is inside the ring.
                        if a.pic.is_some() && b.pic.is_some() { continue; }
                        let o = b.rect;
                        let over = |i: usize| (r[i] + r[i + 2]).min(o[i] + o[i + 2]) - r[i].max(o[i]);
                        assert!(over(0) < 0.6 || over(1) < 0.6, "{name} at {font}, {log} lines: {} {r:?} and {} {o:?}", what(a), what(b));
                    }
                }
            } } }
        }
    }
    #[test]
    fn names_in_a_row() {
        let l = |s: &str| list(&s.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!([l("gtk3"), l("nss nspr gtk3"), l("libayatana-appindicator-glib-of-some-length")].map(|x| x.1), [None, None, None]);
        assert_eq!([l("nss nspr gtk3 cups").0, l("libayatana-appindicator ayatana-ido gtk3 cups").0, l("libayatana-appindicator libdbusmenu-gtk3").0], ["nss、nspr 等 4 个", "libayatana-appindicator 等 4 个", "libayatana-appindicator 等 2 个"]);
        assert_eq!(l("a b c d").1.unwrap(), "a\nb\nc\nd");
    }
    #[test]
    fn names_and_words() {
        assert_eq!([installed("微信"), installed("Google Chrome"), installing("QQ"), installing("微信")], ["微信已安装", "Google Chrome 已安装", "正在安装 QQ", "正在安装微信"]);
        let now = |d, t| at_work(Some(&d), Duration::from_secs(t));
        assert_eq!(now(Doing::Load(62 << 20, Some(100 << 20), 18 << 20), 9), "正在下载　18.0 MiB/s");
        assert_eq!(now(Doing::Load(1 << 20, Some(100 << 20), 1 << 20), 9), "正在下载　1.0 MiB/s　剩余 2 分钟");
        assert_eq!(now(Doing::Load(5, None, 0), 9), "正在下载");
        assert_eq!([0, 59, 60, 3661].map(|t| now(Doing::Build, t)), ["正在构建　已用 0 秒", "正在构建　已用 59 秒", "正在构建　已用 1 分 0 秒", "正在构建　已用 1 小时 1 分"]);
    }
}
