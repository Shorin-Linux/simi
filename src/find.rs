//! Which package takes the place of a deb or an rpm. Rather none than one that's only called the same.

use std::sync::{Arc, Mutex};

use bowu_core::process::TempDir;

use crate::aur::{self, Allowed, Built, Listed, Place, Recipe};
use crate::formats::Facts;
use crate::makers::{maker, maker_by};
use crate::pacman::{self, Local, Plan, There, Trouble};
use crate::table::{self, Row};
use crate::web::Miss;

#[derive(Clone, Debug)]
pub struct Offer {
    /** What people call it, if the table says. */ pub title: Option<String>,
    pub name: String, pub version: String, /** The repository's name, VAUR or AUR. */ pub from: String,
    /** What to ask the repositories for, each `repo/name`: the program itself, or what building it takes. */ pub targets: Vec<String>,
    /** What pacman makes of that. */ pub plan: Plan,
    /** To build. */ pub recipes: Vec<Recipe>, pub row: Option<Row>, pub makers: Vec<String>,
    /** Of the program's own packages, those a repository has. Building the others comes first. */ pub near: Vec<String>,
    /** Why it can't be installed, although it's the right one. */ pub but: Option<Trouble>, /** It's there, but not all of it. */ pub again: bool,
    /** What has been built so far, one for each recipe, for when it can't be installed right away. */ pub built: Arc<Mutex<Vec<(TempDir, Vec<Built>)>>>,
}
impl Offer { pub fn allowed(&self) -> Allowed<'_> { match &self.row { Some(r) => Allowed::Row(r), None => Allowed::Makers(&self.makers) } }
    /// What comes with it: what it needs itself first, then the rest, also what's only there for building.
    pub fn brings(&self) -> Vec<String> {
        let own: Vec<String> = self.recipes.iter().flat_map(|r| r.info.needs(&r.names)).map(|d| crate::versions::wish(&d).0.to_owned()).collect();
        let mut v: Vec<String> = self.plan.items.iter().rev().map(|i| i.name.clone()).filter(|n| *n != self.name && !self.near.contains(n)).collect();
        v.sort_by_key(|n| own.iter().position(|o| o == n).unwrap_or(own.len()));
        v
    }
}

#[derive(Debug)]
pub enum Answer { Offer(Box<Offer>), /** It's installed. */ Have { title: Option<String>, name: String, version: String }, None, /** Nobody could be asked. */ Offline, /** Nobody who'd know gave an answer. */ Server }

/// What's known about a file without asking anybody.
pub struct Case { row: Option<Row>, makers: Vec<String>, names: Vec<String>, /** Installed already. */ pub local: Option<Local> }
/// Quickly. The answer as well, if that's all it takes.
pub fn begin(f: &Facts, locals: &[Local]) -> (Case, Option<Answer>) {
    let row = table::find(&f.name);
    let (makers, names) = if row.is_none() && crate::check::is_name(&f.name) { (makers(f), alike(&f.name)) } else { (vec![], vec![]) };
    let local = match &row { Some(r) => r.packages.iter().find_map(|p| locals.iter().find(|l| l.name == p[0])), None => names.iter().find_map(|n| locals.iter().find(|l| l.name == *n && is_by(&l.url, &makers))) }.cloned();
    let c = Case { row, makers, names, local };
    let a = match &c.local { Some(l) => pacman::is_whole(&l.name).then(|| c.have(l)), None => (c.row.is_none() && c.makers.is_empty()).then_some(Answer::None) };
    (c, a)
}
impl Case {
    fn have(&self, l: &Local) -> Answer { Answer::Have { title: self.row.as_ref().map(|r| r.title.clone()), name: l.name.clone(), version: l.version.clone() } }
    /// Asks the repositories, then the servers. What's installed isn't whole then.
    pub fn find(&self, locals: &[Local]) -> Answer {
        let a = match &self.row { Some(r) => by_table(r.clone(), locals), None => by_name(&self.names, &self.makers, locals) };
        // There's nothing to put it right with.
        if let (Answer::None, Some(l)) = (&a, &self.local) { self.have(l) } else { a }
    }
}

/// Packages with the right name and address, but years older than what's downloaded.
const AGED: [&str; 1] = ["utools"];
/// Arch's own, which are as their makers want them, or changed by people who are trusted with everything else as well. What somebody else's was built from doesn't show.
const OFFICIAL: [&str; 6] = ["core", "extra", "multilib", "core-testing", "extra-testing", "multilib-testing"];

fn by_name(names: &[String], makers: &[String], locals: &[Local]) -> Answer {
    let names: Vec<String> = names.iter().filter(|n| !AGED.contains(&n.as_str())).cloned().collect();
    let names = names.as_slice();
    if names.is_empty() { return Answer::None; }
    let there: Vec<There> = pacman::there(names).into_iter().filter(|t| OFFICIAL.contains(&t.repo.as_str())).collect();
    if let Some(t) = same(names, makers, &there) { return from_repo(None, &[t], locals); }
    // Whether it's only that one: the AUR would answer then.
    let nobody = |m| if m == Miss::Down && aur::ask(Place::Aur, &names[..1]) == Err(Miss::Down) { Answer::Offline } else { Answer::Server };
    let l = match aur::ask(Place::Vaur, names) { Ok(l) => l, Err(m) => return nobody(m) };
    for n in names {
        let Some(l) = l.iter().find(|l| l.name == *n && is_by(&l.url, makers)) else { continue };
        match aur::fetch(Place::Vaur, l, vec![n.clone()], &Allowed::Makers(makers)) {
            Ok(Some(r)) => if let Some(o) = to_build(None, n, vec![r], vec![], makers, locals) { return o; },
            Ok(None) => {}
            Err(m) => return nobody(m),
        }
    }
    Answer::None
}

/// Whose it is, by all it says about itself.
pub fn makers(f: &Facts) -> Vec<String> {
    let mut v: Vec<String> = maker(&f.url).into_iter().chain(f.by.iter().filter_map(|b| maker_by(b))).collect();
    v.dedup();
    v
}
fn is_by(url: &str, makers: &[String]) -> bool { maker(url).is_some_and(|m| makers.contains(&m)) }

/// The same name as others would write it, the most alike first.
pub fn alike(name: &str) -> Vec<String> {
    const ENDS: [&str; 6] = ["-bin", "-stable", "-desktop", "-client", "-app", "-official"];
    let name = name.to_ascii_lowercase();
    let mut roots = vec![name.clone()];
    while let Some(r) = ENDS.iter().find_map(|e| roots.last()?.strip_suffix(e)).filter(|r| r.len() > 1).map(str::to_owned) { roots.push(r); }
    let mut v: Vec<String> = vec![];
    let mut add = |s: String| if !v.contains(&s) { v.push(s) };
    for r in &roots { add(r.clone()); add(format!("{r}-bin")); }
    for r in &roots { for e in ["-desktop", "-stable", "-desktop-bin", "-stable-bin"] { if !ENDS.iter().any(|x| r.ends_with(x)) { add(format!("{r}{e}")); } } }
    v
}
/// The first of these names that's by the same people.
pub fn same<'a>(names: &[String], makers: &[String], there: &'a [There]) -> Option<&'a There> { names.iter().find_map(|n| there.iter().find(|t| t.name == *n && is_by(&t.url, makers))) }

fn by_table(mut r: Row, locals: &[Local]) -> Answer {
    // If one is there, that one again and not another it can't be together with.
    if let Some(l) = r.packages.iter().find_map(|p| locals.iter().find(|l| l.name == p[0])) { r.packages.retain(|p| p[0] == l.name); }
    let names: Vec<String> = r.packages.iter().flatten().cloned().collect();
    let there = pacman::there(&names);
    let at = |n: &String| there.iter().find(|t| t.name == *n);
    if let Some(t) = r.packages.iter().find_map(|p| p.iter().map(at).collect::<Option<Vec<_>>>()) { return from_repo(Some(&r), &t, locals); }
    if r.hosts.is_empty() { return Answer::None; }
    let far: Vec<String> = names.iter().filter(|n| at(n).is_none()).cloned().collect();
    let (mut down, mut up, mut lacks) = (false, false, false);
    for place in [Place::Vaur, Place::Aur] {
        let l = match aur::ask(place, &far) { Ok(l) => l, Err(m) => { down = true; up |= m != Miss::Down; continue; } };
        up = true;
        for p in &r.packages {
            match recipes(place, p, &l, &there, &Allowed::Row(&r)) {
                Ok(Some((v, near))) => match to_build(Some(&r), &p[0], v, near, &[], locals) { Some(o) => return o, None => lacks = true },
                Ok(None) => {}
                Err(_) => down = true,
            }
        }
        // What the repositories don't have is missing for the original as well.
        if lacks { return Answer::None; }
    }
    if !down { Answer::None } else if up { Answer::Server } else { Answer::Offline }
}
/// What to build for these packages, and which of them a repository has.
type Parts = (Vec<Recipe>, Vec<String>);
fn recipes(place: Place, p: &[String], l: &[Listed], there: &[There], allowed: &Allowed) -> Result<Option<Parts>, Miss> {
    let (mut bases, mut near): (Vec<(&Listed, Vec<String>)>, _) = (vec![], vec![]);
    for n in p {
        if let Some(t) = there.iter().find(|t| t.name == *n) { near.push(format!("{}/{}", t.repo, t.name)); continue; }
        let Some(f) = l.iter().find(|l| l.name == *n) else { if cfg!(test) { println!("  {} 没有 {n}", place.name()); } return Ok(None) };
        match bases.iter_mut().find(|b| b.0.base == f.base) { Some(b) => b.1.push(n.clone()), None => bases.push((f, vec![n.clone()])) }
    }
    let got: Vec<_> = std::thread::scope(|s| bases.into_iter().map(|(l, names)| s.spawn(move || aur::fetch(place, l, names, allowed))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap_or(Err(Miss::Down))).collect());
    let mut out = vec![];
    for r in got { let Some(r) = r? else { return Ok(None) }; out.push(r); }
    Ok(Some((out, near)))
}

fn from_repo(r: Option<&Row>, t: &[&There], locals: &[Local]) -> Answer {
    let targets: Vec<String> = t.iter().map(|t| format!("{}/{}", t.repo, t.name)).collect();
    let mut o = Offer { title: r.map(|r| r.title.clone()), name: t[0].name.clone(), version: t[0].version.clone(), from: t[0].repo.clone(), plan: Plan::default(), recipes: vec![], row: r.cloned(), makers: vec![], near: vec![], but: None, again: locals.iter().any(|l| l.name == t[0].name), built: Arc::default(), targets };
    let asked: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
    match pacman::plan(&o.targets, locals) { Ok(p) => { o.but = but(&p, &asked, locals); o.plan = p; } Err(e) => o.but = Some(e) }
    Answer::Offer(Box::new(o))
}
/// One of Arch's own packages.
pub fn tool(name: &str) -> Answer {
    let there = pacman::there(&[name.to_owned()]);
    there.iter().find(|t| t.name == name && OFFICIAL.contains(&t.repo.as_str())).map_or(Answer::None, |t| from_repo(None, &[t], &pacman::locals()))
}
/// What stands in the way of a plan.
pub fn but(p: &Plan, asked: &[&str], locals: &[Local]) -> Option<Trouble> {
    if !p.conflicts.is_empty() { return Some(Trouble::Conflict(p.conflicts.clone())); }
    (!p.old.is_empty() || !pacman::updates(p, asked, locals).is_empty()).then_some(Trouble::Old)
}

/// None if what it needs isn't in the repositories.
fn to_build(r: Option<&Row>, main: &str, recipes: Vec<Recipe>, near: Vec<String>, makers: &[String], locals: &[Local]) -> Option<Answer> {
    let new: Vec<Local> = recipes.iter().flat_map(|r| r.names.iter().map(|n| r.info.as_local(n))).collect();
    let mut needs: Vec<String> = recipes.iter().flat_map(|r| r.info.needs(&r.names)).collect();
    needs.push("base-devel".into());
    let mut needs = pacman::missing(&needs, locals);
    needs.retain(|d| !new.iter().any(|n| crate::versions::fits(&n.name, &n.version, &n.provides, d)));
    needs.extend(near.iter().cloned());
    let first = recipes.iter().find(|r| r.names.iter().any(|n| n == main))?;
    let mut o = Offer { title: r.map(|r| r.title.clone()), name: main.into(), version: first.info.version.clone(), from: first.place.name().into(), targets: vec![], plan: Plan::default(), recipes: vec![], row: r.cloned(), makers: makers.to_vec(), near: near.iter().filter_map(|n| Some(n.split_once('/')?.1.to_owned())).collect(), but: None, again: locals.iter().any(|l| l.name == main), built: Arc::default() };
    let hit = pacman::conflicts(&new, locals);
    if !hit.is_empty() { o.but = Some(Trouble::Conflict(hit)); }
    if !needs.is_empty() {
        match pacman::plan(&needs, locals) {
            Ok(p) => { if o.but.is_none() { o.but = but(&p, &[], locals); } o.targets = p.items.iter().map(|i| format!("{}/{}", i.repo, i.name)).collect(); o.plan = p; }
            Err(Trouble::Needs(n)) => { if cfg!(test) { println!("  {} {main}: 软件源里没有 {n}", first.place.name()); } return None; }
            Err(e) => o.but = Some(e),
        }
    }
    o.recipes = recipes;
    Some(Answer::Offer(Box::new(o)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::Kind;

    /// What the vendors' files and the repositories really said in December 2026: a deb's name, homepage and maintainer, then each package's name and URL.
    fn matched(deb: [&str; 3], there: &[[&str; 2]]) -> Option<String> {
        let f = Facts { kind: Kind::Deb, name: deb[0].into(), url: deb[1].into(), by: vec![deb[2].into()], ..Default::default() };
        let t: Vec<There> = there.iter().map(|t| There { repo: "extra".into(), name: t[0].into(), url: t[1].into(), ..Default::default() }).collect();
        same(&alike(&f.name), &makers(&f), &t).map(|t| t.name.clone())
    }
    #[test]
    fn the_same_program() {
        assert_eq!(matched(["obsidian", "https://obsidian.md", "Dynalist Inc. <hello@obsidian.md>"], &[["obsidian", "https://obsidian.md"]]).as_deref(), Some("obsidian"));
        assert_eq!(matched(["vivaldi-stable", "https://vivaldi.com", "Vivaldi Package Composer <packager@vivaldi.com>"], &[["vivaldi", "https://vivaldi.com"]]).as_deref(), Some("vivaldi"));
        assert_eq!(matched(["rustdesk", "https://rustdesk.com", "rustdesk <info@rustdesk.com>"], &[["rustdesk", "https://www.rustdesk.com/"]]).as_deref(), Some("rustdesk"));
        assert_eq!(matched(["wezterm", "https://wezfurlong.org/wezterm/", "Wez Furlong <wez@wezfurlong.org>"], &[["wezterm", "https://wezfurlong.org/wezterm/"]]).as_deref(), Some("wezterm"));
        assert_eq!(matched(["foo", "https://github.com/Owner/Foo", "a <a@gmail.com>"], &[["foo-desktop", "https://github.com/owner/foo"]]).as_deref(), Some("foo-desktop"));
    }
    #[test]
    fn only_the_name_is_the_same() {
        // extra/code is built from the open source and lacks Microsoft's half.
        assert_eq!(matched(["code", "https://code.visualstudio.com/", "Microsoft Corporation <vscode-linux@microsoft.com>"], &[["code", "https://github.com/microsoft/vscode"]]), None);
        // The AUR's `wechat` was somebody else's, and `google-chrome-stable` once held malware.
        assert_eq!(matched(["wechat", "", "WeChat Team <>"], &[["wechat", "https://github.com/someone/wechat"]]), None);
        assert_eq!(matched(["google-chrome-stable", "", "Chrome Linux Team <chromium-dev@chromium.org>"], &[["google-chrome-stable", "https://www.google.com/chrome"]]), None);
        // Shared sites say nothing, nor does a mail address anyone can have.
        assert_eq!(matched(["foo", "https://github.com/one/foo", ""], &[["foo", "https://github.com/two/foo"]]), None);
        assert_eq!(matched(["foo", "https://github.com/one", ""], &[["foo", "https://github.com/one/foo"]]), None);
        assert_eq!(matched(["foo", "", "a <a@qq.com>"], &[["foo", "https://im.qq.com/foo"]]), None);
        assert_eq!(matched(["foo", "", ""], &[["foo", ""]]), None);
        // The vendor alone isn't enough either.
        assert_eq!(matched(["obsidian-server", "https://obsidian.md", ""], &[["obsidian", "https://obsidian.md"]]), None);
    }
    #[test]
    fn whose_packages() {
        assert!(!OFFICIAL.contains(&"archlinuxcn"));
        assert!(matches!(by_name(&["utools".into()], &["u-tools.cn".into()], &[]), Answer::None));
    }
    #[test]
    fn traps_are_in_the_table() {
        for (deb, first) in [("code", "visual-studio-code-bin"), ("wechat", "wechat-bin"), ("google-chrome-stable", "google-chrome"), ("bytedance-feishu-stable", "feishu-bin"), ("steam-launcher", "steam"), ("com.alibabainc.dingtalk", "dingtalk-bin")] { assert_eq!(table::find(deb).unwrap().packages[0][0], first, "{deb}"); }
    }
    #[test]
    fn names_alike() {
        let v = alike("Foo-stable");
        assert_eq!(v[..4], ["foo-stable", "foo-stable-bin", "foo", "foo-bin"]);
        assert!(v.contains(&"foo-desktop".to_string()) && !v.iter().any(|n| n.contains("stable-desktop")));
        assert_eq!(alike("-bin")[0], "-bin");
    }

    /// Every row as it is right now, `SIMI_ROWS` for only those with this in them. Says what doesn't work any more, which is no mistake of the program.
    #[test]
    #[ignore = "asks the servers and pacman"]
    fn table() {
        let only = std::env::var("SIMI_ROWS").unwrap_or_default();
        let rows: Vec<Row> = table::all().into_iter().filter(|r| only.is_empty() || format!("{r:?}").contains(&only)).collect();
        let own: Vec<&String> = rows.iter().flat_map(|r| r.packages.iter().flatten()).collect();
        let locals: Vec<Local> = pacman::locals().into_iter().filter(|l| !own.contains(&&l.name)).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let bad = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| while let Some(r) = rows.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let t = std::time::Instant::now();
            let a = by_table(r.clone(), &locals);
            let t = t.elapsed().as_secs_f32();
            let said = match &a { Answer::Offer(o) => format!("{} {} {}{}", o.from, o.name, o.version, o.but.as_ref().map_or(String::new(), |b| format!("  但是 {b:?}"))), a => format!("{a:?}") };
            // The way it goes when VAUR is down.
            let far: Vec<String> = r.packages.iter().flatten().cloned().collect();
            let there = pacman::there(&far);
            let aur = if matches!(&a, Answer::Offer(o) if !o.recipes.is_empty()) { match aur::ask(Place::Aur, &far) { Ok(l) => r.packages.iter().any(|p| matches!(recipes(Place::Aur, p, &l, &there, &Allowed::Row(r)), Ok(Some(_)))).to_string(), Err(e) => format!("{e:?}") } } else { "-".into() };
            let ok = matches!(&a, Answer::Offer(o) if o.but.is_none()) && aur != "false";
            if !ok { bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
            println!("{} {} | {said} | 直接从 AUR：{aur} | {t:.1} 秒", if ok { "好" } else { "坏" }, r.title);
        }); });
        println!("{} 行，{} 行有问题", rows.len(), bad.into_inner());
    }
    /// What's found for a deb without a row, `SIMI_NAMES` being its name and homepage: `foo=https://foo.com,bar=…`.
    #[test]
    #[ignore = "asks the servers and pacman"]
    fn names() {
        for (n, url) in std::env::var("SIMI_NAMES").expect("SIMI_NAMES").split(',').filter_map(|p| p.split_once('=')) {
            assert!(table::find(n).is_none(), "{n} 在表里");
            let f = Facts { kind: Kind::Deb, name: n.into(), url: url.into(), ..Default::default() };
            let a = by_name(&alike(n), &makers(&f), &[]);
            println!("{n}: {}", match &a { Answer::Offer(o) => format!("{} {} {}{}", o.from, o.name, o.version, o.but.as_ref().map_or(String::new(), |b| format!("  但是 {b:?}"))), a => format!("{a:?}") });
        }
    }
    /// Builds what isn't in a repository, for the rows with `SIMI_ROWS` in them, and installs nothing. What it takes to build has to be there.
    #[test]
    #[ignore = "downloads and builds a lot"]
    fn builds() {
        let only = std::env::var("SIMI_ROWS").expect("SIMI_ROWS");
        let locals = pacman::locals();
        for r in table::all().into_iter().filter(|r| only.split(',').any(|o| r.title == o)) {
            let t = std::time::Instant::now();
            let Answer::Offer(o) = by_table(r.clone(), &locals) else { println!("坏 {}: 没有", r.title); continue };
            for x in &o.recipes {
                let log = std::sync::Mutex::new(String::new());
                match aur::build(x, &o.allowed(), &Default::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); }) {
                    Ok((_d, b)) => println!("好 {}: {} | {:.0} 秒", r.title, b.iter().map(|b| format!("{} {} {} MiB", b.name, b.version, b.file.metadata().map_or(0, |m| m.len() >> 20))).collect::<Vec<_>>().join("、"), t.elapsed().as_secs_f32()),
                    Err(e) => { let l = log.into_inner().unwrap(); println!("坏 {}: {e:?}\n{}", r.title, l.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")); }
                }
            }
        }
    }
}
