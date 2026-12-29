//! Builds a recipe of the AUR somebody has decided about. It's the jail the installer builds in: it sees the system but nothing of the user's, and has a network only while sources are fetched. A recipe that gets half of itself while it's built has one then too, as it couldn't be built otherwise.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use bowu_core::ops::Progress;
use bowu_core::process;

use super::recipe::Recipe;
use crate::aur::{self, Before, Built, Far, Info, Room, Step};
use crate::check::{is_name, is_version};
use crate::install::Why;
use crate::pacman::{FULL, Trouble};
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
    for n in ["recipe", "from", "to", "home", "work"] { fs::create_dir(d.join(n))?; }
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
    // In a home that isn't there yet gpg keeps them with a server of its own, which it can't start there.
    if fs::DirBuilder::new().mode(0o700).create(d.join("home/.gnupg")).is_err() { return; }
    for k in i.whole("validpgpkeys").iter().filter(|k| matches!(k.len(), 40 | 64) && k.bytes().all(|b| b.is_ascii_hexdigit())).take(RING) {
        let own = r.files.iter().find(|f| f.path.to_ascii_lowercase() == format!("keys/pgp/{}.asc", k.to_ascii_lowercase())).map(|f| f.bytes.clone());
        let Some(b) = own.or_else(|| KEYS.iter().find_map(|at| web::get(&format!("{at}{}", k.to_ascii_uppercase()), KEY, SHORT).ok())) else { log(&format!("==> {k}: ?")); continue };
        let mut c = aur::jail(d);
        process::die_with_us(&mut c);
        c.args(["--", "gpg", "--batch", "--quiet", "--no-autostart", "--import"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if let Ok(mut c) = c.spawn() { if let Some(mut i) = c.stdin.take() { i.write_all(&b).ok(); } c.wait().ok(); }
    }
}
/// Why makepkg didn't go on, by what it says.
fn failed(out: &str) -> Why {
    let has = |s: &str| out.contains(s);
    if FULL.iter().any(|s| has(s)) { return Why::Pacman(Trouble::Space); }
    if has("PGP signatures could not be verified") { return Why::Say("无法验证源文件的签名".into()); }
    if has("did not pass the validity check") { return Why::Say("下载的文件与构建文件中的校验值不符".into()); }
    if (has("Failure while downloading") || has("Failure while updating") || has("Failure while cloning")) && ALONE.iter().any(|s| has(s)) { return Why::Pacman(Trouble::Offline); }
    if has("Failure while downloading") || has("Failure while cloning") { return Why::Say("源文件下载失败".into()); }
    Why::Build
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
    let make = |c: Command, more: &[&str]| { let mut c = c; c.args(["--", "makepkg", "--config", "/build/makepkg.conf", "--nodeps", "--noconfirm", "--noprogressbar"]).args(more); c };
    if rest {
        let (from, last) = (d.join("from"), Mutex::new((Instant::now(), 0u64, 0u64)));
        let tick = |_| {
            let mut l = last.lock().unwrap();
            if l.0.elapsed() < LOOK { return; }
            let have = all(&from);
            let now = (have.saturating_sub(l.1) as f64 / l.0.elapsed().as_secs_f64()) as u64;
            *l = (Instant::now(), have, if l.2 == 0 { now } else { (l.2 * 3 + now) / 4 });
            tell(Step::Load(have, None, l.2));
        };
        let (ok, out) = process::run(&mut make(aur::online(aur::jail(d)), &["--verifysource", "--skippgpcheck"]), "", p, tick, log).map_err(|e| bad(&e))?;
        stop()?;
        if !ok { return Err(failed(&out)); }
    }
    tell(Step::Build);
    aur::lay(d, &mut r.info.needs(names), before).ok_or(Why::Build)?;
    let with = d.join(aur::WITH).is_dir();
    let mut own = vec!["--nocheck"];
    // It has what it needs of a project, and what was built is what was fetched.
    if rest { own.push("--holdver"); }
    let mut net = wants(r);
    loop {
        let c = aur::jail_with(d, with);
        // Some try again and again before they give up, so that's seen as soon as it's said.
        let (this, asks) = (Progress::default(), AtomicBool::new(false));
        let hear = |l: &str| { log(l); if !net && ALONE.iter().any(|s| l.contains(s)) { asks.store(true, Relaxed); this.cancel.store(true, Relaxed); } };
        let (ok, out) = process::run(&mut make(if net { aur::online(c) } else { c }, &own), "", &this, |_| if p.cancel.load(Relaxed) { this.cancel.store(true, Relaxed); }, hear).map_err(|e| bad(&e))?;
        stop()?;
        if ok { break; }
        if !asks.load(Relaxed) { return Err(failed(&out)); }
        // Most don't say so beforehand.
        net = true;
        fs::rename(d.join("work"), d.join("work-1")).and_then(|()| fs::create_dir(d.join("work"))).map_err(|e| bad(&e))?;
        for e in fs::read_dir(d.join("to")).into_iter().flatten().flatten() { fs::remove_file(e.path()).ok(); }
    }
    let mut made: Vec<Built> = vec![];
    for e in fs::read_dir(d.join("to")).map_err(|e| bad(&e))?.flatten() {
        let Some(file) = aur::open(&e.path()) else { continue };
        let Some(l) = crate::read::list(&file, &|| p.cancel.load(Relaxed)) else { log(&format!("==> {}: ?", crate::formats::clean(&e.file_name().to_string_lossy()))); continue };
        if !names.contains(&l.name) || !is_name(&l.name) || !is_version(&l.version) || made.iter().any(|m| m.name == l.name) { continue; }
        made.push(Built { size: file.metadata().map_err(|e| bad(&e))?.len(), file, sum: l.sum, name: l.name, version: l.version });
    }
    stop()?;
    if let Some(n) = names.iter().find(|n| !made.iter().any(|m| m.name == **n)) { return Err(Why::Say(format!("没有构建出 {n}"))); }
    // It may be kept for a while.
    for n in ["work", "work-1", "from", "home", aur::WITH] { fs::remove_dir_all(d.join(n)).ok(); }
    Ok((room, made))
}
/// How much there is in a folder.
fn all(d: &Path) -> u64 { fs::read_dir(d).into_iter().flatten().flatten().map(|e| { let p = e.path(); match p.symlink_metadata() { Ok(m) if m.is_dir() => all(&p), Ok(m) => m.len(), Err(_) => 0 } }).sum() }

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
        assert_eq!(failed("curl: (6) Could not resolve host: x\n==> ERROR: Failure while downloading https://x"), Why::Pacman(Trouble::Offline));
        assert_eq!(failed("==> ERROR: A failure occurred in build()."), Why::Build);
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
        r.files[0].bytes = build.replace("getent hosts example.org && return 1;", "[[ -e /etc/resolv.conf ]] || { echo 'Could not resolve host: x'; sleep 100; return 1; };").into();
        log.lock().unwrap().clear();
        let since = Instant::now();
        let b = of(&r, &["two"]);
        assert!(b.is_ok() && since.elapsed() < Duration::from_secs(60), "{:?}\n{}", b.map(|_| ()), log.lock().unwrap());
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
