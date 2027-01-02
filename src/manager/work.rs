//! What goes on beside the window: reading the list of all software, making a new one when something it's from has changed, and fetching the AUR's.
//!
//! One thread decides what's next, and sleeps the rest of the time. What takes long is done beside it.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use qingqi::watch::Watcher;

use super::fetch;
use super::fresh::{self, Fresh};
use super::gather::{Aur, From};
use super::helper;
use super::own::{self, Own};
use super::shelf::Shelf;
use super::stock::{Stock, nothing};
use crate::web::Miss;

pub enum Ask {
    /** Reads what there is from last time. */ Open,
    /** Makes the list anew if something it's from has changed, and fetches the AUR's first if that's older than this. */ Renew(Duration),
    /** Something may have been installed or removed. */ Look, /** Something of ours has, so there's always an answer. */ Over,
    /** What's most in the AUR is there already, and the rest is on its way. */ Came,
    /** The AUR's lists are there, or can't be had. True if they're new. Only the thread that fetches them says so. */ Fetched(bool),
    /** The same for the list of all software. */ Made(bool),
    /** What there's a newer version of. */ Newer(Box<Fresh>),
    /** From now on it's this AUR. */ Aur(Aur),
}
pub enum News {
    /** Everything there is now. The list may be missing, but what's installed never is. */ Stock(Box<Stock>, bool),
    /** That's all for now. True if it isn't known whether there's anything newer. */ Done(bool), /** What was done just now is in there. */ Over,
    /** Whether software from the AUR is missing in the list that's still being fetched. */ Short(bool),
}

const LIST: &str = "programs";
/// So long after pacman has let go it's looked again whether somebody else has begun.
const BUSY: Duration = Duration::from_millis(400);

/// What takes long, done by threads and helpers of their own: fetching the AUR's lists, and making ours. True if there's something new. And finding out what's newer. The tests have others.
#[derive(Clone, Copy)]
struct Hands { fetch: fn(&Path, Aur, &dyn Fn()) -> bool, make: fn(&Path, Aur) -> bool, look: fn(&Path, Duration, bool) -> Fresh }
const HANDS: Hands = Hands { fetch: fetch::lists, make: gather, look: fresh::look };

struct Worker<F: Fn(News)> { cache: PathBuf, aur: Aur, /** The window was told that some of it is missing. */ short: bool, /** Whether projects are asked for their last state. */ projects: bool, tell: F, hands: Hands, /** Of the list the window has. */ stamp: Option<u64>, /** Of what's installed as the window knows it. */ own: Vec<(i64, i64)>, /** For what's done meanwhile. */ me: mpsc::Sender<Ask>, /** Whose lists are coming just now, and what else was asked for since. */ comes: Option<Aur>, then: Option<Duration>, /** The list is being made, and has to be made again after that. */ makes: bool, again: bool, /** The same for what's newer, with how old it may be. */ looks: bool, after: Option<Duration>, fresh: Fresh }

/// Starts it. What comes of it is told on that thread.
pub fn start(cache: PathBuf, aur: Aur, projects: bool, tell: impl Fn(News) + Send + 'static) -> mpsc::Sender<Ask> { with(cache, aur, projects, HANDS, tell) }
fn with(cache: PathBuf, aur: Aur, projects: bool, hands: Hands, tell: impl Fn(News) + Send + 'static) -> mpsc::Sender<Ask> {
    let (to, from) = mpsc::channel();
    let me = to.clone();
    std::thread::spawn(move || {
        let mut w = Worker { fresh: Fresh::kept(&cache), cache, aur, short: false, projects, tell, hands, stamp: None, own: vec![], me, comes: None, then: None, makes: false, again: false, looks: false, after: None };
        while let Ok(a) = from.recv() { w.go(a); }
    });
    to
}

impl<F: Fn(News)> Worker<F> {
    /// None of it takes long: whoever installs something mustn't wait for the network, nor for a list that has no end.
    fn go(&mut self, a: Ask) {
        match a {
            Ask::Open => { self.lacks(); self.show(); }
            Ask::Aur(a) => self.aur = a,
            Ask::Over => { self.show(); (self.tell)(News::Over); }
            Ask::Look => {
                // It's told again once pacman is through with it.
                if own::is_busy() { std::thread::sleep(BUSY); if own::is_busy() { return; } }
                if own::stamp() != self.own { self.show(); }
                // There may be newer versions of something as well.
                self.gather();
                self.look(Duration::MAX);
            }
            Ask::Renew(age) => {
                if self.comes.is_none() && !self.makes && !self.looks { sweep(&self.cache); }
                self.lacks();
                self.gather();
                let old = fetch::lists_are_old(&self.cache, self.aur, age);
                // On a slow network they'd get into each other's way, and at the very first start the list matters more.
                let first = old && fetch::is_first(&self.cache, self.aur);
                if first { self.after = Some(self.after.map_or(age, |a| a.min(age))); } else { self.look(age); }
                // One at a time, and asking again doesn't make it quicker.
                if let Some(a) = self.comes { if a != self.aur { self.then = Some(age); } return; }
                if old {
                    // Without a network it stays as it is, and it's tried again with the next start.
                    let (cache, aur, me, fetch) = (self.cache.clone(), self.aur, self.me.clone(), self.hands.fetch);
                    self.comes = Some(aur);
                    std::thread::spawn(move || { let new = fetch(&cache, aur, &|| if first { me.send(Ask::Came).ok(); }); me.send(Ask::Fetched(new)).ok(); });
                }
                self.done();
            }
            Ask::Came => { self.gather(); self.look_now(); }
            Ask::Fetched(new) => {
                self.comes = None;
                self.look_now();
                if new { self.gather(); }
                if let Some(age) = self.then.take() { return self.go(Ask::Renew(age)); }
                self.done();
            }
            Ask::Newer(f) => {
                self.looks = false;
                let new = !f.is(&self.fresh);
                self.fresh = *f;
                if new { self.show(); }
                self.look_now();
                self.done();
            }
            Ask::Made(new) => {
                self.makes = false;
                if new { self.show(); }
                if std::mem::take(&mut self.again) { self.gather(); }
                self.done();
            }
        }
    }
    fn short(&mut self, on: bool) { if std::mem::replace(&mut self.short, on) != on { (self.tell)(News::Short(on)); } }
    fn lacks(&mut self) { if fetch::is_short(&self.cache, self.aur) { self.short(true); } }
    /// Says what's over, however it ended: there may have been nothing to make anew.
    fn done(&mut self) {
        if self.comes.is_some() || self.makes { return; }
        self.short(false);
        if !self.looks { (self.tell)(News::Done(self.fresh.missed)); }
    }
    fn show(&mut self) {
        self.own = own::stamp();
        let read = std::thread::spawn(own::all);
        let shelf = Shelf::open(&self.cache.join(LIST));
        let own: Vec<Own> = read.join().unwrap_or_default();
        self.stamp = shelf.as_ref().map(|s| s.stamp);
        let there = shelf.is_some();
        self.fresh = std::mem::take(&mut self.fresh).still();
        let ups = self.fresh.ups(&own);
        (self.tell)(News::Stock(Box::new(Stock::new(shelf.unwrap_or_else(nothing), own, ups)), there));
    }
    /// Finds out what's newer if that isn't known for what's installed now, or was asked for longer ago than that.
    fn look(&mut self, age: Duration) {
        if self.looks { self.after = Some(self.after.map_or(age, |a| a.min(age))); return; }
        if !fresh::is_due(&self.cache, age, &self.fresh) { return; }
        self.looks = true;
        let (cache, projects, me, look) = (self.cache.clone(), self.projects, self.me.clone(), self.hands.look);
        std::thread::spawn(move || { me.send(Ask::Newer(Box::new(look(&cache, age, projects)))).ok(); });
    }
    /// And what had to wait for something else.
    fn look_now(&mut self) { if let Some(age) = self.after.take() { self.look(age); } }
    /// Has a list made if the one there isn't of what's there now.
    fn gather(&mut self) {
        if self.makes { self.again = true; return; }
        let from = From { cache: self.cache.clone(), ..From::here(self.aur) };
        if self.stamp == Some(from.stamp()) { return; }
        self.makes = true;
        let (cache, aur, me, make) = (self.cache.clone(), self.aur, self.me.clone(), self.hands.make);
        std::thread::spawn(move || { let new = make(&cache, aur); me.send(Ask::Made(new)).ok(); });
    }
}

/// Takes away what was only half done when its window was closed. The name says whose it was.
fn sweep(cache: &Path) {
    qingqi::process::TempDir::sweep(cache);
    simaur::sweep(&super::recipe::room(cache));
    halves(cache);
    // Tests have no business with anybody's settings.
    if !cfg!(test) { halves(&qingqi::config_dir().join("simi")); }
}
fn halves(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let whose = name.to_str().and_then(|n| n.strip_suffix(".part")?.rsplit_once('.')?.1.parse::<u32>().ok());
        if whose.is_some_and(|p| !Path::new("/proc").join(p.to_string()).exists()) { std::fs::remove_file(e.path()).ok(); }
    }
}

/// The helper writes it, so that nothing it reads can do any harm, and what it takes is gone afterwards.
fn gather(cache: &Path, aur: Aur) -> bool {
    if std::fs::create_dir_all(cache).is_err() { return false; }
    let part = cache.join(format!("{LIST}.{}.part", std::process::id()));
    let done = std::fs::File::create(&part).and_then(|f| helper::us("--gather").arg(aur.key()).stdout(f).spawn()).is_ok_and(|mut c| helper::ends(&mut c, helper::LONGEST))
        && Shelf::open(&part).is_some() && std::fs::rename(&part, cache.join(LIST)).is_ok();
    if !done { std::fs::remove_file(&part).ok(); }
    done
}

/// Tells when something was installed or removed, by whomever. It only sleeps meanwhile.
pub fn watch(changed: impl Fn() + Send + 'static) -> Watcher {
    let it = std::sync::Arc::new(std::sync::OnceLock::<Watcher>::new());
    let own = it.clone();
    // AppImages may be somewhere else by now. What's watched already stays as it is.
    let w = Watcher::new(move |_| { if let Some(w) = own.get() { for d in crate::home::folders() { w.add(&d); } } changed(); });
    it.set(w.clone()).ok();
    w.add(Path::new(own::PACMAN));
    // Some may be on a disk that takes its time.
    let all = w.clone();
    std::thread::spawn(move || for d in super::gather::flatpaks().into_iter().chain(crate::home::folders()) { all.add(&d); });
    w
}

/// Asks on a thread of its own what's popular, as that's only done for its page.
pub fn popular(cache: PathBuf, tell: impl FnOnce(Result<Vec<super::stock::Liked>, Miss>) + Send + 'static) { std::thread::spawn(move || tell(fetch::popular_now(&cache))); }

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use super::super::shelf;
    use super::*;

    #[test]
    fn half_a_list_of_nobody_goes() {
        let d = tempfile::tempdir().unwrap();
        let own = format!("programs.{}.part", std::process::id());
        // No process has a number as high.
        for n in [&*own, "programs.4194305.part", "vaur.json.gz.4194305.part", "programs", "x.part", ".part"] { std::fs::write(d.path().join(n), "x").unwrap(); }
        // The first one sweeps by itself, so it has to be there before the other.
        let used = simaur::Room::new(&super::super::recipe::room(d.path())).unwrap();
        let killed = super::super::recipe::room(d.path()).join("room-4194305-0");
        std::fs::create_dir_all(killed.join("work")).unwrap();
        sweep(d.path());
        assert!(!killed.exists() && used.path().is_dir());
        drop(used);
        std::fs::remove_dir(super::super::recipe::room(d.path())).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".part", "programs", &*own, "x.part"]);
    }
    /// As many times as somebody asks, it's fetched once, and what's installed is known at once meanwhile.
    #[test]
    fn nobody_waits_for_what_takes_long() {
        use std::sync::RwLock;
        use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
        static FETCHED: AtomicU32 = AtomicU32::new(0);
        static MADE: AtomicU32 = AtomicU32::new(0);
        static LOOKED: AtomicU32 = AtomicU32::new(0);
        // Nothing of it ends before that's said, however slow the computer is.
        static ENDS: RwLock<()> = RwLock::new(());
        fn takes_long(n: &AtomicU32) { n.fetch_add(1, SeqCst); drop(ENDS.read().unwrap()); }
        const LONGEST: Duration = Duration::from_secs(120);
        let hands = Hands { fetch: |_, _, _| { takes_long(&FETCHED); true }, make: |_, _| { takes_long(&MADE); true }, look: |_, _, _| { takes_long(&LOOKED); Fresh::default() } };
        let long = ENDS.write().unwrap();
        let d = tempfile::tempdir().unwrap();
        let (to, from) = mpsc::channel();
        let w = with(d.path().into(), Aur::Vaur, true, hands, move |n| { to.send(n).ok(); });
        for _ in 0..4 { w.send(Ask::Renew(Duration::ZERO)).unwrap(); }
        for a in [Ask::Look, Ask::Over] { w.send(a).unwrap(); }
        assert!(matches!([from.recv_timeout(LONGEST).unwrap(), from.recv_timeout(LONGEST).unwrap()], [News::Short(true), News::Stock(..)]));
        while !matches!(from.recv_timeout(LONGEST).unwrap(), News::Over) {}
        drop(long);
        let mut whole = false;
        loop { match from.recv_timeout(LONGEST).unwrap() { News::Short(on) => { assert!(!on && !whole); whole = true; } News::Done(false) => break, _ => {} } }
        assert!(whole);
        // Made once at first, and again as something was asked for meanwhile or had come.
        assert!(FETCHED.load(SeqCst) == 1 && (2..=3).contains(&MADE.load(SeqCst)) && LOOKED.load(SeqCst) == 2, "{FETCHED:?} {MADE:?} {LOOKED:?}");
        assert!(from.recv_timeout(Duration::from_millis(100)).is_err());
    }
    /// The first part is shown while the rest is on its way, and until then nothing else uses the network.
    #[test]
    fn the_first_part_doesnt_wait_for_the_rest() {
        use std::sync::{Mutex, mpsc::Receiver};
        static WAITS: Mutex<Option<Receiver<()>>> = Mutex::new(None);
        static DONE: Mutex<Vec<&str>> = Mutex::new(vec![]);
        fn did(s: &'static str) { DONE.lock().unwrap().push(s); }
        fn fetch(c: &Path, _: Aur, early: &dyn Fn()) -> bool {
            let w = WAITS.lock().unwrap().take().unwrap();
            w.recv().unwrap();
            did("part");
            std::fs::write(c.join("vaur.json.gz"), "x").unwrap();
            early();
            w.recv().unwrap();
            did("all");
            true
        }
        let (go, w) = mpsc::channel();
        *WAITS.lock().unwrap() = Some(w);
        let hands = Hands { fetch, make: |_, _| { did("made"); true }, look: |_, _, _| { did("looked"); Fresh::default() } };
        let d = tempfile::tempdir().unwrap();
        let (to, from) = mpsc::channel();
        let w = with(d.path().into(), Aur::Vaur, true, hands, move |n| { to.send(n).ok(); });
        w.send(Ask::Renew(Duration::ZERO)).unwrap();
        let next = || from.recv_timeout(Duration::from_secs(60)).unwrap();
        let shown = || assert!(matches!(next(), News::Stock(..)));
        assert!(matches!(next(), News::Short(true)));
        shown();
        assert_eq!(*DONE.lock().unwrap(), ["made"]);
        go.send(()).unwrap();
        shown();
        let mut v = DONE.lock().unwrap().clone();
        v.retain(|s| *s != "looked");
        assert_eq!(v, ["made", "part", "made"]);
        // It isn't over yet.
        assert!(from.recv_timeout(Duration::from_millis(100)).is_err());
        go.send(()).unwrap();
        // Only once it's in the list there's no more to come.
        let mut said = vec![];
        loop { match next() { News::Stock(..) => said.push("list"), News::Short(false) => said.push("whole"), News::Done(_) => break, _ => said.push("?") } }
        assert_eq!(said, ["list", "whole"]);
        assert_eq!(DONE.lock().unwrap().iter().filter(|s| **s == "looked").count(), 1);
    }
    /// What was made of the first part may be all there is, whether that's known before the rest has failed or only afterwards.
    #[test]
    fn a_first_part_that_stays_alone_is_enough() {
        fn fetch(c: &Path, _: Aur, early: &dyn Fn()) -> bool {
            // Only once there's a list without it.
            while !c.join(LIST).is_file() { std::thread::sleep(Duration::from_millis(1)); }
            std::fs::write(c.join("vaur.json.gz"), "x").unwrap();
            early();
            true
        }
        fn make(c: &Path, aur: Aur) -> bool { std::fs::write(c.join(LIST), shelf::write(From { cache: c.into(), ..From::here(aur) }.stamp(), &[], &[], &Default::default())).is_ok() }
        let (made, came, fetched) = (|a: &Ask| matches!(a, Ask::Made(_)), |a: &Ask| matches!(a, Ask::Came), |a: &Ask| matches!(a, Ask::Fetched(_)));
        for order in [[made, came, made, fetched], [made, came, fetched, made]] as [[fn(&Ask) -> bool; 4]; 2] {
            let (d, said) = (tempfile::tempdir().unwrap(), RefCell::new(vec![]));
            let (me, from) = mpsc::channel();
            let tell = |n| if let News::Short(on) = n { said.borrow_mut().push(on); };
            let mut w = Worker { fresh: Fresh::default(), cache: d.path().into(), aur: Aur::Vaur, short: false, projects: false, tell, hands: Hands { fetch, make, look: |_, _, _| Fresh::default() }, stamp: None, own: vec![], me, comes: None, then: None, makes: false, again: false, looks: false, after: None };
            w.go(Ask::Renew(Duration::ZERO));
            let mut there: Vec<Ask> = vec![];
            for is in order {
                assert_eq!(*said.borrow(), [true]);
                let i = loop { if let Some(i) = there.iter().position(is) { break i; } there.push(from.recv_timeout(Duration::from_secs(60)).unwrap()); };
                w.go(there.remove(i));
            }
            assert_eq!(*said.borrow(), [true, false]);
        }
    }
    /// If nothing comes, nobody goes on waiting for it, though the updates are still being looked for. With the lists there nobody waits at all.
    #[test]
    fn it_isnt_waited_for_in_vain() {
        let d = tempfile::tempdir().unwrap();
        let hands = Hands { fetch: |_, _, _| false, make: |_, _| false, look: |_, _, _| Fresh::default() };
        let said = |d: &Path| {
            let (to, from) = mpsc::channel();
            let w = with(d.into(), Aur::Vaur, true, hands, move |n| { to.send(n).ok(); });
            for a in [Ask::Open, Ask::Renew(Duration::ZERO)] { w.send(a).unwrap(); }
            let mut v = vec![];
            loop { match from.recv_timeout(Duration::from_secs(60)).unwrap() { News::Short(on) => v.push(on), News::Done(_) => return v, _ => {} } }
        };
        assert_eq!(said(d.path()), [true, false]);
        for l in Aur::Vaur.lists() { std::fs::write(d.path().join(l), "x").unwrap(); }
        assert!(said(d.path()).is_empty());
    }
    /// Damaged or cut short, it's as if there was none, and what's installed is there all the same.
    #[test]
    fn without_a_list_there_is_still_what_is_installed() {
        let d = tempfile::tempdir().unwrap();
        for bad in [None, Some(&b""[..]), Some(b"nonsense"), Some(&[0x30; 4096])] {
            if let Some(b) = bad { std::fs::write(d.path().join(LIST), b).unwrap(); }
            let (to, from) = mpsc::channel();
            let w = start(d.path().into(), Aur::Vaur, true, move |n| { to.send(n).ok(); });
            w.send(Ask::Open).unwrap();
            assert!(matches!(from.recv_timeout(Duration::from_secs(20)).unwrap(), News::Short(true)));
            let News::Stock(s, there) = from.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!() };
            assert!(!there && s.len() == s.own.len());
        }
    }
}
