//! The part of simi that runs as root, started by pkexec after the password.
//!
//! It takes no arguments and believes nothing it's told. A job comes in as lines on stdin, an answer goes out as lines on stdout. Two jobs there are: `get`, packages from pacman's own repositories, and `put`, package files whose bytes follow the job. No path ever comes in, so there's none to swap. The files are copied to where only root gets, and their sums compared with those of what the user was shown. Before pacman may do anything, it says what it would do, and that has to be what the user was shown as well.
//!
//! Two things it does on its own. What it installed only for building goes again at the end, however that came. And what an installation left behind that was cut off is put in order, if it's about the same package.

#[path = "../check.rs"]
mod check;

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use check::{Item, Lock};

const HOME: &str = "/var/cache/simi";
const LOCAL: &str = "/var/lib/pacman/local";
/// What pacman says, and what's said then.
const LOCKED: (&str, &str) = ("unable to lock database", "fail locked");
/// More than any job is.
const LONG: usize = 1 << 20;
const MOST: u64 = 64 << 30;

fn main() {
    // SAFETY: only system calls, before there's anything else.
    unsafe {
        if libc::geteuid() != 0 { eprintln!("simi-root: pkexec"); std::process::exit(1); }
        libc::umask(0o022);
        // Closing the window or the terminal is no reason to stop half way.
        libc::setsid();
    }
    if std::env::args_os().len() != 1 || std::env::set_current_dir("/").is_err() { std::process::exit(1); }
    apart();
    let (mut input, mut aside) = (Input { bytes: vec![], over: false }, vec![]);
    say("ready");
    // After one that failed it's over. The window asks for the password again before it tries anew.
    while let Some(j) = input.job() { match j.and_then(|j| j.run(&mut input, &mut aside)) { Ok(()) => say("done"), Err(No(e)) => { say(&e); break; } } }
    clear(&aside);
}

/// Every program gets this and nothing of what we were given.
fn command(p: &str) -> Command {
    let mut c = Command::new(p);
    c.env_clear().envs([("PATH", "/usr/bin"), ("HOME", "/root"), ("LC_ALL", "C"), ("LANG", "C")]).current_dir("/").stdin(Stdio::null());
    c
}
/// Out of the user's session, which systemd may end together with everything in it.
fn apart() {
    if !Path::new("/run/systemd/system").exists() { return; }
    let pid = std::process::id().to_string();
    command("/usr/bin/busctl").args(["--quiet", "call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartTransientUnit", "ssa(sv)a(sa(sv))", &format!("simi-{pid}.scope"), "fail", "2", "PIDs", "au", "1", &pid, "Description", "s", "simi", "0"]).stdout(Stdio::null()).stderr(Stdio::null()).status().ok();
}

/// One line for the window, which may be gone.
fn say(l: &str) { let mut o = std::io::stdout().lock(); o.write_all(format!("{}\n", l.replace('\n', " ")).as_bytes()).and_then(|()| o.flush()).ok(); }

/// Why a job isn't done: the line that says so.
struct No(String);
type R<T> = Result<T, No>;
fn no<T>(why: &str) -> R<T> { Err(No(format!("fail {why}"))) }

struct Input { bytes: Vec<u8>, over: bool }
impl Input {
    fn more(&mut self) -> bool {
        let mut b = [0u8; 1 << 16];
        let n = std::io::stdin().lock().read(&mut b).unwrap_or(0);
        self.bytes.extend_from_slice(&b[..n]);
        self.over = n == 0;
        n > 0
    }
    fn line(&mut self) -> Option<String> {
        loop {
            if let Some(i) = self.bytes.iter().position(|b| *b == b'\n') { let l: Vec<u8> = self.bytes.drain(..=i).collect(); return String::from_utf8(l[..i].to_vec()).ok(); }
            if self.bytes.len() > LONG || !self.more() { return None; }
        }
    }
    /// The next job, or None once the window's gone.
    fn job(&mut self) -> Option<R<Job>> {
        let mut lines = vec![];
        loop {
            let l = self.line()?;
            // One for the job before, which was over by then.
            if lines.is_empty() && l == "cancel" { continue; }
            if l == "go" { break; }
            lines.push(l);
            if lines.len() > 20_000 { return None; }
        }
        Some(Job::read(&lines).ok_or(No("fail job".into())))
    }
    /// Whether the window wants to stop, or is gone. Doesn't wait.
    fn wants_out(&mut self) -> bool {
        let mut f = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: one descriptor of ours.
        if !self.over && unsafe { libc::poll(&mut f, 1, 0) } > 0 { self.more(); }
        self.over || self.bytes.starts_with(b"cancel\n")
    }
}

#[derive(Debug, PartialEq)]
struct Sent { size: u64, sum: String, name: String, version: String }
#[derive(Debug, PartialEq, Default)]
struct Job { /** Repository packages asked for. */ want: Vec<Item>, /** Only there for others. */ aside: bool, /** One that was cut off left its lock, and the user wants to go on. */ left: bool, /** To stay, although they were only there for others. */ keep: Vec<String>, files: Vec<Sent>, /** All that may be installed. */ plan: Vec<Item> }
impl Job {
    fn read(lines: &[String]) -> Option<Self> {
        let (kind, rest) = lines.split_first()?;
        let mut j = Job { aside: kind == "get aside", ..Default::default() };
        let put = match kind.as_str() { "get" | "get aside" => false, "put" => true, _ => return None };
        for l in rest {
            if l == "left" { j.left = true; continue; }
            let (k, v) = l.split_once(' ')?;
            match k {
                "keep" if put && check::is_name(v) => j.keep.push(v.into()),
                "want" if !put => j.want.push(Item::read(v)?),
                "plan" => j.plan.push(Item::read(v)?),
                "file" if put => {
                    let f: Vec<&str> = v.split(' ').collect();
                    let [size, sum, name, version] = f[..] else { return None };
                    let size = size.parse().ok().filter(|n| (1..=MOST).contains(n))?;
                    if !(check::is_sum(sum) && check::is_name(name) && check::is_version(version)) { return None; }
                    j.files.push(Sent { size, sum: sum.into(), name: name.into(), version: version.into() });
                }
                _ => return None,
            }
        }
        // Everything asked for has to be in the plan, by its own name.
        let known = j.want.iter().all(|w| j.plan.contains(w)) && j.files.iter().all(|f| j.plan.iter().any(|p| p.repo == "local" && p.name == f.name && p.version == f.version));
        let own = j.plan.iter().filter(|p| p.repo == "local").count() == j.files.len();
        (known && own && (put && (1..=16).contains(&j.files.len()) || !put && !j.want.is_empty())).then_some(j)
    }

    /// Puts into `brought` what's only there for others and wasn't before.
    fn run(self, input: &mut Input, brought: &mut Vec<String>) -> R<()> {
        let dir = if self.files.is_empty() { None } else { Some(Folder::new()?) };
        let mut paths = vec![];
        if let Some(d) = &dir { for (i, f) in self.files.iter().enumerate() { paths.push(take(input, &d.0.join(format!("{i}.pkg.tar")), f)?); } }
        let (op, what): (&str, Vec<String>) = if dir.is_some() { ("-U", paths) } else { ("-S", self.want.iter().map(|w| format!("{}/{}", w.repo, w.name)).collect()) };
        let what: Vec<&str> = what.iter().map(String::as_str).collect();
        for _ in 0..20 {
            free(input, self.left)?;
            match self.go(op, &what, input, brought) {
                // Somebody was quicker.
                Err(No(e)) if e == LOCKED.1 => { say("wait"); std::thread::sleep(Duration::from_millis(500)); }
                r => return r,
            }
        }
        Err(No(LOCKED.1.into()))
    }
    fn go(&self, op: &str, what: &[&str], input: &mut Input, brought: &mut Vec<String>) -> R<()> {
        let over = mend(&self.plan)?;
        // What it would do now, which may be something else than a minute ago.
        let o = command("/usr/bin/pacman").args([&format!("{op}p"), "--print-format", "%r %n %v %s %f", "--"]).args(what).output().map_err(|e| No(format!("fail pacman {e}")))?;
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        if !o.status.success() { for l in out.lines().chain(err.lines()) { say(&format!("say {l}")); } return no("pacman"); }
        let (now, loads) = planned(&out).ok_or(No("fail changed".into()))?;
        if !same(&now, &self.plan) { return no("changed"); }
        if loaded(&stores(), &loads) < loads.iter().map(|l| l.0).sum() { pacman(&[&format!("{op}w")], what, Some(input), &loads)?; }
        if input.wants_out() { return Err(No("stopped".into())); }
        let mut a = vec![op];
        if self.aside {
            a.push("--asdeps");
            let had = asked("-Qq");
            brought.extend(self.plan.iter().map(|i| &i.name).filter(|n| !had.contains(*n)).cloned());
        }
        for o in &over { a.extend(["--overwrite", o]); }
        say("write");
        pacman(&a, what, None, &[])?;
        for i in &self.plan { fs::remove_dir_all(Path::new(HOME).join("left").join(&i.name)).ok(); }
        fs::remove_dir(Path::new(HOME).join("left")).ok();
        fs::remove_dir(HOME).ok();
        brought.retain(|b| !self.keep.contains(b));
        Ok(())
    }
}

/// Waits while somebody else is installing something. pacman wouldn't.
fn free(input: &mut Input, left: bool) -> R<()> {
    let mut told = false;
    loop {
        if left && check::lock() == Lock::Left { unlock(); }
        match check::lock() { Lock::Free => return Ok(()), Lock::Left if !left => return no("left"), _ => {} }
        if input.wants_out() { return Err(No("stopped".into())); }
        if !told { say("wait"); told = true; }
        std::thread::sleep(Duration::from_millis(300));
    }
}
/// Removes the lock of one that was cut off. Nobody can put a new one in its place before that but another of us, and they wait here.
fn unlock() {
    let Ok(d) = File::open(Path::new(check::LOCK).parent().unwrap_or(Path::new("/"))) else { return };
    if d.lock().is_ok() && check::lock() == Lock::Left { fs::remove_file(check::LOCK).ok(); }
}
/// The names of what's installed, all of it or part.
fn asked(how: &str) -> HashSet<String> { command("/usr/bin/pacman").arg(how).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect()).unwrap_or_default() }
/// Removes what was only there for building. What something needs stays, and what the user has installed since then.
fn clear(brought: &[String]) {
    if brought.is_empty() { return; }
    let end = Instant::now() + Duration::from_secs(120);
    while check::lock() != Lock::Free { if Instant::now() > end { return; } std::thread::sleep(Duration::from_millis(300)); }
    let there = asked("-Qqd");
    let v: Vec<&str> = brought.iter().filter(|b| there.contains(*b)).map(String::as_str).collect();
    if !v.is_empty() { pacman(&["-Run"], &v, None, &[]).ok(); }
}

/// pacman's own lock, for as long as this is there.
struct Held;
impl Held {
    fn new() -> R<Self> {
        match fs::OpenOptions::new().write(true).create_new(true).mode(0).open(check::LOCK) { Ok(_) => Ok(Held), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(No(LOCKED.1.into())), Err(e) => Err(disk(&e)) }
    }
}
impl Drop for Held { fn drop(&mut self) { fs::remove_file(check::LOCK).ok(); } }

/// What was cut off leaves its files, and an entry that pacman can't do anything with. The entries of these packages go, and what they say was there may be written over. Its answer is for `--overwrite`.
fn mend(plan: &[Item]) -> R<Vec<String>> {
    let ours = |n: &str| plan.iter().any(|i| i.name == n);
    let entries = || fs::read_dir(LOCAL).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    // Name, version and release.
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()?.rsplitn(3, '-').nth(2).map(str::to_owned));
    let half: Vec<(String, PathBuf)> = entries().filter(|p| check::is_half(p)).filter_map(|p| Some((name(&p)?, p))).filter(|x| ours(&x.0)).collect();
    let kept = Path::new(HOME).join("left");
    if half.is_empty() && !plan.iter().any(|i| kept.join(&i.name).exists()) { return Ok(vec![]); }
    home()?;
    // One that's being installed right now looks the same.
    let _held = if half.is_empty() { None } else { Some(Held::new()?) };
    for (n, p) in half.into_iter().filter(|x| check::is_half(&x.1)) {
        // The list is kept until it's really installed, as it's needed for that.
        let d = kept.join(&n);
        fs::create_dir_all(&d).map_err(|e| disk(&e))?;
        if p.join("mtree").exists() { fs::copy(p.join("mtree"), d.join("mtree")).map_err(|e| disk(&e))?; }
        fs::remove_dir_all(&p).map_err(|e| disk(&e))?;
    }
    let mut owned = HashSet::new();
    for p in entries() { if let Ok(s) = fs::read_to_string(p.join("files")) { owned.extend(s.lines().filter(|l| l.starts_with(|c: char| c != '%')).map(str::to_owned)); } }
    let mut out = BTreeSet::new();
    for i in plan {
        let m = kept.join(&i.name).join("mtree");
        if !m.exists() { continue; }
        let o = command("/usr/bin/bsdcat").arg(&m).output().map_err(|e| No(format!("fail mtree {e}")))?;
        out.extend(String::from_utf8_lossy(&o.stdout).lines().filter_map(listed).filter_map(|(f, dir)| pattern(&f, dir, &owned)));
    }
    Ok(out.into_iter().collect())
}
/// A path of an mtree, and whether it's a folder: "./usr/share/a\040b time=1.0 type=dir".
fn listed(l: &str) -> Option<(String, bool)> {
    let (p, rest) = l.strip_prefix("./")?.split_once(' ').unwrap_or((l.strip_prefix("./")?, ""));
    let (mut out, mut b) = (vec![], p.bytes());
    while let Some(c) = b.next() { out.push(if c == b'\\' { (0..3).try_fold(0u32, |a, _| Some(a * 8 + (b.next()? as char).to_digit(8)?)).and_then(|n| u8::try_from(n).ok())? } else { c }); }
    let s = String::from_utf8(out).ok()?;
    let odd = s.is_empty() || s.starts_with(['.', '/']) || s.split('/').any(|p| p == ".." || p.is_empty()) || s.contains([',', '\n']);
    (!odd).then(|| (s, rest.split(' ').any(|w| w == "type=dir")))
}
/// All of the topmost folder nobody else has anything in, or else the file, unless it's somebody's.
fn pattern(f: &str, dir: bool, owned: &HashSet<String>) -> Option<String> {
    let plain = |s: &str| s.chars().flat_map(|c| ['\\'].into_iter().filter(move |_| "*?[]\\!".contains(c)).chain([c])).collect::<String>();
    let end = if dir { f.len() + 1 } else { 0 };
    for i in f.match_indices('/').map(|m| m.0 + 1).chain((end > 0).then_some(end)) {
        let d = format!("{}/", f[..i.min(f.len())].trim_end_matches('/'));
        if !owned.contains(&d) { return Some(format!("{}*", plain(&d))); }
    }
    (!dir && !owned.contains(f)).then(|| plain(f))
}
fn same(a: &[Item], b: &[Item]) -> bool { let sorted = |v: &[Item]| { let mut v = v.to_vec(); v.sort(); v }; sorted(a) == sorted(b) }
/// What pacman prints for "%r %n %v %s %f". The last two, size and file name, are for what has to be downloaded.
fn planned(out: &str) -> Option<(Vec<Item>, Vec<(u64, String)>)> {
    let (mut items, mut loads) = (vec![], vec![]);
    for l in out.lines() {
        let f: Vec<&str> = l.split(' ').collect();
        let [repo, name, version, size, file] = f[..] else { return None };
        items.push(Item::read(&format!("{repo} {name} {version}"))?);
        if repo != "local" { loads.push((size.parse().ok()?, file.to_owned())); }
    }
    (!items.is_empty() && loads.iter().all(|l| !l.1.contains('/'))).then_some((items, loads))
}

fn made(p: &Path) -> std::io::Result<()> { fs::DirBuilder::new().mode(0o700).create(p) }
fn home() -> R<()> {
    match made(Path::new(HOME)) { Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(disk(&e)), _ => {} }
    // Whoever made it: ours, or nothing.
    let m = fs::symlink_metadata(HOME).map_err(|e| disk(&e))?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o077 != 0 { return no("folder"); }
    Ok(())
}
/// A folder only root can look into. Goes away with what's in it.
struct Folder(PathBuf);
impl Folder {
    fn new() -> R<Self> {
        home()?;
        // Left behind when the power went.
        for e in fs::read_dir(HOME).into_iter().flatten().flatten() { if e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()) && !Path::new("/proc").join(n).exists()) { fs::remove_dir_all(e.path()).ok(); } }
        let p = Path::new(HOME).join(std::process::id().to_string());
        fs::remove_dir_all(&p).ok();
        made(&p).map_err(|e| disk(&e))?;
        Ok(Folder(p))
    }
}
impl Drop for Folder { fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); fs::remove_dir(HOME).ok(); } }
fn disk(e: &std::io::Error) -> No { No(if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { "fail space".into() } else { format!("fail disk {e}") }) }

/// Copies one file from the input and makes sure that it's the one the user was shown.
fn take(input: &mut Input, to: &Path, f: &Sent) -> R<String> {
    let mut o = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(to).map_err(|e| disk(&e))?;
    let (mut left, mut bad) = (f.size, None);
    while left > 0 {
        if input.bytes.is_empty() && !input.more() { return Err(No("stopped".into())); }
        let n = (input.bytes.len() as u64).min(left) as usize;
        // Even if there's no room, the rest is read, or the window would never get to hear of it.
        if bad.is_none() && let Err(e) = o.write_all(&input.bytes[..n]) { bad = Some(disk(&e)); }
        input.bytes.drain(..n);
        left -= n as u64;
    }
    if let Some(e) = bad { return Err(e); }
    o.flush().map_err(|e| disk(&e))?;
    let path = to.to_str().ok_or(No("fail folder".into()))?.to_owned();
    let r = command("/usr/bin/sha256sum").args(["-b", "--", &path]).output().map_err(|e| No(format!("fail sum {e}")))?;
    if !r.status.success() || r.stdout.get(..64) != Some(f.sum.as_bytes()) { return no("sum"); }
    Ok(path)
}

/// Where pacman keeps what it downloads.
fn stores() -> Vec<PathBuf> {
    let o = command("/usr/bin/pacman-conf").arg("CacheDir").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut v: Vec<PathBuf> = o.lines().filter(|l| l.starts_with('/')).map(PathBuf::from).collect();
    if v.is_empty() { v.push("/var/cache/pacman/pkg".into()); }
    v
}
/// How many bytes of these are there. Unfinished ones are in a folder of their own.
fn loaded(stores: &[PathBuf], loads: &[(u64, String)]) -> u64 {
    let mut dirs = stores.to_vec();
    dirs.extend(unfinished(stores));
    loads.iter().map(|(size, name)| dirs.iter().flat_map(|d| [d.join(name), d.join(format!("{name}.part"))]).filter_map(|p| fs::symlink_metadata(p).ok()).map(|m| m.len()).max().unwrap_or(0).min(*size)).sum()
}

/// pacman's folders for unfinished downloads.
fn unfinished(stores: &[PathBuf]) -> Vec<PathBuf> { stores.iter().flat_map(|s| fs::read_dir(s).into_iter().flatten().flatten()).filter(|e| e.file_name().to_string_lossy().starts_with("download-")).map(|e| e.path()).collect() }

/// Runs pacman and passes on what it says. With `input`, it can be stopped: pacman lets go of its lock then.
fn pacman(how: &[&str], what: &[&str], input: Option<&mut Input>, loads: &[(u64, String)]) -> R<()> {
    let stores = stores();
    let old = unfinished(&stores);
    let r = run(how, what, input, loads, &stores);
    // It forgets an empty one whenever nothing had to be loaded. As it had the lock until now, a new one that isn't brand new is its own.
    let own = |p: &PathBuf| !old.contains(p) && fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_millis(100)));
    for p in unfinished(&stores).iter().filter(|p| own(p)) { fs::remove_dir(p).ok(); }
    r
}
fn run(how: &[&str], what: &[&str], mut input: Option<&mut Input>, loads: &[(u64, String)], stores: &[PathBuf]) -> R<()> {
    let mut fds = [0; 2];
    // SAFETY: a new pipe, whose ends belong to nobody else.
    let (from, to) = unsafe { if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 { return no("pipe"); } (File::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let twin = to.try_clone().map_err(|e| No(format!("fail pipe {e}")))?;
    let mut child = command("/usr/bin/pacman").args(how).args(["--noconfirm", "--noprogressbar", "--color", "never", "--"]).args(what).stdout(to).stderr(twin).process_group(0).spawn().map_err(|e| No(format!("fail pacman {e}")))?;
    let all: u64 = loads.iter().map(|l| l.0).sum();
    let (mut from, mut line, mut stopped, mut locked) = (from, vec![], false, false);
    let mut told = Instant::now() - Duration::from_secs(1);
    loop {
        let on = input.as_ref().is_some_and(|i| !i.over) && !stopped;
        let mut f = [libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: if on { 0 } else { -1 }, events: libc::POLLIN, revents: 0 }];
        // SAFETY: two descriptors of ours. One below 0 is skipped.
        unsafe { libc::poll(f.as_mut_ptr(), 2, if loads.is_empty() { 1000 } else { 250 }); }
        if f[0].revents != 0 {
            let mut b = [0u8; 4096];
            let n = from.read(&mut b).unwrap_or(0);
            if n == 0 { break; }
            for c in &b[..n] { if *c == b'\n' { let l = String::from_utf8_lossy(&line); locked |= l.contains(LOCKED.0); say(&format!("say {l}")); line.clear(); } else if line.len() < 4096 { line.push(*c); } }
        }
        // All of them, as a key in a terminal would: another process does the downloading.
        if let Some(i) = &mut input && !stopped && i.wants_out() { stopped = true; unsafe { libc::kill(-(child.id() as i32), libc::SIGINT); } }
        if !loads.is_empty() && told.elapsed() >= Duration::from_millis(250) { told = Instant::now(); say(&format!("load {} {all}", loaded(stores, loads))); }
    }
    if !line.is_empty() { say(&format!("say {}", String::from_utf8_lossy(&line))); }
    let ok = child.wait().is_ok_and(|s| s.success());
    if stopped { return Err(No("stopped".into())); }
    if ok { Ok(()) } else if locked { Err(No(LOCKED.1.into())) } else { no("pacman") }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn job(s: &str) -> Option<Job> { Job::read(&s.lines().map(str::to_owned).collect::<Vec<_>>()) }

    #[test]
    fn takes_only_what_is_whole() {
        let sum = "0f".repeat(32);
        let j = job("get\nwant extra gtk3 1:3-1\nplan extra gtk3 1:3-1\nplan core glib 2-1").unwrap();
        assert_eq!((j.want.len(), j.plan.len(), j.aside), (1, 2, false));
        assert!(job("get aside\nwant extra a 1\nplan extra a 1").unwrap().aside && !j.left);
        assert!(job("get\nleft\nwant extra a 1\nplan extra a 1").unwrap().left);
        assert_eq!(job(&format!("put\nleft\nkeep mui\nfile 5 {sum} simv 1-1\nplan local simv 1-1")).unwrap().keep, ["mui"]);
        assert!(job(&format!("put\nkeep -a\nfile 5 {sum} simv 1-1\nplan local simv 1-1")).is_none() && job("get\nkeep a\nwant extra a 1\nplan extra a 1").is_none());
        assert!(job(&format!("put\nfile 5 {sum} simv 1-1\nplan local simv 1-1\nplan extra gtk3 3-1")).is_some());
        let bad = [
            "", "get", "run\nwant extra a 1", "get\nwant extra a 1", "get\nwant extra a 1\nplan extra a 2", "get\nplan extra a 1", "get --root=/x\nwant extra a 1\nplan extra a 1",
            "get\nwant extra --root=/tmp 1\nplan extra --root=/tmp 1", "get\nwant ../x a 1\nplan ../x a 1", "get\nwant extra a/b 1\nplan extra a/b 1", "get\nwant extra a 1 --dbonly\nplan extra a 1 --dbonly", "get\nwant extra a 1\nplan extra a 1\nplan local b 1",
            "get\nfile 1 x a 1", "get\nwant extra a 1\nplan extra a 1\nwhatever", "put\nplan local a 1", "put\nwant extra a 1\nplan extra a 1",
        ];
        for b in bad { assert_eq!(job(b), None, "{b}"); }
        for f in [format!("0 {sum} a 1"), format!("-1 {sum} a 1"), format!("99999999999999999999 {sum} a 1"), format!("99999999999999 {sum} a 1"), "5 abc a 1".into(), format!("5 {sum} -a 1"), format!("5 {sum} a /1"), format!("5 {sum} a 1 x"), format!("5 {sum} b 1")] { assert_eq!(job(&format!("put\nfile {f}\nplan local a 1")), None, "{f}"); }
    }
    #[test]
    fn plans_have_to_agree() {
        let (items, loads) = planned("extra gd 2-1 100 gd-2-1-x86_64.pkg.tar.zst\nlocal simv 1-1 5 0.pkg.tar").unwrap();
        assert_eq!(loads, [(100, "gd-2-1-x86_64.pkg.tar.zst".to_string())]);
        let mut other: Vec<Item> = items.iter().rev().cloned().collect();
        assert!(same(&items, &other));
        other[0].version = "3-1".into();
        assert!(!same(&items, &other));
        other.truncate(1);
        assert!(!same(&items, &other));
        for bad in ["", "extra gd 2-1", "extra gd 2-1 x f", "extra gd 2-1 5 ../f", "warning: something is wrong here"] { assert!(planned(bad).is_none(), "{bad}"); }
    }
    #[test]
    fn what_was_cut_off() {
        assert_eq!(listed(r"./usr/share/a\040b/c time=1.0 size=5 type=file"), Some(("usr/share/a b/c".into(), false)));
        assert_eq!(listed("./usr/share/a time=1.0 mode=755 type=dir"), Some(("usr/share/a".into(), true)));
        assert_eq!(listed(r"./opt/\345\276\256 type=dir"), Some(("opt/微".into(), true)));
        for no in ["#mtree", "/set type=file uid=0", "./.PKGINFO time=1", "./../etc/passwd type=file", "./usr/../etc type=dir", "./a//b", r"./a\4", r"./a\777", "./a,b type=file", "./", "usr/bin/x"] { assert_eq!(listed(no), None, "{no}"); }
        let owned: HashSet<String> = ["usr/", "usr/bin/", "usr/bin/other", "usr/share/", "opt/"].iter().map(|s| s.to_string()).collect();
        let p = |f, dir| pattern(f, dir, &owned);
        assert_eq!((p("usr/bin/x", false), p("usr/share/x/a/b", false), p("usr/share/x", true)), (Some("usr/bin/x".into()), Some("usr/share/x/*".into()), Some("usr/share/x/*".into())));
        assert_eq!((p("usr/bin/other", false), p("usr/share", true), p("usr/bin/a[*", false)), (None, None, Some(r"usr/bin/a\[\*".into())));
    }
    #[test]
    fn counts_what_has_come() {
        let d = std::env::temp_dir().join(format!("simi-root-{}", std::process::id()));
        fs::create_dir_all(d.join("download-ab")).unwrap();
        fs::write(d.join("a"), [0; 10]).unwrap();
        fs::write(d.join("download-ab/b.part"), [0; 7]).unwrap();
        assert_eq!(loaded(&[d.clone()], &[(10, "a".into()), (20, "b".into()), (5, "c".into())]), 17);
        fs::remove_dir_all(d).unwrap();
    }
}
