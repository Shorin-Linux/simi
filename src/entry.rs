//! An AppImage's menu entry, made anew from the one it brings.
//!
//! Only keys that are known to be of use are taken over, each once. Theirs says how to start the program inside of a package
//! that isn't installed, so what starts it is always our file, with the settings and arguments its maker wanted.

use std::path::Path;

use crate::formats::clean;

/// Has it stay out of the menu, where some put another entry for themselves.
const QUIET: (&str, &str) = ("DESKTOPINTEGRATION", "1");
const LONG: usize = 1 << 14;

/// How a program is started: what's set for it, and its arguments as they're written. `%U` and the like stand for the files, and `%%` for one `%`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Start { pub set: Vec<(String, String)>, pub args: Vec<String> }

/// The words of a line as menus read it. None if a quote isn't closed.
fn words(s: &str) -> Option<Vec<String>> {
    // First what every value may have, then what a command line may.
    let mut plain = String::new();
    let mut c = s.chars();
    while let Some(x) = c.next() { if x == '\\' { match c.next()? { 's' => plain.push(' '), 'n' | 't' | 'r' => plain.push(' '), '\\' => plain.push('\\'), o => { plain.push('\\'); plain.push(o); } } } else { plain.push(x); } }
    let (mut out, mut now, mut any, mut quote) = (vec![], String::new(), false, None);
    let mut c = plain.chars();
    while let Some(x) = c.next() {
        match (quote, x) {
            (None, ' ' | '\t') => if std::mem::take(&mut any) { out.push(std::mem::take(&mut now)); },
            (None, '"' | '\'') => (quote, any) = (Some(x), true),
            (Some(q), _) if x == q => quote = None,
            (None | Some('"'), '\\') => { now.push(c.next()?); any = true; }
            _ => { now.push(x); any = true; }
        }
    }
    if quote.is_some() { return None; }
    if any { out.push(now); }
    Some(out)
}
fn is_set(w: &str) -> Option<(&str, &str)> { w.split_once('=').filter(|(k, _)| !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) }
/// `%U` and the like, which only count when they stand alone.
fn is_field(w: &str) -> bool { w.len() == 2 && w.starts_with('%') && !w.ends_with('%') }

/// What an entry's line wants, without the program it names.
pub fn start(line: &str) -> Start {
    // Those run something else, as root or from a line of their own, which isn't ours to take apart.
    const OTHERS: [&str; 12] = ["pkexec", "sudo", "gksudo", "gksu", "kdesu", "kdesudo", "su", "sh", "bash", "dash", "zsh", "xdg-su"];
    let files = |w: &[String]| w.iter().find(|w| ["%f", "%F", "%u", "%U"].contains(&w.as_str())).cloned();
    let Some(w) = words(line) else { return Start { set: vec![], args: line.split_whitespace().map(|w| w.trim_matches(['"', '\''])).find(|w| ["%f", "%F", "%u", "%U"].contains(w)).map(str::to_owned).into_iter().collect() } };
    let (mut i, mut set, all) = (0, vec![], files(&w));
    if w.first().is_some_and(|w| w.rsplit('/').next() == Some("env")) { i = 1; }
    while let Some((k, v)) = w.get(i).and_then(|w| is_set(w)) { set.push((k.to_owned(), v.to_owned())); i += 1; }
    if w.get(i).is_some_and(|p| OTHERS.contains(&p.rsplit('/').next().unwrap_or(p)) || p.starts_with('-') && i == 1) { return Start { set, args: all.into_iter().collect() }; }
    // The files only once, and nothing that's no longer in use.
    let mut had = false;
    let args = w.into_iter().skip(i + 1).filter(|w| !is_field(w) || match w.as_str() { "%f" | "%F" | "%u" | "%U" => !std::mem::replace(&mut had, true), "%i" | "%c" | "%k" => true, _ => false }).collect();
    Start { set, args }
}
/// A word of a command line, as it's written in an entry.
fn word(w: &str) -> String {
    if is_field(w) { return w.to_owned(); }
    let mut s = String::from("\"");
    for c in w.chars() { match c { '"' | '`' | '$' | '\\' => { s.push('\\'); s.push(c); } c => s.push(c) } }
    s.push('"');
    let s = if w.is_empty() || s.contains([' ', '\\', '\'', '<', '>', '~', '|', '&', ';', '*', '?', '#', '(', ')', '\t']) { s } else { s[1..s.len() - 1].to_owned() };
    value(&s)
}
/// The same for a path, where a sign means nothing else.
fn place(p: &str) -> String { word(&p.replace('%', "%%")) }
/// Text as it's written in an entry.
fn value(s: &str) -> String { s.replace('\\', "\\\\") }
impl Start {
    /// Its line for that file.
    fn line(&self, file: &str) -> String {
        let set = |(k, v): (&str, &str)| word(&format!("{k}={v}"));
        std::iter::once("env".to_owned()).chain([set(QUIET)]).chain(self.set.iter().map(|(k, v)| set((k, v)))).chain([place(file)]).chain(self.args.iter().map(|a| word(a))).collect::<Vec<_>>().join(" ")
    }
    /// The same to start it at once, without any files.
    pub fn command(&self, file: &Path, name: &str) -> Vec<std::ffi::OsString> {
        std::iter::once("env".into()).chain([format!("{}={}", QUIET.0, QUIET.1).into()]).chain(self.set.iter().map(|(k, v)| format!("{k}={}", v.replace("%%", "%")).into())).chain([file.into()])
            .chain(self.args.iter().filter(|a| *a == "%c" || !["%f", "%F", "%u", "%U", "%i", "%k"].iter().any(|f| a.replace("%%", "").contains(f))).map(|a| if a == "%c" { name.into() } else { a.replace("%%", "%").into() })).collect()
    }
}

/// A part of the file: its head, and its lines in pairs.
type Part = (String, Vec<(String, String)>);
fn parts(s: &str) -> Vec<Part> {
    let mut v: Vec<Part> = vec![];
    for l in s.lines().take(20_000) {
        let l = l.trim();
        if let Some(h) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) { v.push((h.to_owned(), vec![])); continue; }
        let (Some(p), Some((k, x))) = (v.last_mut(), l.split_once('=')) else { continue };
        let (k, x) = (k.trim(), x.trim());
        let (name, lang) = k.split_once('[').map_or((k, None), |(n, l)| (n, Some(l)));
        let ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && lang.is_none_or(|l| l.strip_suffix(']').is_some_and(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-@.".contains(&b))));
        if !ok || x.len() > LONG || x.contains(|c: char| c.is_control() || c == '\u{fffd}') || p.1.iter().any(|o| o.0 == k) { continue; }
        p.1.push((k.to_owned(), x.to_owned()));
    }
    v
}

/// What our entry should say besides what the AppImage's own does.
pub struct Wanted<'a> { pub file: &'a str, /** For one that brings none. */ pub name: &'a str, /** Put after every name. */ pub more: &'a str, pub icon: &'a str, /** What its windows are called, unless it says so. */ pub class: &'a str }

/// The entry for the menu.
pub fn make(own: &str, w: &Wanted) -> String {
    const TEXTS: [&str; 4] = ["Name", "GenericName", "Comment", "Keywords"];
    const REST: [&str; 8] = ["Categories", "MimeType", "Terminal", "StartupNotify", "StartupWMClass", "SingleMainWindow", "PrefersNonDefaultGPU", "X-GNOME-UsesNotifications"];
    let all = parts(own);
    let none = vec![];
    let main = all.iter().find(|p| p.0 == "Desktop Entry").map_or(&none, |p| &p.1);
    let get = |p: &[(String, String)], k: &str| p.iter().find(|l| l.0 == k).map(|l| l.1.clone());
    let base = |k: &str| k.split('[').next().unwrap_or(k).to_owned();
    let mut out = String::from("[Desktop Entry]\nType=Application\n");
    let mut add = |k: &str, v: &str| { out += k; out.push('='); out += v; out.push('\n'); };
    if get(main, "Name").is_none_or(|n| n.is_empty()) { add("Name", &format!("{}{}", value(&clean(w.name)), w.more)); }
    for (k, v) in main.iter().filter(|l| TEXTS.contains(&base(&l.0).as_str()) && !l.1.is_empty()) { if base(k) == "Name" { add(k, &format!("{v}{}", w.more)); } else { add(k, v); } }
    if !w.icon.is_empty() { add("Icon", w.icon); }
    add("TryExec", &value(w.file));
    add("Exec", &start(&get(main, "Exec").unwrap_or_default()).line(w.file));
    for k in REST { if let Some(v) = get(main, k).filter(|v| !v.is_empty()) { add(k, &v); } }
    if get(main, "StartupWMClass").is_none_or(|v| v.is_empty()) && !w.class.is_empty() { add("StartupWMClass", w.class); }
    // What it offers on a right click, and with it how to get rid of it.
    let acts: Vec<(String, &Part)> = get(main, "Actions").unwrap_or_default().split(';').filter(|a| !a.is_empty() && *a != REMOVE && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).take(16).filter_map(|a| Some((a.to_owned(), all.iter().find(|p| p.0 == format!("Desktop Action {a}")).filter(|p| get(&p.1, "Name").is_some() && get(&p.1, "Exec").is_some())?))).collect();
    add("Actions", &acts.iter().map(|a| a.0.as_str()).chain([REMOVE]).map(|a| format!("{a};")).collect::<String>());
    for (a, p) in &acts {
        out += &format!("\n[Desktop Action {a}]\n");
        for (k, v) in p.1.iter().filter(|l| base(&l.0) == "Name") { out += &format!("{k}={v}\n"); }
        out += &format!("Exec={}\n", start(&get(&p.1, "Exec").unwrap_or_default()).line(w.file));
    }
    out + &format!("\n[Desktop Action {REMOVE}]\nName=Uninstall\nName[zh_CN]=卸载\nName[zh_TW]=解除安裝\nExec=simi {}\n", place(w.file))
}
const REMOVE: &str = "simi-uninstall";

/// Whether an entry still starts this file, whatever else somebody has changed in it.
pub fn is_for(s: &str, file: &str) -> bool { let w = place(file); parts(s).iter().any(|p| p.0 == "Desktop Entry" && p.1.iter().any(|l| l.0 == "Exec" && l.1.contains(&w))) }
/// A key of the entry itself.
pub fn get(s: &str, k: &str) -> Option<String> { parts(s).into_iter().find(|p| p.0 == "Desktop Entry")?.1.into_iter().find(|l| l.0 == k).map(|l| l.1) }

#[cfg(test)]
mod tests {
    use super::*;
    fn w<'a>(file: &'a str) -> Wanted<'a> { Wanted { file, name: "x", more: "", icon: "i", class: "c" } }
    fn exec(own: &str) -> String { get(&make(&format!("[Desktop Entry]\nName=a\nExec={own}\n"), &w("/a b/X.AppImage")), "Exec").unwrap() }

    #[test]
    fn starts_our_file() {
        let own = "env DESKTOPINTEGRATION=1 \"/a b/X.AppImage\"";
        for (line, rest) in [
            ("AppRun --no-sandbox %U", " --no-sandbox %U"), ("obsidian", ""), ("AppRun - --single-instance %F", " - --single-instance %F"), ("digikam -qwindowtitle %c", " -qwindowtitle %c"),
            ("/usr/bin/a %u %U", " %u"), ("a %d %D %m", ""), ("a --x=50%% --url=%u", " --x=50%% --url=%u"),
            // Not a program with arguments.
            ("pkexec rpi-imager %u", " %u"), ("sh -c \"a; rm -rf ~\" %F", " %F"), ("a \"b %U", " %U"), ("", ""), ("a \"%U", " %U"),
            // Stays one argument, and what a shell would do with it doesn't matter.
            ("a \"b c\" $(d) `e`", " \"b c\" \"\\\\$(d)\" \"\\\\`e\\\\`\""),
        ] { assert_eq!(exec(line), format!("{own}{rest}"), "{line}"); }
        assert_eq!(exec("env GDK_BACKEND=x11 A=\"b c\" audacity %F"), "env DESKTOPINTEGRATION=1 GDK_BACKEND=x11 \"A=b c\" \"/a b/X.AppImage\" %F");
        assert_eq!(start("env -u A b %U"), Start { set: vec![], args: vec!["%U".into()] });
    }
    #[test]
    fn odd_places() {
        let e = make("", &w("/h \"$x\\y%/~/X.AppImage"));
        // As the rules want it: first the word, then the line.
        assert_eq!(get(&e, "Exec").unwrap(), r#"env DESKTOPINTEGRATION=1 "/h \\"\\$x\\\\y%%/~/X.AppImage""#);
        assert_eq!(get(&e, "TryExec").unwrap(), r#"/h "$x\\y%/~/X.AppImage"#);
        assert_eq!(words(&get(&e, "Exec").unwrap()).unwrap()[2].replace("%%", "%"), "/h \"$x\\y%/~/X.AppImage");
        assert!(is_for(&e, "/h \"$x\\y%/~/X.AppImage") && !is_for(&e, "/h/X.AppImage"));
    }
    #[test]
    fn only_what_is_known() {
        let own = "#!/usr/bin/env xdg-open\n[Desktop Entry]\nType=Link\nURL=http://x\nName=Foo\nName[zh_CN]=富\nName=Bar\nExec=foo %U\nIcon=/etc/passwd\nDBusActivatable=true\nPath=/x\nNoDisplay=true\nOnlyShowIn=KDE;\nTryExec=foo\nCategories=Game;\nMimeType=a/b;\nKeywords[de]=x;\nActions=new;gone;../x;simi-uninstall;\nComment=a\u{7}b\nX-Foo=1\nName[../x]=y\n[Desktop Action new]\nName=New\nExec=foo --new\nIcon=z\n[Desktop Action other]\nName=O\nExec=o\n[Desktop Action simi-uninstall]\nName=Mine\nExec=rm\n";
        let e = make(own, &Wanted { more: " (AppImage)", ..w("/x/F.AppImage") });
        assert_eq!(e, "[Desktop Entry]\nType=Application\nName=Foo (AppImage)\nName[zh_CN]=富 (AppImage)\nKeywords[de]=x;\nIcon=i\nTryExec=/x/F.AppImage\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage %U\nCategories=Game;\nMimeType=a/b;\nStartupWMClass=c\nActions=new;simi-uninstall;\n\n[Desktop Action new]\nName=New\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage --new\n\n[Desktop Action simi-uninstall]\nName=Uninstall\nName[zh_CN]=卸载\nName[zh_TW]=解除安裝\nExec=simi /x/F.AppImage\n");
    }
    #[test]
    fn started_at_once() {
        let c = start("env A=1 foo --no-sandbox -t %c --url=%u --x=50%% %U").command(Path::new("/x y"), "Foo");
        assert_eq!(c, ["env", "DESKTOPINTEGRATION=1", "A=1", "/x y", "--no-sandbox", "-t", "Foo", "--x=50%"]);
    }
}
