//! AppImages in the user's own folders: put there, replaced, and taken away again. Nothing here needs root.
//!
//! Each has a folder of its own under `~/.local/share/simi`, with the file and a note of what else belongs to it: a menu entry
//! and an icon, which are where every desktop looks for them. What isn't in the note, or isn't as it was written, is somebody
//! else's and stays. Everything is prepared beside its place first, so only renames are left, and the downloaded file goes last.

use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use bowu_core::{data_dir, data_dirs};

use crate::entry::{self, Wanted};
use crate::image::{self, Image};
use crate::install::{Stamp, stamp};
use crate::pictures::{Lib, Pictures, Want, call};

/// Why it can't be done.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum No { /** The program is running. */ Running, Space, /** The file isn't what was looked at any more. */ Changed, Stopped, Write }
type R<T> = Result<T, No>;
impl From<std::io::Error> for No { fn from(e: std::io::Error) -> Self { if matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT)) { No::Space } else { No::Write } } }

/// One that's installed, by its note.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Kept {
    dir: PathBuf, pub stem: String, pub name: String, /** When it was installed. It may have renewed itself since. */ version: String, stamp: String,
    /** File names, and what was in them. */ menu: String, menu_sum: String, icon: String, icon_sum: String,
}
fn shelf() -> PathBuf { data_dir().join("simi") }
fn menus() -> PathBuf { data_dir().join("applications") }
fn icons() -> PathBuf { data_dir().join("icons/hicolor") }
/// Only to see whether something was changed.
fn sum(b: &[u8]) -> String { format!("{}-{:016x}", b.len(), b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(*v)).wrapping_mul(0x100_0000_01b3))) }
fn mark(m: &fs::Metadata) -> String { format!("{}-{}-{}", m.len(), m.mtime(), m.mtime_nsec()) }

impl Kept {
    fn read(dir: PathBuf) -> Option<Self> {
        let s = fs::read_to_string(dir.join("note")).ok()?;
        let of = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')).unwrap_or("").to_owned();
        let k = Kept { dir, stem: of("stem"), name: of("name"), version: of("version"), stamp: of("stamp"), menu: of("menu"), menu_sum: of("menu-sum"), icon: of("icon"), icon_sum: of("icon-sum") };
        // Nothing outside of the folders these belong in.
        let fine = |p: &str, n: usize| p.is_empty() || p.split('/').count() == n && p.split('/').all(|p| !p.is_empty() && !p.starts_with('.'));
        (!k.stem.is_empty() && fine(&k.menu, 1) && fine(&k.icon, 3)).then_some(k)
    }
    fn note(&self) -> String { [("stem", &self.stem), ("name", &self.name), ("version", &self.version), ("stamp", &self.stamp), ("menu", &self.menu), ("menu-sum", &self.menu_sum), ("icon", &self.icon), ("icon-sum", &self.icon_sum)].map(|(k, v)| format!("{k} {v}\n")).concat() }
    /// What's started. Its name never has a version in it: those that renew themselves would take another name with the next one.
    pub fn file(&self) -> PathBuf { let n = self.dir.file_name().unwrap_or_default(); self.dir.join(n).with_added_extension("AppImage") }
    pub fn menu(&self) -> PathBuf { menus().join(&self.menu) }
    /// Whether all of it's there.
    pub fn is_whole(&self) -> bool { self.file().is_file() && self.menu().is_file() }
    /// Its version, if the file is still the one that was put there.
    pub fn version(&self) -> Option<&str> { (mark(&self.file().metadata().ok()?) == self.stamp).then_some(&self.version) }
    fn menu_state(&self) -> State {
        match fs::read(self.menu()) {
            _ if self.menu.is_empty() => State::Gone,
            Err(_) => if self.menu().symlink_metadata().is_ok() { State::Strange } else { State::Gone },
            Ok(b) if sum(&b) == self.menu_sum => State::Own,
            Ok(b) => if self.file().to_str().is_some_and(|f| entry::is_for(&String::from_utf8_lossy(&b), f)) { State::Edited } else { State::Strange },
        }
    }
    fn has_icon(&self) -> bool { !self.icon.is_empty() && fs::read(icons().join(&self.icon)).is_ok_and(|b| sum(&b) == self.icon_sum) }
}
/// A menu entry of ours: gone, as it was written, changed by the user, or somebody else's.
#[derive(PartialEq)]
enum State { Gone, Own, Edited, Strange }

fn all() -> Vec<Kept> { fs::read_dir(shelf()).into_iter().flatten().flatten().filter_map(|e| Kept::read(e.path())).collect() }
/// The last part of a name like `org.kde.krita` that says something.
fn last<'a>(stem: &'a str, dull: &[&str]) -> &'a str { stem.rsplit('.').find(|p| !p.is_empty() && !dull.iter().any(|d| p.eq_ignore_ascii_case(d))).unwrap_or(stem) }
fn short(stem: &str) -> &str { last(stem, &["desktop", "app", "client", "application"]) }
/// What its files are called here.
fn id(stem: &str) -> &str { last(stem, &["desktop", "app", "client", "application", "stable", "beta", "nightly", "devel"]) }
/// Whether two entries are of the same program. Their names may have a version in them, and the longer kind of file name comes and goes.
fn is_same((stem, name): (&str, &str), (other, called): (&str, &str)) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect::<String>();
    let alike = |a: &str, b: &str| a == b || !plain(a).is_empty() && plain(a) == plain(b);
    alike(name, called) && alike(short(stem), short(other))
}
pub fn find(i: &Image, path: &Path) -> Option<Kept> { let (s, n) = (stem(i, path), name(i, path)); all().into_iter().find(|k| is_same((&k.stem, &k.name), (&s, &n))) }
/// The one whose file this is.
pub fn of(path: &Path) -> Option<Kept> {
    let k = Kept::read(path.parent()?.to_owned())?;
    let same = |p: &Path| p.metadata().ok().map(|m| (m.dev(), m.ino()));
    (same(path).is_some() && same(path) == same(&k.file()) && k.dir.parent().and_then(|d| d.canonicalize().ok()) == shelf().canonicalize().ok()).then_some(k)
}

/// What a program is called when it says so nowhere: its file's name up to the version.
fn called(path: &Path) -> String {
    let n = path.file_name().unwrap_or_default().to_string_lossy();
    let v: Vec<&str> = image::bare(&n).split(['-', '_', ' ']).take_while(|p| !p.trim_start_matches(['v', 'V']).starts_with(|c: char| c.is_ascii_digit()) && !["linux", "x86", "x64", "amd64", "i386", "aarch64", "arm64"].contains(&p.to_ascii_lowercase().as_str())).filter(|p| !p.is_empty()).collect();
    [&v.join(" "), image::bare(&n), &n].into_iter().map(crate::formats::clean).find(|s| !s.is_empty()).unwrap_or_default()
}
/// As its entry has it, without any translation.
pub fn name(i: &Image, path: &Path) -> String { entry::get(&i.entry, "Name").map(|n| crate::formats::clean(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| called(path)) }
fn safe(s: &str) -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).take(100).collect::<String>().trim_matches(['.', '-']).to_owned() }
fn stem(i: &Image, path: &Path) -> String { [safe(&i.stem), safe(&called(path))].into_iter().find(|s| !s.is_empty()).unwrap_or("appimage".into()) }

/// Whether any program of this user's was started from that file.
pub fn is_running(file: &Path) -> bool {
    let Ok(f) = file.canonicalize() else { return false };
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
fn write(p: &Path, b: &[u8]) -> R<()> {
    if let Some(d) = p.parent() { fs::create_dir_all(d)?; }
    fs::remove_file(p).ok();
    let mut f = File::options().write(true).create_new(true).mode(0o644).open(p)?;
    f.write_all(b)?;
    Ok(f.sync_all()?)
}
fn c(p: &Path) -> R<std::ffi::CString> { std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| No::Write) }
/// To a place where nothing may be yet, or in turn with what's there.
fn rename(a: &Path, b: &Path, swap: bool) -> R<()> {
    let (x, y) = (c(a)?, c(b)?);
    // SAFETY: two paths, for as long as the call takes.
    if unsafe { libc::renameat2(libc::AT_FDCWD, x.as_ptr(), libc::AT_FDCWD, y.as_ptr(), if swap { libc::RENAME_EXCHANGE } else { libc::RENAME_NOREPLACE }) } == 0 { return Ok(()); }
    let e = std::io::Error::last_os_error();
    // Not every file system can do that.
    if e.raw_os_error() != Some(libc::EINVAL) || !swap && b.symlink_metadata().is_ok() { return Err(e.into()); }
    Ok(fs::rename(a, b)?)
}
/// Has a folder's names on the disk.
fn settle(d: &Path) { File::open(d).and_then(|f| f.sync_all()).ok(); }

/// What to install, and what was found out about it.
pub struct New<'a> { pub file: &'a File, pub path: &'a Path, pub stamp: Stamp, pub image: &'a Image, /** Its icon, in a file of its own. */ pub icon: Option<&'a Path> }

/// The file at its new place, still under another name. True if it's the same one, so that the old name can go.
fn bring(n: &New, to: &Path, stop: &AtomicBool, tell: &dyn Fn(f32)) -> R<bool> {
    let m = n.file.metadata()?;
    // SAFETY: only asks.
    if m.uid() == unsafe { libc::geteuid() } {
        // By its descriptor, as something else could be at its path by now.
        let (a, b) = (c(Path::new(&format!("/proc/self/fd/{}", n.file.as_raw_fd())))?, c(to)?);
        // SAFETY: two paths, for as long as the call takes.
        if unsafe { libc::linkat(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::AT_SYMLINK_FOLLOW) } == 0 {
            if n.file.set_permissions(fs::Permissions::from_mode(m.mode() & 0o777 | 0o700)).is_ok() { n.file.sync_all()?; return Ok(true); }
            fs::remove_file(to)?;
        }
    }
    // Another disk, or it's somebody else's.
    if bowu_core::free_space(to.parent().unwrap_or(to)).is_some_and(|f| f.0 < m.len()) { return Err(No::Space); }
    let mut out = File::options().write(true).create_new(true).mode(0o755).open(to)?;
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
    if stamp(n.file) != Some(n.stamp) { return Err(No::Changed); }
    Ok(false)
}

/// Sizes that icons for everybody come in.
const SIZES: [u32; 13] = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512];
/// An icon as it can be kept: its folder, its end and its bytes. One of an odd size is drawn anew.
fn fit(f: &Path) -> Option<(String, &'static str, Vec<u8>)> {
    let b = fs::read(f).ok()?;
    let Some((w, h)) = image::png(&b) else { return Some(("scalable".into(), "svg", b)) };
    let folder = |n| format!("{n}x{n}");
    if w == h && SIZES.contains(&w) { return Some((folder(w), "png", b)); }
    let size = SIZES.into_iter().rfind(|s| *s <= w.max(h)).unwrap_or(16);
    let (tx, rx) = std::sync::mpsc::channel();
    let p = Pictures::new(move |g| { tx.send(g).ok(); });
    p.ask(Want { id: 0, file: f.to_owned(), px: size, high: size, mask: false, stop: None });
    let g = rx.recv_timeout(Duration::from_secs(10)).ok().filter(|g| !g.data.is_empty() && g.w.max(g.h) <= size)?;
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

/// What's left lying about if something goes wrong.
#[derive(Default)]
struct Rest { files: Vec<PathBuf>, dir: Option<PathBuf> }
impl Drop for Rest { fn drop(&mut self) { for f in &self.files { fs::remove_file(f).ok(); } if let Some(d) = &self.dir { fs::remove_dir(d).ok(); } } }

/// Installs it, in place of an older one if there is one.
pub fn put(n: &New, stop: &AtomicBool, tell: &dyn Fn(f32)) -> R<Kept> {
    let _lock = lock(stop)?;
    if stamp(n.file) != Some(n.stamp) { return Err(No::Changed); }
    let (stem, name, mode) = (stem(n.image, n.path), name(n.image, n.path), n.file.metadata()?.permissions());
    // Another window may have been here since.
    let old = find(n.image, n.path);
    if old.as_ref().is_some_and(|o| is_running(&o.file())) { return Err(No::Running); }
    let mut rest = Rest::default();
    let dir = match &old {
        Some(o) => o.dir.clone(),
        None => {
            let id = id(&stem);
            let d = (1..1000).map(|i| shelf().join(if i == 1 { id.to_owned() } else { format!("{id}-{i}") })).find(|d| {
                let k = Kept { dir: d.clone(), ..Default::default() };
                // One that was only begun is as good as none. So is what its user left in there.
                fs::create_dir(d).is_ok() || d.is_dir() && Kept::read(d.clone()).is_none() && k.file().symlink_metadata().is_err()
            }).ok_or(No::Write)?;
            rest.dir = Some(d.clone());
            d
        }
    };
    let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut k = Kept { dir: dir.clone(), stem: stem.clone(), name: name.clone(), version: n.image.version.clone(), ..Default::default() };
    let file = k.file();
    let to = file.to_str().ok_or(No::Write)?;
    let new = dir.join(".new");
    fs::remove_file(&new).ok();
    rest.files.push(new.clone());
    let r = (|| {
        let linked = bring(n, &new, stop, tell)?;
        k.stamp = mark(&new.metadata()?);

        // The icon keeps its name, so that the user's icon theme can have its own for it.
        let own = entry::get(&n.image.entry, "Icon").map(|i| { let i = i.rsplit('/').next().unwrap_or("").to_owned(); safe([".png", ".svg", ".xpm"].iter().find_map(|e| i.strip_suffix(e)).unwrap_or(&i)) }).unwrap_or_default();
        let had = old.as_ref().filter(|o| o.has_icon()).map(|o| icons().join(&o.icon));
        let dull = own.is_empty() || ["icon", "app", "appicon", "application", "logo", "default", "electron", "main", "program", "image"].contains(&own.to_ascii_lowercase().as_str());
        let picture = n.icon.and_then(fit);
        let mark = if picture.is_none() { if dull { "application-x-executable".into() } else { own } } else {
            Some(own).filter(|_| !dull).into_iter().chain([id.clone()]).chain((1..100).map(|i| format!("{id}-appimage{}", if i == 1 { String::new() } else { format!("-{i}") }))).find(|n| !is_taken(n, had.as_deref().unwrap_or(Path::new("")))).ok_or(No::Write)?
        };
        if let Some((d, e, b)) = &picture { k.icon = format!("{d}/apps/{mark}.{e}"); k.icon_sum = sum(b); }

        // So does the entry, since that's what its windows are matched with. Another one of that name stays what it is, and both have to be told apart.
        let state = old.as_ref().map_or(State::Gone, Kept::menu_state);
        let mine = |m: &str| old.as_ref().is_some_and(|o| o.menu == m) && state != State::Strange;
        let others: Vec<PathBuf> = data_dirs().into_iter().map(|d| d.join("applications")).filter(|d| *d != menus()).collect();
        let free = |m: &String| (mine(m) || menus().join(m).symlink_metadata().is_err()) && !others.iter().any(|d| d.join(m).symlink_metadata().is_ok());
        k.menu = (0..100).map(|i| match i { 0 => format!("{stem}.desktop"), 1 => format!("{stem}-appimage.desktop"), i => format!("{stem}-appimage-{i}.desktop") }).find(free).ok_or(No::Write)?;
        let shown = |e: &str| crate::formats::entry(e, &crate::formats::lang()).map_or(name.clone(), |e| e.name);
        let title = shown(&n.image.entry);
        let twin = k.menu != format!("{stem}.desktop") || bowu_core::apps::installed().iter().any(|a| a.name == title && !(a.file.parent() == Some(&menus()) && a.file.file_name().and_then(|f| f.to_str()).is_some_and(mine)));
        let text = entry::make(&n.image.entry, &Wanted { file: to, name: &name, more: if twin { " (AppImage)" } else { "" }, icon: &mark, class: &stem });
        // What the user has changed in it stays.
        let edited = state == State::Edited && old.as_ref().is_some_and(|o| o.menu == k.menu);
        k.menu_sum = if edited { old.as_ref().map_or(String::new(), |o| o.menu_sum.clone()) } else { sum(text.as_bytes()) };
        let menu = menus().join(format!(".simi-{id}"));
        rest.files.push(menu.clone());
        if !edited { write(&menu, text.as_bytes())?; }
        let mut pic = None;
        if let Some((d, _, b)) = &picture { let p = icons().join(d).join(format!("apps/.simi-{id}")); rest.files.push(p.clone()); write(&p, b)?; pic = Some(p); }
        if stop.load(Relaxed) { return Err(No::Stopped); }

        // From here on it only takes renames. First the note, so that whatever follows is known to be ours.
        let (note, before) = (dir.join("note"), fs::read(dir.join("note")).ok());
        let (menu_now, icon_now) = (k.menu(), icons().join(&k.icon));
        let (menu_before, icon_before) = (fs::read(&menu_now).ok(), fs::read(&icon_now).ok().filter(|_| pic.is_some()));
        let set = |p: &Path, b: &[u8]| { let t = dir.join(".note"); write(&t, b).and_then(|()| Ok(fs::rename(&t, p)?)) };
        let had_file = file.symlink_metadata().is_ok();
        let (mut swapped, mut placed) = (false, vec![]);
        let done = (|| {
            set(&note, k.note().as_bytes())?;
            settle(&dir);
            rename(&new, &file, had_file)?;
            swapped = true;
            let mut place = |from: &Path, to: &Path, before: &Option<Vec<u8>>| { if before.is_some() { fs::rename(from, to)?; } else { rename(from, to, false)?; } placed.push((to.to_owned(), before.clone())); Ok::<_, No>(()) };
            if let Some(p) = &pic { place(p, &icon_now, &icon_before)?; }
            if !edited { place(&menu, &menu_now, &menu_before)?; }
            Ok(())
        })();
        if let Err(e) = done {
            // As if nothing had happened.
            for (p, b) in placed { fs::remove_file(&p).ok(); if let Some(b) = b { write(&p, &b).ok(); } }
            if swapped { if had_file { rename(&new, &file, true).ok(); } else { fs::rename(&file, &new).ok(); } }
            match before { Some(b) => { set(&note, &b).ok(); } None => { fs::remove_file(&note).ok(); } }
            return Err(e);
        }
        // Under their old names.
        if let Some(o) = &old {
            if o.menu != k.menu && matches!(o.menu_state(), State::Own | State::Edited) { fs::remove_file(o.menu()).ok(); }
            if o.icon != k.icon && o.has_icon() { fs::remove_file(icons().join(&o.icon)).ok(); }
        }
        for d in [&dir, &menus(), &shelf()] { settle(d); }
        Ok(linked)
    })();
    match r {
        Ok(linked) => {
            rest.dir = None;
            // Its last name. What some programs keep beside their file would be lost to them, so there it stays.
            let beside = |e: &str| { let mut p = n.path.as_os_str().to_owned(); p.push(e); Path::new(&p).symlink_metadata().is_ok() };
            let same = |p: &Path| p.symlink_metadata().is_ok_and(|m| file.metadata().is_ok_and(|f| (m.dev(), m.ino()) == (f.dev(), f.ino())));
            if linked && same(n.path) && !beside(".home") && !beside(".config") { fs::remove_file(n.path).ok(); }
        }
        Err(e) => { n.file.set_permissions(mode).ok(); return Err(e); }
    }
    drop(rest);
    refresh();
    Ok(k)
}

/// Takes it away again. The file goes to the trash, and what its user made with it stays.
pub fn remove(k: &Kept, stop: &AtomicBool) -> R<()> {
    let _lock = lock(stop)?;
    let Some(k) = Kept::read(k.dir.clone()) else { return Ok(()) };
    let file = k.file();
    if is_running(&file) { return Err(No::Running); }
    // It's the only step that may fail.
    if file.symlink_metadata().is_ok() { bowu_core::trash::delete(&file, &Default::default())?; }
    if matches!(k.menu_state(), State::Own | State::Edited) { fs::remove_file(k.menu()).ok(); }
    if k.has_icon() { fs::remove_file(icons().join(&k.icon)).ok(); }
    for f in [".new", ".note", "note"] { fs::remove_file(k.dir.join(f)).ok(); }
    fs::remove_dir(&k.dir).ok();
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
mod tests {
    use super::*;

    #[test]
    fn whose_program() {
        for (a, b, same) in [
            (("obsidian", "Obsidian"), ("md.obsidian.Obsidian", "Obsidian"), true), (("Audacity4portable", "Audacity 4 Portable"), ("Audacity5portable", "Audacity 5 Portable"), true),
            (("a", "Notes"), ("b", "Notes"), false), (("org.foo.Bar", "Bar"), ("org.foo.Bar", "Bar Editor"), false), (("微信", "微信"), ("企业微信", "企业微信"), false), (("7", "7"), ("8", "8"), false), (("7", "7"), ("7", "7"), true),
        ] { assert_eq!(is_same(a, b), same, "{a:?} {b:?}"); }
        for (n, want) in [("Ghostty-1.4.0-x86_64.AppImage", "Ghostty"), ("Shutter Encoder 19.1 Linux.AppImage", "Shutter Encoder"), ("QQ_3.2.20_x86_64_01.AppImage", "QQ"), ("1.AppImage", "1"), (".AppImage", ".AppImage"), ("foo", "foo")] { assert_eq!(called(Path::new(n)), want, "{n}"); }
        for (s, want) in [("org.gimp.GIMP.Stable", "GIMP"), ("com.foo.Desktop", "foo"), ("krita", "krita"), ("beta", "beta"), ("..", "..")] { assert_eq!(id(s), want); }
        assert_eq!((safe("../../a b"), safe("微信")), ("a-b".into(), String::new()));
    }

    /// The others need folders of their own, and those are the process's.
    #[test]
    fn puts_and_removes() {
        let d = tempfile::tempdir().unwrap();
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "home::tests::inside", "--ignored", "--nocapture"]).env("SIMI_HOME", d.path()).env("HOME", d.path()).env("XDG_DATA_HOME", d.path().join("d a%ta")).env("XDG_DATA_DIRS", d.path().join("system")).env("LANG", "C").output().unwrap();
        assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }

    struct Down { path: PathBuf, file: File, image: Image, icon: PathBuf }
    impl Down {
        fn new(dir: &Path, version: &str, body: &str) -> Self {
            fs::create_dir_all(dir).unwrap();
            let (path, icon) = (dir.join(format!("Foo-{version}.AppImage")), dir.join("icon.svg"));
            fs::write(&path, body).unwrap();
            fs::write(&icon, format!("<svg>{version}</svg>")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            Down { file: File::open(&path).unwrap(), path, icon, image: Image { entry: "[Desktop Entry]\nName=Foo\nIcon=foo\nExec=foo %U\nMimeType=text/x-foo;\n".into(), stem: "org.foo.Foo".into(), version: version.into(), ..Default::default() } }
        }
        fn put(&self) -> R<Kept> { put(&New { file: &self.file, path: &self.path, stamp: stamp(&self.file).unwrap(), image: &self.image, icon: Some(&self.icon) }, &AtomicBool::new(false), &|_| ()) }
    }
    /// Everything there, but for what other programs make.
    fn tree(d: &Path) -> Vec<String> {
        let mut v = vec![];
        let mut todo = vec![d.to_owned()];
        while let Some(p) = todo.pop() { for e in fs::read_dir(p).into_iter().flatten().flatten() { let p = e.path(); if p.is_dir() { todo.push(p); } else if !p.to_string_lossy().ends_with(".cache") { v.push(p.strip_prefix(d).unwrap().to_string_lossy().into_owned()); } } }
        v.sort();
        v
    }

    #[test]
    #[ignore = "run by puts_and_removes"]
    fn inside() {
        let Some(home) = std::env::var_os("SIMI_HOME").map(PathBuf::from) else { return };
        let (down, data, no) = (home.join("down"), data_dir(), AtomicBool::new(false));
        let whole = [".lock", "Foo/Foo.AppImage", "Foo/note"].map(|f| format!("simi/{f}"));
        let menu = menus().join("org.foo.Foo.desktop");
        let icon = icons().join("scalable/apps/foo.svg");

        // The downloaded file becomes the installed one.
        let one = Down::new(&down, "1.0", "one");
        let k = one.put().unwrap();
        assert_eq!(tree(&data), [&["applications/org.foo.Foo.desktop".into(), "icons/hicolor/scalable/apps/foo.svg".into()][..], &whole].concat());
        assert!(!one.path.exists() && fs::read(k.file()).unwrap() == b"one" && k.file().metadata().unwrap().mode() & 0o777 == 0o744);
        let e = fs::read_to_string(&menu).unwrap();
        assert!(entry::is_for(&e, k.file().to_str().unwrap()) && entry::get(&e, "Icon").unwrap() == "foo" && entry::get(&e, "Name").unwrap() == "Foo", "{e}");
        assert_eq!((of(&k.file()).as_ref(), k.version(), k.is_whole()), (Some(&k), Some("1.0"), true));
        // One that somebody else's version of has written itself.
        fs::write(k.file(), "renewed").unwrap();
        assert_eq!(k.version(), None);

        // The next one takes its place, even with another file name for its entry.
        let mut two = Down::new(&down, "2.0", "two");
        two.image.stem = "foo".into();
        assert_eq!(find(&two.image, &two.path).unwrap().file(), k.file());
        let k = two.put().unwrap();
        assert!(!two.path.exists() && fs::read(k.file()).unwrap() == b"two" && !menu.exists() && fs::read(&icon).unwrap() == b"<svg>2.0</svg>");
        assert_eq!(tree(&data).len(), 5);
        // What the user has changed in the entry stays.
        let menu = k.menu();
        let mine = fs::read_to_string(&menu).unwrap().replace("Name=Foo", "Name=Mine");
        fs::write(&menu, &mine).unwrap();
        let mut three = Down::new(&down, "3.0", "three");
        three.image.stem = "foo".into();
        let k = three.put().unwrap();
        assert_eq!(fs::read_to_string(&menu).unwrap(), mine);
        assert!(k.is_whole());

        // With its settings beside it, a file stays where it is.
        let four = Down::new(&down, "4.0", "four");
        fs::create_dir(down.join("Foo-4.0.AppImage.home")).unwrap();
        let mut four = four;
        four.image.stem = "foo".into();
        let k = four.put().unwrap();
        assert!(four.path.exists() && fs::read(k.file()).unwrap() == b"four");

        // Away again. The user's own files stay, and so would an icon that isn't ours any more.
        fs::write(k.dir.join("Foo.AppImage.config"), "").unwrap();
        fs::write(&icon, "other").unwrap();
        remove(&k, &no).unwrap();
        assert_eq!(tree(&data), ["Trash/files/Foo.AppImage", "Trash/info/Foo.AppImage.trashinfo", "icons/hicolor/scalable/apps/foo.svg", "simi/.lock", "simi/Foo/Foo.AppImage.config"]);
        assert_eq!(fs::read(&icon).unwrap(), b"other");
        remove(&k, &no).unwrap();
        fs::remove_dir_all(&data).unwrap();

        // Something else has these names: nothing of it is touched.
        fs::create_dir_all(menus()).unwrap();
        fs::write(menus().join("org.foo.Foo.desktop"), "[Desktop Entry]\nName=Foo\nExec=other\n").unwrap();
        let there = home.join("system/icons/hicolor/48x48/apps");
        fs::create_dir_all(&there).unwrap();
        fs::write(there.join("foo.png"), "").unwrap();
        let five = Down::new(&down, "5.0", "five");
        let k = five.put().unwrap();
        let e = fs::read_to_string(k.menu()).unwrap();
        assert_eq!((k.menu.as_str(), k.icon.as_str(), entry::get(&e, "Name").as_deref(), entry::get(&e, "Icon").as_deref()), ("org.foo.Foo-appimage.desktop", "scalable/apps/Foo.svg", Some("Foo (AppImage)"), Some("Foo")));
        remove(&k, &no).unwrap();
        assert_eq!(fs::read_to_string(menus().join("org.foo.Foo.desktop")).unwrap(), "[Desktop Entry]\nName=Foo\nExec=other\n");
        fs::remove_dir_all(&data).unwrap();

        // When it can't be done, everything is as before. That's also so with an older version there.
        let whole_of = |d: &Path| tree(d).into_iter().map(|p| { let b = fs::read(d.join(&p)).unwrap(); (p, b) }).collect::<Vec<_>>();
        for old in [false, true] {
            if old { Down::new(&down, "6.0", "six").put().unwrap(); }
            let seven = Down::new(&down, "7.0", "seven");
            let before = whole_of(&data);
            let shut = |d: PathBuf, on: bool| { fs::create_dir_all(&d).unwrap(); fs::set_permissions(&d, fs::Permissions::from_mode(if on { 0o500 } else { 0o755 })).unwrap(); };
            for d in [menus(), icons().join("scalable/apps")] {
                shut(d.clone(), true);
                assert_eq!(seven.put().err(), Some(No::Write), "{d:?}");
                shut(d, false);
                let now = whole_of(&data);
                assert_eq!(now.iter().filter(|f| !f.0.ends_with(".lock")).collect::<Vec<_>>(), before.iter().filter(|f| !f.0.ends_with(".lock")).collect::<Vec<_>>());
                assert!(seven.path.exists() && seven.path.metadata().unwrap().mode() & 0o777 == 0o644 && fs::read_dir(shelf()).unwrap().count() == 1 + usize::from(old));
            }
            assert_eq!(put(&New { file: &seven.file, path: &seven.path, stamp: stamp(&seven.file).unwrap(), image: &seven.image, icon: None }, &AtomicBool::new(true), &|_| ()).err(), Some(No::Stopped));
            // It isn't what was looked at any more.
            let was = stamp(&seven.file).unwrap();
            fs::write(&seven.path, "longer than before").unwrap();
            assert_eq!(put(&New { file: &seven.file, path: &seven.path, stamp: was, image: &seven.image, icon: None }, &no, &|_| ()).err(), Some(No::Changed));
            assert!(seven.path.exists());
        }

        // While it runs, it's neither replaced nor removed.
        let k = find(&one.image, &one.path).unwrap();
        fs::copy("/usr/bin/sleep", k.file()).unwrap();
        let mut c = std::process::Command::new(k.file()).arg("60").spawn().unwrap();
        for _ in 0..100 { if is_running(&k.file()) { break; } std::thread::sleep(Duration::from_millis(20)); }
        assert_eq!((remove(&k, &no), Down::new(&down, "8.0", "eight").put().err()), (Err(No::Running), Some(No::Running)));
        c.kill().unwrap();
        c.wait().unwrap();
        assert!(down.join("Foo-8.0.AppImage").exists());
        remove(&k, &no).unwrap();

        // Another disk: a copy, and the original stays.
        if let Ok(far) = tempfile::tempdir_in("/dev/shm") && far.path().metadata().unwrap().dev() != home.metadata().unwrap().dev() {
            let nine = Down::new(far.path(), "9.0", "nine");
            let k = nine.put().unwrap();
            assert!(nine.path.exists() && nine.path.metadata().unwrap().mode() & 0o777 == 0o644 && fs::read(k.file()).unwrap() == b"nine" && k.file().metadata().unwrap().mode() & 0o100 != 0);
            remove(&k, &no).unwrap();
        }
        // A note can't lead anywhere else.
        let d = shelf().join("bad");
        fs::create_dir_all(&d).unwrap();
        for bad in ["stem a\nmenu ../../x.desktop\n", "stem a\nicon ../../../a/b/c\n", "stem a\nicon /a/b\n", "stem \n", "stem a\nmenu .x\n"] { fs::write(d.join("note"), bad).unwrap(); assert_eq!(Kept::read(d.clone()), None, "{bad}"); }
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
    }
}
