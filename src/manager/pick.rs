//! The buttons of the details and of the dialogs that ask before something goes, by keyboard.
use std::time::{Duration, Instant};
use qingqi::keys::{Key, Mods};
use super::state::{Act, Dialog, Manager};
use super::stock::{PARTS, View};
use super::tasks::{At, Found, Name, What};
use super::view::Kindly;
use crate::install::Why;

/// One of them: its key, what it says, how it looks, and what it does.
#[derive(Clone, PartialEq, Debug)]
pub struct Does { pub key: &'static str, pub label: &'static str, pub how: Kindly, pub act: Act }
pub fn does(key: &'static str, label: &'static str, how: Kindly, act: Act) -> Does { Does { key, label, how, act } }

/// What they are about: the program with its source, its job and what that asks, or the question of a dialog.
type About = (Option<(Name, String)>, Option<u64>, Option<At>);
/// The one the keys are on, and what was there when they went to it.
pub struct Pick { at: usize, about: About, all: Vec<Does> }
/// Enter waits that long after a button has gone from under the keys. It was meant for that one.
const LOST: Duration = Duration::from_millis(400);
#[derive(Default)]
pub struct Picks { side: Option<Pick>, ask: Option<Pick>, lost: Option<Instant> }

impl Manager {
    /// Those at the bottom of the details, for the program or for its job.
    pub fn side_buttons(&self) -> Vec<Does> {
        if let Some(t) = self.shown_task() {
            let stop = |key| does(key, "取消", Kindly::Plain, Act::Stop(t.id));
            return match &t.at {
                At::Ask(_) => vec![stop("no"), does("yes", t.what.verb(), Kindly::Main, Act::Agree(t.id))],
                At::Review(_) => vec![stop("stop")],
                At::Decide(d) => {
                    let (say, how) = if d.is_calm() { (t.what.verb(), Kindly::Main) } else { (if t.what == What::Renew { "仍然更新" } else { "仍然安装" }, Kindly::Red) };
                    d.has_failed().then(|| does("again", "重试", Kindly::Plain, Act::Judge(t.id))).into_iter().chain([does("yes", say, how, Act::Agree(t.id))]).collect()
                }
                At::Failed(w) => t.log_file().map(|_| does("log", "查看日志", Kindly::Plain, Act::Log(t.id))).into_iter().chain([if matches!(w, Why::Never(_)) { does("no", "关闭", Kindly::Plain, Act::Stop(t.id)) } else { does("again", "重试", Kindly::Main, Act::Again(t.id)) }]).collect(),
                _ if t.can_stop() => vec![stop("stop")],
                _ => vec![does("stop", "取消", Kindly::Off, Act::Nothing)],
            };
        }
        let Some(i) = self.now() else { return vec![] };
        match (self.stock.has(i), self.danger(i)) {
            // What programs run on goes once none of them needs it any more.
            (Some(_), _) if i >= PARTS => vec![],
            (Some(o), _) => std::iter::once(does("remove", "卸载", Kindly::Red, Act::Remove)).chain(o.entry.is_some().then(|| does("start", "打开", Kindly::Plain, Act::Start))).collect(),
            (None, Some(_)) => vec![does("install", "仍然安装", Kindly::Red, Act::Install)],
            _ => vec![does("install", "安装", Kindly::Main, Act::Install)],
        }
    }
    /// Those of the dialog that asks whether something goes.
    pub fn ask_buttons(&self) -> Vec<Does> {
        let no = does("close", "取消", Kindly::Plain, Act::Close);
        match self.dialog {
            Some(Dialog::Leave) => match self.leaving.as_ref().map(|l| &l.found) {
                Some(Some(Found { plan: Err(_), .. })) => vec![does("close", "关闭", Kindly::Plain, Act::Close)],
                Some(Some(_)) => vec![no, does("gone", "卸载", Kindly::Gone, Act::Gone)],
                _ => vec![no, does("gone", "卸载", Kindly::Off, Act::Nothing)],
            },
            Some(Dialog::Many) => vec![no, does("gone", "卸载", Kindly::Gone, Act::AllGone)],
            _ => vec![],
        }
    }
    fn about(&self, ask: bool) -> About {
        if ask { return (None, if self.dialog == Some(Dialog::Leave) { self.leaving.as_ref().map(|l| l.id) } else { self.question() }, None); }
        let t = self.shown_task();
        (self.now().map(|i| (self.name_of(i), self.source(i).to_owned())), t.map(|t| t.id), t.map(|t| &t.at).filter(|a| matches!(a, At::Ask(_) | At::Decide(_) | At::Failed(_))).cloned())
    }

    /// Whether the keys are on that button, and it's to be seen.
    pub fn is_picked(&self, key: &str) -> bool {
        let p = if self.dialog.is_some() { &self.picks.ask } else { &self.picks.side };
        self.menu.is_none() && p.as_ref().is_some_and(|p| p.all[p.at].key == key)
    }
    /// The keys go back to the programs.
    pub fn unpick(&mut self) { self.picks.side = None; }
    pub fn has_pick(&self) -> bool { self.picks.side.is_some() }
    /// Lets go of a button once it isn't what it was any more.
    pub fn check_picks(&mut self) {
        if let Some(p) = &self.picks.side && (p.about != self.about(false) || p.all != self.side_buttons()) { (self.picks.side, self.picks.lost) = (None, Some(Instant::now())); }
        // There more may be known by now, but it's the same question.
        if let Some(p) = &self.picks.ask && (p.about != self.about(true) || !self.ask_buttons().iter().any(|d| d.act == p.all[p.at].act)) { self.picks.ask = None; }
    }
    fn pick_at(&mut self, ask: bool, at: usize, all: Vec<Does>) {
        let p = Some(Pick { at, about: self.about(ask), all });
        // They're below everything else, and that may be more than fits.
        if ask { self.picks.ask = p; } else { self.picks.side = p; let end = self.ui.side.most(); self.ui.side.to(end); }
    }
    /// Goes to the next one that can be used, or the one before. From the last to the first only if it's to go `round`. False if there's none that way.
    fn pick_next(&mut self, ask: bool, back: bool, round: bool) -> bool {
        let all = if ask { self.ask_buttons() } else { self.side_buttons() };
        let on: Vec<usize> = (0..all.len()).filter(|i| all[*i].how != Kindly::Off).collect();
        let Some(last) = on.len().checked_sub(1) else { return false };
        // Enter means the last one of a question before the keys are on any.
        let was = if ask { self.picks.ask.as_ref() } else { self.picks.side.as_ref() }.and_then(|p| on.iter().position(|i| all[*i].act == p.all[p.at].act)).or(ask.then_some(last));
        let to = match was { None => 0, Some(0) if back => if round { last } else if ask { 0 } else { return false }, Some(n) if back => n - 1, Some(n) if n == last => if round { 0 } else { last }, Some(n) => n + 1 };
        self.pick_at(ask, on[to], all);
        true
    }
    /// Enter comes right after what it could have been meant for has gone.
    pub fn is_lost(&self) -> bool { self.picks.lost.is_some_and(|t| t.elapsed() < LOST) }
    /// Enter in a dialog that asks. It's the one that does it unless the keys are on the other.
    pub fn answer(&mut self) {
        if self.picks.ask.as_ref().is_some_and(|p| p.all[p.at].act == Act::Close) { self.close(); } else { self.yes(); }
        if self.dialog.is_none() { self.picks.lost = Some(Instant::now()); }
    }
    /// A key while nothing is asked, as far as it's about the buttons in the details. `end`: the search has no use for one that goes right. What's to be done then, and whether that was all.
    pub fn side_key(&mut self, k: &Key, m: Mods, held: bool, end: bool) -> (Option<Act>, bool) {
        let (list, plain) = (self.prefs.view == View::List, !m.alt && !m.logo);
        let vim = plain && !m.shift;
        if *k == Key::Enter && self.is_lost() { return (None, true); }
        let Some(p) = &self.picks.side else {
            let there = match k { Key::Tab => !list && !m.shift, Key::Right => list && vim && !m.ctrl && end, Key::Command('l') => list && vim, _ => false };
            if there { self.pick_next(false, false, false); }
            return (None, there);
        };
        match k {
            Key::Enter => return ((!held).then(|| p.all[p.at].act.clone()), true),
            Key::Tab if !list => { self.pick_next(false, m.shift, true); }
            Key::Right if plain => { self.pick_next(false, false, false); }
            Key::Command('l') if vim => { self.pick_next(false, false, false); }
            Key::Left if plain => if !self.pick_next(false, true, false) && list { self.unpick(); },
            Key::Command('h') if vim => if !self.pick_next(false, true, false) && list { self.unpick(); },
            Key::Delete | Key::Menu => return (None, false),
            // Everything else is for the programs or the search.
            _ => { self.unpick(); return (None, false); }
        }
        (None, true)
    }
    /// A key while a dialog asks. False if it's not about its buttons.
    pub fn ask_key(&mut self, k: &Key, shift: bool) -> bool {
        match k {
            Key::Tab => { self.pick_next(true, shift, true); }
            Key::Left | Key::Command('h') => { self.pick_next(true, true, false); }
            Key::Right | Key::Command('l') => { self.pick_next(true, false, false); }
            _ => return false,
        }
        true
    }
}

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
    fn at(s: &Manager) -> &'static str { s.picks.side.as_ref().or(s.picks.ask.as_ref()).map_or("", |p| p.all[p.at].label) }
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
        s.pick_next(false, false, false);
        assert_eq!(at(&s), "安装");
        // It begins by itself, as if from another place.
        s.start(Job::Install(vec![i]));
        s.check_picks();
        assert!(at(&s).is_empty() && s.side_key(&Key::Enter, NONE, false, true) == (None, true));
        s.picks.lost = None;
        assert_eq!(s.side_key(&Key::Enter, NONE, false, true), (None, false));
        let id = s.tasks[0].id;
        s.tasks[0].at = At::Wait;
        s.pick_next(false, false, false);
        // Nothing about it changes while it can be stopped, however far it is.
        s.job_news(id, News::Now(Doing::Load(1, None, 1), 0.5, true));
        s.check_picks();
        assert_eq!(at(&s), "取消");
        s.job_news(id, News::Now(Doing::Install, 0.6, false));
        s.check_picks();
        assert!(at(&s).is_empty());
        // Grey, so there's nothing to go to.
        assert!(!s.pick_next(false, false, false) && at(&s).is_empty());
        s.tasks[0].at = At::Failed(Why::Say("x".into()));
        s.pick_next(false, false, false);
        assert_eq!(at(&s), "重试");
        // The same button, about something else.
        s.tasks[0].at = At::Failed(Why::Say("y".into()));
        s.check_picks();
        assert!(at(&s).is_empty());
        s.pick_next(false, false, false);
        s.go(Tab::Has);
        s.check_picks();
        assert!(at(&s).is_empty());
    }
    #[test]
    fn the_question_can_be_answered_by_keys() {
        let mut s = on(View::Cards, "alpha");
        s.pick_next(false, false, false);
        s.remove();
        // Only no can be said before it's known what goes.
        for _ in 0..2 { assert!(s.ask_key(&Key::Tab, false)); assert!(s.is_picked("close") && !s.is_picked("remove")); }
        super::super::tasks::tests::takes(&mut s, 1);
        s.check_picks();
        assert!(s.is_picked("close"));
        for (k, want) in [(Key::Tab, "gone"), (Key::Tab, "close"), (Key::Right, "gone"), (Key::Right, "gone"), (Key::Left, "close"), (Key::Left, "close"), (Key::Command('l'), "gone"), (Key::Command('h'), "close")] { assert!(s.ask_key(&k, false)); assert!(s.is_picked(want), "{k:?}"); }
        s.answer();
        // No. The keys are where they were, and a second Enter doesn't ask again.
        assert!(s.dialog.is_none() && s.tasks.is_empty() && s.is_picked("remove") && s.side_key(&Key::Enter, NONE, false, true) == (None, true));
        s.remove();
        super::super::tasks::tests::takes(&mut s, 1);
        s.check_picks();
        assert!(!s.is_picked("close") && !s.is_picked("gone"));
        s.ask_key(&Key::Right, false);
        // Nobody has read it yet.
        s.answer();
        assert!(s.is_picked("gone") && s.dialog.is_some());
    }
}
