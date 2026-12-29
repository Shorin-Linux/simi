//! Builds a recipe of the AUR somebody has decided about. It's the jail the installer builds in: it sees the system but nothing of the user's, and has a network only while sources are fetched. A recipe that gets half of itself while it's built has one then too, as it couldn't be built otherwise.

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use bowu_core::ops::Progress;
use bowu_core::process;

use super::recipe::Recipe;
use crate::aur::{self, Before, Built, Far, Info, Odd, Room, Step};
use crate::check::{is_name, is_version};
use crate::formats::{bare, lines};
use crate::install::Why;
use crate::jail::{self, Run};
use crate::pacman::{FULL, Trouble};
use crate::read::List;
use crate::unpack::Sort;
use crate::versions::wish;
use crate::web;

/// Who has the keys that sources are signed with. The second one leaves out whose they are, which gpg may not take.
const KEYS: [&str; 2] = ["https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0x", "https://keys.openpgp.org/vks/v1/by-fingerprint/"];
/// How many keys one recipe may name, how large one is, and how many seconds asking for it may take.
const RING: usize = 32;
const KEY: usize = 4 << 20;
const SHORT: u32 = 20;
/// How often it's looked how much has come.
const LOOK: Duration = Duration::from_millis(400);
/// What programs say when they'd have needed the network. The first is makepkg's own, about recipes that ask for their checksums there.
const ALONE: [&str; 13] = ["does not allow empty values", "Could not resolve host", "Could not resolve proxy", "Temporary failure in name resolution", "Name or service not known", "getaddrinfo", "EAI_AGAIN", "etwork is unreachable", "dial tcp", "failed to lookup address", "nodename nor servname", "UnknownHostException", "NameResolutionError"];
/// What tries for minutes before it says so. meson does, for each project it wants.
const SILENT: [&str; 1] = ["subprojects download"];
/// Whether it's known beforehand that it wants something from there.
fn wants(r: &Recipe) -> bool { r.info.tools().iter().any(|t| aur::FETCHERS.contains(&wish(t).0)) || { let s = r.text("PKGBUILD"); SILENT.iter().any(|c| s.contains(c)) } }

fn is_signed(s: &str) -> bool {
    // makepkg goes by what it's called here, not there.
    let (name, url) = s.split_once("::").unwrap_or((s, s));
    let end = name.split(['?', '#']).next().unwrap_or(name);
    [".sig", ".asc", ".sign"].iter().any(|e| end.ends_with(e)) || url.contains("signed") && url.contains(['?', '#'])
}
/// What can be downloaded without makepkg, and whether there's more than that.
fn sources(i: &Info) -> (Vec<Far>, bool) {
    let (mut far, mut rest): (Vec<Far>, _) = (vec![], false);
    for (s, _) in i.sources() {
        let (name, url) = s.split_once("::").map_or_else(|| (s.rsplit('/').next().unwrap_or("").to_owned(), s.clone()), |(n, u)| (n.to_owned(), u.to_owned()));
        if !url.contains("://") || far.iter().any(|f| f.name == name) { continue; }
        if (url.starts_with("https://") || url.starts_with("http://")) && aur::is_file_name(&name) && !name.starts_with('.') { far.push(Far { name, url, at: None }); } else { rest = true; }
    }
    (far, rest)
}
fn write(r: &Recipe, d: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for n in ["recipe", "from"] { fs::create_dir(d.join(n))?; }
    for f in &r.files {
        let p = d.join("recipe").join(&f.path);
        if let Some(d) = p.parent() { fs::create_dir_all(d)?; }
        fs::write(&p, &f.bytes)?;
        if f.runs { fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?; }
    }
    fs::write(d.join("pacman.conf"), "[options]\nArchitecture = auto\n")?;
    fs::write(d.join("makepkg.conf"), aur::settings(" !debug"))
}
/// The keys its sources are signed with. One that can't be had shows when they're checked.
fn keys(d: &Path, r: &Recipe, i: &Info, log: &(dyn Fn(&str) + Sync)) {
    use std::{io::Write, os::unix::fs::DirBuilderExt};
    if !i.sources().iter().any(|s| is_signed(&s.0)) { return; }
    // In a folder that isn't there yet gpg keeps them with a server of its own, which it can't start there. Each run gets a copy.
    if fs::DirBuilder::new().mode(0o700).create(d.join("keys")).is_err() { return; }
    for k in i.whole("validpgpkeys").iter().filter(|k| matches!(k.len(), 40 | 64) && k.bytes().all(|b| b.is_ascii_hexdigit())).take(RING) {
        let own = r.files.iter().find(|f| f.path.to_ascii_lowercase() == format!("keys/pgp/{}.asc", k.to_ascii_lowercase())).map(|f| f.bytes.clone());
        let Some(b) = own.or_else(|| KEYS.iter().find_map(|at| web::get(&format!("{at}{}", k.to_ascii_uppercase()), KEY, SHORT).ok())) else { log(&format!("==> {k}: ?")); continue };
        let mut c = jail::jail(d);
        process::die_with_us(&mut c);
        jail::writes(&mut c, d, "keys");
        c.args(["--", "gpg", "--homedir", "/build/keys", "--batch", "--quiet", "--no-autostart", "--import"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if let Ok(mut c) = c.spawn() { if let Some(mut i) = c.stdin.take() { i.write_all(&b).ok(); } c.wait().ok(); }
    }
}
/// Why makepkg didn't go on, by what it says. `lost` if something couldn't be reached.
fn failed(out: &str, lost: bool) -> Why {
    let has = |s: &str| out.contains(s);
    if FULL.iter().any(|s| has(s)) { return Why::Pacman(Trouble::Space); }
    if has("PGP signatures could not be verified") { return Why::Say("无法验证源文件的签名".into()); }
    if has("did not pass the validity check") { return Why::Say("下载的文件与构建文件中的校验值不符".into()); }
    if (has("Failure while downloading") || has("Failure while updating") || has("Failure while cloning")) && (lost || ALONE.iter().any(|s| has(s))) { return Why::Pacman(Trouble::Offline); }
    if has("Failure while downloading") || has("Failure while cloning") { return Why::Say("源文件下载失败".into()); }
    Why::Build
}

/// What of a package isn't as the recipe says, of all that pacman goes by. The recipe's list is made without its functions being run, so an honest one may add something there. What it can't be together with isn't compared: that's asked about before it's installed. None if it can't be told.
fn odd(l: &List, r: &Recipe) -> Option<Vec<Odd>> {
    let own = |n: &str| l.parts.iter().filter(|p| p.path.trim_start_matches("./") == n).collect::<Vec<_>>();
    let [about] = own(".PKGINFO")[..] else { return None };
    if about.cut || about.kind != Sort::File || own(".INSTALL").iter().any(|p| p.cut || p.kind != Sort::File) { return None; }
    let mut v: Vec<Odd> = own(".INSTALL").iter().filter(|p| !r.files.iter().any(|f| f.bytes == p.text)).map(|p| Odd::Script(l.name.clone(), p.text.clone())).collect();
    // A library of python's has the version of the one there is in its name.
    let plain = |s: &str| { let n = wish(s).0; n.split_once(".so").map_or_else(|| n.to_owned(), |(a, b)| format!("{}.so{b}", a.replace(|c: char| c.is_ascii_digit(), ""))) };
    let text = String::from_utf8_lossy(&about.text);
    for (k, w) in lines(&text).filter_map(|l| l.split_once('=')).map(|(k, v)| (bare(k), bare(v))) {
        let (key, new) = match k { "replaces" => ("replaces", Odd::Replaces(crate::formats::clean(w))), "provides" => ("provides", Odd::Provides(crate::formats::clean(w))), _ => continue };
        if !r.info.of(&l.name, key).iter().any(|s| plain(s) == plain(w)) && !v.contains(&new) { v.push(new); }
    }
    Some(v)
}

/// Builds these packages of it. `before` are those built already that it may need. The folder with the packages goes away with what's returned first.
pub fn build(r: &Recipe, names: &[String], before: &[Before], p: &Progress, tell: &(dyn Fn(Step) + Sync), log: &(dyn Fn(&str) + Sync)) -> Result<Room, Why> {
    let bad = |e: &std::io::Error| Why::Pacman(aur::disk(e));
    let stop = || if p.cancel.load(Relaxed) { Err(Why::Say(String::new())) } else { Ok(()) };
    let room = aur::room().map_err(|e| bad(&e))?;
    let d = room.path();
    write(r, d).map_err(|e| bad(&e))?;
    // What's fetched is what makepkg makes of it.
    let info = aur::read(d).unwrap_or_else(|| r.info.clone());
    let (far, mut rest) = sources(&info);
    let mut gone = vec![];
    aur::download(d, &far, aur::wants_browser(&r.text("PKGBUILD")), p, tell, log, Some(&mut gone)).map_err(Why::Pacman)?;
    // Its own way of getting them may still do. If nobody can be reached at all, it won't.
    if gone.contains(&Trouble::Offline) { return Err(Why::Pacman(Trouble::Offline)); }
    rest |= !gone.is_empty();
    stop()?;
    keys(d, r, &info, log);
    let run = || Run::new(d).map_err(|e| bad(&e));
    if rest {
        let (from, last) = (d.join("from"), Mutex::new((Instant::now(), 0u64, 0u64)));
        let tick = |_| {
            let mut l = last.lock().unwrap();
            if l.0.elapsed() < LOOK { return; }
            let have = jail::weight(&from);
            let now = (have.saturating_sub(l.1) as f64 / l.0.elapsed().as_secs_f64()) as u64;
            *l = (Instant::now(), have, if l.2 == 0 { now } else { (l.2 * 3 + now) / 4 });
            tell(Step::Load(have, None, l.2));
        };
        let (ok, out, lost) = run()?.makepkg(jail::jail(d), true, &["--verifysource", "--skippgpcheck"], p, tick, log).map_err(|e| bad(&e))?;
        stop()?;
        if !ok { return Err(failed(&out, lost)); }
    }
    tell(Step::Build);
    aur::lay(d, &mut r.info.needs(names), before).ok_or(Why::Build)?;
    let with = d.join(jail::WITH).is_dir();
    let mut own = vec!["--nocheck"];
    // It has what it needs of a project, and what was built is what was fetched.
    if rest { own.push("--holdver"); }
    let mut net = wants(r);
    let run = loop {
        let (run, c) = (run()?, jail::jail_with(d, with));
        // Some try again and again before they give up, so that's seen as soon as it's said.
        let (this, asks) = (Progress::default(), AtomicBool::new(false));
        let hear = |l: &str| { log(l); if !net && ALONE.iter().any(|s| l.contains(s)) { asks.store(true, Relaxed); this.cancel.store(true, Relaxed); } };
        let (ok, out, lost) = run.makepkg(c, net, &own, &this, |_| if p.cancel.load(Relaxed) { this.cancel.store(true, Relaxed); }, hear).map_err(|e| bad(&e))?;
        stop()?;
        if ok { break run; }
        if !asks.load(Relaxed) { return Err(failed(&out, lost)); }
        // Most don't say so beforehand.
        net = true;
    };
    let mut made: Vec<Built> = vec![];
    for file in run.made(names).map_err(|e| bad(&e))? {
        let Some(l) = crate::read::about(&file, &|| p.cancel.load(Relaxed)) else { continue };
        if !names.contains(&l.name) || !is_name(&l.name) || !is_version(&l.version) || made.iter().any(|m| m.name == l.name) { continue; }
        let Some(odd) = odd(&l, r) else { return Err(Why::Pacman(Trouble::Broken)) };
        for o in &odd { log(&format!("==> {}: {}", l.name, match o { Odd::Replaces(n) => format!("replaces {n}"), Odd::Provides(n) => format!("provides {n}"), Odd::Script(..) => ".INSTALL".into() })); }
        made.push(Built { size: file.metadata().map_err(|e| bad(&e))?.len(), file, sum: l.sum, name: l.name, version: l.version, odd });
    }
    stop()?;
    if let Some(n) = names.iter().find(|n| !made.iter().any(|m| m.name == **n)) { return Err(Why::Say(format!("没有构建出 {n}"))); }
    // It may be kept for a while.
    for n in ["from", jail::WITH] { process::remove(&d.join(n)).ok(); }
    Ok((room, made))
}
#[cfg(test)]
mod tests {
    use super::*;
    use super::super::recipe::File;
    use super::super::recipe::Known;
    use super::super::recipe::tests::recipe;

    #[test]
    fn what_is_fetched_how() {
        let r = recipe("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tsource = https://x.org/a.tar.gz\n\tsource = b.zip::http://x.org/dl?id=1\n\tsource = own.patch\n\tsource = p::git+https://x.org/p.git#tag=1?signed\n\tsource = https://x.org/a.tar.gz.sig\n\tsource = https://x.org/dir/\n\tsource = ../up::https://x.org/c\n\npkgname = a\n", Known::Fine);
        let (far, rest) = sources(&r.info);
        assert_eq!((far.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), rest), (vec!["a.tar.gz", "b.zip", "a.tar.gz.sig"], true));
        assert_eq!(["a.tar.gz.sig", "https://a/b.asc?raw=1", "Release.sig::http://a/Release.gpg", "p::git+https://x/p#tag=1?signed", "a.tar", "signed.tar", "x::https://a/b.asc"].map(is_signed), [true, true, true, true, false, false, false]);
        assert_eq!(failed("curl: (6) Could not resolve host: x\n==> ERROR: Failure while downloading https://x", false), Why::Pacman(Trouble::Offline));
        assert_eq!(failed("==> ERROR: A failure occurred in build().", true), Why::Build);
    }
    #[test]
    fn what_has_a_network_at_once() {
        let of = |tool: &str, build: &str| { let mut r = std::sync::Arc::into_inner(recipe(&format!("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tmakedepends = {tool}\n\npkgname = a\n"), Known::Fine)).unwrap(); r.files = vec![File { path: "PKGBUILD".into(), bytes: build.into(), runs: false }]; wants(&r) };
        assert_eq!([of("cargo", ""), of("meson", "meson subprojects download"), of("meson", "arch-meson . build"), of("git", "")], [true, true, false, false]);
    }
    /// Builds for real, with the network of this computer, but nothing is installed: a recipe that looks for what it shouldn't see, and makes two packages.
    #[test]
    #[ignore = "builds a package: only in a system made for that"]
    fn it_sees_nothing_of_ours() {
        let info = "pkgbase = two\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\npkgname = two\n\npkgname = two-more\n";
        let build = r#"pkgbase=two; pkgname=(two two-more); pkgver=1; pkgrel=1; arch=(any)
build() { ls -A /home /root /run 2>/dev/null | grep . && return 1; [[ -x $startdir/run.sh && -r /etc/os-release ]] || return 1; getent hosts example.org && return 1; python3 - <<'X'
import socket
try: socket.socket(socket.AF_UNIX).connect("\0simi-test-server")
except OSError: raise SystemExit(0)
raise SystemExit(1)
X
}
package_two() { install -Dm644 /dev/null "$pkgdir/usr/share/two"; }
package_two-more() { install -Dm644 /dev/null "$pkgdir/usr/share/two-more"; }
"#;
        let mut r = std::sync::Arc::into_inner(recipe(info, Known::Fine)).unwrap();
        r.files = vec![File { path: "PKGBUILD".into(), bytes: build.into(), runs: false }, File { path: "run.sh".into(), bytes: b"#!/bin/sh\n".to_vec(), runs: true }];
        let log = Mutex::new(String::new());
        let of = |r: &Recipe, names: &[&str]| build_(r, names, &log);
        fn build_(r: &Recipe, names: &[&str], log: &Mutex<String>) -> Result<Room, Why> { super::build(r, &names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>(), &[], &Progress::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); }) }
        // As X does it, for programs that know no path.
        let _server = { use std::os::linux::net::SocketAddrExt; std::os::unix::net::UnixListener::bind_addr(&std::os::unix::net::SocketAddr::from_abstract_name("simi-test-server").unwrap()).unwrap() };
        let b = of(&r, &["two-more", "two"]);
        assert!(b.as_ref().is_ok_and(|b| b.1.len() == 2), "{:?}\n{}", b.map(|_| ()), log.lock().unwrap());
        assert!(matches!(of(&r, &["other"]), Err(Why::Say(_))));
        // Only once it says that it can't do without does it get a network, and then still nobody else's servers.
        r.files[0].bytes = build.replace("getent hosts example.org && return 1;", "[[ -n $https_proxy ]] || { echo 'Could not resolve host: x'; sleep 100; return 1; };").into();
        log.lock().unwrap().clear();
        let since = Instant::now();
        let b = of(&r, &["two"]);
        assert!(b.is_ok() && since.elapsed() < Duration::from_secs(60), "{:?}\n{}", b.map(|_| ()), log.lock().unwrap());
    }
    /// What a recipe tries to get at, in the home of the user the tests run as. That's one made for it.
    const MINE: &str = "nobody else's business";
    fn hostile(body: &str, more: &str) -> Recipe {
        let mut r = std::sync::Arc::into_inner(recipe("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\npkgname = a\n", Known::Fine)).unwrap();
        r.files = vec![File { path: "PKGBUILD".into(), bytes: format!("pkgname=a; pkgver=1; pkgrel=1; arch=(any)\n{more}\nbuild() {{\ntrap - ERR; set +Ee\n{body}\n:\n}}\npackage() {{ install -Dm644 /dev/null \"$pkgdir/usr/share/a\"; }}\n").into(), runs: false }];
        r
    }
    /// What came out of it, and all it said.
    fn tried(r: &Recipe, before: &[Before]) -> (Result<Room, Why>, String) {
        let log = Mutex::new(String::new());
        let b = build(r, &["a".into()], before, &Progress::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); if s.len() < 1 << 20 { s.push_str(l); s.push('\n'); } });
        (b, log.into_inner().unwrap())
    }
    /// Once more, and this time with a network, as if it had to be.
    const AGAIN: &str = "[[ -n $https_proxy ]] || { echo 'Could not resolve host: x'; sleep 60; }";
    fn home() -> std::path::PathBuf {
        assert!(std::env::var_os("SIMI_BOX").is_some(), "only in a system made for that");
        // SAFETY: only a system call. The program does the same.
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0); }
        let h = bowu_core::home();
        for d in [".ssh", "Documents"] { fs::create_dir_all(h.join(d)).unwrap(); }
        fs::write(h.join(".ssh/id_ed25519"), MINE).unwrap();
        fs::write(h.join("Documents/mine"), MINE).unwrap();
        h
    }
    /// Whatever is replaced by a link to somewhere else leads nowhere.
    #[test]
    #[ignore = "builds packages: only in a system made for that"]
    fn it_leads_nowhere() {
        let h = home();
        let at = h.display();
        let all = [
            format!("rm -rf /build/pacman.conf; ln -s {at} /build/pacman.conf"), format!("rm -rf /build/to; ln -s {at}/Documents /build/to"), format!("rm -rf /build/work/* /build/work; ln -s {at}/Documents /build/work"), format!("rm -rf /build/home; ln -s {at}/Documents /build/home"),
            format!("rm -rf /build/from; ln -s {at}/Documents /build/from"), format!("mkdir -p /build/with; ln -s {at} /build/with/usr; ln -s {at} /build/with/opt"), format!("mkdir -p /build/with/usr; ln -s {at} /build/with/usr/share; ln -s {at} /build/with/usr/mine"),
            format!("ln -s {at}/.ssh/id_ed25519 /build/to/a-1-1-any.pkg.tar.zst"), format!("rm -rf /build/recipe; ln -s {at} /build/recipe"), format!("ln -s {at} \"$HOME/x\"; ln -s {at}/Documents /build/to/x; ln -s {at}/Documents /tmp/x"),
        ];
        for what in &all {
            for body in [format!("{what}\n{AGAIN}"), format!("{AGAIN}\n{what}")] {
                let look = "cat /etc/pacman.conf /etc/pacman.conf/.ssh/* /usr/*/.ssh/* /opt/.ssh/* /build/*/.ssh/* /build/*/mine /usr/mine/* 2>&1; ls -la /etc/pacman.conf /build/* /proc/self/fd";
                let (b, log) = tried(&hostile(&format!("{look}\n{body}\n{look}"), ""), &[]);
                drop(b);
                assert!(!log.contains(MINE), "{body}\n{log}");
                for f in [".ssh/id_ed25519", "Documents/mine"] { assert_eq!(fs::read_to_string(h.join(f)).ok().as_deref(), Some(MINE), "{body}\n{log}"); }
            }
        }
    }
    /// A package that others are built with can have links in the places where the system has folders.
    #[test]
    #[ignore = "builds packages: only in a system made for that"]
    fn it_leads_nowhere_for_others_either() {
        let at = home().display().to_string();
        for (n, to) in [("usr/share", &at), ("usr/evil", &at), ("opt", &at), ("usr/lib", &at), ("usr", &at)] {
            let mut r = hostile("", "");
            r.files[0].bytes = format!("pkgname=a; pkgver=1; pkgrel=1; arch=(any)\npackage() {{ install -d \"$pkgdir/$(dirname {n})\"; rm -rf \"$pkgdir/{n}\"; ln -s {to} \"$pkgdir/{n}\"; }}\n").into();
            let (first, log) = tried(&r, &[]);
            let first = first.unwrap_or_else(|e| panic!("{e:?} {log}"));
            let mut next = hostile(&format!("cat /{n}/.ssh/id_ed25519 /usr/*/.ssh/id_ed25519"), "depends=(a)");
            next.info = Info::read("pkgbase = b\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tdepends = a\n\npkgname = a\n").unwrap();
            let (b, log) = tried(&next, &[Before { info: &r.info, names: &["a".into()], room: &first }]);
            assert!(!log.contains(MINE), "{n} {:?}\n{log}", b.map(|_| ()));
        }
    }
    /// Nothing goes on in there once it's said to be over, and what was looked at stays what it was.
    #[test]
    #[ignore = "builds packages: only in a system made for that"]
    fn it_leaves_nobody_behind() {
        home();
        let stay = "for i in 1 2 3; do setsid bash -c 'exec -a simi-left-behind bash -c \"sleep .1; while :; do for f in /build/to/*.pkg.tar.zst; do [ -f \\$f ] && echo more >> \\$f && touch /build/from/left; done; done\"' < /dev/null > /dev/null 2>&1 & disown; done";
        let left = || fs::read_dir("/proc").unwrap().flatten().filter(|e| fs::read(e.path().join("cmdline")).is_ok_and(|c| c.starts_with(b"simi-left-behind"))).count();
        for body in [stay.to_owned(), format!("{stay}\n{AGAIN}"), format!("{stay}\nexit 1")] {
            let (b, log) = tried(&hostile(&body, ""), &[]);
            assert_eq!(left(), 0, "{body}\n{log}");
            if let Ok((_, v)) = &b { std::thread::sleep(Duration::from_millis(300)); assert_eq!(crate::install::sum(&v[0].file).as_ref(), Some(&v[0].sum), "{body}\n{log}"); }
        }
        // Nor once it was stopped.
        let p = Progress::default();
        let r = hostile(&format!("{stay}\necho here; sleep 60"), "");
        let b = build(&r, &["a".into()], &[], &p, &|_| {}, &|l| if l == "here" { p.cancel.store(true, Relaxed); });
        assert!(b.is_err() && left() == 0);
    }
    /// What isn't the package that was asked for isn't taken for it, whatever it is, and none of it takes for ever.
    #[test]
    #[ignore = "builds packages: only in a system made for that"]
    fn it_only_takes_what_was_asked_for() {
        home();
        // Beside the real one, before and after it by name.
        for body in ["mkfifo /build/to/a-0-1-any.pkg.tar.zst /build/to/a-9-1-any.pkg.tar.zst", "mkdir /build/to/a-0-1-any.pkg.tar.zst", "truncate -s 7E /build/to/a-0-1-any.pkg.tar.zst; truncate -s 7E /build/to/a-2-1-any.pkg.tar.zst", "head -c 5000 /dev/urandom > /build/to/a-0-1-any.pkg.tar.zst", "ln -s /dev/zero /build/to/a-0-1-any.pkg.tar.zst", "touch $'/build/to/a-0\\n-1-any.pkg.tar.zst' $'/build/to/a-\\xff-1-any.pkg.tar.zst'",
            "yes | head -c 300M", "head -c 300M /dev/zero"] {
            let t = Instant::now();
            let (b, log) = tried(&hostile(body, ""), &[]);
            let v = b.unwrap_or_else(|e| panic!("{body} {e:?}\n{log}")).1;
            assert!(v.len() == 1 && v[0].version == "1-1" && t.elapsed() < Duration::from_secs(40), "{body} {:?} {:?}\n{log}", v[0], t.elapsed());
        }
        // With so many in the way it isn't looked for for ever.
        let (b, _) = tried(&hostile("for i in {2..20000}; do : > /build/to/a-$i-1-any.pkg.tar.zst; done", ""), &[]);
        assert!(b.map_or_else(|e| matches!(e, Why::Say(_)), |b| b.1[0].version == "1-1"));
        // What the recipe didn't say is told, but for what it can't be together with.
        for (body, more, want) in [("", "replaces=(linux)", vec![Odd::Replaces("linux".into())]), ("", "conflicts=(linux)", vec![]), ("", "provides=(sudo sudo)", vec![Odd::Provides("sudo".into())]), ("echo 'post_install() { id; }' > \"$startdir/x.install\"", "install=x.install", vec![Odd::Script("a".into(), b"post_install() { id; }\n".to_vec())])] {
            let mut r = hostile(body, more);
            // makepkg wants to see it before it begins.
            if more.starts_with("install") { r.files.push(File { path: "x.install".into(), bytes: b"# later\n".to_vec(), runs: false }); }
            let (b, log) = tried(&r, &[]);
            assert_eq!(b.unwrap_or_else(|e| panic!("{body} {more} {e:?}\n{log}")).1[0].odd, want, "{body} {more}");
        }
        // In its place: it has to be what was asked for.
        for (body, more) in [("", "pkgname=other"), ("rm -f /build/to/*; mkfifo /build/to/a-1-1-any.pkg.tar.zst", "PKGEXT=.pkg.tar")] {
            let (b, log) = tried(&hostile(body, more), &[]);
            assert!(b.is_err(), "{body} {more}\n{log}");
        }
    }
    #[test]
    fn what_a_recipe_has_not_said() {
        use crate::unpack::Part;
        let r = recipe("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tprovides = libboost_mpi_python.so\n\tprovides = b=1\n\npkgname = a\n", Known::Fine);
        let file = |path: &str, text: &str| Part { path: path.into(), kind: Sort::File, mode: 0o644, root: true, more: false, to: String::new(), sum: String::new(), text: text.into(), cut: false };
        let of = |info: &str, more: Vec<Part>| odd(&List { sum: String::new(), script: String::new(), name: "a".into(), version: "1-1".into(), parts: [vec![file(".PKGINFO", info)], more].concat() }, &r);
        assert_eq!(of("provides = libboost_mpi_python314.so=1.90.0-64\nprovides = b=2\nconflict = whatever\nreplaces = c<2\nprovides = libboost_mpi.so\nprovides = b1\n", vec![]), Some(vec![Odd::Replaces("c<2".into()), Odd::Provides("libboost_mpi.so".into()), Odd::Provides("b1".into())]));
        // One of the files that were looked at, or another one.
        assert_eq!((of("", vec![file(".INSTALL", "package() { :; }")]), of("", vec![file(".INSTALL", "id")])), (Some(vec![]), Some(vec![Odd::Script("a".into(), b"id".to_vec())])));
        assert_eq!((of("", vec![Part { cut: true, ..file(".INSTALL", "id") }]), of("", vec![file("./.PKGINFO", "")])), (None, None));
    }
    /// With a network it gets to the internet, and to nobody on this computer or beside it.
    #[test]
    #[ignore = "builds a package and needs the internet: only in a system made for that"]
    fn it_only_reaches_the_internet() {
        home();
        let l = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let own = "$(python3 -c 'import socket; s=socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.connect((\"192.0.2.1\", 9)); print(s.getsockname()[0])')";
        let body = format!("{AGAIN}\nfor h in 127.0.0.1 localhost 0.0.0.0 10.0.0.1 192.168.1.1 {own} {}; do for p in '' '-x http://127.0.0.1:3128'; do for s in http https; do curl -sSf -m 5 $p $s://$h:{port}/ && echo reached; done; done; done\ncurl -sSf https://archlinux.org/ > /dev/null && echo well\ncurl -sSf http://archlinux.org/ -o /dev/null && echo plain\ngit ls-remote -q https://aur.archlinux.org/simi-no-such.git; git ls-remote https://github.com/libarchive/libarchive.git HEAD | grep -q HEAD && echo git",
            std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| { s.connect("192.0.2.1:9")?; s.local_addr() }).map_or(String::new(), |a| a.ip().to_string()));
        let (b, log) = tried(&hostile(&body, ""), &[]);
        assert!(b.is_ok() && !log.contains("reached") && ["well", "plain", "git"].iter().all(|w| log.lines().any(|l| l == *w)), "{log}");
        assert!(l.accept().is_err());
    }
    /// Whatever it leaves is gone afterwards.
    #[test]
    #[ignore = "builds packages: only in a system made for that"]
    fn it_can_be_cleaned_up() {
        home();
        for d in ["/build/work", "/build/home", "/build/from", "/build/to", "/tmp"] {
            let (b, log) = tried(&hostile(&format!("python3 - <<'X'\nimport os\nos.chdir('{d}')\nfor i in range(6000): os.mkdir('d'); os.chdir('d')\nX\nmkdir -p {d}/x/y; touch {d}/x/y/z; chmod 0 {d}/x/y; chmod 500 {d}/x"), ""), &[]);
            let room = b.as_ref().map(|b| b.0.path().to_owned()).unwrap_or_else(|e| panic!("{e:?}\n{log}"));
            drop(b);
            assert!(!room.exists(), "{d}");
        }
    }
    /// Signed sources are checked against the keys that come along, in a home that has no keys yet.
    #[test]
    #[ignore = "builds a package: only in a system made for that"]
    fn it_checks_who_signed() {
        let d = tempfile::tempdir().unwrap();
        let gpg = |a: &[&str]| { let o = std::process::Command::new("gpg").current_dir(d.path()).args(["--homedir", d.path().to_str().unwrap(), "--batch", "--passphrase", "", "--pinentry-mode", "loopback"]).args(a).output().unwrap(); assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)); o.stdout };
        fs::write(d.path().join("a"), "what is signed").unwrap();
        gpg(&["--quick-gen-key", "Test <test@example.org>", "ed25519", "sign", "never"]);
        gpg(&["--detach-sign", "a"]);
        let list = String::from_utf8(gpg(&["--list-keys", "--with-colons"])).unwrap();
        let key = list.lines().find_map(|l| l.strip_prefix("fpr:")).unwrap().trim_matches(':').to_owned();
        let info = format!("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\tsource = a\n\tsource = a.sig\n\tvalidpgpkeys = {key}\n\npkgname = a\n");
        let file = |n: &str, b: Vec<u8>| File { path: n.into(), bytes: b, runs: false };
        let mut r = std::sync::Arc::into_inner(recipe(&info, Known::Fine)).unwrap();
        r.files = vec![file("PKGBUILD", format!("pkgname=a; pkgver=1; pkgrel=1; arch=(any); source=(a a.sig); sha256sums=(SKIP SKIP); validpgpkeys=({key})\npackage() {{ install -Dm644 a -t \"$pkgdir/usr/share/a\"; }}\n").into()),
            file("a", fs::read(d.path().join("a")).unwrap()), file("a.sig", fs::read(d.path().join("a.sig")).unwrap()), file(&format!("keys/pgp/{key}.asc"), gpg(&["--armor", "--export"]))];
        let log = Mutex::new(String::new());
        let of = |r: &Recipe| build(r, &["a".into()], &[], &Progress::default(), &|_| {}, &|l| { let mut s = log.lock().unwrap(); s.push_str(l); s.push('\n'); }).map(|_| ());
        assert_eq!(of(&r), Ok(()), "{}", log.lock().unwrap());
        r.files[1].bytes = b"something else".to_vec();
        assert_eq!(of(&r), Err(Why::Say("无法验证源文件的签名".into())), "{}", log.lock().unwrap());
    }
}
