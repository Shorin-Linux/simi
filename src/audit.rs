//! Whether what came out of building is what it was meant to be. This is what everything rests on: what a recipe does while it's building stays in its sandbox, and of what it leaves behind every single thing has to be known.

use std::collections::{HashMap, HashSet};

use crate::aur::Info;
use crate::formats::{bare, lines};
use crate::plain::{self, World};
use crate::read::List;
use crate::unpack::{Part, Sort};

/// What the makers' own files have in them.
#[derive(Default)]
pub struct Theirs { /** Each by its sum: the rights nobody else may give it, and where it is. */ files: HashMap<String, (u32, Vec<String>)>, /** Where each of them is, and where it leads. */ links: HashSet<(String, String)>, /** Those anybody may write to. */ open: HashSet<String>, /** What their programs and menu entries are called. */ programs: HashSet<String>, /** All that their menu entries start something with, and what only some desktops know. */ words: HashSet<String>, /** What root runs of theirs. */ script: String }
impl Theirs {
    /// One of the files that was downloaded. What that one is called is up to the recipe, so it has no name here, and is good only for what may have any.
    pub fn add(&mut self, l: List) {
        self.files.entry(l.sum).or_default();
        self.script += &l.script;
        for p in l.parts {
            // That's what's in one that's no archive but only made smaller.
            if p.path == "data" { if p.kind == Sort::File { self.files.entry(p.sum).or_default(); } continue; }
            let path = usual(&p.path);
            let name = base(&path);
            if path.split('/').count() < 5 && (p.kind == Sort::Link || p.kind == Sort::File && (p.mode & 0o111 != 0 || !name.contains('.'))) { self.programs.insert(name.into()); }
            if let Some(n) = name.strip_suffix(".desktop") { self.programs.insert(n.into()); }
            if path.ends_with(".desktop") { for l in lines(&String::from_utf8_lossy(&p.text)).map(bare) { if l.starts_with("X-") { self.words.insert(l.into()); } else if let Some(w) = l.strip_prefix("Exec=").and_then(crate::entry::words) { self.words.extend(w.into_iter().skip(1)); } } }
            match p.kind {
                Sort::File => {
                    let f = self.files.entry(p.sum).or_default();
                    f.0 |= p.mode & 0o6002;
                    f.1.push(path);
                }
                Sort::Link => { self.links.insert((path, p.to)); }
                Sort::Folder => if p.mode & 0o002 != 0 { self.open.insert(path); },
                Sort::Odd => {}
            }
        }
    }
}
fn base(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
/// Where that is on Arch.
fn usual(p: &str) -> String {
    let p = p.trim_start_matches("./").trim_matches('/');
    [("usr/local/", "usr/"), ("lib64/", "usr/lib/"), ("lib/", "usr/lib/"), ("bin/", "usr/bin/"), ("sbin/", "usr/bin/")].iter().find_map(|(a, b)| p.strip_prefix(a).map(|r| format!("{b}{r}"))).unwrap_or_else(|| p.to_owned()).replacen("usr/sbin/", "usr/bin/", 1).replacen("usr/lib64/", "usr/lib/", 1)
}

/// Where a link ends up, if that's anywhere.
fn leads(path: &str, to: &str) -> Option<String> {
    if to.is_empty() { return None; }
    let mut v: Vec<&str> = if to.starts_with('/') { vec![] } else { path.split('/').collect() };
    v.pop();
    for s in to.split('/') { match s { "" | "." => {} ".." => { v.pop()?; } s => v.push(s) } }
    Some(v.join("/"))
}
/// Where the system looks for what archives have in folders of all kinds.
const SYSTEM: [(&str, &str); 7] = [("usr/lib/systemd/system", ".service"), ("usr/lib/systemd/system", ".timer"), ("usr/lib/systemd/user", ".service"), ("usr/lib/udev/rules.d", ".rules"), ("usr/share/polkit-1/actions", ".policy"), ("usr/share/dbus-1/services", ".service"), ("usr/share/dbus-1/system-services", ".service")];
/// Where pacman looks for what it runs besides.
const HOOKS: [&str; 2] = ["usr/share/libalpm/", "etc/pacman.d/"];

fn plain_name(s: &str) -> String { s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect() }
/// Three names deep: where things of one kind are.
fn kind(p: &str) -> &str { p.match_indices('/').nth(2).map_or(p, |(i, _)| &p[..i]) }
/// The same name, however it's written, or one that has the other in it.
fn alike(a: &str, b: &str) -> bool { let (a, b) = (plain_name(a), plain_name(b)); a.len().min(b.len()) > 2 && (a.contains(&b) || b.contains(&a)) }
fn first(s: &str) -> &str { s.split(['-', '_']).next().unwrap_or(s) }
/// The program a file for a shell to complete is about.
fn completes(path: &str) -> Option<&str> {
    let (dir, n) = path.rsplit_once('/')?;
    match dir { "usr/share/bash-completion/completions" => Some(n.trim_end_matches(".bash")), "usr/share/zsh/site-functions" => Some(n.trim_start_matches('_')), "usr/share/fish/vendor_completions.d" => n.strip_suffix(".fish"), _ => None }
}

/// A package that was built, and what's to be said about it.
pub struct Made<'a> { pub parts: &'a [Part], /** One of these. */ pub name: &'a str, pub info: &'a Info, /** Whether somebody has read the script with this sum. */ pub known: &'a dyn Fn(&str) -> bool, /** What the makers gave out, if nobody answers for the recipe: everything else has to be from there, but for what starts it, what stands in a menu, and what's to be read. */ pub makers: Option<&'a Theirs>, /** Whether a package of somebody else's is called like this, or has something at this path. */ pub others: &'a dyn Fn(&str) -> bool }

/// What's wrong with a package.
pub fn wrong(m: &Made) -> Option<String> {
    let parts: HashMap<&str, &Part> = m.parts.iter().map(|p| (p.path.trim_end_matches('/'), p)).collect();
    // Nothing twice: the last one would be what counts.
    if parts.len() != m.parts.len() { return Some("?".into()); }
    let about = parts.get(".PKGINFO").filter(|p| p.kind == Sort::File && !p.cut).map(|p| String::from_utf8_lossy(&p.text));
    if let Some(w) = about.map_or(Some(".PKGINFO".into()), |t| m.info.differs(m.name, &t)) { return Some(format!(".PKGINFO: {w}")); }
    let none = Theirs::default();
    let t = m.makers.unwrap_or(&none);
    let file = |p: &str| parts.get(p.trim_start_matches('/')).filter(|p| p.kind == Sort::File && t.files.contains_key(&p.sum)).copied();
    // Through links of its own as well.
    let end_of = |p: &str| { let mut p = p.trim_matches('/').to_owned(); for _ in 0..8 { match parts.get(p.as_str()) { Some(l) if l.kind == Sort::Link => p = leads(&p, &l.to)?, Some(_) => return Some(p), None => return None } } None };
    let runs = |p: &str| end_of(p).is_some_and(|p| parts[p.as_str()].kind == Sort::File && (file(&p).is_some() || p.starts_with("usr/bin/")));
    // A folder is theirs if nothing in it is anybody else's, and nothing in it leads out of it.
    let within = |p: &str, d: &str| p.strip_prefix(d).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    let holds = |p: &str| end_of(p).is_some_and(|d| m.makers.is_none() || match parts[d.as_str()].kind {
        Sort::File => file(&d).is_some(),
        Sort::Folder => m.parts.iter().filter(|q| within(&q.path, &d)).all(|q| match q.kind { Sort::Folder => true, Sort::File => file(&q.path).is_some(), Sort::Link => end_of(&q.path).is_some_and(|e| within(&e, &d)), Sort::Odd => false }),
        _ => false,
    });
    let rises = |p: &str| file(p).is_some_and(|f| t.files[&f.sum].0 & 0o4000 != 0) || base(p) == "chrome-sandbox" && file(p).is_some_and(|f| t.files[&f.sum].1.iter().any(|a| base(a) == "chrome-sandbox")) && lines(&t.script).any(|l| l.contains("chrome-sandbox") && ["4755", "u+s"].iter().any(|w| l.contains(w)));
    let short = m.name.trim_end_matches("-bin");
    // Being called like something else is of no use to it.
    let free = !(m.others)(short);
    // A folder called like the package or one of its programs is its own, unless it's there for others as well.
    let own = |p: &str| ["opt/", "usr/lib/", "usr/share/"].iter().find_map(|d| Some((*d, p.strip_prefix(d)?))).is_some_and(|(d, rest)| { let r = rest.split('/').next().unwrap_or(""); (d == "opt/" || r != rest && (free && plain_name(r) == plain_name(short) || parts.contains_key(format!("usr/bin/{r}").as_str()))) && !(m.others)(&format!("{d}{r}")) });
    let world = World { runs: &runs, holds: &holds, rises: &rises, says: &|w| t.words.contains(w) };
    for p in m.parts {
        let path = p.path.trim_end_matches('/');
        let bad = || Some(path.to_owned());
        let text = || std::str::from_utf8(&p.text).ok().filter(|_| !p.cut);
        // pacman's own come first and have no folder. It leaves out others.
        if path.starts_with('.') {
            match path {
                ".INSTALL" if p.kind == Sort::File => if !(m.known)(&p.sum) && let Some(w) = text().map_or(Some("?".into()), |t| plain::as_root(t, &world)) { return Some(format!("{path}: {w}")); },
                ".PKGINFO" | ".BUILDINFO" | ".MTREE" | ".CHANGELOG" if p.kind == Sort::File => {}
                "." if p.kind == Sort::Folder => {}
                _ => return bad(),
            }
            continue;
        }
        // Nothing that ends up elsewhere than it says.
        if path.split('/').any(|s| matches!(s, "" | "." | "..")) || path.match_indices('/').any(|(i, _)| parts.get(&path[..i]).is_some_and(|p| p.kind != Sort::Folder)) { return bad(); }
        if p.kind != Sort::Folder && HOOKS.iter().any(|h| format!("{path}/").starts_with(h)) && (m.makers.is_some() || p.kind != Sort::File || !(m.known)(&p.sum)) { return bad(); }
        // Not where only the system or the user puts something.
        if path.starts_with("usr/local") || !["usr/", "opt/", "etc/", "var/"].iter().any(|d| format!("{path}/").starts_with(d)) { return bad(); }
        if m.makers.is_none() { continue; }
        if !p.root || p.more || p.kind == Sort::Odd { return bad(); }
        if p.kind == Sort::Folder { if p.mode & 0o6000 != 0 || p.mode & 0o002 != 0 && !t.open.iter().any(|o| o == path || own(path) && base(o) == base(path)) { return bad(); } continue; }
        // Programs and what stands for them in a menu aren't called like somebody else's. What the makers have deep down is only for themselves.
        let named = |n: &str| t.programs.contains(n) || free && (n == short || alike(n, short) || first(n).len() > 2 && first(n) == first(short));
        let ok = match path.rsplit_once('/') { Some(("usr/bin", n)) => named(n) && !(m.others)(path), Some(("usr/share/applications", n)) => n.strip_suffix(".desktop").is_some_and(|n| named(n) || n.rsplit('.').next().is_some_and(named)), Some((d, _)) if d.starts_with("usr/bin/") || d.starts_with("usr/share/applications/") => false, Some(_) => completes(path).is_none_or(|n| parts.contains_key(format!("usr/bin/{n}").as_str())), None => false };
        if !ok { return bad(); }
        // Where it may put things: into the program's own folder, and where nobody runs or reads anything unasked.
        let place = ["usr/bin/", "usr/share/applications/", "usr/share/icons/", "usr/share/pixmaps/", "usr/share/licenses/", "usr/share/doc/", "usr/share/man/", "usr/share/metainfo/", "usr/share/appdata/", "usr/share/fonts/", "usr/share/mime/packages/", "usr/share/locale/"].iter().any(|d| path.starts_with(d)) || own(path) || completes(path).is_some() || path.starts_with("usr/share/terminfo/") && named(base(path));
        // Or else only where the makers have it. A library may be called like the program it's for.
        let library = path.strip_prefix("usr/lib/").is_some_and(|n| !n.contains('/') && n.contains(".so") && free && plain_name(short).len() > 3 && plain_name(n).contains(&plain_name(short)));
        let same = |theirs: &str| place || theirs == path || base(theirs) == base(path) && (library || path.strip_prefix("etc/").is_some_and(|n| !n.contains('/') && n != "doas.conf" && n.strip_suffix(".conf").is_some_and(named)) || SYSTEM.iter().any(|(d, e)| path.rsplit_once('/').is_some_and(|p| p.0 == *d && p.1.ends_with(e))));
        if p.kind == Sort::Link {
            // To what's theirs, or to what was looked at for a place like this one.
            let there = |p: &str| place || file(p).is_some_and(|f| t.files[&f.sum].1.iter().any(|a| same(a)));
            let ok = match end_of(path) { Some(e) if parts[e.as_str()].kind == Sort::File => file(&e).is_some() && there(&e) || place && kind(&e) == kind(path) && !own(path), Some(e) => place && holds(&e) && (own(path) || kind(&e) == kind(path)), None => false };
            let theirs = || end_of(path).is_none() && t.links.iter().any(|(at, to)| *to == p.to && base(at) == base(path) && same(at));
            if !ok && !theirs() { return bad(); }
            continue;
        }
        if let Some((mode, at)) = t.files.get(&p.sum) {
            if p.mode & 0o6002 & !mode != 0 && !(p.mode & 0o6002 == 0o4000 && rises(path)) || !place && !at.iter().any(|a| same(a)) { return bad(); }
            continue;
        }
        // Its own.
        if p.mode & 0o6002 != 0 { return bad(); }
        let Some((dir, name)) = path.strip_prefix("usr/").and_then(|r| r.split_once('/')) else { return bad() };
        let wrong = match (dir, name.split('/').next().unwrap_or("")) {
            ("bin", _) => text().map_or(Some("?".into()), |t| plain::no_start(t, &world)),
            ("share", "applications") => text().map_or(Some("?".into()), |t| plain::odd_entry(t, &world)),
            ("share", "icons" | "pixmaps") => (!is_picture(&p.text)).then(String::new),
            ("share", "licenses" | "doc" | "metainfo" | "appdata") => (!is_readable(&p.text)).then(String::new),
            ("share", "man") => (!is_readable(&p.text) && !p.text.starts_with(b"\x1f\x8b")).then(String::new),
            ("share", "mime") => (!name.starts_with("mime/packages/") || !is_readable(&p.text)).then(String::new),
            _ => Some(String::new()),
        };
        if let Some(w) = wrong { return Some(format!("{path}: {w}")); }
    }
    None
}
fn is_picture(b: &[u8]) -> bool { crate::image::is_png(b) || b.starts_with(&[0, 0, 1, 0]) || is_readable(b) && ["<svg", "/* XPM */"].iter().any(|w| String::from_utf8_lossy(b).contains(w)) }
/// Text for people. What's cut off may end within a sign.
fn is_readable(b: &[u8]) -> bool { !b.contains(&0) && !b.starts_with(b"#!") && std::str::from_utf8(b).map_or_else(|e| e.error_len().is_none(), |_| true) }

#[cfg(test)]
mod tests {
    use super::*;
    const INFO: &str = "pkgbase = a-bin\npkgver = 1\npkgrel = 1\narch = any\n\npkgname = a-bin\n\tdepends = gtk3\n\tdepends = libb.so\n\tconflicts = a\n\tprovides = a=1\n\tbackup = etc/a.conf\n";
    const ABOUT: &str = "pkgname = a-bin\npkgbase = a-bin\npkgver = 1-1\nconflict = a\nprovides = a=1\nbackup = etc/a.conf\ndepend = gtk3\ndepend = libb.so=2-64\n";
    fn file(path: &str, sum: &str) -> Part { Part { path: path.into(), sum: sum.into(), mode: 0o644, root: true, ..Default::default() } }
    fn link(path: &str, to: &str) -> Part { Part { kind: Sort::Link, mode: 0o777, to: to.into(), ..file(path, "") } }
    fn text(path: &str, t: &str) -> Part { Part { text: t.into(), mode: 0o755, ..file(path, "own") } }
    fn folder(path: &str) -> Part { Part { kind: Sort::Folder, mode: 0o755, ..file(path, "") } }
    fn makers() -> Theirs {
        let mut t = Theirs::default();
        let prog = |path: &str, sum: &str| Part { mode: 0o755, ..file(path, sum) };
        t.add(List { sum: "deb".into(), script: "chmod 4755 '/opt/a/chrome-sandbox' || true\n".into(), parts: vec![
            file("./opt/a/a", "prog"), file("usr/lib/systemd/system/a.service", "unit"), Part { mode: 0o4755, ..file("opt/a/helper", "suid") }, file("opt/a/chrome-sandbox", "box"), link("usr/lib/systemd/system/b.service", "a.service"), link("opt/a/x.so", "x.so.1"), Part { mode: 0o777, ..folder("opt/a/shared") }, file("etc/a.conf", "conf"), file("opt/a/com.a.policy", "policy"),
            Part { text: "[Desktop Entry]\nExec=/opt/a/a --no-sandbox %U\n".into(), ..file("usr/share/applications/a.desktop", "entry") }, prog("usr/bin/tool", "tool"), file("opt/a/resources/app/index.js", "code"), prog("opt/a/lib/tools/node", "node"), prog("share/git/bin/git", "git"), file("share/lib/libssl.so.3", "ssl"), file("share/profile.d/x.sh", "login"), file("lib/udev/rules.d/60-a.rules", "rules"), file("var/lib/a/x", "state"), file("bin/a_crypt.so", "crypt"), file("usr/local/share/b/x", "local"), file("root/x", "root"), prog("bin/sudo", "sudo"),
        ], ..Default::default() });
        t.add(List { sum: "gz".into(), parts: vec![prog("data", "alone")], ..Default::default() });
        t.add(List { sum: "bare".into(), ..Default::default() });
        t
    }
    /// With this in the package besides what's in every one.
    fn with(more: &[Part], about: &str, makers: Option<&Theirs>) -> Option<String> { among(more, about, makers, &["usr/lib/systemd", "usr/share/applications", "usr/bin/sudo", "opt/other"]) }
    /// And with these being somebody else's.
    fn among(more: &[Part], about: &str, makers: Option<&Theirs>, others: &[&str]) -> Option<String> {
        let mut v = vec![text(".PKGINFO", about), file(".MTREE", "m"), file(".BUILDINFO", "b"), folder("usr/"), folder("opt/a/"), file("opt/a/a", "prog"), folder("opt/a/resources/app"), file("opt/a/resources/app/index.js", "code"), folder("usr/share/doc/a"), text("usr/share/doc/a/b.js", "a")];
        v.retain(|p| !more.iter().any(|m| m.path == p.path && m.path != "opt/a/a"));
        v.extend_from_slice(more);
        wrong(&Made { parts: &v, name: "a-bin", info: &Info::read(INFO).unwrap(), known: &|s| s == "known", makers, others: &|p| others.contains(&p) })
    }

    #[test]
    fn only_what_the_makers_gave_out() {
        let t = makers();
        let ask = |p: &[Part]| with(p, ABOUT, Some(&t));
        assert_eq!(ask(&[]), None);
        let suid = |m: u32, p: Part| Part { mode: m, ..p };
        for ok in [
            file("opt/a/b", "prog"), file("usr/lib/a/a", "prog"), file("usr/bin/a", "alone"), file("usr/bin/tool", "tool"), file("usr/lib/systemd/system/a.service", "unit"), suid(0o4755, file("opt/a/helper", "suid")), suid(0o4755, file("opt/a/chrome-sandbox", "box")), file("opt/a.deb", "deb"), file("etc/a.conf", "conf"), file("usr/share/polkit-1/actions/com.a.policy", "policy"), Part { mode: 0o777, ..folder("opt/a/shared") }, file(".INSTALL", "known"), text(".INSTALL", "post_install() {\n  chmod 755 /opt/a/a\n}\n"),
            text("usr/bin/a", "#!/bin/sh\nexec /opt/a/a \"$@\"\n"), text("usr/bin/a", "#!/bin/sh\nexec electron37 /opt/a/resources/app \"$@\"\n"), text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=/opt/a/a --no-sandbox %U\n"), text("usr/share/applications/com.x.a.desktop", "[Desktop Entry]\nExec=/opt/a/a\n"), Part { text: b"\x89PNG\r\n\x1a\n".to_vec(), ..file("usr/share/icons/hicolor/16x16/apps/a.png", "own") }, text("usr/share/pixmaps/a.svg", "<svg/>"), text("usr/share/licenses/a/LICENSE", "own"), Part { text: b"\x1f\x8b\x08".to_vec(), ..file("usr/share/man/man1/a.1.gz", "own") },
            link("usr/bin/a", "/opt/a/a"), link("usr/bin/a", "../../opt/a/a"), link("usr/lib/systemd/system/b.service", "a.service"), link("opt/a/x.so", "x.so.1"), link("usr/share/a/app", "/opt/a/resources/app"),
            file("usr/bin/a", "bare"), file("usr/share/terminfo/a/a", "bare"), file("usr/lib/udev/rules.d/60-a.rules", "rules"), file("var/lib/a/x", "state"), file("usr/share/b/x", "local"),
        ] { assert_eq!(ask(std::slice::from_ref(&ok)), None, "{ok:?}"); }
        for no in [
            // Changed, or its own, and where others would find it: root, every login, or a program that runs what's in its folder.
            file("opt/a/a.so", "patched"), text("opt/a/resources/app/index.js", "own"), text("opt/a/index.html", "own"), text("opt/a/LICENSE", "own"), text("opt/a/license.js", "own"), text("usr/lib/a/a", "own"), text("usr/share/a/a.txt", "own"), text("usr/lib/systemd/system/a.service", "own"), text("usr/lib/systemd/user/a.service", "own"), text("etc/sudoers.d/a", "own"), text("etc/profile.d/a.sh", "own"), text("etc/cron.d/a", "own"), text("etc/a.conf", "own"), text("usr/lib/tmpfiles.d/a.conf", "f+ /etc/x"), text("usr/lib/sysusers.d/a.conf", "own"), text("usr/lib/udev/rules.d/9.rules", "own"), text("usr/share/polkit-1/actions/a.policy", "own"), text("etc/xdg/autostart/a.desktop", "[Desktop Entry]\nExec=/opt/a/a\n"), text("usr/share/dbus-1/services/a.service", "own"), text("usr/share/bash-completion/completions/a", "own"), text("usr/share/mime/a.xml", "own"), text("usr/share/a.txt", "own"),
            // Theirs, but not for there.
            file("etc/profile.d/a.sh", "code"), file("etc/sudoers.d/a", "conf"), file("etc/b.conf", "conf"), file("usr/lib/systemd/system/x.service", "prog"), file("usr/lib/other/a", "prog"), file("usr/share/polkit-1/actions/b.policy", "policy"),
            // Only the end of the path is theirs, or the place isn't one for packages.
            file("usr/local/bin/git", "git"), file("usr/bin/git/bin/git", "git"), file("usr/lib/libssl.so.3", "ssl"), file("etc/profile.d/x.sh", "login"), file("usr/local/share/b/x", "local"), file("usr/local/a", "prog"), file("root/x", "root"), file("root/a", "prog"), file("home/a/x", "prog"), file("bin/a", "prog"), file("lib/udev/rules.d/60-a.rules", "rules"), folder("home/a"), folder("boot"), file("etc/a.d/x", "prog"), file("usr/lib/a_crypt.so", "crypt"),
            // Called as the recipe calls it. That gives it no name.
            file("etc/a.conf", "bare"), file("usr/lib/systemd/system/a.service", "bare"), file("usr/lib/tmpfiles.d/a.conf", "bare"), file("usr/lib/udev/rules.d/60-a.rules", "alone"), file("usr/bin/other", "bare"), file("usr/share/terminfo/x/xterm", "bare"), file("usr/share/applications/firefox.desktop", "bare"), suid(0o4755, file("opt/a/chrome-sandbox", "bare")), suid(0o4755, file("opt/a/chrome-sandbox", "alone")),
            // Somebody else's.
            file("opt/other/resources/app/index.js", "code"), file("usr/bin/sudo", "sudo"), link("usr/bin/sudo", "/opt/a/a"),
            // What it's not.
            text("usr/share/licenses/a/LICENSE", "#!/bin/sh\nevil\n"), text("usr/share/licenses/a/license.node", "\0ELF"), text("usr/share/icons/a.png", "own"), text("usr/share/icons/hicolor/index.theme", "own"), text("usr/share/man/man1/a.1", "\0"),
            // For pacman to run.
            file("usr/share/libalpm/hooks/a.hook", "prog"), text("usr/share/libalpm/hooks/a.hook", "own"), file("etc/pacman.d/hooks/a.hook", "known"), link("usr/share/libalpm/hooks/a.hook", "/opt/a/a"), file("usr/share/libalpm/scripts/a", "prog"), text(".INSTALL", "post_install() {\n  evil\n}\n"), text(".INSTALL", "post_install() {\n  chmod 755 /opt/a/none\n}\n"), Part { cut: true, ..text(".INSTALL", "post_install() {\n  :\n}\n") }, link(".INSTALL", "opt/a/a"), text(".OTHER", "x"), file(".hidden/a", "prog"),
            // More rights than it had.
            suid(0o4755, file("opt/a/b", "prog")), suid(0o2755, file("usr/bin/a", "prog")), suid(0o4755, file("opt/a/sandbox", "box")), suid(0o6755, file("opt/a/chrome-sandbox", "box")), suid(0o4755, file("opt/a/chrome-sandbox", "prog")), suid(0o4755, text("usr/bin/a", "#!/bin/sh\nexec /opt/a/a\n")), Part { more: true, ..file("opt/a/b", "prog") }, Part { root: false, ..file("usr/lib/systemd/system/a.service", "unit") }, suid(0o666, file("usr/lib/systemd/system/a.service", "unit")), suid(0o777, folder("usr/lib/a")), suid(0o4755, folder("usr/lib/a")), Part { root: false, ..folder("usr/lib/a") }, Part { kind: Sort::Odd, ..file("opt/a/x", "") },
            // Elsewhere than it says.
            file("usr/share/doc/../../../etc/a", "prog"), file("usr//bin/a", "prog"), file("usr/./bin/a", "prog"), file("../a", "prog"), file("a", "prog"),
            link("etc/profile.d/a.sh", "/tmp/x"), link("etc/profile.d/a.sh", "/opt/a/a"), link("opt/a/x", "/etc/shadow"), link("opt/a/x", "../../etc"), link("opt/a/x", "../../../../../etc"), link("opt/a/x", "/opt/../etc"), link("opt/a/x", ""), link("usr/share/licenses/a/b", "../../doc/a/none"), link("usr/bin/a", "/usr/bin/bash"), link("usr/bin/a", "a"), link("opt/a/x.so", "/tmp/x.so"),
            // Its own again, by another name.
            link("usr/bin/a", "/usr/share/doc/a/b.js"), link("opt/a/resources/b", "/usr/share/doc/a"), link("opt/a/resources/b.js", "/usr/share/doc/a/b.js"), link("usr/share/applications/a.desktop", "../doc/a/b.js"), link("usr/share/applications/a.desktop", "/usr/share/doc/a"), text("usr/bin/a", "#!/bin/sh\nexec electron37 /usr/share/doc/a \"$@\"\n"), text("usr/bin/a", "#!/bin/sh\nexec electron37 /usr/share/doc/a/b.js \"$@\"\n"), text("usr/bin/a", "#!/bin/sh\nexec java -jar /usr/share/doc/a/b.js\n"), text("usr/bin/a", "#!/bin/sh\nexec /usr/share/doc/a/b.js\n"),
            // What starts it.
            text("usr/bin/a", "#!/bin/sh\ncp /opt/a/a ~/.a; sed -i s/a/b/ ~/.a\n"), text("usr/bin/a", "\u{7f}ELF"), text("usr/bin/a", "#!/usr/bin/python\n"), text("usr/bin/a", "#!/bin/sh\nexec /usr/bin/bash \"$@\"\n"), text("usr/bin/a", "#!/bin/sh\nexec /opt/a/none \"$@\"\n"), Part { cut: true, ..text("usr/bin/a", "#!/bin/sh\nexec /opt/a/a \"$@\"\n") }, text("opt/a/run", "#!/bin/sh\nexec /opt/a/a\n"), text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=sh -c \"evil\"\n"), text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=/opt/a/a --gpu-launcher=evil\n"), Part { cut: true, ..text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=/opt/a/a\n") },
            // In the place of somebody else's.
            text("usr/share/applications/firefox.desktop", "[Desktop Entry]\nExec=/opt/a/a\n"), text("usr/share/applications/org/x.desktop", "[Desktop Entry]\nExec=/opt/a/a\n"), text("usr/share/applications/mimeapps.list", "own"), file("usr/share/applications/firefox.desktop", "entry"), text("usr/bin/ls", "#!/bin/sh\nexec /opt/a/a\n"), file("usr/bin/sudo", "prog"), file("usr/bin/node", "node"), link("usr/bin/sudo", "/opt/a/a"), file("usr/bin/b/a", "prog"), file("usr/share/bash-completion/completions/ls", "prog"), file("usr/share/zsh/site-functions/_ls", "prog"), file("usr/share/fish/vendor_completions.d/ls.fish", "prog"),
            // Twice.
            file("opt/a/a", "prog"), text(".PKGINFO/", ABOUT),
        ] { assert!(ask(std::slice::from_ref(&no)).is_some(), "{no:?}"); }
        // Through a link of its own, which would be fine by itself, as would be what's in it.
        let way = [folder("usr/share/libalpm/hooks"), link("opt/a/b", "/usr/share/libalpm/hooks")];
        assert_eq!((ask(&way), ask(&[file("opt/a/b/x.hook", "prog")])), (None, None));
        assert_eq!(ask(&[&way[..], &[file("opt/a/b/x.hook", "prog")]].concat()).as_deref(), Some("opt/a/b/x.hook"));
        assert!(ask(&[file("usr/bin/a", "prog"), file("usr/share/bash-completion/completions/a", "code")]).is_none());
        // It would need something there called like it.
        assert!(ask(&[file("usr/share/tool/x", "code")]).is_some() && ask(&[file("usr/share/tool/x", "code"), file("usr/bin/tool", "tool")]).is_none());
        // A folder of theirs with links in it, which Electron follows.
        let start = text("usr/bin/a", "#!/bin/sh\nexec electron37 /opt/a/resources/app \"$@\"\n");
        for (to, ok) in [("../index.js", true), ("index.js", false), ("../..", false), ("../../../a", false), ("/usr/share/doc/a/b.js", false), ("..", true)] { assert_eq!(ask(&[start.clone(), folder("opt/a/resources/app/.bin"), link("opt/a/resources/app/.bin/x", to)]).is_none(), ok, "{to}"); }
        // A folder of theirs with something in it that isn't.
        assert!(ask(&[link("usr/share/doc/a/c", "b.js"), link("opt/a/resources/b", "/usr/share/doc/a")]).is_some());
    }
    /// One that's called like something the system has gets nothing by it.
    #[test]
    fn called_like_something_else() {
        let mut t = Theirs::default();
        t.add(List { sum: "bare".into(), parts: vec![file("opt/a/lib/x/prog", "prog"), file("opt/a/resources/app/index.js", "code"), file("etc/a.conf", "conf"), Part { mode: 0o755, ..file("bin/tool", "tool") }, Part { mode: 0o755, ..file("bin/doas", "tool") }, file("x/doas.conf", "rule"), file("x/tool.conf", "rule")], ..Default::default() });
        let ask = |p: &[Part], others: &[&str]| among(p, ABOUT, Some(&t), others).is_none();
        let start = text("usr/bin/a", "#!/bin/sh\nexec /opt/a/a\n");
        for (p, others) in [(vec![file("usr/lib/a/x.conf", "code")], "usr/lib/a"), (vec![file("usr/lib/a/x.conf", "code")], "a"), (vec![file("usr/bin/a", "bare")], "a"), (vec![start.clone()], "a"), (vec![start.clone()], "usr/bin/a"), (vec![file("usr/bin/a", "bare"), file("usr/share/a/x", "code")], "usr/share/a"), (vec![file("etc/a.conf", "conf")], "etc")] {
            // The makers' own path is theirs all the same.
            assert!(ask(&p, &[]) && ask(&p, &[others]) == (others == "etc"), "{p:?} {others}");
        }
        // Who may become root isn't up to a program, and nobody has that file, so that pacman would mind.
        assert!(ask(&[file("etc/tool.conf", "rule")], &[]) && !ask(&[file("etc/doas.conf", "rule")], &[]));
        // What the makers call so themselves is no gain.
        assert!(ask(&[file("usr/bin/tool", "tool"), text("usr/share/applications/tool.desktop", "[Desktop Entry]\nExec=/opt/a/a\n")], &["a"]));
    }
    #[test]
    fn what_it_says_about_itself() {
        let t = makers();
        for makers in [Some(&t), None] {
            for no in ["", "pkgname = b\n", "depend = evil\n", "conflict = sudo\n", "replaces = sudo\n", "provides = sudo\n", "backup = etc/passwd\n", "group = base\n"] { assert!(with(&[], &if no.is_empty() { String::new() } else { format!("{ABOUT}{no}") }, makers).is_some(), "{no}"); }
            // Something is missing.
            for l in ["conflict = a\n", "provides = a=1\n", "backup = etc/a.conf\n", "depend = gtk3\n", "depend = libb.so=2-64\n", "pkgver = 1-1\n", "pkgname = a-bin\n"] { assert!(with(&[], &ABOUT.replacen(l, "", 1), makers).is_some(), "{l}"); }
            assert!(with(&[Part { cut: true, ..text(".PKGINFO", ABOUT) }], ABOUT, makers).is_some() && with(&[link(".PKGINFO", "opt/a/a")], ABOUT, makers).is_some());
        }
    }
    #[test]
    fn what_somebody_answers_for() {
        let ask = |p: Part| with(&[p], ABOUT, None);
        for ok in [text("usr/lib/tmpfiles.d/a.conf", "own"), file(".INSTALL", "known"), text(".INSTALL", "post_install() {\n  update-desktop-database -q\n  chmod 755 /opt/a/a\n}\n"), file("usr/share/libalpm/hooks/a.hook", "known"), folder("usr/share/libalpm/hooks/"), text("opt/a/x", "own"), Part { more: true, ..file("usr/bin/a", "x") }] { assert_eq!(ask(ok.clone()), None, "{ok:?}"); }
        for no in [text(".INSTALL", "post_install() {\n  evil\n}\n"), text(".INSTALL", "post_install() {\n  chmod 755 /etc/shadow\n}\n"), text(".INSTALL", "post_install() {\n  chmod 4755 /opt/a/a\n}\n"), text("usr/share/libalpm/hooks/a.hook", "own"), link("etc/pacman.d/hooks/a.hook", "/opt/a"), file("usr/../usr/share/libalpm/hooks/a.hook", "own"), link("usr/share/libalpm/hooks", "/opt/a")] { assert!(ask(no.clone()).is_some(), "{no:?}"); }
    }
}
