//! The buttons of the details and of the dialogs that ask before something goes, by keyboard.
use std::path::PathBuf;
use std::time::{Duration, Instant};
use qingqi::lang::tr;
use qingqi::keys::{Key, Mods};
use super::file::Page;
use super::pages::folded;
use super::state::{Act, Dialog, Manager};
use super::stock::{PARTS, View};
use super::tasks::{At, Found, Name, Runs, What};
use super::view::Kindly;
use crate::install::Why;

/// One of them: its key, what it says, how it looks, and what it does.
#[derive(Clone, PartialEq, Debug)]
pub struct Does { pub key: &'static str, pub label: &'static str, pub how: Kindly, pub act: Act }
pub fn does(key: &'static str, label: &'static str, how: Kindly, act: Act) -> Does { Does { key, label, how, act } }

/// What they are about: the program with its source, its job, and what that asks.
type About = (Option<(Name, String)>, Option<u64>, Option<At>);
/// The same of a dialog: which question it is, or which file it's about.
type Asks = (Option<u64>, Option<PathBuf>);
/// The one the keys are on, and what was there when they went to it.
pub struct Pick { at: usize, about: About, all: Vec<Does> }
/// Enter waits that long after a button has gone from under the keys. It was meant for that one.
const LOST: Duration = Duration::from_millis(400);
#[derive(Default)]
pub struct Picks { side: Option<Pick>, /** In a dialog: which one, and what that asks about. */ ask: Option<(String, Asks)>, /** It's to be scrolled into sight. */ pub show: bool, lost: Option<Instant> }

impl Picks {
    pub fn in_dialog(&self) -> Option<&str> { self.ask.as_ref().map(|p| &*p.0) }
}

impl Manager {
    /// Those at the bottom of the details, for the program or for its job.
    pub fn side_buttons(&self) -> Vec<Does> {
        if let Some(t) = self.shown_task() {
            let stop = |key| does(key, tr("Cancel", "取消"), Kindly::Plain, Act::Stop(t.id));
            return match &t.at {
                At::Ask(_) => vec![stop("no"), does("yes", t.what.verb(), Kindly::Main, Act::Agree(t.id))],
                At::Review(_) => vec![stop("stop")],
                At::Decide(d) => {
                    let (say, how) = if d.is_calm() { (t.what.verb(), Kindly::Main) } else { (if t.what == What::Renew { tr("Update anyway", "仍然更新") } else { tr("Install anyway", "仍然安装") }, Kindly::Red) };
                    d.has_failed().then(|| does("again", tr("Retry", "重试"), Kindly::Plain, Act::Judge(t.id))).into_iter().chain([does("yes", say, how, Act::Agree(t.id))]).collect()
                }
                At::Failed(w) => t.log_file().map(|_| does("log", tr("View log", "查看日志"), Kindly::Plain, Act::Log(t.id))).into_iter().chain([if matches!(w, Why::Never(_)) { does("no", tr("Close", "关闭"), Kindly::Plain, Act::Stop(t.id)) } else { does("again", tr("Retry", "重试"), Kindly::Main, Act::Again(t.id)) }]).collect(),
                _ if t.can_stop() => vec![stop("stop")],
                _ => vec![does("stop", tr("Cancel", "取消"), Kindly::Off, Act::Nothing)],
            };
        }
        let Some(i) = self.now() else { return vec![] };
        match (self.stock.has(i), self.danger(i)) {
            // What programs run on goes once none of them needs it any more.
            (Some(_), _) if i >= PARTS => vec![],
            (Some(o), _) => std::iter::once(does("remove", tr("Uninstall", "卸载"), Kindly::Red, Act::Remove)).chain(o.entry.is_some().then(|| does("start", tr("Open", "打开"), Kindly::Plain, Act::Start))).collect(),
            (None, Some(_)) => vec![does("install", tr("Install anyway", "仍然安装"), Kindly::Red, Act::Install)],
            _ => vec![does("install", tr("Install", "安装"), Kindly::Main, Act::Install)],
        }
    }
    /// Those of the dialogs that ask whether something goes or comes.
    pub fn ask_buttons(&self) -> Vec<Does> {
        let (no, close) = (does("close", tr("Cancel", "取消"), Kindly::Plain, Act::Close), does("close", tr("Close", "关闭"), Kindly::Plain, Act::Close));
        let get = does("take", tr("Install", "安装"), Kindly::Main, Act::Take);
        match self.dialog {
            Some(Dialog::Leave) => match self.leaving.as_ref().map(|l| &l.found) {
                Some(Some(Found { plan: Err(_), .. })) => vec![close],
                Some(Some(_)) => vec![no, does("gone", tr("Uninstall", "卸载"), Kindly::Gone, Act::Gone)],
                _ => vec![no, does("gone", tr("Uninstall", "卸载"), Kindly::Off, Act::Nothing)],
            },
            Some(Dialog::Many) => vec![no, does("gone", tr("Uninstall", "卸载"), Kindly::Gone, Act::AllGone)],
            Some(Dialog::File) => match self.file.as_ref().map(|f| &f.page) {
                Some(Page::Package | Page::Flat(Some(_))) => vec![no, get],
                Some(Page::Image) => vec![no, does("run", tr("Run", "直接运行"), Kindly::Plain, Act::Run), get],
                Some(Page::Match(o)) => vec![no, if o.again { does("take", tr("Reinstall", "重新安装"), Kindly::Main, Act::Take) } else { get }],
                Some(Page::Nothing | Page::Bad(_)) => vec![close],
                _ => vec![no],
            },
            _ => vec![],
        }
    }
    /// All that the keys can go to in such a dialog, from the top: what unfolds and the boxes first.
    fn spots(&self) -> Vec<(String, Act)> {
        let mut v = vec![];
        if self.dialog == Some(Dialog::Leave) && let Some((l, f)) = self.leaving.as_ref().and_then(|l| Some((l, l.found.as_ref().filter(|f| f.plan.is_ok())?))) {
            if folded(f.along(&l.name.1).len()) > 0 { v.push(("all".into(), Act::Whole)); }
            v.extend((0..f.left.len()).map(|n| (format!("left-{n}"), Act::Tick(n))));
            if matches!(f.spare, Runs::Free(..)) { v.push(("spare".into(), Act::Spare)); }
        }
        if self.dialog == Some(Dialog::Many) && self.many.first().is_some_and(|m| m.spare.is_some()) { v.push(("spare".into(), Act::Spare)); }
        v.extend(self.ask_buttons().into_iter().filter(|d| d.how != Kindly::Off).map(|d| (d.key.into(), d.act)));
        v
    }
    /// The one of those that Enter presses. Until the keys have gone somewhere it's the one that does it, if that can be done.
    fn asked_at(&self, v: &[(String, Act)]) -> Option<usize> {
        self.picks.ask.as_ref().and_then(|p| v.iter().position(|s| s.0 == p.0)).or_else(|| v.iter().position(|s| matches!(s.1, Act::Gone | Act::AllGone | Act::Take)))
    }
    pub fn ask_act(&self) -> Option<Act> { let v = self.spots(); Some(v[self.asked_at(&v)?].1.clone()) }
    fn asks_about(&self) -> Asks {
        match self.dialog { Some(Dialog::Leave) => (self.leaving.as_ref().map(|l| l.id), None), Some(Dialog::File) => (None, self.file.as_ref().map(|f| f.path.clone())), _ => (self.question(), None) }
    }
    fn about(&self) -> About {
        let t = self.shown_task();
        (self.now().map(|i| (self.name_of(i), self.source(i).to_owned())), t.map(|t| t.id), t.map(|t| &t.at).filter(|a| matches!(a, At::Ask(_) | At::Decide(_) | At::Failed(_))).cloned())
    }

    /// Whether that's what Enter presses, and that's to be seen.
    pub fn is_picked(&self, key: &str) -> bool {
        if self.menu.is_some() { return false; }
        if self.dialog.is_none() { return self.picks.side.as_ref().is_some_and(|p| p.all[p.at].key == key); }
        let v = self.spots();
        self.asked_at(&v).is_some_and(|i| v[i].0 == key)
    }
    /// The keys go back to the programs.
    pub fn unpick(&mut self) { self.picks.side = None; }
    pub fn has_pick(&self) -> bool { self.picks.side.is_some() }
    /// Lets go of a button once it isn't what it was any more.
    pub fn check_picks(&mut self) {
        if let Some(p) = &self.picks.side && (p.about != self.about() || p.all != self.side_buttons()) { (self.picks.side, self.picks.lost) = (None, Some(Instant::now())); }
        if let Some(p) = &self.picks.ask && (p.1 != self.asks_about() || !self.spots().iter().any(|s| s.0 == p.0)) { self.picks.ask = None; }
    }
    /// Goes to the next one that can be used, or the one before. From the last to the first only if it's to go `round`. False if there's none that way.
    fn pick_next(&mut self, back: bool, round: bool) -> bool {
        let all = self.side_buttons();
        let on: Vec<usize> = (0..all.len()).filter(|i| all[*i].how != Kindly::Off).collect();
        if on.is_empty() { return false; }
        let was = self.picks.side.as_ref().and_then(|p| on.iter().position(|i| *i == p.at));
        let Some(to) = was.map_or(Some(0), |n| beside(n, on.len(), back, round)) else { return false };
        self.picks.side = Some(Pick { at: on[to], about: self.about(), all });
        // They're below everything else, and that may be more than fits.
        let end = self.ui.side.most();
        self.ui.side.to(end);
        true
    }
    /// Enter comes right after what it could have been meant for has gone.
    pub fn is_lost(&self) -> bool { self.picks.lost.is_some_and(|t| t.elapsed() < LOST) }
    /// A dialog has been answered with Enter. A second one isn't for what's below it.
    pub fn answered(&mut self) { if self.dialog.is_none() { self.picks.lost = Some(Instant::now()); } }
    /// A key while nothing is asked, as far as it's about the buttons in the details. `end`: the search has no use for one that goes right. What's to be done then, and whether that was all.
    pub fn side_key(&mut self, k: &Key, m: Mods, held: bool, end: bool) -> (Option<Act>, bool) {
        let (list, plain) = (self.prefs.view == View::List, !m.alt && !m.logo);
        let vim = plain && !m.shift;
        if *k == Key::Enter && self.is_lost() { return (None, true); }
        let Some(p) = &self.picks.side else {
            let there = match k { Key::Tab => !list && !m.shift, Key::Right => list && vim && !m.ctrl && end, Key::Command('l') => list && vim, _ => false };
            if there { self.pick_next(false, false); }
            return (None, there);
        };
        match k {
            Key::Enter => return ((!held).then(|| p.all[p.at].act.clone()), true),
            Key::Tab if !list => { self.pick_next(m.shift, true); }
            Key::Right if plain => { self.pick_next(false, false); }
            Key::Command('l') if vim => { self.pick_next(false, false); }
            Key::Left if plain => if !self.pick_next(true, false) && list { self.unpick(); },
            Key::Command('h') if vim => if !self.pick_next(true, false) && list { self.unpick(); },
            Key::Delete | Key::Menu => return (None, false),
            // Everything else is for the programs or the search.
            _ => { self.unpick(); return (None, false); }
        }
        (None, true)
    }
    /// A key while a dialog asks. What's to be done then, and whether that was all.
    pub fn ask_key(&mut self, k: &Key, m: Mods, held: bool) -> (Option<Act>, bool) {
        let v = self.spots();
        let at = self.asked_at(&v);
        let is_button = |i: usize| !matches!(v[i].1, Act::Whole | Act::Tick(_) | Act::Spare);
        let vim = !m.shift;
        // It may have been scrolled out of sight, and it's to be seen what the key does to it.
        if at.is_some_and(|i| !is_button(i)) && (*k == Key::Enter || *k == Key::Text(" ".into())) { self.picks.show = true; }
        let to = match k {
            Key::Enter => return ((!held).then(|| self.ask_act()).flatten(), true),
            Key::Text(t) if t == " " => return ((!held).then_some(()).and(at.filter(|i| !is_button(*i))).map(|i| v[i].1.clone()), true),
            // Without one that Enter presses it begins at the first.
            Key::Tab => at.map_or(Some(0), |n| beside(n, v.len(), m.shift, true)),
            Key::Left => at.map_or(Some(0), |n| beside(n, v.len(), true, false).filter(|i| is_button(*i))),
            Key::Command('h') if vim => at.map_or(Some(0), |n| beside(n, v.len(), true, false).filter(|i| is_button(*i))),
            Key::Right => at.map_or(Some(0), |n| beside(n, v.len(), false, false).filter(|_| is_button(n))),
            Key::Command('l') if vim => at.map_or(Some(0), |n| beside(n, v.len(), false, false).filter(|_| is_button(n))),
            // Up and down there are only the boxes, and the buttons are one below them. Beyond that they scroll.
            Key::Up => { let Some(i) = at.and_then(|n| (0..n).rev().find(|i| !is_button(*i))) else { return (None, false) }; Some(i) }
            Key::Down => { let Some(n) = at.filter(|n| !is_button(*n)) else { return (None, false) }; if is_button(n + 1) { self.picks.ask = None; return (None, true); } Some(n + 1) }
            _ => return (None, false),
        };
        // Even where there's none that way it's to be seen where the keys are.
        if let Some(i) = to.or(at).filter(|i| *i < v.len()) { (self.picks.ask, self.picks.show) = (Some((v[i].0.clone(), self.asks_about())), !is_button(i)); }
        (None, true)
    }
}

/// The one after, or before. None at the end, unless it goes `round`.
fn beside(at: usize, n: usize, back: bool, round: bool) -> Option<usize> { if back { at.checked_sub(1).or(round.then_some(n - 1)) } else { Some(at + 1).filter(|i| *i < n).or(round.then_some(0)) } }

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::input::tests::manager;
    use super::super::jobs::News;
    use super::super::state::Job;
    use super::super::stock::Tab;
    use crate::install::Doing;

    const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, logo: false };
    const NONE: Mods = Mods { shift: false, ..SHIFT };
    fn at(s: &Manager) -> &'static str { s.picks.side.as_ref().map_or("", |p| p.all[p.at].label) }
    fn on(v: View, name: &str) -> Manager { let mut s = manager(v); let i = s.stock.find(false, name).unwrap(); s.aim(i); s }

    #[test]
    fn the_keys_reach_the_buttons_of_the_details() {
        // One with both of them. The list has Tab for something else, and gets there and back to the side.
        let both = |v| { let mut s = on(v, "alpha"); for o in &mut s.stock.own { o.entry = Some(Default::default()); } s };
        let mut s = both(View::Cards);
        let go = |s: &mut Manager, k: Key, m: Mods, want: &str| { let done = s.side_key(&k, m, false, true); assert!(done.0.is_none()); assert_eq!((at(s), done.1), (want, !matches!(k, Key::Down | Key::Command('j')) && (!want.is_empty() || matches!(k, Key::Left | Key::Command('h')))), "{k:?}"); };
        for (k, m, want) in [(Key::Tab, NONE, "卸载"), (Key::Tab, NONE, "打开"), (Key::Tab, NONE, "卸载"), (Key::Tab, SHIFT, "打开"), (Key::Right, NONE, "打开"), (Key::Left, NONE, "卸载"), (Key::Left, NONE, "卸载"), (Key::Command('l'), NONE, "打开"), (Key::Command('h'), NONE, "卸载"), (Key::Down, NONE, ""), (Key::Tab, NONE, "卸载"), (Key::Command('j'), NONE, "")] { go(&mut s, k, m, want); }
        assert!(!s.side_key(&Key::Right, NONE, false, true).1 && !s.side_key(&Key::Tab, SHIFT, false, true).1);
        s = both(View::List);
        assert!(!s.side_key(&Key::Tab, NONE, false, true).1 && !s.side_key(&Key::Right, NONE, false, false).1);
        for (k, want) in [(Key::Right, "卸载"), (Key::Right, "打开"), (Key::Left, "卸载"), (Key::Left, ""), (Key::Command('l'), "卸载"), (Key::Command('h'), "")] { go(&mut s, k, NONE, want); }
        // There Tab still marks, also from there.
        go(&mut s, Key::Right, NONE, "卸载");
        assert!(!s.side_key(&Key::Tab, NONE, false, true).1 && at(&s).is_empty());
        // Enter does it, once.
        go(&mut s, Key::Right, NONE, "卸载");
        assert_eq!((s.side_key(&Key::Enter, NONE, true, true), s.side_key(&Key::Enter, NONE, false, true)), ((None, true), (Some(Act::Remove), true)));
        // A letter is for the search.
        assert!(!s.side_key(&Key::Text("a".into()), NONE, false, true).1 && at(&s).is_empty());
    }
    #[test]
    fn enter_hits_nothing_that_came_under_it() {
        let mut s = manager(View::Cards);
        let i = (0..s.stock.len() as u32).find(|i| s.stock.has(*i).is_none() && s.danger(*i).is_none() && s.stock.is_sound(*i)).unwrap();
        s.aim(i);
        s.pick_next(false, false);
        assert_eq!(at(&s), "安装");
        // It begins by itself, as if from another place.
        s.start(Job::Install(vec![i]));
        s.check_picks();
        assert!(at(&s).is_empty() && s.side_key(&Key::Enter, NONE, false, true) == (None, true));
        s.picks.lost = None;
        assert_eq!(s.side_key(&Key::Enter, NONE, false, true), (None, false));
        let id = s.tasks[0].id;
        s.tasks[0].at = At::Wait;
        s.pick_next(false, false);
        // Nothing about it changes while it can be stopped, however far it is.
        s.job_news(id, News::Now(Doing::Load(1, None, 1), 0.5, true));
        s.check_picks();
        assert_eq!(at(&s), "取消");
        s.job_news(id, News::Now(Doing::Install, 0.6, false));
        s.check_picks();
        assert!(at(&s).is_empty());
        // Grey, so there's nothing to go to.
        assert!(!s.pick_next(false, false) && at(&s).is_empty());
        s.tasks[0].at = At::Failed(Why::Say("x".into()));
        s.pick_next(false, false);
        assert_eq!(at(&s), "重试");
        // The same button, about something else.
        s.tasks[0].at = At::Failed(Why::Say("y".into()));
        s.check_picks();
        assert!(at(&s).is_empty());
        s.pick_next(false, false);
        s.go(Tab::Has);
        s.check_picks();
        assert!(at(&s).is_empty());
    }
    #[test]
    fn the_question_can_be_answered_by_keys() {
        let mut s = on(View::Cards, "alpha");
        s.pick_next(false, false);
        s.remove();
        // Only no can be said before it's known what goes, and nothing looks as if Enter meant yes.
        assert!(s.ask_act().is_none() && !s.is_picked("gone") && !s.is_picked("remove"));
        for _ in 0..2 { s.ask_key(&Key::Tab, NONE, false); assert!(s.is_picked("close")); }
        super::super::tasks::tests::takes(&mut s, 1);
        s.check_picks();
        assert!(s.is_picked("close"));
        let go = |s: &mut Manager, v: &[(Key, Mods, &str)]| for (k, m, want) in v { assert_eq!(s.ask_key(k, *m, false), (None, true)); assert!(s.is_picked(want), "{k:?} {want}"); };
        go(&mut s, &[(Key::Tab, NONE, "gone"), (Key::Tab, NONE, "close"), (Key::Right, NONE, "gone"), (Key::Right, NONE, "gone"), (Key::Left, NONE, "close"), (Key::Left, NONE, "close"), (Key::Command('l'), NONE, "gone"), (Key::Command('h'), NONE, "close")]);
        assert_eq!(s.ask_key(&Key::Enter, NONE, false), (Some(Act::Close), true));
        s.close();
        s.answered();
        // No. The keys are where they were, and a second Enter doesn't ask again.
        assert!(s.tasks.is_empty() && s.is_picked("remove") && s.side_key(&Key::Enter, NONE, false, true) == (None, true));
        s.remove();
        super::super::tasks::tests::takes(&mut s, 9);
        for n in 0..3 { s.leaving.as_mut().unwrap().found.as_mut().unwrap().left.push((super::super::left::Left { path: format!("/x/{n}").into(), size: 1, sure: true }, true)); }
        s.check_picks();
        // Another question. Enter means yes from the start, and that shows.
        assert!(s.is_picked("gone") && s.ask_act() == Some(Act::Gone));
        go(&mut s, &[(Key::Tab, NONE, "all"), (Key::Tab, NONE, "left-0"), (Key::Tab, SHIFT, "all"), (Key::Tab, SHIFT, "gone"), (Key::Up, NONE, "left-2"), (Key::Down, NONE, "gone"), (Key::Left, NONE, "close"), (Key::Left, NONE, "close"), (Key::Up, NONE, "left-2"), (Key::Right, NONE, "left-2"), (Key::Up, NONE, "left-1"), (Key::Up, NONE, "left-0"), (Key::Up, NONE, "all")]);
        // Further up there's only text, and that scrolls. Space and Enter do the same there.
        assert_eq!(s.ask_key(&Key::Up, NONE, false), (None, false));
        let space = Key::Text(" ".into());
        assert_eq!([&space, &Key::Enter].map(|k| s.ask_key(k, NONE, false).0), [Some(Act::Whole), Some(Act::Whole)]);
        s.ask_key(&Key::Tab, NONE, false);
        // Scrolled away meanwhile, it's shown again.
        s.picks.show = false;
        assert_eq!((s.ask_key(&space, NONE, false).0, s.ask_key(&space, NONE, true).0), (Some(Act::Tick(0)), None));
        assert!(std::mem::take(&mut s.picks.show));
        // On a button it's nothing.
        for _ in 0..4 { s.ask_key(&Key::Tab, NONE, false); }
        assert!(s.is_picked("gone") && s.ask_key(&space, NONE, false) == (None, true) && s.ask_key(&Key::Enter, NONE, false).0 == Some(Act::Gone));
        // Nobody has read it yet.
        s.yes();
        assert!(s.dialog.is_some());
        // What nobody needs then comes after what's left.
        let free = || crate::spare::Spare { title: "GNOME 51".into(), ..Default::default() };
        s.leaving.as_mut().unwrap().found.as_mut().unwrap().spare = Runs::Free(free(), true);
        go(&mut s, &[(Key::Up, NONE, "spare"), (Key::Up, NONE, "left-2"), (Key::Down, NONE, "spare"), (Key::Down, NONE, "gone"), (Key::Tab, SHIFT, "close"), (Key::Tab, SHIFT, "spare"), (Key::Right, NONE, "spare")]);
        assert_eq!([&space, &Key::Enter].map(|k| s.ask_key(k, NONE, false).0), [Some(Act::Spare), Some(Act::Spare)]);
    }
    #[test]
    fn a_file_can_be_started_by_keys() {
        let mut s = manager(View::Cards);
        s.dropped("/not/there.AppImage".into());
        // There's only one button, and Enter isn't for that.
        assert!(s.ask_act().is_none() && !s.is_picked("close"));
        s.file.as_mut().unwrap().page = Page::Image;
        for (k, want, act) in [(None, "take", Act::Take), (Some(Key::Left), "run", Act::Run), (Some(Key::Tab), "take", Act::Take), (Some(Key::Tab), "close", Act::Close), (Some(Key::Right), "run", Act::Run)] {
            if let Some(k) = k { s.ask_key(&k, NONE, false); }
            assert!(s.is_picked(want) && s.ask_act() == Some(act), "{want}");
        }
    }
}
