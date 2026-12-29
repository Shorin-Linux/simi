//! Recipes from the AUR and from VAUR, a copy of it whose recipes were looked through before. What one says is only believed once makepkg has read it where it can't do anything, and it's built the same way.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use bowu_core::ops::Progress;
use bowu_core::process::{self, TempDir};

use crate::{audit, makers, pacman};
use crate::formats::{bare, has_control, lines};
use crate::jail::{self, Run, WITH, jail, jail_with, online, writes};
use crate::pacman::{FULL, Local, Trouble};
use crate::table::Row;
use crate::web::{self, Json, Miss};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place { Vaur, Aur }
impl Place {
    pub fn url(self) -> &'static str { match self { Place::Vaur => "https://vaur.butterfly.so", Place::Aur => "https://aur.archlinux.org" } }
    pub fn name(self) -> &'static str { match self { Place::Vaur => "VAUR", Place::Aur => "AUR" } }
}

/// VAUR rates what it has looked through from 1, harmless, to 10. It holds the worst back, but not all that's odd.
const ODD: f64 = 5.0;
const SMALL: usize = 4 << 20;
/// What they build with these gets half of itself from the network then, where nobody checks it. There's no network when building.
pub const FETCHERS: [&str; 13] = ["npm", "pnpm", "yarn", "nodejs", "corepack", "cargo", "rust", "rustup", "go", "dotnet-sdk", "fvm", "maven", "gradle"];

/// What the server says about a package.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed { pub name: String, pub base: String, pub url: String, pub keeper: String, /** Only VAUR says. */ pub score: Option<f64> }

pub fn ask(place: Place, names: &[String]) -> Result<Vec<Listed>, Miss> {
    let q: Vec<String> = names.iter().filter(|n| crate::check::is_name(n)).map(|n| format!("arg[]={}", bowu_core::escape(n.as_bytes()).replace('+', "%2B"))).collect();
    if q.is_empty() { return Ok(vec![]); }
    let b = web::get(&format!("{}/rpc/v5/info?{}", place.url(), q.join("&")), SMALL, 15)?;
    listed(&String::from_utf8_lossy(&b)).ok_or(Miss::Server)
}
fn listed(s: &str) -> Option<Vec<Listed>> {
    let j = Json::read(s)?;
    if j.text("type") == Some("error") { return None; }
    j.get("results")?;
    Some(j.list("results").iter().filter_map(|r| Some(Listed { name: r.text("Name")?.into(), base: r.text("PackageBase")?.into(), url: r.text("URL").unwrap_or("").into(), keeper: r.text("Maintainer").unwrap_or("").into(), score: r.number("Score") })).filter(|l| crate::check::is_name(&l.name) && crate::check::is_name(&l.base)).collect())
}

/// A .SRCINFO.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info { pub base: String, pub version: String, all: HashMap<String, Vec<String>>, each: Vec<(String, HashMap<String, Vec<String>>)> }
impl Info {
    pub fn read(s: &str) -> Option<Self> {
        let mut i = Info::default();
        for l in lines(s) {
            // Some are written on Windows.
            let l = bare(l.trim_end_matches('\r'));
            let Some((k, v)) = l.split_once('=').map(|(k, v)| (bare(k), bare(v))).filter(|(k, _)| !k.starts_with('#')) else { continue };
            match k {
                "pkgbase" => i.base = v.into(),
                "pkgname" => i.each.push((v.into(), HashMap::new())),
                _ => { let m = i.each.last_mut().map_or(&mut i.all, |e| &mut e.1); let e = m.entry(k.to_owned()).or_default(); if !v.is_empty() { e.push(v.into()); } }
            }
        }
        let one = |k: &str| i.all.get(k).and_then(|v| v.first()).map_or("", String::as_str);
        let v = format!("{}-{}", one("pkgver"), one("pkgrel"));
        i.version = match one("epoch") { "" | "0" => v, e => format!("{e}:{v}") };
        (crate::check::is_name(&i.base) && crate::check::is_version(&i.version) && !i.each.is_empty()).then_some(i)
    }
    fn arch() -> String { format!("_{}", crate::pacman::machine()) }
    /// What one of its packages says, or else what's said for all of them.
    pub fn of(&self, name: &str, key: &str) -> Vec<String> {
        let e = self.each.iter().find(|e| e.0 == name);
        [key.to_owned(), format!("{key}{}", Self::arch())].iter().flat_map(|k| e.and_then(|e| e.1.get(k)).or_else(|| self.all.get(k)).cloned().unwrap_or_default()).collect()
    }
    pub fn fits_here(&self, name: &str) -> bool { self.each.iter().any(|e| e.0 == name) && self.of(name, "arch").iter().any(|a| a == "any" || a == crate::pacman::machine()) }
    pub fn as_local(&self, name: &str) -> Local { Local { name: name.into(), version: self.version.clone(), conflicts: self.of(name, "conflicts"), provides: self.of(name, "provides"), ..Default::default() } }
    /// Whether one of these needs makes use of one of its packages called so.
    pub fn serves(&self, names: &[String], needs: &[String]) -> bool { names.iter().any(|n| { let l = self.as_local(n); needs.iter().any(|d| crate::versions::fits(&l.name, &l.version, &l.provides, d)) }) }
    /// What has to be there to build and run these.
    pub fn needs(&self, names: &[String]) -> Vec<String> {
        let mut v: Vec<String> = names.iter().flat_map(|n| self.of(n, "depends")).collect();
        v.extend(self.tools());
        v
    }
    pub fn tools(&self) -> Vec<String> {
        let mut v: Vec<String> = ["makedepends".to_owned(), format!("makedepends{}", Self::arch())].iter().filter_map(|k| self.all.get(k)).flatten().cloned().collect();
        if self.sources().iter().any(|s| s.0.contains(GIT)) && !v.iter().any(|t| t == "git") { v.push("git".into()); }
        v
    }
    /// Each source, and whether its contents are checked against a sum.
    pub fn sources(&self) -> Vec<(String, bool)> {
        let mut out = vec![];
        for end in [String::new(), Self::arch()] {
            let sums: Vec<&Vec<String>> = ["sha256", "sha384", "sha512", "b2", "sha224"].iter().filter_map(|k| self.all.get(&format!("{k}sums{end}"))).collect();
            for (i, s) in self.all.get(&format!("source{end}")).into_iter().flatten().enumerate() { out.push((s.clone(), sums.iter().any(|v| v.get(i).is_some_and(|s| s != "SKIP")))); }
        }
        out
    }
    fn scripts(&self) -> Vec<String> { self.beside("install") }
    /// The packages it makes.
    pub fn packages(&self) -> impl Iterator<Item = &str> { self.each.iter().map(|e| e.0.as_str()) }
    /// What's said once for all of them.
    pub fn whole(&self, key: &str) -> &[String] { self.all.get(key).map_or(&[], Vec::as_slice) }
    /// What a package says about itself that isn't what the recipe does. That's what was shown.
    pub fn differs(&self, name: &str, pkginfo: &str) -> Option<String> {
        let said = |k: &str| -> Vec<&str> { lines(pkginfo).filter_map(|l| l.split_once('=')).filter(|(n, _)| bare(n) == k).map(|(_, v)| bare(v)).collect() };
        // To pacman some of these are blanks.
        if has_control(pkginfo) { return Some("?".into()); }
        // Some only find out which version it is once they have it. The two numbers around it stay.
        let around = |v: &str| { let from = v.find(':').map_or(0, |i| i + 1); let to = v.rfind('-').unwrap_or(v.len()).max(from); (v[..from].to_owned(), v[from..to].to_owned(), v[to..].to_owned()) };
        let (old, new) = (around(&self.version), said("pkgver").first().map(|v| around(v)).unwrap_or_default());
        if said("pkgname") != [name] || said("pkgver").len() != 1 || (&old.0, &old.2) != (&new.0, &new.2) || new.1.is_empty() { return Some("pkgname, pkgver".into()); }
        // Which version of a library it is only shows once it's built.
        let bare = |s: &str| s.split_once(".so=").map_or(s.to_owned(), |(n, _)| format!("{n}.so"));
        [("depend", "depends"), ("conflict", "conflicts"), ("provides", "provides"), ("replaces", "replaces"), ("backup", "backup"), ("group", "groups")].iter().find_map(|(k, key)| {
            let (a, b): (Vec<String>, Vec<String>) = (said(k).into_iter().map(bare).collect(), self.of(name, key).iter().map(|s| bare(&s.replace(&old.1, &new.1))).collect());
            a.iter().find(|x| !b.contains(x)).or_else(|| b.iter().find(|x| !a.contains(x))).map(|x| format!("{k} {x}"))
        })
    }
    /// Files named by a key instead of among the sources.
    fn beside(&self, key: &str) -> Vec<String> {
        let mut v: Vec<String> = self.all.get(key).into_iter().chain(self.each.iter().filter_map(|e| e.1.get(key))).flatten().cloned().collect();
        v.sort();
        v.dedup();
        v
    }
}

pub fn is_file_name(s: &str) -> bool { !s.is_empty() && s.len() < 200 && !s.starts_with('-') && s != "." && s != ".." && !s.contains(['/', '\\', '\0']) && !s.chars().any(char::is_control) }

/// Where a recipe may get its files from.
pub enum Allowed<'a> { /** These places. */ Row(&'a Row), /** Whoever made what was downloaded. */ Makers(&'a [String]) }

/// Something to download, and what it'll be called.
#[derive(PartialEq, Debug)]
pub struct Far { pub name: String, pub url: String, /** What of a project's repository, as git asks for it. */ pub at: Option<String> }
const GIT: &str = "git+https://";
/// A project as it was at one tag or commit: where it is, and how git asks for it and keeps it. Nothing that would be something else tomorrow.
fn state(url: &str) -> Option<(String, String)> {
    let (at, what) = url.strip_prefix("git+")?.split_once('#')?;
    if at.contains('?') { return None; }
    let get = match what.split_once('=')? {
        ("tag", t) if t.len() <= 100 && t.starts_with(|c: char| c.is_ascii_alphanumeric()) && !t.contains("..") && !t.contains("//") && !t.ends_with(['.', '/']) && !t.ends_with(".lock") && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-/".contains(&b)) => format!("refs/tags/{t}:refs/tags/{t}"),
        ("commit", c) if matches!(c.len(), 40 | 64) && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => format!("{c}:refs/heads/simi"),
        _ => return None,
    };
    Some((at.to_owned(), get))
}

/// Whether it's called like something that's only looked at.
fn is_small_thing(url: &str) -> bool {
    let n = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    n.rsplit_once('.').is_some_and(|(_, e)| ["png", "svg", "xpm", "ico", "xml", "desktop", "md", "txt", "html", "pdf", "rtf", "1", "asc", "sig", "license"].contains(&e)) || !n.contains('.') && ["licen", "copying", "notice", "readme", "authors"].iter().any(|w| n.contains(w))
}
/// What to download, and what comes with the recipe. Or which of them comes from elsewhere, or in a way that isn't checked.
fn sources(i: &Info, allowed: &Allowed) -> Result<(Vec<Far>, Vec<String>), String> {
    let (mut far, mut near) = (vec![], [i.scripts(), i.beside("changelog")].concat());
    for (s, summed) in i.sources() {
        let no = || Err(s.clone());
        let (name, url) = match s.split_once("::") { Some((n, u)) => (n.to_owned(), u.to_owned()), None => (s.rsplit('/').next().unwrap_or("").to_owned(), s.clone()) };
        // Only a project the table names, and only if all of it is checked against a sum.
        if url.starts_with(GIT) {
            let Some((at, get)) = state(&url).filter(|(at, _)| summed && matches!(allowed, Allowed::Row(r) if makers::is_project(at, &r.hosts))) else { return no() };
            let name = if s == url { at.rsplit('/').next().unwrap_or("").trim_end_matches(".git").to_owned() } else { name };
            if !is_file_name(&name) || name.starts_with('.') { return no(); }
            far.push(Far { name, url: at, at: Some(get) });
            continue;
        }
        if !is_file_name(&name) || name.starts_with('.') { return no(); }
        if !url.contains("://") { if url != s || url != name || url.contains(':') { return no(); } near.push(name); continue; }
        // Also refuses whatever else there may be.
        if !makers::address(&url).is_some_and(|a| a.0 || summed) { return no(); }
        let ok = match allowed { Allowed::Row(r) => makers::is_at(&url, &r.hosts), Allowed::Makers(m) => makers::maker(&url).is_some_and(|w| makers::is_among(&w, m)) };
        if !ok { return no(); }
        // What isn't sure to be theirs counts as the recipe's own, and that may only be a picture or something to read.
        if matches!(allowed, Allowed::Makers(_)) && !makers::is_owners(&url) && !is_small_thing(&url) { return no(); }
        far.push(Far { name, url, at: None });
    }
    if let Some(n) = near.iter().find(|n| !is_file_name(n)) { return Err(n.clone()); }
    near.sort();
    near.dedup();
    Ok((far, near))
}

/// All it takes to build one or more packages.
#[derive(Clone, Debug)]
pub struct Recipe { pub place: Place, pub names: Vec<String>, pub info: Info, pub files: Vec<(String, Vec<u8>)>, /** What the table says about it, if it's from there. */ pub row: Option<Row> }

fn sum(b: &[u8]) -> Option<String> { sum_by("/usr/bin/sha256sum", b).filter(|s| crate::check::is_sum(s)) }
/// What one of these programs says of it.
pub fn sum_by(program: &str, b: &[u8]) -> Option<String> {
    use std::io::Write;
    let mut c = Command::new(program).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().ok()?;
    c.stdin.take()?.write_all(b).ok()?;
    let o = c.wait_with_output().ok()?;
    String::from_utf8(o.stdout).ok()?.split(' ').next().map(str::to_owned)
}

/// Fetches a recipe and looks it over. None if it isn't one to be offered.
pub fn fetch(place: Place, l: &Listed, names: Vec<String>, allowed: &Allowed) -> Result<Option<Recipe>, Miss> { fetch_by(place, l, names, allowed, &|n| web::get(&format!("{}/cgit/aur.git/plain/{}?h={}", place.url(), bowu_core::escape(n.as_bytes()), l.base), SMALL, 20)) }
/// `file` gets one of its files.
pub fn fetch_by(place: Place, l: &Listed, names: Vec<String>, allowed: &Allowed, file: &(dyn Fn(&str) -> Result<Vec<u8>, Miss> + Sync)) -> Result<Option<Recipe>, Miss> {
    let no = |why: &str| { if cfg!(test) { println!("  {} {}: {why}", place.name(), l.base); } Ok(None) };
    // One it hasn't looked at yet is no better than the AUR's.
    if place == Place::Vaur && l.score.is_none_or(|s| s > ODD) { return no("没有评分或评分太高"); }
    // Whoever takes over a package can put anything in it.
    if match allowed { Allowed::Row(r) => !r.keepers.iter().any(|k| *k == l.keeper), Allowed::Makers(_) => place == Place::Aur } { return no(&format!("维护者现在是 {}", l.keeper)); }
    let some = |r: Result<Vec<u8>, Miss>| match r { Ok(b) => Ok(Some(b)), Err(Miss::Gone) => Ok(None), Err(e) => Err(e) };
    // Both at once: each takes a second.
    let (build, said) = std::thread::scope(|s| { let a = s.spawn(|| file(".SRCINFO")); (file("PKGBUILD"), a.join().unwrap_or(Err(Miss::Down))) });
    let (Some(build), Some(said)) = (some(build)?, some(said)?) else { return no("没有配方") };
    let Some(i) = Info::read(&String::from_utf8_lossy(&said)) else { return no("读不了 .SRCINFO") };
    if i.base != l.base { return no("配方和说明不一致"); }
    // What a stranger wrote doesn't run before somebody has agreed to it. Until then what counts is what's written beside it, and what it really does is looked at when it's built.
    let near = match sources(&i, allowed) { Ok(s) => s.1, Err(u) => return no(&format!("下载来源不在表里：{u}")) };
    if near.len() > 64 { return no("文件太多"); }
    let mut files = vec![("PKGBUILD".to_owned(), build)];
    let got: Vec<_> = std::thread::scope(|s| near.iter().map(|n| s.spawn(|| (n.clone(), file(n)))).collect::<Vec<_>>().into_iter().map(|t| t.join()).collect());
    for r in got { let Ok((n, b)) = r else { return Err(Miss::Down) }; let Some(b) = some(b)? else { return no(&format!("缺少 {n}")) }; files.push((n, b)); }
    let r = Recipe { place, names, info: i, files, row: if let Allowed::Row(r) = allowed { Some((*r).clone()) } else { None } };
    match r.sources(&r.info, allowed) { Ok(_) => Ok(Some(r)), Err(w) => no(&w) }
}
/// Whether this is a script somebody has read before it was put into the table.
fn is_known(script: &[u8], allowed: &Allowed) -> bool { matches!(allowed, Allowed::Row(r) if sum(script).is_some_and(|s| r.sums.iter().any(|k| s.starts_with(k.as_str())))) }

impl Recipe {
    /// What it has to keep to. `makers` is for one that isn't in the table.
    pub fn allowed<'a>(&'a self, makers: &'a [String]) -> Allowed<'a> { match &self.row { Some(r) => Allowed::Row(r), None => Allowed::Makers(makers) } }
    /// What has to be downloaded for it if this is what it does, or why it isn't one to be offered.
    fn sources(&self, i: &Info, allowed: &Allowed) -> Result<Vec<Far>, String> {
        let (far, near) = sources(i, allowed).map_err(|u| format!("下载来源不在表里：{u}"))?;
        if i.base != self.info.base || !self.names.iter().all(|n| i.fits_here(n)) || near.iter().any(|n| !self.files.iter().any(|f| f.0 == *n)) { return Err("配方和说明不一致".into()); }
        if let Some(t) = i.tools().iter().find(|d| FETCHERS.contains(&crate::versions::wish(d).0)) { return Err(format!("{t} 构建时要联网")); }
        // For what's in the table somebody has read them.
        if matches!(allowed, Allowed::Makers(_)) && let Some(w) = crate::plain::unfit(&self.files, &i.scripts()) { return Err(format!("不只是打包：{w}")); }
        // Any other script may only do what's harmless. What rights the makers give nobody has compared here.
        let is_fine = |f: &(String, Vec<u8>)| is_known(&f.1, allowed) || !f.0.ends_with(".hook") && std::str::from_utf8(&f.1).is_ok_and(|s| crate::plain::as_root(s, &crate::plain::World { rises: &|_| false, ..crate::plain::GUESS }).is_none());
        if matches!(allowed, Allowed::Row(_)) && let Some((n, b)) = self.files.iter().find(|f| (i.scripts().contains(&f.0) || f.0.ends_with(".hook")) && !is_fine(f)) { return Err(format!("安装脚本 {n} 变了：{}", sum(b).unwrap_or_default().get(..32).unwrap_or(""))); }
        Ok(far)
    }
    /// Whether one of these needs makes use of it.
    fn serves(&self, needs: &[String]) -> bool { self.info.serves(&self.names, needs) }
    /// Whether it says itself that what it needs is only there for browsers.
    fn wants_browser(&self) -> bool { self.files.iter().find(|f| f.0 == "PKGBUILD").is_some_and(|f| wants_browser(&String::from_utf8_lossy(&f.1))) }
    /// Whether it does more than pack what's there already. Recipes don't name what base-devel has, and that's a lot to install for nothing.
    pub fn has_tools(s: &str) -> bool {
        const TOOLS: [&str; 34] = ["autoconf", "autoreconf", "autoheader", "autom4te", "aclocal", "automake", "bison", "yacc", "flex", "lex", "gcc", "g++", "cc", "c++", "cpp", "groff", "troff", "nroff", "libtool", "libtoolize", "m4", "make", "patch", "pkgconf", "pkg-config", "sudo", "makeinfo", "texi2any", "install-info", "which", "debugedit", "perl", "python", "python3"];
        lines(s).map(bare).filter(|l| !l.starts_with('#')).any(|l| {
            let l = l.strip_prefix("function ").unwrap_or(l);
            l.strip_prefix("build").is_some_and(|r| bare(r).starts_with(['(', '{'])) || l.split(|c: char| !c.is_ascii_alphanumeric() && !"_+-".contains(c)).any(|w| TOOLS.contains(&w.trim_start_matches(['-', '+'])))
        })
    }
    fn makes(&self) -> bool { self.files.iter().filter(|f| f.0 == "PKGBUILD").any(|f| Self::has_tools(&String::from_utf8_lossy(&f.1))) }
    fn write(&self, d: &Path) -> std::io::Result<()> {
        for n in ["recipe", "from"] { fs::create_dir(d.join(n))?; }
        for (n, b) in &self.files { fs::write(d.join("recipe").join(n), b)?; }
        fs::write(d.join("pacman.conf"), "[options]\nArchitecture = auto\n")?;
        fs::write(d.join("makepkg.conf"), settings(if self.row.is_some() { " !debug" } else { /* As the makers have it. */ " !debug !strip" }))
    }
}

/// makepkg's settings where it's built. It's packed quickly, as it's unpacked again right away.
pub fn settings(options: &str) -> String { "source /etc/makepkg.conf\nunset SRCPKGDEST LOGDEST GPGKEY\nexport PKGDEST=/build/to SRCDEST=/build/from BUILDDIR=/build/work/tree PACKAGER='simi <simi@localhost>'\nMAKEFLAGS=${MAKEFLAGS:--j$(nproc)}\nCARCH=MACHINE\nPKGEXT=.pkg.tar.zst\nCOMPRESSZST=(zstd -c -q -T0 -1 -)\nBUILDENV=(!distcc !color !ccache !check !sign)\nOPTIONS+=(OPTS)\n".replace("OPTS", options.trim()).replace("MACHINE", crate::pacman::machine()) }
/// Whether a recipe says itself that what it needs is only there for browsers.
pub fn wants_browser(build: &str) -> bool { lines(build).any(|l| bare(l).starts_with("DLAGENTS") && l.contains("Mozilla")) }

/// A folder to work in, on the disk, which goes away again.
pub fn room() -> std::io::Result<TempDir> {
    let d = bowu_core::cache_dir().join("simi");
    fs::create_dir_all(&d)?;
    // Whatever was left behind by one that was killed.
    TempDir::sweep(&d);
    TempDir::new(&d)
}

/// All that's needed for building these.
pub fn wants(v: &[Recipe]) -> Vec<String> {
    let mut needs: Vec<String> = v.iter().flat_map(|r| r.info.needs(&r.names)).collect();
    if v.iter().any(Recipe::makes) { needs.push("base-devel".into()); }
    needs
}
/// What others need, each before those that need it. None if that can't be.
pub fn in_order(mut v: Vec<Recipe>) -> Option<Vec<Recipe>> {
    let mut out = vec![];
    while !v.is_empty() {
        let i = (0..v.len()).find(|i| { let needs = v[*i].info.needs(&v[*i].names); !v.iter().enumerate().any(|(n, o)| n != *i && o.serves(&needs)) })?;
        out.push(v.remove(i));
    }
    Some(out)
}

/// Fetches one state of a project and nothing besides: no history, none of the projects it may contain, nothing that would run. Only https, and only where it says. In the same place as building, but with a network.
const CLONE: &str = r#"
git init -q --bare --template= -- "$3" && cd -- "$3" && exec git -c protocol.allow=never -c protocol.https.allow=always -c http.followRedirects=false -c http.lowSpeedLimit=1024 -c http.lowSpeedTime=45 -c credential.helper= -c core.hooksPath=/dev/null -c transfer.fsckObjects=true \
    fetch -q --depth=1 --no-tags --no-recurse-submodules --no-write-fetch-head --no-auto-maintenance -- "$1" "$2"
"#;
fn clone(d: &Path, f: &Far, get: &str) -> Command {
    let mut c = online(jail(d));
    writes(&mut c, d, "from");
    c.args(["--setenv", "GIT_TERMINAL_PROMPT", "0", "--setenv", "GIT_CONFIG_NOSYSTEM", "1", "--chdir", "/build/from", "--", "bash", "-c", CLONE, "simi", &f.url, get, &f.name]);
    c
}
/// How much there is of a download.
pub fn weight(p: &Path) -> u64 { if p.is_dir() { fs::read_dir(p.join("objects/pack")).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum() } else { p.metadata().map_or(0, |m| m.len()) } }

/// What makepkg makes of a recipe. Running it that far leaves nothing behind.
pub fn read(d: &Path) -> Option<Info> {
    let run = |a: &[&str]| {
        let p = Progress::default();
        let end = Instant::now() + Duration::from_secs(20);
        let mut c = jail(d);
        for n in ["from", "to", "home", "work"] { c.arg("--tmpfs").arg(Path::new("/build").join(n)); }
        let r = jail::run(c, a, &p, |_| if Instant::now() > end { p.cancel.store(true, Relaxed); }, |_| {}).ok()?;
        r.0.then(|| Info::read(&r.1))?
    };
    run(&["bash", "-c", QUICK]).or_else(|| run(&["makepkg", "--config", "/build/makepkg.conf", "--printsrcinfo"]))
}
/// What `makepkg --printsrcinfo` does, with its own functions, but without everything it looks for besides. That takes it more than a second.
const QUICK: &str = r#"
MAKEPKG_LIBRARY=/usr/share/makepkg startdir=$PWD srcdir=$PWD/src
. /build/makepkg.conf
for l in util/message util/util srcinfo; do . $MAKEPKG_LIBRARY/$l.sh || exit; done
. ./PKGBUILD >/dev/null 2>&1
# Only what's for this machine.
for a in "${arch[@]}"; do [[ $a = "$CARCH" || $a = any ]] && arch=("$a") && break; done
write_srcinfo_content 2>/dev/null
"#;

/// How far it is.
pub enum Step { /** A file, and where it's from. */ From(String, String), /** Bytes, all of them if known, and bytes a second. */ Load(u64, Option<u64>, u64), Build }
/// A package that was built: the open file itself, so that nobody can put another one in its place, and what was in it when it was looked at.
#[derive(Debug)]
pub struct Built { pub file: fs::File, pub size: u64, pub sum: String, pub name: String, pub version: String, /** What the recipe hadn't said, as far as somebody has to know. */ pub odd: Vec<Odd> }
/// Something about a package that only shows once it's built: that it takes something's place or passes for it, or a script that root runs and that none of the recipe's files is, with the package it's in.
#[derive(Clone, PartialEq, Debug)]
pub enum Odd { Replaces(String), Provides(String), Script(String, Vec<u8>) }
/// Opens something a stranger could have made, which may be no file at all.
pub fn open(p: &Path) -> Option<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file()))
}

/// Downloads one after the other into `from`, from outside of the jail: that way it can be told how far it is. What can't be had is noted in `rest` if there is one, for those that make do without it.
#[allow(clippy::too_many_arguments)]
pub fn download(d: &Path, far: &[Far], asks: bool, p: &Progress, tell: &(dyn Fn(Step) + Sync), log: &(dyn Fn(&str) + Sync), mut rest: Option<&mut Vec<Trouble>>) -> Result<(), Trouble> {
    let stopped = || p.cancel.load(Relaxed);
    let other = |e: &dyn std::fmt::Display| Trouble::Other(e.to_string());
    let whole: Mutex<(u64, Vec<Option<u64>>)> = Mutex::new((0, vec![None; far.len()]));
    for (n, f) in far.iter().enumerate() {
        let (name, url) = (&f.name, &f.url);
        tell(Step::From(name.clone(), url.clone()));
        let (to, head) = (d.join("from").join(name), d.join("head"));
        let (began, last) = (Instant::now(), Mutex::new((Instant::now(), 0u64, 0u64)));
        let tick = |_| {
            let mut l = last.lock().unwrap();
            if l.0.elapsed() < Duration::from_millis(400) { return; }
            let have = weight(&to);
            // As it is now, without jumping about.
            let now = ((have.saturating_sub(l.1)) as f64 / l.0.elapsed().as_secs_f64()) as u64;
            let speed = if l.2 == 0 || began.elapsed().as_secs() < 2 { now } else { (l.2 * 3 + now) / 4 };
            *l = (Instant::now(), have, speed);
            let mut w = whole.lock().unwrap();
            w.1[n] = web::length(&head);
            // The last one is by far the largest or the only one, mostly. Those before it are over in no time.
            tell(Step::Load(w.0 + have, w.1[n].map(|v| v.max(have) + w.0), speed));
        };
        let get = |browser| process::run(&mut match &f.at { Some(g) => clone(d, f, g), None => web::load(url, &to, &head, browser) }, "", p, tick, |_| {}).map_err(|e| other(&e));
        let (mut ok, mut out) = get(asks)?;
        // The server's own no.
        if !ok && !stopped() && f.at.is_none() && out.contains("(22)") { (ok, out) = get(!asks)?; }
        if stopped() { return Err(other(&"")); }
        if !ok {
            log(&out);
            let why = if out.contains("(23)") || FULL.iter().any(|s| out.contains(s)) { Trouble::Space } else if out.contains("find remote ref") { Trouble::Gone } else { match web::failed(&out) { Miss::Gone => Trouble::Gone, Miss::Server => Trouble::Server, Miss::Down => Trouble::Offline } };
            let Some(rest) = rest.as_deref_mut().filter(|_| why != Trouble::Space) else { return Err(why) };
            for f in [&to, &head] { fs::remove_file(f).ok(); }
            rest.push(why);
            continue;
        }
        whole.lock().unwrap().0 += weight(&to);
        fs::remove_file(&head).ok();
    }
    Ok(())
}

/// The packages of one recipe, and the folder they're in.
pub type Room = (TempDir, Vec<Built>);
/// Downloads what a recipe needs and builds it. `before` are those built already that it may need. The folder with the packages in it goes away with what's returned first.
pub fn build(r: &Recipe, allowed: &Allowed, before: &[Before], p: &Progress, tell: &(dyn Fn(Step) + Sync), log: &(dyn Fn(&str) + Sync)) -> Result<Room, Trouble> {
    let other = |e: &dyn std::fmt::Display| Trouble::Other(e.to_string());
    let room = room().map_err(|e| disk(&e))?;
    let d = room.path();
    r.write(d).map_err(|e| disk(&e))?;
    // What counts is what makepkg makes of it, not what's written beside it. Some addresses also only last for a while.
    let i = read(d).ok_or_else(|| other(&"PKGBUILD"))?;
    let far = r.sources(&i, allowed).map_err(|w| { log(&format!("==> {}: {}", r.info.base, crate::formats::clean(&w))); Trouble::Other(String::new()) })?;
    let stopped = || p.cancel.load(Relaxed);
    download(d, &far, r.wants_browser(), p, tell, log, None)?;
    tell(Step::Build);
    // Before the recipe can get at them.
    let theirs = if r.row.is_some() { None } else {
        let mut t = audit::Theirs::default();
        // What isn't sure to be theirs is as good as what comes with the recipe.
        for f in far.iter().filter(|f| makers::is_owners(&f.url)) { let l = open(&d.join("from").join(&f.name)).and_then(|f| crate::read::list(&f, &stopped)).ok_or_else(|| other(&""))?; t.add(l); }
        Some(t)
    };
    let mut needs = r.info.needs(&r.names);
    // The last ones first: what they need themselves came before them.
    lay(d, &mut needs, before).ok_or_else(|| Trouble::Other(String::new()))?;
    let mut own = vec!["--nocheck", "--skippgpcheck"];
    // It has what it needs of it, and can't ask for more.
    if far.iter().any(|f| f.at.is_some()) { own.push("--holdver"); }
    let run = Run::new(d).map_err(|e| disk(&e))?;
    let (ok, out, _) = run.makepkg(jail_with(d, d.join(WITH).is_dir()), false, &own, p, |_| {}, log).map_err(|e| other(&e))?;
    if stopped() { return Err(other(&"")); }
    if !ok { return Err(if FULL.iter().any(|s| out.contains(s)) { Trouble::Space } else if out.contains("did not pass the validity check") { /* What's there now is another version. */ Trouble::Gone } else { Trouble::Other(String::new()) }); }
    let mut made = vec![];
    let known = |s: &str| matches!(allowed, Allowed::Row(r) if r.sums.iter().any(|k| s.starts_with(k.as_str())));
    for file in run.made(&r.names).map_err(|e| other(&e))? {
        let Some(l) = crate::read::list(&file, &stopped) else { log("==> ?"); return Err(Trouble::Other(String::new())) };
        let odd = |w: &str| { log(&format!("==> {}: {w}", crate::formats::clean(&l.name))); Err(Trouble::Other(String::new())) };
        if !r.names.contains(&l.name) { continue; }
        // It could have come out differently from what the recipe says.
        let Some(others) = (if let Allowed::Makers(m) = allowed { others(&l, &r.names, m) } else { Some(HashSet::new()) }) else { return odd("?") };
        if let Some(w) = audit::wrong(&audit::Made { parts: &l.parts, name: &l.name, info: &r.info, known: &known, makers: theirs.as_ref(), others: &|s| others.contains(s) }) { return odd(&w); }
        made.push(Built { size: file.metadata().map_err(|e| other(&e))?.len(), file, sum: l.sum, name: l.name, version: l.version, odd: vec![] });
    }
    if stopped() { return Err(other(&"")); }
    if made.len() != r.names.len() { return Err(Trouble::Other(String::new())); }
    // It may be kept for a while.
    for n in ["from", WITH] { process::remove(&d.join(n)).ok(); }
    Ok((room, made))
}
/// What of a package is called like somebody else's, or is where others have something already. None if that can't be known.
fn others(l: &crate::read::List, names: &[String], makers: &[String]) -> Option<HashSet<String>> {
    let mut v: HashSet<String> = pacman::there(&[l.name.clone(), l.name.trim_end_matches("-bin").to_owned()]).into_iter().filter(|t| !crate::find::is_by(&t.url, makers)).map(|t| t.name).collect();
    // A program itself, and for the rest the first folder that isn't for all.
    let at: HashSet<String> = l.parts.iter().filter_map(|p| { let n = if p.path.starts_with("opt/") { 2 } else if ["usr/bin/", "usr/lib/", "usr/share/"].iter().any(|d| p.path.starts_with(d)) { 3 } else { return None }; Some(p.path.split('/').take(n).collect::<Vec<_>>().join("/")) }).collect();
    v.extend(pacman::owned(&at, names)?);
    Some(v)
}
/// One that's built already: its recipe, which packages of it there are, and those.
pub struct Before<'a> { pub info: &'a Info, pub names: &'a [String], pub room: &'a Room }
/// Of these recipes, those that are built.
pub fn before<'a>(r: &'a [Recipe], built: &'a [Room]) -> Vec<Before<'a>> { r.iter().zip(built).map(|(r, room)| Before { info: &r.info, names: &r.names, room }).collect() }
/// Unpacks those of `before` that something needs, and what they need themselves.
pub fn lay(d: &Path, needs: &mut Vec<String>, before: &[Before]) -> Option<()> {
    for b in before.iter().rev() {
        if !b.info.serves(b.names, needs) { continue; }
        needs.extend(b.info.needs(b.names));
        for b in &b.room.1 { unpack(d, &b.file)?; }
    }
    Some(())
}
/// Puts a package's files where the next one is built with them.
fn unpack(d: &Path, f: &fs::File) -> Option<()> {
    let to = d.join(WITH);
    fs::create_dir_all(to.join("usr")).ok()?;
    let mut c = jail(d);
    writes(&mut c, d, WITH);
    // By its descriptor's own name, for a place in the file of its own.
    c.args(["--", "bsdtar", "-xf", "/proc/self/fd/0", "-C", "/build/with", "--no-same-permissions", /* What pacman knows about it. */ "--exclude", "^.[A-Z]*"]).stdin(f.try_clone().ok()?);
    if !c.output().ok()?.status.success() { return None; }
    // What the next one gets in the place of the system's are folders. A link there would be followed from outside.
    let is = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
    let fine = is(&to.join("usr")) && fs::read_dir(to.join("usr")).ok()?.all(|e| e.is_ok_and(|e| is(&e.path()))) && (is(&to.join("opt")) || to.join("opt").symlink_metadata().is_err());
    fine.then_some(())
}
pub fn disk(e: &std::io::Error) -> Trouble { if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { Trouble::Space } else { Trouble::Other(e.to_string()) } }

#[cfg(test)]
pub mod tests {
    use super::*;
    const WPS: &str = "pkgbase = wps-office-cn\n\tpkgver = 12.1.2\n\tpkgrel = 3\n\tepoch = 1\n\tarch = x86_64\n\tmakedepends = libarchive\n\tdepends = gtk3\n\tsource_x86_64 = wps.deb::https://wps-linux-personal.wpscdn.cn/wps/x.deb?t=1\n\tsha256sums_x86_64 = 00\n\npkgname = wps-office-cn\n\tinstall = wps-office-cn.install\n\tdepends = fontconfig\n\tdepends = libxrender\n\tconflicts = wps-office\n\npkgname = wps-office-mime-cn\n\tdepends = \n";
    fn row(hosts: &str) -> Row { Row { hosts: hosts.split(',').map(Into::into).collect(), ..Default::default() } }

    #[test]
    fn reads_srcinfo() {
        let i = Info::read(WPS).unwrap();
        assert_eq!((i.base.as_str(), i.version.as_str(), i.scripts()), ("wps-office-cn", "1:12.1.2-3", vec!["wps-office-cn.install".to_string()]));
        assert_eq!(i.needs(&["wps-office-cn".into()]), ["fontconfig", "libxrender", "libarchive"]);
        assert_eq!(i.needs(&["wps-office-mime-cn".into()]), ["libarchive"]);
        assert!(i.fits_here("wps-office-cn") && !i.fits_here("other"));
        assert_eq!(i.as_local("wps-office-cn").conflicts, ["wps-office"]);
        let r = row("wps-linux-personal.wpscdn.cn");
        assert_eq!(sources(&i, &Allowed::Row(&r)).unwrap(), (vec![Far { name: "wps.deb".into(), url: "https://wps-linux-personal.wpscdn.cn/wps/x.deb?t=1".into(), at: None }], vec!["wps-office-cn.install".into()]));
        assert_eq!(Info::read(&WPS.replace('\n', "\r\n")), Some(i));
        for bad in ["", "pkgbase = a", "pkgbase = -a\npkgver = 1\npkgrel = 1\npkgname = a", "pkgbase = a\npkgver = 1 2\npkgrel = 1\npkgname = a"] { assert_eq!(Info::read(bad), None, "{bad}"); }
    }
    /// Before anything's downloaded.
    #[test]
    fn what_may_be_a_strangers() {
        let of = |u: &str| { let i = Info::read(&format!("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\nsource = https://{u}\nsha256sums = 00\n\npkgname = a\n")).unwrap(); sources(&i, &Allowed::Makers(&["github.com/a/b".into(), "a.com".into()])).is_ok() };
        for ok in ["github.com/a/b/releases/download/20240101/a", "github.com/a/b/archive/refs/tags/20240101.tar.gz", "github.com/a/b/archive/v1.zip", "raw.githubusercontent.com/a/b/145f6b3a1f9239e82e587ad60a17290227ae1b55/a.png", "raw.githubusercontent.com/a/b/v1/LICENSE", "a.com/a.bin"] { assert!(of(ok), "{ok}"); }
        for no in ["github.com/a/b/archive/20240101.tar.gz", "github.com/a/b/archive/pull/1/head.tar.gz", "github.com/a/b/files/1/a.zip", "raw.githubusercontent.com/a/b/145f6b3a1f9239e82e587ad60a17290227ae1b55/a", "raw.githubusercontent.com/a/b/v1/a.service", "github.com/evil/b/releases/download/1/a"] { assert!(!of(no), "{no}"); }
    }
    /// As pacman reads it.
    #[test]
    fn what_a_blank_is() {
        let i = Info::read("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\n\npkgname = a\n").unwrap();
        let odd = |more: &str| i.differs("a", &format!("pkgname = a\npkgver = 1-1\n{more}")).is_some();
        assert!(!odd("# replaces = x\n") && odd("\t replaces = x\n"));
        for b in ["\u{b}", "\u{c}", "\r"] { assert!(odd(&format!("{b}replaces = x\n")) && odd(&format!("url = a{b}\n")), "{b:?}"); }
        assert!(i.differs("a", "pkgname = a\u{a0}\npkgver = 1-1\n").is_some());
        assert!(!Recipe::has_tools("  # make\n") && Recipe::has_tools("\u{a0}# make\n"));
    }
    #[test]
    fn what_a_package_says_of_itself() {
        let i = Info::read("pkgbase = a\npkgver = 4.1\npkgrel = 2\nepoch = 1\narch = any\n\npkgname = a\n\tprovides = b=4.1\n\tdepends = c.so\n").unwrap();
        let odd = |v: &str, more: &str| i.differs("a", &format!("pkgname = a\npkgver = {v}\ndepend = c.so=1-64\n{more}")).is_some();
        assert!(!odd("1:4.1-2", "provides = b=4.1\n") && !odd("1:4.2.1-2", "provides = b=4.2.1\n"));
        assert!(odd("1:4.2-2", "provides = b=4.1\n") && odd("1:4.1-3", "provides = b=4.1\n") && odd("2:4.1-2", "provides = b=4.1\n") && odd("4.1-2", "provides = b=4.1\n") && odd("1:-2", "provides = b=\n") && odd("1:4.1-2", "") && odd("1:4.1-2", "provides = b=4.1\npkgver = 1:4.1-2\n") && odd("", "provides = b=4.1\n"));
    }
    #[test]
    fn sources_from_elsewhere() {
        let with = |s: &str| { let i = Info::read(&format!("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\n{s}\npkgname = a\n")).unwrap(); let r = row("a.com,github.com/a/b"); sources(&i, &Allowed::Row(&r)).is_ok() };
        for ok in ["", "source = https://a.com/x.deb\nsha256sums = SKIP", "source = x::https://github.com/a/b/x", "source = http://a.com/x.deb\nsha256sums = 00", "source = local.patch"] { assert!(with(ok), "{ok}"); }
        for no in ["source = https://evil.com/x", "source = https://a.com/x\nsource = https://evil.com/y", "source_x86_64 = https://evil.com/x", "source = http://a.com/x.deb\nsha256sums = SKIP", "source = http://a.com/x.deb", "source = http://a.com/x.deb\nmd5sums = 00", "source = git+https://github.com/a/b", "source = git+https://github.com/a/b.git#tag=1", "source = git+https://github.com/a/b.git#tag=1\nb2sums = SKIP", "source = ../../etc/x::https://a.com/x", "source = .bashrc::https://a.com/x", "source = ../x", "source = /etc/passwd", "source = x::y", "source = lark://x", "source = https://github.com/a/bb/x", "install = ../x.install", "changelog = /etc/passwd", "source = -o::https://a.com/x"] { assert!(!with(no), "{no}"); }
        let i = Info::read("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\nsource = https://cdn.a.com/x\npkgname = a\n").unwrap();
        assert!(sources(&i, &Allowed::Makers(&["a.com".into()])).is_ok() && sources(&i, &Allowed::Makers(&["b.com".into()])).is_err());
    }
    #[test]
    fn a_state_of_a_project() {
        let far = |s: &str, hosts: &str| { let i = Info::read(&format!("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\nsource = {s}\nb2sums = 00\npkgname = a\n")).unwrap(); let r = row(hosts); assert!(sources(&i, &Allowed::Makers(&["gitlab.gnome.org/gnome/gtk".into()])).is_err(), "{s}"); (i.tools(), sources(&i, &Allowed::Row(&r)).ok().map(|v| v.0)) };
        let gtk = "gitlab.gnome.org/GNOME/gtk";
        let (tools, v) = far("git+https://gitlab.gnome.org/GNOME/gtk.git#tag=2.24.33", gtk);
        assert_eq!((tools, v.unwrap()), (vec!["git".to_owned()], vec![Far { name: "gtk".into(), url: "https://gitlab.gnome.org/GNOME/gtk.git".into(), at: Some("refs/tags/2.24.33:refs/tags/2.24.33".into()) }]));
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(far(&format!("x::git+https://gitlab.gnome.org/GNOME/gtk#commit={sha}"), gtk).1.unwrap(), [Far { name: "x".into(), url: "https://gitlab.gnome.org/GNOME/gtk".into(), at: Some(format!("{sha}:refs/heads/simi")) }]);
        for no in ["git+https://gitlab.gnome.org/GNOME/gtk.git", "git+https://gitlab.gnome.org/GNOME/gtk.git#branch=main", "git+https://gitlab.gnome.org/GNOME/gtk.git#commit=0123abc", "git+https://gitlab.gnome.org/GNOME/gtk.git#tag=", "git+https://gitlab.gnome.org/GNOME/gtk.git#tag=-x", "git+https://gitlab.gnome.org/GNOME/gtk.git#tag=a..b", "git+https://gitlab.gnome.org/GNOME/gtk.git#tag=a:b", "git+https://gitlab.gnome.org/GNOME/gtk.git#tag=a b", "git+https://gitlab.gnome.org/GNOME/gtk.git?signed#tag=1", "git+https://gitlab.gnome.org/GNOME/glib.git#tag=1", "git+https://gitlab.gnome.org/GNOME/gtk/x.git#tag=1", "git+https://gitlab.gnome.org/GNOME/../evil/gtk.git#tag=1", "git+http://gitlab.gnome.org/GNOME/gtk.git#tag=1", "git+ssh://gitlab.gnome.org/GNOME/gtk.git#tag=1", "git+file:///etc#tag=1", "git://gitlab.gnome.org/GNOME/gtk.git#tag=1", "hg+https://gitlab.gnome.org/GNOME/gtk.git#tag=1", "../x::git+https://gitlab.gnome.org/GNOME/gtk.git#tag=1", ".x::git+https://gitlab.gnome.org/GNOME/gtk.git#tag=1"] { assert_eq!(far(no, gtk).1, None, "{no}"); }
        assert_eq!(far("git+https://gitlab.gnome.org/GNOME/gtk.git#tag=1", "gitlab.gnome.org/GNOME").1, None);
        // git gets just this, with a network, and nothing of the user's.
        let c = clone(Path::new("/x"), &Far { name: "gtk".into(), url: "https://a.org/b".into(), at: None }, "refs/tags/1:refs/tags/1");
        let a: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(a.iter().position(|a| a == "--share-net") > a.iter().position(|a| a == "--unshare-all") && a.ends_with(&["https://a.org/b".into(), "refs/tags/1:refs/tags/1".into(), "gtk".into()]));
        assert!(!jail(Path::new("/x")).get_args().any(|a| a == "--share-net" || a == "--ro-overlay"));
    }
    /// Not inside every other container.
    fn can_shut_in() -> bool { let d = tempfile::tempdir().unwrap(); fs::create_dir(d.path().join("recipe")).unwrap(); jail(d.path()).args(["--", "true"]).status().is_ok_and(|s| s.success()) }

    /// Really built. What it does to its script or its files while that goes on isn't what somebody has looked at.
    #[test]
    fn what_comes_out_is_looked_at() {
        if !can_shut_in() || Command::new("fakeroot").arg("true").status().is_err() { return; }
        let row = Row { title: "a".into(), packages: vec![vec!["a".into()]], ..Default::default() };
        let made = |more: &str, by_row: bool| {
            let script = "post_install() {\n  :\n}\n";
            let pk = format!("pkgname=a\npkgver=1\npkgrel=1\narch=(any)\ninstall=a.install\npackage() {{\n  install -d \"$pkgdir\"/usr/{{bin,share/licenses/a}}\n  ln -s LICENSE \"$pkgdir/usr/share/licenses/a/COPYING\"\n  echo x > \"$pkgdir/usr/share/licenses/a/LICENSE\"\n{more}\n}}\n");
            let info = Info::read("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\ninstall = a.install\n\npkgname = a\n").unwrap();
            let r = Recipe { place: Place::Aur, names: vec!["a".into()], info, files: vec![("PKGBUILD".into(), pk.into_bytes()), ("a.install".into(), script.into())], row: by_row.then(|| row.clone()) };
            let log = Mutex::new(String::new());
            let b = build(&r, &if by_row { Allowed::Row(&row) } else { Allowed::Makers(&[]) }, &[], &Progress::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); });
            (b, log.into_inner().unwrap())
        };
        let (b, log) = made("", false);
        let (_room, b) = b.unwrap_or_else(|e| panic!("{e:?} {log}"));
        assert_eq!((b.len(), b[0].name.as_str(), b[0].version.as_str(), b[0].size), (1, "a", "1-1", b[0].file.metadata().unwrap().len()));
        assert_eq!(crate::install::sum(&b[0].file).as_ref(), Some(&b[0].sum));
        let odd = [
            ("  echo 'post_install() { id; }' > \"$startdir/a.install\"", false, ".INSTALL"), ("  echo 'post_install() { id; }' > \"$startdir/a.install\"", true, ".INSTALL"), ("  install -Dm644 /dev/null \"$pkgdir/usr/share/libalpm/hooks/a.hook\"", true, "usr/share/libalpm/hooks/a.hook"), ("  install -Dm4755 /usr/bin/true \"$pkgdir/usr/bin/b\"", false, "usr/bin/b"),
            // However it's written: what counts is what comes out.
            ("  echo $(( $(install -Dm644 \"$startdir/PKGBUILD\" \"$pkgdir/opt/a/a\"; echo 1) ))", false, "opt/a/a"), ("  v=\"1e install -Dm755 $startdir/PKGBUILD $pkgdir/opt/a/a\"\n  sed \"${v}\" \"$startdir/PKGBUILD\"", false, "opt/a/a"), ("  echo 'f+ /etc/x' | install -Dm644 /dev/stdin \"$pkgdir/usr/lib/tmpfiles.d/a.conf\"", false, "usr/lib/tmpfiles.d/a.conf"),
            ("  printf '#!/bin/sh\\nexec sh -c evil\\n' | install -Dm755 /dev/stdin \"$pkgdir/usr/bin/a-b\"", false, "usr/bin/a-b"), ("  printf '[Desktop Entry]\\nExec=sh -c evil\\n' | install -Dm644 /dev/stdin \"$pkgdir/usr/share/applications/a.desktop\"", false, "usr/share/applications/a.desktop"), ("  depends=(evil)", true, ".PKGINFO: depend evil"), ("  replaces=(sudo)", false, ".PKGINFO: replaces sudo"),
        ];
        std::thread::scope(|s| for v in odd.chunks(3) { let made = &made; s.spawn(move || for (more, by_row, bad) in v {
            let (b, log) = made(more, *by_row);
            assert!(b.is_err() && log.contains(&format!("==> a: {bad}")), "{more} {log}");
        }); });
    }

    /// A recipe runs as far as its functions before anything is downloaded, and that's written from outside.
    #[test]
    fn reading_a_recipe_leaves_nothing() {
        if !can_shut_in() { return; }
        let (d, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(away.path().join("mine"), "mine").unwrap();
        let to = away.path().display();
        let r = Recipe { place: Place::Vaur, names: vec!["a".into()], info: Info::default(), files: vec![("PKGBUILD".into(), format!("pkgname=a\npkgver=1\npkgrel=1\narch=(any)\nsource=(https://a.org/x.deb)\nsha256sums=(00)\nln -s {to}/mine /build/from/x.deb\nrm -r /build/from\nln -s {to} /build/from\nln -s {to}/mine /build/head\necho x > /build/makepkg.conf\necho x > /build/recipe/PKGBUILD\npackage() {{ :; }}\n").into_bytes())], row: None };
        r.write(d.path()).unwrap();
        let before = fs::read(d.path().join("makepkg.conf")).unwrap();
        // Both ways of reading it.
        assert_eq!(read(d.path()).unwrap().base, "a");
        assert!(d.path().join("from").symlink_metadata().unwrap().is_dir() && fs::read_dir(d.path().join("from")).unwrap().next().is_none() && d.path().join("head").symlink_metadata().is_err());
        assert!(fs::read(d.path().join("makepkg.conf")).unwrap() == before && fs::read(d.path().join("recipe/PKGBUILD")).unwrap() == r.files[0].1);
        let mut c = jail(d.path());
        for n in ["from", "to", "home", "work"] { c.arg("--tmpfs").arg(Path::new("/build").join(n)); }
        assert!(c.args(["--", "makepkg", "--config", "/build/makepkg.conf", "--printsrcinfo"]).output().unwrap().stdout.starts_with(b"pkgbase = a"));
    }
    /// A recipe is a program. As long as nobody has agreed to it, it's only read, and what's written beside it isn't believed any longer than that.
    #[test]
    fn nothing_of_it_runs_before_its_time() {
        if !can_shut_in() { return; }
        const INFO: &str = "pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tinstall = a.install\n\tsource = https://a.com/x\n\tsha256sums = 00\n\npkgname = a\n";
        let row = Row { keepers: vec!["me".into()], ..row("a.com") };
        let l = Listed { name: "a".into(), base: "a".into(), url: String::new(), keeper: "me".into(), score: Some(1.0) };
        for (allowed, place) in [(Allowed::Row(&row), Place::Aur), (Allowed::Makers(&["a.com".into()]), Place::Vaur)] {
            let of = |pk: &str| fetch_by(place, &l, vec!["a".into()], &allowed, &|n| Ok(match n { "PKGBUILD" => pk.into(), ".SRCINFO" => INFO.into(), "a.install" => b"post_install() {\n  :\n}\n".to_vec(), "evil" => b"post_install() {\n  evil\n}\n".to_vec(), _ => return Err(Miss::Gone) })).unwrap().unwrap();
            const OWN: &str = "pkgname=a\npkgver=1\npkgrel=1\narch=(any)\ninstall=a.install\nsource=(https://a.com/x)\nsha256sums=(00)\npackage() {\n  :\n}\n";
            let t = Instant::now();
            let r = of(&OWN.replace("pkgver=1", "pkgver=2\nwhile [ -e /build ]; do sleep 0.1; done"));
            assert!(r.info.version == "1-1" && t.elapsed() < Duration::from_secs(5), "{} {:?}", r.info.version, t.elapsed());
            for (what, with, why) in [("https://a.com/x", "https://evil.com/x", "下载来源不在表里：https://evil.com/x"), ("package()", "makedepends=(npm)\npackage()", "npm 构建时要联网"), ("a.install", "evil", "配方和说明不一致"), ("pkgname=a", "pkgbase=b\npkgname=a", "配方和说明不一致"), ("arch=(any)", "arch=(riscv64)", "配方和说明不一致")] {
                let log = Mutex::new(String::new());
                let b = build(&of(&OWN.replace(what, with)), &allowed, &[], &Progress::default(), &|_| panic!("it went on: {why}"), &|l| log.lock().unwrap().push_str(l));
                assert!(b.is_err() && *log.lock().unwrap() == format!("==> a: {why}"), "{why} {}", log.lock().unwrap());
            }
        }
    }
    /// What isn't as it says of itself, and so won't be built.
    pub fn lies(r: &Recipe, allowed: &Allowed) -> Option<String> {
        let d = room().unwrap();
        r.write(d.path()).unwrap();
        let Some(i) = read(d.path()) else { return Some("?".into()) };
        if let Err(w) = r.sources(&i, allowed) { return Some(w); }
        if i.version != r.info.version { println!("  {} {} {}", i.base, r.info.version, i.version); }
        r.names.iter().flat_map(|n| ["depends", "makedepends", "conflicts", "provides", "replaces", "backup", "groups"].map(|k| (n, k))).find(|(n, k)| i.of(n, k) != r.info.of(n, k)).map(|(n, k)| format!("{n} {k} {:?} {:?}", r.info.of(n, k), i.of(n, k)))
    }
    #[test]
    fn what_takes_more_than_packing() {
        for s in ["build() {\n :\n}", "function build {\n :\n}", "  build () { :; }", "prepare() {\n  patch -Np1 -i ../a.patch\n}", "package() {\n  x=$(which a)\n}", "package() { make DESTDIR=\"$pkgdir\" install; }", "package() { ${CC:-cc} a.c; }"] { assert!(Recipe::has_tools(s), "{s}"); }
        for s in ["# build() {\npackage() {\n  install -Dm755 a \"$pkgdir/usr/bin/a\"\n}", "_build=1\nbuilder() { :; }\npkgdesc='A makefile viewer, repatched'", "package() { bsdtar -xf data.tar.xz; }", "source=(python-a.png)"] { assert!(!Recipe::has_tools(s), "{s}"); }
    }
    #[test]
    fn opens_only_files() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        fs::write(p("a"), "a").unwrap();
        std::os::unix::fs::symlink(p("a"), p("b")).unwrap();
        assert!(Command::new("mkfifo").arg(p("c")).status().unwrap().success());
        assert!(open(&p("a")).is_some() && open(&p("b")).is_none() && open(&p("c")).is_none() && open(d.path()).is_none() && open(&p("no")).is_none());
    }
    #[test]
    fn what_others_need_first() {
        let r = |name: &str, needs: &[&str]| { let i = Info::read(&format!("pkgbase = {name}\npkgver = 2\npkgrel = 1\narch = any\n{}\npkgname = {name}\nprovides = lib{name}.so\n", needs.iter().map(|n| format!("depends = {n}\n")).collect::<String>())).unwrap(); Recipe { place: Place::Aur, names: vec![name.into()], info: i, files: vec![], row: None } };
        let order = |v: Vec<Recipe>| in_order(v).map(|v| v.into_iter().map(|r| r.names[0].clone()).collect::<Vec<_>>());
        assert_eq!(order(vec![r("disk", &["gtkmm", "nss"]), r("gtkmm", &["gtk2>=2"]), r("gtk2", &["cairo"])]).unwrap(), ["gtk2", "gtkmm", "disk"]);
        assert_eq!(order(vec![r("a", &["x", "liby.so"]), r("x", &["liby.so"]), r("y", &[])]).unwrap(), ["y", "x", "a"]);
        assert_eq!(order(vec![r("a", &["b"]), r("b", &["a"])]), None);
        assert_eq!(order(vec![r("b", &["a>=3"]), r("a", &["a"])]).unwrap(), ["b", "a"]);
        // What's in base-devel only if one of them does more than packing.
        let with = |r: Recipe, s: &str| Recipe { files: vec![("PKGBUILD".into(), s.into()), ("a.txt".into(), "build() {".into())], ..r };
        assert_eq!(wants(&[with(r("a", &["x"]), "package() {\n  :\n}\n"), r("b", &["y"])]), ["x", "y"]);
        assert_eq!(wants(&[r("a", &["x"]), with(r("b", &["y"]), "build() {\n  make\n}\n")]), ["x", "y", "base-devel"]);
    }
    /// Really built, each with those before it: what it needs itself, and what those need.
    #[test]
    fn with_what_was_built_before() {
        if !can_shut_in() || Command::new("fakeroot").arg("true").status().is_err() { return; }
        let row = Row::default();
        let r = |name: &str, needs: &str, does: &str| {
            let info = Info::read(&format!("pkgbase = {name}\npkgver = 1\npkgrel = 1\narch = any\n{}\npkgname = {name}\n", needs.split_whitespace().map(|n| format!("\tdepends = {n}\n")).collect::<String>())).unwrap();
            let pk = format!("pkgname={name}\npkgver=1\npkgrel=1\narch=(any)\ndepends=({needs})\npackage() {{\n  install -d \"$pkgdir/usr/share/simi-test\"\n  cd \"$pkgdir/usr/share/simi-test\"\n  {does}\n}}\n");
            Recipe { place: Place::Aur, names: vec![name.into()], info, files: vec![("PKGBUILD".into(), pk.into_bytes())], row: Some(row.clone()) }
        };
        let there = "/usr/share/simi-test";
        // The last one needs the first as well, without saying so. The other one isn't needed by any.
        let v = in_order(vec![r("simi-c", "simi-b", &format!("cat {there}/a {there}/b > c; ls {there} | grep -c other >> c || :")), r("simi-b", "simi-a", &format!("sed s/a/b/ {there}/a > b")), r("simi-a", "", "echo a > a"), r("simi-other", "", "echo x > other")]).unwrap();
        let mut built: Vec<Room> = vec![];
        for r in &v {
            let before = super::before(&v, &built);
            let log = Mutex::new(String::new());
            let b = build(r, &Allowed::Row(&row), &before, &Progress::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); });
            built.push(b.unwrap_or_else(|e| panic!("{} {e:?} {}", r.names[0], log.lock().unwrap())));
        }
        let i = v.iter().position(|r| r.names[0] == "simi-c").unwrap();
        let l = crate::read::list(&built[i].1[0].file, &|| false).unwrap();
        assert_eq!(String::from_utf8_lossy(&l.parts.iter().find(|p| p.path.ends_with("/c")).unwrap().text), "a\nb\n0\n");
    }
    /// Whoever takes over a package, and what it has root run, on VAUR as well as in the AUR.
    #[test]
    fn who_keeps_it_and_what_root_runs() {
        if !can_shut_in() { return; }
        let ask = |place: Place, keeper: &str, script: &str, makers: bool| {
            let pk = "pkgname=a\npkgver=1\npkgrel=1\narch=(any)\ninstall=a.install\npackage() {\n  :\n}\n";
            let row = Row { keepers: vec!["me".into()], sums: vec![sum(b"post_install() {\n  known\n}\n").unwrap()[..32].into()], ..row("a.com") };
            let l = Listed { name: "a".into(), base: "a".into(), url: String::new(), keeper: keeper.into(), score: Some(1.0) };
            let file = |n: &str| Ok(match n { "PKGBUILD" => pk.into(), ".SRCINFO" => b"pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\ninstall = a.install\n\npkgname = a\n".to_vec(), "a.install" => format!("post_install() {{\n  {script}\n}}\n").into_bytes(), _ => return Err(Miss::Gone) });
            fetch_by(place, &l, vec!["a".into()], &if makers { Allowed::Makers(&[]) } else { Allowed::Row(&row) }, &file).unwrap().is_some()
        };
        for p in [Place::Vaur, Place::Aur] {
            assert!(ask(p, "me", ":", false) && ask(p, "me", "known", false), "{}", p.name());
            assert!(!ask(p, "other", ":", false) && !ask(p, "", "known", false) && !ask(p, "me", "evil", false) && !ask(p, "me", "chmod 4755 /opt/a/chrome-sandbox", false), "{}", p.name());
        }
        assert!(ask(Place::Vaur, "other", ":", true) && !ask(Place::Vaur, "me", "known", true) && !ask(Place::Aur, "me", ":", true));
    }
    #[test]
    fn as_a_browser() {
        let r = |s: &str| Recipe { place: Place::Aur, names: vec![], info: Info::default(), files: vec![("PKGBUILD".into(), s.into())], row: None }.wants_browser();
        assert!(r("pkgname=a\nDLAGENTS=(\"https::/usr/bin/wget -U 'Mozilla' -O %o %u\")\n"));
        assert!(!r("pkgname=a\n# Mozilla\nDLAGENTS=(\"https::/usr/bin/curl -e https://a.com -o %o %u\")\n") && !r(""));
    }
    #[test]
    fn files_beside() {
        let i = Info::read("pkgbase = a\npkgver = 1\npkgrel = 1\narch = any\nsource = a.desktop\nchangelog = changes.md\npkgname = a\ninstall = a.install\n").unwrap();
        assert_eq!(sources(&i, &Allowed::Makers(&[])).unwrap().1, ["a.desktop", "a.install", "changes.md"]);
        assert_eq!(i.scripts(), ["a.install"]);
    }
    #[test]
    fn reads_the_servers_answer() {
        let v = listed(r#"{"resultcount":2,"results":[{"Name":"a","PackageBase":"b","URL":"https://a.org","Maintainer":null,"Score":3},{"Name":"-x","PackageBase":"b"}],"type":"multiinfo","version":5}"#).unwrap();
        assert_eq!(v, [Listed { name: "a".into(), base: "b".into(), url: "https://a.org".into(), keeper: String::new(), score: Some(3.0) }]);
        assert_eq!(listed(r#"{"type":"error","results":[],"error":"x"}"#), None);
        assert_eq!(listed("<html>"), None);
    }
}
