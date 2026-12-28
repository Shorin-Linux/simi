//! What each page looks like.

use bowu_core::human_size;
use bowu_core::theme::Rgba;
use bowu_ui::el::{Color, Cut, col, el, picture, row, text};
use bowu_ui::paint::Painter;

use crate::app::{Act, App, Page, Sign};
use crate::install::{Doing, Why};
use crate::pacman::Trouble;
use crate::warn;

pub type El = bowu_ui::el::El<Act>;

fn c(v: Rgba) -> Color { v.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8) }
fn a(c: Color, k: f32) -> Color { [c[0], c[1], c[2], (c[3] as f32 * k).round() as u8] }

struct Look { chrome: Color, card: Color, text: Color, dim: Color, accent: Color, accent_text: Color, rule: Color, field: Color, hover: Color, warn: Color, /** The font's size, which everything else goes by. */ u: f32 }
fn look(s: &App) -> Look {
    let t = &s.theme;
    let (text, dark) = (c(t.text), t.view[1] < 0.31);
    Look { chrome: c(t.chrome), card: c(t.view), text, dim: a(text, 0.6), accent: c(t.accent), accent_text: c(t.accent_text), rule: a(c(t.border), if t.airy { 1.0 } else { 0.6 }), field: a(text, if t.airy { 0.06 } else { 0.1 }), hover: a(text, if t.airy { 0.05 } else { 0.07 }), warn: if dark { [0xf0, 0xb4, 0x5c, 255] } else { [0xb0, 0x68, 0x08, 255] }, u: t.font_size }
}

const PAD: f32 = 24.0;
const GAP: f32 = 16.0;
pub const FACE: f32 = 60.0;
const BUTTON: f32 = 36.0;
impl Look {
    /// The mock-up's sizes at its own size of the text.
    fn k(&self) -> f32 { (self.u / 14.667).max(1.0) }
    fn wide(&self) -> f32 { 440.0 * self.k() }
    fn line(&self) -> f32 { self.u * 1.5 }
    fn row(&self) -> f32 { self.line() + 18.0 }
    /// The card with what was found, with this many rows under it.
    fn found(&self, rows: usize) -> f32 { self.line() * 2.0 + 28.0 + rows as f32 * (self.row() + 1.0) }
    fn t(&self, s: impl Into<String>) -> El { text(s, self.u, self.text).line(self.line()) }
    fn s(&self, s: impl Into<String>) -> El { text(s, self.u, self.dim).line(self.line()) }
}

/// A row of the card.
struct Fact { label: &'static str, value: String, warn: bool, /** All of it, if it doesn't fit. */ more: Option<String> }
fn facts(s: &App) -> Vec<Fact> {
    let mut v = vec![];
    let mut add = |label, value: String, warn, more| v.push(Fact { label, value, warn, more });
    // Also what's only needed for building it.
    if let Page::Match(o) = &s.page && o.but.is_none() {
        let needs = o.brings();
        if !needs.is_empty() { let (t, all) = list(&needs); add("依赖", t, false, all); }
    }
    let (Page::Ask, Some(f)) = (&s.page, &s.facts) else { return v };
    if f.size > 0 { add("占用空间", human_size(f.size), false, None); }
    // Not what's said above the card already.
    let needs = if let Some(Trouble::Needs(_) | Trouble::Old | Trouble::Aged) = s.but() { &[][..] } else { &s.needs };
    if !needs.is_empty() { let (t, all) = list(needs); add("依赖", t, false, all); }
    if !f.script.is_empty() { add("安装脚本", "以管理员身份运行".into(), false, Some(f.script.clone())); }
    let (value, warn) = match &s.sign { None => (String::new(), false), Some(Sign::Repo(r)) => (r.clone(), false), Some(Sign::By(n)) => (n.clone(), false), Some(Sign::Strange) => ("未知签名".into(), true), Some(Sign::Wrong | Sign::None) => ("没有签名".into(), true) };
    add("来源", value, warn, None);
    v
}
/// Names in one line, and all of them if that takes more.
fn list(v: &[String]) -> (String, Option<String>) {
    let long = |n: usize| v.iter().take(n).map(|s| s.chars().count() + 1).sum::<usize>() > if n < v.len() { 26 } else { 34 };
    if v.len() == 1 || v.len() <= 3 && !long(3) { return (v.join("、"), None); }
    (format!("{} 等 {} 个", v[..if long(2) { 1 } else { 2 }].join("、"), v.len()), Some(v.join("\n")))
}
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
        Trouble::Old => "请先更新系统".into(), Trouble::Aged => "此软件包版本过旧".into(), Trouble::Breaks(v) => format!("安装后 {} 将无法使用", v.join("、")), Trouble::Broken => "安装包已损坏".into(), Trouble::Needs(n) => format!("缺少依赖 {}", crate::versions::wish(n).0), Trouble::Conflict(v) if v.is_empty() => "与已安装的软件冲突".into(), Trouble::Conflict(v) => format!("与已安装的 {} 冲突", v.join("、")),
        Trouble::Offline => "网络连接失败".into(), Trouble::Server => "无法连接软件包服务器".into(), Trouble::Gone => "下载失败，软件包可能已过期".into(), Trouble::Locked => "正在进行另一项安装，请稍后再试".into(), Trouble::Left => "上次安装意外中断".into(), Trouble::Space => "磁盘空间不足".into(), Trouble::Files(None) => "与其他软件的文件冲突".into(), Trouble::Files(Some(p)) => format!("文件已存在：{p}"), Trouble::Write => "写入文件失败".into(), Trouble::Other(s) => format!("pacman：{s}"),
    }
}
pub fn why(w: &Why) -> String {
    match w {
        Why::Late => "下载失败，请先更新系统".into(), Why::NoAgent => "无法显示密码窗口".into(), Why::Changed => "软件包已有变化，请重新打开".into(), Why::Build => "构建失败".into(),
        // The log says it all.
        Why::Pacman(Trouble::Other(_)) => "pacman 出错".into(), Why::Pacman(t) => words(t),
    }
}
pub fn failed(title: &str) -> String { join(title, "安装失败") }
/// A Latin name keeps a little distance.
pub fn join(a: &str, b: &str) -> String { let latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_graphic()); format!("{a}{}{b}", if latin(a.chars().last()) || latin(b.chars().next()) && !a.is_empty() { " " } else { "" }) }

/// The text between the head and the card.
fn note(s: &App) -> Option<String> {
    Some(match &s.page {
        Page::Ask => match (s.but(), &s.facts) { (Some(t), _) => format!("{}。", words(&t)), (None, Some(f)) if !f.about.is_empty() => f.about.clone(), _ => return None },
        Page::Search => "正在查找适配的软件包…".into(),
        Page::Match(o) => match &o.but { Some(t) => format!("{}。", words(t)), None if o.again => join(&s.title(), "安装不完整，是否重新安装？"), None => "已自动为您找到适配的软件包，是否安装？".into() },
        Page::Nothing => "没有找到适配的软件包。".into(),
        Page::Offline(Trouble::Offline) => "网络连接失败，无法查找适配的软件包。".into(), Page::Offline(t) => format!("{}。", words(t)),
        _ => return None,
    })
}
/// How many lines that takes.
fn lines(s: &App, t: &str) -> f32 { s.measured.as_ref().filter(|m| m.0 == t).map_or(1.0, |m| m.1) }

pub fn measure(s: &App, p: &mut Painter, k: f32) -> Option<(String, f32)> {
    if s.stage.is_some() { return None; }
    let (l, t) = (look(s), note(s)?);
    if s.measured.as_ref().is_some_and(|m| m.0 == t) { return s.measured.clone(); }
    let mut e: El = col().child(l.t(t.clone()).w_full().cut(Cut::Wrap(2)));
    e.layout(p, k, [0.0, 0.0, l.wide() - PAD * 2.0, 999.0]);
    let n = (e.kids[0].rect[3] / l.line()).round();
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
fn buttons(s: &App) -> Vec<(&'static str, bool, Act, bool)> {
    let leave = |t| (t, false, Act::Leave, true);
    let old = s.old.is_some() && matches!(s.page, Page::Match(_) | Page::Offline(_));
    old.then_some(("打开", false, Act::Open, true)).into_iter().chain(match &s.page {
        Page::Ask | Page::Match(_) => if s.but().is_some() { vec![leave("关闭")] } else { vec![leave("取消"), (s.verb(), true, Act::Main, s.ready())] },
        Page::Reading | Page::Search => vec![leave("取消")],
        Page::Nothing | Page::Bad(_) => vec![leave("关闭")],
        Page::Offline(_) => vec![leave("关闭"), ("重试", true, Act::Again, true)],
        Page::Left => vec![leave("取消"), ("继续", true, Act::Again, true)],
        Page::Work { safe, .. } => if *safe { vec![leave("取消")] } else { vec![] },
        Page::Done { open, bad, .. } => bad.then_some(("查看日志", false, Act::Log, true)).into_iter().chain([leave("关闭")]).chain(open.is_some().then_some(("打开", true, Act::Main, true))).collect(),
        Page::Failed(Why::NoAgent | Why::Pacman(Trouble::Locked)) => vec![leave("关闭"), ("重试", true, Act::Again, true)],
        Page::Failed(Why::Changed) => vec![leave("关闭")],
        Page::Failed(Why::Pacman(Trouble::Offline | Trouble::Server)) => vec![("查看日志", false, Act::Log, true), leave("关闭"), ("重试", true, Act::Again, true)],
        Page::Failed(_) => vec![("查看日志", false, Act::Log, true), leave("关闭")],
    }).collect()
}

/// How large the window has to be for this page.
pub fn size(s: &App) -> (f32, f32) {
    if s.stage.is_some() { return s.stage_size(); }
    let l = look(s);
    let mut h = PAD * 2.0 + FACE + GAP + BUTTON;
    if let Some(t) = note(s) { h += GAP + lines(s, &t) * l.line(); }
    match &s.page {
        Page::Ask => { let n = facts(s).len() as f32; h += GAP + n * l.row() + 8.0 + (n - 1.0).max(0.0); }
        // As large as what's found may be, so that nothing has to move for it.
        Page::Reading | Page::Search => h = PAD * 2.0 + FACE + GAP * 3.0 + BUTTON + l.line() + l.found(1),
        Page::Match(_) => h += GAP + l.found(facts(s).len()),
        // The bar, which leaves its place behind.
        Page::Work { .. } | Page::Done { .. } | Page::Failed(_) | Page::Left => h += GAP + 6.0,
        _ => {}
    }
    (l.wide(), h)
}

fn head(s: &App, l: &Look) -> El {
    let sign = match &s.page { Page::Search | Page::Match(_) | Page::Nothing | Page::Offline(_) | Page::Bad(_) | Page::Left => true, _ => false };
    let title = s.title();
    let (big, small, cut) = match &s.page {
        Page::Reading => (s.file_name.clone(), String::new(), Cut::Middle),
        Page::Bad(why) => (why.clone(), s.file_name.clone(), Cut::Middle),
        Page::Search | Page::Match(_) | Page::Nothing | Page::Offline(_) => ("不支持此安装包".into(), s.file_name.clone(), Cut::Middle),
        Page::Ask => {
            let f = s.facts.as_ref();
            let (name, new) = f.map_or(("", ""), |f| (&f.name, &f.version));
            let v = match s.have() { Some(old) if old != new => format!("{old} → {new}"), _ => new.to_owned() };
            (title.clone(), if name == title { v } else { format!("{name} {v}") }, Cut::End)
        }
        Page::Work { doing, .. } => (join("正在安装", &title), at_work(doing.as_ref()), Cut::End),
        Page::Done { version, bad, .. } => (join(&title, "已安装"), if *bad { "安装后的脚本运行失败".into() } else { version.clone() }, Cut::End),
        Page::Left => (words(&Trouble::Left), format!("{}？", join("是否仍要安装", &title)), Cut::End),
        Page::Failed(w) => (failed(&title), why(w), Cut::Wrap(2)),
    };
    let icon = if sign { warn::sign(s.scale.get(), 52.0 * l.k()) } else { s.face(FACE) };
    let icon = if sign { row().size(FACE, FACE).center().child(picture(icon, 52.0, l.text)) } else { picture(icon, FACE, l.text) };
    let mut t = col().grow(1.0).child(text(big, l.u * 1.24, l.text).bold().line(l.u * 1.7).w_full().cut(if matches!(s.page, Page::Bad(_)) { Cut::Wrap(2) } else { cut }));
    if !small.is_empty() { t = t.child(l.s(small).w_full().cut(cut)); }
    row().w_full().h(FACE).gap(GAP).center_y().child(icon).child(t)
}
pub fn at_work(d: Option<&Doing>) -> String {
    match d {
        None | Some(Doing::Prepare) => "准备中".into(),
        Some(Doing::Wait) => "等待其他安装完成".into(),
        Some(Doing::Clean) => "正在清理".into(),
        Some(Doing::Build) => "正在构建".into(),
        Some(Doing::Install) => "正在写入".into(),
        Some(Doing::Load(have, all, speed)) => {
            let mut v = vec![match all { Some(n) => format!("下载 {}%", (*have as f64 / (*n).max(1) as f64 * 100.0).min(100.0) as u32), None => format!("下载 {}", human_size(*have)) }];
            if *speed > 0 {
                v.push(format!("{}/s", human_size(*speed)));
                // Only once it's worth knowing.
                if let Some(n) = all { let t = n.saturating_sub(*have) / speed; if t >= 5 { v.push(if t < 60 { format!("剩余 {t} 秒") } else if t < 3600 { format!("剩余 {} 分钟", t.div_ceil(60)) } else { format!("剩余 {} 小时", t / 3600) }); } }
            }
            v.join("\u{3000}")
        }
    }
}

pub fn view(s: &App) -> El {
    let l = look(s);
    let ring = |e: El, act: Act, r: f32| if s.at == Some(act) { e.child(el().pin(Some(-4.0), Some(-4.0), Some(-4.0), Some(-4.0)).radius(r + 4.0).ring(l.accent, 2.0)) } else { e };
    let mut v = col().w_full().h_full().padding(PAD).gap(GAP).fill(l.chrome).child(head(s, &l));
    let facts = facts(s);
    if let Some(i) = s.open && let Some(f) = facts.get(i) {
        // All of the room there is, under the row it belongs to.
        let mono = f.label == "安装脚本";
        let lines = f.more.as_deref().unwrap_or("").lines().map(|t| { let t = if mono { text(t, l.u * 0.86, l.text).mono() } else { text(t, l.u, l.text) }; t.w_full().cut(Cut::Wrap(20)) });
        let list = col().key("open").w_full().grow(1.0).px(15.0).py(10.0).gap(2.0).scroll(s.scroll).children(lines);
        v = v.child(card(&l).grow(1.0).child(ring(fact(&l, i, f, true), Act::Row(i), 7.0)).child(el().w_full().h(1.0).fill(l.rule)).child(list));
    } else {
        if let Some(t) = note(s) { let but = matches!(&s.page, Page::Ask) && s.but().is_some(); v = v.child(l.t(t.clone()).w_full().h(lines(s, &t) * l.line()).cut(Cut::Wrap(2)).key(if but { "but" } else { "" })); }
        match &s.page {
            Page::Ask => {
                let mut c = card(&l).py(4.0);
                for (i, f) in facts.iter().enumerate() { if i > 0 { c = c.child(row().w_full().px(15.0).child(el().w_full().h(1.0).fill(l.rule))); } c = c.child(ring(fact(&l, i, f, false), Act::Row(i), 7.0)); }
                v = v.child(c);
            }
            Page::Match(o) => {
                // It's larger on the next page, and shouldn't be missing there at first.
                s.face(FACE);
                let t = col().grow(1.0).child(l.t(s.title()).bold().w_full().cut(Cut::End)).child(l.s(format!("{} {} · {}", o.name, o.version, o.from)).w_full().cut(Cut::End));
                // It takes the place a row was kept for.
                let mut c = card(&l).h(l.found(facts.len()) + (s.tall - size(s).1).clamp(0.0, l.row() + 1.0)).child(row().w_full().grow(1.0).px(15.0).py(14.0).gap(13.0).center_y().child(picture(s.face(40.0), 40.0, l.text)).child(t));
                for (i, f) in facts.iter().enumerate() { c = c.child(row().w_full().px(15.0).child(el().w_full().h(1.0).fill(l.rule))).child(ring(fact(&l, i, f, false), Act::Row(i), 7.0)); }
                v = v.child(c);
            }
            Page::Work { part, .. } => {
                let w = l.wide() - PAD * 2.0;
                let bar = row().w_full().h(6.0).radius(3.0).fill(l.field).child(el().size((w * part.clamp(0.0, 1.0)).max(6.0), 6.0).radius(3.0).fill(l.accent));
                v = v.child(col().w_full().grow(1.0).child(el().grow(1.0)).child(bar).child(el().grow(1.0)));
            }
            _ => {}
        }
    }
    let push = |(label, main, act, on): (&'static str, bool, Act, bool)| {
        let e = row().key(label).label(label).h(BUTTON).px(24.0).center().radius(10.0).fill(if main { l.accent } else { l.field }).child(text(label, l.u, if main { l.accent_text } else { l.text }));
        let e = if on { e.hover(if main { a(l.card, 0.15) } else { l.hover }).on_press(act) } else { e.shown(0.45) };
        ring(e, act, 10.0)
    };
    let last = row().w_full().h(BUTTON).gap(10.0).child(el().grow(1.0)).children(buttons(s).into_iter().map(push));
    // At the bottom, however much is above.
    v.child(if s.open.is_some() || matches!(s.page, Page::Work { .. }) { last } else { col().w_full().grow(1.0).child(el().grow(1.0)).child(last) })
}
fn card(l: &Look) -> El { col().w_full().radius(11.0).fill(l.card).border(l.rule) }
fn fact(l: &Look, i: usize, f: &Fact, open: bool) -> El {
    let mut r = row().w_full().h(l.row()).px(15.0).gap(GAP).center_y().child(l.s(f.label)).child(el().grow(1.0));
    let v = text(f.value.clone(), l.u, if f.warn { l.warn } else { l.text }).cut(Cut::End);
    r = r.child(v);
    if f.more.is_some() { r = r.key(format!("row{i}")).label(f.label).radius(7.0).hover(l.hover).on_press(Act::Row(i)).child(text(if open { "⌄" } else { "›" }, l.u * 1.2, l.dim)); }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_in_a_row() {
        let l = |s: &str| list(&s.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert_eq!([l("gtk3"), l("nss nspr gtk3"), l("libayatana-appindicator-glib-of-some-length")].map(|x| x.1), [None, None, None]);
        assert_eq!([l("nss nspr gtk3 cups").0, l("libayatana-appindicator ayatana-ido gtk3 cups").0, l("libayatana-appindicator libdbusmenu-gtk3").0], ["nss、nspr 等 4 个", "libayatana-appindicator 等 4 个", "libayatana-appindicator 等 2 个"]);
        assert_eq!(l("a b c d").1.unwrap(), "a\nb\nc\nd");
    }
    #[test]
    fn names_and_words() {
        assert_eq!([join("微信", "已安装"), join("Google Chrome", "已安装"), join("正在安装", "QQ"), join("正在安装", "微信")], ["微信已安装", "Google Chrome 已安装", "正在安装 QQ", "正在安装微信"]);
        assert_eq!(at_work(Some(&Doing::Load(62 << 20, Some(100 << 20), 18 << 20))), "下载 62%　18.0 MiB/s");
        assert_eq!(at_work(Some(&Doing::Load(1 << 20, Some(100 << 20), 1 << 20))), "下载 1%　1.0 MiB/s　剩余 2 分钟");
        assert_eq!(at_work(Some(&Doing::Load(5, None, 0))), "下载 5 B");
    }
}
