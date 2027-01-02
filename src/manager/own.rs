//! What's installed: pacman's packages, flatpak's programs, and our AppImages. All of it is read from their own files, which takes less time
//! than asking them, and works while they're busy.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::gather::{category, flatpaks, languages};
use super::shelf::clean;
use crate::check::is_name;
use crate::home;
use crate::pacman::{read, read_text};

/// pacman's folder. While something is changed there's a lock in it.
pub const PACMAN: &str = "/var/lib/pacman";
const LOCK: &str = "db.lck";
/// As many read at once as are worth it.
const HANDS: usize = 4;

/// How a program shows up in the menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry { pub file: PathBuf, pub title: String, pub about: String, pub icon: String, pub cat: u8 }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    /** From flatpak. */ pub flat: bool, /** Only this user's, which only flatpak has. */ pub user: bool, pub name: String, pub version: String, /** In KiB. */ pub size: u32, /** When, in seconds. */ pub time: i64,
    /** It only came with something else. */ pub along: bool, /** pacman is told to leave it as it is. */ pub held: bool, pub groups: Vec<String>, pub about: String, pub url: String, pub licence: String, pub needs: String, pub base: String, pub entry: Option<Entry>,
    /** Where an AppImage is, and nothing for all others. */ pub file: PathBuf, /** It was there, but isn't any more. */ pub lost: bool,
}
/// What an AppImage is called in the lists begins with that, which no package's name has.
pub const IMAGE: &str = "/";
impl Own {
    pub fn is_image(&self) -> bool { !self.file.as_os_str().is_empty() }
    /// There's something to start.
    pub fn can_start(&self) -> bool { self.entry.is_some() && !self.lost }
}

/// Whether somebody is changing it just now.
pub fn is_busy() -> bool { Path::new(PACMAN).join(LOCK).exists() }

/// Changes with anything that's installed or removed.
pub fn stamp() -> Vec<(i64, i64)> {
    let when = |p: &Path| p.metadata().map_or((0, 0), |m| (m.mtime(), m.mtime_nsec()));
    std::iter::once(when(&Path::new(PACMAN).join("local"))).chain(flatpaks().iter().map(|d| when(&d.join(".changed")))).chain(home::stamps()).collect()
}

/// Everything installed.
pub fn all() -> Vec<Own> {
    let conf = std::thread::spawn(|| std::process::Command::new("/usr/bin/pacman-conf").args(["IgnorePkg", "IgnoreGroup"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default());
    // One of them may have to be looked into, which others needn't wait for.
    let images = std::thread::spawn(|| images(home::seen()));
    let mut v = packages(&Path::new(PACMAN).join("local"), Path::new("/"));
    hold(&mut v, &conf.join().unwrap_or_default());
    for (i, d) in flatpaks().iter().enumerate() { v.extend(programs(d, i == 1)); }
    v.extend(images.join().unwrap_or_default());
    v
}
/// The AppImages that we have put into the user's own folders. They look as they do in the menu, and if they aren't in there, as they say themselves.
fn images(v: Vec<home::Seen>) -> Vec<Own> {
    let langs = languages();
    v.into_iter().map(|s| {
        let icon = s.icon.map_or(String::new(), |i| i.display().to_string());
        let e = s.menu.as_ref().and_then(|m| entry(m, &langs)).unwrap_or_else(|| Entry { file: s.file.clone(), title: clean(&s.name), icon, ..Default::default() });
        Own { name: format!("{IMAGE}{}", s.id), version: clean(&s.version), size: s.size.div_ceil(1024).min(u64::from(u32::MAX)) as u32, time: s.time, entry: Some(e), file: s.file, lost: !s.there, ..Default::default() }
    }).collect()
}

/// Marks what pacman's settings say to leave alone, by its name or a group, each of which may have a `*`.
fn hold(v: &mut [Own], conf: &str) {
    let of = |k: &str| conf.lines().filter_map(|l| l.split_once(" = ")).filter(|l| l.0 == k).filter_map(|l| std::ffi::CString::new(l.1).ok()).collect::<Vec<_>>();
    let (names, groups) = (of("IgnorePkg"), of("IgnoreGroup"));
    // SAFETY: both are texts that end.
    let fits = |all: &[std::ffi::CString], n: &str| std::ffi::CString::new(n).is_ok_and(|n| all.iter().any(|p| unsafe { libc::fnmatch(p.as_ptr(), n.as_ptr(), 0) } == 0));
    for o in v { o.held = fits(&names, &o.name) || o.groups.iter().any(|g| fits(&groups, g)); }
}
fn packages(local: &Path, root: &Path) -> Vec<Own> {
    let dirs: Vec<PathBuf> = std::fs::read_dir(local).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let langs = languages();
    let one = |d: &PathBuf| {
        let mut o = package(&read_text(&d.join("desc"))?)?;
        // Those are what the program itself is called like, if there are several.
        let mut v: Vec<Entry> = read(&d.join("files")).map(|s| entries(&s).filter_map(|f| entry(&root.join(f), &langs)).collect()).unwrap_or_default();
        v.sort_by_key(|e| { let n = e.file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase(); (n != o.name && n.rsplit('.').next() != Some(&o.name), n.len()) });
        o.entry = v.into_iter().next();
        Some(o)
    };
    let mut v: Vec<Own> = std::thread::scope(|s| {
        let work: Vec<_> = dirs.chunks(dirs.len().div_ceil(HANDS).max(1)).map(|c| s.spawn(move || c.iter().filter_map(one).collect::<Vec<_>>())).collect();
        work.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}
fn package(s: &str) -> Option<Own> {
    let (mut o, mut part) = (Own::default(), "");
    let join = |to: &mut String, s: &str| { if !to.is_empty() { to.push(' '); } to.push_str(s); };
    for l in s.lines() {
        if l.is_empty() { continue; }
        if l.starts_with('%') && l.ends_with('%') { part = l; continue; }
        match part {
            "%NAME%" => o.name = l.into(), "%VERSION%" => o.version = clean(l), "%BASE%" => o.base = l.into(), "%DESC%" => o.about = clean(l), "%URL%" => o.url = clean(l),
            "%SIZE%" => o.size = u32::try_from(l.parse::<u64>().unwrap_or(0).div_ceil(1024)).unwrap_or(u32::MAX), "%INSTALLDATE%" => o.time = l.parse().unwrap_or(0),
            "%GROUPS%" => o.groups.push(l.into()), "%REASON%" => o.along = l == "1", "%LICENSE%" => join(&mut o.licence, &clean(l)), "%DEPENDS%" => join(&mut o.needs, l.split(['<', '>', '=']).next().unwrap_or("")),
            _ => {}
        }
    }
    (is_name(&o.name) && (o.base.is_empty() || is_name(&o.base))).then_some(o)
}
/// The menu entries among a package's files.
fn entries(s: &[u8]) -> impl Iterator<Item = &str> {
    const AT: &[u8] = b"usr/share/applications/";
    // They're in order, so what's wanted is together, and the folder itself comes first.
    let from = memchr(s, b"\nusr/share/applications/\n").map_or(s.len(), |i| i + 1);
    s[from..].split(|b| *b == b'\n').take_while(|l| l.starts_with(AT)).filter_map(|l| std::str::from_utf8(l).ok()).filter(|l| l.ends_with(".desktop"))
}
/// Where `what` is first. Most packages have no menu entry, so nearly all of each list is looked through.
fn memchr(s: &[u8], what: &[u8]) -> Option<usize> {
    // SAFETY: both are as long as they say.
    let p = unsafe { libc::memmem(s.as_ptr().cast(), s.len(), what.as_ptr().cast(), what.len()) };
    (!p.is_null()).then(|| p as usize - s.as_ptr() as usize)
}

/// What a menu shows for a file. None if it shows nothing.
fn entry(file: &Path, langs: &[String]) -> Option<Entry> { let s = read_text(file)?; Some(Entry { file: file.into(), ..shown(&s, langs)? }) }
fn shown(s: &str, langs: &[String]) -> Option<Entry> {
    let mut kv: HashMap<&str, &str> = HashMap::new();
    for l in s.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('[')) { if let Some((k, v)) = l.split_once('=') { kv.entry(k.trim()).or_insert(v.trim()); } }
    let on = |k: &str| kv.get(k) == Some(&"true");
    if kv.get("Type") != Some(&"Application") || on("Hidden") || on("NoDisplay") || !kv.contains_key("Exec") { return None; }
    let text = |k: &str| clean(langs.iter().find_map(|l| kv.get(format!("{k}[{l}]").as_str())).or_else(|| kv.get(k)).unwrap_or(&""));
    let cats: Vec<String> = kv.get("Categories").unwrap_or(&"").split(';').filter(|c| !c.is_empty()).map(str::to_owned).collect();
    let title = text("Name");
    (!title.is_empty()).then(|| Entry { title, about: text("Comment"), icon: kv.get("Icon").unwrap_or(&"").to_string(), cat: category(&cats), ..Default::default() })
}

/// flatpak's programs in one of its places.
fn programs(place: &Path, user: bool) -> Vec<Own> {
    let langs = languages();
    let mut v: Vec<Own> = std::fs::read_dir(place.join("app")).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok().filter(|n| crate::flat::is_id(n))?;
        let at = e.path().join("current/active");
        let deploy = read(&at.join("deploy"))?;
        let time = at.join("deploy").metadata().map_or(0, |m| m.mtime());
        let export = place.join("exports/share/applications");
        Some(Own { flat: true, user, size: size(&deploy), version: said(&deploy, "appdata-version"), about: said(&deploy, "appdata-summary"), licence: said(&deploy, "appdata-license"), time, entry: entry(&export.join(format!("{name}.desktop")), &langs), name, ..Default::default() })
    }).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}
/// Something of flatpak's by its full name, which isn't a program but what programs run on, and what it's called.
pub fn part(full: &str, user: bool) -> Option<(String, Own)> {
    let at = crate::flat::place_of(full, user).join("deploy");
    let (deploy, time) = (read(&at)?, at.metadata().map_or(0, |m| m.mtime()));
    let mut w = full.split('/').skip(1);
    let title = Some(said(&deploy, "appdata-name")).filter(|n| !n.is_empty()).or_else(|| Some(format!("{} {}", w.next()?, w.nth(1)?)))?;
    Some((title, Own { flat: true, user, name: full.into(), version: said(&deploy, "appdata-version"), size: size(&deploy), about: said(&deploy, "appdata-summary"), licence: said(&deploy, "appdata-license"), time, ..Default::default() }))
}
/// The size flatpak noted, in KiB: after two texts, at a multiple of eight, with the highest byte first. There may be a list of texts in between, but not for programs.
fn size(d: &[u8]) -> u32 {
    let end = |from: usize| d.get(from..)?.iter().position(|b| *b == 0).map(|n| from + n + 1);
    let Some(at) = end(0).and_then(end).map(|n| n.next_multiple_of(8)) else { return 0 };
    let n = d.get(at..at + 8).map_or(0, |b| u64::from_be_bytes(b.try_into().unwrap()));
    // Something else is there after all.
    if n > 1 << 42 { 0 } else { n.div_ceil(1024) as u32 }
}
/// What it noted under a name: a text, at a multiple of eight.
fn said(d: &[u8], key: &str) -> String {
    let Some(at) = memchr(d, format!("{key}\0").as_bytes()).map(|n| (n + key.len() + 1).next_multiple_of(8)) else { return String::new() };
    let rest = d.get(at..).unwrap_or(&[]);
    clean(&String::from_utf8_lossy(&rest[..rest.iter().position(|b| *b == 0).unwrap_or(0)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packages_and_their_entries_are_read() {
        let d = tempfile::tempdir().unwrap();
        let (local, apps) = (d.path().join("local"), d.path().join("usr/share/applications"));
        std::fs::create_dir_all(&apps).unwrap();
        let put = |n: &str, desc: &str, files: &str| { let p = local.join(n); std::fs::create_dir_all(&p).unwrap(); std::fs::write(p.join("desc"), desc).unwrap(); std::fs::write(p.join("files"), files).unwrap(); };
        put("vlc-3-1", "%NAME%\nvlc\n\n%VERSION%\n3-1\n\n%SIZE%\n2049\n\n%INSTALLDATE%\n77\n\n%REASON%\n1\n\n%DEPENDS%\nqt>=6\nlua\n\n%LICENSE%\nGPL\n", "%FILES%\nusr/\nusr/share/applications/\nusr/share/applications/a.desktop\nusr/share/applications/org.vlc.desktop\nusr/share/applications/z.desktop\nusr/share/b\n");
        put("bash-5-1", "%NAME%\nbash\n\n%VERSION%\n5-1\n", "%FILES%\nusr/\n");
        put("half-1-1", "", "");
        std::fs::write(local.join("ALPM_DB_VERSION"), "9").unwrap();
        // Nothing of pacman's, but there where it would be. Reading them would never end.
        for n in ["link-1-1", "pipe-1-1"] { std::fs::create_dir_all(local.join(n)).unwrap(); }
        std::os::unix::fs::symlink("/dev/zero", local.join("link-1-1/desc")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(local.join("pipe-1-1/desc")).status().unwrap().success());
        for (n, more) in [("a", ""), ("org.vlc", "Name[zh]=播放器\nCategories=AudioVideo;Player;\nIcon=vlc\n"), ("z", "NoDisplay=true\n")] { std::fs::write(apps.join(format!("{n}.desktop")), format!("#\n[Desktop Entry]\nType=Application\nName=X\nExec=x\n{more}[Desktop Action new]\nName=no\n")).unwrap(); }
        let v = packages(&local, d.path());
        assert_eq!((v.len(), v[0].name.as_str(), v[0].entry.as_ref(), v[0].along), (2, "bash", None, false));
        assert_eq!((v[1].size, v[1].time, v[1].along, v[1].needs.as_str(), v[1].licence.as_str()), (3, 77, true, "qt lua", "GPL"));
        let e = v[1].entry.clone().unwrap();
        assert_eq!((e.file, e.icon.as_str(), e.cat), (apps.join("org.vlc.desktop"), "vlc", 4));
        assert!(packages(&d.path().join("no"), d.path()).is_empty());
    }
    #[test]
    fn some_are_left_alone() {
        let mut v = ["linux", "linux-headers", "nvidia-open", "foo", "gnome-shell", "vim"].map(|n| Own { name: n.into(), groups: if n.starts_with("gnome") { vec!["x".into(), "gnome".into()] } else { vec![] }, ..Default::default() });
        hold(&mut v, "IgnorePkg = linux\nIgnorePkg = nvidia-*\nIgnorePkg = foo\nIgnoreGroup = gn?me\n");
        assert_eq!(v.iter().filter(|o| o.held).map(|o| o.name.as_str()).collect::<Vec<_>>(), ["linux", "nvidia-open", "foo", "gnome-shell"]);
        hold(&mut v, "");
        assert!(v.iter().all(|o| !o.held) && package("%NAME%\na\n\n%GROUPS%\ng\nh\n").unwrap().groups == ["g", "h"]);
    }
    #[test]
    fn entries_in_the_users_language() {
        let s = "[Desktop Entry]\nType=Application\nExec=x\nName=Files\nName[zh_CN]=文件\nComment[de]=x\n";
        assert_eq!((shown(s, &["zh_CN".into()]).unwrap().title.as_str(), shown(s, &[]).unwrap().title.as_str(), shown(s, &["zh_CN".into()]).unwrap().about.as_str()), ("文件", "Files", ""));
        for bad in ["", "[Desktop Entry]\nName=x\nExec=x\n", "[Desktop Entry]\nType=Application\nName=x\n", "[Desktop Entry]\nType=Application\nExec=x\n", "Type=Application\nName=x\nExec=x"] { assert_eq!(shown(bad, &[]), None, "{bad}"); }
    }
    #[test]
    fn what_flatpak_noted_is_read() {
        let mut d = b"flathub\0abc\0\0\0\0\0".to_vec();
        d.extend(4_000_000u64.to_be_bytes()); d.extend(b"previous-ids\0\0\0\0\0as\x0d\0\0\0\0appdata-version\x001.0.176\0\0s\x10");
        // It's at a multiple of eight, as flatpak writes it.
        let at = memchr(&d, b"appdata-version\0").unwrap(); let gap = at.next_multiple_of(8) - at; d.splice(at..at, vec![0; gap]);
        assert_eq!((size(&d), said(&d, "appdata-version").as_str(), said(&d, "appdata-name").as_str()), (3907, "1.0.176", ""));
        for n in 0..d.len() { size(&d[..n]); said(&d[..n], "appdata-version"); }
    }
    /// cargo test --release -p simi -- --ignored --nocapture whats_here
    #[test]
    #[ignore = "reads this system"]
    fn whats_here() {
        for _ in 0..3 { let t = std::time::Instant::now(); let v = all(); println!("{} installed, {} in the menu, {:.1} ms", v.len(), v.iter().filter(|o| o.entry.is_some()).count(), t.elapsed().as_secs_f32() * 1000.0); }
        for o in all().iter().filter(|o| o.flat || o.name == "firefox") { println!("{o:?}"); }
    }
}
