//! Whether what came out of building is what it was meant to be. This is what everything rests on: what a recipe does while it's building stays in its sandbox, and of what it leaves behind every single thing has to be known.

use std::collections::{HashMap, HashSet};

use crate::aur::Info;
use crate::plain::{self, World};
use crate::read::List;
use crate::unpack::{Part, Sort};

/// What the makers' own files have in them.
#[derive(Default)]
pub struct Theirs { /** Each by its sum: the rights nobody else may give it, and where it is. */ files: HashMap<String, (u32, Vec<String>)>, /** Where each of them is, and where it leads. */ links: HashSet<(String, String)>, /** By name, those anybody may write to. */ open: HashSet<String>, /** All that their menu entries start something with, and what only some desktops know. */ words: HashSet<String>, /** What root runs of theirs. */ script: String }
impl Theirs {
    /// One of the files that was downloaded.
    pub fn add(&mut self, name: &str, l: List) {
        self.files.entry(l.sum).or_default().1.push(name.into());
        self.script += &l.script;
        for p in l.parts {
            // One that's no archive, or only made smaller.
            let path = if p.path == "data" { [".gz", ".xz", ".zst", ".bz2"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name).to_owned() } else { usual(&p.path) };
            if path.ends_with(".desktop") { for l in String::from_utf8_lossy(&p.text).lines().map(str::trim) { if l.starts_with("X-") { self.words.insert(l.into()); } else if let Some(w) = l.strip_prefix("Exec=").and_then(crate::entry::words) { self.words.extend(w.into_iter().skip(1)); } } }
            match p.kind {
                Sort::File => {
                    let f = self.files.entry(p.sum).or_default();
                    f.0 |= p.mode & 0o6002;
                    f.1.push(path);
                }
                Sort::Link => { self.links.insert((path, p.to)); }
                Sort::Folder => if p.mode & 0o002 != 0 { self.open.insert(base(&path).into()); },
                Sort::Odd => {}
            }
        }
    }
}
fn base(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
/// The last two names of a path.
fn end(p: &str) -> &str { p.rmatch_indices('/').nth(1).map_or(p, |(i, _)| &p[i + 1..]) }
/// Where that is on Arch.
fn usual(p: &str) -> String {
    let p = p.trim_start_matches("./").trim_matches('/');
    [("usr/local/", "usr/"), ("lib64/", "usr/lib/"), ("lib/", "usr/lib/"), ("bin/", "usr/bin/"), ("sbin/", "usr/bin/")].iter().find_map(|(a, b)| p.strip_prefix(a).map(|r| format!("{b}{r}"))).unwrap_or_else(|| p.to_owned()).replacen("usr/sbin/", "usr/bin/", 1).replacen("usr/lib64/", "usr/lib/", 1)
}

/// Where a link ends up, if that's anywhere.
fn leads(path: &str, to: &str) -> Option<String> {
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
pub struct Made<'a> { pub parts: &'a [Part], /** One of these. */ pub name: &'a str, pub info: &'a Info, /** Whether somebody has read the script with this sum. */ pub known: &'a dyn Fn(&str) -> bool, /** What the makers gave out, if nobody answers for the recipe: everything else has to be from there, but for what starts it, what stands in a menu, and what's to be read. */ pub makers: Option<&'a Theirs> }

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
    // A folder is theirs if nothing in it is anybody else's.
    let holds = |p: &str| end_of(p).is_some_and(|p| m.makers.is_none() || parts[p.as_str()].kind == Sort::File && file(&p).is_some() || parts[p.as_str()].kind == Sort::Folder && m.parts.iter().all(|q| q.kind == Sort::Folder || !q.path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/')) || file(&q.path).is_some()));
    let rises = |p: &str| file(p).is_some_and(|f| t.files[&f.sum].0 & 0o4000 != 0) || base(p) == "chrome-sandbox" && file(p).is_some_and(|f| t.files[&f.sum].1.iter().any(|a| base(a) == "chrome-sandbox")) && t.script.lines().any(|l| l.contains("chrome-sandbox") && ["4755", "u+s"].iter().any(|w| l.contains(w)));
    let short = m.name.trim_end_matches("-bin");
    // A folder called like the package or one of its programs is its own.
    let own = |p: &str| p.starts_with("opt/") || ["usr/lib/", "usr/share/"].iter().any(|d| p.strip_prefix(d).and_then(|r| r.split_once('/')).is_some_and(|(r, _)| plain_name(r) == plain_name(short) || parts.contains_key(format!("usr/bin/{r}").as_str())));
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
        if m.makers.is_none() { continue; }
        if !p.root || p.more || p.kind == Sort::Odd { return bad(); }
        if p.kind == Sort::Folder { if p.mode & 0o6000 != 0 || p.mode & 0o002 != 0 && !t.open.contains(base(path)) { return bad(); } continue; }
        // Programs and what stands for them in a menu aren't called like somebody else's. What the makers have deep down is only for themselves.
        let named = |n: &str| n == short || alike(n, short) || first(n).len() > 2 && first(n) == first(short) || t.files.values().flat_map(|f| &f.1).chain(t.links.iter().map(|l| &l.0)).filter(|p| p.split('/').count() < 5).any(|p| base(p) == n || base(p) == format!("{n}.desktop"));
        let ok = match path.rsplit_once('/') { Some(("usr/bin", n)) => named(n), Some(("usr/share/applications", n)) => n.strip_suffix(".desktop").is_some_and(|n| named(n) || n.rsplit('.').next().is_some_and(named)), Some((d, _)) if d.starts_with("usr/bin/") || d.starts_with("usr/share/applications/") => false, Some(_) => completes(path).is_none_or(|n| parts.contains_key(format!("usr/bin/{n}").as_str())), None => false };
        if !ok { return bad(); }
        // Where it may put things: into the program's own folder, and where nobody runs or reads anything unasked.
        let place = ["opt/", "usr/bin/", "usr/share/applications/", "usr/share/icons/", "usr/share/pixmaps/", "usr/share/licenses/", "usr/share/doc/", "usr/share/man/", "usr/share/metainfo/", "usr/share/appdata/", "usr/share/fonts/", "usr/share/mime/packages/", "usr/share/locale/"].iter().any(|d| path.starts_with(d)) || own(path) || completes(path).is_some();
        // Or else only where the makers have it.
        let same = |theirs: &str| place || theirs == path || end(theirs) == end(path) && end(path).contains('/') || base(theirs) == base(path) && (path.strip_prefix("etc/").is_some_and(|n| !n.contains('/') && n.strip_suffix(".conf").is_some_and(named)) || SYSTEM.iter().any(|(d, e)| path.rsplit_once('/').is_some_and(|p| p.0 == *d && p.1.ends_with(e))));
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
        t.add("a.deb", List { sum: "deb".into(), script: "chmod 4755 '/opt/a/chrome-sandbox' || true\n".into(), parts: vec![
            file("./opt/a/a", "prog"), file("usr/lib/systemd/system/a.service", "unit"), Part { mode: 0o4755, ..file("opt/a/helper", "suid") }, file("opt/a/chrome-sandbox", "box"), link("usr/lib/systemd/system/b.service", "a.service"), link("opt/a/x.so", "x.so.1"), Part { mode: 0o777, ..folder("opt/a/shared") }, file("etc/a.conf", "conf"), file("opt/a/com.a.policy", "policy"),
            Part { text: "[Desktop Entry]\nExec=/opt/a/a --no-sandbox %U\n".into(), ..file("usr/share/applications/a.desktop", "entry") }, file("usr/bin/tool", "tool"), file("opt/a/resources/app/index.js", "code"), file("opt/a/lib/tools/node", "node"),
        ], ..Default::default() });
        t.add("a.gz", List { sum: "gz".into(), parts: vec![file("data", "alone")], ..Default::default() });
        t
    }
    /// With this in the package besides what's in every one.
    fn with(more: &[Part], about: &str, makers: Option<&Theirs>) -> Option<String> {
        let mut v = vec![text(".PKGINFO", about), file(".MTREE", "m"), file(".BUILDINFO", "b"), folder("usr/"), folder("opt/a/"), file("opt/a/a", "prog"), folder("opt/a/resources/app"), file("opt/a/resources/app/index.js", "code"), folder("usr/share/doc/a"), text("usr/share/doc/a/b.js", "a")];
        v.retain(|p| !more.iter().any(|m| m.path == p.path && m.path != "opt/a/a"));
        v.extend_from_slice(more);
        wrong(&Made { parts: &v, name: "a-bin", info: &Info::read(INFO).unwrap(), known: &|s| s == "known", makers })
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
        ] { assert_eq!(ask(&[ok.clone()]), None, "{ok:?}"); }
        for no in [
            // Changed, or its own, and where others would find it: root, every login, or a program that runs what's in its folder.
            file("opt/a/a.so", "patched"), text("opt/a/resources/app/index.js", "own"), text("opt/a/index.html", "own"), text("opt/a/LICENSE", "own"), text("opt/a/license.js", "own"), text("usr/lib/a/a", "own"), text("usr/share/a/a.txt", "own"), text("usr/lib/systemd/system/a.service", "own"), text("usr/lib/systemd/user/a.service", "own"), text("etc/sudoers.d/a", "own"), text("etc/profile.d/a.sh", "own"), text("etc/cron.d/a", "own"), text("etc/a.conf", "own"), text("usr/lib/tmpfiles.d/a.conf", "f+ /etc/x"), text("usr/lib/sysusers.d/a.conf", "own"), text("usr/lib/udev/rules.d/9.rules", "own"), text("usr/share/polkit-1/actions/a.policy", "own"), text("etc/xdg/autostart/a.desktop", "[Desktop Entry]\nExec=/opt/a/a\n"), text("usr/share/dbus-1/services/a.service", "own"), text("usr/share/bash-completion/completions/a", "own"), text("usr/share/mime/a.xml", "own"), text("usr/share/a.txt", "own"),
            // Theirs, but not for there.
            file("etc/profile.d/a.sh", "code"), file("etc/sudoers.d/a", "conf"), file("etc/b.conf", "conf"), file("usr/lib/systemd/system/x.service", "prog"), file("usr/lib/other/a", "prog"), file("usr/share/polkit-1/actions/b.policy", "policy"),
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
        ] { assert!(ask(&[no.clone()]).is_some(), "{no:?}"); }
        // Through a link of its own.
        assert!(ask(&[link("usr/share/doc/b", "../libalpm/hooks"), file("usr/share/doc/b/x.hook", "prog")]).is_some());
        assert!(ask(&[file("usr/bin/a", "prog"), file("usr/share/bash-completion/completions/a", "code")]).is_none());
        // A folder of theirs with something in it that isn't.
        assert!(ask(&[link("usr/share/doc/a/c", "b.js"), link("opt/a/resources/b", "/usr/share/doc/a")]).is_some());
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
