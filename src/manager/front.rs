//! The common programs, which come first, with what they are in a few words. They're in `front.txt`.

use crate::table::own;
use qingqi::lang::{self, Tr};

/// The categories, in their order.
pub const CATS: [Tr; 8] = [Tr("Chat", "聊天"), Tr("Browsers", "浏览器"), Tr("Office", "办公"), Tr("Media", "影音"), Tr("Creative", "创作"), Tr("Development", "开发"), Tr("Games", "游戏"), Tr("Tools", "工具")];
const FRONT: &str = include_str!("../front.txt");
const INTRO: &str = include_str!("../intro.txt");
/// What a name from Flathub begins with, here and in the table.
pub const FLAT: &str = "flathub:";

#[derive(Clone, Debug, PartialEq)]
pub struct Row { /** From 1. */ pub cat: u8, pub title: String, /** What it's called in Chinese, where that isn't shown. */ pub zh: Option<String>, pub about: String, /** Where it's from, the first one first. Each may be several packages that go together, and the first of those is the program. */ pub from: Vec<Vec<String>> }

pub fn all() -> Vec<Row> { rows(FRONT) }
fn rows(s: &str) -> Vec<Row> {
    s.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| {
        let mut v = l.split('|').map(str::trim);
        let (cat, title, about, from) = (v.next()?, v.next()?, v.next()?, v.next()?);
        let cat = CATS.iter().position(|c| c.1 == cat)? as u8 + 1;
        let from: Vec<Vec<String>> = from.split(',').map(|a| a.split('+').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect::<Vec<_>>()).filter(|a| !a.is_empty()).collect();
        (!title.is_empty() && !from.is_empty()).then(|| Row { cat, zh: title.split_once(" / ").map(|t| t.0.trim().to_owned()).filter(|t| t != own(title)), title: own(title).into(), about: own(about).into(), from })
    }).collect()
}
/// What programs are, for those that don't say it in Chinese themselves, and what they're called if their own name is long, or a translation that nobody uses. In English they all say it.
pub fn intro() -> impl Iterator<Item = (&'static str, (&'static str, Option<&'static str>))> { told(INTRO).map(|(n, (about, short))| (n, (if lang::zh() { about } else { "" }, short))) }
fn told(s: &str) -> impl Iterator<Item = (&str, (&str, Option<&str>))> {
    s.lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
        let mut v = l.split('|').map(str::trim).map(|x| Some(x).filter(|x| !x.is_empty()));
        Some((v.next()??, (v.next()??, v.next().flatten())))
    })
}
/// What has to be installed with a package, itself included.
pub fn together(name: &str) -> Vec<String> { all().into_iter().flat_map(|r| r.from).find(|a| a[0] == name).unwrap_or_else(|| vec![name.into()]) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_are_read() {
        let v = rows("# 分类 | …\n\n办公 | WPS | 文档 | wps-office-cn + wps-office-mui-zh-cn , flathub:com.wps.Office\n没有 | x | y | z\n聊天 | | y | z\n聊天 | 只有名称\n");
        assert_eq!(v, [Row { cat: 3, zh: None, title: "WPS".into(), about: "文档".into(), from: vec![vec!["wps-office-cn".into(), "wps-office-mui-zh-cn".into()], vec!["flathub:com.wps.Office".into()]] }]);
    }
    #[test]
    fn a_name_for_short_may_be_there() {
        assert_eq!(told("# x | y\na.b | 介绍\nc.d | 介绍 | 名称 \ne.f | 介绍 |\n| 介绍\ng.h |").collect::<Vec<_>>(), [("a.b", ("介绍", None)), ("c.d", ("介绍", Some("名称"))), ("e.f", ("介绍", None))]);
    }
    #[test]
    fn each_is_called_in_both_languages() {
        let han = |s: &str| s.chars().any(|c| ('\u{3000}'..='\u{9fff}').contains(&c) || c > '\u{ff00}');
        for s in FRONT.lines().filter(|l| !l.starts_with('#')).flat_map(|l| l.split('|').skip(1).take(2)).chain(crate::table::titles()) {
            assert_eq!(han(s), s.split_once(" / ").is_some_and(|(zh, en)| han(zh) && !han(en) && !en.trim().is_empty()), "{s}");
        }
        // A card has no room for more.
        for s in FRONT.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('|').nth(2)?.split_once(" / ")) { assert!(s.1.trim().len() < 20, "{}", s.1); }
        let v = rows("聊天 | 微信 / WeChat | 聊天软件 / Chat | wechat-bin\n聊天 | QQ | 聊天软件 / Chat | qq");
        assert_eq!(v.iter().map(|r| (&*r.title, &*r.about, r.zh.as_deref())).collect::<Vec<_>>(), [("微信", "聊天软件", None), ("QQ", "聊天软件", None)]);
    }
    #[test]
    fn and_in_english() {
        if !qingqi::lang::in_english("manager::front::tests::and_in_english") { return; }
        let v = rows("聊天 | 微信 / WeChat | 聊天软件 / Chat | wechat-bin\n聊天 | QQ | 聊天软件 / Chat | qq");
        assert_eq!(v.iter().map(|r| (&*r.title, &*r.about, r.zh.as_deref())).collect::<Vec<_>>(), [("WeChat", "Chat", Some("微信")), ("QQ", "Chat", None)]);
        assert!(intro().all(|i| i.1.0.is_empty()) && intro().any(|i| i.1.1 == Some("GIMP")));
        assert_eq!(crate::table::find("wechat", &[]).unwrap().title, "WeChat");
    }
    #[test]
    fn every_line_of_ours_is_one() {
        let lines = |s: &str| s.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).count();
        assert_eq!((all().len(), intro().count()), (lines(FRONT), lines(INTRO)));
    }
}
