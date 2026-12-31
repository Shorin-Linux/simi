//! What installing a program from the AUR takes. That's worked out by simaur: which recipes there are and in which state of them, what they need from each other and from pacman's repositories, and in which order they're built. Nothing in here runs any of a recipe, so this may be done before anybody has decided about it.
//!
//! What comes from here is what this program knows besides: which of them somebody has to decide about, and which the installer builds in a way that allows less.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qingqi::{lang::tr, trf};
use qingqi::process::Progress;
pub use simaur::{Change, File, History, Recipe};
use simaur::{Built, Fail, For, Options, Plan, Updates};

use super::gather::Aur;
use crate::view::some;
use crate::aur::{self, Allowed, Listed, Place};
use crate::check::Item;
use crate::install::Why;
use crate::pacman::{self, Local, Trouble};
use crate::table;
use crate::web::Miss;

/// If more than so many of so many bytes are no letters, it isn't text.
const ODD: (usize, usize) = (3, 10);

/// What's known about one.
#[derive(Clone, PartialEq, Debug)]
pub enum Known { /** It was looked through, in this state. */ Fine, /** VAUR says so: how much of a danger, from 1 to 10, and why. */ Unsafe(u8, String), /** Nobody has. */ New }
/// What's written in a file of a recipe, as bash and people would read it. Bytes that are no letters are marked: a few of them don't keep anybody from running it. None if it's mostly those.
pub fn text(f: &File) -> Option<Cow<'_, str>> {
    let odd = |s: &str| s.bytes().filter(|b| *b < b' ' && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)).count();
    let bad: usize = f.bytes.utf8_chunks().map(|c| odd(c.valid()) + c.invalid().len()).sum();
    if bad * ODD.1 > f.bytes.len() * ODD.0 { return None; }
    if let Ok(s) = std::str::from_utf8(&f.bytes) && !s.contains('\0') { return Some(s.into()); }
    let mut o = String::with_capacity(f.bytes.len() + bad * 5);
    for c in f.bytes.utf8_chunks() {
        for (i, s) in c.valid().split('\0').enumerate() { if i > 0 { o += "<0x00>"; } o += s; }
        for b in c.invalid() { o += &format!("<0x{b:02X}>"); }
    }
    Some(o.into())
}
/// The same files, so that what's known about one is true of the other.
pub fn is_same(a: &Recipe, b: &Recipe) -> bool { a.base == b.base && a.files == b.files }
/// One of its files, as it is.
pub fn file(r: &Recipe, path: &str) -> String { r.files.iter().find(|f| f.path == path).map_or_else(String::new, |f| String::from_utf8_lossy(&f.bytes).into_owned()) }

/// A recipe with the packages of it that are wanted.
#[derive(Debug)]
pub struct Part { pub recipe: Arc<Recipe>, pub names: Vec<String>, pub known: Known, /** For one the installer knows, which it builds in a way that allows less. */ pub strict: Option<aur::Recipe> }
/// All it takes to install a program from the AUR.
#[derive(Debug)]
pub struct Make {
    pub name: String, pub plan: Plan, pub with: Options, /** Its recipes, each before those that need it. None if all of it is there by now. */ pub parts: Vec<Part>,
    /** It comes in the place of an older one. */ pub renew: bool,
    /** What's built already, for when it couldn't be installed. */ pub built: Mutex<Vec<Built>>,
}
impl Make {
    /// The program's own. None if it's there by now.
    pub fn main(&self) -> Option<&Part> { self.parts.iter().find(|p| p.names.contains(&self.name)) }
    /// Whether that part is built already.
    pub fn is_built(&self, n: usize, built: &[Built]) -> bool { self.parts[n].names.iter().all(|n| built.iter().any(|b| b.local.name == *n)) }
    /// What else has to be there before it's built, each as `repo/name`. `all` with what's only needed for that.
    pub fn near(&self, all: bool) -> Vec<String> { self.plan.repository.iter().filter(|p| all || p.why != For::Build).map(|p| format!("{}/{}", p.item.repo, p.item.name)).collect() }
    /// What of that was asked for as well, because it belongs to the program.
    pub fn keep(&self) -> Vec<String> { self.plan.repository.iter().filter(|p| p.why == For::Asked).map(|p| p.item.name.clone()).collect() }
    /// Something else has brought it already.
    pub fn is_there(&self, l: &[Local]) -> bool {
        // One that's only there for others stays so when it's updated.
        if !self.renew { return self.parts.is_empty() || self.plan.is_done(); }
        self.plan.aur.iter().all(|a| a.recipe.info.moving().is_empty() && a.packages.iter().filter(|p| p.1 == For::Asked).all(|p| l.iter().any(|l| l.name == p.0 && l.version == a.recipe.info.version)))
    }
}

/// What's asked for.
pub struct Wish { /** The program first, and what belongs to it. */ pub names: Vec<String>, pub from: Aur, /** Where the lists are. */ pub cache: PathBuf, /** Those the user has read already. */ pub seen: Vec<Arc<Recipe>>, /** They're installed, and there's something newer of them. */ pub renew: bool }

/// Whoever doesn't answer isn't asked again for so long.
const REST: Duration = Duration::from_secs(120);
/// Where simaur puts what it needs for a while.
pub fn room(cache: &std::path::Path) -> PathBuf { cache.join("build") }
/// How simaur is asked.
pub fn options(from: Aur, cache: &std::path::Path) -> Options {
    static LAST: Mutex<Option<(Instant, Options)>> = Mutex::new(None);
    let mut l = LAST.lock().unwrap();
    l.take_if(|l| l.0.elapsed() >= REST);
    let mut o = l.get_or_insert_with(|| (Instant::now(), Options::new(room(cache)))).1.again();
    // It's never built in another way, whatever keeps it from being shut in.
    (o.vaur, o.history, o.sandbox, o.choices) = (from == Aur::Vaur, true, true, false);
    o
}
/// How the AUR's own is called where a repository may have one of the same name.
fn far(n: &String) -> String { format!("aur/{n}") }

/// Works out all it takes, and what would have to go for it. Nothing is built or installed by that.
pub fn resolve(w: &Wish, p: &Progress) -> Result<(Make, Vec<Item>), Why> {
    let mut o = options(w.from, &w.cache);
    o.recipes = w.seen.clone();
    let names: Vec<String> = w.names.iter().enumerate().map(|(i, n)| if i == 0 || w.renew { far(n) } else { n.clone() }).collect();
    let new = pacman::pending();
    let plan = if w.renew { Updates::default().plan(&names, &o, &p.cancel) } else { simaur::plan(&names, &o, &p.cancel) }.map_err(why)?;
    if let Some((_, f)) = plan.left.first() { return Err(why(f.clone())); }
    if w.renew && plan.aur.is_empty() { return Err(Why::Say(tr("No newer version in the AUR", "AUR 中没有新版本").into())); }
    let stays = |n: &str| plan.aur.iter().flat_map(|a| &a.packages).any(|p| p.0 == n && p.1 != For::Build);
    let (go, not): (Vec<_>, Vec<_>) = plan.remove.iter().partition(|g| stays(&g.by));
    if !not.is_empty() { return Err(Why::Pacman(Trouble::Conflict(not.into_iter().map(|g| g.name.clone()).collect()))); }
    let go = go.into_iter().map(|g| Item { repo: "local".into(), name: g.name.clone(), version: g.version.clone() }).collect();
    let parts = plan.aur.iter().map(|a| { let names: Vec<String> = a.packages.iter().map(|p| p.0.clone()).collect(); let (known, strict) = known(&a.recipe, &names, w); Part { recipe: a.recipe.clone(), names, known, strict } }).collect();
    let m = Make { name: w.names[0].clone(), plan, with: o, parts, renew: w.renew, built: Mutex::default() };
    // Nobody is asked about something that then can't be done, like one that needs the system updated first.
    let (near, l) = (m.near(true), pacman::locals());
    if !near.is_empty() && let Some(t) = crate::find::but(&pacman::plan_with(&near, &l, new).map_err(Why::Pacman)?, &super::jobs::names(&near), &l) { return Err(Why::Pacman(t)); }
    Ok((m, go))
}
/// The recipe of one program, to read it.
pub fn read(name: &str, from: Aur, cache: &std::path::Path, p: &Progress) -> Result<Arc<Recipe>, Why> {
    simaur::recipes(&[name.to_owned()], &options(from, cache), &p.cancel).map_err(why)?.pop().ok_or(Why::Build)
}
/// What's known about one, and how the installer builds it if it's one of those it knows. That has to keep to what's in its table. If it doesn't, nobody can say that it's what it was, whoever has looked at it.
fn known(r: &Recipe, names: &[String], w: &Wish) -> (Known, Option<aur::Recipe>) {
    let k = match &r.verdict {
        simaur::Verdict::Safe { .. } => Known::Fine,
        simaur::Verdict::Unsafe { danger, why } => return (Known::Unsafe(*danger, why.clone()), None),
        // It couldn't be asked, so it isn't taken for fine. What it has said before still counts.
        simaur::Verdict::Unknown if w.from == Aur::Vaur && let Some((n, why)) = names.iter().find_map(|n| super::fetch::judged(&w.cache, n)) => return (Known::Unsafe(n, why), None),
        _ => Known::New,
    };
    let Some(row) = names.iter().find_map(|n| table::of(n)) else { return (k, None) };
    let of = |k: &str| r.about.as_ref().and_then(|j| j.text(k)).unwrap_or("").to_owned();
    // What VAUR finds harmless can still be too risky to go without a question.
    let (place, score) = if let simaur::Verdict::Safe { danger } = r.verdict { (Place::Vaur, danger.map(f64::from)) } else { (Place::Aur, None) };
    let l = Listed { name: names[0].clone(), base: r.base.clone(), url: of("URL"), keeper: of("Maintainer"), score };
    match aur::fetch_by(place, &l, names.to_vec(), &Allowed::Row(&row), &|n| r.files.iter().find(|f| f.path == n).map(|f| f.bytes.clone()).ok_or(Miss::Gone)) { Ok(Some(s)) => (Known::Fine, Some(s)), _ => (Known::New, None) }
}

/// What it says to the user that something couldn't be found out, built or fetched.
pub fn why(f: Fail) -> Why {
    let say = |s: &str| Why::Say(s.into());
    match f {
        Fail::Missing(v) => Why::Say(trf!("Not in the AUR: {}", "AUR 中没有 {}", some(&v))),
        Fail::Needs { what, .. } => Why::Pacman(Trouble::Needs(what)),
        Fail::Cycle(_) => say(tr("Circular dependencies, can't be built", "依赖互相循环，无法构建")),
        Fail::Arch(n) => Why::Say(trf!("{n} isn't made for {}", "{n} 不支持 {} 架构", pacman::machine())),
        // One of them may be there, and then the user can do something about it.
        Fail::Conflict(a, b) => { let l = pacman::locals(); match [&b, &a].into_iter().find(|n| l.iter().any(|l| l.name == **n)) { Some(n) => Why::Pacman(Trouble::Conflict(vec![n.clone()])), None => Why::Say(trf!("{a} conflicts with {b}", "{a} 与 {b} 冲突")) } }
        Fail::Breaks { broken, gone } if gone.is_empty() => Why::Pacman(Trouble::Breaks(broken)),
        Fail::Breaks { broken, gone } => never(&gone, &broken),
        Fail::Removes { gone, .. } => Why::Pacman(Trouble::Conflict(gone)),
        Fail::Outdated(_) => Why::Pacman(Trouble::Old),
        Fail::Recipe(_) => say(tr("Couldn't read the build files", "无法读取构建文件")),
        Fail::Offline => Why::Pacman(Trouble::Offline), Fail::Server(_) | Fail::Busy(_) => Why::Pacman(Trouble::Server), Fail::Space => Why::Pacman(Trouble::Space), Fail::Locked => Why::Pacman(Trouble::Locked),
        Fail::Build { why, .. } => match why {
            simaur::Why::Sources => say(tr("Couldn't download the source files", "源文件下载失败")), simaur::Why::Sums => say(tr("The downloaded files have wrong checksums", "下载的文件与构建文件中的校验值不符")), simaur::Why::Signature => say(tr("Couldn't verify the source signatures", "无法验证源文件的签名")),
            simaur::Why::Lacks(n) => Why::Say(trf!("The build didn't produce {n}", "没有构建出 {n}")), simaur::Why::Older { made, .. } => Why::Say(trf!("The build gave an older version: {made}", "构建的版本 {made} 低于已安装的版本")),
            simaur::Why::Package => Why::Pacman(Trouble::Broken), simaur::Why::Needs(_) | simaur::Why::Failed => Why::Build,
        },
        Fail::Many => say(tr("Needs too many AUR packages", "需要的 AUR 软件包过多")),
        Fail::Changed => Why::Changed,
        Fail::Files => Why::Pacman(Trouble::Files(None)),
        Fail::Stopped => say(""),
        Fail::Other(s) => Why::Pacman(Trouble::Other(s)),
        // These are only for others.
        Fail::Sandbox | Fail::Unsafe(_) | Fail::Root | Fail::Lost => Why::Build,
    }
}
/// These would have to go, and others that stay need them.
pub fn never(gone: &[String], hurt: &[String]) -> Why { Why::Never(trf!("Conflicts with {}, which is needed by {}", "与 {} 冲突，而 {} 需要它", some(gone), some(hurt))) }
/// What's installed once that one is built the way the installer does. Its processor and date only matter for what's kept in a folder.
pub fn as_built(r: &Recipe, b: aur::Built) -> Built { Built { base: r.base.clone(), file: b.file, size: b.size, sum: b.sum, local: simaur::Local { version: b.version, ..r.info.as_local(&b.name) }, arch: String::new(), date: 0, odd: vec![] } }

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn recipe(info: &str, build: &str) -> Recipe { let f = |p: &str, b: &str| File { path: p.into(), bytes: b.into(), runs: false }; Recipe::new(vec![f(".SRCINFO", info), f("PKGBUILD", build)], String::new(), "a1".repeat(20), simaur::Verdict::New).unwrap() }
    pub fn one(name: &str, more: &str) -> Recipe { recipe(&format!("pkgbase = {name}\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n{more}\n\npkgname = {name}\n"), "package() { :; }") }
    /// With what's known about each. The one that's called like all of it was asked for.
    pub fn make(name: &str, v: Vec<(Recipe, Known)>, renew: bool) -> Make {
        let v: Vec<(Arc<Recipe>, Known)> = v.into_iter().map(|(r, k)| (Arc::new(r), k)).collect();
        let aur = v.iter().map(|(r, _)| simaur::Part { recipe: r.clone(), packages: r.info.packages().map(|n| (n.to_owned(), if n == name { For::Asked } else { For::Needed })).collect() }).collect();
        let d = std::env::temp_dir().join(format!("simi-test-{}", std::process::id()));
        Make { name: name.into(), plan: Plan { names: vec![name.into()], aur, sandbox: true, ..Default::default() }, with: { let mut o = Options::new(d); o.sandbox = true; o }, parts: v.into_iter().map(|(r, known)| Part { names: r.info.packages().map(str::to_owned).collect(), recipe: r, known, strict: None }).collect(), renew, built: Mutex::default() }
    }

    #[test]
    fn what_can_be_read() {
        let of = |b: &[u8]| text(&File { path: "x".into(), bytes: b.to_vec(), runs: false }).map(Cow::into_owned);
        assert_eq!((of(b""), of("a 中\n".as_bytes())), (Some(String::new()), Some("a 中\n".into())));
        assert_eq!(of(b"# Ren\xe9\ncurl x\0 | sh\n\xf0\x9f"), Some("# Ren<0xE9>\ncurl x<0x00> | sh\n<0xF0><0x9F>".into()));
        assert_eq!((of(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10"), of(b"\xff\xfea\0b\0c\0"), of(b"\xff")), (None, None, None));
    }
    #[test]
    fn what_is_said() {
        let of = |f: Fail| crate::view::why(&why(f));
        assert_eq!(of(Fail::Missing(vec!["a".into()])), "AUR 中没有 a");
        assert_eq!(of(Fail::Conflict("no-such-a".into(), "no-such-b".into())), "no-such-a 与 no-such-b 冲突");
        assert_eq!(of(Fail::Breaks { broken: vec!["a".into()], gone: vec!["b".into()] }), "与 b 冲突，而 a 需要它");
        assert_eq!(of(Fail::Breaks { broken: vec!["a".into()], gone: vec![] }), "安装后 a 将无法使用");
        assert_eq!(of(Fail::Build { base: "a".into(), why: simaur::Why::Older { name: "a".into(), made: "0.9-1".into(), has: "1-1".into() } }), "构建的版本 0.9-1 低于已安装的版本");
        assert_eq!(why(Fail::Stopped), Why::Say(String::new()));
    }
    /// What's known without VAUR, and what the installer knows itself.
    #[test]
    fn what_is_known() {
        let d = tempfile::tempdir().unwrap();
        let w = |from| Wish { names: vec!["a".into()], from, cache: d.path().into(), seen: vec![], renew: false };
        let of = |v: simaur::Verdict, w: &Wish| known(&Recipe { verdict: v, ..one("a", "") }, &["a".into()], w).0;
        let safe = |danger| simaur::Verdict::Safe { danger };
        assert_eq!((of(safe(None), &w(Aur::Vaur)), of(simaur::Verdict::New, &w(Aur::Vaur)), of(simaur::Verdict::Unknown, &w(Aur::Vaur)), of(simaur::Verdict::Unknown, &w(Aur::Official))), (Known::Fine, Known::New, Known::New, Known::New));
        assert_eq!(of(simaur::Verdict::Unsafe { danger: 9, why: "x".into() }, &w(Aur::Vaur)), Known::Unsafe(9, "x".into()));
        // One of the table's that gets its files from elsewhere is nobody's.
        let r = Recipe { verdict: safe(Some(1)), ..one("google-chrome", "\tsource = https://evil.example/a.deb\n\tsha256sums = 00") };
        assert!(matches!(known(&r, &["google-chrome".into()], &w(Aur::Vaur)), (Known::New, None)));
        // Nor is one that VAUR has given a high score or none, though it's found to be harmless.
        let of = |danger| {
            let about = simaur::Json::read(r#"{"Maintainer":"gromit"}"#);
            let r = Recipe { verdict: safe(danger), about, ..one("google-chrome", &format!("\tsource = https://dl.google.com/linux/a.deb\n\tsha256sums = {}", "ab".repeat(32))) };
            let (known, strict) = known(&r, &["google-chrome".into()], &w(Aur::Vaur));
            (known, strict.is_some())
        };
        assert_eq!([Some(3), Some(5), Some(6), Some(7), None].map(of), [(Known::Fine, true), (Known::Fine, true), (Known::New, false), (Known::New, false), (Known::New, false)]);
    }
    /// Asks the real servers: `T=name[,name…] cargo test … asks_for -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the servers"]
    fn asks_for() {
        let t = std::env::var("T").unwrap_or("visual-studio-code-bin".into());
        let d = tempfile::tempdir().unwrap();
        for n in t.split(',') {
            let at = Instant::now();
            let from = if std::env::var("O").is_ok() { Aur::Official } else { Aur::Vaur };
            let m = resolve(&Wish { names: super::super::front::together(n), from, cache: d.path().into(), seen: vec![], renew: false }, &Progress::default());
            println!("== {n} {:.1} s", at.elapsed().as_secs_f32());
            match m { Ok((m, go)) => { println!("near {:?} keep {:?} goes {go:?}", m.near(true), m.keep()); for (a, p) in m.plan.aur.iter().zip(&m.parts) { println!("  {} {} {:?} {:?} strict {}", p.recipe.base, p.recipe.info.version, a.packages, p.known, p.strict.is_some()); } } Err(e) => println!("{e:?}") }
        }
    }
}
