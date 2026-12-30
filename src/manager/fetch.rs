//! Fetching what isn't on the disk: the lists of the AUR, and what's popular on Flathub. Nothing in the requests says who
//! asks or what they have. (Only what's newer of -git packages and Flatpaks can't be asked for without naming them, which is in `fresh`.) Without a network what's there stays.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::gather::{self, Aur};
use super::helper;
use super::stock::Liked;
use crate::check::is_name;
use crate::web::{self, Json, Miss};

pub const VAUR: &str = "https://vaur.butterfly.so";
pub const AUR: &str = "https://aur.archlinux.org";
const LIKED: &str = "https://flathub.org/api/v2/collection/popular?page=1&per_page=250";
/// No list is larger than that, in bytes.
const MOST: usize = 128 << 20;
/// What one answer to a question may have, and all answers for one list together. How many pages there may be, and how many packages are asked for.
const ANSWER: usize = 4 << 20;
const ANSWERS: usize = 64 << 20;
const PAGES: u32 = 200;
const NEW: usize = 20_000;
/// As many packages as are asked for at once.
const ASKED: usize = 200;
/// How long one request may take, in seconds: a list, and a question.
const LONG: u32 = 600;
const SHORT: u32 = 30;
/// What tells by its own time when something was last asked for, and when that last failed.
const CHECKED: &str = "checked";
const MISSED: &str = "missed";
/// So long nobody is asked again after that, unless the user wants it now.
const WAIT: Duration = Duration::from_secs(300);
const POPULAR: &str = "popular";
/// Which list of all names was seen last.
const NAMES: &str = "names.tag";
/// VAUR's list, if it came but something else for it didn't. The next time it needn't come again.
const WAITS: &str = "vaur.next";
/// So long it's believed that a list of the same size is the same one.
const WEEK: Duration = Duration::from_secs(7 * 86400);

/// Whether something is older than that, or isn't there.
pub(super) fn is_old(p: &Path, age: Duration) -> bool {
    // One from the future says nothing.
    p.metadata().and_then(|m| m.modified()).map_or(true, |t| SystemTime::now().duration_since(t).map_or(true, |a| a > age))
}
/// Whether it's time to ask for `what` again. No `age` at all stands for now, whatever came of it the last time.
pub(super) fn is_due(cache: &Path, what: &str, age: Duration) -> bool { is_old(&cache.join(format!("{what}.{CHECKED}")), age) && (age.is_zero() || is_old(&cache.join(format!("{what}.{MISSED}")), WAIT)) }
pub(super) fn has_missed(cache: &Path, what: &str) -> bool { cache.join(format!("{what}.{MISSED}")).exists() }
pub(super) fn note(cache: &Path, what: &str, well: bool) {
    std::fs::write(cache.join(format!("{what}.{}", if well { CHECKED } else { MISSED })), "").ok();
    if well { std::fs::remove_file(cache.join(format!("{what}.{MISSED}"))).ok(); }
}
/// Those that aren't there at all are asked for every time.
pub fn lists_are_old(cache: &Path, aur: Aur, age: Duration) -> bool { aur.lists().iter().enumerate().any(|(n, l)| cache.join(l).metadata().map_or(true, |m| n == 0 && m.len() == 0)) || is_due(cache, aur.key(), age) }

/// Fetches the lists of the AUR again. True if something has changed.
pub fn lists(cache: &Path, aur: Aur) -> Result<bool, Miss> {
    std::fs::create_dir_all(cache).map_err(|_| Miss::Down)?;
    let new = match aur { Aur::Official => official(cache), Aur::Vaur => vaur(cache) };
    note(cache, aur.key(), new.is_ok());
    new
}
/// A file of our own beside the one it will be, which only this process writes. It goes when it isn't wanted.
struct Part(PathBuf);
impl Part {
    fn of(cache: &Path, name: &str) -> Self { Part(cache.join(format!("{name}.{}.part", std::process::id()))) }
    fn done(self, cache: &Path, name: &str) -> Result<(), Miss> { std::fs::rename(&self.0, cache.join(name)).map_err(|_| Miss::Down) }
}
impl Drop for Part { fn drop(&mut self) { std::fs::remove_file(&self.0).ok(); } }
/// Has a helper read files that somebody else packed. None if they aren't what they should be, or never end.
fn sifted(files: &[&Path]) -> Option<Vec<u8>> { let mut c = helper::us("--sift"); c.args(files); helper::said(c, ANSWER, helper::LONGEST) }
/// Whether all of a packed file came.
fn is_whole(p: &Path) -> bool { p.metadata().is_ok_and(|m| m.len() > 0) && sifted(&[p]).is_some() }
/// The helper's side. Of one packed file it only says whether it's whole. Of VAUR's two lists and all names there are it writes which of those are in neither, one in each line.
pub fn sift() {
    qingqi::pictures::confine();
    qingqi::shut::shut_in(qingqi::shut::Needs::Reader);
    let a: Vec<PathBuf> = std::env::args_os().skip(2).map(PathBuf::from).collect();
    let r = match a.as_slice() { [one] => through(one, |o| { std::io::copy(o, &mut std::io::sink()).ok(); }).then(String::new), [safe, bad, names] => others(safe, bad, names), _ => None };
    if r.is_none_or(|s| std::io::stdout().write_all(s.as_bytes()).is_err()) { std::process::exit(1); }
}
/// Unpacks a file into `f`. False if it's cut off, or longer than any list.
fn through(p: &Path, f: impl FnOnce(&mut dyn Read)) -> bool {
    let Some((mut c, mut o)) = gather::unpacked(p) else { return false };
    f(&mut o);
    let whole = o.limit() > 0;
    drop(o);
    c.wait().is_ok_and(|s| s.success()) && whole
}
fn others(safe: &Path, bad: &Path, names: &Path) -> Option<String> {
    let mut known = std::collections::HashSet::new();
    // Something else may have come, though it's packed as well.
    if !through(safe, |o| gather::names(o, |n| { known.insert(n); })) || known.is_empty() { return None; }
    for l in std::fs::read_to_string(bad).ok()?.lines() { known.extend(Json::read(l).iter().flat_map(|j| j.list("rows")).filter_map(|r| r.text("Name")).map(str::to_owned)); }
    let mut all = String::new();
    if !through(names, |o| { o.read_to_string(&mut all).ok(); }) { return None; }
    let new: Vec<&str> = all.lines().filter(|n| is_name(n) && !known.contains(*n)).collect();
    // Nearly all of them would mean that VAUR's list isn't one, and nobody should be asked for that many.
    Some(if new.len() < known.len().min(NEW) { new.join("\n") } else { String::new() })
}

/// What VAUR has last said about one it takes for unsafe: how dangerous it is, and why.
pub fn judged(cache: &Path, name: &str) -> Option<(u8, String)> {
    let s = std::fs::read_to_string(cache.join(Aur::Vaur.lists()[1])).ok()?;
    s.lines().filter(|l| l.contains(name)).filter_map(Json::read).flat_map(|j| j.list("rows").to_vec()).find(|r| r.text("Name") == Some(name)).as_ref().and_then(gather::judged)
}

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
    let (one, two, three, names, tag, seen) = (Part::of(cache, safe), Part::of(cache, bad), Part::of(cache, rest), Part::of(cache, "names.gz"), Part::of(cache, NAMES), cache.join(NAMES));
    let (old, list) = (cache.join(safe), format!("{VAUR}/packages-meta-v1.json.gz"));
    // It can't be asked whether that has changed, but only how large it is. As two may happen to be of the same size, that only counts for some days.
    let (size, waits) = (web::size(&list, SHORT), cache.join(WAITS));
    let is_it = |p: &Path| !is_old(p, WEEK) && size.is_some_and(|n| p.metadata().is_ok_and(|m| m.len() == n)) && is_whole(p);
    let same = is_it(&old);
    if !same && !is_it(&waits) {
        web::list(&list, &one.0, MOST, LONG, None, None)?;
        if !is_whole(&one.0) { return Err(Miss::Server); }
        one.done(cache, WAITS)?;
    }

    unsafe_ones(cache, &two)?;
    let all = format!("{AUR}/packages.gz");
    let known_ones = cache.join(rest).is_file();
    web::list(&all, &names.0, MOST, LONG, (same && known_ones).then_some(seen.as_path()), Some(&tag.0))?;
    if names.0.metadata().map_or(0, |m| m.len()) == 0 {
        // Nothing new anywhere.
        if same && known_ones && std::fs::read(&two.0).is_ok_and(|b| std::fs::read(cache.join(bad)).is_ok_and(|o| o == b)) { return Ok(false); }
        web::list(&all, &names.0, MOST, LONG, None, Some(&tag.0))?;
    }

    let new = sifted(&[if same { &old } else { &waits }, &two.0, &names.0]).ok_or(Miss::Server)?;
    let new = String::from_utf8_lossy(&new);
    let (new, mut room): (Vec<&str>, usize) = (new.lines().filter(|n| is_name(n)).collect(), ANSWERS);
    let mut f = std::fs::File::create(&three.0).map_err(|_| Miss::Down)?;
    for c in new.chunks(ASKED) {
        let s = web::ask(&format!("{AUR}/rpc/v5/info"), &c.iter().map(|n| ("arg[]", *n)).collect::<Vec<_>>(), ANSWER, SHORT)?;
        room = room.checked_sub(s.len()).ok_or(Miss::Server)?;
        writeln!(f, "{}", String::from_utf8_lossy(&s).trim()).map_err(|_| Miss::Down)?;
    }
    // All of them or none, as they only fit together.
    if !same { std::fs::rename(&waits, &old).map_err(|_| Miss::Down)?; }
    two.done(cache, bad)?; three.done(cache, rest)?;
    tag.done(cache, NAMES).ok();
    Ok(true)
}
/// What VAUR takes for unsafe, a page in each line. The first one says how many there are, and those come together.
fn unsafe_ones(cache: &Path, to: &Part) -> Result<(), Miss> {
    let page = |n: u32| format!("{VAUR}/api/packages?status=unsafe&page={n}");
    let first = web::get(&page(1), ANSWER, SHORT)?;
    let pages = |j: &Json| (j.number("pages").unwrap_or(1.0) as u32).min(PAGES);
    let read = |b: &[u8]| Json::read(&String::from_utf8_lossy(b)).filter(|j| j.get("rows").is_some()).ok_or(Miss::Server);
    let count = pages(&read(&first)?);
    let more: Vec<Part> = (2..=count).map(|n| Part::of(cache, &format!("unsafe-{n}"))).collect();
    if !more.is_empty() { web::several(&(2..=count).zip(&more).map(|(n, p)| (page(n), p.0.clone())).collect::<Vec<_>>(), (ANSWERS / count as usize).min(ANSWER), SHORT)?; }
    let mut f = std::fs::File::create(&to.0).map_err(|_| Miss::Down)?;
    let mut put = |b: &[u8]| { read(b)?; writeln!(f, "{}", String::from_utf8_lossy(b).trim().replace(['\n', '\r'], " ")).map_err(|_| Miss::Down) };
    put(&first)?;
    for p in &more { put(&std::fs::read(&p.0).map_err(|_| Miss::Server)?)?; }
    Ok(())
}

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
    j.list("hits").iter().filter(|h| h.text("type").is_none_or(|t| t == "desktop-application")).filter_map(|h| Some(Liked { id: clean(h.text("app_id")?), name: clean(h.text("name")?) })).filter(|l| crate::flat::is_id(&l.id)).collect()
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
        // Once that failed it isn't tried with every window, but whenever the user wants it.
        std::fs::File::options().write(true).open(d.path().join("vaur.checked")).unwrap().set_modified(SystemTime::now() - 2 * day).unwrap();
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
        note(d.path(), "vaur", false);
        assert!(!lists_are_old(d.path(), Aur::Vaur, day) && lists_are_old(d.path(), Aur::Vaur, Duration::ZERO) && has_missed(d.path(), "vaur"));
        std::fs::File::options().write(true).open(d.path().join("vaur.missed")).unwrap().set_modified(SystemTime::now() - 2 * WAIT).unwrap();
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
        note(d.path(), "vaur", true);
        assert!(!lists_are_old(d.path(), Aur::Vaur, day) && !has_missed(d.path(), "vaur"));
        // A clock that was wrong doesn't keep them for ever.
        std::fs::File::options().write(true).open(d.path().join("vaur.checked")).unwrap().set_modified(SystemTime::now() + day).unwrap();
        assert!(lists_are_old(d.path(), Aur::Vaur, day));
    }
    #[test]
    fn half_a_file_isnt_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = Part::of(d.path(), "x");
        std::fs::write(&p.0, "").unwrap();
        let at = p.0.clone();
        drop(p);
        assert!(!at.exists());
    }
    /// Some of them may never end, or aren't what they should be.
    #[test]
    fn lists_are_sifted() {
        let d = tempfile::tempdir().unwrap();
        let packed = |n: &str, b: &[u8]| { let p = d.path().join(n); let mut c = std::process::Command::new("gzip").arg("-c").stdin(std::process::Stdio::piped()).stdout(std::fs::File::create(&p).unwrap()).spawn().unwrap(); c.stdin.take().unwrap().write_all(b).unwrap(); c.wait().unwrap(); p };
        let safe = packed("safe", br#"[{"Name":"a"},{"Name":"b"},{"Name":"c"},{"Name":"d"}]"#);
        let bad = d.path().join("bad");
        std::fs::write(&bad, "{\"rows\":[{\"Name\":\"e\"}]}\n").unwrap();
        let names = packed("names", b"# a note\na\nb\ne\nnew\n--upload-pack=x\nother-new\n");
        assert_eq!(others(&safe, &bad, &names).as_deref(), Some("new\nother-new"));
        // As good as all of them are new: that's not the right list.
        assert_eq!(others(&safe, &bad, &packed("many", b"1\n2\n3\n4\n5\n6\n")).as_deref(), Some(""));
        let half = d.path().join("half");
        std::fs::write(&half, &std::fs::read(&names).unwrap()[..20]).unwrap();
        assert!(others(&safe, &bad, &half).is_none() && others(&half, &bad, &names).is_none() && others(&packed("none", b"<html>"), &bad, &names).is_none());
        // Much of nothing takes next to no room.
        let long = d.path().join("long");
        assert!(std::process::Command::new("sh").args(["-c", "head -c 9M /dev/zero | gzip -1 > \"$0\""]).arg(&long).status().unwrap().success());
        assert!(!through(&long, |o| { std::io::copy(o, &mut std::io::sink()).ok(); }) && through(&safe, |o| { std::io::copy(o, &mut std::io::sink()).ok(); }));
    }
    /// SIMI=<program> SIMI_CACHE=<folder> cargo test --release -p simi -- --ignored --nocapture really_fetches
    #[test]
    #[ignore = "needs the network"]
    fn really_fetches() {
        let d = PathBuf::from(std::env::var("SIMI_CACHE").unwrap());
        for a in [Aur::Vaur, Aur::Official, Aur::Official] { let t = std::time::Instant::now(); println!("{a:?}: {:?}, {:.1} s", lists(&d, a), t.elapsed().as_secs_f32()); }
        let t = std::time::Instant::now();
        println!("{:?}, {:.1} s", popular_now(&d).map(|v| v.len()), t.elapsed().as_secs_f32());
    }
}
