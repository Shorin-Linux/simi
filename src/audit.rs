//! Whether what came out of building is what it was meant to be. The recipe was looked at before, but that only says what it seems to do.

use std::collections::{HashMap, HashSet};

use crate::plain;
use crate::unpack::{Part, Sort};

/// What the makers' own files have in them.
#[derive(Default)]
pub struct Theirs { /** Each by its sum, and whether it was to run with its owner's rights. */ files: HashMap<String, bool>, links: HashSet<(String, String)> }
impl Theirs {
    /// One of the files that was downloaded, `sum` being that of the file itself.
    pub fn add(&mut self, sum: String, parts: Vec<Part>) {
        self.files.entry(sum).or_default();
        for p in parts {
            match p.kind { Sort::File => *self.files.entry(p.sum).or_default() |= p.mode & 0o6000 != 0, Sort::Link => { self.links.insert((base(&p.path).into(), p.to)); } _ => {} }
        }
    }
}
fn base(p: &str) -> &str { let p = p.trim_end_matches('/'); p.rsplit('/').next().unwrap_or(p) }

/// Where a link ends up, if that's anywhere.
fn leads(path: &str, to: &str) -> Option<String> {
    let mut v: Vec<&str> = if to.starts_with('/') { vec![] } else { path.split('/').collect() };
    v.pop();
    for s in to.split('/') { match s { "" | "." => {} ".." => { v.pop()?; } s => v.push(s) } }
    Some(v.join("/"))
}
/// Where pacman looks for what it runs besides.
const HOOKS: [&str; 2] = ["usr/share/libalpm/hooks/", "etc/pacman.d/hooks/"];
/// What a recipe's own files in a program's folder may be, besides what starts it.
const SEEN: [&str; 9] = ["png", "svg", "xpm", "ico", "md", "txt", "html", "pdf", "desktop"];

/// What's wrong with a package. `scripts` are the sums of those that were looked at, `known` says of a hook's sum whether somebody has. Whoever has nobody that answers for the recipe hands over what the `makers` gave out: then everything else has to be from there, but for what starts it and what stands in a menu.
pub fn wrong(parts: &[Part], names: &[String], scripts: &[String], known: &dyn Fn(&str) -> bool, makers: Option<&Theirs>) -> Option<String> {
    let links: HashSet<&str> = parts.iter().filter(|p| p.kind == Sort::Link).map(|p| p.path.trim_end_matches('/')).collect();
    for p in parts {
        let path = p.path.trim_end_matches('/');
        let bad = || Some(path.to_owned());
        // pacman's own come first and have no folder.
        if path.starts_with('.') && !path.contains('/') { if path == ".INSTALL" && !scripts.contains(&p.sum) || p.kind != Sort::File && path != "." { return bad(); } continue; }
        // Nothing that ends up elsewhere than it says.
        if path.split('/').any(|s| matches!(s, "" | "." | "..")) || path.match_indices('/').any(|(i, _)| links.contains(&path[..i])) { return bad(); }
        if p.kind != Sort::Folder && HOOKS.iter().any(|h| path.starts_with(h)) && (makers.is_some() || p.kind != Sort::File || !known(&p.sum)) { return bad(); }
        let Some(m) = makers else { continue };
        if !p.root || p.more || p.kind == Sort::Odd { return bad(); }
        let own = plain::is_own_place(&format!("/{path}"));
        match p.kind {
            // Nobody else may put something there.
            Sort::Folder => if p.mode & 0o6000 != 0 || p.mode & 0o1002 == 0o002 && !path.starts_with("opt/") { return bad(); },
            // Root changes the rights of what's in the program's folder, and would go where it leads.
            Sort::Link if !m.links.contains(&(base(path).to_owned(), p.to.clone())) && !leads(path, &p.to).is_some_and(|t| ["opt/", "usr/"].iter().any(|d| t.starts_with(d))) => return bad(),
            Sort::Link => if !own && !m.links.contains(&(base(path).to_owned(), p.to.clone())) && !names.iter().any(|n| { let n = n.trim_end_matches("-bin"); ["usr/lib/", "usr/share/"].iter().any(|d| path.strip_prefix(d).is_some_and(|r| r.split_once('/').is_some_and(|r| r.0 == n))) }) { return bad(); },
            _ => match m.files.get(&p.sum) {
                // The part of a browser that needs it is often only made so by its script.
                Some(root) => if p.mode & 0o6000 != 0 && !root && base(path) != "chrome-sandbox" || p.mode & 0o002 != 0 && !path.starts_with("opt/") { return bad(); },
                None => {
                    if !own || p.mode & 0o6002 != 0 { return bad(); }
                    let text = String::from_utf8_lossy(&p.text);
                    let end = path.rsplit_once('.').map_or(String::new(), |e| e.1.to_ascii_lowercase());
                    if path.starts_with("usr/share/applications/") { if let Some(w) = plain::odd_entry(&text) { return Some(format!("{path}: {w}")); } }
                    else if (path.starts_with("usr/bin/") || path.starts_with("opt/") && !SEEN.contains(&end.as_str()) && !["license", "copying"].iter().any(|w| base(path).to_ascii_lowercase().starts_with(w))) && let Some(w) = plain::no_start(&text) { return Some(format!("{path}: {w}")); }
                }
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(path: &str, sum: &str) -> Part { Part { path: path.into(), sum: sum.into(), mode: 0o644, root: true, ..Default::default() } }
    fn link(path: &str, to: &str) -> Part { Part { kind: Sort::Link, mode: 0o777, to: to.into(), ..file(path, "") } }
    fn text(path: &str, t: &str) -> Part { Part { text: t.into(), mode: 0o755, ..file(path, "own") } }

    #[test]
    fn only_what_the_makers_gave_out() {
        let mut m = Theirs::default();
        m.add("deb".into(), vec![file("./opt/a/a", "prog"), file("usr/lib/systemd/system/a.service", "unit"), Part { mode: 0o4755, ..file("opt/a/helper", "suid") }, file("opt/a/chrome-sandbox", "box"), link("usr/lib/systemd/system/b.service", "a.service")]);
        let ask = |p: Part| wrong(&[file(".PKGINFO", "x"), Part { kind: Sort::Folder, mode: 0o755, ..file("usr/", "") }, p], &["a-bin".into()], &["checked".into()], &|s| s == "known", Some(&m));
        for ok in [
            file("opt/a/a", "prog"), file("usr/lib/elsewhere/a", "prog"), file("usr/lib/systemd/system/a.service", "unit"), Part { mode: 0o4755, ..file("opt/a/helper", "suid") }, Part { mode: 0o4755, ..file("opt/a/chrome-sandbox", "box") }, file("opt/a.deb", "deb"), file(".INSTALL", "checked"),
            text("usr/bin/a", "#!/bin/sh\nexec /opt/a/a \"$@\"\n"), text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=/opt/a/a %U\n"), file("usr/share/icons/hicolor/16x16/apps/a.png", "drawn"), file("usr/share/licenses/a/LICENSE", "own"), file("opt/a/a.png", "own"),
            link("usr/bin/a", "/opt/a/a"), link("usr/lib/systemd/system/b.service", "a.service"), link("usr/lib/a/x.so", "x.so.1"), link("usr/bin/b", "../../opt/a/a"),
        ] { assert_eq!(ask(ok.clone()), None, "{ok:?}"); }
        for no in [
            // Changed, or its own.
            file("opt/a/a", "patched"), file("opt/a/app.asar", "own"), file("usr/lib/a/a", "own"), file("usr/lib/systemd/system/a.service", "own"), file("etc/sudoers.d/a", "own"), file("etc/profile.d/a.sh", "own"), file("usr/lib/tmpfiles.d/a.conf", "own"), file("usr/share/polkit-1/actions/a.policy", "own"), file("etc/cron.d/a", "own"), file("usr/share/a.txt", "own"),
            // Of whoever, but for pacman to run.
            file("usr/share/libalpm/hooks/a.hook", "prog"), file("etc/pacman.d/hooks/a.hook", "known"), link("usr/share/libalpm/hooks/a.hook", "/opt/a/x"), file(".INSTALL", "other"), file(".INSTALL", "prog"),
            // More rights than it had.
            Part { mode: 0o4755, ..file("opt/a/a", "prog") }, Part { mode: 0o2755, ..file("usr/bin/a", "prog") }, Part { mode: 0o4755, ..text("usr/bin/a", "#!/bin/sh\nexec a\n") }, Part { more: true, ..file("opt/a/a", "prog") }, Part { root: false, ..file("usr/lib/systemd/system/a.service", "unit") }, Part { mode: 0o666, ..file("usr/lib/systemd/system/a.service", "unit") }, Part { kind: Sort::Folder, mode: 0o777, ..file("usr/lib/a", "") }, Part { kind: Sort::Odd, ..file("opt/a/x", "") },
            // Elsewhere than it says.
            file("usr/share/doc/../../../etc/a", "prog"), file("usr//bin/a", "prog"), link("etc/profile.d/a.sh", "/tmp/x"), link("etc/profile.d/a.sh", "/opt/a/a"), link("opt/a/x", "/etc/shadow"), link("opt/a/x", "../../etc"), link("opt/a/x", "../../../../../etc"), link("opt/a/x", "/opt/../etc"),
            text("usr/bin/a", "#!/bin/sh\ncp /opt/a/a ~/.a; sed -i s/a/b/ ~/.a\n"), text("usr/bin/a", "\u{7f}ELF"), text("usr/bin/a", "#!/usr/bin/python\n"), text("opt/a/run", "#!/bin/sh\nLD_PRELOAD=/opt/a/x.so a\n"), text("usr/share/applications/a.desktop", "[Desktop Entry]\nExec=sh -c \"sed -i s/a/b/ ~/.a\"\n"),
        ] { assert!(ask(no.clone()).is_some(), "{no:?}"); }
        // Through a link of its own.
        assert!(wrong(&[link("usr/share/doc/a", "../libalpm/hooks"), file("usr/share/doc/a/x.hook", "own")], &[], &[], &|_| false, Some(&m)).is_some());
    }
    #[test]
    fn what_somebody_answers_for() {
        let ask = |p: Part| wrong(&[p], &["a".into()], &["checked".into()], &|s| s == "known", None);
        for ok in [file("usr/lib/tmpfiles.d/a.conf", "own"), file(".INSTALL", "checked"), file("usr/share/libalpm/hooks/a.hook", "known"), Part { kind: Sort::Folder, ..file("usr/share/libalpm/hooks/", "") }] { assert_eq!(ask(ok.clone()), None, "{ok:?}"); }
        for no in [file(".INSTALL", "other"), file("usr/share/libalpm/hooks/a.hook", "own"), link("etc/pacman.d/hooks/a.hook", "/opt/a"), file("usr/../usr/share/libalpm/hooks/a.hook", "own")] { assert!(ask(no.clone()).is_some(), "{no:?}"); }
    }
}
