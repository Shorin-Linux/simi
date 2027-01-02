//! What's kept between two starts: how things are shown, and what's chosen in the settings.

use qingqi::lang::tr;
use std::time::Duration;

use super::gather::Aur;
use super::stock::{Sort, Tab, View};

/// The sidebar's width, and how narrow and wide it may be.
pub const SIDE: f32 = 188.0;
pub const SIDES: (f32, f32) = (120.0, 320.0);
/// What the order of what's installed was called while it was by name unless somebody wanted another one.
const OLD: [&str; 2] = ["installed-sort", "installed-sort-down"];
/// How old the lists may be, in hours.
const AGE: u32 = 24;

/// Who looks at recipes from the AUR that nobody has looked at yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Review { Claude, Codex, Miyu, DeepSeek, /** A server of the user's own. */ Own, #[default] Off }
impl Review {
    /// What each is called in the settings, and what the program calls itself.
    pub const ALL: [(Review, &'static str, &'static str); 6] = [(Review::Claude, "claude", "Claude Code"), (Review::Codex, "codex", "Codex"), (Review::Miyu, "litemiyu", "LiteMiyu"), (Review::DeepSeek, "deepseek", "DeepSeek"), (Review::Own, "custom", ""), (Review::Off, "off", "")];
    pub fn title(self) -> &'static str { match self { Review::Own => tr("Custom", "自定义"), Review::Off => tr("Off", "关闭"), _ => Self::ALL.iter().find(|a| a.0 == self).map_or("", |a| a.2) } }
    pub fn key(self) -> &'static str { Self::ALL.iter().find(|a| a.0 == self).map_or("", |a| a.1) }
    /// The model that's asked if none is set by hand. Without one it's what the tool has chosen itself.
    fn model(self) -> &'static str { match self { Review::Claude => "sonnet", Review::DeepSeek => "deepseek-flash", _ => "" } }
    /// Those that need a key.
    pub fn is_server(self) -> bool { matches!(self, Review::DeepSeek | Review::Own) }
}
impl Aur {
    pub const ALL: [Aur; 2] = [Aur::Vaur, Aur::Official];
    pub fn title(self) -> &'static str { match self { Aur::Vaur => "VAUR", Aur::Official => tr("Official AUR", "官方 AUR") } }
}
impl Sort {
    fn key(self) -> &'static str { match self { Sort::Common => "common", Sort::Name => "name", Sort::Size => "size", Sort::Time => "time" } }
    /// What there is to choose from where that's shown.
    pub fn of(tab: Tab) -> &'static [Sort] { match tab { Tab::Get(_) => &[Sort::Common, Sort::Name, Sort::Size], Tab::Has => &[Sort::Name, Sort::Size, Sort::Time], _ => &[] } }
    pub fn title(self) -> &'static str { match self { Sort::Common => tr("Common first", "常用优先"), Sort::Name => tr("Name", "名称"), Sort::Size => tr("Size", "大小"), Sort::Time => tr("Install date", "安装时间") } }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs { pub view: View, /** Whether there's a sidebar, and how wide. */ pub side: bool, pub wide: f32, /** The order of all programs, and the other way round. */ pub get: (Sort, bool), /** The same of the installed ones. */ pub has: (Sort, bool), pub aur: Aur, /** Who looks at recipes. None until the user has chosen. */ pub ai: Option<Review>, /** Where a server of the user's own is, and what it's asked for. */ pub place: String, pub model: String, /** What the others are asked for. Only set by hand. */ pub models: Vec<(Review, String)>, /** How old lists may be. Only set by hand. */ pub age: Duration, /** The folder for AppImages, as `home` reads it. Nothing for the one it is by itself. */ pub images: String, /** Whether projects are asked whether there's something newer of what was made from their last state. Only set by hand. */ pub projects: bool, /** What there was to save last time. */ pub was: String }
impl Default for Prefs { fn default() -> Self { Prefs { view: View::Cards, side: true, wide: SIDE, get: (Sort::Common, false), has: (Sort::Time, true), images: String::new(), aur: Aur::Vaur, ai: None, place: String::new(), model: String::new(), models: vec![], age: Duration::from_secs(u64::from(AGE) * 3600), projects: true, was: String::new() } } }

impl Prefs {
    fn file() -> std::path::PathBuf { qingqi::config_dir().join("simi/config") }
    pub fn load() -> Self { let mut p = Self::read(&std::fs::read_to_string(Self::file()).unwrap_or_default()); p.was = p.text(); p }
    fn read(s: &str) -> Self {
        let mut p = Prefs::default();
        let (mut old, mut new) = ((Sort::Name, false), false);
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())) {
            let sort = |tab: Tab, now: Sort| Sort::of(tab).iter().find(|s| s.key() == v).map_or(now, |s| *s);
            match k {
                "view" => p.view = if v == "list" { View::List } else { View::Cards },
                "sidebar" => p.side = v != "0",
                "sidebar-width" => if let Some(n) = v.parse::<f32>().ok().filter(|n| n.is_finite()) { p.wide = n.clamp(SIDES.0, SIDES.1); },
                "sort" => p.get.0 = sort(Tab::Get(0), p.get.0), "sort-down" => p.get.1 = v == "1",
                "installed-order" => { new = true; p.has.0 = sort(Tab::Has, p.has.0); } "installed-order-down" => p.has.1 = v == "1",
                "installed-sort" => old.0 = sort(Tab::Has, old.0), "installed-sort-down" => old.1 = v == "1",
                "aur" => p.aur = Aur::of(v),
                "ai" => p.ai = Review::ALL.iter().find(|r| r.1 == v).map(|r| r.0),
                "own-address" => p.place = v.into(), "own-model" => p.model = v.into(),
                k if k.ends_with("-model") => if let Some(r) = Review::ALL.iter().find(|r| k.strip_suffix("-model") == Some(r.1)) && !v.is_empty() { p.models.push((r.0, v.into())); },
                "list-hours" => if let Ok(n @ 1..=8760) = v.parse::<u64>() { p.age = Duration::from_secs(n * 3600); },
                "check-git" => p.projects = v != "0",
                crate::home::KEY => p.images = v.into(),
                _ => {}
            }
        }
        // It was by name once, and that's been written down for everybody who ever changed anything. So only what's something else was anybody's choice.
        if !new && old != (Sort::Name, false) { p.has = old; }
        p
    }
    fn text(&self) -> String {
        let ai = self.ai.map_or(String::new(), |r| format!("ai={}\n", r.key()));
        format!("view={}\nsidebar={}\nsidebar-width={}\nsort={}\nsort-down={}\ninstalled-order={}\ninstalled-order-down={}\naur={}\n{ai}own-address={}\nown-model={}\n{}={}\n", if self.view == View::List { "list" } else { "cards" }, self.side as u8, self.wide.round(), self.get.0.key(), self.get.1 as u8, self.has.0.key(), self.has.1 as u8, self.aur.key(), self.place, self.model, crate::home::KEY, self.images)
    }
    /// The file as it's to be: what changed since `was`, and the rest as another window or the user's hand left it.
    fn text_over(&self, old: &str, was: &str) -> String {
        let key = |l: &str| l.split('=').next().unwrap_or("").trim().to_owned();
        let own = self.text();
        let new: Vec<&str> = own.lines().filter(|l| was.lines().all(|w| w != *l) || !old.lines().any(|o| key(o) == key(l))).collect();
        old.lines().filter(|l| !key(l).is_empty() && !OLD.contains(&&*key(l)) && !new.iter().any(|n| key(n) == key(l))).chain(new.iter().copied()).flat_map(|l| [l, "\n"]).collect()
    }
    pub fn save(&mut self) {
        // Tests have no business with anybody's settings.
        if cfg!(test) { return; }
        let f = Self::file();
        let text = self.text_over(&std::fs::read_to_string(&f).unwrap_or_default(), &self.was);
        let part = f.with_extension(format!("{}.part", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(f.parent().unwrap()).and_then(|()| std::fs::write(&part, text)).and_then(|()| std::fs::rename(&part, &f)) { std::fs::remove_file(&part).ok(); eprintln!("simi: {}: {e}", f.display()); return; }
        self.was = self.text();
    }
    /// What that one is asked for.
    pub fn model(&self, r: Review) -> &str { self.models.iter().rfind(|m| m.0 == r).map_or(r.model(), |m| &m.1) }
    /// The order where that's shown.
    pub fn sort(&self, tab: Tab) -> (Sort, bool) { match tab { Tab::Get(_) => self.get, Tab::Has => self.has, _ => (Sort::Name, false) } }
    pub fn sort_mut(&mut self, tab: Tab) -> &mut (Sort, bool) { if tab == Tab::Has { &mut self.has } else { &mut self.get } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_saved_is_read_back() {
        let p = Prefs { view: View::List, side: false, wide: 240.0, get: (Sort::Size, true), has: (Sort::Time, true), aur: Aur::Official, ai: Some(Review::Own), place: "https://a.org/v1".into(), model: "b/c:d=e".into(), ..Default::default() };
        assert_eq!((Prefs::read(&p.text()), Prefs::read(&Prefs::default().text()), Prefs::read("")), (p, Prefs::default(), Prefs::default()));
    }
    #[test]
    fn two_windows_leave_each_others_changes() {
        let (first, was) = (Prefs { ai: Some(Review::Own), place: "https://a.org".into(), side: false, ..Default::default() }, Prefs::default().text());
        let file = first.text_over("# mine\nlist-hours=6\n", &was);
        let second = Prefs { get: (Sort::Size, true), ..Default::default() };
        let p = Prefs::read(&second.text_over(&file, &was));
        assert_eq!(p, Prefs { get: (Sort::Size, true), age: Duration::from_secs(6 * 3600), ..first });
        assert!(file.starts_with("# mine\n") && second.text_over(&file, &was).matches("sort=").count() == 1 && second.text_over(&file, &was).matches("order=").count() == 1 && second.text_over(&file, &was).lines().count() == file.lines().count());
        // What was changed and changed back is a change as well.
        assert!(Prefs::read(&Prefs::default().text_over("sidebar=0\n", "sidebar=0\n")).side);
    }
    /// By name was how it was for everybody, and it was written down for most of them.
    #[test]
    fn only_an_order_somebody_has_chosen_stays() {
        let of = |s: &str| Prefs::read(s).has;
        let new = (Sort::Time, true);
        for (s, want) in [("", new), ("installed-sort=name\ninstalled-sort-down=0\n", new), ("installed-sort=name\ninstalled-sort-down=1\n", (Sort::Name, true)), ("installed-sort=size\ninstalled-sort-down=1\n", (Sort::Size, true)), ("installed-sort=time\ninstalled-sort-down=0\n", (Sort::Time, false)), ("installed-order=name\ninstalled-order-down=0\n", (Sort::Name, false)), ("installed-sort=size\ninstalled-sort-down=1\ninstalled-order=name\ninstalled-order-down=0\n", (Sort::Name, false))] { assert_eq!(of(s), want, "{s}"); }
        // Once it's been chosen it's by name from then on, and what it was called before is gone.
        let old = "view=list\ninstalled-sort=name\ninstalled-sort-down=0\n";
        let mut p = Prefs::read(old);
        p.was = p.text();
        p.has = (Sort::Name, false);
        let s = p.text_over(old, &p.was);
        assert!(of(&s) == (Sort::Name, false) && !s.contains("installed-sort") && s.contains("view=list\n"), "{s}");
    }
    /// It's what `home` reads, so it has to stay as the user has written it.
    #[test]
    fn the_folder_for_appimages() {
        let p = Prefs::read("appimages = ~/My Apps\n");
        assert_eq!((p.images.as_str(), p.text_over("appimages=~/My Apps\n", &p.text())), ("~/My Apps", p.text().replace(&p.text(), "appimages=~/My Apps\n") + &p.text().replace("appimages=~/My Apps\n", "")));
        let q = Prefs { images: "/opt/a=b".into(), ..Default::default() };
        assert_eq!(Prefs::read(&q.text_over("appimages=x\n", &p.text())).images, "/opt/a=b");
    }
    #[test]
    fn what_makes_no_sense_changes_nothing() {
        let p = Prefs::read("view=\nsidebar-width=9000\nsort=time\ninstalled-sort=common\naur=x\nai=x\nx-model=y\nclaude-model=\nlist-hours=0\nno line\n= =\nsort-down=yes");
        assert_eq!(p, Prefs { wide: 320.0, ..Default::default() });
        let p = Prefs::read("claude-model=opus\nown-model=b");
        assert_eq!((p.model(Review::Claude), p.model(Review::Codex), p.model(Review::DeepSeek), &*p.model), ("opus", "", "deepseek-flash", "b"));
        assert_eq!((Prefs::read("sidebar-width=NaN").wide, Prefs::read("list-hours=6").age, Prefs::read(" view = list ").view), (188.0, Duration::from_secs(6 * 3600), View::List));
    }
}
