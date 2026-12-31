//! The part of simi that runs as root, started by pkexec after the password.
//!
//! It believes nothing it's told. Its only argument says what it was allowed to do: `install`, for the window about one file, or `manage`, for the one about all software. A job comes in as lines on stdin, an answer goes out as lines on stdout. Two jobs there always are: `get`, packages from pacman's own repositories, and `put`, package files whose bytes follow the job. Whoever may manage can also `drop` packages, `renew` everything the repositories have in a newer version, and see installed ones go that a new one can't be together with. No path ever comes in, so there's none to swap. The files are copied to where only root gets, and their sums compared with those of what the user was shown. Before pacman changes anything, what it's about to do is compared with what the user has agreed to, and it's never asked to do more. That goes for what would be removed as well.
//!
//! Updates are all or nothing: what's in pacman's own lists of the repositories always fits what's installed. The new lists are fetched into a copy, which is also what everything is downloaded by. They only take the place of pacman's when it's about to write, all of them or none, and the old ones come back if it doesn't. If it was cut off in between, they come back with the next job.
//!
//! Two things it does on its own. What it installed only for building goes again at the end, however that came. As long as another one of these runs, whose window may be building with it, it's only remembered, and the last of them removes it. And what an installation left behind that was cut off is put in order, if it's about the same package.

#[path = "../check.rs"]
mod check;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use check::{Item, Lock};

const HOME: &str = "/var/cache/simi";
const LOCAL: &str = "/var/lib/pacman/local";
/// What was only installed for building and is still there, in `HOME`.
const TOOLS: &str = "tools";
/// Every one of these has a share in this as long as it runs, so that the last one knows that it is.
const RUNS: &str = "/run/simi.lock";
const SYNC: &str = "/var/lib/pacman/sync";
/// Beside pacman's lists while ours are in their place: ours again in `new`, in `old` what was there before, and in `at` when anything was last installed then. On the same disk, so that it takes no room to put one in the other's place.
const SWAP: &str = "/var/lib/pacman/sync/.simi";
/// Where the packages that say whose signatures are good have those.
const KEYS: &str = "usr/share/pacman/keyrings/";
/// What pacman says, and what's said then.
const LOCKED: (&str, &str) = ("unable to lock database", "fail locked");
/// More than any job is.
const LONG: usize = 1 << 20;
const MOST: u64 = 64 << 30;

fn main() {
    // SAFETY: only system calls, before there's anything else.
    unsafe {
        alone();
        if libc::geteuid() != 0 { eprintln!("simi-root: pkexec"); std::process::exit(1); }
        libc::umask(0o022);
        // Closing the window or the terminal is no reason to stop half way.
        libc::setsid();
    }
    let manages = match std::env::args_os().skip(1).collect::<Vec<_>>().as_slice() { [a] if a == "install" => false, [a] if a == "manage" => true, _ => std::process::exit(1) };
    if std::env::set_current_dir("/").is_err() { std::process::exit(1); }
    apart();
    let (mut input, mut aside): (_, Vec<Brought>) = (Input { bytes: vec![], over: false }, vec![]);
    // Before anybody makes a plan: from now on nothing goes that was only there for building.
    let Some(runs) = Runs::new(&mut input) else { return };
    say("ready");
    while let Some(j) = input.job(manages) {
        let read = j.is_ok();
        let r = j.and_then(|j| j.run(&mut input, &mut aside));
        let fine = r.is_ok();
        match r { Ok(()) => say("done"), Err(No(e)) => say(&e) }
        // About one file it's over after one that failed: the window asks for the password again before it tries anew. With many, the others were agreed to all the same. But what can't be understood is nobody's.
        if !fine && !(manages && read) { break; }
    }
    // Written down first: whoever turns out to be the last one finds it there.
    note(&aside);
    if let Some(_last) = runs.last() { clear(&noted()); }
}

/// Its share in `RUNS`.
struct Runs(Option<File>);
impl Runs {
    /// Waits while the last one before it removes what was only there for building. None if the window doesn't want to any more.
    fn new(input: &mut Input) -> Option<Self> {
        let Ok(f) = File::options().write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(RUNS) else { return Some(Runs(None)) };
        let mut told = false;
        while matches!(f.try_lock_shared(), Err(fs::TryLockError::WouldBlock)) {
            if input.wants_out() { return None; }
            if !told { say("wait"); told = true; }
            std::thread::sleep(SOON);
        }
        Some(Runs(Some(f)))
    }
    /// If nobody else has one it's the last, and nobody new begins as long as it has this. If two of them end at once, the one that asks later is the last, as the other has given up its share by then.
    fn last(self) -> Option<Self> { if let Some(f) = &self.0 { f.unlock().ok()?; f.try_lock().ok()?; } Some(self) }
}
/// How often it looks whether somebody else is done.
const SOON: Duration = Duration::from_millis(300);

/// Whatever else we were given isn't ours, and pacman and what it runs would get it too.
fn alone() { /* SAFETY: only a system call, on nothing that's in use yet. */ unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32); } }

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
    fn job(&mut self, manages: bool) -> Option<R<Job>> {
        let mut lines = vec![];
        loop {
            let l = self.line()?;
            // One for the job before, which was over by then.
            if lines.is_empty() && l == "cancel" { continue; }
            if l == "go" { break; }
            lines.push(l);
            if lines.len() > 20_000 { return None; }
        }
        Some(Job::read(&lines, manages).ok_or(No("fail job".into())))
    }
    /// Leaves out so many bytes, so that what comes next is what it's taken for.
    fn skip(&mut self, mut n: u64) {
        while n > 0 {
            if self.bytes.is_empty() && !self.more() { return; }
            let k = (self.bytes.len() as u64).min(n);
            self.bytes.drain(..k as usize);
            n -= k;
        }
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
#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Kind { #[default] Get, Put, Drop, /** All of the system's packages. */ Renew }
#[derive(Debug, PartialEq, Default)]
struct Job { kind: Kind, /** Packages asked for: of a repository, or to be removed. */ want: Vec<Item>, /** Installed ones that go, as they can't be together with a new one. */ gone: Vec<Item>, /** Of the files, those that are only there for others. */ deps: Vec<String>, /** Only there for others. */ aside: bool, /** One that was cut off left its lock, and the user wants to go on. */ left: bool, /** To stay, although they were only there for others. */ keep: Vec<String>, files: Vec<Sent>, /** All that may be installed, or removed. */ plan: Vec<Item> }
impl Job {
    fn read(lines: &[String], manages: bool) -> Option<Self> {
        let (kind, rest) = lines.split_first()?;
        let own = match kind.as_str() { "get" | "get aside" => Kind::Get, "put" => Kind::Put, "drop" if manages => Kind::Drop, "renew" if manages => Kind::Renew, _ => return None };
        let mut j = Job { kind: own, aside: kind == "get aside", ..Default::default() };
        let (put, drop, renew) = (own == Kind::Put, own == Kind::Drop, own == Kind::Renew);
        for l in rest {
            if l == "left" { j.left = true; continue; }
            let (k, v) = l.split_once(' ')?;
            match k {
                "keep" if put && check::is_name(v) => j.keep.push(v.into()),
                "want" if !put && !renew => j.want.push(Item::read(v)?),
                "gone" if manages && !drop && !j.aside => j.gone.push(Item::read(v).filter(|i| i.repo == "local")?),
                "dep" if manages && put && check::is_name(v) => j.deps.push(v.into()),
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
        let own = j.plan.iter().filter(|p| p.repo == "local").count() == if drop { j.plan.len() } else { j.files.len() };
        // What's to be there afterwards doesn't go, and only what's installed by this is there for others.
        let clear = j.gone.iter().all(|g| !j.plan.iter().any(|p| p.name == g.name)) && j.deps.iter().all(|d| j.files.iter().any(|f| f.name == *d));
        let some = match j.kind { Kind::Put => (1..=16).contains(&j.files.len()), Kind::Renew => !j.plan.is_empty(), _ => !j.want.is_empty() };
        (known && own && clear && some).then_some(j)
    }

    /// Puts into `brought` what's only there for others and wasn't before.
    fn run(self, input: &mut Input, brought: &mut Vec<Brought>) -> R<()> {
        if self.kind == Kind::Renew { return self.renew(input); }
        let (dir, mut paths) = (if self.files.is_empty() { None } else { Some(Folder::new()) }, vec![]);
        // All that was sent is read, whatever becomes of it, or it would be taken for the next job.
        let mut bad = None;
        for (i, f) in self.files.iter().enumerate() {
            if bad.is_some() { input.skip(f.size); continue; }
            match &dir { Some(Ok(d)) => match take(input, &d.0.join(format!("{i}.pkg.tar")), f) { Ok(p) => paths.push(p), Err(e) => bad = Some(e) }, _ => { input.skip(f.size); bad = Some(No(String::new())); } }
        }
        let _dir = dir.transpose()?;
        if let Some(e) = bad { return Err(e); }
        let names = || self.want.iter().map(|w| w.name.clone()).collect();
        let (op, what): (&str, Vec<String>) = match self.kind { Kind::Put => ("-U", paths), Kind::Get => ("-S", self.want.iter().map(|w| format!("{}/{}", w.repo, w.name)).collect()), Kind::Drop | Kind::Renew => ("-Rs", names()) };
        let what: Vec<&str> = what.iter().map(String::as_str).collect();
        self.again(input, |input| if self.kind == Kind::Drop { self.remove(&what, input) } else { self.go(op, &what, input, brought) })
    }
    /// Once nobody else is at it, and once more if somebody was quicker.
    fn again<T>(&self, input: &mut Input, mut how: impl FnMut(&mut Input) -> R<T>) -> R<T> {
        for _ in 0..20 {
            free(input, self.left)?;
            match settle().and_then(|()| how(input)) {
                Err(No(e)) if e == LOCKED.1 => { say("wait"); std::thread::sleep(Duration::from_millis(500)); }
                r => return r,
            }
        }
        Err(No(LOCKED.1.into()))
    }
    /// With what was only there for them, as the user has seen it.
    fn remove(&self, what: &[&str], input: &mut Input) -> R<()> {
        let now = removed(what)?;
        if !same(&now, &self.plan) { return no("changed"); }
        if input.wants_out() { return Err(No("stopped".into())); }
        say("write");
        pacman(&["-Rs"], what, None, &[])
    }
    /// What pacman would do now, which may be something else than a minute ago. Only if it's this, and with the packages that go as they were shown: what's to be downloaded for it, in the same order as `now`.
    fn now(&self, how: &[&str], what: &[&str], plan: &[Item]) -> R<(Vec<Item>, Vec<(u64, String)>)> {
        let o = command("/usr/bin/pacman").args(how).args(["-p", "--print-format", "%r %n %v %s %f", "--"]).args(what).output().map_err(|e| No(format!("fail pacman {e}")))?;
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        if !o.status.success() { for l in out.lines().chain(err.lines()) { say(&format!("say {l}")); } return no("pacman"); }
        let (now, loads) = planned(&out).ok_or(No("fail changed".into()))?;
        if !same(&now, plan) { return no("changed"); }
        if !self.gone.is_empty() { let there = entries().filter_map(|p| Some(p.file_name()?.to_str()?.to_owned())).collect::<HashSet<_>>(); if !self.gone.iter().all(|g| there.contains(&format!("{}-{}", g.name, g.version))) { return no("changed"); } }
        Ok((now, loads))
    }
    /// Updates everything the repositories have in a newer version, and never less than that.
    fn renew(&self, input: &mut Input) -> R<()> {
        let lists = Lists::new()?;
        let db = lists.arg();
        let how = |op| [op, &*db];
        pacman(&[&how("-Sy")[..], &["--logfile", "/dev/null"]].concat(), &[], Some(input), &[])?;
        // What was cut off the last time is no longer installed as far as pacman knows, so it's asked for by its name.
        let cut = self.again(input, |_| mend(&self.plan))?;
        let mut rest = self.plan.clone();
        let of = |v: &[Item]| v.iter().map(|i| format!("{}/{}", i.repo, i.name)).collect::<Vec<_>>();
        let torn = of(&rest.iter().filter(|i| cut.contains(&i.name)).cloned().collect::<Vec<_>>());
        let torn: Vec<&str> = torn.iter().map(String::as_str).collect();
        let mut loads = self.now(&how("-Su"), &torn, &rest)?.1;
        // Whose signatures are good has to be known before the others can be looked at. Nothing depends on these, and they on nothing, or they wait like all others.
        let keys: Vec<Item> = rest.iter().filter(|i| has_keys(&i.name)).cloned().collect();
        let names = of(&keys);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        if !keys.is_empty() && let Ok((_, l)) = self.now(&how("-S"), &names, &keys) {
            pacman(&how("-Sw"), &names, Some(input), &l)?;
            rest.retain(|i| !keys.contains(i));
            self.again(input, |_| lists.with(|| {
                self.now(&["-S"], &names, &keys)?;
                let r = pacman(&["-S"], &names, None, &[]);
                if rest.is_empty() && (r.is_ok() || are_any(&keys)) { lists.stay(); }
                r
            }))?;
            if rest.is_empty() { return Ok(()); }
            loads = self.now(&how("-Su"), &torn, &rest)?.1;
        }
        if loads.iter().any(|l| l.0 > 0) { pacman(&how("-Suw"), &torn, Some(input), &loads)?; }
        self.again(input, |input| lists.with(|| {
            // Still what it was before all that was downloaded, and by the lists pacman is going to write by.
            let (now, loads) = self.now(&["-Su"], &torn, &rest)?;
            if input.wants_out() { return Err(No("stopped".into())); }
            let stores = stores();
            let files: Vec<PathBuf> = now.iter().zip(&loads).filter(|(i, _)| cut.contains(&i.name)).filter_map(|(_, l)| stores.iter().map(|s| s.join(&l.1)).find(|p| p.exists())).collect();
            let over = overs(&files);
            let mut a = vec!["-Su"];
            for o in &over { a.extend(["--overwrite", o]); }
            say("write");
            let r = pacman_told(&a, &torn, None, &[], Some(&self.gone));
            // Even if it failed half way, what's there now is from the new lists.
            if r.is_ok() || are_any(&rest) { lists.stay(); }
            r
        }))?;
        for i in &self.plan { fs::remove_dir_all(Path::new(HOME).join("left").join(&i.name)).ok(); }
        fs::remove_dir(Path::new(HOME).join("left")).ok();
        Ok(())
    }
    fn go(&self, op: &str, what: &[&str], input: &mut Input, brought: &mut Vec<Brought>) -> R<()> {
        let cut = mend(&self.plan)?;
        let (now, loads) = self.now(&[op], what, &self.plan)?;
        if loads.iter().any(|l| l.0 > 0) { pacman(&[&format!("{op}w")], what, Some(input), &loads)?; }
        if input.wants_out() { return Err(No("stopped".into())); }
        // The packages' files are all here by now, to see what's in them.
        let stores = stores();
        let mut far = loads.iter().map(|l| stores.iter().map(|s| s.join(&l.1)).find(|p| p.exists()));
        let mut files = vec![];
        for i in &now { let f = if i.repo == "local" { self.files.iter().position(|f| f.name == i.name).map(|n| PathBuf::from(what[n])) } else { far.next().flatten() }; if cut.contains(&i.name) { files.extend(f); } }
        let over = overs(&files);
        let mut a = vec![op];
        let had = if self.aside || !self.deps.is_empty() { asked("-Qq") } else { HashSet::new() };
        // Another window may have installed the same meanwhile. That one's stays as it is, or nobody would know that it was only for building. But what was cut off is only installed as far as pacman knows.
        if self.aside { a.push("--asdeps"); if cut.is_empty() { a.push("--needed"); } }
        for o in &over { a.extend(["--overwrite", o]); }
        say("write");
        let r = pacman_told(&a, what, None, &[], Some(&self.gone[..]).filter(|g| !g.is_empty()));
        // Even if it failed half way. Unless it never began, as somebody else is at it then.
        if self.aside && !matches!(&r, Err(No(e)) if e == LOCKED.1) {
            let at = dates();
            brought.extend(self.plan.iter().filter(|i| !had.contains(&i.name)).filter_map(|i| Some(Brought { name: i.name.clone(), at: at.get(&i.name)?.clone() })));
        }
        r?;
        let deps: Vec<&str> = self.deps.iter().filter(|d| !had.contains(*d)).map(String::as_str).collect();
        // They're there and work, so it's no failure if that couldn't be noted.
        if !deps.is_empty() { command("/usr/bin/pacman").args(["-Dq", "--asdeps", "--"]).args(&deps).output().ok(); }
        for i in &self.plan { fs::remove_dir_all(Path::new(HOME).join("left").join(&i.name)).ok(); }
        fs::remove_dir(Path::new(HOME).join("left")).ok();
        fs::remove_dir(HOME).ok();
        brought.retain(|b| !self.keep.contains(&b.name));
        Ok(())
    }
}

/// pacman's lists of what the repositories have, in a folder of our own, beside what's installed as it is. Only for asking and downloading: pacman doesn't write to what's installed by a link, but puts an empty folder in its place.
struct Lists { own: Folder, /** The new ones are to stay where they are. */ stays: Cell<bool> }
impl Lists {
    fn new() -> R<Self> {
        let l = Lists { own: Folder::new()?, stays: Cell::new(false) };
        let to = l.dir();
        // Whom pacman has download them has to get there. There's nothing to see on the way.
        fs::create_dir_all(to.join("sync")).and_then(|()| std::os::unix::fs::symlink(LOCAL, to.join("local"))).map_err(|e| disk(&e))?;
        // Those that are still the same aren't sent again.
        for f in lists(Path::new(SYNC)) { copy(&f, &to.join("sync")).map_err(|e| disk(&e))?; }
        Ok(l)
    }
    fn dir(&self) -> PathBuf { self.own.0.join("db") }
    fn arg(&self) -> String { format!("--dbpath={}", self.dir().display()) }
    /// Does something with the new ones in pacman's place, if all of them could be put there. If they don't stay the old ones come back, so that nobody installs anything by lists that don't fit the system.
    fn with<T>(&self, how: impl FnOnce() -> R<T>) -> R<T> {
        self.stays.set(false);
        let _swap = swap(&self.dir().join("sync"))?;
        let r = how();
        if self.stays.get() { fs::remove_dir_all(SWAP).ok(); return r; }
        match (swap_back(), r) { (Err(No(e)), Err(r)) => { say(&format!("say error: {SYNC}: {e}")); Err(r) } (b, r) => b.and(r) }
    }
    fn stay(&self) { self.stays.set(true); }
}
/// Puts these lists in the place of pacman's, all or none. It's ours for as long as what comes back is there.
fn swap(from: &Path) -> R<File> {
    let _held = Held::new()?;
    if Path::new(SWAP).exists() { return Err(No(LOCKED.1.into())); }
    let (to, part) = (Path::new(SYNC), Path::new(SYNC).join(".simi-part"));
    let (new, old) = (part.join("new"), part.join("old"));
    // Everything that needs room comes before anything is changed. The old ones get a second name.
    let ready = || {
        if part.exists() { fs::remove_dir_all(&part)?; }
        fs::create_dir_all(&new).and_then(|()| fs::create_dir(&old))?;
        for f in lists(from) {
            let Some(n) = f.file_name() else { continue };
            if is_same(&to.join(n), &f) { continue; }
            copy(&f, &new)?;
            File::open(new.join(n))?.sync_all()?;
            if to.join(n).exists() { fs::hard_link(to.join(n), old.join(n))?; }
        }
        // A list that isn't signed any more.
        for f in lists(to) { if let (Some(n), Some(l)) = (f.file_name(), f.file_stem()) && f.extension().is_some_and(|x| x == "sig") && new.join(l).exists() && !from.join(n).exists() { fs::hard_link(&f, old.join(n))?; } }
        fs::write(part.join("at"), changed()?)?;
        let d = File::open(&part)?;
        d.try_lock()?;
        for d in [&part.join("at"), &new, &old, &part] { File::open(d)?.sync_all()?; }
        fs::rename(&part, SWAP)?;
        File::open(to)?.sync_all()?;
        Ok(d)
    };
    let d = ready().map_err(|e: std::io::Error| { fs::remove_dir_all(&part).ok(); disk(&e) })?;
    let (new, old, by) = (Path::new(SWAP).join("new"), Path::new(SWAP).join("old"), to.join(".simi-list"));
    let lay = || {
        for f in lists(&new) { let Some(n) = f.file_name() else { continue }; fs::remove_file(&by).ok(); fs::hard_link(&f, &by).and_then(|()| fs::rename(&by, to.join(n)))?; }
        for f in lists(&old) { if let Some(n) = f.file_name() && !new.join(n).exists() { fs::remove_file(to.join(n))?; } }
        File::open(to)?.sync_all()
    };
    if let Err(e) = lay() { fs::remove_file(&by).ok(); swap_back()?; return Err(disk(&e)); }
    Ok(d)
}
/// When an entry of what's installed last came or went. Every package that pacman installs, updates or removes changes that, and nobody can do so while we have its lock.
fn changed() -> std::io::Result<String> { fs::metadata(LOCAL).map(|m| format!("{}.{:09}", m.mtime(), m.mtime_nsec())) }
/// One that was cut off may have left its lists in the place of pacman's. The old ones come back if nothing was installed since then. If something was, by it or by anybody else, only the new ones fit.
fn settle() -> R<()> {
    if !Path::new(SWAP).exists() { return Ok(()); }
    // pacman may still be at it, all by itself.
    let _held = Held::new()?;
    let Ok(d) = File::open(SWAP) else { return Ok(()) };
    if d.try_lock().is_err() { return Err(No(LOCKED.1.into())); }
    if fs::read_to_string(Path::new(SWAP).join("at")).is_ok_and(|a| changed().is_ok_and(|c| a == c)) { swap_back() } else { fs::remove_dir_all(SWAP).map_err(|e| disk(&e)) }
}
/// What was there before comes back.
fn swap_back() -> R<()> {
    let (new, old) = (Path::new(SWAP).join("new"), Path::new(SWAP).join("old"));
    let which = |p: &Path| fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino()));
    let mut r = Ok(());
    for n in lists(&new).iter().chain(&lists(&old)).filter_map(|f| f.file_name()).collect::<BTreeSet<_>>() {
        let (there, old) = (Path::new(SYNC).join(n), old.join(n));
        // It never got there, or somebody else has fetched a newer one meanwhile.
        if which(&there) != which(&new.join(n)) { continue; }
        if let Err(e) = if old.exists() { fs::rename(&old, &there) } else { fs::remove_file(&there) } { r = Err(disk(&e)); }
    }
    r.and_then(|()| fs::remove_dir_all(SWAP).map_err(|e| disk(&e)))
}
/// By how long they are and when they're from.
fn is_same(a: &Path, b: &Path) -> bool { let of = |p: &Path| fs::metadata(p).ok().map(|m| (m.len(), m.mtime(), m.mtime_nsec())); of(a).is_some_and(|m| of(b) == Some(m)) }
fn lists(d: &Path) -> Vec<PathBuf> { fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && e.file_name().to_str().is_some_and(|n| n.ends_with(".db") || n.ends_with(".db.sig"))).map(|e| e.path()).collect() }
/// Into that folder, whole or not at all, with the time it has.
fn copy(f: &Path, to: &Path) -> std::io::Result<()> {
    let (Some(n), at) = (f.file_name(), fs::metadata(f)?.modified()?) else { return Ok(()) };
    let part = to.join(format!(".simi-{}", n.display()));
    let r = fs::copy(f, &part).and_then(|_| File::options().write(true).open(&part)?.set_modified(at)).and_then(|()| fs::rename(&part, to.join(n)));
    if r.is_err() { fs::remove_file(&part).ok(); }
    r
}
/// Whether some of these are installed, in just that version.
fn are_any(v: &[Item]) -> bool { let there = entries().filter_map(|p| Some(p.file_name()?.to_str()?.to_owned())).collect::<HashSet<_>>(); v.iter().any(|i| there.contains(&format!("{}-{}", i.name, i.version))) }
/// Whether what's installed under this name says whose signatures are good.
fn has_keys(name: &str) -> bool { entries().filter(|p| check::name_of(p) == Some(name)).any(|p| fs::read_to_string(p.join("files")).is_ok_and(|s| s.lines().any(|l| l.starts_with(KEYS) && l.ends_with(".gpg")))) }

/// What would go with these, or an error if something else needs one of them.
fn removed(what: &[&str]) -> R<Vec<Item>> {
    let o = command("/usr/bin/pacman").args(["-Rsp", "--print-format", "%r %n %v", "--"]).args(what).output().map_err(|e| No(format!("fail pacman {e}")))?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    if !o.status.success() { for l in out.lines().chain(err.lines()) { say(&format!("say {l}")); } return no("pacman"); }
    out.lines().map(Item::read).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty()).ok_or(No("fail changed".into()))
}

/// Waits while somebody else is installing something. pacman wouldn't.
fn free(input: &mut Input, left: bool) -> R<()> {
    let mut told = false;
    loop {
        if left && check::lock() == Lock::Left { unlock(); }
        match check::lock() { Lock::Free => return Ok(()), Lock::Left if !left => return no("left"), _ => {} }
        if input.wants_out() { return Err(No("stopped".into())); }
        if !told { say("wait"); told = true; }
        std::thread::sleep(SOON);
    }
}
/// Removes the lock of one that was cut off. Nobody can put a new one in its place before that but another of us, and they wait here.
fn unlock() {
    let Ok(d) = File::open(Path::new(check::LOCK).parent().unwrap_or(Path::new("/"))) else { return };
    if d.lock().is_ok() && check::lock() == Lock::Left { fs::remove_file(check::LOCK).ok(); }
}
/// The names of what's installed, all of it or part.
fn asked(how: &str) -> HashSet<String> { command("/usr/bin/pacman").arg(how).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect()).unwrap_or_default() }
/// What's only there for building, and when it was installed.
#[derive(Debug, PartialEq)]
struct Brought { name: String, at: String }
impl Brought { fn read(l: &str) -> Option<Self> { let (n, at) = l.split_once(' ')?; (check::is_name(n) && !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit())).then(|| Brought { name: n.into(), at: at.into() }) } }
/// Remembers what's to go once nobody builds anything any more. Only for whoever has a share in `RUNS`.
fn note(brought: &[Brought]) {
    if brought.is_empty() { return; }
    let all: String = brought.iter().map(|b| format!("{} {}\n", b.name, b.at)).collect();
    // The folder may go just then, as it was empty.
    for _ in 0..10 { if home().is_ok() && let Ok(mut f) = File::options().append(true).create(true).mode(0o600).open(Path::new(HOME).join(TOOLS)) { f.write_all(all.as_bytes()).ok(); return; } }
}
/// What was remembered. From now on it's for whoever asked to see to it, which only the last one does.
fn noted() -> Vec<Brought> {
    let f = Path::new(HOME).join(TOOLS);
    if !f.exists() || home().is_err() { return vec![]; }
    let s = fs::read_to_string(&f).unwrap_or_default();
    fs::remove_file(&f).ok();
    fs::remove_dir(HOME).ok();
    s.lines().filter_map(Brought::read).collect()
}
/// When everything was installed that is, to the second.
fn dates() -> HashMap<String, String> {
    let date = |p: &Path| { let s = fs::read_to_string(p.join("desc")).ok()?; let mut l = s.lines().skip_while(|l| *l != "%INSTALLDATE%"); l.nth(1).map(str::to_owned) };
    entries().filter_map(|p| Some((check::name_of(&p)?.to_owned(), date(&p)?))).collect()
}
fn entries() -> impl Iterator<Item = PathBuf> { fs::read_dir(LOCAL).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) }
/// Removes what was only there for building. What something needs stays, and what the user has installed since then, also if it's the same again.
fn clear(brought: &[Brought]) {
    if brought.is_empty() { return; }
    let end = Instant::now() + Duration::from_secs(120);
    while check::lock() != Lock::Free { if Instant::now() > end { return note(brought); } std::thread::sleep(SOON); }
    let (there, at) = (asked("-Qqd"), dates());
    let v: Vec<&str> = brought.iter().filter(|b| there.contains(&b.name) && at.get(&b.name) == Some(&b.at)).map(|b| b.name.as_str()).collect();
    if !v.is_empty() { say("clean"); pacman(&["-Run"], &v, None, &[]).ok(); }
}

/// pacman's own lock, for as long as this is there. Open like pacman's, so that nobody takes it for an old one.
struct Held(#[allow(dead_code)] File);
impl Held {
    fn new() -> R<Self> {
        match fs::OpenOptions::new().write(true).create_new(true).mode(0o0).open(check::LOCK) { Ok(f) => Ok(Held(f)), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(No(LOCKED.1.into())), Err(e) => Err(disk(&e)) }
    }
}
impl Drop for Held { fn drop(&mut self) { fs::remove_file(check::LOCK).ok(); } }

/// What was cut off leaves its files, and an entry that pacman can't do anything with, or one that knows nothing of the files. Which of these packages that's so for. The broken entries go, but it's remembered until the packages are really installed.
fn mend(plan: &[Item]) -> R<HashSet<String>> {
    let ours = |p: &Path| check::name_of(p).filter(|n| plan.iter().any(|i| i.name == *n)).map(str::to_owned);
    let bad = |p: &Path| check::is_half(p) || check::is_empty(p, "files") && check::is_torn(p);
    let kept = Path::new(HOME).join("left");
    let found: Vec<(String, PathBuf)> = entries().filter_map(|p| Some((ours(&p)?, p))).filter(|x| bad(&x.1)).collect();
    if !found.is_empty() {
        home()?;
        // One that's being installed right now looks the same.
        let _held = Held::new()?;
        for (n, p) in found.into_iter().filter(|x| bad(&x.1)) {
            fs::create_dir_all(kept.join(n)).map_err(|e| disk(&e))?;
            if check::is_half(&p) { fs::remove_dir_all(&p).map_err(|e| disk(&e))?; }
        }
    } else if !kept.exists() { return Ok(HashSet::new()); } else { home()?; }
    // Installed by somebody else since then, and so it's whole.
    let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    for (n, p) in entries().filter_map(|p| Some((ours(&p)?, p))).filter(|x| !bad(&x.1)) { let k = kept.join(n); if k.exists() && time(&p.join("desc")) > time(&k) { fs::remove_dir(&k).ok(); } }
    Ok(plan.iter().map(|i| i.name.clone()).filter(|n| kept.join(n).exists()).collect())
}
/// What of these packages may be written over, for `--overwrite`: everything that's nobody's.
fn overs(files: &[PathBuf]) -> Vec<String> {
    if files.is_empty() { return vec![]; }
    let mut owned = HashSet::new();
    for p in entries() { if let Ok(s) = fs::read_to_string(p.join("files")) { owned.extend(s.lines().filter(|l| l.starts_with(|c: char| c != '%')).map(str::to_owned)); } }
    let mut out = BTreeSet::new();
    for f in files {
        // If it can't say it, there's an error from the real one soon.
        let Ok(o) = command("/usr/bin/pacman").args(["-Qlpq", "--"]).arg(f).output() else { continue };
        out.extend(String::from_utf8_lossy(&o.stdout).lines().filter_map(listed).filter_map(|(f, dir)| pattern(f, dir, &owned)));
    }
    out.into_iter().collect()
}
/// A path as pacman lists it, without the slashes around it, and whether it's a folder. None if `--overwrite` wouldn't take it for what it is.
fn listed(l: &str) -> Option<(&str, bool)> {
    let p = l.strip_prefix('/')?;
    let (p, dir) = p.strip_suffix('/').map_or((p, false), |p| (p, true));
    (!p.is_empty() && !p.contains([',', '\u{fffd}']) && !p.split('/').any(|p| matches!(p, "" | "." | ".."))).then_some((p, dir))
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

/// Others get through it, but can't see what's in there.
const CLOSED: u32 = 0o711;
fn made(p: &Path) -> std::io::Result<()> { fs::DirBuilder::new().mode(CLOSED).create(p) }
fn home() -> R<()> {
    match made(Path::new(HOME)) { Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(disk(&e)), _ => {} }
    // Whoever made it: ours, or nothing.
    let m = fs::symlink_metadata(HOME).map_err(|e| disk(&e))?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o066 != 0 { return no("folder"); }
    // An older one of ours let nobody through.
    fs::set_permissions(HOME, fs::Permissions::from_mode(CLOSED)).map_err(|e| disk(&e))
}
/// A folder only root can look into, and change. Goes away with what's in it.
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
    let mut o = match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(to) { Ok(o) => o, Err(e) => { input.skip(f.size); return Err(disk(&e)); } };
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
/// How many bytes of each of these are in one of the folders. Unfinished ones have another name.
fn there(dirs: &[PathBuf], loads: &[(u64, String)]) -> Vec<u64> { loads.iter().map(|(_, name)| dirs.iter().flat_map(|d| [d.join(name), d.join(format!("{name}.part"))]).filter_map(|p| fs::symlink_metadata(p).ok()).map(|m| m.len()).max().unwrap_or(0)).collect() }
/// How much of what was still to come has come. pacman goes on where it was the last time, and what it says is to come is only the rest.
fn loaded(now: &[u64], before: &[u64], loads: &[(u64, String)]) -> u64 { now.iter().zip(before).zip(loads).map(|((n, b), l)| n.saturating_sub(*b).min(l.0)).sum() }

/// pacman's folders for unfinished downloads. It never uses one again.
fn unfinished(stores: &[PathBuf]) -> Vec<PathBuf> { stores.iter().flat_map(|s| fs::read_dir(s).into_iter().flatten().flatten()).filter(|e| e.file_name().to_string_lossy().starts_with("download-")).map(|e| e.path()).collect() }

/// Runs pacman and passes on what it says. With `input`, it can be stopped: pacman lets go of its lock then.
fn pacman(how: &[&str], what: &[&str], input: Option<&mut Input>, loads: &[(u64, String)]) -> R<()> { pacman_told(how, what, input, loads, None) }
/// It asks before it removes anything, and may only do so with these.
fn pacman_told(how: &[&str], what: &[&str], input: Option<&mut Input>, loads: &[(u64, String)], gone: Option<&[Item]>) -> R<()> {
    let stores = stores();
    let old = unfinished(&stores);
    let r = run(how, what, input, loads, (&stores, &old), gone);
    // It forgets an empty one whenever nothing had to be loaded. As it had the lock until now, a new one that isn't brand new is its own.
    let own = |p: &PathBuf| !old.contains(p) && fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > Duration::from_millis(100)));
    for p in unfinished(&stores).iter().filter(|p| own(p)) { fs::remove_dir(p).ok(); }
    r
}
/// The answer to a question pacman waits with: yes if a package goes that the user has agreed to see go, and nothing to all others, which stands for what `--noconfirm` would say. None if another one would come in the place of what's installed and nobody has agreed to that: without it, it would only be a part of an update.
fn answer(q: &str, gone: &[Item]) -> Option<&'static str> {
    // ":: Replace a with extra/b? [Y/n] "
    if let Some((n, _)) = q.strip_prefix(":: Replace ").and_then(|q| q.strip_suffix("? [Y/n] ")).and_then(|q| q.split_once(" with ")) { return gone.iter().any(|g| g.name == n).then_some("y\n"); }
    // ":: a-1-1 and b-2-1 are in conflict (c). Remove b? [y/N] "
    let who = q.strip_prefix(":: ").and_then(|q| q.strip_suffix("? [y/N] ")).and_then(|q| q.split_once(" are in conflict")).and_then(|(two, q)| Some((two.split_once(" and ")?, q.rsplit_once(". Remove ")?.1)));
    if who.is_some_and(|((a, b), n)| gone.iter().any(|g| g.name == n && [a, b].contains(&format!("{}-{}", g.name, g.version).as_str()))) { Some("y\n") } else { Some("\n") }
}
/// Whether a program waits for something to be typed. Then all it has said is on its way already, and the last of it is a question.
fn waits(pid: u32) -> bool { fs::read_to_string(format!("/proc/{pid}/syscall")).is_ok_and(|s| s.starts_with(&format!("{} 0x0 ", libc::SYS_read))) }
fn run(how: &[&str], what: &[&str], mut input: Option<&mut Input>, loads: &[(u64, String)], (stores, old): (&[PathBuf], &[PathBuf]), gone: Option<&[Item]>) -> R<()> {
    let mut fds = [0; 2];
    // SAFETY: a new pipe, whose ends belong to nobody else.
    let (from, to) = unsafe { if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 { return no("pipe"); } (File::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let twin = to.try_clone().map_err(|e| No(format!("fail pipe {e}")))?;
    let mut c = command("/usr/bin/pacman");
    c.args(how).args(if gone.is_none() { &["--noconfirm"][..] } else { &[] }).args(["--noprogressbar", "--color", "never", "--"]).args(what).stdout(to).stderr(twin).process_group(0);
    if gone.is_some() { c.stdin(Stdio::piped()); }
    // If nobody listens any more, whatever has ended us, it still finishes what it has begun. What it runs itself gets this back as it's meant to be.
    // SAFETY: only a system call, which may be made between fork and exec.
    unsafe { c.pre_exec(|| { libc::signal(libc::SIGPIPE, libc::SIG_IGN); Ok(()) }); }
    let mut child = c.spawn().map_err(|e| No(format!("fail pacman {e}")))?;
    // Its own ends of the pipes stay with it.
    drop(c);
    let mut tell = child.stdin.take();
    let all: u64 = loads.iter().map(|l| l.0).sum();
    let before = there(stores, loads);
    let (mut from, mut line, mut stopped, mut locked, mut other) = (from, vec![], false, false, false);
    // All of them, as a key in a terminal would: another process does the downloading.
    let end = |pid: u32| unsafe { libc::kill(-(pid as i32), libc::SIGINT); };
    let mut told = Instant::now() - Duration::from_secs(1);
    loop {
        let on = input.as_ref().is_some_and(|i| !i.over) && !stopped;
        let mut f = [libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: if on { 0 } else { -1 }, events: libc::POLLIN, revents: 0 }];
        // SAFETY: two descriptors of ours. One below 0 is skipped.
        unsafe { libc::poll(f.as_mut_ptr(), 2, if !line.is_empty() && tell.is_some() { 20 } else if loads.is_empty() { 1000 } else { 250 }); }
        if f[0].revents != 0 {
            let mut b = [0u8; 4096];
            let n = from.read(&mut b).unwrap_or(0);
            if n == 0 { break; }
            for c in &b[..n] { if *c == b'\n' { let l = String::from_utf8_lossy(&line); locked |= l.contains(LOCKED.0); say(&format!("say {l}")); line.clear(); } else if line.len() < 4096 { line.push(*c); } }
        }
        // Looked at once more, as it may have said the rest of it just before it began to wait.
        else if let Some(t) = &mut tell && !line.is_empty() && waits(child.id()) && unsafe { libc::poll(f.as_mut_ptr(), 1, 0) } == 0 {
            match answer(&String::from_utf8_lossy(&line), gone.unwrap_or(&[])) {
                Some(a) => if t.write_all(a.as_bytes()).and_then(|()| t.flush()).is_err() { tell = None; },
                None => { (other, tell) = (true, None); end(child.id()); continue; }
            }
            // It has got it once it says something more.
            let late = Instant::now() + Duration::from_secs(10);
            while Instant::now() < late && unsafe { libc::poll(f.as_mut_ptr(), 1, 100) } == 0 {}
        }
        if let Some(i) = &mut input && !stopped && i.wants_out() { stopped = true; end(child.id()); }
        if !loads.is_empty() && told.elapsed() >= Duration::from_millis(250) { told = Instant::now(); let dirs: Vec<_> = stores.iter().cloned().chain(unfinished(stores).into_iter().filter(|d| !old.contains(d))).collect(); say(&format!("load {} {all}", loaded(&there(&dirs, loads), &before, loads))); }
    }
    if !line.is_empty() { say(&format!("say {}", String::from_utf8_lossy(&line))); }
    let ok = child.wait().is_ok_and(|s| s.success());
    if stopped { return Err(No("stopped".into())); }
    if other { return no("changed"); }
    if ok { Ok(()) } else if locked { Err(No(LOCKED.1.into())) } else { no("pacman") }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(s: &str, manages: bool) -> Option<Job> { Job::read(&s.lines().map(str::to_owned).collect::<Vec<_>>(), manages) }
    fn job(s: &str) -> Option<Job> { assert_eq!(read(s, false), read(s, true)); read(s, false) }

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
    fn only_who_manages_removes_anything() {
        let f = format!("file 5 {} simv 1-1", "0f".repeat(32));
        let only = |s: &str| { assert_eq!(read(s, false), None, "{s}"); read(s, true) };
        let j = only("drop\nwant local a 1\nplan local a 1\nplan local b 2").unwrap();
        assert_eq!((j.kind, j.want.len(), j.plan.len()), (Kind::Drop, 1, 2));
        assert_eq!(only("get\nwant extra a 1\nplan extra a 1\ngone local b 2").unwrap().gone, [Item { repo: "local".into(), name: "b".into(), version: "2".into() }]);
        assert_eq!(only(&format!("put\n{f}\ndep simv\nplan local simv 1-1")).unwrap().deps, ["simv"]);
        for b in [
            "drop", "drop\nplan local a 1", "drop\nwant local a 1", "drop\nwant local a 1\nplan local a 2", "drop\nwant extra a 1\nplan extra a 1", "drop\nwant local a 1\nplan local a 1\nplan extra b 1", "drop\nwant local -Rdd 1\nplan local -Rdd 1", "drop aside\nwant local a 1\nplan local a 1",
            "drop\nwant local a 1\nplan local a 1\ngone local b 1", "get\nwant extra a 1\nplan extra a 1\ngone extra b 2", "get\nwant extra a 1\nplan extra a 1\ngone local a 0", "get aside\nwant extra a 1\nplan extra a 1\ngone local b 2", "get\nwant extra a 1\nplan extra a 1\ndep a",
            &format!("put\n{f}\ndep other\nplan local simv 1-1"), &format!("put\n{f}\nplan local simv 1-1\ngone local simv 1-1"), &format!("drop\n{f}\nwant local simv 1-1\nplan local simv 1-1"),
        ] { assert_eq!(only(b), None, "{b}"); }
    }
    #[test]
    fn only_who_manages_updates_everything() {
        let j = read("renew\nleft\nplan extra a 2\nplan core b 1:3-1\ngone local c 1", true).unwrap();
        assert_eq!((j.kind, j.want.len(), j.plan.len(), j.gone.len(), j.left), (Kind::Renew, 0, 2, 1, true));
        assert_eq!(read("renew\nplan extra a 2", false), None);
        let f = format!("file 5 {} simv 1-1", "0f".repeat(32));
        for b in ["renew", "renew\ngone local c 1", "renew aside\nplan extra a 2", "renew\nwant extra a 2\nplan extra a 2", "renew\nplan local a 2", "renew\nplan extra a 2\ngone local a 1", "renew\nplan extra a 2\ngone extra c 1", "renew\nplan extra a 2\nkeep a", "renew\nplan extra a 2\ndep a", &format!("renew\n{f}\nplan local simv 1-1"), "renew\nplan extra --root=/x 2"] { assert_eq!(read(b, true), None, "{b}"); }
    }
    #[test]
    fn it_says_yes_to_nothing_else() {
        let gone = [Item { repo: "local".into(), name: "b".into(), version: "2-1".into() }];
        let yes = |q: &str| answer(q, &gone) == Some("y\n");
        assert!(yes(":: a-1-1 and b-2-1 are in conflict. Remove b? [y/N] ") && yes(":: a-1-1 and b-2-1 are in conflict (c>1). Remove b? [y/N] "));
        assert!(yes(":: Replace b with extra/n? [Y/n] ") && answer(":: Replace c with extra/n? [Y/n] ", &gone).is_none() && answer(":: Replace c with extra/b? [Y/n] ", &[]).is_none() && answer(":: Proceed with installation? [Y/n] ", &gone) == Some("\n"));
        for no in [":: a-1-1 and c-2-1 are in conflict. Remove c? [y/N] ", ":: a-1-1 and b-3-1 are in conflict. Remove b? [y/N] ", ":: b-2-1 and c-1 are in conflict. Remove c? [y/N] ", ":: Proceed with installation? [Y/n] ", ":: b is in IgnorePkg/IgnoreGroup. Install anyway? [Y/n] ", "Remove b? [y/N] ", "", ":: Do you want to remove b? [y/N] "] { assert!(!yes(no), "{no}"); }
    }
    /// In a process of its own, as the tests have files open too.
    #[test]
    fn keeps_nothing_it_was_given() {
        let me = std::env::current_exe().unwrap();
        let o = Command::new("sh").args(["-c", "exec 7</dev/null 88</dev/null; \"$0\" --exact tests::given --ignored --nocapture", me.to_str().unwrap()]).output().unwrap();
        let s = String::from_utf8_lossy(&o.stdout);
        assert!(s.contains("before true true") && s.contains("after false false"), "{s}");
    }
    #[test]
    #[ignore = "only for the one above"]
    fn given() {
        // SAFETY: only asks. It ends right here, before anybody misses a file.
        let there = |f| unsafe { libc::fcntl(f, libc::F_GETFD) } != -1;
        println!("before {} {}", there(7), there(88));
        alone();
        println!("after {} {}", there(7), there(88));
        std::process::exit(0);
    }
    #[test]
    fn what_is_remembered() {
        assert_eq!(Brought::read("a 17"), Some(Brought { name: "a".into(), at: "17".into() }));
        for no in ["", "a", "a ", "a x", "-a 1", "a 1 2", "../a 1"] { assert_eq!(Brought::read(no), None, "{no}"); }
        // Said between two jobs or after the last one, it's no job. In one it is, and a wrong one.
        let mut i = Input { bytes: b"cancel\nget\nwant extra a 1\nplan extra a 1\ngo\nget\nleave\ngo\n".to_vec(), over: true };
        assert!(matches!(i.job(true), Some(Ok(_))) && matches!(i.job(true), Some(Err(_))));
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
        assert_eq!((listed("/usr/share/a b/c"), listed("/usr/share/a/"), listed("/opt/微/")), (Some(("usr/share/a b/c", false)), Some(("usr/share/a", true)), Some(("opt/微", true))));
        for no in ["", "/", "usr/bin/x", "error: x", "/../etc/passwd", "/usr/../etc/", "/a//b", "/./a", "/a,b", "/a\u{fffd}b"] { assert_eq!(listed(no), None, "{no}"); }
        let owned: HashSet<String> = ["usr/", "usr/bin/", "usr/bin/other", "usr/share/", "opt/"].iter().map(|s| s.to_string()).collect();
        let p = |f, dir| pattern(f, dir, &owned);
        assert_eq!((p("usr/bin/x", false), p("usr/share/x/a/b", false), p("usr/share/x", true)), (Some("usr/bin/x".into()), Some("usr/share/x/*".into()), Some("usr/share/x/*".into())));
        assert_eq!((p("usr/bin/other", false), p("usr/share", true), p("usr/bin/a[*", false)), (None, None, Some(r"usr/bin/a\[\*".into())));
    }
    #[test]
    fn counts_what_has_come() {
        let d = std::env::temp_dir().join(format!("simi-root-{}", std::process::id()));
        let new = d.join("download-ab");
        fs::create_dir_all(&new).unwrap();
        // 20 and 9 bytes, one of them had 8 before; 6 of the next have come, and nothing of the last.
        let loads = [(12, "a".to_owned()), (9, "b".into()), (6, "c".into()), (5, "e".into())];
        fs::write(d.join("a.part"), [0; 8]).unwrap();
        let before = there(std::slice::from_ref(&d), &loads);
        assert_eq!((&before[..], loaded(&before, &before, &loads)), (&[8, 0, 0, 0][..], 0));
        fs::rename(d.join("a.part"), new.join("a.part")).unwrap();
        fs::write(new.join("a.part"), [0; 11]).unwrap();
        fs::write(d.join("b"), [0; 9]).unwrap();
        fs::write(new.join("c.part"), [0; 6]).unwrap();
        assert_eq!(loaded(&there(&[d.clone(), new.clone()], &loads), &before, &loads), 3 + 9 + 6);
        fs::write(d.join("a"), [0; 20]).unwrap();
        assert_eq!(loaded(&there(&[d.clone(), new], &loads), &before, &loads), 12 + 9 + 6);
        fs::remove_dir_all(d).unwrap();
    }
}
