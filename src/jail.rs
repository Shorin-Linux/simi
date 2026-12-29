//! Where what a stranger wrote runs, above all a recipe, and how what it leaves behind is looked at.
//!
//! It sees the system but nothing of the user's, and has no network. What it can write to are a few folders, each a mount of its own, so that it can't put a link in the place of any: outside, the paths we use are always our own folders, and only what's in them is a stranger's. That's only looked at once nothing runs in there any more, and then by the handle of the folder it's in.

use std::fs::{self, File};
use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use bowu_core::ops::Progress;
use bowu_core::process;

use crate::door::{self, Door};

/// Where what was built before is unpacked, for what's built with it.
pub const WITH: &str = "with";
/// The user's workroom has these, and in there they're in /build. Only what runs with `writes` can change one.
const ROOM: [&str; 5] = ["recipe", "from", "keys", WITH, "makepkg.conf"];

/// Runs something in there. `d` is the workroom, and /build there.
pub fn jail(d: &Path) -> Command { jail_with(d, false) }
/// Only for building itself: what comes out of it is looked at with the system's own programs.
pub fn jail_with(d: &Path, with: bool) -> Command {
    let mut c = Command::new("/usr/bin/nice");
    c.args(["-n", "10", "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns", "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--clearenv"]);
    // As if it were installed already.
    let more: Vec<_> = with.then(|| fs::read_dir(d.join(WITH).join("usr")).ok()).flatten().into_iter().flatten().flatten().map(|f| (Path::new("/usr").join(f.file_name()), f.path())).collect();
    // Each folder on its own, if they're all there: another disk at /usr/local would keep all of it from being laid over.
    let each = more.iter().all(|(to, _)| to.symlink_metadata().is_ok_and(|m| m.is_dir()));
    if each { c.args(["--ro-bind", "/usr", "/usr"]); for (to, f) in &more { c.arg("--overlay-src").arg(to).arg("--overlay-src").arg(f).arg("--ro-overlay").arg(to); } }
    else { c.args(["--overlay-src", "/usr", "--overlay-src"]).arg(d.join(WITH).join("usr")).args(["--ro-overlay", "/usr"]); }
    c.args(["--symlink", "usr/bin", "/bin", "--symlink", "usr/bin", "/sbin", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib", "/lib64"]);
    let opt = d.join(WITH).join("opt");
    if with && opt.is_dir() { c.args(["--overlay-src", "/opt", "--overlay-src"]).arg(opt).args(["--ro-overlay", "/opt"]); } else { c.args(["--ro-bind-try", "/opt", "/opt"]); }
    // What compilers and the like keep outside /usr: without the first two no manual page can be made from DocBook, for example.
    for f in ["/etc/xml", "/etc/sgml", "/etc/texmf", "/var/lib/texmf", "/etc/mono", "/etc/dotnet", "/etc/java-openjdk", "/etc/os-release", "/etc/ssl/openssl.cnf", "/etc/services", "/etc/protocols", "/etc/mime.types",
        "/etc/makepkg.conf", "/etc/makepkg.conf.d", "/etc/passwd", "/etc/group", "/etc/nsswitch.conf", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/localtime", "/etc/ssl/certs", "/etc/ca-certificates", "/etc/fonts", "/etc/alternatives", "/var/lib/pacman/local"] { c.args(["--ro-bind-try", f, f]); }
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    for n in ROOM { c.arg("--ro-bind-try").arg(d.join(n)).arg(Path::new("/build").join(n)); }
    c.arg("--ro-bind-try").arg(d.join("pacman.conf")).args(["/etc/pacman.conf", "--chdir", "/build/recipe"]);
    for (k, v) in [("PATH", "/usr/bin:/usr/bin/core_perl"), ("HOME", "/build/home"), ("LANG", "C.UTF-8"), ("LC_ALL", "C.UTF-8"), ("USER", "user"), ("TERM", "dumb"), /* It would only expect the refusal it gets outside. */ ("FAKEROOTDONTTRYCHOWN", "1")] { c.args(["--setenv", k, v]); }
    c
}
/// It may also write to this folder of the workroom, which goes on being one of ours.
pub fn writes(c: &mut Command, d: &Path, name: &str) { c.arg("--bind").arg(d.join(name)).arg(Path::new("/build").join(name)); }
/// The same with the network, for programs of the system's that are told where to go. It's this computer's own, where others may listen that ask nobody who they are because they're at no path. Those stay out of reach. What a stranger wrote gets a `Door`.
pub fn online(mut c: Command) -> Command {
    c.arg("--share-net");
    for f in ["/etc/resolv.conf", "/etc/hosts", "/etc/gai.conf"] { c.args(["--ro-bind-try", f, f]); }
    for k in ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "no_proxy", "NO_PROXY"] { if let Some(v) = std::env::var_os(k) { c.args(["--setenv", k]).arg(v); } }
    crate::shut::apart(&mut c);
    c
}

/// How long the kernel may take to end what's left in there, in milliseconds. It takes none at all, unless a disk hangs.
const GONE: i32 = 20_000;
/// Runs this in there like `process::run`. Once this returns there's nobody left, whatever it had begun and however it ended: bwrap itself doesn't wait for them.
pub fn run(mut c: Command, what: &[&str], p: &Progress, tick: impl Fn(u32), line: impl Fn(&str) + Sync) -> io::Result<(bool, String)> {
    let (from, to) = io::pipe()?;
    c.args(["--info-fd", &to.as_raw_fd().to_string(), "--"]).args(what);
    // SAFETY: only a system call, on a descriptor that's kept as long as this is.
    unsafe { use std::os::unix::process::CommandExt; c.pre_exec(move || if libc::fcntl(to.as_raw_fd(), libc::F_SETFD, 0) == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }); }
    std::thread::scope(|s| {
        let first = s.spawn(move || first(from));
        let r = process::run(&mut c, "", p, tick, line);
        // Ours is the last end of it, if bwrap never came to say anything.
        drop(c);
        let first = first.join().map_err(|_| io::Error::other("bwrap"))??;
        if first.is_some_and(|f| !ends(&f)) { return Err(io::ErrorKind::TimedOut.into()); }
        r
    })
}
/// The first one in there, by what bwrap says. The kernel ends all others with it.
fn first(mut from: PipeReader) -> io::Result<Option<OwnedFd>> {
    let (mut v, mut b) = (vec![], [0; 512]);
    while !v.contains(&b'}') { match from.read(&mut b)? { 0 => break, n => v.extend_from_slice(&b[..n]) } }
    let text = String::from_utf8_lossy(&v);
    let Some(pid) = text.split_once("\"child-pid\":").and_then(|t| t.1.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse::<i32>().ok()) else { return Ok(None) };
    // SAFETY: only a system call, whose descriptor nobody else has.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if fd >= 0 { return Ok(Some(unsafe { OwnedFd::from_raw_fd(fd) })); }
    match io::Error::last_os_error() { e if e.raw_os_error() == Some(libc::ESRCH) => Ok(None), e => Err(e) }
}
fn ends(first: &OwnedFd) -> bool {
    // SAFETY: a process of ours, by a handle that never means another one.
    unsafe {
        libc::syscall(libc::SYS_pidfd_send_signal, first.as_raw_fd(), libc::SIGKILL, std::ptr::null::<libc::siginfo_t>(), 0);
        let mut f = libc::pollfd { fd: first.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        loop { match libc::poll(&mut f, 1, GONE) { 1 => return true, -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {} _ => return false } }
    }
}

/// What one run of makepkg may write to besides the sources, by what it's called in there. Each run has its own, in which nobody has ever been.
const OWN: [(&str, &str); 4] = [("work", "/build/work"), ("home", "/build/home"), ("to", "/build/to"), ("tmp", "/tmp")];
/// The recipe has to be where it can be changed, as makepkg itself writes the version into it.
const MAKE: &str = r#"cp -r /build/recipe /build/work/recipe && { [[ ! -d /build/keys ]] || cp -r /build/keys "$HOME/.gnupg"; } && cd /build/work/recipe && exec makepkg --config /build/makepkg.conf --nodeps --noconfirm --noprogressbar "$@""#;
pub struct Run { d: PathBuf, at: PathBuf }
impl Run {
    pub fn new(d: &Path) -> io::Result<Run> {
        let at = (1..).map(|n| d.join(format!("run-{n}"))).find(|p| p.symlink_metadata().is_err()).unwrap_or_default();
        fs::create_dir(&at)?;
        for (n, _) in OWN { fs::create_dir(at.join(n))?; }
        Ok(Run { d: d.into(), at })
    }
    /// `c` is one of the jails above. With `out` there's a way to the internet. Whether something couldn't be reached there comes last.
    pub fn makepkg(&self, mut c: Command, out: bool, args: &[&str], p: &Progress, tick: impl Fn(u32), line: impl Fn(&str) + Sync) -> io::Result<(bool, String, bool)> {
        for (n, to) in OWN { c.arg("--bind").arg(self.at.join(n)).arg(to); }
        writes(&mut c, &self.d, "from");
        let door = if out { c.arg("--share-net"); for (k, v) in door::told() { c.args(["--setenv", k, &v]); } Some(Door::new(&mut c)?) } else { None };
        let (well, said) = run(c, &[&["bash", "-c", MAKE, "simi"], args].concat(), p, tick, line)?;
        Ok((well, said, door.is_some_and(|d| d.is_lost())))
    }
    /// The packages it has made that can be one of these, the open files themselves.
    pub fn made(&self, names: &[String]) -> io::Result<Vec<File>> {
        let to = folder(&self.at.join("to"))?;
        // Its name, its version in two parts, and what it's for.
        let fits = |f: &str| f.strip_suffix(PACKAGE).and_then(|f| f.rsplitn(4, '-').nth(3)).is_some_and(|f| names.iter().any(|n| n == f));
        Ok(inside(&to)?.flatten().filter(|e| e.file_name().to_str().is_some_and(&fits)).filter_map(|e| file(&to, &e.file_name())).take(names.len() * TRIES).collect())
    }
}
/// It may be kept for a while, and then only for what came out of it.
impl Drop for Run { fn drop(&mut self) { process::remove(&self.at).ok(); } }
const PACKAGE: &str = ".pkg.tar.zst";
/// How many are looked at for each package that's wanted: a recipe can put there whatever it likes.
const TRIES: usize = 4;
/// Nobody makes a larger one, but a file without anything in it can say so.
const LARGEST: u64 = 64 << 30;

/// A folder of ours that others write in.
fn folder(p: &Path) -> io::Result<File> { File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(p) }
/// By its handle, whatever is at its path by now.
fn inside(f: &File) -> io::Result<fs::ReadDir> { fs::read_dir(format!("/proc/self/fd/{}", f.as_raw_fd())) }
fn at(d: &File, name: &std::ffi::OsStr, how: i32) -> Option<File> {
    let n = std::ffi::CString::new(name.as_bytes()).ok()?;
    // SAFETY: a name that's kept until then, and a descriptor nobody else has.
    let fd = unsafe { libc::openat(d.as_raw_fd(), n.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC | how) };
    (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
}
/// One of the files in there, if it's really one, of ours, and has no other name.
fn file(d: &File, name: &std::ffi::OsStr) -> Option<File> {
    // SAFETY: only asks.
    let us = unsafe { libc::geteuid() };
    at(d, name, 0).filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.uid() == us && m.nlink() == 1 && m.len() <= LARGEST))
}
/// How deep it's looked for what has come, and at how much of it.
const DEEP: u8 = 8;
const MANY: u32 = 100_000;
/// How much there is in a folder, also while somebody writes in it.
pub fn weight(d: &Path) -> u64 {
    fn of(d: &File, deep: u8, left: &mut u32) -> u64 {
        let mut n = 0;
        for e in inside(d).into_iter().flatten().flatten() {
            if *left == 0 { break; }
            *left -= 1;
            // Of the entry itself.
            match e.metadata() { Ok(m) if m.is_dir() => if deep > 0 && let Some(d) = at(d, &e.file_name(), libc::O_DIRECTORY) { n += of(&d, deep - 1, left); }, Ok(m) if m.is_file() => n += m.len(), _ => {} }
        }
        n
    }
    folder(d).map_or(0, |f| of(&f, DEEP, &mut { MANY }))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Not inside every other container.
    fn room() -> Option<tempfile::TempDir> { let d = tempfile::tempdir().unwrap(); for n in ["recipe", "from"] { fs::create_dir(d.path().join(n)).unwrap(); } sh(d.path(), "true").ok().filter(|r| r.0)?; Some(d) }
    fn sh(d: &Path, s: &str) -> io::Result<(bool, String)> { let mut c = jail(d); writes(&mut c, d, "from"); run(c, &["bash", "-c", s], &Progress::default(), |_| {}, |_| {}) }

    /// Neither once it's through, nor if it's stopped, which ends bwrap itself. Many take the kernel longer than one, and this one is quick to see it.
    #[test]
    fn nobody_is_left_in_there() {
        let Some(d) = room() else { return };
        let f = d.path().join("from/left");
        let size = || f.metadata().unwrap().len();
        let begin = "for i in {1..200}; do setsid bash -c 'while :; do echo; done >> /build/from/left' < /dev/null > /dev/null 2>&1 & done; while [ $(stat -c %s /build/from/left 2>/dev/null || echo 0) -lt 100000 ]; do sleep .02; done";
        for (end, ok) in [("exit 0", true), ("exit 3", false), ("kill -9 $$", false), ("echo here; sleep 100", false)] {
            fs::write(&f, "").unwrap();
            let (p, mut c) = (Progress::default(), jail(d.path()));
            writes(&mut c, d.path(), "from");
            let r = run(c, &["bash", "-c", &format!("{begin}; {end}")], &p, |_| {}, |l| if l == "here" { p.cancel.store(true, std::sync::atomic::Ordering::Relaxed); }).unwrap().0;
            let n = size();
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert_eq!((r, size() - n), (ok, 0), "{end}");
        }
        // It can't be begun at all.
        let mut c = jail(Path::new("/nowhere"));
        c.args(["--bind", "/nowhere", "/x"]);
        assert!(!run(c, &["true"], &Progress::default(), |_| {}, |_| {}).unwrap().0);
    }
    #[test]
    fn it_can_only_write_where_it_may() {
        let Some(d) = room() else { return };
        let (_, out) = sh(d.path(), "for f in /build/recipe /usr /etc /build/from; do touch $f/x 2>/dev/null && echo $f; done; mv /build/from /build/y 2>/dev/null || rmdir /build/from 2>/dev/null || echo stays; ls /proc/$$/fd | tr '\\n' ' '").unwrap();
        assert_eq!(out.split_whitespace().collect::<Vec<_>>().join(" ").replace(" 255", ""), "/etc /build/from stays 0 1 2");
        assert!(d.path().join("from/x").exists() && fs::read_dir(d.path()).unwrap().count() == 2);
    }
    #[test]
    fn only_plain_files_of_ours() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join("run-1/to").join(n);
        let r = Run::new(d.path()).unwrap();
        let (one, all) = (["a".to_owned()], ["a".to_owned(), "b".to_owned()]);
        fs::write(p("a-1-1-any.pkg.tar.zst"), "right").unwrap();
        for n in ["a", "a-1-1-any.pkg.tar", "ab-1-1-any.pkg.tar.zst", "a-x-1-1-any.pkg.tar.zst", "a-1.pkg.tar.zst", "a-\u{fffd}.zst"] { fs::write(p(n), "wrong").unwrap(); }
        std::os::unix::fs::symlink(p("a-1-1-any.pkg.tar.zst"), p("a-2-1-any.pkg.tar.zst")).unwrap();
        fs::write(p("two"), "wrong").unwrap();
        fs::hard_link(p("two"), p("a-3-1-any.pkg.tar.zst")).unwrap();
        fs::create_dir(p("a-4-1-any.pkg.tar.zst")).unwrap();
        assert!(Command::new("mkfifo").arg(p("a-5-1-any.pkg.tar.zst")).status().unwrap().success());
        if File::create(p("a-6-1-any.pkg.tar.zst")).unwrap().set_len(LARGEST + 1).is_err() { fs::remove_file(p("a-6-1-any.pkg.tar.zst")).unwrap(); }
        let of = |names: &[String]| { let mut v: Vec<String> = r.made(names).unwrap().iter().map(|f| { let mut s = String::new(); let mut f = f; f.read_to_string(&mut s).unwrap(); s }).collect(); v.sort(); v };
        assert_eq!(of(&one), ["right"]);
        for n in 0..50 { fs::write(p(&format!("b-{n}-1-any.pkg.tar.zst")), "b").unwrap(); }
        assert!(of(&all).len() <= 2 * TRIES);
        // What's at its path by now doesn't matter, only what it is.
        fs::rename(p(""), d.path().join("run-1/other")).unwrap();
        std::os::unix::fs::symlink("/", d.path().join("run-1/to")).unwrap();
        assert!(r.made(&one).is_err() && Run::new(d.path()).unwrap().at.ends_with("run-2"));
        drop(r);
        assert!(fs::read_dir(d.path()).unwrap().next().is_none());
    }
    #[test]
    fn how_much_has_come() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("a/objects/pack")).unwrap();
        fs::write(d.path().join("a/objects/pack/x"), [0; 1000]).unwrap();
        fs::write(d.path().join("b"), [0; 10]).unwrap();
        std::os::unix::fs::symlink("/usr", d.path().join("c")).unwrap();
        assert_eq!((weight(d.path()), weight(&d.path().join("c")), weight(&d.path().join("no"))), (1010, 0, 0));
    }
}
