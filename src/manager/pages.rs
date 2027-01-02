//! What there's to see of the jobs: how far one is, what's asked before it, why it failed, and the list of all of them.

use qingqi::{count, lang::tr, trf};
use qingqi::el::{Cut, col, el, picture, row, text};
use qingqi::paint::Painter;
use qingqi::widgets;

use super::pics::Icon;
use super::review::{Kind, Level, Verdict};
use super::signs::Sign;
use super::state::{self, Act, Manager, Strip};
use super::tasks::{At, Decide, Found, Runs, Said, Task, What};
use super::tone::Tone;
use super::view::{ASK, El, HEAD, Kindly, LINE, Rect, SAFE, alarm, danger, ends, face, facts, files, flat, flat_off, lit, said, scroll_bar, side_buttons, sign, small, t, title, turning};
use crate::aur::Odd;
use crate::spare::Spare;

/// How wide the line around the icon is, and how much smaller that is meanwhile.
const RING: f32 = 3.5;
const BUSY: f32 = 0.72;
/// How far the ring is outside of the icon, and in a line of the list.
const OUT: f32 = 5.0;
pub const NEAR: f32 = 3.0;
/// The icon in the middle, and what's above it.
const LARGE: (f32, f32) = (84.0, 20.0);
/// The last lines of the log: how high they are together at least, how high one is, and what's above and below them.
const LOG: (f32, f32, f32) = (76.0, 19.8, 8.0);
/// What's between the parts of the details, and how high the buttons are.
const GAP: f32 = 14.0;
const ENDS: f32 = 38.0;
/// The list of jobs: how wide it is, how far from the top and from the right, how high one is, what's around them, and what's left free below it.
const PANEL: (f32, f32, f32) = (340.0, 50.0, 10.0);
const ONE: f32 = 54.0;
const SMALL_ICON: f32 = 32.0;
const PAD: f32 = 6.0;
const FREE: f32 = 66.0;
/// So many of those that go along are named at first.
const FEW: usize = 4;
/// What a dialog has besides a text that may be long.
const REST: f32 = 200.0;

/// The icon with the ring around it, `part` of that filled. `i` is none for what's in no list.
pub fn busy(s: &Manager, l: &Tone, i: Option<u32>, size: f32, line: f32, out: f32, part: f32) -> El {
    let (small, r) = (size * BUSY, size + out * 2.0);
    // Until it's there in the new size it's the other one, only smaller.
    let own = match i { Some(i) if matches!(s.pics.of(&s.stock, i, small), Icon::Coming) && let Icon::Here(p) = s.pics.of(&s.stock, i, size) => picture(Some(p), small, [255; 4]), Some(i) => face(s, l, i, small, line), None => cube(s, l, small, line) };
    row().size(size, size).center().child(own).child(picture(Some(s.ui.ring(&s.pics, r, RING, part, l.accent, l.full)), r, [255; 4]).pin(Some(-out), Some(-out), None, None))
}
fn cube(s: &Manager, l: &Tone, size: f32, line: f32) -> El { row().size(size, size).center().child(picture(Some(s.pics.sign(Sign::Cube, size * 0.8, line)), size * 0.8, l.mute)) }
/// The icon of what a job is for.
fn icon(s: &Manager, l: &Tone, t: &Task, size: f32) -> El {
    let i = whose(s, t).0;
    if t.is_on() { busy(s, l, i, size, 1.1, OUT, t.part) } else { i.map_or_else(|| cube(s, l, size, 1.1), |i| face(s, l, i, size, 1.1)) }
}

/// What a job is about: all of what it's for, unless the details are just about one of those.
fn whose(s: &Manager, t: &Task) -> (Option<u32>, String) {
    match s.now().filter(|i| s.loose.is_none() && t.more.iter().any(|m| m == s.stock.name(*i))) { Some(i) => (Some(i), s.stock.title(i).to_owned()), None => (s.stock.find(t.name.0, &t.name.1).or_else(|| if let [one] = &t.more[..] { s.stock.find(false, one) } else { None }), t.title.clone()) }
}

/// What the details show instead of the program, if there's something.
pub fn page(s: &Manager, p: &mut Painter, k: f32, l: &Tone, r: Rect) -> Option<El> {
    let e = col().key("side").label(tr("Details", "介绍")).padding(16.0).gap(GAP).radius(14.0).fill(l.card).scroll(s.ui.side.at).on_press(Act::Nothing);
    // The buttons are at the bottom, or below everything if there's more than fits.
    let mut foot = |e: El, log: &[String], act: Vec<El>| {
        let room = r[3] - e.high(p, k, r[2]) - GAP;
        let ends = |act| row().w_full().h(ENDS).gap(8.0).children(act);
        if log.is_empty() { return e.child(col().w_full().child(el().h((room - ENDS).max(4.0))).child(ends(act))); }
        // The log takes all that's left.
        let high = if act.is_empty() { room } else { room - GAP - ENDS };
        e.child(lines(l, log, high.max(LOG.0))).children((!act.is_empty()).then(|| ends(act)))
    };
    let act = side_buttons(s, l);
    if let Some(t) = s.shown_task() {
        return Some(match &t.at {
            At::Ask(go) => {
                let i = s.stock.find(t.name.0, &t.name.1);
                let old = go.iter().map(|g| format!("{} {}", g.name, g.version)).collect::<Vec<_>>().join("\n");
                let e = e.child(head(i.map_or_else(|| cube(s, l, 56.0, 1.1), |i| face(s, l, i, 56.0, 1.1)), l, t.what.asked(&t.title), String::new())).child(facts(l, vec![(tr("Replaces", "替换"), said(old, l.ink))]));
                foot(e, &[], act)
            }
            At::Review(_) => foot(e.child(name(s, l, t)).child(row().gap(8.0).center_y().child(turning(s, l)).child(self::t(tr("Reviewing", "正在审查"), l.mute).line(LINE))), &[], act),
            At::Decide(d) => foot(decide(s, l, e, t, d), &[], act),
            At::Failed(w) => foot(middle(s, l, e, t, t.what.failed_with(&whose(s, t).1), crate::view::why(w)), &t.lines, act),
            _ => foot(middle(s, l, e, t, if t.has_begun() { t.what.doing_with(&whose(s, t).1) } else { whose(s, t).1 }, t.phase(false)), &t.lines, act),
        });
    }
    None
}
/// What's said about the recipes a program takes, before one of them is built.
fn decide(s: &Manager, l: &Tone, e: El, k: &Task, d: &Decide) -> El {
    let e = e.child(name(s, l, k));
    let mut v = vec![];
    let words = match d.said.first() { Some((_, true, Said::Unsafe(n, why))) => Some(danger(l, *n, why)), Some((_, true, Said::Judged(j))) if !j.says.is_empty() => Some(t(&*j.says, l.ink).line(LINE).cut(Cut::Wrap(8)).w_full()), _ => None };
    let level = |v: Level| match v { Level::Low => (tr("Low risk", "低风险"), l.green), Level::Medium => (tr("Medium risk", "中风险"), l.amber), Level::High => (tr("High risk", "高风险"), l.red) };
    for (name, own, x) in &d.said {
        match (own, x) {
            (true, Said::Unsafe(..)) => {}
            (true, Said::Nobody) => v.push((SAFE.get(), said(tr("Not reviewed", "未审查"), l.amber))),
            (true, Said::Failed(why)) => v.push((tr("AI review", "AI 审查"), said(trf!("Review failed\n{why}", "审查失败\n{why}"), l.amber))),
            (true, Said::Judged(j)) => { let (n, c) = level(j.level); v.push((tr("AI review", "AI 审查"), said(n, c))); v.extend(found(l, j)); }
            (false, Said::Nobody) => v.push((tr("Dependency", "依赖"), said(trf!("{name}\nNot reviewed", "{name}\n未审查"), l.amber))),
            (false, Said::Failed(why)) => v.push((tr("Dependency", "依赖"), said(trf!("{name}\nReview failed\n{why}", "{name}\n审查失败\n{why}"), l.amber))),
            (false, Said::Unsafe(n, why)) => v.push((tr("Dependency", "依赖"), said(trf!("{name}\nUnsafe, danger level {n}\n{why}", "{name}\n不安全，危险等级 {n}\n{why}"), l.red))),
            // Only what an attack would have is worth a line there.
            (false, Said::Judged(j)) => { let (n, c) = level(j.level); v.push((tr("Dependency", "依赖"), said(std::iter::once(format!("{name}\n{n}")).chain(j.found.iter().filter(|f| f.0 <= Kind::Odd).map(|f| f.1.clone())).collect::<Vec<_>>().join("\n"), c))); }
        }
    }
    for (n, w) in [(tr("Also replaces", "额外替换"), pick(&d.odd, |o| if let Odd::Replaces(n) = o { Some(n) } else { None })), (tr("Also provides", "额外提供"), pick(&d.odd, |o| if let Odd::Provides(n) = o { Some(n) } else { None })), (tr("Extra scripts", "额外脚本"), pick(&d.odd, |o| if let Odd::Script(n, _) = o { Some(n) } else { None }))] { if !w.is_empty() { v.push((n, said(w, l.amber))); } }
    if !d.go.is_empty() { v.push((tr("Replaces", "替换"), said(d.go.iter().map(|g| format!("{} {}", g.name, g.version)).collect::<Vec<_>>().join("\n"), l.ink))); }
    v.push(files(l));
    let bad = match d.said.first() { Some((_, true, Said::Judged(j))) => [(Kind::Bad, tr("Dangerous content", "危险内容"), l.red), (Kind::Odd, tr("Suspicious content", "可疑内容"), l.amber)].into_iter().filter_map(|(k, n, c)| Some(alarm(l, n, &all(j, k)?, c))).collect(), _ => vec![] };
    let bad = bad.into_iter().chain((!d.odd.is_empty()).then(|| t(crate::view::ODD.get(), l.amber).bold().line(LINE).cut(Cut::Wrap(4)).w_full()));
    e.children(words).children(bad).child(facts(l, v))
}
fn pick(v: &[Odd], f: fn(&Odd) -> Option<&String>) -> String { v.iter().filter_map(f).map(String::as_str).collect::<Vec<_>>().join("\n") }
/// What there's to say about everything of that kind that was found.
fn all(v: &Verdict, k: Kind) -> Option<String> { let v: Vec<&str> = v.found.iter().filter(|f| f.0 == k).map(|f| &*f.1).collect(); (!v.is_empty()).then(|| v.join("\n")) }
/// The program itself, or what's known of it if it's in no list.
fn name(s: &Manager, l: &Tone, k: &Task) -> El { s.stock.find(k.name.0, &k.name.1).map_or_else(|| head(cube(s, l, 56.0, 1.1), l, k.title.clone(), String::new()), |i| title(s, l, i)) }
/// What the AI has found that's no danger, but good to know.
fn found(l: &Tone, v: &Verdict) -> Vec<(&'static str, El)> {
    [(Kind::Built, tr("Source code", "源代码"), Some(tr("Prebuilt, can't be reviewed", "预编译程序，无法审查"))), (Kind::Loose, tr("Downloads", "下载的文件"), Some(tr("Not verified", "未校验"))), (Kind::Fetches, tr("Build downloads", "构建时下载"), Some(tr("Version not pinned", "未锁定版本"))), (Kind::Changes, tr("System changes", "系统改动"), None), (Kind::Partly, tr("Not fully reviewed", "未完整审查"), None)]
        .into_iter().filter_map(|(k, name, say)| { let all = all(v, k)?; Some((name, said(say.map_or(all, str::to_owned), l.amber))) }).collect()
}
/// Names of packages beside each other. Lines end between them.
fn names(v: &[String], most: usize, l: &Tone) -> El { t(v.join(" "), l.ink).line(LINE).cut(Cut::Wrap(most)).text_end().w_full() }
fn head(icon: El, l: &Tone, title: String, sub: String) -> El {
    row().w_full().gap(14.0).center_y().child(icon).child(col().grow(1.0).child(text(title, HEAD, l.ink).bold().line(21.6).cut(Cut::Wrap(4)).w_full()).children((!sub.is_empty()).then(|| small(sub, l.mute).line(LINE))))
}
/// The icon and what's going on with it.
fn middle(s: &Manager, l: &Tone, e: El, t: &Task, title: String, say: String) -> El {
    e.child(col().w_full().pt(LARGE.1).center_x().child(icon(s, l, t, LARGE.0)))
        .child(col().w_full().child(text(title, HEAD, l.ink).bold().line(21.6).cut(Cut::Wrap(4)).text_center().w_full()).children((!say.is_empty()).then(|| small(say, l.mute).line(LINE).cut(Cut::Wrap(6)).text_center().w_full())))
}
/// As many of the last lines of a log as fit, the newest of them bright.
fn lines(l: &Tone, v: &[String], high: f32) -> El {
    let n = ((high - LOG.2 * 2.0) / LOG.1 + 0.01) as usize;
    let old = crate::look::a(l.ink, f32::from(l.ink[3]) / 255.0 * 0.6);
    let last = v.len() - 1;
    col().w_full().h(high).px(12.0).pt(LOG.2).radius(10.0).fill(l.fill).children(v.iter().enumerate().skip(v.len().saturating_sub(n)).map(|(i, x)| text(&**x, 12.0, if i == last { l.ink } else { old }).mono().line(LOG.1).cut(Cut::End).w_full()))
}

/// What opens the list of jobs.
pub fn switch(s: &Manager, l: &Tone) -> Option<El> {
    if s.tasks.is_empty() && s.over.is_empty() { return None; }
    let n = s.at_work();
    let say = if n > 0 { count!(n, "{n} task is running", "{n} tasks are running", "{n} 个任务正在进行") } else if s.tasks.is_empty() { tr("Tasks finished", "任务已完成").into() } else { tr("A task failed", "任务失败").into() };
    let c = l.accent;
    let e = row().key("jobs").label(&*say).hint(&*say).h(34.0).px(8.0).gap(6.0).radius(10.0).center().fill(if s.panel { l.pick } else { [0; 4] }).on_press(Act::Tasks).child(sign(s, Sign::Get, 18.0, c)).children((n > 0).then(|| t(n.to_string(), c).bold()));
    Some(if s.panel { e } else { e.hover(l.hover) })
}
/// How high the list of jobs is: all of it, and what's seen of it.
pub fn panel_high(s: &Manager, h: f32) -> (f32, f32) { let all = (s.tasks.len() + s.over.len()) as f32 * ONE; (all, all.min(h - FREE - PAD * 2.0)) }
/// Has the icons of those that can be seen in it ready before it opens.
pub fn ask_icons(s: &Manager, h: f32) {
    let on = s.tasks.iter().filter_map(|t| Some((whose(s, t).0?, if t.is_on() { SMALL_ICON * BUSY } else { SMALL_ICON })));
    let old = s.over.iter().filter_map(|o| Some((s.stock.find(o.name.0, &o.name.1)?, SMALL_ICON)));
    for (i, size) in on.chain(old).take((panel_high(s, h).1 / ONE).ceil() as usize) { s.pics.of(&s.stock, i, size); }
}
pub fn panel(s: &Manager, l: &Tone, (w, h): (f32, f32)) -> El {
    let (wide, high) = (PANEL.0.min(w - PANEL.2 * 2.0), panel_high(s, h).1);
    let line = |key: String, icon: El, one: String, two: String, red: bool, act: Act, stop: Option<(u64, bool)>| {
        let label = one.clone();
        let hot = s.ui.is_hot(&key) || stop.is_some_and(|(i, _)| s.ui.is_hot(&format!("stop-{i}")));
        row().key(key).label(label).h(ONE).w_full().pl(12.0).pr(6.0).gap(14.0).center_y().radius(10.0).fill(if hot { l.hover } else { [0; 4] }).on_press(act).child(icon)
            .child(col().grow(1.0).child(t(one, l.ink).line(LINE).cut(Cut::End).w_full()).children((!two.is_empty()).then(|| small(two, if red { l.red } else { l.mute }).line(18.0).cut(Cut::End).w_full())))
            .children(stop.map(|(i, can)| { let key = format!("stop-{i}"); if can { flat(s, l, &key, tr("Cancel", "取消"), Sign::Close, None, false, Act::Stop(i)) } else { flat_off(s, l, &key, tr("Cancel", "取消"), Sign::Close) } }))
    };
    let on = s.tasks.iter().map(|t| {
        let (one, two) = if let At::Failed(w) = &t.at { (t.what.failed_with(&t.title), crate::view::why(w)) } else { (if t.has_begun() { t.what.doing_with(&t.title) } else { t.title.clone() }, t.phase(false)) };
        line(format!("task-{}", t.id), icon(s, l, t, SMALL_ICON), one, two, !t.is_on(), Act::Task(t.id), t.is_on().then(|| (t.id, t.can_stop())))
    });
    let old = s.over.iter().enumerate().map(|(n, o)| line(format!("over-{n}"), s.stock.find(o.name.0, &o.name.1).map_or_else(|| cube(s, l, SMALL_ICON, 1.1), |i| face(s, l, i, SMALL_ICON, 1.1)), o.title.clone(), o.say.clone(), false, Act::Over(n), None));
    let at = s.ui.tasks.at;
    col().key("tasks").floats().label(tr("Tasks", "任务")).pin(None, Some(PANEL.1), Some(PANEL.2), None).size(wide, high + PAD * 2.0).padding(PAD).radius(16.0).fill(l.top).border(l.edge).shadow(28.0).on_press(Act::Nothing)
        .child(col().w_full().h(high).scroll(at).children(on).children(old))
        .child(scroll_bar(l, Strip::Tasks, [0.0, PAD, wide, high], s))
}

/// How many of so many that go along aren't named at first. One more takes no more room than saying so.
pub fn folded(n: usize) -> usize { n.checked_sub(FEW).filter(|r| *r > 1).unwrap_or(0) }
/// What the boxes are on.
fn sheet(l: &Tone) -> El { col().w_full().px(12.0).py(2.0).radius(10.0).fill(l.fill) }
/// Something that may go too: its box, what it is and how large.
fn box_row(s: &Manager, l: &Tone, key: &str, on: bool, name: String, size: Option<u64>, act: Act) -> El {
    let tick = on.then(|| s.pics.sign(Sign::Tick, 12.0, 3.4));
    let mark = if on { row().size(16.0, 16.0).radius(5.0).center().fill(l.accent).child(picture(tick, 12.0, l.on)) } else { widgets::check(None, 16.0, l.accent, l.full, l.on).radius(5.0) };
    row().key(key).label(&*name).w_full().py(7.5).gap(14.0).center_y().on_press(act).child(mark).child(t(name, l.ink).line(LINE).cut(Cut::Wrap(6)).grow(1.0)).children(size.map(|n| small(qingqi::human_size(n), l.mute)))
}
/// What nobody needs any more then.
fn spare(s: &Manager, l: &Tone, v: &Spare, on: bool) -> [El; 2] { [t(tr("Also uninstall the runtime that's no longer used", "同时卸载不再使用的运行环境"), l.ink).line(LINE), sheet(l).child(lit(s, l, "spare", (7.0, 0.0), 7.0, box_row(s, l, "spare", on, v.title.clone(), v.size, Act::Spare)))] }
/// One is to go: what goes along, and what it leaves behind.
pub fn leave(s: &Manager, p: &mut Painter, k: f32, l: &Tone, (w, h): (f32, f32), c: El) -> El {
    let Some((v, i)) = s.leaving.as_ref().and_then(|v| Some((v, s.stock.find(v.name.0, &v.name.1)?))) else { return c };
    let along = v.found.as_ref().map_or(vec![], |f| f.along(&v.name.1));
    let all = std::iter::once(i).chain(along.iter().filter_map(|n| s.stock.find(false, n))).map(|i| u64::from(s.stock.size(i))).sum::<u64>();
    let cant = v.found.as_ref().is_some_and(|f| f.plan.is_err());
    let head = head(face(s, l, i, 56.0, 1.1), l, if cant { trf!("Can't uninstall {}", "无法卸载 {}", s.stock.title(i)) } else { What::Remove.asked(s.stock.title(i)) }, if all > 0 && !cant { let n = state::size(all.min(u64::from(u32::MAX)) as u32); if s.stock.file(i).is_some() { trf!("The program ({n}) goes to Trash", "程序文件（{n}）会移入回收站") } else { trf!("Frees {n}", "释放 {n}") } } else { String::new() });
    let mut e = col().key("leave").w_full().gap(14.0).scroll(s.ui.leave.at);
    match &v.found {
        None => { e = e.child(row().gap(8.0).center_y().child(turning(s, l)).child(t(tr("Looking for leftover files", "正在查找残留文件"), l.mute).line(LINE))); }
        Some(Found { plan: Err(w), .. }) => { e = e.child(t(crate::view::why(w), l.ink).line(LINE).cut(Cut::Wrap(12)).w_full()); }
        Some(Found { left, spare: runs, .. }) => {
            if !along.is_empty() {
                // Often it's a lot, and what's asked below is to be seen as well.
                let (rest, hot) = (folded(along.len()), s.ui.is_hot("all"));
                let some = if v.all || rest == 0 { &along[..] } else { &along[..FEW] };
                let more = (rest > 0).then(|| row().w_full().child(el().grow(1.0)).child(lit(s, l, "all", (0.0, 0.0), 7.0, row().key("all").h(26.0).px(8.0).radius(7.0).center_y().fill(if hot { l.hover } else { [0; 4] }).on_press(Act::Whole).child(small(if v.all { tr("Show less", "收起").into() } else { trf!("{rest} more", "还有 {rest} 个") }, if hot { l.ink } else { l.mute }))).pin(None, Some(0.0), Some(-8.0), None)).h(LINE));
                e = e.child(facts(l, vec![(tr("Also uninstalls", "一同卸载"), col().grow(1.0).child(names(some, 99, l)).children(more))]));
            }
            if !left.is_empty() {
                let home = qingqi::home();
                e = e.child(t(tr("Also move leftover files to Trash", "同时将残留文件移入回收站"), l.ink).line(LINE)).child(sheet(l).children(left.iter().enumerate().map(|(n, (f, on))| {
                    let one = box_row(s, l, &format!("left-{n}"), *on, super::left::shown(&home, &f.path), Some(f.size), Act::Tick(n));
                    let one = if n == 0 { one } else { one.child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(l.line)) };
                    lit(s, l, &format!("left-{n}"), (7.0, 0.0), 7.0, one)
                })));
            }
            match runs { Runs::Free(v, on) => e = e.children(spare(s, l, v, *on)), Runs::Look => e = e.child(row().gap(8.0).center_y().child(turning(s, l)).child(t(tr("Looking for unused runtimes", "正在查找不再使用的运行环境"), l.mute).line(LINE))), Runs::None => {} }
        }
    }
    let act = ends(s, l, asked(s));
    if e.kids.is_empty() { return c.child(head).child(act); }
    // What's in between scrolls if there's more than fits. The question and the buttons are always there.
    let wide = ASK.0.min(w - ASK.1);
    let (high, over) = (e.high(p, k, wide - ASK.2 * 2.0), head.high(p, k, wide - ASK.2 * 2.0));
    let room = high.min(h - ASK.1 - (ASK.2 + ASK.3) * 2.0 - over - act.high(p, k, wide - ASK.2 * 2.0)).max(LINE);
    c.child(head).child(e.h(room)).child(act).child(scroll_bar(l, Strip::Leave, [0.0, ASK.2 + over + ASK.3, wide, room], s))
}
/// The buttons below.
pub fn asked(s: &Manager) -> Vec<(&'static str, &'static str, Kindly, Act)> { s.ask_buttons().into_iter().map(|d| (d.key, d.label, d.how, d.act)).collect() }
/// Several are to go, and take others along.
pub fn many(s: &Manager, l: &Tone, h: f32, c: El) -> El {
    let Some(m) = s.many.first() else { return c };
    c.child(text(count!(m.count(), "Uninstall {} package?", "Uninstall {} packages?", "卸载 {} 个软件？", m.count()), HEAD, l.ink).bold().line(21.6)).children((!m.along.is_empty()).then(|| facts(l, vec![(tr("Also uninstalls", "一同卸载"), names(&m.along, (((h - REST) / LINE) as usize).max(3), l).grow(1.0))]))).children(m.spare.iter().flat_map(|(v, on)| spare(s, l, v, *on))).child(ends(s, l, asked(s)))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use super::super::input::tests::manager;
    use super::super::state::Job;
    use super::super::stock::View;
    use super::super::tasks::Looked;
    use crate::install::{Doing, MANY, Why};

    /// All that can be pressed at the right, and whether there's a log.
    pub fn there(s: &Manager) -> (Vec<String>, bool) {
        fn all<'a>(e: &'a El, v: &mut Vec<&'a El>) { v.push(e); for k in &e.kids { all(k, v); } }
        let Some(e) = page(s, &mut Painter::new("sans-serif"), 1.0, &s.tone, [0.0, 0.0, 300.0, 600.0]) else { return Default::default() };
        let mut v = vec![];
        all(&e, &mut v);
        (v.iter().filter(|e| e.action.is_some() && !matches!(e.action, Some(Act::Nothing))).map(|e| e.label.clone()).collect(), v.iter().any(|e| e.text.as_ref().is_some_and(|t| t.mono)))
    }
    #[test]
    fn the_log_takes_the_room_there_is() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "alpha").unwrap();
        s.pick(i, i);
        s.start(Job::Remove(vec![i]));
        let mut p = Painter::new("sans-serif");
        // Where the log is, how many lines of it are there and which is the first, how bright the last two are, and where the buttons end.
        let mut look = |s: &Manager, h: f32| {
            let mut e = page(s, &mut p, 1.0, &s.tone, [0.0, 0.0, 300.0, h]).unwrap();
            e.layout(&mut p, 1.0, [0.0, 0.0, 300.0, h]);
            let is_log = |e: &&El| e.kids.first().is_some_and(|k| k.text.as_ref().is_some_and(|t| t.mono));
            let log = e.kids.iter().find(is_log).unwrap();
            let end = e.kids.last().unwrap().rect;
            (log.rect, log.kids.len(), log.kids[0].rect[1] - log.rect[1], log.kids.last().unwrap().rect, end[1] + end[3])
        };
        s.tasks[0].lines = vec!["a".into()];
        // It can be stopped still, so there's a button below it.
        let (log, n, top, _, end) = look(&s, 600.0);
        assert!(n == 1 && (end - 584.0).abs() < 0.1 && (log[1] + log[3] - (584.0 - ENDS - GAP)).abs() < 0.1 && (top - LOG.2).abs() < 0.1, "{log:?} {top} {end}");
        s.tasks[0].lines = (0..MANY).map(|i| i.to_string()).collect();
        let (full, n, first, last, _) = look(&s, 600.0);
        assert!(full == log && first == top && n > 10 && last[1] + last[3] <= log[1] + log[3] - LOG.2 + 0.1, "{n} {last:?}");
        // Without room there are three, and the button's below them.
        let (log, n, .., end) = look(&s, 150.0);
        assert!(log[3] == LOG.0 && n == 3 && end > 150.0);
        // Once it's begun nothing stops it, and the log ends where it did. So it does when it fails.
        for at in [At::Run(Doing::Install), At::Failed(Why::Say("x".into()))] {
            (s.tasks[0].at, s.tasks[0].free) = (at, false);
            let (log, .., end) = look(&s, 600.0);
            assert!((log[1] + log[3] - full[1] - full[3]).abs() < 0.1 && (end - 584.0).abs() < 0.1);
        }
        s.tasks[0].at = At::Run(Doing::Install);
        // More than is kept.
        assert_eq!(look(&s, 9000.0).1, MANY);
    }
    #[test]
    fn the_button_that_stops_it_stays_where_it_is() {
        use super::super::jobs::News;
        let mut p = Painter::new("sans-serif");
        // Both of them: that of the details and the small one in the list. Where they are, and whether they do something.
        let mut look = |s: &Manager| {
            let mut v = vec![];
            for (mut e, r, key) in [(page(s, &mut Painter::new("sans-serif"), 1.0, &s.tone, [0.0, 0.0, 300.0, 600.0]).unwrap(), [0.0, 0.0, 300.0, 600.0], "stop".to_owned()), (panel(s, &s.tone, (1000.0, 700.0)), [0.0, 0.0, 340.0, 66.0], format!("stop-{}", s.tasks[0].id))] {
                e.layout(&mut p, 1.0, r);
                let b = e.find(&|e| e.key == key).unwrap();
                v.push((b.rect, b.action == Some(Act::Stop(s.tasks[0].id))));
                assert!(v.last().unwrap().1 || b.action == Some(Act::Nothing) && b.hint.is_none());
            }
            assert_eq!(v[0].1, v[1].1);
            ([v[0].0, v[1].0], v[0].1)
        };
        for (job, begun) in [(Job::Install as fn(Vec<u32>) -> Job, true), (Job::Remove, false)] {
            let mut s = manager(View::List);
            let i = s.stock.find(false, if begun { "beta" } else { "alpha" }).unwrap();
            s.pick(i, i);
            s.start(job(vec![i]));
            let id = s.tasks[0].id;
            s.tasks[0].at = At::Wait;
            let (was, on) = look(&s);
            assert!(on);
            for (n, want) in [(News::Password, true), (News::Now(Doing::Prepare, 0.0, true), begun), (News::Now(Doing::Install, 0.5, false), false), (News::Now(Doing::Load(1, None, 1), 0.5, true), begun), (News::Now(Doing::Install, 0.5, false), false), (News::Over(Ok(None)), false)] {
                s.job_news(id, n);
                assert_eq!(look(&s), (was, want));
            }
        }
    }
    /// Whatever it says about the recipes, it's where 安装 is.
    #[test]
    fn to_install_it_anyway_is_bold() {
        let mut s = manager(View::Cards);
        s.start(Job::Install(vec![s.stock.find(false, "beta").unwrap()]));
        s.pick(s.stock.find(false, "beta").unwrap(), s.stock.find(false, "beta").unwrap());
        s.tasks[0].at = At::Decide(Decide { go: vec![], said: vec![("beta".into(), true, Said::Nobody)], odd: vec![] });
        let e = page(&s, &mut Painter::new("sans-serif"), 1.0, &s.tone, [0.0, 0.0, 300.0, 600.0]).unwrap();
        let b = e.find(&|e| e.key == "yes").unwrap();
        assert!(b.label == "仍然安装" && b.kids[0].text.as_ref().unwrap().bold);
    }
    #[test]
    fn nobody_tries_again_what_cant_be() {
        let mut s = manager(View::List);
        let i = s.stock.find(false, "alpha").unwrap();
        s.pick(i, i);
        for (why, want) in [(Why::Never("x 需要它".into()), "关闭"), (Why::Say("x".into()), "重试")] {
            s.start(Job::Remove(vec![i]));
            let id = s.tasks[0].id;
            s.looked(Looked::Many(Default::default(), vec![(id, why)]));
            assert_eq!(there(&s), (vec![want.to_owned()], false));
            // Enter does the same as the button.
            s.again(id);
            assert!(s.tasks.is_empty());
            s.close();
        }
    }
}
