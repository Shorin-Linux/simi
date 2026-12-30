//! Moving something without ever replacing anything, copying it if that's to another disk. The original only goes once the
//! copy is safe on the disk and nobody has changed the original meanwhile.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hasher};
use std::os::fd::AsRawFd;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::disk::{Disk, Made};

/// How far a transfer is. What every job has comes first.
#[derive(Default)]
pub struct Progress {
    job: qingqi::process::Progress,
    /// How much of what was moved has been compared, and how much there is of that.
    pub looked: AtomicU64,
    pub to_look: AtomicU64,
    /// Nothing tells how much is really written.
    pub blind: AtomicBool,
}
impl std::ops::Deref for Progress { type Target = qingqi::process::Progress; fn deref(&self) -> &Self::Target { &self.job } }

impl Progress {
    pub(crate) fn check(&self) -> io::Result<()> {
        if self.cancel.load(Relaxed) { Err(io::Error::new(io::ErrorKind::Interrupted, "已取消")) } else { Ok(()) }
    }
}

fn exists(p: &Path) -> bool { p.symlink_metadata().is_ok() }

/// Renames without ever replacing the target.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some file systems (NTFS, some FUSE ones) can't do that in one step.
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            if exists(to) { return Err(io::ErrorKind::AlreadyExists.into()); }
            fs::rename(from, to)
        }
        r => r.map_err(Into::into),
    }
}

/// Bytes in files under `p`, not following links.
pub fn total_size(p: &Path, stop: &AtomicBool) -> (u64, u64) {
    let Ok(m) = p.symlink_metadata() else { return (0, 0) };
    if !m.is_dir() { return (m.len(), 1); }
    let mut sum = (0, 1);
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        if stop.load(Relaxed) { break; }
        let (b, n) = total_size(&e.path(), stop);
        sum = (sum.0 + b, sum.1 + n);
    }
    sum
}

/// A source as it was when it was copied.
struct Seen {
    path: PathBuf, to: PathBuf, id: (u64, u64), kind: fs::FileType, size: u64, times: [(i64, i64); 2], at: Instant,
    /// Its number may be another one by now.
    loose: bool,
    /// Its times may be those of a later version too.
    vague: bool,
    /// It changed while it was read.
    torn: bool,
    /// Still open. As long as it is, its number is its own, so there's no need to look inside.
    held: Option<File>,
    /// What was read of it.
    sum: Option<u64>,
    /// Whoever serves it has a clock of its own.
    far: bool,
    /// The copy.
    made: Option<Rc<Made>>,
}
impl Seen {
    fn new(path: &Path, to: &Path, m: &fs::Metadata, d: &mut Disk) -> Self {
        // Whoever serves the file may have a clock that's off, and what replaces it may have been written long before.
        let near = coarse(m) && age(m).is_none_or(|a| a < Duration::from_secs(600));
        Seen { path: path.to_owned(), to: to.to_owned(), id: (m.dev(), m.ino()), kind: m.file_type(), size: m.len(), times: times(m), at: Instant::now(), loose: d.ways(m, path).0, vague: near, torn: false, held: None, sum: None, far: d.ways(m, path).1, made: None }
    }
    /// Whether that's still what's there, or None if only a look inside can tell. A folder only has to be the same one,
    /// since it's never removed with anything in it.
    fn is(&self, m: &fs::Metadata, cut: &HashSet<(u64, u64)>) -> Option<bool> {
        if self.torn || m.dev() != self.id.0 || (!self.loose || self.held.is_some()) && m.ino() != self.id.1 || m.file_type() != self.kind { return Some(false); }
        if m.is_dir() { return Some(true); }
        let [t, c] = times(m);
        if m.len() != self.size || t != self.times[0] { return Some(false); }
        // FAT only remembers the first as long as the file is in memory.
        if c != self.times[1] && !cut.contains(&self.id) { return if self.loose && self.held.is_none() && c == t { None } else { Some(false) }; }
        if self.vague && self.held.is_none() { None } else { Some(true) }
    }
    /// Looks inside. `tell` hears how much was read.
    fn same_inside(&self, far: bool, p: &Progress, tell: &mut dyn FnMut(u64)) -> io::Result<bool> {
        if self.kind.is_symlink() { return Ok(fs::read_link(&self.path)? == fs::read_link(&self.to)?); }
        let Ok(mut a) = File::open(&self.path) else { return Ok(false) };
        // What's remembered of it could be old where others write too.
        if far { unsafe { libc::posix_fadvise(a.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED); } }
        let mut b = if self.sum.is_none() { match File::open(&self.to) { Ok(b) => Some(b), Err(_) => return Ok(false) } } else { None };
        let (mut x, mut y, mut sum) = (vec![0; 1 << 20], vec![0; 1 << 20], DefaultHasher::new());
        let mut left = self.size;
        while left > 0 {
            p.check()?;
            let n = left.min(x.len() as u64) as usize;
            if a.read_exact(&mut x[..n]).is_err() { return Ok(false); }
            match &mut b { Some(b) => if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] { return Ok(false); }, None => sum.write(&x[..n]) }
            left -= n as u64;
            tell(n as u64);
        }
        Ok(self.sum.is_none_or(|s| s == sum.finish()))
    }
}

pub(crate) fn times(m: &fs::Metadata) -> [(i64, i64); 2] { [(m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())] }
/// Whether its times are whole seconds.
fn coarse(m: &fs::Metadata) -> bool { m.mtime_nsec() == 0 && m.ctime_nsec() == 0 }
/// How long ago it changed. None if that's yet to come.
fn age(m: &fs::Metadata) -> Option<Duration> {
    let [a, b] = times(m);
    let last = a.max(b);
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.checked_sub(Duration::new(last.0.max(0) as u64, last.1 as u32))
}
/// Opens a file that's moved. A change right after the last one can have the same time, on FAT for two seconds, so it has
/// to be a little older than that. It's only opened then, as it may be replaced meanwhile. False if it never came to rest.
fn open(from: &Path) -> io::Result<(File, fs::Metadata, bool)> {
    let mut n = 0;
    loop {
        let long = |m: &fs::Metadata| age(m).and_then(|a| Duration::from_millis(if coarse(m) { 2000 } else { 20 }).checked_sub(a));
        if let Some(left) = long(&from.metadata()?) { std::thread::sleep(left); }
        let f = File::open(from)?;
        let m = f.metadata()?;
        let calm = long(&m).is_none() && same(from, &m);
        n += 1;
        if calm || n == 5 { return Ok((f, m, calm)); }
    }
}
/// Whether the open file `m` is still the one at `p`, and as it was. As long as it's open its number stays.
fn same(p: &Path, m: &fs::Metadata) -> bool { p.symlink_metadata().is_ok_and(|n| (n.dev(), n.ino(), n.len()) == (m.dev(), m.ino(), m.len()) && times(&n) == times(m)) }

fn copy_data(from: &Path, to: &Path, d: &mut Disk) -> io::Result<Seen> {
    let (mut src, m, calm) = if d.moves() { open(from)? } else { let f = File::open(from)?; let m = f.metadata()?; (f, m, true) };
    let mut seen = Seen::new(from, to, &m, d);
    if d.moves() && seen.vague {
        // Small ones are looked at faster than there's anything to gain, and only so many can be open.
        if m.len() >= 1 << 20 && !d.ways(&m, from).1 && d.open < 200 { seen.held = src.try_clone().ok(); d.open += 1; } else { d.sum = Some(DefaultHasher::new()); }
    }
    d.watch(to.parent());
    // Private until it's complete; the real mode comes last.
    let dst = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to);
    let dst = d.target(dst)?;
    d.born(to);
    let own = dst.metadata().ok().map(|m| (m.dev(), m.ino()));
    let shared = rustix::fs::ioctl_ficlone(&dst, &src).is_ok();
    let r = if shared { finish(&dst, &m); d.cloned(&dst, from, to, m.len()) } else { d.write(&mut src, dst, (from, to), m.len(), |f| finish(f, &m)) };
    seen.sum = d.sum.take().filter(|_| !shared).map(|h| h.finish());
    // Only ever removes the unfinished file made above.
    if r.is_err() && id(to) == own { fs::remove_file(to).ok(); }
    seen.torn = d.moves() && !(calm && src.metadata().is_ok_and(|n| times(&n) == times(&m)) && same(from, &m));
    seen.made = Some(r?);
    Ok(seen)
}

fn finish(f: &File, m: &fs::Metadata) {
    // FAT and some network drives keep neither, which isn't worth failing for.
    f.set_permissions(fs::Permissions::from_mode(m.mode() & 0o777)).ok();
    if let (Ok(a), Ok(t)) = (m.accessed(), m.modified()) { f.set_times(fs::FileTimes::new().set_accessed(a).set_modified(t)).ok(); }
}

/// Copies to exactly `to`, which must not exist. `copied` gets every source in the order it can be removed, also if it fails.
fn copy_tree(from: &Path, to: &Path, d: &mut Disk, copied: &mut Vec<Seen>) -> io::Result<()> {
    d.check()?;
    // Only what's before this one, so that what a transfer brings last is always in the batch that's still open.
    d.step()?;
    let m = from.symlink_metadata()?;
    let kind = m.file_type();
    let seen = if kind.is_symlink() {
        d.watch(to.parent());
        let r = std::os::unix::fs::symlink(fs::read_link(from)?, to);
        // Many places have none, and say so in all kinds of ways.
        if let Err(e) = r { return if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { d.target(Err(e)) } else { Err(e) }; }
        d.born(to);
        let made = to.symlink_metadata().ok().map(|n| d.mark(from, to, &n));
        d.made(made.clone());
        Seen { made, ..Seen::new(from, to, &m, d) }
    } else if kind.is_dir() {
        let r = fs::DirBuilder::new().mode(0o700).create(to);
        d.target(r)?;
        d.enter(to);
        let seen = Seen { made: to.symlink_metadata().ok().map(|n| d.mark(from, to, &n)), ..Seen::new(from, to, &m, d) };
        let mut inside = || {
            for e in fs::read_dir(from)? {
                let e = e?;
                copy_tree(&e.path(), &to.join(e.file_name()), d, copied).map_err(|x| if x.kind() == io::ErrorKind::Interrupted { x } else { with_path(x, &e.path()) })?;
            }
            Ok(())
        };
        // A half one is told of too, as it may have to go again.
        if let Err(e) = inside() { copied.push(seen); return Err(e); }
        if let Ok(f) = File::open(to) { finish(&f, &m); }
        d.made(None);
        seen
    } else if kind.is_file() {
        copy_data(from, to, d)?
    } else {
        return Err(io::Error::other("不是普通文件，不能复制"));
    };
    copied.push(seen);
    Ok(())
}

fn with_path(e: io::Error, p: &Path) -> io::Error {
    let s = e.to_string();
    // "Input/output error" isn't one.
    if s.starts_with('/') || s.contains("：/") || s.starts_with("写入失败") { e } else { io::Error::new(e.kind(), format!("{}：{s}", p.display())) }
}

/// Which file it is.
fn id(p: &Path) -> Option<(u64, u64)> { p.symlink_metadata().ok().map(|m| (m.dev(), m.ino())) }

/// Removes just what was copied and is still the same. What was changed or added meanwhile stays, and its folder with it.
/// All of it is looked at before anything goes, so that nothing has happened yet if it's cancelled.
/// Says which ones stayed.
fn remove(copied: &[Seen], d: &mut Disk) -> io::Result<Vec<PathBuf>> {
    let p = d.progress();
    let mut kept: HashSet<&Path> = HashSet::new();
    // What was looked inside, and which file that was.
    let mut known: HashMap<&Path, (u64, [(i64, i64); 2])> = HashMap::new();
    for c in copied {
        let Ok(m) = c.path.symlink_metadata() else { continue };
        if c.is(&m, &d.cut).is_some() { continue; }
        // From here on a change shows in its times, whatever clock those are from. With this computer's it was waited for before.
        while c.far && let Some(t) = Duration::from_secs(2).checked_sub(c.at.elapsed()) { p.check()?; std::thread::sleep(t.min(Duration::from_millis(50))); }
        if !c.same_inside(c.far, p, &mut |n| { p.looked.fetch_add(n, Relaxed); })? { kept.insert(&c.path); }
        known.insert(&c.path, (m.ino(), times(&m)));
    }
    for c in copied {
        let r = c.path.symlink_metadata().and_then(|m| {
            if kept.contains(&*c.path) || c.is(&m, &d.cut) == Some(false) { kept.insert(&c.path); return Ok(()); }
            // Another one took its place since, or it only got another number. It's just this one, so that isn't cancelled any more.
            if c.is(&m, &d.cut).is_none() && known.get(&*c.path) != Some(&(m.ino(), times(&m))) && !c.same_inside(c.far, &Progress::default(), &mut |_| ())? { kept.insert(&c.path); return Ok(()); }
            if m.is_dir() { return fs::remove_dir(&c.path); }
            if m.nlink() > 1 { d.cut.insert(c.id); }
            fs::remove_file(&c.path)
        });
        match r {
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => if !kept.iter().any(|k| k.starts_with(&c.path)) { kept.insert(&c.path); },
            // Someone else was faster.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            r => r.map_err(|e| io::Error::new(e.kind(), format!("已复制，但无法删除原文件：{}：{e}", c.path.display())))?,
        }
    }
    Ok(copied.iter().filter(|c| kept.contains(&*c.path)).map(|c| c.path.clone()).collect())
}
const KEPT: &str = "移动时有改动，原文件已保留";
/// Says how much `remove` has to look at, if that takes long enough to be told.
fn weigh<'a>(all: impl Iterator<Item = &'a Seen>, d: &Disk) {
    let n = all.filter(|c| c.path.symlink_metadata().is_ok_and(|m| c.is(&m, &d.cut).is_none())).map(|c| c.size).sum::<u64>();
    d.progress().looked.store(0, Relaxed);
    d.progress().to_look.store(if n >= 16 << 20 { n } else { 0 }, Relaxed);
}
/// Removes the copies, but never of what's no longer there to copy again, and none that was worked on since. From here on
/// their names mean nothing any more, so something else can take them.
fn give_up(copied: &[Seen], d: &mut Disk) {
    for c in copied {
        let Some(made) = &c.made else { continue };
        made.gone.set(true);
        if c.path.symlink_metadata().is_ok_and(|m| m.is_dir() || c.is(&m, &d.cut) != Some(false)) { made.remove(&mut d.spare); }
    }
}

/// Moves to exactly `to`, which mustn't exist, copying if it's on another disk.
pub(crate) fn move_new(from: &Path, to: &Path, p: &Progress) -> io::Result<()> {
    match rename_new(from, to) { Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {} r => return r }
    if exists(to) { return Err(io::ErrorKind::AlreadyExists.into()); }
    let (mut copied, mut d) = (vec![], Disk::quiet(to.parent().unwrap_or(to), p));
    if let Err(e) = copy_tree(from, to, &mut d, &mut copied).and_then(|()| d.flush()) { give_up(&copied, &mut d); return Err(e); }
    weigh(copied.iter(), &d);
    let r = remove(&copied, &mut d);
    p.to_look.store(0, Relaxed);
    match r {
        Ok(v) => match &v[..] { [] => Ok(()), [k] => Err(io::Error::other(format!("{}：{KEPT}", k.display()))), [k, ..] => Err(io::Error::other(format!("{} 等 {} 项：{KEPT}", k.display(), v.len()))) },
        Err(e) => { if e.kind() == io::ErrorKind::Interrupted { give_up(&copied, &mut d); } Err(e) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(p: &Path, s: &str) -> PathBuf { fs::write(p, s).unwrap(); p.to_owned() }
    fn r(p: PathBuf) -> String { fs::read_to_string(p).unwrap() }
    fn names(d: &Path) -> HashSet<PathBuf> { fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().into()).collect() }
    fn seen(p: &Path, to: &Path, d: &mut Disk) -> Seen { Seen::new(p, to, &p.symlink_metadata().unwrap(), d) }

    #[test]
    fn moves_across_file_systems() {
        // /dev/shm and the build folder are different file systems on Linux desktops.
        let (Ok(a), Ok(b)) = (tempfile::tempdir_in("/dev/shm"), tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))) else { return };
        assert_ne!(a.path().metadata().unwrap().dev(), b.path().metadata().unwrap().dev());
        let d = a.path().join("d");
        fs::create_dir(&d).unwrap();
        for i in 0..150 { w(&d.join(format!("{i}")), &"x".repeat(30000)); }
        for n in ["in", "breaks-1"] { fs::create_dir(b.path().join(n)).unwrap(); }
        // One whose disk breaks: it stays, and what isn't safe over there is gone.
        assert!(move_new(&d, &b.path().join("breaks-1/d"), &Progress::default()).is_err());
        assert_eq!((names(&d).len(), names(&b.path().join("breaks-1")).len()), (150, 0));
        let f = w(&a.path().join("f"), "data");
        let p = Progress::default();
        p.cancel.store(true, Relaxed);
        assert!(move_new(&f, &b.path().join("in/f"), &p).is_err() && r(f) == "data" && names(&b.path().join("in")).is_empty());
        move_new(&d, &b.path().join("in/d"), &Progress::default()).unwrap();
        assert!(!d.exists() && names(&b.path().join("in/d")).len() == 150 && r(b.path().join("in/d/7")).len() == 30000);
    }

    #[test]
    fn what_changed_since_it_was_copied_stays() {
        let (Ok(a), Ok(b)) = (tempfile::tempdir_in("/dev/shm"), tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))) else { return };
        let d = a.path().join("d");
        fs::create_dir_all(d.join("in")).unwrap();
        for n in ["same", "saved", "swapped", "gone", "twin", "in/f"] { w(&d.join(n), "old"); }
        fs::hard_link(d.join("twin"), d.join("twin 2")).unwrap();
        for n in ["link", "link 2"] { std::os::unix::fs::symlink("x", d.join(n)).unwrap(); }
        let p = Progress::default();
        let (mut disk, mut copied) = (Disk::quiet(b.path(), &p), vec![]);
        copy_tree(&d, &b.path().join("d"), &mut disk, &mut copied).unwrap();
        disk.flush().unwrap();
        // As long as before and with the time it had.
        let t = d.join("saved").metadata().unwrap().modified().unwrap();
        w(&d.join("saved"), "new");
        File::options().write(true).open(d.join("saved")).unwrap().set_times(fs::FileTimes::new().set_modified(t)).unwrap();
        // How editors save.
        w(&d.join(".part"), "new"); fs::rename(d.join(".part"), d.join("swapped")).unwrap();
        fs::remove_file(d.join("gone")).unwrap();
        fs::remove_file(d.join("link 2")).unwrap(); std::os::unix::fs::symlink("y", d.join("link 2")).unwrap();
        w(&d.join("in/added"), "new");
        assert_eq!(remove(&copied, &mut disk).unwrap().len(), 4);
        assert_eq!(names(&d), ["saved", "swapped", "link 2", "in"].map(PathBuf::from).into());
        assert_eq!(names(&d.join("in")), ["added".into()].into());
        // The two names of one file both went, though losing one changes the other.
        assert!(b.path().join("d/twin").exists() && b.path().join("d/twin 2").exists());
        // Where the times say too little, what's in it does, be it the first version or a link.
        let (v, copy) = (d.join("saved"), b.path().join("d/saved"));
        for (new, same) in [("old", true), ("new", false)] {
            w(&v, new);
            let m = v.symlink_metadata().unwrap();
            assert_eq!(Seen { vague: true, ..seen(&v, &copy, &mut disk) }.same_inside(true, &p, &mut |_| ()).unwrap(), same);
            // FAT forgets when a file last changed in any other way.
            let s = seen(&v, &copy, &mut disk);
            let late = Seen { loose: true, times: [times(&m)[1], (1, 0)], ..s };
            assert_eq!(late.is(&m, &disk.cut), if times(&m)[0] == times(&m)[1] { None } else { Some(false) });
        }
        let l = d.join("link 2");
        assert!(!Seen { vague: true, ..seen(&l, &b.path().join("d/link 2"), &mut disk) }.same_inside(true, &p, &mut |_| ()).unwrap());
        assert_eq!(Seen { torn: true, ..seen(&v, &copy, &mut disk) }.is(&v.symlink_metadata().unwrap(), &disk.cut), Some(false));
        // Replaced while it's open.
        let (f, m, calm) = open(&v).unwrap();
        assert!(calm && same(&v, &m) && f.metadata().unwrap().len() == 3);
        w(&d.join(".part"), "neu"); fs::rename(d.join(".part"), &v).unwrap();
        assert!(!same(&v, &m));
        // One that's another file system's by now isn't it either.
        let f = seen(&d.join("saved"), b.path(), &mut disk);
        assert_eq!(Seen { id: (f.id.0 + 1, f.id.1), ..f }.is(&d.join("saved").symlink_metadata().unwrap(), &disk.cut), Some(false));
    }
}
