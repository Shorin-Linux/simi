//! What a program that's removed has written into the user's home. Only names say whose that is, so what isn't called just like the program isn't chosen, only shown. Nothing here removes anything but `away`, and that only puts it into the trash.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};


use crate::home::{self, Kept};
use crate::pacman::{self, Local, read_text};

/// Something it has written: where, how many bytes, and whether it's called just like the program.
#[derive(Clone, PartialEq, Debug)]
pub struct Left { pub path: PathBuf, pub size: u64, pub sure: bool }

/// Never to be touched, whatever is called like that: keys, shells, what other programs share, and what holds everything. Below those that end with a slash single things may be.
const NEVER: &[&str] = &[
    ".ssh", ".gnupg", ".pki", ".password-store", ".aws", ".azure", ".kube", ".docker", ".netrc", ".bashrc", ".bash_profile", ".bash_logout", ".bash_history", ".zshrc", ".zsh_history", ".zprofile", ".zshenv", ".profile", ".xinitrc", ".xprofile", ".Xauthority", ".ICEauthority", ".xsession-errors", ".gitconfig", ".gtkrc-2.0",
    ".config/user-dirs.dirs", ".config/user-dirs.locale", ".config/mimeapps.list", ".config/dconf", ".config/fontconfig", ".config/gtk-3.0", ".config/gtk-4.0", ".config/qt5ct", ".config/qt6ct", ".config/Kvantum", ".config/systemd", ".config/environment.d", ".config/pulse", ".config/pipewire", ".config/wireplumber", ".config/dbus-1", ".config/shorin-pac", ".config/fish", ".config/nvim", ".config/simi", ".config/autostart/",
    ".cache/fontconfig", ".cache/mesa_shader_cache", ".cache/mesa_shader_cache_db", ".cache/radv_builtin_shaders", ".cache/thumbnails", ".cache/paru", ".cache/yay", ".cache/pacman", ".cache/shorin-pac", ".cache/pip", ".cache/go-build", ".cache/cargo", ".cache/simi",
    ".local/share/Trash", ".local/share/keyrings", ".local/share/flatpak", ".local/share/mime", ".local/share/icons", ".local/share/fonts", ".local/share/themes", ".local/share/applications/", ".local/share/systemd", ".local/share/gvfs-metadata", ".local/share/pacman", ".local/state/wireplumber", ".local/state/simi",
    ".local/share/", ".local/state/", ".local/bin", ".local/lib", ".themes", ".icons", ".fonts", ".mozilla/", ".var/app/", ".var/", ".local/", ".config/", ".cache/", ".miyu", "Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "Public", "Templates",
];
/// Where every program has something of its own.
const PLACES: [&str; 6] = [".config", ".cache", ".local/share", ".local/state", ".config/autostart", ".local/share/applications"];
/// Names that say nothing about whose something is.
const ANYBODYS: &str = " linux arch tool tools client app apps desktop the and for with gnu gtk qt git bin lib libs x86 wine proton official unofficial free open source software program launcher manager viewer player editor plugin plugins theme themes common core data config cache shared update updater browser terminal music video image images photo photos office mail calendar notes files file system user users org com net io github gitlab electron python node java default main test ";
/// What packages have at their end that says nothing about the program.
const ENDS: [&str; 18] = ["-git", "-bin", "-appimage", "-electron", "-wayland", "-qt", "-gtk", "-nightly", "-beta", "-dev", "-stable", "-desktop", "-app", "-cli", "-gui", "-cn", "-fresh", "-still"];
/// Those of them that say it's another edition, which may be there beside the usual one.
const EDITIONS: [&str; 3] = ["-nightly", "-beta", "-dev"];
/// At least so long is a name that something else may begin with.
const LONG: usize = 4;
/// No more than so many are shown. The largest home has fewer.
const MOST: usize = 40;

/// What a program goes by: its package's names, and those of its menu entries. In small letters.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Names(Vec<String>, /** What's called like it at first has to go on with something that's no letter, and another edition is another program. */ bool, /** What the other editions may go by. */ Vec<String>);
impl Names {
    fn add(&mut self, n: &str) {
        let n = n.trim().to_lowercase().replace(' ', "-");
        let (mut n, mut perhaps) = (n.as_str(), false);
        loop {
            let v = if perhaps { &mut self.2 } else { &mut self.0 };
            if n.chars().count() > 1 && !n.starts_with('.') && !n.contains('/') && !ANYBODYS.contains(&format!(" {n} ")) && !v.iter().any(|o| o == n) { v.push(n.into()); }
            match ENDS.iter().find_map(|e| Some((n.strip_suffix(e)?, e))) { Some((r, e)) => { n = r; perhaps |= self.1 && EDITIONS.contains(e); } None => return }
        }
    }
    fn all(self) -> impl Iterator<Item = String> { self.0.into_iter().chain(self.2) }
    pub fn package(&mut self, name: &str) { self.add(name); }
    /// A menu entry, by its file's name and what's in it.
    pub fn entry(&mut self, file: &str, text: &str) {
        let id = file.trim_end_matches(".desktop");
        self.add(id);
        // The last part of a name like org.kde.krita.
        if id.matches('.').count() >= 2 && let Some((_, n)) = id.rsplit_once('.') { self.add(n); }
        for l in text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('[')) {
            if let Some((k, v)) = l.split_once('=') && matches!(k.trim(), "Name" | "StartupWMClass") { self.add(v); }
        }
    }
    /// Whether something with this name is this program's: surely, perhaps, or not.
    fn fits(&self, file: &str) -> Option<bool> {
        let (n, root) = called(file);
        let n = n.as_str();
        if self.0.iter().any(|o| *o == n || *o == root) { return Some(true); }
        if self.2.iter().any(|o| *o == n || *o == root) { return Some(false); }
        self.0.iter().any(|o| o.len() >= LONG && n.strip_prefix(o.as_str()).is_some_and(|r| !self.1 || !r.starts_with(char::is_alphanumeric))).then_some(false)
    }
}

/// What a file or a folder there is called, and the same without what settings that are one file have at their end.
fn called(file: &str) -> (String, String) {
    let n = file.trim_start_matches('.').to_lowercase().replace(' ', "-");
    let n = n.trim_end_matches(".desktop");
    let root = ["rc", ".conf", ".ini", ".json", ".toml", ".yaml", ".yml", ".cfg", ".config", ".log", ".db"].iter().find_map(|e| n.strip_suffix(e)).unwrap_or(n);
    (n.into(), root.into())
}

/// Whether that's something of the user's own that may go: nothing that's protected, nothing that leads elsewhere, on the way there or itself, and nothing another disk is at.
pub fn is_fair(home: &Path, p: &Path) -> bool {
    let Ok(rest) = p.strip_prefix(home) else { return false };
    let Some(s) = rest.to_str().filter(|s| !s.is_empty()) else { return false };
    if rest.components().any(|c| !matches!(c, std::path::Component::Normal(_))) { return false; }
    if NEVER.iter().any(|n| match n.strip_suffix('/') { Some(n) => s == n || n.starts_with(&format!("{s}/")), None => s == *n || s.starts_with(&format!("{n}/")) || n.starts_with(&format!("{s}/")) }) { return false; }
    let Ok(top) = home.symlink_metadata() else { return false };
    let mut at = home.to_path_buf();
    for c in rest.components() {
        at.push(c);
        if !at.symlink_metadata().is_ok_and(|m| (m.is_dir() || at == p && m.is_file()) && m.dev() == top.dev() && m.uid() == top.uid()) { return false; }
    }
    true
}

/// Where something is mounted, as the kernel lists it: a disk, or a folder that's somewhere else as well.
fn mounts() -> Vec<PathBuf> { mounted(&std::fs::read("/proc/self/mountinfo").unwrap_or_default()) }
fn mounted(list: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    list.split(|b| *b == b'\n').filter_map(|l| l.split(|b| *b == b' ').nth(4)).map(|p| {
        let (mut v, mut i) = (vec![], 0);
        // Blanks and the like come as three digits.
        while i < p.len() { match p.get(i + 1..i + 4).filter(|_| p[i] == b'\\').and_then(|n| u8::from_str_radix(std::str::from_utf8(n).ok()?, 8).ok()) { Some(b) => { v.push(b); i += 4; } None => { v.push(p[i]); i += 1; } } }
        PathBuf::from(std::ffi::OsString::from_vec(v))
    }).collect()
}
/// Whether all of it is where it seems to be. Something that's mounted in there would go along, and so would a part of the disk that's kept by itself, as btrfs has them, which only shows by its number. What can't be looked into counts as one, but what goes away meanwhile doesn't matter.
fn is_whole(p: &Path, mounts: &[PathBuf], stop: &AtomicBool) -> bool {
    use std::io::{Error, ErrorKind};
    let (Ok(real), Ok(top)) = (p.canonicalize(), p.symlink_metadata()) else { return false };
    if mounts.iter().any(|m| m.starts_with(&real)) { return false; }
    let is_gone = |e: &Error| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
    // None if it's gone.
    let folder = |e: Result<std::fs::DirEntry, Error>| -> Result<Option<PathBuf>, Error> { let e = e?; if !e.file_type()?.is_dir() { return Ok(None); } if e.metadata()?.dev() == top.dev() { Ok(Some(e.path())) } else { Err(ErrorKind::CrossesDevices.into()) } };
    let mut v = if top.is_dir() { vec![real] } else { vec![] };
    while let Some(d) = v.pop() {
        if stop.load(Relaxed) { return false; }
        let all = match std::fs::read_dir(&d) { Ok(a) => a, Err(e) if is_gone(&e) => continue, Err(_) => return false };
        for e in all { match folder(e) { Ok(f) => v.extend(f), Err(e) if is_gone(&e) => {} Err(_) => return false } }
    }
    true
}

/// What's there. `others` are what everything goes by that stays.
pub fn find(home: &Path, own: &Names, others: &HashSet<String>, stop: &AtomicBool) -> Vec<Left> {
    let mut v: Vec<(PathBuf, bool)> = vec![];
    let mut look = |d: &Path, dots: bool| for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(n) = name.to_str().filter(|n| !dots || n.starts_with('.')) else { continue };
        let Some(sure) = own.fits(n) else { continue };
        // Another program goes by that name as well, or by a longer one that fits better.
        let (small, root) = called(n);
        if others.contains(&small) || others.contains(&root) || !sure && others.iter().any(|o| o.len() >= LONG && small.starts_with(o.as_str()) && !own.0.iter().any(|w| w.starts_with(o.as_str()))) { continue; }
        if is_fair(home, &e.path()) { v.push((e.path(), sure)); }
    };
    for p in PLACES { look(&home.join(p), false); }
    look(home, true);
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let m = mounts();
    v.retain(|(p, _)| is_whole(p, &m, stop));
    v.truncate(MOST);
    v.into_iter().map(|(path, sure)| Left { size: crate::trash::total_size(&path, stop).0, path, sure }).collect()
}

/// What packages that are installed go by, without these.
pub fn others(locals: &[Local], but: &[String]) -> HashSet<String> {
    let mut n = Names::default();
    for l in locals.iter().filter(|l| !but.contains(&l.name)) { n.package(&l.name); }
    n.0.into_iter().collect()
}
/// What a package goes by, while it's still installed.
pub fn names(l: &Local) -> Names {
    let mut n = Names::default();
    n.package(&l.name);
    for e in crate::pacman::entries(&l.name, &l.version) { if let Some(f) = e.file_name().and_then(|f| f.to_str()) { n.entry(f, &crate::pacman::read_text(&e).unwrap_or_default()); } }
    n
}
/// What AppImages that are installed go by.
pub fn images() -> HashSet<String> { home::all().iter().flat_map(|k| image(k, false).all()).collect() }
/// What an AppImage goes by. `all`: also by what it says itself, which it has to be opened for.
fn image(k: &Kept, all: bool) -> Names {
    let mut n = Names(vec![], true, vec![]);
    for (f, text) in k.entries(all) { n.entry(&f, &text); }
    n
}
/// A name that Electron makes a folder of: who it's from, if it says so, and what it's called.
fn folder(s: &str) -> Option<(Option<&str>, &str)> {
    let fine = |s: &&str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\']) && !s.chars().any(char::is_control);
    match s.split_once('/') { Some((by, n)) => Some((Some(by).filter(|b| b.strip_prefix('@').is_some_and(|b| fine(&b))), Some(n).filter(fine)?)).filter(|f| f.0.is_some()), None => Some((None, Some(s).filter(fine)?)) }
}
/// What an AppImage has left. Nobody lists its files, and everybody can call one as they like. So whatever any other program could go by isn't its own: packages, other AppImages, what's in the menu, and what can be run.
pub fn of_image(home: &Path, k: &Kept, stop: &AtomicBool) -> Vec<Left> {
    let (mut own, mut theirs) = (image(k, true), Names::default());
    let mut others = others(&pacman::locals(), &[]);
    let said = k.settings();
    let mut taken = false;
    for o in home::all().iter().filter(|o| o.id() != k.id()) {
        others.extend(image(o, true).all());
        let s = o.settings();
        taken |= s.is_some() && s == said;
        if let Some((None, n)) = s.as_deref().and_then(folder) { theirs.add(n); }
    }
    let files = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
    // What starts it is its own, whatever that's called. Ours goes anyway.
    let mut starts: Vec<(PathBuf, bool)> = vec![];
    for d in qingqi::data_dirs().into_iter().map(|d| d.join("applications")).chain([home.join(PLACES[5])]) {
        for f in files(d).filter(|f| f.extension().is_some_and(|e| e == "desktop")) {
            let (Some(text), Some(n)) = (read_text(&f), f.file_name().and_then(|n| n.to_str())) else { continue };
            match k.is_started_by(&text) { Some(sure) => if f != k.menu() { starts.push((f, sure)); }, None if f == k.menu() => {} None => theirs.entry(n, &text) }
        }
    }
    starts.extend(files(home.join(PLACES[4])).filter_map(|f| { let sure = k.is_started_by(&read_text(&f)?)?; Some((f, sure)) }));
    let file = k.file();
    for d in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain(["/usr/bin".into(), "/usr/local/bin".into(), home.join(".local/bin"), home.join(".cargo/bin"), home.join("bin")]).collect::<HashSet<_>>() {
        others.extend(files(d).filter(|f| !(f.read_link().is_ok_and(|t| t == file) || f.is_symlink() && f.canonicalize().is_ok_and(|f| f == file))).filter_map(|f| Some(f.file_name()?.to_str()?.to_lowercase())));
    }
    others.extend(theirs.0);
    let said = said.as_deref().and_then(folder).filter(|_| !taken);
    if let Some((None, n)) = said { own.add(n); }
    // While it runs it's somewhere else, and some have themselves started from there.
    let is_own = |p: &Path| !(p.starts_with(home.join(PLACES[4])) || p.starts_with(home.join(PLACES[5]))) || read_text(p).is_some_and(|t| t.contains("/.mount_"));
    let mut v = find(home, &own, &others, stop);
    v.retain(|l| is_own(&l.path) && l.path != k.menu() && !starts.iter().any(|s| s.0 == l.path));
    let m = mounts();
    // The same program may be there as a package too, with the same folder.
    let alone = !own.0.iter().any(|n| others.contains(n)) && !said.is_some_and(|(_, n)| others.contains(&called(n).0));
    let named = if let Some((Some(by), n)) = said { [".config", ".cache"].map(|d| home.join(d).join(by).join(n)).to_vec() } else { vec![] };
    let more = starts.into_iter().chain(named.into_iter().map(|p| (p, alone))).filter(|(p, _)| is_fair(home, p)).chain(k.beside().into_iter().map(|p| (p, false)));
    v.extend(more.filter(|(p, _)| is_whole(p, &m, stop)).map(|(path, sure)| Left { size: crate::trash::total_size(&path, stop).0, path, sure }));
    // Its user may have put the file somewhere else, and goes on with all of that there.
    if !k.clone().know() { for l in &mut v { l.sure = false; } }
    v.sort_by(|a, b| b.sure.cmp(&a.sure).then_with(|| a.path.cmp(&b.path)));
    v.dedup_by(|a, b| a.path == b.path);
    v
}
/// What flatpak keeps for a program.
pub fn of_flat(home: &Path, id: &str, stop: &AtomicBool) -> Vec<Left> {
    let path = home.join(".var/app").join(id);
    if !crate::flat::is_id(id) || !is_fair(home, &path) || !is_whole(&path, &mounts(), stop) { return vec![]; }
    vec![Left { size: crate::trash::total_size(&path, stop).0, path, sure: true }]
}

/// Puts them into the trash, each looked at once more. How many couldn't be. `image`: the AppImage they're of, which may have some beside it.
pub fn away(home: &Path, v: &[PathBuf], image: Option<&Path>, log: &dyn Fn(&str)) -> usize {
    v.iter().filter(|p| {
        // Gone already is as good.
        if p.symlink_metadata().is_err() { return false; }
        let r = if (is_fair(home, p) || image.is_some_and(|f| home::is_beside(f, p))) && is_whole(p, &mounts(), &AtomicBool::new(false)) { crate::trash::delete(p).map(|_| ()).map_err(|e| e.to_string()) } else { Err("?".into()) };
        log(&crate::formats::clean(&format!("trash: {}{}", p.display(), r.as_ref().err().map_or(String::new(), |e| format!(": {e}")))));
        r.is_err()
    }).count()
}

/// As it's shown: from the home on, with nothing in it that can't be seen.
pub fn shown(home: &Path, p: &Path) -> String {
    let s = p.strip_prefix(home).map_or_else(|_| p.display().to_string(), |r| format!("~/{}", r.display()));
    s.chars().map(|c| if crate::formats::is_unseen(c) { '\u{fffd}' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home() -> (tempfile::TempDir, PathBuf) { let d = tempfile::tempdir().unwrap(); let h = d.path().canonicalize().unwrap(); (d, h) }
    fn put(h: &Path, f: &str) { let p = h.join(f); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, "12345").unwrap(); }
    fn named(v: &[&str]) -> Names { let mut n = Names::default(); for x in v { n.package(x); } n }

    #[test]
    fn by_its_name() {
        let (_d, h) = home();
        for f in [".config/kritarc", ".config/kritadisplayrc", ".local/share/krita/a/b", ".config/other/krita", ".cache/krita/x", ".kritb", ".krita", ".config/krita-ai/x", ".config/Krita Studio", "krita", "Documents/krita/x"] { put(&h, f); }
        let v = find(&h, &named(&["krita"]), &HashSet::new(), &AtomicBool::new(false));
        let of = |sure| v.iter().filter(|l| l.sure == sure).map(|l| l.path.strip_prefix(&h).unwrap().to_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(of(true), [".cache/krita", ".config/kritarc", ".krita", ".local/share/krita"]);
        assert_eq!(of(false), [".config/Krita Studio", ".config/krita-ai", ".config/kritadisplayrc"]);
        assert_eq!(v[0].size, 5);
        // What belongs to one that stays.
        let v = find(&h, &named(&["krita"]), &["krita-ai".to_owned()].into(), &AtomicBool::new(false));
        assert!(!v.iter().any(|l| l.path.ends_with("krita-ai")) && v.len() == 6);
    }
    #[test]
    fn names_say_what_it_is() {
        let mut n = named(&["visual-studio-code-bin"]);
        n.entry("code.desktop", "[Desktop Entry]\nName=Visual Studio Code\nStartupWMClass=Code\n[Desktop Action x]\nName=New Window\n");
        assert_eq!(n.0, ["visual-studio-code-bin", "visual-studio-code", "code"]);
        let mut n = named(&["krita-git"]);
        n.entry("org.kde.krita.desktop", "");
        assert_eq!(n.0, ["krita-git", "krita", "org.kde.krita"]);
        // Those would fit everything.
        assert_eq!(named(&["music", "a", "app-bin", "..", ".ssh", "a/b", ""]).0, ["app-bin"]);
        let n = named(&["qq", "vim"]);
        assert_eq!((n.fits("QQ"), n.fits("qqmusic"), n.fits(".vimrc"), n.fits("vimiv"), n.fits("gvim")), (Some(true), None, Some(true), None, None));
    }
    #[test]
    fn never_those() {
        let (_d, h) = home();
        for f in [".ssh/id", ".config/fish/config.fish", ".config/mimeapps.list", ".config/systemd/user/x.service", ".local/share/keyrings/x", ".local/share/applications/x.desktop", ".config/autostart/x.desktop", "Documents/x", ".mozilla/firefox/x", ".config/x/y", ".var/app/org.a.b/x", ".bashrc", "x"] { put(&h, f); }
        let ok = |p: &str| is_fair(&h, &h.join(p));
        for no in ["", ".", "..", "../x", ".config", ".config/", ".config/../.ssh", ".ssh", ".ssh/id", ".config/fish", ".config/fish/config.fish", ".config/mimeapps.list", ".config/systemd", ".local", ".local/share", ".local/share/applications", ".local/share/keyrings/x", ".config/autostart", "Documents", "Documents/x", ".var", ".var/app", ".bashrc", ".mozilla", "not/there"] { assert!(!ok(no), "{no}"); }
        for yes in [".local/share/applications/x.desktop", ".config/autostart/x.desktop", ".config/x", ".var/app/org.a.b", ".mozilla/firefox", "x"] { assert!(ok(yes), "{yes}"); }
        assert!(!is_fair(&h, Path::new("/etc")) && !is_fair(&h, &h.parent().unwrap().join("other")));
        // Links, on the way there or at the end.
        std::os::unix::fs::symlink(h.join("Documents"), h.join(".config/krita")).unwrap();
        std::os::unix::fs::symlink(h.join("Documents"), h.join(".cache")).unwrap();
        put(&h, "Documents/krita/x");
        assert!(!ok(".config/krita") && !ok(".cache/krita") && find(&h, &named(&["krita"]), &HashSet::new(), &AtomicBool::new(false)).is_empty());
        assert_eq!(away(&h, &[h.join(".ssh"), h.join(".config/krita"), h.join("gone")], None, &|_| {}), 2);
        assert!(h.join(".ssh/id").exists() && h.join("Documents/krita/x").exists());
    }
    #[test]
    fn what_an_appimage_leaves() {
        let (_d, h) = home();
        let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "manager::left::tests::inside", "--ignored", "--nocapture"]).env("SIMI_HOME", &h).env("HOME", &h).env("XDG_DATA_HOME", h.join(".local/share")).env("XDG_CONFIG_HOME", h.join(".config")).env("XDG_DATA_DIRS", h.join("system")).env("PATH", format!("{}:/usr/bin", h.join("path").display())).env("LANG", "C").output().unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("1 passed"), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
    #[test]
    #[ignore = "run by what_an_appimage_leaves"]
    fn inside() {
        let Some(h) = std::env::var_os("SIMI_HOME").map(PathBuf::from) else { return };
        let no = AtomicBool::new(false);
        let k = home::tests::install("1.0", "Foo Pad", "X-Settings=@foo/pad-desktop\n");
        let (app, starts) = (k.file(), format!("[Desktop Entry]\nType=Application\nName=x\nExec={} --hidden\n", k.file().display()));
        let text = |p: &str, s: &str| { put(&h, p); std::fs::write(h.join(p), s).unwrap(); };
        for f in [".config/Foo Pad/a", ".cache/foo-pad/a", ".config/foo-pad-updater/a", ".config/foo-padding/a", ".config/foo/a", ".config/pad/a", ".config/@foo/pad-desktop/a", ".config/@foo/other/a", ".local/share/org.foo.foo-pad/a", "AppImages/Foo-Pad.AppImage.home/a", "AppImages/Foo-Pad.AppImage.config", "Documents/foo-pad/a", ".foo-pad/a", ".foo-padrc", ".config/foo-pad.conf"] { put(&h, f); }
        for (f, s) in [(".config/autostart/any.desktop", &*starts), (".config/autostart/foo-pad.desktop", "[Desktop Entry]\nExec=/usr/bin/other\n"), (".config/autostart/Foo Pad.desktop", "[Desktop Entry]\nExec=/tmp/.mount_FooPadx1y2/foo\n"), (".local/share/applications/mine.desktop", &*starts), (".local/share/applications/foo-pad-tool.desktop", "[Desktop Entry]\nType=Application\nName=Tool\nExec=/usr/bin/true\n")] { text(f, s); }
        let of = |sure: bool| of_image(&h, &k, &no).into_iter().filter(|l| l.sure == sure).map(|l| l.path.strip_prefix(&h).unwrap().to_str().unwrap().to_owned()).collect::<Vec<_>>();
        let own = [".cache/foo-pad", ".config/@foo/pad-desktop", ".config/Foo Pad", ".config/autostart/Foo Pad.desktop", ".config/autostart/any.desktop", ".config/foo-pad.conf", ".foo-pad", ".foo-padrc", ".local/share/applications/mine.desktop", ".local/share/org.foo.foo-pad"];
        assert_eq!(of(true), own);
        assert_eq!(of(false), [".config/foo-pad-updater", "AppImages/Foo-Pad.AppImage.home"]);
        assert!(k.menu().is_file() && of_image(&h, &k, &no).iter().all(|l| l.size > 0));
        // Something else goes by that name as well: something to run, in the menu, or another AppImage. What's surely its own is still found.
        let named = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let surely = named(&[".config/autostart/any.desktop", ".local/share/applications/mine.desktop"]);
        for (f, s) in [("path/foo-pad", ""), (".local/bin/foo-pad", ""), ("system/applications/other.desktop", "[Desktop Entry]\nName=Foo Pad\nExec=/usr/bin/true\n"), ("system/applications/foo-pad.desktop", "")] {
            text(f, s);
            let v = of(true);
            assert!(surely.iter().all(|p| v.contains(p)) && !v.iter().any(|p| [".config/@foo/pad-desktop", ".config/Foo Pad", ".cache/foo-pad", ".foo-pad", ".foo-padrc", ".config/foo-pad.conf"].contains(&p.as_str())), "{f} {v:?}");
            assert!(of(false).contains(&".config/@foo/pad-desktop".to_owned()), "{f}");
            std::fs::remove_file(h.join(f)).unwrap();
        }
        // What's only told of it isn't its own, and what runs something else isn't even shown.
        for (n, e) in [("save", "/h/save --but FILE"), ("sync", "sh -c \"/h/sync; FILE\""), ("sum", "/h/check FILE.sum")] { text(&format!(".config/autostart/{n}.desktop"), &format!("[Desktop Entry]\nName=x\nExec={}\n", e.replace("FILE", &app.display().to_string()))); }
        assert_eq!((of(true), of(false)), (named(&own), named(&[".config/autostart/save.desktop", ".config/foo-pad-updater", "AppImages/Foo-Pad.AppImage.home"])));
        // A link to the file itself is nobody else.
        std::os::unix::fs::symlink(&app, h.join(".local/bin/foo-pad")).unwrap();
        assert_eq!(of(true), own);
        let other = home::tests::install("2.0", "Foo Pad Next", "X-Settings=@foo/pad-desktop\n");
        assert!(!of(true).contains(&own[1].to_owned()));
        home::remove(&other, &no).unwrap();
        // Another edition has its own, and the usual one may be there as well.
        let beta = home::tests::install("1.0", "Bar Pad Beta", "");
        for f in [".config/Bar Pad/a", ".config/Bar Pad Beta/a"] { put(&h, f); }
        assert_eq!(of_image(&h, &beta, &no).into_iter().map(|l| (l.path.strip_prefix(&h).unwrap().to_str().unwrap().to_owned(), l.sure)).collect::<Vec<_>>(), [(".config/Bar Pad Beta".to_owned(), true), (".config/Bar Pad".into(), false)]);
        home::remove(&beta, &no).unwrap();
        // While it's installed, a package that's called like it leaves its folders alone.
        assert!(images().contains("foo-pad"));
        assert!(!find(&h, &named_(&["foo-pad"]), &images(), &no).iter().any(|l| l.sure));
        // Without its file there's only what we know of it.
        std::fs::rename(&app, h.join("away")).unwrap();
        assert!(of(true).is_empty() && of(false).contains(&own[2].to_owned()));
        std::fs::rename(h.join("away"), &app).unwrap();
        // What's beside it only goes as something of it, and nothing else there does.
        let b = h.join("AppImages/Foo-Pad.AppImage.home");
        assert_eq!(away(&h, &[h.join("AppImages/Foo-Pad.AppImage.config"), h.join("Documents/foo-pad")], Some(&app), &|_| {}), 1);
        std::fs::create_dir_all(h.join("Documents/foo-pad")).unwrap();
        std::os::unix::fs::symlink(h.join("Documents"), h.join("AppImages/X.AppImage.home")).unwrap();
        assert!(!home::is_beside(&h.join("AppImages/X.AppImage"), &h.join("AppImages/X.AppImage.home")));
        assert_eq!(away(&h, std::slice::from_ref(&b), Some(&app), &|_| {}), 0);
        assert!(!b.exists() && h.join(".local/share/Trash/files/Foo-Pad.AppImage.home/a").exists());
    }
    fn named_(v: &[&str]) -> Names { named(v) }
    #[test]
    fn what_electron_may_call_a_folder() {
        for (s, want) in [("Foo", Some((None, "Foo"))), ("@a/b c", Some((Some("@a"), "b c"))), ("a/b", None), ("@a/b/c", None), ("..", None), ("@../x", None), ("@a/..", None), ("@/x", None), ("@a/", None), ("", None), (".ssh", None), ("a\nb", None), ("@a/.", None)] { assert_eq!(folder(s), want, "{s:?}"); }
    }
    /// The test itself once more, where one folder is another one and one is on another disk.
    #[test]
    fn what_is_mounted_in_there_stays() {
        const ME: &str = "manager::left::tests::what_is_mounted_in_there_stays";
        let all = [".local/share/Steam/a/steamapps", ".cache/steam/x y", ".steam", ".config/steam/a", ".var/app/com.valvesoftware.Steam/data"];
        let Some(h) = std::env::var_os("SIMI_MOUNTED").map(PathBuf::from) else {
            let (_d, h) = home();
            for p in all { put(&h, &format!("{p}/own")); }
            put(&h, "other/game");
            let at = |p: &str| h.join(p);
            let mut c = std::process::Command::new("bwrap");
            c.args(["--dev-bind", "/", "/"]);
            for p in [0, 2, 4] { c.arg("--bind").arg(at("other")).arg(at(all[p])); }
            c.arg("--tmpfs").arg(at(all[1])).arg("--setenv").arg("SIMI_MOUNTED").arg(&h).arg("--setenv").arg("HOME").arg(&h).arg("--setenv").arg("XDG_DATA_HOME").arg(at("data")).arg("--");
            // Not inside every other container.
            if !c.arg("true").output().is_ok_and(|o| o.status.success()) { return; }
            let mut c2 = std::process::Command::new("bwrap");
            c2.args(c.get_args().take(c.get_args().count() - 1)).arg(std::env::current_exe().unwrap()).args([ME, "--exact", "--nocapture"]);
            let o = c2.output().unwrap();
            assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("1 passed"), "{}", String::from_utf8_lossy(&o.stderr));
            assert!(h.join("other/game").exists() && all.iter().all(|p| h.join(p).join("own").exists()));
            return;
        };
        let no = AtomicBool::new(false);
        let v = find(&h, &named(&["steam"]), &HashSet::new(), &no);
        assert_eq!(v.iter().map(|l| l.path.strip_prefix(&h).unwrap().to_str().unwrap()).collect::<Vec<_>>(), [".config/steam"]);
        assert!(of_flat(&h, "com.valvesoftware.Steam", &no).is_empty());
        // Those that were chosen before that was mounted.
        assert_eq!(away(&h, &[h.join(".local/share/Steam"), h.join(".cache/steam"), h.join(".steam"), h.join(".var/app/com.valvesoftware.Steam")], None, &|_| {}), 4);
        // One that nobody lists, as btrfs has them, is seen by its number.
        assert!(!is_whole(&h.join(".cache/steam"), &[], &no) && is_whole(&h.join(".config/steam"), &[], &no));
    }
    /// A program that still runs makes and removes files all the time.
    #[test]
    fn what_goes_away_meanwhile() {
        let (_d, h) = home();
        for n in 0..200 { put(&h, &format!(".cache/a/{n}/b/c")); }
        let (no, over) = (AtomicBool::new(false), AtomicBool::new(false));
        let p = h.join(".cache/a");
        std::thread::scope(|s| {
            let busy = s.spawn(|| { let mut n = 0; while !over.load(Relaxed) { let d = p.join((n % 200).to_string()); std::fs::remove_dir_all(&d).unwrap(); if n % 3 == 0 { std::fs::write(&d, "").unwrap(); std::fs::remove_file(&d).unwrap(); } std::fs::create_dir_all(d.join("b/c")).unwrap(); n += 1; } n });
            let all = (0..300).filter(|_| is_whole(&p, &[], &no)).count();
            over.store(true, Relaxed);
            assert!(busy.join().unwrap() > 100);
            assert_eq!(all, 300);
        });
        std::fs::remove_dir_all(&p).unwrap();
        assert!(!is_whole(&p, &[], &no));
    }
    #[test]
    fn where_something_is_mounted() {
        let l = b"36 35 98:0 /mnt1 /mnt\\0402/a\\134b rw,noatime master:1 - ext3 /dev/root rw\n37 35 0:5 / /h/x\\011y rw - tmpfs t rw\n\nbad\n";
        assert_eq!(mounted(l), [Path::new("/mnt 2/a\\b"), Path::new("/h/x\ty")]);
        assert!(mounts().contains(&PathBuf::from("/")));
    }
    #[test]
    fn odd_names() {
        let h = Path::new("/h");
        assert_eq!(shown(h, &h.join(".config/a\u{202e}b\nc")), "~/.config/a\u{fffd}b\u{fffd}c");
        assert_eq!(shown(h, Path::new("/x/y")), "/x/y");
        assert!(of_flat(h, "../../x", &AtomicBool::new(false)).is_empty());
    }
}
