//! Asking pacman, as the user: what's installed, what the repositories have, and what would happen. Nothing here changes anything.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::check::{self, Item};
use crate::versions;

const LOCAL: &str = "/var/lib/pacman/local";
const PACMAN: &str = "/usr/bin/pacman";

/// A package that's installed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local { pub name: String, pub version: String, pub url: String, pub conflicts: Vec<String>, pub provides: Vec<String> }

/// Everything installed. pacman takes ten times as long to say it.
pub fn locals() -> Vec<Local> { locals_in(Path::new(LOCAL)) }
fn locals_in(d: &Path) -> Vec<Local> {
    std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| local(&std::fs::read_to_string(e.path().join("desc")).ok()?)).collect()
}
fn local(s: &str) -> Option<Local> {
    let (mut l, mut part) = (Local::default(), "");
    for s in s.lines() {
        if s.starts_with('%') && s.ends_with('%') { part = s; continue; }
        if s.is_empty() { continue; }
        match part { "%NAME%" => l.name = s.into(), "%VERSION%" => l.version = s.into(), "%URL%" => l.url = s.into(), "%CONFLICTS%" => l.conflicts.push(s.into()), "%PROVIDES%" => l.provides.push(s.into()), _ => {} }
    }
    (!l.name.is_empty()).then_some(l)
}
/// What an installed package's menu entries are.
pub fn entries(name: &str, version: &str) -> Vec<PathBuf> {
    let s = std::fs::read_to_string(Path::new(LOCAL).join(format!("{name}-{version}")).join("files")).unwrap_or_default();
    s.lines().filter(|l| l.starts_with("usr/share/applications/") && l.ends_with(".desktop")).map(|l| Path::new("/").join(l)).collect()
}

/// What goes wrong when asking, or later when installing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trouble {
    /** The databases are older than what the servers have, or something installed would have to be updated with it. */ Old,
    /** Something it needs isn't in any repository. */ Needs(String),
    /** Can't be together with this. */ Conflict(Vec<String>),
    Offline, Locked, Space, /** It couldn't write a file. */ Write,
    /** Files that belong to something else. */ Files,
    Other(String),
}
/// From pacman's own words, in English.
pub fn trouble(out: &str) -> Trouble {
    let has = |s: &str| out.contains(s);
    if has("unable to lock database") { return Trouble::Locked; }
    if has("not enough free disk space") || has("No space left on device") || has("Disk quota exceeded") { return Trouble::Space; }
    if has("could not extract") { return Trouble::Write; }
    if has("exists in filesystem") || has("exists in both") { return Trouble::Files; }
    if has("conflicting dependencies") || has("unresolvable package conflicts") {
        // ":: a-1-1 and b-2-1 are in conflict. Remove b? [y/N]"
        return Trouble::Conflict(out.lines().filter_map(|l| l.split_once("Remove ").and_then(|x| x.1.split_once('?')).map(|x| x.0.to_owned())).collect());
    }
    if let Some(l) = out.lines().find_map(|l| l.split_once("target not found: ").or(l.split_once("unable to satisfy dependency '")).or(l.split_once("cannot resolve \""))) {
        let n: String = l.1.chars().take_while(|c| !matches!(c, '\'' | '"' | ',' | ' ')).collect();
        return Trouble::Needs(versions::wish(&n).0.to_owned());
    }
    // Installing it would break something that's there, which only happens with half an update.
    if has("breaks dependency") || has("could not satisfy dependencies") || has("requested URL returned error: 404") || has("signature from") || has("invalid or corrupted package") || has("could not find or read package") || has("database file for") { return Trouble::Old; }
    if has("Could not resolve host") || has("Failed to connect") || has("Operation too slow") || has("timed out") || has("Connection") || has("failed retrieving file") || has("failed to retrieve") { return Trouble::Offline; }
    let l = out.lines().rfind(|l| l.starts_with("error:")).or_else(|| out.lines().rfind(|l| !l.trim().is_empty())).unwrap_or("");
    Trouble::Other(crate::formats::clean(l.trim_start_matches("error:")))
}

fn pacman(args: &[&str], file: Option<&File>) -> Result<String, String> {
    let mut c = Command::new(PACMAN);
    c.args(args).env("LC_ALL", "C").stdin(match file.and_then(|f| f.try_clone().ok()) { Some(f) => f.into(), None => Stdio::null() });
    let o = c.output().map_err(|e| e.to_string())?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    if o.status.success() { Ok(out.into_owned()) } else { Err(format!("{out}\n{err}")) }
}

/// A package in a repository.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct There { pub repo: String, pub name: String, pub version: String, pub about: String, pub url: String }
/// Those of `names` the repositories have. Of several with one name it's the first, which pacman would take.
pub fn there(names: &[String]) -> Vec<There> {
    let names: Vec<&str> = names.iter().map(String::as_str).filter(|n| check::is_name(n)).collect();
    if names.is_empty() { return vec![]; }
    // It's also an error if some aren't there.
    let mut c = Command::new(PACMAN);
    c.args(["-Si", "--"]).args(&names).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    c.output().map(|o| infos(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}
fn infos(s: &str) -> Vec<There> {
    let mut out: Vec<There> = vec![];
    for part in s.split("\n\n") {
        let mut t = There::default();
        for l in part.lines() {
            let Some((k, v)) = l.split_once(" : ") else { continue };
            match k.trim() { "Repository" => t.repo = v.into(), "Name" => t.name = v.into(), "Version" => t.version = v.into(), "Description" => t.about = v.into(), "URL" => t.url = v.into(), _ => {} }
        }
        if !t.name.is_empty() && !out.iter().any(|o| o.name == t.name) { out.push(t); }
    }
    out
}

/// What pacman would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan { pub items: Vec<Item>, /** To download. */ pub bytes: u64, /** Installed ones it can't be together with. */ pub conflicts: Vec<String> }
const PLAN: &str = "%r|%n|%v|%s|%H|%P";

/// What `pacman -S` would install for these, each as `name` or `repo/name`.
pub fn plan(targets: &[String], locals: &[Local]) -> Result<Plan, Trouble> {
    let mut a = vec!["-Sp", "--print-format", PLAN, "--"];
    a.extend(targets.iter().map(String::as_str));
    planned(pacman(&a, None), locals)
}
/// What `pacman -U` would install for this file. pacman reads it itself, so this also says whether it takes it.
pub fn plan_file(f: &File, locals: &[Local]) -> Result<Plan, Trouble> { planned(pacman(&["-Up", "--print-format", PLAN, "--", "/proc/self/fd/0"], Some(f)), locals) }
fn planned(r: Result<String, String>, locals: &[Local]) -> Result<Plan, Trouble> {
    let s = r.map_err(|e| match trouble(&e) {
        // It's there, but not in the version that's needed: a newer system has it.
        Trouble::Needs(n) if locals.iter().any(|l| l.name == n) || !there(std::slice::from_ref(&n)).is_empty() => Trouble::Old,
        t => t,
    })?;
    read_plan(&s, locals).ok_or_else(|| Trouble::Other("pacman".into()))
}
fn read_plan(s: &str, locals: &[Local]) -> Option<Plan> {
    let mut p = Plan::default();
    let mut new = vec![];
    for l in s.lines().filter(|l| l.contains('|')) {
        let f: Vec<&str> = l.split('|').collect();
        let [repo, name, version, size, conflicts, provides] = f[..] else { return None };
        p.items.push(Item::read(&format!("{repo} {name} {version}"))?);
        if repo != "local" { p.bytes += size.parse::<u64>().unwrap_or(0); }
        let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        new.push(Local { name: name.into(), version: version.into(), url: String::new(), conflicts: words(conflicts), provides: words(provides) });
    }
    if p.items.is_empty() { return None; }
    p.conflicts = conflicts(&new, locals);
    Some(p)
}
/// Which installed packages the new ones can't be together with.
pub fn conflicts(new: &[Local], locals: &[Local]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let hit = |a: &Local, b: &Local| a.conflicts.iter().any(|c| versions::fits(&b.name, &b.version, &b.provides, c));
    for l in locals {
        // Those are replaced by their new version.
        if new.iter().any(|n| n.name == l.name) { continue; }
        if new.iter().any(|n| hit(n, l) || hit(l, n)) { out.push(l.name.clone()); }
    }
    out.sort();
    out
}

/// Of what a plan brings, what's there already in another version. More than what was asked for means half an update, which breaks things.
pub fn updates(p: &Plan, asked: &[&str], locals: &[Local]) -> Vec<String> {
    let have: HashMap<&str, &str> = locals.iter().map(|l| (l.name.as_str(), l.version.as_str())).collect();
    p.items.iter().filter(|i| !asked.contains(&i.name.as_str()) && have.get(i.name.as_str()).is_some_and(|v| *v != i.version)).map(|i| i.name.clone()).collect()
}
/// Dependencies nothing installed satisfies.
pub fn missing<'a>(deps: impl IntoIterator<Item = &'a String>, locals: &[Local]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for d in deps { let d = d.split_once(": ").map_or(d.as_str(), |x| x.0); if !v.iter().any(|o| o == d) && !locals.iter().any(|l| versions::fits(&l.name, &l.version, &l.provides, d)) { v.push(d.into()); } }
    v
}
/// The SHA-256 sum a repository has for this very version.
pub fn known_sum(name: &str, version: &str) -> Vec<(String, String)> {
    // Every repository that has the name, not only the first.
    let Ok(s) = pacman(&["-Si", "--", name], None) else { return vec![] };
    let repos: Vec<String> = s.lines().filter_map(|l| l.strip_prefix("Repository")?.split_once(" : ").map(|x| x.1.trim().to_owned())).collect();
    repos.iter().filter_map(|r| {
        let o = pacman(&["-Sddp", "--print-format", "%v %h", "--", &format!("{r}/{name}")], None).ok()?;
        let (v, h) = o.trim().split_once(' ')?;
        (v == version && check::is_sum(h)).then(|| (r.clone(), h.to_owned()))
    }).collect()
}

/// The processor packages may be for, besides "any".
pub fn machine() -> &'static str { std::env::consts::ARCH }

#[cfg(test)]
mod tests {
    use super::*;
    fn l(name: &str, version: &str, conflicts: &[&str], provides: &[&str]) -> Local { let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect(); Local { name: name.into(), version: version.into(), url: String::new(), conflicts: v(conflicts), provides: v(provides) } }

    #[test]
    fn reads_what_is_installed() {
        let s = "%NAME%\nwechat-appimage\n\n%VERSION%\n4.1.13-8\n\n%DEPENDS%\nfuse2\n\n%CONFLICTS%\nwechat\nwechat-bin\n\n%PROVIDES%\nwechat\n\n";
        assert_eq!(local(s).unwrap(), l("wechat-appimage", "4.1.13-8", &["wechat", "wechat-bin"], &["wechat"]));
        assert_eq!(local(""), None);
    }
    #[test]
    fn plans() {
        let have = [l("nss", "3.1-1", &[], &[]), l("pulseaudio", "17-1", &[], &[]), l("jack", "1-1", &["pipewire-pulse"], &[]), l("simv", "0.1-1", &["simv"], &["simv"])];
        let p = read_plan("extra|nss|3.2-1|1000||\nextra|pipewire-pulse|1:1.6-1|500|pulseaudio|pulse-native-provider\nlocal|simv|0.2-1|99|simv-git|\n", &have).unwrap();
        assert_eq!((p.items.len(), p.bytes, p.conflicts.join(" ")), (3, 1500, "jack pulseaudio".into()));
        assert_eq!(updates(&p, &["simv"], &have), ["nss"]);
        assert_eq!(read_plan("extra|a b|1|1||\n", &[]), None);
        assert_eq!(read_plan("", &[]), None);
        assert_eq!(missing(["nss>=3.2".to_string(), "pulseaudio".into(), "gone: why".into(), "gone".into()].iter(), &have), ["nss>=3.2", "gone"]);
    }
    #[test]
    fn says_what_is_wrong() {
        for (s, t) in [
            ("error: failed to synchronize all databases (unable to lock database)", Trouble::Locked),
            (":: a-1-1 and wechat-2-1 are in conflict. Remove wechat? [y/N] \nerror: unresolvable package conflicts detected\nerror: failed to prepare transaction (conflicting dependencies)", Trouble::Conflict(vec!["wechat".into()])),
            ("warning: cannot resolve \"gtkmm>=2\", a dependency of \"b\"\nerror: failed to prepare transaction (could not satisfy dependencies)", Trouble::Needs("gtkmm".into())),
            ("error: target not found: nosuch", Trouble::Needs("nosuch".into())),
            ("installing big...\nerror: could not extract /usr/share/big/big (Write failed)\nerror: failed to commit transaction (transaction aborted)", Trouble::Write),
            (":: installing x (2-1) breaks dependency 'x=1' required by y\nerror: failed to prepare transaction (could not satisfy dependencies)", Trouble::Old),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : The requested URL returned error: 404", Trouble::Old),
            ("error: failed retrieving file 'x.pkg.tar.zst' from mirror : Could not resolve host: mirror", Trouble::Offline),
            ("error: Partition / too full: 9 blocks needed, 1 blocks free\nerror: failed to commit transaction (not enough free disk space)", Trouble::Space),
            ("simv: /usr/bin/simv exists in filesystem (owned by other)\nerror: failed to commit transaction (conflicting files)", Trouble::Files),
            ("error: what is this", Trouble::Other("what is this".into())),
        ] { assert_eq!(trouble(s), t, "{s}"); }
    }
    #[test]
    fn several_repositories() {
        let v = infos("Repository      : mine\nName            : simv\nVersion         : 2-1\nDescription     : a : b\nURL             : https://x.org/simv\n\nRepository      : extra\nName            : simv\nVersion         : 1-1\n\n");
        assert_eq!((v.len(), v[0].repo.as_str(), v[0].about.as_str()), (1, "mine", "a : b"));
    }
}
