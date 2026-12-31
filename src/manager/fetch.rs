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
/// As many packages as one question is about, and as many questions as are asked at once.
const ASKED: usize = 200;
const AT_ONCE: usize = 4;
/// How long one request may take, in seconds: a list, and a question.
const LONG: u32 = 600;
const SHORT: u32 = 30;
/// What tells by its own time when something was last asked for, and when that last failed.
const CHECKED: &str = "checked";
const MISSED: &str = "missed";
/// So long nobody is asked again after that, unless the user wants it now.
const WAIT: Duration = Duration::from_secs(300);
const POPULAR: &str = "popular";
/// Which list of all names was seen last, and in the next line which files were made with it.
const NAMES: &str = "names.tag";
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

/// Nothing is there yet for this AUR, not even something instead.
pub fn is_first(cache: &Path, aur: Aur) -> bool { !aur.lists().iter().chain(Aur::Official.lists()).any(|l| cache.join(l).is_file()) }

/// Some of what this AUR has isn't known yet, nor from another's list.
pub fn is_short(cache: &Path, aur: Aur) -> bool { !aur.lists().iter().all(|l| cache.join(l).is_file()) && !Aur::Official.lists().iter().all(|l| cache.join(l).is_file()) }

/// Fetches the lists of the AUR again, and says it at `early` when the first of several is there. True if something has changed, even if not all of it came. What's missing is asked for with the next start.
pub fn lists(cache: &Path, aur: Aur, early: &dyn Fn()) -> bool {
    let mut new = false;
    let r = std::fs::create_dir_all(cache).map_err(|_| Miss::Down).and_then(|()| match aur { Aur::Official => official(cache, &mut new), Aur::Vaur => vaur(cache, &mut new, early) });
    // Half of it is no reason to wait as long as after all of it.
    if r.is_err() { std::fs::remove_file(cache.join(format!("{}.{CHECKED}", aur.key()))).ok(); }
    note(cache, aur.key(), r.is_ok());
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
    let mut known = vec![];
    // Something else may have come, though it's packed as well.
    if !through(safe, |o| known = gather::names(o)) || known.is_empty() { return None; }
    let mut known: std::collections::HashSet<String> = known.into_iter().collect();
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

fn official(cache: &Path, new: &mut bool) -> Result<(), Miss> {
    let name = Aur::Official.lists()[0];
    let (part, tag, seen) = (Part::of(cache, name), Part::of(cache, "aur.tag"), cache.join("aur.tag"));
    // It says whether it's still the same, and then it isn't sent again.
    let have = is_whole(&cache.join(name));
    web::list(&format!("{AUR}/packages-meta-v1.json.gz"), &part.0, MOST, LONG, have.then_some(seen.as_path()), Some(&tag.0))?;
    if part.0.metadata().map_or(0, |m| m.len()) == 0 { return if have { Ok(()) } else { Err(Miss::Server) }; }
    if !is_whole(&part.0) { return Err(Miss::Server); }
    part.done(cache, name)?;
    *new = true;
    tag.done(cache, "aur.tag").ok();
    Ok(())
}

/// VAUR has a list of what's safe, and one of what isn't. All others there are in the AUR it hasn't looked at.
/// Each is there for everybody as soon as it has come: whatever lists meet, what's unsafe in one of them is unsafe, and what's in none isn't shown.
fn vaur(cache: &Path, new: &mut bool, early: &dyn Fn()) -> Result<(), Miss> {
    let [safe, bad, rest] = [0, 1, 2].map(|n| Aur::Vaur.lists()[n]);
    let (one, two, three, names, tag, seen) = (Part::of(cache, safe), Part::of(cache, bad), Part::of(cache, rest), Part::of(cache, "names.gz"), Part::of(cache, NAMES), Part::of(cache, "names.seen"));
    let mut put = |p: Part, name: &str| { p.done(cache, name)?; *new = true; Ok::<(), Miss>(()) };
    let (old, list) = (cache.join(safe), format!("{VAUR}/packages-meta-v1.json.gz"));
    // It can't be asked whether that has changed, but only how large it is. As two may happen to be of the same size, that only counts for some days.
    let same = !is_old(&old, WEEK) && web::size(&list, SHORT).is_some_and(|n| old.metadata().is_ok_and(|m| m.len() == n)) && is_whole(&old);
    if !same {
        let came = web::list(&list, &one.0, MOST, LONG, None, None).and_then(|()| if is_whole(&one.0) { Ok(()) } else { Err(Miss::Server) });
        if let Err(e) = came {
            // Better than nothing of the AUR at all.
            if !old.is_file() { official(cache, new).ok(); }
            return Err(e);
        }
        put(one, safe)?;
        early();
    }

    unsafe_ones(cache, &two)?;
    if !std::fs::read(&two.0).is_ok_and(|b| std::fs::read(cache.join(bad)).is_ok_and(|o| o == b)) { put(two, bad)?; }
    let all = format!("{AUR}/packages.gz");
    let (old, bad, rest_at) = (old, cache.join(bad), cache.join(rest));
    // Another window may put its own in between. Then these aren't the files that belong to the tag, and they're made again.
    let known = std::fs::read_to_string(cache.join(NAMES)).ok().and_then(|s| { let (t, of) = s.split_once('\n')?; (of == which(&[&old, &bad, &rest_at])?).then(|| std::fs::write(&seen.0, t).ok())? }).is_some();
    web::list(&all, &names.0, MOST, LONG, known.then_some(seen.0.as_path()), Some(&tag.0))?;
    // Nothing new anywhere.
    if known && names.0.metadata().map_or(0, |m| m.len()) == 0 { return Ok(()); }

    // Before they're read: if they're others by then, it doesn't fit, and not the other way round.
    let of = which(&[&old, &bad]);
    let new = sifted(&[&old, &bad, &names.0]).ok_or(Miss::Server)?;
    let new = String::from_utf8_lossy(&new);
    let whole = unrated(&new.lines().filter(|n| is_name(n)).collect::<Vec<_>>(), &rest_at, &three.0, |v| web::ask(&format!("{AUR}/rpc/v5/info"), &v.iter().map(|n| ("arg[]", *n)).collect::<Vec<_>>(), ANSWER, SHORT));
    let of = of.zip(which(&[&three.0])).map(|(a, b)| a + &b);
    whole.map_err(|_| Miss::Down).and_then(|r| { put(three, rest)?; r })?;
    if let (Some(of), Ok(t)) = (of, std::fs::read_to_string(&tag.0)) && std::fs::write(&tag.0, format!("{}\n{of}", t.trim())).is_ok() { tag.done(cache, NAMES).ok(); }
    Ok(())
}
/// Which files these are, whatever they're called. None if one isn't there.
fn which(files: &[&Path]) -> Option<String> { use std::os::unix::fs::MetadataExt; files.iter().map(|p| p.metadata().ok().map(|m| format!("{} {} {}.{} ", m.ino(), m.len(), m.mtime(), m.mtime_nsec()))).collect() }
/// Asks about these, several questions at a time, and writes what comes into a new list. Where nothing comes it's what the old one has about them. The error inside says that something is missing.
fn unrated(names: &[&str], old: &Path, to: &Path, ask: impl Fn(&[&str]) -> Result<Vec<u8>, Miss> + Sync) -> std::io::Result<Result<(), Miss>> {
    use std::sync::Mutex;
    let f = Mutex::new((std::fs::File::create(to)?, ANSWERS, names.chunks(ASKED), vec![], None));
    // It says that it's an error as if it was an answer, with nothing in it.
    let good = |b: &[u8]| Json::read(&String::from_utf8_lossy(b)).is_some_and(|j| j.text("type") != Some("error") && matches!(j.get("results"), Some(Json::List(_))));
    std::thread::scope(|s| for _ in 0..AT_ONCE.min(names.len().div_ceil(ASKED)) { s.spawn(|| loop {
        let Some(c) = f.lock().ok().and_then(|mut f| f.2.next()) else { return };
        let r = ask(c).and_then(|b| if good(&b) { Ok(b) } else { Err(Miss::Server) });
        let Ok(mut f) = f.lock() else { return };
        let r = r.and_then(|b| { f.1 = f.1.checked_sub(b.len()).ok_or(Miss::Server)?; writeln!(f.0, "{}", String::from_utf8_lossy(&b).trim()).map_err(|_| Miss::Down) });
        // It may be too much for them, or they're gone. The others find that out for themselves.
        if let Err(e) = r { f.3.extend_from_slice(c); f.4 = Some(e); return; }
    }); });
    let (mut f, _, left, mut gone, miss) = f.into_inner().map_err(|_| std::io::ErrorKind::Other)?;
    let Some(miss) = miss else { return Ok(Ok(())) };
    gone.extend(left.flatten());
    let gone: std::collections::HashSet<&str> = gone.into_iter().collect();
    for l in std::fs::read_to_string(old).unwrap_or_default().lines() {
        let v: Vec<Json> = Json::read(l).iter().flat_map(|j| j.list("results")).filter(|r| r.text("Name").is_some_and(|n| gone.contains(n))).cloned().collect();
        if !v.is_empty() { writeln!(f, "{}", Json::Map(vec![("results".into(), Json::List(v))]).write())?; }
    }
    Ok(Err(miss))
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
    /// Few questions at once, and what isn't answered stays as it was.
    #[test]
    fn some_questions_may_fail() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let d = tempfile::tempdir().unwrap();
        let (old, to) = (d.path().join("old"), d.path().join("new"));
        let names: Vec<String> = (0..ASKED * 9 - 5).map(|n| format!("p{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let answer = |v: &[&str], version: &str| format!("{{\"results\":[{}]}}", v.iter().map(|n| format!("{{\"Name\":\"{n}\",\"Version\":\"{version}\"}}")).collect::<Vec<_>>().join(",")).into_bytes();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap().lines().flat_map(|l| Json::read(l).unwrap().list("results").to_vec()).map(|r| (r.text("Name").unwrap().to_owned(), r.text("Version").unwrap().to_owned())).collect::<std::collections::BTreeMap<_, _>>();
        let (now, most, asked) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let slowly = |v: &[&str]| { asked.fetch_add(1, SeqCst); most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst); std::thread::sleep(Duration::from_millis(20)); now.fetch_sub(1, SeqCst); Ok(answer(v, "1")) };
        assert_eq!(unrated(&names, &old, &old, slowly).unwrap(), Ok(()));
        assert_eq!((read(&old).len(), asked.load(SeqCst), most.load(SeqCst)), (names.len(), 9, AT_ONCE));
        // One is refused, and one gets something else. Those are known from before.
        let one = |v: &[&str]| if v.contains(&"p250") { Err(Miss::Server) } else if v.contains(&"p700") { Ok(br#"{"error":"Too many requests.","resultcount":0,"results":[],"type":"error","version":5}"#.to_vec()) } else { Ok(answer(v, "2")) };
        assert_eq!(unrated(&names, &old, &to, one).unwrap(), Err(Miss::Server));
        let v = read(&to);
        assert_eq!((v.len(), v.values().filter(|v| *v == "1").count(), &*v["p250"], &*v["p700"], &*v["p900"]), (names.len(), ASKED * 2, "1", "1", "2"));
        // Nobody answers: each of them notices once, and nobody goes on asking.
        let asked = AtomicUsize::new(0);
        assert_eq!(unrated(&names, &old, &to, |_| { asked.fetch_add(1, SeqCst); Err(Miss::Down) }).unwrap(), Err(Miss::Down));
        assert_eq!((read(&to), asked.load(SeqCst)), (read(&old), AT_ONCE));
        // Nothing is known from before, or nothing is asked for.
        assert_eq!(unrated(&names, &d.path().join("none"), &to, one).unwrap(), Err(Miss::Server));
        assert_eq!(read(&to).len(), names.len() - ASKED * 2);
        assert_eq!((unrated(&[], &old, &to, one).unwrap(), read(&to).len()), (Ok(()), 0));
    }
    /// By another name it's the same file, and another one in its place isn't.
    #[test]
    fn a_file_is_known_again() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "x").unwrap();
        let was = which(&[&a]).unwrap();
        std::fs::rename(&a, &b).unwrap();
        assert!(which(&[&b]).unwrap() == was && which(&[&a, &b]).is_none());
        std::fs::write(&a, "x").unwrap();
        std::fs::rename(&a, &b).unwrap();
        assert!(which(&[&b]).unwrap() != was);
    }
    #[test]
    fn the_first_time_is_known() {
        let d = tempfile::tempdir().unwrap();
        assert!(is_first(d.path(), Aur::Vaur) && is_first(d.path(), Aur::Official));
        assert!(is_short(d.path(), Aur::Vaur) && is_short(d.path(), Aur::Official));
        std::fs::write(d.path().join("vaur.json.gz"), "x").unwrap();
        assert!(!is_first(d.path(), Aur::Vaur) && is_first(d.path(), Aur::Official));
        // The rest of it isn't there.
        assert!(is_short(d.path(), Aur::Vaur));
        std::fs::rename(d.path().join("vaur.json.gz"), d.path().join("aur.json.gz")).unwrap();
        assert!(!is_first(d.path(), Aur::Vaur) && !is_first(d.path(), Aur::Official));
        assert!(!is_short(d.path(), Aur::Vaur) && !is_short(d.path(), Aur::Official));
    }
    /// SIMI=<program> SIMI_CACHE=<folder> cargo test --release -p simi -- --ignored --nocapture really_fetches
    #[test]
    #[ignore = "needs the network"]
    fn really_fetches() {
        let d = PathBuf::from(std::env::var("SIMI_CACHE").unwrap());
        for a in [Aur::Vaur, Aur::Official, Aur::Official] { let t = std::time::Instant::now(); println!("{a:?}: {:?}, {:.1} s", lists(&d, a, &|| println!("early: {:.1} s", t.elapsed().as_secs_f32())), t.elapsed().as_secs_f32()); }
        let t = std::time::Instant::now();
        println!("{:?}, {:.1} s", popular_now(&d).map(|v| v.len()), t.elapsed().as_secs_f32());
    }
}
