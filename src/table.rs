//! The built-in table, table.txt: which package a program is on Arch.

use qingqi::lang::tr;

const TABLE: &str = include_str!("table.txt");
const FLAT: &str = "flathub:";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /** What people call it. */ pub title: String,
    /** The deb's and the rpm's name. If there are several programs with it, also what only this one's scripts say. None for what others need. */ pub names: Vec<(String, Option<String>)>,
    /** Packages it can be, best first. Each may be several that belong together, the program itself first. */ pub packages: Vec<Vec<String>>, /** What it's called on Flathub, for when there's none of these. */ pub flat: Option<String>,
    /** Where an AUR recipe may get its files: `host`, or `host/owner/project`. */ pub hosts: Vec<String>,
    pub keepers: Vec<String>,
    /** What the scripts that run as root begin with, as SHA-256 sums. */ pub sums: Vec<String>,
}

/// Of `微信 / WeChat` the one for this user. Most are the same in both.
pub fn own(s: &str) -> &str { s.split_once(" / ").map_or(s, |(zh, en)| tr(en, zh)).trim() }
fn rows(s: &str) -> impl Iterator<Item = Row> {
    let words = |s: Option<&str>, by: char| s.unwrap_or("").split(by).map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    s.lines().filter(|l| l.contains('|') && !l.starts_with('#')).map(move |l| {
        let mut f = l.split('|');
        let (title, names, all) = (f.next(), f.next(), words(f.next(), ','));
        let flat = |p: &&String| p.starts_with(FLAT);
        Row { title: own(title.unwrap_or("").trim()).into(), names: words(names, ',').into_iter().map(|n| match n.split_once(" 含 ") { Some((n, m)) => (n.trim().to_owned(), Some(m.trim().to_owned())), None => (n, None) }).collect(), flat: all.iter().find(flat).map(|p| p[FLAT.len()..].to_owned()), packages: all.iter().filter(|p| !flat(p)).map(|p| p.split(" + ").map(|w| w.trim().to_owned()).collect()).collect(), hosts: words(f.next(), ','), keepers: words(f.next(), ','), sums: words(f.next(), ',') }
    })
}
pub fn all() -> Vec<Row> { rows(TABLE).collect() }
/// What they're called, as it's written.
#[cfg(test)]
pub fn titles() -> impl Iterator<Item = &'static str> { TABLE.lines().filter(|l| l.contains('|') && !l.starts_with('#')).filter_map(|l| l.split('|').next()) }
/// The program a deb or an rpm of this name is. `marks` are those found in it. Without any it's the one that has none.
pub fn find(name: &str, marks: &[String]) -> Option<Row> { found(TABLE, name, marks) }
fn found(s: &str, name: &str, marks: &[String]) -> Option<Row> {
    let by = |f: &dyn Fn(&Option<String>) -> bool| rows(s).find(|r| r.names.iter().any(|n| n.0.eq_ignore_ascii_case(name) && f(&n.1)));
    by(&|m| m.as_ref().is_some_and(|m| marks.contains(m))).or_else(|| by(&Option::is_none))
}
/// What tells programs of this name apart.
pub fn marks(name: &str) -> Vec<String> { rows(TABLE).flat_map(|r| r.names).filter(|n| n.0.eq_ignore_ascii_case(name)).filter_map(|n| n.1).collect() }
/// The program Flathub has under that name.
pub fn by_flat(id: &str) -> Option<Row> { rows(TABLE).find(|r| r.flat.as_deref() == Some(id)) }
/// What others need under this name, for when no repository has it.
pub fn need(name: &str) -> Option<Row> { rows(TABLE).find(|r| r.names.is_empty() && r.title == name) }
/// What's installed together with this one.
pub fn group(package: &str) -> Vec<String> { rows(TABLE).flat_map(|r| r.packages).find(|p| p[0] == package).unwrap_or_default() }
/// The row it's in, if that says where its recipe may get its files from.
pub fn of(package: &str) -> Option<Row> { rows(TABLE).find(|r| !r.hosts.is_empty() && r.packages.iter().any(|p| p.iter().any(|n| n == package))) }
/// Whether it's a program in here.
pub fn has(package: &str) -> bool { rows(TABLE).any(|r| r.packages.iter().any(|p| p[0] == package)) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{is_name, is_sum};

    #[test]
    fn every_line_is_right() {
        let mut seen = std::collections::HashSet::new();
        for l in TABLE.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) { assert!((3..=6).contains(&l.split('|').count()), "{l}"); }
        for r in rows(TABLE) {
            let t = &r.title;
            assert!(!t.is_empty() && !(r.packages.is_empty() && r.flat.is_none()), "{t}");
            assert!(r.flat.as_ref().is_none_or(|f| crate::flat::is_id(f)), "{t}: Flathub 上的名字不对");
            // One nobody downloads has to say where it's from.
            assert!(!r.names.is_empty() || !r.hosts.is_empty() && r.packages.len() == 1 && r.packages[0].len() == 1, "{t}: 依赖要写来源，只能有一个软件包");
            for (n, m) in &r.names { assert!(is_name(n) && m.as_ref().is_none_or(|m| m.len() > 5), "{t}: {n}"); assert!(seen.insert((n.to_lowercase(), m.clone())), "{t}: 包名 {n} 写了两次"); }
            // If in doubt it's another one.
            for (n, m) in &r.names { assert!(m.is_none() || find(n, &[]).is_some_and(|o| o.title != *t), "{t}: {n} 还要有不带“含”的一行"); }
            for p in r.packages.iter().flatten() { assert!(is_name(p), "{t}: {p}"); }
            for h in &r.hosts {
                let (host, path) = h.split_once('/').unwrap_or((h, ""));
                assert!(host.contains('.') && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b)), "{t}: 来源 {h}");
                assert!(crate::makers::shared(host).is_none_or(|n| path.split('/').count() >= n && !path.is_empty()), "{t}: {host} 上谁都能放文件，要写到项目");
            }
            for s in &r.sums { assert!(s.len() == 32 && is_sum(&s.repeat(2)), "{t}: 校验 {s}"); }
            assert_eq!(r.hosts.is_empty(), r.keepers.is_empty(), "{t}: 下载来源和维护者要一起写");
        }
        assert!(rows(TABLE).count() >= 50);
    }
    #[test]
    fn finds_by_either_name() {
        let find = |n: &str| super::find(n, &[]);
        assert_eq!(find("google-chrome-stable").unwrap().packages, [["google-chrome"]]);
        assert_eq!(find("Slack").unwrap().title, "Slack");
        assert_eq!(find("code").unwrap().packages, [["visual-studio-code-bin"]]);
        assert_eq!(find("google-chrome"), None);
        assert_eq!(rows("a | b | c, d + e\n# x | y\n").next().unwrap().packages, [vec!["c"], vec!["d", "e"]]);
        assert_eq!(rows("a | b 含 x=\"1\", c | d").next().unwrap().names, [("b".into(), Some("x=\"1\"".into())), ("c".into(), None)]);
        assert_eq!(rows("a | b | libc++ + e, notepad++\n").next().unwrap().packages, [vec!["libc++", "e"], vec!["notepad++"]]);
    }
    #[test]
    fn several_with_one_name() {
        let t = "365 | wps 含 p=365 | b\nOwn | wps | a\nlib | | gtk2 | a.org | me\n";
        let who = |n: &str, m: &[&str]| found(t, n, &m.iter().map(|m| m.to_string()).collect::<Vec<_>>()).map(|r| r.title);
        assert_eq!((who("wps", &[]).as_deref(), who("WPS", &["p=365"]).as_deref(), who("wps", &["p=1"]).as_deref()), (Some("Own"), Some("365"), Some("Own")));
        assert_eq!((who("gtk2", &[]), who("", &[])), (None, None));
        assert_eq!(marks("wps-office"), ["productName=\"WPS365\""]);
        assert!(marks("code").is_empty() && need("gtk2").is_some() && need("electron45").is_some_and(|r| r.packages == [["electron45-bin"]]) && need("dingtalk-bin").is_none());
        assert_eq!(group("wps-office-cn").len(), 3);
    }
}
