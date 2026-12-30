//! Asking pacman, as the user: what's installed, what the repositories have, and what would happen. Nothing here changes anything.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use qingqi::process::TempDir;

use crate::check::{self, Item};
use crate::versions;

const LOCAL: &str = "/var/lib/pacman/local";
const PACMAN: &str = "/usr/bin/pacman";

/// The longest file of pacman's or flatpak's own that's read. The one of a package with 100,000 files has 10 MB.
const LONGEST: u64 = 256 << 20;
/// A file of theirs, or a menu entry. Only if it's one: a pipe or a device in its place would keep us forever.
pub fn read(p: &Path) -> Option<Vec<u8>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let f = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(p).ok()?;
    let m = f.metadata().ok().filter(|m| m.is_file() && m.len() <= LONGEST)?;
    let mut v = Vec::with_capacity(m.len() as usize);
    f.take(LONGEST).read_to_end(&mut v).ok()?;
    Some(v)
}
pub fn read_text(p: &Path) -> Option<String> { String::from_utf8(read(p)?).ok() }

/// A package that's installed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local { pub name: String, pub version: String, pub url: String, pub conflicts: Vec<String>, pub provides: Vec<String>, pub depends: Vec<String> }

/// Everything installed. pacman takes ten times as long to say it.
pub fn locals() -> Vec<Local> { locals_in(Path::new(LOCAL)) }
fn locals_in(d: &Path) -> Vec<Local> {
    std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| local(&read_text(&e.path().join("desc"))?)).collect()
}
fn local(s: &str) -> Option<Local> {
    let (mut l, mut part) = (Local::default(), "");
    for s in s.lines() {
        if s.starts_with('%') && s.ends_with('%') { part = s; continue; }
        if s.is_empty() { continue; }
        match part { "%NAME%" => l.name = s.into(), "%VERSION%" => l.version = s.into(), "%URL%" => l.url = s.into(), "%CONFLICTS%" => l.conflicts.push(s.into()), "%PROVIDES%" => l.provides.push(s.into()), "%DEPENDS%" => l.depends.push(s.into()), _ => {} }
    }
    (!l.name.is_empty()).then_some(l)
}
/// What pacman has noted about an installed one, under a name like `BASE`.
pub fn said(l: &Local, what: &str) -> Option<String> { let s = read_text(&Path::new(LOCAL).join(format!("{}-{}", l.name, l.version)).join("desc"))?; s.lines().skip_while(|x| x.strip_prefix('%').and_then(|x| x.strip_suffix('%')) != Some(what)).nth(1).filter(|v| !v.is_empty()).map(str::to_owned) }
/// What an installed package's menu entries are.
pub fn entries(name: &str, version: &str) -> Vec<PathBuf> {
    let s = read_text(&Path::new(LOCAL).join(format!("{name}-{version}")).join("files")).unwrap_or_default();
    s.lines().filter(|l| l.starts_with("usr/share/applications/") && l.ends_with(".desktop")).map(|l| Path::new("/").join(l)).collect()
}

/// Whether an installed package's files are there and as large as they were packed. It's in the list of what's installed even if pacman was stopped while writing them. What the power took is shorter than it was, so it doesn't take reading them all.
pub fn is_whole(name: &str) -> bool {
    let Some(d) = std::fs::read_dir(LOCAL).into_iter().flatten().flatten().map(|e| e.path()).find(|p| check::name_of(p) == Some(name) && !check::is_half(p)) else { return true };
    if check::is_torn(&d) { return false; }
    let Ok(o) = Command::new("/usr/bin/bsdcat").arg(d.join("mtree")).stdin(Stdio::null()).stderr(Stdio::null()).output() else { return true };
    let files = read_text(&d.join("files")).unwrap_or_default();
    match lacks(&String::from_utf8_lossy(&o.stdout), &files, Path::new("/")) {
        Lacks::Nothing => true, Lacks::Some => false,
        // pacman knows what it was told to leave out.
        Lacks::Files => !Command::new(PACMAN).args(["-Qk", "--", name]).env("LC_ALL", "C").stdin(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stderr).lines().any(|l| l.ends_with("(No such file or directory)"))),
    }
}
/// Whether they're also what was packed, for when there's a reason to doubt it: that takes reading them all.
pub fn is_sound(name: &str) -> bool { Command::new(PACMAN).args(["-Qkk", "--", name]).env("LC_ALL", "C").stdin(Stdio::null()).output().is_ok_and(|o| !spoilt(&String::from_utf8_lossy(&o.stderr))) }
/// Settings may be changed, and rights or times too. Those pacman names on another line or for another reason.
fn spoilt(s: &str) -> bool { s.lines().any(|l| l.starts_with("warning: ") && ["(No such file or directory)", "(Size mismatch)", "checksum mismatch)", "(File type mismatch)", "(Symlink path mismatch)"].iter().any(|e| l.ends_with(e))) }
#[derive(PartialEq, Debug)]
enum Lacks { Nothing, /** A file isn't as large as it was. */ Some, /** One isn't there at all. */ Files }
/// Settings may be changed: those that `files` names after the others.
fn lacks(mtree: &str, files: &str, root: &Path) -> Lacks {
    let own: HashSet<&str> = files.split_once("%BACKUP%").map_or("", |x| x.1).lines().filter_map(|l| Some(l.split_once('\t')?.0)).collect();
    let mut gone = false;
    for l in mtree.lines() {
        let Some((p, rest)) = l.strip_prefix("./").filter(|l| !l.starts_with('.')).and_then(|l| l.split_once(' ')) else { continue };
        let Some(p) = plain(p) else { continue };
        let size = rest.split(' ').find_map(|w| w.strip_prefix("size=")?.parse::<u64>().ok());
        match std::fs::symlink_metadata(root.join(&p)) {
            Ok(m) => if let Some(n) = size && (!m.is_file() || m.len() != n) && !own.contains(p.as_str()) { return Lacks::Some; },
            Err(e) => gone |= e.kind() == std::io::ErrorKind::NotFound,
        }
    }
    if gone { Lacks::Files } else { Lacks::Nothing }
}
/// A name as an mtree writes it, with some bytes as "\\040".
fn plain(s: &str) -> Option<String> {
    let (mut out, mut b) = (vec![], s.bytes());
    while let Some(c) = b.next() { out.push(if c == b'\\' { (0..3).try_fold(0u32, |a, _| Some(a * 8 + (b.next()? as char).to_digit(8)?)).and_then(|n| u8::try_from(n).ok())? } else { c }); }
    String::from_utf8(out).ok()
}

/// What goes wrong when asking, or later when installing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trouble {
    /** The databases are older than what the servers have, or something installed would have to be updated with it. */ Old,
    /** It's the package that is too old for this system. */ Aged,
    /** These wouldn't work any more. */ Breaks(Vec<String>),
    /** The file isn't a whole package. */ Broken,
    /** Something it needs isn't in any repository. How it names that. */ Needs(String),
    /** Can't be together with this. */ Conflict(Vec<String>),
    /** Nothing can be reached. */ Offline, /** The network works, but not the server. */ Server, /** The server doesn't have the file any more. */ Gone,
    Locked, /** The lock is from before the computer was started. */ Left,
    Space, /** It couldn't write a file. */ Write,
    /** Files that belong to something else, or else the first one that's just there. */ Files(Option<String>),
    Other(String),
}
/// From pacman's own words, in English.
pub fn trouble(out: &str) -> Trouble {
    let has = |s: &str| out.contains(s);
    if has("unable to lock database") { return Trouble::Locked; }
    if FULL.iter().any(|s| has(s)) { return Trouble::Space; }
    if has("could not extract") { return Trouble::Write; }
    if has("exists in filesystem") || has("exists in both") {
        let free = |l: &str| l.strip_suffix(" exists in filesystem").and_then(|l| l.split_once(": ")).map(|x| x.1.to_owned());
        return Trouble::Files(if has("(owned by ") || has("exists in both") { None } else { out.lines().find_map(free) });
    }
    if has("conflicting dependencies") || has("unresolvable package conflicts") {
        // ":: a-1-1 and b-2-1 are in conflict. Remove b? [y/N]"
        return Trouble::Conflict(out.lines().filter_map(|l| l.split_once("Remove ").and_then(|x| x.1.split_once('?')).map(|x| x.0.to_owned())).collect());
    }
    // There's never been one, so nothing's to be found in it.
    if has("database file for") { return Trouble::Old; }
    if let Some(l) = out.lines().find_map(|l| l.split_once("target not found: ").or(l.split_once("unable to satisfy dependency '")).or(l.split_once("cannot resolve \""))) {
        return Trouble::Needs(l.1.chars().take_while(|c| !matches!(c, '\'' | '"' | ',' | ' ')).collect());
    }
    let b = breaks(out);
    if !b.is_empty() { let mut v: Vec<String> = b.into_iter().map(|b| b.2).collect(); v.sort(); v.dedup(); return Trouble::Breaks(v); }
    // One it was given, not one it downloaded.
    if has("could not find or read package") || has("missing package metadata") || out.lines().any(|l| l.starts_with("error: '") && (l.ends_with("': invalid or corrupted package") || l.ends_with("': cannot open package file"))) { return Trouble::Broken; }
    if has("could not satisfy dependencies") || has("returned error: 404") || has("signature from") || has("invalid or corrupted package (") || has("failed to commit transaction (invalid or corrupted package") { return Trouble::Old; }
    if has("requested URL returned error: ") { return Trouble::Server; }
    if has("Could not resolve host") || has("Failed to connect") || has("Operation too slow") || has("timed out") || has("Connection") || has("failed retrieving file") || has("failed to retrieve") { return Trouble::Offline; }
    let l = out.lines().rfind(|l| l.starts_with("error:")).or_else(|| out.lines().rfind(|l| !l.trim().is_empty())).unwrap_or("");
    Trouble::Other(crate::formats::clean(l.trim_start_matches("error:")))
}
/// How pacman and curl say that the disk is full.
pub const FULL: [&str; 6] = ["not enough free disk space", "No space left on device", "Disk quota exceeded", "Failure writing output to destination", "client returned ERROR on write", "Failed writing received data to disk"];
/// What would come in which version, and which package that breaks: ":: installing x (2-1) breaks dependency 'x=1' required by y".
pub fn breaks(out: &str) -> Vec<(String, String, String)> {
    out.lines().filter_map(|l| {
        let (new, by) = l.strip_prefix(":: installing ")?.split_once(" breaks dependency '")?;
        let (name, version) = new.split_once(" (")?;
        Some((name.into(), version.trim_end_matches(')').into(), by.rsplit_once(" required by ")?.1.trim().into()))
    }).collect()
}

fn pacman(args: &[&str], file: Option<&File>) -> Result<String, String> { pacman_with(args, file, vec![]) }
/// It also gets the descriptors `more`, under their own numbers.
fn pacman_with(args: &[&str], file: Option<&File>, more: Vec<i32>) -> Result<String, String> { pacman_at(None, args, file, more) }
/// By other lists of what the repositories have than pacman's own, if there's a folder with some.
fn pacman_at(db: Option<&Path>, args: &[&str], file: Option<&File>, more: Vec<i32>) -> Result<String, String> {
    let mut c = Command::new(PACMAN);
    let tidy = tidied(Path::new(LOCAL), &db.map_or(Path::new(LOCAL).with_file_name("sync"), |d| d.join("sync")), &qingqi::cache_dir().join("simi"));
    if let Some(d) = tidy.as_ref().map(TempDir::path).or(db) { c.arg("-b").arg(d); }
    c.args(args).env("LC_ALL", "C").stdin(match file.and_then(|f| f.try_clone().ok()) { Some(f) => f.into(), None => Stdio::null() });
    // SAFETY: only system calls, on descriptors that stay open until it has started.
    if !more.is_empty() { unsafe { c.pre_exec(move || { for f in &more { libc::fcntl(*f, libc::F_SETFD, 0); } Ok(()) }); } }
    let o = c.output().map_err(|e| e.to_string())?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    if o.status.success() { Ok(out.into_owned()) } else { Err(format!("{out}\n{err}")) }
}

/// The database without what's only half there since the power went while something was being installed. pacman wouldn't touch those packages, not even to ask what it would do. The part that runs as root puts them in order.
fn tidied(local: &Path, sync: &Path, to: &Path) -> Option<TempDir> {
    let all: Vec<PathBuf> = std::fs::read_dir(local).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    if !all.iter().any(|p| check::is_half(p)) { return None; }
    std::fs::create_dir_all(to).ok()?;
    let d = TempDir::new(to).ok()?;
    let link = |a: &Path, b: &Path| std::os::unix::fs::symlink(a, b).ok();
    std::fs::create_dir(d.path().join("local")).ok()?;
    link(sync, &d.path().join("sync"))?;
    link(&local.join("ALPM_DB_VERSION"), &d.path().join("local/ALPM_DB_VERSION"))?;
    // It takes no links for the folders themselves.
    for p in all.iter().filter(|p| !check::is_half(p)) {
        let n = d.path().join("local").join(p.file_name()?);
        std::fs::create_dir(&n).ok()?;
        for f in ["desc", "files"] { link(&p.join(f), &n.join(f))?; }
    }
    Some(d)
}

/// A package in a repository.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct There { pub repo: String, pub name: String, pub version: String, pub url: String }
/// Those of `names` the repositories have. Of several with one name it's the first, which pacman would take.
pub fn there(names: &[String]) -> Vec<There> {
    let names: Vec<&str> = names.iter().map(String::as_str).filter(|n| check::is_name(n)).collect();
    if names.is_empty() { return vec![]; }
    // It's also an error if some aren't there.
    let mut c = Command::new(PACMAN);
    c.args(["-Si", "--"]).args(&names).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    c.output().map(|o| infos(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}
fn infos(s: &str) -> Vec<There> {
    let mut out: Vec<There> = vec![];
    for part in s.split("\n\n") {
        let mut t = There::default();
        for l in part.lines() {
            let Some((k, v)) = l.split_once(" : ") else { continue };
            match k.trim() { "Repository" => t.repo = v.into(), "Name" => t.name = v.into(), "Version" => t.version = v.into(), "URL" => t.url = v.into(), _ => {} }
        }
        if !t.name.is_empty() && !out.iter().any(|o| o.name == t.name) { out.push(t); }
    }
    out
}

/// Which of these paths, each without a `/` before it, belong to installed packages with other names. None if pacman doesn't say.
pub fn owned(paths: &HashSet<String>, names: &[String]) -> Option<HashSet<String>> {
    if paths.is_empty() { return Some(HashSet::new()); }
    let mut c = Command::new(PACMAN);
    c.args(["-Qo", "--"]).args(paths.iter().map(|p| format!("/{p}"))).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    Some(owners(&String::from_utf8_lossy(&c.output().ok()?.stdout), names))
}
fn owners(s: &str, names: &[String]) -> HashSet<String> { s.lines().filter_map(|l| l.rsplit_once(" is owned by ")).filter(|(_, o)| !o.split(' ').next().is_some_and(|o| names.iter().any(|n| n == o))).map(|(p, _)| p.trim_matches('/').to_owned()).collect() }

/// What pacman would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan { pub items: Vec<Item>, /** To download. */ pub bytes: u64, /** Installed ones it can't be together with. */ pub conflicts: Vec<String>, /** Installed ones that what it brings from a repository needs, and which there's an update for. */ pub old: Vec<String>, /** What the new ones provide, and what they can't be together with. */ pub new: Vec<Local> }
const PLAN: &str = "%r|%n|%v|%s|%H|%P|%D";

/// What `pacman -S` would install for these, each as `name` or `repo/name`.
pub fn plan(targets: &[String], locals: &[Local]) -> Result<Plan, Trouble> { plan_with(targets, locals, pending()) }
/// The same for whoever has asked already what's pending, since that takes longer than all else.
pub fn plan_with(targets: &[String], locals: &[Local], new: Pending) -> Result<Plan, Trouble> {
    let mut a = vec!["-Sp", "--print-format", PLAN, "--"];
    a.extend(targets.iter().map(String::as_str));
    planned(new, || pacman(&a, None), locals)
}
/// Which packages of the repositories serve these needs, each as `repo/name`, and what none of them does.
pub fn serve(needs: &[String]) -> Result<(Vec<String>, Vec<String>), Trouble> {
    let (mut v, mut rest) = (needs.to_vec(), vec![]);
    while !v.is_empty() {
        let mut a = vec!["-Sddp", "--print-format", "%r/%n", "--"];
        a.extend(v.iter().map(String::as_str));
        match pacman(&a, None) {
            Ok(s) => return Ok((s.lines().filter(|l| l.split_once('/').is_some_and(|(r, n)| check::is_name(r) && check::is_name(n))).map(str::to_owned).collect(), rest)),
            // It names all of those at once.
            Err(e) => {
                let gone: Vec<&str> = e.lines().filter_map(|l| l.split_once("target not found: ")).map(|x| x.1.trim()).collect();
                let before = v.len();
                v.retain(|d| if gone.contains(&d.as_str()) { rest.push(d.clone()); false } else { true });
                if v.len() == before { return Err(trouble(&e)); }
            }
        }
    }
    Ok((vec![], rest))
}
/// What `pacman -U` would install for this file. pacman reads it itself, so this also says whether it takes it.
pub fn plan_file(f: &File, locals: &[Local]) -> Result<Plan, Trouble> { planned(pending(), || pacman(&["-Up", "--print-format", PLAN, "--", "/proc/self/fd/0"], Some(f)), locals) }
/// The same for several, which are ours.
pub fn plan_files(f: &[&File], locals: &[Local]) -> Result<Plan, Trouble> {
    // The files themselves, not whatever is called like them by now.
    let mine: Vec<i32> = f.iter().map(|f| f.as_raw_fd()).collect();
    let paths: Vec<String> = mine.iter().map(|f| format!("/proc/self/fd/{f}")).collect();
    let mut a = vec!["-Up", "--print-format", PLAN, "--"];
    a.extend(paths.iter().map(String::as_str));
    planned(pending(), || pacman_with(&a, None, mine), locals)
}
fn planned(new: Pending, ask: impl FnOnce() -> Result<String, String>, locals: &[Local]) -> Result<Plan, Trouble> {
    let s = ask().map_err(|e| match trouble(&e) {
        Trouble::Needs(d) => { let v = versions_of(&d, locals); lacking(d, &v) }
        Trouble::Breaks(v) => {
            let have = |n: &str| locals.iter().find(|l| l.name == n).map_or("", |l| &l.version);
            let newer = breaks(&e).iter().all(|b| versions::compare(&b.1, have(&b.0)).is_gt());
            // Those that have a newer version themselves would come with an update.
            if newer && { let t = there(&v); v.iter().all(|n| t.iter().any(|t| t.name == *n && versions::compare(&t.version, have(n)).is_gt())) } { Trouble::Old } else { Trouble::Breaks(v) }
        }
        t => t,
    })?;
    let (mut p, needs) = read_plan(&s, locals).ok_or_else(|| Trouble::Other("pacman".into()))?;
    if !needs.is_empty() { p.old = beneath(needs, locals, &new.join().unwrap_or_default()); }
    Ok(p)
}
/// In which versions there is what's needed, installed or in a repository.
fn versions_of(d: &str, locals: &[Local]) -> Vec<String> {
    let n = versions::wish(d).0.to_owned();
    let of = |p: &str| { let (m, _, v) = versions::wish(p); (m == n && !v.is_empty()).then(|| v.to_owned()) };
    let mut v: Vec<String> = locals.iter().flat_map(|l| (l.name == n).then(|| l.version.clone()).into_iter().chain(l.provides.iter().filter_map(|p| of(p)))).collect();
    if !check::is_name(&n) { return v; }
    // Also those that only provide it, as with libraries.
    for l in pacman(&["-Sddp", "--print-format", "%n|%v|%P", "--", &n], None).unwrap_or_default().lines() {
        if let [m, w, p] = l.split('|').collect::<Vec<_>>()[..] { if m == n { v.push(w.into()); } v.extend(p.split_whitespace().filter_map(of)); }
    }
    v
}
/// What updating everything from the repositories would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Whole { pub items: Vec<Item>, /** Installed ones that go, and for which new one. */ pub gone: Vec<(Item, Item)> }
/// By the lists in that folder. If it can't be done, what pacman says about that. What was cut off while it was installed is asked for as well, since pacman doesn't know any more that it's there.
pub fn whole(db: &Path, locals: &[Local]) -> Result<Whole, String> {
    let how = format!("{PLAN}|%R");
    let ask = |more: &[String]| { let mut a = vec!["-Sup", "--print-format", &how, "--"]; a.extend(more.iter().map(String::as_str)); pacman_at(Some(db), &a, None, vec![]) };
    let half: Vec<String> = std::fs::read_dir(LOCAL).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && check::is_half(p)).filter_map(|p| check::name_of(&p).filter(|n| check::is_name(n)).map(str::to_owned)).collect();
    // No repository may have it.
    let s = match ask(&half) { Err(_) if !half.is_empty() => ask(&[]), r => r }?;
    read_whole(&s, locals, &|n| pacman_at(Some(db), &["-Si", "--", n], None, vec![]).is_ok()).ok_or_else(|| "pacman".into())
}
/// `there`: whether a repository has something called so. Then nothing takes its place.
fn read_whole(s: &str, locals: &[Local], there: &dyn Fn(&str) -> bool) -> Option<Whole> {
    let lines: Vec<&str> = s.lines().filter(|l| l.contains('|')).collect();
    if lines.is_empty() { return Some(Whole::default()); }
    let (own, last): (Vec<&str>, Vec<&str>) = lines.iter().map(|l| l.rsplit_once('|')).collect::<Option<Vec<_>>>()?.into_iter().unzip();
    let (p, _) = read_plan(&own.join("\n"), locals)?;
    let hit = |a: &Local, b: &Local| a.conflicts.iter().any(|c| versions::fits(&b.name, &b.version, &b.provides, c));
    let gone = locals.iter().filter(|l| !p.new.iter().any(|n| n.name == l.name)).filter_map(|l| {
        let by = last.iter().position(|r| r.split_whitespace().any(|r| versions::fits(&l.name, &l.version, &[], r))).filter(|_| !there(&l.name)).or_else(|| p.new.iter().position(|n| hit(n, l) || hit(l, n)))?;
        Some((Item { repo: "local".into(), name: l.name.clone(), version: l.version.clone() }, p.items[by].clone()))
    }).collect();
    Some(Whole { items: p.items, gone })
}
/// What there's a newer version of by those lists, if it can't be told what updating it would do. Without what the user holds back.
pub fn newer(db: &Path) -> Vec<(String, String)> { pacman_at(Some(db), &["-Qu"], None, vec![]).unwrap_or_default().lines().filter(|l| !l.ends_with("[ignored]")).filter_map(|l| { let (n, v) = l.split_once(' ')?; Some((n.to_owned(), v.split_once(" -> ")?.1.to_owned())) }).collect() }
/// What's installed that these repositories don't have.
pub fn foreign(db: &Path) -> HashSet<String> { pacman_at(Some(db), &["-Qmq"], None, vec![]).unwrap_or_default().lines().map(str::to_owned).collect() }
/// Whether what's needed isn't there at all, or this system is too old for it or too new.
fn lacking(d: String, there: &[String]) -> Trouble {
    if there.is_empty() { return Trouble::Needs(d); }
    let (_, op, v) = versions::wish(&d);
    if matches!(op, "=" | "<" | "<=") && there.iter().all(|h| !versions::compare(h, v).is_lt()) { Trouble::Aged } else { Trouble::Old }
}
/// What the repositories have in a newer version, without what the user holds back.
pub fn pending() -> Pending { std::thread::spawn(|| pacman(&["-Qu"], None).unwrap_or_default().lines().filter(|l| !l.ends_with("[ignored]")).filter_map(|l| Some(l.split_once(' ')?.0.to_owned())).collect()) }
pub type Pending = std::thread::JoinHandle<HashSet<String>>;
/// Which of `among` are needed for these dependencies, directly or not.
fn beneath(mut needs: Vec<String>, locals: &[Local], among: &HashSet<String>) -> Vec<String> {
    if among.is_empty() { return vec![]; }
    let by: HashMap<&str, &Local> = locals.iter().map(|l| (l.name.as_str(), l)).collect();
    let (mut asked, mut seen, mut out) = (HashSet::new(), HashSet::new(), vec![]);
    while let Some(d) = needs.pop() {
        if !asked.insert(d.clone()) { continue; }
        let fits = |l: &&Local| versions::fits(&l.name, &l.version, &l.provides, &d);
        let Some(l) = by.get(versions::wish(&d).0).copied().filter(|l| fits(l)).or_else(|| locals.iter().find(fits)) else { continue };
        if !seen.insert(l.name.as_str()) { continue; }
        if among.contains(&l.name) { out.push(l.name.clone()); }
        needs.extend(l.depends.iter().cloned());
    }
    out.sort();
    out
}
/// And what those from the repositories depend on. The others were made for the system as it is, or for whatever was then.
fn read_plan(s: &str, locals: &[Local]) -> Option<(Plan, Vec<String>)> {
    let mut p = Plan::default();
    let (mut new, mut needs) = (vec![], vec![]);
    for l in s.lines().filter(|l| l.contains('|')) {
        let f: Vec<&str> = l.split('|').collect();
        let [repo, name, version, size, conflicts, provides, depends] = f[..] else { return None };
        p.items.push(Item::read(&format!("{repo} {name} {version}"))?);
        let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        if repo != "local" { p.bytes += size.parse::<u64>().unwrap_or(0); needs.extend(words(depends)); }
        new.push(Local { name: name.into(), version: version.into(), conflicts: words(conflicts), provides: words(provides), ..Default::default() });
    }
    if p.items.is_empty() { return None; }
    p.conflicts = conflicts(&new, locals);
    p.new = new;
    Some((p, needs))
}
/// Which installed packages the new ones can't be together with.
pub fn conflicts(new: &[Local], locals: &[Local]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let hit = |a: &Local, b: &Local| a.conflicts.iter().any(|c| versions::fits(&b.name, &b.version, &b.provides, c));
    for l in locals {
        // Those are replaced by their new version.
        if new.iter().any(|n| n.name == l.name) { continue; }
        if new.iter().any(|n| hit(n, l) || hit(l, n)) { out.push(l.name.clone()); }
    }
    out.sort();
    out
}

/// Why something can't be removed.
#[derive(Clone, PartialEq, Debug)]
pub enum Stays { /** These need it. */ Needed(Vec<String>), /** The system can't do without it. */ Held, Other(String) }
/// What would go with these: also what was only there for them, but nothing that's needed or that somebody wanted.
pub fn removal(names: &[String]) -> Result<Vec<Item>, Stays> {
    let held = Command::new("/usr/bin/pacman-conf").arg("HoldPkg").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let is_held = |n: &str| held.lines().any(|h| h == n);
    if names.iter().any(|n| is_held(n)) { return Err(Stays::Held); }
    let mut a = vec!["-Rsp", "--print-format", "%r %n %v", "--"];
    a.extend(names.iter().map(String::as_str));
    let s = pacman(&a, None).map_err(|e| { let v = needed(&e); if v.is_empty() { Stays::Other(crate::formats::clean(e.lines().find(|l| l.starts_with("error:")).unwrap_or("pacman"))) } else { Stays::Needed(v) } })?;
    let v = s.lines().map(Item::read).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty()).ok_or(Stays::Other("pacman".into()))?;
    if v.iter().any(|i| is_held(&i.name)) { return Err(Stays::Held); }
    Ok(v)
}
/// ":: removing glib2 breaks dependency 'glib2>=2' required by gtk4".
fn needed(out: &str) -> Vec<String> {
    let mut v: Vec<String> = out.lines().filter(|l| l.contains(" breaks dependency '")).filter_map(|l| Some(l.rsplit_once(" required by ")?.1.trim().to_owned())).filter(|n| check::is_name(n)).collect();
    v.sort();
    v.dedup();
    v
}

/// Of what a plan brings, what's there already in another version. More than what was asked for means half an update, which breaks things.
pub fn updates(p: &Plan, asked: &[&str], locals: &[Local]) -> Vec<String> {
    let have: HashMap<&str, &str> = locals.iter().map(|l| (l.name.as_str(), l.version.as_str())).collect();
    p.items.iter().filter(|i| !asked.contains(&i.name.as_str()) && have.get(i.name.as_str()).is_some_and(|v| *v != i.version)).map(|i| i.name.clone()).collect()
}
/// Dependencies nothing installed satisfies.
pub fn missing<'a>(deps: impl IntoIterator<Item = &'a String>, locals: &[Local]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for d in deps { let d = d.split_once(": ").map_or(d.as_str(), |x| x.0); if !v.iter().any(|o| o == d) && !locals.iter().any(|l| versions::fits(&l.name, &l.version, &l.provides, d)) { v.push(d.into()); } }
    v
}
/// The SHA-256 sum a repository has for this very version.
pub fn known_sum(name: &str, version: &str) -> Vec<(String, String)> {
    // Every repository that has the name, not only the first.
    let Ok(s) = pacman(&["-Si", "--", name], None) else { return vec![] };
    let repos: Vec<String> = s.lines().filter_map(|l| l.strip_prefix("Repository")?.split_once(" : ").map(|x| x.1.trim().to_owned())).collect();
    repos.iter().filter_map(|r| {
        let o = pacman(&["-Sddp", "--print-format", "%v %h", "--", &format!("{r}/{name}")], None).ok()?;
        let (v, h) = o.trim().split_once(' ')?;
        (v == version && check::is_sum(h)).then(|| (r.clone(), h.to_owned()))
    }).collect()
}

/// The processor recipes are for, besides "any".
pub fn machine() -> &'static str { std::env::consts::ARCH }
/// Whether pacman takes packages for this processor. Some systems have newer ones than the plain x86_64 as well.
pub fn runs_here(arch: &str) -> bool {
    static MORE: OnceLock<String> = OnceLock::new();
    ["any", machine()].contains(&arch) || MORE.get_or_init(|| Command::new("/usr/bin/pacman-conf").arg("Architecture").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()).lines().any(|l| l.trim() == arch)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_goes_with_an_update() {
        let l = |n: &str, conflicts: &[&str]| Local { name: n.into(), version: "1-1".into(), conflicts: conflicts.iter().map(|c| (*c).to_owned()).collect(), ..Default::default() };
        let own = [l("ua", &[]), l("ub", &[]), l("ud", &[]), l("ue", &[]), l("old", &["uc"])];
        let gone = |s: &str, there: &str| { let w = read_whole(s, &own, &|n| n == there).unwrap(); (w.items.len(), w.gone.iter().map(|(a, b)| format!("{} {} {}", a.name, b.name, b.version)).collect::<Vec<_>>().join(", ")) };
        assert_eq!(gone("", ""), (0, String::new()));
        assert_eq!(gone(" there is nothing to do\n", ""), (0, String::new()));
        // It's replaced, one can't be together with another, or the other way round. What a repository still has is only replaced if it can't stay.
        let s = "own|ua|2-1|9||||\nown|uc|2-1|9||ub=1||ub ue<1\nown|ud|2-1|9|ue|||\n";
        assert_eq!(gone(s, ""), (3, "ub uc 2-1, ue ud 2-1, old uc 2-1".into()));
        assert_eq!(gone(s, "ub"), (3, "ue ud 2-1, old uc 2-1".into()));
        // What's updated itself doesn't go.
        assert_eq!(gone("own|ub|2-1|9||||\nown|uc|2-1|9||||ub\n", ""), (2, "old uc 2-1".into()));
        assert!(read_whole("own|ua\n", &own, &|_| false).is_none());
    }
    #[test]
    fn whose_paths_are() {
        let of = |s: &str| owners(s, &["a-bin".into()]);
        assert_eq!(of("/usr/lib/a/ is owned by a-bin 1-1\n/usr/lib/systemd/ is owned by systemd 261-1\n/usr/lib/systemd/ is owned by a-bin 1-1\n/usr/bin/x is owned by y is owned by b 1-1\n"), ["usr/lib/systemd".to_owned(), "usr/bin/x is owned by y".into()].into());
        assert!(of("").is_empty());
    }
    /// Two that need each other, and by then something else has the first one's name.
    #[test]
    #[ignore = "asks pacman"]
    fn plans_what_is_open() {
        let d = tempfile::tempdir().unwrap();
        let pack = |n: &str, needs: &str| {
            std::fs::write(d.path().join(".PKGINFO"), format!("pkgname = {n}\npkgbase = {n}\npkgver = 1-1\npkgdesc = x\nurl = https://example.com\nbuilddate = 1\npackager = x\nsize = 1\narch = any\n{needs}")).unwrap();
            let p = d.path().join(format!("{n}-1-1-any.pkg.tar"));
            assert!(Command::new("/usr/bin/bsdtar").arg("-cf").arg(&p).arg("-C").arg(d.path()).arg(".PKGINFO").status().unwrap().success());
            p
        };
        let (a, b) = (pack("simi-a", "depend = simi-b\n"), pack("simi-b", ""));
        let open = [File::open(&a).unwrap(), File::open(&b).unwrap()];
        std::fs::rename(pack("simi-c", ""), &a).unwrap();
        let mut n: Vec<String> = plan_files(&open.iter().collect::<Vec<_>>(), &locals()).unwrap().items.into_iter().map(|i| i.name).collect();
        n.sort();
        assert_eq!(n, ["simi-a", "simi-b"]);
    }
    fn l(name: &str, version: &str, conflicts: &[&str], provides: &[&str]) -> Local { let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect(); Local { name: name.into(), version: version.into(), conflicts: v(conflicts), provides: v(provides), ..Default::default() } }

    #[test]
    fn reads_what_is_installed() {
        let s = "%NAME%\nwechat-appimage\n\n%VERSION%\n4.1.13-8\n\n%DEPENDS%\nfuse2\n\n%CONFLICTS%\nwechat\nwechat-bin\n\n%PROVIDES%\nwechat\n\n";
        assert_eq!(local(s).unwrap(), Local { depends: vec!["fuse2".into()], ..l("wechat-appimage", "4.1.13-8", &["wechat", "wechat-bin"], &["wechat"]) });
        assert_eq!(local(""), None);
    }
    #[test]
    fn plans() {
        let have = [l("nss", "3.1-1", &[], &[]), l("pulseaudio", "17-1", &[], &[]), l("jack", "1-1", &["pipewire-pulse"], &[]), l("simv", "0.1-1", &["simv"], &["simv"])];
        let (p, needs) = read_plan("extra|nss|3.2-1|1000|||glibc  zlib>=1\nextra|pipewire-pulse|1:1.6-1|500|pulseaudio|pulse-native-provider|\nlocal|simv|0.2-1|99|simv-git||gtk3\n", &have).unwrap();
        assert_eq!(needs, ["glibc", "zlib>=1"]);
        assert_eq!((p.items.len(), p.bytes, p.conflicts.join(" ")), (3, 1500, "jack pulseaudio".into()));
        assert_eq!(updates(&p, &["simv"], &have), ["nss"]);
        assert_eq!(read_plan("extra|a b|1|1|||\n", &[]), None);
        assert_eq!(read_plan("", &[]), None);
        assert_eq!(missing(["nss>=3.2".to_string(), "pulseaudio".into(), "gone: why".into(), "gone".into()].iter(), &have), ["nss>=3.2", "gone"]);
    }
    #[test]
    fn says_what_is_wrong() {
        for (s, t) in [
            ("error: failed to synchronize all databases (unable to lock database)", Trouble::Locked),
            (":: a-1-1 and wechat-2-1 are in conflict. Remove wechat? [y/N] \nerror: unresolvable package conflicts detected\nerror: failed to prepare transaction (conflicting dependencies)", Trouble::Conflict(vec!["wechat".into()])),
            ("warning: cannot resolve \"gtkmm>=2\", a dependency of \"b\"\nerror: failed to prepare transaction (could not satisfy dependencies)", Trouble::Needs("gtkmm>=2".into())),
            (":: unable to satisfy dependency 'glibc<2' required by old1\nerror: failed to prepare transaction (could not satisfy dependencies)", Trouble::Needs("glibc<2".into())),
            ("error: target not found: nosuch", Trouble::Needs("nosuch".into())),
            ("warning: database file for 'core' does not exist (use '-Sy' to download)\nerror: target not found: gtk3", Trouble::Old),
            ("installing big...\nerror: could not extract /usr/share/big/big (Write failed)\nerror: failed to commit transaction (transaction aborted)", Trouble::Write),
            (":: installing x (2-1) breaks dependency 'x=1' required by y\n:: installing x (2-1) breaks dependency 'x<2' required by b\nerror: failed to prepare transaction (could not satisfy dependencies)", Trouble::Breaks(vec!["b".into(), "y".into()])),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : The requested URL returned error: 404", Trouble::Old),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : The requested URL returned error: 503", Trouble::Server),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : Could not resolve host: mirror", Trouble::Offline),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : Failure writing output to destination, passed 4096 returned 0", Trouble::Space),
            ("error: Partition / too full: 9 blocks needed, 1 blocks free\nerror: failed to commit transaction (not enough free disk space)", Trouble::Space),
            ("error: failed to commit transaction (conflicting files)\nsimv: /usr/bin/simv exists in filesystem (owned by other)", Trouble::Files(None)),
            ("error: failed to commit transaction (conflicting files)\ndirty: /usr/bin/a b exists in filesystem\ndirty: /usr/bin/c exists in filesystem", Trouble::Files(Some("/usr/bin/a b".into()))),
            ("error: could not open file cut.pkg.tar.zst: Truncated zstd input\nerror: 'cut.pkg.tar.zst': cannot open package file", Trouble::Broken),
            ("error: missing package metadata in x\nerror: '/proc/self/fd/0': invalid or corrupted package", Trouble::Broken),
            ("error: x: signature from \"A <a@b>\" is unknown trust\nerror: failed to commit transaction (invalid or corrupted package (PGP signature))", Trouble::Old),
            ("error: could not open file /var/lib/pacman/local/x-1-1/desc: No such file or directory\nerror: failed to prepare transaction (invalid or corrupted package)", Trouble::Other("failed to prepare transaction (invalid or corrupted package)".into())),
            ("error: what is this", Trouble::Other("what is this".into())),
        ] { assert_eq!(trouble(s), t, "{s}"); }
    }
    #[test]
    fn too_old_or_too_new() {
        for (d, there, t) in [("lib=1-1", &["2-1"][..], Trouble::Aged), ("lib<2", &["2.1-1", "3-1"], Trouble::Aged), ("lib.so=1-64", &["2-64"], Trouble::Aged), ("lib>=3", &["2-1"], Trouble::Old), ("lib=3-1", &["2-1"], Trouble::Old), ("lib", &["2-1"], Trouble::Old), ("lib<2", &[], Trouble::Needs("lib<2".into()))] { assert_eq!(lacking(d.into(), &there.iter().map(|s| s.to_string()).collect::<Vec<_>>()), t, "{d}"); }
    }
    #[test]
    fn half_an_update() {
        let on = |n: &str, d: &[&str]| Local { depends: d.iter().map(|s| s.to_string()).collect(), ..l(n, "1-1", &[], &[]) };
        let have = [on("gtk3", &["glib2", "libx.so=1-64"]), on("glib2", &["glibc", "gtk3"]), on("glibc", &[]), Local { provides: vec!["libx.so=1-64".into()], ..on("libx", &["glibc"]) }, on("other", &["glibc"])];
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        assert_eq!(beneath(vec!["gtk3>=1".into()], &have, &set(&["glibc", "libx", "other"])), ["glibc", "libx"]);
        assert!(beneath(vec!["glib2".into()], &have, &set(&["other"])).is_empty() && beneath(vec!["new".into()], &have, &set(&["glibc"])).is_empty());
    }
    #[test]
    fn files_that_are_missing() {
        let d = tempfile::tempdir().unwrap();
        for (p, s) in [("usr/bin/big", "12345"), ("usr/share/a b/微", "123"), ("etc/big.conf", "changed")] { let p = d.path().join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, s).unwrap(); }
        let m = |more: &str| lacks(&format!("#mtree\n/set type=file uid=0\n./.PKGINFO time=1 size=9\n./usr time=1 type=dir\n./usr/bin/big time=1.0 size=5 sha256digest=ab\n./etc/big.conf time=1 size=2\n{more}"), "%FILES%\netc/big.conf\n\n%BACKUP%\netc/big.conf\tab12\n", d.path());
        assert_eq!(m("./usr/share/a\\040b/\\345\\276\\256 time=1 size=3\n"), Lacks::Nothing);
        assert_eq!((m("./usr/bin time=1 size=3\n"), m("./usr/share/a\\040b/\\345\\276\\256 size=4\n")), (Lacks::Some, Lacks::Some));
        assert_eq!((m("./usr/gone time=1 type=link link=x\n"), m("./usr/gone size=1\n./usr/bin/big size=6\n")), (Lacks::Files, Lacks::Some));
        assert!(spoilt("warning: big: /usr/bin/big (No such file or directory)\n") && spoilt("warning: big: /usr/share/a (SHA256 checksum mismatch)\n") && spoilt("warning: big: /usr/share/a b (Size mismatch)\n"));
        assert!(!spoilt("backup file: big: /etc/big.conf (SHA256 checksum mismatch)\nwarning: big: /usr/share/big (Permissions mismatch)\nwarning: big: /usr/share/x (Permission denied)\nwarning: big: /usr/share/x (Modification time mismatch)\n"));
    }
    #[test]
    fn without_what_is_half_there() {
        let d = tempfile::tempdir().unwrap();
        let (local, to) = (d.path().join("local"), d.path().join("cache"));
        let put = |n: &str, f: &str, s: &str| { std::fs::create_dir_all(local.join(n)).unwrap(); std::fs::write(local.join(n).join(f), s).unwrap(); };
        put("a-1-1", "desc", "%NAME%\na\n");
        std::fs::write(local.join("ALPM_DB_VERSION"), "9\n").unwrap();
        assert!(tidied(&local, &local.with_file_name("sync"), &to).is_none());
        put("b-1-1", "mtree", "x");
        let t = tidied(&local, &local.with_file_name("sync"), &to).unwrap();
        assert!(t.path().join("local/a-1-1/desc").is_file() && t.path().join("local/ALPM_DB_VERSION").is_file() && !t.path().join("local/b-1-1").exists());
    }
    #[test]
    fn processors() { assert!(runs_here("any") && runs_here(machine()) && !runs_here("m68k") && !runs_here("")); }
    #[test]
    fn several_repositories() {
        let v = infos("Repository      : mine\nName            : simv\nVersion         : 2-1\nURL             : https://x.org/simv\n\nRepository      : extra\nName            : simv\nVersion         : 1-1\n\n");
        assert_eq!((v.len(), v[0].repo.as_str(), v[0].url.as_str()), (1, "mine", "https://x.org/simv"));
    }
}
