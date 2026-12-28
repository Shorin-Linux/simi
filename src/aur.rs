//! Recipes from the AUR and from VAUR, a copy of it whose recipes were looked through before. What one says is only believed once makepkg has read it where it can't do anything, and it's built the same way.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use bowu_core::ops::Progress;
use bowu_core::process::{self, TempDir};

use crate::makers;
use crate::pacman::{FULL, Local, Trouble};
use crate::table::Row;
use crate::web::{self, Json, Miss};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place { Vaur, Aur }
impl Place {
    fn url(self) -> &'static str { match self { Place::Vaur => "https://vaur.butterfly.so", Place::Aur => "https://aur.archlinux.org" } }
    pub fn name(self) -> &'static str { match self { Place::Vaur => "VAUR", Place::Aur => "AUR" } }
}

/// VAUR rates what it has looked through from 1, harmless, to 10. It holds the worst back, but not all that's odd.
const ODD: f64 = 5.0;
const SMALL: usize = 4 << 20;
/// What they build with these gets half of itself from the network then, where nobody checks it. There's no network when building.
const FETCHERS: [&str; 13] = ["npm", "pnpm", "yarn", "nodejs", "corepack", "cargo", "rust", "rustup", "go", "dotnet-sdk", "fvm", "maven", "gradle"];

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
        for l in s.lines() {
            let l = l.trim();
            let Some((k, v)) = l.split_once('=').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, _)| !k.starts_with('#')) else { continue };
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
    fn of(&self, name: &str, key: &str) -> Vec<String> {
        let e = self.each.iter().find(|e| e.0 == name);
        [key.to_owned(), format!("{key}{}", Self::arch())].iter().flat_map(|k| e.and_then(|e| e.1.get(k)).or_else(|| self.all.get(k)).cloned().unwrap_or_default()).collect()
    }
    fn fits_here(&self, name: &str) -> bool { self.each.iter().any(|e| e.0 == name) && self.of(name, "arch").iter().any(|a| a == "any" || a == crate::pacman::machine()) }
    pub fn as_local(&self, name: &str) -> Local { Local { name: name.into(), version: self.version.clone(), conflicts: self.of(name, "conflicts"), provides: self.of(name, "provides"), ..Default::default() } }
    /// What has to be there to build and run these.
    pub fn needs(&self, names: &[String]) -> Vec<String> {
        let mut v: Vec<String> = names.iter().flat_map(|n| self.of(n, "depends")).collect();
        v.extend(self.tools());
        v
    }
    fn tools(&self) -> Vec<String> {
        let mut v: Vec<String> = ["makedepends".to_owned(), format!("makedepends{}", Self::arch())].iter().filter_map(|k| self.all.get(k)).flatten().cloned().collect();
        if self.sources().iter().any(|s| s.0.contains(GIT)) && !v.iter().any(|t| t == "git") { v.push("git".into()); }
        v
    }
    /// Each source, and whether its contents are checked against a sum.
    fn sources(&self) -> Vec<(String, bool)> {
        let mut out = vec![];
        for end in [String::new(), Self::arch()] {
            let sums: Vec<&Vec<String>> = ["sha256", "sha384", "sha512", "b2", "sha224"].iter().filter_map(|k| self.all.get(&format!("{k}sums{end}"))).collect();
            for (i, s) in self.all.get(&format!("source{end}")).into_iter().flatten().enumerate() { out.push((s.clone(), sums.iter().any(|v| v.get(i).is_some_and(|s| s != "SKIP")))); }
        }
        out
    }
    fn scripts(&self) -> Vec<String> { self.beside("install") }
    /// Files named by a key instead of among the sources.
    fn beside(&self, key: &str) -> Vec<String> {
        let mut v: Vec<String> = self.all.get(key).into_iter().chain(self.each.iter().filter_map(|e| e.1.get(key))).flatten().cloned().collect();
        v.sort();
        v.dedup();
        v
    }
}

fn is_file_name(s: &str) -> bool { !s.is_empty() && s.len() < 200 && !s.starts_with('-') && s != "." && s != ".." && !s.contains(['/', '\\', '\0']) && !s.chars().any(char::is_control) }

/// Where a recipe may get its files from.
pub enum Allowed<'a> { /** These places. */ Row(&'a Row), /** Whoever made what was downloaded. */ Makers(&'a [String]) }

/// Something to download, and what it'll be called.
#[derive(PartialEq, Debug)]
struct Far { name: String, url: String, /** What of a project's repository, as git asks for it. */ at: Option<String> }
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
        let ok = match allowed { Allowed::Row(r) => makers::is_at(&url, &r.hosts), Allowed::Makers(m) => makers::maker(&url).is_some_and(|w| m.contains(&w)) };
        if !ok { return no(); }
        far.push(Far { name, url, at: None });
    }
    if let Some(n) = near.iter().find(|n| !is_file_name(n)) { return Err(n.clone()); }
    near.sort();
    near.dedup();
    Ok((far, near))
}

/// All it takes to build one or more packages.
#[derive(Clone, Debug)]
pub struct Recipe { pub place: Place, pub names: Vec<String>, pub info: Info, files: Vec<(String, Vec<u8>)>, /** What the table says about it, if it's from there. */ pub row: Option<Row> }

fn sum(b: &[u8]) -> Option<String> {
    use std::io::Write;
    let mut c = Command::new("/usr/bin/sha256sum").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().ok()?;
    c.stdin.take()?.write_all(b).ok()?;
    let o = c.wait_with_output().ok()?;
    String::from_utf8(o.stdout).ok()?.get(..64).filter(|s| crate::check::is_sum(s)).map(str::to_owned)
}

/// Fetches a recipe and looks it over. None if it isn't one to be offered.
pub fn fetch(place: Place, l: &Listed, names: Vec<String>, allowed: &Allowed) -> Result<Option<Recipe>, Miss> {
    let no = |why: &str| { if cfg!(test) { println!("  {} {}: {why}", place.name(), l.base); } Ok(None) };
    // One it hasn't looked at yet is no better than the AUR's.
    if place == Place::Vaur && l.score.is_none_or(|s| s > ODD) { return no("没有评分或评分太高"); }
    // Whoever takes over a package can put anything in it.
    if place == Place::Aur && !matches!(allowed, Allowed::Row(r) if r.keepers.iter().any(|k| *k == l.keeper)) { return no(&format!("维护者现在是 {}", l.keeper)); }
    let file = |n: &str| web::get(&format!("{}/cgit/aur.git/plain/{}?h={}", place.url(), bowu_core::escape(n.as_bytes()), l.base), SMALL, 20);
    let some = |r: Result<Vec<u8>, Miss>| match r { Ok(b) => Ok(Some(b)), Err(Miss::Gone) => Ok(None), Err(e) => Err(e) };
    // Both at once: each takes a second.
    let (build, said) = std::thread::scope(|s| { let a = s.spawn(|| file(".SRCINFO")); (file("PKGBUILD"), a.join().unwrap_or(Err(Miss::Down))) });
    let (Some(build), Some(said)) = (some(build)?, some(said)?) else { return no("没有配方") };
    let Some(i) = Info::read(&String::from_utf8_lossy(&said)) else { return no("读不了 .SRCINFO") };
    let near = match sources(&i, allowed) { Ok(s) => s.1, Err(u) => return no(&format!("下载来源不在表里：{u}")) };
    if near.len() > 64 { return no("文件太多"); }
    let mut files = vec![("PKGBUILD".to_owned(), build)];
    let got: Vec<_> = std::thread::scope(|s| near.iter().map(|n| s.spawn(|| (n.clone(), file(n)))).collect::<Vec<_>>().into_iter().map(|t| t.join()).collect());
    for r in got { let Ok((n, b)) = r else { return Err(Miss::Down) }; let Some(b) = some(b)? else { return no(&format!("缺少 {n}")) }; files.push((n, b)); }
    let mut r = Recipe { place, names, info: Info::default(), files, row: if let Allowed::Row(r) = allowed { Some((*r).clone()) } else { None } };
    let Some(d) = room().ok().filter(|d| r.write(d.path()).is_ok()) else { return no("不能写入缓存") };
    // What counts is what makepkg makes of it, not what's written beside it.
    let Some(i) = read(d.path()) else { return no("makepkg 读不了配方") };
    let need = match sources(&i, allowed) { Ok(s) => s.1, Err(u) => return no(&format!("下载来源不在表里：{u}")) };
    if i.base != l.base || !r.names.iter().all(|n| i.fits_here(n)) || need.iter().any(|n| !r.files.iter().any(|f| f.0 == *n)) { return no("配方和说明不一致"); }
    if let Some(t) = i.tools().iter().find(|d| FETCHERS.contains(&crate::versions::wish(d).0)) { return no(&format!("{t} 构建时要联网")); }
    // The table's were read by somebody.
    if matches!(allowed, Allowed::Makers(_)) && let Some(w) = crate::plain::changes(&r.files) { return no(&format!("不只是打包：{w}")); }
    if place == Place::Aur && let Some((n, b)) = r.files.iter().find(|f| (i.scripts().contains(&f.0) || f.0.ends_with(".hook")) && !is_known(&f.1, allowed)) { return no(&format!("安装脚本 {n} 变了：{}", sum(b).unwrap_or_default().get(..32).unwrap_or(""))); }
    r.info = i;
    Ok(Some(r))
}
/// Whether this is a script somebody has read before it was put into the table.
fn is_known(script: &[u8], allowed: &Allowed) -> bool { matches!(allowed, Allowed::Row(r) if sum(script).is_some_and(|s| r.sums.iter().any(|k| s.starts_with(k.as_str())))) }

impl Recipe {
    /// What it has to keep to. `makers` is for one that isn't in the table.
    pub fn allowed<'a>(&'a self, makers: &'a [String]) -> Allowed<'a> { match &self.row { Some(r) => Allowed::Row(r), None => Allowed::Makers(makers) } }
    /// Whether one of these needs makes use of it.
    fn serves(&self, needs: &[String]) -> bool { self.names.iter().any(|n| { let l = self.info.as_local(n); needs.iter().any(|d| crate::versions::fits(&l.name, &l.version, &l.provides, d)) }) }
    /// Whether it says itself that what it needs is only there for browsers.
    fn wants_browser(&self) -> bool { self.files.iter().find(|f| f.0 == "PKGBUILD").is_some_and(|f| String::from_utf8_lossy(&f.1).lines().any(|l| l.trim_start().starts_with("DLAGENTS") && l.contains("Mozilla"))) }
    fn write(&self, d: &Path) -> std::io::Result<()> {
        for n in ["recipe", "from", "to", "home", "work"] { fs::create_dir(d.join(n))?; }
        for (n, b) in &self.files { fs::write(d.join("recipe").join(n), b)?; }
        fs::write(d.join("pacman.conf"), "[options]\nArchitecture = auto\n")?;
        // Packed quickly, as it's unpacked again right away.
        fs::write(d.join("makepkg.conf"), "source /etc/makepkg.conf\nunset SRCPKGDEST LOGDEST GPGKEY\nexport PKGDEST=/build/to SRCDEST=/build/from BUILDDIR=/build/work PACKAGER='simi <simi@localhost>'\nMAKEFLAGS=${MAKEFLAGS:--j$(nproc)}\nCARCH=MACHINE\nPKGEXT=.pkg.tar.zst\nCOMPRESSZST=(zstd -c -q -T0 -1 -)\nBUILDENV=(!distcc !color !ccache !check !sign)\nOPTIONS+=(!debug)\n".replace("MACHINE", crate::pacman::machine()))
    }
}

/// A folder to work in, on the disk, which goes away again.
fn room() -> std::io::Result<TempDir> {
    let d = bowu_core::cache_dir().join("simi");
    fs::create_dir_all(&d)?;
    // Whatever was left behind by one that was killed.
    for e in fs::read_dir(&d)?.flatten() {
        let n = e.file_name();
        if let Some(pid) = n.to_str().and_then(|n| n.strip_prefix(".bowu-")).and_then(|n| n.split('-').next()) && pid.parse::<u32>().is_ok() && !Path::new("/proc").join(pid).exists() { fs::remove_dir_all(e.path()).ok(); }
    }
    TempDir::new(&d)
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

/// Where what was built before is unpacked, for what's built with it.
const WITH: &str = "with";
/// Runs something where it sees the system but nothing of the user's, has no network, and can write only to `d`, which is /build there.
fn jail(d: &Path) -> Command { jail_with(d, false) }
/// Only for building itself: what comes out of it is looked at with the system's own programs.
fn jail_with(d: &Path, with: bool) -> Command {
    let mut c = Command::new("/usr/bin/nice");
    c.args(["-n", "10", "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns", "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--clearenv"]);
    // As if it were installed already.
    if with { c.args(["--overlay-src", "/usr", "--overlay-src"]).arg(d.join(WITH).join("usr")).args(["--ro-overlay", "/usr"]); } else { c.args(["--ro-bind", "/usr", "/usr"]); }
    c.args(["--symlink", "usr/bin", "/bin", "--symlink", "usr/bin", "/sbin", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib", "/lib64"]);
    for f in ["/opt", "/etc/makepkg.conf", "/etc/makepkg.conf.d", "/etc/passwd", "/etc/group", "/etc/nsswitch.conf", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/localtime", "/etc/ssl/certs", "/etc/ca-certificates", "/etc/fonts", "/etc/alternatives", "/etc/java-openjdk", "/var/lib/pacman/local"] { c.args(["--ro-bind-try", f, f]); }
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--bind"]).arg(d).args(["/build", "--ro-bind"]).arg(d.join("pacman.conf")).args(["/etc/pacman.conf", "--chdir", "/build/recipe"]);
    for (k, v) in [("PATH", "/usr/bin:/usr/bin/core_perl"), ("HOME", "/build/home"), ("LANG", "C.UTF-8"), ("LC_ALL", "C.UTF-8"), ("USER", "user"), ("TERM", "dumb"), /* It would only expect the refusal it gets outside. */ ("FAKEROOTDONTTRYCHOWN", "1")] { c.args(["--setenv", k, v]); }
    c
}
/// Fetches one state of a project and nothing besides: no history, none of the projects it may contain, nothing that would run. Only https, and only where it says. In the same place as building, but with a network.
const CLONE: &str = r#"
git init -q --bare --template= "$3" && cd "$3" && exec git -c protocol.allow=never -c protocol.https.allow=always -c http.followRedirects=false -c http.lowSpeedLimit=1024 -c http.lowSpeedTime=45 -c credential.helper= -c core.hooksPath=/dev/null -c transfer.fsckObjects=true \
    fetch -q --depth=1 --no-tags --no-recurse-submodules --no-write-fetch-head --no-auto-maintenance "$1" "$2"
"#;
fn clone(d: &Path, f: &Far, get: &str) -> Command {
    let mut c = jail(d);
    c.arg("--share-net");
    for f in ["/etc/resolv.conf", "/etc/hosts", "/etc/gai.conf"] { c.args(["--ro-bind-try", f, f]); }
    for k in ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "no_proxy", "NO_PROXY"] { if let Some(v) = std::env::var_os(k) { c.args(["--setenv", k]).arg(v); } }
    c.args(["--setenv", "GIT_TERMINAL_PROMPT", "0", "--setenv", "GIT_CONFIG_NOSYSTEM", "1", "--chdir", "/build/from", "--", "bash", "-c", CLONE, "simi", &f.url, get, &f.name]);
    c
}
/// How much there is of a download.
fn weight(p: &Path) -> u64 { if p.is_dir() { fs::read_dir(p.join("objects/pack")).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum() } else { p.metadata().map_or(0, |m| m.len()) } }

fn read(d: &Path) -> Option<Info> {
    let run = |a: &[&str]| {
        let p = Progress::default();
        let end = Instant::now() + Duration::from_secs(20);
        let r = process::run(jail(d).arg("--").args(a), "", &p, |_| if Instant::now() > end { p.cancel.store(true, Relaxed); }, |_| {}).ok()?;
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
#[derive(Debug)]
pub struct Built { pub file: PathBuf, pub name: String, pub version: String }

/// The packages of one recipe, and the folder they're in.
pub type Room = (TempDir, Vec<Built>);
/// Downloads what a recipe needs and builds it. `before` are those built already that it may need. The folder with the packages in it goes away with what's returned first.
pub fn build(r: &Recipe, allowed: &Allowed, before: &[(&Recipe, &Room)], p: &Progress, tell: &(dyn Fn(Step) + Sync), log: &(dyn Fn(&str) + Sync)) -> Result<Room, Trouble> {
    let other = |e: &dyn std::fmt::Display| Trouble::Other(e.to_string());
    let room = room().map_err(|e| disk(&e))?;
    let d = room.path();
    r.write(d).map_err(|e| disk(&e))?;
    // Once more, as some addresses only last for a while.
    let (far, _) = read(d).and_then(|i| sources(&i, allowed).ok()).ok_or_else(|| other(&"PKGBUILD"))?;
    let stopped = || p.cancel.load(Relaxed);
    let asks = r.wants_browser();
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
        if !ok { log(&out); return Err(if out.contains("(23)") || FULL.iter().any(|s| out.contains(s)) { Trouble::Space } else if out.contains("find remote ref") { Trouble::Gone } else { match web::failed(&out) { Miss::Gone => Trouble::Gone, Miss::Server => Trouble::Server, Miss::Down => Trouble::Offline } }); }
        whole.lock().unwrap().0 += weight(&to);
        fs::remove_file(&head).ok();
    }
    tell(Step::Build);
    let mut needs = r.info.needs(&r.names);
    // The last ones first: what they need themselves came before them.
    for (e, b) in before.iter().rev() {
        if !e.serves(&needs) { continue; }
        needs.extend(e.info.needs(&e.names));
        for b in &b.1 { unpack(d, &b.file).ok_or_else(|| Trouble::Other(String::new()))?; }
    }
    let mut make = jail_with(d, d.join(WITH).is_dir());
    make.args(["--", "makepkg", "--config", "/build/makepkg.conf", "--nodeps", "--noconfirm", "--nocheck", "--skippgpcheck", "--noprogressbar"]);
    // It has what it needs of it, and can't ask for more.
    if far.iter().any(|f| f.at.is_some()) { make.arg("--holdver"); }
    let run = process::run(&mut make, "", p, |_| {}, log);
    let (ok, out) = run.map_err(|e| other(&e))?;
    if stopped() { return Err(other(&"")); }
    if !ok { return Err(if FULL.iter().any(|s| out.contains(s)) { Trouble::Space } else if out.contains("did not pass the validity check") { /* What's there now is another version. */ Trouble::Gone } else { Trouble::Other(String::new()) }); }
    let mut made = vec![];
    for f in fs::read_dir(d.join("to")).map_err(|e| other(&e))?.flatten().map(|e| e.path()) {
        let file = fs::File::open(&f).map_err(|e| other(&e))?;
        let (mut facts, mut hooks) = (None, None);
        crate::read::read(&file, "", |s| match s { crate::read::Said::Facts(f) => facts = Some(f), crate::read::Said::Whole(h) => hooks = Some(h), _ => {} });
        let (Some(facts), Some(hooks)) = (facts, hooks) else { return Err(Trouble::Other(String::new())) };
        if !r.names.contains(&facts.name) { continue; }
        // The script could have been made while building, instead of being the one that was looked at.
        if r.place == Place::Aur && (!hooks.is_empty() && !hooks_of(d, &f).is_some_and(|h| !h.is_empty() && h.iter().all(|h| is_known(h, allowed))) || !facts.script.is_empty() && !is_known(&script(d, &f).unwrap_or_default(), allowed)) { log("==> .INSTALL?"); return Err(Trouble::Other(String::new())); }
        made.push(Built { file: f, name: facts.name.clone(), version: facts.version.clone() });
    }
    if made.len() != r.names.len() { return Err(Trouble::Other(String::new())); }
    // It may be kept for a while.
    for n in ["work", "from", WITH] { fs::remove_dir_all(d.join(n)).ok(); }
    Ok((room, made))
}
fn script(d: &Path, f: &Path) -> Option<Vec<u8>> {
    let o = jail(d).args(["--", "bsdtar", "-xOqf"]).arg(Path::new("/build/to").join(f.file_name()?)).arg(".INSTALL").output().ok()?;
    o.status.success().then_some(o.stdout)
}
/// What a package has for pacman to run, which isn't only for itself.
fn hooks_of(d: &Path, f: &Path) -> Option<Vec<Vec<u8>>> {
    let run = |a: &[&str]| jail(d).args(["--", "bsdtar"]).args(a).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    let f = format!("/build/to/{}", f.file_name()?.to_str()?);
    let all = String::from_utf8(run(&["-tf", &f])?).ok()?;
    let is = |l: &str| { let l = l.trim_start_matches("./").trim_start_matches('/'); !l.ends_with('/') && ["usr/share/libalpm/hooks/", "etc/pacman.d/hooks/"].iter().any(|h| l.starts_with(h)) };
    all.lines().filter(|l| is(l)).map(|l| (!l.contains(['*', '?', '[', '\\'])).then(|| run(&["-xOf", &f, "--", l]))?).collect()
}
/// Puts a package's files where the next one is built with them.
fn unpack(d: &Path, f: &Path) -> Option<()> {
    let to = d.join(WITH);
    fs::create_dir_all(to.join("usr")).ok()?;
    let mut c = jail(d);
    c.args(["--", "bsdtar", "-xf", "-", "-C", "/build/with", "--no-same-permissions", "--include", "usr/*"]).stdin(fs::File::open(f).ok()?);
    c.output().ok()?.status.success().then_some(())
}
fn disk(e: &std::io::Error) -> Trouble { if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { Trouble::Space } else { Trouble::Other(e.to_string()) } }

#[cfg(test)]
mod tests {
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
        for bad in ["", "pkgbase = a", "pkgbase = -a\npkgver = 1\npkgrel = 1\npkgname = a", "pkgbase = a\npkgver = 1 2\npkgrel = 1\npkgname = a"] { assert_eq!(Info::read(bad), None, "{bad}"); }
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
    #[test]
    fn what_others_need_first() {
        let r = |name: &str, needs: &[&str]| { let i = Info::read(&format!("pkgbase = {name}\npkgver = 2\npkgrel = 1\narch = any\n{}\npkgname = {name}\nprovides = lib{name}.so\n", needs.iter().map(|n| format!("depends = {n}\n")).collect::<String>())).unwrap(); Recipe { place: Place::Aur, names: vec![name.into()], info: i, files: vec![], row: None } };
        let order = |v: Vec<Recipe>| in_order(v).map(|v| v.into_iter().map(|r| r.names[0].clone()).collect::<Vec<_>>());
        assert_eq!(order(vec![r("disk", &["gtkmm", "nss"]), r("gtkmm", &["gtk2>=2"]), r("gtk2", &["cairo"])]).unwrap(), ["gtk2", "gtkmm", "disk"]);
        assert_eq!(order(vec![r("a", &["x", "liby.so"]), r("x", &["liby.so"]), r("y", &[])]).unwrap(), ["y", "x", "a"]);
        assert_eq!(order(vec![r("a", &["b"]), r("b", &["a"])]), None);
        assert_eq!(order(vec![r("b", &["a>=3"]), r("a", &["a"])]).unwrap(), ["b", "a"]);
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
