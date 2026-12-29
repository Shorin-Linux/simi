//! Recipes from the AUR, all of them as they are in their repository at one state, and what they need from each other and from pacman's. Nothing in here runs any of a recipe: git reads it where it can do nothing else, and for what it needs only the text of .SRCINFO counts. So this may be done before anybody has decided about it.
//!
//! VAUR has looked through many of them. What it has is taken from there, in just the state it has looked at. Everything else comes from the AUR.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bowu_core::ops::Progress;
use bowu_core::process;

use super::fetch::{AUR, VAUR};
use super::gather::{self, Aur};
use super::helper;
use crate::aur::{self, Allowed, Info, Listed, Place, Room};
use crate::check::is_name;
use crate::install::Why;
use crate::jail;
use crate::pacman::{self, Local, Trouble};
use crate::table;
use crate::versions::{compare, fits, wish};
use crate::web::{self, Json, Miss};

/// More than any recipe has: how many files, how large one is and all of them together, and how deep they are in folders.
const FILES: usize = 512;
const LARGE: usize = 4 << 20;
const ALL: usize = 32 << 20;
const DEEP: usize = 4;
/// How much there is to know of what was changed before, in bytes: a line about each, and the last few as they are.
const PAST: usize = 2 << 20;
const LAST: (&str, usize) = ("3", 48 << 10);
const SINCE: usize = 48 << 10;
/// So many states are looked through for the one that's installed, and what all their .SRCINFO may have, in bytes.
const STATES: usize = 1000;
const INFOS: usize = 8 << 20;
/// How long the servers may take for a repository and for a question, in seconds, and reading one that's here.
const LONG: &str = "120";
const SHORT: u32 = 20;
const HERE: Duration = Duration::from_secs(20);
/// What an answer may have, in bytes.
const ANSWER: usize = 4 << 20;
/// As many recipes may belong to one program, and as many are asked for at once.
const MANY: usize = 60;
const ONCE: usize = 8;
/// If more than so many of so many bytes are no letters, it isn't text.
const ODD: (usize, usize) = (3, 10);

/// What's known about one.
#[derive(Clone, PartialEq, Debug)]
pub enum Known { /** It was looked through, in this state. */ Fine, /** VAUR says so: how much of a danger, from 1 to 10, and why. */ Unsafe(u8, String), /** Nobody has. */ New }
/// A file of a recipe, by where it is in there.
#[derive(Clone, PartialEq, Debug)]
pub struct File { pub path: String, pub bytes: Vec<u8>, /** It's a program. */ pub runs: bool }
impl File {
    /// What's written in there, as bash and people would read it. Bytes that are no letters are marked: a few of them don't keep anybody from running it. None if it's mostly those.
    pub fn text(&self) -> Option<Cow<'_, str>> {
        let odd = |s: &str| s.bytes().filter(|b| *b < b' ' && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)).count();
        let bad: usize = self.bytes.utf8_chunks().map(|c| odd(c.valid()) + c.invalid().len()).sum();
        if bad * ODD.1 > self.bytes.len() * ODD.0 { return None; }
        if let Ok(s) = std::str::from_utf8(&self.bytes) && !s.contains('\0') { return Some(s.into()); }
        let mut o = String::with_capacity(self.bytes.len() + bad * 5);
        for c in self.bytes.utf8_chunks() {
            for (i, s) in c.valid().split('\0').enumerate() { if i > 0 { o += "<0x00>"; } o += s; }
            for b in c.invalid() { o += &format!("<0x{b:02X}>"); }
        }
        Some(o.into())
    }
}
#[derive(Debug)]
pub struct Recipe { pub base: String, pub files: Vec<File>, pub info: Info, pub known: Known, /** For one the installer knows, which it builds in a way that allows less. */ pub strict: Option<aur::Recipe>, /** What the AUR says about it. */ pub about: String, pub past: Past }
/// What was changed in its repository, for whoever looks through it. Everybody can put there whatever name and time they like.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Past { /** All of it, the last one first. */ pub all: Vec<Change>, /** The last few as they are, or as much of them as there's room for. */ pub last: String, /** All that's different from what's installed, if that's another state of it. */ pub since: Option<Since> }
/// From which version, and whether its state was found by that. Otherwise it's the one from when the package was built, by what the changes say about their time.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Since { pub version: String, pub sure: bool, pub what: String, /** There's more than that. */ pub cut: bool }
#[derive(Clone, PartialEq, Debug)]
pub struct Change { pub id: String, pub time: i64, pub mail: String, pub name: String, pub what: String }
impl Recipe {
    /// The same files, so that what's known about one is true of the other.
    pub fn is(&self, o: &Recipe) -> bool { self.base == o.base && self.files == o.files }
    pub fn file(&self, path: &str) -> Option<&File> { self.files.iter().find(|f| f.path == path) }
    pub fn text(&self, path: &str) -> String { self.file(path).map_or_else(String::new, |f| String::from_utf8_lossy(&f.bytes).into_owned()) }
}

/// A recipe with the packages of it that are wanted, and those that are to be installed. The others are only for building.
#[derive(Debug)]
pub struct Part { pub recipe: Arc<Recipe>, pub names: Vec<String>, pub stays: Vec<String> }
/// All it takes to install a program from the AUR.
#[derive(Debug)]
pub struct Make {
    pub name: String, /** All that was asked for. */ pub own: Vec<String>, /** It needn't be built if it's there in this version by then. */ pub skip: bool, /** It comes in the place of an older one, and never of a newer one. */ pub renew: bool, /** Each before those that need it. */ pub parts: Vec<Part>,
    /** What else has to be there for building, each as `repo/name`, and what of that stays because it belongs to the program. */ pub near: Vec<String>, pub keep: Vec<String>,
    /** What's built already, for when it couldn't be installed. */ pub built: Mutex<Vec<Room>>,
}
impl Make {
    /// The program's own.
    pub fn main(&self) -> &Part { self.parts.iter().find(|p| p.stays.contains(&self.name)).unwrap_or(&self.parts[0]) }
    /// What will be installed of it, as far as it's known before it's built.
    pub fn as_locals(&self) -> Vec<Local> { self.parts.iter().flat_map(|p| p.stays.iter().map(|n| p.recipe.info.as_local(n))).collect() }
    /// What was only installed because the program needs it.
    pub fn deps(&self) -> Vec<String> { self.parts.iter().flat_map(|p| &p.stays).filter(|n| !self.own.contains(n)).cloned().collect() }
    /// Whether what's installed is newer already than what its source has, or just as new if that's nothing to build again. Some only find out their version while they're built.
    pub fn is_behind(&self, l: &[Local]) -> bool {
        let new = self.parts.iter().filter(|p| !finds_version(&p.recipe.text("PKGBUILD"))).flat_map(|p| p.stays.iter().map(|n| p.recipe.info.as_local(n)));
        let than: Vec<_> = new.filter_map(|n| Some(compare(&n.version, &l.iter().find(|l| l.name == n.name)?.version))).collect();
        than.iter().any(|c| c.is_lt()) || self.skip && !than.is_empty() && than.iter().all(|c| c.is_eq())
    }
    /// Something else has brought it already.
    pub fn is_there(&self, l: &[Local]) -> bool { let new = self.as_locals(); self.skip && self.own.iter().all(|n| l.iter().any(|l| l.name == *n && new.iter().any(|w| w.name == l.name && w.version == l.version))) }
}

/// What's asked for.
pub struct Wish { /** The program first, and what belongs to it. */ pub names: Vec<String>, pub from: Aur, /** Where the lists are. */ pub cache: PathBuf, /** Those the user has read already. */ pub seen: Vec<Arc<Recipe>> }

/// A package somebody has, and where its recipe is.
#[derive(Clone, Debug, PartialEq)]
struct Found { name: String, base: String, place: Place, known: Known, /** The state that was looked at. */ commit: Option<String>, about: String }

fn missed(m: Miss) -> Why { Why::Pacman(if m == Miss::Down { Trouble::Offline } else { Trouble::Server }) }
fn say(s: &str) -> Why { Why::Say(s.into()) }

/// Works out all it takes. Nothing is built or installed by that.
pub fn resolve(w: &Wish, p: &Progress) -> Result<Make, Why> {
    let l = pacman::locals();
    let there = pacman::there(&w.names[1..]);
    let near: Vec<String> = there.iter().map(|t| format!("{}/{}", t.repo, t.name)).collect();
    let mut make = Make { name: w.names[0].clone(), own: w.names.clone(), skip: false, renew: false, parts: vec![], keep: there.into_iter().map(|t| t.name).collect(), near, built: Mutex::default() };
    let mut want: Vec<String> = w.names.iter().filter(|n| !make.keep.contains(n)).cloned().collect();
    let mut served = HashSet::new();
    while !want.is_empty() {
        let own = make.parts.is_empty();
        let lookups = each(&want, &|d| if let Some(r) = w.seen.iter().find_map(|r| Some((r.info.packages().find(|n| serves(&r.info, n, d))?.to_owned(), r.clone()))) { Ok((r.0, Ok(r.1))) } else { find(d, w, own).map(|f| (f.name.clone(), Err(f))) })?;
        let mut far: Vec<(String, Found)> = vec![];
        for (n, r) in lookups {
            match r {
                Ok(r) => take(&mut make.parts, &r, n),
                Err(f) => if let Some(r) = make.parts.iter().map(|p| p.recipe.clone()).find(|r| r.base == f.base) { take(&mut make.parts, &r, n) } else { far.push((n, f)) },
            }
        }
        let mut new: Vec<Found> = vec![];
        for (_, f) in &far { if !new.iter().any(|n| n.base == f.base) { new.push(f.clone()); } }
        if make.parts.len() + new.len() > MANY { return Err(say("需要的 AUR 软件包过多")); }
        let got = each(&new, &|f| fetch(f, &l, p).map(Arc::new))?;
        for (n, f) in far { if let Some(r) = got.iter().find(|r| r.base == f.base) { take(&mut make.parts, r, n); } }
        if p.cancel.load(Relaxed) { return Err(say("")); }
        want = lacks(&mut make, &l, &mut served)?;
    }
    if let Some(n) = make.parts.iter().flat_map(|p| p.names.iter().filter(|n| !p.recipe.info.fits_here(n))).next() { return Err(Why::Say(format!("{n} 不支持 {} 架构", pacman::machine()))); }
    make.parts = in_order(std::mem::take(&mut make.parts)).ok_or_else(|| say("依赖互相循环，无法构建"))?;
    stay(&mut make.parts, &w.names, &l);
    for p in &mut make.parts { if let Some(r) = Arc::get_mut(&mut p.recipe) { strictly(r, &p.names); } }
    make.near.sort();
    make.near.dedup();
    Ok(make)
}
/// The recipe of one program, to read it.
pub fn read(name: &str, from: Aur, cache: &Path, p: &Progress) -> Result<Arc<Recipe>, Why> {
    let w = Wish { names: vec![name.into()], from, cache: cache.into(), seen: vec![] };
    let mut r = fetch(&find(name, &w, true)?, &pacman::locals(), p)?;
    strictly(&mut r, &[name.to_owned()]);
    Ok(Arc::new(r))
}

fn serves(i: &Info, name: &str, d: &str) -> bool { let l = i.as_local(name); fits(&l.name, &l.version, &l.provides, d) }
fn take(parts: &mut Vec<Part>, r: &Arc<Recipe>, name: String) {
    match parts.iter_mut().find(|p| p.recipe.base == r.base) { Some(p) => if !p.names.contains(&name) { p.names.push(name); }, None => parts.push(Part { recipe: r.clone(), names: vec![name], stays: vec![] }) }
}
/// What these need to be built and to run that isn't there, and is none of them.
pub fn needs(parts: &[Part], l: &[Local]) -> Vec<String> {
    let mut v: Vec<String> = parts.iter().flat_map(|p| p.recipe.info.needs(&p.names)).collect();
    if parts.iter().any(|p| makes(&p.recipe)) { v.push("base-devel".into()); }
    v.sort();
    v.dedup();
    v.retain(|d| !l.iter().any(|l| fits(&l.name, &l.version, &l.provides, d)) && !parts.iter().any(|p| p.names.iter().any(|n| serves(&p.recipe.info, n, d))));
    v
}
/// Which of that is in no repository of pacman's either.
fn lacks(m: &mut Make, l: &[Local], served: &mut HashSet<String>) -> Result<Vec<String>, Why> {
    loop {
        let mut v = needs(&m.parts, l);
        v.retain(|d| !served.contains(d));
        // Another package of a recipe that's here already.
        let mut more = false;
        for p in &mut m.parts { for d in &v { if let Some(n) = p.recipe.info.packages().find(|n| !p.names.iter().any(|o| o == n) && serves(&p.recipe.info, n, d)).map(str::to_owned) { p.names.push(n); more = true; } } }
        if more { continue; }
        let (found, rest) = pacman::serve(&v).map_err(Why::Pacman)?;
        served.extend(v.into_iter().filter(|d| !rest.contains(d)));
        m.near.extend(found);
        // A word that can't be a package's name won't be found anywhere, and isn't asked for.
        if let Some(d) = rest.iter().find(|d| !is_name(wish(d).0)) { return Err(Why::Pacman(Trouble::Needs(crate::formats::clean(d)))); }
        return Ok(rest);
    }
}
fn finds_version(pkgbuild: &str) -> bool { pkgbuild.match_indices("pkgver").any(|(i, w)| pkgbuild[i + w.len()..].trim_start_matches([' ', '\t']).starts_with('(') || pkgbuild[..i].trim_end_matches([' ', '\t']).ends_with("function")) }
/// Whether it compiles something, or gets its sources with a program of its own. Recipes don't name what base-devel has.
fn makes(r: &Recipe) -> bool { aur::Recipe::has_tools(&r.text("PKGBUILD")) || r.info.sources().iter().any(|s| s.0.contains("+")) || r.info.tools().iter().any(|t| aur::FETCHERS.contains(&wish(t).0)) }
fn in_order(mut v: Vec<Part>) -> Option<Vec<Part>> {
    let mut out = vec![];
    while !v.is_empty() {
        let i = (0..v.len()).find(|i| { let needs = v[*i].recipe.info.needs(&v[*i].names); !v.iter().enumerate().any(|(n, o)| n != *i && o.recipe.info.serves(&o.names, &needs)) })?;
        out.push(v.remove(i));
    }
    Some(out)
}
/// Marks what's to be installed: the program, and what it needs to run.
fn stay(v: &mut [Part], own: &[String], l: &[Local]) {
    for p in v.iter_mut() { p.stays = p.names.iter().filter(|n| own.contains(n)).cloned().collect(); }
    loop {
        let needs: Vec<String> = v.iter().flat_map(|p| p.stays.iter().flat_map(|n| p.recipe.info.of(n, "depends"))).filter(|d| !l.iter().any(|l| fits(&l.name, &l.version, &l.provides, d))).collect();
        let mut more = false;
        for p in v.iter_mut() { for n in &p.names { if !p.stays.contains(n) && needs.iter().any(|d| serves(&p.recipe.info, n, d)) { p.stays.push(n.clone()); more = true; } } }
        if !more { return; }
    }
}
/// One that the installer knows has to keep to what's in its table. If it doesn't, nobody can say that it's what it was, whoever has looked at it.
fn strictly(r: &mut Recipe, names: &[String]) {
    if matches!(r.known, Known::Unsafe(..)) || r.strict.is_some() { return; }
    let Some(row) = names.iter().find_map(|n| table::of(n)) else { return };
    let about = Json::read(&r.about);
    let of = |k: &str| about.as_ref().and_then(|j| j.text(k)).unwrap_or("").to_owned();
    let l = Listed { name: names[0].clone(), base: r.base.clone(), url: of("URL"), keeper: of("Maintainer"), score: about.as_ref().and_then(|j| j.number("Score")) };
    let place = if r.known == Known::Fine { Place::Vaur } else { Place::Aur };
    let r2 = aur::fetch_by(place, &l, names.to_vec(), &Allowed::Row(&row), &|n| r.file(n).map(|f| f.bytes.clone()).ok_or(Miss::Gone));
    match r2 { Ok(Some(s)) => (r.strict, r.known) = (Some(s), Known::Fine), _ => r.known = Known::New }
}

/// Asks for each at once, a few at a time.
fn each<A: Sync, B: Send>(v: &[A], f: &(dyn Fn(&A) -> Result<B, Why> + Sync)) -> Result<Vec<B>, Why> {
    let mut out = vec![];
    for c in v.chunks(ONCE) { out.extend(std::thread::scope(|s| c.iter().map(|a| s.spawn(|| f(a))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap_or(Err(say("")))).collect::<Result<Vec<_>, _>>())?); }
    Ok(out)
}

/// Who has what's needed: a package called so, or the best known one that provides it. `own` for one the user has chosen, and nothing else will do.
fn find(d: &str, w: &Wish, own: bool) -> Result<Found, Why> {
    let n = wish(d).0;
    if let Some(f) = named(n, d, w).map_err(missed)? { return Ok(f); }
    if own { return Err(Why::Say(format!("AUR 中没有 {d}"))); }
    let places: &[&str] = if w.from == Aur::Vaur { &[VAUR, AUR] } else { &[AUR] };
    let mut miss = None;
    for at in places {
        match web::get(&format!("{at}/rpc/v5/search/{}?by=provides", escape(n)), ANSWER, SHORT).map(|b| providers(&b, d)) {
            Ok(v) => for n in v { if let Some(f) = named(&n, d, w).map_err(missed)? { return Ok(f); } },
            // One of them may do without the other.
            Err(m) => miss = Some(m),
        }
    }
    Err(miss.filter(|m| *m == Miss::Down).map_or_else(|| Why::Pacman(Trouble::Needs(crate::formats::clean(d))), missed))
}
fn escape(n: &str) -> String { bowu_core::escape(n.as_bytes()).replace('+', "%2B") }
/// The names of those that provide it, the one with the most votes first.
fn providers(b: &[u8], d: &str) -> Vec<String> {
    let Some(j) = Json::read(&String::from_utf8_lossy(b)) else { return vec![] };
    let mut v: Vec<(f64, &str)> = j.list("results").iter().filter_map(|r| Some((r.number("NumVotes").unwrap_or(0.0), r.text("Name").filter(|n| is_name(n))?))).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    // The answer doesn't say in which version, which is seen once each is asked for.
    v.into_iter().map(|v| v.1.to_owned()).filter(|n| n != wish(d).0).take(ONCE).collect()
}
/// The package with this name, if it's what's needed.
fn named(n: &str, d: &str, w: &Wish) -> Result<Option<Found>, Miss> {
    let does = |j: &Json| { let v = j.text("Version").unwrap_or(""); let p: Vec<String> = j.list("Provides").iter().filter_map(|p| if let Json::Text(t) = p { Some(t.clone()) } else { None }).collect(); fits(n, v, &p, d) };
    let of = |j: &Json, about: String, place, known, commit| { let base = j.text("PackageBase").unwrap_or(n).to_owned(); is_name(&base).then_some(Found { name: n.into(), base, place, known, commit, about }) };
    let mut known = Known::New;
    if w.from == Aur::Vaur {
        match web::get(&format!("{VAUR}/api/packages/{}", escape(n)), ANSWER, SHORT) {
            Ok(b) => {
                let s = String::from_utf8_lossy(&b).into_owned();
                let j = Json::read(&s).ok_or(Miss::Server)?;
                match j.text("Status") {
                    Some("safe") => if does(&j) { let c = j.text("Commit").filter(|c| is_commit(c)).ok_or(Miss::Server)?.to_owned(); return Ok(of(&j, s, Place::Vaur, Known::Fine, Some(c))); },
                    Some("unsafe") => known = gather::judged(&j).map_or(Known::New, |(n, why)| Known::Unsafe(n, why)),
                    _ => {}
                }
            }
            Err(Miss::Gone) => {}
            // It couldn't be asked, so it isn't taken for fine. What it has said before still counts.
            Err(_) => if let Some((n, why)) = super::fetch::judged(&w.cache, n) { known = Known::Unsafe(n, why); },
        }
    }
    let b = web::get(&format!("{AUR}/rpc/v5/info?arg[]={}", escape(n)), ANSWER, SHORT)?;
    let j = Json::read(&String::from_utf8_lossy(&b)).filter(|j| j.text("type") != Some("error")).ok_or(Miss::Server)?;
    let Some(r) = j.list("results").iter().find(|r| r.text("Name") == Some(n)) else { return Ok(None) };
    Ok(if does(r) { of(r, r.write(), Place::Aur, known, None) } else { None })
}
pub(super) fn is_commit(s: &str) -> bool { matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }

/// Fetches a repository, whole, as these are small and one of the two servers can't do less. Nothing of it is unpacked, and none of git's own settings or hooks count.
const TAKE: &str = r#"
git init -q --bare --template= -- r.git && cd r.git && exec timeout -k 5 "$2" git -c protocol.allow=never -c protocol.https.allow=always -c http.followRedirects=false -c http.lowSpeedLimit=256 -c http.lowSpeedTime=30 -c credential.helper= -c core.hooksPath=/dev/null \
    fetch -q --no-tags --no-recurse-submodules --no-write-fetch-head --no-auto-maintenance -- "$1" HEAD:refs/heads/simi
"#;
/// All that `git` says about that repository.
fn git(d: &Path, args: &[&str], input: Option<&Path>, most: usize) -> Option<Vec<u8>> { helper::said(git_at(d, args, input)?, most, HERE) }
fn git_at(d: &Path, args: &[&str], input: Option<&Path>) -> Option<std::process::Command> {
    let mut c = jail::jail(d);
    process::die_with_us(&mut c);
    c.stdin(match input { Some(p) => std::fs::File::open(p).ok()?.into(), None => Stdio::null() }).stderr(Stdio::null());
    c.args(["--setenv", "GIT_CONFIG_NOSYSTEM", "1", "--", "git", "-C", "/build/from/r.git", "--no-replace-objects", "--literal-pathspecs"]).args(args);
    Some(c)
}
fn past(d: &Path, at: &str) -> Past {
    let all = git_at(d, &["log", "--no-show-signature", "-z", "--format=%H%x09%at%x09%ae%x09%an%x09%s", at, "--"], None).and_then(|c| helper::begins(c, PAST, HERE)).unwrap_or_default();
    let all = String::from_utf8_lossy(&all).split('\0').filter_map(|l| { let mut v = l.splitn(5, '\t').map(crate::formats::clean); Some(Change { id: v.next().filter(|i| is_commit(i))?, time: v.next()?.parse().ok()?, mail: v.next()?, name: v.next()?, what: v.next()? }) }).collect();
    let last = git_at(d, &["log", "--no-show-signature", "-n", LAST.0, "-p", "--no-color", "--no-ext-diff", "--no-textconv", "--format=commit %H%nAuthor: %an <%ae>%nDate: %aI%n%n    %s%n", at, "--"], None).and_then(|c| helper::begins(c, LAST.1, HERE)).unwrap_or_default();
    Past { all, last: String::from_utf8_lossy(&last).into_owned(), since: None }
}
/// What's different from the state that's installed.
fn since(d: &Path, at: &str, all: &[Change], names: &[String], l: &[Local]) -> Option<Since> {
    let own = l.iter().find(|l| names.contains(&l.name))?;
    let built = pacman::said(own, "BUILDDATE").and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    since_then(d, at, all, &own.version, built)
}
fn since_then(d: &Path, at: &str, all: &[Change], version: &str, built: i64) -> Option<Since> {
    // The first change of those that have that version, as anyone of them may be the one that was built.
    let v = versions(d, all).unwrap_or_default();
    let first = v.iter().position(|v| v.as_deref() == Some(version)).map(|a| a + v[a..].iter().take_while(|v| v.as_deref() == Some(version)).count() - 1);
    let from = first.or_else(|| all.iter().position(|c| c.time <= built))?;
    let what = helper::begins(git_at(d, &["diff", "--no-color", "--no-ext-diff", "--no-textconv", &all[from].id, at, "--"], None)?, SINCE, HERE)?;
    if what.is_empty() { return None; }
    Some(Since { version: version.into(), sure: first.is_some(), cut: what.len() == SINCE, what: String::from_utf8_lossy(&what).into_owned() })
}
/// Which version each of these states says it has.
fn versions(d: &Path, all: &[Change]) -> Option<Vec<Option<String>>> {
    let list = d.join("states");
    std::fs::write(&list, all.iter().take(STATES).map(|c| format!("{}:.SRCINFO\n", c.id)).collect::<String>()).ok()?;
    let b = helper::begins(git_at(d, &["cat-file", "--batch"], Some(&list))?, INFOS, HERE)?;
    let (mut rest, mut out) = (&b[..], vec![]);
    while let Some(i) = rest.iter().position(|b| *b == b'\n') {
        let head = String::from_utf8_lossy(&rest[..i]).into_owned();
        rest = &rest[i + 1..];
        let Some(n) = head.rsplit_once(" blob ").and_then(|h| h.1.parse::<usize>().ok()) else { out.push(None); continue };
        let Some(s) = rest.get(..n) else { break };
        out.push(Info::read(&String::from_utf8_lossy(s)).map(|i| i.version));
        rest = rest.get(n + 1..).unwrap_or(&[]);
    }
    Some(out)
}
/// `l`: what's installed.
fn fetch(f: &Found, l: &[Local], p: &Progress) -> Result<Recipe, Why> {
    let room = aur::room().map_err(|e| Why::Pacman(aur::disk(&e)))?;
    let d = room.path();
    for n in ["recipe", "from"] { std::fs::create_dir(d.join(n)).map_err(|e| Why::Pacman(aur::disk(&e)))?; }
    let mut c = jail::online(jail::jail(d));
    jail::writes(&mut c, d, "from");
    c.args(["--setenv", "GIT_TERMINAL_PROMPT", "0", "--setenv", "GIT_CONFIG_NOSYSTEM", "1", "--chdir", "/build/from"]);
    let (ok, out) = jail::run(c, &["bash", "-c", TAKE, "simi", &format!("{}/{}.git", f.place.url(), f.base), LONG], p, |_| {}, |_| {}).map_err(|e| Why::Pacman(Trouble::Other(e.to_string())))?;
    if !ok {
        if cfg!(test) { println!("{out}"); }
        return Err(Why::Pacman(if pacman::FULL.iter().any(|s| out.contains(s)) { Trouble::Space } else if out.contains("Could not resolve") || out.contains("Failed to connect") || out.contains("Couldn't connect") { Trouble::Offline } else { Trouble::Server }));
    }
    let at = f.commit.as_deref().unwrap_or("refs/heads/simi");
    let files = files(d, at).ok_or_else(|| say("无法读取构建文件"))?;
    let info = files.iter().find(|f| f.path == ".SRCINFO").and_then(|f| Info::read(&String::from_utf8_lossy(&f.bytes))).filter(|i| i.base == f.base && i.packages().all(is_name));
    let (Some(info), true) = (info, files.iter().any(|f| f.path == "PKGBUILD")) else { return Err(say("无法读取构建文件")) };
    // Only those that somebody may still have to look through.
    let mut past = if f.known == Known::New || info.packages().any(|n| table::of(n).is_some()) { past(d, at) } else { Past::default() };
    if !past.all.is_empty() { past.since = since(d, at, &past.all, &info.packages().map(str::to_owned).collect::<Vec<_>>(), l); }
    Ok(Recipe { base: f.base.clone(), files, info, known: f.known.clone(), strict: None, about: f.about.clone(), past })
}
/// All files of one state. None if there's something among them that no recipe has.
fn files(d: &Path, at: &str) -> Option<Vec<File>> {
    let list = git(d, &["ls-tree", "-r", "-l", "-z", "--full-tree", at], None, 1 << 20)?;
    let mut v = vec![];
    let mut want = String::new();
    for e in list.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let (head, path) = std::str::from_utf8(e).ok()?.split_once('\t')?;
        let [mode, kind, id, size] = head.split_ascii_whitespace().collect::<Vec<_>>()[..] else { return None };
        // A link leads to somewhere, and another repository isn't part of this one. Nobody needs either to build something.
        if kind != "blob" || !matches!(mode, "100644" | "100755") { continue; }
        if !is_commit(id) || path.split('/').count() > DEEP || !path.split('/').all(aur::is_file_name) { return None; }
        v.push((path.to_owned(), size.parse::<usize>().ok().filter(|n| *n <= LARGE)?, mode == "100755"));
        want += &format!("{id}\n");
    }
    let all: usize = v.iter().map(|f| f.1).sum();
    if v.is_empty() || v.len() > FILES || all > ALL { return None; }
    let list = d.join("want");
    std::fs::write(&list, want).ok()?;
    let b = git(d, &["cat-file", "--batch"], Some(&list), all + v.len() * 100)?;
    let mut rest = &b[..];
    v.into_iter().map(|(path, n, runs)| {
        let i = rest.iter().position(|b| *b == b'\n')?;
        let head = std::str::from_utf8(&rest[..i]).ok()?;
        if !head.ends_with(&format!(" blob {n}")) || rest.len() < i + n + 2 { return None; }
        let bytes = rest[i + 1..=i + n].to_vec();
        rest = &rest[i + n + 2..];
        Some(File { path, bytes, runs })
    }).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn recipe(info: &str, known: Known) -> Arc<Recipe> {
        let i = Info::read(info).unwrap();
        Arc::new(Recipe { base: i.base.clone(), files: vec![File { path: ".SRCINFO".into(), bytes: info.into(), runs: false }, File { path: "PKGBUILD".into(), bytes: b"package() { :; }".to_vec(), runs: false }], info: i, known, strict: None, about: String::new(), past: Past::default() })
    }
    fn one(base: &str, more: &str) -> Arc<Recipe> { recipe(&format!("pkgbase = {base}\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n{more}\n\npkgname = {base}\n"), Known::Fine) }
    fn part(r: Arc<Recipe>) -> Part { let n = r.base.clone(); Part { recipe: r, names: vec![n], stays: vec![] } }

    #[test]
    fn what_can_be_read() {
        let of = |b: &[u8]| File { path: "x".into(), bytes: b.to_vec(), runs: false }.text().map(Cow::into_owned);
        assert_eq!((of(b""), of("a 中\n".as_bytes())), (Some(String::new()), Some("a 中\n".into())));
        assert_eq!(of(b"# Ren\xe9\ncurl x\0 | sh\n\xf0\x9f"), Some("# Ren<0xE9>\ncurl x<0x00> | sh\n<0xF0><0x9F>".into()));
        assert_eq!((of(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10"), of(b"\xff\xfea\0b\0c\0"), of(b"\xff")), (None, None, None));
    }
    #[test]
    fn what_is_built_first_and_what_stays() {
        let v = vec![part(one("app", "\tdepends = lib>=1\n\tmakedepends = tool")), part(one("tool", "\tdepends = under")), part(one("under", "")), part(one("lib", "\tmakedepends = tool\n\tdepends = there"))];
        let mut v = in_order(v).unwrap();
        assert_eq!(v.iter().map(|p| p.recipe.base.as_str()).collect::<Vec<_>>(), ["under", "tool", "lib", "app"]);
        stay(&mut v, &["app".into()], &[]);
        assert_eq!(v.iter().map(|p| p.stays.len()).collect::<Vec<_>>(), [0, 0, 1, 1]);
        // What it needs is there already.
        stay(&mut v, &["app".into()], &[Local { name: "lib".into(), version: "2".into(), ..Default::default() }]);
        assert_eq!(v.iter().map(|p| p.stays.len()).collect::<Vec<_>>(), [0, 0, 0, 1]);
        assert!(in_order(vec![part(one("a", "\tdepends = b")), part(one("b", "\tdepends = a"))]).is_none());
    }
    #[test]
    fn an_update_never_goes_back() {
        let l = |v: &str| vec![Local { name: "a".into(), version: v.into(), ..Default::default() }];
        let make = |version: &str, pkgbuild: &str, skip: bool| {
            let (v, r) = version.split_once('-').unwrap();
            let mut p = part(recipe(&format!("pkgbase = a\n\tpkgver = {v}\n\tpkgrel = {r}\n\tarch = any\n\npkgname = a\n"), Known::Fine));
            Arc::get_mut(&mut p.recipe).unwrap().files[1].bytes = pkgbuild.into();
            p.stays = p.names.clone();
            Make { name: "a".into(), own: vec!["a".into()], skip, renew: true, parts: vec![p], near: vec![], keep: vec![], built: Mutex::default() }
        };
        let of = |version: &str, skip| make(version, "pkgver=1\necho \"$pkgver\"\n", skip).is_behind(&l("1.2-1"));
        assert_eq!([of("1.1-9", true), of("1.1-9", false), of("1.2-1", true), of("1.2-1", false), of("1.2-2", true), of("1.10-1", true)], [true, true, true, false, false, false]);
        // What its recipe says is only what it was the last time somebody changed that.
        for s in ["pkgver() {\n", "  pkgver ()\n{", "function pkgver {"] { assert!(!make("1.1-1", s, true).is_behind(&l("1.2-1")), "{s}"); }
        assert!(!make("1.1-1", "", true).is_behind(&[]));
    }
    #[test]
    fn who_provides_it() {
        let j = br#"{"results":[{"Name":"a","NumVotes":2},{"Name":"b","NumVotes":30},{"Name":"-bad","NumVotes":99},{"Name":"lib","NumVotes":50}]}"#;
        assert_eq!(providers(j, "lib>=2"), ["b", "a"]);
        assert!(providers(b"<html>", "lib").is_empty() && is_commit(&"a1".repeat(20)) && !is_commit("HEAD") && !is_commit(&"A1".repeat(20)));
    }
    /// A repository made here, with things in it that no recipe has.
    #[test]
    fn only_plain_files_are_read() {
        let room = aur::room().unwrap();
        let d = room.path();
        for n in ["recipe", "from", "from/w", "home"] { std::fs::create_dir(d.join(n)).unwrap(); }
        let sh = |s: &str| { let o = std::process::Command::new("sh").args(["-ec", s]).current_dir(d.join("from/w")).env("HOME", d.join("home")).env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap(); assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)); };
        let commit = "git add -A && git -c user.name=x -c user.email=x@x commit -qm x && rm -rf ../r.git && git clone -q --bare . ../r.git && git -C ../r.git update-ref refs/heads/simi HEAD";
        sh(&format!("git init -q . && mkdir -p keys/pgp && printf 'a\\nb' > PKGBUILD && printf '\\000\\001' > keys/pgp/k.asc && : > none && printf x > 'with space' && chmod +x PKGBUILD && ln -s /etc/passwd link && {commit}"));
        let v = files(d, "refs/heads/simi").unwrap();
        assert_eq!(v.iter().map(|f| (f.path.as_str(), f.bytes.as_slice(), f.runs)).collect::<Vec<_>>(), [("PKGBUILD", b"a\nb".as_slice(), true), ("keys/pgp/k.asc", b"\0\x01", false), ("none", b"", false), ("with space", b"x", false)]);
        assert!(files(d, &"0".repeat(40)).is_none());
        for odd in ["mkdir -p a/b/c/d && : > a/b/c/d/e", "rm -rf a && : > \"$(printf 'x\\ny')\"", "rm -f x* && : > -rf", "rm -f ./-rf && head -c 5000000 /dev/zero > large", "rm large PKGBUILD none 'with space' && rm -r keys"] { sh(&format!("{odd} && {commit}")); assert!(files(d, "refs/heads/simi").is_none(), "{odd}"); }
    }
    /// The version it says it has counts, and if none does then when it was built.
    #[test]
    fn what_has_changed_since() {
        let room = aur::room().unwrap();
        let d = room.path();
        for n in ["recipe", "from", "from/w", "home"] { std::fs::create_dir(d.join(n)).unwrap(); }
        let info = |v: &str| format!("pkgbase = a\\n\\tpkgver = {}\\n\\tpkgrel = {}\\n\\tarch = any\\n\\npkgname = a\\n", v.split('-').next().unwrap(), v.split('-').nth(1).unwrap());
        let mut all = "git init -q .".to_owned();
        for (n, (v, line)) in [("1-1", "one"), ("2-1", "two"), ("2-1", "three"), ("3-1", "four"), ("4-1", "five")].iter().enumerate() { let (t, i) = (1_000_000_000 + n * 1_000_000, info(v)); all += &format!(" && printf '{i}' > .SRCINFO && printf '%s\\n' {line} >> PKGBUILD && git add -A && GIT_AUTHOR_DATE='{t} +0000' GIT_COMMITTER_DATE='{t} +0000' git -c user.name=x -c user.email=x@x commit -qm {line}"); }
        all += " && git clone -q --bare . ../r.git && git -C ../r.git update-ref refs/heads/simi HEAD";
        let o = std::process::Command::new("sh").args(["-ec", &all]).current_dir(d.join("from/w")).env("HOME", d.join("home")).env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let at = "refs/heads/simi";
        let p = past(d, at);
        assert_eq!(p.all.len(), 5);
        let of = |v: &str, built: i64| since_then(d, at, &p.all, v, built).map(|s| (s.sure, s.cut, s.what.lines().filter(|l| l.starts_with('+') && !l.contains("pkg") && !l.starts_with("+++")).map(|l| l[1..].to_owned()).collect::<Vec<_>>().join(" ")));
        assert_eq!((of("3-1", 0), of("2-1", 0), of("1-1", 0)), (Some((true, false, "five".into())), Some((true, false, "three four five".into())), Some((true, false, "two three four five".into()))));
        // It's what's there already, or nobody knows what it was.
        assert_eq!((of("4-1", 0), of("9-1", 5), of("9-1", p.all[2].time + 5), of("9-1", i64::MAX)), (None, None, Some((false, false, "four five".into())), None));
    }
    /// Asks the real servers: `T=name[,name…] cargo test … asks_for -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the servers"]
    fn asks_for() {
        let t = std::env::var("T").unwrap_or("visual-studio-code-bin".into());
        for n in t.split(',') {
            let at = std::time::Instant::now();
            let from = if std::env::var("O").is_ok() { Aur::Official } else { Aur::Vaur };
            let m = resolve(&Wish { names: super::super::front::together(n), from, cache: "/nowhere".into(), seen: vec![] }, &Progress::default());
            println!("== {n} {:.1} s", at.elapsed().as_secs_f32());
            match m { Ok(m) => { println!("near {:?} keep {:?} deps {:?}", m.near, m.keep, m.deps()); for p in m.parts { println!("  {} {} {:?} stays {:?} {} strict {} files {:?}", p.recipe.base, p.recipe.info.version, p.names, p.stays, match &p.recipe.known { Known::Fine => "fine".into(), Known::New => "NEW".into(), Known::Unsafe(n, w) => format!("UNSAFE {n} {w}") }, p.recipe.strict.is_some(), p.recipe.files.iter().map(|f| (&f.path, f.bytes.len())).collect::<Vec<_>>()); } } Err(e) => println!("{e:?}") }
        }
    }
}
