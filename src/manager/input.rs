//! What the pointer and the keys do, and one frame after the other.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use qingqi::edit::{Did, TextEdit};
use qingqi::el::Grip;
use qingqi::fade::Fade;
use qingqi::font::Fonts;
use qingqi::hint::{About, Hint};
use qingqi::keys::{Key, Mods};
use qingqi::font::Style;
use qingqi::paint::{Painter, Pixels};
use qingqi::scroll::Scroll;
use qingqi::way::Way;
use qingqi::window::{AROUND, Button, Cursor, Event, Popup, Program, Side, Take, Window};

use super::menu::{self, Cmd};
use super::pics::Pics;
use super::prefs::{Prefs, SIDE, SIDES};
use super::setup::Line;
use super::state::{Act, Dialog, Job, Manager, Strip};
use super::stock::{Tab, View};
use super::view::{self, El, LINE, Room};
use super::viewer;
use super::tasks::{At, Task};
use crate::brush::{Ring, slope};
use crate::install::Doing;

/// How long the sidebar, the search and cards that change their place take.
const SLIDE: f32 = 0.2;
const FIND: f32 = 0.18;
/// Cards from further away than this come at once.
const FAR: f32 = 900.0;
/// Nobody has read a question that has only been there for so long. A yes before that was meant for something else.
const READ: Duration = Duration::from_millis(400);
/// Half a page of cards, and of lines.
const HALF: [usize; 2] = [3, 8];
/// How long the first picture waits for the list, and for icons once that's there.
const LIST: Duration = Duration::from_millis(400);
const ICONS: Duration = Duration::from_millis(60);
/// A turn of the sign that something goes on, and its steps.
const TURN: Duration = Duration::from_millis(800);
const STEPS: u32 = 24;

/// What's held down.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Held { #[default] None, /** Something that does what it does once it's let go. */ On(String), /** The sidebar's edge: where that was, and how wide it was. */ Grip(f32, f32), Bar(Strip, f32), /** Text is being selected. */ Text }

pub struct Ui {
    /** The window's own buttons, where we have to draw them. */ pub frame: Option<qingqi::bar::Bar>,
    pub hot: String, pub held: Held, /** The dialog that was open at the first of several quick presses. */ first: Option<Dialog>, /** What's asked before something goes, and since when that can be seen. */ pub asked: Option<(u64, Instant)>, mouse: Option<(f32, f32)>, tree: El, /** The open menus with their numbers and places. */ menus: Vec<(u64, [f32; 4], El)>, /** The keys have moved the light, and the pointer has been here since. */ keyed: Option<(f32, f32)>,
    pub list: Scroll, pub side: Scroll, pub chips: Scroll, pub tabs: Scroll, pub tasks: Scroll, /** The text of a recipe, and the names of its files. */ pub file: Scroll, pub names: Scroll, /** What goes with a program, and how much of that dialog is there. */ pub leave: Scroll, pub card: Way, hint: Hint,
    /** How much of the sidebar and of the search is there. */ pub nav: Way, pub find: Way, /** What was searched for, while the search goes. */ pub said: TextEdit, /** The dialog, what's held over the window, and the list of jobs. */ pub fades: (Fade<Act>, Fade<Act>, Fade<Act>), /** The dialog that's fading in or was there last. */
    /** What's popular has been asked for since the page was opened. */ pub tried: bool, /** The chosen one is to be in sight. */ pub reveal: bool,
    /** Where cards were in the last frame, and of which list, in a window of which size. */ laid: Vec<(u32, [f32; 2])>, of: (u32, usize, (f32, f32), View, Tab, bool), slides: (HashMap<u32, [f32; 2]>, Way),
    room: Room, ground: Option<(Rc<Pixels>, [[u8; 4]; 2])>, spin: (Instant, std::cell::RefCell<Vec<Rc<Pixels>>>, std::cell::Cell<bool>), family: String, began: Instant, came: Option<Instant>,
    /** Rings around icons: where their dots are, and those that are drawn, of these colours. */ rings: std::cell::RefCell<(Vec<Ring>, HashMap<(u32, u32), Rc<Pixels>>, [[u8; 4]; 2])>, /** The seconds that builds had taken in the last frame. */ secs: u64,
}
/// So many different rings are kept. More than there are jobs in sight, and few enough to be nothing.
const RINGS: usize = 48;
/// The finest step a ring moves in.
const STEP: f32 = 720.0;
impl Ui {
    pub fn new(p: &Prefs, began: Instant) -> Self {
        Ui { frame: None, hot: String::new(), held: Held::None, first: None, asked: None, mouse: None, tree: qingqi::el::el(), menus: vec![], keyed: None, list: Scroll::default(), side: Scroll::default(), chips: Scroll::default(), tabs: Scroll::default(), tasks: Scroll::default(), file: Scroll::default(), names: Scroll::default(), leave: Scroll::default(), card: Way::new(0.0, FIND), hint: Hint::default(), nav: Way::new(p.side as u8 as f32, SLIDE), find: Way::new(0.0, FIND), said: TextEdit::default(), fades: Default::default(), tried: false, reveal: false,
            laid: vec![], of: (0, 0, (0.0, 0.0), View::Cards, Tab::Get(0), false), slides: (HashMap::new(), Way::new(0.0, SLIDE)), room: Room::default(), ground: None, spin: (Instant::now(), Default::default(), Default::default()), family: String::new(), began, came: None, rings: Default::default(), secs: 0 }
    }
    /// Whether a press belongs to one before it that was made while another dialog was open, or none.
    fn is_late(&mut self, clicks: u32, now: Option<Dialog>) -> bool { if clicks < 2 { self.first = now; } self.first != now }
    pub fn is_hot(&self, key: &str) -> bool { self.hot == key }
    pub fn grips(&self) -> bool { matches!(self.held, Held::Grip(..)) }
    pub fn strip(&self, s: Strip) -> &Scroll { match s { Strip::List => &self.list, Strip::Details => &self.side, Strip::Chips => &self.chips, Strip::Tasks => &self.tasks, Strip::File => &self.file, Strip::Leave => &self.leave } }
    fn strip_mut(&mut self, s: Strip) -> &mut Scroll { match s { Strip::List => &mut self.list, Strip::Details => &mut self.side, Strip::Chips => &mut self.chips, Strip::Tasks => &mut self.tasks, Strip::File => &mut self.file, Strip::Leave => &mut self.leave } }
    /// How far a card still is from its place.
    pub fn slid(&self, i: u32) -> (f32, f32) { if !self.slides.1.moving() { return (0.0, 0.0); } let left = self.slides.1.now(); self.slides.0.get(&i).map_or((0.0, 0.0), |d| (d[0] * left, d[1] * left)) }
    /// Which places of the list are in sight, and how many are beside each other.
    pub fn in_sight(&self, v: View, n: usize) -> std::ops::Range<usize> { self.room.seen(v, n, self.list.at, self.list.view) }
    pub fn cols(&self) -> usize { if self.of.3 == View::Cards { self.room.cols.max(1) } else { 1 } }
    /// Another list has them by other numbers. What's under the pointer or held goes on being that, but nothing can be pressed until it's drawn again.
    pub fn follow(&mut self, to: &dyn Fn(u32) -> Option<u32>) {
        let key = |k: &str| match k.rsplit_once('-') { Some((a @ ("item" | "do" | "mark"), n)) => n.parse().ok().and_then(to).map_or_else(String::new, |n| format!("{a}-{n}")), _ => k.to_owned() };
        self.hot = key(&self.hot);
        if let Held::On(k) = &self.held { let k = key(k); self.held = if k.is_empty() { Held::None } else { Held::On(k) }; }
        self.laid = self.laid.iter().filter_map(|(i, p)| Some((to(*i)?, *p))).collect();
        self.slides.0.clear();
        self.tree = qingqi::el::el();
    }
    /// The ring that turns while something goes on, and the part of it that's lit. Seeing it keeps the frames coming.
    pub fn turning(&self, p: &Pics) -> (Rc<Pixels>, Rc<Pixels>) {
        self.spin.2.set(true);
        let mut v = self.spin.1.borrow_mut();
        let px = (14.0 * p.scale.get()).round() as u32;
        if v.first().is_none_or(|o| o.w != px) {
            let arc = |from: f32, part: f32| (0..=24).map(|i| { let (y, x) = ((from + part * i as f32 / 24.0) * std::f32::consts::TAU).sin_cos(); [7.0 + 6.0 * x, 7.0 + 6.0 * y] }).collect::<Vec<_>>();
            *v = std::iter::once((0.0, 1.0)).chain((0..STEPS).map(|n| (n as f32 / STEPS as f32, 0.25))).map(|(a, b)| Rc::new(qingqi::widgets::symbol(p.id(), px, 14.0, &[(&arc(a, b), 2.0)]))).collect();
        }
        let n = (self.spin.0.elapsed().as_millis() * u128::from(STEPS) / TURN.as_millis()) as usize % STEPS as usize;
        (v[0].clone(), v[n + 1].clone())
    }
    /// A ring `size` points wide with a line of `line`, of which so much is filled.
    pub fn ring(&self, p: &Pics, size: f32, line: f32, part: f32, full: [u8; 4], rest: [u8; 4]) -> Rc<Pixels> {
        let (k, mut r) = (p.scale.get(), self.rings.borrow_mut());
        let (side, step) = ((size * k).round() as u32, (part.clamp(0.0, 1.0) * STEP) as u32);
        let (rings, drawn, colours) = &mut *r;
        if *colours != [full, rest] || drawn.len() >= RINGS { drawn.clear(); *colours = [full, rest]; }
        if let Some(o) = drawn.get(&(side, step)) { return o.clone(); }
        if rings.len() > 6 { rings.clear(); }
        let n = rings.iter().position(|r| r.is_for(side)).unwrap_or_else(|| { rings.push(Ring::at_edge(side, line * k)); rings.len() - 1 });
        let x = rings[n].draw(p.id(), step as f32 / STEP, None, full, rest);
        drawn.insert((side, step), x.clone());
        x
    }
    /// The menu there, and where that is on it.
    fn menu_at(&self, x: f32, y: f32) -> Option<(&[f32; 4], &El, f32, f32)> { self.menus.iter().rev().find(|(_, r, _)| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]).map(|(_, r, e)| (r, e, x - r[0] + AROUND, y - r[1] + AROUND)) }
    /// Nothing in the window while a menu is open.
    fn under(&self, x: f32, y: f32, want: &impl Fn(&El) -> bool) -> Option<&El> { if self.menus.is_empty() { self.tree.hit(x, y, want) } else { let (_, e, x, y) = self.menu_at(x, y)?; e.hit(x, y, want) } }
    /// What there is to say about what's there.
    fn about(&self, x: f32, y: f32) -> Option<About> { self.about_in(&self.tree, x, y) }
    fn about_in(&self, tree: &El, x: f32, y: f32) -> Option<About> {
        let want = |e: &El| e.hint.is_some() || e.action.is_some();
        if self.menus.is_empty() { return About::of(tree.hit(x, y, &want)?); }
        let (r, e, mx, my) = self.menu_at(x, y)?;
        Self::on_menu(r, e.hit(mx, my, &want)?)
    }
    fn on_menu(r: &[f32; 4], e: &El) -> Option<About> { About::of(e).map(|a| About { at: [e.rect[0] - AROUND + r[0], e.rect[1] - AROUND + r[1], e.rect[2], e.rect[3]], within: Some(*r), ..a }) }
    /// Once there's no menu any more, nothing of it's left either, nor what was said about it.
    fn tidy(&mut self, menu: bool) { if !menu && !self.menus.is_empty() { self.menus.clear(); self.hint.enough(); } }
    /// Puts the light there, or nowhere.
    pub fn light(&mut self, key: Option<String>) { self.hot = key.unwrap_or_default(); self.keyed = None; }
}

fn within(r: [f32; 4], x: f32, y: f32) -> bool { x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3] }

impl Manager {
    /// The last lines of the job that's shown, and how long those that build have been at it. True if anything of that's new.
    fn hear_tasks(&mut self) -> bool {
        if self.tasks.is_empty() { return false; }
        let id = self.shown_task().map(|t| t.id);
        let new = id.and_then(|id| self.task_mut(id)).is_some_and(Task::hear);
        let secs = self.tasks.iter().filter(|t| t.at == At::Run(Doing::Build)).map(|t| t.since.elapsed().as_secs()).sum();
        new | (std::mem::replace(&mut self.ui.secs, secs) != secs)
    }
    fn act(&mut self, a: Act, w: &mut Window) {
        match a {
            Act::Frame(c) => w.control(c),
            Act::Nothing | Act::Side | Act::Field | Act::Grip | Act::Bar(_) => {}
            Act::Blank => if !self.is_searching() { self.stop_finding(); },
            Act::More => { let v = menu::main(self); self.menu_by("more", v, 200.0, false); }
            Act::Find => if self.finding { self.stop_finding(); } else { self.find(); },
            Act::View => self.view(if self.prefs.view == View::List { View::Cards } else { View::List }),
            Act::Ups => self.go(if self.tab == Tab::Up && !self.is_searching() { Tab::Get(0) } else { Tab::Up }),
            Act::All => self.work(Job::All),
            Act::Tab(t) => self.go(t),
            Act::Item(i) => { if !self.is_searching() { self.finding = false; } self.aim(i); }
            Act::Get(i) => self.install(i), Act::Open(i) => self.open(i), Act::Renew(i) => self.renew(i),
            Act::Mark(i) | Act::Unmark(i) => self.mark(i),
            Act::Clear => self.untick(), Act::Full => { self.full ^= true; self.ui.chips.to(0.0); } Act::Many => self.many(),
            Act::Source => { let v = menu::sources(self); self.menu_by("source", v, 152.0, true); }
            Act::Read => self.read(), Act::Sheet(n) => self.turn_sheet(n), Act::Remove => self.remove(), Act::Start => if let Some(i) = self.now() { self.open(i); },
            Act::Install => if let Some(i) = self.now() { self.work(Job::Install(vec![i])); },
            Act::Wider => { self.tab = Tab::Get(0); self.typed(); }
            Act::Close => self.close(),
            Act::Tasks => { let on = !self.panel; self.panel(on, None); }
            Act::Task(id) => self.show_task(id), Act::Over(n) => self.show_over(n),
            Act::Stop(id) => self.stop_task(id), Act::Agree(id) => self.agree_task(id), Act::Again(id) => self.again(id),
            Act::Log(id) => if let Some(f) = self.task_mut(id).and_then(|t| t.log_file()) { crate::starts::log(f, &self.focus); },
            Act::Tick(n) => self.tick(n), Act::Spare => self.tick_spare(), Act::Whole => if let Some(l) = &mut self.leaving { l.all ^= true; self.picks.show = true; }, Act::Gone | Act::AllGone => self.yes(),
            Act::Take => self.take_file(),
            Act::Run => if let Some(f) = &mut self.file { f.run(&self.focus); },
            Act::Line(_) => {}
            Act::Chosen => self.chosen_ai(), Act::Judge(id) => self.look_through(id),
            Act::Aurs => { let v = menu::aurs(self); self.menu_by("aurs", v, 152.0, true); }
            Act::Reviews => { let v = menu::reviews(self); self.menu_by("reviews", v, 152.0, true); }
            Act::Places => { let v = menu::places(self); self.menu_by("places", v, 152.0, true); }
            Act::Entry(top, i) => {
                let Some(m) = &mut self.menu else { return };
                if let Some(c) = m.choice(top, i) { self.menu = None; self.run(c, w); } else if top && m.is_sub(i) { m.sub = Some(i); }
            }
        }
        if self.chosen.is_empty() { self.full = false; }
    }
    /// The text that's being written, and what it's called in the window.
    fn edit(&mut self) -> Option<(&mut TextEdit, &'static str)> {
        if self.dialog.is_none() { return Some((&mut self.words, "words")); }
        // Only those two have something to write in.
        let s = self.setup.as_mut().filter(|_| matches!(self.dialog, Some(Dialog::Settings | Dialog::Review)))?;
        s.on.map(|l| (s.line_mut(l), l.key()))
    }
    /// It has changed.
    fn wrote(&mut self) {
        if self.dialog.is_none() { return self.typed(); }
        if let Some((s, l)) = self.setup.as_ref().and_then(|s| Some((s, s.on?))) { s.keep(&mut self.prefs, l); }
    }
    /// Keys while a text is written that they don't mean anything else to.
    fn write_key(&mut self, k: &Key, w: &mut Window) {
        let Some((e, _)) = self.edit() else { return };
        match e.press(k, w.key_mods()) {
            Did::Typed => self.wrote(),
            Did::Copy(t) if !t.is_empty() => w.copy_text(&t), Did::Cut(t) if !t.is_empty() => { w.copy_text(&t); self.wrote(); }
            Did::Paste => { w.read("text/plain;charset=utf-8"); }
            _ => {}
        }
    }
    /// Where in it the pointer is.
    fn byte_at(&self, x: f32) -> Option<usize> {
        let (e, key) = if self.dialog.is_none() { (&self.words, "words") } else { let s = self.setup.as_ref()?; (s.line(s.on?), s.on?.key()) };
        Some(self.ui.tree.find(&|e| e.key == key)?.byte_at(e, x))
    }
    /// Goes to another file of the recipe.
    fn turn_sheet(&mut self, n: usize) {
        if !self.reading.as_mut().is_some_and(|r| r.turn(n)) { return; }
        self.ui.file.to(0.0);
        self.ui.names.show(n as f32 * viewer::NAMES.1, viewer::NAMES.1, 0.0);
    }
    /// Keys while a recipe is read.
    fn read_key(&mut self, k: &Key) {
        let (at, page) = (self.reading.as_ref().map_or(0, |r| r.at), (self.ui.file.view - viewer::HIGH * 2.0).max(viewer::HIGH));
        let by = match k {
            Key::Left => return self.turn_sheet(at.wrapping_sub(1)), Key::Right | Key::Tab => return self.turn_sheet(at + 1),
            Key::Down | Key::Command('j') => viewer::HIGH * 3.0, Key::Up | Key::Command('k') => viewer::HIGH * -3.0, Key::PageDown | Key::Command('d') => page, Key::PageUp | Key::Command('u') => -page,
            Key::Home => -1e9, Key::End => 1e9, _ => return,
        };
        let f = &mut self.ui.file;
        f.to((f.at + by).clamp(0.0, (f.total - f.view).max(0.0)));
        f.bar.turn();
    }
    fn find(&mut self) { if self.dialog.is_none() { self.unpick(); self.finding = true; let n = self.words.text.len(); self.words.set_selection(0, n); } }
    /// Opens the menu of a button below it, a little away. `end` has their right edges in one line.
    fn menu_by(&mut self, key: &str, v: Vec<menu::Item>, least: f32, end: bool) {
        let Some(r) = self.ui.tree.find(&|e| e.key == key).map(|e| e.rect) else { return };
        self.menu_at([r[0], r[1], if end { -r[2] } else { r[2] }, r[3] + 4.0], Side::Below, v, least);
    }

    fn down(&mut self, b: Button, x: f32, y: f32, clicks: u32, w: &mut Window) {
        // The second press of a double click was meant for what was there at the first, not for a dialog that has come or gone since.
        if self.ui.is_late(clicks, self.dialog) { return; }
        self.unpick();
        self.ui.hint.enough();
        // Beside an open menu a press only closes that. The right button goes on to open another one there.
        if self.menu.is_some() && self.ui.menu_at(x, y).is_none() { self.menu = None; self.ui.menus.clear(); if b != Button::Right { return; } }
        // Where there's nothing on the bar it moves the window.
        let on = if self.ui.menu_at(x, y).is_some() { Grip::No } else { self.ui.tree.grip_at(x, y, &is_ground) };
        if w.grip(on, b, x, y, clicks) { return; }
        let Some((act, key, rect)) = self.ui.under(x, y, &|e| e.action.is_some()).and_then(|e| Some((e.action.clone()?, e.key.clone(), e.rect))) else { return };
        // Beside the list of jobs a press closes that, and still does what it's for.
        if self.panel && !self.ui.tree.find(&|e| e.key == "tasks").is_some_and(|e| within(e.rect, x, y)) { self.panel(false, None); if act == Act::Tasks { return; } }
        if b == Button::Right { return self.right(act, x, y); }
        if b != Button::Left { return; }
        match act {
            Act::Grip if clicks == 2 => { self.prefs.wide = SIDE; self.prefs.save(); }
            Act::Grip => self.ui.held = Held::Grip(x, self.prefs.wide),
            Act::Bar(s) => { let sc = self.ui.strip_mut(s); let g = sc.grab(y - rect[1]); sc.drag(y - rect[1], g); self.ui.held = Held::Bar(s, g); }
            Act::Field | Act::Line(_) => {
                if let Act::Line(l) = act { if let Some(s) = &mut self.setup { s.on = Some(l); } } else { self.finding = true; }
                let to = self.byte_at(x).unwrap_or(0);
                let Some((e, _)) = self.edit() else { return };
                if clicks == 2 { let n = e.text.len(); e.set_selection(0, n); } else { e.go(to, w.mods().shift); self.ui.held = Held::Text; }
            }
            // What's only shown doesn't have to wait for the button to be let go.
            Act::Item(_) | Act::More | Act::Tasks | Act::Source | Act::Aurs | Act::Reviews | Act::Places | Act::Blank => self.act(act, w),
            // It may be something else by the time the button is let go.
            Act::Nothing => {}
            _ => self.ui.held = Held::On(key),
        }
    }
    fn right(&mut self, a: Act, x: f32, y: f32) {
        if self.dialog.is_some() { return; }
        let v = match a {
            Act::Item(i) | Act::Mark(i) => { self.aim(i); menu::program(self) }
            // The button on a card belongs to the card.
            Act::Get(c) | Act::Open(c) | Act::Renew(c) => { if let Some(i) = self.items.iter().copied().find(|i| self.source_of(*i) == c) { self.aim(i); } menu::program(self) }
            Act::Side | Act::Tab(_) => menu::side(),
            Act::Blank | Act::Unmark(_) | Act::Clear | Act::Full | Act::Many | Act::Bar(Strip::List) => menu::blank(self),
            _ => return,
        };
        self.menu_at([x, y, 1.0, 1.0], Side::Below, v, 200.0);
    }
    fn up(&mut self, x: f32, y: f32, w: &mut Window) {
        match std::mem::take(&mut self.ui.held) {
            Held::Grip(..) => self.prefs.save(),
            Held::On(key) => if let Some(a) = self.ui.under(x, y, &|e| e.action.is_some()).filter(|e| e.key == key).and_then(|e| e.action.clone()) { self.act(a, w); },
            _ => {}
        }
        self.point(w);
    }
    /// What's under the pointer now. True if that's something else.
    fn point(&mut self, w: &mut Window) -> bool {
        let Some((x, y)) = self.ui.mouse else { return false };
        // A menu that opened under it doesn't take the light from the keys.
        if self.ui.keyed.is_some_and(|k| (k.0 - x).abs() < 1.0 && (k.1 - y).abs() < 1.0) { return false; }
        self.ui.keyed = None;
        let e = self.ui.under(x, y, &|e| e.action.is_some());
        let (key, act) = e.map_or((String::new(), None), |e| (e.key.clone(), e.action.clone()));
        w.set_cursor(cursor(&key, act.as_ref()));
        // The one beside it opens under the pointer, and goes once that's on another entry.
        if let Some(Act::Entry(true, i)) = act && let Some(m) = &mut self.menu { m.sub = m.is_sub(i).then_some(i); }
        let about = self.ui.about(x, y);
        let new = self.ui.hint.over(about);
        let other = self.ui.hot != key;
        self.ui.hot = key;
        other || new
    }
    fn motion(&mut self, x: f32, y: f32, w: &mut Window) {
        self.ui.mouse = Some((x, y));
        match self.ui.held {
            Held::Grip(from, wide) => { self.prefs.wide = (wide + x - from).round().clamp(SIDES.0, SIDES.1); w.redraw(); }
            Held::Bar(s, grab) => { let top = self.ui.tree.find(&|e| e.key == s.key()).map_or(0.0, |e| e.rect[1]); self.ui.strip_mut(s).drag(y - top, grab); w.redraw(); }
            Held::Text => { if let Some(to) = self.byte_at(x) && let Some((e, _)) = self.edit() { e.go(to, true); } w.redraw(); }
            Held::On(_) => {}
            Held::None => if self.point(w) { if self.menu.is_some() { w.redraw_popups(); } w.redraw(); },
        }
        self.later(w);
    }
    /// Asks to be woken for what comes by itself.
    fn later(&self, w: &mut Window) {
        let u = &self.ui;
        if self.tasks.iter().any(Task::has_begun) { w.wake_after(super::tasks::LINES); }
        if let Some(d) = self.holds() { w.wake_after(d); }
        for t in [u.hint.next(), u.list.bar.next(), u.side.bar.next(), u.chips.bar.next(), u.tasks.bar.next(), u.file.bar.next(), u.leave.bar.next()].into_iter().flatten() { w.wake_after(t.saturating_duration_since(Instant::now())); }
    }

    fn wheel(&mut self, (dx, dy): (f32, f32), wheel: bool, end: bool, w: &mut Window) {
        let Some((x, y)) = self.ui.mouse.filter(|_| self.menu.is_none()) else { return };
        let on = |r: [f32; 4]| within(r, x, y);
        if self.panel && self.ui.tree.find(&|e| e.key == "tasks").is_some_and(|e| on(e.rect)) { self.ui.hint.enough(); self.ui.tasks.wheel(dy, wheel, end); return w.redraw(); }
        if self.dialog == Some(Dialog::Files) {
            let names = self.ui.tree.find(&|e| e.key == "sheets").is_some_and(|e| on(e.rect));
            if names { self.ui.names.wheel(dy, wheel, end); } else { self.ui.file.wheel(dy, wheel, end); }
            return w.redraw();
        }
        if self.dialog == Some(Dialog::Leave) { self.ui.leave.wheel(dy, wheel, end); return w.redraw(); }
        if self.dialog.is_some() { return; }
        let r = self.ui.room;
        let chips = self.full && self.ui.tree.find(&|e| e.key == "chips").is_some_and(|e| on(e.rect));
        if self.ui.hint.enough() { w.redraw(); }
        let (sc, by) = if chips { (&mut self.ui.chips, dy) } else if on(r.side) { (&mut self.ui.side, dy) } else if on(r.nav) { (&mut self.ui.tabs, if r.low && dx != 0.0 { dx } else { dy }) } else if on(r.list) { (&mut self.ui.list, dy) } else { return };
        sc.wheel(by, wheel, end);
        w.redraw();
    }

    fn key(&mut self, k: Key, w: &mut Window) {
        let m = w.key_mods();
        let plain = !m.alt && !m.logo;
        if self.menu.is_some() {
            if self.menu_key(&k, w) { return; }
            // Any other key means something else.
            if k != Key::Menu { self.menu = None; self.ui.light(None); }
        }
        self.ui.hint.enough();
        self.check_picks();
        let cmd = match k {
            Key::Command('1') => Some(Cmd::View(View::Cards)), Key::Command('2') => Some(Cmd::View(View::List)),
            Key::Command('o') => Some(Cmd::File), Key::Command('b') => Some(Cmd::Side), Key::Function(5) => Some(Cmd::Refresh),
            Key::Command('f') => { if !w.is_repeat() { self.find(); } return; }
            _ => None,
        };
        if let Some(c) = cmd.filter(|_| plain) { if !w.is_repeat() { self.run(c, w); } return; }
        if k == Key::Escape { if !w.is_repeat() { if self.has_pick() && self.dialog.is_none() && !self.panel { self.unpick(); } else { self.back(); } } return; }
        if self.dialog == Some(Dialog::Files) { return self.read_key(&k); }
        if let Some(d) = self.dialog {
            if matches!(d, Dialog::Leave | Dialog::Many | Dialog::File) && plain {
                let (act, done) = self.ask_key(&k, m, w.is_repeat());
                if let Some(a) = act { self.act(a, w); if k == Key::Enter { self.answered(); } }
                if done { return; }
            }
            let page = (self.ui.leave.view - LINE).max(LINE);
            if d == Dialog::Leave && let Some(by) = match k { Key::Down => Some(LINE * 3.0), Key::Up => Some(LINE * -3.0), Key::PageDown => Some(page), Key::PageUp => Some(-page), Key::Home => Some(-1e9), Key::End => Some(1e9), _ => None } {
                let s = &mut self.ui.leave;
                return s.to((s.at + by).clamp(0.0, (s.total - s.view).max(0.0)));
            }
            match k { Key::Enter => if d == Dialog::Review && !w.is_repeat() { self.chosen_ai(); }, Key::Tab => { let r = self.prefs.ai; if let Some(s) = &mut self.setup { s.next(r, m.shift); } } _ => self.write_key(&k, w) }
            return;
        }
        // The search has nothing to the right of the caret.
        let end = { let e = &self.words; e.preedit.is_empty() && e.sel == (e.text.len(), e.text.len()) };
        let (act, done) = self.side_key(&k, m, w.is_repeat(), end);
        if let Some(a) = act { self.act(a, w); }
        if done { return; }
        if !self.list_key(&k, m, w.is_repeat(), end) { self.write_key(&k, w); }
        if self.chosen.is_empty() { self.full = false; }
    }
    /// Keys for what the list shows. Any other is for the search, which this says.
    fn list_key(&mut self, k: &Key, m: Mods, held: bool, end: bool) -> bool {
        // What's asked there comes first.
        if *k == Key::Enter && !held
            && let Some((id, ask)) = self.shown_task().and_then(|t| match &t.at { At::Ask(_) => Some((t.id, true)), At::Decide(d) => d.is_calm().then_some((t.id, true)), At::Failed(_) => Some((t.id, false)), _ => None }) { if ask { self.agree_task(id); } else { self.again(id); } return true; }
        let plain = !m.alt && !m.logo;
        let vim = !m.shift && plain;
        let (list, empty) = (self.prefs.view == View::List, self.words.text.is_empty());
        // Several letters may come at once, and only what the last one leaves is shown.
        if !matches!(k, Key::Text(_) | Key::Backspace) { self.settle(); }
        let row = if list { 1 } else { self.ui.room.cols.max(1) as isize };
        let half = row * HALF[list as usize] as isize;
        let by = match k {
            Key::Down if plain => Some((row, false)), Key::Up if plain => Some((-row, false)),
            Key::Command('j') if vim => Some((row, false)), Key::Command('k') if vim => Some((-row, false)),
            Key::Command('d') if vim => Some((half, true)), Key::Command('u') if vim => Some((-half, true)), Key::PageDown => Some((half, true)), Key::PageUp => Some((-half, true)),
            Key::Command('l') if vim && !list => Some((1, false)), Key::Command('h') if vim && !list => Some((-1, false)),
            Key::Right if !list && empty && plain => Some((1, false)), Key::Left if !list && empty && plain => Some((-1, false)),
            Key::Command('h' | 'l') if vim => return true,
            _ => None,
        };
        if let Some((by, far)) = by { self.step_by(by, far); return true; }
        match k {
            Key::Enter if !held => {
                if list && !self.chosen.is_empty() { self.many(); }
                else if list && let Some(i) = self.now() { match self.tab { Tab::Has => self.remove(), Tab::Up => self.renew(i), _ => self.install(i) } }
                else { self.main(); }
            }
            Key::Enter => {}
            Key::Delete if end => if !held { self.remove(); },
            Key::Tab if list && !m.shift => if let Some(i) = self.at { self.mark(i); self.step_by(1, false); },
            Key::Tab => {}
            Key::Menu => {
                // The one that's shown may be out of sight.
                let r = self.at.and_then(|i| self.ui.tree.find(&|e| e.key == format!("item-{i}"))).map_or([self.ui.room.list[0] + 40.0, self.ui.room.list[1] + 20.0, 1.0, 1.0], |e| [e.rect[0] + (e.rect[2] / 3.0).min(110.0), e.rect[1] + 12.0, 1.0, e.rect[3] - 12.0]);
                let v = menu::program(self);
                self.menu_at(r, Side::Below, v, 200.0);
            }
            // The first space of a search says nothing.
            Key::Text(t) if empty && t.trim().is_empty() => {}
            _ => return false,
        }
        true
    }
    /// Goes on by so many. By half a page it goes as far as there's something.
    fn step_by(&mut self, by: isize, far: bool) {
        let n = self.items.len() as isize;
        if n == 0 { return; }
        let to = match self.at.and_then(|a| self.items.iter().position(|i| *i == a)) { None => 0, Some(i) if far => (i as isize + by).clamp(0, n - 1), Some(i) => i as isize + by };
        if (0..n).contains(&to) { self.aim(self.items[to as usize]); self.ui.reveal = true; }
    }
    /// The first line of what the clipboard has. False if there's nothing in it.
    fn pasted(&mut self, t: &str) -> bool { let t = t.lines().next().unwrap_or("").trim(); let Some((e, _)) = self.edit().filter(|_| !t.is_empty()) else { return false }; e.insert(t); true }
    /// One step back: out of the dialog, the search, what's chosen, and to all programs.
    fn back(&mut self) {
        if self.panel { self.panel(false, None); } else if self.dialog.is_some() { self.close(); } else if let Some(id) = self.shown_task().filter(|t| matches!(t.at, At::Ask(_) | At::Decide(_) | At::Review(_))).map(|t| t.id) { self.stop_task(id); } else if self.finding { self.stop_finding(); } else if !self.chosen.is_empty() { self.untick(); self.full = false; } else if self.tab != Tab::Get(0) { self.go(Tab::Get(0)); }
    }
    /// What's asked about goes, if there was time to read that.
    pub fn yes(&mut self) {
        if self.question().is_none() || self.ui.asked.is_none_or(|a| Some(a.0) != self.question() || a.1.elapsed() < READ) { return; }
        if self.dialog == Some(Dialog::Many) { self.all_gone(); } else { self.gone(); }
    }
    /// A frame shows what's asked.
    fn asks(&mut self) { let q = self.question(); if self.ui.asked.map(|a| a.0) != q { self.ui.asked = q.map(|q| (q, Instant::now())); } }

    /// Arrows move the light in a menu, and Enter chooses. False if it means nothing there.
    fn menu_key(&mut self, k: &Key, w: &mut Window) -> bool {
        let Some(m) = &mut self.menu else { return false };
        let of = |s: &str, top: bool| s.strip_prefix(&format!("entry-{top}-"))?.parse::<usize>().ok();
        let top = m.sub.is_none() || of(&self.ui.hot, false).is_none();
        let at = of(&self.ui.hot, top);
        let sub = at.filter(|i| top && m.is_sub(*i));
        let to = match k {
            Key::Escape => { self.menu = None; self.ui.light(None); return true; }
            Key::Down | Key::Command('j') => m.next(top, at, 1).map(|i| (top, i)), Key::Up | Key::Command('k') => m.next(top, at, -1).map(|i| (top, i)),
            Key::Home => m.next(top, None, 1).map(|i| (top, i)), Key::End => m.next(top, None, -1).map(|i| (top, i)),
            Key::Left | Key::Command('h') if !top => m.sub.take().map(|i| (true, i)),
            Key::Right | Key::Enter | Key::Command('l') if sub.is_some() => { m.sub = sub; m.next(false, None, 1).map(|i| (false, i)) }
            Key::Enter => { if !w.is_repeat() && let Some(i) = at { self.act(Act::Entry(top, i), w); } return true; }
            _ => return false,
        };
        let Some((top, i)) = to else { return true };
        if top { m.sub = None; }
        self.ui.hot = format!("entry-{top}-{i}");
        self.ui.keyed = Some(self.ui.mouse.unwrap_or((-9.0, -9.0)));
        // What there is to say about it follows the keys as well.
        let about = self.ui.menus.get(!top as usize).and_then(|(_, r, e)| Ui::on_menu(r, e.find(&|e| e.key == self.ui.hot)?));
        self.ui.hint.over(about);
        w.redraw_popups();
        true
    }

    /// Where cards that are still there, but somewhere else, come from.
    fn slide(&mut self, room: &Room, size: (f32, f32)) {
        let v = self.prefs.view;
        let now = (self.turns, room.cols, size, v, self.tab, self.is_searching());
        let old = std::mem::replace(&mut self.ui.of, now);
        let same = (old.2, old.3, old.4, old.5) == (now.2, now.3, now.4, now.5) && v == View::Cards && !self.is_searching();
        let seen = || room.seen(v, self.items.len(), self.ui.list.at, self.ui.list.view).map(|n| (self.items[n], room.place(v, n)));
        if same && (old.0, old.1) != (now.0, now.1) {
            let was: HashMap<u32, [f32; 2]> = self.ui.laid.iter().copied().collect();
            let d: HashMap<u32, [f32; 2]> = seen().filter_map(|(i, p)| was.get(&i).map(|o| (i, [o[0] - p[0], o[1] - p[1]]))).filter(|(_, d)| *d != [0.0, 0.0] && d[1].abs() < FAR).collect();
            let mut way = Way::new(1.0, SLIDE);
            way.go(0.0);
            self.ui.slides = (d, way);
        } else if !same { self.ui.slides.0.clear(); }
        self.ui.laid = if v == View::Cards { seen().collect() } else { vec![] };
        if !self.ui.slides.1.moving() { self.ui.slides.0.clear(); }
    }
}

impl Program for Manager {
    fn bars(&self) -> bool { true }
    fn event(&mut self, e: Event, w: &mut Window) {
        if matches!(e, Event::Down { .. } | Event::Up { .. } | Event::Key(_)) { self.focus = w.focus(); }
        match e {
            Event::Wake => { while let Ok(m) = self.from.try_recv() { self.take(m); } self.heard(); }
            Event::Timer => {
                let now = Instant::now();
                let news = self.hear_tasks() | (self.leaving.is_some() && self.holds().is_none() && self.ui.card.end() == 0.0);
                let u = &mut self.ui;
                // Each says so only once.
                let due = [u.hint.due(now), u.list.bar.due(now), u.side.bar.due(now), u.chips.bar.due(now), u.tasks.bar.due(now), u.file.bar.due(now), u.leave.bar.due(now), news].contains(&true);
                self.later(w);
                if !due && !w.is_early() { return; }
            }
            Event::Motion(x, y) => return self.motion(x, y, w),
            Event::Leave => { self.ui.mouse = None; if self.ui.keyed.is_none() { self.ui.hot.clear(); } self.ui.hint.over(None); w.set_cursor(Cursor::Default); }
            Event::Scroll { dx, dy, wheel, end } => return self.wheel((dx, dy), wheel, end, w),
            Event::Down { button, x, y, clicks } => { self.ui.mouse = Some((x, y)); self.down(button, x, y, clicks, w); }
            Event::Up { button: Button::Left, x, y } => { self.ui.mouse = Some((x, y)); self.up(x, y, w); }
            Event::Key(k) => { if !matches!(self.ui.held, Held::None | Held::On(_)) { return; } self.key(k, w); }
            Event::Preedit(t) => {
                let Some((e, _)) = self.edit().filter(|(e, _)| e.preedit != t) else { return };
                let any = !t.is_empty();
                e.preedit = t;
                self.ui.hint.enough();
                if any { self.menu = None; if self.dialog.is_none() { self.unpick(); self.finding = true; } }
            }
            Event::Commit(t) => { let Some((e, _)) = self.edit().filter(|(e, _)| !e.text.is_empty() || !t.trim().is_empty()) else { return }; e.insert(&t); self.ui.hint.enough(); self.menu = None; self.wrote(); }
            Event::Erase(a, b) => { let Some((e, _)) = self.edit() else { return }; let c = e.sel.1; e.set_selection(c.saturating_sub(a), c + b); e.insert(""); self.wrote(); }
            Event::Data(_, Some(d)) => { if !self.pasted(&String::from_utf8_lossy(&d)) { return; } self.wrote(); }
            Event::DragOver(..) => { if self.dropping { return; } self.menu = None; self.dropping = true; }
            Event::DragLeave => self.dropping = false,
            Event::Dropped { uris, land, .. } => {
                self.dropping = false;
                if let Some(p) = uris.lines().find_map(|l| qingqi::from_uri(l.trim())) {
                    self.dropped(p);
                    // Once it's open, its source may do with it what it wants. If it can't be opened, nothing came of the drag.
                    if self.file.as_ref().is_some_and(|f| f.is_open()) { land.done(Take::Copy); }
                }
            }
            Event::Dismissed(id) => if let Some(m) = &mut self.menu { if id == view::menu_id(m, true) { self.menu = None; } else if m.sub.is_some() { m.sub = None; } self.ui.light(None); self.ui.hint.over(None); },
            Event::Close => return w.close(),
            Event::Up { .. } | Event::Mods(_) | Event::Released | Event::Focus(_) | Event::Data(..) | Event::DragFiles | Event::DragEnd | Event::DragDone => return,
        }
        self.ask_next();
        self.check_picks();
        self.ui.tidy(self.menu.is_some());
        self.later(w);
        w.redraw();
    }

    fn opens(&mut self, p: &mut Painter, w: &mut Window) -> bool {
        let t = self.ui.began.elapsed();
        if self.blank && t < LIST { w.wake_after(LIST - t); return false; }
        let came = *self.ui.came.get_or_insert_with(Instant::now);
        // Asks for the icons.
        self.pics.scale.set(w.scale());
        self.ui.frame = w.bar();
        let size = w.size();
        self.settle();
        let room = Room::of(size.0, size.1, self);
        self.ui.list.fit(room.list[3], room.total(self.prefs.view, self.items.len()));
        self.pics.begin();
        view::view(self, p, w.scale(), size, &room, None);
        if self.pics.is_waiting() && came.elapsed() < ICONS { w.wake_after(ICONS - came.elapsed()); return false; }
        self.begin();
        true
    }

    fn draw(&mut self, p: &mut Painter, w: &mut Window, size: (f32, f32), k: f32) {
        self.pics.scale.set(k);
        self.ui.frame = w.bar();
        self.pics.begin();
        if self.ui.family != self.theme.font { if !self.ui.family.is_empty() { p.fonts = Fonts::new(&self.theme.font); p.forget(); } self.ui.family = self.theme.font.clone(); }
        let points = (size.0 / k, size.1 / k);
        self.settle();
        if self.dialog != Some(Dialog::File) { self.file = None; }
        if self.dialog != Some(Dialog::Files) { self.reading = None; }
        if !matches!(self.dialog, Some(Dialog::Settings | Dialog::Review)) { self.setup = None; }
        if let Some(s) = &mut self.setup { let on = s.on; for l in [Line::Place, Line::Key, Line::Model] { s.line_mut(l).focused = on == Some(l); } }
        if let Some(m) = &mut self.menu && m.wide.is_none() {
            let v = view::measure(m, p, k);
            m.wide = Some(v);
            // Its right edge is that of what it belongs to.
            if m.at[2] < 0.0 { m.at = [m.at[0] - m.at[2] - v[0], m.at[1], v[0], m.at[3]]; }
            w.redraw_popups();
        }
        self.words.focused = self.finding && self.dialog.is_none();
        self.ui.find.go(self.finding as u8 as f32);
        if self.finding { self.ui.said = self.words.still(); }
        let room = Room::of(points.0, points.1, self);
        let bar = view::bar(self, p, k, &self.tone, &room);
        let view_h = room.list[3] - bar.as_ref().map_or(0.0, |b| b.1 + view::BELOW);
        let (v, n) = (self.prefs.view, self.items.len());
        let shift = self.shift.take();
        let u = &mut self.ui;
        u.list.fit(view_h, room.total(v, n));
        if let Some((from, to)) = shift && from != to { u.list.to(u.list.at + room.place(v, to)[1] - room.place(v, from)[1]); }
        if std::mem::take(&mut self.top) { u.list.to(0.0); u.list.bar.turn(); }
        if std::mem::take(&mut u.reveal) && let Some(i) = self.at.and_then(|a| self.items.iter().position(|i| *i == a)) { u.list.show(room.place(v, i)[1], room.high(v), 0.0); }
        let mut again = false;
        let (all, seen) = super::pages::panel_high(self, points.1);
        let u = &mut self.ui;
        u.tasks.fit(seen, if self.panel { all } else { 0.0 });
        if let Some(r) = &mut self.reading {
            // As wide as ten of them.
            let one = p.line("0000000000", Style { size: (viewer::SIZE * k * 64.0) as i32, bold: false, mono: true }).width / k / 10.0;
            let (n, room) = (r.count(), viewer::room(points, r.count()));
            if r.fit((room.0 / one.max(1.0)) as usize) { u.file.bar.turn(); }
            u.file.fit(room.1, r.rows.len() as f32 * viewer::HIGH);
            let (seen, all) = viewer::names(points, n);
            u.names.fit(seen, all);
        }
        for s in [&mut u.list, &mut u.side, &mut u.chips, &mut u.tabs, &mut u.tasks, &mut u.file, &mut u.names, &mut u.leave] { again |= s.glide(); }
        let on = |k: Strip| matches!(&u.held, Held::Bar(h, _) if *h == k) || u.held == Held::None && u.hot == k.key();
        let held = [on(Strip::List), on(Strip::Details), on(Strip::Chips), on(Strip::Tasks), on(Strip::File), on(Strip::Leave)];
        // More goes than can be seen, and that shows.
        let held = { let mut v = held; v[5] |= self.dialog == Some(Dialog::Leave) && u.leave.handle().is_some(); v };
        for (s, h) in [&mut u.list, &mut u.side, &mut u.chips, &mut u.tasks, &mut u.file, &mut u.leave].into_iter().zip(held) { let at = s.at; s.bar.update(at, h); again |= s.bar.moving(); }
        u.spin.2.set(false);
        if self.leaving.is_some() && self.holds().is_none() { self.ui.card.go(1.0); }
        self.asks();
        self.slide(&room, size);
        self.ui.room = room;
        let u = &mut self.ui;
        let open = self.dialog.map(|d| d as u64);
        again |= u.fades.0.update(open, |_| "over".into(), &u.tree, "");
        again |= u.fades.2.update(self.panel.then_some(1), |_| "tasks".into(), &u.tree, "");
        again |= u.fades.1.update(self.dropping.then_some(1), |_| "drop".into(), &u.tree, "");
        let mut bar = Some(bar);
        let mut tree = view::view(self, p, k, points, &room, bar.take().flatten());
        tree.layout(p, k, [0.0, 0.0, points.0, points.1]);
        // Something else may be under the pointer now, and looks different then.
        if let Some((x, y)) = self.ui.mouse && self.ui.held == Held::None && self.menu.is_none() {
            let hot = tree.hit(x, y, &|e| e.action.is_some()).map(|e| e.key.clone()).unwrap_or_default();
            if hot != self.ui.hot {
                self.ui.hot = hot;
                let bar = view::bar(self, p, k, &self.tone, &room);
                tree = view::view(self, p, k, points, &room, bar);
                tree.layout(p, k, [0.0, 0.0, points.0, points.1]);
            }
            // The same button may do nothing any more.
            if self.ui.keyed.is_none() { let e = tree.hit(x, y, &|e| e.action.is_some()); w.set_cursor(cursor(&self.ui.hot, e.and_then(|e| e.action.as_ref()))); }
        }
        // How much there is of what isn't laid out by hand.
        let find = |key: &str| tree.find(&|e| e.key == key).map(|e| (e.rect[3], e.content, e.rect[2]));
        let (side, chips, all, leave) = (find("side"), find("chips"), find("nav-all"), find("leave"));
        let row = tree.find(&|e| e.key == "nav").and_then(|e| e.kids.first()).map_or(0.0, |e| e.rect[2]);
        let before = (self.ui.side.at, self.ui.side.total, self.ui.chips.total, self.ui.leave.at, self.ui.leave.total);
        self.ui.side.fit(side.map_or(0.0, |s| s.0), side.map_or(0.0, |s| s.1));
        self.ui.chips.fit(chips.map_or(0.0, |s| s.0), if self.full { chips.map_or(0.0, |s| s.1) } else { 0.0 });
        self.ui.tabs.fit(if room.low { room.nav[2] - 16.0 } else { room.nav[3] }, if room.low { row } else { all.map_or(0.0, |a| a.0) });
        self.ui.leave.fit(leave.map_or(0.0, |s| s.0), leave.map_or(0.0, |s| s.1));
        if std::mem::take(&mut self.picks.show) && let (Some(k), Some(e)) = (self.picks.in_dialog(), tree.find(&|e| e.key == "leave")) && let Some(o) = e.find(&|e| e.key == k) { self.ui.leave.show(o.rect[1] - e.rect[1] + self.ui.leave.at, o.rect[3], 6.0); }
        again |= before != (self.ui.side.at, self.ui.side.total, self.ui.chips.total, self.ui.leave.at, self.ui.leave.total);

        let colours = [self.tone.top, self.tone.end];
        if self.ui.ground.as_ref().is_none_or(|g| g.1 != colours) { self.ui.ground = Some((slope(self.pics.id(), colours[0], colours[1]), colours)); }
        let ground = self.ui.ground.as_ref().unwrap().0.clone();
        crate::app::put(p, &ground, [0.0, 0.0, size.0, size.1], 1.0);
        tree.paint(p, k, if self.menu.is_some() { "" } else { &self.ui.hot }, false);
        // What was chosen with the keys isn't under the pointer.
        if self.ui.keyed.is_none() && let Some((x, y)) = self.ui.mouse { let mut h = std::mem::take(&mut self.ui.hint); h.still(|| self.ui.about_in(&tree, x, y)); self.ui.hint = h; }
        let t = &self.tone;
        if let Some(e) = self.ui.hint.view::<Act>(p, k, points, t.top, t.ink, t.edge) { e.paint(p, k, "", false); }
        // What's dropped on lies over everything, with the window's own background.
        let shown = if self.dropping { self.ui.fades.1.shown() } else { self.ui.fades.1.left() };
        if self.dropping || self.ui.fades.1.old().is_some() {
            crate::app::put(p, &ground, [0.0, 0.0, size.0, size.1], shown);
            let mut e = view::drop(self).shown(shown);
            e.layout(p, k, [0.0, 0.0, points.0, points.1]);
            e.paint(p, k, "", false);
            tree = tree.child(e);
        }
        self.pics.end();
        // Text is typed into the search even while that can't be seen.
        let on = self.edit().map(|e| e.1);
        let caret = tree.find(&|e| e.field.is_some() && Some(&*e.key) == on).and_then(|e| e.field.as_ref()).map(|f| f.caret).or_else(|| tree.find(&|e| e.key == "find").map(|e| e.rect));
        // Nothing helps with writing a key.
        w.set_ime(caret.filter(|_| on.is_some_and(|k| k != Line::Key.key())));
        self.ui.tree = tree;
        let u = &self.ui;
        if again || u.nav.moving() || u.find.moving() || u.card.moving() || u.slides.1.moving() { w.redraw(); } else if u.hint.moving() || u.spin.2.get() { w.redraw_briefly(); }
        self.later(w);
    }

    fn popups(&mut self) -> Vec<Popup> {
        let v = self.menu.as_ref().map_or_else(Vec::new, |m| view::popups(m, self.ui.menus.iter().find(|n| n.0 == view::menu_id(m, true)).map(|n| &n.2)));
        self.ui.menus.retain(|n| v.iter().any(|p| p.id == n.0));
        v
    }
    fn draw_popup(&mut self, id: u64, p: &mut Painter, _: &mut Window, place: [f32; 4], k: f32) {
        let whole = self.pics.scale.replace(k);
        let mut e = self.menu.as_ref().map_or_else(qingqi::el::el, |m| view::menu(self, m, id == view::menu_id(m, true)));
        e.layout(p, k, [AROUND, AROUND, place[2], place[3]]);
        e.paint(p, k, &self.ui.hot, false);
        match self.ui.menus.iter_mut().find(|n| n.0 == id) { Some(n) => (n.1, n.2) = (place, e), None => self.ui.menus.push((id, place, e)) }
        self.pics.scale.set(whole);
    }

    fn idle(&mut self) { self.pics.trim(0); self.stock.rest(); qingqi::memory::release(); }
}

/// What's below a dialog and around it. It takes presses so that nothing under it does.
fn is_ground(e: &El) -> bool { matches!(e.action, Some(Act::Nothing)) || e.action == Some(Act::Close) && e.key != "close" }
/// How the pointer looks over that.
fn cursor(key: &str, act: Option<&Act>) -> Cursor { match act { None | Some(Act::Nothing | Act::Side | Act::Blank | Act::Bar(_)) => Cursor::Default, Some(Act::Close) if key == "over" => Cursor::Default, Some(Act::Field | Act::Line(_)) => Cursor::Text, Some(Act::Grip) => Cursor::ColResize, _ => Cursor::Pointer } }

#[cfg(test)]
pub mod tests {
    use super::*;
    use super::super::own::Own;
    use super::super::stock::{MORE, PARTS, Sort, Stock, nothing, tests::{BASE, outdated, stock}};
    use super::super::work::News;
    use super::super::{file, seek, state::Msg};
    use std::sync::mpsc;

    pub fn manager(v: View) -> Manager {
        let prefs = Prefs { view: v, ..Default::default() };
        let mut s = Manager::new(crate::view::tests::theme(11.0), prefs, (crate::drawing("--icon", |_| {}), crate::drawing("--pictures", |_| {})), qingqi::window::Waker::idle(), mpsc::channel(), (None, None), "/not/there".into(), Instant::now());
        s.take(Msg::News(News::Stock(Box::new(stock()), true)));
        s.settle();
        s
    }
    fn names(s: &Manager) -> String { s.items.iter().map(|i| s.stock.name(*i)).collect::<Vec<_>>().join(" ") }
    fn at(s: &Manager) -> &str { s.now().map_or("", |i| s.stock.name(i)) }

    /// Several may come before the next picture, which is what the list is made for.
    #[test]
    fn keys_right_after_typing_are_for_what_fits() {
        const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, logo: false };
        let typed = |v: View, tab: Tab, what: &str, k: Key| {
            let mut s = manager(v);
            s.go(tab);
            s.settle();
            s.words.insert(what);
            s.typed();
            assert!(s.list_key(&k, NONE, false, true), "{k:?}");
            s
        };
        let all = Tab::Get(0);
        for v in [View::List, View::Cards] {
            let s = typed(v, all, "zeta", Key::Enter);
            assert!(matches!(&s.jobs[..], [Job::Install(v)] if v.iter().map(|i| s.stock.name(*i)).eq(["org.z.Zeta"])), "{:?}", s.jobs);
            assert_eq!(at(&typed(v, Tab::Has, "mine", Key::Down)), "mine");
            assert!(typed(v, Tab::Has, "mine", Key::Delete).leaving.is_some_and(|l| l.name.1 == "mine"));
            assert!(typed(v, all, "zeta", Key::Menu).menu.is_some());
        }
        let s = typed(View::List, all, "gamma", Key::Down);
        assert_eq!((s.items.len(), s.at), (3, Some(s.items[1])));
        let s = typed(View::List, all, "zeta", Key::Tab);
        assert_eq!(s.chosen.iter().map(|i| s.stock.name(*i)).collect::<Vec<_>>(), ["org.z.Zeta"]);
        // A letter goes on with the search.
        let mut s = manager(View::List);
        assert!(!s.list_key(&Key::Text("a".into()), NONE, false, true) && !s.list_key(&Key::Backspace, NONE, false, true));
    }
    #[test]
    fn one_is_always_shown() {
        let mut s = manager(View::Cards);
        assert_eq!((names(&s).as_str(), at(&s), s.count().as_str(), s.title()), ("delta-bin alpha mine org.g.Gamma new-bin org.z.Zeta", "delta-bin", "6", "全部"));
        s.step_by(1, false);
        assert_eq!(at(&s), "alpha");
        // Not past the ends, and by half a page as far as it goes.
        for (by, far, to) in [(-3, false, "alpha"), (9, false, "alpha"), (9, true, "org.z.Zeta"), (-9, true, "delta-bin")] { s.step_by(by, far); assert_eq!(at(&s), to); }
        // The same one goes on being shown in the other view, and each view starts with nothing chosen.
        s.step_by(3, false);
        s.view(View::List);
        s.settle();
        assert_eq!((at(&s), s.items.len()), ("org.g.Gamma", 11));
        s.view(View::Cards);
        s.settle();
        assert_eq!(at(&s), "org.g.Gamma");
        s.go(Tab::Up);
        s.settle();
        assert_eq!((names(&s).as_str(), at(&s), s.step(0).as_deref(), s.title()), ("alpha", "alpha", Some("1-1 → 2-1"), "更新"));
        s.go(Tab::Get(8));
        s.settle();
        assert_eq!((s.items.len(), s.now(), s.count().as_str(), s.title()), (0, None, "", "工具"));
        for by in [1, -1] { s.step_by(by, false); }
        s.main();
        s.remove();
        assert!(s.now().is_none() && s.jobs.is_empty());
    }

    /// More of the AUR has come: what's in sight, ticked and shown stays where it is and what it is.
    #[test]
    fn nothing_jumps_when_more_comes() {
        use super::super::stock::tests::listed;
        let cards = |v: View| if v == View::Cards { 2 } else { 1 };
        for v in [View::Cards, View::List] {
            let mut s = manager(v);
            let come = |s: &mut Manager, all: &[(&str, u8)]| { s.take(Msg::News(News::Stock(Box::new(listed(all)), true))); s.settle(); };
            // As drawing it would leave it, with three rows in sight.
            let draw = |s: &mut Manager, from: usize| {
                s.ui.room = Room { cols: cards(v), list: [0.0, 0.0, 600.0, 600.0], ..Default::default() };
                s.ui.of.3 = v;
                let step = s.ui.room.place(v, cards(v))[1];
                s.ui.list.fit(step * 3.0 - 1.0, 9999.0);
                s.ui.list.to(step * (from / cards(v)) as f32);
            };
            let old = [("b", 0), ("d", 0), ("f", 2), ("h", 0), ("j", 0), ("l", 0), ("n", 0), ("p", 0), ("r", 0), ("t", 0)];
            let new = [("a", 1), ("b", 0), ("c", 1), ("d", 0), ("e", 1), ("f", 1), ("f", 2), ("h", 0), ("i", 1), ("j", 0), ("k", 1), ("l", 0), ("n", 0), ("p", 0), ("r", 0), ("s", 1), ("t", 0)];
            come(&mut s, &old);
            // At the top it's still the top, and what's new comes after what can be seen.
            draw(&mut s, 0);
            let by = |s: &Manager, n: &str| s.stock.find(false, n).or(s.stock.find(true, n)).unwrap();
            (s.at, s.chosen) = (Some(by(&s, "f")), vec![by(&s, "h"), by(&s, "f")]);
            s.words = seek::field();
            s.dialog = Some(Dialog::Settings);
            come(&mut s, &new);
            let seen = 3 * cards(v);
            assert_eq!(names(&s).split(' ').take(seen).collect::<Vec<_>>(), old[..seen].iter().map(|o| o.0).collect::<Vec<_>>());
            let mut all: Vec<&str> = s.items.iter().map(|i| s.stock.name(*i)).collect();
            assert_eq!(all.len(), if v == View::Cards { 16 } else { 17 });
            all.sort_unstable();
            assert!(all.is_sorted() && s.dialog == Some(Dialog::Settings) && s.shift.take() == Some((0, 0)));
            // The AUR's comes first now, but it was Flathub's that was shown and ticked.
            let is = |s: &Manager, i: u32| (s.stock.name(s.source_of(i)).to_owned(), s.stock.from(s.source_of(i)).to_owned());
            assert_eq!((is(&s, s.at.unwrap()), s.chosen.iter().map(|i| is(&s, *i)).collect::<Vec<_>>()), (("f".into(), "Flathub".into()), vec![("h".into(), "extra".into()), ("f".into(), "Flathub".into())]));
            assert!(s.items.contains(&s.at.unwrap()));

            // Further down whole rows come in above, and it's scrolled by as much.
            s.take(Msg::News(News::Stock(Box::new(listed(&old)), true)));
            s.top = true;
            s.settle();
            s.top = false;
            draw(&mut s, 4);
            come(&mut s, &new);
            let (from, to) = s.shift.take().unwrap();
            assert_eq!((from, to % cards(v), to > 4), (4, 0, true));
            assert_eq!(names(&s).split(' ').skip(to).take(seen).collect::<Vec<_>>(), old[4..4 + seen].iter().map(|o| o.0).collect::<Vec<_>>());

            // Two at once, and some of it gone: still what was there.
            draw(&mut s, to);
            s.take(Msg::News(News::Stock(Box::new(listed(&new[2..])), true)));
            come(&mut s, &new);
            let (_, to) = s.shift.take().unwrap();
            assert_eq!(names(&s).split(' ').nth(to), Some("j"));
            // Once somebody goes somewhere else it's all in order.
            s.go(Tab::Get(0));
            s.settle();
            assert_eq!(names(&s).split(' ').take(4).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        }
    }
    /// VAUR is back, and for a moment there's only what it takes for safe. What was ticked comes back with the rest, unless it's dangerous.
    #[test]
    fn ticks_wait_for_the_rest() {
        use super::super::stock::tests::listed;
        let come = |s: &mut Manager, v: &[(&str, u8)]| { s.take(Msg::News(News::Stock(Box::new(listed(v)), true))); s.settle(); };
        let ticked = |s: &Manager| s.chosen.iter().map(|i| s.stock.name(*i).to_owned()).collect::<Vec<_>>().join(" ");
        let (all, some) = ([("a", 0), ("b", 1), ("c", 1)], [("a", 0), ("c", 1)]);
        let mut s = manager(View::List);
        let start = |s: &mut Manager| { s.busy = true; come(s, &all); s.untick(); for n in ["b", "a"] { let i = s.stock.find(false, n).unwrap(); s.mark(i); } come(s, &some); assert_eq!(ticked(s), "a"); };
        start(&mut s);
        come(&mut s, &some);
        come(&mut s, &all);
        assert_eq!(ticked(&s), "a b");
        // Somebody has unticked all of them, or it didn't come after all.
        start(&mut s);
        s.untick();
        come(&mut s, &all);
        assert_eq!(ticked(&s), "");
        start(&mut s);
        s.take(Msg::News(News::Done(false)));
        come(&mut s, &all);
        assert_eq!(ticked(&s), "a");
        // Nothing is on its way: it's gone.
        s.untick();
        s.mark(s.stock.find(false, "b").unwrap());
        come(&mut s, &some);
        come(&mut s, &all);
        assert_eq!(ticked(&s), "");
    }
    /// The numbers of programs are others then: a press doesn't end on another one than it began on.
    #[test]
    fn a_press_goes_on_with_the_same_program() {
        use super::super::stock::tests::listed;
        let mut s = manager(View::Cards);
        s.take(Msg::News(News::Stock(Box::new(listed(&[("b", 0), ("c", 0)])), true)));
        s.settle();
        (s.ui.hot, s.ui.held) = ("item-1".into(), Held::On("do-1".into()));
        s.ui.tree = qingqi::el::el().key("do-1").on_press(Act::Nothing);
        s.take(Msg::News(News::Stock(Box::new(listed(&[("a", 0), ("b", 0), ("c", 0)])), true)));
        assert!(s.ui.hot == "item-2" && matches!(&s.ui.held, Held::On(k) if k == "do-2") && s.ui.tree.find(&|e| e.key == "do-1").is_none());
        s.take(Msg::News(News::Stock(Box::new(listed(&[("a", 1)])), true)));
        assert!(s.ui.hot.is_empty() && matches!(s.ui.held, Held::None));
    }

    /// Escape goes back one step at a time: out of the dialog, the search, what's chosen, and to all programs.
    #[test]
    fn back_step_by_step() {
        let mut s = manager(View::List);
        s.go(Tab::Has);
        s.settle();
        s.mark(0);
        s.words.insert("beta");
        s.typed();
        s.settle();
        assert_eq!((names(&s).as_str(), s.count().as_str(), s.title(), s.finding), ("beta", "1 / 5", "已安装", true));
        s.set(Dialog::Settings);
        let now = |s: &Manager| (s.dialog.is_some(), s.finding, s.chosen.len(), s.tab);
        for want in [(false, true, 1, Tab::Has), (false, false, 1, Tab::Has), (false, false, 0, Tab::Has), (false, false, 0, Tab::Get(0)), (false, false, 0, Tab::Get(0))] { s.back(); s.settle(); assert_eq!(now(&s), want); }
        // Everywhere else it searches everything, and says so.
        s.go(Tab::Get(2));
        s.words.insert("alpha");
        s.typed();
        s.settle();
        assert_eq!((at(&s), s.title(), s.is_sortable()), ("alpha", "全部", false));
        // Only spaces are no search.
        s.stop_finding();
        s.words.insert("  ");
        s.typed();
        assert!(s.words.text.is_empty() && s.finding);
    }

    #[test]
    fn the_search_grows_over_a_narrow_bar() {
        let mut s = manager(View::List);
        s.go(Tab::Up);
        s.settle();
        s.ui.said = TextEdit::new("abc");
        let mut p = Painter::new("sans-serif");
        fn all(e: &El, v: &mut Vec<(String, [f32; 4])>) { if !e.key.is_empty() { v.push((e.key.clone(), e.rect)); } for k in &e.kids { all(k, v); } }
        for (w, words) in [(600.0, false), (480.0, false), (480.0, true)] {
            s.finding = words;
            let mut see = |part: f32| {
                s.ui.find.put(part);
                let mut e = view::top(&s, &mut p, 1.0, &s.tone, w);
                e.layout(&mut p, 1.0, [0.0, 0.0, w, 54.0]);
                let mut v = vec![];
                all(&e, &mut v);
                v
            };
            let at = |v: &[(String, [f32; 4])], k: &str| v.iter().find(|x| x.0 == k).map(|x| x.1);
            let (shut, open) = (see(0.0), see(1.0));
            assert!(at(&shut, "ups").is_some() && at(&open, "ups").is_none());
            // What stays is where it was at both ends, and the sign goes from one place to the other without a jump.
            for (part, v) in [(0.001, &shut), (0.999, &open)] { let n = see(part); for (k, r) in v { let r2 = at(&n, k).unwrap(); assert!((r[0] - r2[0]).abs() < 1.0 && (r[0] + r[2] - r2[0] - r2[2]).abs() < 1.0, "{w} {part} {k}: {r:?} {r2:?}"); } }
            let signs: Vec<f32> = (0..=50).map(|i| at(&see(i as f32 / 50.0), "find").unwrap()[0]).collect();
            let most = (signs[50] - signs[0]) / 50.0 + 0.5;
            assert!(signs[50] > signs[0] + 20.0 && signs.windows(2).all(|w| (0.0..=most).contains(&(w[1] - w[0]))), "{signs:?}");
        }
    }
    #[test]
    fn the_windows_own_buttons_are_never_pushed_out() {
        let mut p = Painter::new("sans-serif");
        for (tab, words) in [(Tab::Up, false), (Tab::Up, true), (Tab::Hot, false)] {
            let mut s = manager(View::List);
            s.go(tab);
            s.settle();
            s.finding = words;
            s.ui.find.put(words as u8 as f32);
            for (layout, w) in [("close:minimize", 1100.0), (":minimize,maximize,close", 1100.0), (":minimize,maximize,close", 700.0), (":minimize,maximize,close", 480.0), (":minimize,maximize,close", 400.0), ("minimize,maximize,close:", 400.0)] {
                s.ui.frame = Some(qingqi::bar::Bar::like(layout));
                let mut e = view::whole_top(&s, &mut p, 1.0, &s.tone, w);
                e.layout(&mut p, 1.0, [0.0, 0.0, w, 54.0]);
                let (from, to) = s.ui.frame.as_ref().unwrap().wide();
                fn all(e: &El, v: &mut Vec<(String, [f32; 4])>) { if !e.key.is_empty() { v.push((e.key.clone(), e.rect)); } for k in &e.kids { all(k, v); } }
                let mut v = vec![];
                all(&e, &mut v);
                v.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
                for (k, r) in &v { let own = k.starts_with("bar-"); assert!(r[0] >= if own { 12.0 } else { from + 10.0 } && r[0] + r[2] <= w - if own { 12.0 } else { to + 10.0 } + 0.01, "{tab:?} {words} {layout} {w} {k}: {r:?}"); }
                for p in v.windows(2).filter(|p| p[0].0 != "words") { assert!(p[0].1[0] + p[0].1[2] <= p[1].1[0] + 0.01, "{tab:?} {words} {layout} {w}: {p:?}"); }
                assert_eq!([e.grip_at(4.0, 4.0, &is_ground), e.grip_at(v[0].1[0] + 9.0, 27.0, &is_ground)], [Grip::Free, Grip::No]);
            }
        }
    }
    #[test]
    fn a_long_search_is_no_burden() {
        let mut s = manager(View::Cards);
        assert!(s.pasted(&format!("  {}\nmore", "alphabeta ".repeat(9000))) && !s.pasted(" \nmore"));
        s.typed();
        assert!(s.words.text.chars().count() <= 256, "{}", s.words.text.len());
        // Many letters more change nothing.
        for _ in 0..300 { s.words.insert("a"); s.typed(); }
        assert!(s.words.text.chars().count() <= 256);
        // Words that are there twice are looked for once, very long ones by how they begin, and there's an end to how many.
        assert_eq!(seek::words("a B b a  A"), ["a", "b"]);
        let v = seek::words(&(0..200).map(|n| format!("word{n} ")).collect::<String>());
        assert!(v.len() <= 8 && v[0] == "word0" && seek::words(&"x".repeat(9999))[0].len() <= 64);
    }
    #[test]
    fn nothing_is_done_with_what_cant_be_a_name() {
        use super::super::shelf::{Kind, Orders, Shelf, Source, tests::draft, write};
        let mut v = vec![draft("-Rdd", "", "", 0), draft("../../x", "", "", 0), draft("good", "", "", 0), draft("fine", "", "", 0), draft("--all", "", "", 1), draft("org.good.App", "", "", 1)];
        v[3].base = "--upload-pack=x".into();
        let from = [(Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        let mut s = manager(View::List);
        s.stock = Stock::new(Shelf::of(&write(1, &from, &v, &Orders::default())).unwrap(), vec![], Default::default());
        s.work(Job::Install((0..6).collect()));
        assert_eq!(s.jobs, [Job::Install(vec![2, 5])]);
    }
    #[test]
    fn only_what_fits_is_asked_for() {
        let mut s = manager(View::List);
        // What's installed can't be chosen for installing, and what isn't can't be removed.
        for i in [0, 2, 3, MORE] { s.mark(i); }
        assert_eq!(s.chosen, [2, 3]);
        s.mark(2);
        s.many();
        assert_eq!((s.jobs.as_slice(), s.chosen.len()), (&[Job::Install(vec![3])][..], 0));
        s.jobs.clear();
        s.work(Job::Install(vec![0]));
        s.work(Job::Remove(vec![2]));
        s.work(Job::Renew(vec![1, 2]));
        s.work(Job::Remove(vec![]));
        assert!(s.jobs.is_empty());
        s.go(Tab::Has);
        for i in [0, MORE] { s.mark(i); }
        s.many();
        assert_eq!(s.jobs, [Job::Remove(vec![0, MORE])]);
        s.jobs.clear();
        // One of a repository is never updated alone.
        s.work(Job::Renew(vec![0, 1]));
        assert!(s.jobs.is_empty());
        let up = |mark: u8| { let mut s = manager(View::List); s.take(Msg::News(News::Stock(Box::new(outdated(mark)), true))); s.go(Tab::Up); s.settle(); for i in s.items.clone() { s.mark(i); } s };
        let (mut s, chosen) = (up(0), |s: &Manager| s.chosen.iter().map(|i| s.stock.name(*i).to_owned()).collect::<Vec<_>>());
        assert_eq!((names(&s), chosen(&s)), (format!("alpha delta-bin org.g.Gamma lib {BASE}"), vec!["delta-bin".to_owned(), "org.g.Gamma".into(), BASE.into()]));
        s.many();
        assert_eq!(s.jobs, [Job::Renew(vec![3, 6, PARTS])]);
        // A dangerous one is only updated by somebody who says so after having read why.
        let mut s = up(8);
        assert_eq!((chosen(&s), s.danger(3), s.can_renew(3)), (vec!["org.g.Gamma".to_owned(), BASE.into()], Some(8), true));
        s.pick(3, 3);
        s.jobs.clear();
        s.renew(3);
        s.mark(3);
        assert!(s.jobs.is_empty() && !s.chosen.contains(&3));
        // What can't be ticked has no box, but there's as much room for it.
        let room = Room::of(1100.0, 680.0, &s);
        let mut tree = view::view(&s, &mut Painter::new("sans-serif"), 1.0, (1100.0, 680.0), &room, None);
        tree.layout(&mut Painter::new("sans-serif"), 1.0, [0.0, 0.0, 1100.0, 680.0]);
        let of = |key: String| tree.find(&|e| e.key == key);
        assert_eq!(s.items.iter().map(|i| of(format!("mark-{i}")).is_some()).collect::<Vec<_>>(), [false, false, true, false, true]);
        assert!(s.items.iter().all(|i| { let row = of(format!("item-{i}")).unwrap(); row.kids[0].rect[2] == 20.0 && row.kids[1].rect[0] == of(format!("item-{}", s.items[2])).unwrap().kids[1].rect[0] }));
        // One that was ticked before that was known isn't any more.
        let mut n = up(0);
        assert!(n.chosen.contains(&3));
        n.take(Msg::News(News::Stock(Box::new(outdated(8)), true)));
        assert_eq!(n.chosen, s.chosen);
        // It's no danger where it's only said what's installed.
        s.go(Tab::Has);
        assert_eq!(s.danger(3), None);
    }

    #[test]
    fn each_list_has_its_own_order() {
        let mut s = manager(View::Cards);
        *s.prefs.sort_mut(Tab::Get(0)) = (Sort::Size, true);
        s.go(Tab::Get(0));
        s.settle();
        assert_eq!((names(&s).split(' ').next(), s.value(0).as_deref(), s.value(5).as_deref()), (Some("alpha"), Some("7 KiB"), Some("大小未知")));
        s.go(Tab::Has);
        s.settle();
        assert_eq!((names(&s).as_str(), s.sort(), s.value(0).as_deref()), ("mine org.g.Gamma alpha", Some(Sort::Time), Some("1970-01-01")));
        s.go(Tab::Hot);
        assert!(s.sort().is_none() && !s.is_sortable());
        // There's nothing to go by, and nobody to ask.
        s.settle();
        assert!(s.items.is_empty() && !s.asking);
    }

    /// Another list may come at any time.
    #[test]
    fn a_new_list_changes_nothing_that_is_shown() {
        let mut s = manager(View::List);
        s.mark(3);
        s.step_by(4, false);
        let (was, n) = (at(&s).to_owned(), s.items.len());
        s.take(Msg::News(News::Stock(Box::new(stock()), true)));
        s.settle();
        assert_eq!((at(&s), s.items.len(), s.chosen.as_slice()), (was.as_str(), n, &[3][..]));
        s.take(Msg::News(News::Stock(Box::new(Stock::new(nothing(), vec![], Default::default())), false)));
        s.settle();
        assert!(s.now().is_none() && s.chosen.is_empty() && s.items.is_empty());
    }

    /// Not to be found is something else than not there yet, but what's installed is known.
    #[test]
    fn what_comes_yet_is_not_missing() {
        let mut p = Painter::new("sans-serif");
        let mut s = manager(View::Cards);
        let mut says = |s: &mut Manager, t: Tab| {
            fn texts(e: &El, v: &mut Vec<String>) { v.extend(e.text.as_ref().map(|t| t.text.to_string())); for k in &e.kids { texts(k, v); } }
            s.go(t);
            s.words.insert("nothing-is-called-so");
            s.typed();
            s.settle();
            assert!(s.items.is_empty());
            let (mut v, room) = (vec![], Room::of(1100.0, 680.0, s));
            texts(&view::view(s, &mut p, 1.0, (1100.0, 680.0), &room, None), &mut v);
            (v.iter().any(|t| t == "正在获取 AUR 软件"), v.iter().any(|t| t == "没有找到软件"))
        };
        for (n, on) in [(Tab::Get(0), true), (Tab::Get(8), true), (Tab::Has, false)] {
            s.take(Msg::News(News::Short(true)));
            assert_eq!(says(&mut s, n), (on, !on));
            s.take(Msg::News(News::Short(false)));
            assert_eq!(says(&mut s, n), (false, true));
        }
    }

    #[test]
    fn what_is_installed_is_not_all() {
        let mut s = manager(View::List);
        let few = || Msg::News(News::Stock(Box::new(Stock::new(nothing(), vec![Own { name: "mine".into(), version: "1-1".into(), ..Default::default() }], Default::default())), false));
        let mut see = |m: Msg| { s.take(m); s.settle(); (s.items.len(), s.now().map(|i| s.stock.name(i).to_owned()).unwrap_or_default()) };
        // Nothing of it's shown until the list is there, or there won't be one.
        assert_eq!((see(few()), see(Msg::News(News::Stock(Box::new(stock()), true)))), ((0, String::new()), (11, "alpha".into())));
        assert_eq!((see(few()), see(Msg::News(News::Done(false)))), ((0, String::new()), (1, "mine".into())));
        s.busy = true;
        s.go(Tab::Has);
        s.settle();
        assert_eq!((s.items.len(), at(&s)), (1, "mine"));
    }
    #[test]
    fn what_was_said_about_a_menu_goes_with_it() {
        let mut s = manager(View::Cards);
        let about = || Some(About { key: "entry-true-1".into(), text: "about it".into(), at: [0.0; 4], within: Some([0.0; 4]) });
        s.ui.menus.push((1, [0.0; 4], qingqi::el::el()));
        s.ui.hint.over(about());
        assert!(s.ui.hint.due(s.ui.hint.next().unwrap()));
        s.ui.tidy(true);
        assert!(!s.ui.hint.over(about()) && s.ui.hint.text().is_some());
        s.ui.tidy(false);
        // It isn't wanted any more, and doesn't come again for the same.
        assert!(s.ui.menus.is_empty() && s.ui.hint.text().is_none() && !s.ui.hint.over(about()) && s.ui.hint.next().is_none());
    }
    #[test]
    fn whether_it_goes_is_asked_in_a_dialog() {
        let mut p = Painter::new("sans-serif");
        let mut draw = |s: &Manager, w: f32, h: f32| { let mut t = view::view(s, &mut p, 1.0, (w, h), &Room::of(w, h, s), None); t.layout(&mut p, 1.0, [0.0, 0.0, w, h]); t };
        let of = |t: &El, k: &str| t.find(&|e| e.key == k).map(|e| (e.rect, e.action.clone()));
        let mut s = manager(View::List);
        let i = s.stock.find(false, "alpha").unwrap();
        s.go(Tab::Has);
        s.settle();
        s.aim(i);
        let was = of(&draw(&s, 1100.0, 680.0), "remove").unwrap();
        s.remove();
        // The details stay as they are, and nothing goes before it's known what.
        let t = draw(&s, 1100.0, 680.0);
        assert_eq!((s.dialog, of(&t, "remove").unwrap(), of(&t, "gone")), (Some(Dialog::Leave), was, None));
        std::thread::sleep(s.holds().unwrap());
        assert_eq!(of(&draw(&s, 1100.0, 680.0), "gone").unwrap().1, Some(Act::Nothing));
        let many = |s: &mut Manager| { super::super::tasks::tests::takes(s, 300); s.leaving.as_mut().unwrap().all = true; };
        many(&mut s);
        // The question and its buttons are in sight, however much goes along and however small the window is.
        for (w, h) in [(1100.0, 680.0), (view::LEAST.0, view::LEAST.1)] {
            let t = draw(&s, w, h);
            let (d, b, e) = (of(&t, "dialog").unwrap().0, of(&t, "gone").unwrap(), t.find(&|e| e.key == "leave").unwrap());
            assert!(b.1 == Some(Act::Gone) && d[1] >= 16.0 && d[1] + d[3] <= h - 16.0 + 0.01 && b.0[1] + b.0[3] <= d[1] + d[3] && e.content > e.rect[3] && e.rect[1] + e.rect[3] < b.0[1], "{d:?} {b:?}");
        }
        s.back();
        assert!(s.dialog.is_none() && s.leaving.is_none() && s.tasks.is_empty());
        // Enter there means yes.
        s.remove();
        many(&mut s);
        s.asks();
        s.yes();
        assert!(s.tasks.is_empty() && s.leaving.is_some());
        std::thread::sleep(READ);
        s.yes();
        assert!(s.dialog.is_none() && s.leaving.is_none() && s.tasks.len() == 1);
        // Once it's gone some other way there's nothing to ask.
        s.tasks.clear();
        s.remove();
        s.take(Msg::News(News::Stock(Box::new(Stock::new(nothing(), vec![], Default::default())), true)));
        assert!(s.dialog.is_none() && s.leaving.is_none());
    }
    /// One question right after the other is another one, though the dialog is the same.
    #[test]
    fn each_question_is_to_be_read() {
        let mut s = manager(View::List);
        let of = |s: &Manager, n: &str| s.stock.find(false, n).unwrap();
        for n in ["alpha", "mine"] { let i = of(&s, n); s.start(Job::Remove(vec![i])); super::super::tasks::tests::takes_many(&mut s); }
        s.ask_next();
        s.asks();
        std::thread::sleep(READ);
        s.yes();
        s.ask_next();
        assert_eq!((s.dialog, s.many.len()), (Some(Dialog::Many), 1));
        s.yes();
        s.asks();
        s.yes();
        assert_eq!(s.many.len(), 1);
        std::thread::sleep(READ);
        s.yes();
        assert!(s.dialog.is_none() && s.many.is_empty());
    }
    #[test]
    fn a_double_click_agrees_to_nothing() {
        let mut s = manager(View::Cards);
        let (none, one) = (None, Some(Dialog::Leave));
        // The first opens the dialog, and the second comes before anybody has read it.
        assert_eq!([(1, none), (2, one), (3, one), (1, one), (2, none), (1, none), (2, none)].map(|(n, d)| s.ui.is_late(n, d)), [false, true, true, false, true, false, false]);
        // What was filled in in the settings before isn't written to from here.
        s.set(Dialog::Settings);
        if let Some(e) = &mut s.setup { e.on = Some(Line::Key); }
        s.dialog = one;
        assert!(s.edit().is_none());
    }
    #[test]
    fn a_file_that_is_none() {
        let mut s = manager(View::Cards);
        s.dropped("/not/there.deb".into());
        assert!(s.dialog == Some(Dialog::File) && matches!(&s.file.as_ref().unwrap().page, file::Page::Bad(w) if w == "文件不存在"));
        // There's nothing to agree to.
        assert!(s.ask_act().is_none());
        assert!(s.jobs.is_empty() && s.dialog.is_some());
        s.back();
        assert!(s.dialog.is_none());
    }
}
