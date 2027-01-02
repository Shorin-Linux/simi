//! All software in one place: what the lists have, what's installed, what there's a newer version of, and in which order it's shown.

use qingqi::lang::tr;
use std::collections::{HashMap, HashSet};

use super::fresh::Ups;
use super::front;
use super::gather::{self, KNOWN, collate, key, owns, site, slug, variants};
use super::own::{Entry, IMAGE, Own};
use super::seek;
use super::shelf::{ALONE, COMMON, Draft, Kind, NONE, OLD, Orders, PROGRAM, Rec, Shelf, Source, write};
use crate::versions;

/// Packages from here on are installed ones that no list has.
pub const MORE: u32 = 1 << 31;
/// And from here on what flatpak's programs run on. That's only there while there's a newer version of it.
pub const PARTS: u32 = 3 << 30;
/// How much less each next place in a ranking counts.
const RANK: f32 = 15.0;
/// As many are shown as popular.
const HOT: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum View { #[default] Cards, List }
/// What's shown. A category is from 1, and 0 is all of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tab { Get(u8), Hot, Has, Up }
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Sort { Common, Name, Size, Time }

/// One of Flathub's popular programs.
#[derive(Clone, PartialEq, Debug)]
pub struct Liked { pub id: String, pub name: String }

/// Who has a newer version. What's in the repositories is only updated all together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By { Repo, Aur, /** It's made from a project's last state, and that's another one now. */ Git, Flat }
/// A newer version of something installed: from which to which, and what flatpak calls all that belongs to it, and whether it's only this user's.
#[derive(Clone, Debug, PartialEq)]
pub struct New { pub by: By, was: String, now: String, pub refs: Vec<(String, bool)> }

pub struct Stock {
    shelf: Shelf, more: Shelf, parts: Shelf, pub own: Vec<Own>, /** What programs run on, as in its shelf. */ under: Vec<Own>, /** Which of `own` it is, by package. */ have: HashMap<u32, u32>,
    /** What there's a newer version of, and in which order. */ new: HashMap<u32, New>, ups: Vec<u32>, /** All packages, as they come without a wish. */ ranked: Vec<u32>, /** How many programs there are, each counted once. */ programs: usize,
}

impl Stock {
    pub fn new(shelf: Shelf, own: Vec<Own>, mut fresh: Ups) -> Self {
        let mut have = HashMap::new();
        let mut rest = vec![];
        for (n, o) in own.iter().enumerate() {
            match shelf.look(o.flat, &o.name).next() { Some(i) => { have.insert(i, n as u32); } None => rest.push(n) }
        }
        let more = foreign(&own, &rest);
        for i in 0..more.len() { if let Some(n) = own.iter().position(|o| o.name == more.name(i) && kind(o) == more.kind(i)) { have.insert(MORE + i, n as u32); } }
        let mut ranked = vec![NONE; shelf.len() as usize];
        for (i, r) in (0..).zip(shelf.recs()) { if let Some(p) = ranked.get_mut(r.rank as usize) { *p = i; } }
        ranked.retain(|i| *i != NONE);
        ranked.extend((0..more.len()).map(|i| MORE + i));
        let programs = (0..).zip(shelf.recs()).filter(|(i, r)| r.lead == *i).count() + more.len() as usize;
        fresh.parts.sort_by(|a, b| (&a.0, &a.1.name).cmp(&(&b.0, &b.1.name)));
        let (parts, under) = (under(&fresh.parts), fresh.parts.into_iter().map(|p| p.1).collect());
        let mut s = Stock { shelf, more, parts, own, under, have, new: HashMap::new(), ups: vec![], ranked, programs };
        s.new = s.newer(&fresh.repo, &fresh.git, fresh.lots);
        s.ups = s.in_order();
        s
    }
    /// What all sources are called.
    pub fn sources(&self) -> impl Iterator<Item = &str> { self.shelf.sources.iter().chain(&self.more.sources).map(|s| &*s.name) }
    /// Gives back what was read to search.
    pub fn rest(&self) { self.shelf.rest(); }
    fn at(&self, i: u32) -> (&Shelf, u32) { if i >= PARTS { (&self.parts, i - PARTS) } else if i >= MORE { (&self.more, i - MORE) } else { (&self.shelf, i) } }

    pub fn rec(&self, i: u32) -> Rec { let (s, i) = self.at(i); s.rec(i) }
    pub fn name(&self, i: u32) -> &str { let (s, i) = self.at(i); s.name(i) }
    pub fn kind(&self, i: u32) -> Kind { let (s, i) = self.at(i); s.kind(i) }
    /// Where it's from, as its source calls itself. Nothing if nobody knows.
    pub fn from(&self, i: u32) -> &str { let (s, i) = self.at(i); s.source(i).map_or("", |s| &s.name) }
    pub fn has(&self, i: u32) -> Option<&Own> { if i >= PARTS { return self.under.get((i - PARTS) as usize); } self.own.get(*self.have.get(&i)? as usize) }
    fn entry(&self, i: u32) -> Option<&Entry> { self.has(i)?.entry.as_ref() }
    /// The file of an AppImage that's installed.
    pub fn file(&self, i: u32) -> Option<&std::path::Path> { self.has(i).filter(|o| o.is_image()).map(|o| &*o.file) }
    fn known(&self, i: u32) -> bool { self.rec(i).flags & PROGRAM != 0 }
    /// Whether it's something with a face, and not only a part of something.
    pub fn is_program(&self, i: u32) -> bool { self.known(i) || self.entry(i).is_some() }
    pub fn title(&self, i: u32) -> &str { let (s, n) = self.at(i); if self.known(i) { s.title(n) } else { self.entry(i).map_or(s.title(n), |e| &e.title) } }
    pub fn about(&self, i: u32) -> &str { let (s, n) = self.at(i); if self.known(i) { s.about(n) } else { self.entry(i).map(|e| e.about.as_str()).filter(|a| !a.is_empty()).unwrap_or(s.about(n)) } }
    /// What the program says about itself, if that's something else.
    pub fn own_words(&self, i: u32) -> &str { let (s, n) = self.at(i); let (a, o) = (self.about(i), s.own_words(n)); if !o.is_empty() { o } else if s.about(n) != a { s.about(n) } else { "" } }
    /// The one that's installed, or else the one there is.
    pub fn version(&self, i: u32) -> &str { self.has(i).map(|o| o.version.as_str()).filter(|v| !v.is_empty()).unwrap_or_else(|| self.newest(i)) }
    pub fn newest(&self, i: u32) -> &str { let (s, i) = self.at(i); s.version(i) }
    pub fn url(&self, i: u32) -> &str { let (s, n) = self.at(i); Some(s.url(n)).filter(|u| !u.is_empty()).or_else(|| Some(&self.has(i)?.url)).unwrap_or("") }
    pub fn licence(&self, i: u32) -> &str { let (s, n) = self.at(i); Some(s.licence(n)).filter(|u| !u.is_empty()).or_else(|| Some(&self.has(i)?.licence)).unwrap_or("") }
    pub fn needs(&self, i: u32) -> &str { let (s, n) = self.at(i); Some(s.needs(n)).filter(|u| !u.is_empty()).or_else(|| Some(&self.has(i)?.needs)).unwrap_or("") }
    pub fn why(&self, i: u32) -> &str { let (s, i) = self.at(i); s.why(i) }
    /// Whether it's called something that can be handed to pacman, git or flatpak. The list may say anything.
    pub fn is_sound(&self, i: u32) -> bool { if i >= PARTS { crate::flat::is_full(self.name(i)) } else if self.kind(i) == Kind::Flat { crate::flat::is_id(self.name(i)) } else if self.kind(i) == Kind::Image { self.name(i).strip_prefix(IMAGE).is_some_and(|n| !n.is_empty() && !n.contains('/')) } else { [self.name(i), self.base(i)].iter().all(|n| crate::check::is_name(n)) } }
    pub fn base(&self, i: u32) -> &str { let (s, i) = self.at(i); s.base(i) }
    /// A file with a * for the size, or the name of one of the desktop's icons.
    pub fn icon(&self, i: u32) -> &str { let (s, n) = self.at(i); self.entry(i).map(|e| e.icon.as_str()).filter(|i| !i.is_empty()).unwrap_or_else(|| s.icon(n)) }
    /// The icon from the lists, for when the desktop has none.
    pub fn spare_icon(&self, i: u32) -> &str { let (s, n) = self.at(i); s.icon(n) }
    pub fn cat(&self, i: u32) -> u8 { match self.rec(i).cat { 0 => self.entry(i).map_or(0, |e| e.cat), c => c } }
    /// In KiB, and 0 if nobody knows.
    pub fn size(&self, i: u32) -> u32 { self.has(i).map_or_else(|| self.rec(i).size, |o| o.size) }

    pub fn len(&self) -> usize { self.shelf.len() as usize + self.more.len() as usize }
    /// What a search looks through, for the number beside what it found.
    pub fn pool(&self, view: View, tab: Tab) -> usize { match (tab, view) { (Tab::Has, View::List) => self.own.len(), (Tab::Has, _) => self.gathered(self.installed()).len(), (_, View::List) => self.len(), _ => self.programs } }
    pub fn id(&self, i: u32) -> &str { let (s, i) = self.at(i); s.id(i) }
    /// What it's called where every package has its own line.
    pub fn plain(&self, i: u32) -> &str { let (s, i) = self.at(i); super::seek::shown(s, i) }
    /// All sources of the same program, the best first.
    pub fn same(&self, i: u32) -> Vec<u32> { if i >= MORE { vec![i] } else { self.shelf.same(i).collect() } }
    /// The one of a program's sources that counts: what's installed, and otherwise the first.
    pub fn main(&self, i: u32) -> u32 {
        // Nearly all of them have only one.
        if i >= MORE || matches!(self.shelf.rec(i), r if r.lead == i && r.next == NONE) { return i; }
        let v = self.same(i);
        v.iter().copied().find(|i| self.have.contains_key(i)).or(v.first().copied()).unwrap_or(i)
    }
    /// The same package in this list, after another one was made.
    pub fn again(&self, old: &Stock, i: u32) -> Option<u32> {
        self.like(old.kind(i) == Kind::Flat, old.from(i), old.name(i))
    }
    /// The package by that name, from there if it can be.
    pub fn like(&self, flat: bool, from: &str, name: &str) -> Option<u32> {
        let mut v: Vec<u32> = self.shelf.look(flat, name).collect();
        v.sort_by_key(|i| self.from(*i) != from);
        v.first().copied().or_else(|| self.more.look(flat, name).next().map(|i| MORE + i)).or_else(|| self.part(name))
    }
    fn part(&self, name: &str) -> Option<u32> { self.under.iter().position(|o| o.name == name).map(|n| PARTS + n as u32) }
    pub fn find(&self, flat: bool, name: &str) -> Option<u32> { self.shelf.look(flat, name).next().or_else(|| self.more.look(flat, name).next().map(|i| MORE + i)).or_else(|| self.part(name).filter(|_| flat)) }

    fn installed(&self) -> Vec<u32> { let mut v: Vec<u32> = self.have.keys().copied().collect(); v.sort_unstable(); v }
    pub fn updates(&self) -> &[u32] { &self.ups }
    pub fn new_one(&self, i: u32) -> Option<&New> { self.new.get(&i) }
    /// From which version to which.
    pub fn step(&self, i: u32) -> Option<String> { let n = self.new.get(&i)?; Some(format!("{} → {}", if n.was.is_empty() { self.version(i) } else { &n.was }, n.now)) }
    /// What's newer: of the repositories as pacman says, and of the AUR by its list, for what no repository has. The list may be older than what's installed by now.
    fn newer(&self, repo: &[(String, String)], git: &[super::fresh::Git], lots: Vec<super::fresh::Lot>) -> HashMap<u32, New> {
        let new = |by, now: &str| New { by, was: String::new(), now: now.into(), refs: vec![] };
        let mut v: HashMap<u32, New> = self.have.keys().filter(|i| **i < MORE && self.kind(**i) == Kind::Aur).filter_map(|i| {
            let (o, now) = (self.has(*i).filter(|o| !o.held)?, self.newest(*i));
            if !now.is_empty() && !o.version.is_empty() && versions::compare(&o.version, now).is_lt() { return Some((*i, new(By::Aur, now))); }
            git.iter().find(|g| g.name == o.name && g.version == o.version && g.is_new(o.time)).map(|g| (*i, New { was: g.was().into(), ..new(By::Git, g.short()) }))
        }).collect();
        v.extend(repo.iter().filter_map(|(n, now)| { let i = self.find(false, n)?; (self.has(i)?.version != *now).then(|| (i, new(By::Repo, now))) }));
        v.extend(lots.into_iter().filter_map(|l| { let i = self.find(true, &l.name)?; self.has(i)?; Some((i, New { by: By::Flat, was: l.was, now: l.now, refs: l.refs })) }));
        v
    }
    /// Programs first, and what they run on last.
    fn in_order(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.new.keys().copied().collect();
        let k = self.keys(View::Cards, &v);
        v.sort_by(|a, b| (*a >= PARTS, !self.is_program(*a), &k[a], a).cmp(&(*b >= PARTS, !self.is_program(*b), &k[b], b)));
        v
    }
    /// What packages are sorted by when it's by name, which is the one that's shown there.
    fn called(&self, view: View, i: u32) -> &str { if view == View::Cards { self.title(i) } else { self.plain(i) } }
    fn keys(&self, view: View, v: &[u32]) -> HashMap<u32, Vec<u8>> { collate(); let mut b = vec![0; 256]; v.iter().map(|i| (*i, key(self.called(view, *i), &mut b).to_vec())).collect() }
    /// Each program once.
    fn gathered(&self, v: Vec<u32>) -> Vec<u32> { let mut seen = HashSet::new(); v.into_iter().filter(|i| seen.insert(if *i >= MORE { *i } else { self.shelf.rec(*i).lead })).collect() }

    /// What's shown when nothing is searched for.
    pub fn list(&self, view: View, tab: Tab, sort: Sort, down: bool, hot: &[u32]) -> Vec<u32> {
        let mut v: Vec<u32> = match tab {
            Tab::Hot => return hot.to_vec(),
            Tab::Up => return self.ups.clone(),
            Tab::Has if view == View::Cards => self.gathered(self.installed().into_iter().filter(|i| self.is_program(*i)).collect()),
            Tab::Has => self.installed(),
            Tab::Get(c) => {
                let all: Vec<u32> = match (view, sort) {
                    (View::Cards, Sort::Common) => self.with_more(self.shelf.cards(), true),
                    (View::Cards, _) => self.with_more(self.shelf.named_cards(), false),
                    (View::List, Sort::Common) => self.ranked.clone(),
                    (View::List, _) => self.shelf.named().iter().copied().chain((0..self.more.len()).map(|i| MORE + i)).collect(),
                };
                let mut v: Vec<u32> = if c == 0 { all } else { all.into_iter().filter(|i| self.cat(*i) == c).collect() };
                if view == View::Cards { for i in &mut v { *i = self.main(*i); } }
                v
            }
        };
        let named = matches!(tab, Tab::Get(_)) && (view == View::Cards || self.more.len() == 0);
        match sort {
            Sort::Common => {}
            Sort::Name if named => {}
            Sort::Name => { let k = if v.len() < 1 << 14 { self.keys(view, &v) } else { return self.merged(v, down) }; v.sort_by(|a, b| k[a].cmp(&k[b]).then(a.cmp(b))); }
            Sort::Size | Sort::Time => {
                // They're the other way round here, so that it's by name where they're the same, whichever way it goes.
                if !named { let k = if v.len() < 1 << 14 { self.keys(view, &v) } else { HashMap::new() }; v.sort_by(|a, b| k.get(a).cmp(&k.get(b))); }
                let of = |i: &u32| if sort == Sort::Size { i64::from(self.size(*i)) } else { self.has(*i).map_or(0, |o| o.time) };
                // What nobody knows comes last either way.
                v.sort_by_cached_key(|i| { let n = of(i); (n == 0, if down { -n } else { n }) });
                return v;
            }
        }
        if down && sort == Sort::Name { v.reverse(); }
        v
    }
    /// All packages by name, with the few that no list has where they belong.
    fn merged(&self, v: Vec<u32>, down: bool) -> Vec<u32> {
        let (mut all, more): (Vec<u32>, Vec<u32>) = v.into_iter().partition(|i| *i < MORE);
        self.put(View::List, &mut all, more, 0);
        if down { all.reverse(); }
        all
    }
    /// Puts some where they belong by name, among those from `from` on.
    fn put(&self, view: View, to: &mut Vec<u32>, what: Vec<u32>, from: usize) {
        collate();
        let (mut a, mut b) = (vec![0; 256], vec![0; 256]);
        for i in what { let k = key(self.called(view, i), &mut a).to_vec(); let n = from + to[from..].partition_point(|x| key(self.called(view, *x), &mut b) < &k[..]); to.insert(n, i); }
    }
    fn with_more(&self, cards: &[u32], common: bool) -> Vec<u32> {
        let mut v = cards.to_vec();
        let from = if common { v.partition_point(|i| self.shelf.rec(*i).flags & COMMON != 0) } else { 0 };
        self.put(View::Cards, &mut v, (0..self.more.len()).map(|i| MORE + i).filter(|i| self.is_program(*i)).collect(), from);
        v
    }
    /// What fits what's typed, the best first. It's always looked for among everything, but for what's installed.
    pub fn search(&self, view: View, tab: Tab, words: &[String]) -> Vec<u32> {
        let has = tab == Tab::Has;
        let cards = view == View::Cards;
        let mut v = seek::find(&self.shelf, words, cards, |i| !has || self.have.contains_key(&i));
        // Those are few, and what's known of them is only that they're there.
        let more = seek::find(&self.more, words, false, |_| true);
        let at = v.partition_point(|i| seek::is_like(self.title(*i), self.name(*i), words));
        v.splice(at..at, more.into_iter().map(|i| MORE + i));
        // Each program is there once already.
        if cards { for i in &mut v { *i = self.main(*i); } }
        v
    }

    /// The most popular programs, by what Flathub's and the AUR's users have. Each counts by its place, since the figures have nothing in common.
    pub fn popular(&self, liked: &[Liked], flatpak: bool) -> Vec<u32> {
        // Anybody can put something into the AUR, and a few friends make it popular for a day. So it's only what was looked at, and what many have known for a while.
        let sound = |i: u32| { let r = self.rec(i); self.kind(i) == Kind::Aur && r.mark == 0 && r.votes >= KNOWN && r.flags & (OLD | ALONE) == 0 };
        let flats = self.flats(liked);
        let mut score: HashMap<u32, f32> = HashMap::new();
        for (n, i) in flats.iter().enumerate() { if let Some(i) = i { score.entry(self.rec(*i).lead).or_insert(1.0 / (RANK + n as f32)); } }
        // Only programs with a face, which are those that Flathub has and those we know ourselves. That leaves out libraries, drivers and what's for the command line.
        let mut aur: HashMap<u32, f32> = HashMap::new();
        for (i, r) in (0..).zip(self.shelf.recs()) {
            if r.flags & (PROGRAM | COMMON) == 0 || !sound(i) { continue; }
            let p = aur.entry(r.lead).or_insert(0.0);
            *p = p.max(r.popular);
        }
        let mut aur: Vec<(u32, f32)> = aur.into_iter().collect();
        aur.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        for (n, (i, _)) in aur.iter().enumerate() { *score.entry(*i).or_insert(0.0) += 1.0 / (RANK + n as f32); }
        let mut v: Vec<(u32, f32)> = score.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        // The first source that can be recommended.
        v.into_iter().filter_map(|(lead, _)| {
            let all = self.same(lead);
            all.iter().copied().find(|i| self.has(*i).is_some()).or_else(|| all.iter().copied().find(|i| match self.kind(*i) { Kind::Repo => true, Kind::Aur => sound(*i), Kind::Flat => flatpak, Kind::Image => false }))
        }).take(HOT).collect()
    }
    /// Which package each of them is. Without flatpak nothing says so directly, and then it's told as for everything else.
    fn flats(&self, liked: &[Liked]) -> Vec<Option<u32>> {
        let front = front::all();
        let ids: HashMap<String, u32> = (0..).zip(self.shelf.recs()).filter(|(i, r)| r.flags & PROGRAM != 0 && !self.shelf.id(*i).is_empty()).map(|(i, _)| (self.shelf.id(i).to_ascii_lowercase(), i)).collect();
        let rows: HashMap<&str, &str> = front.iter().filter_map(|r| Some((r.from.iter().find_map(|a| a[0].strip_prefix(front::FLAT))?, r.from.iter().map(|a| a[0].as_str()).find(|a| !a.starts_with(front::FLAT))?))).collect();
        liked.iter().map(|l| {
            self.shelf.look(true, &l.id).next().or_else(|| ids.get(&l.id.to_ascii_lowercase()).copied()).or_else(|| self.shelf.look(false, rows.get(l.id.as_str())?).next()).or_else(|| {
                let full = slug(&l.name);
                variants(&l.name, &l.id).into_iter().flat_map(|n| self.shelf.look(false, &n).collect::<Vec<_>>().into_iter().map(move |i| (n.clone(), i))).find(|(n, i)| {
                    let sure = n.starts_with(&full) && full.contains('-') && (self.kind(*i) == Kind::Repo || self.rec(*i).votes >= KNOWN);
                    sure || site(self.shelf.url(*i)).is_some_and(|s| owns(&s, &l.id))
                }).map(|x| x.1)
            })
        }).collect()
    }
}

/// What it is, as far as that's known without any list.
fn kind(o: &Own) -> Kind { if o.flat { Kind::Flat } else if o.is_image() { Kind::Image } else { Kind::Repo } }
/// A list of those that are installed and in no other.
fn foreign(own: &[Own], which: &[usize]) -> Shelf {
    // Flatpak's are the last in every list.
    let from = [Source { kind: Kind::Repo, name: tr("Local", "本地").into() }, Source { kind: Kind::Image, name: "AppImage".into() }, Source { kind: Kind::Flat, name: "Flatpak".into() }];
    let mut v: Vec<Draft> = which.iter().map(|n| &own[*n]).map(|o| {
        let e = o.entry.clone().unwrap_or_default();
        Draft { name: o.name.clone(), title: if e.title.is_empty() { o.name.clone() } else { e.title }, about: if e.about.is_empty() { o.about.clone() } else { e.about }, own: o.about.clone(), version: o.version.clone(), base: if o.base == o.name { String::new() } else { o.base.clone() },
            rec: Rec { source: from.iter().position(|s| s.kind == kind(o)).unwrap_or(0) as u8, size: o.size, next: NONE, cat: e.cat, flags: if o.entry.is_some() { PROGRAM } else { 0 }, ..Default::default() }, ..Default::default() }
    }).collect();
    v.sort_by(|a, b| (a.rec.source, &a.name).cmp(&(b.rec.source, &b.name)));
    // The same program may be there for everybody and for this user.
    v.dedup_by(|a, b| a.name == b.name && a.rec.source == b.rec.source);
    for (i, d) in v.iter_mut().enumerate() { (d.rec.lead, d.rec.rank) = (i as u32, i as u32); }
    let han = (0..v.len() as u32).filter(|i| !v[*i as usize].title.is_ascii() || !v[*i as usize].about.is_ascii()).collect();
    Shelf::of(&write(0, &from, &v, &Orders { han, ..Default::default() })).expect("just written")
}
/// A list of what programs run on, in this order.
fn under(v: &[(String, Own)]) -> Shelf {
    let v: Vec<Draft> = (0..).zip(v).map(|(i, (title, o))| Draft { name: o.name.clone(), title: title.clone(), about: o.about.clone(), version: o.version.clone(), rec: Rec { size: o.size, lead: i, rank: i, next: NONE, ..Default::default() }, ..Default::default() }).collect();
    Shelf::of(&write(0, &[Source { kind: Kind::Flat, name: "Flatpak".into() }], &v, &Orders::default())).expect("just written")
}
/// Nothing at all, for the moment before there's anything.
pub fn nothing() -> Shelf { Shelf::of(&write(gather::NEVER, &[], &[], &Orders::default())).expect("just written") }

#[cfg(test)]
pub mod tests {
    use super::super::shelf::{UNSEEN, tests::draft};
    use super::*;

    fn own(name: &str, version: &str, size: u32, time: i64) -> Own { Own { name: name.into(), version: version.into(), size, time, ..Default::default() } }
    pub fn stock() -> Stock { Stock::new(shelf(0), owned(), Ups { repo: vec![("alpha".into(), "2-1".into())], ..Default::default() }) }
    pub const BASE: &str = "runtime/org.x.Base/x86_64/1";
    /// Something newer from everywhere: two of a repository, one of the AUR that's as dangerous as that, and a program of flatpak with what it runs on.
    pub fn outdated(mark: u8) -> Stock {
        use super::super::fresh::Lot;
        let lot = |n: &str, full: &str| Lot { name: n.into(), was: "1".into(), now: "2".into(), refs: vec![(full.into(), false)] };
        let ups = Ups { repo: vec![("alpha".into(), "2-1".into()), ("lib".into(), "2".into())], lots: vec![lot("org.g.Gamma", "app/org.g.Gamma/x86_64/stable"), lot(BASE, BASE)], parts: vec![("Base".into(), Own { flat: true, ..own(BASE, "1", 1, 1) })], ..Default::default() };
        Stock::new(shelf(mark), [owned(), vec![own("delta-bin", "1-1", 1, 1)]].concat(), ups)
    }
    /// `mark`: how dangerous delta-bin is.
    fn shelf(mark: u8) -> Shelf {
        let mut v = vec![draft("alpha", "Alpha", "", 0), draft("beta", "beta", "", 0), draft("gamma", "Gamma", "", 0), draft("delta-bin", "Delta", "", 1), draft("gamma", "Gamma", "", 1), draft("new-bin", "New", "", 1), draft("org.g.Gamma", "Gamma", "", 2), draft("org.n.New", "New", "", 2), draft("org.z.Zeta", "Zeta", "", 2)];
        for (i, d) in v.iter_mut().enumerate() { (d.rec.lead, d.rec.rank, d.version, d.rec.flags) = (i as u32, i as u32, "2-1".into(), if d.name == "beta" { 0 } else { PROGRAM }); }
        for (a, b) in [(2, 4), (4, 6), (5, 7)] { v[a].rec.next = b as u32; v[b].rec.lead = v[a].rec.lead; }
        (v[0].rec.size, v[1].rec.size, v[2].rec.size, v[0].rec.cat, v[6].rec.cat, v[2].rec.cat) = (5, 9, 0, 1, 2, 2);
        for (i, votes, popular) in [(3, 100, 5.0), (4, 100, 1.0), (5, 100, 9.0)] { (v[i].rec.votes, v[i].rec.popular) = (votes, popular); }
        v[3].rec.flags |= COMMON;
        v[3].rec.mark = mark;
        let from = [(Kind::Repo, "extra"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        Shelf::of(&write(1, &from, &v, &Orders { cards: vec![3, 0, 2, 5, 8], named: vec![0, 3, 2, 5, 8], all: vec![0, 1, 3, 2, 4, 6, 7, 5, 8], han: vec![] })).unwrap()
    }
    /// These programs in this order, each from the source with this number, where those of one name are one program and the first one stands for it.
    pub fn listed(all: &[(&str, u8)]) -> Stock {
        let mut v: Vec<Draft> = all.iter().map(|(n, s)| draft(n, n, "", *s)).collect();
        // Each source has its own part of the shelf.
        v.sort_by(|a, b| (a.rec.source, &a.name).cmp(&(b.rec.source, &b.name)));
        let at: Vec<usize> = all.iter().map(|(n, s)| v.iter().position(|d| d.name == *n && d.rec.source == *s).unwrap()).collect();
        let mut cards = vec![];
        for (n, i) in at.iter().enumerate() {
            (v[*i].rec.lead, v[*i].rec.rank, v[*i].rec.flags) = (*i as u32, n as u32, PROGRAM);
            match at[..n].iter().rev().find(|b| v[**b].name == v[*i].name) { Some(b) => { v[*b].rec.next = *i as u32; v[*i].rec.lead = v[*b].rec.lead; } None => cards.push(*i as u32) }
        }
        let from = [(Kind::Repo, "extra"), (Kind::Aur, "AUR"), (Kind::Flat, "Flathub")].map(|(kind, n)| Source { kind, name: n.into() });
        Stock::new(Shelf::of(&write(1, &from, &v, &Orders { named: cards.clone(), cards, all: at.iter().map(|i| *i as u32).collect(), han: vec![] })).unwrap(), vec![], Ups::default())
    }
    fn owned() -> Vec<Own> {
        let mut mine = own("mine", "1-1", 3, 50);
        mine.entry = Some(Entry { title: "Common Name".into(), ..Default::default() });
        vec![own("alpha", "1-1", 7, 30), own("beta", "2-1", 8, 20), own("lib", "1", 1, 10), mine, Own { flat: true, ..own("org.g.Gamma", "2-1", 2, 40) }]
    }
    /// An AppImage as `own` has it.
    pub fn image(id: &str, title: &str, time: i64) -> Own { let f = std::path::PathBuf::from(format!("/h/AppImages/{title}.AppImage")); Own { file: f.clone(), entry: Some(Entry { file: f, title: title.into(), about: "draws".into(), ..Default::default() }), ..own(&format!("{IMAGE}{id}"), "1.0", 9, time) } }
    /// Something of everything that can be installed.
    pub fn with_images() -> Stock { Stock::new(shelf(0), [owned(), vec![image("alpha", "Alpha", 60), image("zed", "Zed", 5)]].concat(), Ups::default()) }
    #[test]
    fn appimages_are_among_all_others() {
        let s = with_images();
        // One line of time for all of them, the last one first.
        assert_eq!(names(&s, &s.list(View::List, Tab::Has, Sort::Time, true, &[])), ["/alpha", "mine", "org.g.Gamma", "alpha", "beta", "lib", "/zed"]);
        assert_eq!(names(&s, &s.list(View::Cards, Tab::Has, Sort::Time, true, &[])), ["/alpha", "mine", "org.g.Gamma", "alpha", "/zed"]);
        // A package with the same name is something else.
        let (a, p) = (s.find(false, "/alpha").unwrap(), s.find(false, "alpha").unwrap());
        assert_eq!((a != p, s.kind(a), s.from(a), s.title(a), s.plain(a), s.about(a), s.version(a), s.size(a), s.same(a), s.main(a)), (true, Kind::Image, "AppImage", "Alpha", "Alpha", "draws", "1.0", 9, vec![a], a));
        assert!(s.is_program(a) && s.is_sound(a) && s.file(a).is_some() && s.file(p).is_none() && s.find(true, "/alpha").is_none() && s.again(&s, a) == Some(a));
        assert_eq!(names(&s, &s.search(View::List, Tab::Has, &["zed".into()])), ["/zed"]);
        for bad in ["/", "/a/b", "/../x"] { let s = Stock::new(nothing(), vec![Own { name: bad.into(), ..image("x", "X", 1) }], Ups::default()); assert!(!s.is_sound(MORE), "{bad}"); }
    }
    fn names(s: &Stock, v: &[u32]) -> Vec<String> { v.iter().map(|i| s.name(*i).to_owned()).collect() }

    #[test]
    fn everything_in_its_order() {
        let s = stock();
        let l = |v, t, o, d| names(&s, &s.list(v, t, o, d, &[])).join(" ");
        // The one that's installed stands for its program, and what no list has is among them by name.
        assert_eq!(l(View::Cards, Tab::Get(0), Sort::Common, false), "delta-bin alpha mine org.g.Gamma new-bin org.z.Zeta");
        assert_eq!((l(View::Cards, Tab::Get(0), Sort::Name, false), l(View::Cards, Tab::Get(0), Sort::Name, true)), ("alpha mine delta-bin org.g.Gamma new-bin org.z.Zeta".into(), "org.z.Zeta new-bin org.g.Gamma delta-bin mine alpha".into()));
        assert_eq!((l(View::Cards, Tab::Get(1), Sort::Common, false), l(View::Cards, Tab::Get(2), Sort::Common, false), l(View::List, Tab::Get(2), Sort::Common, false)), ("alpha".into(), "org.g.Gamma".into(), "gamma org.g.Gamma".into()));
        // What nobody knows the size of comes last either way.
        assert_eq!((l(View::Cards, Tab::Get(0), Sort::Size, true), l(View::Cards, Tab::Get(0), Sort::Size, false)), ("alpha mine org.g.Gamma delta-bin new-bin org.z.Zeta".into(), "org.g.Gamma mine alpha delta-bin new-bin org.z.Zeta".into()));
        // Cards say what programs are called, and the list what packages are.
        assert_eq!((s.list(View::List, Tab::Get(0), Sort::Common, false, &[]).len(), l(View::List, Tab::Get(0), Sort::Name, false).as_str()), (11, "alpha beta delta-bin gamma gamma org.g.Gamma lib mine org.n.New new-bin org.z.Zeta"));
        assert_eq!((l(View::Cards, Tab::Has, Sort::Name, false), l(View::List, Tab::Has, Sort::Name, false)), ("alpha mine org.g.Gamma".into(), "alpha beta org.g.Gamma lib mine".into()));
        assert_eq!((l(View::List, Tab::Has, Sort::Time, true), l(View::List, Tab::Has, Sort::Size, true)), ("mine org.g.Gamma alpha beta lib".into(), "beta alpha mine org.g.Gamma lib".into()));
        assert_eq!((l(View::List, Tab::Up, Sort::Name, false), s.version(0), s.newest(0)), ("alpha".into(), "1-1", "2-1"));
    }
    #[test]
    fn searching_finds_what_no_list_has_too() {
        let s = stock();
        let f = |v, t, w: &str| names(&s, &s.search(v, t, &seek::words(w))).join(" ");
        assert_eq!((f(View::Cards, Tab::Hot, "gamma"), f(View::List, Tab::Get(3), "gamma"), f(View::Cards, Tab::Has, "gamma")), ("org.g.Gamma".into(), "gamma gamma org.g.Gamma".into(), "org.g.Gamma".into()));
        assert_eq!((f(View::Cards, Tab::Get(0), "common"), f(View::Cards, Tab::Has, "delta"), f(View::List, Tab::Up, "lib")), ("mine".into(), String::new(), "lib".into()));
        assert_eq!((s.pool(View::Cards, Tab::Get(0)), s.pool(View::List, Tab::Get(0)), s.pool(View::List, Tab::Has), s.pool(View::Cards, Tab::Has)), (8, 11, 5, 5));
    }
    #[test]
    fn the_popular_ones_are_from_both_and_sound() {
        let mut s = stock();
        let liked = [("org.z.Zeta", "Zeta"), ("org.n.New", "New"), ("org.gone.Gone", "Gone")].map(|(i, n)| Liked { id: i.into(), name: n.into() });
        assert_eq!(names(&s, &s.popular(&liked, true)), ["new-bin", "org.z.Zeta", "delta-bin", "org.g.Gamma"]);
        // Without flatpak only what can be had without it.
        assert_eq!(names(&s, &s.popular(&liked, false)), ["new-bin", "delta-bin", "org.g.Gamma"]);
        // Something nobody has looked at, or that's bad, old or alone, or that hardly anybody knows.
        let bytes = |change: fn(&mut Rec)| { let mut v: Vec<Draft> = (0..s.shelf.len()).map(|i| Draft { name: s.shelf.name(i).into(), title: s.shelf.title(i).into(), rec: s.shelf.rec(i), ..Default::default() }).collect(); for d in &mut v { if d.name == "new-bin" { change(&mut d.rec); } } write(1, &s.shelf.sources, &v, &Orders::default()) };
        let ways: [fn(&mut Rec); 5] = [|r| r.mark = UNSEEN, |r| r.mark = 5, |r| r.flags |= OLD, |r| r.flags |= ALONE, |r| r.votes = 29];
        let bad: Vec<Vec<u8>> = ways.into_iter().map(bytes).collect();
        for b in bad { s.shelf = Shelf::of(&b).unwrap(); assert_eq!((names(&s, &s.popular(&liked, true)).join(" "), names(&s, &s.popular(&liked, false)).join(" ")), ("delta-bin org.z.Zeta org.g.Gamma org.n.New".into(), "delta-bin org.g.Gamma".into())); }
    }
    #[test]
    fn whatever_is_newer() {
        use super::super::fresh::{Fresh, Lot};
        let ups = |held: bool, installed: &str, repo: &[(&str, &str)], more: Ups| {
            let mut all = owned();
            all.push(Own { held, ..own("delta-bin", installed, 1, 1) });
            let s = Stock::new(shelf(0), all, Ups { repo: repo.iter().map(|r| (r.0.into(), r.1.into())).collect(), ..more });
            s.updates().iter().map(|i| format!("{} {:?} {}", s.title(*i), s.new_one(*i).unwrap().by, s.step(*i).unwrap())).collect::<Vec<_>>().join(", ")
        };
        // What's in the repositories is what pacman says, and nothing else.
        assert_eq!(ups(false, "2-1", &[], Ups::default()), "");
        assert_eq!(ups(false, "2-1", &[("alpha", "uc 3-1"), ("beta", "2-1"), ("new-bin", "9-1"), ("nobody", "1-1"), ("lib", "2")], Ups::default()), "Alpha Repo 1-1 → uc 3-1, lib Repo 1 → 2");
        assert_eq!((ups(false, "1-1", &[], Ups::default()), ups(true, "1-1", &[], Ups::default()), ups(false, "3-1", &[], Ups::default())), ("Delta Aur 1-1 → 2-1".into(), String::new(), String::new()));
        // By now a repository may have what came from the AUR.
        assert_eq!(ups(false, "1-1", &[("delta-bin", "2-2")], Ups::default()), "Delta Repo 1-1 → 2-2");
        let git = |v: &str| Ups { git: Fresh::read(&format!("git\tdelta-bin\t{v}\tab12cd3ffff\t9\n")).git, ..Default::default() };
        assert_eq!((ups(false, "3.r2.0011aabb-1", &[], git("3.r2.0011aabb-1")), ups(false, "3.r2.0011aabb-1", &[], git("3.r1-1")), ups(true, "3.r2.0011aabb-1", &[], git("3.r2.0011aabb-1"))), ("Delta Git 0011aab → ab12cd3".into(), String::new(), String::new()));
        let lot = |n: &str, was: &str| Lot { name: n.into(), was: was.into(), now: "5".into(), refs: vec![] };
        let base = BASE;
        let parts = vec![("Base".to_owned(), Own { flat: true, ..own(base, "4", 1, 1) })];
        assert_eq!(ups(false, "2-1", &[("lib", "2")], Ups { lots: vec![lot(base, ""), lot("org.g.Gamma", "3"), lot("org.gone.Gone", "")], parts: parts.clone(), ..Default::default() }), "Gamma Flat 3 → 5, lib Repo 1 → 2, Base Flat 4 → 5");
        // It's in the updates and nowhere else.
        let s = Stock::new(shelf(0), owned(), Ups { lots: vec![lot(base, "")], parts, ..Default::default() });
        assert_eq!((s.updates(), s.name(PARTS), s.is_sound(PARTS), s.again(&s, PARTS), s.find(true, base), s.find(false, base), s.same(PARTS), s.main(PARTS)), (&[PARTS][..], base, true, Some(PARTS), Some(PARTS), None, vec![PARTS], PARTS));
        assert!([View::Cards, View::List].iter().all(|v| [Tab::Get(0), Tab::Has].iter().all(|t| !s.list(*v, *t, Sort::Name, false, &[]).contains(&PARTS)) && s.search(*v, Tab::Has, &seek::words("base")).is_empty()));
    }
    #[test]
    fn a_new_list_has_the_same_again() {
        let (a, b) = (stock(), stock());
        for i in [0, 4, 6, MORE, MORE + 1] { assert_eq!(b.again(&a, i), Some(i)); }
        assert_eq!(Stock::new(nothing(), vec![], Ups::default()).again(&a, 0), None);
        assert_eq!(names(&a, &a.list(View::Cards, Tab::Get(0), Sort::Common, false, &[])).len(), 6);
    }
    /// SIMI_LIST=<file> cargo test --release -p simi -- --ignored --nocapture this_system
    #[test]
    #[ignore = "needs a list, and reads this system"]
    fn this_system() {
        let t = std::time::Instant::now();
        let now = |s: &str| { eprintln!("{s}: {:.1} ms", t.elapsed().as_secs_f32() * 1000.0); };
        let shelf = Shelf::open(std::path::Path::new(&std::env::var("SIMI_LIST").unwrap())).unwrap();
        let s = Stock::new(shelf, super::super::own::all(), Ups::default());
        now("there");
        for (n, v, t, o) in [("cards", View::Cards, Tab::Get(0), Sort::Common), ("games", View::Cards, Tab::Get(7), Sort::Common), ("cards by size", View::Cards, Tab::Get(0), Sort::Size), ("installed", View::Cards, Tab::Has, Sort::Name), ("list", View::List, Tab::Get(0), Sort::Common), ("list by name", View::List, Tab::Get(0), Sort::Name), ("list by size", View::List, Tab::Get(0), Sort::Size), ("installed list", View::List, Tab::Has, Sort::Name), ("updates", View::List, Tab::Up, Sort::Name)] {
            let l = s.list(v, t, o, o == Sort::Size, &[]);
            now(&format!("{n} {} {:?}", l.len(), l.iter().take(5).map(|i| s.title(*i)).collect::<Vec<_>>()));
        }
        for v in [View::Cards, View::List] { for w in ["a", "a", "f", "fi", "fire"] { let l = s.search(v, Tab::Get(0), &seek::words(w)); now(&format!("{w} {} of {}", l.len(), s.pool(v, Tab::Get(0)))); } }
        // The longest there can be: nothing fits, and so loose letters are looked for as well.
        for w in ["a".repeat(10_000), "abcdefgh".repeat(1250), (0..200).map(|n| format!("lib{n} ")).collect(), "的".repeat(10_000)] { let mut f = seek::field(); f.insert(&w); let l = s.search(View::Cards, Tab::Get(0), &seek::words(&f.text)); now(&format!("{}… {}", w.chars().take(8).collect::<String>(), l.len())); }
        if let Ok(p) = std::env::var("SIMI_LIKED") {
            let l: Vec<Liked> = std::fs::read_to_string(p).unwrap().lines().filter_map(|l| l.split_once('\t')).map(|(i, n)| Liked { id: i.into(), name: n.into() }).collect();
            for f in [true, false] { let v = s.popular(&l, f); now("popular"); for (n, i) in v.iter().enumerate() { println!("{:2} {:28} {:34} {}", n + 1, s.title(*i), s.name(*i), s.from(*i)); } }
        }
    }
}
