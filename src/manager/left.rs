//! What a program that's removed has written into the user's home. Only names say whose that is, so what isn't called just like the program isn't chosen, only shown. Nothing here removes anything but `away`, and that only puts it into the trash.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use bowu_core::ops::Progress;

use crate::pacman::Local;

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
/// At least so long is a name that something else may begin with.
const LONG: usize = 4;
/// No more than so many are shown. The largest home has fewer.
const MOST: usize = 40;

/// What a program goes by: its package's names, and those of its menu entries. In small letters.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Names(Vec<String>);
impl Names {
    fn add(&mut self, n: &str) {
        let n = n.trim().to_lowercase().replace(' ', "-");
        let mut n = n.as_str();
        loop {
            if n.chars().count() > 1 && !n.starts_with('.') && !n.contains('/') && !ANYBODYS.contains(&format!(" {n} ")) && !self.0.iter().any(|o| o == n) { self.0.push(n.into()); }
            match ENDS.iter().find_map(|e| n.strip_suffix(e)) { Some(r) => n = r, None => return }
        }
    }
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
        let n = file.trim_start_matches('.').to_lowercase().replace(' ', "-");
        let n = n.trim_end_matches(".desktop");
        // How settings that are one file are called.
        let root = ["rc", ".conf", ".ini", ".json", ".toml", ".yaml", ".yml", ".cfg", ".config", ".log", ".db"].iter().find_map(|e| n.strip_suffix(e)).unwrap_or(n);
        if self.0.iter().any(|o| o == n || o == root) { return Some(true); }
        self.0.iter().any(|o| o.len() >= LONG && n.starts_with(o.as_str())).then_some(false)
    }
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

/// What's there. `others` are what everything goes by that stays.
pub fn find(home: &Path, own: &Names, others: &HashSet<String>, stop: &AtomicBool) -> Vec<Left> {
    let mut v: Vec<(PathBuf, bool)> = vec![];
    let mut look = |d: &Path, dots: bool| for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(n) = name.to_str().filter(|n| !dots || n.starts_with('.')) else { continue };
        let Some(sure) = own.fits(n) else { continue };
        // Another program goes by that name as well, or by a longer one that fits better.
        let small = n.trim_start_matches('.').to_lowercase().replace(' ', "-");
        let small = small.trim_end_matches(".desktop");
        if others.contains(small) || !sure && others.iter().any(|o| o.len() >= LONG && small.starts_with(o.as_str()) && !own.0.iter().any(|w| w.starts_with(o.as_str()))) { continue; }
        if is_fair(home, &e.path()) { v.push((e.path(), sure)); }
    };
    for p in PLACES { look(&home.join(p), false); }
    look(home, true);
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(MOST);
    v.into_iter().map(|(path, sure)| Left { size: bowu_core::ops::total_size(&path, stop).0, path, sure }).collect()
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
/// What flatpak keeps for a program.
pub fn of_flat(home: &Path, id: &str, stop: &AtomicBool) -> Vec<Left> {
    let path = home.join(".var/app").join(id);
    if !crate::flat::is_id(id) || !is_fair(home, &path) { return vec![]; }
    vec![Left { size: bowu_core::ops::total_size(&path, stop).0, path, sure: true }]
}

/// Puts them into the trash, each looked at once more. How many couldn't be.
pub fn away(home: &Path, v: &[PathBuf], log: &dyn Fn(&str)) -> usize {
    v.iter().filter(|p| {
        // Gone already is as good.
        if p.symlink_metadata().is_err() { return false; }
        let r = if is_fair(home, p) { bowu_core::trash::delete(p, &Progress::default()).map(|_| ()).map_err(|e| e.to_string()) } else { Err("?".into()) };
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
        assert_eq!(away(&h, &[h.join(".ssh"), h.join(".config/krita"), h.join("gone")], &|_| {}), 2);
        assert!(h.join(".ssh/id").exists() && h.join("Documents/krita/x").exists());
    }
    #[test]
    fn odd_names() {
        let h = Path::new("/h");
        assert_eq!(shown(h, &h.join(".config/a\u{202e}b\nc")), "~/.config/a\u{fffd}b\u{fffd}c");
        assert_eq!(shown(h, Path::new("/x/y")), "/x/y");
        assert!(of_flat(h, "../../x", &AtomicBool::new(false)).is_empty());
    }
}
