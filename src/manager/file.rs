//! A package file that somebody chose or dropped on the window: what it is, and what can be done with it.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use crate::app::{self, Msg, Sign};
use crate::find::{self, Answer, Offer};
use crate::formats::{self, Facts, Kind};
use crate::pacman::{self, Local, Trouble};
use crate::read::Said;
use crate::{home, image, stage};

/// What there is to say about it.
pub enum Page {
    /** Nothing yet. */ Reading, /** One of pacman's. */ Package, Image, /** A .flatpakref, and once that's known what it takes. */ Flat(Option<Box<Offer>>),
    /** For another system, so something that fits is being looked for. */ Search, Match(Box<Offer>), Nothing, /** Why it can't be used. */ Bad(String),
}

pub struct File {
    pub path: PathBuf, /** The file's name. */ pub name: String, /** What people call it. */ pub title: String, pub page: Page, /** Who signed it. */ pub sign: Option<Sign>,
    /** What's installed already, and only has to be shown. */ pub there: Option<String>, /** Its package's name. */ pub id: String,
    kind: Option<Kind>, file: Option<std::fs::File>, facts: Option<Facts>, locals: Option<Vec<Local>>, from: mpsc::Receiver<Msg>, to: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>,
}

impl File {
    pub fn new(path: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let ((to, from), name) = (mpsc::channel(), formats::clean(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()));
        let w = wake.clone();
        let file = app::begin(&path, &to, move || w()).map(|f| f.0);
        let mut f = File { title: name.clone(), name, path, page: Page::Reading, sign: None, there: None, id: String::new(), kind: None, file, facts: None, locals: None, from, to, wake };
        f.hear();
        f
    }
    fn spawn(&self, f: impl FnOnce() -> Msg + Send + 'static) { let (t, w) = (self.to.clone(), self.wake.clone()); std::thread::spawn(move || { t.send(f()).ok(); w(); }); }
    /// Takes in what has been found out by now.
    pub fn hear(&mut self) { while let Ok(m) = self.from.try_recv() { self.take(m); } }
    /// Whether there's something to install.
    pub fn ready(&self) -> bool { matches!(self.page, Page::Package | Page::Image | Page::Flat(Some(_)) | Page::Match(_)) }

    fn bad(&mut self, s: &str) { self.page = Page::Bad(s.into()); }
    fn take(&mut self, m: Msg) {
        let ends = |e: &str| self.name.to_ascii_lowercase().ends_with(e);
        let (image, other) = (image::bare(&self.name) != self.name, ends(".deb") || ends(".rpm") || self.name.contains(".pkg.tar"));
        match m {
            Msg::Bad(s) => self.bad(s),
            Msg::Locals(l) => { self.locals = Some(l); self.go_on(); }
            Msg::Said(Said::Facts(f)) => {
                if self.locals.is_none() && stage::is_for(&self.name, self.file.as_ref()) { self.spawn(|| Msg::Locals(pacman::locals())); }
                if self.title == self.name { self.title.clone_from(&f.name); }
                (self.id, self.kind) = (f.name.clone(), Some(f.kind));
                self.facts = Some(*f);
                self.go_on();
            }
            Msg::Said(Said::Name(n)) => self.title = n,
            Msg::Said(Said::Image(i)) => {
                if i.foreign { return self.bad("不适用于这台电脑"); }
                self.title = formats::entry(&i.entry, &formats::lang()).map_or_else(|| home::name(&i, &self.path), |e| e.name);
                self.page = Page::Image;
            }
            Msg::Said(Said::Broken) if image => self.bad("文件已损坏"),
            // One that only its icon can't be read from is still good enough to search for.
            Msg::Said(Said::Broken) if self.kind.is_some_and(|k| k != Kind::Arch) => {}
            Msg::Said(Said::Broken) if self.kind.is_some() => self.bad("安装包已损坏"),
            Msg::Said(Said::Broken | Said::Other) => self.bad(if other { "安装包已损坏" } else if image { "文件已损坏" } else { "不是安装包" }),
            Msg::Sum(None) => self.bad("无法读取文件"),
            Msg::Sign(Sign::Wrong) => self.bad("安装包与签名不符，可能已损坏"),
            Msg::Sign(s) => self.sign = Some(s),
            Msg::Case(_, Some(a)) | Msg::Found(a) => self.found(a),
            Msg::Case(c, None) => { let l = self.locals.clone().unwrap_or_default(); self.spawn(move || Msg::Found(c.find(&l))); }
            _ => {}
        }
    }
    /// Once it's known what it is and what's installed.
    fn go_on(&mut self) {
        if !matches!(self.page, Page::Reading) { return; }
        if self.kind == Some(Kind::Flat) { self.page = Page::Flat(None); }
        let (Some(f), Some(l)) = (&self.facts, &self.locals) else { return };
        match self.kind {
            Some(Kind::Flat) | None => {}
            Some(Kind::Arch) if !pacman::runs_here(&f.arch) => self.bad("不适用于这台电脑"),
            Some(Kind::Arch) => {
                let Some(Ok(file)) = self.file.as_ref().map(std::fs::File::try_clone) else { return };
                let (path, name, version) = (self.path.clone(), f.name.clone(), f.version.clone());
                self.page = Page::Package;
                self.spawn(move || match crate::install::sum(&file) { Some(s) => Msg::Sign(app::sign(&file, &path, &s, &name, &version)), None => Msg::Sum(None) });
            }
            _ => { let (f, l) = (f.clone(), l.clone()); self.page = Page::Search; self.spawn(move || { let (c, a) = find::begin(&f, &l); Msg::Case(c, a) }); }
        }
    }
    fn found(&mut self, a: Answer) {
        let cant = |t: &Trouble| Page::Bad(crate::view::words(t));
        self.page = match a {
            Answer::Offer(o) if matches!(self.page, Page::Flat(_)) => Page::Flat(Some(o)),
            Answer::Offer(o) => Page::Match(o),
            Answer::Have { name, .. } => { self.there = Some(name); return; }
            Answer::None => Page::Nothing,
            Answer::Offline => cant(&Trouble::Offline),
            Answer::Server => cant(&Trouble::Server),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// What's said about it once nothing more is being found out.
    fn of(name: &str, what: &[u8]) -> String {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(name);
        std::fs::write(&p, what).unwrap();
        let mut f = File::new(p, Arc::new(|| {}));
        let t = Instant::now();
        while matches!(f.page, Page::Reading) && t.elapsed() < Duration::from_secs(20) { std::thread::sleep(Duration::from_millis(5)); f.hear(); }
        match f.page { Page::Bad(s) => s, Page::Package => format!("{} {}", f.title, f.id), _ => "?".into() }
    }
    #[test]
    fn what_isnt_one() {
        assert_eq!([("a.txt", &b"hello"[..]), ("empty", b""), ("a.deb", b"!<arch>\nrubbish"), ("a.rpm", b""), ("a.AppImage", b"no"), ("a.pkg.tar.zst", b"no")].map(|(n, b)| of(n, b)), ["不是安装包", "不是安装包", "安装包已损坏", "安装包已损坏", "文件已损坏", "安装包已损坏"]);
        let gone = File::new("/not/there.deb".into(), Arc::new(|| {}));
        assert!(matches!(gone.page, Page::Bad(s) if s == "文件不存在") && gone.name == "there.deb");
        assert!(matches!(File::new("/usr".into(), Arc::new(|| {})).page, Page::Bad(s) if s == "不是安装包"));
    }
}
