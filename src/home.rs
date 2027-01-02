//! AppImages in the user's own folders: put there, replaced, and taken away again. Nothing here needs root.
//!
//! The programs go to `~/AppImages`, where their user and other tools have some too. Every one that's installed has a note in `~/.local/share/simi`:
//! where its file is and what that was like, and the same for its menu entry and its icon, which are where every desktop looks for them.
//! What isn't in a note, or isn't as it says, is somebody else's and stays.
//!
//! Everything is prepared beside its place first, so only renames are left. Then the note gets both, what's to come and what was there before.
//! Whoever finds it like that finishes it, or if the file never got to its place, forgets about it. The downloaded file goes last.

use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use qingqi::{data_dir, data_dirs};

use crate::entry::{self, Wanted};
use crate::image::{self, Image};
use crate::install::{Stamp, stamp};
use qingqi::pictures::{Got, Lib, Want, call};

/// The folder for the programs, in the user's own, unless the settings name another.
const PLACE: &str = "AppImages";
pub const KEY: &str = "appimages";
pub fn place() -> PathBuf {
    let s = fs::read_to_string(qingqi::config_dir().join("simi/config")).unwrap_or_default();
    place_of(s.lines().filter_map(|l| l.split_once('=')).find(|l| l.0.trim() == KEY).map_or("", |l| l.1))
}
/// The folder that's meant by what the settings say. What makes no sense is the same as nothing.
pub fn place_of(s: &str) -> PathBuf {
    let s = s.trim();
    let p = s.strip_prefix("~/").map_or(s.into(), |s| qingqi::home().join(s));
    if p.is_absolute() { p } else { qingqi::home().join(PLACE) }
}
/// The other way round, as people write it. Nothing for the folder it is anyway.
pub fn said_of(p: &Path) -> String { if p == qingqi::home().join(PLACE) { String::new() } else { tilde(p) } }
pub fn tilde(p: &Path) -> String { p.strip_prefix(qingqi::home()).ok().filter(|r| !r.as_os_str().is_empty()).map_or_else(|| p.display().to_string(), |r| format!("~/{}", r.display())) }

/// What's the matter with a folder that programs are to be in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Odd { Gone, /** It's something else. */ File, /** Nothing can be written there. */ Shut, /** Nothing in there can be started. */ Still, /** What's in there is thrown away at some time. */ Fleeting, /** Neither the settings nor a menu entry could have that name. */ Name }
pub fn odd(p: &Path) -> Option<Odd> {
    if p.to_str().is_none_or(|s| s.chars().any(char::is_control)) || place_of(&said_of(p)) != p { return Some(Odd::Name); }
    let m = match p.metadata() { Ok(m) => m, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Odd::Gone), Err(_) => return Some(Odd::Shut) };
    if !m.is_dir() { return Some(Odd::File); }
    let real = p.canonicalize().unwrap_or(p.into());
    let fleeting = ["/tmp", "/var/tmp", "/dev", "/run"].iter().map(PathBuf::from).chain([qingqi::home().join(".cache"), data_dir().join("Trash")]).any(|d| real.starts_with(&d) || d.canonicalize().is_ok_and(|d| real.starts_with(d)));
    // Disks that are plugged in are there.
    if fleeting && !real.starts_with("/run/media") || real.components().any(|c| c.as_os_str().as_bytes().starts_with(b".Trash")) || rustix::fs::statfs(&real).is_ok_and(|s| [0x0102_1994, 0x8584_58f6].contains(&(s.f_type as u64 & 0xffff_ffff))) { return Some(Odd::Fleeting); }
    if !is_open(&real) { return Some(Odd::Shut); }
    rustix::fs::statvfs(&real).is_ok_and(|s| s.f_flag.contains(rustix::fs::StatVfsMountFlags::NOEXEC)).then_some(Odd::Still)
}
/// Whether something can be put into a folder.
fn is_open(d: &Path) -> bool { use rustix::fs::{Access, access}; access(d, Access::WRITE_OK | Access::EXEC_OK).is_ok() }

/// Why it can't be done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum No { /** The program is running. */ Running, Space, /** The file isn't what was looked at any more. */ Changed, Stopped, Write, /** There's something else instead of the folder. */ Place, /** Nothing can be written there. */ Shut, /** Nothing in there can be started. */ Still, /** It can't go to the trash. */ Trash }
type R<T> = Result<T, No>;
impl From<std::io::Error> for No { fn from(e: std::io::Error) -> Self { if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { No::Space } else { No::Write } } }

/// One that's installed, by its note.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Kept {
    /** What its note is called. */ id: String, stem: String, name: String, file: String, /** The file's version and what it was like when it got there. It may have renewed itself since. */ version: String, stamp: String,
    /** File names, and what was in them. */ menu: String, menu_sum: String, icon: String, icon_sum: String,
    /** When this version was installed, in seconds. 0 where that's older than this line. */ time: i64,
}
/// What's on the disk: one that's there, or about to be. Then it's also said what was there before, where that one's file goes meanwhile, and the name the new one comes from.
struct Note { now: Kept, half: bool, was: Option<Kept>, old: String, temp: String, /** What the names of its other files on their way end with. */ part: String }

fn shelf() -> PathBuf { data_dir().join("simi") }
fn menus() -> PathBuf { data_dir().join("applications") }
fn icons() -> PathBuf { data_dir().join("icons/hicolor") }
/// What's still on its way there has a name like that.
const OURS: &str = ".simi-";
/// Those that are, each with what tells it from another one that has its name later.
fn begun() -> PathBuf { shelf().join(".begun") }
/// A file keeps this for as long as it's there, whatever's done to it. Not every file system knows when one was made, and some number them anew each time.
fn born(m: &fs::Metadata) -> String { m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or_else(|| format!("#{}", m.ino()), |t| t.as_nanos().to_string()) }
/// Before there's anything in it.
fn begin(p: &Path, m: &fs::Metadata) -> R<()> { let mut f = File::options().append(true).create(true).open(begun())?; f.write_all(format!("{} {}\n", born(m), p.to_str().ok_or(No::Write)?).as_bytes())?; Ok(f.sync_all()?) }
fn note(id: &str) -> PathBuf { shelf().join(format!("{id}.note")) }
/// Only to see whether something was changed.
fn sum(b: &[u8]) -> String { format!("{}-{:016x}", b.len(), b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(*v)).wrapping_mul(0x100_0000_01b3))) }
fn mark(m: &fs::Metadata) -> String { format!("{}-{}-{}", m.len(), m.mtime(), m.mtime_nsec()) }

/// The same of what's at a path. A link is something else than what it leads to.
fn marked(p: &Path) -> Option<String> { p.symlink_metadata().ok().filter(|m| m.is_file()).map(|m| mark(&m)) }

impl Kept {
    fn of(id: &str, s: &str, which: &str) -> Option<Self> {
        let of = |k: &str| s.lines().find_map(|l| l.strip_prefix(which)?.strip_prefix(k)?.strip_prefix(' ')).unwrap_or("").to_owned();
        let k = Kept { id: id.into(), stem: of("stem"), name: of("name"), file: of("file"), version: of("version"), stamp: of("stamp"), menu: of("menu"), menu_sum: of("menu-sum"), icon: of("icon"), icon_sum: of("icon-sum"), time: of("time").parse().unwrap_or(0) };
        // Nothing outside of the folders these belong in.
        let fine = |p: &str, n: usize| p.is_empty() || p.split('/').count() == n && p.split('/').all(|p| !p.is_empty() && !p.starts_with('.'));
        (!k.stem.is_empty() && k.file().is_absolute() && fine(&k.menu, 1) && fine(&k.icon, 3)).then_some(k)
    }
    fn text(&self, which: &str) -> String { [("stem", &self.stem), ("name", &self.name), ("file", &self.file), ("version", &self.version), ("stamp", &self.stamp), ("menu", &self.menu), ("menu-sum", &self.menu_sum), ("icon", &self.icon), ("icon-sum", &self.icon_sum), ("time", &self.time.to_string())].map(|(k, v)| format!("{which}{k} {v}\n")).concat() }
    /// What tells it from all others.
    pub fn id(&self) -> &str { &self.id }
    /// What's started.
    pub fn file(&self) -> PathBuf { PathBuf::from(&self.file) }
    pub fn menu(&self) -> PathBuf { menus().join(&self.menu) }
    pub fn version(&self) -> &str { &self.version }
    /// Whether all of it's there.
    pub fn is_whole(&self) -> bool { self.file().is_file() && self.menu().is_file() }
    fn is_there(&self) -> bool { marked(&self.file()).is_some_and(|m| m == self.stamp) }
    fn is_for(&self, i: &Image, path: &Path) -> bool { is_same((&self.stem, &self.name), (&stem(i, path), &name(i, path))) }
    /// Whether its file is still this program: as it got there, or another version, whoever that is from. From then on it's known as that one.
    pub fn know(&mut self) -> bool {
        if self.is_there() { return true; }
        let f = self.file();
        let (Some(m), Some(i)) = (marked(&f), look(&f)) else { return false };
        if !self.is_for(&i, &f) { return false; }
        (self.stamp, self.version) = (m, i.version);
        true
    }
    fn menu_state(&self) -> State {
        match fs::read(self.menu()) {
            _ if self.menu.is_empty() => State::Gone,
            Err(_) => if self.menu().symlink_metadata().is_ok() { State::Strange } else { State::Gone },
            Ok(b) if sum(&b) == self.menu_sum => State::Own,
            Ok(b) => if entry::is_for(&String::from_utf8_lossy(&b), &self.file) { State::Edited } else { State::Strange },
        }
    }
    /// Whether an entry somewhere starts this file, whoever has made it, or is only told of it.
    pub fn is_started_by(&self, entry: &str) -> Option<bool> { entry::starts(entry, &self.file) }
    /// The names of menu entries that say whose something is, each with what's in it: the one in the program, if that's asked for and still there, and ours. Not what the user has made of it, as that may be anything.
    pub fn entries(&self, all: bool) -> Vec<(String, String)> {
        let file = self.file();
        let own = all.then(|| look(&file)).flatten().filter(|i| self.is_for(i, &file)).map(|i| (format!("{}.desktop", i.stem), i.entry));
        let ours = (self.menu_state() == State::Own).then(|| fs::read_to_string(self.menu()).ok()).flatten().map(|s| (format!("{}.desktop", self.stem), s.replace(TWIN, "")));
        [own, ours, Some((format!("{}.desktop", self.stem), format!("[Desktop Entry]\nName={}\n", self.name)))].into_iter().flatten().collect()
    }
    /// The folder of settings that it has by its own account, if it's made with Electron.
    pub fn settings(&self) -> Option<String> {
        #[cfg(test)]
        return entry::get(&look(&self.file())?.entry, "X-Settings");
        #[cfg(not(test))]
        crate::read::settings(&File::open(self.file()).ok()?)
    }
    /// Folders with its settings or all it has, which it uses if they're beside it.
    pub fn beside(&self) -> Vec<PathBuf> { if self.clone().know() || self.file().symlink_metadata().is_err() { beside(&self.file()).into_iter().filter(|p| is_beside(&self.file(), p)).collect() } else { vec![] } }
    fn has_icon(&self) -> bool { !self.icon.is_empty() && fs::read(icons().join(&self.icon)).is_ok_and(|b| sum(&b) == self.icon_sum) }
}
impl Note {
    fn read(id: &str) -> Option<Self> {
        let s = fs::read_to_string(note(id)).ok()?;
        let of = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')).unwrap_or("").to_owned();
        Some(Note { now: Kept::of(id, &s, "")?, half: of("half") == "1", was: Kept::of(id, &s, "was-"), old: of("old"), temp: of("temp"), part: of("part") })
    }
}
/// A menu entry of ours: gone, as it was written, changed by the user, or somebody else's.
#[derive(PartialEq)]
enum State { Gone, Own, Edited, Strange }
/// What the name in an entry ends with where another program has the same.
const TWIN: &str = " (AppImage)";
fn beside(file: &Path) -> [PathBuf; 2] { [".home", ".config"].map(|e| { let mut p = file.as_os_str().to_owned(); p.push(e); p.into() }) }
/// Whether that's one of those, of this user's own.
pub fn is_beside(file: &Path, p: &Path) -> bool {
    // SAFETY: only asks.
    beside(file).iter().any(|b| b == p) && p.symlink_metadata().is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::geteuid() })
}

/// What an AppImage says about itself.
fn look(f: &Path) -> Option<Image> {
    // The tests' files say nothing else.
    #[cfg(test)]
    return fs::read_to_string(f).ok().and_then(|s| tests::said(&s));
    #[cfg(not(test))]
    { let mut i = None; crate::read::read(&File::open(f).ok()?, &f.file_name()?.to_string_lossy(), |s| if let crate::read::Said::Image(s) = s { i = Some(*s); }); i }
}

fn within(d: PathBuf) -> impl Iterator<Item = PathBuf> { fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) }
fn is_named(p: &Path, from: &str) -> bool { p.file_name().is_some_and(|n| n.as_bytes().starts_with(from.as_bytes())) }
fn ids() -> Vec<String> { within(shelf()).filter(|p| !is_named(p, ".")).filter_map(|p| p.file_name()?.to_str()?.strip_suffix(".note").map(str::to_owned)).collect() }
/// All that are installed. One that isn't finished yet counts as what it was until its file is there.
pub fn all() -> Vec<Kept> { ids().iter().filter_map(|i| { let n = Note::read(i)?; if !n.half || n.now.is_there() { Some(n.now) } else { n.was } }).collect() }
pub fn get(id: &str) -> Option<Kept> { all().into_iter().find(|k| k.id == id) }

/// One that's installed, for a list of all that is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen { pub id: String, pub name: String, pub file: PathBuf, /** Its file is where it was, and still this program. */ pub there: bool, pub version: String, pub size: u64, /** When, in seconds. */ pub time: i64, /** Its menu entry and its icon, if they're there. */ pub menu: Option<PathBuf>, pub icon: Option<PathBuf> }
/// All of them. One whose file somebody has taken away is there for as long as something else of it is, or nobody could get rid of that.
pub fn seen() -> Vec<Seen> {
    let mut v: Vec<Seen> = all().into_iter().filter_map(|mut k| {
        let there = is_known(&mut k);
        let (menu, icon) = (matches!(k.menu_state(), State::Own | State::Edited).then(|| k.menu()), k.has_icon().then(|| icons().join(&k.icon)));
        if !there && menu.is_none() && icon.is_none() { return None; }
        let time = if k.time > 0 { k.time } else { note(&k.id).metadata().map_or(0, |m| m.mtime()) };
        Some(Seen { size: if there { k.file().metadata().map_or(0, |m| m.len()) } else { 0 }, file: k.file(), id: k.id, name: k.name, version: k.version, there, time, menu, icon })
    }).collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}
/// The same as `know`. One that has renewed itself is only looked into once.
fn is_known(k: &mut Kept) -> bool {
    /// What a file was like, and its version if it was the program it should be.
    static KNOWN: std::sync::Mutex<Vec<(String, String, Option<String>)>> = std::sync::Mutex::new(vec![]);
    if k.is_there() { return true; }
    let Some(m) = marked(&k.file()) else { return false };
    let Ok(mut v) = KNOWN.lock() else { return false };
    if let Some(o) = v.iter().find(|o| o.0 == k.file && o.1 == m) { if let Some(n) = &o.2 { k.version.clone_from(n); } return o.2.is_some(); }
    let is = k.know();
    v.retain(|o| o.0 != k.file);
    v.push((k.file.clone(), m, is.then(|| k.version.clone())));
    is
}
/// Changes with anything about them.
pub fn stamps() -> Vec<(i64, i64)> {
    let when = |p: &Path| p.symlink_metadata().map_or((0, 0), |m| (m.mtime(), m.mtime_nsec()));
    let mut v = all();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v.iter().flat_map(|k| [when(&note(&k.id)), when(&k.file()), when(&k.menu())]).collect()
}
/// Where something happens if anything about them changes.
pub fn folders() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = [shelf(), menus(), place()].into_iter().chain(all().iter().filter_map(|k| Some(k.file().parent()?.into()))).collect();
    v.sort();
    v.dedup();
    v
}

/// The last part of a name like `org.kde.krita` that says something.
fn last<'a>(stem: &'a str, dull: &[&str]) -> &'a str { stem.rsplit('.').find(|p| !p.is_empty() && !dull.iter().any(|d| p.eq_ignore_ascii_case(d))).unwrap_or(stem) }
fn short(stem: &str) -> &str { last(stem, &["desktop", "app", "client", "application"]) }
/// What its note is called.
fn id(stem: &str) -> &str { last(stem, &["desktop", "app", "client", "application", "stable", "beta", "nightly", "devel"]) }
/// Whether two entries are of the same program. Their names may have a version in them, and the longer kind of file name comes and goes.
fn is_same((stem, name): (&str, &str), (other, called): (&str, &str)) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect::<String>();
    let alike = |a: &str, b: &str| a == b || !plain(a).is_empty() && plain(a) == plain(b);
    alike(name, called) && alike(short(stem), short(other))
}
pub fn find(i: &Image, path: &Path) -> Option<Kept> { all().into_iter().find(|k| k.is_for(i, path)) }
/// The one whose file this is. There may be another program at its place by now.
pub fn of(i: &Image, path: &Path) -> Option<Kept> { all().into_iter().find(|k| is_one(path, &k.file(), true) && (k.is_there() || k.is_for(i, path))) }

/// What a program is called when it says so nowhere: its file's name up to the version.
pub fn called(path: &Path) -> String {
    let n = path.file_name().unwrap_or_default().to_string_lossy();
    let v: Vec<&str> = image::bare(&n).split(['-', '_', ' ']).take_while(|p| !p.trim_start_matches(['v', 'V']).starts_with(|c: char| c.is_ascii_digit()) && !["linux", "x86", "x64", "amd64", "i386", "aarch64", "arm64"].contains(&p.to_ascii_lowercase().as_str())).filter(|p| !p.is_empty()).collect();
    [&v.join(" "), image::bare(&n), &n].into_iter().map(crate::formats::clean).find(|s| !s.is_empty()).unwrap_or_default()
}
/// As its entry has it, without any translation.
pub fn name(i: &Image, path: &Path) -> String { entry::get(&i.entry, "Name").map(|n| crate::formats::clean(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| called(path)) }
fn safe(s: &str) -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).take(100).collect::<String>().trim_matches(['.', '-']).to_owned() }
fn stem(i: &Image, path: &Path) -> String { [safe(&i.stem), safe(&called(path))].into_iter().find(|s| !s.is_empty()).unwrap_or("appimage".into()) }

/// What its file is called: as people know the program, without a version, so that it stays the same with the next one. Only simple signs, since AppImages open themselves in a folder that's named after the first of them, and what's in there often can't handle others.
fn plain(name: &str, stem: &str) -> String {
    let digit = |s: Option<&str>| s.is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
    let is_version = |w: &str| { let mut p = w.trim_start_matches(['v', 'V']).split('.'); digit(p.next()) && digit(p.next()) };
    // A number alone may belong to the name, unless it's the last word.
    let is_number = |w: &str| { let w = w.trim_start_matches(['v', 'V']); digit(Some(w)) && w.bytes().all(|b| b.is_ascii_digit()) };
    let mut w: Vec<&str> = name.split_whitespace().enumerate().filter(|(i, w)| *i == 0 || !is_version(w)).map(|w| w.1).collect();
    while w.len() > 1 && w.last().is_some_and(|w| is_number(w)) { w.pop(); }
    let n: String = w.join("-").chars().map(|c| if c.is_alphanumeric() || "._+-".contains(c) { c } else { '-' }).take(60).collect();
    let n = n.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").trim_matches(['.', '-']).to_owned();
    let id = id(stem);
    if !n.is_empty() && (n.is_ascii() || id == "appimage") { n } else { id.to_owned() }
}
/// Whether a file that's there can keep its name for the next version.
fn fits(file: &Path, plain: &str) -> bool {
    let n = file.file_name().unwrap_or_default().to_string_lossy();
    let n = image::bare(&n);
    !n.contains(|c: char| c.is_ascii_digit()) || n.strip_prefix(plain).is_some_and(|r| r.is_empty() || r.strip_prefix('-').is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()))) || has_own(file)
}
/// Some programs keep what's theirs beside their file. That would be lost to them under another name.
fn has_own(file: &Path) -> bool { beside(file).iter().any(|p| p.symlink_metadata().is_ok()) }

/// Whether any program of this user's was started from that file.
pub fn is_running(file: &Path) -> bool {
    // One that's gone may still run.
    let Some(f) = file.canonicalize().ok().or_else(|| Some(file.parent()?.canonicalize().ok()?.join(file.file_name()?))) else { return false };
    let gone = { let mut f = f.clone().into_os_string(); f.push(" (deleted)"); PathBuf::from(f) };
    fs::read_dir("/proc").into_iter().flatten().flatten().filter(|e| e.file_name().as_bytes()[0].is_ascii_digit()).filter_map(|e| fs::read_link(e.path().join("exe")).ok()).any(|e| e == f || e == gone)
}

/// Only one window at a time changes anything.
fn lock(stop: &AtomicBool) -> R<File> {
    fs::create_dir_all(shelf())?;
    let f = File::options().append(true).create(true).open(shelf().join(".lock"))?;
    while let Err(fs::TryLockError::WouldBlock) = f.try_lock() { if stop.load(Relaxed) { return Err(No::Stopped); } std::thread::sleep(Duration::from_millis(50)); }
    Ok(f)
}
/// Written, and on the disk.
fn write(p: &Path, b: &[u8]) -> R<()> { fs::remove_file(p).ok(); fresh(p, b, false) }
/// The same where there's nothing yet. With `passing` it's only on its way.
fn fresh(p: &Path, b: &[u8], passing: bool) -> R<()> {
    if let Some(d) = p.parent() { fs::create_dir_all(d)?; }
    let mut f = File::options().write(true).create_new(true).mode(0o644).open(p)?;
    if passing { begin(p, &f.metadata()?)?; }
    f.write_all(b)?;
    Ok(f.sync_all()?)
}
fn c(p: &Path) -> R<std::ffi::CString> { std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| No::Write) }
/// What the file system is taken to be able to do, which only the tests change: 3 is to swap two files, 2 to move one to where nothing is, 1 to have two names for one.
fn can(n: u8) -> bool {
    #[cfg(test)]
    return tests::ABLE.load(Relaxed) >= n;
    #[cfg(not(test))]
    { let _ = n; true }
}
/// To a place where nothing may be yet.
fn rename(a: &Path, b: &Path) -> R<()> {
    let (x, y) = (c(a)?, c(b)?);
    // SAFETY: two paths, for as long as the call takes.
    let r = if can(2) { unsafe { libc::renameat2(libc::AT_FDCWD, x.as_ptr(), libc::AT_FDCWD, y.as_ptr(), libc::RENAME_NOREPLACE) } } else { -1 };
    if r == 0 { return Ok(()); }
    let e = std::io::Error::last_os_error();
    // Not every file system can do that.
    if can(2) && !matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) { return Err(e.into()); }
    // A second name never takes anybody's place either, and then the first one goes.
    let one = |p: &Path| p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
    let was = one(a);
    match if can(1) { fs::hard_link(a, b) } else { Err(std::io::Error::from_raw_os_error(libc::EPERM)) } {
        Ok(()) => {
            #[cfg(test)]
            tests::meanwhile();
            if one(b) != was { unname(b, a); return Err(No::Changed); }
            // Something else has that name by now. It stays, and ours is where it should be.
            if one(a) != was { return Ok(()); }
            return fs::remove_file(a).map_err(|e| { unname(b, a); e.into() });
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e.into()),
        Err(_) => {}
    }
    // Nor can every one have two names for a file. Then there's a moment in which somebody's could be lost.
    if b.symlink_metadata().is_ok() { return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into()); }
    Ok(fs::rename(a, b)?)
}
/// Each in the other's place, at once. False where the file system can't do that.
fn swap(a: &Path, b: &Path) -> R<bool> {
    if !can(3) { return Ok(false); }
    let (x, y) = (c(a)?, c(b)?);
    // SAFETY: two paths, for as long as the call takes.
    if unsafe { libc::renameat2(libc::AT_FDCWD, x.as_ptr(), libc::AT_FDCWD, y.as_ptr(), libc::RENAME_EXCHANGE) } == 0 { return Ok(true); }
    let e = std::io::Error::last_os_error();
    match e.raw_os_error() { Some(libc::EINVAL | libc::ENOSYS) => Ok(false), Some(libc::ENOENT) => Err(No::Changed), _ => Err(e.into()) }
}
/// Puts what was at a place there again, in place of ours, which goes. If there's something else by now, both stay. `spare` is a name for what's there meanwhile.
fn back(from: &Path, to: &Path, ours: &str, spare: Option<&Path>) -> bool {
    let is_ours = |p: &Path| marked(p).is_some_and(|m| m == ours);
    if to.symlink_metadata().is_err() { return rename(from, to).is_ok(); }
    if !is_ours(to) { return false; }
    match swap(from, to) {
        Ok(true) if is_ours(from) => { fs::remove_file(from).ok(); true }
        Ok(true) => { swap(from, to).ok(); false }
        // Only once it's out of the way it's certain what that is.
        Ok(false) => spare.is_some_and(|s| {
            if rename(to, s).is_err() { return false; }
            let fine = is_ours(s) && rename(from, to).is_ok();
            if is_ours(s) { fs::remove_file(s).ok(); } else { rename(s, to).ok(); }
            fine
        }),
        Err(_) => false,
    }
}
/// A name nobody has there yet.
fn free(d: &Path, n: &str) -> R<PathBuf> { (1..1000).map(|i| d.join(if i == 1 { format!("{n}.AppImage") } else { format!("{n}-{i}.AppImage") })).find(|p| p.symlink_metadata().is_err()).ok_or(No::Write) }
/// Has a folder's names on the disk.
fn settle(d: &Path) { File::open(d).and_then(|f| f.sync_all()).ok(); }
/// A note, all at once.
fn set(id: &str, b: &[u8]) -> R<()> { let t = shelf().join(format!(".{id}.note")); write(&t, b).and_then(|()| Ok(fs::rename(&t, note(id))?)) }
fn is_one(a: &Path, b: &Path, follow: bool) -> bool { let of = |p: &Path| if follow { p.metadata() } else { p.symlink_metadata() }.ok().map(|m| (m.dev(), m.ino())); of(a).is_some() && of(a) == of(b) }
/// Whether both are the very same name. There may be several ways to a folder.
fn is_name(a: &Path, b: &Path) -> bool { let low = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()); low(a) == low(b) && a.parent().zip(b.parent()).is_some_and(|(a, b)| a == b || is_one(a, b, true)) }
/// Takes one of its names from a file, never its last, nor the other.
fn unname(p: &Path, other: &Path) { if !is_name(p, other) && is_one(p, other, false) && p.symlink_metadata().is_ok_and(|m| m.nlink() > 1) { fs::remove_file(p).ok(); } }

/// What's left once a version has taken the place of another: its file goes to the trash, and nothing else of it stays. `old` is where that file is meanwhile, unless it's still where it was.
fn finish(k: &Kept, was: Option<&Kept>, old: &str) {
    if let Some(w) = was {
        if w.menu != k.menu && matches!(w.menu_state(), State::Own | State::Edited) { fs::remove_file(w.menu()).ok(); }
        if w.icon != k.icon && w.has_icon() { fs::remove_file(icons().join(&w.icon)).ok(); }
        let (f, file) = (if old.is_empty() { w.file() } else { old.into() }, k.file());
        // If it can't go there, it's still in its user's folder, with its version in its name.
        if is_one(&f, &file, false) { unname(&f, &file); } else if marked(&f).is_some_and(|m| m == w.stamp) { crate::trash::delete(&f).ok(); }
    }
    for d in [k.file().parent(), Some(&menus()), icons().join(&k.icon).parent()].into_iter().flatten() { settle(d); }
    set(&k.id, k.text("").as_bytes()).ok();
}
/// Finishes one that was cut off, or takes it back if its file never got to its place. False if that can't be done now.
fn mend(n: Note) -> bool {
    let (k, temp, mut old) = (n.now, Path::new(&n.temp), PathBuf::from(&n.old));
    if is_named(temp, OURS) && temp.symlink_metadata().is_ok() {
        // Both were swapped and nothing more: that's the last version, or what somebody had put in its place just then.
        if let Some(w) = &n.was && !w.is_there() && marked(temp).is_none_or(|m| m != k.stamp) {
            let is_done = k.is_there() && marked(temp).is_some_and(|m| m == w.stamp);
            if (is_done || !back(temp, &k.file(), &k.stamp, None)) && rename(temp, &old).is_err() {
                let other = old.parent().zip(old.file_name()).and_then(|(d, n)| free(d, image::bare(&n.to_string_lossy())).ok());
                let Some(p) = other.filter(|p| rename(temp, p).is_ok()) else { return false };
                old = p;
            }
        } else if marked(temp).is_some_and(|m| m == k.stamp) { fs::remove_file(temp).ok(); }
    }
    let old = old.as_path();
    if !k.is_there() {
        if let Some(w) = n.was {
            let file = w.file();
            if marked(old).is_some_and(|m| m == w.stamp) { if is_one(old, &file, false) { unname(old, &file); } else { rename(old, &file).ok(); } }
            set(&k.id, w.text("").as_bytes()).ok();
        } else { fs::remove_file(note(&k.id)).ok(); }
        return true;
    }
    // Only what's certainly been prepared for it, and never over something that somebody has written since.
    let go = |from: PathBuf, sum_: &str, to: PathBuf, was: Option<&String>| if fs::read(&from).is_ok_and(|b| sum(&b) == sum_) && fs::read(&to).map_or(to.symlink_metadata().is_err(), |b| was.is_some_and(|w| *w == sum(&b))) { fs::rename(from, to).ok(); };
    let (menu, icon) = (k.menu(), icons().join(&k.icon));
    let own = format!("{OURS}{}{}", k.id, n.part);
    go(menu.with_file_name(&own), &k.menu_sum, menu, n.was.as_ref().filter(|w| w.menu == k.menu).map(|w| &w.menu_sum));
    if !k.icon.is_empty() { go(icon.with_file_name(&own), &k.icon_sum, icon, n.was.as_ref().filter(|w| w.icon == k.icon).map(|w| &w.icon_sum)); }
    finish(&k, n.was.as_ref(), &old.to_string_lossy());
    true
}
/// Clears up wherever something was cut off. Only for whoever has the lock. True if menus have to know of it.
fn sweep() -> bool {
    let (mut new, mut done) = (false, true);
    for n in ids().iter().filter_map(|i| Note::read(i)).filter(|n| n.half) { new = true; done &= mend(n); }
    // Others use those folders too, so only the very files that were being written. One that was cut off before it could be said which it is stays, and there's nothing in it.
    if done && let Ok(s) = fs::read_to_string(begun()) {
        for (b, p) in s.lines().filter_map(|l| l.split_once(' ')).map(|(b, p)| (b, Path::new(p))) { if p.is_absolute() && is_named(p, OURS) && p.symlink_metadata().is_ok_and(|m| m.is_file() && born(&m) == b) { fs::remove_file(p).ok(); } }
        fs::remove_file(begun()).ok();
    }
    for f in within(shelf()).filter(|p| is_named(p, ".") && p.extension().is_some_and(|e| e == "note")) { fs::remove_file(f).ok(); }
    new
}
/// The same whenever we're started. Not while another window is at it.
pub fn tidy() {
    // Without it there was never anything.
    let Ok(l) = File::options().append(true).open(shelf().join(".lock")) else { return };
    if l.try_lock().is_ok() && sweep() { refresh(); }
}

/// What to install, and what was found out about it.
pub struct New<'a> { pub file: &'a File, pub path: &'a Path, pub stamp: Stamp, pub image: &'a Image, /** Its icon, in a file of its own. */ pub icon: Option<&'a Path> }

/// The file at its new place, still under another name. True if it's the same one, so that the old name can go.
fn bring(n: &New, to: &Path, stop: &AtomicBool, tell: &dyn Fn(f32)) -> R<bool> {
    let m = n.file.metadata()?;
    // SAFETY: only asks.
    if m.uid() == unsafe { libc::geteuid() } {
        // By its descriptor, as something else could be at its path by now.
        let (a, b) = (c(Path::new(&format!("/proc/self/fd/{}", n.file.as_raw_fd())))?, c(to)?);
        begin(to, &m)?;
        // SAFETY: two paths, for as long as the call takes.
        if unsafe { libc::linkat(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::AT_SYMLINK_FOLLOW) } == 0 {
            if n.file.set_permissions(fs::Permissions::from_mode(m.mode() & 0o777 | 0o700)).is_ok() { n.file.sync_all()?; return Ok(true); }
            fs::remove_file(to)?;
        }
    }
    // Another disk, or it's somebody else's.
    if qingqi::free_space(to.parent().unwrap_or(to)).is_some_and(|f| f.0 < m.len()) { return Err(No::Space); }
    let mut out = File::options().write(true).create_new(true).mode(0o755).open(to)?;
    begin(to, &out.metadata()?)?;
    // Some can share what's in it.
    // SAFETY: two open files.
    if unsafe { libc::ioctl(out.as_raw_fd(), libc::FICLONE, n.file.as_raw_fd()) } != 0 {
        let (mut b, mut at) = (vec![0u8; 1 << 20], 0);
        while at < m.len() {
            if stop.load(Relaxed) { return Err(No::Stopped); }
            let k = n.file.read_at(&mut b, at)?;
            if k == 0 { return Err(No::Changed); }
            out.write_all(&b[..k])?;
            at += k as u64;
            // Now and then to the disk, or that would all come at the end and nobody would see how far it is.
            if at % (64 << 20) < k as u64 { out.sync_data()?; }
            tell(at as f32 / m.len() as f32);
        }
    }
    out.sync_all()?;
    drop(out);
    settled(&File::open(to)?);
    if stamp(n.file) != Some(n.stamp) { return Err(No::Changed); }
    Ok(false)
}
/// Waits until nobody has it open for writing, as it can't be started before. Whatever was being started here meanwhile had ours too for a moment.
fn settled(f: &File) {
    const F_SETSIG: i32 = 10;
    let fd = f.as_raw_fd();
    // The kernel only promises to tell about writers when there are none. It would do so with a signal that ends us, so that's one nobody minds.
    // SAFETY: only asks, about a file that's open.
    unsafe {
        libc::fcntl(fd, F_SETSIG, libc::SIGURG);
        for _ in 0..200 {
            if libc::fcntl(fd, libc::F_SETLEASE, libc::F_RDLCK) == 0 { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK); return; }
            // Not every file system can say.
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EAGAIN) { return; }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Sizes that icons for everybody come in.
const SIZES: [u32; 13] = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512];
fn drawn(f: &Path, size: u32) -> Option<Got> {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = crate::drawing("--pictures", move |g| { tx.send(g).ok(); });
    p.ask(Want { id: 0, file: f.to_owned(), px: size, high: size, mask: false, stop: None });
    rx.recv_timeout(Duration::from_secs(10)).ok().filter(|g| !g.data.is_empty() && g.w.max(g.h) <= size)
}
/// An icon as it can be kept: its folder, its end and its bytes. One of an odd size is drawn anew. None if it can't be drawn, or takes too long: no menu could show that either.
fn fit(f: &Path) -> Option<(String, &'static str, Vec<u8>)> {
    let b = fs::read(f).ok()?;
    let own = image::png(&b);
    let size = own.map_or(128, |(w, h)| SIZES.into_iter().rfind(|s| *s <= w.max(h)).unwrap_or(16));
    let g = drawn(f, size)?;
    let Some((w, h)) = own else { return Some(("scalable".into(), "svg", b)) };
    let folder = |n| format!("{n}x{n}");
    if w == h && SIZES.contains(&w) { return Some((folder(w), "png", b)); }
    // In the middle of a square.
    let (n, mut rows) = (size as usize, vec![]);
    let (x, y) = ((size - g.w) as usize / 2, (size - g.h) as usize / 2);
    for r in 0..n {
        rows.push(0);
        let from = rows.len();
        rows.resize(from + n * 4, 0);
        let Some(line) = r.checked_sub(y).and_then(|r| g.data.chunks_exact(g.w as usize * 4).nth(r)) else { continue };
        for (o, p) in rows[from + x * 4..].chunks_exact_mut(4).zip(line.chunks_exact(4)) { let a = u32::from(p[3]); let v = |c: u8| (u32::from(c) * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8; o.copy_from_slice(&[v(p[2]), v(p[1]), v(p[0]), p[3]]); }
    }
    Some((folder(size), "png", png(size, &rows)?))
}
/// A square picture, from rows with a 0 in front of each.
fn png(size: u32, rows: &[u8]) -> Option<Vec<u8>> {
    let z = Lib::open(c"libz.so.1")?;
    // SAFETY: the types are those in zlib.h, and it's told how much room there is.
    let packed = unsafe {
        let mut n = call!(z, c"compressBound", (libc::c_ulong) -> libc::c_ulong, rows.len() as libc::c_ulong);
        let mut b = vec![0u8; n as usize];
        if call!(z, c"compress", (*mut u8, *mut libc::c_ulong, *const u8, libc::c_ulong) -> i32, b.as_mut_ptr(), &mut n, rows.as_ptr(), rows.len() as libc::c_ulong) != 0 { return None; }
        b.truncate(n as usize);
        b
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, b) in [(b"IHDR", [&size.to_be_bytes()[..], &size.to_be_bytes(), &[8, 6, 0, 0, 0]].concat()), (b"IDAT", packed), (b"IEND", vec![])] {
        let all = [&kind[..], &b].concat();
        // SAFETY: as above.
        let crc = unsafe { call!(z, c"crc32", (libc::c_ulong, *const u8, u32) -> libc::c_ulong, 0, all.as_ptr(), all.len() as u32) };
        out.extend([&(b.len() as u32).to_be_bytes()[..], &all, &(crc as u32).to_be_bytes()].concat());
    }
    Some(out)
}
/// Whether something else has an icon of that name.
fn is_taken(name: &str, own: &Path) -> bool {
    let there = |d: PathBuf| ["png", "svg", "svgz", "xpm"].iter().map(|e| d.join(format!("{name}.{e}"))).any(|p| p != own && p.symlink_metadata().is_ok());
    data_dirs().into_iter().any(|d| there(d.join("pixmaps")) || fs::read_dir(d.join("icons/hicolor")).into_iter().flatten().flatten().any(|s| there(s.path().join("apps"))))
}

/// What's left lying about if something goes wrong. One with a mark only goes as long as that fits.
struct Rest(Vec<(PathBuf, Option<String>)>);
impl Drop for Rest { fn drop(&mut self) { for (f, m) in &self.0 { if m.is_none() || marked(f) == *m { fs::remove_file(f).ok(); } } } }

/// Installs it, in place of an older one if there is one.
pub fn put(n: &New, stop: &AtomicBool, tell: &dyn Fn(f32)) -> R<Kept> {
    let _lock = lock(stop)?;
    if stamp(n.file) != Some(n.stamp) { return Err(No::Changed); }
    sweep();
    let place = place();
    if let Err(e) = fs::create_dir_all(&place) { return Err(if place.symlink_metadata().is_ok() && !place.is_dir() { No::Place } else if matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem) { No::Shut } else { e.into() }); }
    let (stem, name, meta) = (stem(n.image, n.path), name(n.image, n.path), n.file.metadata()?);
    // Another window may have been here since.
    let mut old = find(n.image, n.path);
    // Whatever else has its place by now stays there.
    let known = old.as_mut().is_some_and(Kept::know);
    let last = old.as_ref().filter(|_| known).map(Kept::file);

    // One that's in the folder already stays as it is.
    // SAFETY: only asks.
    let stays = n.path.symlink_metadata().is_ok_and(|m| m.is_file() && m.uid() == unsafe { libc::geteuid() } && (m.dev(), m.ino()) == (meta.dev(), meta.ino()))
        && n.path.parent().is_some_and(|d| is_one(d, &place, true)) && !is_named(n.path, ".");
    let own = stays.then(|| Some(place.join(n.path.file_name()?.to_str()?))).flatten();
    if let Some(l) = &last && own.as_ref() != Some(l) && is_running(l) { return Err(No::Running); }
    if own.is_none() && !is_open(&place) { return Err(No::Shut); }
    let plain = plain(&name, &stem);
    let free = |n: &str| free(&place, n);
    let file = match (&own, &last) { (Some(f), _) => f.clone(), (_, Some(l)) if l.parent() == Some(&place) && fits(l, &plain) => l.clone(), _ => free(&plain)? };
    let id = match &old { Some(o) => o.id.clone(), None => (1..1000).map(|i| if i == 1 { id(&stem).to_owned() } else { format!("{}-{i}", id(&stem)) }).find(|i| note(i).symlink_metadata().is_err()).ok_or(No::Write)? };
    let mut k = Kept { id: id.clone(), stem: stem.clone(), name: name.clone(), file: file.to_str().ok_or(No::Write)?.into(), version: n.image.version.clone(), time: std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_secs() as i64), ..Default::default() };
    let mut rest = Rest(vec![(shelf().join(format!(".{id}.note")), None)]);
    let r = (|| {
        // Beside its place, with a name that nobody else has. Which that is is known before there's anything.
        let part = format!("-{:x}", std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos()));
        let new = place.canonicalize()?.join(format!("{OURS}{id}{part}"));
        rest.0.push((begun(), None));
        File::options().append(true).create(true).open(begun())?;
        settle(&shelf());
        let linked = if own.is_some() { n.file.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777 | 0o700))?; false } else {
            rest.0.push((new.clone(), None));
            bring(n, &new, stop, tell)?
        };
        let now = own.as_ref().unwrap_or(&new);
        k.stamp = marked(now).ok_or(No::Changed)?;
        // From now on there may be something else by that name.
        for r in rest.0.iter_mut().filter(|r| r.0 == new) { r.1 = Some(k.stamp.clone()); }
        if !qingqi::is_executable(now) { return Err(No::Still); }

        // The icon keeps its name, so that the user's icon theme can have its own for it.
        let own_icon = entry::get(&n.image.entry, "Icon").map(|i| { let i = i.rsplit('/').next().unwrap_or("").to_owned(); safe([".png", ".svg", ".xpm"].iter().find_map(|e| i.strip_suffix(e)).unwrap_or(&i)) }).unwrap_or_default();
        let had = old.as_ref().filter(|o| o.has_icon());
        let dull = own_icon.is_empty() || ["icon", "app", "appicon", "application", "logo", "default", "electron", "main", "program", "image"].contains(&own_icon.to_ascii_lowercase().as_str());
        let picture = n.icon.and_then(fit);
        let known = || qingqi::icons::Icons::new(&qingqi::theme::load().icon_theme).find(&[&own_icon], 48.0, 48).is_some();
        let mark = match (&picture, had) {
            (Some((d, e, b)), _) => {
                let there = had.map_or(PathBuf::new(), |o| icons().join(&o.icon));
                let m = (!dull).then_some(own_icon).into_iter().chain([id.clone()]).chain((1..100).map(|i| format!("{id}-appimage{}", if i == 1 { String::new() } else { format!("-{i}") }))).find(|n| !is_taken(n, &there)).ok_or(No::Write)?;
                (k.icon, k.icon_sum) = (format!("{d}/apps/{m}.{e}"), sum(b));
                m
            }
            // The last one's is better than none.
            (None, Some(o)) => { (k.icon, k.icon_sum) = (o.icon.clone(), o.icon_sum.clone()); Path::new(&o.icon).file_stem().unwrap_or_default().to_string_lossy().into_owned() }
            _ => if dull || !known() { "application-x-executable".into() } else { own_icon },
        };

        // So does the entry, since that's what its windows are matched with. Another one of that name stays what it is, and both have to be told apart.
        let state = old.as_ref().map_or(State::Gone, Kept::menu_state);
        let mine = |m: &str| old.as_ref().is_some_and(|o| o.menu == m) && state != State::Strange;
        let others: Vec<PathBuf> = data_dirs().into_iter().map(|d| d.join("applications")).filter(|d| *d != menus()).collect();
        let free_menu = |m: &String| (mine(m) || menus().join(m).symlink_metadata().is_err()) && !others.iter().any(|d| d.join(m).symlink_metadata().is_ok());
        k.menu = (0..100).map(|i| match i { 0 => format!("{stem}.desktop"), 1 => format!("{stem}-appimage.desktop"), i => format!("{stem}-appimage-{i}.desktop") }).find(free_menu).ok_or(No::Write)?;
        let shown = |e: &str| crate::formats::entry(e, &crate::formats::lang()).map_or(name.clone(), |e| e.name);
        let title = shown(&n.image.entry);
        let twin = k.menu != format!("{stem}.desktop") || qingqi::apps::installed().iter().any(|a| a.name == title && !(a.file.parent() == Some(&menus()) && a.file.file_name().and_then(|f| f.to_str()).is_some_and(mine)));
        let text = entry::make(&n.image.entry, &Wanted { file: &k.file, name: &name, more: if twin { TWIN } else { "" }, icon: &mark, class: &stem });
        // What the user has changed in it stays, as long as it starts the right one.
        let edited = state == State::Edited && old.as_ref().is_some_and(|o| o.menu == k.menu && o.file == k.file);
        k.menu_sum = if edited { old.as_ref().map_or(String::new(), |o| o.menu_sum.clone()) } else { sum(text.as_bytes()) };
        let menu = menus().join(format!("{OURS}{id}{part}"));
        rest.0.push((menu.clone(), None));
        if !edited { fresh(&menu, text.as_bytes(), true)?; }
        let mut pic = None;
        if let Some((d, _, b)) = &picture { let p = icons().join(d).join(format!("apps/{OURS}{id}{part}")); rest.0.push((p.clone(), None)); fresh(&p, b, true)?; settle(p.parent().unwrap_or(&p)); pic = Some(p); }
        for d in [&place, &menus()] { settle(d); }
        if stop.load(Relaxed) { return Err(No::Stopped); }

        // From here on it only takes renames. First the note, so that whatever follows can be finished.
        let before = fs::read(note(&id)).ok();
        let (menu_now, icon_now) = (k.menu(), icons().join(&k.icon));
        let (menu_before, icon_before) = (fs::read(&menu_now).ok(), fs::read(&icon_now).ok().filter(|_| pic.is_some()));
        // The last one's file gets a name of its own, if this one takes its place.
        let aside = match old.as_ref().filter(|_| own.is_none() && last.as_ref() == Some(&file)) {
            Some(o) => { let v = safe(&o.version); Some(free(&format!("{}-{}", image::bare(&file.file_name().unwrap_or_default().to_string_lossy()), if v.is_empty() { "old" } else { &v }))?) }
            None => None,
        };
        let aside_text = aside.as_ref().and_then(|a| a.to_str()).unwrap_or_default();
        let text = format!("{}half 1\n{}old {aside_text}\ntemp {}\npart {part}\n", k.text(""), old.as_ref().map_or(String::new(), |o| o.text("was-")), new.to_str().filter(|_| aside.is_some()).unwrap_or_default());
        let (mut there, mut moved, mut placed) = (false, false, vec![]);
        let done = (|| {
            set(&id, text.as_bytes())?;
            settle(&shelf());
            if let Some(a) = &aside {
                let is_last = |p: &Path| marked(p) == old.as_ref().map(|o| o.stamp.clone());
                there = swap(&new, &file)?;
                if there {
                    // Only now it's certain what was there. Whatever else somebody has put there goes back.
                    if !is_last(&new) { return Err(No::Changed); }
                    rename(&new, a)?;
                } else {
                    // The same here, so it has to go first, and nothing else may have come by then.
                    rename(&file, a)?;
                    moved = true;
                    if !is_last(a) { return Err(No::Changed); }
                    rename(&new, &file)?;
                }
            } else if own.is_none() { rename(&new, &file)?; }
            there = own.is_none();
            let mut put = |from: &Path, to: &Path, before: &Option<Vec<u8>>| { if before.is_some() { fs::rename(from, to)?; } else { rename(from, to)?; } placed.push((to.to_owned(), before.clone())); Ok::<_, No>(()) };
            if let Some(p) = &pic { put(p, &icon_now, &icon_before)?; }
            if !edited { put(&menu, &menu_now, &menu_before)?; }
            Ok(())
        })();
        if let Err(e) = done {
            // As if nothing had happened.
            for (p, b) in placed { fs::remove_file(&p).ok(); if let Some(b) = b { write(&p, &b).ok(); } }
            let is_ours = |p: &Path| marked(p).is_some_and(|m| m == k.stamp);
            match &aside {
                Some(_) if there && new.symlink_metadata().is_ok() => { back(&new, &file, &k.stamp, None); }
                Some(a) if there => { back(a, &file, &k.stamp, Some(&new)); }
                Some(a) => if moved { rename(a, &file).ok(); },
                None => if there && rename(&file, &new).is_ok() && !is_ours(&new) { rename(&new, &file).ok(); },
            }
            // Whatever came out of there. Never under a name that nobody sees.
            if own.is_none() && new.symlink_metadata().is_ok() && !is_ours(&new) { free(&plain).and_then(|p| rename(&new, &p)).ok(); }
            match before { Some(b) => { set(&id, &b).ok(); } None => { fs::remove_file(note(&id)).ok(); } }
            return Err(e);
        }
        finish(&k, old.as_ref(), aside_text);
        Ok(linked)
    })();
    match r {
        // Its last name.
        Ok(linked) => if linked && !has_own(n.path) { unname(n.path, &file); },
        Err(e) => { n.file.set_permissions(meta.permissions()).ok(); return Err(e); }
    }
    drop(rest);
    refresh();
    Ok(k)
}

/// Takes it away again. The file goes to the trash, and what its user made with it stays.
pub fn remove(k: &Kept, stop: &AtomicBool) -> R<()> {
    let _lock = lock(stop)?;
    sweep();
    let Some(mut k) = all().into_iter().find(|o| o.id == k.id) else { return Ok(()) };
    let file = k.file();
    // Whatever else is there by now isn't ours. It's the only step that may fail.
    if k.know() { if is_running(&file) { return Err(No::Running); } crate::trash::delete(&file).map_err(|_| No::Trash)?; }
    // What its user has made of the entry can be had again.
    match k.menu_state() { State::Own => { fs::remove_file(k.menu()).ok(); } State::Edited => { crate::trash::delete(&k.menu()).ok(); } _ => {} }
    if k.has_icon() { fs::remove_file(icons().join(&k.icon)).ok(); }
    fs::remove_file(note(&k.id)).ok();
    refresh();
    Ok(())
}
/// Has the menus notice.
fn refresh() {
    File::open(icons()).and_then(|f| f.set_modified(std::time::SystemTime::now())).ok();
    let quiet = std::process::Stdio::null;
    std::process::Command::new("update-desktop-database").arg("-q").arg(menus()).stdin(quiet()).stdout(quiet()).stderr(quiet()).status().ok();
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Has it be as on exFAT and NTFS, where two files can't change places.
    /// See `can`.
    pub static ABLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(3);
    thread_local! { static MEANWHILE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) }; }
    /// What somebody else does between the two steps of a move.
    pub fn meanwhile() { if let Some(f) = MEANWHILE.take() { f(); } }

    /// Draws one dot, or nothing at all, as slowly as the file says.
    pub fn painter() -> std::process::Command {
        let mut c = std::process::Command::new("bash");
        c.args(["-c", r#"while read -r _ _ _ f; do case "$(< "$(printf "$(sed 's/../\\x&/g' <<< "$f")")")" in *broken*) head -c 20 /dev/zero;; *slow*) sleep 20;; *) printf '\1\0\0\0\1\0\0\0\4\0\0\0\1\0\0\0\1\0\0\0abc\377';; esac; done"#]).stderr(std::process::Stdio::null());
        c
    }

    #[test]
    fn whose_program() {
        for (a, b, same) in [
            (("obsidian", "Obsidian"), ("md.obsidian.Obsidian", "Obsidian"), true), (("Audacity4portable", "Audacity 4 Portable"), ("Audacity5portable", "Audacity 5 Portable"), true),
            (("a", "Notes"), ("b", "Notes"), false), (("org.foo.Bar", "Bar"), ("org.foo.Bar", "Bar Editor"), false), (("微信", "微信"), ("企业微信", "企业微信"), false), (("7", "7"), ("8", "8"), false), (("7", "7"), ("7", "7"), true),
        ] { assert_eq!(is_same(a, b), same, "{a:?} {b:?}"); }
        for (n, want) in [("Ghostty-1.4.0-x86_64.AppImage", "Ghostty"), ("Shutter Encoder 19.1 Linux.AppImage", "Shutter Encoder"), ("QQ_3.2.20_x86_64_01.AppImage", "QQ"), ("1.AppImage", "1"), (".AppImage", ".AppImage"), ("foo", "foo")] { assert_eq!(called(Path::new(n)), want, "{n}"); }
        for (s, want) in [("org.gimp.GIMP.Stable", "GIMP"), ("com.foo.Desktop", "foo"), ("krita", "krita"), ("beta", "beta"), ("..", "..")] { assert_eq!(id(s), want); }
        assert_eq!((safe("../../a b"), safe("微信")), ("a-b".into(), String::new()));
        for (n, s, want) in [("Obsidian", "obsidian", "Obsidian"), ("MuseScore 4", "org.musescore.MuseScore", "MuseScore"), ("OBS Studio v30.1", "obs", "OBS-Studio"), ("MuseScore Studio 4.7 Portable", "x", "MuseScore-Studio-Portable"), ("Foo 2.0-beta1", "x", "Foo"), ("Studio 3 T", "x", "Studio-3-T"), ("3.5 Disk", "x", "3.5-Disk"), ("Foo v2", "x", "Foo"), ("../.a/b  c", "x", "a-b-c"), ("微信", "com.tencent.wechat", "wechat"), ("微信", "appimage", "微信"), ("7", "x", "7"), ("C++ IDE", "x", "C++-IDE"), ("...", "x", "x")] { assert_eq!(plain(n, s), want, "{n}"); }
        for (f, n, want) in [("Foo", "Foo", true), ("Foo-2", "Foo", true), ("mine", "Foo", true), ("Foo-2.0", "Foo", false), ("MuseScore-4", "MuseScore", true), ("Foo2", "Foo", false)] { assert_eq!(fits(Path::new(&format!("/x/{f}.AppImage")), n), want, "{f}"); }
    }

    /// It can't be started as long as somebody could still write to it.
    #[test]
    fn waits_for_the_last_writer() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a");
        assert!(std::process::Command::new("cp").arg("/usr/bin/true").arg(&p).status().unwrap().success());
        // Another process, as it would be.
        let mut c = std::process::Command::new("sh").args(["-c", "exec 3>>\"$1\"; echo; sleep 0.3", "sh"]).arg(&p).stdout(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Read::read_exact(&mut c.stdout.take().unwrap(), &mut [0]).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(std::process::Command::new(&p).status().unwrap_err().kind(), std::io::ErrorKind::ExecutableFileBusy);
        settled(&File::open(&p).unwrap());
        assert!(std::process::Command::new(&p).status().unwrap().success() && t.elapsed() > Duration::from_millis(150));
        c.wait().unwrap();
    }
    /// However little the file system can do. That a second name isn't given over another file is up to the kernel, at whatever moment that comes.
    #[test]
    fn never_over_anothers() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        for able in [3, 2, 1, 0] {
            fs::write(&a, "ours").unwrap();
            fs::write(&b, "theirs").unwrap();
            assert!(!move_as_if(able, &a, &b) && fs::read_to_string(&a).unwrap() == "ours" && fs::read_to_string(&b).unwrap() == "theirs", "{able}");
            fs::remove_file(&b).unwrap();
            assert!(move_as_if(able, &a, &b) && !a.exists() && fs::read_to_string(&b).unwrap() == "ours", "{able}");
        }
        moves_with_others(d.path());
    }
    /// Between the second name and the end of the first, somebody else may want one of them.
    fn moves_with_others(d: &Path) {
        let (a, b, new) = (d.join("from"), d.join("to"), d.join("new"));
        for (at, ours_at, fine) in [(&a, &b, true), (&b, &a, false)] {
            for f in [&a, &b, &new] { fs::remove_file(f).ok(); }
            fs::write(&a, "ours").unwrap();
            fs::write(&new, "theirs").unwrap();
            let (from, to) = (new.clone(), at.clone());
            MEANWHILE.set(Some(Box::new(move || fs::rename(from, to).unwrap())));
            assert!(move_as_if(1, &a, &b) == fine && fs::read_to_string(at).unwrap() == "theirs" && fs::read_to_string(ours_at).unwrap() == "ours", "{at:?}");
        }
    }
    fn move_as_if(able: u8, a: &Path, b: &Path) -> bool { ABLE.store(able, Relaxed); let r = rename(a, b).is_ok(); ABLE.store(3, Relaxed); r }

    /// The others need folders of their own, and those are the process's.
    #[test]
    fn puts_and_removes() {
        let d = tempfile::tempdir().unwrap();
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "home::tests::inside", "--ignored", "--nocapture"]).env("SIMI_HOME", d.path()).env("HOME", d.path()).env("XDG_DATA_HOME", d.path().join("d a%ta")).env("XDG_CONFIG_HOME", d.path().join("config")).env("XDG_DATA_DIRS", d.path().join("system")).env("LANG", "C").output().unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("1 passed"), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }

    struct Down { path: PathBuf, file: File, image: Image, icon: PathBuf }
    /// What the tests' files say about themselves.
    pub fn said(s: &str) -> Option<Image> { let mut l = s.lines(); let (stem, version) = (l.next()?.strip_prefix("AppImage ")?, l.next()?); Some(Image { entry: l.map(|l| format!("{l}\n")).collect(), stem: stem.into(), version: version.into(), ..Default::default() }) }
    fn text(version: &str, name: &str, icon: &str) -> String { format!("AppImage org.foo.{name}\n{version}\n[Desktop Entry]\nName={name}\nIcon={icon}\nExec=foo %U\nMimeType=text/x-foo;\n") }
    impl Down {
        fn at(path: PathBuf, version: &str, name: &str, icon: &str) -> Self {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let pic = qingqi::home().join(format!("icon-{version}.svg"));
            fs::write(&path, text(version, name, icon)).unwrap();
            fs::write(&pic, if icon.is_empty() { "broken".into() } else { format!("<svg>{version}</svg>") }).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            Down { file: File::open(&path).unwrap(), icon: pic, image: look(&path).unwrap(), path }
        }
        fn new(version: &str) -> Self { Self::at(qingqi::home().join(format!("down/Foo-{version}.AppImage")), version, "Foo", "foo") }
        fn put(&self) -> R<Kept> { put(&New { file: &self.file, path: &self.path, stamp: stamp(&self.file).unwrap(), image: &self.image, icon: Some(&self.icon) }, &AtomicBool::new(false), &|_| ()) }
    }
    /// Everything there, but for what other programs make.
    fn tree(d: &Path) -> Vec<String> {
        let mut v = vec![];
        let mut todo = vec![d.to_owned()];
        while let Some(p) = todo.pop() { for e in fs::read_dir(p).into_iter().flatten().flatten() { let p = e.path(); if p.is_dir() && !p.is_symlink() { todo.push(p); } else if !p.to_string_lossy().ends_with(".cache") { v.push(p.strip_prefix(d).unwrap().to_string_lossy().into_owned()); } } }
        v.sort();
        v
    }
    fn trash() -> Vec<String> { let mut v: Vec<String> = within(data_dir().join("Trash/files")).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect(); v.sort(); v }
    /// What we have in the user's folders for desktops, and our notes.
    fn rest() -> Vec<String> { tree(&data_dir()).into_iter().filter(|f| !f.starts_with("Trash/")).collect() }
    fn empty() { for d in [data_dir(), place(), qingqi::home().join("down")] { fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).ok(); fs::remove_dir_all(&d).ok(); fs::create_dir_all(d).unwrap(); } }
    static NO: AtomicBool = AtomicBool::new(false);
    const WHOLE: [&str; 4] = ["applications/org.foo.Foo.desktop", "icons/hicolor/scalable/apps/foo.svg", "simi/.lock", "simi/Foo.note"];

    #[test]
    #[ignore = "run by puts_and_removes"]
    fn inside() {
        let Some(home) = std::env::var_os("SIMI_HOME").map(PathBuf::from) else { return };
        assert_eq!(place(), home.join("AppImages"));
        for able in [3, 2, 1, 0] {
            ABLE.store(able, Relaxed);
            one_after_the_other();
            by_hand();
            others_files(&home);
            when_it_fails();
            // Where there's nothing better than to look first, it may still go wrong.
            if able > 0 { in_between(); }
            cut_off();
            cut_off_when_swapped();
            odd_folders(&home);
        }
        all_of_them(&home);
        where_they_may_go(&home);
    }
    /// What a list of everything has of them, whatever happened to their files.
    fn all_of_them(home: &Path) {
        empty();
        assert!(seen().is_empty());
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
        let (one, two) = (install("1.0", "Foo", ""), install("3.5", "Bar", ""));
        let of = || seen().into_iter().map(|s| (s.id, s.version, s.there, s.size > 0, s.menu.is_some(), s.icon.is_some())).collect::<Vec<_>>();
        let whole = |id: &str, v: &str| (id.to_owned(), v.to_owned(), true, true, true, true);
        assert_eq!(of(), [whole("Bar", "3.5"), whole("Foo", "1.0")]);
        assert!(seen().iter().all(|s| (now..now + 60).contains(&s.time)) && seen()[1].name == "Foo" && seen()[1].file == one.file());
        // One of an older simi, which didn't write down when that was.
        let old = fs::read_to_string(note("Foo")).unwrap().lines().filter(|l| !l.starts_with("time ")).map(|l| format!("{l}\n")).collect::<String>();
        fs::write(note("Foo"), &old).unwrap();
        File::options().write(true).open(note("Foo")).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
        assert_eq!((seen()[1].time, get("Foo").unwrap().time), (1_700_000_000, 0));
        // It has renewed itself, and nobody has to write that down.
        let was = stamps();
        fs::write(one.file(), text("1.5", "Foo", "foo")).unwrap();
        for _ in 0..2 { assert_eq!(of()[1], whole("Foo", "1.5")); }
        assert!(stamps() != was && fs::read_to_string(note("Foo")).unwrap() == old);
        // Something else has its place by now.
        for other in ["theirs".to_owned(), text("9", "Quux", "x")] {
            fs::write(one.file(), other).unwrap();
            assert_eq!(of()[1], ("Foo".into(), "1.0".into(), false, false, true, true));
        }
        // It was moved away, and then it's there again.
        fs::write(one.file(), text("1.5", "Foo", "foo")).unwrap();
        fs::rename(one.file(), home.join("else")).unwrap();
        assert!(!of()[1].2 && of()[0] == whole("Bar", "3.5"));
        fs::rename(home.join("else"), one.file()).unwrap();
        assert_eq!(of()[1], whole("Foo", "1.5"));
        // What's left of it can go, and then there's nothing to say about it.
        fs::remove_file(one.file()).unwrap();
        remove(&get("Foo").unwrap(), &NO).unwrap();
        assert_eq!((of(), rest()), (vec![whole("Bar", "3.5")], ["applications/org.foo.Bar.desktop", "icons/hicolor/scalable/apps/Bar.svg", "simi/.lock", "simi/Bar.note"].map(str::to_owned).to_vec()));
        for f in [two.file(), two.menu(), icons().join(&two.icon)] { assert!(!of().is_empty()); fs::remove_file(f).unwrap(); }
        assert!(of().is_empty() && !folders().is_empty());
        // Notes that somebody has made up.
        for s in ["", "stem x\nfile rel\n", "stem x\nfile /etc/passwd\nmenu ../../x\n", "\u{0}"] { fs::write(note("odd"), s).unwrap(); assert!(of().is_empty(), "{s:?}"); }
        fs::write(note("odd"), "stem x\nname X\nfile /etc/passwd\nversion 1\n").unwrap();
        assert!(of().is_empty() && get("odd").unwrap().beside().is_empty());
        empty();
    }
    fn where_they_may_go(home: &Path) {
        let config = qingqi::config_dir().join("simi/config");
        for (s, want) in [("appimages = ~/B\n", home.join("B")), ("appimages=~/\n", home.join("")), ("x=appimages=/a\n", home.join("AppImages"))] { fs::write(&config, s).unwrap(); assert_eq!(place(), want, "{s}"); }
        fs::remove_file(&config).unwrap();
        for p in ["AppImages", "My Apps/a=b"] { let p = home.join(p); assert_eq!(place_of(&said_of(&p)), p); }
        assert_eq!((said_of(&home.join("AppImages")), said_of(Path::new("/opt/x")), said_of(home)), (String::new(), "/opt/x".into(), home.display().to_string()));
        // This home is in a folder for what's only there for a while, and so is everything in it.
        let (d, f) = (home.join("dir"), home.join("file"));
        fs::create_dir(&d).unwrap();
        fs::write(&f, "").unwrap();
        assert_eq!([&d, &f, &home.join("none"), &home.join("a\nb"), &data_dir().join("Trash")].map(|p| odd(p)), [Some(Odd::Fleeting), Some(Odd::File), Some(Odd::Gone), Some(Odd::Name), if data_dir().join("Trash").exists() { Some(Odd::Fleeting) } else { Some(Odd::Gone) }]);
        assert_eq!((odd(Path::new("/proc")), odd(Path::new("/usr"))), (Some(Odd::Shut), Some(Odd::Shut)));
        let here = std::env::current_dir().unwrap();
        if is_open(&here) && !here.starts_with("/tmp") { assert_eq!(odd(&here), None); }
    }
    /// One that's installed, with more in its entry.
    pub fn install(version: &str, name: &str, more: &str) -> Kept {
        let d = Down::at(qingqi::home().join(format!("down/{name}-{version}.AppImage")), version, name, name);
        fs::write(&d.path, text(version, name, name) + more).unwrap();
        Down { file: File::open(&d.path).unwrap(), image: look(&d.path).unwrap(), ..d }.put().unwrap()
    }
    fn one_after_the_other() {
        // The downloaded file becomes the installed one, under a name without a version.
        let one = Down::new("1.0");
        let k = one.put().unwrap();
        assert_eq!((rest(), tree(&place())), (WHOLE.map(str::to_owned).to_vec(), vec!["Foo.AppImage".to_owned()]));
        assert!(!one.path.exists() && k.file().metadata().unwrap().mode() & 0o777 == 0o744);
        let e = fs::read_to_string(k.menu()).unwrap();
        assert!(entry::is_for(&e, &k.file) && entry::get(&e, "Icon").unwrap() == "foo" && entry::get(&e, "Name").unwrap() == "Foo", "{e}");
        assert_eq!((of(&one.image, &k.file()).as_ref(), k.version(), k.is_whole()), (Some(&k), "1.0", true));

        // The next one takes its place, even with another file name for its entry. The last one goes to the trash.
        let mut two = Down::new("2.0");
        two.image.stem = "foo".into();
        assert_eq!(find(&two.image, &two.path).unwrap().file(), k.file());
        let k = two.put().unwrap();
        assert_eq!((rest(), tree(&place()), trash()), (["applications/foo.desktop", "icons/hicolor/scalable/apps/foo.svg", "simi/.lock", "simi/Foo.note"].map(str::to_owned).to_vec(), vec!["Foo.AppImage".to_owned()], vec!["Foo-1.0.AppImage".to_owned()]));
        assert!(fs::read_to_string(k.file()).unwrap() == text("2.0", "Foo", "foo") && fs::read(icons().join(&k.icon)).unwrap() == b"<svg>2.0</svg>");
        // Its user may want it back.
        assert!(fs::read_to_string(data_dir().join("Trash/info/Foo-1.0.AppImage.trashinfo")).unwrap().contains(&format!("Path={}", place().join("Foo-1.0.AppImage").display())));

        // What the user has changed in the entry stays. One that can't be drawn doesn't take the place of an icon.
        let mine = fs::read_to_string(k.menu()).unwrap().replace("Name=Foo", "Name=Mine");
        fs::write(k.menu(), &mine).unwrap();
        let mut three = Down::at(qingqi::home().join("down/Foo-3.0.AppImage"), "3.0", "Foo", "");
        three.image.stem = "foo".into();
        let k = three.put().unwrap();
        assert!(fs::read_to_string(k.menu()).unwrap() == mine && k.is_whole() && fs::read(icons().join(&k.icon)).unwrap() == b"<svg>2.0</svg>");
        // With its settings beside it, a file stays where it is.
        let mut four = Down::new("4.0");
        fs::create_dir(qingqi::home().join("down/Foo-4.0.AppImage.home")).unwrap();
        four.image.stem = "foo".into();
        let k = four.put().unwrap();
        assert!(four.path.exists() && fs::read_to_string(k.file()).unwrap() == text("4.0", "Foo", "foo"));

        // Away again. The user's own files stay, and so would an icon that isn't ours any more.
        fs::write(place().join("Foo.AppImage.config"), "").unwrap();
        fs::write(icons().join(&k.icon), "other").unwrap();
        for _ in 0..2 {
            remove(&k, &NO).unwrap();
            assert_eq!((rest(), tree(&place())), (["icons/hicolor/scalable/apps/foo.svg", "simi/.lock"].map(str::to_owned).to_vec(), vec!["Foo.AppImage.config".to_owned()]));
            assert_eq!(trash(), ["Foo-1.0.AppImage", "Foo-2.0.AppImage", "Foo-3.0.AppImage", "Foo.AppImage", "foo.desktop"]);
        }
        empty();

        // While it runs, it's neither replaced nor removed.
        let k = Down::new("1.0").put().unwrap();
        let (mut i, t) = (k.clone(), fs::read_to_string(k.file()).unwrap());
        // By another program: ours would still be open for writing in whatever another test is just starting.
        assert!(std::process::Command::new("cp").arg("/usr/bin/sleep").arg(k.file()).status().unwrap().success());
        i.stamp = marked(&k.file()).unwrap();
        set(&i.id, i.text("").as_bytes()).unwrap();
        let mut c = std::process::Command::new(k.file()).arg("60").spawn().unwrap();
        for _ in 0..100 { if is_running(&k.file()) { break; } std::thread::sleep(Duration::from_millis(20)); }
        let eight = Down::new("8.0");
        assert_eq!((remove(&k, &NO), eight.put().err()), (Err(No::Running), Some(No::Running)));
        c.kill().unwrap();
        c.wait().unwrap();
        assert!(eight.path.exists() && tree(&place()).len() == 1 && !t.is_empty());
        empty();
    }

    /// Whatever its user does with the file.
    fn by_hand() {
        let k = Down::new("1.0").put().unwrap();
        let there = |v: &str, name: &str| Down::at(k.file(), v, name, "foo");
        // Another version, written over it: it's known as that one, and only that goes to the trash.
        let mut two = k.clone();
        let d = there("2.0", "Foo");
        assert!(!two.is_there() && of(&d.image, &d.path) == Some(k.clone()) && two.know() && two.version() == "2.0");
        let k3 = Down::new("3.0").put().unwrap();
        assert_eq!((tree(&place()), trash(), k3.file()), (vec!["Foo.AppImage".to_owned()], vec!["Foo-2.0.AppImage".to_owned()], k.file()));
        // Another program: it isn't touched, not by the next version and not when that's removed.
        let bar = there("7", "Bar");
        assert_eq!((of(&bar.image, &bar.path), k3.clone().know()), (None, false));
        let k4 = Down::new("4.0").put().unwrap();
        assert_eq!((k4.file(), tree(&place()), k4.is_whole()), (place().join("Foo-2.AppImage"), vec!["Foo-2.AppImage".to_owned(), "Foo.AppImage".into()], true));
        // Its path stays that way.
        assert_eq!(Down::new("5.0").put().unwrap().file(), k4.file());
        fs::remove_file(k4.file()).unwrap();
        fs::write(k4.file(), "something else").unwrap();
        remove(&k4, &NO).unwrap();
        assert_eq!((tree(&place()), rest()), (vec!["Foo-2.AppImage".to_owned(), "Foo.AppImage".into()], vec!["simi/.lock".to_owned()]));
        empty();

        // Gone, renamed or somewhere else, while the entry is still there.
        for (step, to) in [(0, ""), (1, "AppImages/mine.AppImage"), (2, "down/back.AppImage")] {
            let k = Down::new("1.0").put().unwrap();
            let d = if to.is_empty() { fs::remove_file(k.file()).unwrap(); Down::new("1.0") } else {
                let to = qingqi::home().join(to);
                fs::rename(k.file(), &to).unwrap();
                Down { file: File::open(&to).unwrap(), image: look(&to).unwrap(), icon: qingqi::home().join("icon-1.0.svg"), path: to }
            };
            assert!(!k.is_whole() && of(&d.image, &d.path).is_none());
            let k = d.put().unwrap();
            assert!(k.is_whole() && entry::is_for(&fs::read_to_string(k.menu()).unwrap(), &k.file));
            assert_eq!((rest(), tree(&place()), trash().len()), (WHOLE.map(str::to_owned).to_vec(), vec![if step == 1 { "mine.AppImage" } else { "Foo.AppImage" }.to_owned()], 0), "{step}");
            // One that's only known by a name of its user's keeps that.
            assert_eq!(Down::new("2.0").put().unwrap().file(), k.file());
            empty();
        }
        // Without its entry it's installed again, where it is.
        let k = Down::new("1.0").put().unwrap();
        fs::remove_file(k.menu()).unwrap();
        let d = there("1.0", "Foo");
        assert!(of(&d.image, &d.path).is_some_and(|k| !k.is_whole()));
        let k = d.put().unwrap();
        assert_eq!((rest(), tree(&place()), trash().len(), k.is_whole()), (WHOLE.map(str::to_owned).to_vec(), vec!["Foo.AppImage".to_owned()], 0, true));
        empty();
    }

    /// What's there already, by whomever.
    fn others_files(home: &Path) {
        // The same name is taken.
        fs::write(place().join("Foo.AppImage"), "theirs").unwrap();
        fs::write(place().join(".simi-Foo-1"), "theirs").unwrap();
        let k = Down::new("1.0").put().unwrap();
        assert_eq!(k.file(), place().join("Foo-2.AppImage"));
        // So is the one that the last version would get.
        fs::write(place().join("Foo-2-1.0.AppImage"), "theirs").unwrap();
        let k = Down::new("2.0").put().unwrap();
        remove(&k, &NO).unwrap();
        assert_eq!((tree(&place()), trash()), ([".simi-Foo-1", "Foo-2-1.0.AppImage", "Foo.AppImage"].map(str::to_owned).to_vec(), ["Foo-2-1.0-2.AppImage", "Foo-2.AppImage"].map(str::to_owned).to_vec()));
        for f in tree(&place()) { assert_eq!(fs::read(place().join(f)).unwrap(), b"theirs"); }
        empty();

        // One that's in the folder already stays there, whatever it's called. An older one goes.
        let old = Down::new("1.0").put().unwrap();
        let d = Down::at(place().join("Foo 2.0 x86.AppImage"), "2.0", "Foo", "foo");
        let k = d.put().unwrap();
        assert_eq!((k.file(), tree(&place()), trash(), rest()), (d.path.clone(), vec!["Foo 2.0 x86.AppImage".to_owned()], vec!["Foo.AppImage".to_owned()], WHOLE.map(str::to_owned).to_vec()));
        assert!(qingqi::is_executable(&d.path) && of(&d.image, &d.path) == Some(k.clone()) && old.id == k.id);
        // The next one isn't that version any more.
        let k = Down::new("3.0").put().unwrap();
        assert_eq!((k.file(), trash()), (place().join("Foo.AppImage"), ["Foo 2.0 x86.AppImage", "Foo.AppImage"].map(str::to_owned).to_vec()));
        empty();
        // Only a link to one isn't a file that can stay.
        let d = Down::new("1.0");
        std::os::unix::fs::symlink(&d.path, place().join("Foo.AppImage")).unwrap();
        let l = Down { path: place().join("Foo.AppImage"), ..d };
        let k = l.put().unwrap();
        assert!(k.file() == place().join("Foo-2.AppImage") && l.path.is_symlink() && k.file().symlink_metadata().unwrap().is_file());
        empty();

        // Something else has the names in the menus: nothing of it is touched.
        fs::create_dir_all(menus()).unwrap();
        fs::write(menus().join("org.foo.Foo.desktop"), "[Desktop Entry]\nName=Foo\nExec=other\n").unwrap();
        let there = home.join("system/icons/hicolor/48x48/apps");
        fs::create_dir_all(&there).unwrap();
        fs::write(there.join("foo.png"), "").unwrap();
        let k = Down::new("5.0").put().unwrap();
        let e = fs::read_to_string(k.menu()).unwrap();
        assert_eq!((k.menu.as_str(), k.icon.as_str(), entry::get(&e, "Name").as_deref(), entry::get(&e, "Icon").as_deref()), ("org.foo.Foo-appimage.desktop", "scalable/apps/Foo.svg", Some("Foo (AppImage)"), Some("Foo")));
        remove(&k, &NO).unwrap();
        assert_eq!(fs::read_to_string(menus().join("org.foo.Foo.desktop")).unwrap(), "[Desktop Entry]\nName=Foo\nExec=other\n");
        fs::remove_dir_all(home.join("system")).unwrap();
        empty();
        // A note can't lead anywhere else.
        for bad in ["stem a\nfile /x\nmenu ../../x.desktop\n", "stem a\nfile /x\nicon ../../../a/b/c\n", "stem a\nfile /x\nicon /a/b\n", "stem \nfile /x\n", "stem a\nfile /x\nmenu .x\n", "stem a\nfile x\n", "stem a\n"] { assert_eq!(Kept::of("a", bad, ""), None, "{bad}"); }
    }

    /// Everything is as before then. That's also so with an older version there.
    fn when_it_fails() {
        let both = || [data_dir(), place(), qingqi::home().join("down")].iter().flat_map(|d| tree(d).into_iter().map(|p| (p.clone(), fs::read(d.join(&p)).unwrap())).collect::<Vec<_>>()).filter(|f| !f.0.ends_with(".lock")).collect::<Vec<_>>();
        for old in [false, true] {
            if old { Down::new("6.0").put().unwrap(); }
            let d = Down::new("7.0");
            let before = both();
            let shut = |d: &Path, on: bool| { fs::create_dir_all(d).unwrap(); fs::set_permissions(d, fs::Permissions::from_mode(if on { 0o500 } else { 0o755 })).unwrap(); };
            for f in [menus(), icons().join("scalable/apps"), place(), shelf()] {
                shut(&f, true);
                assert_eq!(d.put().err(), Some(if f == place() { No::Shut } else { No::Write }), "{f:?}");
                shut(&f, false);
                assert_eq!(both(), before, "{f:?}");
                assert_eq!(d.path.metadata().unwrap().mode() & 0o777, 0o644);
            }
            assert_eq!(put(&New { file: &d.file, path: &d.path, stamp: stamp(&d.file).unwrap(), image: &d.image, icon: None }, &AtomicBool::new(true), &|_| ()).err(), Some(No::Stopped));
            // It isn't what was looked at any more.
            let was = stamp(&d.file).unwrap();
            fs::write(&d.path, "longer than before").unwrap();
            assert_eq!(put(&New { file: &d.file, path: &d.path, stamp: was, image: &d.image, icon: None }, &NO, &|_| ()).err(), Some(No::Changed));
            assert!(d.path.exists());
        }
        // Where nothing can go to the trash, the last one stays in its user's folder, and is forgotten. It can't be uninstalled then.
        empty();
        fs::write(data_dir().join("Trash"), "").unwrap();
        for v in ["1.0", "2.0", "3.0"] { Down::new(v).put().unwrap(); }
        let k = all().remove(0);
        assert_eq!((tree(&place()), remove(&k, &NO), k.is_whole(), fs::read_to_string(note("Foo")).unwrap()), (["Foo-1.0.AppImage", "Foo-2.0.AppImage", "Foo.AppImage"].map(str::to_owned).to_vec(), Err(No::Trash), true, k.text("")));
        empty();
    }

    /// Somebody puts a file there while it's being replaced. It stays, and so does the last version.
    fn in_between() {
        let (mut met, stop) = (0, AtomicBool::new(false));
        for _ in 0..200 {
            empty();
            let old = Down::new("1.0").put().unwrap();
            let (f, d) = (old.file(), Down::new("2.0"));
            stop.store(false, Relaxed);
            let (r, wrote) = std::thread::scope(|s| {
                let w = s.spawn(|| { while !stop.load(Relaxed) { if let Ok(mut o) = File::options().write(true).create_new(true).open(&f) { o.write_all(b"theirs").unwrap(); return true; } } false });
                let r = d.put();
                stop.store(true, Relaxed);
                (r, w.join().unwrap())
            });
            let all: Vec<String> = tree(&place()).into_iter().map(|n| fs::read_to_string(place().join(n)).unwrap()).collect();
            assert!(all.iter().filter(|t| *t == "theirs").count() == usize::from(wrote) && !tree(&place()).iter().any(|n| n.starts_with('.')), "{all:?} {:?}", tree(&place()));
            if r.is_err() { assert!(wrote && d.path.exists() && all.contains(&text("1.0", "Foo", "foo")), "{all:?}"); met += 1; if met > 4 { break; } } else { assert!(!wrote && all == [text("2.0", "Foo", "foo")] && trash().len() == 1); }
        }
        assert_eq!(met > 0, !can(3));
        empty();
    }

    /// Wherever it ends, it's either finished or never was, and nothing's left lying about.
    fn cut_off() {
        let down = qingqi::home().join("down");
        let put_ = |p: &Path, b: &[u8]| { fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, b).unwrap(); };
        let begin_ = |p: &Path| { fs::create_dir_all(shelf()).unwrap(); begin(p, &p.metadata().unwrap()).unwrap() };
        // The first one, one in place of another, one that was in the folder already, and one with other names for everything.
        for how in 0..4 {
            let new = || match how { 2 => Down::at(place().join("mine 2.AppImage"), "2.0", "Foo", "foo"), 3 => { let mut d = Down::at(down.join("Foo-2.0.AppImage"), "2.0", "Foo", "bar"); d.image.stem = "foo".into(); d } _ => Down::new("2.0") };
            let read = |k: &Kept| (fs::read(k.menu()).unwrap(), fs::read(icons().join(&k.icon)).unwrap());
            // Both as they are when nothing goes wrong.
            empty();
            let was = (how > 0).then(|| { let k = Down::new("1.0").put().unwrap(); (k.clone(), read(&k)) });
            let d = new();
            let is = d.put().unwrap();
            let after = read(&is);
            let aside = place().join("Foo-1.0.AppImage");
            let temp = place().join(".simi-Foo-1f");
            for step in 0..=6 {
                // 0: only the note. 1: the last file has two names. 2: or only the other one. 3: the new one's there. 4: and its icon. 5: and its entry. 6: the last one is in the trash.
                if matches!(how, 0 | 2) && matches!(step, 1 | 2) { continue; }
                empty();
                put_(&shelf().join(".lock"), b"");
                let (mut k, mut w) = (is.clone(), was.clone().map(|w| w.0));
                if let Some((o, (menu, icon))) = &was {
                    let w = w.as_mut().unwrap();
                    put_(&o.menu(), menu);
                    put_(&icons().join(&o.icon), icon);
                    if step < 3 || how == 2 { put_(&o.file(), text("1.0", "Foo", "foo").as_bytes()); w.stamp = marked(&o.file()).unwrap(); }
                    if how != 2 {
                        if step == 1 { fs::hard_link(o.file(), &aside).unwrap(); }
                        if step == 2 { fs::rename(o.file(), &aside).unwrap(); }
                        if step > 2 && step < 6 { put_(&aside, text("1.0", "Foo", "foo").as_bytes()); w.stamp = marked(&aside).unwrap(); }
                    } else if step == 6 { fs::remove_file(o.file()).unwrap(); }
                }
                let to = if step < 3 && how != 2 { temp.clone() } else { is.file() };
                put_(&to, text("2.0", "Foo", if how == 3 { "bar" } else { "foo" }).as_bytes());
                k.stamp = marked(&to).unwrap();
                if to == temp { begin_(&temp); }
                put_(&if step < 4 { icons().join("scalable/apps/.simi-Foo") } else { icons().join(&is.icon) }, &after.1);
                put_(&if step < 5 { menus().join(".simi-Foo") } else { is.menu() }, &after.0);
                for t in [icons().join("scalable/apps/.simi-Foo"), menus().join(".simi-Foo")] { if t.exists() { begin_(&t); } }
                put_(&note("Foo"), format!("{}half 1\n{}old {}\n", k.text(""), w.as_ref().map_or(String::new(), |w| w.text("was-")), if matches!(how, 1 | 3) { aside.to_str().unwrap() } else { "" }).as_bytes());

                tidy();
                let done = step > 2 || how == 2;
                let n = Note::read("Foo");
                assert!(n.as_ref().is_none_or(|n| !n.half && n.was.is_none()), "{how} {step}");
                let Some(want) = (if done { Some((&is, &after)) } else { was.as_ref().map(|w| (&w.0, &w.1)) }) else { assert!(n.is_none() && rest() == ["simi/.lock"] && tree(&place()).is_empty(), "{how} {step} {:?}", rest()); continue };
                let n = n.unwrap().now;
                assert!(n.is_whole() && n.is_there() && n.has_icon() && n.menu_state() == State::Own && n.file() == want.0.file() && read(&n) == *want.1, "{how} {step} {n:?} {:?}", rest());
                assert_eq!((rest().len(), tree(&place()).len(), trash().len()), (4, 1, usize::from(done && how > 0 && step < 6)), "{how} {step} {:?} {:?}", tree(&place()), rest());
                // And another version takes over all of it.
                let k = Down::new("3.0").put().unwrap();
                assert_eq!((rest(), tree(&place())), (WHOLE.map(str::to_owned).to_vec(), vec!["Foo.AppImage".to_owned()]), "{how} {step}");
                remove(&k, &NO).unwrap();
                assert!(rest() == ["simi/.lock"] && tree(&place()).is_empty(), "{how} {step}");
            }
        }

        // What was on its way when nothing was said yet, unless somebody's at it. Others may have files that look like that.
        empty();
        let ours = [menus().join(".simi-a-1"), icons().join("48x48/apps/.simi-a-1"), place().join(".simi-a-1")];
        let theirs = [menus().join(".simi-b"), icons().join("48x48/apps/.simi-b"), place().join(".simi-b"), place().join(".simi-c")];
        for f in ours.iter().chain(&theirs).chain([&shelf().join(".a.note")]) { put_(f, b"x"); }
        for f in ours.iter().chain([&theirs[3]]) { begin_(f); }
        // One that nobody said anything about, and one that somebody has put there since.
        put_(&menus().join(".simi-d"), b"");
        fs::rename(&theirs[3], place().join("kept")).unwrap();
        put_(&theirs[3], b"x");
        fs::remove_file(place().join("kept")).unwrap();
        tidy();
        assert!(ours.iter().chain(&theirs).all(|f| f.exists()));
        let l = lock(&NO).unwrap();
        tidy();
        assert!(ours.iter().chain(&theirs).all(|f| f.exists()));
        drop(l);
        tidy();
        assert_eq!((rest(), tree(&place())), (["applications/.simi-b", "applications/.simi-d", "icons/hicolor/48x48/apps/.simi-b", "simi/.lock"].map(str::to_owned).to_vec(), [".simi-b", ".simi-c"].map(str::to_owned).to_vec()));
        // They don't stand in the way either.
        put_(&menus().join(".simi-Foo"), b"x");
        let k = Down::new("1.0").put().unwrap();
        remove(&k, &NO).unwrap();
        assert!(theirs.iter().chain([&menus().join(".simi-Foo")]).all(|f| fs::read(f).unwrap() == b"x"));
        empty();
        // It never leads to anything else.
        for f in ["AppImages/Foo.AppImage", "down/x"] { let f = qingqi::home().join(f); put_(&f, b"x"); begin_(&f); tidy(); assert!(f.exists()); }
        empty();
    }

    /// Between the swap and what comes after it. The last version may be under a name that nobody sees then, or what somebody has put there at that moment.
    fn cut_off_when_swapped() {
        // What's at its place, by the hidden name, and by the one that the last version gets.
        for (at, temp, aside, want, trashed) in [
            (Some("2.0"), Some("1.0"), None, vec![("Foo", "2.0")], vec!["1.0"]),
            (Some("2.0"), Some("1.0"), Some("theirs"), vec![("Foo", "2.0"), ("Foo-1.0", "theirs")], vec!["1.0"]),
            (Some("2.0"), Some("theirs"), None, vec![("Foo", "theirs")], vec![]),
            (Some("theirs"), Some("1.0"), None, vec![("Foo", "theirs"), ("Foo-1.0", "1.0")], vec![]),
            (Some("theirs"), Some("1.0"), Some("other"), vec![("Foo", "theirs"), ("Foo-1.0", "other"), ("Foo-1.0-2", "1.0")], vec![]),
            (None, Some("1.0"), None, vec![("Foo", "1.0")], vec![]),
            // Moved away one by one, and what came out wasn't ours.
            (None, Some("theirs"), Some("1.0"), vec![("Foo", "theirs"), ("Foo-1.0", "1.0")], vec![]),
            // Not swapped yet, and somebody has changed the downloaded file, which is the same one.
            (Some("1.0"), Some("2.0"), None, vec![("Foo", "1.0")], vec![]),
            (Some("1.0"), Some("changed"), None, vec![("Foo", "1.0")], vec![]),
        ] {
            // That only comes of a swap.
            if !can(3) && (at, temp) == (Some("2.0"), Some("theirs")) { continue; }
            empty();
            let was = Down::new("1.0").put().unwrap();
            let is = { let mut k = was.clone(); k.version = "2.0".into(); k };
            let (hidden, old) = (place().join(".simi-Foo-1f"), place().join("Foo-1.0.AppImage"));
            let said = |v: &str| if v.starts_with(|c: char| c.is_ascii_digit()) { text(v, "Foo", "foo") } else { v.to_owned() };
            let one = { let p = qingqi::home().join("down/2"); fs::write(&p, said("2.0")).unwrap(); p };
            let first = qingqi::home().join("down/1");
            fs::rename(was.file(), &first).unwrap();
            for (f, v) in [(&was.file(), at), (&hidden, temp), (&old, aside)] { match v { Some("1.0") => fs::rename(&first, f).unwrap(), Some("2.0") => fs::rename(&one, f).unwrap(), Some(v) => fs::write(f, said(v)).unwrap(), None => {} } }
            let new = Kept { stamp: [&was.file(), &hidden, &one].into_iter().find(|f| fs::read_to_string(f).is_ok_and(|t| t == said("2.0"))).and_then(|f| marked(f)).unwrap(), ..is };
            fs::write(note("Foo"), format!("{}half 1\n{}old {}\ntemp {}\n", new.text(""), was.text("was-"), old.display(), hidden.display())).unwrap();
            if matches!(temp, Some("2.0" | "changed")) { begin(&hidden, &hidden.metadata().unwrap()).unwrap(); } else { fs::write(begun(), format!("1 {}\n", hidden.display())).unwrap(); }
            for _ in 0..2 { tidy(); }
            let there = |d: &Path| { let mut v: Vec<(String, String)> = tree(d).into_iter().map(|f| { let t = fs::read_to_string(d.join(&f)).unwrap(); (f.trim_end_matches(".AppImage").to_owned(), t) }).collect(); v.sort(); v };
            let is_done = at == Some("2.0") && temp == Some("1.0");
            assert_eq!(there(&place()), want.iter().map(|(n, v)| (n.to_string(), said(v))).collect::<Vec<_>>(), "{at:?} {temp:?} {aside:?}");
            assert_eq!(there(&data_dir().join("Trash/files")).into_iter().map(|t| t.1).collect::<Vec<_>>(), trashed.iter().map(|v| said(v)).collect::<Vec<_>>(), "{at:?} {temp:?} {aside:?}");
            let n = Note::read("Foo").unwrap();
            assert!(!n.half && n.now.version == if is_done { "2.0" } else { "1.0" } && !begun().exists(), "{at:?} {temp:?} {aside:?}");
        }
        // Where nothing can be moved it's tried again later, and nothing's deleted.
        empty();
        let was = Down::new("1.0").put().unwrap();
        let hidden = place().join(".simi-Foo-1f");
        fs::rename(was.file(), &hidden).unwrap();
        fs::write(was.file(), text("2.0", "Foo", "foo")).unwrap();
        let new = Kept { stamp: marked(&was.file()).unwrap(), version: "2.0".into(), ..was.clone() };
        fs::write(note("Foo"), format!("{}half 1\n{}old {}\ntemp {}\n", new.text(""), was.text("was-"), place().join("Foo-1.0.AppImage").display(), hidden.display())).unwrap();
        fs::write(begun(), format!("1 {}\n", hidden.display())).unwrap();
        for shut in [true, false] {
            fs::set_permissions(place(), fs::Permissions::from_mode(if shut { 0o500 } else { 0o755 })).unwrap();
            tidy();
            assert_eq!((tree(&place()).len(), trash().len(), Note::read("Foo").unwrap().half), if shut { (2, 0, true) } else { (1, 1, false) });
        }
        empty();
        // The same with what puts things back when something goes wrong.
        let (a, b) = (place().join("a"), place().join("b"));
        let put_ = |p: &Path, t: &str| { fs::write(p, t).unwrap(); marked(p).unwrap() };
        put_(&a, "last");
        let ours = put_(&b, "ours, which is longer");
        let c = place().join("c");
        assert!(back(&a, &b, &ours, Some(&c)) && !a.exists() && !c.exists() && fs::read(&b).unwrap() == b"last");
        put_(&a, "last");
        assert!(!back(&a, &b, &ours, None) && a.exists() && b.exists());
        fs::remove_file(&b).unwrap();
        assert!(back(&a, &b, &ours, None) && !a.exists() && b.exists());
        empty();
    }

    /// The folder isn't always a simple one.
    fn odd_folders(home: &Path) {
        fs::remove_dir_all(place()).unwrap();
        fs::write(place(), "x").unwrap();
        let d = Down::new("1.0");
        assert_eq!((d.put().err(), d.path.exists(), fs::read(place()).unwrap()), (Some(No::Place), true, b"x".to_vec()));
        fs::remove_file(place()).unwrap();
        std::os::unix::fs::symlink(home.join("nowhere"), place()).unwrap();
        assert_eq!((d.put().err(), d.path.exists(), home.join("nowhere").exists()), (Some(No::Place), true, false));
        fs::remove_file(place()).unwrap();
        // One that leads somewhere else, and if there is one, to another disk: a copy then, and the original stays.
        let far = tempfile::tempdir_in("/dev/shm").ok().filter(|f| f.path().metadata().unwrap().dev() != home.metadata().unwrap().dev());
        for (to, other) in [Some((home.join("real"), false)), far.as_ref().map(|f| (f.path().to_owned(), true))].into_iter().flatten() {
            fs::create_dir_all(&to).unwrap();
            std::os::unix::fs::symlink(&to, place()).unwrap();
            let d = Down::new("1.0");
            let r = d.put();
            // Nothing may be started there.
            if r == Err(No::Still) { assert!(d.path.exists() && tree(&to).is_empty() && rest() == ["simi/.lock"]); } else {
                let k = r.unwrap();
                assert_eq!((d.path.exists(), k.file(), tree(&to)), (other, place().join("Foo.AppImage"), vec!["Foo.AppImage".to_owned()]));
                if other { assert_eq!(d.path.metadata().unwrap().mode() & 0o777, 0o644); }
                let k = Down::new("2.0").put().unwrap();
                assert!(tree(&to).iter().filter(|f| !f.starts_with(".Trash")).eq(["Foo.AppImage"]));
                // The very file, seen through another path.
                let o = Down { path: to.join("Foo.AppImage"), file: File::open(k.file()).unwrap(), image: look(&k.file()).unwrap(), icon: d.icon.clone() };
                assert_eq!(of(&o.image, &o.path), Some(k.clone()));
                fs::remove_file(k.menu()).unwrap();
                assert!(o.put().unwrap().is_whole() && o.path.exists());
                remove(&k, &NO).unwrap();
            }
            fs::remove_file(place()).unwrap();
            fs::remove_dir_all(data_dir()).unwrap();
        }
        // The same folder by another path. However one gets there, a file never loses its only name in it.
        for d in ["Two", "../AppImages"] {
            empty();
            let k = Down::new("1.0").put().unwrap();
            fs::hard_link(k.file(), home.join("down/extra")).unwrap();
            fs::remove_file(k.menu()).unwrap();
            fs::create_dir_all(qingqi::config_dir().join("simi")).unwrap();
            let to = if d == "Two" { fs::remove_file(home.join("Two")).ok(); std::os::unix::fs::symlink(place(), home.join("Two")).unwrap(); home.join("Two") } else { home.join("down/../AppImages") };
            fs::write(qingqi::config_dir().join("simi/config"), format!("appimages={}\n", to.display())).unwrap();
            let f = place().join("Foo.AppImage");
            let d = Down { file: File::open(&f).unwrap(), image: look(&f).unwrap(), icon: home.join("icon-1.0.svg"), path: f };
            let k = d.put().unwrap();
            assert!(k.is_whole() && tree(&home.join("AppImages")) == ["Foo.AppImage"] && home.join("down/extra").exists() && trash().is_empty());
            // An extra name in there does go, as nobody but us has made one.
            fs::hard_link(&d.path, d.path.with_file_name("x.AppImage")).unwrap();
            unname(&d.path.with_file_name("x.AppImage"), &home.join("AppImages/Foo.AppImage"));
            assert_eq!(tree(&home.join("AppImages")), ["Foo.AppImage"]);
            fs::remove_file(qingqi::config_dir().join("simi/config")).unwrap();
        }
        empty();
        // Where its user wants it.
        fs::create_dir_all(qingqi::config_dir().join("simi")).unwrap();
        for (s, want) in [("appimages=~/Apps\n", home.join("Apps")), ("x=1\nappimages=/opt/a b\n", "/opt/a b".into()), ("appimages=\n", home.join("AppImages")), ("appimages=a/b\n", home.join("AppImages"))] { fs::write(qingqi::config_dir().join("simi/config"), s).unwrap(); assert_eq!(place(), want); }
    }

    #[test]
    fn odd_icons() {
        let rows: Vec<u8> = (0..32).flat_map(|_| std::iter::once(0).chain([1, 2, 3, 255].repeat(32))).collect();
        let Some(p) = png(32, &rows) else { return };
        assert_eq!(image::png(&p), Some((32, 32)));
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("i.png");
        fs::write(&f, &p).unwrap();
        assert_eq!(fit(&f), Some(("32x32".into(), "png", p)));
        fs::write(&f, "<svg/>").unwrap();
        assert_eq!(fit(&f), Some(("scalable".into(), "svg", b"<svg/>".to_vec())));
        assert_eq!(fit(&d.path().join("none")), None);
        // Those that can't be drawn, or not in any time.
        for bad in ["<svg>broken</svg>", "<svg>slow</svg>"] {
            fs::write(&f, bad).unwrap();
            let t = std::time::Instant::now();
            assert_eq!(fit(&f), None);
            assert!(t.elapsed() < Duration::from_secs(4), "{bad}");
        }
    }
}
