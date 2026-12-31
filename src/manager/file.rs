//! A package file that somebody chose or dropped on the window: what it is, and what can be done with it.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use qingqi::lang::tr;
use qingqi::apps::Focus;

use crate::app::{self, Msg, Sign};
use crate::find::{self, Answer, Offer};
use crate::formats::{self, Facts, Kind};
use crate::install::{Shown, Stamp};
use crate::pacman::{self, Local, Trouble};
use crate::read::Said;
use crate::image::Image;
use crate::thumb::Room;
use crate::{home, image, stage, starts};

/// What there is to say about it.
pub enum Page {
    /** Nothing yet. */ Reading, /** One of pacman's. */ Package, Image, /** A .flatpakref, and once that's known what it takes. */ Flat(Option<Box<Offer>>),
    /** For another system, so something that fits is being looked for. */ Search, Match(Box<Offer>), Nothing, /** Why it can't be used. */ Bad(String),
}

/// An AppImage that's to be installed. Its icon's folder goes with it.
pub struct Program { pub file: std::fs::File, pub path: PathBuf, pub stamp: Stamp, pub image: Image, pub icon: Option<PathBuf>, #[allow(dead_code)] room: Option<Room> }
impl std::fmt::Debug for Program { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{}", self.path.display()) } }

pub struct File {
    pub path: PathBuf, /** The file's name. */ pub name: String, /** What people call it. */ pub title: String, pub page: Page, /** Who signed it. */ pub sign: Option<Sign>,
    /** What's installed already, and only has to be shown. */ pub there: Option<String>, /** Its package's name. */ pub id: String,
    /** An AppImage, and its icon in a folder of its own. */ image: Option<Image>, icon: Option<PathBuf>, room: Option<Room>, kind: Option<Kind>, file: Option<(std::fs::File, Stamp)>, sum: Option<String>, facts: Option<Facts>, locals: Option<Vec<Local>>, /** It's being started, and then it has been. */ going: bool, pub gone: bool, from: mpsc::Receiver<Msg>, to: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>,
}

impl File {
    pub fn new(path: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let ((to, from), name) = (mpsc::channel(), formats::clean(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()));
        let w = wake.clone();
        let file = app::begin(&path, &to, move || w());
        let mut f = File { title: name.clone(), name, path, page: Page::Reading, sign: None, there: None, id: String::new(), image: None, icon: None, room: None, kind: None, file, sum: None, facts: None, locals: None, going: false, gone: false, from, to, wake };
        f.hear();
        f
    }
    fn spawn(&self, f: impl FnOnce() -> Msg + Send + 'static) { let (t, w) = (self.to.clone(), self.wake.clone()); std::thread::spawn(move || { t.send(f()).ok(); w(); }); }
    /// Takes in what has been found out by now.
    pub fn hear(&mut self) { while let Ok(m) = self.from.try_recv() { self.take(m); } }
    /// Whether there's something to install.
    pub fn ready(&self) -> bool { matches!(self.page, Page::Package if self.sum.is_some()) || matches!(self.page, Page::Image | Page::Flat(Some(_)) | Page::Match(_)) }
    /// What it's called at Flathub, if it's from there.
    pub fn flat(&self) -> Option<String> { match &self.page { Page::Flat(Some(o)) => Some(o.name.clone()), Page::Match(o) if o.flat.is_some() => Some(o.name.clone()), _ => None } }
    /// What fits instead, if a repository has it.
    pub fn targets(&self) -> Option<Vec<String>> { match &self.page { Page::Match(o) if o.flat.is_none() && o.recipes.is_empty() && !o.targets.is_empty() => Some(o.targets.clone()), _ => None } }
    pub fn is_open(&self) -> bool { self.file.is_some() }
    pub fn is_image(&self) -> bool { matches!(self.page, Page::Image) }
    /// The AppImage with all that was found out about it, and what's missing for it to start.
    pub fn take_image(&mut self) -> Option<(Box<Program>, Option<&'static str>)> {
        let ((f, stamp), image) = (self.file.take()?, self.image.take()?);
        let needs = stage::lacks(image.fuse);
        Some((Box::new(Program { file: f, path: self.path.clone(), stamp, image, icon: self.icon.take(), room: self.room.take() }), needs))
    }
    /// Starts it where it is.
    pub fn run(&mut self, focus: &Focus) {
        let (Some((f, _)), Some(i)) = (&self.file, self.image.clone()) else { return self.bad(tr("Couldn't read the file", "无法读取文件")) };
        if let Some(n) = stage::lacks(i.fuse) { return self.bad(&crate::view::words(&Trouble::Needs(n.into()))); }
        if std::mem::replace(&mut self.going, true) { return; }
        stage::allow(f);
        let (path, title, to, wake) = (self.path.clone(), self.title.clone(), self.to.clone(), self.wake.clone());
        starts::start(focus, move |f| stage::run(&path, &i, &title, f), move |r| { to.send(Msg::Away(r.map(drop))).ok(); wake(); });
    }
    /// The package itself, as it was shown.
    pub fn shown(&self) -> Option<Shown> {
        let ((f, stamp), i) = (self.file.as_ref()?, self.facts.as_ref()?);
        matches!(self.page, Page::Package).then_some(())?;
        Some(Shown { file: f.try_clone().ok()?, stamp: *stamp, sum: self.sum.clone()?, name: i.name.clone(), version: i.version.clone() })
    }

    fn bad(&mut self, s: &str) { self.page = Page::Bad(s.into()); }
    fn take(&mut self, m: Msg) {
        let ends = |e: &str| self.name.to_ascii_lowercase().ends_with(e);
        let (image, other) = (image::bare(&self.name) != self.name, ends(".deb") || ends(".rpm") || self.name.contains(".pkg.tar"));
        match m {
            Msg::Bad(s) => self.bad(s),
            Msg::Locals(l) => { self.locals = Some(l); self.go_on(); }
            Msg::Said(Said::Facts(f)) => {
                if self.locals.is_none() && stage::is_for(&self.name, self.file.as_ref().map(|f| &f.0)) { self.spawn(|| Msg::Locals(pacman::locals())); }
                if self.title == self.name { self.title.clone_from(&f.name); }
                (self.id, self.kind) = (f.name.clone(), Some(f.kind));
                self.facts = Some(*f);
                self.go_on();
            }
            Msg::Said(Said::Name(n)) => self.title = n,
            Msg::Said(Said::Icon(b)) if self.kind.is_none() => { if self.room.is_none() { self.room = Room::make(); } self.icon = self.room.as_ref().and_then(|r| app::keep(&b, &r.0)); }
            Msg::Said(Said::Image(i)) => {
                if i.foreign { return self.bad(tr("Doesn't work on this computer", "不适用于这台电脑")); }
                self.title = formats::entry(&i.entry, &formats::lang()).map_or_else(|| home::name(&i, &self.path), |e| e.name);
                self.image = Some(*i);
                self.page = Page::Image;
            }
            Msg::Said(Said::Broken) if image => self.bad(tr("The file is damaged", "文件已损坏")),
            // One that only its icon can't be read from is still good enough to search for.
            Msg::Said(Said::Broken) if self.kind.is_some_and(|k| k != Kind::Arch) => {}
            Msg::Said(Said::Broken) if self.kind.is_some() => self.bad(tr("The package is damaged", "安装包已损坏")),
            Msg::Said(Said::Broken | Said::Other) => self.bad(if other { tr("The package is damaged", "安装包已损坏") } else if image { tr("The file is damaged", "文件已损坏") } else { tr("Not a package", "不是安装包") }),
            Msg::Away(Ok(())) => self.gone = true,
            Msg::Away(Err(e)) => self.bad(&e),
            Msg::Sum(None) => self.bad(tr("Couldn't read the file", "无法读取文件")),
            Msg::Sum(s) => self.sum = s,
            Msg::Sign(Sign::Wrong) => self.bad(tr("Wrong signature, the package may be damaged", "安装包与签名不符，可能已损坏")),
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
            Some(Kind::Arch) if !pacman::runs_here(&f.arch) => self.bad(tr("Doesn't work on this computer", "不适用于这台电脑")),
            Some(Kind::Arch) => {
                let Some(Ok(file)) = self.file.as_ref().map(|f| f.0.try_clone()) else { return };
                let (path, name, version) = (self.path.clone(), f.name.clone(), f.version.clone());
                self.page = Page::Package;
                let to = self.to.clone();
                self.spawn(move || match crate::install::sum(&file) { Some(s) => { let g = app::sign(&file, &path, &s, &name, &version); to.send(Msg::Sum(Some(s))).ok(); Msg::Sign(g) } None => Msg::Sum(None) });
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
