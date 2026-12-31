//! Which package takes the place of a deb or an rpm. Rather none than one that's only called the same.

use std::sync::{Arc, Mutex};

use crate::aur::{self, Allowed, Listed, Place, Recipe};
use crate::flat;
use crate::formats::Facts;
use crate::makers::{maker, maker_by};
use crate::pacman::{self, Local, Plan, There, Trouble};
use crate::table::{self, Row};
use crate::web::Miss;

#[derive(Clone, Default, Debug)]
pub struct Offer {
    /** What people call it, if the table says. */ pub title: Option<String>,
    pub name: String, pub version: String, /** The repository's name, VAUR or AUR. */ pub from: String,
    /** What to ask the repositories for, each `repo/name`: the program itself, or what building it takes. */ pub targets: Vec<String>,
    /** What pacman makes of that. */ pub plan: Plan,
    /** To build. */ pub recipes: Vec<Recipe>, pub makers: Vec<String>,
    /** Of the program's own packages, those a repository has. Building the others comes first. */ pub near: Vec<String>,
    /** Why it can't be installed, although it's the right one. */ pub but: Option<Trouble>, /** It's there, but not all of it. */ pub again: bool,
    /** What has been built so far, one for each recipe, for when it can't be installed right away. */ pub built: Arc<Mutex<Vec<aur::Room>>>,
    /** From Flathub, and nothing of the above then. */ pub flat: Option<flat::Take>,
}
impl Offer {
    /// What pacman is asked for, as it's in the plan.
    pub fn wanted(&self) -> Vec<crate::check::Item> { self.plan.items.iter().filter(|i| self.targets.contains(&format!("{}/{}", i.repo, i.name))).cloned().collect() }
    /// All that building it takes from the repositories, as it's now.
    pub fn lacks(&self, locals: &[Local]) -> Result<Vec<crate::check::Item>, Trouble> {
        let near: Vec<String> = self.targets.iter().filter(|t| t.split_once('/').is_some_and(|t| self.near.iter().any(|n| n == t.1))).cloned().collect();
        let (_, needs, plan) = lacks(&self.recipes, &near, locals);
        let p = plan?;
        if !needs.is_empty() && let Some(t) = but(&p, &[], locals) { return Err(t); }
        Ok(p.items)
    }
    /// What comes with it: what it needs itself first, then the rest, also what's only there for building.
    pub fn brings(&self) -> Vec<String> {
        if let Some(f) = &self.flat { return f.needs(&self.name); }
        let own: Vec<String> = self.recipes.iter().rev().flat_map(|r| r.info.needs(&r.names)).map(|d| crate::versions::wish(&d).0.to_owned()).collect();
        // Those no repository has are built as well.
        let built = self.recipes.iter().rev().filter(|r| r.row.as_ref().is_some_and(|r| r.names.is_empty())).flat_map(|r| r.names.clone());
        let mut v: Vec<String> = built.chain(self.plan.items.iter().rev().map(|i| i.name.clone())).filter(|n| *n != self.name && !self.near.contains(n)).collect();
        v.sort_by_key(|n| own.iter().position(|o| o == n).unwrap_or(own.len()));
        v
    }
}

#[derive(Debug)]
pub enum Answer { Offer(Box<Offer>), /** It's installed. */ Have { title: Option<String>, name: String, version: String }, None, /** Nobody could be asked. */ Offline, /** Nobody who'd know gave an answer. */ Server }

/// What's known about a file without asking anybody.
pub struct Case { row: Option<Row>, makers: Vec<String>, names: Vec<String>, /** Installed already. */ pub local: Option<Local>, /** From Flathub instead: its name there, and the version. */ flat: Option<(String, String)> }
/// Quickly. The answer as well, if that's all it takes.
pub fn begin(f: &Facts, locals: &[Local]) -> (Case, Option<Answer>) { begin_with(f, locals, flat::have) }
fn begin_with(f: &Facts, locals: &[Local], have: impl Fn(&str) -> Option<String>) -> (Case, Option<Answer>) {
    let row = table::find(&f.name, &f.marks);
    let (makers, names) = if row.as_ref().is_none_or(|r| r.packages.is_empty()) && crate::check::is_name(&f.name) { (makers(f), alike(&f.name)) } else { (vec![], vec![]) };
    let named = || names.iter().find_map(|n| locals.iter().find(|l| l.name == *n && is_by(&l.url, &makers)));
    let local = match &row { Some(r) => own(r, locals).or_else(named).or_else(|| another(f, locals)), None => named() }.cloned();
    let flat = row.as_ref().filter(|_| local.is_none()).and_then(|r| r.flat.clone()).and_then(|n| have(&n).map(|v| (n, v)));
    let c = Case { row, makers, names, local, flat };
    let a = match (&c.local, &c.flat) { (Some(l), _) => pacman::is_whole(&l.name).then(|| c.have(l)), (None, Some((name, version))) => Some(Answer::Have { title: c.row.as_ref().map(|r| r.title.clone()), name: name.clone(), version: version.clone() }), _ => (c.row.is_none() && c.makers.is_empty()).then_some(Answer::None) };
    (c, a)
}
fn own<'a>(r: &Row, locals: &'a [Local]) -> Option<&'a Local> { r.packages.iter().find_map(|p| locals.iter().find(|l| l.name == p[0])) }
/// A program of the table that pacman has installed, by whichever name.
pub fn installed(r: &Row, locals: &[Local]) -> Option<Local> { own(r, locals).or_else(|| r.names.iter().find_map(|n| another(&Facts { name: n.0.clone(), ..Default::default() }, locals))).cloned() }
/// The same program from a package that isn't in the table: it goes by the deb's name, and nothing says that it's something else.
fn another<'a>(f: &Facts, locals: &'a [Local]) -> Option<&'a Local> {
    let (by, name) = (makers(f), f.name.to_ascii_lowercase());
    locals.iter().find(|l| (l.name == name || l.provides.iter().any(|p| crate::versions::wish(p).0 == name)) && !table::has(&l.name) && (by.is_empty() || is_by(&l.url, &by)))
}
impl Case {
    fn have(&self, l: &Local) -> Answer { Answer::Have { title: self.row.as_ref().map(|r| r.title.clone()), name: l.name.clone(), version: l.version.clone() } }
    /// Asks the repositories, then the servers. What's installed isn't whole then.
    pub fn find(&self, locals: &[Local]) -> Answer {
        let a = match &self.row { Some(r) if !r.packages.is_empty() => by_table(r.clone(), locals), _ => by_name(&self.names, &self.makers, locals) };
        self.or_else(a, flat::instead)
    }
    /// Flathub only if nobody else has it. If one couldn't be asked, that's not known.
    fn or_else(&self, a: Answer, instead: impl FnOnce(&str, &str) -> Option<Answer>) -> Answer {
        match (&a, &self.local, &self.row) {
            // There's nothing to put it right with.
            (Answer::None, Some(l), _) => self.have(l),
            (Answer::None, None, Some(Row { title, flat: Some(f), .. })) => instead(f, title).unwrap_or(a),
            _ => a,
        }
    }
}

/// Packages with the right name and address, but years older than what's downloaded.
const AGED: [&str; 1] = ["utools"];

fn by_name(names: &[String], makers: &[String], locals: &[Local]) -> Answer {
    let names: Vec<String> = names.iter().filter(|n| !AGED.contains(&n.as_str())).cloned().collect();
    let names = names.as_slice();
    if names.is_empty() || makers.is_empty() { return Answer::None; }
    let there = pacman::there(names);
    if let Some(t) = same(names, makers, &there) { return from_repo(None, &[t], locals); }
    // It would take the place of somebody else's.
    let names = nobodys(names, &there);
    let names = names.as_slice();
    if names.is_empty() { return Answer::None; }
    // Whether it's only that one: the AUR would answer then.
    let nobody = |m| if m == Miss::Down && aur::ask(Place::Aur, &names[..1]) == Err(Miss::Down) { Answer::Offline } else { Answer::Server };
    let l = match aur::ask(Place::Vaur, names) { Ok(l) => l, Err(m) => return nobody(m) };
    for n in names {
        let Some(l) = l.iter().find(|l| l.name == *n && is_by(&l.url, makers)) else { continue };
        match aur::fetch(Place::Vaur, l, vec![n.clone()], &Allowed::Makers(makers)) {
            Ok(Some(r)) => match to_build(None, n, vec![r], vec![], makers, locals) { Ok(Some(o)) => return o, Ok(None) => {} Err(m) => return nobody(m) },
            Ok(None) => {}
            Err(m) => return nobody(m),
        }
    }
    Answer::None
}

/// Those that no repository has a package for. One called `-bin` is the same program with the same files, and couldn't be beside it.
fn nobodys(names: &[String], there: &[There]) -> Vec<String> {
    fn root(n: &str) -> &str { n.strip_suffix("-bin").unwrap_or(n) }
    names.iter().filter(|n| !there.iter().any(|t| root(&t.name) == root(n))).cloned().collect()
}

/// Whose it is, by all it says about itself.
pub fn makers(f: &Facts) -> Vec<String> {
    let mut v: Vec<String> = maker(&f.url).into_iter().chain(f.by.iter().filter_map(|b| maker_by(b))).collect();
    v.dedup();
    v
}
pub fn is_by(url: &str, makers: &[String]) -> bool { maker(url).is_some_and(|m| crate::makers::is_among(&m, makers)) }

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
                Ok(Some((v, near))) => match to_build(Some(&r), &p[0], v, near, &[], locals) { Ok(Some(o)) => return o, Ok(None) => lacks = true, Err(_) => down = true },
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
        let Some(f) = l.iter().find(|l| l.name == *n) else { if cfg!(test) { println!("  {} has no {n}", place.name()); } return Ok(None) };
        match bases.iter_mut().find(|b| b.0.base == f.base) { Some(b) => b.1.push(n.clone()), None => bases.push((f, vec![n.clone()])) }
    }
    let got: Vec<_> = std::thread::scope(|s| bases.into_iter().map(|(l, names)| s.spawn(move || aur::fetch(place, l, names, allowed))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap_or(Err(Miss::Down))).collect());
    let mut out = vec![];
    for r in got { let Some(r) = r? else { return Ok(None) }; out.push(r); }
    Ok(Some((out, near)))
}

fn from_repo(r: Option<&Row>, t: &[&There], locals: &[Local]) -> Answer {
    let targets: Vec<String> = t.iter().map(|t| format!("{}/{}", t.repo, t.name)).collect();
    let mut o = Offer { title: r.map(|r| r.title.clone()), name: t[0].name.clone(), version: t[0].version.clone(), from: t[0].repo.clone(), plan: Plan::default(), recipes: vec![], makers: vec![], near: vec![], but: None, again: locals.iter().any(|l| l.name == t[0].name), built: Arc::default(), flat: None, targets };
    let asked: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
    match pacman::plan(&o.targets, locals) { Ok(p) => { o.but = but(&p, &asked, locals); o.plan = p; } Err(e) => o.but = Some(e) }
    Answer::Offer(Box::new(o))
}
/// A package from a repository.
pub fn tool(name: &str) -> Answer {
    let there = pacman::there(&[name.to_owned()]);
    there.iter().find(|t| t.name == name).map_or(Answer::None, |t| from_repo(None, &[t], &pacman::locals()))
}
/// What stands in the way of a plan.
pub fn but(p: &Plan, asked: &[&str], locals: &[Local]) -> Option<Trouble> {
    if !p.conflicts.is_empty() { return Some(against(p.conflicts.clone(), locals)); }
    (!p.old.is_empty() || !pacman::updates(p, asked, locals).is_empty()).then_some(Trouble::Old)
}

/// These are in the way, and with them what was installed as one with them: its files are as well.
pub fn against(mut hit: Vec<String>, locals: &[Local]) -> Trouble {
    for n in hit.clone() { for g in table::group(&n) { if !hit.contains(&g) && locals.iter().any(|l| l.name == g) { hit.push(g); } } }
    Trouble::Conflict(hit)
}

/// What something needs that no repository has, if the table knows where it's from.
fn need(d: &str, have: &[Recipe]) -> Result<Option<Recipe>, Miss> {
    let Some(r) = table::need(crate::versions::wish(d).0) else { return Ok(None) };
    let mut miss = None;
    for place in [Place::Vaur, Place::Aur] {
        match aur::ask(place, &r.packages[0]).and_then(|l| recipes(place, &r.packages[0], &l, &[], &Allowed::Row(&r))) {
            // There already, and still it isn't what's needed.
            Ok(Some((v, _))) => return Ok(v.into_iter().next().filter(|n| !have.iter().any(|h| h.names == n.names))),
            Ok(None) => {}
            Err(m) => miss = Some(m),
        }
    }
    miss.map_or(Ok(None), Err)
}
/// What these will be once they're built, what they need for that that isn't there, and what pacman makes of it. `near` is needed too.
fn lacks(recipes: &[Recipe], near: &[String], locals: &[Local]) -> (Vec<Local>, Vec<String>, Result<Plan, Trouble>) {
    let new: Vec<Local> = recipes.iter().flat_map(|r| r.names.iter().map(|n| r.info.as_local(n))).collect();
    let mut needs = pacman::missing(&aur::wants(recipes), locals);
    needs.retain(|d| !new.iter().any(|n| crate::versions::fits(&n.name, &n.version, &n.provides, d)));
    needs.extend(near.iter().cloned());
    let plan = if needs.is_empty() { Ok(Plan::default()) } else { pacman::plan(&needs, locals) };
    (new, needs, plan)
}
/// None if what it needs isn't anywhere.
fn to_build(r: Option<&Row>, main: &str, mut recipes: Vec<Recipe>, near: Vec<String>, makers: &[String], locals: &[Local]) -> Result<Option<Answer>, Miss> {
    let (new, needs, plan) = loop {
        let (new, needs, plan) = lacks(&recipes, &near, locals);
        let Err(Trouble::Needs(n)) = &plan else { break (new, needs, plan) };
        match need(n, &recipes)? { Some(r) => recipes.push(r), None => { if cfg!(test) { println!("  {main}: no {n} in the repositories"); } return Ok(None); } }
    };
    let Some(recipes) = aur::in_order(recipes) else { return Ok(None) };
    let Some(first) = recipes.iter().find(|r| r.names.iter().any(|n| n == main)) else { return Ok(None) };
    let mut o = Offer { title: r.map(|r| r.title.clone()), name: main.into(), version: first.info.version.clone(), from: first.place.name().into(), targets: vec![], plan: Plan::default(), recipes: vec![], makers: makers.to_vec(), near: near.iter().filter_map(|n| Some(n.split_once('/')?.1.to_owned())).collect(), but: None, again: locals.iter().any(|l| l.name == main), built: Arc::default(), flat: None };
    let hit = pacman::conflicts(&new, locals);
    if !hit.is_empty() { o.but = Some(against(hit, locals)); }
    if !needs.is_empty() {
        match plan {
            Ok(p) => { if o.but.is_none() { o.but = but(&p, &[], locals); } o.targets = p.items.iter().map(|i| format!("{}/{}", i.repo, i.name)).collect(); o.plan = p; }
            Err(e) => o.but = Some(e),
        }
    }
    o.recipes = recipes;
    Ok(Some(Answer::Offer(Box::new(o))))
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
        // Then one from elsewhere may not take its place.
        let left = |name: &str, has: &str| nobodys(&alike(name), &[There { name: has.into(), url: "https://www.sudo.ws".into(), ..Default::default() }]);
        assert!(!left("sudo", "sudo").iter().any(|n| ["sudo", "sudo-bin"].contains(&n.as_str())) && left("upscayl", "upscayl-bin") == left("upscayl", "upscayl") && left("sudo", "sudo-rs") == alike("sudo"));
        // The vendor alone isn't enough either.
        assert_eq!(matched(["obsidian-server", "https://obsidian.md", ""], &[["obsidian", "https://obsidian.md"]]), None);
    }
    #[test]
    fn installed_in_another_way() {
        let on = |name: &str, url: &str, provides: &[&str]| Local { name: name.into(), version: "1-1".into(), url: url.into(), provides: provides.iter().map(|p| p.to_string()).collect(), ..Default::default() };
        let have = [on("wechat-appimage", "https://weixin.qq.com", &["wechat"]), on("typora-free", "https://typora.io/", &["typora=0.11"]), on("code", "https://github.com/microsoft/vscode", &["vscode"]), on("wps-office-cn", "https://linux.wps.cn", &["wps-office"]), on("wps-office-mime-cn", "https://linux.wps.cn", &[])];
        let deb = |name: &str, url: &str, by: &str, marks: &[&str]| Facts { kind: Kind::Deb, name: name.into(), url: url.into(), by: vec![by.into()], marks: marks.iter().map(|m| m.to_string()).collect(), ..Default::default() };
        let local = |f: Facts| begin(&f, &have).0.local.map(|l| l.name);
        assert_eq!(local(deb("wechat", "", "WeChat Team <>", &[])).as_deref(), Some("wechat-appimage"));
        assert_eq!(local(deb("typora", "https://typora.io", "", &[])).as_deref(), Some("typora-free"));
        // That's another program with the same name, or by somebody else.
        assert_eq!(local(deb("code", "https://code.visualstudio.com/", "", &[])), None);
        assert_eq!(local(deb("wps-office", "", "", &["productName=\"WPS365\""])), None);
        assert_eq!(local(deb("wps-office", "", "", &[])).as_deref(), Some("wps-office-cn"));
        // What came with it has to go as well.
        assert_eq!(against(vec!["wps-office-cn".into()], &have), Trouble::Conflict(vec!["wps-office-cn".into(), "wps-office-mime-cn".into()]));
        assert_eq!(against(vec!["other".into()], &have), Trouble::Conflict(vec!["other".into()]));
    }
    #[test]
    fn from_flathub() {
        let f = |name: &str| Facts { kind: Kind::Deb, name: name.into(), ..Default::default() };
        let on = |name: &str| Local { name: name.into(), version: "1-1".into(), ..Default::default() };
        let have = |id: &str| (id == "com.stremio.Stremio").then(|| "1.3".to_owned());
        // Installed already, and what pacman has comes first.
        assert!(matches!(begin_with(&f("stremio"), &[], have).1, Some(Answer::Have { name, version, title: Some(t) }) if name == "com.stremio.Stremio" && version == "1.3" && t == "Stremio"));
        assert_eq!(begin_with(&f("localsend"), &[on("localsend-bin")], |_| panic!("asked")).0.local.unwrap().name, "localsend-bin");
        // Then only if nobody has it.
        let found = |id: &str, title: &str| Some(Answer::Have { title: Some(title.into()), name: id.into(), version: "2".into() });
        let c = begin_with(&f("stremio"), &[], |_| None);
        assert!(c.1.is_none() && matches!(c.0.or_else(Answer::None, found), Answer::Have { name, .. } if name == "com.stremio.Stremio"));
        assert!(matches!(c.0.or_else(Answer::None, |_, _| None), Answer::None));
        for a in [Answer::Server, Answer::Offline] { let same = std::mem::discriminant(&a); assert_eq!(std::mem::discriminant(&c.0.or_else(a, |_, _| panic!("asked"))), same); }
        let c = begin_with(&f("wechat"), &[], |_| panic!("asked"));
        assert!(matches!(c.0.or_else(Answer::None, |_, _| panic!("asked")), Answer::None));
    }
    #[test]
    fn too_old() {
        assert!(matches!(by_name(&["utools".into()], &["u-tools.cn".into()], &[]), Answer::None));
    }
    #[test]
    fn traps_are_in_the_table() {
        for (deb, first) in [("code", "visual-studio-code-bin"), ("wechat", "wechat-bin"), ("google-chrome-stable", "google-chrome"), ("bytedance-feishu-stable", "feishu-bin"), ("steam-launcher", "steam"), ("com.alibabainc.dingtalk", "dingtalk-bin")] { assert_eq!(table::find(deb, &[]).unwrap().packages[0][0], first, "{deb}"); }
    }
    #[test]
    fn names_alike() {
        let v = alike("Foo-stable");
        assert_eq!(v[..4], ["foo-stable", "foo-stable-bin", "foo", "foo-bin"]);
        assert!(v.contains(&"foo-desktop".to_string()) && !v.iter().any(|n| n.contains("stable-desktop")));
        assert_eq!(alike("-bin")[0], "-bin");
    }

    /// Really installs a row's program, or that of the .flatpakref `SIMI_FILE`, for a system that's only there for that. With `SIMI_KEPT` it was built before, as if it couldn't be installed then. With `SIMI_STOP` it's cancelled after so many seconds.
    #[test]
    #[ignore = "installs something"]
    fn installs() {
        assert!(std::env::var_os("SIMI_BOX").is_some(), "not here");
        let locals = pacman::locals();
        let t = std::time::Instant::now();
        let a = if let Some(f) = std::env::var_os("SIMI_FILE") { match flat::open(&flat::read(&std::fs::File::open(f).unwrap()).unwrap().unwrap(), |m| println!("{m:?}")) { Ok(a) => a, Err(s) => { println!("{s}"); return; } } } else {
        let row = table::all().into_iter().find(|r| r.title == std::env::var("SIMI_ROWS").unwrap()).unwrap();
        let (c, a) = begin(&Facts { kind: Kind::Deb, name: row.names[0].0.clone(), url: std::env::var("SIMI_URL").unwrap_or_default(), ..Default::default() }, &locals);
        a.unwrap_or_else(|| c.find(&locals)) };
        let o = match a { Answer::Offer(o) => o, a => { println!("{a:?}"); return; } };
        println!("{} {} | {} | {:?} | {:?} | {:?} | {:.1} s", o.name, o.version, o.from, o.but, o.targets, o.brings(), t.elapsed().as_secs_f32());
        if std::env::var_os("SIMI_KEPT").is_some() {
            let mut b: Vec<aur::Room> = vec![];
            for r in &o.recipes { let n = aur::build(r, &r.allowed(&o.makers), &aur::before(&o.recipes, &b), &Default::default(), &|_| {}, &|_| {}).unwrap(); b.push(n); }
            *o.built.lock().unwrap() = b;
        }
        // How many seconds after it has begun it's cancelled.
        let (stop, after) = (Arc::<crate::install::Stop>::default(), std::env::var("SIMI_STOP").ok().and_then(|s| s.parse::<f32>().ok()));
        let k = stop.clone();
        let n = crate::install::start(crate::install::Job::Offer(o), false, stop, move |n| {
            println!("{n:?} | {:.1} s", t.elapsed().as_secs_f32());
            if let (crate::install::News::Begun, Some(s)) = (&n, after) { let k = k.clone(); std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs_f32(s)); k.stop(); }); }
        }).join().unwrap();
        assert!(matches!(n, crate::install::News::Done(..)) || after.is_some() && matches!(n, crate::install::News::Back), "{}", std::fs::read_to_string(crate::install::log_file()).unwrap_or_default());
    }
    /// Every row as it is right now, `SIMI_ROWS` for only those with this in them, on a system that has nothing but Arch's own repositories. Says what doesn't work any more, which is no mistake of the program.
    #[test]
    #[ignore = "asks the servers and pacman"]
    fn table() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("pacman.conf");
        std::fs::write(&conf, "[options]\nArchitecture = auto\nSigLevel = Required DatabaseOptional\n[core]\nServer = https://localhost/\n[extra]\nServer = https://localhost/\n[multilib]\nServer = https://localhost/\n").unwrap();
        let s = std::process::Command::new("/usr/bin/bwrap").args(["--die-with-parent", "--dev-bind", "/", "/", "--ro-bind"]).arg(conf).args(["/etc/pacman.conf", "--"]).arg(std::env::current_exe().unwrap()).args(["--exact", "find::tests::table_inside", "--ignored", "--nocapture"]).status().unwrap();
        assert!(s.success());
    }
    #[test]
    #[ignore = "only for the one above"]
    fn table_inside() {
        let only = std::env::var("SIMI_ROWS").unwrap_or_default();
        let rows: Vec<Row> = table::all().into_iter().filter(|r| !r.names.is_empty() && !r.packages.is_empty()).filter(|r| only.is_empty() || format!("{r:?}").contains(&only)).collect();
        let own: Vec<&String> = rows.iter().flat_map(|r| r.packages.iter().flatten()).collect();
        // Nor what's here from anywhere else.
        let o = std::process::Command::new("/usr/bin/pacman").arg("-Qqm").output().unwrap();
        let foreign: Vec<&str> = std::str::from_utf8(&o.stdout).unwrap().lines().collect();
        let locals: Vec<Local> = pacman::locals().into_iter().filter(|l| !own.contains(&&l.name) && !foreign.contains(&l.name.as_str())).collect();
        println!("只有 core、extra、multilib，另有 {} 个软件包不算在内", foreign.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let bad = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| while let Some(r) = rows.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let t = std::time::Instant::now();
            let a = by_table(r.clone(), &locals);
            let t = t.elapsed().as_secs_f32();
            let said = match &a { Answer::Offer(o) => format!("{} {} {}{}{}", o.from, o.name, o.version, if o.recipes.len() > 1 { format!("（依次构建 {}）", o.recipes.iter().map(|r| r.names.join("、")).collect::<Vec<_>>().join("，")) } else { String::new() }, o.but.as_ref().map_or(String::new(), |b| format!("  但是 {b:?}"))), a => format!("{a:?}") };
            // The way it goes when VAUR is down.
            let far: Vec<String> = r.packages.iter().flatten().cloned().collect();
            let there = pacman::there(&far);
            let aur = if matches!(&a, Answer::Offer(o) if !o.recipes.is_empty()) { match aur::ask(Place::Aur, &far) { Ok(l) => r.packages.iter().any(|p| matches!(recipes(Place::Aur, p, &l, &there, &Allowed::Row(r)), Ok(Some(_)))).to_string(), Err(e) => format!("{e:?}") } } else { "-".into() };
            // It's only found out when it's built, which these would then refuse.
            let lies: Vec<String> = if let Answer::Offer(o) = &a { o.recipes.iter().filter_map(|r| aur::tests::lies(r, &r.allowed(&o.makers))).collect() } else { vec![] };
            for l in &lies { println!("  {}: {l}", r.title); }
            let ok = matches!(&a, Answer::Offer(o) if o.but.is_none()) && aur != "false" && lies.is_empty();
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
            assert!(table::find(n, &[]).is_none(), "{n} 在表里");
            let f = Facts { kind: Kind::Deb, name: n.into(), url: url.into(), ..Default::default() };
            let a = by_name(&alike(n), &makers(&f), &[]);
            println!("{n}: {}", match &a { Answer::Offer(o) => format!("{} {} {}{}", o.from, o.name, o.version, o.but.as_ref().map_or(String::new(), |b| format!("  但是 {b:?}"))), a => format!("{a:?}") });
        }
    }
    /// Builds what isn't in a repository, for the rows with `SIMI_ROWS` in them or for what `SIMI_NAMES` names as above, and installs nothing. What it takes to build has to be there: `SIMI_NEEDS` says what that is.
    #[test]
    #[ignore = "downloads and builds a lot"]
    fn builds() {
        let (only, by) = (std::env::var("SIMI_ROWS").unwrap_or_default(), std::env::var("SIMI_NAMES").unwrap_or_default());
        let locals = pacman::locals();
        let rows = table::all().into_iter().filter(|r| only.split(',').any(|o| r.title == o)).map(|r| (r.title.clone(), by_table(r, &locals)));
        let names = by.split(',').filter_map(|p| p.split_once('=')).map(|(n, url)| (n.to_owned(), by_name(&alike(n), &makers(&Facts { kind: Kind::Deb, name: n.into(), url: url.into(), ..Default::default() }), &locals)));
        for (title, a) in rows.chain(names) {
            let Answer::Offer(o) = a else { println!("坏 {title}: 没有"); continue };
            // What it takes to do that, for a container that has nothing.
            if std::env::var_os("SIMI_NEEDS").is_some() { println!("要装 {}", o.plan.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(" ")); continue; }
            let mut done: Vec<aur::Room> = vec![];
            for x in &o.recipes {
                let log = std::sync::Mutex::new(String::new());
                let (t, load) = (std::time::Instant::now(), std::sync::Mutex::new(0.0));
                let before = aur::before(&o.recipes, &done);
                let b = aur::build(x, &x.allowed(&o.makers), &before, &Default::default(), &|s| if matches!(s, aur::Step::Build) { *load.lock().unwrap() = t.elapsed().as_secs_f32(); }, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); });
                match b {
                    Ok(b) => {
                        let load = *load.lock().unwrap();
                        println!("好 {}: {} | 下载 {:.0} 秒，构建 {:.0} 秒", title, b.1.iter().map(|b| format!("{} {} {} MiB", b.name, b.version, b.size >> 20)).collect::<Vec<_>>().join("、"), load, t.elapsed().as_secs_f32() - load);
                        if let Some(d) = std::env::var_os("SIMI_KEEP") { for b in &b.1 { std::io::copy(&mut &b.file, &mut std::fs::File::create(std::path::Path::new(&d).join(format!("{}-{}.pkg.tar.zst", b.name, b.version))).unwrap()).unwrap(); } }
                        done.push(b);
                    }
                    Err(e) => { let l = log.into_inner().unwrap(); println!("坏 {title}: {e:?}\n{}", l.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")); break; }
                }
            }
        }
    }
}
