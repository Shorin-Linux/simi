//! What the menus offer.

use qingqi::{lang::tr, trf};
use qingqi::window::Side;

use crate::home;
use super::gather::Aur;
use super::prefs::Review;
use super::signs::Sign;
use super::state::Manager;
use super::stock::{Sort, View};

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd { File, Refresh, View(View), Side, Sort(Sort), Down, Settings, Open, Renew, Get, Why, /** How far its job is. */ Look, Mark, Copy, Site, Remove, /** Another source of the program that's shown. */ Source(u32), Aur(Aur), Review(Review), /** The folder for AppImages: this one, or one that's still to be chosen. */ Place(std::path::PathBuf), Folder }
#[derive(Clone, PartialEq, Debug)]
pub enum Item { Do { label: String, sign: Option<Sign>, /** The key that does the same. */ key: &'static str, /** What there is to say about it. */ about: &'static str, cmd: Cmd }, Sub { label: &'static str, sign: Sign, items: Vec<Item> }, Line }

pub struct Menu { /** Tells one opening from the next. */ pub id: u64, /** What it belongs to: a button, or the place that was pressed. */ pub at: [f32; 4], pub side: Side, pub items: Vec<Item>, pub sub: Option<usize>, /** At least this wide, and how wide it and the one beside it are once that's been measured. */ pub least: f32, pub wide: Option<[f32; 2]> }
impl Menu {
    pub fn list(&self, top: bool) -> &[Item] { if top { &self.items } else { match self.sub.and_then(|i| self.items.get(i)) { Some(Item::Sub { items, .. }) => items, _ => &[] } } }
    pub fn choice(&self, top: bool, i: usize) -> Option<Cmd> { match self.list(top).get(i) { Some(Item::Do { cmd, .. }) => Some(cmd.clone()), _ => None } }
    pub fn is_sub(&self, i: usize) -> bool { matches!(self.items.get(i), Some(Item::Sub { .. })) }
    /// The next one in this direction that can be chosen, around the ends.
    pub fn next(&self, top: bool, from: Option<usize>, by: isize) -> Option<usize> {
        let v = self.list(top);
        let n = v.len() as isize;
        let from = from.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
        (1..=n).map(|k| (from + by * k).rem_euclid(n) as usize).find(|i| v[*i] != Item::Line)
    }
}

fn item(label: &str, sign: Sign, key: &'static str, cmd: Cmd) -> Item { Item::Do { label: label.into(), sign: Some(sign), key, about: "", cmd } }
/// One of several, or something that's on or off.
fn tick(label: &str, on: bool, key: &'static str, cmd: Cmd) -> Item { Item::Do { label: label.into(), sign: on.then_some(Sign::Tick), key, about: "", cmd } }

fn files() -> Vec<Item> { vec![item(tr("Choose package…", "选择安装包…"), Sign::File, "Ctrl+O", Cmd::File), item(tr("Check for updates", "检查更新"), Sign::Renew, "F5", Cmd::Refresh), Item::Line] }
fn views(s: &Manager) -> Vec<Item> {
    let v = s.prefs.view;
    let mut m = vec![tick(tr("Card view", "卡片视图"), v == View::Cards, "Ctrl+1", Cmd::View(View::Cards)), tick(tr("List view", "列表视图"), v == View::List, "Ctrl+2", Cmd::View(View::List)), tick(tr("Sidebar", "侧栏"), s.prefs.side, "Ctrl+B", Cmd::Side)];
    if s.is_sortable() {
        let (now, down) = s.prefs.sort(s.tab);
        let mut items: Vec<Item> = Sort::of(s.tab).iter().map(|o| tick(o.title(), *o == now, "", Cmd::Sort(*o))).collect();
        if now != Sort::Common { items.extend([Item::Line, tick(tr("Reverse order", "倒序"), down, "", Cmd::Down)]); }
        m.push(Item::Sub { label: tr("Sort by", "排列"), sign: Sign::Sort, items });
    }
    m
}
pub fn main(s: &Manager) -> Vec<Item> { files().into_iter().chain(views(s)).chain([Item::Line, item(tr("Settings…", "设置…"), Sign::Set, "", Cmd::Settings)]).collect() }
pub fn blank(s: &Manager) -> Vec<Item> { files().into_iter().chain(views(s)).collect() }
pub fn side() -> Vec<Item> { vec![item(tr("Hide sidebar", "隐藏侧栏"), Sign::Side, "Ctrl+B", Cmd::Side)] }

/// For the program that's chosen.
pub fn program(s: &Manager) -> Vec<Item> {
    let (Some(i), Some(at)) = (s.now(), s.at) else { return vec![] };
    let (has, list, bad) = (s.stock.has(i), s.prefs.view == View::List, s.danger(i).is_some());
    let mut v = vec![];
    if s.task(i).is_some_and(super::tasks::Task::is_on) { return vec![item(tr("View progress", "查看进度"), Sign::Info, "", Cmd::Look)]; }
    if has.is_some_and(super::own::Own::can_start) { v.push(item(tr("Open", "打开"), Sign::Open, "", Cmd::Open)); }
    if s.can_renew(i) { v.push(item(tr("Update", "更新"), Sign::Renew, "", Cmd::Renew)); }
    if has.is_none() { v.push(if bad { item(tr("View reason", "查看原因"), Sign::Info, "", Cmd::Why) } else { item(tr("Install", "安装"), Sign::Get, if list { "Enter" } else { "" }, Cmd::Get) }); }
    if list && s.can_mark(at) { v.push(item(if s.chosen.contains(&at) { tr("Deselect", "取消选择") } else { tr("Select", "选择") }, Sign::Mark, "Tab", Cmd::Mark)); }
    // An AppImage has neither.
    if s.stock.file(i).is_none() {
        if !v.is_empty() { v.push(Item::Line); }
        v.push(item(tr("Copy package name", "复制包名"), Sign::Copy, "", Cmd::Copy));
        if s.site(i).is_some() { v.push(item(tr("Open website", "打开网站"), Sign::Web, "", Cmd::Site)); }
    }
    if has.is_some() { if !v.is_empty() { v.push(Item::Line); } v.extend([item(tr("Uninstall…", "卸载…"), Sign::Remove, "Delete", Cmd::Remove)]); }
    v
}

pub fn sources(s: &Manager) -> Vec<Item> {
    let (Some(at), now) = (s.at, s.now()) else { return vec![] };
    let all = s.stock.same(at);
    // Two of the AUR's own are told apart by their packages.
    let label = |i: u32| { let n = s.source(i); if all.iter().filter(|o| s.source(**o) == n).count() > 1 { trf!("{n} ({})", "{n}（{}）", s.stock.name(i)) } else { n.to_owned() } };
    all.iter().map(|&i| Item::Do { label: label(i), sign: (Some(i) == now).then_some(Sign::Tick), key: "", about: s.about_source(i), cmd: Cmd::Source(i) }).collect()
}
/// The folders that AppImages may go to.
pub fn places(s: &Manager) -> Vec<Item> {
    let (now, first) = (home::place_of(&s.prefs.images), home::place_of(""));
    let mut v = vec![tick(&home::tilde(&first), now == first, "", Cmd::Place(first.clone()))];
    if now != first { v.push(tick(&home::tilde(&now), true, "", Cmd::Place(now))); }
    v.extend([Item::Line, item(tr("Choose folder…", "选择文件夹…"), Sign::File, "", Cmd::Folder)]);
    v
}
pub fn aurs(s: &Manager) -> Vec<Item> { Aur::ALL.iter().map(|a| tick(a.title(), s.prefs.aur == *a, "", Cmd::Aur(*a))).collect() }
pub fn reviews(s: &Manager) -> Vec<Item> { let now = s.prefs.ai.unwrap_or_default(); Review::ALL.iter().filter(|(r, ..)| *r == now || super::ai::is_there(*r)).map(|(r, ..)| tick(r.title(), now == *r, "", Cmd::Review(*r))).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_go_round_and_over_lines() {
        let m = Menu { id: 1, at: [0.0; 4], side: Side::Below, items: vec![item("a", Sign::Open, "", Cmd::Open), Item::Line, item("b", Sign::Open, "", Cmd::Get), Item::Sub { label: "s", sign: Sign::Sort, items: vec![tick("x", true, "", Cmd::Down)] }], sub: Some(3), least: 0.0, wide: None };
        assert_eq!([m.next(true, None, 1), m.next(true, Some(0), 1), m.next(true, Some(3), 1), m.next(true, None, -1), m.next(true, Some(0), -1), m.next(false, None, 1), m.next(false, Some(0), 1)], [0, 2, 0, 3, 3, 0, 0].map(Some));
        assert_eq!((m.choice(true, 2), m.choice(true, 1), m.choice(true, 3), m.choice(false, 0), m.choice(true, 9)), (Some(Cmd::Get), None, None, Some(Cmd::Down), None));
        assert!(m.is_sub(3) && !m.is_sub(0));
    }
}
