//! What may be passed on, for both sides of the password.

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
pub fn is_half(entry: &std::path::Path) -> bool { std::fs::metadata(entry.join("desc")).map_or(true, |m| m.len() == 0) }

/// pacman's lock, which one that's cut off leaves behind.
pub const LOCK: &str = "/var/lib/pacman/db.lck";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock { Free, /** Somebody's installing something. */ Busy, /** From before the computer was started, so whoever had it is gone. */ Left }
pub fn lock() -> Lock {
    let Ok(m) = std::fs::symlink_metadata(LOCK) else { return Lock::Free };
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    // Where that can't be told, it's better to wait.
    if is_left(std::os::unix::fs::MetadataExt::mtime(&m), &stat) && !runs("pacman") { Lock::Left } else { Lock::Busy }
}
fn is_left(made: i64, stat: &str) -> bool { stat.lines().find_map(|l| l.strip_prefix("btime ")?.trim().parse::<i64>().ok()).is_some_and(|b| made < b) }
fn runs(name: &str) -> bool { std::fs::read_dir("/proc").map_or(true, |d| d.flatten().any(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim_end() == name))) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whose_lock() {
        let stat = "cpu  1 2 3\nctxt 5\nbtime 1798435680\nprocesses 9\n";
        assert!(is_left(1798435675, stat) && !is_left(1798435680, stat) && !is_left(1798435700, stat));
        assert!(!is_left(5, "") && !is_left(5, "btime x\n"));
        assert!(!runs("no such program"));
        let own = std::fs::read_to_string("/proc/self/comm").unwrap();
        assert!(runs(own.trim_end()));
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
