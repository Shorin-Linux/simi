//! Which of the menu entries that a package brings is the program itself.
//!
//! The same for a file that's only looked at and for what's installed, so that the name, the icon and what's started are of one and the same.

use crate::formats::Entry;

/// What packages add to the name of a program.
const ADDED: [&str; 19] = ["bin", "git", "cn", "zh", "fresh", "still", "stable", "beta", "nightly", "latest", "official", "desktop", "app", "appimage", "linux", "x86", "amd64", "aarch64", "arm64"];
/// What only helps a program says so with one of these, also within a word.
const HELPS: [&str; 24] = ["diagnos", "uninstall", "repair", "settings", "preferences", "handler", "helper", "wizard", "updater", "migrat", "crashreport", "bugreport", "feedback", "troubleshoot", "卸载", "诊断", "修复", "设置", "首选项", "向导", "更新", "升级", "反馈", "配置"];
/// The same, but these are too short for that.
const SHORT: [&str; 12] = ["url", "uri", "config", "configure", "configuration", "setup", "update", "demo", "server", "daemon", "service", "agent"];

fn words(s: &str) -> Vec<String> { s.chars().take(200).collect::<String>().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect() }
/// A name without what makes no difference: `wps-office-cn` and `WPS Office` are the same.
fn bare(s: &str) -> String {
    let mut w = words(s);
    while w.len() > 1 && w.last().is_some_and(|l| ADDED.contains(&l.as_str()) || l.bytes().all(|b| b.is_ascii_digit())) { w.pop(); }
    w.concat()
}
/// How much two have in common, up to 30: the longest piece that's in both, measured by how long they are.
fn near(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().take(64).collect(), b.chars().take(64).collect());
    let (mut row, mut most) = (vec![0; b.len() + 1], 0);
    for x in &a { for j in (0..b.len()).rev() { row[j + 1] = if *x == b[j] { row[j] + 1 } else { 0 }; most = most.max(row[j + 1]); } }
    60 * most / (a.len() + b.len()).max(1)
}

/// How likely it's the program that `want` are the names of. `id` is the entry's file without its ending.
fn score(id: &str, e: &Entry, want: &[String]) -> i32 {
    let is = |s: &str| want.contains(&bare(s));
    let file = id.rsplit('/').next().unwrap_or(id);
    let last = file.rsplit('.').next().unwrap_or(file);
    let (run, args) = e.starts();
    let mut n = 0;
    if e.names.iter().any(|n| is(n)) { n += 200; }
    if is(file) || is(last) { n += 60; }
    // One that's started for something special has more to say.
    if is(&run) { n += if args.iter().all(|a| a.starts_with('%')) { 40 } else { 20 }; }
    n += [e.name.as_str(), file, last, &run].iter().flat_map(|s| want.iter().map(|w| near(&bare(s), w))).max().unwrap_or(0) as i32;
    // Unless that's what the package is.
    let own = |h: &str| want.iter().any(|w| w.contains(h));
    let long = |s: &str| { let s = words(s).concat(); HELPS.iter().any(|h| s.contains(h) && !own(h)) };
    let short = |s: &str| words(s).iter().any(|w| SHORT.contains(&w.as_str()) && !own(w));
    let first = e.names.first().map_or("", |n| n.as_str());
    let sets = e.kinds.split(';').any(|k| k == "Settings") && !["setting", "config", "control", "tweak", "prefer"].iter().any(|h| own(h));
    let says = !is(file) && !is(last) && [first, &e.name, file].iter().any(|s| long(s) || short(s));
    if e.terminal || sets || says || args.iter().any(|a| a.starts_with('-') && long(a)) { n -= 300; }
    // Another desktop's own.
    if id.contains('/') { n -= 5; }
    n
}

/// The place of the program itself among the entries, each with its file's name. `names` are what it may be called: its title, and its package. Hidden ones are never it. `more` is what else speaks for one.
pub fn main<'a>(v: impl Iterator<Item = (&'a str, &'a Entry)>, names: &[&str], more: impl Fn(usize) -> i32) -> Option<usize> {
    let want: Vec<String> = names.iter().map(|n| bare(n)).filter(|n| !n.is_empty()).collect();
    let mut best: Option<(i32, usize)> = None;
    for (i, (id, e)) in v.enumerate().filter(|(_, v)| !v.1.hidden) { let n = score(id, e, &want) + more(i); if best.is_none_or(|b| n > b.0) { best = Some((n, i)); } }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::entry;

    /// Each entry: its file, its name, what it starts, and more lines.
    fn of<'a>(names: &[&str], v: &[(&'a str, &str, &str, &str)]) -> &'a str {
        let all: Vec<(&str, Entry)> = v.iter().map(|(id, n, x, more)| (*id, entry(&format!("[Desktop Entry]\nType=Application\nName={n}\nExec={x}\n{more}\n"), "zh_CN").unwrap())).collect();
        main(all.iter().map(|e| (e.0, &e.1)), names, |_| 0).map_or("", |i| all[i].0)
    }
    /// As they were in December 2026.
    #[test]
    fn the_program_itself() {
        let wps = [
            ("wps-office-diagnostictool", "WPS Office Diagnostic Tool", "/opt/kingsoft/wps-office/office6/wpsdiagnostictool", "Name[zh_CN]=WPS Office 诊断修复工具"), ("wps-office-et", "WPS Spreadsheets", "/usr/bin/et %F", "Name[zh_CN]=WPS 表格"), ("wps-office-pdf", "WPS PDF", "/usr/bin/wpspdf %F", ""),
            ("wps-office-prometheus", "WPS Office", "/usr/bin/wps %F", "Name[zh_CN]=WPS Office"), ("wps-office-wpp", "WPS Presentation", "/usr/bin/wpp %F", "Name[zh_CN]=WPS 演示"), ("wps-office-wps", "WPS Writer", "/usr/bin/wps %U", "Name[zh_CN]=WPS 文字"),
        ];
        for n in [&["wps-office-cn"][..], &["wps-office"], &["WPS Office", "wps-office-cn"], &["", "wps-office-bin"]] { assert_eq!(of(n, &wps), "wps-office-prometheus", "{n:?}"); }
        // Without that one it's still not the tool.
        let rest: Vec<_> = wps.into_iter().filter(|w| w.0 != "wps-office-prometheus").collect();
        assert_ne!(of(&["wps-office-cn"], &rest), "wps-office-diagnostictool");
        const NO: &str = "NoDisplay=true";
        let office = [
            ("libreoffice-base", "LibreOffice Base", "libreoffice --base %U", ""), ("libreoffice-calc", "LibreOffice Calc", "libreoffice --calc %U", ""), ("libreoffice-draw", "LibreOffice Draw", "libreoffice --draw %U", ""), ("libreoffice-impress", "LibreOffice Impress", "libreoffice --impress %U", ""),
            ("libreoffice-math", "LibreOffice Math", "libreoffice --math %U", "NoDisplay=false"), ("libreoffice-startcenter", "LibreOffice", "libreoffice %U", "NoDisplay=false"), ("libreoffice-writer", "LibreOffice Writer", "libreoffice --writer %U", ""), ("libreoffice-xsltfilter", "LibreOffice XSLT based filters", "libreoffice %U", NO),
        ];
        for n in ["libreoffice-fresh", "libreoffice-still", "libreoffice"] { assert_eq!(of(&[n], &office), "libreoffice-startcenter", "{n}"); }
        for (name, v, want) in [
            ("foot", &[("foot-server", "Foot Server", "foot --server", ""), ("foot", "Foot", "foot", ""), ("footclient", "Foot Client", "footclient", "")][..], "foot"),
            ("thunar", &[("thunar-bulk-rename", "Bulk Rename", "thunar --bulk-rename %F", ""), ("thunar-settings", "Thunar Preferences", "thunar-settings", "Categories=XFCE;GTK;Settings;"), ("thunar", "Thunar File Manager", "thunar %U", "")], "thunar"),
            ("gvim", &[("gvim", "GVim", "gvim -f %F", ""), ("vim", "Vim", "vim %F", "Terminal=true")], "gvim"),
            ("imv", &[("imv-dir", "imv-dir", "imv-dir %F", NO), ("imv", "imv", "imv %F", NO)], ""),
            ("google-chrome", &[("com.google.Chrome", "Google Chrome", "/usr/bin/google-chrome-stable %U", NO), ("google-chrome", "Google Chrome", "/usr/bin/google-chrome-stable %U", "")], "google-chrome"),
            ("visual-studio-code-bin", &[("code-url-handler", "Visual Studio Code - URL Handler", "code --open-url %U", ""), ("code", "Visual Studio Code", "code %F", "")], "code"),
            ("gpsd", &[("xgps", "xgps", "xgps", ""), ("xgpsspeed", "xgpsspeed", "xgpsspeed", "")], "xgps"),
            ("fcitx5-configtool", &[("kbd-layout-viewer5", "Keyboard layout viewer", "kbd-layout-viewer5", ""), ("org.fcitx.fcitx5-config-qt", "Fcitx 5 Configuration", "fcitx5-config-qt", NO), ("org.fcitx.fcitx5-migrator", "Fcitx 5 Migration Wizard", "fcitx5-migrator", "Categories=Settings;")], "kbd-layout-viewer5"),
            ("webapp-manager", &[("kde4/webapp-manager", "Web Apps", "webapp-manager", ""), ("webapp-manager", "Web Apps", "webapp-manager", "")], "webapp-manager"),
            // What the package is all about is no mere helper.
            ("nvidia-settings", &[("a-viewer", "A Viewer", "a", ""), ("nvidia-settings", "NVIDIA X Server Settings", "nvidia-settings", "Categories=Settings;")], "nvidia-settings"),
            // Only one that says so in another language, and a service that has the name.
            ("foo-bin", &[("a", "Bar", "/opt/bar", ""), ("b", "Baz", "env A=1 /opt/b/b %U", "Name[de]=Foo"), ("c", "Foo Service", "foo", "")], "b"),
            ("x", &[("a-uninstall", "卸载 A", "a", ""), ("z", "Z", "z", "")], "z"),
            ("x", &[("a-uninstall", "Uninstall", "a", "")], "a-uninstall"),
        ] { assert_eq!(of(&[name], v), want, "{name}"); }
    }
    /// Every package that's installed here with more than one: `SIMI_ALL=1`.
    #[test]
    #[ignore = "looks at the system"]
    fn installed() {
        for d in std::fs::read_dir("/var/lib/pacman/local").unwrap().flatten().filter(|d| d.path().join("files").exists()) {
            let d = d.file_name().into_string().unwrap();
            let (name, version) = { let mut p = d.rsplitn(3, '-'); let (r, v) = (p.next().unwrap(), p.next().unwrap()); (p.next().unwrap(), format!("{v}-{r}")) };
            let v: Vec<(String, Option<Entry>)> = crate::pacman::entries(name, &version).into_iter().map(|p| (p.to_str().unwrap()[24..].trim_end_matches(".desktop").to_owned(), std::fs::read_to_string(p).ok().and_then(|s| entry(&s, "zh_CN")))).collect();
            if v.len() < 2 { continue; }
            let v: Vec<(String, Entry)> = v.into_iter().filter_map(|(i, e)| Some((i, e?))).collect();
            println!("PICK {name} → {}", main(v.iter().map(|e| (e.0.as_str(), &e.1)), &[name], |_| 0).map_or("(all hidden)".into(), |i| format!("{} | {}", v[i].0, v[i].1.name)));
        }
    }
}
