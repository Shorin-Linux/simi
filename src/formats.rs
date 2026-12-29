//! What a deb and an rpm say about themselves, and an Arch package. These files come from anywhere, so nothing in them is believed: every length is checked before it's used.

use std::fs::File;
use std::os::unix::fs::FileExt;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind { #[default] Arch, Deb, Rpm, /** A .flatpakref. */ Flat }

/// What's in the package's own words.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Facts {
    pub kind: Kind, pub name: String, pub version: String, pub arch: String, pub about: String,
    pub url: String, /** Who made it, with an address. */ pub by: Vec<String>, /** Bytes, once installed. */ pub size: u64,
    pub depends: Vec<String>, pub conflicts: Vec<String>, pub provides: Vec<String>,
    /// What runs as root when it's installed.
    pub script: String,
    /// What tells it apart from others with its name, see the table.
    pub marks: Vec<String>,
}

/// The most a description, a script and the like may have.
const LINE: usize = 512;
const LINES: usize = 2000;
pub const SMALL: usize = 1 << 20;

/// Signs that turn a text around, or that nobody sees.
pub fn is_unseen(c: char) -> bool { c.is_control() || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}') }
/// Text to show: on one line, not endless, and without signs that turn the text around or hide some of it.
pub fn clean(s: &str) -> String {
    let s: String = s.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !is_unseen(*c)).take(LINE).collect();
    s.trim().to_owned()
}
/// The same where blanks and ends of lines only part words, as in a list.
pub fn tidy(s: &str) -> String {
    let (mut out, mut gap, mut n) = (String::new(), false, 0);
    for c in s.chars() {
        if c.is_whitespace() || c.is_control() { gap = n > 0; continue; }
        if is_unseen(c) { continue; }
        n += 1 + usize::from(gap);
        if n > LINE { break; }
        if std::mem::take(&mut gap) { out.push(' '); }
        out.push(c);
    }
    out
}
/// The same for more than one line.
pub fn clean_lines(s: &str) -> String { s.lines().take(LINES).map(|l| { let l = l.replace('\t', "    "); let n = l.len() - l.trim_start().len(); format!("{}{}", " ".repeat(n.min(40)), clean(&l)) }).collect::<Vec<_>>().join("\n").trim_end().to_owned() }
/// Text that a shell, pacman or glib reads as well, as they have it: a line ends only there, and only these two are blanks. Rust's own count many more, and what's a note to one could be a command to the other.
pub fn lines(s: &str) -> std::str::Split<'_, char> { s.split('\n') }
pub fn bare(s: &str) -> &str { s.trim_matches([' ', '\t']) }
pub fn words(s: &str) -> impl DoubleEndedIterator<Item = &str> { s.split([' ', '\t']).filter(|w| !w.is_empty()) }
/// Signs that aren't there to be read.
pub fn has_control(s: &str) -> bool { s.contains(|c: char| c.is_control() && c != '\n' && c != '\t') }

/// A .PKGINFO. None if it lacks what every package has.
pub fn pkginfo(b: &[u8]) -> Option<Facts> {
    let s = String::from_utf8_lossy(b);
    let mut f = Facts::default();
    for l in s.lines() {
        let Some((k, v)) = l.split_once(" = ") else { continue };
        let v = clean(v);
        match k.trim() {
            "pkgname" => f.name = v, "pkgver" => f.version = v, "arch" => f.arch = v, "pkgdesc" => f.about = v, "url" => f.url = v,
            "size" => f.size = v.parse().unwrap_or(0),
            "depend" => f.depends.push(v), "conflict" => f.conflicts.push(v), "provides" => f.provides.push(v),
            _ => {}
        }
    }
    for v in [&mut f.depends, &mut f.conflicts, &mut f.provides] { v.truncate(LINES); }
    (crate::check::is_name(&f.name) && crate::check::is_version(&f.version) && !f.arch.is_empty()).then_some(f)
}

/// A deb's parts: name, where they start and end.
pub fn ar(f: &File, len: u64) -> Option<Vec<(String, u64, u64)>> {
    let (mut at, mut out, mut h) = (8u64, vec![], [0u8; 60]);
    while out.len() < 16 && at < len {
        if f.read_exact_at(&mut h, at).is_err() || h[58..] != *b"`\n" { break; }
        let n: u64 = std::str::from_utf8(&h[48..58]).ok()?.trim().parse().ok()?;
        let name = std::str::from_utf8(&h[..16]).ok()?.trim_end().trim_end_matches('/').to_owned();
        let end = (at + 60).checked_add(n)?;
        // The last part of one cut off ends with the file.
        out.push((name, at + 60, end.min(len)));
        at = end.checked_add(n % 2)?;
    }
    (out.first()?.0 == "debian-binary").then_some(out)
}

/// A deb's control file.
pub fn control(b: &[u8]) -> Option<Facts> {
    let s = String::from_utf8_lossy(b);
    let mut f = Facts { kind: Kind::Deb, ..Default::default() };
    for l in s.lines() {
        if l.starts_with([' ', '\t']) { continue; }
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = clean(v);
        match k.to_ascii_lowercase().as_str() {
            "package" => f.name = v, "version" => f.version = v, "architecture" => f.arch = v, "description" => f.about = v, "homepage" => f.url = v,
            "vendor" | "maintainer" => if !v.is_empty() { f.by.push(v) },
            _ => {}
        }
    }
    (!f.name.is_empty()).then_some(f)
}

/// An rpm's header, its scripts, and where what follows it begins.
pub fn rpm(f: &File, len: u64) -> Option<(Facts, String, u64)> {
    /// A header may have this much, which is more than those with a hundred thousand files need.
    const MOST: u64 = 64 << 20;
    let head = |at: u64| -> Option<(u32, u64, u64)> {
        let mut h = [0u8; 16];
        f.read_exact_at(&mut h, at).ok()?;
        if h[..4] != [0x8e, 0xad, 0xe8, 1] { return None; }
        let n = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        let (count, size) = (n(8), n(12) as u64);
        let whole = count as u64 * 16 + size;
        (whole <= MOST && at + 16 + whole <= len).then_some((count, size, whole))
    };
    // First the signatures, then what it is.
    let (_, _, n) = head(96)?;
    let at = (96 + 16 + n).next_multiple_of(8);
    let (count, _, n) = head(at)?;
    let mut b = vec![0u8; n as usize];
    f.read_exact_at(&mut b, at + 16).ok()?;
    let (index, store) = b.split_at(count as usize * 16);
    let mut o = Facts { kind: Kind::Rpm, ..Default::default() };
    let (mut release, mut scripts) = (String::new(), String::new());
    for e in index.as_chunks::<16>().0 {
        let n = |i: usize| u32::from_be_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
        // One text, or the first of several.
        if !matches!(n(4), 6 | 8 | 9) { continue; }
        let Some(s) = store.get(n(8) as usize..) else { continue };
        if matches!(n(0), 1023..=1026 | 1151 | 1152) && scripts.len() < SMALL { let s = &s[..s.len().min(SMALL)]; scripts += &String::from_utf8_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]); scripts.push('\n'); continue; }
        let s = &s[..s.len().min(4096)];
        let v = clean(&String::from_utf8_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]));
        match n(0) {
            1000 => o.name = v, 1001 => o.version = v, 1002 => release = v, 1004 => o.about = v, 1020 => o.url = v, 1022 => o.arch = v,
            1011 | 1015 => if !v.is_empty() { o.by.push(v) },
            _ => {}
        }
    }
    if !release.is_empty() { o.version = format!("{}-{release}", o.version); }
    (!o.name.is_empty()).then_some((o, scripts, at + 16 + n))
}

/// What the menu shows for a program.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Entry { pub name: String, pub icon: String, pub hidden: bool, /** In every language, the plain one first. */ pub names: Vec<String>, exec: String, pub terminal: bool, /** Its categories. */ pub kinds: String }
impl Entry {
    /// The program that's started, without its folder, and what it's given.
    pub fn starts(&self) -> (String, Vec<String>) {
        let w = crate::entry::words(&self.exec).unwrap_or_else(|| self.exec.split_whitespace().map(str::to_owned).collect());
        let last = |w: &str| w.rsplit('/').next().unwrap_or("").to_owned();
        let mut w = w.into_iter().skip_while(|w| last(w) == "env" || crate::entry::is_set(w).is_some());
        (w.next().map_or(String::new(), |r| last(&r)), w.collect())
    }
}
pub fn entry(s: &str, lang: &str) -> Option<Entry> { any_entry(s, lang).filter(|e| e.1).map(|e| e.0) }
/// Also one that doesn't say it's a program's, and whether it does.
pub fn any_entry(s: &str, lang: &str) -> Option<(Entry, bool)> {
    let body = s.split_once("[Desktop Entry]")?.1;
    let short = lang.split('_').next().unwrap_or("");
    let (mut e, mut best, mut app) = (Entry::default(), 0, false);
    for l in body.lines().skip(1).take_while(|l| !l.starts_with('[')) {
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (bare(k), bare(v));
        match k {
            "Type" => app = v == "Application", "Icon" => e.icon = clean(v), "Exec" => e.exec = v.into(), "Terminal" => e.terminal = v == "true", "Categories" => e.kinds = v.into(), "NoDisplay" | "Hidden" => e.hidden |= v == "true",
            _ => {
                let how = if k == "Name" { 1 } else if !lang.is_empty() && k.strip_prefix("Name[").and_then(|k| k.strip_suffix(']')).is_some_and(|k| k == lang) { 3 } else if !short.is_empty() && k == format!("Name[{short}]") { 2 } else { 0 };
                if k == "Name" { e.names.insert(0, clean(v)); } else if k.starts_with("Name[") && e.names.len() < 300 { e.names.push(clean(v)); }
                if how > best && !v.is_empty() { (e.name, best) = (clean(v), how); }
            }
        }
    }
    (!e.exec.is_empty() && !e.name.is_empty()).then_some((e, app))
}
/// As the user's desktop names its language: zh_CN.
pub fn lang() -> String {
    let v = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).unwrap_or_default();
    v.split(['.', '@']).next().unwrap_or("").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn file(b: &[u8]) -> (File, u64) { let mut f = tempfile::tempfile().unwrap(); f.write_all(b).unwrap(); (f, b.len() as u64) }
    fn member(name: &str, b: &[u8]) -> Vec<u8> { let mut v = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 100644, b.len()).into_bytes(); v.extend(b); if b.len() % 2 == 1 { v.push(b'\n'); } v }
    fn deb() -> Vec<u8> { [b"!<arch>\n".to_vec(), member("debian-binary", b"2.0\n"), member("control.tar.xz/", b"abc"), member("data.tar.xz", b"defg")].concat() }
    /// An rpm with these texts.
    pub fn an_rpm(tags: &[(u32, &str)]) -> Vec<u8> {
        let head = |tags: &[(u32, &str)]| {
            let (mut index, mut store) = (vec![], vec![]);
            for (t, s) in tags { index.extend([*t, 6, store.len() as u32, 1].map(u32::to_be_bytes).concat()); store.extend(s.as_bytes()); store.push(0); }
            [vec![0x8e, 0xad, 0xe8, 1, 0, 0, 0, 0], [tags.len() as u32, store.len() as u32].map(u32::to_be_bytes).concat(), index, store].concat()
        };
        let mut v = vec![0xed, 0xab, 0xee, 0xdb];
        v.resize(96, 0);
        v.extend(head(&[(1000, "not this one")]));
        v.resize(v.len().next_multiple_of(8), 0);
        v.extend(head(tags));
        v
    }

    #[test]
    fn reads_debs() {
        let (f, n) = file(&deb());
        let v = ar(&f, n).unwrap();
        assert_eq!(v.iter().map(|m| (m.0.as_str(), m.2 - m.1)).collect::<Vec<_>>(), [("debian-binary", 4), ("control.tar.xz", 3), ("data.tar.xz", 4)]);
        let c = control("Package: wechat\nVersion: 4.1.0\nArchitecture: amd64\nMaintainer: Tencent <a@tencent.com>\nHomepage: https://weixin.qq.com\nDescription: WeChat\n More: of it\n".as_bytes()).unwrap();
        assert_eq!((c.name.as_str(), c.version.as_str(), c.arch.as_str(), c.url.as_str(), c.about.as_str(), c.by.len()), ("wechat", "4.1.0", "amd64", "https://weixin.qq.com", "WeChat", 1));
        assert_eq!(control(b"Version: 1\n"), None);
    }
    #[test]
    fn hostile_debs() {
        let d = deb();
        for n in 0..d.len() { let (f, n) = file(&d[..n]); ar(&f, n); }
        let with = |size: &str| { let mut d = deb(); let at = 8 + 48; d[at..at + 10].copy_from_slice(format!("{size:<10}").as_bytes()); let (f, n) = file(&d); ar(&f, n) };
        assert_eq!(with("-1"), None);
        assert_eq!(with("x"), None);
        assert_eq!(with("9999999999").unwrap().len(), 1);
        // Not what a deb starts with.
        let (f, n) = file(&[b"!<arch>\n".to_vec(), member("control.tar", b"")].concat());
        assert_eq!(ar(&f, n), None);
        let (f, n) = file(&[b"!<arch>\n".to_vec(), member("debian-binary", b""), member("x", b"").repeat(100_000)].concat());
        assert_eq!(ar(&f, n).unwrap().len(), 16);
    }
    #[test]
    fn reads_rpms() {
        let b = an_rpm(&[(1000, "google-chrome-stable"), (1001, "120.0"), (1002, "1"), (1011, "Google LLC"), (1020, "https://chrome.google.com/"), (1022, "x86_64")]);
        let (f, n) = file(&b);
        let (o, _, at) = rpm(&f, n).unwrap();
        assert_eq!((o.name.as_str(), o.version.as_str(), o.by.join(""), at), ("google-chrome-stable", "120.0-1", "Google LLC".into(), n));
        // Its scripts tell programs of one name apart.
        let (f, n) = file(&an_rpm(&[(1000, "wps-office"), (1001, "12"), (1023, "productName=\"WPS365\""), (1022, "x86_64"), (1026, "end")]));
        assert_eq!(rpm(&f, n).unwrap().1, "productName=\"WPS365\"\nend\n");
    }
    #[test]
    fn hostile_rpms() {
        let b = an_rpm(&[(1000, "a"), (1001, "1")]);
        for n in 0..b.len() { let (f, n) = file(&b[..n]); assert_eq!(rpm(&f, n), None); }
        // Every byte wrong, one after the other: nothing may be read from outside.
        for i in 0..b.len() { for v in [0, 0x7f, 0xff] { let mut b = b.clone(); b[i] = v; let (f, n) = file(&b); rpm(&f, n); } }
        let (f, n) = file(&an_rpm(&[(1001, "1")]));
        assert_eq!(rpm(&f, n), None);
    }
    #[test]
    fn package_facts() {
        let ok = "# made by makepkg\npkgname = simv\npkgver = 0.2.1-2\npkgdesc = 看\u{202e}图\npkgbase = simv\narch = x86_64\nsize = 4194304\ndepend = gtk3>=3\ndepend = librsvg\nconflict = simv-git\n";
        let f = pkginfo(ok.as_bytes()).unwrap();
        assert_eq!((f.name.as_str(), f.size, f.about.as_str(), f.depends.len(), f.conflicts.join("")), ("simv", 4194304, "看图", 2, "simv-git".into()));
        for bad in ["", "pkgname = a\npkgver = 1-1\n", "pkgname = -Syu\npkgver = 1-1\narch = any\n", "pkgname = a/../b\npkgver = 1-1\narch = any\n", "pkgname = a\npkgver = 1 --x\narch = any\n"] { assert_eq!(pkginfo(bad.as_bytes()), None, "{bad}"); }
        assert_eq!(pkginfo(&[0xff; 4096]), None);
        assert!(clean(&"长".repeat(9999)).chars().count() == LINE);
        assert_eq!(clean_lines("a() {\n\tb\u{1b}[31m\n}\n"), "a() {\n    b[31m\n}");
    }
    #[test]
    fn menu_entries() {
        let s = "[Desktop Entry]\nType=Application\nName=WeChat\nName[zh_CN]=微信\nName[zh_TW]=微信TW\nExec=wechat\nIcon=wechat\n[Desktop Action x]\nName=No\n";
        let n = |l| entry(s, l).unwrap().name;
        assert_eq!([n("zh_CN"), n("de_DE"), n("")], ["微信", "WeChat", "WeChat"]);
        assert_eq!(entry("[Desktop Entry]\nType=Link\nName=a\nExec=b", ""), None);
        assert_eq!(entry("nothing", ""), None);
    }
}
