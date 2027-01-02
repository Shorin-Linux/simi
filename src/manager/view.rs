//! How it looks. The numbers are the design's, in points.

use qingqi::{count, lang::{self, Tr, tr}, trf};
use qingqi::edit::TextEdit;
use qingqi::el::{self, Color, Cut, col, el, field, picture, row, text};
use qingqi::font::Style;
use qingqi::paint::Painter;
use qingqi::widgets;
use qingqi::window::AROUND;

use super::file::Page;
use super::front::CATS;
use super::menu::{Item, Menu};
use super::pics::Icon;
use super::seek;
use super::setup::Line;
use super::shelf::Kind;
use super::signs::{KINDS, Sign};
use super::state::{Act, Dialog, Manager, Strip};
use super::stock::{Tab, View};
use super::tone::Tone;
use crate::look::a;

pub type El = el::El<Act>;
pub type Rect = [f32; 4];

/// The window as it opens first, and how small it can be.
pub const SIZE: (f32, f32) = (1100.0, 680.0);
pub const LEAST: (f32, f32) = (400.0, 480.0);
/// Text, small text and headings, and how high a line of text is.
const TEXT: f32 = 14.0;
const SMALL: f32 = 12.0;
pub const HEAD: f32 = 16.0;
pub const LINE: f32 = 21.0;
const TOP: f32 = 54.0;
/// Up to this wide the sidebar is a row at the top, and the details are below.
const LOW: f32 = 860.0;
/// Up to this wide the search takes the whole bar.
const TIGHT: f32 = 700.0;
/// A card, what's between two, and how wide each is at least.
pub const CARD: f32 = 62.0;
pub const GAP: f32 = 10.0;
const CARD_W: f32 = 268.0;
/// Where something is from in the list: at least this wide in a narrow window and in a wide one, and at most.
const FROM: (f32, f32, f32) = (58.0, 64.0, 88.0);
/// A line of the list, and of a menu.
pub const ROW: f32 = 34.0;
const ENTRY: f32 = 32.0;
const RULE: f32 = 9.0;
const MENU_PAD: f32 = 6.0;
/// Between a menu and the one beside it.
const APART: f32 = 4.0;
/// What's between the things in the bar.
const GAPS: f32 = 4.0;
/// The search, closed and open.
pub const FIND: (f32, f32) = (34.0, 300.0);
/// How wide the details are beside cards and beside the list, and what's around them.
const SIDE: [f32; 2] = [320.0, 360.0];
/// The room below the last line of a list.
const END: f32 = 16.0;
/// What's below the bar of the chosen ones.
pub const BELOW: f32 = 12.0;
/// How high the chosen ones get before they scroll.
const CHIPS: f32 = 184.0;
/// The row at the top that takes the sidebar's place.
const TABS: f32 = 42.0;

/// Where everything is.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Room { pub low: bool, pub nav: Rect, /** All of what the list has, and where its things are in that. */ pub list: Rect, pub pad: (f32, f32), pub side: Rect, pub cols: usize }
impl Room {
    /// In a window of this size, with this much of the sidebar there. The columns are those of when it's done moving, so that nothing changes its place twice.
    pub fn of(w: f32, h: f32, s: &Manager) -> Self {
        let (t, shown, wide) = (s.ui.nav.now(), s.prefs.side, s.prefs.wide);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let main = h - TOP;
        if w <= LOW {
            let side = (main * 0.47).round();
            let nav = TABS * t;
            let cols = (((w - 20.0 + GAP) / (CARD_W + GAP)) as usize).max(1);
            return Room { low: true, nav: [0.0, TOP, w, nav], list: [0.0, TOP + nav, w, main - nav - side], pad: (mix(12.0, 8.0), 12.0), side: [12.0, h - side, w - 24.0, side - 12.0], cols };
        }
        let own = SIDE[(s.prefs.view == View::List) as usize];
        let (nav, right) = (wide * t, own + mix(20.0, 12.0));
        let room = w - if shown { wide + 20.0 } else { 32.0 } - SIDE[0] - if shown { 12.0 } else { 20.0 };
        Room { low: false, nav: [0.0, TOP, nav, main], list: [nav, TOP, w - nav - right, main], pad: (mix(20.0, 8.0), 12.0), side: [w - right, TOP, own, main - 12.0], cols: (((room + GAP) / (CARD_W + GAP)) as usize).max(1) }
    }
    /// How wide a card is.
    pub fn card(&self) -> f32 { (self.list[2] - self.pad.0 - self.pad.1 - GAP * (self.cols - 1) as f32) / self.cols as f32 }
    /// Where one is, from the list's beginning.
    pub fn place(&self, v: View, n: usize) -> [f32; 2] {
        if v == View::List { return [self.pad.0, n as f32 * ROW]; }
        [self.pad.0 + (n % self.cols) as f32 * (self.card() + GAP), (n / self.cols) as f32 * (CARD + GAP)]
    }
    pub fn high(&self, v: View) -> f32 { if v == View::List { ROW } else { CARD } }
    /// How high the whole list is.
    pub fn total(&self, v: View, n: usize) -> f32 { if n == 0 { 0.0 } else if v == View::List { n as f32 * ROW + END } else { n.div_ceil(self.cols) as f32 * (CARD + GAP) - GAP + END } }
    /// Which ones can be seen at least a little of.
    pub fn seen(&self, v: View, n: usize, at: f32, view: f32) -> std::ops::Range<usize> {
        let (step, by) = if v == View::List { (ROW, 1) } else { (CARD + GAP, self.cols) };
        let from = (at / step).max(0.0) as usize * by;
        from.min(n)..(((at + view) / step).ceil().max(0.0) as usize * by).min(n)
    }
}

/// How wide a text is.
fn wide(p: &mut Painter, k: f32, t: &str, size: f32, bold: bool) -> f32 { p.line(t, Style { size: (size * k * 64.0) as i32, bold, mono: false }).width / k }

pub fn t(s: impl Into<String>, c: Color) -> El { text(s, TEXT, c) }
pub fn small(s: impl Into<String>, c: Color) -> El { text(s, SMALL, c) }
pub fn sign(s: &Manager, g: Sign, size: f32, c: Color) -> El { picture(Some(s.pics.sign(g, size, 0.0)), size, c) }

/// The icon of a package. While it's on its way there's nothing, and the cube only where there's none.
pub fn face(s: &Manager, l: &Tone, i: u32, size: f32, line: f32) -> El {
    match s.pics.of(&s.stock, i, size) {
        Icon::Here(p) => picture(Some(p), size, [255; 4]),
        Icon::Coming => el().size(size, size),
        Icon::None => row().size(size, size).center().child(picture(Some(s.pics.sign(Sign::Cube, size * 0.8, line)), size * 0.8, l.mute)),
    }
}

/// How a button looks: 安装 and the like, 卸载, the same where it's really done, everything else, and those on cards.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kindly { Main, Red, Gone, Plain, /** On a card, in the accent's colour. */ Card, /** On a card, and quiet. */ Quiet, /** Something is missing first. */ Off }
pub fn button(s: &Manager, l: &Tone, key: &str, label: &str, how: Kindly, act: Act) -> El { drawn(s, l, key, label, how, matches!(how, Kindly::Main | Kindly::Gone | Kindly::Card | Kindly::Quiet), act) }
/// One beside others that are bold, or where one of them is at other times.
fn strong(s: &Manager, l: &Tone, key: &str, label: &str, how: Kindly, act: Act) -> El { drawn(s, l, key, label, how, true, act) }
fn drawn(s: &Manager, l: &Tone, key: &str, label: &str, how: Kindly, bold: bool, act: Act) -> El {
    let hot = s.ui.is_hot(key);
    let on = matches!(how, Kindly::Card | Kindly::Quiet);
    let (back, ink) = match how {
        Kindly::Main => (l.accent, l.on),
        Kindly::Gone => (l.red, l.over),
        Kindly::Quiet => (if hot { l.hover } else { [0; 4] }, if hot { l.ink } else { l.mute }),
        Kindly::Off => (l.fill, l.mute),
        _ => (if hot { l.full } else { l.fill }, match how { Kindly::Red => l.red, Kindly::Card => l.accent, _ => l.ink }),
    };
    let label_ = if bold { t(label, ink).bold() } else { t(label, ink) };
    let e = row().key(key).label(label).h(if on { 32.0 } else { 38.0 }).px(if on { 13.0 } else { 16.0 }).radius(if on { 10.0 } else { 12.0 }).center().gap(7.0).fill(back).on_press(act).child(label_);
    // A coloured one gets a little lighter.
    if matches!(how, Kindly::Main | Kindly::Gone) { e.hover([255, 255, 255, 18]) } else { e }
}
/// One of those in the bar: only a sign, or a sign and a number.
pub fn flat(s: &Manager, l: &Tone, key: &str, label: &str, g: Sign, n: Option<usize>, on: bool, act: Act) -> El {
    let c = if n.is_some() { l.accent } else { l.ink };
    let e = row().key(key).label(label).hint(label).h(34.0).px(8.0).gap(6.0).radius(10.0).center().fill(if on { l.pick } else { [0; 4] }).on_press(act).child(sign(s, g, 18.0, c)).children(n.map(|n| t(n.to_string(), c).bold()));
    if on { e } else { e.hover(l.hover) }
}
/// The same while it can't be used, with nothing to say about itself.
pub fn flat_off(s: &Manager, l: &Tone, key: &str, label: &str, g: Sign) -> El { row().key(key).label(label).h(34.0).px(8.0).center().on_press(Act::Nothing).child(sign(s, g, 18.0, l.mute)) }

/// The whole window. `p` is only there to measure texts.
pub fn view(s: &Manager, p: &mut Painter, k: f32, (w, h): (f32, f32), room: &Room, bar: Option<(El, f32)>) -> El {
    let l = &s.tone;
    let at = |e: El, r: Rect| e.pin(Some(r[0]), Some(r[1]), None, None).size(r[2], r[3]);
    let mut list = room.list;
    if let Some((_, high)) = &bar { list[3] -= high + BELOW; }
    let mut e = col().size(w, h)
        .child(at(whole_top(s, p, k, l, w), [0.0, 0.0, w, TOP]))
        .child(at(nav(s, l, room), room.nav))
        .child(at(items(s, p, k, l, room, list), list))
        .child(scroll_bar(l, Strip::List, list, s));
    if let Some((e2, high)) = bar { e = e.child(at(e2, [list[0] + room.pad.0, list[1] + list[3], list[2] - room.pad.0 - room.pad.1, high])); }
    e = e.child(at(details(s, p, k, l, room.side), room.side)).child(scroll_bar(l, Strip::Details, room.side, s));
    if !room.low && s.prefs.side {
        let lit = s.ui.is_hot("grip") || s.ui.grips();
        e = e.child(at(el().key("grip").on_press(Act::Grip), [room.nav[2] - 4.0, TOP, 9.0, h - TOP]).children(lit.then(|| el().pin(Some(4.0), Some(8.0), None, Some(12.0)).w(1.0).fill(a(l.accent, 0.7)))));
    }
    let f = &s.ui.fades;
    if let Some(d) = s.dialog { e = e.child(dialog(s, p, k, l, d, (w, h)).shown(f.0.shown())); }
    e = e.children(f.0.old());
    // It's there at once, and only takes a moment to go.
    if s.panel { e = e.child(super::pages::panel(s, l, (w, h))); } else { super::pages::ask_icons(s, h); }
    e.children(f.2.old())
}

/// The toolbar, with the window's own buttons beside it if we have to draw them.
pub fn whole_top(s: &Manager, p: &mut Painter, k: f32, l: &Tone, w: f32) -> El {
    let Some(b) = &s.ui.frame else { return top(s, p, k, l, w) };
    let (from, to) = b.wide();
    b.around(top(s, p, k, l, w - from - to).h(TOP), l.ink, l.hover, Act::Frame)
}
pub fn top(s: &Manager, p: &mut Painter, k: f32, l: &Tone, w: f32) -> El {
    let tight = w <= TIGHT;
    let (part, open) = (s.ui.find.now(), if tight { w - 20.0 - if s.ui.frame.is_some() && w < 380.0 { 34.0 + GAPS * 2.0 } else { 34.0 * 2.0 + GAPS * 3.0 } } else { FIND.1 });
    let more = flat(s, l, "more", tr("Menu", "菜单"), Sign::More, None, false, Act::More);
    // The number keeps its place beside the name, which gives way first.
    let own = wide(p, k, s.title(), HEAD, true).ceil() + 1.0;
    let name = row().pl(6.0).gap(8.0).center_y().child(text(s.title(), HEAD, l.ink).bold().w(own)).child(small(s.count(), l.mute).cut(Cut::End).grow(1.0));
    let look = flat(s, l, "find", tr("Search (Ctrl+F)", "搜索（Ctrl+F）"), Sign::Find, None, false, Act::Find);
    let wide = FIND.0 + (open - FIND.0) * part;
    let find = if part > 0.0 {
        let hint = if s.tab == Tab::Has { tr("Search installed software", "搜索已安装的软件") } else { tr("Search software", "搜索软件") };
        // What was searched for goes with it.
        let f = field(if s.finding { &s.words } else { &s.ui.said }, hint, TEXT, l.ink, l.mute, l.select).key("words").label(hint).grow(1.0);
        let f = if s.finding { f.on_press(Act::Field) } else { f };
        row().w(wide).h(38.0).pl(12.0 * part).radius(12.0).center_y().fill(a(l.field, part)).child(f).child(look.pr(8.0)).child(el().w(2.0 * part))
    } else { look };
    // With those in a narrow window there isn't room for all of ours. The menu has the views, and the tabs lead away from the updates.
    let cramped = |least: f32| s.ui.frame.is_some() && w < least;
    let look_of = |s: &Manager, l: &Tone| (!cramped(380.0)).then(|| look_of(s, l));
    let n = s.stock.updates().len();
    let on = s.tab == Tab::Up && !s.is_searching();
    let mut rest = vec![];
    if on && s.can_renew_all() { rest.extend([strong(s, l, "all", tr("Update all", "全部更新"), Kindly::Plain, Act::All), el().w(2.0)]); }
    rest.extend(super::pages::switch(s, l));
    if n > 0 && !(on && cramped(330.0)) { rest.push(flat(s, l, "ups", &count!(n, "{n} update", "{n} updates", "{n} 个更新"), Sign::Ups, Some(n), on, Act::Ups)); }
    let v = row().px(10.0).gap(GAPS).center_y().child(more);
    if !tight || part == 0.0 { return v.child(name.grow(1.0)).child(find).children(rest).children(look_of(s, l)); }
    if part >= 1.0 { return v.child(row().grow(1.0).pl(GAPS).child(find)).children(look_of(s, l)); }
    // It grows over what's on both sides of it, which stays where it is and fades.
    let sides = row().h(38.0).gap(GAPS).center_y().children(rest);
    let after = sides.wide(p, k, w);
    let after = if after > 0.0 { after + GAPS } else { 0.0 };
    let left = |wide: f32, after: f32| (open - wide - after).max(0.0);
    let cover = |e: El, w: f32| row().w(w).h(38.0).scroll(0.0).child(e.shown(1.0 - part));
    let name = cover(name.h(38.0).pin(Some(0.0), Some(0.0), None, None).w(left(FIND.0, after)), left(wide, after * (1.0 - part)));
    let after = cover(sides.pin(None, Some(0.0), Some(0.0), None), after * (1.0 - part));
    v.child(row().grow(1.0).center_y().child(name).child(el().w(GAPS)).child(find).child(after)).children(look_of(s, l))
}
/// What the other view is.
fn look_of(s: &Manager, l: &Tone) -> El {
    let (n, g) = if s.prefs.view == View::List { (tr("Card view (Ctrl+1)", "卡片视图（Ctrl+1）"), Sign::Grid) } else { (tr("List view (Ctrl+2)", "列表视图（Ctrl+2）"), Sign::Rows) };
    flat(s, l, "view", n, g, None, false, Act::View)
}

fn nav(s: &Manager, l: &Tone, room: &Room) -> El {
    let finding = s.is_searching();
    let is = |t: Tab| if t == Tab::Get(0) { matches!(s.tab, Tab::Get(_) | Tab::Hot) && finding || s.tab == t } else { s.tab == t && (!finding || t == Tab::Has) };
    let low = room.low;
    let one = |tab: Tab, n: &'static str, g: Sign| {
        let e = row().key(format!("tab-{n}")).label(n).h(ROW).px(12.0).gap(10.0).radius(10.0).center_y().on_press(Act::Tab(tab)).child(sign(s, g, 18.0, l.ink)).child(t(n, l.ink));
        let e = if low { e } else { e.w_full() };
        if is(tab) { e.fill(l.pick) } else { e.hover(l.hover) }
    };
    let first = [one(Tab::Get(0), tr("All", "全部"), Sign::Cube), one(Tab::Hot, tr("Popular", "热门"), Sign::Flame), one(Tab::Has, tr("Installed", "已安装"), Sign::Has)];
    let kinds = CATS.iter().zip(KINDS).enumerate().map(|(i, (n, g))| one(Tab::Get(i as u8 + 1), n.get(), g));
    let all = col().key("nav").label(tr("Sidebar", "侧栏")).scroll(0.0).on_press(Act::Side);
    // It's as wide as it was while it goes, and what's beyond the edge can't be seen.
    if low { return all.child(row().gap(2.0).pin(Some(8.0 - s.ui.tabs.at), Some(0.0), None, None).h(ROW).children(first).children(kinds)); }
    let head = row().h(18.0).w_full().px(12.0).center_y().child(small(tr("Categories", "分类"), l.mute));
    all.child(col().key("nav-all").pin(Some(8.0), Some(-s.ui.tabs.at), None, None).w((s.prefs.wide - 12.0).max(0.0)).children(first).child(el().h(10.0)).child(head).child(el().h(4.0)).children(kinds).child(el().h(12.0)))
}

/// The bar of something that scrolls, at its right edge.
pub fn scroll_bar(l: &Tone, st: Strip, r: Rect, s: &Manager) -> El {
    let sc = s.ui.strip(st);
    let Some((y, h)) = sc.handle() else { return el().size(0.0, 0.0).pin(Some(0.0), Some(0.0), None, None) };
    let e = el().key(st.key()).pin(Some(r[0] + r[2] - 10.0), Some(r[1]), None, None).size(10.0, r[3]).on_press(Act::Bar(st));
    let shown = sc.bar.shown();
    if shown == 0.0 { return e; }
    e.child(el().pin(None, Some(y + 3.0), Some(2.0), None).size(5.0, (h - 6.0).max(4.0)).radius(2.5).fill(a(l.ink, if sc.bar.held() { 0.3 } else { 0.18 } * shown)))
}

fn items(s: &Manager, p: &mut Painter, k: f32, l: &Tone, room: &Room, r: Rect) -> El {
    let e = col().key("list").label(tr("Software", "软件")).scroll(0.0).on_press(Act::Blank);
    if s.items.is_empty() { return e.center().children(none(s, l)); }
    let v = s.prefs.view;
    let at = s.ui.list.at;
    // Whole names of repositories, as far as there's room.
    let least = if room.low { FROM.0 } else { FROM.1 };
    let from = if v == View::List { s.stock.sources().map(|n| wide(p, k, n, SMALL, false).ceil()).fold(least, f32::max).min(FROM.2) } else { 0.0 };
    let (w, high) = (if v == View::List { r[2] - room.pad.0 - room.pad.1 } else { room.card() }, room.high(v));
    e.children(room.seen(v, s.items.len(), at, r[3]).map(|n| {
        let i = s.items[n];
        let ([x, y], (dx, dy)) = (room.place(v, n), s.ui.slid(i));
        let one = if v == View::List { line(s, p, k, l, i, room.low, from) } else { card(s, l, i) };
        one.pin(Some(x + dx), Some(y + dy - at), None, None).size(w, high)
    }))
}
/// What's there instead of a list.
fn none(s: &Manager, l: &Tone) -> Vec<El> {
    let say = |x: &str| vec![t(x, l.mute)];
    let wait = |x: &str| vec![row().gap(8.0).center_y().child(turning(s, l)).child(t(x, l.mute))];
    // Moments after the start nothing is known yet.
    if s.blank { return vec![]; }
    if s.is_early() { return wait(tr("Reading the software list", "正在读取软件列表")); }
    if s.is_searching() {
        if s.short && s.tab != Tab::Has { return wait(tr("Getting the AUR's packages", "正在获取 AUR 软件")); }
        let mut v = say(tr("No software found", "没有找到软件"));
        if s.tab == Tab::Has { v.extend([el().h(14.0), button(s, l, "wider", tr("Search all software", "搜索全部软件"), Kindly::Plain, Act::Wider)]); }
        return v;
    }
    match s.tab { Tab::Up if s.busy => wait(tr("Checking for updates", "正在检查更新")), Tab::Up if s.missed => say(tr("Couldn't check for updates", "无法检查更新")), Tab::Up => say(tr("Everything is up to date", "软件已是最新")), Tab::Hot if s.asking => wait(tr("Getting popular software", "正在获取热门软件")), Tab::Hot => say(tr("Couldn't get popular software", "无法获取热门软件")), _ => say(tr("No software", "没有软件")) }
}
/// Something goes on, nobody knows for how long.
pub fn turning(s: &Manager, l: &Tone) -> El { let (ring, arc) = s.ui.turning(&s.pics); el().size(14.0, 14.0).child(picture(Some(ring), 14.0, l.full).pin(Some(0.0), Some(0.0), None, None)).child(picture(Some(arc), 14.0, l.accent).pin(Some(0.0), Some(0.0), None, None)) }

fn card(s: &Manager, l: &Tone, i: u32) -> El {
    let c = s.source_of(i);
    let (key, own) = (format!("item-{i}"), format!("do-{i}"));
    let (has, bad, step) = (s.stock.has(c), s.danger(c), s.step(c));
    let (say, ink) = match (bad, &step) { (Some(n), _) => (trf!("Danger level {n}", "危险等级 {n}"), l.red), (None, Some(v)) => (v.clone(), l.mute), _ => (s.value(c).unwrap_or_else(|| s.stock.about(c).into()), l.mute) };
    let title = s.stock.title(c);
    let job = s.task(c);
    let (say, ink) = match job { Some(t) => (t.phase(true), if t.is_on() { l.mute } else { l.red }), None => (say, ink) };
    let on = job.filter(|t| t.is_on());
    let b = if on.is_some() || bad.is_some() { None } else if step.is_some() { s.can_renew(c).then_some((tr("Update", "更新"), Kindly::Card, Act::Renew(c))) } else if has.is_none() { Some((tr("Install", "安装"), Kindly::Card, Act::Get(c))) } else { has.filter(|o| o.can_start()).map(|_| (tr("Open", "打开"), Kindly::Quiet, Act::Open(c))) };
    let e = row().key(&*key).label(title).pl(12.0).pr(10.0).gap(12.0).center_y().radius(12.0).fill(if s.at == Some(i) { l.pick } else { l.card }).on_press(Act::Item(i))
        .child(on.map_or_else(|| face(s, l, c, 40.0, 1.1), |t| super::pages::busy(s, l, Some(c), 40.0, 1.1, 5.0, t.part)))
        .child(col().grow(1.0).gap(1.0).child(t(title, l.ink).bold().line(20.0).cut(Cut::End)).child(small(say, ink).line(18.0).cut(Cut::End)))
        .children(b.map(|(n, how, act)| button(s, l, &own, n, how, act)));
    // It's still under the pointer when that is on its button.
    if s.at != Some(i) && (s.ui.is_hot(&key) || s.ui.is_hot(&own)) { e.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(12.0).fill(l.hover)) } else { e }
}

fn line(s: &Manager, p: &mut Painter, k: f32, l: &Tone, i: u32, low: bool, from: f32) -> El {
    let (key, own) = (format!("item-{i}"), format!("mark-{i}"));
    let (name, has, on) = (s.stock.plain(i), s.stock.has(i).is_some(), s.chosen.contains(&i));
    let hue = match s.stock.kind(i) { Kind::Repo => l.repo, Kind::Aur => l.aur, Kind::Flat => l.flat, Kind::Image => l.image };
    let (say, ink) = if let Some(n) = s.danger(i) { (trf!("Danger level {n}", "危险等级 {n}"), l.red) } else if let Some(v) = s.step(i).or_else(|| s.value(i)) { (v, l.mute) } else if s.is_unseen(i) && !has { (tr("Not reviewed", "未审查").into(), l.amber) } else { (s.stock.version(i).into(), l.mute) };
    let job = s.task(i);
    let (say, ink) = match job { Some(t) => (t.phase(true), if t.is_on() { l.mute } else { l.red }), None => (say, ink) };
    let gap = if low { 8.0 } else { 10.0 };
    // Two versions take more than one.
    // What's being done is longer in English.
    let most: f32 = match (low, s.step(i).is_some()) { (true, false) if job.is_some() && !lang::zh() => 120.0, (true, false) => 92.0, (true, true) => 150.0, _ => 190.0 };
    let mut end = wide(p, k, &say, SMALL, false).ceil();
    // Where there's no room for it, it doesn't say how fast or how long.
    let say = match say.split_once(tr(" · ", "\u{3000}")) { Some((what, _)) if job.is_some() && end > most => { end = wide(p, k, what, SMALL, false).ceil(); what.to_owned() } _ => say };
    let end = end.min(most);
    let ticked = matches!(s.tab, Tab::Get(_) | Tab::Hot) && has;
    let marks = if s.sought.is_empty() { vec![] } else { seek::marks(name, &s.sought) };
    let words = if marks.iter().any(|m| *m) {
        // Where what was typed is in it.
        let mut v: Vec<(String, bool)> = vec![];
        for (c, m) in name.chars().zip(marks.iter().copied().chain(std::iter::repeat(false))) { match v.last_mut() { Some((s, o)) if *o == m => s.push(c), _ => v.push((c.to_string(), m)) } }
        row().children(v.into_iter().map(|(x, m)| if m { t(x, l.accent).bold() } else { t(x, l.ink) }))
    } else { t(name, l.ink).cut(Cut::End) };
    let tick = on.then(|| s.pics.sign(Sign::Tick, 12.0, 3.4));
    let mark = row().key(&*own).label(tr("Select", "选择")).size(20.0, ROW).center().on_press(Act::Mark(i)).child(widgets::check(None, 16.0, l.accent, l.full, l.on).radius(5.0));
    let mark = if on { row().key(&*own).label(tr("Deselect", "取消选择")).size(20.0, ROW).center().on_press(Act::Mark(i)).child(row().size(16.0, 16.0).radius(5.0).center().fill(l.accent).child(picture(tick, 12.0, l.on))) } else if s.has_box(i) { mark } else { el().size(20.0, ROW) };
    let e = row().key(&*key).label(name).pl(8.0).pr(12.0).gap(gap).center_y().radius(10.0).on_press(Act::Item(i))
        .child(mark)
        .child(small(s.stock.from(i), hue).cut(Cut::End).w(from))
        .child(job.filter(|t| t.is_on()).map_or_else(|| face(s, l, i, 22.0, 1.5), |t| super::pages::busy(s, l, Some(i), 22.0, 1.5, super::pages::NEAR, t.part)))
        .child(row().grow(1.0).scroll(0.0).center_y().child(words).children(ticked.then(|| small("✔", l.green).pl(7.0))))
        .child(small(say, ink).cut(Cut::End).w(end));
    if s.at == Some(i) { e.fill(l.pick) } else if s.ui.is_hot(&key) || s.ui.is_hot(&own) { e.fill(l.hover) } else { e }
}

/// What's chosen in the list, and how high that is. Never more than fits, whatever there is.
pub fn bar(s: &Manager, p: &mut Painter, k: f32, l: &Tone, room: &Room) -> Option<(El, f32)> {
    if s.prefs.view != View::List || s.chosen.is_empty() { return None; }
    let n = s.chosen.len();
    let (say, how) = match s.tab { Tab::Has => (trf!("Uninstall {n}", "卸载 {n} 个"), Kindly::Red), Tab::Up => (trf!("Update {n}", "更新 {n} 个"), Kindly::Plain), _ => (trf!("Install {n}", "安装 {n} 个"), Kindly::Main) };
    let end = wide(p, k, &say, TEXT, true).ceil() + 32.0;
    let across = room.list[2] - room.pad.0 - room.pad.1 - 16.0 - end - 38.0 - 12.0;
    let all: Vec<(u32, f32)> = s.chosen.iter().rev().map(|i| (*i, (wide(p, k, s.stock.plain(*i), SMALL, false).ceil() + 20.0).min(200.0).min(across.max(40.0)))).collect();
    let chip = |(i, w): (u32, f32)| row().key(format!("chip-{i}")).label(s.stock.plain(i)).hint(tr("Deselect", "取消选择")).size(w, 32.0).px(10.0).center().radius(10.0).fill(if s.ui.is_hot(&format!("chip-{i}")) { l.full } else { l.fill }).on_press(Act::Unmark(i)).child(small(s.stock.plain(i), l.ink).cut(Cut::End));
    let mut more = |x: String| { let hot = s.ui.is_hot("rest"); let w = wide(p, k, &x, SMALL, false).ceil() + 20.0; (row().key("rest").label(&*x).size(w, 32.0).center().radius(10.0).fill(if hot { l.hover } else { [0; 4] }).on_press(Act::Full).child(small(x, if hot { l.ink } else { l.mute })), w) };
    let mut high = 38.0;
    let chips = if s.full {
        let mut lines: Vec<(Vec<El>, f32)> = vec![(vec![], 0.0)];
        for (e, w) in all.iter().map(|c| (chip(*c), c.1)).chain([more(tr("Show less", "收起").into())]) {
            if lines.last().is_some_and(|o| !o.0.is_empty() && o.1 + w > across) { lines.push((vec![], 0.0)); }
            let o = lines.last_mut().unwrap();
            o.0.push(e);
            o.1 += w + 6.0;
        }
        let total = lines.len() as f32 * 38.0 - 6.0;
        high = total.clamp(38.0, CHIPS);
        col().key("chips").grow(1.0).h(high.min(total)).gap(6.0).scroll(s.ui.chips.at).on_press(Act::Nothing).children(lines.into_iter().map(|o| row().gap(6.0).h(32.0).children(o.0)))
    } else {
        // Those that don't fit make room for how many they are.
        let need = all.iter().map(|c| c.1 + 6.0).sum::<f32>() - 6.0;
        let (mut used, mut fit) = (0.0, all.len());
        if need > across { fit = 0; for c in &all { used += c.1 + 6.0; if used + 76.0 > across && fit > 0 { break; } fit += 1; } }
        let rest = all.len() - fit;
        row().grow(1.0).gap(6.0).scroll(0.0).h(38.0).center_y().children(all[..fit].iter().map(|c| chip(*c))).children((rest > 0).then(|| more(trf!("{rest} more", "还有 {rest} 个")).0))
    };
    let hot = s.ui.is_hot("clear");
    let clear = row().size(38.0, 38.0).key("clear").label(tr("Deselect all", "全部取消")).hint(tr("Deselect all", "全部取消")).center().radius(10.0).hover(l.hover).on_press(Act::Clear).child(sign(s, Sign::Close, 18.0, if hot { l.ink } else { l.mute }));
    // Beside several lines the buttons are at the last one.
    let low = |e: El| col().h(high).child(el().h(high - 38.0)).child(e);
    Some((row().key("bar").padding(8.0).gap(6.0).radius(14.0).fill(l.card).on_press(Act::Nothing).child(chips).child(low(clear)).child(low(strong(s, l, "many", &say, how, Act::Many))), high + 16.0))
}

/// Lines of what there is to know, each with a name.
pub fn facts(l: &Tone, v: Vec<(&'static str, El)>) -> El {
    col().w_full().px(12.0).py(2.0).radius(10.0).fill(l.fill).children(v.into_iter().enumerate().map(|(n, (name, e))| {
        // A button in it is as high as the line, and one line of text is in the middle of that.
        let one = row().w_full().pt(6.5).pb(8.5).gap(14.0).child(t(name, l.mute).line(LINE)).child(e);
        if n == 0 { one } else { one.child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(l.line)) }
    }))
}
/// What's said there, in as many lines as it takes.
pub fn said(x: impl Into<String>, c: Color) -> El { t(x, c).line(LINE).cut(Cut::Wrap(12)).text_end().grow(1.0) }
/// A button there, which doesn't make the line any higher, and is this far out so that what's on it ends where texts do.
fn inline(e: El, high: f32, out: f32) -> El { el().grow(1.0).h(LINE).child(e.pin(None, Some((LINE - high) / 2.0), Some(-out), None)) }

/// What it's called, with its icon and version.
pub fn title(s: &Manager, l: &Tone, i: u32) -> El {
    let (k, title) = (&s.stock, s.stock.title(i));
    let sub = [Some(k.name(i)).filter(|n| *n != title && k.file(i).is_none()), Some(k.version(i)).filter(|v| !v.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" ");
    row().w_full().gap(14.0).center_y().child(face(s, l, i, 56.0, 1.1)).child(col().grow(1.0).child(text(title, HEAD, l.ink).bold().line(21.6).cut(Cut::Wrap(4)).w_full()).child(small(sub, l.mute).line(LINE).cut(Cut::Wrap(4)).w_full()))
}
/// How dangerous something is, and why.
pub fn danger(l: &Tone, n: u8, why: &str) -> El { alarm(l, trf!("Unsafe, danger level {n}", "不安全，危险等级 {n}"), why, l.red) }
pub fn alarm(l: &Tone, what: impl Into<String>, why: &str, c: Color) -> El { col().w_full().child(t(what, c).bold().line(LINE)).child(t(why, l.ink).line(LINE).cut(Cut::Wrap(40)).w_full()) }
/// Whether somebody has looked through its recipe, and the line that shows that.
pub const SAFE: Tr = Tr("Security review", "安全审查");
pub fn files(l: &Tone) -> (&'static str, El) { (tr("Build files", "构建文件"), inline(row().key("read").label(tr("View build files", "查看构建文件")).h(26.0).px(8.0).radius(7.0).center_y().hover(l.hover).on_press(Act::Read).child(t(tr("View", "查看"), l.ink)), 26.0, 8.0)) }

/// Those at the bottom of the details.
pub fn side_buttons(s: &Manager, l: &Tone) -> Vec<El> {
    s.side_buttons().into_iter().map(|d| {
        // It stands where 安装 does.
        let e = if matches!(d.key, "install" | "yes") { strong(s, l, d.key, d.label, d.how, d.act) } else { button(s, l, d.key, d.label, d.how, d.act) }.grow(1.0);
        lit(s, l, d.key, (4.0, 4.0), 16.0, if d.key == "remove" { e.hint(tr("Uninstall (Delete)", "卸载（Delete）")) } else { e })
    }).collect()
}
/// Around what the keys are on, and a little away from a button so that it shows on any colour. `out`: how far, across and up, and `radius` is that of the line.
pub fn lit(s: &Manager, l: &Tone, key: &str, out: (f32, f32), radius: f32, e: El) -> El { if s.is_picked(key) { e.child(el().pin(Some(-out.0), Some(-out.1), Some(-out.0), Some(-out.1)).radius(radius).ring(l.accent, 2.0)) } else { e } }
fn details(s: &Manager, p: &mut Painter, k: f32, l: &Tone, r: Rect) -> El {
    if let Some(e) = super::pages::page(s, p, k, l, r) { return e; }
    let e = col().key("side").label(tr("Details", "介绍")).padding(16.0).gap(14.0).radius(14.0).fill(l.card).scroll(s.ui.side.at).on_press(Act::Nothing);
    let (Some(at), Some(i)) = (s.at, s.now()) else { return el().key("side") };
    let (k_, list) = (&s.stock, s.prefs.view == View::List);
    let (has, bad, kind) = (k_.has(i), s.danger(i), k_.kind(i));
    let words = if let Some(n) = bad { danger(l, n, k_.why(i)) } else if has.is_some_and(|o| o.lost) { t(tr("The file is no longer where it was installed. Uninstalling removes what's left of it.", "程序文件已不在安装位置，卸载可以清除剩下的内容。"), l.amber).line(LINE).cut(Cut::Wrap(40)).w_full() } else {
        let (about, own) = (k_.about(i), k_.own_words(i));
        col().w_full().child(t(about, l.ink).line(LINE).cut(Cut::Wrap(40)).w_full()).children((list && !own.is_empty() && own != about).then(|| t(own, l.mute).line(LINE).cut(Cut::Wrap(40)).w_full()))
    };
    let mut v: Vec<(&'static str, El)> = vec![];
    let (from, about) = (s.source(i).to_owned(), s.about_source(i));
    v.push((tr("Source", "来源"), if s.has_choice() {
        let hot = s.ui.is_hot("source");
        inline(row().key("source").label(tr("Source", "来源")).hint(about).h(28.0).pl(10.0).pr(6.0).gap(4.0).radius(10.0).center_y().fill(if hot { l.hover } else { l.fill }).on_press(Act::Source).child(t(from, l.ink)).child(sign(s, Sign::Below, 14.0, l.ink)), 28.0, 6.0)
    } else { row().grow(1.0).child(el().grow(1.0)).child(t(from, l.ink).line(LINE).key(format!("from-{at}")).hint(about)) }));
    let mut add = |n: &'static str, x: String| if !x.is_empty() { v.push((n, said(x, l.ink))); };
    if k_.size(i) > 0 { add(tr("Installed size", "占用空间"), super::state::size(k_.size(i))); }
    if let Some(f) = k_.file(i) { add(tr("Location", "位置"), crate::home::tilde(f)); }
    if has.is_none() && k_.rec(i).load > 0 { add(tr("Download size", "下载"), super::state::size(k_.rec(i).load)); }
    if kind == Kind::Aur && has.is_none() {
        if bad.is_none() { v.push((SAFE.get(), if s.is_unseen(i) { said(tr("Not reviewed", "未审查"), l.amber) } else { said(tr("Reviewed by VAUR", "VAUR 已审查"), l.ink) })); }
        v.push(files(l));
    }
    if list {
        let mut add = |n: &'static str, x: String| if !x.is_empty() { v.push((n, said(x, l.ink))); };
        add(tr("Dependencies", "依赖"), k_.needs(i).into());
        add(tr("License", "许可证"), k_.licence(i).into());
        add(tr("URL", "网址"), k_.url(i).into());
        if kind == Kind::Aur { add(tr("Votes", "投票"), k_.rec(i).votes.to_string()); }
    }
    let act = row().w_full().gap(8.0).children(side_buttons(s, l));
    let e = e.child(title(s, l, i)).child(words).child(facts(l, v));
    // The buttons are at the bottom, or below everything if there's more than fits.
    let room = r[3] - e.high(p, k, r[2]) - 14.0 - 38.0;
    e.child(col().w_full().child(el().h(room.max(4.0))).child(act))
}

// What's over everything else

fn over((w, h): (f32, f32), key: &str, e: El) -> El { row().key(key).pin(Some(0.0), Some(0.0), None, None).size(w, h).center().fill([0, 0, 0, 0x55]).on_press(Act::Close).child(e) }
/// A dialog: how wide it is at most, what's left free around it, and what's around and between what it has.
pub const ASK: (f32, f32, f32, f32) = (420.0, 32.0, 22.0, 16.0);
fn dialog(s: &Manager, p: &mut Painter, k: f32, l: &Tone, d: Dialog, size: (f32, f32)) -> El {
    let c = col().key("dialog").w(ASK.0.min(size.0 - ASK.1)).padding(ASK.2).gap(ASK.3).radius(16.0).fill(l.top).border(l.edge).shadow(40.0).on_press(Act::Nothing);
    let c = match d {
        Dialog::Settings => c.child(text(tr("Settings", "设置"), HEAD, l.ink).bold().line(21.6)).child(sets(s, l, true)).child(ends(s, l, vec![("close", tr("Close", "关闭"), Kindly::Plain, Act::Close)])),
        Dialog::Review => c.child(text(tr("This package hasn't been reviewed", "软件包未经审查"), HEAD, l.ink).bold().line(21.6)).child(t(tr("Choose the AI that reviews build files.", "请选择用于审查构建文件的 AI。"), l.ink).line(LINE).cut(Cut::Wrap(4)).w_full()).child(sets(s, l, false))
            .child(ends(s, l, vec![("close", tr("Cancel", "取消"), Kindly::Plain, Act::Close), ("go", tr("Continue", "继续"), if s.is_set() { Kindly::Main } else { Kindly::Off }, Act::Chosen)])),
        Dialog::File => file(s, l, c),
        // The window is dark at once. What's asked comes a moment later.
        Dialog::Leave => if s.holds().is_some() { el() } else { super::pages::leave(s, p, k, l, size, c).shown(s.ui.card.now()) },
        Dialog::Many => super::pages::many(s, l, size.1, c),
        Dialog::Files => super::viewer::page(s, l, size, c),
    };
    over(size, "over", c)
}
/// How wide what's filled in is.
const FILL: f32 = 220.0;
/// What can be set: all of it, or only who's to look at recipes.
fn sets(s: &Manager, l: &Tone, all: bool) -> El {
    let choice = |key: &str, now: &str, act: Act| {
        let hot = s.ui.is_hot(key);
        row().key(key).label(now).h(32.0).pl(10.0).pr(8.0).gap(4.0).radius(10.0).center_y().fill(if hot { l.full } else { l.fill }).on_press(act).child(t(now, l.ink)).child(sign(s, Sign::Below, 14.0, l.ink))
    };
    let write = |n: Line, e: &TextEdit| row().w(FILL).h(32.0).px(10.0).radius(10.0).center_y().fill(l.full).child(field(e, "", TEXT, l.ink, l.mute, l.select).key(n.key()).label(n.title()).grow(1.0).on_press(Act::Line(n)));
    let first = all.then(|| (tr("AUR source", "AUR 来源"), choice("aurs", s.prefs.aur.title(), Act::Aurs)));
    let lines = Line::of(s.prefs.ai).iter().filter_map(|n| Some((n.title(), write(*n, s.setup.as_ref()?.line(*n)), None)));
    let place = all.then(|| (tr("AppImage location", "AppImage 位置"), choice("places", &brief(&crate::home::tilde(&crate::home::place_of(&s.prefs.images))), Act::Places), placed(s, l)));
    facts(l, vec![]).children(first.into_iter().map(|(n, e)| (n, e, None)).chain(place).chain([(tr("AI review", "AI 审查"), choice("reviews", s.prefs.ai.unwrap_or_default().title(), Act::Reviews), None)]).chain(lines).enumerate().map(|(n, (name, e, note))| {
        let one = col().w_full().child(row().w_full().h(46.0).gap(14.0).center_y().child(t(name, l.ink).grow(1.0)).child(e)).children(note.map(|n| col().w_full().pb(12.0).child(n.line(18.0).cut(Cut::Wrap(4)).w_full())));
        if n == 0 { one } else { one.child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(l.line)) }
    }))
}
/// A path where there isn't much room: if it's long, only where it ends.
fn brief(p: &str) -> String {
    const MOST: usize = 24;
    let n = p.chars().count();
    if n <= MOST { return p.into(); }
    let end: String = p.chars().skip(n - MOST).collect();
    // Only whole names, if the last one isn't too long itself.
    format!("…{}", end.find('/').map_or(&*end, |i| &end[i..]))
}
/// What there is to say about the folder for AppImages.
fn placed(s: &Manager, l: &Tone) -> Option<El> {
    use super::state::Placed;
    use crate::home::Odd;
    let why = |o: Odd| match o { Odd::Gone => tr("the folder doesn't exist", "文件夹不存在"), Odd::File => tr("it isn't a folder", "它不是文件夹"), Odd::Shut => tr("no permission to write there", "没有写入权限"), Odd::Still => tr("files there can't be run", "其中的文件不能运行"), Odd::Fleeting => tr("files there get cleaned up", "其中的文件会被清理"), Odd::Name => tr("its name has unsupported characters", "名称中有不支持的字符") };
    Some(match &s.place {
        Placed::Not(p, o) => { let (p, o) = (crate::home::tilde(p), why(*o)); let p: String = p.chars().map(|c| if crate::formats::is_unseen(c) { '\u{fffd}' } else { c }).collect(); small(trf!("Can't use {p}: {o}", "无法使用 {p}：{o}"), l.red) }
        Placed::Now(o) => { let o = why(*o); small(trf!("Can't install there now: {o}", "现在无法安装到这里：{o}"), l.amber) }
        Placed::Nobody => small(tr("Couldn't open the file chooser", "无法打开文件选择窗口"), l.red),
        Placed::Fine => if s.has_elsewhere() { small(tr("Installed AppImages stay where they are", "已安装的 AppImage 留在原来的位置"), l.mute) } else { return None },
    })
}
/// What the file is that somebody has chosen, and what there is to do with it.
fn file(s: &Manager, l: &Tone, c: El) -> El {
    let Some(f) = &s.file else { return c };
    let head = |p: El, title: &str| row().w_full().gap(14.0).center_y().child(row().size(56.0, 56.0).center().child(p)).child(col().grow(1.0).child(text(title, HEAD, l.ink).bold().line(21.6).cut(Cut::Wrap(4)).w_full()).children((!f.name.is_empty()).then(|| small(&*f.name, l.mute).line(LINE).cut(Cut::Wrap(4)).w_full())));
    let warn = |title: &str| head(picture(crate::warn::sign(s.pics.scale.get(), 45.0), 45.0, [255; 4]).h(45.0 * crate::warn::HIGH), title);
    let own = |flat: bool| head(s.stock.find(flat, &f.id).map_or_else(|| picture(Some(s.pics.sign(Sign::Cube, 44.8, 1.1)), 44.8, l.mute), |i| face(s, l, i, 56.0, 1.1)), &f.title);
    let c = match &f.page {
        Page::Reading => c.child(own(false)),
        Page::Package => {
            let (who, ink) = match &f.sign { None => (String::new(), l.ink), Some(crate::app::Sign::Repo(r)) => (super::state::source(r).to_owned(), l.ink), Some(crate::app::Sign::By(n)) => (n.clone(), l.ink), Some(crate::app::Sign::Strange) => (tr("Unknown signature", "未知签名").into(), l.amber), Some(_) => (tr("Not signed", "没有签名").into(), l.amber) };
            c.child(own(false)).child(facts(l, vec![(tr("Source", "来源"), said(who, ink))]))
        }
        Page::Image => c.child(own(false)),
        Page::Flat(_) => c.child(own(true)).child(facts(l, vec![(tr("Source", "来源"), said("Flathub", l.ink))])),
        Page::Search => c.child(warn(tr("This package isn't supported", "不支持此安装包"))).child(row().gap(8.0).center_y().child(turning(s, l)).child(t(tr("Looking for a matching package…", "正在查找适配的软件包…"), l.mute).line(LINE))),
        Page::Match(o) => {
            let i = s.found();
            let title = i.map(|i| s.stock.title(i)).or(o.title.as_deref()).unwrap_or(&o.name);
            let from = i.map_or(&*o.from, |i| s.stock.from(i));
            let icon = i.map_or_else(|| row().size(36.0, 36.0).center().child(picture(Some(s.pics.sign(Sign::Cube, 28.8, 1.1)), 28.8, l.mute)), |i| face(s, l, i, 36.0, 1.1));
            let one = row().w_full().py(7.0).gap(14.0).center_y().child(icon).child(col().grow(1.0).child(t(title, l.ink).bold().line(LINE).cut(Cut::End)).child(small(format!("{} {} · {from}", o.name, o.version), l.mute).line(LINE).cut(Cut::End)));
            c.child(warn(tr("This package isn't supported", "不支持此安装包"))).child(t(tr("A matching package was found. Install it?", "已自动为您找到适配的软件包，是否安装？"), l.ink).line(LINE).cut(Cut::Wrap(3)).w_full()).child(facts(l, vec![]).child(one))
        }
        Page::Nothing => c.child(warn(tr("No matching package found", "没有找到适配的软件包"))),
        Page::Bad(why) => c.child(warn(why)),
    };
    c.child(ends(s, l, super::pages::asked(s)))
}
/// The buttons of a dialog, at its right.
pub fn ends(s: &Manager, l: &Tone, v: Vec<(&str, &str, Kindly, Act)>) -> El {
    row().w_full().pt(4.0).gap(8.0).child(el().grow(1.0)).children(v.into_iter().map(|(key, n, how, act)| lit(s, l, key, (4.0, 4.0), 14.0, least(button(s, l, key, n, how, act).h(36.0).radius(10.0), 84.0 - 32.0))))
}
/// What's on it is in the middle of at least that much room.
fn least(mut e: El, w: f32) -> El { let on = std::mem::take(&mut e.kids); e.child(col().center_x().children(on).child(el().size(w, 0.0))) }
/// Over all of it, on the window's own background, while a file is held over it.
pub fn drop(s: &Manager) -> El {
    let l = &s.tone;
    col().key("drop").center().gap(14.0).on_press(Act::Nothing).child(picture(Some(s.pics.sign(Sign::Cube, 80.0, 1.1)), 80.0, l.accent)).child(text(tr("Drop to install", "松开即可安装"), HEAD, l.ink).bold())
}

// Menus

pub fn menu_id(m: &Menu, top: bool) -> u64 { m.id * 256 + if top { 255 } else { m.sub.unwrap_or(0) as u64 } }
fn height(v: &[Item]) -> f32 { v.iter().map(|i| if *i == Item::Line { RULE } else { ENTRY }).sum::<f32>() + MENU_PAD * 2.0 }
/// How wide the menu and the one beside it have to be.
pub fn measure(m: &Menu, p: &mut Painter, k: f32) -> [f32; 2] {
    let mut of = |v: &[Item], least: f32| v.iter().map(|i| match i {
        Item::Line => 0.0,
        Item::Do { label, key, .. } => wide(p, k, label, TEXT, false) + if key.is_empty() { 0.0 } else { 28.0 + wide(p, k, key, SMALL, false) },
        Item::Sub { label, .. } => wide(p, k, label, TEXT, false) + 10.0 + 14.0,
    } + 27.0 + 20.0 + MENU_PAD * 2.0).fold(least, f32::max).ceil();
    let sub = m.items.iter().find_map(|i| if let Item::Sub { items, .. } = i { Some(items) } else { None });
    [of(&m.items, m.least), sub.map_or(0.0, |v| of(v, 150.0))]
}
pub fn popups(m: &Menu, first: Option<&El>) -> Vec<qingqi::window::Popup> {
    use qingqi::window::{Popup, Side};
    let Some(w) = m.wide else { return vec![] };
    let mut v = vec![Popup { id: menu_id(m, true), at: m.at, side: m.side, size: (w[0], height(&m.items)) }];
    // Its first entry is level with the one it opens from. What's between them is a part of it, on whichever side it opens.
    if let Some(e) = m.sub.and_then(|i| first?.find(&|e| e.key == format!("entry-true-{i}"))) { v.push(Popup { id: menu_id(m, false), at: [0.0, e.rect[1] - AROUND - MENU_PAD, w[0], ENTRY + MENU_PAD * 2.0], side: Side::Beside, size: (w[1] + APART * 2.0, height(m.list(false))) }); }
    v
}
pub fn menu(s: &Manager, m: &Menu, top: bool) -> El {
    let l = &s.tone;
    let e = col().key(if top { "menu" } else { "sub" }).padding(MENU_PAD).radius(16.0).fill(l.top).border(l.edge).shadow(28.0).on_press(Act::Nothing).children(m.list(top).iter().enumerate().map(|(i, it)| {
        let key = format!("entry-{top}-{i}");
        let base = |label: &str, g: Option<Sign>, c: Color| row().key(&*key).label(label).h(ENTRY).w_full().px(10.0).gap(10.0).center_y().radius(10.0).hover(l.hover).on_press(Act::Entry(top, i)).child(g.map_or_else(|| el().size(17.0, 17.0), |g| sign(s, g, 17.0, l.ink))).child(t(label, c).grow(1.0));
        match it {
            Item::Line => col().h(RULE).w_full().px(10.0).pt(4.0).child(el().h(1.0).w_full().fill(l.line)),
            Item::Do { label, sign, key, about, cmd } => base(label, *sign, if *cmd == super::menu::Cmd::Remove { l.red } else { l.ink }).hint(*about).children((!key.is_empty()).then(|| small(*key, l.mute))),
            Item::Sub { label, sign: g, .. } => { let e = base(label, Some(*g), l.ink).child(sign(s, Sign::Beside, 14.0, l.mute)); if top && m.sub == Some(i) { e.fill(l.hover).hover([0; 4]) } else { e } }
        }
    }));
    if top { e } else { row().px(APART).child(e.grow(1.0)) }
}
