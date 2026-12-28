//! What may be passed on, for both sides of the password.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// A package's name, or a repository's. Never something a program could take for an option or a path.
pub fn is_name(s: &str) -> bool {
    (1..=128).contains(&s.len()) && !s.starts_with(['-', '.']) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
}
pub fn is_version(s: &str) -> bool { (1..=128).contains(&s.len()) && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_graphic() && b != b'/') }
/// A SHA-256 sum.
pub fn is_sum(s: &str) -> bool { s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }

/// One package pacman would install: from where, its name and version.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Item { pub repo: String, pub name: String, pub version: String }
impl Item {
    /// From "repository name version".
    pub fn read(l: &str) -> Option<Self> {
        let mut w = l.split(' ');
        let (Some(repo), Some(name), Some(version), None) = (w.next(), w.next(), w.next(), w.next()) else { return None };
        (is_name(repo) && is_name(name) && is_version(version)).then(|| Item { repo: repo.into(), name: name.into(), version: version.into() })
    }
}

/// An entry in pacman's list of what's installed that was never finished.
pub fn is_half(entry: &Path) -> bool { is_empty(entry, "desc") }
/// One that lost something of itself, as when the power went right after it was written. That the list of its files is empty doesn't say so, as some packages have none.
pub fn is_torn(entry: &Path) -> bool {
    let mtree = entry.join("mtree");
    if !mtree.exists() { return false; }
    is_empty(entry, "mtree") || is_empty(entry, "files") && std::process::Command::new("/usr/bin/bsdcat").arg(&mtree).env_clear().stdin(std::process::Stdio::null()).output().is_ok_and(|o| lists(&String::from_utf8_lossy(&o.stdout)))
}
pub fn is_empty(entry: &Path, file: &str) -> bool { std::fs::metadata(entry.join(file)).map_or(true, |m| m.len() == 0) }
/// Whether an mtree has more than what's about the package itself.
fn lists(mtree: &str) -> bool { mtree.lines().any(|l| l.starts_with("./") && !l.starts_with("./.")) }
/// Whose entry it is: its name is that of the package, the version and the release.
pub fn name_of(entry: &Path) -> Option<&str> { entry.file_name()?.to_str()?.rsplitn(3, '-').nth(2) }

/// pacman's lock, which one that's cut off leaves behind.
pub const LOCK: &str = "/var/lib/pacman/db.lck";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock { Free, /** Somebody's installing something. */ Busy, /** From before the computer was started, so whoever had it is gone. */ Left }
pub fn lock() -> Lock {
    let Ok(m) = std::fs::symlink_metadata(LOCK) else { return Lock::Free };
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    // Where that can't be told, it's better to wait. The clock may have been put right since then, so it's not enough on its own.
    if is_left(m.mtime(), &stat) && !is_open(Path::new(LOCK), &m) { Lock::Left } else { Lock::Busy }
}
fn is_left(made: i64, stat: &str) -> bool { stat.lines().find_map(|l| l.strip_prefix("btime ")?.trim().parse::<i64>().ok()).is_some_and(|b| made < b) }
/// Whether a process has it open, as everything that installs with pacman's library does for as long as the lock is its own. Of other users' processes only root gets to know.
fn is_open(file: &Path, m: &Metadata) -> bool {
    let Ok(all) = std::fs::read_dir("/proc") else { return true };
    let same = |f: &Path| std::fs::read_link(f).is_ok_and(|l| l.file_name() == file.file_name()) && std::fs::metadata(f).is_ok_and(|n| (n.dev(), n.ino()) == (m.dev(), m.ino()));
    all.flatten().filter(|p| p.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())).any(|p| std::fs::read_dir(p.path().join("fd")).into_iter().flatten().flatten().any(|f| same(&f.path())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whose_lock() {
        let stat = "cpu  1 2 3\nctxt 5\nbtime 1798435680\nprocesses 9\n";
        assert!(is_left(1798435675, stat) && !is_left(1798435680, stat) && !is_left(1798435700, stat));
        assert!(!is_left(5, "") && !is_left(5, "btime x\n"));
        let d = tempfile::tempdir().unwrap();
        let (p, q) = (d.path().join("db.lck"), d.path().join("other/db.lck"));
        std::fs::create_dir(d.path().join("other")).unwrap();
        // Only another program has it open. What this one has open, any child that another test starts has too for a moment.
        let hold = |f: &Path| {
            let mut c = std::process::Command::new("/usr/bin/sh").args(["-c", "exec 3> \"$1\"; echo; read -r x", "sh"]).arg(f).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            std::io::Read::read_exact(c.stdout.as_mut().unwrap(), &mut [0]).unwrap();
            c
        };
        let (mut one, mut other) = (hold(&p), hold(&q));
        let m = std::fs::symlink_metadata(&p).unwrap();
        assert!(is_open(&p, &m));
        // It ends once there's nothing more to read, which `wait` sees to.
        one.wait().unwrap();
        assert!(!is_open(&p, &m));
        other.wait().unwrap();
    }
    #[test]
    fn what_the_power_took() {
        let d = tempfile::tempdir().unwrap();
        let put = |f: &str, s: &str| std::fs::write(d.path().join(f), s).unwrap();
        assert!(is_half(d.path()) && !is_torn(d.path()));
        for (f, s) in [("desc", "%NAME%\na\n"), ("files", "%FILES%\nusr/\n"), ("mtree", "#mtree\n./.PKGINFO time=1\n./usr time=1 type=dir\n")] { put(f, s); }
        assert!(!is_half(d.path()) && !is_torn(d.path()));
        put("files", "");
        assert!(is_torn(d.path()));
        put("mtree", "#mtree\n./.PKGINFO time=1\n");
        assert!(!is_torn(d.path()));
        put("mtree", "");
        assert!(is_torn(d.path()));
        put("desc", "");
        assert!(is_half(d.path()));
        assert_eq!((name_of(Path::new("/x/lib32-gtk3-1:3.24-1")), name_of(Path::new("/x/ALPM_DB_VERSION"))), (Some("lib32-gtk3"), None));
    }
    #[test]
    fn nothing_else_gets_through() {
        for ok in ["gtk3", "lib32-glibc", "libc++", "r8168_x", "7zip", "@x", "a"] { assert!(is_name(ok), "{ok}"); }
        for no in ["", "-Syu", "--root=/", ".hidden", "a b", "a/b", "../a", "a\nb", "a;b", "a$b", "名字", "a\0", &"a".repeat(129)] { assert!(!is_name(no), "{no:?}"); }
        for ok in ["1.0-1", "2:1.3-2", "r46.g1+2~rc1-1.1"] { assert!(is_version(ok), "{ok}"); }
        for no in ["", "-1", "1 2", "1/2", "1\n", "一"] { assert!(!is_version(no), "{no:?}"); }
        assert!(is_sum(&"0f".repeat(32)) && !is_sum(&"0F".repeat(32)) && !is_sum("0f"));
        let i = Item::read("extra gtk3 1:3.24-1").unwrap();
        assert_eq!((i.repo.as_str(), i.name.as_str(), i.version.as_str()), ("extra", "gtk3", "1:3.24-1"));
        for no in ["extra gtk3", "extra gtk3 1 2", "extra  gtk3 1", " gtk3 1", "extra -r 1", ""] { assert_eq!(Item::read(no), None, "{no:?}"); }
    }
}
