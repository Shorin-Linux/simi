//! Getting files onto the disk itself. `write` only fills memory, and the disk gets it whenever it can: a slow stick
//! would still be busy minutes after everything is "copied", and what goes wrong then is told to nobody who doesn't ask.

use qingqi::lang::{about, tr};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, OwnedFd, IntoRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

use super::moves::{Progress, times};

const MB: u64 = 1 << 20;
/// How much may be on its way to the disk, in what it writes in about half a second. Waiting for that can't be broken off.
const ROOM: (u64, u64) = (2 * MB, 64 * MB);
/// What making a file costs besides its bytes, roughly.
const FILE: u64 = 64 << 10;
/// Files from this size on are out of the memory again once they're written.
const LARGE: u64 = 256 * MB;
/// As if this much had been written.
const ALL: u64 = 2048 * MB;
const FUSE: u32 = 0x6573_5546;
/// These give the numbers of files out anew: what programs serve, FAT, exFAT and SMB.
const LOOSE: [u32; 6] = [FUSE, 0x4d44, 0x2011_bab0, 0xff53_4d42, 0xfe53_4d42, 0x517b];
/// NFS, SMB in its three kinds, Plan 9, Ceph, AFS and Coda.
const NET: [u32; 8] = [0x6969, 0xff53_4d42, 0xfe53_4d42, 0x517b, 0x0102_1997, 0x00c3_6400, 0x5346_414f, 0x7375_7245];
/// These get over a power cut, whatever they were doing.
const SOUND: [&str; 12] = ["ext3", "ext4", "btrfs", "xfs", "f2fs", "jfs", "bcachefs", "zfs", "nilfs2", "overlay", "tmpfs", "ramfs"];
/// Nothing waits longer than this to be sent.
const WHILE: Duration = Duration::from_millis(500);

/// Something made here. A name can mean another file by the time it's to go again: an old one that was put back, or one that
/// someone else gave that name.
pub(crate) struct Made {
    from: PathBuf, to: PathBuf, kind: fs::FileType, id: (u64, u64), len: u64, times: [(i64, i64); 2],
    /// Its number or its times may not tell it from another one.
    loose: bool,
    vague: bool,
    /// Something else had its name before it was even finished.
    other: bool,
    /// The folder it's in, if that's watched.
    place: Option<(Rc<Watch>, i32, (u64, u64))>,
    /// Given up already. Whatever has its name isn't looked at any more.
    pub gone: Cell<bool>,
}
impl Made {
    /// Whether it's still that one, as it was made. None if only a look inside can tell.
    fn is(&self) -> Option<bool> {
        let Ok(m) = self.to.symlink_metadata() else { return Some(false) };
        if m.file_type() != self.kind { return Some(false); }
        let same = (m.dev(), m.ino()) == self.id;
        if self.kind.is_dir() { return Some(same || self.loose); }
        if self.other || m.len() != self.len || !same && !self.loose { return Some(false); }
        let heard = match &self.place {
            Some((_, _, id)) if !self.to.parent().and_then(|d| d.metadata().ok()).is_some_and(|m| (m.dev(), m.ino()) == *id) => return Some(false),
            Some((w, wd, _)) => w.touched(*wd, &self.to),
            None => None,
        };
        if heard == Some(true) { return Some(false); }
        let known = if self.loose { self.place.is_some() && heard.is_none() && times(&m)[0] == self.times[0] } else { times(&m) == self.times };
        if known && !self.vague { Some(true) } else if self.loose || known { None } else { Some(false) }
    }
    /// Removes it, but only if it's that one, or no different from the original. It's read for up to `spare` to find out.
    pub fn remove(&self, spare: &mut Duration) {
        if self.kind.is_dir() { if self.is() == Some(true) { fs::remove_dir(&self.to).ok(); } return; }
        if self.is().unwrap_or_else(|| { let t = Instant::now(); let r = self.like(t + *spare).unwrap_or(false); *spare = spare.saturating_sub(t.elapsed()); r }) { fs::remove_file(&self.to).ok(); }
    }
    fn like(&self, until: Instant) -> io::Result<bool> {
        if self.kind.is_symlink() { return Ok(fs::read_link(&self.from)? == fs::read_link(&self.to)?); }
        let (mut a, mut b) = (File::open(&self.from)?, File::open(&self.to)?);
        let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
        let mut left = self.len;
        while left > 0 {
            if Instant::now() >= until { return Ok(false); }
            let n = left.min(x.len() as u64) as usize;
            a.read_exact(&mut x[..n])?; b.read_exact(&mut y[..n])?;
            if x[..n] != y[..n] { return Ok(false); }
            left -= n as u64;
        }
        Ok(a.read(&mut x)? == 0)
    }
}

/// What was heard: another file may have the name, it was written to, or it was opened.
const OTHER: u8 = 1;
const CHANGED: u8 = 2;
const OPENED: u8 = 4;
/// Hears what happens to files in the folders something is made in. FAT keeps a single time for each, in steps of two seconds,
/// and anyone can set that, so nothing else tells for certain whether a file is still as it was made.
struct Watch { fd: OwnedFd, dirs: RefCell<HashMap<PathBuf, Option<(i32, (u64, u64))>>>, /** By the name in small letters. */ heard: RefCell<HashMap<(i32, String), u8>>, deaf: Cell<bool> }
impl Watch {
    fn new() -> Option<Rc<Self>> { Some(Rc::new(Watch { fd: inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok()?, dirs: RefCell::default(), heard: RefCell::default(), deaf: Cell::new(false) })) }
    fn dir(&self, d: &Path) -> Option<(i32, (u64, u64))> {
        let mut dirs = self.dirs.borrow_mut();
        if let Some(r) = dirs.get(d) { return *r; }
        let f = WatchFlags::OPEN | WatchFlags::MODIFY | WatchFlags::ATTRIB | WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE | WatchFlags::ONLYDIR;
        // Each one takes a little of the kernel's memory.
        let r = if dirs.len() < 20_000 { inotify::add_watch(&self.fd, d, f).ok().and_then(|wd| Some((wd, d.metadata().ok().map(|m| (m.dev(), m.ino()))?))) } else { None };
        dirs.insert(d.to_owned(), r);
        r
    }
    fn name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().to_lowercase() }
    fn hear(&self) {
        let mut buf = [MaybeUninit::uninit(); 8192];
        let mut r = inotify::Reader::new(&self.fd, &mut buf);
        let mut heard = self.heard.borrow_mut();
        loop {
            let e = match r.next() { Ok(e) => e, Err(rustix::io::Errno::INTR) => continue, Err(_) => break };
            let f = e.events();
            if f.intersects(ReadFlags::QUEUE_OVERFLOW | ReadFlags::UNMOUNT) { self.deaf.set(true); }
            let Some(n) = e.file_name() else { continue };
            let n = n.to_string_lossy().to_lowercase();
            // It may be the short name of any of them.
            let n = if n.contains('~') { "~".into() } else { n };
            *heard.entry((e.wd(), n)).or_default() |= if f.intersects(ReadFlags::CREATE | ReadFlags::DELETE | ReadFlags::MOVED_FROM | ReadFlags::MOVED_TO) { OTHER } else if f.contains(ReadFlags::OPEN) { OPENED } else { CHANGED };
        }
    }
    /// It was only just made. What was heard of its name before is about others.
    fn born(&self, wd: i32, p: &Path) { self.hear(); self.heard.borrow_mut().remove(&(wd, Self::name(p))); }
    /// It's finished. Whether another one may have taken its name since, or someone else had it open and could have written to it.
    fn done(&self, wd: i32, p: &Path) -> (bool, bool) {
        self.hear();
        let mut h = self.heard.borrow_mut();
        let b = h.remove(&(wd, Self::name(p))).unwrap_or(0);
        (b & OTHER != 0, b & OPENED != 0 || self.deaf.get() || h.contains_key(&(wd, "~".into())))
    }
    /// Whether another file may have its name, or only something was done to it. None if nothing was.
    fn touched(&self, wd: i32, p: &Path) -> Option<bool> {
        self.hear();
        let h = self.heard.borrow();
        match h.get(&(wd, Self::name(p))).map_or(0, |b| b & !OPENED) { 0 => (self.deaf.get() || h.contains_key(&(wd, "~".into()))).then_some(false), b => Some(b & OTHER != 0) }
    }
}

/// What's made sure of together.
#[derive(Default)]
struct Batch { cost: u64, bytes: u64, made: Vec<Rc<Made>>, since: Option<Instant>, /** Whether it has more than files that share their data. */ filled: bool }

/// A place files are written to, and what isn't known to be on its disk yet.
pub(crate) struct Disk<'a> {
    p: &'a Progress,
    /// Whether `p` hears how far it is.
    counts: bool,
    /// The folder, open since before anything was written: the kernel tells of an error once for each time a file is opened.
    top: Option<File>,
    /// Served by a program. What it was given it may still hold back, so it has to be asked.
    fuse: bool,
    /// Over the network and the like: only asking for each file on its own tells anything.
    each: bool,
    room: u64,
    /// What's there so far. Sticks take the first bit fast and get slow then, so how much may be on its way only grows with this.
    there: u64,
    /// How much `cost` is saved up before the disk is made to write it. Asking for every small file takes ages on a stick.
    limit: u64,
    now: Batch,
    /// The one before, on its way to the disk while the next is filled.
    before: Option<(Batch, Answer, Instant)>,
    cloned: bool,
    /// The originals go once their copies are there, so nothing may count as there that would be gone after a power cut.
    moves: bool,
    /// FAT and others without a journal: a folder that grows as the power goes can become unreadable with all that was in it.
    /// So nothing there is safe before the last thing is.
    pub frail: bool,
    /// How many batches were sent, and how many are there.
    pub sent: u32,
    pub safe: u32,
    /// The disk failed once. It says so only once too, so nothing from then on can be believed.
    pub lost: bool,
    /// There's no more room.
    pub full: bool,
    /// Files that lost one of their names here, which changes the others' times.
    pub cut: HashSet<(u64, u64)>,
    /// Which file systems number their files anew whenever they like, and which have another computer's or program's clock.
    ways: HashMap<u64, (bool, bool)>,
    /// How many originals are kept open.
    pub open: usize,
    /// Sums up what's read of the original.
    pub sum: Option<DefaultHasher>,
    /// How much may still be read to find out whether something is what was made.
    pub spare: Duration,
    /// Only for places where only this computer writes.
    watch: Option<Rc<Watch>>,
    until: Option<Instant>,
    buf: Vec<u8>,
}

/// What kind of file system `f` is on, and what that is on. By the mount's number, as btrfs gives files other ones than its mounts.
fn mounted(f: &File) -> Option<(String, String)> {
    let i = fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).ok()?;
    mount(&fs::read_to_string("/proc/self/mountinfo").ok()?, i.lines().find_map(|l| l.strip_prefix("mnt_id:"))?.trim())
}
fn mount(all: &str, id: &str) -> Option<(String, String)> {
    let mut w = all.lines().find(|l| l.split(' ').next() == Some(id))?.split_once(" - ")?.1.split(' ');
    Some((w.next()?.into(), w.next()?.into()))
}
/// Whether that's a solid disk inside the computer, which has written anything at once.
fn quick(source: &str) -> bool {
    fn all(d: &Path) -> bool {
        let below: Vec<PathBuf> = fs::read_dir(d.join("slaves")).into_iter().flatten().flatten().filter_map(|e| e.path().canonicalize().ok()).collect();
        if !below.is_empty() { return below.iter().all(|d| all(d)); }
        let own = |d: &Path| fs::read_to_string(d.join("queue/rotational")).is_ok_and(|s| s.trim() == "0");
        let inside = d.iter().filter_map(|c| c.to_str()).any(|c| c.starts_with("nvme") || c.starts_with("ata"));
        inside && (own(d) || d.parent().is_some_and(own))
    }
    Path::new(source).canonicalize().ok().and_then(|d| Path::new("/sys/class/block").join(d.file_name()?).canonicalize().ok()).is_some_and(|d| all(&d))
}

/// Whether nothing says when files are really there: these take them in and send them later, or all at once at the end.
fn blind(kind: &str, dir: &Path) -> bool {
    const TELL: [&str; 7] = ["smb-share", "sftp", "mtp", "nfs", "ftp", "ftps", "afp-volume"];
    match kind {
        "fuse.rclone" => true,
        "fuse.gvfsd-fuse" => dir.iter().find_map(|c| c.to_str()?.split_once(':')).is_some_and(|(k, _)| !TELL.contains(&k)),
        _ => false,
    }
}

/// Nobody knows which file it was about.
fn whose(e: io::Error) -> io::Error { if e.kind() == io::ErrorKind::Interrupted { e } else { io::Error::new(e.kind(), about(super::UNWRITTEN, e)) } }

/// Some can't be asked at all, which is no failure.
fn told(r: i32) -> io::Result<()> {
    if r == 0 { return Ok(()); }
    let e = io::Error::last_os_error();
    if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)) { Ok(()) } else { Err(e) }
}
// SAFETY: all of these are system calls on a file that's open.
fn sync(f: &File) -> io::Result<()> { loop { match told(unsafe { libc::fdatasync(f.as_raw_fd()) }) { Err(e) if e.kind() == io::ErrorKind::Interrupted => {} r => return r } } }
fn range(f: &File, at: u64, n: u64, how: u32) -> io::Result<()> { told(unsafe { libc::sync_file_range(f.as_raw_fd(), at as i64, n as i64, how) }) }
fn close(f: File) -> io::Result<()> { match told(unsafe { libc::close(f.into_raw_fd()) }) { Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(()), r => r } }

type Answer = Receiver<io::Result<()>>;
/// Has a thread ask, since the answer may take its time.
fn ask(f: &File, how: fn(&File) -> i32) -> io::Result<Answer> {
    let (f, (tx, rx)) = (f.try_clone()?, mpsc::channel());
    std::thread::spawn(move || tx.send(told(how(&f))));
    Ok(rx)
}
/// Waits for the answer, but not much longer once the job is cancelled.
fn hear(rx: &Answer, p: &Progress, until: &mut Option<Instant>, long: u64) -> io::Result<()> {
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(r) => return r,
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other(tr("Couldn't confirm that it was written to the disk", "无法确认已写入磁盘"))),
            Err(RecvTimeoutError::Timeout) => if p.cancel.load(Relaxed) && *until.get_or_insert_with(|| Instant::now() + Duration::from_millis(long)) <= Instant::now() { return p.check(); }
        }
    }
}
/// Some leave it at having handed everything over: FAT only has the disk empty its own memory for a file or folder that's
/// asked for by itself. One that has turned read-only over an error says yes to anything.
fn all(f: &File) -> i32 {
    let fail = |e| { unsafe { *libc::__errno_location() = e; } -1 };
    if unsafe { libc::syncfs(f.as_raw_fd()) } != 0 { return -1; }
    if let Err(e) = told(unsafe { libc::fsync(f.as_raw_fd()) }) { return fail(e.raw_os_error().unwrap_or(libc::EIO)); }
    if rustix::fs::fstatvfs(f).is_ok_and(|s| s.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY)) { return fail(libc::EROFS); }
    0
}
#[cfg(not(test))]
use all as whole;
#[cfg(test)]
fn whole(f: &File) -> i32 {
    // Stands for a disk that breaks: the name of its folder says at which batch. Or for one that's slow.
    let p = fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())).unwrap_or_default();
    if p.ends_with("slow") { std::thread::sleep(Duration::from_secs(2)); }
    let n = p.file_name().and_then(|n| n.to_str()?.strip_prefix("breaks-")?.parse::<usize>().ok());
    static SEEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);
    if let Some(n) = n { let mut s = SEEN.lock().unwrap(); s.push(p.clone()); if s.iter().filter(|x| **x == p).count() == n { unsafe { *libc::__errno_location() = libc::EIO; } return -1; } }
    all(f)
}

impl<'a> Disk<'a> {
    /// For moving, on the side of a job.
    pub fn quiet(dir: &Path, p: &'a Progress) -> Self { Self::with(dir, p, false).moving(true) }
    pub fn moving(mut self, yes: bool) -> Self { self.moves = yes; self }
    fn with(dir: &Path, p: &'a Progress, counts: bool) -> Self {
        let top = File::open(dir).ok();
        let magic = top.as_ref().and_then(|f| rustix::fs::fstatfs(f).ok()).map_or(0, |s| s.f_type as u32);
        let fuse = magic == FUSE;
        let mut each = top.is_none() || fuse || NET.contains(&magic);
        let (kind, source) = top.as_ref().and_then(mounted).unwrap_or_default();
        // On a disk of its own, which the kernel knows.
        if kind == "fuseblk" { each = false; }
        let (dark, quick) = (blind(&kind, dir), !each && quick(&source) && !(cfg!(test) && (dir.to_string_lossy().contains("breaks-") || dir.ends_with("slow"))));
        let frail = !each && !SOUND.contains(&kind.as_str());
        if counts { p.blind.store(dark, Relaxed); }
        Disk { p, counts, top, fuse, each, room: if quick { ROOM.1 } else { ROOM.0 }, there: if quick { ALL } else { 0 }, limit: if quick { ROOM.1 } else { ROOM.0 }, now: Batch::default(), before: None, cloned: false, moves: false, frail, sent: 0, safe: 0, lost: false, full: false, cut: HashSet::new(), ways: HashMap::new(), open: 0, sum: None, spare: Duration::from_secs(3), watch: if each { None } else { Watch::new() }, until: None, buf: vec![] }
    }

    pub fn check(&self) -> io::Result<()> { self.p.check() }
    pub fn progress(&self) -> &'a Progress { self.p }
    fn count(&self, n: u64) { if self.counts { self.p.done.fetch_add(n, Relaxed); } }
    fn add(&mut self, cost: u64, to: Option<Rc<Made>>) {
        self.now.cost += cost;
        self.now.since.get_or_insert_with(Instant::now);
        self.now.made.extend(to);
    }
    /// As if `dir` were on FAT, for tests.
    #[cfg(test)]
    pub fn like_fat(mut self, dir: &Path) -> Self { self.ways.insert(dir.metadata().unwrap().dev(), (true, false)); self }
    /// For a folder that was just made. There may have been another one before.
    pub fn enter(&self, dir: &Path) { if let Some(w) = &self.watch { w.dirs.borrow_mut().remove(dir); w.dir(dir); } }
    /// Has to come before anything is made in `dir`.
    pub fn watch(&self, dir: Option<&Path>) { if let (Some(w), Some(d)) = (&self.watch, dir) { w.dir(d); } }
    /// Right after that.
    pub fn born(&self, to: &Path) { if let Some(w) = &self.watch && let Some((wd, _)) = to.parent().and_then(|d| w.dir(d)) { w.born(wd, to); } }
    /// What `to` is now that it's made. `m` is about the open file, if it's one.
    pub fn mark(&mut self, from: &Path, to: &Path, m: &fs::Metadata) -> Rc<Made> {
        let t = times(m);
        // Whole seconds, and it could have been changed in the same ones.
        let vague = t[0].1 == 0 && t[1].1 == 0 && t[0].0.abs_diff(t[1].0) <= 2;
        let place = self.watch.as_ref().filter(|_| !m.is_dir()).and_then(|w| { let (wd, id) = w.dir(to.parent()?)?; Some((w.clone(), wd, id)) });
        let (mut other, open) = place.as_ref().map_or((false, false), |(w, wd, _)| w.done(*wd, to));
        // As long as it's open its number is its own.
        other |= !self.each && !to.symlink_metadata().is_ok_and(|n| (n.dev(), n.ino()) == (m.dev(), m.ino()));
        let loose = self.ways(m, to).0;
        // FAT's times move in steps of two seconds, and not everything that's written through the memory is heard of.
        let young = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).is_ok_and(|n| t[0].0 + 4 > n.as_secs() as i64);
        let vague = open || if loose && place.is_some() { young } else { vague };
        Rc::new(Made { place, other, from: from.to_owned(), to: to.to_owned(), kind: m.file_type(), id: (m.dev(), m.ino()), len: m.len(), times: t, loose, vague, gone: Cell::new(false) })
    }
    /// A folder was made, or a link, which has to go again if it's lost.
    pub fn made(&mut self, link: Option<Rc<Made>>) { self.add(FILE, link); }
    /// Shares its data with the original, which is there already. That's enough for a copy, but the disk may forget the new
    /// name and still remember that the old one was removed: btrfs does when someone syncs only the old one's folder.
    pub fn cloned(&mut self, f: &File, from: &Path, to: &Path, n: u64) -> io::Result<Rc<Made>> {
        self.cloned = true;
        if self.moves && self.each { let r = sync(f); self.target(r)?; }
        let made = self.mark(from, to, &f.metadata()?);
        if self.moves { self.add(FILE, Some(made.clone())); }
        self.count(n);
        Ok(made)
    }
    /// Whether the numbers of files on `m`'s file system can't be told by, unless they're open: FAT and what programs serve
    /// give them out anew, SMB may. And whether it's served from elsewhere, with a clock of its own.
    pub fn ways(&mut self, m: &fs::Metadata, p: &Path) -> (bool, bool) {
        *self.ways.entry(m.dev()).or_insert_with(|| {
            let kind = rustix::fs::statfs(if m.is_symlink() { p.parent().unwrap_or(p) } else { p }).map_or(0, |s| s.f_type as u32);
            (LOOSE.contains(&kind), kind == 0 || kind == FUSE || NET.contains(&kind))
        })
    }
    pub fn moves(&self) -> bool { self.moves }



    /// Looks at what the disk said to something new on it. A bad name or a file too big for it is only that one's trouble,
    /// and where every file is asked for on its own so is anything else, unless the whole place is gone.
    pub fn target<T>(&mut self, r: io::Result<T>) -> io::Result<T> {
        const GONE: [i32; 9] = [libc::EROFS, libc::ENODEV, libc::ENXIO, libc::ENOMEDIUM, libc::ENOTCONN, libc::ESHUTDOWN, libc::ETIMEDOUT, libc::EHOSTDOWN, libc::EHOSTUNREACH];
        const OWN: [i32; 16] = [libc::EEXIST, libc::ENOENT, libc::EINVAL, libc::EACCES, libc::EPERM, libc::ENAMETOOLONG, libc::EFBIG, libc::EILSEQ, libc::ENOTDIR, libc::ELOOP, libc::EOPNOTSUPP, libc::EMFILE, libc::ENFILE, libc::EMLINK, libc::ENOSYS, libc::ENOTTY];
        r.map_err(|e| {
            match e.raw_os_error() {
                Some(libc::ENOSPC | libc::EDQUOT) => self.full = true,
                Some(n) if OWN.contains(&n) || self.each && !GONE.contains(&n) => {}
                None if self.each => {}
                _ if e.kind() == io::ErrorKind::Interrupted => {}
                _ => self.lose(),
            }
            e
        })
    }

    /// Fills the new file `to`, and counts what's on the disk of it. `last` sets what else there is to a file.
    pub fn write(&mut self, src: &mut File, dst: File, (from, to): (&Path, &Path), len: u64, last: impl FnOnce(&File)) -> io::Result<Rc<Made>> {
        self.buf.resize(MB as usize, 0);
        // Written, on its way, and there.
        let (mut at, mut sent, mut sure) = (0, 0, 0);
        let mut unread = false;
        let r = std::thread::scope(|s| -> io::Result<()> {
            let mut other: Option<(mpsc::Sender<u64>, Receiver<io::Result<(u64, f64)>>)> = None;
            loop {
                self.p.check()?;
                let n = match src.read(&mut self.buf) { Ok(n) => n, Err(e) if e.kind() == io::ErrorKind::Interrupted => continue, Err(e) => { unread = true; return Err(e); } };
                if n == 0 { break; }
                if let Some(h) = &mut self.sum { h.write(&self.buf[..n]); }
                (&dst).write_all(&self.buf[..n])?;
                at += n as u64;
                if at - sent < (self.room / 4).max(MB) { continue; }
                let (tx, rx) = other.get_or_insert_with(|| {
                    let ((tx, todo), (say, rx)) = (mpsc::channel(), mpsc::channel());
                    let (dst, p, fuse) = (&dst, self.p, self.fuse);
                    s.spawn(move || follow(dst, p, fuse, len >= LARGE, &todo, &say));
                    (tx, rx)
                });
                tx.send(at - sent).ok();
                sent = at;
                while let Some(r) = if at - sure >= self.room { rx.recv().ok() } else { rx.try_recv().ok() } {
                    let (n, speed) = r?;
                    sure += n;
                    if self.counts { self.p.done.fetch_add(n, Relaxed); }
                    self.there += n;
                    self.room = ((self.room as f64 + speed * 0.5) / 2.0).clamp(ROOM.0 as f64, (self.there / 6).clamp(ROOM.0, ROOM.1) as f64) as u64;
                }
            }
            if let Some((tx, rx)) = other { drop(tx); for r in rx { let (n, _) = r?; sure += n; self.count(n); } }
            self.p.check()
        });
        if unread { r?; unreachable!(); }
        self.target(r)?;
        last(&dst);
        let own = dst.metadata();
        let mut own = self.target(own)?;
        let rest = at - sure;
        if self.each {
            // Some only send it when it's closed.
            let r = sync(&dst).and_then(|()| close(dst)).and_then(|()| if self.fuse && to.symlink_metadata()?.len() < at { Err(io::Error::other(tr("It wasn't written completely", "没有完整写入"))) } else { Ok(()) });
            self.target(r)?;
            self.count(rest);
            // Whoever serves it may set its times only now.
            if let Ok(m) = to.symlink_metadata() && (m.dev(), m.ino(), m.len()) == (own.dev(), own.ino(), own.len()) { own = m; }
            return Ok(self.mark(from, to, &own));
        }
        if sure > 0 { let r = sync(&dst); self.target(r)?; self.count(rest); } else { self.now.bytes += at; self.now.cost += at; }
        self.now.filled = true;
        let made = self.mark(from, to, &own);
        self.add(FILE, Some(made.clone()));
        Ok(made)
    }

    /// Sends off what's saved up once that's enough, after the last batch is there.
    pub fn step(&mut self) -> io::Result<()> {
        let late = self.before.is_none() && self.now.since.is_some_and(|t| t.elapsed() >= WHILE);
        if let Some((_, rx, _)) = &self.before { match rx.try_recv() { Err(TryRecvError::Empty) => {} r => self.arrived(r.unwrap_or_else(|_| Err(io::Error::other(tr("Couldn't confirm that it was written to the disk", "无法确认已写入磁盘")))))? } }
        if self.each || late || self.now.cost >= self.limit || self.now.bytes >= (self.there / 6).clamp(ROOM.0, ROOM.1) { self.send()?; }
        Ok(())
    }
    /// Makes sure everything so far is on the disk. The files that aren't get removed.
    pub fn flush(&mut self) -> io::Result<()> { self.send()?; self.wait() }

    fn send(&mut self) -> io::Result<()> {
        self.wait()?;
        let b = std::mem::take(&mut self.now);
        self.sent += 1;
        // Folders and links beside files that share their data are as safe as those.
        if self.each || b.cost == 0 || !self.moves && self.cloned && !b.filled { self.safe += 1; return Ok(()); }
        match self.top.as_ref().map(|f| ask(f, whole)) {
            Some(Ok(rx)) => { self.before = Some((b, rx, Instant::now())); Ok(()) }
            r => { self.now = b; self.lose(); Err(whose(r.and_then(Result::err).unwrap_or(io::ErrorKind::NotFound.into()))) }
        }
    }
    fn wait(&mut self) -> io::Result<()> {
        let Some((_, rx, _)) = &self.before else { return Ok(()) };
        // Nothing at all is moved yet where it's all done at the end, which is worth a moment.
        let r = hear(rx, self.p, &mut self.until, if self.moves && self.frail { 5000 } else { 500 });
        self.arrived(r)
    }
    fn arrived(&mut self, r: io::Result<()>) -> io::Result<()> {
        let Some((b, _, t)) = self.before.take() else { return Ok(()) };
        if let Err(e) = r { self.now.made.extend(b.made); self.lose(); return Err(whose(e)); }
        self.count(b.bytes);
        self.safe += 1;
        let fits = b.cost as f64 * 2.0 / t.elapsed().as_secs_f64().max(1e-6);
        self.there += b.cost;
        self.limit = fits.clamp(ROOM.0 as f64, (self.there / 16).clamp(ROOM.0, 512 * MB) as f64) as u64;
        Ok(())
    }
    /// What isn't known to be there goes, unless the original is gone, and nothing after it is believed.
    fn lose(&mut self) {
        self.lost = true;
        for b in self.before.take().map(|b| b.0).into_iter().chain([std::mem::take(&mut self.now)]) { for f in b.made { if !f.gone.get() && f.from.symlink_metadata().is_ok() { f.remove(&mut self.spare); } } }
    }
}

/// Sends a growing file to the disk piece by piece, and says for each when it's there and how many bytes a second that made.
fn follow(f: &File, p: &Progress, fuse: bool, large: bool, todo: &Receiver<u64>, say: &mpsc::Sender<io::Result<(u64, f64)>>) {
    const START: u32 = libc::SYNC_FILE_RANGE_WRITE;
    const WAIT: u32 = libc::SYNC_FILE_RANGE_WAIT_BEFORE | libc::SYNC_FILE_RANGE_WRITE | libc::SYNC_FILE_RANGE_WAIT_AFTER;
    let (mut way, mut end, mut sure, mut t) = (VecDeque::new(), 0, 0, Instant::now());
    while !p.cancel.load(Relaxed) {
        let next = if way.is_empty() { t = Instant::now(); todo.recv().ok() } else { todo.try_recv().ok() };
        let r = if let Some(n) = next {
            way.push_back(n);
            end += n;
            if fuse { continue; }
            range(f, end - n, n, START).map(|()| None)
        } else {
            let Some(n) = (if fuse { way.drain(..).reduce(|a, b| a + b) } else { way.pop_front() }) else { return };
            let r = if fuse { sync(f) } else { range(f, sure, n, WAIT) };
            if large && !fuse { unsafe { libc::posix_fadvise(f.as_raw_fd(), sure as i64, n as i64, libc::POSIX_FADV_DONTNEED); } }
            sure += n;
            let s = t.elapsed().as_secs_f64().max(1e-6);
            t = Instant::now();
            r.map(|()| Some((n, n as f64 / s)))
        };
        match r { Ok(None) => {} Ok(Some(x)) => if say.send(Ok(x)).is_err() { return; }, Err(e) => { say.send(Err(e)).ok(); return; } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_refusal_does_not_end_it_all() {
        let p = Progress::default();
        let after = |each: bool, n: i32| { let mut d = Disk::quiet(Path::new("/dev/shm"), &p); d.each = each; assert!(d.target::<()>(Err(io::Error::from_raw_os_error(n))).is_err()); (d.lost, d.full) };
        for each in [false, true] {
            for n in [libc::ENOSYS, libc::EPERM, libc::EOPNOTSUPP, libc::EFBIG, libc::ENAMETOOLONG] { assert_eq!(after(each, n), (false, false), "{n}"); }
            assert_eq!((after(each, libc::ENOSPC), after(each, libc::EROFS), after(each, libc::EIO)), ((false, true), (true, false), (!each, false)));
        }
    }

    #[test]
    fn places_that_cannot_tell() {
        let m = "36 35 98:0 / /a rw - ext4 /dev/x rw\n40 35 0:52 / /run/user/1/gvfs rw,nosuid - fuse.gvfsd-fuse gvfsd-fuse rw\n41 35 0:53 / /m rw shared:3 - fuseblk /dev/y rw";
        let kind = |id: &str| mount(m, id).map(|m| m.0);
        assert_eq!((kind("40").as_deref(), kind("41").as_deref(), kind("4")), (Some("fuse.gvfsd-fuse"), Some("fuseblk"), None));
        assert!(mounted(&File::open("/proc").unwrap()).is_some_and(|m| m.0 == "proc") && !quick("tmpfs"));
        let g = |d: &str| blind("fuse.gvfsd-fuse", &Path::new("/run/user/1/gvfs").join(d));
        assert!(!g("smb-share:server=a,share=b/x") && !g("mtp:host=x/y") && g("dav:host=a/x") && g("google-drive:host=a/x"));
        assert!(blind("fuse.rclone", Path::new("/m")) && !blind("fuse.sshfs", Path::new("/m")));
    }
}
