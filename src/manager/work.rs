//! What goes on beside the window: reading the list of all software, making a new one when something it's from has changed, and fetching the AUR's.
//!
//! One thing after another, on one thread that sleeps the rest of the time.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use bowu_core::watch::Watcher;

use super::fetch;
use super::gather::{Aur, From};
use super::own::{self, Own};
use super::shelf::Shelf;
use super::stock::{Stock, nothing};
use crate::web::Miss;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ask {
    /** Reads what there is from last time. */ Open,
    /** Makes the list anew if something it's from has changed, and fetches the AUR's first if that's older than this. */ Renew(Duration),
    /** Something may have been installed or removed. */ Look,
    /** The AUR's lists are there, or can't be had. True if they're new. Only the thread that fetches them says so. */ Fetched(bool),
    /** From now on it's this AUR. */ Aur(Aur),
}
pub enum News {
    /** Everything there is now. The list may be missing, but what's installed never is. */ Stock(Box<Stock>, bool),
    /** That's all for now. */ Done,
}

const LIST: &str = "programs";
/// So long after pacman has let go it's looked again whether somebody else has begun.
const BUSY: Duration = Duration::from_millis(400);

struct Worker<F: Fn(News)> { cache: PathBuf, aur: Aur, tell: F, /** Of the list the window has. */ stamp: Option<u64>, /** Of what's installed as the window knows it. */ own: Vec<(i64, i64)>, /** For what's fetched meanwhile. */ me: mpsc::Sender<Ask>, /** Whose lists are coming just now, and what else was asked for since. */ comes: Option<Aur>, then: Option<Duration> }

/// Starts it. What comes of it is told on that thread.
pub fn start(cache: PathBuf, aur: Aur, tell: impl Fn(News) + Send + 'static) -> mpsc::Sender<Ask> {
    let (to, from) = mpsc::channel();
    let me = to.clone();
    std::thread::spawn(move || {
        let mut w = Worker { cache, aur, tell, stamp: None, own: vec![], me, comes: None, then: None };
        while let Ok(a) = from.recv() { w.go(a); }
    });
    to
}

impl<F: Fn(News)> Worker<F> {
    fn go(&mut self, a: Ask) {
        match a {
            Ask::Open => self.show(),
            Ask::Aur(a) => { if a != self.aur { self.aur = a; } }
            Ask::Look => {
                // It's told again once pacman is through with it.
                if own::is_busy() { std::thread::sleep(BUSY); if own::is_busy() { return; } }
                if own::stamp() != self.own { self.show(); }
                // There may be newer versions of something as well.
                self.gather();
            }
            Ask::Renew(age) => {
                if self.comes.is_none() { sweep(&self.cache); }
                // What's there on this machine comes first: the AUR may take a while.
                self.gather();
                if let Some(a) = self.comes { if a != self.aur { self.then = Some(age); } return; }
                if !fetch::lists_are_old(&self.cache, self.aur, age) { return (self.tell)(News::Done); }
                // Something may be installed meanwhile, which mustn't wait for that. Without a network it stays as it is, and it's tried again with the next start.
                let (cache, aur, me) = (self.cache.clone(), self.aur, self.me.clone());
                self.comes = Some(aur);
                std::thread::spawn(move || { let new = fetch::lists(&cache, aur).is_ok_and(|n| n); me.send(Ask::Fetched(new)).ok(); });
            }
            Ask::Fetched(new) => {
                self.comes = None;
                if new { self.gather(); }
                if let Some(age) = self.then.take() { return self.go(Ask::Renew(age)); }
                (self.tell)(News::Done);
            }
        }
    }
    fn show(&mut self) {
        self.own = own::stamp();
        let read = std::thread::spawn(own::all);
        let shelf = Shelf::open(&self.cache.join(LIST));
        let own: Vec<Own> = read.join().unwrap_or_default();
        self.stamp = shelf.as_ref().map(|s| s.stamp);
        let there = shelf.is_some();
        (self.tell)(News::Stock(Box::new(Stock::new(shelf.unwrap_or_else(nothing), own)), there));
    }
    /// Has a list made if the one there isn't of what's there now.
    fn gather(&mut self) {
        let from = From { cache: self.cache.clone(), ..From::here(self.aur) };
        if self.stamp == Some(from.stamp()) { return; }
        if gather(&self.cache, self.aur) { self.show(); }
    }
}

/// Takes away what was only half done when its window was closed. The name says whose it was.
fn sweep(cache: &Path) {
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = e.file_name();
        let whose = name.to_str().and_then(|n| n.strip_suffix(".part")?.rsplit_once('.')?.1.parse::<u32>().ok());
        if whose.is_some_and(|p| !Path::new("/proc").join(p.to_string()).exists()) { std::fs::remove_file(e.path()).ok(); }
    }
}

/// The helper writes it, so that nothing it reads can do any harm, and what it takes is gone afterwards.
fn gather(cache: &Path, aur: Aur) -> bool {
    if std::fs::create_dir_all(cache).is_err() { return false; }
    let part = cache.join(format!("{LIST}.{}.part", std::process::id()));
    let done = std::fs::File::create(&part).and_then(|f| Command::new("/proc/self/exe").args(["--gather", aur.key()]).stdin(Stdio::null()).stdout(f).stderr(Stdio::null()).status()).is_ok_and(|s| s.success())
        && Shelf::open(&part).is_some() && std::fs::rename(&part, cache.join(LIST)).is_ok();
    if !done { std::fs::remove_file(&part).ok(); }
    done
}

/// Tells when something was installed or removed, by whomever. It only sleeps meanwhile.
pub fn watch(changed: impl Fn() + Send + 'static) -> Watcher {
    let w = Watcher::new(move |_| changed());
    w.add(Path::new(own::PACMAN));
    for d in super::gather::flatpaks() { w.add(&d); }
    w
}

/// Asks on a thread of its own what's popular, as that's only done for its page.
pub fn popular(cache: PathBuf, tell: impl FnOnce(Result<Vec<super::stock::Liked>, Miss>) + Send + 'static) { std::thread::spawn(move || tell(fetch::popular_now(&cache))); }

/// Opens a page or a file with whatever the user has for it.
pub fn show(what: &str) { bowu_core::apps::spawn(Command::new("gio").args(["open", what])).ok(); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_list_of_nobody_goes() {
        let d = tempfile::tempdir().unwrap();
        let own = format!("programs.{}.part", std::process::id());
        // No process has a number as high.
        for n in [&*own, "programs.4194305.part", "vaur.json.gz.4194305.part", "programs", "x.part", ".part"] { std::fs::write(d.path().join(n), "x").unwrap(); }
        sweep(d.path());
        let mut left: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".part", "programs", &*own, "x.part"]);
    }
    /// Damaged or cut short, it's as if there was none, and what's installed is there all the same.
    #[test]
    fn without_a_list_there_is_still_what_is_installed() {
        let d = tempfile::tempdir().unwrap();
        for bad in [None, Some(&b""[..]), Some(b"nonsense"), Some(&[0x30; 4096])] {
            if let Some(b) = bad { std::fs::write(d.path().join(LIST), b).unwrap(); }
            let (to, from) = mpsc::channel();
            let w = start(d.path().into(), Aur::Vaur, move |n| { to.send(n).ok(); });
            w.send(Ask::Open).unwrap();
            let News::Stock(s, there) = from.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!() };
            assert!(!there && s.len() == s.own.len());
        }
    }
}
