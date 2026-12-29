//! Fetching what isn't on the disk: the lists of the AUR, and what's popular on Flathub. Nothing in the requests says who
//! asks or what they have. Without a network what's there stays.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::gather::Aur;
use super::stock::Liked;
use crate::web::{self, Json, Miss};

const VAUR: &str = "https://vaur.butterfly.so";
const AUR: &str = "https://aur.archlinux.org";
const LIKED: &str = "https://flathub.org/api/v2/collection/popular?page=1&per_page=250";
/// No list is larger than that, in bytes.
const MOST: usize = 128 << 20;
/// What one answer to a question may have, and how many pages there may be.
const ANSWER: usize = 16 << 20;
const PAGES: u32 = 400;
/// As many packages as are asked for at once.
const ASKED: usize = 200;
/// How long one request may take, in seconds: a list, and a question.
const LONG: u32 = 600;
const SHORT: u32 = 30;
/// When the lists were last asked for, by its own time.
const CHECKED: &str = "checked";
const POPULAR: &str = "popular";

/// Whether something is older than that, or isn't there.
fn is_old(p: &Path, age: Duration) -> bool {
    // One from the future says nothing.
    p.metadata().and_then(|m| m.modified()).map_or(true, |t| SystemTime::now().duration_since(t).map_or(true, |a| a > age))
}
pub fn lists_are_old(cache: &Path, aur: Aur, age: Duration) -> bool { aur.lists().iter().enumerate().any(|(n, l)| cache.join(l).metadata().map_or(true, |m| n == 0 && m.len() == 0)) || is_old(&cache.join(format!("{}.{CHECKED}", aur.key())), age) }

/// Fetches the lists of the AUR again. True if something has changed.
pub fn lists(cache: &Path, aur: Aur) -> Result<bool, Miss> {
    std::fs::create_dir_all(cache).map_err(|_| Miss::Down)?;
    let new = match aur { Aur::Official => official(cache)?, Aur::Vaur => vaur(cache)? };
    std::fs::write(cache.join(format!("{}.{CHECKED}", aur.key())), "").ok();
    Ok(new)
}
/// A file of our own beside the one it will be, which only this process writes. It goes when it isn't wanted.
struct Part(PathBuf);
impl Part {
    fn of(cache: &Path, name: &str) -> Self { Part(cache.join(format!("{name}.{}.part", std::process::id()))) }
    fn done(self, cache: &Path, name: &str) -> Result<(), Miss> { std::fs::rename(&self.0, cache.join(name)).map_err(|_| Miss::Down) }
}
impl Drop for Part { fn drop(&mut self) { std::fs::remove_file(&self.0).ok(); } }
/// Whether all of a packed file came.
fn is_whole(p: &Path) -> bool { p.metadata().is_ok_and(|m| m.len() > 0) && std::process::Command::new("/usr/bin/gzip").args(["-t", "--"]).arg(p).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) }

fn official(cache: &Path) -> Result<bool, Miss> {
    let name = Aur::Official.lists()[0];
    let (part, tag, seen) = (Part::of(cache, name), Part::of(cache, "aur.tag"), cache.join("aur.tag"));
    // It says whether it's still the same, and then it isn't sent again.
    let have = is_whole(&cache.join(name));
    web::list(&format!("{AUR}/packages-meta-v1.json.gz"), &part.0, MOST, LONG, have.then_some(seen.as_path()), Some(&tag.0))?;
    if part.0.metadata().map_or(0, |m| m.len()) == 0 { return if have { Ok(false) } else { Err(Miss::Server) }; }
    if !is_whole(&part.0) { return Err(Miss::Server); }
    part.done(cache, name)?;
    tag.done(cache, "aur.tag").ok();
    Ok(true)
}

/// VAUR has a list of what's safe, and one of what isn't. All others there are in the AUR it hasn't looked at.
fn vaur(cache: &Path) -> Result<bool, Miss> {
    let [safe, bad, rest] = [0, 1, 2].map(|n| Aur::Vaur.lists()[n]);
    let (one, two, three, names) = (Part::of(cache, safe), Part::of(cache, bad), Part::of(cache, rest), Part::of(cache, "names.gz"));
    web::list(&format!("{VAUR}/packages-meta-v1.json.gz"), &one.0, MOST, LONG, None, None)?;
    if !is_whole(&one.0) { return Err(Miss::Server); }
    let mut known = std::collections::HashSet::new();
    let mut p = std::process::Command::new("/usr/bin/gzip").args(["-dc", "--"]).arg(&one.0).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| Miss::Down)?;
    if let Some(o) = p.stdout.take() { super::gather::names(o, |n| { known.insert(n); }); }
    p.wait().ok();
    // Something else came, though it's packed as well.
    if known.is_empty() { return Err(Miss::Server); }

    let mut f = std::fs::File::create(&two.0).map_err(|_| Miss::Down)?;
    let (mut page, mut pages) = (1, 1);
    while page <= pages {
        let s = web::get(&format!("{VAUR}/api/packages?status=unsafe&page={page}"), ANSWER, SHORT)?;
        let s = String::from_utf8_lossy(&s);
        let j = Json::read(&s).ok_or(Miss::Server)?;
        pages = (j.number("pages").unwrap_or(1.0) as u32).min(PAGES);
        known.extend(j.list("rows").iter().filter_map(|r| r.text("Name")).map(str::to_owned));
        writeln!(f, "{}", s.trim()).map_err(|_| Miss::Down)?;
        page += 1;
    }

    web::list(&format!("{AUR}/packages.gz"), &names.0, MOST, LONG, None, None)?;
    let o = std::process::Command::new("/usr/bin/gzip").args(["-dc", "--"]).arg(&names.0).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().map_err(|_| Miss::Down)?;
    if !o.status.success() { return Err(Miss::Server); }
    let all = String::from_utf8_lossy(&o.stdout);
    let new: Vec<&str> = all.lines().filter(|n| is_name(n) && !known.contains(*n)).collect();
    let mut f = std::fs::File::create(&three.0).map_err(|_| Miss::Down)?;
    // Nearly all of them would mean that VAUR's list isn't one, and nobody should be asked for that many.
    if new.len() < known.len() {
        for c in new.chunks(ASKED) { let s = web::ask(&format!("{AUR}/rpc/v5/info"), &c.iter().map(|n| ("arg[]", *n)).collect::<Vec<_>>(), ANSWER, SHORT)?; writeln!(f, "{}", String::from_utf8_lossy(&s).trim()).map_err(|_| Miss::Down)?; }
    }
    // All of them or none, as they only fit together.
    one.done(cache, safe)?; two.done(cache, bad)?; three.done(cache, rest)?;
    Ok(true)
}
/// What pacman takes as one.
fn is_name(n: &str) -> bool { !n.is_empty() && n.len() < 256 && !n.starts_with(['-', '.']) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b)) }

/// What was popular when it was last asked for, and whether that's long ago.
pub fn popular(cache: &Path, age: Duration) -> (Vec<Liked>, bool) {
    let p = cache.join(POPULAR);
    (std::fs::read_to_string(&p).unwrap_or_default().lines().filter_map(|l| l.split_once('\t')).map(|(id, name)| Liked { id: id.into(), name: name.into() }).collect(), is_old(&p, age))
}
/// Asks Flathub what's popular.
pub fn popular_now(cache: &Path) -> Result<Vec<Liked>, Miss> {
    std::fs::create_dir_all(cache).map_err(|_| Miss::Down)?;
    let part = Part::of(cache, POPULAR);
    web::list(LIKED, &part.0, ANSWER, SHORT, None, None)?;
    let s = std::fs::read(&part.0).map_err(|_| Miss::Down)?;
    let v = liked(&String::from_utf8_lossy(&s));
    if v.is_empty() { return Err(Miss::Server); }
    std::fs::write(&part.0, v.iter().map(|l| format!("{}\t{}\n", l.id, l.name)).collect::<String>()).map_err(|_| Miss::Down)?;
    part.done(cache, POPULAR)?;
    Ok(v)
}
fn liked(s: &str) -> Vec<Liked> {
    let Some(j) = Json::read(s) else { return vec![] };
    let clean = super::shelf::clean;
    j.list("hits").iter().filter(|h| h.text("type").is_none_or(|t| t == "desktop-application")).filter_map(|h| Some(Liked { id: clean(h.text("app_id")?), name: clean(h.text("name")?) })).filter(|l| is_name(&l.id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whats_popular_is_read_and_kept() {
        let s = r#"{"hits":[{"name":"Fire\tfox","app_id":"org.mozilla.firefox","type":"desktop-application"},{"name":"Font","app_id":"a.b.c","type":"font"},{"name":"x"},{"name":"y","app_id":"../../etc"},{"name":"Old","app_id":"org.old.One"}],"page":1}"#;
        let v = liked(s);
        assert_eq!(v, [("org.mozilla.firefox", "Fire fox"), ("org.old.One", "Old")].map(|(i, n)| Liked { id: i.into(), name: n.into() }));
        assert!(["", "{}", "[]", "<html>", r#"{"hits":7}"#].iter().all(|s| liked(s).is_empty()));
        let d = tempfile::tempdir().unwrap();
        assert_eq!(popular(d.path(), Duration::MAX), (vec![], true));
        std::fs::write(d.path().join(POPULAR), "a.b\tName\nrubbish\n").unwrap();
        assert_eq!(popular(d.path(), Duration::from_secs(60)), (vec![Liked { id: "a.b".into(), name: "Name".into() }], false));
        std::fs::File::options().write(true).open(d.path().join(POPULAR)).unwrap().set_modified(SystemTime::now() - Duration::from_secs(90)).unwrap();
        assert!(popular(d.path(), Duration::from_secs(60)).1);
    }
    #[test]
    fn old_lists_are_fetched_again() {
        let d = tempfile::tempdir().unwrap();
        let day = Duration::from_secs(86400);
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
        for l in Aur::Vaur.lists() { std::fs::write(d.path().join(l), "x").unwrap(); }
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
        std::fs::write(d.path().join("vaur.checked"), "").unwrap();
        assert!(!lists_are_old(d.path(), Aur::Vaur, day) && lists_are_old(d.path(), Aur::Official, day));
        // A clock that was wrong doesn't keep them for ever.
        std::fs::File::options().write(true).open(d.path().join("vaur.checked")).unwrap().set_modified(SystemTime::now() + day).unwrap();
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
    }
    #[test]
    fn half_a_file_isnt_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = Part::of(d.path(), "x");
        std::fs::write(&p.0, "").unwrap();
        assert!(!is_whole(&p.0));
        std::fs::write(&p.0, "not packed").unwrap();
        assert!(!is_whole(&p.0));
        let at = p.0.clone();
        drop(p);
        assert!(!at.exists() && is_name("a-b_c+1.0@x") && !is_name("-rf") && !is_name("a b") && !is_name(".."));
    }
    /// SIMI_CACHE=<folder> cargo test --release -p simi -- --ignored --nocapture really_fetches
    #[test]
    #[ignore = "needs the network"]
    fn really_fetches() {
        let d = PathBuf::from(std::env::var("SIMI_CACHE").unwrap());
        for a in [Aur::Vaur, Aur::Official, Aur::Official] { let t = std::time::Instant::now(); println!("{a:?}: {:?}, {:.1} s", lists(&d, a), t.elapsed().as_secs_f32()); }
        let t = std::time::Instant::now();
        println!("{:?}, {:.1} s", popular_now(&d).map(|v| v.len()), t.elapsed().as_secs_f32());
    }
}
