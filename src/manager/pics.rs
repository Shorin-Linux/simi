//! The icons of what's in sight, and our own signs. The files are decoded by a helper, only once they're looked at, and only
//! so many are kept: how far somebody has scrolled makes no difference.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use qingqi::icons::Icons;
use qingqi::paint::Pixels;

use super::shelf::{COMMON, PROGRAM};
use super::signs::Sign;
use super::stock::Stock;
use qingqi::pictures::{Got, Pictures, Want};

/// Those that come with this program, by the package's name.
const OURS: &str = "/usr/share/simi/apps";
/// So many bytes of icons nobody looks at just now are kept.
const KEPT: usize = 4 << 20;
/// And so many places of files.
const PLACES: usize = 4096;
/// What the names of packages end in when they're another make of the same program.
const MAKES: [&str; 7] = ["-bin", "-git", "-stable", "-desktop", "-cn", "-fresh", "-still"];

type Key = (PathBuf, u32);
struct Kept { /** None if it can't be drawn. */ pixels: Option<Rc<Pixels>>, seen: Cell<u32> }

pub struct Pics {
    icons: Icons, /** Draws what comes from anybody. */ helper: Pictures, /** And what's installed, if that couldn't. */ looser: Pictures, pub scale: Cell<f32>, frame: Cell<u32>, next: Cell<u32>,
    kept: RefCell<HashMap<Key, Kept>>, /** On its way: which frame wanted it last, what calls it off, and whether the other may try as well. */ asked: RefCell<HashMap<u32, (Key, u32, Arc<AtomicBool>, bool)>>,
    signs: RefCell<HashMap<(Sign, u32, u32), Rc<Pixels>>>, /** Where the icon of each is, for so many pixels. */ places: RefCell<HashMap<(u32, u32), Option<PathBuf>>>,
}

/// What there is of an icon.
pub enum Icon { Here(Rc<Pixels>), Coming, None }

impl Pics {
    pub fn new(theme: &str, (helper, looser): (Pictures, Pictures)) -> Self { Pics { icons: Icons::new(theme), helper, looser, scale: Cell::new(1.0), frame: Cell::new(0), next: Cell::new(0), kept: RefCell::default(), asked: RefCell::default(), signs: RefCell::default(), places: RefCell::default() } }
    /// Another icon theme.
    pub fn turn(&mut self, theme: &str) { self.icons = Icons::new(theme); self.forget(); }
    /// Something else is there under the same numbers.
    pub fn forget(&self) { self.places.borrow_mut().clear(); }

    pub fn id(&self) -> u32 { self.next.set(self.next.get() % (1 << 24) + 1); self.next.get() }
    fn px(&self, size: f32) -> u32 { (size * self.scale.get()).round().max(1.0) as u32 }
    pub fn sign(&self, s: Sign, size: f32, width: f32) -> Rc<Pixels> {
        let px = self.px(size);
        self.signs.borrow_mut().entry((s, px, width.to_bits())).or_insert_with(|| Rc::new(s.draw(self.id(), px, width))).clone()
    }

    /// A file's picture, for a place `size` points wide.
    fn file(&self, f: &Path, size: f32, installed: bool) -> Icon {
        let k = (f.to_owned(), self.px(size));
        if let Some(p) = self.kept.borrow().get(&k) { p.seen.set(self.frame.get()); return p.pixels.clone().map_or(Icon::None, Icon::Here); }
        let mut a = self.asked.borrow_mut();
        if let Some(o) = a.values_mut().find(|o| o.0 == k) { o.1 = self.frame.get(); return Icon::Coming; }
        let (id, stop) = (self.id(), Arc::new(AtomicBool::new(false)));
        self.helper.ask(want(id, &k, &stop));
        a.insert(id, (k, self.frame.get(), stop, installed));
        Icon::Coming
    }
    /// The icon of a package. What's installed looks as it does in the menu, and everything else as its own source has it.
    pub fn of(&self, s: &Stock, i: u32, size: f32) -> Icon {
        let px = self.px(size);
        let place = self.places.borrow().get(&(i, px)).cloned();
        let place = place.unwrap_or_else(|| {
            let p = self.look(s, i, size, px);
            let mut v = self.places.borrow_mut();
            if v.len() >= PLACES { v.clear(); }
            v.insert((i, px), p.clone());
            p
        });
        place.map_or(Icon::None, |f| self.file(&f, size, s.has(i).is_some()))
    }
    fn look(&self, s: &Stock, i: u32, size: f32, px: u32) -> Option<PathBuf> {
        let (own, spare) = (s.icon(i), s.spare_icon(i));
        let theirs = || Some(spare).filter(|p| p.starts_with('/')).and_then(|p| sized(p, px));
        if s.has(i).is_some() {
            if let Some(f) = Some(own).filter(|n| !n.is_empty()).and_then(|n| if n.contains('*') { sized(n, px) } else { self.icons.find(&[n], size, px) }).or_else(theirs) { return Some(f); }
        } else if let Some(f) = theirs() { return Some(f); }
        // A library may be called like something the theme has a picture for.
        if s.rec(i).flags & (PROGRAM | COMMON) == 0 && s.has(i).is_none_or(|o| o.entry.is_none()) { return None; }
        let name = s.name(i);
        let bare = MAKES.iter().find_map(|m| name.strip_suffix(m)).unwrap_or(name);
        let title = super::gather::slug(s.title(i));
        let id = s.id(i);
        self.icons.find(&[id, name, bare, &title].iter().copied().filter(|n| !n.is_empty() && !n.contains('/')).collect::<Vec<_>>(), size, px).or_else(|| ours(s, i))
    }

    pub fn take(&self, g: Got) {
        // Nobody waits for one that was called off.
        let Some((k, seen, stop, more)) = self.asked.borrow_mut().remove(&g.id) else { return };
        if g.data.is_empty() && more {
            let id = self.id();
            self.looser.ask(want(id, &k, &stop));
            self.asked.borrow_mut().insert(id, (k, seen, stop, false));
            return;
        }
        let pixels = (!g.data.is_empty()).then(|| Rc::new(Pixels { id: g.id, w: g.w, h: g.h, mask: g.mask, data: g.data.into(), apart: None }));
        self.kept.borrow_mut().insert(k, Kept { pixels, seen: Cell::new(seen) });
    }
    pub fn is_waiting(&self) -> bool { !self.asked.borrow().is_empty() }

    pub fn begin(&self) { self.frame.set(self.frame.get().wrapping_add(1)); }
    /// After a frame: what's not in sight any more needn't come, and of what isn't in sight only so much is kept, the latest first.
    pub fn end(&self) {
        let now = self.frame.get();
        self.asked.borrow_mut().retain(|_, a| { let on = a.1 == now; if !on { a.2.store(true, Relaxed); } on });
        self.trim(KEPT);
    }
    pub fn trim(&self, most: usize) {
        let (now, mut v) = (self.frame.get(), self.kept.borrow_mut());
        let bytes = |k: &Kept| k.pixels.as_ref().map_or(64, |p| p.data.len());
        let mut old: Vec<(u32, usize)> = v.values().filter(|k| k.seen.get() != now).map(|k| (now.wrapping_sub(k.seen.get()), bytes(k))).collect();
        if old.iter().map(|o| o.1).sum::<usize>() <= most { return; }
        old.sort_unstable();
        let mut left = most;
        let age = old.iter().find(|o| { let over = o.1 > left; left = left.saturating_sub(o.1); over }).map_or(u32::MAX, |o| o.0);
        v.retain(|_, k| { let a = now.wrapping_sub(k.seen.get()); a == 0 || a < age });
    }
}

fn want(id: u32, k: &Key, stop: &Arc<AtomicBool>) -> Want { Want { id, file: k.0.clone(), px: k.1, high: k.1, mask: false, stop: Some(stop.clone()) } }
/// Our own icon for a common program from the AUR, which nobody else has one for while it isn't installed.
fn ours(s: &Stock, i: u32) -> Option<PathBuf> {
    let all = std::iter::once(i).chain(s.same(i));
    all.filter(|i| !matches!(s.kind(*i), super::shelf::Kind::Flat | super::shelf::Kind::Image)).map(|i| Path::new(OURS).join(format!("{}.png", s.name(i)))).find(|f| f.is_file())
}
/// The file for a place with a `*` for its size: the smallest that's large enough, or the largest there is.
fn sized(p: &str, px: u32) -> Option<PathBuf> {
    let Some((head, tail)) = p.split_once('*') else { return Some(PathBuf::from(p)).filter(|p| p.exists()) };
    let mut v: Vec<u32> = std::fs::read_dir(head).ok()?.flatten().filter_map(|d| { let n = d.file_name(); let (a, b) = n.to_str()?.split_once('x')?; (a == b).then(|| a.parse().ok())? }).collect();
    v.sort_unstable();
    let from = v.partition_point(|s| *s < px);
    v[from..].iter().chain(v[..from].iter().rev()).map(|s| PathBuf::from(format!("{head}{s}x{s}{tail}"))).find(|f| f.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_that_fits_best() {
        let d = tempfile::tempdir().unwrap();
        for s in ["48x48", "64x64", "128x128", "64x64@2", "other"] { std::fs::create_dir(d.path().join(s)).unwrap(); }
        for f in ["48x48/a.png", "128x128/a.png", "64x64/b.png"] { std::fs::write(d.path().join(f), "").unwrap(); }
        let at = |n: &str, px| sized(&format!("{}/*/{n}.png", d.path().display()), px).map(|p| p.strip_prefix(d.path()).unwrap().to_string_lossy().into_owned());
        assert_eq!([at("a", 40), at("a", 48), at("a", 50), at("a", 300), at("b", 112), at("c", 40)].map(|p| p.unwrap_or_default()), ["48x48/a.png", "48x48/a.png", "128x128/a.png", "128x128/a.png", "64x64/b.png", ""]);
        assert_eq!((sized("/nowhere/*/a.png", 40), sized("/nowhere/a.png", 40)), (None, None));
    }
    /// SIMI_LIST=<file> SIMI_ICONS=<theme> cargo test --release -p simi -- --ignored --nocapture the_common_ones_have
    #[test]
    #[ignore = "needs a list, and reads this system"]
    fn the_common_ones_have_a_face() {
        let shelf = crate::manager::shelf::Shelf::open(Path::new(&std::env::var("SIMI_LIST").unwrap())).unwrap();
        let s = Stock::new(shelf, vec![], Default::default());
        let p = Pics::new(&std::env::var("SIMI_ICONS").unwrap_or_default(), helpers());
        for r in crate::manager::front::all() {
            let i = r.from.iter().find_map(|f| { let n = f[0].strip_prefix(crate::manager::front::FLAT); s.find(n.is_some(), n.unwrap_or(&f[0])) });
            println!("{:20} {}", r.title, i.map_or("nowhere".into(), |i| format!("{} {:?}", s.name(i), p.look(&s, i, 40.0, 80))));
        }
    }
    fn helpers() -> (Pictures, Pictures) { let one = || Pictures::with(crate::home::tests::painter, |_| std::time::Duration::from_secs(5), |_| ()); (one(), one()) }
    /// One that isn't installed is only ever drawn by the strict helper. One that ends it costs itself and no other.
    #[test]
    fn who_draws_what() {
        let d = tempfile::tempdir().unwrap();
        let (to, from) = std::sync::mpsc::channel();
        let sort = |n: &'static str| { let to = to.clone(); Pictures::with(move || { let mut c = std::process::Command::new("bash");
            // Of 1 by 1 dots from the strict one and 2 by 1 from the looser. Some kill it, and some it can't read.
            c.args(["-c", r#"while read -r _ _ _ f; do case "$(printf "$(sed 's/../\\x&/g' <<< "$f")")" in *deadly*) kill -ABRT $$;; *odd*) [ $0 = strict ] && head -c 20 /dev/zero && continue;; esac; if [ $0 = strict ]; then printf '\1\0\0\0\1\0\0\0\4\0\0\0\1\0\0\0\1\0\0\0abc\377'; else printf '\2\0\0\0\1\0\0\0\10\0\0\0\1\0\0\0\1\0\0\0abc\377abc\377'; fi; done"#, n]).stderr(std::process::Stdio::null()); c }, |_| std::time::Duration::from_secs(5), move |g| { to.send(g).ok(); }) };
        let p = Pics::new("none", (sort("strict"), sort("loose")));
        p.begin();
        let all = [("a", false), ("deadly", false), ("odd", false), ("b", true), ("odd2", true), ("deadly2", true), ("c", false)];
        for (n, i) in all { p.file(&d.path().join(n), 10.0, i); }
        while p.is_waiting() { p.take(from.recv_timeout(std::time::Duration::from_secs(10)).unwrap()); }
        assert_eq!(all.map(|(n, i)| match p.file(&d.path().join(n), 10.0, i) { Icon::Here(x) => x.w, Icon::None => 0, Icon::Coming => 9 }), [1, 0, 0, 1, 2, 0, 1]);
    }
    #[test]
    fn only_so_many_are_kept() {
        let p = Pics::new("none", helpers());
        let come = |n: u32| { let id = p.asked.borrow().iter().find(|a| a.1.0.0.ends_with(format!("{n}.png"))).map(|a| *a.0); if let Some(id) = id { p.take(Got { id, w: 512, h: 512, mask: false, full: (0, 0), data: vec![1; 1 << 20] }); } };
        // As if somebody scrolled past a hundred, three in sight at a time.
        for n in 0..100u32 {
            p.begin();
            for i in n..n + 3 { if n == 0 || i == n + 2 { assert!(matches!(p.file(Path::new(&format!("/x/{i}.png")), 64.0, false), Icon::Coming)); come(i); } p.file(Path::new(&format!("/x/{i}.png")), 64.0, false); }
            p.end();
            assert!(p.kept.borrow().len() <= 3 + (KEPT >> 20), "{}", p.kept.borrow().len());
            assert!((n..n + 3).all(|i| matches!(p.file(Path::new(&format!("/x/{i}.png")), 64.0, false), Icon::Here(_))));
        }
        p.trim(0);
        assert_eq!(p.kept.borrow().len(), 3);
        // One that's scrolled past before it came isn't waited for, and may be asked for again.
        p.begin();
        p.file(Path::new("/x/far.png"), 64.0, false);
        let (id, stop) = p.asked.borrow().iter().map(|a| (*a.0, a.1.2.clone())).next().unwrap();
        p.end();
        assert!(p.is_waiting() && !stop.load(Relaxed));
        p.begin();
        p.end();
        assert!(!p.is_waiting() && stop.load(Relaxed));
        p.take(Got { id, w: 1, h: 1, mask: false, full: (0, 0), data: vec![] });
        assert!(matches!(p.file(Path::new("/x/far.png"), 64.0, false), Icon::Coming));
    }
}
