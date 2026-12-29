//! The common programs, which come first, with what they are in a few words. They're in `front.txt`.

/// The categories, in their order.
pub const CATS: [&str; 8] = ["聊天", "浏览器", "办公", "影音", "创作", "开发", "游戏", "工具"];
const FRONT: &str = include_str!("../front.txt");
const INTRO: &str = include_str!("../intro.txt");
/// What a name from Flathub begins with, here and in the table.
pub const FLAT: &str = "flathub:";

#[derive(Clone, Debug, PartialEq)]
pub struct Row { /** From 1. */ pub cat: u8, pub title: String, pub about: String, /** Where it's from, the first one first. Each may be several packages that go together, and the first of those is the program. */ pub from: Vec<Vec<String>> }

pub fn all() -> Vec<Row> { rows(FRONT) }
fn rows(s: &str) -> Vec<Row> {
    s.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| {
        let mut v = l.split('|').map(str::trim);
        let (cat, title, about, from) = (v.next()?, v.next()?, v.next()?, v.next()?);
        let cat = CATS.iter().position(|c| *c == cat)? as u8 + 1;
        let from: Vec<Vec<String>> = from.split(',').map(|a| a.split('+').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect::<Vec<_>>()).filter(|a| !a.is_empty()).collect();
        (!title.is_empty() && !from.is_empty()).then(|| Row { cat, title: title.into(), about: about.into(), from })
    }).collect()
}
/// What programs from Flathub are, for those that don't say it in Chinese themselves.
pub fn intro() -> impl Iterator<Item = (&'static str, &'static str)> { INTRO.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('|')).map(|(id, s)| (id.trim(), s.trim())).filter(|(id, s)| !id.is_empty() && !s.is_empty()) }
/// What has to be installed with a package, itself included.
#[allow(dead_code)] // Installing asks for it.
pub fn together(name: &str) -> Vec<String> { all().into_iter().flat_map(|r| r.from).find(|a| a[0] == name).unwrap_or_else(|| vec![name.into()]) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_are_read() {
        let v = rows("# 分类 | …\n\n办公 | WPS | 文档 | wps-office-cn + wps-office-mui-zh-cn , flathub:com.wps.Office\n没有 | x | y | z\n聊天 | | y | z\n聊天 | 只有名称\n");
        assert_eq!(v, [Row { cat: 3, title: "WPS".into(), about: "文档".into(), from: vec![vec!["wps-office-cn".into(), "wps-office-mui-zh-cn".into()], vec!["flathub:com.wps.Office".into()]] }]);
    }
    #[test]
    fn every_line_of_ours_is_one() {
        let lines = |s: &str| s.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).count();
        assert_eq!((all().len(), intro().count()), (lines(FRONT), lines(INTRO)));
    }
}
