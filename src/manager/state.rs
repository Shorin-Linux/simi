//! What 软件 is showing, and what can be done with it.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use qingqi::lang::tr;
use qingqi::apps::{Focus, Started};
use qingqi::theme::{self, Theme};
use qingqi::edit::TextEdit;
use qingqi::window::{Side, Waker, Window};

use super::fetch;
use super::file::{self, File};
use super::gather::{self, Aur};
use super::jobs::{self, Lanes};
use super::menu::{Cmd, Item, Menu};
use super::setup::{Line, Setup};
use super::own::IMAGE;
use super::pics::Pics;
use super::prefs::{Prefs, Review};
use super::shelf::Kind;
use super::stock::{By, Liked, MORE, Sort, Stock, Tab, View, nothing};
use super::tasks::{Leaving, Looked, Many, Over, Task};
use super::tone::{Tone, tone};
use super::work::{self, Ask, News};
use super::{seek, shelf};
use qingqi::pictures::{Got, Pictures};
use crate::home::{self, Odd};
use crate::starts;
use crate::web::Miss;

/// How often Flathub is asked what's popular, at most.
const POPULAR: Duration = Duration::from_secs(24 * 3600);
/// What the distribution itself has.
const OFFICIAL: [&str; 3] = ["core", "extra", "multilib"];

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /** One of the window's own buttons. */ Frame(qingqi::bar::Control),
    /** It's in the way of what's below. */ Nothing, More, /** The button that opens the search, or closes it. */ Find, Field, View, Ups, /** Updates everything. */ All, Tab(Tab), /** Around things, where only the right button does something. */ Side, Blank, Grip, Bar(Strip),
    Item(u32), /** What the button on its card does. */ Get(u32), Open(u32), Renew(u32), /** Its box in the list. */ Mark(u32),
    /** Those in the details. */ Source, /** Shows the files that would be built, and one of them. */ Read, Sheet(usize), Remove, Install, Start,
    /** The list of jobs: opens it, and goes to one, or to one that's over. */ Tasks, Task(u64), Over(usize), Stop(u64), /** What has to go for it may go. */ Agree(u64), Again(u64), Log(u64),
    /** Before something is removed. */ Tick(usize), /** The same for what nobody needs any more. */ Spare, Gone, /** Names all that goes along, or only a few. */ Whole, AllGone,
    /** Below the list. */ Unmark(u32), Clear, Full, Many, /** Searches everything instead of what's installed. */ Wider,
    /** In a dialog. */ Close, Aurs, Reviews, Places, /** Something that's filled in there. */ Line(Line), /** The one that was chosen is to look at recipes, and once more at one it couldn't. */ Chosen, Judge(u64), /** Installs the file, or what fits in its place. */ Take, /** Starts it where it is. */ Run, /** An entry of the menu, or of the one beside it. */ Entry(bool, usize),
}
/// What scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Strip { List, Details, Chips, Tasks, File, /** What goes with a program, in the dialog that asks. */ Leave }
impl Strip { pub fn key(self) -> &'static str { match self { Strip::List => "bar-list", Strip::Details => "bar-side", Strip::Chips => "bar-chips", Strip::Tasks => "bar-tasks", Strip::File => "bar-file", Strip::Leave => "bar-leave" } } }

/// What's to be done to the system. Everything that asks for it ends in `Manager::work`.
#[derive(Clone, PartialEq, Debug)]
pub enum Job { Install(Vec<u32>), Remove(Vec<u32>), /** What isn't from the repositories. */ Renew(Vec<u32>), /** Updates everything that's safe. */ All, /** A file, or what it stands for if that isn't in any list. */ File(PathBuf) }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialog { Settings, /** Who's to look at recipes, once there's one that needs it. */ Review, File, /** Whether one goes, with what goes along and what it leaves behind. */ Leave, /** Whether several go, with what goes along. */ Many, /** What would be built. */ Files }

pub enum Msg { News(News), Popular(Result<Vec<Liked>, Miss>), Picture(Got), /** The file somebody has chosen, or that nobody could be asked. */ Chosen(Result<Option<PathBuf>, String>), /** The same for the folder for AppImages, and what's the matter with it. */ Folder(Result<Option<PathBuf>, String>, Option<Odd>), /** What's the matter with the one there is. */ Placed(Option<Odd>), /** A program didn't start: why. */ Cant(String), Interface, /** Something may have been installed or removed. */ Changed, /** How far a job is. */ Job(u64, jobs::News), /** What was looked at before one begins. */ Looked(Looked) }

/// What stays where it is when another list comes: the ones in sight, which place the first of them has, and how many are in a row.
struct Stay { seen: Vec<u32>, from: usize, cols: usize }

pub struct Manager {
    pub theme: Theme, pub tone: Tone, pub pics: Pics, pub prefs: Prefs, pub stock: Stock,
    /** Nothing has been read yet, or only what's installed. */ pub blank: bool, pub bare: bool, /** Something is being fetched or made. */ pub busy: bool, /** It isn't known whether there's anything newer. */ pub missed: bool, /** Software from the AUR is missing in the list, and on its way. */ pub short: bool,
    pub tab: Tab, pub words: TextEdit, pub finding: bool, /** What's searched for. */ pub sought: Vec<String>,
    /** What the list shows, and whether that has to be worked out again. */ pub items: Vec<u32>, stale: bool, /** Counts the lists, so that a frame knows whether it's still the same. */ pub turns: u32, /** The next list begins at its top. */ pub top: bool, /** What was in sight when another list came. */ stay: Option<Stay>, /** From which place in the list to which that went. */ pub shift: Option<(usize, usize)>,
    /** The one that's shown at the right, as it is in the list. */ pub at: Option<u32>, /** Sources that were chosen instead of the first. */ picked: HashMap<u32, u32>,
    /** What's ticked, in that order. */ pub chosen: Vec<u32>, /** Those that were ticked and aren't in the list while the rest of it is still on its way: whether it's flatpak's, where it's from, and its name. */ gone: Vec<(bool, String, String)>, /** All of them are shown. */ pub full: bool,
    liked: Vec<Liked>, pub hot: Vec<u32>, /** Flathub is being asked. */ pub asking: bool,
    pub dialog: Option<Dialog>, /** What the dialog about a file is about. */ pub file: Option<File>, /** Somebody is choosing one. */ choosing: bool, pub menu: Option<Menu>, /** Something is held over the window. */ pub dropping: bool, /** What's filled in in the settings. */ pub setup: Option<Setup>, /** What there is to say about the folder for AppImages there. */ pub place: Placed, /** An AppImage that's asked about as soon as it's known what there is. */ pub first: Option<String>,
    pub ui: super::input::Ui, pub picks: super::pick::Picks,
    /** What was asked for last. */ #[cfg(test)] pub jobs: Vec<Job>,
    /** Who does it. */ pub lanes: Option<Arc<Lanes>>, pub tasks: Vec<Task>, /** Those that are over, the last one first, until somebody has looked at them. */ pub over: Vec<Over>, pub count: u64, /** Those that go on although the last time was cut off. */ pub anyway: Vec<u64>,
    /** The list of them is open. */ pub panel: bool, /** One that's shown although nothing in the lists is what it's for. */ pub loose: Option<u64>, /** What's asked before something is removed. */ pub leaving: Option<Leaving>, /** Several each, whose question is asked, or will be once nothing else is. */ pub many: Vec<Many>, /** The recipe somebody reads, and those that were read, with when that was. */ pub reading: Option<super::viewer::Reading>, pub seen: Vec<(std::time::Instant, Arc<super::recipe::Recipe>)>, /** And those that the AI has looked at, with what came of it. */ pub judged: Vec<(std::time::Instant, Arc<super::recipe::Recipe>, super::review::Verdict)>,
    pub cache: PathBuf, pub to: mpsc::Sender<Msg>, pub from: mpsc::Receiver<Msg>, pub waker: Waker, /** What lets a program come to the front that the last press or key starts. */ pub focus: Focus, work: Option<mpsc::Sender<Ask>>, menus: Cell<u64>,
}

impl Manager {
    pub fn new(theme: Theme, prefs: Prefs, helpers: (Pictures, Pictures), waker: Waker, (to, from): (mpsc::Sender<Msg>, mpsc::Receiver<Msg>), (work, lanes): (Option<mpsc::Sender<Ask>>, Option<Arc<Lanes>>), cache: PathBuf, began: std::time::Instant) -> Self {
        let ui = super::input::Ui::new(&prefs, began);
        Manager {
            picks: Default::default(), tone: tone(&theme), pics: Pics::new(&theme.icon_theme, helpers), theme, prefs, stock: Stock::new(nothing(), vec![], Default::default()), blank: true, bare: true, busy: true, missed: false, short: false, tab: Tab::Get(0), words: seek::field(), finding: false, sought: vec![], items: vec![], stale: true, turns: 0, top: false, stay: None, shift: None,
            at: None, picked: HashMap::new(), chosen: vec![], gone: vec![], full: false, liked: vec![], hot: vec![], asking: false, dialog: None, file: None, choosing: false, menu: None, dropping: false, setup: None, place: Placed::Fine, first: None, ui, #[cfg(test)] jobs: vec![], lanes, tasks: vec![], over: vec![], count: 0, anyway: vec![], panel: false, loose: None, leaving: None, many: vec![], reading: None, seen: vec![], judged: vec![], cache, to, from, waker, focus: Focus::default(), work, menus: Cell::new(0),
        }
    }
    /// Once the window is there: looks whether the list is still what it should be, and goes on noticing what changes.
    pub fn begin(&self) {
        let (t, k) = (self.to.clone(), self.waker.clone());
        let tell = move |m: Msg| { t.send(m).ok(); k.wake(); };
        let t = tell.clone();
        crate::app::follow_theme(move || t(Msg::Interface));
        work::watch(move || tell(Msg::Changed));
        self.ask(Ask::Renew(self.prefs.age));
    }
    pub fn ask(&self, a: Ask) { if let Some(w) = &self.work { w.send(a).ok(); } }

    pub fn take(&mut self, m: Msg) {
        match m {
            Msg::News(News::Stock(s, there)) => self.turn_to(*s, !there),
            Msg::News(News::Over) => self.settle_tasks(),
            Msg::News(News::Short(on)) => self.short = on,
            Msg::Job(id, n) => self.job_news(id, n),
            Msg::Looked(l) => self.looked(l),
            Msg::News(News::Done(missed)) => { self.stale |= self.is_early(); (self.busy, self.missed) = (false, missed); self.gone.clear(); }
            Msg::Popular(r) => { self.asking = false; if let Ok(v) = r { self.liked = v; self.warm(); } }
            Msg::Picture(g) => self.pics.take(g),
            Msg::Changed => self.ask(Ask::Look),
            Msg::Chosen(r) => { self.choosing = false; match r { Ok(Some(p)) => self.dropped(p), Ok(None) => {} Err(e) => {
                eprintln!("simi: {e}");
                // Without a portal nobody can choose, though a file can still be dropped here.
                self.complain(tr("Couldn't open the file chooser", "无法打开文件选择窗口").into());
            } } }
            Msg::Folder(r, odd) => { self.choosing = false; match r { Ok(Some(p)) => self.put_place(p, odd), Ok(None) => {} Err(e) => { eprintln!("simi: {e}"); self.place = Placed::Nobody; } } }
            Msg::Placed(odd) => if matches!(self.place, Placed::Fine | Placed::Now(_)) { self.place = odd.filter(|o| *o != Odd::Gone || !self.prefs.images.is_empty()).map_or(Placed::Fine, Placed::Now); },
            // What's open by now matters more.
            Msg::Cant(e) => if self.dialog.is_none() { self.complain(e); },
            Msg::Interface => {
                let t = theme::load();
                qingqi::design::set_motion(theme::motion());
                if t == self.theme { return; }
                if t.icon_theme != self.theme.icon_theme { self.pics.turn(&t.icon_theme); }
                (self.tone, self.theme) = (tone(&t), t);
            }
        }
    }
    /// Another list. What's shown and chosen stays, as far as it's still there.
    fn turn_to(&mut self, s: Stock, bare: bool) {
        let old = std::mem::replace(&mut self.stock, s);
        // A program may have another source in front now. The one that was shown or ticked stays the one.
        let was = std::mem::take(&mut self.picked);
        let cards = self.prefs.view == View::Cards;
        let mut picked: HashMap<u32, u32> = HashMap::new();
        let mut again = |i: u32| {
            let n = self.stock.again(&old, was.get(&i).copied().filter(|_| cards).unwrap_or(i))?;
            if !cards { return Some(n); }
            let main = self.stock.main(n);
            if main != n && self.stock.has(main).is_none() { picked.insert(main, n); }
            Some(main)
        };
        for i in was.keys() { again(*i); }
        self.at = self.at.and_then(&mut again);
        let mut chosen: Vec<u32> = self.chosen.iter().filter_map(|i| again(*i)).collect();
        // Until all of it is there one may be missing that comes back. It isn't ticked meanwhile, so nothing happens to it.
        for (flat, from, name) in std::mem::take(&mut self.gone) { match self.stock.like(flat, &from, &name) { Some(i) if !chosen.contains(&i) => chosen.push(i), Some(_) => {} None => self.gone.push((flat, from, name)) } }
        if self.busy { self.gone.extend(self.chosen.iter().filter(|i| self.stock.again(&old, **i).is_none()).map(|i| (old.kind(*i) == Kind::Flat, old.from(*i).to_owned(), old.name(*i).to_owned()))); }
        let is_shown = matches!(self.tab, Tab::Get(_) | Tab::Hot) || self.is_searching() && self.tab != Tab::Has;
        let to = |i: u32| self.stock.again(&old, i).map(|n| if cards { self.stock.main(n) } else { n });
        // Two may come before anything is drawn.
        let stay = if self.stale { self.stay.take() } else { let r = self.ui.in_sight(self.prefs.view, self.items.len()); (is_shown && !r.is_empty()).then(|| Stay { from: r.start, cols: self.ui.cols(), seen: self.items[r].to_vec() }) };
        self.stay = stay.map(|s| Stay { seen: s.seen.into_iter().filter_map(to).collect(), ..s });
        self.ui.follow(&to);
        self.picked = picked;
        self.chosen = chosen;
        // Meanwhile somebody may have found out that it's dangerous.
        self.chosen = self.chosen.iter().copied().filter(|i| self.has_box(*i) && !(is_shown && self.danger(self.source_of(*i)).is_some())).collect();
        (self.blank, self.bare, self.stale) = (false, bare, true);
        self.pics.forget();
        // Somebody else may have removed what's asked about.
        if self.leaving.as_ref().is_some_and(|l| self.stock.find(l.name.0, &l.name.1).is_none_or(|i| self.stock.has(i).is_none())) { self.stay(); }
        // A menu is about something that may be another now.
        if self.menu.as_ref().is_some_and(|m| m.items.iter().any(|i| matches!(i, Item::Do { cmd: Cmd::Source(_), .. }))) { self.menu = None; }
        if self.tab == Tab::Hot { self.warm(); } else { self.hot.clear(); }
        self.recount();
        if let Some(i) = self.first.take().and_then(|n| self.stock.find(false, &format!("{IMAGE}{n}"))) { self.go(Tab::Has); self.pick(i, i); self.leave(i); }
    }

    // What's shown

    pub fn is_searching(&self) -> bool { !self.words.text.trim().is_empty() }
    /// Whether there's an order to choose here.
    pub fn is_sortable(&self) -> bool { matches!(self.tab, Tab::Get(_) | Tab::Has) && !self.is_searching() }
    /// What it's in the order of, if that isn't what's most needed.
    pub fn sort(&self) -> Option<Sort> { self.is_sortable().then(|| self.prefs.sort(self.tab).0) }
    /// The first list is still being made. What's installed isn't all there is.
    pub fn is_early(&self) -> bool { self.bare && self.busy && self.tab != Tab::Has }
    /// Works out the list if anything about it has changed.
    pub fn settle(&mut self) {
        if !std::mem::take(&mut self.stale) { return; }
        self.sought = seek::words(&self.words.text);
        let (sort, down) = self.prefs.sort(self.tab);
        self.items = if self.is_early() { vec![] } else if self.sought.is_empty() { self.stock.list(self.prefs.view, self.tab, sort, down, &self.hot) } else { self.stock.search(self.prefs.view, self.tab, &self.sought) };
        if let Some(s) = self.stay.take().filter(|_| !self.top) { self.hold(s); }
        self.turns = self.turns.wrapping_add(1);
        if !self.at.is_some_and(|a| self.items.contains(&a)) { self.at = self.items.first().copied(); }
    }
    /// What was in sight stays where it is, and what's new among it comes right behind. Anywhere else it's in order.
    fn hold(&mut self, s: Stay) {
        let main = |i: u32| if self.prefs.view == View::Cards { self.stock.main(i) } else { i };
        let set: std::collections::HashSet<u32> = s.seen.iter().copied().collect();
        let (mut there, mut before, mut after) = (HashMap::new(), vec![], vec![]);
        // The first of them that's still there is what the others are before or behind.
        let all: std::collections::HashSet<u32> = self.items.iter().map(|i| main(*i)).filter(|i| set.contains(i)).collect();
        let Some(first) = s.seen.iter().copied().find(|i| all.contains(i)) else { return };
        let mut behind = s.from == 0;
        for i in std::mem::take(&mut self.items) {
            let m = main(i);
            behind |= m == first;
            if set.contains(&m) { there.entry(m).or_insert(i); } else if behind { after.push(i); } else { before.push(i); }
        }
        // Only whole rows are above them.
        let over = before.split_off(before.len() - before.len() % s.cols);
        self.shift = Some((s.from, before.len()));
        self.items = before;
        self.items.extend(s.seen.iter().filter_map(|i| there.remove(i)));
        self.items.extend(over.into_iter().chain(after));
    }
    pub fn title(&self) -> &'static str {
        match self.tab { Tab::Has => tr("Installed", "已安装"), _ if self.is_searching() => tr("All", "全部"), Tab::Up => tr("Updates", "更新"), Tab::Hot => tr("Popular", "热门"), Tab::Get(0) => tr("All", "全部"), Tab::Get(c) => super::front::CATS.get(c as usize - 1).map_or(tr("All", "全部"), |c| c.get()) }
    }
    pub fn count(&self) -> String { if self.is_searching() { format!("{} / {}", self.items.len(), self.stock.pool(self.prefs.view, self.tab)) } else if self.items.is_empty() { String::new() } else { self.items.len().to_string() } }

    /// The package a program stands for: the source that was chosen, where there's a choice.
    pub fn source_of(&self, i: u32) -> u32 { if self.prefs.view == View::Cards { self.picked.get(&i).copied().unwrap_or(i) } else { i } }
    /// The package at the right.
    pub fn now(&self) -> Option<u32> { self.at.map(|i| self.source_of(i)) }
    /// Several sources to choose from.
    pub fn has_choice(&self) -> bool { self.prefs.view == View::Cards && self.at.is_some_and(|i| self.stock.has(i).is_none() && self.stock.same(i).len() > 1) }
    /// How dangerous it is, if it's known to be and isn't installed anyway. Of what's to be updated it's the new version that counts.
    pub fn danger(&self, i: u32) -> Option<u8> { Some(self.stock.rec(i).mark).filter(|m| *m > 0 && *m != shelf::UNSEEN && (self.stock.has(i).is_none() || self.tab == Tab::Up && !self.is_searching() && self.is_unsafe(i))) }
    /// Its newer version is known to be dangerous.
    pub fn is_unsafe(&self, i: u32) -> bool { self.stock.new_one(i).is_some_and(|n| matches!(n.by, By::Aur | By::Git)) && !matches!(self.stock.rec(i).mark, 0 | shelf::UNSEEN) }
    pub fn is_unseen(&self, i: u32) -> bool { self.stock.rec(i).mark == shelf::UNSEEN && self.stock.kind(i) == Kind::Aur }
    pub fn is_old(&self, i: u32) -> bool { self.stock.new_one(i).is_some() }
    /// Packages of the repositories are only updated all together.
    pub fn can_renew(&self, i: u32) -> bool { self.stock.new_one(i).is_some_and(|n| n.by != By::Repo) }
    /// Of what's newer, only what may be updated alone and without another thought can be ticked at all.
    pub fn has_box(&self, i: u32) -> bool { self.tab != Tab::Up || self.can_renew(i) && !self.is_unsafe(i) }
    pub fn can_mark(&self, i: u32) -> bool { !self.task(i).is_some_and(Task::is_on) && match self.tab { Tab::Get(_) | Tab::Hot => self.stock.has(i).is_none() && self.danger(i).is_none(), Tab::Up => self.has_box(i), Tab::Has => true } }
    /// There's something left that can be updated without another thought.
    pub fn can_renew_all(&self) -> bool { self.stock.updates().iter().any(|i| !self.is_unsafe(*i) && !self.task(*i).is_some_and(Task::is_on)) }
    pub fn source(&self, i: u32) -> &str { let f = self.stock.from(i); if self.stock.kind(i) == Kind::Repo { source(f) } else { f } }
    /// What there is to say about where it's from.
    pub fn about_source(&self, i: u32) -> &'static str {
        match self.stock.kind(i) {
            Kind::Aur => tr("Packages made and uploaded by users, not official ones", "用户制作并上传的软件包，不是官方提供的"),
            Kind::Flat => tr("The Flatpak app store. Its apps run isolated from the system and take more space", "Flatpak 应用商店，和系统隔离运行，占用空间较大"),
            Kind::Repo if OFFICIAL.contains(&self.stock.from(i)) => tr("Software maintained by Arch Linux", "Arch Linux 官方维护的软件"),
            Kind::Image => tr("A program in one file that simi has installed for you", "由 simi 为你安装的单文件程序"),
            // Put there by hand.
            Kind::Repo if i >= MORE => "",
            Kind::Repo => tr("A third-party repository that was added to this system", "系统里另外添加的第三方软件仓库"),
        }
    }
    pub fn site(&self, i: u32) -> Option<String> {
        let u = self.stock.url(i);
        if u.starts_with("https://") || u.starts_with("http://") { return Some(u.into()); }
        match self.stock.kind(i) { Kind::Aur => Some(format!("https://aur.archlinux.org/packages/{}", self.stock.name(i))), Kind::Flat => Some(format!("https://flathub.org/apps/{}", self.stock.name(i))), Kind::Repo | Kind::Image => None }
    }
    /// What the order is by, where that can be seen.
    pub fn value(&self, i: u32) -> Option<String> {
        match self.sort()? {
            Sort::Size => Some(match self.stock.size(i) { 0 => tr("Size unknown", "大小未知").into(), n => size(n) }),
            Sort::Time => Some(self.stock.has(i).filter(|o| o.time > 0).map_or_else(String::new, |o| day(o.time))),
            _ => None,
        }
    }
    /// From which version to which, in the updates.
    pub fn step(&self, i: u32) -> Option<String> { (self.tab == Tab::Up && !self.is_searching() && self.is_old(i)).then(|| self.stock.step(i))? }

    // What can be done

    pub fn go(&mut self, t: Tab) {
        self.tab = t;
        self.forget_shown();
        self.close();
        (self.at, self.finding, self.stale, self.top) = (None, false, true, true);
        self.untick();
        self.words = seek::field();
        if t == Tab::Hot { self.ui.tried = false; self.warm(); }
    }
    /// The page of what's popular. It's asked for only when somebody opens it, and once a day at most.
    fn warm(&mut self) {
        if self.liked.is_empty() || !self.asking {
            let (v, old) = fetch::popular(&self.cache, POPULAR);
            if !v.is_empty() { self.liked = v; }
            if old && !self.asking && self.work.is_some() && !self.ui.tried { self.asking = true; self.ui.tried = true; let (t, w) = (self.to.clone(), self.waker.clone()); work::popular(self.cache.clone(), move |r| { t.send(Msg::Popular(r)).ok(); w.wake(); }); }
        }
        self.hot = if self.liked.is_empty() { vec![] } else { self.stock.popular(&self.liked, crate::flat::is_there()) };
        self.stale = true;
    }
    pub fn view(&mut self, v: View) {
        if self.prefs.view == v { return; }
        // The same program goes on being shown.
        self.at = self.now().map(|i| if v == View::Cards { self.stock.main(i) } else { i });
        self.prefs.view = v;
        self.stay = None;
        self.close();
        self.stale = true;
        self.untick();
        self.ui.reveal = true;
        self.prefs.save();
    }
    /// The words have changed.
    pub fn typed(&mut self) {
        self.unpick();
        if !self.is_searching() && !self.words.text.is_empty() && self.words.preedit.is_empty() { self.words = seek::field(); }
        self.forget_shown();
        self.close();
        (self.at, self.finding, self.stale, self.top) = (None, true, true, true);
    }
    pub fn stop_finding(&mut self) {
        if self.is_searching() { (self.stale, self.top) = (true, true); }
        (self.words, self.finding) = (seek::field(), false);
    }
    pub fn untick(&mut self) { self.chosen.clear(); self.gone.clear(); }
    pub fn mark(&mut self, i: u32) { if let Some(n) = self.chosen.iter().position(|c| *c == i) { self.chosen.remove(n); } else if self.can_mark(i) { self.chosen.push(i); } }
    pub fn aim(&mut self, i: u32) { if self.at != Some(i) || self.loose.is_some() { self.forget_shown(); self.stay(); self.at = Some(i); self.ui.side.to(0.0); self.ui.side.bar.turn(); } }

    pub fn work(&mut self, j: Job) {
        // What asks for nothing, or for what must not be done like this, ends here.
        let only = |v: Vec<u32>, fits: &dyn Fn(u32) -> bool| Some(v.into_iter().filter(|i| fits(*i) && self.stock.is_sound(*i)).collect::<Vec<_>>()).filter(|v| !v.is_empty());
        let j = match j {
            Job::Install(v) => only(v, &|i| self.stock.has(i).is_none()).map(Job::Install),
            Job::Remove(v) => only(v, &|i| self.stock.has(i).is_some()).map(Job::Remove),
            Job::Renew(v) => only(v, &|i| self.can_renew(i)).map(Job::Renew),
            Job::All => self.can_renew_all().then_some(Job::All),
            Job::File(p) => Some(Job::File(p)),
        };
        let Some(j) = j else { return };
        #[cfg(test)] { self.jobs = vec![j.clone()]; }
        self.start(j);
    }
    /// Of one program, what's safe to do right away.
    pub fn install(&mut self, i: u32) { if self.danger(i).is_none() { self.work(Job::Install(vec![i])); } }
    pub fn renew(&mut self, i: u32) { if !self.is_unsafe(i) { self.work(Job::Renew(vec![i])); } }
    pub fn open(&self, i: u32) {
        let Some(o) = self.stock.has(i).filter(|o| o.can_start()) else { return };
        let Some(e) = o.entry.clone() else { return };
        // An AppImage that's in no menu is started as it is.
        let bare = o.is_image() && e.file == o.file;
        let (t, w) = (self.to.clone(), self.waker.clone());
        starts::start(&self.focus, move |f| if bare { starts::image(&e.file, &e.title, f) } else { starts::program(&e.file, f) }, move |r| if let Err(e) = r.and_then(Started::outcome) { t.send(Msg::Cant(e)).ok(); w.wake(); });
    }
    pub fn many(&mut self) {
        let v = std::mem::take(&mut self.chosen);
        self.full = false;
        self.work(match self.tab { Tab::Has => Job::Remove(v), Tab::Up => Job::Renew(v), _ => Job::Install(v) });
    }
    /// What Enter does to the program that's shown, which is what its coloured or plain button does, but never the red one.
    pub fn main(&mut self) { let Some(i) = self.now() else { return }; if self.stock.has(i).is_some() { self.open(i); } else { self.install(i); } }

    pub fn menu_at(&mut self, at: [f32; 4], side: Side, items: Vec<Item>, least: f32) {
        if items.is_empty() { return; }
        self.menus.set(self.menus.get() + 1);
        self.ui.light(None);
        self.menu = Some(Menu { id: self.menus.get(), at, side, items, sub: None, least, wide: None });
    }

    pub fn run(&mut self, c: Cmd, w: &mut Window) {
        match c {
            Cmd::File => self.pick_file(),
            Cmd::Refresh => { self.go(Tab::Up); if !std::mem::replace(&mut self.busy, true) { self.ask(Ask::Renew(Duration::ZERO)); } }
            Cmd::View(v) => self.view(v),
            Cmd::Side => { self.prefs.side ^= true; self.ui.nav.go(self.prefs.side as u8 as f32); self.prefs.save(); }
            Cmd::Sort(s) => { *self.prefs.sort_mut(self.tab) = (s, matches!(s, Sort::Size | Sort::Time)); self.sorted(); }
            Cmd::Down => { self.prefs.sort_mut(self.tab).1 ^= true; self.sorted(); }
            Cmd::Settings => self.set(Dialog::Settings),
            Cmd::Open => if let Some(i) = self.now() { self.open(i); },
            Cmd::Renew => if let Some(i) = self.now() { self.work(Job::Renew(vec![i])); },
            Cmd::Get => if let Some(i) = self.now() { self.install(i); },
            // That's what the details say already.
            Cmd::Why | Cmd::Look => {}
            Cmd::Mark => if let Some(i) = self.at { self.mark(i); },
            Cmd::Copy => if let Some(i) = self.now() { let n = self.stock.name(i).to_owned(); w.copy_text(&n); },
            Cmd::Site => if let Some(u) = self.now().and_then(|i| self.site(i)) { starts::page(u, &self.focus); },
            Cmd::Remove => self.remove(),
            Cmd::Source(i) => if let Some(a) = self.at { if a == i { self.picked.remove(&a); } else { self.picked.insert(a, i); } },
            Cmd::Aur(a) => self.set_aur(a),
            Cmd::Place(p) => { let (t, w) = (self.to.clone(), self.waker.clone()); std::thread::spawn(move || { let odd = home::odd(&p); t.send(Msg::Folder(Ok(Some(p)), odd)).ok(); w.wake(); }); }
            Cmd::Folder => self.pick_folder(),
            Cmd::Review(r) => self.set_review(r),
        }
    }
    fn sorted(&mut self) { (self.at, self.stale, self.top) = (None, true, true); self.prefs.save(); }
    pub fn remove(&mut self) { if let Some(i) = self.now() { self.leave(i); } }
    /// Closes whatever is asking something, which means no.
    pub fn close(&mut self) { match self.dialog.take() { Some(Dialog::Leave) => self.leaving = None, Some(Dialog::Review) => self.none_chosen(), Some(Dialog::Many) => self.none_gone(), _ => {} } }
    fn set_aur(&mut self, a: Aur) {
        if self.prefs.aur == a { return; }
        self.prefs.aur = a;
        self.prefs.save();
        self.busy = true;
        self.ask(Ask::Aur(a));
        self.ask(Ask::Renew(self.prefs.age));
    }
    fn set_review(&mut self, r: Review) { if self.prefs.ai != Some(r) { self.judged.clear(); } self.prefs.ai = Some(r); self.prefs.save(); self.setup = Some(Setup::new(&self.prefs)); }
    /// Opens one where there's something to set.
    pub fn set(&mut self, d: Dialog) {
        (self.dialog, self.setup, self.menu, self.place) = (Some(d), Some(Setup::new(&self.prefs)), None, Placed::Fine);
        if d != Dialog::Settings || cfg!(test) { return; }
        // It may be on a disk that takes its time.
        let (t, w, p) = (self.to.clone(), self.waker.clone(), home::place_of(&self.prefs.images));
        std::thread::spawn(move || { t.send(Msg::Placed(home::odd(&p))).ok(); w.wake(); });
    }
    fn pick_folder(&mut self) {
        if std::mem::replace(&mut self.choosing, true) { return; }
        let (t, w) = (self.to.clone(), self.waker.clone());
        std::thread::spawn(move || { let r = super::choose::folder(); let odd = r.as_ref().ok().and_then(|p| home::odd(p.as_ref()?)); t.send(Msg::Folder(r, odd)).ok(); w.wake(); });
    }
    /// From now on AppImages go there, if they can. Those that are installed stay where they are.
    fn put_place(&mut self, p: PathBuf, odd: Option<Odd>) {
        let s = home::said_of(&p);
        // The one it is by itself is made once it's needed.
        if let Some(o) = odd.filter(|o| *o != Odd::Gone || !s.is_empty()) { self.place = Placed::Not(p, o); return; }
        self.place = Placed::Fine;
        if home::place_of(&self.prefs.images) != p { self.prefs.images = s; self.prefs.save(); }
    }
    /// Some that are installed are in another folder than the next ones.
    pub fn has_elsewhere(&self) -> bool { let p = home::place_of(&self.prefs.images); self.stock.own.iter().any(|o| o.is_image() && !o.lost && o.file.parent() != Some(&p)) }
    fn pick_file(&mut self) {
        if std::mem::replace(&mut self.choosing, true) { return; }
        let (t, w) = (self.to.clone(), self.waker.clone());
        std::thread::spawn(move || { t.send(Msg::Chosen(super::choose::file())).ok(); w.wake(); });
    }
    /// Says why something can't be done.
    fn complain(&mut self, why: String) { self.dropped(PathBuf::new()); if let Some(f) = &mut self.file { f.page = file::Page::Bad(why); } }
    /// A file somebody has chosen or dropped on the window.
    pub fn dropped(&mut self, p: PathBuf) {
        let w = self.waker.clone();
        self.file = Some(File::new(p, std::sync::Arc::new(move || w.wake())));
        self.close();
        self.panel(false, None);
        self.dialog = Some(Dialog::File);
        self.menu = None;
        self.heard();
    }
    /// Something more is known about the file. What's installed already is only shown.
    pub fn heard(&mut self) {
        let Some(f) = &mut self.file else { return };
        f.hear();
        if std::mem::take(&mut f.gone) && self.dialog == Some(Dialog::File) { self.dialog = None; }
        let Some(n) = f.there.take() else { return };
        let flat = matches!(f.page, file::Page::Flat(_));
        match [flat, true, false].iter().find_map(|k| self.stock.find(*k, &n).filter(|i| self.stock.has(*i).is_some())) { Some(i) => self.show(i), None => f.page = file::Page::Nothing }
    }
    /// Goes to this one, among all of them.
    pub fn show(&mut self, i: u32) {
        self.go(Tab::Get(0));
        self.pick(if self.prefs.view == View::Cards { self.stock.main(i) } else { i }, i);
    }
    /// Shows one that's in the list, as the package `i`.
    pub fn pick(&mut self, a: u32, i: u32) {
        if a != i { self.picked.insert(a, i); } else { self.picked.remove(&a); }
        (self.at, self.loose, self.ui.reveal) = (Some(a), None, true);
    }
    /// The one in the lists that was found for the file.
    pub fn found(&self) -> Option<u32> { match &self.file.as_ref()?.page { file::Page::Match(o) => self.stock.find(o.flat.is_some(), &o.name), file::Page::Flat(Some(o)) => self.stock.find(true, &o.name), _ => None } }
    /// What the dialog about a file offers.
    pub fn take_file(&mut self) {
        if !self.file.as_ref().is_some_and(File::ready) { return; }
        self.dialog = None;
        let f = self.file.as_ref().map(|f| (f.path.clone(), matches!(&f.page, file::Page::Match(o) if o.again)));
        let found = self.found();
        if let Some(i) = found { self.show(i); }
        // One that's there, but not whole, is installed like the file itself.
        // A package file is the one that was chosen, whatever else is called like it.
        match (found, f) { (Some(i), Some((_, false))) => self.work(Job::Install(vec![i])), (_, Some((p, _))) => self.work(Job::File(p)), _ => {} }
    }
}

/// What people call a repository.
pub fn source(repo: &str) -> &str { if OFFICIAL.contains(&repo) { tr("Official repositories", "官方仓库") } else { repo } }
/// A size in KiB as it's shown.
pub fn size(k: u32) -> String { let v = f64::from(k); if k < 1 << 10 { format!("{k} KiB") } else if v < 1024.0 * 1024.0 { format!("{:.1} MiB", v / 1024.0) } else { format!("{:.1} GiB", v / 1024.0 / 1024.0) } }
fn day(t: i64) -> String { let s = qingqi::local(std::time::UNIX_EPOCH + Duration::from_secs(t.max(0) as u64), " ", false); s.split(' ').next().unwrap_or_default().into() }

/// What there is to say about the folder for AppImages.
#[derive(Clone, PartialEq, Debug)]
pub enum Placed { Fine, /** The one there is isn't as it should be. */ Now(Odd), /** One that was chosen can't be it. */ Not(PathBuf, Odd), /** There's nobody who could ask for another one. */ Nobody }

/// What's needed before there's a window: the settings, the list of last time on its way, and somebody to draw icons.
pub struct Start { pub prefs: Prefs, pub to: mpsc::Sender<Msg>, pub from: mpsc::Receiver<Msg>, pub work: mpsc::Sender<Ask>, pub lanes: Arc<Lanes>, pub cache: PathBuf }
pub fn start(wake: impl Fn() + Send + Sync + Clone + 'static) -> Start {
    let (prefs, cache, (to, from)) = (Prefs::load(), gather::cache(), mpsc::channel());
    let (t, w) = (Mutex::new(to.clone()), wake.clone());
    let lanes = Lanes::new(move |id, n| { if let Ok(t) = t.lock() { t.send(Msg::Job(id, n)).ok(); } w(); });
    let t = to.clone();
    let work = work::start(cache.clone(), prefs.aur, prefs.projects, move |n| { t.send(Msg::News(n)).ok(); wake(); });
    work.send(Ask::Open).ok();
    Start { prefs, to, from, work, lanes, cache }
}
