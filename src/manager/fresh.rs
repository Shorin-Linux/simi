//! What there's a newer version of.
//!
//! pacman's own lists stay as they are, since what's in them has to fit what's installed: the new ones are fetched into a folder of ours, by which nothing is ever installed. flatpak is asked what it would update. And of what's made from the last state of a project it's asked which one that is, without fetching any of it. All of it is only asked for while there's a window, and as rarely as the lists of the AUR.

use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use bowu_core::process;

use super::fetch::{self, AUR};
use super::gather::Fnv;
use super::helper;
use super::own::{Own, PACMAN};
use super::shelf::clean;
use crate::aur::{self, Info};
use crate::check::{is_name, is_version};
use crate::door::{self, Door};
use crate::flat;
use crate::install::Why;
use crate::pacman::{self, Local, Trouble, Whole};
use crate::{jail, versions, web};

/// Our folder with the lists, and what was found out the last time.
const REPOS: &str = "repos";
const KEPT: &str = "updates";
/// How long all repositories may take, and one project.
const LONG: Duration = Duration::from_secs(600);
const SHORT: Duration = Duration::from_secs(30);
/// What pacman may have to say, and a recipe's own summary, in bytes.
const SAID: usize = 1 << 20;
const INFO: usize = 256 << 10;
/// So many projects are asked at once.
const ONCE: usize = 8;
/// How a package is called that's made from a project's last state, and how short a commit may be in a version.
const GIT: &str = "-git";
const GIT_END: &str = ".git";
const COMMIT: usize = 7;
/// What comes with something else, by the end of its name.
const EXTRAS: [&str; 3] = [".Locale", ".Debug", ".Sources"];

/// A package that's made from the last state of a project, or of several: which that was when it was first looked at in this version, and which it is now, with blanks in between.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Git { pub name: String, pub version: String, first: String, now: String, /** Since when that's known, in seconds. */ since: i64 }
impl Git {
    /// Most have it in their version. If this one hasn't, it's what has changed since then, unless it was made `at` a later time.
    pub fn is_new(&self, at: i64) -> bool { at <= self.since && commits(&self.version).next().map_or(self.first != self.now, |_| !self.now.split(' ').any(|n| is_in(n, &self.version))) }
    pub fn short(&self) -> &str { short(&self.now) }
    /// The one it was made from, as far as its version says that.
    pub fn was(&self) -> &str { commits(&self.version).next().map_or("", short) }
}
fn is_in(commit: &str, version: &str) -> bool { commits(version).any(|c| commit.starts_with(c)) }
/// What in a version can only be a commit. One that's all digits may be a day as well.
fn commits(version: &str) -> impl Iterator<Item = &str> {
    version.split(|c: char| !c.is_ascii_alphanumeric()).map(|w| w.strip_prefix('g').unwrap_or(w)).filter(|w| w.len() >= COMMIT && w.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && w.bytes().any(|b| b.is_ascii_alphabetic()))
}
/// One of flatpak's, by its full name there, and what it would be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat { pub full: String, pub user: bool, pub commit: String, /** Not all have one. */ pub version: String }

#[derive(Clone, Debug, Default)]
pub struct Fresh {
    /** Of the repositories: what, and in which version, or which other one comes in its place. */ pub repo: Vec<(String, String)>, pub git: Vec<Git>, pub flat: Vec<Flat>,
    /** Some of it couldn't be asked for. */ pub missed: bool, /** Changes with what the first is made from. */ stamp: u64,
}
impl Fresh {
    pub fn is(&self, o: &Self) -> bool { (&self.repo, &self.git, &self.flat) == (&o.repo, &o.git, &o.flat) }
    /// As it was found out the last time.
    pub fn kept(cache: &Path) -> Self { Fresh { missed: fetch::has_missed(cache, KEPT), ..fs::read_to_string(cache.join(KEPT)).map(|s| Self::read(&s)).unwrap_or_default() } }
    pub fn read(s: &str) -> Self {
        let mut f = Fresh::default();
        for l in s.lines() {
            match l.split('\t').collect::<Vec<_>>()[..] {
                ["stamp", n] => f.stamp = n.parse().unwrap_or(0),
                ["repo", n, v] => f.repo.push((n.into(), v.into())),
                ["git", n, v, a, b, t] => f.git.push(Git { name: n.into(), version: v.into(), first: a.into(), now: b.into(), since: t.parse().unwrap_or(0) }),
                ["flat", n, u, c, v] if flat::is_full(n) => f.flat.push(Flat { full: n.into(), user: u == "user", commit: c.into(), version: v.into() }),
                _ => {}
            }
        }
        f
    }
    fn write(&self) -> String {
        let repo = self.repo.iter().map(|(n, v)| format!("repo\t{n}\t{v}\n"));
        let git = self.git.iter().map(|g| format!("git\t{}\t{}\t{}\t{}\t{}\n", g.name, g.version, g.first, g.now, g.since));
        let flat = self.flat.iter().map(|f| format!("flat\t{}\t{}\t{}\t{}\n", f.full, if f.user { "user" } else { "system" }, f.commit, f.version));
        std::iter::once(format!("stamp\t{}\n", self.stamp)).chain(repo).chain(git).chain(flat).collect()
    }
    fn keep(&self, cache: &Path) {
        let part = cache.join(format!("{KEPT}.{}.part", std::process::id()));
        if fs::write(&part, self.write()).and_then(|()| fs::rename(&part, cache.join(KEPT))).is_err() { fs::remove_file(&part).ok(); }
    }
    /// Without what flatpak has updated since.
    pub fn still(mut self) -> Self { self.flat.retain(|f| !flat::is_at(&f.full, f.user, &f.commit)); self }
}

/// All of flatpak's that belongs together, as one: languages and debugging symbols come with what they're for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lot { /** A program's name, or the full one of what programs run on. */ pub name: String, /** From which version to which, where they have names of their own. */ pub was: String, pub now: String, /** What's newer, each by its full name, and whether it's only this user's. */ pub refs: Vec<(String, bool)> }
/// What the list is told of: all of it, and what programs run on, by its title, as that's in no list.
#[derive(Clone, Default)]
pub struct Ups { pub repo: Vec<(String, String)>, pub git: Vec<Git>, pub lots: Vec<Lot>, pub parts: Vec<(String, Own)> }
impl Fresh {
    pub fn ups(&self, own: &[Own]) -> Ups {
        let is_app = |n: &str| own.iter().any(|o| o.flat && o.name == n);
        let mut u = Ups { repo: self.repo.clone(), git: self.git.clone(), ..Default::default() };
        for f in &self.flat {
            let name = belongs(&f.full, &is_app, &|n| flat::place_of(n, f.user).exists());
            let is_it = f.full == name || f.full.split('/').nth(1) == Some(&name);
            let n = u.lots.iter().position(|l| l.name == name).unwrap_or_else(|| { u.lots.push(Lot { name: name.clone(), ..Default::default() }); u.lots.len() - 1 });
            let l = &mut u.lots[n];
            if is_it || l.refs.is_empty() {
                let old = fs::read_link(flat::place_of(&f.full, f.user)).map(|p| short(&p.to_string_lossy()).to_owned()).unwrap_or_default();
                let known = own.iter().find(|o| o.flat && o.name == name && o.user == f.user).map(|o| o.version.clone());
                // One that was only built again is still called the same.
                (l.was, l.now) = if f.version.is_empty() || known.as_ref() == Some(&f.version) { (old, short(&f.commit).into()) } else { (known.unwrap_or_default(), f.version.clone()) };
            }
            l.refs.push((f.full.clone(), f.user));
        }
        u.parts = u.lots.iter().filter(|l| flat::is_full(&l.name)).filter_map(|l| super::own::part(&l.name, l.refs[0].1)).collect();
        u
    }
}
fn short(commit: &str) -> &str { commit.get(..COMMIT).unwrap_or(commit) }
fn belongs(full: &str, is_app: &dyn Fn(&str) -> bool, is_there: &dyn Fn(&str) -> bool) -> String {
    let [kind, id, rest] = full.splitn(3, '/').collect::<Vec<_>>()[..] else { return full.into() };
    let of = EXTRAS.iter().find_map(|e| id.strip_suffix(e)).unwrap_or(id);
    if is_app(of) && (kind == "app" || of != id) { return of.into(); }
    let whole = format!("runtime/{of}/{rest}");
    if of != id && is_there(&whole) { whole } else { full.into() }
}

/// Whether it's time to ask again, or what's known isn't about what's installed now.
pub fn is_due(cache: &Path, age: Duration, now: &Fresh) -> bool { is_time(cache, age) || now.stamp != stamp(cache) }
/// Without an end to how old it may be, nobody's servers are asked.
fn is_time(cache: &Path, age: Duration) -> bool { age < Duration::MAX && fetch::is_due(cache, KEPT, age) }
/// Finds out what's new. The servers are only asked if that was longer ago than `age`, and projects only if they're to be.
pub fn look(cache: &Path, age: Duration, projects: bool) -> Fresh {
    let began = SystemTime::now();
    let mut f = Fresh::kept(cache);
    if fs::create_dir_all(cache).is_err() { return f; }
    if is_time(cache, age) {
        let (lists, flats, gits) = std::thread::scope(|s| {
            let (a, b) = (s.spawn(|| refresh(cache, began)), s.spawn(flat::newer));
            let c = s.spawn(|| if projects { gits(&f.git, &folder(cache)) } else { vec![] });
            (a.join().unwrap_or(false), b.join().unwrap_or_default(), c.join().unwrap_or_default())
        });
        f.git = gits;
        f.missed = !lists || flats.iter().any(Option::is_none);
        for (user, v) in [false, true].into_iter().zip(flats) {
            let Some(v) = v else { continue };
            f.flat.retain(|o| o.user != user);
            f.flat.extend(v.into_iter().map(|n| Flat { full: n.full, user, commit: n.commit, version: clean(&n.version) }));
        }
        fetch::note(cache, KEPT, !f.missed);
    }
    let now = stamp(cache);
    if now != f.stamp {
        // pacman's own may be the newer ones by now.
        again(cache);
        f.repo = match pacman::whole(&folder(cache), &pacman::locals()) {
            Ok(w) => { let mut v: Vec<(String, String)> = w.items.into_iter().map(|i| (i.name, i.version)).collect(); v.extend(w.gone.into_iter().map(|(o, n)| (o.name, format!("{} {}", n.name, n.version)))); v }
            // What's in the way is said once somebody tries.
            Err(_) => pacman::newer(&folder(cache)),
        };
        f.repo.retain(|(n, v)| is_name(n) && v.split(' ').all(is_version));
        f.stamp = stamp(cache);
    }
    f.keep(cache);
    f.still()
}

fn folder(cache: &Path) -> PathBuf {
    let d = cache.join(REPOS);
    // Until something was fetched they're pacman's own.
    if d.join("sync").exists() { d } else { PACMAN.into() }
}
/// Changes with what's installed, with the lists, and with pacman's settings.
fn stamp(cache: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = Fnv::default();
    let d = folder(cache).join("sync");
    let mut lists: Vec<PathBuf> = fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "db")).collect();
    lists.sort();
    for p in [Path::new(PACMAN).join("local"), "/etc/pacman.conf".into()].iter().chain(&lists) { p.hash(&mut h); if let Ok(m) = p.metadata() { (m.len(), m.mtime(), m.mtime_nsec()).hash(&mut h); } }
    h.finish()
}

/// Has pacman fetch the lists into our folder, in the user's own name: it only thinks it's root, and can write nowhere else. Another window may just have done so.
pub fn refresh(cache: &Path, since: SystemTime) -> bool {
    let d = cache.join(REPOS);
    let done = d.join("done");
    let Some(_one) = alone(&d) else { return false };
    if done.metadata().and_then(|m| m.modified()).is_ok_and(|t| t > since && t <= SystemTime::now()) { return true; }
    let conf = Command::new("/usr/bin/pacman-conf").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // Another user to download as is nothing that somebody without rights could have.
    let conf: String = conf.lines().filter(|l| !l.starts_with("DownloadUser")).flat_map(|l| [l, "\n"]).collect();
    if lay(&d, Path::new(PACMAN), &names(&conf)).and_then(|()| fs::write(d.join("pacman.conf"), &conf)).is_err() { return false; }
    let well = fetch(&d);
    // The server would say of a damaged one that it's still the same, by its time.
    let bad = if well { damaged(&d) } else { vec![] };
    for l in &bad { fs::remove_file(l).ok(); }
    let well = well && (bad.is_empty() || fetch(&d));
    if well { fs::write(done, "").ok(); }
    well
}
fn fetch(d: &Path) -> bool {
    let mut c = Command::new("/usr/bin/bwrap");
    c.args(["--unshare-user", "--uid", "0", "--gid", "0", "--unshare-pid", "--new-session", "--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--bind"]).arg(d).arg(d);
    c.args(["--", "pacman", "-Sy", "--noconfirm", "--noprogressbar", "--logfile", "/dev/null", "--config"]).arg(d.join("pacman.conf")).arg("--dbpath").arg(d).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    process::die_with_us(&mut c);
    helper::said(c, SAID, LONG).is_some()
}
/// The lists of ours that pacman can't read. When it fetches them it doesn't look into them.
fn damaged(d: &Path) -> Vec<PathBuf> {
    let o = Command::new("/usr/bin/pacman").args(["-Qu", "--config"]).arg(d.join("pacman.conf")).arg("--dbpath").arg(d).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::null()).output();
    o.map(|o| unreadable(&String::from_utf8_lossy(&o.stderr), &d.join("sync"))).unwrap_or_default()
}
fn unreadable(said: &str, sync: &Path) -> Vec<PathBuf> {
    let of = |l: &str| l.split_once("could not open file ").map(|(_, r)| PathBuf::from(r.split(": ").next().unwrap_or(r))).or_else(|| Some(sync.join(format!("{}.db", l.split_once("database '")?.1.split_once("' is not valid")?.0))));
    let mut v: Vec<PathBuf> = said.lines().filter_map(of).filter(|p| p.parent() == Some(sync) && p.symlink_metadata().is_ok_and(|m| m.is_file())).collect();
    v.dedup();
    v
}
/// Nobody else changes it meanwhile.
fn alone(d: &Path) -> Option<File> {
    fs::create_dir_all(d.join("sync")).ok()?;
    let f = File::options().append(true).create(true).open(d.join("lock")).ok()?;
    f.lock().ok()?;
    Some(f)
}
/// Leaves none of ours where pacman has a newer one.
fn again(cache: &Path) {
    let d = cache.join(REPOS);
    if let Ok(c) = fs::read_to_string(d.join("pacman.conf")) && let Some(_one) = alone(&d) { lay(&d, Path::new(PACMAN), &names(&c)).ok(); }
}
/// The repositories in pacman's settings.
fn names(conf: &str) -> Vec<String> { conf.lines().filter_map(|l| l.trim().strip_prefix('[')?.strip_suffix(']')).filter(|n| *n != "options" && is_name(n)).map(str::to_owned).collect() }
/// Before they're fetched: wherever pacman's own list isn't older than ours it's a link to that one, so that nothing is there twice, and nothing is sent that's there already.
fn lay(d: &Path, own: &Path, names: &[String]) -> std::io::Result<()> {
    let sync = d.join("sync");
    if d.join("local").symlink_metadata().is_err() { symlink(own.join("local"), d.join("local"))?; }
    // Whoever had it is gone, as this folder is ours alone by now.
    fs::remove_file(d.join("db.lck")).ok();
    let wanted: Vec<String> = names.iter().flat_map(|n| [format!("{n}.db"), format!("{n}.db.sig")]).collect();
    for e in fs::read_dir(&sync)?.flatten() { if !e.file_name().to_str().is_some_and(|n| wanted.iter().any(|w| w == n)) { if e.file_type().is_ok_and(|t| t.is_dir()) { process::remove(&e.path()).ok(); } else { fs::remove_file(e.path()).ok(); } } }
    let when = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    for n in names {
        let (db, sig) = (format!("{n}.db"), format!("{n}.db.sig"));
        let theirs = own.join("sync");
        if theirs.join(&db).exists() && when(&sync.join(&db)) <= when(&theirs.join(&db)) { for f in [db, sig] { fs::remove_file(sync.join(&f)).ok(); if theirs.join(&f).exists() { symlink(theirs.join(&f), sync.join(&f))?; } } }
    }
    Ok(())
}

/// What updating everything from the repositories would do now, by our lists.
pub fn whole(cache: &Path, locals: &[Local]) -> Result<Whole, Why> { pacman::whole(&folder(cache), locals).map_err(|e| unread(cache, &e).unwrap_or_else(|| why(&e))) }
/// Which repositories can't be read, if others can. One whose server is gone keeps pacman from updating anything.
pub fn unread(cache: &Path, said: &str) -> Option<Why> {
    let all = names(&fs::read_to_string(cache.join(REPOS).join("pacman.conf")).ok()?);
    let (fails, lists) = (said.contains("failed to synchronize all databases"), folder(cache).join("sync"));
    if !fails && !said.contains("could not find database") { return None; }
    let v: Vec<String> = all.iter().filter(|n| if fails { said.contains(&format!("failed retrieving file '{n}.db'")) } else { !lists.join(format!("{n}.db")).exists() }).cloned().collect();
    (!v.is_empty() && v.len() < all.len()).then(|| Why::Say(format!("无法读取软件仓库 {}", super::jobs::some(&v))))
}
/// Why not all of it can be updated, from pacman's words. It's all or nothing, so one that's in the way keeps the rest from it too.
pub fn why(said: &str) -> Why {
    let b = pacman::breaks(said);
    if let Some((new, ..)) = b.first() { let mut by: Vec<String> = b.iter().filter(|x| x.0 == *new).map(|x| x.2.clone()).collect(); by.sort(); by.dedup(); return Why::Say(format!("{} 需要旧版本的 {new}", super::jobs::some(&by))); }
    let lacks = said.lines().find_map(|l| l.split_once("unable to satisfy dependency '")?.1.split_once("' required by "));
    match pacman::trouble(said) {
        // It's there, but pacman was told to leave it.
        Trouble::Needs(d) if let Some((_, by)) = lacks && pacman::locals().iter().any(|l| l.name == versions::wish(&d).0) => Why::Say(format!("{} 需要新版本的 {}", clean(by), versions::wish(&d).0)),
        _ if said.contains("signature from") || said.contains("PGP signature") => Why::Say("软件包签名验证失败".into()),
        t => Why::Pacman(t),
    }
}

/// Those that are made from a project's last state, and in no repository. What couldn't be asked stays as it was.
fn gits(old: &[Git], lists: &Path) -> Vec<Git> {
    let mut own: Vec<Local> = pacman::locals().into_iter().filter(|l| l.name.ends_with(GIT) && is_name(&l.name)).collect();
    if own.is_empty() { return vec![]; }
    let foreign = pacman::foreign(lists);
    own.retain(|l| foreign.contains(&l.name));
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    // One that was made again since then begins anew.
    let was = |l: &Local| old.iter().find(|g| g.name == l.name && g.version == l.version && pacman::said(l, "INSTALLDATE").and_then(|t| t.parse::<i64>().ok()).is_none_or(|t| t <= g.since));
    let mut out = vec![];
    for c in own.chunks(ONCE) {
        out.extend(std::thread::scope(|s| c.iter().map(|l| s.spawn(|| match project(l, was(l).is_some_and(|g| g.is_new(g.since))) {
            Some(now) => Some(Git { first: was(l).map_or(&now, |g| &g.first).clone(), since: was(l).filter(|g| g.now == now).map_or(time, |g| g.since), name: l.name.clone(), version: l.version.clone(), now }),
            None => was(l).cloned(),
        })).collect::<Vec<_>>().into_iter().filter_map(|t| t.join().ok().flatten()).collect::<Vec<_>>()));
    }
    out
}
/// The last commits of what a package is made from. One that's `new` can't be anything else until it's made again, so it's only asked what it would be.
fn project(l: &Local, new: bool) -> Option<String> {
    let base = pacman::said(l, "BASE").filter(|b| is_name(b))?;
    let s = web::get(&format!("{AUR}/cgit/aur.git/plain/.SRCINFO?h={}", bowu_core::escape(base.as_bytes())), INFO, SHORT.as_secs() as u32).ok()?;
    let mut v = moving(&Info::read(&String::from_utf8_lossy(&s))?, &base);
    if new { if commits(&l.version).next().is_none() { return None; } v.truncate(1); }
    states(&l.version, &v, |(url, at)| head(url, at))
}
/// All sources of which the last state counts. The one that's called like the package comes first, as its commit is the most likely one to be in the version.
fn moving(i: &Info, base: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for (s, _) in i.sources() { if let Some(x) = last_state(&s) && !v.contains(&x) { v.push(x); } }
    v.sort_by_key(|(url, _)| url.trim_end_matches('/').rsplit('/').next().map(|n| n.trim_end_matches(GIT_END)) != Some(base.trim_end_matches(GIT)));
    v
}
/// The last commits there, or just the one that's in the version: there may be more than a hundred to ask, and then it's as new as can be. None if it isn't and not all of them could be asked.
fn states<T: Sync>(version: &str, v: &[T], ask: impl Fn(&T) -> Option<String> + Sync) -> Option<String> {
    let (first, rest) = v.split_at_checked(1)?;
    let mut all = vec![];
    for c in std::iter::once(first).chain(rest.chunks(ONCE)) {
        let now: Vec<Option<String>> = std::thread::scope(|s| c.iter().map(|x| s.spawn(|| ask(x))).collect::<Vec<_>>().into_iter().map(|t| t.join().ok().flatten()).collect());
        if let Some(n) = now.iter().flatten().find(|n| is_in(n, version)) { return Some(n.clone()); }
        for n in now { all.push(n?); }
    }
    Some(all.join(" "))
}
/// Where a source is, and which of its branches, if it's always the last state that counts.
fn last_state(source: &str) -> Option<(String, String)> {
    let url = source.split_once("::").map_or(source, |s| s.1);
    let (url, what) = url.split_once('#').map_or((url, ""), |(u, w)| (u, w));
    let url = url.strip_prefix("git+").or_else(|| url.starts_with("git://").then_some(url))?.split('?').next()?;
    // It's the same place nearly everywhere, and without anybody in between.
    let url = url.strip_prefix("git://").map_or_else(|| url.to_owned(), |r| format!("https://{r}"));
    let plain = |s: &str| !s.is_empty() && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_graphic());
    if !url.starts_with("https://") || !plain(&url) { return None; }
    match what.split_once('=') { None if what.is_empty() => Some((url, "HEAD".into())), Some(("branch", b)) if plain(b) => Some((url, format!("refs/heads/{b}"))), _ => None }
}
/// Which commit that is. Anybody may have written where to ask, so git can reach nothing but the internet, and see nothing of the user's.
fn head(url: &str, at: &str) -> Option<String> {
    let d = aur::room().ok()?;
    let mut c = jail::jail(d.path());
    c.arg("--share-net");
    for (k, v) in door::told() { c.args(["--setenv", k, &v]); }
    for (k, v) in [("GIT_TERMINAL_PROMPT", "0"), ("GIT_CONFIG_NOSYSTEM", "1")] { c.args(["--setenv", k, v]); }
    c.args(["--chdir", "/", "--", "git", "-c", "protocol.allow=never", "-c", "protocol.https.allow=always", "-c", "credential.helper=", "ls-remote", "-q", "--", url, at]).stdin(Stdio::null()).stderr(Stdio::null());
    process::die_with_us(&mut c);
    let _door = Door::new(&mut c).ok()?;
    let s = String::from_utf8_lossy(&helper::said(c, SAID, SHORT)?).into_owned();
    s.lines().filter_map(|l| l.split_once('\t')).find(|l| l.1 == at).map(|l| l.0.to_owned()).filter(|c| super::recipe::is_commit(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_commit_in_a_version() {
        let of = |v: &str| commits(v).collect::<Vec<_>>().join(" ");
        assert_eq!((of("1.2.r5.gabcdef0-1"), of("r1520.ab12cd3-1"), of("2:0.1.0.r3.g0123456789ab-2"), of("20240101-1"), of("1.2.3-1"), of("r12.effaced-1")), ("abcdef0".into(), "ab12cd3".into(), "0123456789ab".into(), String::new(), String::new(), "effaced".into()));
        let git = |version: &str, first: &str, now: &str| Git { name: "x-git".into(), version: version.into(), first: first.into(), now: now.into(), since: 5 }.is_new(5);
        assert!(!Git { first: "a".into(), now: "b".into(), since: 5, ..Default::default() }.is_new(6));
        assert!(!git("r1.ab12cd3-1", "f", "ab12cd3ffff") && git("r1.ab12cd3-1", "0", "0") && !git("20240101-1", "a", "a") && git("20240101-1", "a", "b"));
    }
    /// As in docker-git, cling-git and darling-git.
    #[test]
    fn made_from_several_projects() {
        let info = |v: &str| Info::read(&format!("pkgbase = x\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n{}\npkgname = x\n", v.split(' ').map(|s| format!("\tsource = {s}\n")).collect::<String>())).unwrap();
        let of = |v: &str, base: &str| moving(&info(v), base).into_iter().map(|(u, a)| format!("{} {a}", u.rsplit('/').next().unwrap())).collect::<Vec<_>>();
        assert_eq!(of("git+https://github.com/docker/cli.git git+https://github.com/moby/moby.git git+https://github.com/krallin/tini.git#tag=v1 docker.sysusers", "docker-git"), ["cli.git HEAD", "moby.git HEAD"]);
        assert_eq!(of("cling-llvm::git+https://a.org/llvm-project.git#branch=cling-llvm13 cling::git+https://a.org/cling.git#branch=master cling::git+https://a.org/cling.git#branch=master", "cling-git"), ["cling.git refs/heads/master", "llvm-project.git refs/heads/cling-llvm13"]);
        // Whichever is at the commit in the version, and nobody is asked after that.
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let now = |version: &str, v: &[&str]| { asked.store(0, std::sync::atomic::Ordering::Relaxed); (states(version, v, |c| { asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed); (!c.is_empty()).then(|| c.to_string()) }), asked.load(std::sync::atomic::Ordering::Relaxed)) };
        let git = |version: &str, now: Option<String>| Git { name: "x-git".into(), version: version.into(), first: "a1".into(), now: now.unwrap(), since: 5 }.is_new(5);
        let (v, moby) = ("27.5.0+r51096+g2b7e859c4-1", ["aaaaaaaaaaaa", "2b7e859c4fff", "cccccccccccc"]);
        assert!(!git(v, now(v, &moby).0) && git("r5.dddddddd-1", now("r5.dddddddd-1", &moby).0));
        assert_eq!(now("r5.dddddddd-1", &moby), (Some(moby.join(" ")), 3));
        let mut many = vec!["2b7e859c4fff"]; many.extend(["bbbbbbbbbbbb"; 153]);
        assert_eq!(now(v, &many), (Some(many[0].into()), 1));
        // One that can't be asked might be the one.
        assert_eq!((now(v, &["aaaaaaaaaaaa", "", "cccccccccccc"]).0, now(v, &["aaaaaaaaaaaa", "", "2b7e859c4fff"]).0, now(v, &[]).0), (None, Some("2b7e859c4fff".into()), None));
        // Without a commit in the version it's what has changed since then, in any of them.
        assert!(git("20240101-1", now("20240101-1", &["a1", "b2"]).0) && !git("20240101-1", now("20240101-1", &["a1"]).0));
    }
    #[test]
    fn which_state_counts() {
        let of = |s: &str| last_state(s).map(|(u, a)| format!("{u} {a}"));
        assert_eq!(of("x::git+https://a.org/x.git"), Some("https://a.org/x.git HEAD".into()));
        assert_eq!(of("git+https://a.org/x?signed#branch=dev/2"), Some("https://a.org/x refs/heads/dev/2".into()));
        assert_eq!(of("git://a.org/x.git"), Some("https://a.org/x.git HEAD".into()));
        for s in ["git+https://a.org/x#tag=v1", "git+https://a.org/x#commit=abc", "https://a.org/x.tar.gz", "git+ssh://a.org/x", "git+file:///etc", "x.patch", "git+https://a.org/x y", "git+https://a.org/x#branch=", "git+https://a.org/x#branch=-u", "git+--upload-pack=x"] { assert_eq!(of(s), None, "{s}"); }
    }
    #[test]
    fn what_belongs_together() {
        let of = |s: &str| belongs(s, &|n| n == "org.x.One", &|n| n == "runtime/org.x.Base/x86_64/1");
        assert_eq!([of("app/org.x.One/x86_64/stable"), of("runtime/org.x.One.Locale/x86_64/stable"), of("runtime/org.x.Base/x86_64/1"), of("runtime/org.x.Base.Locale/x86_64/1"), of("runtime/org.x.Base.Locale/x86_64/2"), of("runtime/org.x.One/x86_64/1")],
            ["org.x.One", "org.x.One", "runtime/org.x.Base/x86_64/1", "runtime/org.x.Base/x86_64/1", "runtime/org.x.Base.Locale/x86_64/2", "runtime/org.x.One/x86_64/1"]);
        let flat = |full: &str, commit: &str, version: &str| Flat { full: full.into(), user: false, commit: commit.into(), version: version.into() };
        let f = Fresh { flat: vec![flat("runtime/org.x.One.Locale/x86_64/stable", "0a0a0a0a0a", ""), flat("app/org.x.One/x86_64/stable", "0b0b0b0b0b", "2.0"), flat("app/org.x.Two/x86_64/stable", "0c0c0c0c0c", "1.0")], ..Default::default() };
        let own = |n: &str| Own { flat: true, name: n.into(), version: "1.0".into(), ..Default::default() };
        let u = f.ups(&[own("org.x.One"), own("org.x.Two")]);
        assert_eq!(u.lots.iter().map(|l| format!("{} {} {} {}", l.name, l.was, l.now, l.refs.len())).collect::<Vec<_>>(), ["org.x.One 1.0 2.0 2", "org.x.Two  0c0c0c0 1"]);
    }
    #[test]
    fn what_is_kept_is_read_back() {
        let f = Fresh { repo: vec![("a".into(), "2-1".into()), ("b".into(), "c 2-1".into())], git: vec![Git { name: "x-git".into(), version: "1-1".into(), first: "a".into(), now: "b".into(), since: 9 }], flat: vec![Flat { full: "app/org.x.One/x86_64/stable".into(), user: true, commit: "0a".into(), version: "2.0".into() }, Flat { full: "runtime/org.x.Base/x86_64/1".into(), ..Default::default() }], missed: false, stamp: 7 };
        let r = Fresh::read(&f.write());
        assert!(r.is(&f) && r.stamp == 7);
        for s in ["", "repo", "repo\ta", "x\ty\tz", "flat\t../../etc\tuser\t0\t1", "stamp\tx"] { assert!(Fresh::read(s).is(&Fresh::default()) && Fresh::read(s).stamp == 0, "{s}"); }
    }
    /// Another window that opens right after that says the same, and asks nobody.
    #[test]
    fn what_cant_be_reached_can_wait() {
        let (d, day) = (tempfile::tempdir().unwrap(), Duration::from_secs(86400));
        assert!(is_time(d.path(), day) && !Fresh::kept(d.path()).missed);
        fetch::note(d.path(), KEPT, false);
        assert!(!is_time(d.path(), day) && Fresh::kept(d.path()).missed);
        assert!(is_time(d.path(), Duration::ZERO) && !is_time(d.path(), Duration::MAX));
        fetch::note(d.path(), KEPT, true);
        assert!(!is_time(d.path(), day) && !Fresh::kept(d.path()).missed);
    }
    #[test]
    fn why_it_cant_be_done() {
        let of = |s: &str| if let Why::Say(s) = why(s) { s } else { String::new() };
        assert_eq!(of("error: failed to prepare transaction (could not satisfy dependencies)\n:: installing ua (2-1) breaks dependency 'ua=1-1' required by ux\n:: installing ua (2-1) breaks dependency 'ua<2' required by uy\n"), "ux、uy 需要旧版本的 ua");
        assert_eq!(why("error: failed to prepare transaction (could not satisfy dependencies)\n:: unable to satisfy dependency 'nobody-has-this=2-1' required by uj\n"), Why::Pacman(Trouble::Needs("nobody-has-this=2-1".into())));
        assert_eq!(why("error: failed to commit transaction (not enough free disk space)"), Why::Pacman(Trouble::Space));
    }
    /// Newer ones are ours, all others are pacman's, and what nobody wants any more goes.
    #[test]
    fn a_repository_that_is_gone() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join(REPOS).join("sync")).unwrap();
        fs::write(d.path().join(REPOS).join("pacman.conf"), "[options]\n[core]\n[own]\n").unwrap();
        let of = |s: &str| unread(d.path(), s);
        let one = |n: &str| format!("error: failed retrieving file '{n}.db' from x : y\n");
        let end = "error: failed to synchronize all databases (unexpected error)\n";
        assert_eq!(of(&(one("own") + end)), Some(Why::Say("无法读取软件仓库 own".into())));
        // Without a network it's all of them. And another server may have had it.
        assert_eq!((of(&(one("own") + &one("core") + end)), of(&one("own"))), (None, None));
        fs::write(d.path().join(REPOS).join("sync/core.db"), "").unwrap();
        assert_eq!(of("error: failed to prepare transaction (could not find database)"), Some(Why::Say("无法读取软件仓库 own".into())));
    }
    #[test]
    fn a_list_that_cant_be_read() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a.db", "b.db", "c.db"] { fs::write(d.path().join(n), "x").unwrap(); }
        symlink("/dev/null", d.path().join("own.db")).unwrap();
        let p = d.path().display();
        let said = format!("error: could not open file {p}/a.db: truncated gzip input\nerror: database 'b' is not valid (invalid or corrupted database (PGP signature))\nerror: could not open file {p}/own.db: x\nerror: could not open file {p}/../a.db: x\nerror: could not open file {p}/none.db: x\nwarning: database file for 'c' does not exist\n");
        assert_eq!(unreadable(&said, d.path()), [d.path().join("a.db"), d.path().join("b.db")]);
    }
    #[test]
    fn nothing_is_there_twice() {
        let (d, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for p in [d.path(), own.path()] { fs::create_dir(p.join("sync")).unwrap(); }
        let put = |p: &Path, n: &str, secs: u64| { let p = p.join("sync").join(n); fs::write(&p, "x").unwrap(); File::options().write(true).open(p).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).unwrap(); };
        for (n, theirs, ours) in [("same.db", 5, 5), ("new.db", 5, 9), ("old.db", 5, 1), ("old.db.sig", 5, 1)] { put(own.path(), n, theirs); put(d.path(), n, ours); }
        put(own.path(), "first.db", 5);
        put(d.path(), "gone.db", 9);
        put(d.path(), "old.db.part", 9);
        fs::create_dir(d.path().join("sync/download-x")).unwrap();
        fs::write(d.path().join("db.lck"), "").unwrap();
        let conf = names("[options]\nx = [y]\n[same]\nServer = a\n[new]\n[old]\n[first]\n[none]\n[../x]\n");
        assert_eq!(conf, ["same", "new", "old", "first", "none"]);
        for _ in 0..2 { lay(d.path(), own.path(), &conf).unwrap(); }
        let mut v: Vec<String> = fs::read_dir(d.path().join("sync")).unwrap().flatten().map(|e| format!("{}{}", e.file_name().display(), if e.file_type().unwrap().is_symlink() { "@" } else { "" })).collect();
        v.sort();
        assert_eq!(v, ["first.db@", "new.db", "old.db.sig@", "old.db@", "same.db@"]);
        assert!(!d.path().join("db.lck").exists() && d.path().join("local").is_symlink());
    }
    /// The server says that it's still the same, as it has the same time.
    #[test]
    #[ignore = "only in a root for testing, with a network"]
    fn it_fetches_a_damaged_list_again() {
        assert!(std::env::var_os("SIMI_BOX").is_some(), "only in a disposable root");
        let d = tempfile::tempdir().unwrap();
        let get = || refresh(d.path(), SystemTime::now());
        assert!(get());
        let f = d.path().join(REPOS).join("sync/core.db");
        let (m, was) = (f.symlink_metadata().unwrap(), fs::read(&f).unwrap());
        assert!(m.is_file(), "the root's own list is just as new");
        fs::write(&f, &was[..5000]).unwrap();
        File::options().write(true).open(&f).unwrap().set_modified(m.modified().unwrap()).unwrap();
        assert!(get());
        assert_eq!(fs::read(&f).unwrap().len(), was.len());
        assert!(pacman::whole(&folder(d.path()), &pacman::locals()).is_ok());
    }
    /// cargo test -p simi -- --ignored --nocapture asks_for_projects
    #[test]
    #[ignore = "needs the network"]
    fn asks_for_projects() {
for n in ["paru-git", "yay-git", "neovim-git", "niri-git", "docker-git", "cling-git", "darling-git", "no-such-one-git"] {
            let v = web::get(&format!("{AUR}/cgit/aur.git/plain/.SRCINFO?h={n}"), INFO, 30).ok().and_then(|s| Info::read(&String::from_utf8_lossy(&s))).map(|i| (i.version.clone(), moving(&i, n))).unwrap_or_default();
            let began = std::time::Instant::now();
            println!("{n}: {} of {:?}: {:?}, {:?}", v.0, v.1.len(), states(&v.0, &v.1, |(u, a)| head(u, a)), began.elapsed());
        }
    }
}
