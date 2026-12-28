//! The built-in table, table.txt: which package a program is on Arch.

const TABLE: &str = include_str!("table.txt");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /** What people call it. */ pub title: String,
    /** The deb's and the rpm's name. */ pub names: Vec<String>,
    /** Packages it can be, best first. Each may be several that belong together, the program itself first. */ pub packages: Vec<Vec<String>>,
    /** Where an AUR recipe may get its files: `host`, or `host/owner/project`. */ pub hosts: Vec<String>,
    pub keepers: Vec<String>,
    /** What the scripts that run as root begin with, as SHA-256 sums. */ pub sums: Vec<String>,
}

fn rows(s: &str) -> impl Iterator<Item = Row> {
    let words = |s: Option<&str>, by: char| s.unwrap_or("").split(by).map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    s.lines().filter(|l| l.contains('|') && !l.starts_with('#')).map(move |l| {
        let mut f = l.split('|');
        Row { title: f.next().unwrap_or("").trim().into(), names: words(f.next(), ','), packages: words(f.next(), ',').iter().map(|p| p.split(" + ").map(|w| w.trim().to_owned()).collect()).collect(), hosts: words(f.next(), ','), keepers: words(f.next(), ','), sums: words(f.next(), ',') }
    })
}
#[cfg(test)]
pub fn all() -> Vec<Row> { rows(TABLE).collect() }
/// The program a deb or an rpm of this name is.
pub fn find(name: &str) -> Option<Row> { rows(TABLE).find(|r| r.names.iter().any(|n| n.eq_ignore_ascii_case(name))) }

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
            assert!(!t.is_empty() && !r.names.is_empty() && !r.packages.is_empty(), "{t}");
            for n in &r.names { assert!(is_name(n), "{t}: {n}"); assert!(seen.insert(n.to_lowercase()), "{t}: 包名 {n} 写了两次"); }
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
        assert_eq!(find("google-chrome-stable").unwrap().packages, [["google-chrome"]]);
        assert_eq!(find("Slack").unwrap().title, "Slack");
        assert_eq!(find("code").unwrap().packages, [["visual-studio-code-bin"]]);
        assert_eq!(find("google-chrome"), None);
        assert_eq!(rows("a | b | c, d + e\n# x | y\n").next().unwrap().packages, [vec!["c"], vec!["d", "e"]]);
        assert_eq!(rows("a | b | libc++ + e, notepad++\n").next().unwrap().packages, [vec!["libc++", "e"], vec!["notepad++"]]);
    }
}
