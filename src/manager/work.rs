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
    /** From now on it's this AUR. */ Aur(Aur),
}
pub enum News {
    /** Everything there is now. The list may be missing, but what's installed never is. */ Stock(Box<Stock>, bool),
    /** That's all for now. */ Done,
}

const LIST: &str = "programs";
/// So long after pacman has let go it's looked again whether somebody else has begun.
const BUSY: Duration = Duration::from_millis(400);

struct Worker<F: Fn(News)> { cache: PathBuf, aur: Aur, tell: F, /** Of the list the window has. */ stamp: Option<u64>, /** Of what's installed as the window knows it. */ own: Vec<(i64, i64)> }

/// Starts it. What comes of it is told on that thread.
pub fn start(cache: PathBuf, aur: Aur, tell: impl Fn(News) + Send + 'static) -> mpsc::Sender<Ask> {
    let (to, from) = mpsc::channel();
    std::thread::spawn(move || {
        let mut w = Worker { cache, aur, tell, stamp: None, own: vec![] };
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
            }
            Ask::Renew(age) => {
                // What's there on this machine comes first: the AUR may take a while.
                self.gather();
                // Without a network it stays as it is, and it's tried again with the next start.
                if fetch::lists_are_old(&self.cache, self.aur, age) && fetch::lists(&self.cache, self.aur).is_ok() { self.gather(); }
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
